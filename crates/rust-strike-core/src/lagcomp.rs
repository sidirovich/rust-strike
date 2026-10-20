//! Lag compensation data: the server records player positions every tick and
//! supplies a rewind target per shooter when firing (CS2/Source style
//! backtracking hitboxes).

use std::collections::HashMap;
use std::collections::VecDeque;

use glam::Vec3;

#[derive(Debug, Clone, Copy)]
pub struct LagEntry {
    pub tick: u64,
    pub origin: Vec3,
    pub yaw: f32,
    pub duck_amount: f32,
}

/// Ring buffers of per-tick player states (owned by the server).
#[derive(Default)]
pub struct LagHistory {
    rings: HashMap<u8, VecDeque<LagEntry>>,
}

pub const LAG_HISTORY_LEN: usize = 160; // ~1.25 s at 128 Hz

impl LagHistory {
    pub fn new() -> LagHistory {
        LagHistory { rings: HashMap::new() }
    }

    pub fn push(&mut self, pid: u8, entry: LagEntry) {
        let ring = self.rings.entry(pid).or_default();
        if ring.len() >= LAG_HISTORY_LEN {
            ring.pop_front();
        }
        ring.push_back(entry);
    }

    pub fn entry_at(&self, pid: u8, tick: u64) -> Option<LagEntry> {
        let ring = self.rings.get(&pid)?;
        // Nearest entry to the requested tick (entries are ordered).
        ring.iter().rev().take(4).copied().min_by_key(|e| e.tick.abs_diff(tick))
    }
}

/// Per-step lag compensation context.
pub struct LagComp<'a> {
    pub history: &'a LagHistory,
    /// shooter pid -> rewind target tick.
    pub rewind_ticks: HashMap<u8, u64>,
}
