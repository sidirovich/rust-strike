//! Client-side simulation state: prediction of the local player, snapshot
//! history and interpolation of remote players.

use std::collections::VecDeque;

use bevy::prelude::*;

use rust_strike_core::map::{Map, Team};
use rust_strike_core::player::PlayerState;
use rust_strike_core::PlayerCmd;
use rust_strike_net::Snapshot;

use crate::config::Config;

/// Everything the sim knows about the server session.
#[derive(Resource)]
pub struct NetWorld {
    pub connected: bool,
    pub my_id: u8,
    pub map_name: String,
    pub map: Option<Map>,
    pub loaded_map_rendered: String,
    pub tick_rate: u16,
    pub snaps: VecDeque<Box<Snapshot>>,
    pub roster: Vec<(u8, Option<Team>, String)>,
    pub chat: Vec<(String, [f32; 3])>,
    pub rtt_ms: u16,
    pub server_tick: u64,
    pub connect_error: Option<String>,
    /// Per-tick game events not yet consumed by HUD/effects.
    pub events: Vec<rust_strike_core::GameEvent>,
}

impl NetWorld {
    pub fn new() -> NetWorld {
        NetWorld {
            connected: false,
            my_id: 255,
            map_name: String::new(),
            map: None,
            loaded_map_rendered: String::new(),
            tick_rate: 128,
            snaps: VecDeque::new(),
            roster: Vec::new(),
            chat: Vec::new(),
            rtt_ms: 0,
            server_tick: 0,
            connect_error: None,
            events: Vec::new(),
        }
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.snaps.back().map(|b| b.as_ref())
    }

    pub fn my_snap_state(&self) -> Option<&rust_strike_net::NetPlayer> {
        self.latest().and_then(|s| s.players.iter().find(|p| p.id == self.my_id))
    }

    pub fn interp_delay_ticks(&self, cfg: &Config) -> u64 {
        let ratio = cfg.get_f32("cl_interp_ratio").max(0.0);
        let updaterate = cfg.get_u32("cl_updaterate").max(1) as f32;
        let interp_secs = (ratio / updaterate).max(cfg.get_f32("cl_interp"));
        (interp_secs * 128.0).ceil() as u64
    }

    pub fn add_chat(&mut self, text: String, color: [f32; 3]) {
        self.chat.push((text, color));
        if self.chat.len() > 8 {
            self.chat.remove(0);
        }
    }
}

/// Local prediction state.
#[derive(Resource)]
pub struct Prediction {
    pub state: PlayerState,
    /// Origin before the last simulated tick (for render interpolation).
    pub prev_origin: glam::Vec3,
    pub pending: VecDeque<(u64, PlayerCmd)>,
    pub local_tick: u64,
    pub accum: f32,
    pub scoped: bool,
    pub active: bool,
}

impl Prediction {
    pub fn new(my_id: u8) -> Prediction {
        let mut state = PlayerState::new(my_id, String::new());
        state.team = None;
        Prediction {
            state,
            prev_origin: glam::Vec3::ZERO,
            pending: VecDeque::new(),
            local_tick: 0,
            accum: 0.0,
            scoped: false,
            active: false,
        }
    }

    /// Server snapshot of me arrived: rewind + replay pending cmds.
    pub fn reconcile(&mut self, snap: &Snapshot, map: &Map) {
        let Some(me) = snap.players.iter().find(|p| p.id == snap.my_id) else { return };
        let was_alive = self.state.alive;
        // View angles are mouse-owned and applied per render frame. Replaying
        // pending cmds would rewind them to cmd-time values (movement::simulate
        // assigns yaw/pitch from the cmd), discarding fresh mouse deltas every
        // snapshot -> saw-tooth vibration while turning. Preserve them.
        let view = (self.state.yaw, self.state.pitch);

        // Drop pending commands the server already consumed.
        while let Some((tick, _)) = self.pending.front() {
            if *tick <= snap.ack_tick {
                self.pending.pop_front();
            } else {
                break;
            }
        }
        // Respawned: rebuild inventory prediction from defaults and adopt the
        // spawn view angles (the client's own yaw is mouse-owned afterwards).
        if me.alive && !was_alive {
            self.pending.clear();
            if let Some(team) = me.team {
                self.state.inv.reset_to_default(team);
            }
            self.state.yaw = me.yaw;
            self.state.pitch = me.pitch;
            self.state.plant_progress = 0.0;
            self.state.defuse_progress = 0.0;
        }
        // Snap the predicted state to the authoritative one.
        // NOTE: prev_origin is intentionally NOT touched here — it is the
        // camera-lerp endpoint owned by the tick simulation. Writing the
        // (lagging) server position into it makes the view saw-tooth every
        // snapshot.
        let st = &mut self.state;
        st.origin = me.pos;
        st.velocity = me.vel;
        st.on_ground = me.on_ground;
        st.ducking = me.ducking;
        st.alive = me.alive;
        st.health = me.health;
        st.armor = me.armor;
        st.helmet = me.helmet;
        st.money = me.money;
        st.has_bomb = me.has_bomb;
        st.blind_until_tick = snap.tick + me.blind_ticks as u64;
        st.blind_fade_ticks = (0.9 * 128.0) as u64;
        st.fire.zoom = me.zoom;
        self.scoped = me.zoom > 0;
        apply_authoritative_weapon(st, me.weapon_id, me.mag, me.reserve);

        // Replay unacknowledged commands for smooth prediction.
        let dt = 1.0 / 128.0;
        let replay: Vec<PlayerCmd> = self.pending.iter().map(|(_, c)| c.clone()).collect();
        for cmd in &replay {
            rust_strike_core::movement::simulate(map, st, cmd, dt, &mut Vec::new());
        }
        // Restore the mouse-owned view after replay (respawn adopts spawn angles
        // above and must keep them).
        if !(me.alive && !was_alive) {
            st.yaw = view.0;
            st.pitch = view.1;
        }
    }
}

/// Sync the predicted inventory's active weapon with the authoritative one.
fn apply_authoritative_weapon(st: &mut PlayerState, id: rust_strike_core::WeaponId, mag: u16, reserve: u16) {
    use rust_strike_core::player::ActiveSlot;
    use rust_strike_core::weapons::{WeaponId, WeaponInst};
    match id {
        WeaponId::Ak47 | WeaponId::M4a1s | WeaponId::Awp => {
            st.inv.primary = Some(WeaponInst { id, mag, reserve });
            st.inv.active = ActiveSlot::Primary;
        }
        WeaponId::Glock | WeaponId::UspS | WeaponId::Deagle => {
            st.inv.secondary = Some(WeaponInst { id, mag, reserve });
            st.inv.active = ActiveSlot::Secondary;
        }
        WeaponId::Knife => st.inv.active = ActiveSlot::Knife,
        WeaponId::C4 => st.inv.active = ActiveSlot::C4,
        WeaponId::He | WeaponId::Flash | WeaponId::Smoke => {
            if let Some(i) = st.inv.grenades.iter().position(|g| g.id == id) {
                st.inv.active = ActiveSlot::Grenade(i);
            } else if !st.inv.grenades.is_empty() {
                st.inv.active = ActiveSlot::Grenade(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_strike_core::map::Team;
    use rust_strike_core::player::PlayerCmd;
    use rust_strike_core::round::{BombState, Phase};
    use rust_strike_core::weapons::WeaponId;
    use rust_strike_net::proto::{NetPlayer, ReliableAcks};

    fn snap_with_me(me_yaw: f32, me_alive: bool) -> Snapshot {
        Snapshot {
            seq: 1,
            acks: ReliableAcks { ack: 0, mask: 0 },
            tick: 100,
            ack_tick: 90,
            client_echo_ms: 0,
            my_id: 0,
            phase: Phase::Live,
            round_num: 1,
            score_t: 0,
            score_ct: 0,
            phase_ticks_left: 0,
            bomb: BombState::Carried,
            players: vec![NetPlayer {
                id: 0,
                team: Some(Team::T),
                pos: glam::Vec3::new(300.0, 0.0, 1150.0),
                vel: glam::Vec3::ZERO,
                yaw: me_yaw,
                pitch: 0.0,
                alive: me_alive,
                ducking: false,
                on_ground: true,
                helmet: false,
                kit: false,
                has_bomb: false,
                health: 100,
                armor: 0,
                money: 800,
                active_slot: 2,
                weapon_id: WeaponId::Glock,
                mag: 20,
                reserve: 120,
                kills: 0,
                deaths: 0,
                blind_ticks: 0,
                plant_progress: 0.0,
                defuse_progress: 0.0,
                zoom: 0,
            }],
            grenades: vec![],
            smokes: vec![],
            events: vec![],
            event_ticks: vec![],
        }
    }

    /// Regression: replaying pending cmds must NOT rewind the mouse-owned view
    /// angles to cmd-time values (saw-tooth vibration while turning).
    #[test]
    fn reconcile_preserves_mouse_view() {
        let mut pred = Prediction::new(0);
        pred.state.alive = true;
        pred.state.team = Some(Team::T);
        pred.state.yaw = 123.0;
        pred.state.pitch = 10.0;
        pred.pending.push_back((
            95,
            PlayerCmd { tick: 95, buttons: 0, yaw: 0.0, pitch: 0.0, events: vec![] },
        ));
        let map = rust_strike_core::map::default_map();
        pred.reconcile(&snap_with_me(0.0, true), &map);
        assert!((pred.state.yaw - 123.0).abs() < 1e-3, "yaw rewound: {}", pred.state.yaw);
        assert!((pred.state.pitch - 10.0).abs() < 1e-3, "pitch rewound: {}", pred.state.pitch);
    }

    /// Respawn still adopts the spawn view angles.
    #[test]
    fn respawn_adopts_spawn_angles() {
        let mut pred = Prediction::new(0);
        pred.state.alive = false;
        pred.state.team = Some(Team::T);
        pred.state.yaw = 123.0;
        let map = rust_strike_core::map::default_map();
        pred.reconcile(&snap_with_me(45.0, true), &map);
        assert!((pred.state.yaw - 45.0).abs() < 1e-3, "spawn yaw not adopted: {}", pred.state.yaw);
    }
}
