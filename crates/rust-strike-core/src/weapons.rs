//! Weapon definitions with CS2 values, firing model (spray patterns, recoil
//! punch, inaccuracy), reload and the pure per-player fire functions used by
//! both server (authoritative) and client (prediction).

use crate::consts::*;
use crate::map::Team;
use crate::math::{angle_vectors, rand_normal, rand01};
use crate::player::{PlayerState, ActiveSlot};
use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeaponId {
    Knife,
    Glock,
    UspS,
    Deagle,
    Ak47,
    M4a1s,
    Awp,
    He,
    Flash,
    Smoke,
    C4,
}

impl WeaponId {
    pub fn def(&self) -> WeaponDef {
        def(*self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponKind {
    Knife,
    Pistol,
    Rifle,
    Sniper,
    Grenade,
    Bomb,
}

impl WeaponKind {
    pub fn is_gun(self) -> bool {
        matches!(self, WeaponKind::Pistol | WeaponKind::Rifle | WeaponKind::Sniper)
    }
}

#[derive(Debug, Clone)]
pub struct WeaponDef {
    pub id: WeaponId,
    pub name: &'static str,
    pub kind: WeaponKind,
    pub price: u32,
    pub kill_award: u32,
    pub damage: f32,
    pub armor_pen: f32,
    /// Damage multiplied by range_mod^(distance/500u).
    pub range_mod: f32,
    /// Seconds between shots.
    pub cycle_secs: f32,
    pub reload_secs: f32,
    pub deploy_secs: f32,
    pub mag: u16,
    pub reserve: u16,
    pub move_speed: f32,
    /// Cone inaccuracy (degrees).
    pub spread_stand: f32,
    pub spread_move: f32,
    pub spread_air: f32,
    pub spread_fire_per_shot: f32,
    pub spread_fire_max: f32,
    pub spread_duck_scale: f32,
    /// Recoil pattern params (degrees).
    pub recoil_pitch: f32,
    pub recoil_yaw_amp: f32,
    pub pattern_len: u32,
    /// Punch decay rate (1/s).
    pub recovery_rate: f32,
    /// Spray index reset time (s).
    pub spray_reset: f32,
    pub scoped: bool,
    pub unscoped_spread: f32,
    pub auto: bool,
}

const fn w(id: WeaponId, name: &'static str, kind: WeaponKind) -> WeaponDefBuilder {
    WeaponDefBuilder { def: WeaponDef { id, name, kind, ..base() } }
}

struct WeaponDefBuilder {
    def: WeaponDef,
}

macro_rules! set {
    ($b:expr, $($f:ident : $v:expr),+ $(,)?) => {{
        let mut b = $b;
        $(b.def.$f = $v;)+
        b
    }};
}

impl WeaponDefBuilder {
    fn build(self) -> WeaponDef {
        self.def
    }
}

const fn base() -> WeaponDef {
    WeaponDef {
        id: WeaponId::Knife,
        name: "",
        kind: WeaponKind::Pistol,
        price: 0,
        kill_award: 300,
        damage: 0.0,
        armor_pen: 0.5,
        range_mod: 1.0,
        cycle_secs: 0.2,
        reload_secs: 2.0,
        deploy_secs: 0.7,
        mag: 0,
        reserve: 0,
        move_speed: 240.0,
        spread_stand: 0.3,
        spread_move: 1.5,
        spread_air: 5.0,
        spread_fire_per_shot: 0.25,
        spread_fire_max: 1.5,
        spread_duck_scale: 0.4,
        recoil_pitch: 1.2,
        recoil_yaw_amp: 0.4,
        pattern_len: 10,
        recovery_rate: 6.0,
        spray_reset: 0.45,
        scoped: false,
        unscoped_spread: 4.0,
        auto: false,
    }
}

/// CS2 weapon data (official values where public; spreads/recoil are tuned
/// approximations of the CS2 feel since Valve's exact tables are internal).
pub fn def(id: WeaponId) -> WeaponDef {
    match id {
        WeaponId::Knife => set!(w(id, "Knife", WeaponKind::Knife),
            damage: 40.0, armor_pen: 0.85, cycle_secs: 0.4, move_speed: 250.0,
            kill_award: 1500, spread_stand: 0.0, spread_move: 0.0, spread_air: 0.0,
            spread_fire_per_shot: 0.0, spread_fire_max: 0.0,
        ).build(),
        WeaponId::Glock => set!(w(id, "Glock-18", WeaponKind::Pistol),
            price: 200, damage: 30.0, armor_pen: 0.47, range_mod: 0.75,
            cycle_secs: 0.15, reload_secs: 2.3, mag: 20, reserve: 120,
            spread_stand: 0.4, spread_move: 1.6, spread_air: 5.0,
            spread_fire_per_shot: 0.3, spread_fire_max: 1.6, recoil_pitch: 1.1,
        ).build(),
        WeaponId::UspS => set!(w(id, "USP-S", WeaponKind::Pistol),
            price: 200, damage: 35.0, armor_pen: 0.505, range_mod: 0.79,
            cycle_secs: 0.1705, reload_secs: 2.2, mag: 12, reserve: 24,
            spread_stand: 0.25, spread_move: 1.4, spread_air: 5.0,
            spread_fire_per_shot: 0.24, spread_fire_max: 1.4, recoil_pitch: 1.0,
        ).build(),
        WeaponId::Deagle => set!(w(id, "Desert Eagle", WeaponKind::Pistol),
            price: PRICE_DEAGLE, damage: 53.0, armor_pen: 0.932, range_mod: 0.81,
            cycle_secs: 0.2247, reload_secs: 2.2, mag: 7, reserve: 35,
            move_speed: 230.0, spread_stand: 0.3, spread_move: 2.0, spread_air: 6.0,
            spread_fire_per_shot: 0.75, spread_fire_max: 3.0, recoil_pitch: 3.5,
            recovery_rate: 4.0, spray_reset: 0.6,
        ).build(),
        WeaponId::Ak47 => set!(w(id, "AK-47", WeaponKind::Rifle),
            price: PRICE_AK47, damage: 36.0, armor_pen: 0.775, range_mod: 0.98,
            cycle_secs: 0.1, reload_secs: 2.43, deploy_secs: 0.95, mag: 30, reserve: 90,
            move_speed: 215.0, spread_stand: 0.11, spread_move: 3.5, spread_air: 6.5,
            spread_fire_per_shot: 0.19, spread_fire_max: 1.6, recoil_pitch: 2.0,
            recoil_yaw_amp: 0.9, pattern_len: 30, auto: true,
        ).build(),
        WeaponId::M4a1s => set!(w(id, "M4A1-S", WeaponKind::Rifle),
            price: PRICE_M4A1S, damage: 38.0, armor_pen: 0.70, range_mod: 0.99,
            cycle_secs: 0.1, reload_secs: 3.1, deploy_secs: 0.95, mag: 25, reserve: 100,
            move_speed: 225.0, spread_stand: 0.10, spread_move: 3.2, spread_air: 6.0,
            spread_fire_per_shot: 0.16, spread_fire_max: 1.4, recoil_pitch: 1.7,
            recoil_yaw_amp: 0.7, pattern_len: 30, auto: true,
        ).build(),
        WeaponId::Awp => set!(w(id, "AWP", WeaponKind::Sniper),
            price: PRICE_AWP, damage: 115.0, armor_pen: 0.975, range_mod: 0.99,
            cycle_secs: 1.45, reload_secs: 3.7, deploy_secs: 1.1, mag: 10, reserve: 30,
            move_speed: 200.0, kill_award: 100, spread_stand: 0.03, spread_move: 1.2,
            spread_air: 8.0, spread_fire_per_shot: 0.2, spread_fire_max: 0.6,
            recoil_pitch: 3.0, scoped: true, unscoped_spread: 4.5,
        ).build(),
        WeaponId::He => set!(w(id, "HE Grenade", WeaponKind::Grenade),
            price: PRICE_HE, cycle_secs: 1.0, move_speed: 245.0,
        ).build(),
        WeaponId::Flash => set!(w(id, "Flashbang", WeaponKind::Grenade),
            price: PRICE_FLASH, cycle_secs: 1.0, move_speed: 245.0,
        ).build(),
        WeaponId::Smoke => set!(w(id, "Smoke Grenade", WeaponKind::Grenade),
            price: PRICE_SMOKE, cycle_secs: 1.0, move_speed: 245.0,
        ).build(),
        WeaponId::C4 => set!(w(id, "C4", WeaponKind::Bomb),
            move_speed: 250.0,
        ).build(),
    }
}

/// Deterministic spray pattern for a weapon: (pitch_up_deg, yaw_deg) per shot.
pub fn pattern(id: WeaponId) -> Vec<(f32, f32)> {
    use std::sync::LazyLock;
    static PATTERNS: LazyLock<std::collections::HashMap<WeaponId, Vec<(f32, f32)>>> =
        LazyLock::new(|| {
            let mut m = std::collections::HashMap::new();
            for id in [WeaponId::Glock, WeaponId::UspS, WeaponId::Deagle, WeaponId::Ak47, WeaponId::M4a1s, WeaponId::Awp] {
                let d = def(id);
                let mut v = Vec::with_capacity(d.pattern_len as usize);
                let seed = (id as usize as u64).wrapping_mul(0x5DEECE66D);
                for i in 0..d.pattern_len {
                    let i_f = i as f32;
                    // vertical ramp: soft first shots, strong middle, settle
                    let ramp = if i < 2 {
                        0.35 + 0.35 * i_f
                    } else if i < 10 {
                        1.0 + 0.06 * (i_f - 2.0)
                    } else {
                        0.85
                    };
                    let pitch = d.recoil_pitch * ramp;
                    // horizontal sway: sinusoid + deterministic jitter
                    let phase = rand01(seed ^ (i as u64 * 2654435761));
                    let sway = (i_f * 0.55 + phase * 1.5).sin();
                    let jitter = (rand01(seed ^ (i as u64 * 40503)) - 0.5) * 0.8;
                    let yaw = d.recoil_yaw_amp * (sway + jitter);
                    v.push((pitch, yaw));
                }
                m.insert(id, v);
            }
            m
        });
    PATTERNS.get(&id).cloned().unwrap_or_default()
}

#[derive(Debug, Clone, Copy)]
pub struct WeaponInst {
    pub id: WeaponId,
    pub mag: u16,
    pub reserve: u16,
}

/// Bullet pass-through model for thin cover (crate / sheet metal). A shot
/// spends `penetration` units on a brush scaled by its thickness and hardness
/// (`BrushKind::pen_resist`); what remains carries `damage_mult^walls` of the
/// damage onward. Heavy rounds (rifles, Deagle) punch through where pistols
/// and the AWP (heavy but low velocity vs plate) struggle.
#[derive(Debug, Clone, Copy)]
pub struct Penetration {
    /// Total budget in "units of material resistance".
    pub penetration: f32,
    /// Per-wall damage multiplier applied after surviving the pass.
    pub damage_mult: f32,
}

/// Knife and grenades never penetrate.
pub const NO_PEN: Penetration = Penetration { penetration: 0.0, damage_mult: 0.0 };

pub fn pen(id: WeaponId) -> Penetration {
    match id {
        WeaponId::Ak47 => Penetration { penetration: 30.0, damage_mult: 0.72 },
        WeaponId::M4a1s => Penetration { penetration: 28.0, damage_mult: 0.70 },
        WeaponId::Deagle => Penetration { penetration: 26.0, damage_mult: 0.75 },
        WeaponId::Glock => Penetration { penetration: 18.0, damage_mult: 0.62 },
        WeaponId::UspS => Penetration { penetration: 16.0, damage_mult: 0.60 },
        WeaponId::Awp => Penetration { penetration: 22.0, damage_mult: 0.80 },
        _ => NO_PEN,
    }
}

impl WeaponInst {
    pub fn new(id: WeaponId) -> WeaponInst {
        let d = def(id);
        WeaponInst { id, mag: d.mag, reserve: d.reserve }
    }
}

/// A resolved shot (server applies it to targets; client uses it for
/// prediction of punch/ammo and effects).
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub shooter: u8,
    pub origin: Vec3,
    pub dir: Vec3,
    pub weapon: WeaponId,
    pub dist_m: f32, // not used; range computed from wall trace
    /// Knife heavy (stab) attack.
    pub heavy: bool,
}

fn total_inaccuracy(p: &PlayerState, d: &WeaponDef) -> f32 {
    let mut s = if d.scoped && p.fire.zoom == 0 {
        d.unscoped_spread
    } else {
        d.spread_stand
    };
    let speed = p.horizontal_speed();
    let maxs = d.move_speed;
    s += d.spread_move * (speed / maxs).min(1.0);
    if !p.on_ground {
        s += d.spread_air;
    }
    if p.duck_amount > 0.5 {
        s *= d.spread_duck_scale;
    }
    s + p.fire.inaccuracy_fire
}

/// Attempt to fire the active weapon. Mutates fire state / ammo. Returns the
/// shot for the caller to resolve against targets (server) or for prediction.
pub fn fire(p: &mut PlayerState, tick: u64, heavy: bool) -> Option<Shot> {
    let d_eff = def(p.inv.active_id());
    if tick < p.fire.reload_end_tick || tick < p.fire.deploy_end_tick || tick < p.fire.next_fire_tick {
        return None;
    }
    match d_eff.kind {
        WeaponKind::Grenade | WeaponKind::Bomb => None, // handled by world (throws/plant)
        WeaponKind::Knife => {
            p.fire.next_fire_tick = tick + (if heavy { 1.0 } else { d_eff.cycle_secs } * crate::consts::DEFAULT_TICK_RATE as f32) as u64;
            p.fire.last_fire_tick = tick;
            let f = forward_angles(p);
            Some(Shot { shooter: p.id, origin: p.eye_pos(), dir: f, weapon: WeaponId::Knife, dist_m: 0.0, heavy })
        }
        _ => {
            let defw = def(p.inv.active_id());
            if !defw.kind.is_gun() {
                return None;
            }
            let shooter = p.id;
            let origin = p.eye_pos();
            let inacc = total_inaccuracy(p, &defw);
            let inst = p.inv.active_inst_mut()?;
            if inst.mag == 0 {
                return None;
            }
            inst.mag -= 1;
            p.fire.next_fire_tick = tick + (defw.cycle_secs * crate::consts::DEFAULT_TICK_RATE as f32) as u64;
            // spray index reset
            let reset_ticks = (defw.spray_reset * crate::consts::DEFAULT_TICK_RATE as f32) as u64;
            if tick.saturating_sub(p.fire.last_fire_tick) > reset_ticks {
                p.fire.spray_index = 0;
                p.fire.inaccuracy_fire = 0.0;
            }
            let idx = p.fire.spray_index as usize;
            p.fire.last_fire_tick = tick;
            // recoil punch from pattern
            let pat = pattern(inst.id);
            let (pp, py) = pat.get(idx % pat.len().max(1)).copied().unwrap_or((defw.recoil_pitch, 0.0));
            p.fire.punch_pitch += pp;
            p.fire.punch_yaw += py;
            p.fire.spray_index += 1;
            p.fire.inaccuracy_fire = (p.fire.inaccuracy_fire + defw.spread_fire_per_shot).min(defw.spread_fire_max);

            // spread cone (deterministic per tick+player)
            let seed = tick.wrapping_mul(0x9E3779B9).wrapping_add(shooter as u64 * 0x85EBCA77);
            let sp = rand_normal(seed) * inacc;
            let sy = rand_normal(seed ^ 0xABCD) * inacc;
            let dir = angle_vectors(
                crate::math::clamp_pitch(p.pitch + p.fire.punch_pitch + sp),
                crate::math::normalize_angle(p.yaw + p.fire.punch_yaw + sy),
            );
            Some(Shot { shooter, origin, dir, weapon: defw.id, dist_m: 0.0, heavy: false })
        }
    }
}

fn forward_angles(p: &PlayerState) -> Vec3 {
    angle_vectors(p.pitch + p.fire.punch_pitch, p.yaw + p.fire.punch_yaw)
}

pub fn start_reload(p: &mut PlayerState, tick: u64) -> bool {
    let (Some(inst), false) = (p.inv.active_inst(), p.inv.active_id().def().kind == WeaponKind::Knife) else {
        return false;
    };
    let d = def(inst.id);
    if !d.kind.is_gun() || inst.mag >= d.mag || inst.reserve == 0 || tick < p.fire.reload_end_tick {
        return false;
    }
    p.fire.reload_end_tick = tick + (d.reload_secs * crate::consts::DEFAULT_TICK_RATE as f32) as u64;
    p.fire.spray_index = 0;
    p.fire.inaccuracy_fire = 0.0;
    true
}

pub fn finish_reload(p: &mut PlayerState) {
    if let Some(inst) = p.inv.active_inst_mut() {
        let d = def(inst.id);
        let need = (d.mag - inst.mag).min(inst.reserve);
        inst.mag += need;
        inst.reserve -= need;
    }
    p.fire.reload_end_tick = 0;
}

pub fn switch_weapon(p: &mut PlayerState, tick: u64, slot: ActiveSlot) {
    if p.inv.active == slot {
        return;
    }
    p.inv.active = slot;
    p.fire.reload_end_tick = 0;
    p.fire.spray_index = 0;
    p.fire.inaccuracy_fire = 0.0;
    p.fire.zoom = 0;
    p.fire.attack2_locked = false;
    let d = def(p.inv.active_id());
    p.fire.deploy_end_tick = tick + (d.deploy_secs * crate::consts::DEFAULT_TICK_RATE as f32) as u64;
}

/// AWP scope toggle (attack2 press edge). Returns new zoom level.
pub fn toggle_zoom(p: &mut PlayerState) -> u8 {
    let id = p.inv.active_id();
    if def(id).scoped {
        p.fire.zoom = (p.fire.zoom + 1) % 3;
    }
    p.fire.zoom
}

pub fn team_has_weapon_check(id: WeaponId, team: Team) -> bool {
    match id {
        WeaponId::Ak47 => team == Team::T,
        WeaponId::M4a1s => team == Team::CT,
        _ => true,
    }
}
