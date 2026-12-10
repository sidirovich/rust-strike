//! Sound: maps core GameEvents + local prediction to WAV assets from
//! `assets/weapon-sound/`, with distance attenuation and master volume.

use bevy::prelude::*;

use rust_strike_core::events::GameEvent;
use rust_strike_core::grenades::NadeKind;
use rust_strike_core::weapons::WeaponId;
use glam::Vec3;

use crate::config::Config;
use crate::sim::{NetWorld, Prediction};
use crate::hud::FxTimers;

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

#[derive(Resource, Default)]
pub struct SoundAssets {
    pub shots: Vec<(WeaponId, Vec<Handle<AudioSource>>)>, // 2 variants per gun
    pub knife_slash: Vec<Handle<AudioSource>>,
    pub knife_stab: Handle<AudioSource>,
    pub knife_hit: Vec<Handle<AudioSource>>,
    pub knife_wall: Handle<AudioSource>,
    pub impacts: Vec<Handle<AudioSource>>, // ric1..5
    pub nade_bounce: Vec<Handle<AudioSource>>,
    pub pin_pull: Handle<AudioSource>,
    pub he_explode: Vec<Handle<AudioSource>>,
    pub flash_pop: Vec<Handle<AudioSource>>,
    pub smoke_explode: Handle<AudioSource>,
    pub c4_plant: Handle<AudioSource>,
    pub c4_disarm: Handle<AudioSource>,
    pub c4_disarmed: Handle<AudioSource>,
    pub c4_beeps: Vec<Handle<AudioSource>>,
    pub bomb_explode: Vec<Handle<AudioSource>>,
    pub dry_fire: Handle<AudioSource>,
    pub generic_reload: Handle<AudioSource>,
    pub zoom: Handle<AudioSource>,
    // Wave-1 additions (placeholder synth until user content arrives).
    pub steps: Vec<Handle<AudioSource>>,
    pub land_thud: Handle<AudioSource>,
    pub flesh_hit: Vec<Handle<AudioSource>>,
    pub death: Handle<AudioSource>,
    pub hitmarker: Handle<AudioSource>,
    pub ui_click: Handle<AudioSource>,
    pub buy_ok: Handle<AudioSource>,
    pub buy_deny: Handle<AudioSource>,
    pub round_start: Handle<AudioSource>,
    pub round_win: Handle<AudioSource>,
    pub round_lose: Handle<AudioSource>,
    /// Per-weapon reload phases: clipout, clipin, [boltpull].
    pub reload_phases: Vec<(WeaponId, Vec<Handle<AudioSource>>)>,
    pub deploy: Vec<(WeaponId, Handle<AudioSource>)>,
    pub loaded: bool,
}

fn pick(rng: &mut u32, v: &[Handle<AudioSource>]) -> Option<Handle<AudioSource>> {
    if v.is_empty() {
        return None;
    }
    *rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
    Some(v[(*rng as usize) % v.len()].clone())
}

pub fn startup_sounds(server: Res<AssetServer>, mut assets: ResMut<SoundAssets>) {
    load_sounds(&server, &mut assets);
    println!("[audio] weapon-sound library loading");
}

/// Weapon-sound folder relative to CWD. `cargo run` starts in the crate dir,
/// so try both bases (mirrors load_map for maps).
pub fn sound_base() -> String {
    for base in ["assets/weapon-sound", "../../assets/weapon-sound"] {
        if std::path::Path::new(base).join("ak47-1.wav").exists() {
            return base.to_string();
        }
    }
    "assets/weapon-sound".to_string()
}

pub fn load_sounds(server: &AssetServer, assets: &mut SoundAssets) {
    let base = sound_base();
    let load = |name: &str| server.load(format!("{base}/{name}"));
    let two = |a: &str, b: &str| vec![load(a), load(b)];

    assets.shots = vec![
        (WeaponId::Ak47, two("ak47-1.wav", "ak47-2.wav")),
        (WeaponId::M4a1s, two("m4a1-1.wav", "m4a1-2.wav")),
        (WeaponId::Awp, vec![load("awp1.wav")]),
        (WeaponId::Deagle, two("deagle-1.wav", "deagle-2.wav")),
        (WeaponId::Glock, two("glock18-1.wav", "glock18-2.wav")),
        (WeaponId::UspS, two("usp1.wav", "usp2.wav")),
    ];
    assets.knife_slash = two("knife_slash1.wav", "knife_slash2.wav");
    assets.knife_stab = load("knife_stab.wav");
    assets.knife_hit = vec![
        load("knife_hit1.wav"),
        load("knife_hit2.wav"),
        load("knife_hit3.wav"),
        load("knife_hit4.wav"),
    ];
    assets.knife_wall = load("knife_hitwall1.wav");
    assets.impacts = vec![
        load("ric1.wav"),
        load("ric2.wav"),
        load("ric3.wav"),
        load("ric4.wav"),
        load("ric5.wav"),
    ];
    assets.nade_bounce = vec![
        load("grenade_hit1.wav"),
        load("grenade_hit2.wav"),
        load("grenade_hit3.wav"),
    ];
    assets.pin_pull = load("pinpull.wav");
    assets.he_explode = vec![load("explode3.wav"), load("explode4.wav"), load("explode5.wav")];
    assets.flash_pop = two("flashbang-1.wav", "flashbang-2.wav");
    assets.smoke_explode = load("sg_explode.wav");
    assets.c4_plant = load("c4_plant.wav");
    assets.c4_disarm = load("c4_disarm.wav");
    assets.c4_disarmed = load("c4_disarmed.wav");
    assets.c4_beeps = vec![
        load("c4_beep1.wav"),
        load("c4_beep2.wav"),
        load("c4_beep3.wav"),
        load("c4_beep4.wav"),
        load("c4_beep5.wav"),
    ];
    assets.bomb_explode = vec![load("explode4.wav"), load("explode5.wav")];
    assets.dry_fire = load("dryfire_rifle.wav");
    assets.generic_reload = load("generic_reload.wav");
    assets.zoom = load("zoom.wav");
    assets.steps = vec![
        load("step_concrete1.wav"),
        load("step_concrete2.wav"),
        load("step_concrete3.wav"),
        load("step_concrete4.wav"),
    ];
    assets.land_thud = load("land_thud.wav");
    assets.flesh_hit = two("flesh_hit1.wav", "flesh_hit2.wav");
    assets.death = load("death1.wav");
    assets.hitmarker = load("hitmarker.wav");
    assets.ui_click = load("ui_click.wav");
    assets.buy_ok = load("buy_ok.wav");
    assets.buy_deny = load("buy_deny.wav");
    assets.round_start = load("round_start.wav");
    assets.round_win = load("round_win.wav");
    assets.round_lose = load("round_lose.wav");
    assets.reload_phases = vec![
        (WeaponId::Ak47, vec![load("ak47_clipout.wav"), load("ak47_clipin.wav"), load("ak47_boltpull.wav")]),
        (WeaponId::M4a1s, vec![load("m4a1_clipout.wav"), load("m4a1_clipin.wav"), load("m4a1_boltpull.wav")]),
        (WeaponId::Awp, vec![load("awp_clipout.wav"), load("awp_clipin.wav")]),
        (WeaponId::Deagle, vec![load("de_clipout.wav"), load("de_clipin.wav")]),
        (WeaponId::UspS, vec![load("usp_clipout.wav"), load("usp_clipin.wav")]),
    ];
    assets.deploy = vec![
        (WeaponId::Awp, load("awp_deploy.wav")),
        (WeaponId::M4a1s, load("m4a1_deploy.wav")),
        (WeaponId::Deagle, load("de_deploy.wav")),
        (WeaponId::Knife, load("knife_deploy1.wav")),
    ];
    assets.loaded = true;
}

// ---------------------------------------------------------------------------
// Queue
// ---------------------------------------------------------------------------

pub struct SoundRequest {
    pub handle: Handle<AudioSource>,
    /// World position (None = UI/local, always full volume).
    pub pos: Option<Vec3>,
    /// Semantic gain multiplier only (e.g., knife hits are quieter than
    /// shots). Distance attenuation and master volume are applied exactly
    /// once, in `play_sounds` — never by the producers below.
    pub gain: f32,
    /// Mix priority: 0 = local/confirmation, 1 = shots, 2 = world, 3 = steps.
    /// Under budget pressure lower numbers survive.
    pub prio: u8,
}

#[derive(Resource, Default)]
pub struct SoundQueue {
    pub items: Vec<SoundRequest>,
}

impl SoundQueue {
    pub fn push(&mut self, handle: Handle<AudioSource>, pos: Option<Vec3>, gain: f32) {
        self.push_prio(handle, pos, gain, 2);
    }

    pub fn push_prio(&mut self, handle: Handle<AudioSource>, pos: Option<Vec3>, gain: f32, prio: u8) {
        if self.items.len() < 48 {
            self.items.push(SoundRequest { handle, pos, gain, prio });
        }
    }
}

/// World position of a player for positional audio: own prediction first,
/// then the authoritative snapshot.
fn pos_of(world: &NetWorld, pred: Option<&Prediction>, pid: u8) -> Option<Vec3> {
    if let Some(p) = pred {
        if p.state.id == pid {
            return Some(p.state.origin);
        }
    }
    world.latest().and_then(|s| s.players.iter().find(|p| p.id == pid)).map(|p| p.pos)
}

// ---------------------------------------------------------------------------
// Event dispatch: core events -> fx timers + sound queue
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn dispatch_game_events(
    mut world: ResMut<NetWorld>,
    mut fx: ResMut<FxTimers>,
    time: Res<Time>,
    assets: Res<SoundAssets>,
    mut queue: ResMut<SoundQueue>,
    pred: Option<Res<Prediction>>,
    mut rng: Local<u32>,
    mut bfx: ResMut<crate::render::BattleFx>,
    mut fb: ResMut<crate::hud_fx::Feedback>,
) {
    let events = std::mem::take(&mut world.events);
    let my = pred.as_ref().map(|p| (p.state.id, p.state.origin));
    let now = time.elapsed_secs();
    if *rng == 0 {
        *rng = 0xC0FFEE;
    }

    for e in events {
        match e {
            GameEvent::Blind { pid, secs } => {
                if pid == world.my_id {
                    fx.blind_until = time.elapsed_secs() + secs.max(0.0);
                }
            }
            GameEvent::ShotFired { pid, weapon, origin, dir, .. } => {
                // Own shots are voiced instantly from prediction in
                // play_sounds; the server event would arrive ~RTT late.
                if my.map(|(id, _)| id) == Some(pid) {
                    continue;
                }
                let handle = if weapon == WeaponId::Knife {
                    pick(&mut *rng, &assets.knife_slash)
                } else {
                    assets
                        .shots
                        .iter()
                        .find(|(id, _)| *id == weapon)
                        .and_then(|(_, handles)| pick(&mut *rng, handles))
                };
                if let Some(h) = handle {
                    queue.push_prio(h, Some(origin), 1.0, 1);
                }
                // Visual feedback: tracer to the first wall + remote muzzle flash.
                let end = world
                    .map
                    .as_ref()
                    .and_then(|m| rust_strike_core::collision::ray_cast(m.solids(), origin, dir, 4000.0))
                    .map(|(t, _, _)| origin + dir * t)
                    .unwrap_or(origin + dir * 4000.0);
                bfx.tracer(origin, end, now);
                bfx.puffs.push(crate::render::Puff {
                    pos: origin + dir * 45.0,
                    birth: now,
                    color: Color::srgba(1.0, 0.85, 0.35, 0.9),
                    size: 16.0,
                    life: 0.05,
                });
            }
            GameEvent::PlayerHurt { pid, attacker, .. } => {
                if pid == world.my_id {
                    fx.flash_until = time.elapsed_secs() + 0.35;
                    fb.hurt_until = now + 0.6;
                    fb.hurt_dir = attacker
                        .and_then(|a| pos_of(&world, pred.as_deref(), a))
                        .zip(my.map(|(_, o)| o))
                        .map(|(a, o)| a - o);
                }
                if let Some(pos) = pos_of(&world, pred.as_deref(), pid) {
                    // Knife hits use the knife flesh sounds (attacker's current
                    // weapon from the snapshot approximates the hit weapon).
                    let knife = attacker
                        .and_then(|a| world.latest().and_then(|s| s.players.iter().find(|p| p.id == a)))
                        .map(|p| p.weapon_id == WeaponId::Knife)
                        .unwrap_or(false);
                    let h = if knife {
                        pick(&mut *rng, &assets.knife_hit)
                    } else {
                        pick(&mut *rng, &assets.flesh_hit)
                    };
                    if let Some(h) = h {
                        queue.push_prio(h, Some(pos), 0.7, 2);
                    }
                    bfx.puffs.push(crate::render::Puff {
                        pos: pos + Vec3::Y * 45.0,
                        birth: now,
                        color: Color::srgba(0.55, 0.05, 0.08, 0.8),
                        size: 18.0,
                        life: 0.3,
                    });
                }
                // Hit confirmation for the attacker (visual marker in HUD).
                if attacker == Some(world.my_id) {
                    queue.push_prio(assets.hitmarker.clone(), None, 0.8, 0);
                    fb.hit_until = now + 0.12;
                }
            }
            GameEvent::PlayerDied { pid, .. } => {
                if let Some(pos) = pos_of(&world, pred.as_deref(), pid) {
                    queue.push_prio(assets.death.clone(), Some(pos), 0.8, 2);
                    let (yaw, team) = world
                        .latest()
                        .and_then(|s| s.players.iter().find(|p| p.id == pid))
                        .map(|p| (p.yaw, p.team))
                        .unwrap_or((0.0, None));
                    bfx.corpses.push(crate::render::Corpse { pos, yaw, team, birth: now });
                }
            }
            GameEvent::Footstep { pid } => {
                if let Some(pos) = pos_of(&world, pred.as_deref(), pid) {
                    let duck = world
                        .latest()
                        .and_then(|s| s.players.iter().find(|p| p.id == pid))
                        .map(|p| p.ducking)
                        .unwrap_or(false);
                    let own = my.map(|(id, _)| id) == Some(pid);
                    let gain = if duck { 0.25 } else if own { 0.45 } else { 0.6 };
                    if let Some(h) = pick(&mut *rng, &assets.steps) {
                        queue.push_prio(h, Some(pos), gain, 3);
                    }
                }
            }
            GameEvent::LandThud { pid } => {
                if let Some(pos) = pos_of(&world, pred.as_deref(), pid) {
                    queue.push_prio(assets.land_thud.clone(), Some(pos), 0.8, 2);
                }
            }
            GameEvent::RoundStart { round } => {
                queue.push_prio(assets.round_start.clone(), None, 0.7, 0);
                fb.banner = Some((format!("Раунд {round}"), Color::srgb(0.95, 0.95, 0.95), now + 2.5));
            }
            GameEvent::RoundEnd { winner, reason } => {
                let my_team = pred.as_ref().and_then(|p| p.state.team);
                let won = winner.is_some() && winner == my_team;
                let h = if won { assets.round_win.clone() } else { assets.round_lose.clone() };
                queue.push_prio(h, None, 0.8, 0);
                let team_txt = match winner {
                    Some(rust_strike_core::map::Team::T) => "T",
                    Some(rust_strike_core::map::Team::CT) => "CT",
                    None => "—",
                };
                let why = match reason {
                    rust_strike_core::round::WinReason::Elimination => "уничтожение",
                    rust_strike_core::round::WinReason::BombExploded => "бомба взорвана",
                    rust_strike_core::round::WinReason::BombDefused => "бомба обезврежена",
                    rust_strike_core::round::WinReason::Timeout => "время вышло",
                };
                let col = match winner {
                    Some(rust_strike_core::map::Team::T) => Color::srgb(0.85, 0.25, 0.30),
                    _ => Color::srgb(0.35, 0.50, 0.90),
                };
                fb.banner = Some((format!("Раунд за {team_txt} · {why}"), col, now + 4.0));
            }
            GameEvent::MatchOver { winner } => {
                let my_team = pred.as_ref().and_then(|p| p.state.team);
                let won = winner.is_some() && winner == my_team;
                let h = if won { assets.round_win.clone() } else { assets.round_lose.clone() };
                queue.push_prio(h, None, 0.9, 0);
                let team_txt = match winner {
                    Some(rust_strike_core::map::Team::T) => "T",
                    Some(rust_strike_core::map::Team::CT) => "CT",
                    None => "ничья",
                };
                fb.banner = Some((format!("Матч окончен · победа {team_txt}"), Color::srgb(0.95, 0.85, 0.4), now + 8.0));
            }
            GameEvent::BulletImpact { pos, normal } => {
                if let Some(h) = pick(&mut *rng, &assets.impacts) {
                    queue.push(h, Some(pos), 0.7);
                }
                bfx.impact(pos, normal, now);
            }
            GameEvent::GrenadeThrown { pid, .. } => {
                // Pin pull is local: you hear your own throw, not everyone's.
                if my.map(|(id, _)| id) == Some(pid) {
                    queue.push(assets.pin_pull.clone(), None, 0.8);
                }
            }
            GameEvent::GrenadeBounced { pos } => {
                if let Some(h) = pick(&mut *rng, &assets.nade_bounce) {
                    queue.push(h, Some(pos), 0.8);
                }
            }
            GameEvent::GrenadeDetonated { pos, kind } => match kind {
                NadeKind::He => {
                    if let Some(h) = pick(&mut *rng, &assets.he_explode) {
                        queue.push(h, Some(pos), 1.0);
                    }
                    bfx.explosion(pos, now, false);
                    if let Some(o) = my.map(|(_, o)| o) {
                        if o.distance(pos) < 600.0 {
                            bfx.shake = (bfx.shake + 0.5).min(1.0);
                        }
                    }
                }
                NadeKind::Flash => {
                    if let Some(h) = pick(&mut *rng, &assets.flash_pop) {
                        queue.push(h, Some(pos), 1.0);
                    }
                    bfx.puffs.push(crate::render::Puff {
                        pos,
                        birth: now,
                        color: Color::srgba(1.0, 1.0, 0.95, 0.95),
                        size: 60.0,
                        life: 0.12,
                    });
                }
                NadeKind::Smoke => {
                    queue.push(assets.smoke_explode.clone(), Some(pos), 0.8);
                }
            },
            GameEvent::BombPlanted { pos, .. } => {
                queue.push(assets.c4_plant.clone(), Some(pos), 1.0);
            }
            GameEvent::BombDefused { .. } => {
                queue.push(assets.c4_disarmed.clone(), None, 0.9);
            }
            GameEvent::BombExploded { pos } => {
                if let Some(h) = pick(&mut *rng, &assets.bomb_explode) {
                    queue.push(h, Some(pos), 1.0);
                }
                bfx.explosion(pos, now, true);
                if let Some(o) = my.map(|(_, o)| o) {
                    if o.distance(pos) < 1200.0 {
                        bfx.shake = 1.0;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Single distance-attenuation curve, applied ONLY in `play_sounds`.
/// The range covers the whole map (4200u across, ~5000u max diagonal);
/// the floor keeps distant shots faintly audible instead of dropping them.
fn vol_by_dist(dist: f32) -> f32 {
    (1.0 - dist / 5200.0).clamp(0.15, 1.0)
}

// ---------------------------------------------------------------------------
// Asset inventory + tests
// ---------------------------------------------------------------------------

/// Every WAV referenced by load_sounds, once. A name typo here (or a file
/// missing from `assets/weapon-sound/`) would fail silently at runtime, so
/// the test below walks this list on disk.
#[cfg(test)]
const ALL_SOUND_FILES: &[&str] = &[
    "ak47-1.wav",
    "ak47-2.wav",
    "m4a1-1.wav",
    "m4a1-2.wav",
    "awp1.wav",
    "deagle-1.wav",
    "deagle-2.wav",
    "glock18-1.wav",
    "glock18-2.wav",
    "usp1.wav",
    "usp2.wav",
    "knife_slash1.wav",
    "knife_slash2.wav",
    "knife_stab.wav",
    "knife_hit1.wav",
    "knife_hit2.wav",
    "knife_hit3.wav",
    "knife_hit4.wav",
    "knife_hitwall1.wav",
    "ric1.wav",
    "ric2.wav",
    "ric3.wav",
    "ric4.wav",
    "ric5.wav",
    "grenade_hit1.wav",
    "grenade_hit2.wav",
    "grenade_hit3.wav",
    "pinpull.wav",
    "explode3.wav",
    "explode4.wav",
    "explode5.wav",
    "flashbang-1.wav",
    "flashbang-2.wav",
    "sg_explode.wav",
    "c4_plant.wav",
    "c4_disarm.wav",
    "c4_disarmed.wav",
    "c4_beep1.wav",
    "c4_beep2.wav",
    "c4_beep3.wav",
    "c4_beep4.wav",
    "c4_beep5.wav",
    "dryfire_rifle.wav",
    "generic_reload.wav",
    "zoom.wav",
    "step_concrete1.wav",
    "step_concrete2.wav",
    "step_concrete3.wav",
    "step_concrete4.wav",
    "land_thud.wav",
    "flesh_hit1.wav",
    "flesh_hit2.wav",
    "death1.wav",
    "hitmarker.wav",
    "ui_click.wav",
    "buy_ok.wav",
    "buy_deny.wav",
    "round_start.wav",
    "round_win.wav",
    "round_lose.wav",
    "ak47_clipout.wav",
    "ak47_clipin.wav",
    "ak47_boltpull.wav",
    "m4a1_clipout.wav",
    "m4a1_clipin.wav",
    "m4a1_boltpull.wav",
    "awp_clipout.wav",
    "awp_clipin.wav",
    "de_clipout.wav",
    "de_clipin.wav",
    "usp_clipout.wav",
    "usp_clipin.wav",
    "awp_deploy.wav",
    "m4a1_deploy.wav",
    "de_deploy.wav",
    "knife_deploy1.wav",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every referenced WAV must exist on disk (load_sounds loads exactly
    /// these; Bevy only logs the failure at playback time, so guard here).
    #[test]
    fn all_sound_files_exist_on_disk() {
        let base = sound_base();
        for name in ALL_SOUND_FILES {
            let p = std::path::Path::new(&base).join(name);
            assert!(p.exists(), "missing {name} under {base}");
        }
    }

    #[test]
    fn volume_falls_off_with_distance() {
        assert_eq!(vol_by_dist(0.0), 1.0);
        assert!(vol_by_dist(1300.0) < 1.0);
        // Spawn-to-spawn distance (2300u) must stay clearly audible.
        assert!(vol_by_dist(2300.0) > 0.4);
        // Monotonic falloff with a floor: distant shots stay faintly audible.
        assert!(vol_by_dist(2600.0) < vol_by_dist(1300.0));
        assert!(vol_by_dist(5200.0) >= 0.14);
        assert!(vol_by_dist(99_999.0) > 0.0); // never zero, no NaN
    }
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

/// Local one-shot sounds triggered by prediction (reload/dryfire/zoom) are
/// pushed here by sim code via this resource.
#[derive(Resource, Default)]
pub struct LocalSoundQueue {
    pub reload_started: bool,
    pub dry_fire: bool,
    pub zoomed: bool,
}

/// Edge-tracked local prediction sound state (fire/deploy/reload phases).
#[derive(Default)]
pub struct LocalSoundState {
    last_fire_tick: u64,
    last_weapon: Option<WeaponId>,
    reload_end: u64,
    rng: u32,
    /// (due elapsed secs, handle) scheduled reload phase sounds.
    pending: Vec<(f32, Handle<AudioSource>)>,
}

pub fn play_sounds(
    mut commands: Commands,
    mut queue: ResMut<SoundQueue>,
    mut local: ResMut<LocalSoundQueue>,
    assets: Res<SoundAssets>,
    cfg: Res<Config>,
    pred: Option<Res<Prediction>>,
    world: Res<NetWorld>,
    focus: Res<crate::WindowFocus>,
    time: Res<Time>,
    mut st: Local<LocalSoundState>,
) {
    if !assets.loaded {
        queue.items.clear();
        return;
    }
    // Mute while the window is unfocused (alt-tab).
    let master = if focus.focused { cfg.get_f32("volume").clamp(0.0, 2.0) } else { 0.0 };
    let listener = pred.as_ref().map(|p| p.state.eye_pos());
    let mut budget = 14usize;

    // --- Local prediction sounds (zero latency, highest priority) ---------
    let mut locals: Vec<SoundRequest> = Vec::new();
    if let Some(p) = pred.as_ref() {
        let wid = p.state.inv.active_id();
        // Own shot: voiced the instant prediction fires, not ~RTT later.
        if p.state.fire.last_fire_tick != st.last_fire_tick {
            st.last_fire_tick = p.state.fire.last_fire_tick;
            let h = if wid == WeaponId::Knife {
                if st.rng == 0 {
                    st.rng = 0x5EED;
                }
                pick(&mut st.rng, &assets.knife_slash)
            } else {
                assets.shots.iter().find(|(id, _)| *id == wid).and_then(|(_, v)| v.first().cloned())
            };
            if let Some(h) = h {
                locals.push(SoundRequest { handle: h, pos: None, gain: 1.0, prio: 0 });
            }
        }
        // Deploy sound on weapon change.
        if st.last_weapon != Some(wid) {
            st.last_weapon = Some(wid);
            if let Some((_, h)) = assets.deploy.iter().find(|(id, _)| *id == wid) {
                locals.push(SoundRequest { handle: h.clone(), pos: None, gain: 0.8, prio: 0 });
            }
        }
        // Reload phases: clipout now, clipin ~55%, boltpull ~85% of duration.
        if p.state.fire.reload_end_tick != st.reload_end {
            st.reload_end = p.state.fire.reload_end_tick;
            if st.reload_end > p.local_tick {
                let dur = (st.reload_end - p.local_tick) as f32 / 128.0;
                let phases = assets.reload_phases.iter().find(|(id, _)| *id == wid).map(|(_, v)| v.clone());
                match phases {
                    Some(ph) if !ph.is_empty() => {
                        let now = time.elapsed_secs();
                        locals.push(SoundRequest { handle: ph[0].clone(), pos: None, gain: 0.85, prio: 0 });
                        if ph.len() > 1 {
                            st.pending.push((now + dur * 0.55, ph[1].clone()));
                        }
                        if ph.len() > 2 {
                            st.pending.push((now + dur * 0.85, ph[2].clone()));
                        }
                    }
                    _ => {
                        locals.push(SoundRequest { handle: assets.generic_reload.clone(), pos: None, gain: 0.9, prio: 0 });
                    }
                }
            }
        }
    }
    let now = time.elapsed_secs();
    st.pending.retain(|(due, h)| {
        if now >= *due {
            locals.push(SoundRequest { handle: h.clone(), pos: None, gain: 0.85, prio: 0 });
            false
        } else {
            true
        }
    });
    if local.reload_started {
        local.reload_started = false;
        // Phase-aware reload already scheduled above; keep as fallback only
        // when the weapon has no phase set (handled there), so skip here.
    }
    if local.dry_fire {
        local.dry_fire = false;
        locals.push(SoundRequest { handle: assets.dry_fire.clone(), pos: None, gain: 0.8, prio: 0 });
    }
    if local.zoomed {
        local.zoomed = false;
        locals.push(SoundRequest { handle: assets.zoom.clone(), pos: None, gain: 0.7, prio: 0 });
    }

    // Locals first (own feedback must never be dropped), then world by prio.
    let mut world_items: Vec<SoundRequest> = queue.items.drain(..).collect();
    world_items.sort_by_key(|r| r.prio);
    let mut play = |req: SoundRequest, budget: &mut usize| {
        if *budget == 0 {
            return;
        }
        let dist = match (req.pos, listener) {
            (Some(pos), Some(o)) => o.distance(pos),
            _ => 0.0,
        };
        let mut vol = req.gain * vol_by_dist(dist) * master;
        // Occlusion: walls between listener and source muffle the sound.
        if let (Some(pos), Some(o)) = (req.pos, listener) {
            if let Some(map) = &world.map {
                if rust_strike_core::collision::segment_blocked(map.solids(), o, pos) {
                    vol *= 0.35;
                }
            }
        }
        let vol = vol.clamp(0.0, 1.0);
        if vol < 0.01 {
            return;
        }
        *budget -= 1;
        match req.pos {
            Some(pos) => {
                // Direction-only spatialization: emitter placed 2 audio-meters
                // from the listener along the source direction, so rodio pans
                // correctly while loudness stays under our distance curve.
                let dir = listener.map(|o| (pos - o).normalize_or_zero()).unwrap_or(Vec3::ZERO);
                commands.spawn((
                    AudioPlayer::new(req.handle),
                    Transform::from_translation(dir * 2.0),
                    PlaybackSettings { spatial: true, ..PlaybackSettings::DESPAWN }
                        .with_volume(bevy::audio::Volume::Linear(vol)),
                ));
            }
            None => {
                commands.spawn((
                    AudioPlayer::new(req.handle),
                    PlaybackSettings::DESPAWN.with_volume(bevy::audio::Volume::Linear(vol)),
                ));
            }
        }
    };
    let mut local_budget = 8usize;
    for req in locals {
        play(req, &mut local_budget);
    }
    for req in world_items {
        play(req, &mut budget);
    }
}

// ---------------------------------------------------------------------------
// C4 beep scheduler (client-side: planted bomb ticks faster near explosion)
// ---------------------------------------------------------------------------

pub fn bomb_beeps(
    time: Res<Time>,
    rs: Res<crate::RenderState>,
    assets: Res<SoundAssets>,
    mut queue: ResMut<SoundQueue>,
    mut next_beep: Local<f32>,
    mut rng: Local<u32>,
) {
    if !assets.loaded || !rs.bomb_planted {
        *next_beep = 0.0;
        return;
    }
    if time.elapsed_secs() < *next_beep {
        return;
    }
    // Beep interval shrinks as detonation approaches (CS style).
    let remaining = rs.bomb_expl_in.clamp(0.0, 40.0);
    let interval = (0.15 + remaining / 40.0 * 0.85).clamp(0.15, 1.0);
    *next_beep = time.elapsed_secs() + interval;
    if *rng == 0 {
        *rng = 0xBEEF;
    }
    if let Some(h) = pick(&mut *rng, &assets.c4_beeps) {
        // play_sounds applies distance attenuation + master volume once.
        queue.push(h, rs.bomb_pos, 0.8);
    }
}
