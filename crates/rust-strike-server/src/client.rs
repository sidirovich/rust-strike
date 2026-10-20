//! Per-connection state on the server.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Instant;

use rust_strike_core::events::GameEvent;
use rust_strike_core::player::PlayerCmd;
use rust_strike_net::{ClientRelMsg, ReliableReceiver, ReliableSender, ServerRelMsg};

pub struct ClientConn {
    pub addr: SocketAddr,
    pub id: u8,
    pub name: String,
    pub last_seen: Instant,
    pub cmd_seq: u32,
    pub cmd_queue: VecDeque<PlayerCmd>,
    pub ack_tick: u64,
    pub echo_ms: u32,
    pub rtt_ms: u16,
    pub snap_seq: u32,
    pub updaterate: u32,
    pub rel_send: ReliableSender<ServerRelMsg>,
    pub rel_recv: ReliableReceiver<ClientRelMsg>,
    pub pending_events: Vec<GameEvent>,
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
            ack_tick: 0,
            echo_ms: 0,
            rtt_ms: 0,
            snap_seq: 0,
            updaterate: 1, // snapshot every tick (128 Hz)
            rel_send: ReliableSender::new(),
            rel_recv: ReliableReceiver::new(),
            pending_events: Vec::new(),
        }
    }

    /// Consume one input command for this tick (empty if starved).
    pub fn pop_cmd(&mut self, tick: u64) -> PlayerCmd {
        match self.cmd_queue.pop_front() {
            Some(c) => {
                self.ack_tick = c.tick;
                c
            }
            None => PlayerCmd::empty(tick),
        }
    }

    pub fn push_events(&mut self, events: &[GameEvent]) {
        self.pending_events.extend_from_slice(events);
        if self.pending_events.len() > 256 {
            let drop = self.pending_events.len() - 256;
            self.pending_events.drain(0..drop);
        }
    }
}
