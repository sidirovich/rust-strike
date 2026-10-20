//! `GameWorld` — the authoritative deterministic simulation shared by the
//! server (full sim) and the client (local movement/fire prediction).

use crate::consts::*;
use crate::events::GameEvent;
use crate::grenades::{Grenade, NadeKind, SmokeCloud};
use crate::hitbox::{ray_player, HitGroup};
use crate::map::{Map, Team, ZoneKind};
use crate::math::{angle_vectors, rand01};
use crate::movement;
use crate::player::{btn, ActiveSlot, CmdEvent, PlayerCmd, PlayerState};
use crate::round::{payout, reset_economy, BombState, BuyItem, Phase, RoundState, WinReason};
use crate::weapons::{self, WeaponId, WeaponInst};
use glam::Vec3;

#[derive(Debug, Clone)]
pub struct GameConfig {
    pub friendly_fire: bool,
}

impl Default for GameConfig {
    fn default() -> Self {
        GameConfig { friendly_fire: true }
    }
}

pub struct GameWorld {
    pub map: Map,
    pub tick: u64,
    pub players: Vec<PlayerState>,
    pub grenades: Vec<Grenade>,
    pub smokes: Vec<SmokeCloud>,
    pub round: RoundState,
    pub cfg: GameConfig,
    next_entity: u32,
    match_started: bool,
}

pub const DT: f32 = 1.0 / DEFAULT_TICK_RATE as f32;

impl GameWorld {
    pub fn new(map: Map, cfg: GameConfig) -> GameWorld {
        let n = MAX_PLAYERS;
        let players = (0..n as u8).map(|i| PlayerState::new(i, format!("player{i}"))).collect();
        GameWorld {
            map,
            tick: 0,
            players,
            grenades: Vec::new(),
            smokes: Vec::new(),
            round: RoundState::warmup(),
            cfg,
            next_entity: 1,
            match_started: false,
        }
    }

    pub fn player(&self, id: u8) -> &PlayerState {
        &self.players[id as usize]
    }

    pub fn player_mut(&mut self, id: u8) -> &mut PlayerState {
        &mut self.players[id as usize]
    }

    /// Bind a connection to a slot with a fresh identity.
    pub fn join(&mut self, id: u8, name: &str) {
        let team = self.players[id as usize].team;
        self.players[id as usize] = PlayerState::new(id, name.to_string());
        self.players[id as usize].team = team;
    }

    pub fn set_team(&mut self, id: u8, team: Option<Team>) {
        let p = self.player_mut(id);
        p.team = team;
        p.alive = false;
        p.health = 0;
        if self.round.phase == Phase::Warmup && team.is_some() {
            self.respawn(id);
        }
    }

    /// Advance the simulation by one tick. Returns events generated.
    pub fn step(&mut self, cmds: &[(u8, PlayerCmd)]) -> Vec<GameEvent> {
        self.step_lag(cmds, None)
    }

    /// Like [`step`] but with lag compensation for shot resolution: victims'
    /// hitboxes are rewound to each shooter's target tick before hit-scan.
    pub fn step_lag(
        &mut self,
        cmds: &[(u8, PlayerCmd)],
        lag: Option<&crate::lagcomp::LagComp>,
    ) -> Vec<GameEvent> {
        self.tick += 1;
        let tick = self.tick;
        let mut events: Vec<GameEvent> = Vec::new();

        self.phase_transitions(&mut events);

        let mut shoot_reqs: Vec<(u8, f32)> = Vec::new();
        let mut alt_reqs: Vec<u8> = Vec::new();
        let mut zoom_reqs: Vec<u8> = Vec::new();
        let mut buy_reqs: Vec<(u8, crate::round::BuyItem)> = Vec::new();

        for (pid, cmd) in cmds {
            let p = &mut self.players[*pid as usize];
            if p.team.is_none() {
                continue;
            }
            p.yaw = cmd.yaw;
            p.pitch = crate::math::clamp_pitch(cmd.pitch);
            if !p.alive {
                continue;
            }

            // Non-fire events.
            for ev in &cmd.events {
                match ev {
                    CmdEvent::SelectSlot { slot } => {
                        p.inv.select_slot(*slot);
                        let target = p.inv.active;
                        weapons::switch_weapon(p, tick, target);
                    }
                    CmdEvent::Buy { item } => buy_reqs.push((*pid, *item)),
                    CmdEvent::DropWeapon => {} // no ground items yet (MVP)
                    CmdEvent::Shoot { frac } => shoot_reqs.push((*pid, *frac)),
                    CmdEvent::AltShoot { .. } => alt_reqs.push(*pid),
                    CmdEvent::ZoomToggle => zoom_reqs.push(*pid),
                }
            }
        }
        for (pid, item) in buy_reqs {
            self.try_buy(pid, item, &mut events);
        }

        // Movement + hold-fire per player.
        for pid in 0..self.players.len() as u8 {
            let p = &mut self.players[pid as usize];
            if p.team.is_none() || !p.alive {
                continue;
            }
            let cmd_ref: Option<&PlayerCmd> = cmds.iter().find(|(id, _)| *id == pid).map(|(_, c)| c);
            let buttons = cmd_ref.map_or(0, |c| c.buttons);
            let phase = self.round.phase;
            // Freeze movement while actively planting the bomb.
            let planting = p.has_bomb
                && p.on_ground
                && buttons & btn::USE != 0
                && (self.map.zone_of(p.origin, ZoneKind::SiteA) || self.map.zone_of(p.origin, ZoneKind::SiteB));
            if phase != Phase::Freeze && !planting {
                let empty;
                let cmd = match cmd_ref {
                    Some(c) => c,
                    None => {
                        empty = PlayerCmd::empty(tick);
                        &empty
                    }
                };
                movement::simulate(&self.map, p, cmd, DT, &mut events);
            }
            // Reload (hold R). Finish FIRST, then allow a new start — otherwise
            // a held R re-arms the timer every tick and the reload never ends.
            if p.fire.reload_end_tick != 0 && tick >= p.fire.reload_end_tick {
                weapons::finish_reload(p);
            }
            if p.alive && buttons & btn::RELOAD != 0 {
                weapons::start_reload(p, tick);
            }
            // Auto fire (hold) for automatic weapons and knife primary.
            if phase != Phase::Freeze && !planting && buttons & btn::ATTACK != 0 {
                if weapons::def(p.inv.active_id()).auto {
                    self.do_fire(pid, 1.0, false, &mut events, lag);
                }
            }
        }

        // Pressed-shot requests (sub-tick accurate).
        let phase = self.round.phase;
        if phase != Phase::Freeze {
            for (pid, frac) in &shoot_reqs {
                self.do_fire(*pid, *frac, false, &mut events, lag);
            }
            for pid in &alt_reqs {
                self.do_fire(*pid, 1.0, true, &mut events, lag);
            }
        }
        for pid in zoom_reqs {
            weapons::toggle_zoom(&mut self.players[pid as usize]);
        }

        self.sim_grenades(&mut events);
        self.bomb_logic(&mut events, cmds);
        self.check_elimination(&mut events);

        // Warmup instant respawn.
        if self.round.phase == Phase::Warmup {
            let ids: Vec<u8> = (0..self.players.len() as u8)
                .filter(|&i| self.players[i as usize].team.is_some() && !self.players[i as usize].alive)
                .collect();
            for id in ids {
                self.respawn(id);
                events.push(GameEvent::PlayerSpawned { pid: id });
            }
        }

        events
    }

    fn phase_transitions(&mut self, events: &mut Vec<GameEvent>) {
        let tick = self.tick;
        match self.round.phase {
            Phase::Warmup => {
                if !self.match_started {
                    let (t, ct) = self.team_counts();
                    if t > 0 && ct > 0 {
                        self.begin_match(events);
                    }
                }
            }
            Phase::Freeze => {
                if tick >= self.round.phase_end_tick {
                    self.round.phase = Phase::Live;
                    self.round.live_end_tick = tick + secs_ticks(ROUND_TIME_SECS);
                    self.round.buy_end_tick = tick + secs_ticks(BUY_TIME_SECS);
                }
            }
            Phase::Live => {
                let planted = matches!(self.round.bomb, BombState::Planted { .. });
                if !planted && tick >= self.round.live_end_tick {
                    self.end_round(Some(Team::CT), WinReason::Timeout, events);
                }
            }
            Phase::PostRound => {
                if tick >= self.round.phase_end_tick {
                    if self.round.match_over {
                        self.round.phase = Phase::MatchOver;
                        events.push(GameEvent::MatchOver { winner: self.match_winner() });
                    } else {
                        self.start_round(events);
                    }
                }
            }
            Phase::MatchOver => {}
        }
    }

    pub fn team_counts(&self) -> (usize, usize) {
        let mut t = 0;
        let mut ct = 0;
        for p in &self.players {
            match p.team {
                Some(Team::T) => t += 1,
                Some(Team::CT) => ct += 1,
                None => {}
            }
        }
        (t, ct)
    }

    fn match_winner(&self) -> Option<Team> {
        if self.round.score_t > self.round.score_ct {
            Some(Team::T)
        } else if self.round.score_ct > self.round.score_t {
            Some(Team::CT)
        } else {
            None
        }
    }

    /// Public hook for tests/admin commands: force-start the match.
    pub fn begin_match_pub(&mut self, events: &mut Vec<GameEvent>) {
        self.begin_match(events);
    }

    fn begin_match(&mut self, events: &mut Vec<GameEvent>) {
        self.match_started = true;
        self.round = RoundState::warmup();
        self.round.round_num = 0;
        for (_, p) in self.players.iter_mut().enumerate() {
            if p.team.is_some() {
                p.money = START_MONEY;
                p.kills = 0;
                p.deaths = 0;
                p.inv.reset_to_default(p.team.unwrap());
            }
        }
        self.start_round(events);
    }

    fn start_round(&mut self, events: &mut Vec<GameEvent>) {
        let tick = self.tick;
        self.round.round_num += 1;
        // Halftime: swap sides, reset economy & inventories.
        if self.round.round_num == ROUNDS_PER_HALF + 1 {
            for p in self.players.iter_mut() {
                if let Some(t) = p.team {
                    p.team = Some(t.other());
                    p.inv.reset_to_default(p.team.unwrap());
                }
            }
            std::mem::swap(&mut self.round.score_t, &mut self.round.score_ct);
            reset_economy(&mut self.round, &mut self.players);
        }

        self.round.phase = Phase::Freeze;
        self.round.phase_end_tick = tick + secs_ticks(FREEZE_TIME_SECS);
        self.round.bomb = BombState::Carried;
        self.round.winner = None;
        self.round.reason = None;
        self.round.planted_by = None;
        self.round.defused_by = None;
        self.grenades.clear();
        self.smokes.clear();

        // Respawn everyone; survivors keep inventory, dead get defaults.
        for id in 0..self.players.len() as u8 {
            let p = &mut self.players[id as usize];
            if p.team.is_none() {
                continue;
            }
            if !p.alive {
                p.inv.reset_to_default(p.team.unwrap());
            }
            p.armor = p.armor.min(MAX_ARMOR as i32);
            self.respawn(id);
        }

        // Give the bomb to a random T.
        let ts: Vec<u8> = self
            .players
            .iter()
            .filter(|p| p.team == Some(Team::T))
            .map(|p| p.id)
            .collect();
        if !ts.is_empty() {
            let pick = ts[(rand01(tick ^ 0xB0B) * ts.len() as f32) as usize % ts.len()];
            self.players[pick as usize].has_bomb = true;
            self.players[pick as usize].inv.c4 = true;
        }
        events.push(GameEvent::RoundStart { round: self.round.round_num });
    }

    fn end_round(&mut self, winner: Option<Team>, reason: WinReason, events: &mut Vec<GameEvent>) {
        if self.round.phase != Phase::Live {
            return;
        }
        let tick = self.tick;
        self.round.phase = Phase::PostRound;
        self.round.phase_end_tick = tick + secs_ticks(ROUND_RESTART_DELAY_SECS);
        self.round.winner = winner;
        self.round.reason = Some(reason);

        let defused_by = self.round.defused_by;
        let planter = self.round.planted_by;
        payout(&mut self.round, &mut self.players, winner, reason, defused_by, planter);

        // Match end conditions (MR12).
        let max_rounds = ROUNDS_PER_HALF * 2;
        if self.round.score_t >= WIN_ROUNDS_TO_WIN
            || self.round.score_ct >= WIN_ROUNDS_TO_WIN
            || self.round.round_num >= max_rounds
        {
            self.round.match_over = true;
        }
        events.push(GameEvent::RoundEnd { winner, reason });
    }

    pub fn respawn(&mut self, id: u8) {
        let p = &mut self.players[id as usize];
        let Some(team) = p.team else { return };
        let spawns = self.map.spawns_for(team);
        if spawns.is_empty() {
            return;
        }
        let spawn = &spawns[p.spawn_idx % spawns.len()];
        p.spawn_idx += 1;
        p.origin = spawn.pos + Vec3::new(0.0, 0.05, 0.0);
        p.velocity = Vec3::ZERO;
        p.yaw = spawn.yaw;
        p.pitch = 0.0;
        p.duck_amount = 0.0;
        p.ducking = false;
        p.on_ground = false;
        p.alive = true;
        p.health = 100;
        p.fire = crate::player::FireState::default();
        p.plant_progress = 0.0;
        p.defuse_progress = 0.0;
        p.blind_until_tick = 0;
        p.has_bomb = p.inv.c4;
        // Force a sane active slot.
        if matches!(p.inv.active, ActiveSlot::Grenade(_)) && p.inv.grenades.is_empty() {
            p.inv.active = if p.inv.primary.is_some() {
                ActiveSlot::Primary
            } else {
                ActiveSlot::Secondary
            };
        }
        if p.inv.active == ActiveSlot::C4 && !p.inv.c4 {
            p.inv.active = ActiveSlot::Secondary;
        }
    }

    // ------------------------------------------------------------------
    // Buying
    // ------------------------------------------------------------------

    fn try_buy(&mut self, pid: u8, item: BuyItem, events: &mut Vec<GameEvent>) {
        if !self.round.can_buy(self.tick) {
            return;
        }
        let (team, alive, pos, money) = {
            let p = &self.players[pid as usize];
            (p.team, p.alive, p.origin, p.money)
        };
        let Some(team) = team else { return };
        if !alive {
            return;
        }
        // Buy zone (anywhere during warmup).
        let zone = match team {
            Team::T => ZoneKind::BuyT,
            Team::CT => ZoneKind::BuyCT,
        };
        if self.round.phase != Phase::Warmup && !self.map.zone_of(pos, zone) {
            return;
        }
        let price = item.price();
        if money < price {
            return;
        }
        let ok = self.buy_apply(pid, item, team);
        if ok {
            self.players[pid as usize].money -= price;
            let _ = events;
        }
    }

    fn buy_apply(&mut self, pid: u8, item: BuyItem, team: Team) -> bool {
        use BuyItem::*;
        let p = &mut self.players[pid as usize];
        match item {
            Deagle => buy_replace(&mut p.inv, false, WeaponId::Deagle),
            Ak47 => team == Team::T && buy_replace(&mut p.inv, true, WeaponId::Ak47),
            M4a1s => team == Team::CT && buy_replace(&mut p.inv, true, WeaponId::M4a1s),
            Awp => buy_replace(&mut p.inv, true, WeaponId::Awp),
            Kevlar => {
                if p.armor >= 100 {
                    return false;
                }
                p.armor = 100;
                true
            }
            KevlarHelmet => {
                if p.armor >= 100 && p.helmet {
                    return false;
                }
                p.armor = 100;
                p.helmet = true;
                true
            }
            DefuseKit => team == Team::CT && !p.inv.defuse_kit && {
                p.inv.defuse_kit = true;
                true
            },
            He | Flash | Smoke => {
                let id = match item {
                    He => WeaponId::He,
                    Flash => WeaponId::Flash,
                    _ => WeaponId::Smoke,
                };
                let count_of = p.inv.grenades.iter().filter(|g| g.id == id).count();
                let limit = if id == WeaponId::Flash { MAX_FLASHES as usize } else { 1 };
                if count_of >= limit || p.inv.grenades.len() >= 4 {
                    return false;
                }
                p.inv.grenades.push(WeaponInst::new(id));
                true
            }
        }
    }

    // ------------------------------------------------------------------
    // Firing
    // ------------------------------------------------------------------

    fn do_fire(
        &mut self,
        pid: u8,
        frac: f32,
        heavy: bool,
        events: &mut Vec<GameEvent>,
        lag: Option<&crate::lagcomp::LagComp>,
    ) {
        let tick = self.tick;
        let p = &mut self.players[pid as usize];
        if !p.alive {
            return;
        }
        // Grenade throw?
        if let ActiveSlot::Grenade(_) = p.inv.active {
            if let Some(inst) = p.inv.active_inst() {
                let kind = match inst.id {
                    WeaponId::He => NadeKind::He,
                    WeaponId::Flash => NadeKind::Flash,
                    _ => NadeKind::Smoke,
                };
                if tick >= p.fire.next_fire_tick && tick >= p.fire.deploy_end_tick {
                    self.throw_grenade(pid, kind, events);
                }
                return;
            }
        }
        if tick < p.fire.next_fire_tick || tick < p.fire.reload_end_tick || tick < p.fire.deploy_end_tick {
            return;
        }
        let vel = p.velocity;
        if let Some(mut shot) = weapons::fire(p, tick, heavy) {
            // Sub-tick: back-extrapolate the origin to the moment of the shot.
            shot.origin -= vel * DT * (1.0 - frac.clamp(0.0, 1.0));
            events.push(GameEvent::ShotFired { pid, weapon: shot.weapon, origin: shot.origin, dir: shot.dir });
            self.resolve_shot(shot, events, lag);
        }
    }

    fn throw_grenade(&mut self, pid: u8, kind: NadeKind, events: &mut Vec<GameEvent>) {
        let tick = self.tick;
        let p = &mut self.players[pid as usize];
        let ActiveSlot::Grenade(idx) = p.inv.active else { return };
        if idx >= p.inv.grenades.len() {
            return;
        }
        p.inv.grenades.remove(idx);
        p.fire.next_fire_tick = tick + (def_cycle(WeaponId::He) * 128.0) as u64;
        let dir = angle_vectors(p.pitch, p.yaw);
        let pos = p.eye_pos() + dir * 16.0 - Vec3::new(0.0, 4.0, 0.0);
        let vel = dir * GRENADE_THROW_SPEED + p.velocity * 0.3 + Vec3::Y * 100.0;
        let e = self.next_entity;
        self.next_entity += 1;
        self.grenades.push(Grenade::new(e, pid, kind, pos, vel, 128.0));
        events.push(GameEvent::GrenadeThrown { pid, kind });
        // Auto-switch when out of grenades.
        if p.inv.grenades.is_empty() {
            let target = if p.inv.primary.is_some() {
                ActiveSlot::Primary
            } else {
                ActiveSlot::Secondary
            };
            weapons::switch_weapon(p, tick, target);
        } else {
            p.inv.active = ActiveSlot::Grenade(idx.min(p.inv.grenades.len() - 1));
        }
    }

    /// Hit-scan resolution: nearest of wall vs lag-compensated player hitboxes.
    fn resolve_shot(
        &mut self,
        shot: crate::weapons::Shot,
        events: &mut Vec<GameEvent>,
        lag: Option<&crate::lagcomp::LagComp>,
    ) {
        let max_dist = if shot.weapon == WeaponId::Knife { 48.0 } else { 8192.0 };
        let wall = crate::collision::ray_cast(self.map.solids(), shot.origin, shot.dir, max_dist);
        let wall_t = wall.map_or(max_dist, |(t, _, _)| t);

        let target_tick = lag.and_then(|l| l.rewind_ticks.get(&shot.shooter).copied());
        let mut best: Option<(f32, u8, HitGroup)> = None;
        for p in &self.players {
            if !p.alive || p.id == shot.shooter {
                continue;
            }
            let hit = match (lag, target_tick) {
                (Some(l), Some(tick)) => {
                    if let Some(entry) = l.history.entry_at(p.id, tick) {
                        let mut temp = p.clone();
                        temp.origin = entry.origin;
                        temp.yaw = entry.yaw;
                        temp.duck_amount = entry.duck_amount;
                        ray_player(&temp, shot.origin, shot.dir, wall_t.min(max_dist))
                    } else {
                        ray_player(p, shot.origin, shot.dir, wall_t.min(max_dist))
                    }
                }
                _ => ray_player(p, shot.origin, shot.dir, wall_t.min(max_dist)),
            };
            if let Some((t, group)) = hit {
                if best.map_or(true, |(bt, _, _)| t < bt) {
                    best = Some((t, p.id, group));
                }
            }
        }

        if let Some((t, vid, group)) = best {
            if shot.weapon == WeaponId::Knife {
                let dmg = if shot.heavy { 65.0 } else { 40.0 };
                // backstab: victim facing the same direction as the knife
                let victim = &self.players[vid as usize];
                let vf = crate::math::forward_flat(victim.yaw);
                let back = vf.dot(shot.dir) > 0.5;
                let dmg = if back { dmg * 3.0 } else { dmg };
                self.apply_damage(vid, Some(shot.shooter), dmg, group, shot.weapon, events);
            } else {
                let d = weapons::def(shot.weapon);
                let dist = t;
                let falloff = d.range_mod.powf(dist / 500.0);
                let dmg = d.damage * falloff;
                self.apply_damage(vid, Some(shot.shooter), dmg, group, shot.weapon, events);
                let pos = shot.origin + shot.dir * t;
                events.push(GameEvent::BulletImpact { pos, normal: -shot.dir });
            }
        } else if let Some((t, normal, _)) = wall {
            if t <= wall_t {
                let pos = shot.origin + shot.dir * t;
                if shot.weapon != WeaponId::Knife {
                    events.push(GameEvent::BulletImpact { pos, normal });
                }
            }
        }
    }

    pub fn apply_damage(
        &mut self,
        victim: u8,
        attacker: Option<u8>,
        mut dmg: f32,
        group: HitGroup,
        weapon: WeaponId,
        events: &mut Vec<GameEvent>,
    ) {
        let vp = &self.players[victim as usize];
        if !vp.alive {
            return;
        }
        // Friendly fire policy.
        if let Some(a) = attacker {
            if a != victim {
                if let (Some(at), Some(vt)) = (self.players[a as usize].team, vp.team) {
                    if at == vt && !self.cfg.friendly_fire {
                        return;
                    }
                }
            }
        }
        let pen = weapons::def(weapon).armor_pen;
        let armored = group != HitGroup::Legs
            && vp.armor > 0
            && (group != HitGroup::Head || vp.helmet);
        if armored && dmg > 0.0 {
            let nd = dmg * pen;
            let loss = ((dmg - nd) * 0.5).min(vp.armor as f32);
            let p = &mut self.players[victim as usize];
            p.armor -= loss.ceil() as i32;
            dmg = nd;
        }
        {
            let p = &mut self.players[victim as usize];
            p.health -= dmg.round() as i32;
            if p.health > 0 {
                // Tagging: getting hit slows you down (CS mechanic).
                p.velocity.x *= 0.65;
                p.velocity.z *= 0.65;
                p.fire.punch_pitch += if armored { 1.2 } else { 2.5 };
            }
        }
        events.push(GameEvent::PlayerHurt {
            pid: victim,
            attacker,
            dmg: dmg.round(),
            health: self.players[victim as usize].health.max(0),
            hitgroup: group,
        });
        if self.players[victim as usize].health <= 0 {
            self.kill_player(victim, attacker, weapon, group == HitGroup::Head, events);
        }
    }

    pub fn kill_player(
        &mut self,
        victim: u8,
        attacker: Option<u8>,
        weapon: WeaponId,
        headshot: bool,
        events: &mut Vec<GameEvent>,
    ) {
        let pos = self.players[victim as usize].origin;
        {
            let p = &mut self.players[victim as usize];
            p.alive = false;
            p.health = 0;
            p.deaths += 1;
            p.plant_progress = 0.0;
            p.defuse_progress = 0.0;
            // Inventory resets next round (survivors keep theirs).
        }
        if let Some(a) = attacker {
            if a != victim {
                let (ateam, vteam) = {
                    let vp = &self.players[victim as usize];
                    (self.players[a as usize].team, vp.team)
                };
                let friendly = ateam.is_some() && ateam == vteam;
                let award = weapons::def(weapon).kill_award;
                let ap = &mut self.players[a as usize];
                if friendly {
                    ap.money = ap.money.saturating_sub(TEAM_KILL_PENALTY);
                } else {
                    ap.kills += 1;
                    ap.money = (ap.money + award).min(MAX_MONEY);
                }
            }
        }
        // Drop the bomb.
        if self.players[victim as usize].has_bomb {
            self.players[victim as usize].has_bomb = false;
            self.players[victim as usize].inv.c4 = false;
            self.round.bomb = BombState::Dropped { pos };
            events.push(GameEvent::BombDropped { pos });
        }
        events.push(GameEvent::PlayerDied { pid: victim, attacker, weapon, headshot });
    }

    // ------------------------------------------------------------------
    // Grenades / bomb / rounds
    // ------------------------------------------------------------------

    fn sim_grenades(&mut self, events: &mut Vec<GameEvent>) {
        let tick = self.tick;
        // Step physics outside the self-borrow (map + grenades are disjoint).
        let mut nades = std::mem::take(&mut self.grenades);
        for g in nades.iter_mut() {
            if let Some(ev) = g.step(&self.map, DT) {
                events.push(ev);
            }
        }
        self.grenades = nades;
        // Detonations.
        let mut done: Vec<usize> = Vec::new();
        for (i, g) in self.grenades.iter().enumerate() {
            let detonate = g.fuse_ticks == 0 || (g.resting && g.kind == NadeKind::Smoke);
            if detonate {
                done.push(i);
            }
        }
        for i in done.into_iter().rev() {
            let g = self.grenades.remove(i);
            events.push(GameEvent::GrenadeDetonated { pos: g.pos, kind: g.kind });
            match g.kind {
                NadeKind::He => self.explode_he(g.pos, g.owner, events),
                NadeKind::Flash => self.explode_flash(g.pos, events),
                NadeKind::Smoke => {
                    let t = tick;
                    self.smokes.push(SmokeCloud {
                        pos: g.pos,
                        spawn_tick: t,
                        expire_tick: t + secs_ticks(SMOKE_DURATION_SECS),
                    });
                }
            }
        }
        self.smokes.retain(|s| tick < s.expire_tick);
    }

    fn explode_he(&mut self, pos: Vec3, owner: u8, events: &mut Vec<GameEvent>) {
        let ids: Vec<u8> = (0..self.players.len() as u8).collect();
        for pid in ids {
            let p = &self.players[pid as usize];
            if !p.alive {
                continue;
            }
            let center = p.hull_center();
            let dist = center.distance(pos);
            if dist > HE_RADIUS {
                continue;
            }
            // LOS check from the grenade to the player's center.
            if crate::collision::segment_blocked(self.map.solids(), pos, center) {
                continue;
            }
            let dmg = HE_MAX_DAMAGE * (1.0 - dist / HE_RADIUS);
            let attacker = if pid == owner { None } else { Some(owner) };
            self.apply_damage(pid, attacker, dmg, HitGroup::Chest, WeaponId::He, events);
        }
    }

    fn explode_flash(&mut self, pos: Vec3, events: &mut Vec<GameEvent>) {
        let ids: Vec<u8> = (0..self.players.len() as u8).collect();
        for pid in ids {
            let p = &self.players[pid as usize];
            if !p.alive {
                continue;
            }
            let eye = p.eye_pos();
            let dist = eye.distance(pos);
            if dist > FLASH_RADIUS {
                continue;
            }
            if crate::collision::segment_blocked(self.map.solids(), pos, eye) {
                continue;
            }
            if crate::grenades::smoke_blocks(&self.smokes, self.tick, pos, eye) {
                continue;
            }
            let to_flash = (pos - eye).normalize_or_zero();
            let facing = crate::math::angle_vectors(p.pitch, p.yaw).dot(to_flash);
            // Facing the flash: full blind; looking away: nothing.
            if facing < 0.0 {
                continue;
            }
            let angle_factor = facing * facing;
            let dist_factor = (1.0 - dist / FLASH_RADIUS).clamp(0.0, 1.0);
            let secs = FLASH_MAX_BLIND_SECS * angle_factor * (0.35 + 0.65 * dist_factor);
            if secs < 0.15 {
                continue;
            }
            let p = &mut self.players[pid as usize];
            let until = self.tick + secs_ticks(secs);
            if until > p.blind_until_tick {
                p.blind_until_tick = until;
                p.blind_fade_ticks = secs_ticks(0.9);
            }
            events.push(GameEvent::Blind { pid, secs });
        }
    }

    fn bomb_logic(&mut self, events: &mut Vec<GameEvent>, cmds: &[(u8, PlayerCmd)]) {
        let tick = self.tick;
        match self.round.bomb {
            BombState::Carried => {
                if self.round.phase != Phase::Live {
                    return;
                }
                // Planting: hold E in a site on the ground.
                for (pid, cmd) in cmds {
                    let p = &mut self.players[*pid as usize];
                    if !p.alive || !p.has_bomb || p.team != Some(Team::T) {
                        continue;
                    }
                    let in_site =
                        self.map.zone_of(p.origin, ZoneKind::SiteA) || self.map.zone_of(p.origin, ZoneKind::SiteB);
                    let trying = cmd.buttons & btn::USE != 0
                        && p.on_ground
                        && in_site
                        && p.horizontal_speed() < PLANT_MAX_SPEED;
                    if trying {
                        p.plant_progress += DT;
                        if p.plant_progress >= PLANT_TIME_SECS {
                            let pos = p.origin;
                            p.has_bomb = false;
                            p.inv.c4 = false;
                            p.plant_progress = 0.0;
                            self.round.bomb = BombState::Planted {
                                pos,
                                explode_tick: tick + secs_ticks(BOMB_TIME_SECS),
                                planted_by: *pid,
                            };
                            self.round.planted_by = Some(*pid);
                            events.push(GameEvent::BombPlanted { pid: *pid, pos });
                        }
                    } else {
                        p.plant_progress = 0.0;
                    }
                }
                // Pickup dropped bomb.
                if let BombState::Dropped { pos } = self.round.bomb {
                    for p in &mut self.players {
                        if p.alive && p.team == Some(Team::T) && p.origin.distance(pos) < 48.0 {
                            p.has_bomb = true;
                            p.inv.c4 = true;
                            self.round.bomb = BombState::Carried;
                            events.push(GameEvent::BombPickedUp { pid: p.id });
                            break;
                        }
                    }
                }
            }
            BombState::Planted { pos, explode_tick, .. } => {
                if tick >= explode_tick {
                    events.push(GameEvent::BombExploded { pos });
                    // Damage everyone nearby.
                    let ids: Vec<u8> = (0..self.players.len() as u8).collect();
                    for pid in ids {
                        let p = &self.players[pid as usize];
                        if !p.alive {
                            continue;
                        }
                        let dist = p.hull_center().distance(pos);
                        if dist < BOMB_RADIUS {
                            let dmg = BOMB_MAX_DAMAGE * (1.0 - dist / BOMB_RADIUS);
                            self.apply_damage(pid, None, dmg, HitGroup::Chest, WeaponId::C4, events);
                        }
                    }
                    self.end_round(Some(Team::T), WinReason::BombExploded, events);
                    return;
                }
                if self.round.phase != Phase::Live {
                    return;
                }
                // Defusing: hold E near the bomb.
                for (pid, cmd) in cmds {
                    let p = &mut self.players[*pid as usize];
                    if !p.alive || p.team != Some(Team::CT) {
                        continue;
                    }
                    let trying = cmd.buttons & btn::USE != 0
                        && p.on_ground
                        && p.origin.distance(pos) < DEFUSE_RANGE
                        && p.horizontal_speed() < 20.0;
                    if trying {
                        let need = if p.inv.defuse_kit { DEFUSE_TIME_KIT_SECS } else { DEFUSE_TIME_SECS };
                        p.defuse_progress += DT;
                        if p.defuse_progress >= need {
                            p.defuse_progress = 0.0;
                            self.round.bomb = BombState::Defused { pos };
                            self.round.defused_by = Some(*pid);
                            events.push(GameEvent::BombDefused { pid: *pid });
                            self.end_round(Some(Team::CT), WinReason::BombDefused, events);
                            return;
                        }
                    } else {
                        p.defuse_progress = 0.0;
                    }
                }
            }
            BombState::Dropped { .. } | BombState::Defused { .. } => {}
        }
    }

    fn check_elimination(&mut self, events: &mut Vec<GameEvent>) {
        if self.round.phase != Phase::Live {
            return;
        }
        let (mut at, mut act) = (0, 0);
        for p in &self.players {
            if !p.alive {
                continue;
            }
            match p.team {
                Some(Team::T) => at += 1,
                Some(Team::CT) => act += 1,
                None => {}
            }
        }
        let planted = matches!(self.round.bomb, BombState::Planted { .. });
        if act == 0 && (at > 0 || planted) {
            self.end_round(Some(Team::T), WinReason::Elimination, events);
        } else if at == 0 && !planted {
            self.end_round(Some(Team::CT), WinReason::Elimination, events);
        }
    }

    /// Server administrative: force-restart into warmup.
    pub fn restart_match(&mut self) {
        self.match_started = false;
        self.round = RoundState::warmup();
        self.grenades.clear();
        self.smokes.clear();
        for p in &mut self.players {
            if p.team.is_some() {
                p.alive = false;
            }
        }
    }
}

fn secs_ticks(secs: f32) -> u64 {
    (secs * DEFAULT_TICK_RATE as f32) as u64
}

fn def_cycle(id: WeaponId) -> f32 {
    weapons::def(id).cycle_secs
}

fn buy_replace(inv: &mut crate::player::Inventory, primary: bool, id: WeaponId) -> bool {
    if primary {
        if let Some(cur) = &inv.primary {
            if cur.id == id && cur.mag == weapons::def(id).mag && cur.reserve == weapons::def(id).reserve {
                return false; // already full
            }
        }
        inv.primary = Some(WeaponInst::new(id));
    } else {
        if let Some(cur) = &inv.secondary {
            if cur.id == id && cur.mag == weapons::def(id).mag && cur.reserve == weapons::def(id).reserve {
                return false;
            }
        }
        inv.secondary = Some(WeaponInst::new(id));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{btn, CmdEvent};

    fn world_with_one_t() -> GameWorld {
        let mut w = GameWorld::new(crate::map::default_map(), GameConfig::default());
        w.join(0, "tester");
        w.set_team(0, Some(Team::T));
        // a CT so the round doesn't end by elimination instantly
        w.join(1, "ct");
        w.set_team(1, Some(Team::CT));
        // start the match so the player actually spawns
        let mut ev = Vec::new();
        w.begin_match_pub(&mut ev);
        // burn through freeze time
        for _ in 0..secs_ticks(FREEZE_TIME_SECS) + 1 {
            w.step_lag(
                &[(0, PlayerCmd::empty(w.tick + 1)), (1, PlayerCmd::empty(w.tick + 1))],
                None,
            );
        }
        w
    }

    #[test]
    fn reload_refills_mag() {
        let mut w = world_with_one_t();
        // drain the pistol to 3 rounds (T default: Glock-18)
        let pistol = WeaponId::Glock;
        {
            let inst = w.players[0].inv.active_inst_mut().unwrap();
            inst.mag = 3;
        }
        assert_eq!(w.players[0].inv.active_inst().unwrap().mag, 3);
        // hold R for the reload duration + a bit
        let total = secs_ticks(crate::weapons::def(pistol).reload_secs) + 64;
        for i in 0..total {
            let mut cmd = PlayerCmd::empty(w.tick + 1);
            cmd.buttons = btn::RELOAD;
            w.step_lag(&[(0, cmd)], None);
        }
        let inst = w.players[0].inv.active_inst().unwrap();
        assert_eq!(inst.mag, crate::weapons::def(pistol).mag, "mag must be full after reload");
        assert!(inst.reserve < crate::weapons::def(pistol).reserve, "reserve must be consumed");
    }

    #[test]
    fn buy_desagle_in_warmup() {
        let mut w = world_with_one_t();
        assert_eq!(w.players[0].money, START_MONEY);
        let cmd = PlayerCmd {
            tick: w.tick + 1,
            buttons: 0,
            yaw: 0.0,
            pitch: 0.0,
            events: vec![CmdEvent::Buy { item: crate::round::BuyItem::Deagle }],
        };
        w.step_lag(&[(0, cmd)], None);
        assert!(matches!(w.players[0].inv.secondary.as_ref().map(|s| s.id), Some(WeaponId::Deagle)));
        assert_eq!(w.players[0].money, START_MONEY - PRICE_DEAGLE);
    }
}
