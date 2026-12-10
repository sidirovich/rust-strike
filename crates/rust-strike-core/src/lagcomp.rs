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
        // Nearest entry to the requested tick over the WHOLE ring: entries
        // are tick-ordered, so binary-search the insertion point and pick
        // the closer of the two neighbours (deep rewinds up to the full
        // history length must work, not just the last few ticks).
        let (a, b) = ring.as_slices();
        let pa = a.partition_point(|e| e.tick < tick);
        let idx = if pa < a.len() { pa } else { a.len() + b.partition_point(|e| e.tick < tick) };
        let prev = idx.checked_sub(1).and_then(|i| ring.get(i)).copied();
        let next = ring.get(idx).copied();
        match (prev, next) {
            (Some(p), Some(n)) => Some(if tick - p.tick <= n.tick - tick { p } else { n }),
            (Some(e), None) | (None, Some(e)) => Some(e),
            (None, None) => None,
        }
    }
}

/// Per-step lag compensation context.
pub struct LagComp<'a> {
    pub history: &'a LagHistory,
    /// shooter pid -> rewind target tick.
    pub rewind_ticks: HashMap<u8, u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, Team};
    use crate::player::CmdEvent;
    use crate::world::GameWorld;
    use crate::{GameConfig, PlayerCmd};

    fn entry(tick: u64) -> LagEntry {
        LagEntry { tick, origin: Vec3::new(tick as f32, 0.0, 0.0), yaw: 0.0, duck_amount: 0.0 }
    }

    #[test]
    fn deep_rewind_finds_entry_100_ticks_back() {
        let mut h = LagHistory::new();
        // Fill the whole ring: ticks 1000..=1159.
        for t in 1000..1000 + LAG_HISTORY_LEN as u64 {
            h.push(1, entry(t));
        }
        // 100 ticks behind the newest entry must still be found exactly.
        let e = h.entry_at(1, 1059).expect("deep entry missing");
        assert_eq!(e.tick, 1059);
        // Oldest and newest edges.
        assert_eq!(h.entry_at(1, 1000).unwrap().tick, 1000);
        assert_eq!(h.entry_at(1, 1159).unwrap().tick, 1159);
        // Out-of-range requests clamp to the nearest edge.
        assert_eq!(h.entry_at(1, 0).unwrap().tick, 1000);
        assert_eq!(h.entry_at(1, 99999).unwrap().tick, 1159);
        assert!(h.entry_at(2, 1059).is_none());
    }

    #[test]
    fn nearest_entry_with_gap() {
        let mut h = LagHistory::new();
        for t in [10u64, 20, 30, 40] {
            h.push(1, entry(t));
        }
        assert_eq!(h.entry_at(1, 24).unwrap().tick, 20);
        assert_eq!(h.entry_at(1, 26).unwrap().tick, 30);
        assert_eq!(h.entry_at(1, 25).unwrap().tick, 20); // tie -> older
    }

    /// Regression (N1/N2/N3): a shooter with ~100 ms RTT hits a moving victim
    /// at the rewound position the shooter actually saw. The rewind map is
    /// keyed by the SHOOTER; the victim's history is sampled at that tick.
    #[test]
    fn lag_comp_rtt100_hits_rewound_position() {
        // Shooter (CT, id 0) stands still; victim (T, id 1) strafes along +Z
        // at 250 u/s past x=200. rtt 100 ms -> back = 50 + 15.625 ms ~= 8 ticks.
        let victim_pos = |i: u64| Vec3::new(200.0, 0.0, 0.0) + Vec3::Z * (250.0 * (i as f32 - 1.0) / 128.0);
        let setup = || {
            let map = Map::parse("map flat\nbrush floor -2000 -64 -2000 2000 0 2000\n").unwrap();
            let mut world = GameWorld::new(map, GameConfig::default());
            for pid in [0u8, 1] {
                let team = if pid == 0 { Team::CT } else { Team::T };
                let p = world.player_mut(pid);
                p.team = Some(team);
                p.alive = true;
                p.health = 100;
                p.on_ground = true;
                p.inv.reset_to_default(team);
            }
            // Both teams present -> the match auto-starts; burn through
            // freeze to Live (shots are blocked in Freeze).
            for _ in 0..4000 {
                let t = world.tick + 1;
                let _ = world.step(&[(0, PlayerCmd::empty(t)), (1, PlayerCmd::empty(t))]);
                if world.round.phase == crate::round::Phase::Live {
                    break;
                }
            }
            assert_eq!(world.round.phase, crate::round::Phase::Live);
            let base = world.tick;
            let mut history = LagHistory::new();
            // Shooter stands 60 u from the victim's rewound position, level
            // with it in Z: the aim ray is then almost pure +X, so spread and
            // box-corner catch-up cannot make the control shot hit.
            let sh = victim_pos(13);
            world.player_mut(0).origin = Vec3::new(sh.x - 60.0, 0.0, sh.z);
            world.player_mut(0).on_ground = true;
            for i in 1..=20u64 {
                let p = world.player_mut(1);
                p.origin = victim_pos(i);
                p.velocity = Vec3::ZERO;
                p.on_ground = true;
                let t = base + i;
                let _ = world.step(&[(0, PlayerCmd::empty(t)), (1, PlayerCmd::empty(t))]);
                let p = world.player(1);
                history.push(1, LagEntry { tick: world.tick, origin: p.origin, yaw: p.yaw, duck_amount: p.duck_amount });
            }
            (world, history, base)
        };

        // The high-ping shooter saw the victim 8 ticks ago (rtt 100 ms ->
        // 50 ms + 15.6 ms interp) and aims at that chest position.
        let (mut world, history, base) = setup();
        let target = victim_pos(13) + Vec3::new(0.0, 55.0, 0.0);
        let eye = world.player(0).eye_pos();
        let (pitch, yaw) = crate::math::vector_angles((target - eye).normalize());
        let cmd = PlayerCmd { tick: base + 21, buttons: 0, yaw, pitch, events: vec![CmdEvent::Shoot { frac: 1.0 }] };

        // Control: without lag comp the victim has moved ~15.6 units past the
        // aim line (chest half-width 10) — the shot must miss.
        let (mut control, _, _) = setup();
        let _ = control.step_lag(&[(0, cmd.clone())], None);
        assert_eq!(control.player(1).health, 100, "control shot should miss the current position");

        let mut rewind = HashMap::new();
        rewind.insert(0u8, base + 13); // keyed by SHOOTER id, not victim id
        let lag = LagComp { history: &history, rewind_ticks: rewind };
        let _ = world.step_lag(&[(0, cmd)], Some(&lag));
        assert!(world.player(1).health < 100, "rewound shot must hit (health={})", world.player(1).health);
    }
}
