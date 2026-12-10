//! Minimal reliable-message channel over the unreliable UDP packets:
//! sequence numbers, cumulative ack + 32-bit mask, resends.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::proto::ReliableAcks;

const RESEND_AFTER: Duration = Duration::from_millis(100);
const GIVE_UP_AFTER: Duration = Duration::from_secs(8);
const RECV_WINDOW: u32 = 256;

pub struct ReliableSender<M: Clone> {
    next_seq: u32,
    outbox: VecDeque<OutMsg<M>>,
}

struct OutMsg<M> {
    seq: u32,
    msg: M,
    last_send: Instant,
    first_send: Instant,
}

impl<M: Clone> ReliableSender<M> {
    pub fn new() -> ReliableSender<M> {
        ReliableSender { next_seq: 1, outbox: VecDeque::new() }
    }

    pub fn send(&mut self, msg: M, now: Instant) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.outbox.push_back(OutMsg { seq, msg, last_send: now - RESEND_AFTER, first_send: now });
        seq
    }

    /// Messages that need (re)sending now.
    pub fn due(&mut self, now: Instant) -> Vec<(u32, M)> {
        let mut out = Vec::new();
        self.outbox.retain(|m| now.duration_since(m.first_send) < GIVE_UP_AFTER);
        for m in self.outbox.iter_mut() {
            if now.duration_since(m.last_send) >= RESEND_AFTER {
                m.last_send = now;
                out.push((m.seq, m.msg.clone()));
            }
        }
        out
    }

    pub fn on_acks(&mut self, acks: &ReliableAcks) {
        self.outbox.retain(|m| !acked(m.seq, acks.ack, acks.mask));
    }

    pub fn pending(&self) -> usize {
        self.outbox.len()
    }
}

fn acked(seq: u32, ack: u32, mask: u32) -> bool {
    // Contiguous ack covers seq <= ack (with wrapping distance).
    let dist = ack.wrapping_sub(seq);
    if dist <= (1u32 << 31) {
        return true; // seq <= ack
    }
    let ahead = seq.wrapping_sub(ack);
    if (1..=32).contains(&ahead) {
        return mask & (1 << (ahead - 1)) != 0;
    }
    false
}

pub struct ReliableReceiver<M> {
    /// Highest contiguous sequence received (everything below it is in).
    contig: u32,
    /// Received but not yet contiguous (between contig and contig+window).
    seen_above: Vec<u32>,
    delivered: VecDeque<(u32, M)>,
}

impl<M> ReliableReceiver<M> {
    pub fn new() -> ReliableReceiver<M> {
        ReliableReceiver { contig: 0, seen_above: Vec::new(), delivered: VecDeque::new() }
    }

    pub fn receive(&mut self, seq: u32, msg: M) {
        if seq <= self.contig || self.seen_above.contains(&seq) {
            return; // duplicate or too old
        }
        let ahead = seq.wrapping_sub(self.contig);
        if ahead > RECV_WINDOW {
            return; // ancient, outside window
        }
        self.seen_above.push(seq);
        self.seen_above.retain(|&s| s > self.contig);
        while self.seen_above.contains(&(self.contig.wrapping_add(1))) {
            self.contig = self.contig.wrapping_add(1);
        }
        self.seen_above.retain(|&s| s > self.contig);
        self.delivered.push_back((seq, msg));
    }

    pub fn drain_delivered(&mut self) -> Vec<M> {
        self.delivered.drain(..).map(|(_, m)| m).collect()
    }

    /// Acks to attach to the next outgoing packet.
    pub fn acks(&self) -> ReliableAcks {
        let mut mask = 0u32;
        for &s in &self.seen_above {
            let ahead = s.wrapping_sub(self.contig);
            if (1..=32).contains(&ahead) {
                mask |= 1 << (ahead - 1);
            }
        }
        ReliableAcks { ack: self.contig, mask }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn deliver_dedupe_ack_resend() {
        let t = t0();
        let mut send: ReliableSender<&'static str> = ReliableSender::new();
        let mut recv: ReliableReceiver<&'static str> = ReliableReceiver::new();

        send.send("a", t);
        let due = send.due(t + RESEND_AFTER);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1, "a");

        recv.receive(due[0].0, due[0].1);
        recv.receive(due[0].0, due[0].1); // duplicate ignored
        let got = recv.drain_delivered();
        assert_eq!(got, vec!["a"]);

        send.on_acks(&recv.acks());
        assert_eq!(send.pending(), 0);
        assert!(send.due(t + RESEND_AFTER * 2).is_empty());
    }

    #[test]
    fn reconnect_receiver_reset_still_delivers() {
        // Regression (M2): after a reconnect the receiver starts from
        // contig=0 while the sender keeps its sequence numbers; messages
        // inside the window must still be delivered and acked.
        let t = t0();
        let mut send: ReliableSender<u32> = ReliableSender::new();
        let mut recv: ReliableReceiver<u32> = ReliableReceiver::new();
        for i in 1..=3 {
            let seq = send.send(i, t);
            recv.receive(seq, i);
        }
        assert_eq!(recv.drain_delivered(), vec![1, 2, 3]);
        send.on_acks(&recv.acks());
        assert_eq!(send.pending(), 0);

        // Reconnect: fresh receiver, sender continues at seq 4.
        let mut recv: ReliableReceiver<u32> = ReliableReceiver::new();
        let s4 = send.send(4, t);
        let s5 = send.send(5, t);
        recv.receive(s5, 5); // out of order
        recv.receive(s4, 4);
        let mut got = recv.drain_delivered();
        got.sort();
        assert_eq!(got, vec![4, 5]);
        send.on_acks(&recv.acks());
        assert_eq!(send.pending(), 0);
    }

    #[test]
    fn out_of_order_mask() {
        let t = t0();
        let mut send: ReliableSender<u32> = ReliableSender::new();
        let mut recv: ReliableReceiver<u32> = ReliableReceiver::new();
        let s1 = send.send(1, t);
        let s2 = send.send(2, t);
        let s3 = send.send(3, t);
        let _ = s1;
        // deliver 3 and 2 but not 1
        recv.receive(s3, 3);
        recv.receive(s2, 2);
        let acks = recv.acks();
        send.on_acks(&acks);
        // only seq1 still pending
        let due: Vec<_> = send.due(t + RESEND_AFTER);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, s1);
    }
}
