//! Per-connection state on the server.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Instant;

use rust_strike_core::events::GameEvent;
use rust_strike_core::player::PlayerCmd;
use rust_strike_net::{ClientRelMsg, ReliableReceiver, ReliableSender, ServerRelMsg};

/// One tick's worth of events, kept for repetition across snapshots.
#[derive(Clone)]
pub struct TickEvents {
    pub tick: u64,
    pub events: Vec<GameEvent>,
    /// Already included in at least one sent snapshot.
    pub sent: bool,
}

/// Events that must never be dropped by size-budget trimming.
pub fn is_critical(e: &GameEvent) -> bool {
    matches!(
        e,
        GameEvent::PlayerDied { .. }
            | GameEvent::RoundEnd { .. }
            | GameEvent::MatchOver { .. }
            | GameEvent::BombPlanted { .. }
            | GameEvent::BombDefused { .. }
            | GameEvent::BombExploded { .. }
    )
}

/// Server-measured RTT used for lag compensation, clamped to 0..=200 ms so a
/// malicious/laggy client cannot backtrack further than the history window.
pub fn clamp_rtt(ms: u64) -> u16 {
    ms.min(200) as u16
}

pub struct ClientConn {
    pub addr: SocketAddr,
    pub id: u8,
    pub name: String,
    pub last_seen: Instant,
    pub cmd_seq: u32,
    pub cmd_queue: VecDeque<PlayerCmd>,
    /// Highest tick ever queued or consumed: retransmitted cmds at or below
    /// it are duplicates and must not re-execute (Shoot/Buy watermarks).
    pub cmd_watermark: u64,
    pub ack_tick: u64,
    pub echo_ms: u32,
    /// Server-measured RTT (Ping/Pong), NOT the client-reported value.
    pub rtt_ms: u16,
    /// Pending RTT probe: (nonce, sent_at).
    pub ping_sent: Option<(u32, Instant)>,
    pub ping_nonce: u32,
    pub snap_seq: u32,
    pub updaterate: u32,
    pub rel_send: ReliableSender<ServerRelMsg>,
    pub rel_recv: ReliableReceiver<ClientRelMsg>,
    /// Recent per-tick event groups; the last 3 ticks are repeated in every
    /// snapshot so a single lost snapshot cannot drop critical events.
    pub event_log: VecDeque<TickEvents>,
    /// Event groups deferred by the snapshot size budget; prepended to the
    /// next snapshot (never dropped while critical).
    pub event_backlog: Vec<TickEvents>,
}

impl ClientConn {
    pub fn new(addr: SocketAddr, id: u8, name: String) -> ClientConn {
        ClientConn {
            addr,
            id,
            name,
            last_seen: Instant::now(),
            cmd_seq: 0,
            cmd_queue: VecDeque::new(),
            cmd_watermark: 0,
            ack_tick: 0,
            echo_ms: 0,
            rtt_ms: 0,
            ping_sent: None,
            ping_nonce: 0,
            snap_seq: 0,
            updaterate: 1, // snapshot every tick (128 Hz)
            rel_send: ReliableSender::new(),
            rel_recv: ReliableReceiver::new(),
            event_log: VecDeque::new(),
            event_backlog: Vec::new(),
        }
    }

    /// Insert cmds from a Cmd packet. Redundant/retransmitted cmds (tick at
    /// or below the consumed/queued watermark) are rejected so a duplicate
    /// packet can never re-execute Shoot/Buy.
    pub fn queue_cmds(&mut self, cmds: Vec<PlayerCmd>) {
        for cmd in cmds {
            if cmd.tick <= self.cmd_watermark {
                continue; // already consumed or queued
            }
            if cmd.tick <= self.cmd_queue.back().map_or(0, |b| b.tick) {
                continue; // out of order within the queue
            }
            self.cmd_watermark = cmd.tick;
            self.cmd_queue.push_back(cmd);
        }
        while self.cmd_queue.len() > 32 {
            self.cmd_queue.pop_front();
        }
    }

    /// Consume one input command for this tick. When the queue is starved
    /// (client hasn't sent a cmd for this tick yet — join handshake, Bevy
    /// hitch, packet loss), return a cmd that PRESERVES the player's current
    /// view angles: an empty cmd with yaw=0 would otherwise overwrite the
    /// spawn/last look direction on every gap in the cmd flow.
    pub fn pop_cmd(&mut self, tick: u64, cur_yaw: f32, cur_pitch: f32) -> PlayerCmd {
        match self.cmd_queue.pop_front() {
            Some(c) => {
                self.ack_tick = c.tick;
                self.cmd_watermark = self.cmd_watermark.max(c.tick);
                c
            }
            None => PlayerCmd {
                tick,
                buttons: 0,
                yaw: cur_yaw,
                pitch: cur_pitch,
                events: Vec::new(),
            },
        }
    }

    pub fn push_events(&mut self, tick: u64, events: &[GameEvent]) {
        if events.is_empty() {
            return;
        }
        match self.event_log.back_mut() {
            Some(g) if g.tick == tick => g.events.extend_from_slice(events),
            _ => self.event_log.push_back(TickEvents { tick, events: events.to_vec(), sent: false }),
        }
        Self::cap_events(&mut self.event_log);
    }

    /// Bound the buffered event count; only non-critical events may be
    /// dropped, oldest first.
    fn cap_events(log: &mut VecDeque<TickEvents>) {
        let total: usize = log.iter().map(|g| g.events.len()).sum();
        let mut drop = total.saturating_sub(256);
        for g in log.iter_mut() {
            if drop == 0 {
                break;
            }
            g.events.retain(|e| {
                if drop > 0 && !is_critical(e) {
                    drop -= 1;
                    false
                } else {
                    true
                }
            });
        }
        log.retain(|g| !g.events.is_empty());
    }
}