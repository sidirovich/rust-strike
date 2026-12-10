//! rust-strike-net — UDP transport: compact codec, packet protocol and the
//! reliable-message channel used by both the server and the client.

pub mod codec;
pub mod proto;
pub mod reliable;

pub use codec::{Reader, Writer};
pub use proto::{
    buy_from_u8, decode_client_packet, decode_server_packet, encode_client_packet,
    encode_server_packet, phase_from_u8, team_from_u8, team_u8, ClientPacket, ClientRelMsg,
    NetGrenade, NetPlayer, NetSmoke, ReliableAcks, ServerPacket, ServerRelMsg, Snapshot,
    PROTOCOL_VERSION,
};
pub use reliable::{ReliableReceiver, ReliableSender};

use std::collections::HashMap;

/// Client-side snapshot gate: drops stale/reordered/duplicate snapshots
/// (tick must strictly advance) and deduplicates events that the server
/// repeats over several ticks, keyed by (tick, index of the event within
/// that tick). Applied by the client net thread before handing snapshots
/// to the simulation.
#[derive(Default)]
pub struct SnapshotFilter {
    last_tick: u64,
    /// tick -> number of events already delivered for that tick.
    event_seen: HashMap<u64, usize>,
}

impl SnapshotFilter {
    pub fn new() -> SnapshotFilter {
        SnapshotFilter::default()
    }

    /// Returns false when the snapshot must be dropped. Otherwise filters
    /// `s.events`/`s.event_ticks` down to the not-yet-delivered events.
    pub fn accept(&mut self, s: &mut Snapshot) -> bool {
        if s.tick <= self.last_tick {
            return false; // stale, reordered or duplicate
        }
        self.last_tick = s.tick;
        let mut per_tick: HashMap<u64, usize> = HashMap::new();
        let mut events = Vec::with_capacity(s.events.len());
        let mut event_ticks = Vec::with_capacity(s.events.len());
        for (i, e) in s.events.iter().enumerate() {
            let tick = s.event_ticks.get(i).copied().unwrap_or(s.tick);
            let idx = per_tick.entry(tick).or_insert(0);
            let seen = self.event_seen.get(&tick).copied().unwrap_or(0);
            if *idx >= seen {
                events.push(e.clone());
                event_ticks.push(tick);
            }
            *idx += 1;
        }
        for (tick, count) in per_tick {
            let seen = self.event_seen.entry(tick).or_insert(0);
            *seen = (*seen).max(count);
        }
        // Keep enough history for delayed/backlogged event groups.
        self.event_seen.retain(|&t, _| t >= s.tick.saturating_sub(64));
        s.events = events;
        s.event_ticks = event_ticks;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::{NetPlayer, ReliableAcks};
    use rust_strike_core::events::GameEvent;
    use rust_strike_core::map::Team;
    use rust_strike_core::round::{BombState, Phase, WinReason};
    use rust_strike_core::weapons::WeaponId;

    fn snap(tick: u64, events: Vec<(u64, GameEvent)>) -> Box<Snapshot> {
        Box::new(Snapshot {
            seq: tick as u32,
            acks: ReliableAcks { ack: 0, mask: 0 },
            tick,
            ack_tick: tick,
            client_echo_ms: 0,
            my_id: 0,
            phase: Phase::Live,
            round_num: 1,
            score_t: 0,
            score_ct: 0,
            phase_ticks_left: 0,
            bomb: BombState::Carried,
            players: Vec::<NetPlayer>::new(),
            grenades: Vec::new(),
            smokes: Vec::new(),
            events: events.iter().map(|(_, e)| e.clone()).collect(),
            event_ticks: events.iter().map(|(t, _)| *t).collect(),
        })
    }

    fn died(pid: u8) -> GameEvent {
        GameEvent::PlayerDied { pid, attacker: Some(0), weapon: WeaponId::Ak47, headshot: false }
    }

    #[test]
    fn snapshot_reorder_and_duplicate_dropped() {
        let mut f = SnapshotFilter::new();
        assert!(f.accept(&mut snap(10, vec![])));
        assert!(!f.accept(&mut snap(9, vec![]))); // reordered
        assert!(!f.accept(&mut snap(10, vec![]))); // duplicate
        assert!(f.accept(&mut snap(11, vec![])));
    }

    #[test]
    fn repeated_events_deduped_by_tick_and_index() {
        let mut f = SnapshotFilter::new();
        let mut s1 = snap(10, vec![(10, died(1))]);
        assert!(f.accept(&mut s1));
        assert_eq!(s1.events.len(), 1);
        // Next snapshot repeats tick 10 and adds tick 11.
        let mut s2 = snap(11, vec![(10, died(1)), (11, died(2))]);
        assert!(f.accept(&mut s2));
        assert_eq!(s2.events.len(), 1);
        assert!(matches!(s2.events[0], GameEvent::PlayerDied { pid: 2, .. }));
        // Third repeat delivers nothing new.
        let mut s3 = snap(12, vec![(10, died(1)), (11, died(2))]);
        assert!(f.accept(&mut s3));
        assert!(s3.events.is_empty());
    }

    #[test]
    fn critical_event_survives_single_snapshot_loss() {
        let mut f = SnapshotFilter::new();
        // Snapshot 10 (carrying the death) is lost: never fed to the filter.
        // The server repeats the last 3 ticks, so snapshot 11 still has it.
        let mut s2 = snap(11, vec![(10, died(1)), (11, GameEvent::RoundEnd { winner: Some(Team::CT), reason: WinReason::Elimination })]);
        assert!(f.accept(&mut s2));
        assert_eq!(s2.events.len(), 2);
        assert!(matches!(s2.events[0], GameEvent::PlayerDied { pid: 1, .. }));
        // Later repeats must not duplicate the delivered critical events.
        let mut s3 = snap(12, vec![(10, died(1)), (11, GameEvent::RoundEnd { winner: Some(Team::CT), reason: WinReason::Elimination })]);
        assert!(f.accept(&mut s3));
        assert!(s3.events.is_empty());
    }

    #[test]
    fn deferred_event_group_delivered_once() {
        let mut f = SnapshotFilter::new();
        // Tick 10 group deferred by the size budget: snapshot 11 lacks it.
        let mut s1 = snap(11, vec![(11, died(2))]);
        assert!(f.accept(&mut s1));
        assert_eq!(s1.events.len(), 1);
        // Backlog arrives with the next snapshot, prepended in tick order.
        let mut s2 = snap(12, vec![(10, died(1)), (11, died(2)), (12, died(3))]);
        assert!(f.accept(&mut s2));
        assert_eq!(s2.events.len(), 2);
        assert!(matches!(s2.events[0], GameEvent::PlayerDied { pid: 1, .. }));
        assert!(matches!(s2.events[1], GameEvent::PlayerDied { pid: 3, .. }));
    }
}
