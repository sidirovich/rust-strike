//! First-person weapon viewmodels in BattleBit style: each weapon is a
//! unique chunky block assembly with an instantly recognizable silhouette,
//! oversized relative to the view. Parts are cuboids; the whole assembly is
//! a child of the camera and gets procedural animation: idle bob, recoil
//! kick, deploy raise, reload dip, muzzle flash — all composed into a
//! spring-arm target that the visible root chases with a critically damped
//! spring, so the weapon lags behind and settles like it has weight.

use bevy::prelude::*;

use rust_strike_core::weapons::WeaponId;

use crate::sim::{NetWorld, Prediction};

#[derive(Component)]
pub struct ViewModelRoot {
    pub weapon: WeaponId,
}

#[derive(Component)]
pub struct VmMuzzleFlash;

/// Spring-arm state for the viewmodel (per-weapon offsets survive swaps).
#[derive(Resource, Default)]
pub struct VmSpring {
    pub offset: Vec3,
    pub velocity: Vec3,
    /// Rotation-space companion: pitch/yaw lag from recoil + aim turning.
    pub rot: Vec2,
    pub rot_velocity: Vec2,
    pub last_yaw: f32,
    pub last_pitch: f32,
    pub init: bool,
}

impl VmSpring {
    /// One step of a critically damped spring (m = 1): F = -k·x - c·v with
    /// c = 2√k. Unconditionally stable at game framerates.
    fn step(pos: &mut Vec3, vel: &mut Vec3, target: Vec3, k: f32, dt: f32) {
        let c = 2.0 * k.sqrt();
        let x = *pos - target;
        let a = -k * x - c * *vel;
        *vel += a * dt;
        *pos += *vel * dt;
    }
}

pub struct Part {
    /// Offset from the viewmodel base (view space: x right, y up, -z forward).
    pub pos: Vec3,
    pub size: Vec3,
    /// Euler rotation (radians, XYZ) — angled grips, curved mags, sloped stocks.
    pub rot: Vec3,
    pub color: Color,
}

const BODY: Color = Color::srgb(0.17, 0.17, 0.18);
const BODY2: Color = Color::srgb(0.11, 0.11, 0.12);
const GRIP: Color = Color::srgb(0.13, 0.12, 0.11);
const WOOD: Color = Color::srgb(0.55, 0.34, 0.16);
const WOOD_D: Color = Color::srgb(0.42, 0.25, 0.11);
const STEEL: Color = Color::srgb(0.55, 0.57, 0.60);
const GREEN: Color = Color::srgb(0.32, 0.42, 0.26);
const LIGHT_STEEL: Color = Color::srgb(0.78, 0.80, 0.83);
const GLASS: Color = Color::srgb(0.10, 0.16, 0.22);
const OLIVE: Color = Color::srgb(0.26, 0.34, 0.20);
const OLIVE_D: Color = Color::srgb(0.18, 0.24, 0.14);

fn part(x: f32, y: f32, z: f32, sx: f32, sy: f32, sz: f32, color: Color) -> Part {
    Part { pos: Vec3::new(x, y, z), size: Vec3::new(sx, sy, sz), rot: Vec3::ZERO, color }
}

/// Part with Euler rotation (radians).
fn pr(x: f32, y: f32, z: f32, sx: f32, sy: f32, sz: f32, color: Color, rx: f32, ry: f32, rz: f32) -> Part {
    Part { pos: Vec3::new(x, y, z), size: Vec3::new(sx, sy, sz), rot: Vec3::new(rx, ry, rz), color }
}

/// (parts, muzzle offset along -z). Detailed low-poly assemblies: sights,
/// serrations, trigger guards, curved mags, butt plates, optic lenses —
/// chunky cuboids only, but every silhouette reads at a glance.
pub fn weapon_spec(id: WeaponId) -> (Vec<Part>, f32) {
    match id {
        WeaponId::Knife => (
            vec![
                part(0.0, -0.01, 0.05, 0.032, 0.045, 0.15, GRIP),
                part(0.0, -0.01, 0.13, 0.036, 0.05, 0.02, BODY2),
                part(0.0, 0.005, -0.03, 0.05, 0.014, 0.02, STEEL),
                part(0.0, 0.012, -0.16, 0.012, 0.045, 0.24, STEEL),
                part(0.0, 0.000, -0.16, 0.013, 0.012, 0.24, LIGHT_STEEL),
                pr(0.0, 0.020, -0.29, 0.012, 0.030, 0.06, STEEL, 0.30, 0.0, 0.0),
            ],
            0.0,
        ),
        WeaponId::Glock => (
            vec![
                // slide + serrations + sights
                part(0.0, 0.022, -0.20, 0.046, 0.050, 0.24, BODY),
                part(0.0, 0.048, -0.100, 0.048, 0.006, 0.008, BODY2),
                part(0.0, 0.048, -0.115, 0.048, 0.006, 0.008, BODY2),
                part(0.0, 0.048, -0.130, 0.048, 0.006, 0.008, BODY2),
                part(0.0, 0.052, -0.300, 0.008, 0.012, 0.010, BODY2),
                part(0.0, 0.052, -0.090, 0.030, 0.012, 0.012, BODY2),
                // frame + trigger group
                part(0.0, -0.012, -0.17, 0.042, 0.030, 0.20, BODY2),
                part(0.0, -0.045, -0.13, 0.012, 0.030, 0.06, BODY2),
                part(0.0, -0.038, -0.13, 0.008, 0.020, 0.010, STEEL),
                // raked grip + baseplate
                pr(0.0, -0.090, -0.045, 0.040, 0.130, 0.060, GRIP, 0.22, 0.0, 0.0),
                part(0.0, -0.155, -0.020, 0.042, 0.015, 0.065, BODY2),
                // barrel tip
                part(0.0, 0.022, -0.325, 0.020, 0.020, 0.020, STEEL),
            ],
            0.34,
        ),
        WeaponId::UspS => (
            vec![
                part(0.0, 0.022, -0.19, 0.046, 0.050, 0.22, BODY),
                part(0.0, 0.048, -0.095, 0.048, 0.006, 0.008, BODY2),
                part(0.0, 0.048, -0.110, 0.048, 0.006, 0.008, BODY2),
                part(0.0, 0.052, -0.285, 0.008, 0.012, 0.010, BODY2),
                part(0.0, 0.052, -0.085, 0.030, 0.012, 0.012, BODY2),
                part(0.0, -0.012, -0.16, 0.042, 0.030, 0.19, BODY2),
                part(0.0, -0.045, -0.12, 0.012, 0.030, 0.06, BODY2),
                part(0.0, -0.038, -0.12, 0.008, 0.020, 0.010, STEEL),
                pr(0.0, -0.090, -0.035, 0.040, 0.130, 0.060, GRIP, 0.22, 0.0, 0.0),
                part(0.0, -0.155, -0.010, 0.042, 0.015, 0.065, BODY2),
                // suppressor with ring bands
                part(0.0, 0.022, -0.40, 0.050, 0.050, 0.20, BODY2),
                part(0.0, 0.022, -0.33, 0.054, 0.054, 0.012, BODY),
                part(0.0, 0.022, -0.46, 0.054, 0.054, 0.012, BODY),
            ],
            0.52,
        ),
        WeaponId::Deagle => (
            vec![
                // massive slide + top rib + sights
                part(0.0, 0.025, -0.24, 0.055, 0.065, 0.30, STEEL),
                part(0.0, 0.062, -0.24, 0.020, 0.012, 0.28, BODY2),
                part(0.0, 0.075, -0.360, 0.010, 0.014, 0.012, BODY2),
                part(0.0, 0.075, -0.110, 0.032, 0.014, 0.014, BODY2),
                part(0.0, -0.015, -0.19, 0.050, 0.035, 0.22, BODY2),
                part(0.0, -0.050, -0.14, 0.014, 0.035, 0.07, BODY2),
                part(0.0, -0.042, -0.14, 0.009, 0.022, 0.010, STEEL),
                pr(0.0, -0.100, -0.040, 0.045, 0.140, 0.070, GRIP, 0.25, 0.0, 0.0),
                part(0.0, -0.168, -0.012, 0.047, 0.016, 0.075, BODY2),
                // hammer
                pr(0.0, 0.030, 0.020, 0.015, 0.030, 0.020, BODY2, -0.40, 0.0, 0.0),
            ],
            0.42,
        ),
        WeaponId::Ak47 => (
            vec![
                // receiver + dust cover + rear sight
                part(0.0, 0.000, -0.26, 0.050, 0.070, 0.42, BODY),
                part(0.0, 0.040, -0.24, 0.044, 0.018, 0.30, BODY2),
                part(0.0, 0.052, -0.10, 0.030, 0.020, 0.04, BODY2),
                // gas tube + wood handguard with groove
                part(0.0, 0.045, -0.42, 0.028, 0.028, 0.20, BODY2),
                part(0.0, -0.005, -0.44, 0.052, 0.060, 0.16, WOOD),
                part(0.0, -0.035, -0.44, 0.046, 0.020, 0.14, WOOD_D),
                // front sight block + post
                part(0.0, 0.030, -0.52, 0.024, 0.050, 0.03, BODY2),
                part(0.0, 0.060, -0.52, 0.008, 0.020, 0.008, BODY2),
                // barrel + slant brake
                part(0.0, 0.005, -0.56, 0.022, 0.022, 0.16, BODY2),
                part(0.0, 0.005, -0.65, 0.028, 0.028, 0.04, STEEL),
                // curved magazine: three raked segments
                pr(0.0, -0.075, -0.160, 0.040, 0.100, 0.075, WOOD_D, 0.15, 0.0, 0.0),
                pr(0.0, -0.130, -0.130, 0.038, 0.080, 0.070, WOOD_D, 0.35, 0.0, 0.0),
                pr(0.0, -0.175, -0.085, 0.036, 0.060, 0.065, WOOD_D, 0.55, 0.0, 0.0),
                // grip + trigger guard
                pr(0.0, -0.080, -0.015, 0.038, 0.100, 0.055, WOOD_D, 0.30, 0.0, 0.0),
                part(0.0, -0.045, -0.08, 0.012, 0.025, 0.06, BODY2),
                // stock + buttplate + charging handle
                pr(0.0, -0.020, 0.100, 0.042, 0.070, 0.22, WOOD, -0.06, 0.0, 0.0),
                part(0.0, -0.030, 0.210, 0.046, 0.080, 0.02, BODY2),
                part(0.030, 0.020, -0.20, 0.020, 0.012, 0.03, STEEL),
            ],
            0.68,
        ),
        WeaponId::M4a1s => (
            vec![
                // receiver + picatinny rail with teeth
                part(0.0, 0.000, -0.25, 0.048, 0.065, 0.38, BODY),
                part(0.0, 0.045, -0.28, 0.028, 0.018, 0.30, BODY2),
                part(0.0, 0.056, -0.20, 0.030, 0.006, 0.010, BODY),
                part(0.0, 0.056, -0.26, 0.030, 0.006, 0.010, BODY),
                part(0.0, 0.056, -0.32, 0.030, 0.006, 0.010, BODY),
                part(0.0, 0.062, -0.12, 0.024, 0.016, 0.02, BODY2),
                // front sight base + post
                part(0.0, 0.040, -0.42, 0.024, 0.020, 0.03, BODY2),
                part(0.0, 0.062, -0.42, 0.010, 0.030, 0.012, BODY2),
                // suppressor + rings
                part(0.0, 0.012, -0.52, 0.044, 0.044, 0.24, BODY2),
                part(0.0, 0.012, -0.44, 0.048, 0.048, 0.012, BODY),
                part(0.0, 0.012, -0.60, 0.048, 0.048, 0.012, BODY),
                // straight mag + baseplate
                pr(0.0, -0.080, -0.140, 0.036, 0.130, 0.065, BODY2, 0.08, 0.0, 0.0),
                part(0.0, -0.148, -0.130, 0.040, 0.014, 0.070, BODY),
                // grip + trigger guard
                pr(0.0, -0.075, -0.010, 0.036, 0.100, 0.050, GRIP, 0.25, 0.0, 0.0),
                part(0.0, -0.042, -0.07, 0.012, 0.025, 0.06, BODY2),
                // buffer tube + stock + butt pad
                part(0.0, 0.005, 0.08, 0.032, 0.032, 0.16, BODY),
                part(0.0, -0.010, 0.16, 0.042, 0.080, 0.10, BODY2),
                part(0.0, -0.015, 0.215, 0.046, 0.090, 0.015, GRIP),
                part(0.0, 0.035, 0.02, 0.020, 0.012, 0.04, BODY2),
            ],
            0.68,
        ),
        WeaponId::Awp => (
            vec![
                // green chassis + barrel + muzzle brake
                part(0.0, 0.000, -0.30, 0.052, 0.075, 0.55, GREEN),
                part(0.0, 0.008, -0.66, 0.030, 0.030, 0.30, BODY2),
                part(0.0, 0.008, -0.83, 0.040, 0.040, 0.06, BODY),
                // scope: tube, bells, lenses, mounts, turrets
                part(0.0, 0.095, -0.26, 0.048, 0.048, 0.24, BODY2),
                part(0.0, 0.095, -0.40, 0.058, 0.058, 0.04, BODY),
                part(0.0, 0.095, -0.12, 0.056, 0.056, 0.035, BODY),
                part(0.0, 0.095, -0.421, 0.044, 0.044, 0.004, GLASS),
                part(0.0, 0.095, -0.101, 0.040, 0.040, 0.004, GLASS),
                part(0.0, 0.060, -0.20, 0.020, 0.030, 0.03, BODY2),
                part(0.0, 0.060, -0.32, 0.020, 0.030, 0.03, BODY2),
                part(0.0, 0.125, -0.26, 0.020, 0.020, 0.020, BODY2),
                part(0.030, 0.095, -0.26, 0.020, 0.020, 0.020, BODY2),
                // bolt handle + knob
                part(0.045, 0.030, -0.10, 0.050, 0.014, 0.014, STEEL),
                part(0.070, 0.030, -0.10, 0.018, 0.018, 0.018, STEEL),
                // mag + grip + trigger guard
                part(0.0, -0.075, -0.20, 0.040, 0.090, 0.09, BODY2),
                pr(0.0, -0.075, -0.020, 0.038, 0.100, 0.050, GRIP, 0.25, 0.0, 0.0),
                part(0.0, -0.042, -0.08, 0.012, 0.025, 0.06, BODY2),
                // stock: cheek rest + butt pad
                part(0.0, -0.020, 0.10, 0.050, 0.100, 0.24, GREEN),
                part(0.0, 0.045, 0.12, 0.044, 0.035, 0.16, GREEN),
                part(0.0, -0.030, 0.225, 0.052, 0.110, 0.02, GRIP),
                // folded bipod legs
                pr(0.020, -0.050, -0.50, 0.008, 0.008, 0.14, BODY2, 0.0, 0.0, 0.30),
                pr(-0.020, -0.050, -0.50, 0.008, 0.008, 0.14, BODY2, 0.0, 0.0, -0.30),
            ],
            0.88,
        ),
        WeaponId::He => (
            vec![
                part(0.0, -0.020, -0.14, 0.085, 0.110, 0.085, OLIVE),
                part(0.0, -0.020, -0.14, 0.087, 0.020, 0.087, OLIVE_D),
                part(0.0, 0.045, -0.14, 0.030, 0.030, 0.030, STEEL),
                pr(0.020, 0.040, -0.14, 0.012, 0.050, 0.020, STEEL, 0.0, 0.0, 0.20),
                part(0.035, 0.060, -0.14, 0.020, 0.020, 0.006, STEEL),
            ],
            0.0,
        ),
        WeaponId::Flash => (
            vec![
                part(0.0, -0.020, -0.14, 0.070, 0.100, 0.070, Color::srgb(0.62, 0.63, 0.66)),
                part(0.0, 0.010, -0.14, 0.072, 0.014, 0.072, BODY2),
                part(0.0, -0.050, -0.14, 0.072, 0.014, 0.072, BODY2),
                part(0.0, 0.040, -0.14, 0.026, 0.026, 0.026, STEEL),
                pr(0.018, 0.036, -0.14, 0.010, 0.045, 0.018, STEEL, 0.0, 0.0, 0.20),
            ],
            0.0,
        ),
        WeaponId::Smoke => (
            vec![
                part(0.0, -0.020, -0.14, 0.080, 0.115, 0.080, Color::srgb(0.45, 0.52, 0.58)),
                part(0.0, -0.020, -0.14, 0.082, 0.030, 0.082, Color::srgb(0.30, 0.36, 0.42)),
                part(0.0, 0.048, -0.14, 0.050, 0.020, 0.050, BODY2),
                part(0.0, 0.062, -0.14, 0.024, 0.014, 0.024, STEEL),
                pr(0.020, 0.055, -0.14, 0.010, 0.045, 0.018, STEEL, 0.0, 0.0, 0.20),
            ],
            0.0,
        ),
        WeaponId::C4 => (
            vec![
                part(0.0, -0.030, -0.16, 0.160, 0.090, 0.200, BODY2),
                part(0.0, -0.030, -0.16, 0.162, 0.030, 0.202, Color::srgb(0.55, 0.45, 0.28)),
                part(0.0, 0.020, -0.12, 0.060, 0.016, 0.070, BODY),
                part(-0.015, 0.030, -0.105, 0.012, 0.008, 0.012, Color::srgb(0.20, 0.55, 0.25)),
                part(0.000, 0.030, -0.105, 0.012, 0.008, 0.012, Color::srgb(0.20, 0.55, 0.25)),
                part(0.015, 0.030, -0.105, 0.012, 0.008, 0.012, Color::srgb(0.20, 0.55, 0.25)),
                part(-0.015, 0.030, -0.130, 0.012, 0.008, 0.012, Color::srgb(0.20, 0.55, 0.25)),
                part(0.000, 0.030, -0.130, 0.012, 0.008, 0.012, Color::srgb(0.20, 0.55, 0.25)),
                part(0.015, 0.030, -0.130, 0.012, 0.008, 0.012, Color::srgb(0.85, 0.12, 0.10)),
                part(0.055, 0.020, -0.16, 0.030, 0.015, 0.030, STEEL),
                pr(0.060, 0.000, -0.10, 0.006, 0.006, 0.10, Color::srgb(0.70, 0.15, 0.12), 0.3, 0.0, 0.0),
                pr(0.060, 0.000, -0.22, 0.006, 0.006, 0.10, Color::srgb(0.15, 0.30, 0.60), -0.3, 0.0, 0.0),
            ],
            0.0,
        ),
    }
}

/// Base position of the viewmodel in view space (right-handed viewmodel for
/// cl_righthand 1; mirrored in update for left hand).
pub const VM_BASE: Vec3 = Vec3::new(0.30, -0.30, -0.55);

/// Spring-arm stiffness: position arm (soft, weighty) and rotation arm
/// (stiffer, so recoil recovery reads crisply). Critically damped via c=2√k.
const SPRING_K: f32 = 140.0;
const SPRING_K_ROT: f32 = 260.0;

/// Wrap an angle delta (degrees) into (-180, 180].
fn wrap_pm(mut a: f32) -> f32 {
    while a > 180.0 {
        a -= 360.0;
    }
    while a <= -180.0 {
        a += 360.0;
    }
    a
}

/// (Re)build the weapon assembly when the active weapon changes; animate it
/// every frame (bob / recoil / deploy / reload / muzzle flash).
pub fn update_viewmodel(
    mut commands: Commands,
    camera: Query<Entity, (With<Camera3d>, Without<ViewModelRoot>)>,
    roots: Query<(Entity, &ViewModelRoot)>,
    mut flashes: Query<&mut Visibility, With<VmMuzzleFlash>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<crate::render::GfxCache>,
    world: Res<NetWorld>,
    pred: Option<Res<Prediction>>,
    cfg: Res<crate::config::Config>,
    time: Res<Time>,
    mut spring: ResMut<VmSpring>,
) {
    let Some(pred) = pred.as_ref() else { return };
    let Some(cam) = camera.single().ok() else { return };

    // Active weapon from the authoritative snapshot (falls back to knife).
    let weapon = world.my_snap_state().map(|m| m.weapon_id).unwrap_or(WeaponId::Knife);

    // Rebuild on weapon change.
    let mut current: Option<Entity> = None;
    for (e, root) in roots.iter() {
        if root.weapon != weapon {
            commands.entity(e).despawn();
        } else {
            current = Some(e);
        }
    }
    if current.is_none() {
        let root = commands
            .spawn((ViewModelRoot { weapon }, Transform::from_translation(VM_BASE), ChildOf(cam)))
            .id();
        let (spec, muzzle_z) = weapon_spec(weapon);
        let unit = cache.unit.clone();
        commands.entity(root).with_children(|p| {
            for part in &spec {
                p.spawn((
                    Mesh3d(unit.clone()),
                    MeshMaterial3d(cache.mat(&mut mats, part.color)),
                    Transform::from_translation(part.pos)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, part.rot.x, part.rot.y, part.rot.z))
                        .with_scale(part.size),
                ));
            }
            // Muzzle flash sprite at the barrel tip.
            if muzzle_z > 0.0 {
                p.spawn((
                    VmMuzzleFlash,
                    Mesh3d(unit),
                    MeshMaterial3d(cache.blend_mat(&mut mats, Color::srgba(1.0, 0.85, 0.35, 0.95))),
                    Transform::from_xyz(0.0, 0.01, -muzzle_z).with_scale(Vec3::new(0.14, 0.14, 0.02)),
                    Visibility::Hidden,
                ));
            }
        });
        return;
    }

    // Animate the root.
    let Some(root_e) = current else { return };
    let p = &pred.state;
    let t = time.elapsed_secs();
    let speed = p.horizontal_speed();

    // idle/walk bob
    let bob = if p.on_ground && speed > 20.0 && !pred.scoped {
        Vec3::new(
            (t * speed * 0.02).sin() * 0.008,
            -(t * speed * 0.04).sin().abs() * 0.010,
            0.0,
        )
    } else {
        Vec3::ZERO
    };
    // recoil kick
    let kick = -p.fire.punch_pitch * 0.006;
    let tick = pred.local_tick;
    // deploy: raise from below during deploy time
    let deploy_frac = if p.fire.deploy_end_tick > tick {
        ((p.fire.deploy_end_tick - tick) as f32 / 48.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // reload: dip and tilt
    let reloading = p.fire.reload_end_tick > tick;
    let reload_off = if reloading { -0.16 } else { 0.0 };
    let reload_tilt = if reloading { 0.55 } else { 0.0 };

    let side = if cfg.get_bool("cl_righthand") { 1.0 } else { -1.0 };
    let hidden = !p.alive || world.my_id == 255 || pred.scoped;

    // --- Spring-arm target (view space: x right, y up, -z forward) ---------
    // The bob is a direct additive term; inertia/weight comes from the damped
    // spring below that chases this target every frame. Note: kick/deploy/
    // reload offsets are applied to `pos` after mirroring — same as before.
    let mut target = VM_BASE + bob;
    target.x *= side;

    // Aim-turn lag: fast mouse movement drags the weapon opposite to the turn
    // (the classic "gun trails the view" feel). Bounded so flicks never lose
    // the model off-screen.
    let dt = time.delta_secs().clamp(1.0 / 1000.0, 1.0 / 15.0);
    let dyaw = wrap_pm(p.yaw - spring.last_yaw).to_radians();
    let dpitch = (p.pitch - spring.last_pitch).to_radians();
    spring.last_yaw = p.yaw;
    spring.last_pitch = p.pitch;
    let turn = Vec2::new(-dyaw.max(-0.6).min(0.6), dpitch.max(-0.6).min(0.6)) / dt;
    let drag = (turn * 0.010).clamp(Vec2::splat(-0.045), Vec2::splat(0.045));

    // Recoil kicks the arm back/up and pitches the muzzle up.
    let mut rot_target = drag;
    rot_target.x += (-kick * 0.12).max(-0.35);

    target.y += kick * 0.35 + reload_off - deploy_frac * 0.35;
    target.z += kick * 0.25;

    if !spring.init {
        spring.offset = target;
        spring.rot = rot_target;
        spring.velocity = Vec3::ZERO;
        spring.rot_velocity = Vec2::ZERO;
        spring.init = true;
    }
    let mut off = spring.offset;
    let mut vel = spring.velocity;
    VmSpring::step(&mut off, &mut vel, target, SPRING_K, dt);
    spring.offset = off;
    spring.velocity = vel;
    let mut rp = Vec3::new(spring.rot.x, spring.rot.y, 0.0);
    let mut rv = Vec3::new(spring.rot_velocity.x, spring.rot_velocity.y, 0.0);
    VmSpring::step(&mut rp, &mut rv, Vec3::new(rot_target.x, rot_target.y, 0.0), SPRING_K_ROT, dt);
    spring.rot = rp.xy();
    spring.rot_velocity = rv.xy();

    let mut q = Quat::IDENTITY;
    if side < 0.0 {
        q *= Quat::from_rotation_y(std::f32::consts::PI);
    }
    q *= Quat::from_rotation_x(reload_tilt + deploy_frac * 0.7 + spring.rot.x);
    q *= Quat::from_rotation_z(spring.rot.y);

    let scale = if hidden { 0.0001 } else { 1.0 };
    commands.entity(root_e).insert(Transform {
        translation: spring.offset,
        rotation: q,
        scale: Vec3::splat(scale),
    });

    // Muzzle flash: visible for a couple of ticks after the last shot.
    let fired_recently = tick.saturating_sub(p.fire.last_fire_tick) <= 2
        && weapon != WeaponId::Knife
        && !matches!(weapon, WeaponId::He | WeaponId::Flash | WeaponId::Smoke | WeaponId::C4)
        && !reloading
        && !hidden;
    for mut vis in flashes.iter_mut() {
        *vis = if fired_recently { Visibility::Visible } else { Visibility::Hidden };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_damper_converges() {
        // ТЗ 6.1: offset must settle at the target without oscillating away.
        let mut pos = Vec3::X;
        let mut vel = Vec3::ZERO;
        for _ in 0..240 {
            VmSpring::step(&mut pos, &mut vel, Vec3::ZERO, SPRING_K, 1.0 / 60.0);
        }
        assert!(pos.length() < 1e-3, "offset={pos:?}");
        assert!(vel.length() < 1e-3, "velocity={vel:?}");
    }

    #[test]
    fn spring_lags_then_settles() {
        // A step change in the target is chased smoothly: after a few frames
        // the arm has moved but not arrived (weight), and it never overshoots
        // far past the target (critical damping).
        let mut pos = Vec3::ZERO;
        let mut vel = Vec3::ZERO;
        let target = Vec3::new(0.1, 0.0, 0.0);
        for i in 0..120 {
            VmSpring::step(&mut pos, &mut vel, target, SPRING_K, 1.0 / 60.0);
            if i == 2 {
                assert!(pos.x > 0.0 && pos.x < 0.5 * target.x, "too snappy: {pos:?}");
            }
            assert!(pos.x <= target.x * 1.02, "overshoot at frame {i}: {pos:?}");
        }
        assert!((pos.x - target.x).abs() < 1e-3, "not settled: {pos:?}");
    }

    #[test]
    fn wrap_pm_handles_yaw_seam() {
        assert!((wrap_pm(190.0) - (-170.0)).abs() < 1e-5);
        assert!((wrap_pm(-190.0) - 170.0).abs() < 1e-5);
        assert!((wrap_pm(30.0) - 30.0).abs() < 1e-5);
    }

    #[test]
    fn every_weapon_spec_is_sane() {
        use rust_strike_core::weapons::WeaponId as W;
        for id in [
            W::Knife, W::Glock, W::UspS, W::Deagle, W::Ak47, W::M4a1s, W::Awp, W::He, W::Flash,
            W::Smoke, W::C4,
        ] {
            let (parts, muzzle) = weapon_spec(id);
            assert!(!parts.is_empty(), "{id:?}: empty spec");
            assert!(muzzle >= 0.0, "{id:?}: negative muzzle");
            for p in &parts {
                assert!(p.size.x > 0.0 && p.size.y > 0.0 && p.size.z > 0.0, "{id:?}: non-positive size");
                assert!(p.pos.is_finite() && p.rot.is_finite(), "{id:?}: non-finite transform");
            }
        }
    }
}
