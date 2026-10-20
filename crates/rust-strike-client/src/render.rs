//! 3D rendering: map brushes (flat unlit colors — fastest render path),
//! remote players, grenades, smokes, the bomb, first-person camera and
//! viewmodel.

use bevy::math::primitives::{Cuboid, Sphere};
use bevy::render::alpha::AlphaMode;
use bevy::prelude::*;

use rust_strike_core::map::{BrushKind, Team};

use crate::{Config, NetWorld, Prediction, RenderState};

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

#[derive(Component)]
pub struct MapRoot;

#[derive(Component)]
pub struct PlayerRoot {
    pub id: u8,
}

#[derive(Component)]
pub struct GrenadeRoot {
    pub entity: u32,
}

#[derive(Component)]
pub struct SmokeRoot;

#[derive(Component)]
pub struct BombRoot;

#[derive(Component)]
pub struct ViewModel {
    pub base: Vec3,
}

#[derive(Component)]
pub struct MuzzleFlash;

// ---------------------------------------------------------------------------
// Scene setup
// ---------------------------------------------------------------------------

pub fn setup_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 0,
            ..default()
        },
        Transform::from_xyz(0.0, 900.0, 1200.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Camera2d,
        IsDefaultUiCamera,
        Camera {
            order: 10,
            clear_color: ClearColorConfig::None,
            ..default()
        },
    ));

}

/// Bind UI root to the 2d camera (Bevy renders UI only for bound cameras).
pub fn bind_ui_camera(
    ui_roots: Query<Entity, (With<Node>, Without<ChildOf>)>,
    ui_cam: Query<Entity, With<Camera2d>>,
    mut commands: Commands,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    if let (Ok(root), Ok(cam)) = (ui_roots.single(), ui_cam.single()) {
        commands.entity(root).insert(bevy::ui::UiTargetCamera(cam));
        println!("[ui] bound ui root to camera2d (once)");
        *done = true;
    }
}

/// One-shot scene census printed to stdout (smoke-test diagnostics).
pub fn scene_census(
    cams: Query<(&Camera, &Transform), With<Camera3d>>,
    meshes: Query<(), With<Mesh3d>>,
    nodes: Query<(), With<Node>>,
    texts: Query<(), With<Text>>,
    mut done: Local<u32>,
) {
    if *done >= 8 {
        return;
    }
    *done += 1;
    if *done < 4 {
        return;
    }
    for (_, tf) in cams.iter() {
        println!(
            "[census] cam at {:?} fwd {:?} | mesh3d={} ui={} texts={}",
            tf.translation,
            tf.forward(),
            meshes.iter().count(),
            nodes.iter().count(),
            texts.iter().count()
        );
        break;
    }
}

fn kind_color(kind: BrushKind, i: usize) -> Color {
    let j = ((i as f32 * 0.6180339887) % 0.08) - 0.04;
    let c = match kind {
        BrushKind::Floor => [0.40, 0.385, 0.35],
        BrushKind::Wall => [0.70, 0.63, 0.48],
        BrushKind::Crate => [0.50, 0.34, 0.19],
        BrushKind::Metal => [0.43, 0.45, 0.48],
        BrushKind::Steps => [0.60, 0.545, 0.43],
    };
    Color::srgb(
        (c[0] + j).clamp(0.0, 1.0),
        (c[1] + j).clamp(0.0, 1.0),
        (c[2] + j).clamp(0.0, 1.0),
    )
}

/// (Re)build map geometry when a new map is loaded.
pub fn update_map(
    mut commands: Commands,
    mut world: ResMut<NetWorld>,
    existing: Query<Entity, With<MapRoot>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    let Some(map) = world.map.clone() else { return };
    if world.loaded_map_rendered == map.name && !existing.is_empty() {
        return;
    }
    for e in existing.iter() {
        commands.entity(e).despawn();
    }
    world.loaded_map_rendered = map.name.clone();
    println!("[map] building '{}' ({} brushes)", map.name, map.brushes.len());

    let unit: Handle<Mesh> = meshes.add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
    for (i, b) in map.brushes.iter().enumerate() {
        let size = b.max - b.min;
        let center = (b.max + b.min) * 0.5;
        let mat = mats.add(StandardMaterial {
            base_color: kind_color(b.kind, i),
            unlit: true,
            ..default()
        });
        commands.spawn((
            MapRoot,
            Mesh3d(unit.clone()),
            MeshMaterial3d(mat),
            Transform::from_translation(center).with_scale(size),
        ));
    }

    // Translucent site markers.
    for z in &map.zones {
        let color = match z.kind {
            rust_strike_core::map::ZoneKind::SiteA => Color::srgba(0.95, 0.55, 0.15, 0.08),
            rust_strike_core::map::ZoneKind::SiteB => Color::srgba(0.25, 0.55, 0.95, 0.08),
            _ => continue,
        };
        let size = z.max - z.min;
        let center = (z.max + z.min) * 0.5;
        let mat = mats.add(StandardMaterial {
            base_color: color,
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        let unit2 = unit.clone();
        commands.spawn((MapRoot, Mesh3d(unit2), MeshMaterial3d(mat), Transform::from_translation(center).with_scale(size)));
    }
}

/// Interpolated remote player view (owned by RenderState in main).
#[derive(Clone, Copy)]
pub struct PlayerView {
    pub id: u8,
    pub team: Option<Team>,
    pub pos: glam::Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub ducking: bool,
    pub alive: bool,
    pub health: i32,
    pub has_bomb: bool,
    pub has_c4_visible: bool,
}

fn team_color(team: Option<Team>) -> Color {
    match team {
        Some(Team::T) => Color::srgb(0.86, 0.56, 0.18),
        Some(Team::CT) => Color::srgb(0.25, 0.47, 0.88),
        None => Color::srgb(0.5, 0.5, 0.5),
    }
}

/// Spawn/despawn remote player bodies.
pub fn spawn_players(
    mut commands: Commands,
    rs: Res<RenderState>,
    world: Res<NetWorld>,
    existing: Query<(Entity, &PlayerRoot)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    for (e, pr) in existing.iter() {
        let keep = rs.players.iter().any(|v| v.id == pr.id && v.alive);
        if !keep {
            commands.entity(e).despawn();
        }
    }
    for v in &rs.players {
        if !v.alive || v.id == world.my_id {
            continue;
        }
        if existing.iter().any(|(_, pr)| pr.id == v.id) {
            continue;
        }
        let color = team_color(v.team);
        let root = commands.spawn(PlayerRoot { id: v.id }).id();
        let body_h = rust_strike_core::consts::HULL_STAND_HEIGHT;
        let unit = meshes.add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
        let body_mat = mats.add(StandardMaterial { base_color: color, unlit: true, ..default() });
        let head_mat = mats.add(StandardMaterial { base_color: Color::srgb(0.95, 0.85, 0.75), unlit: true, ..default() });
        let gun_mat = mats.add(StandardMaterial { base_color: Color::srgb(0.13, 0.13, 0.14), unlit: true, ..default() });
        commands.entity(root).with_children(|p| {
            p.spawn((
                Mesh3d(unit.clone()),
                MeshMaterial3d(body_mat),
                Transform::from_xyz(0.0, (body_h - 14.0) / 2.0 + 8.0, 0.0).with_scale(Vec3::new(30.0, body_h - 14.0, 20.0)),
            ));
            p.spawn((
                Mesh3d(unit.clone()),
                MeshMaterial3d(head_mat),
                Transform::from_xyz(0.0, body_h - 6.0, 0.0).with_scale(Vec3::splat(11.0)),
            ));
            p.spawn((
                Mesh3d(unit),
                MeshMaterial3d(gun_mat),
                Transform::from_xyz(10.0, body_h * 0.55, -14.0).with_scale(Vec3::new(4.0, 4.0, 26.0)),
            ));
        });
    }
}

/// Update player transforms from the interpolated view.
pub fn move_players(mut q: Query<(&PlayerRoot, &mut Transform)>, rs: Res<RenderState>) {
    for (pr, mut tf) in q.iter_mut() {
        if let Some(v) = rs.players.iter().find(|v| v.id == pr.id) {
            let h = if v.ducking { rust_strike_core::consts::HULL_DUCK_HEIGHT } else { rust_strike_core::consts::HULL_STAND_HEIGHT };
            tf.translation = Vec3::new(v.pos.x, v.pos.y, v.pos.z);
            tf.rotation = Quat::from_rotation_y(-v.yaw.to_radians() - std::f32::consts::FRAC_PI_2);
            tf.scale = Vec3::new(1.0, h / rust_strike_core::consts::HULL_STAND_HEIGHT, 1.0);
        }
    }
}

/// Grenades / smokes / bomb entities.
pub fn update_fx(
    mut commands: Commands,
    rs: Res<RenderState>,
    grenades: Query<(Entity, &GrenadeRoot)>,
    smokes: Query<Entity, With<SmokeRoot>>,
    bombs: Query<Entity, With<BombRoot>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    time: Res<Time>,
) {
    // Grenades.
    let sphere: Handle<Mesh> = meshes.add(Mesh::from(Sphere::new(1.0)));
    let mut seen = std::collections::HashSet::new();
    for (kind, pos) in rs.grenades.iter().map(|(_, k, p)| (k, p)) {
        seen.insert(());
        let _ = (kind, pos);
    }
    // (re)simplify: despawn all, respawn few — grenade count is tiny.
    for (e, _) in grenades.iter() {
        commands.entity(e).despawn();
    }
    for (entity_id, kind, pos) in &rs.grenades {
        let color = match kind {
            rust_strike_core::grenades::NadeKind::He => Color::srgb(0.2, 0.35, 0.2),
            rust_strike_core::grenades::NadeKind::Flash => Color::srgb(0.85, 0.85, 0.9),
            rust_strike_core::grenades::NadeKind::Smoke => Color::srgb(0.6, 0.6, 0.62),
        };
        commands
            .spawn((
                GrenadeRoot { entity: *entity_id },
                Mesh3d(sphere.clone()),
                MeshMaterial3d(mats.add(StandardMaterial { base_color: color, unlit: true, ..default() })),
                Transform::from_translation(*pos).with_scale(Vec3::splat(rust_strike_core::consts::GRENADE_RADIUS * 2.0)),
            ))
            .insert(Name::new("grenade"));
    }

    // Smokes.
    let smoke_count = rs.smokes.len();
    let have: Vec<Entity> = smokes.iter().collect();
    for e in have.iter().skip(smoke_count) {
        commands.entity(*e).despawn();
    }
    for (i, (pos, alpha)) in rs.smokes.iter().enumerate() {
        let mat = mats.add(StandardMaterial {
            base_color: Color::srgba(0.82, 0.83, 0.85, *alpha),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        if let Some(e) = have.get(i) {
            commands
                .entity(*e)
                .insert(Transform::from_translation(*pos + Vec3::new(0.0, rust_strike_core::consts::SMOKE_RADIUS * 0.55, 0.0))
                    .with_scale(Vec3::splat(rust_strike_core::consts::SMOKE_RADIUS * 2.0)))
                .insert(MeshMaterial3d(mat.clone()));
            let _ = mat;
        } else {
            commands.spawn((
                SmokeRoot,
                Mesh3d(sphere.clone()),
                MeshMaterial3d(mat),
                Transform::from_translation(*pos + Vec3::new(0.0, rust_strike_core::consts::SMOKE_RADIUS * 0.55, 0.0))
                    .with_scale(Vec3::splat(rust_strike_core::consts::SMOKE_RADIUS * 2.0)),
            ));
        }
    }

    // Bomb.
    let bomb_pos = rs.bomb_pos;
    if bomb_pos.is_none() {
        for e in bombs.iter() {
            commands.entity(e).despawn();
        }
    } else if bombs.is_empty() {
        if let Some(pos) = bomb_pos {
            commands.spawn((
                BombRoot,
                Mesh3d(meshes.add(Mesh::from(Cuboid::new(12.0, 8.0, 8.0)))),
                MeshMaterial3d(mats.add(StandardMaterial { base_color: Color::srgb(0.85, 0.12, 0.1), unlit: true, ..default() })),
                Transform::from_translation(pos + Vec3::new(0.0, 6.0, 0.0)),
            ));
        }
    } else if let Some(pos) = bomb_pos {
        let pulse = 1.0 + ((time.elapsed_secs() * 6.0).sin() * 0.12 + 0.12) * rs.bomb_expl_in.clamp(0.0, 1.0);
        for e in bombs.iter() {
            commands
                .entity(e)
                .insert(Transform::from_translation(pos + Vec3::new(0.0, 6.0, 0.0)).with_scale(Vec3::splat(pulse)));
        }
    }
    let _ = seen;
}

/// First-person camera; menu orbit when not playing.
pub fn update_camera(
    mut q: Query<(&mut Transform, &mut Projection), (With<Camera3d>, Without<ViewModel>)>,
    pred: Option<Res<Prediction>>,
    rs: Res<RenderState>,
    state: Res<State<crate::AppState>>,
    time: Res<Time>,
) {
    use crate::sim::Prediction as P;
    let Ok((mut tf, mut proj)) = q.single_mut() else { return };

    if state.get() != &crate::AppState::Playing {
        let t = time.elapsed_secs() * 0.06;
        let r = 1600.0;
        tf.translation = Vec3::new(t.cos() * r, 1000.0, t.sin() * r);
        tf.look_at(Vec3::ZERO, Vec3::Y);
        if let Projection::Perspective(p) = proj.as_mut() {
            p.fov = std::f32::consts::FRAC_PI_3;
        }
        return;
    }

    let Some(pred) = pred.as_ref() else { return };
    let p = &pred.state;
    // Smooth between the last two predicted ticks (tickrate 128 vs any fps).
    let frac = (pred.accum * 128.0).clamp(0.0, 1.0);
    let smooth_origin = pred.prev_origin.lerp(p.origin, frac);
    let has_mate = rs.players.iter().any(|v| v.alive && v.team == p.team);
    if !p.alive && !has_mate {
        // Not spawned yet (spectator without teammates): keep orbiting the map.
        let t = time.elapsed_secs() * 0.06;
        let r = 1600.0;
        tf.translation = Vec3::new(t.cos() * r, 1000.0, t.sin() * r);
        tf.look_at(Vec3::ZERO, Vec3::Y);
        if let Projection::Perspective(per) = proj.as_mut() {
            per.fov = std::f32::consts::FRAC_PI_3;
        }
        return;
    }
    if p.alive {
        let eye = smooth_origin + Vec3::new(0.0, p.eye_height(), 0.0);
        let (pitch, yaw) = (p.pitch + p.fire.punch_pitch, p.yaw + p.fire.punch_yaw);
        let dir = rust_strike_core::math::angle_vectors(pitch, yaw);
        tf.translation = Vec3::new(eye.x, eye.y, eye.z);
        let at = tf.translation + dir;
        tf.look_at(at, Vec3::Y);
    } else if let Some(mate) = rs.players.iter().find(|v| v.alive && v.team == p.team) {
        let dir = rust_strike_core::math::angle_vectors(mate.pitch, mate.yaw);
        let eye = mate.pos + Vec3::new(0.0, rust_strike_core::consts::EYE_STAND, 0.0);
        tf.translation = Vec3::new(eye.x, eye.y, eye.z);
        let at = tf.translation + dir;
        tf.look_at(at, Vec3::Y);
    }

    let aspect = 16.0 / 9.0;
    let hfov = match p.fire.zoom {
        1 => rust_strike_core::consts::ZOOM_FOV_1,
        2 => rust_strike_core::consts::ZOOM_FOV_2,
        _ => rust_strike_core::consts::DEFAULT_HFOV,
    };
    let vfov = 2.0 * ((0.5 * hfov.to_radians()).tan() / aspect).atan();
    if let Projection::Perspective(per) = proj.as_mut() {
        per.fov = vfov;
    }
}

/// Two-box viewmodel with movement bob and recoil kick.
pub fn update_viewmodel(
    mut commands: Commands,
    cams: Query<Entity, (With<Camera3d>, Without<ViewModel>)>,
    mut vm: Query<(Entity, &mut Transform, &ViewModel)>,
    pred: Option<Res<Prediction>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    cfg: Res<Config>,
    time: Res<Time>,
    world: Res<NetWorld>,
) {
    if vm.is_empty() {
        if let Ok(cam) = cams.single() {
            commands.entity(cam).with_children(|p| {
                let unit: Handle<Mesh> = meshes.add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
                let base_gun = Vec3::new(0.28, -0.26, -0.7);
                let scale_gun = Vec3::new(0.055, 0.07, 0.55);
                let dark = mats.add(StandardMaterial { base_color: Color::srgb(0.11, 0.11, 0.12), unlit: true, ..default() });
                let wood = mats.add(StandardMaterial { base_color: Color::srgb(0.18, 0.15, 0.11), unlit: true, ..default() });
                p.spawn((ViewModel { base: base_gun }, Mesh3d(unit.clone()), MeshMaterial3d(dark), Transform::from_translation(base_gun).with_scale(scale_gun)));
                let base_mag = Vec3::new(0.28, -0.36, -0.5);
                p.spawn((ViewModel { base: base_mag }, Mesh3d(unit), MeshMaterial3d(wood), Transform::from_translation(base_mag).with_scale(Vec3::new(0.045, 0.16, 0.1))));
            });
        }
    }

    let Some(pred) = pred.as_ref() else { return };
    let speed = pred.state.horizontal_speed();
    let t = time.elapsed_secs();
    let bob = if pred.state.on_ground && speed > 20.0 && !pred.scoped {
        Vec3::new((t * speed * 0.02).sin() * 0.006, -(t * speed * 0.04).sin().abs() * 0.008, 0.0)
    } else {
        Vec3::ZERO
    };
    let kick = -pred.state.fire.punch_pitch * 0.005;
    let side = if cfg.get_bool("cl_righthand") { 1.0 } else { -1.0 };
    let hidden = !pred.state.alive || world.my_id == 255 || pred.scoped;
    for (_, mut tf, meta) in vm.iter_mut() {
        let x = meta.base.x * side + bob.x;
        let y = meta.base.y + bob.y + meta.base.y.abs() * kick;
        let z = meta.base.z + kick * 0.15;
        tf.translation = Vec3::new(x, y, z);
    }
    // Hide whole viewmodel when dead/scoped: scale to 0.
    for (_, mut tf, meta) in vm.iter_mut() {
        let s = if hidden { 0.0001 } else { 1.0 };
        let base_scale = if meta.base.z < -0.6 { Vec3::new(0.055, 0.07, 0.55) } else { Vec3::new(0.045, 0.16, 0.1) };
        tf.scale = base_scale * s;
    }
}
