//! CS2/Source-compatible constants. Values match CS2 competitive defaults
//! where publicly known; approximations are marked with `/// approx`.

use crate::map::Team;

/// Server tick rate (CS2 competitive runs 64; we default to 128 for max responsiveness).
pub const DEFAULT_TICK_RATE: u32 = 128;
/// Seconds per tick at 128 Hz.
pub const TICK_DT: f32 = 1.0 / DEFAULT_TICK_RATE as f32;

// ---------------------------------------------------------------------------
// World movement (sv_* cvars in Source; CS2 competitive values)
// ---------------------------------------------------------------------------

/// sv_gravity
pub const GRAVITY: f32 = 800.0;
/// Jump vertical velocity (CS:GO/CS2 ~302 u/s).
pub const JUMP_VELOCITY: f32 = 301.993377;
/// sv_accelerate
pub const GROUND_ACCEL: f32 = 5.5;
/// sv_airaccelerate
pub const AIR_ACCEL: f32 = 12.0;
/// sv_friction
pub const FRICTION: f32 = 5.2;
/// sv_stopspeed
pub const STOP_SPEED: f32 = 80.0;
/// Air wish-speed clamp (Source: 30 u/s) — this is what enables air-strafing.
pub const AIR_SPEED_CAP: f32 = 30.0;
/// Player step height (stairs, crates).
pub const STEP_HEIGHT: f32 = 18.0;
/// sv_maxspeed (hard cap; weapons clamp below this).
pub const MAX_SPEED: f32 = 320.0;

/// Walk (shift) speed factor: 250 * 0.52 ~= 130 u/s.
pub const WALK_FACTOR: f32 = 0.52;
/// Duck speed factor: 250 * 0.34 ~= 85 u/s.
pub const DUCK_FACTOR: f32 = 0.34;
/// Seconds for full crouch/stand transition.
pub const DUCK_TIME: f32 = 0.25;

// Hull (Source player bounding box)
pub const HULL_STAND_HEIGHT: f32 = 72.0;
pub const HULL_DUCK_HEIGHT: f32 = 54.0;
pub const HULL_WIDTH: f32 = 32.0;
/// Standing eye height.
pub const EYE_STAND: f32 = 64.06;
/// Crouched eye height.
pub const EYE_DUCK: f32 = 46.75;

/// Bunny-hop stamina: after landing, jump power is reduced while stamina
/// decays. ~CS2 chained-jump nerf. /// approx
pub const JUMP_STAMINA_DECAY: f32 = 1.1; // seconds from full to zero
pub const JUMP_STAMINA_PENALTY: f32 = 0.35;

/// Fall damage: starts above this impact speed. /// approx
pub const FALL_DAMAGE_SPEED: f32 = 580.0;
pub const FALL_DAMAGE_SCALE: f32 = 0.2256;

// ---------------------------------------------------------------------------
// Round system (mp_* competitive values)
// ---------------------------------------------------------------------------

pub const FREEZE_TIME_SECS: f32 = 15.0;
pub const ROUND_TIME_SECS: f32 = 115.0;
pub const BOMB_TIME_SECS: f32 = 40.0;
pub const PLANT_TIME_SECS: f32 = 3.2;
pub const DEFUSE_TIME_SECS: f32 = 10.0;
pub const DEFUSE_TIME_KIT_SECS: f32 = 5.0;
pub const BUY_TIME_SECS: f32 = 20.0;
pub const ROUND_RESTART_DELAY_SECS: f32 = 5.0;
/// MR12: first to 13, sides swap after 12 rounds.
pub const ROUNDS_PER_HALF: u32 = 12;
pub const WIN_ROUNDS_TO_WIN: u32 = 13;

// ---------------------------------------------------------------------------
// Economy
// ---------------------------------------------------------------------------

pub const START_MONEY: u32 = 800;
pub const MAX_MONEY: u32 = 16000;
/// Round loss bonus ladder: 1400 + 500 * min(losing streak, 4).
pub const LOSS_BONUS_BASE: u32 = 1400;
pub const LOSS_BONUS_STEP: u32 = 500;
/// Win by bomb detonation / defuse.
pub const WIN_BOMB_REWARD: u32 = 3500;
/// Win by eliminating the other team.
pub const WIN_ELIMINATION_REWARD: u32 = 3250;
/// CT win by round timeout.
pub const WIN_TIMEOUT_REWARD: u32 = 3250;
/// Personal reward for planting / defusing.
pub const PLANTER_BONUS: u32 = 300;
pub const DEFUSER_BONUS: u32 = 300;
pub const TEAM_KILL_PENALTY: u32 = 300;
/// Kill rewards per weapon are in `weapons.rs`.

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

pub const PRICE_DEAGLE: u32 = 700;
pub const PRICE_AK47: u32 = 2700;
pub const PRICE_M4A1S: u32 = 2900;
pub const PRICE_AWP: u32 = 4750;
pub const PRICE_KEVLAR: u32 = 650;
pub const PRICE_KEVLAR_HELMET: u32 = 1000;
pub const PRICE_DEFUSE_KIT: u32 = 400;
pub const PRICE_HE: u32 = 300;
pub const PRICE_FLASH: u32 = 200;
pub const PRICE_SMOKE: u32 = 300;
pub const MAX_FLASHES: u32 = 2;
pub const MAX_ARMOR: u32 = 100;

// ---------------------------------------------------------------------------
// Grenades
// ---------------------------------------------------------------------------

pub const GRENADE_RADIUS: f32 = 2.5;
pub const GRENADE_THROW_SPEED: f32 = 675.0;
/// HE
pub const HE_MAX_DAMAGE: f32 = 98.0;
pub const HE_RADIUS: f32 = 350.0;
pub const HE_ARMOR_PEN: f32 = 0.57;
pub const HE_FUSE_SECS: f32 = 1.6;
/// Flash
pub const FLASH_FUSE_SECS: f32 = 1.6;
pub const FLASH_MAX_BLIND_SECS: f32 = 5.0;
pub const FLASH_RADIUS: f32 = 1000.0;
/// Smoke: CS2-like long smokes. /// approx
pub const SMOKE_DURATION_SECS: f32 = 18.0;
pub const SMOKE_BLOOM_SECS: f32 = 1.0;
pub const SMOKE_RADIUS: f32 = 80.0;
/// Grenade bounce restitution / ground friction.
pub const GRENADE_BOUNCE: f32 = 0.45;
pub const GRENADE_FRICTION: f32 = 0.55;
/// Grenades detonate on rest if fuse allows.
pub const GRENADE_REST_SPEED: f32 = 12.0;

// ---------------------------------------------------------------------------
// Bomb
// ---------------------------------------------------------------------------

pub const BOMB_RADIUS: f32 = 500.0;
pub const BOMB_MAX_DAMAGE: f32 = 500.0;
/// Defuse interaction range.
pub const DEFUSE_RANGE: f32 = 62.0;
/// Max speed while planting.
pub const PLANT_MAX_SPEED: f32 = 100.0;

// ---------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------

/// cs2 fov is horizontal at 4:3; default 90.
pub const DEFAULT_HFOV: f32 = 90.0;
/// AWP zoom levels (horizontal fov).
pub const ZOOM_FOV_1: f32 = 40.0;
pub const ZOOM_FOV_2: f32 = 10.0;
/// Max server lag-compensation window.
pub const LAG_COMP_WINDOW_SECS: f32 = 0.2;
/// Hit-group damage multipliers (CS2: head 4x, stomach 1.25x, legs 0.75x).
pub const HITGROUP_HEAD_MULT: f32 = 4.0;
pub const HITGROUP_CHEST_MULT: f32 = 1.0;
pub const HITGROUP_STOMACH_MULT: f32 = 1.25;
pub const HITGROUP_LEG_MULT: f32 = 0.75;

pub const MAX_PLAYERS: usize = 10;

pub fn team_name(team: Team) -> &'static str {
    match team {
        Team::T => "T",
        Team::CT => "CT",
    }
}
