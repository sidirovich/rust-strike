//! 3D rendering: map brushes (flat unlit colors — fastest render path),
//! remote players, grenades, smokes, the bomb, first-person camera and
//! viewmodel.

use bevy::math::primitives::{Cuboid, Sphere};
use bevy::render::alpha::AlphaMode;
use bevy::prelude::*;

use rust_strike_core::map::{BrushKind, Team};
use crate::textures::{self, TILE_UNITS};

use crate::{NetWorld, Prediction, RenderState};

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
pub struct GrenadeRoot;

#[derive(Component)]
pub struct SmokeRoot;

#[derive(Component)]
pub struct SmokePuff;

#[derive(Component)]
pub struct BombRoot;

/// Shared mesh/material cache. Before this, `update_fx` allocated a fresh
/// sphere mesh EVERY Update frame and every spawn allocated per-part
/// materials that were never released — asset memory grew for the whole
/// session. All flat unlit materials and the two primitive meshes are now
/// created once and reused; keyed by sRGBA8 so the set stays bounded.
#[derive(Resource)]
pub struct GfxCache {
    pub unit: Handle<Mesh>,
    pub sphere: Handle<Mesh>,
    mats: std::collections::HashMap<[u8; 4], Handle<StandardMaterial>>,
}

impl FromWorld for GfxCache {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let unit = meshes.add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
        let sphere = meshes.add(Mesh::from(Sphere::new(1.0)));
        GfxCache { unit, sphere, mats: std::collections::HashMap::new() }
    }
}

impl GfxCache {
    fn key(c: Color) -> [u8; 4] {
        let s = c.to_srgba();
        [
            (s.red * 255.0).round() as u8,
            (s.green * 255.0).round() as u8,
            (s.blue * 255.0).round() as u8,
            (s.alpha * 255.0).round() as u8,
        ]
    }

    /// Flat unlit material for a solid color (cached).
    pub fn mat(&mut self, mats: &mut Assets<StandardMaterial>, c: Color) -> Handle<StandardMaterial> {
        let k = Self::key(c);
        self.mats
            .entry(k)
            .or_insert_with(|| {
                mats.add(StandardMaterial { base_color: c, unlit: true, ..default() })
            })
            .clone()
    }

    /// Unlit alpha-blended material (smokes, flashes); alpha is part of the key.
    pub fn blend_mat(&mut self, mats: &mut Assets<StandardMaterial>, c: Color) -> Handle<StandardMaterial> {
        let k = Self::key(c);
        self.mats
            .entry(k)
            .or_insert_with(|| {
                mats.add(StandardMaterial {
                    base_color: c,
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    ..default()
                })
            })
            .clone()
    }
}

/// Handles owned by the current map build, released on rebuild.
#[derive(Resource, Default)]
pub struct MapAssets {
    mats: Vec<Handle<StandardMaterial>>,
    images: Vec<Handle<Image>>,
    meshes: Vec<Handle<Mesh>>,
}

// ---------------------------------------------------------------------------
// Battle feedback FX (wave 1): tracers, decals, sparks, blood, flashes,
// explosions, corpse fall. Fed by audio::dispatch_game_events (the single
// consumer of world.events), aged/despawned by update_battle_fx.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Tracer {
    pub a: Vec3,
    pub b: Vec3,
    pub birth: f32,
}

#[derive(Clone, Copy)]
pub struct Decal {
    pub pos: Vec3,
    pub normal: Vec3,
    pub birth: f32,
}

#[derive(Clone, Copy)]
pub struct Spark {
    pub pos: Vec3,
    pub vel: Vec3,
    pub birth: f32,
}

#[derive(Clone, Copy)]
pub struct Puff {
    pub pos: Vec3,
    pub birth: f32,
    pub color: Color,
    pub size: f32,
    pub life: f32,
}

#[derive(Clone, Copy)]
pub struct Corpse {
    pub pos: Vec3,
    pub yaw: f32,
    pub team: Option<Team>,
    pub birth: f32,
}

#[derive(Resource, Default)]
pub struct BattleFx {
    pub tracers: Vec<Tracer>,
    pub decals: Vec<Decal>,
    pub sparks: Vec<Spark>,
    pub puffs: Vec<Puff>,
    pub corpses: Vec<Corpse>,
    /// Screen-shake energy (decays in update_camera).
    pub shake: f32,
    pub tracer_seq: u32,
}

impl BattleFx {
    pub fn tracer(&mut self, a: Vec3, b: Vec3, now: f32) {
        self.tracer_seq += 1;
        // CS-style: not every round draws a tracer.
        if self.tracer_seq % 3 != 0 {
            return;
        }
        self.tracers.push(Tracer { a, b, birth: now });
        if self.tracers.len() > 24 {
            self.tracers.remove(0);
        }
    }

    pub fn impact(&mut self, pos: Vec3, normal: Vec3, now: f32) {
        self.decals.push(Decal { pos, normal, birth: now });
        if self.decals.len() > 64 {
            self.decals.remove(0);
        }
        for i in 0..3 {
            let j = (pos.x * 13.0 + pos.y * 7.0 + i as f32 * 31.0).sin();
            let k = (pos.z * 17.0 + i as f32 * 57.0).cos();
            self.sparks.push(Spark {
                pos,
                vel: normal * 120.0 + Vec3::new(j * 90.0, 60.0 + k * 40.0, k * 90.0),
                birth: now,
            });
        }
        if self.sparks.len() > 96 {
            self.sparks.drain(0..self.sparks.len() - 96);
        }
    }

    pub fn explosion(&mut self, pos: Vec3, now: f32, big: bool) {
        self.puffs.push(Puff { pos, birth: now, color: Color::srgba(1.0, 0.75, 0.3, 0.9), size: if big { 90.0 } else { 50.0 }, life: 0.18 });
        self.puffs.push(Puff { pos: pos + Vec3::Y * 20.0, birth: now, color: Color::srgba(0.35, 0.33, 0.30, 0.55), size: if big { 150.0 } else { 90.0 }, life: 1.1 });
        if self.puffs.len() > 64 {
            self.puffs.remove(0);
        }
    }
}

#[derive(Component)]
pub struct FxEntity {
    birth: f32,
    life: f32,
    kind: FxKind,
}

#[derive(Clone, Copy, PartialEq)]
enum FxKind {
    Tracer,
    Decal,
    Spark,
    Puff,
    Corpse,
}

/// Age out FX entities; spawn corpses for fresh death entries.
pub fn update_battle_fx(
    mut commands: Commands,
    mut fx: ResMut<BattleFx>,
    existing: Query<(Entity, &FxEntity)>,
    mut cache: ResMut<GfxCache>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    time: Res<Time>,
    cfg: Res<crate::config::Config>,
) {
    let now = time.elapsed_secs();
    for (e, fxe) in existing.iter() {
        if now - fxe.birth > fxe.life {
            commands.entity(e).despawn();
        }
    }
    // Tracers: thin stretched cube from a to b.
    for t in fx.tracers.drain(..) {
        let mid = (t.a + t.b) * 0.5;
        let d = t.b - t.a;
        let len = d.length();
        if len < 1.0 {
            continue;
        }
        let q = Quat::from_rotation_arc(Vec3::Z, d / len);
        commands.spawn((
            FxEntity { birth: t.birth, life: 0.10, kind: FxKind::Tracer },
            Mesh3d(cache.unit.clone()),
            MeshMaterial3d(cache.blend_mat(&mut mats, Color::srgba(1.0, 0.9, 0.55, 0.7))),
            Transform::from_translation(mid).with_rotation(q).with_scale(Vec3::new(0.7, 0.7, len)),
        ));
    }
    for d in fx.decals.drain(..) {
        let q = Quat::from_rotation_arc(Vec3::Z, d.normal);
        commands.spawn((
            FxEntity { birth: d.birth, life: 20.0, kind: FxKind::Decal },
            Mesh3d(cache.unit.clone()),
            MeshMaterial3d(cache.mat(&mut mats, Color::srgb(0.13, 0.12, 0.11))),
            Transform::from_translation(d.pos + d.normal * 0.4).with_rotation(q).with_scale(Vec3::new(5.0, 5.0, 0.4)),
        ));
    }
    for s in fx.sparks.drain(..) {
        commands.spawn((
            FxEntity { birth: s.birth, life: 0.25, kind: FxKind::Spark },
            Mesh3d(cache.unit.clone()),
            MeshMaterial3d(cache.mat(&mut mats, Color::srgb(1.0, 0.85, 0.4))),
            Transform::from_translation(s.pos).with_scale(Vec3::splat(1.6)),
            SparkVel(s.vel),
        ));
    }
    let blood_on = cfg.get_f32("cl_blood") > 0.5;
    for p in fx.puffs.drain(..) {
        if !blood_on && p.color.to_srgba().red > 0.5 && p.color.to_srgba().green < 0.3 {
            continue;
        }
        commands.spawn((
            FxEntity { birth: p.birth, life: p.life, kind: FxKind::Puff },
            Mesh3d(cache.sphere.clone()),
            MeshMaterial3d(cache.blend_mat(&mut mats, p.color)),
            Transform::from_translation(p.pos).with_scale(Vec3::splat(p.size * 0.4)),
            PuffGrow(p.size),
        ));
    }
    for c in fx.corpses.drain(..) {
        let pal = soldier_palette(c.team);
        let root = commands
            .spawn((
                FxEntity { birth: c.birth, life: 1.6, kind: FxKind::Corpse },
                Transform::from_translation(c.pos + Vec3::Y * 6.0)
                    .with_rotation(Quat::from_rotation_y(-c.yaw.to_radians() - std::f32::consts::FRAC_PI_2)),
            ))
            .id();
        let unit = cache.unit.clone();
        let torso = cache.mat(&mut mats, pal.uniform);
        let head = cache.mat(&mut mats, pal.helmet);
        let legs = cache.mat(&mut mats, pal.pants);
        commands.entity(root).with_children(|p| {
            // fallen soldier: torso flat, head to the side, legs folded
            p.spawn((Mesh3d(unit.clone()), MeshMaterial3d(torso), Transform::from_xyz(0.0, 0.0, 0.0).with_scale(Vec3::new(24.0, 10.0, 14.0))));
            p.spawn((Mesh3d(unit.clone()), MeshMaterial3d(head), Transform::from_xyz(0.0, 2.0, -16.0).with_scale(Vec3::new(11.0, 9.0, 11.0))));
            p.spawn((Mesh3d(unit.clone()), MeshMaterial3d(legs), Transform::from_xyz(0.0, -1.0, 18.0).with_scale(Vec3::new(18.0, 8.0, 26.0))));
        });
    }
}

#[derive(Component)]
pub struct SparkVel(Vec3);

#[derive(Component)]
pub struct PuffGrow(f32);

/// Integrate spark gravity and puff growth each frame.
pub fn animate_battle_fx(
    mut q: Query<(&FxEntity, &mut Transform, Option<&SparkVel>, Option<&PuffGrow>)>,
    time: Res<Time>,
) {
    let now = time.elapsed_secs();
    let dt = time.delta_secs();
    for (fxe, mut tf, vel, grow) in q.iter_mut() {
        let age = now - fxe.birth;
        if let Some(v) = vel {
            tf.translation += v.0 * dt;
            tf.translation.y -= 400.0 * age * dt;
        }
        if let Some(g) = grow {
            let k = (age / fxe.life).clamp(0.0, 1.0);
            tf.scale = Vec3::splat(g.0 * (0.4 + 0.6 * k));
        }
        if fxe.kind == FxKind::Corpse {
            // settle onto the floor over a third of a second
            let k = (age / 0.35).clamp(0.0, 1.0);
            tf.translation.y = 6.0 - 2.0 * k;
        }
    }
}

/// Interpolated remote player view (owned by RenderState in main).
#[derive(Clone, Copy)]
pub struct PlayerView {
    pub id: u8,
    /// Interpolated horizontal speed (for the run cycle).
    pub speed: f32,
    pub on_ground: bool,
    pub team: Option<Team>,
    pub pos: glam::Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub ducking: bool,
    pub alive: bool,
    pub health: i32,
    pub has_bomb: bool,
    pub has_c4_visible: bool,
    pub weapon: rust_strike_core::weapons::WeaponId,
}

// ---------------------------------------------------------------------------
// Scene setup
// ---------------------------------------------------------------------------

pub fn setup_scene(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 0,
            ..default()
        },
        // Spatial audio listener: panning of positional sounds follows the view.
        SpatialListener::default(),
        Projection::Perspective(bevy::camera::PerspectiveProjection {
            // far plane: map is 4200u across, spawns 2300u apart — the Bevy
            // default of 1000 made remote players invisible.
            far: 8192.0,
            // near must stay small: the first-person viewmodel lives 0.3–1.4
            // units from the camera and a 1.0 near plane clips it away.
            near: 0.1,
            ..default()
        }),
        // BattleBit-style soft distance fog matching the horizon color.
        bevy::pbr::DistanceFog {
            color: Color::srgb(0.78, 0.87, 0.95),
            falloff: bevy::pbr::FogFalloff::Exponential { density: 0.00016 },
            ..default()
        },
        Transform::from_xyz(0.0, 900.0, 1200.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // "Flat + shadows" lighting: strong ambient keeps the faceted style,
    // one directional sun casts real shadows (buildings, crates, soldiers).
    commands.insert_resource(bevy::light::AmbientLight {
        color: Color::srgb(0.92, 0.95, 1.0),
        brightness: 2.6,
        ..default()
    });
    commands.spawn((
        bevy::light::DirectionalLight {
            color: Color::srgb(1.0, 0.97, 0.9),
            illuminance: 3200.0,
            shadows_enabled: true,
            ..default()
        },
        bevy::light::CascadeShadowConfig {
            bounds: vec![900.0, 2400.0, 5200.0],
            overlap_proportion: 0.2,
            minimum_distance: 0.5,
        },
        Transform::from_xyz(1800.0, 2800.0, -1200.0).looking_at(Vec3::ZERO, Vec3::Y),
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
    mut last_count: Local<u32>,
    mut prints: Local<u32>,
) {
    let count = meshes.iter().count() as u32;
    if count == *last_count || *prints >= 14 {
        return;
    }
    *last_count = count;
    *prints += 1;
    for (_, tf) in cams.iter() {
        println!(
            "[census] mesh3d={} ui={} texts={} cam=({:.0},{:.0},{:.0})",
            count,
            nodes.iter().count(),
            texts.iter().count(),
            tf.translation.x, tf.translation.y, tf.translation.z
        );
        break;
    }
}

/// Build a box mesh with world-scaled UVs (one texture tile per TILE_UNITS)
/// and per-face vertex brightness — a baked "sun from +X" look that keeps the
/// flat BattleBit style while giving geometry depth without dynamic lights.
pub fn textured_box_mesh(size: Vec3, tile: f32) -> Mesh {
    let h = size * 0.5;
    // (normal, u-axis, v-axis, extent along n, along u, along v, face shade)
    let faces: [([f32; 3], [f32; 3], [f32; 3], f32, f32, f32, f32); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], h.x, h.z, h.y, 1.00),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], h.x, h.z, h.y, 0.94),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], h.y, h.x, h.z, 1.03),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], h.y, h.x, h.z, 0.88),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], h.z, h.x, h.y, 0.98),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], h.z, h.x, h.y, 0.92),
    ];
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(24);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(24);
    let mut indices: Vec<u32> = Vec::with_capacity(36);
    for (fi, (n, u, v, an, au, av, shade)) in faces.iter().enumerate() {
        let base = fi as u32 * 4;
        let n = Vec3::from_array(*n);
        let u = Vec3::from_array(*u);
        let vv = Vec3::from_array(*v);
        let corners = [
            n * an - u * au - vv * av,
            n * an + u * au - vv * av,
            n * an + u * au + vv * av,
            n * an - u * au + vv * av,
        ];
        let du = (au * 2.0 / tile).max(0.05);
        let dv = (av * 2.0 / tile).max(0.05);
        let face_uv = [[0.0, 0.0], [du, 0.0], [du, dv], [0.0, dv]];
        for (ci, c) in corners.iter().enumerate() {
            positions.push(c.to_array());
            normals.push([n.x, n.y, n.z]);
            uvs.push(face_uv[ci]);
            colors.push([*shade, *shade, *shade, 1.0]);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    mesh
}

/// BattleBit-style bright palette per brush kind.
fn kind_tint(kind: BrushKind) -> Color {
    match kind {
        BrushKind::Floor => Color::srgb(1.0, 0.98, 0.92),
        BrushKind::Wall => Color::srgb(1.0, 1.0, 1.02),
        BrushKind::Crate => Color::srgb(1.05, 1.0, 0.95),
        BrushKind::Metal => Color::srgb(1.0, 1.02, 1.06),
        BrushKind::Steps => Color::srgb(0.98, 0.98, 1.0),
        BrushKind::Roof => Color::srgb(1.0, 1.0, 1.0),
    }
}

/// (Re)build map geometry: textured, tiled, with baked face shading.
/// Old map assets are released on rebuild (no leak across map changes).
pub fn update_map(
    mut commands: Commands,
    mut world: ResMut<NetWorld>,
    existing: Query<Entity, With<MapRoot>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<bevy::image::Image>>,
    mut map_assets: ResMut<MapAssets>,
    mut cache: ResMut<GfxCache>,
) {
    let Some(map) = world.map.clone() else { return };
    if world.loaded_map_rendered == map.name && !existing.is_empty() {
        return;
    }
    for e in existing.iter() {
        commands.entity(e).despawn();
    }
    for h in map_assets.mats.drain(..) {
        mats.remove(&h);
    }
    for h in map_assets.images.drain(..) {
        images.remove(&h);
    }
    for h in map_assets.meshes.drain(..) {
        meshes.remove(&h);
    }
    world.loaded_map_rendered = map.name.clone();
    println!("[map] building '{}' ({} brushes)", map.name, map.brushes.len());

    let tex = textures::build(&mut images);
    map_assets.images.extend([
        tex.floor.clone(),
        tex.concrete.clone(),
        tex.wood.clone(),
        tex.metal.clone(),
        tex.roof.clone(),
    ]);
    let mut mk_mat = |img: &Handle<bevy::image::Image>, tint: Color| {
        let h = mats.add(StandardMaterial {
            base_color_texture: Some(img.clone()),
            base_color: tint,
            unlit: true,
            ..default()
        });
        map_assets.mats.push(h.clone());
        h
    };
    let mats_by_kind = [
        (BrushKind::Floor, mk_mat(&tex.floor, kind_tint(BrushKind::Floor))),
        (BrushKind::Wall, mk_mat(&tex.concrete, kind_tint(BrushKind::Wall))),
        (BrushKind::Crate, mk_mat(&tex.wood, kind_tint(BrushKind::Crate))),
        (BrushKind::Metal, mk_mat(&tex.metal, kind_tint(BrushKind::Metal))),
        (BrushKind::Steps, mk_mat(&tex.concrete, kind_tint(BrushKind::Steps))),
        (BrushKind::Roof, mk_mat(&tex.roof, kind_tint(BrushKind::Roof))),
    ];

    for b in map.brushes.iter() {
        let size = b.max - b.min;
        if size.x <= 0.0 || size.y <= 0.0 || size.z <= 0.0 {
            continue;
        }
        let center = (b.max + b.min) * 0.5;
        let mesh = meshes.add(textured_box_mesh(size, TILE_UNITS));
        map_assets.meshes.push(mesh.clone());
        let mat = mats_by_kind
            .iter()
            .find(|(k, _)| *k == b.kind)
            .map(|(_, m)| m.clone())
            .unwrap_or_else(|| mats_by_kind[1].1.clone());
        commands.spawn((
            MapRoot,
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            Transform::from_translation(center),
        ));
    }

    // Translucent site markers (shared unit cube + cached blend materials).
    for z in &map.zones {
        let color = match z.kind {
            rust_strike_core::map::ZoneKind::SiteA => Color::srgba(0.95, 0.55, 0.15, 0.10),
            rust_strike_core::map::ZoneKind::SiteB => Color::srgba(0.25, 0.55, 0.95, 0.10),
            _ => continue,
        };
        let size = z.max - z.min;
        let center = (z.max + z.min) * 0.5;
        let mat = cache.blend_mat(&mut mats, color);
        commands.spawn((
            MapRoot,
            Mesh3d(cache.unit.clone()),
            MeshMaterial3d(mat),
            Transform::from_translation(center).with_scale(size),
        ));
    }
}

/// Spawn/despawn remote player bodies.
/// Blocky low-poly soldier in BattleBit style: torso, helmeted head with a
/// visor stripe, limb pivots for a procedural run cycle, held weapon.
#[derive(Component)]
pub struct AnimLeg {
    pub side: f32,
    pub player: u8,
}

#[derive(Component)]
pub struct AnimArm {
    pub side: f32,
    pub player: u8,
}

#[derive(Component)]
pub struct SoldierHead {
    pub player: u8,
}

pub struct SoldierPalette {
    pub uniform: Color,
    pub pants: Color,
    pub helmet: Color,
    pub visor: Color,
    pub hands: Color,
}

pub fn soldier_palette(team: Option<Team>) -> SoldierPalette {
    match team {
        Some(Team::T) => SoldierPalette {
            // wine-red — explicit team separation vs CT navy
            uniform: Color::srgb(0.50, 0.10, 0.16),
            pants: Color::srgb(0.30, 0.07, 0.11),
            helmet: Color::srgb(0.58, 0.14, 0.20),
            visor: Color::srgb(0.10, 0.04, 0.05),
            hands: Color::srgb(0.44, 0.12, 0.16),
        },
        Some(Team::CT) => SoldierPalette {
            // dark navy — explicit team separation vs T wine-red
            uniform: Color::srgb(0.10, 0.14, 0.38),
            pants: Color::srgb(0.07, 0.10, 0.26),
            helmet: Color::srgb(0.14, 0.19, 0.45),
            visor: Color::srgb(0.04, 0.05, 0.10),
            hands: Color::srgb(0.16, 0.20, 0.38),
        },
        None => SoldierPalette {
            uniform: Color::srgb(0.55, 0.55, 0.55),
            pants: Color::srgb(0.35, 0.35, 0.35),
            helmet: Color::srgb(0.45, 0.45, 0.45),
            visor: Color::srgb(0.1, 0.1, 0.1),
            hands: Color::srgb(0.5, 0.5, 0.5),
        },
    }
}

pub fn spawn_players(
    mut commands: Commands,
    rs: Res<RenderState>,
    world: Res<NetWorld>,
    existing: Query<(Entity, &PlayerRoot)>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<GfxCache>,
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
        let pal = soldier_palette(v.team);
        // Transform on the ROOT is required: without it there is no
        // GlobalTransform chain and the whole soldier hierarchy renders at
        // the world origin (invisible inside the mid building).
        let root = commands
            .spawn((PlayerRoot { id: v.id }, Transform::from_translation(v.pos)))
            .id();
        let unit = cache.unit.clone();
        // unlit: this scene's lit-PBR path skips non-emissive StandardMaterial
        // entities entirely (Bevy 0.17.3; proven by controlled experiment —
        // plain-lit cubes never draw while unlit/emissive ones do). The whole
        // map, viewmodel and props are unlit anyway, so flat team colors keep
        // the low-poly Roblox/Minecraft look and guarantee visibility.
        let mut m = |c: Color| cache.mat(&mut mats, c);
        let (uniform, pants, helmet, visor, hands, dark) = (
            m(pal.uniform),
            m(pal.pants),
            m(pal.helmet),
            m(pal.visor),
            m(pal.hands),
            m(Color::srgb(0.10, 0.10, 0.11)),
        );

        commands.entity(root).with_children(|p| {
            // Torso (vest): y 32..58
            p.spawn((
                Mesh3d(unit.clone()),
                MeshMaterial3d(uniform.clone()),
                Transform::from_xyz(0.0, 45.0, 0.0).with_scale(Vec3::new(24.0, 26.0, 14.0)),
            ));
            // Backpack hint
            p.spawn((
                Mesh3d(unit.clone()),
                MeshMaterial3d(pants.clone()),
                Transform::from_xyz(0.0, 46.0, 10.0).with_scale(Vec3::new(16.0, 16.0, 6.0)),
            ));
            // Head pivot — UNSCALED: Bevy propagates parent scale into child
            // transforms, so a scaled head mesh would inflate the visor child
            // into a giant dark slab floating in front of the face. Helmet and
            // visor are sibling meshes under this pivot; animate_soldiers
            // pitches the pivot and both follow.
            let head_ent = p
                .spawn((
                    SoldierHead { player: v.id },
                    Transform::from_xyz(0.0, 62.0, 0.0),
                ))
                .id();
            p.commands().entity(head_ent).with_children(|hc| {
                hc.spawn((
                    Mesh3d(unit.clone()),
                    MeshMaterial3d(helmet),
                    Transform::IDENTITY.with_scale(Vec3::new(11.0, 10.0, 11.0)),
                ));
                // visor faces local -Z (player forward)
                hc.spawn((
                    Mesh3d(unit.clone()),
                    MeshMaterial3d(visor),
                    Transform::from_xyz(0.0, 0.5, -5.6).with_scale(Vec3::new(8.0, 3.0, 1.2)),
                ));
            });
            // Leg pivots at hips (y=33), boxes hang down
            for side in [-1.0f32, 1.0] {
                let pivot = p
                    .spawn((AnimLeg { side, player: v.id }, Transform::from_xyz(side * 7.0, 33.0, 0.0)))
                    .id();
                p.commands().entity(pivot).with_children(|lc| {
                    lc.spawn((
                        Mesh3d(unit.clone()),
                        MeshMaterial3d(pants.clone()),
                        Transform::from_xyz(0.0, -15.0, 0.0).with_scale(Vec3::new(9.0, 30.0, 9.0)),
                    ));
                    // boot
                    lc.spawn((
                        Mesh3d(unit.clone()),
                        MeshMaterial3d(dark.clone()),
                        Transform::from_xyz(0.0, -29.0, -1.5).with_scale(Vec3::new(10.0, 5.0, 12.0)),
                    ));
                });
            }
            // Arm pivots at shoulders (y=54)
            for side in [-1.0f32, 1.0] {
                let pivot = p
                    .spawn((AnimArm { side, player: v.id }, Transform::from_xyz(side * 16.0, 54.0, 0.0)))
                    .id();
                p.commands().entity(pivot).with_children(|ac| {
                    ac.spawn((
                        Mesh3d(unit.clone()),
                        MeshMaterial3d(uniform.clone()),
                        Transform::from_xyz(0.0, -8.0, 0.0).with_scale(Vec3::new(7.0, 16.0, 7.0)),
                    ));
                    ac.spawn((
                        Mesh3d(unit.clone()),
                        MeshMaterial3d(hands.clone()),
                        Transform::from_xyz(0.0, -18.0, 0.0).with_scale(Vec3::splat(6.0)),
                    ));
                });
            }
            // Bomb backpack marker
            if v.has_bomb {
                p.spawn((
                    Mesh3d(unit.clone()),
                    MeshMaterial3d(m(Color::srgb(0.85, 0.15, 0.10))),
                    Transform::from_xyz(0.0, 47.0, 12.0).with_scale(Vec3::new(10.0, 8.0, 3.0)),
                ));
            }
        });
    }
}

/// Weapon held by a soldier (third person), rebuilt on weapon change.
#[derive(Component)]
pub struct HeldWeapon {
    pub player: u8,
    pub weapon: rust_strike_core::weapons::WeaponId,
}

struct WeaponPart {
    pos: Vec3,
    size: Vec3,
    rot: Vec3,
    color: Color,
}

/// Third-person held weapon: the SAME assembly as the first-person viewmodel,
/// uniformly scaled into soldier units and anchored at the right hands, so
/// both views share one silhouette (sights, curved mags, stocks included).
fn held_weapon_spec(weapon: rust_strike_core::weapons::WeaponId) -> Vec<WeaponPart> {
    const K: f32 = 55.0;
    let anchor = Vec3::new(8.0, 46.0, -6.0);
    crate::viewmodels::weapon_spec(weapon)
        .0
        .into_iter()
        .map(|p| WeaponPart {
            pos: p.pos * K + anchor,
            size: p.size * K,
            rot: p.rot,
            color: p.color,
        })
        .collect()
}

fn spawn_held_weapon(
    parent: Entity,
    player: u8,
    weapon: rust_strike_core::weapons::WeaponId,
    commands: &mut Commands,
    mats: &mut Assets<StandardMaterial>,
    cache: &mut GfxCache,
) {
    let unit = cache.unit.clone();
    let held = commands
        .spawn((HeldWeapon { player, weapon }, Transform::IDENTITY, bevy::ecs::hierarchy::ChildOf(parent)))
        .id();
    let spec = held_weapon_spec(weapon);
    for part in &spec {
        commands.entity(held).with_children(|p| {
            p.spawn((
                Mesh3d(unit.clone()),
                MeshMaterial3d(cache.mat(mats, part.color)),
                Transform::from_translation(part.pos)
                    .with_rotation(Quat::from_euler(EulerRot::XYZ, part.rot.x, part.rot.y, part.rot.z))
                    .with_scale(part.size),
            ));
        });
    }
}

/// Rebuild held weapons when a soldier switches weapons.
pub fn update_held_weapons(
    mut commands: Commands,
    rs: Res<RenderState>,
    world: Res<NetWorld>,
    roots: Query<(Entity, &PlayerRoot)>,
    held: Query<(Entity, &HeldWeapon)>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<GfxCache>,
) {
    for v in &rs.players {
        if !v.alive || v.id == world.my_id {
            continue;
        }
        let Some((root_e, _)) = roots.iter().find(|(_, pr)| pr.id == v.id) else {
            continue;
        };
        match held.iter().find(|(_, h)| h.player == v.id) {
            Some((e, h)) => {
                if h.weapon != v.weapon {
                    commands.entity(e).despawn();
                    spawn_held_weapon(root_e, v.id, v.weapon, &mut commands, &mut mats, &mut cache);
                }
            }
            None => {
                spawn_held_weapon(root_e, v.id, v.weapon, &mut commands, &mut mats, &mut cache);
            }
        }
    }
}

/// Procedural run cycle: swing limbs by speed, head follows pitch.
pub fn animate_soldiers(
    time: Res<Time>,
    rs: Res<RenderState>,
    mut limbs: ParamSet<(
        Query<(&AnimLeg, &mut Transform)>,
        Query<(&AnimArm, &mut Transform)>,
        Query<(&SoldierHead, &mut Transform)>,
    )>,
) {
    let t = time.elapsed_secs();
    let speed_of = |id: u8| {
        rs.players
            .iter()
            .find(|v| v.id == id)
            .map(|v| (v.speed, v.on_ground))
            .unwrap_or((0.0, true))
    };
    for (leg, mut tf) in limbs.p0().iter_mut() {
        let (speed, ground) = speed_of(leg.player);
        let amp = if ground { (speed / 250.0).clamp(0.0, 1.0) * 0.85 } else { 0.25 };
        let phase = t * 9.0 + leg.player as f32 * 1.7;
        let swing = phase.sin() * amp * leg.side;
        tf.rotation = Quat::from_rotation_x(swing);
    }
    for (arm, mut tf) in limbs.p1().iter_mut() {
        let (speed, ground) = speed_of(arm.player);
        let amp = if ground { (speed / 250.0).clamp(0.0, 1.0) * 0.6 } else { 0.4 };
        let phase = t * 9.0 + arm.player as f32 * 1.7;
        // arms counter-swing; the right arm holds the weapon — keep it forward
        let swing = if arm.side > 0.0 { -0.9 + phase.sin() * amp * 0.2 } else { -(phase.sin() * amp) };
        tf.rotation = Quat::from_rotation_x(swing);
    }
    for (head, mut tf) in limbs.p2().iter_mut() {
        let pitch = rs.players.iter().find(|v| v.id == head.player).map(|v| v.pitch).unwrap_or(0.0);
        tf.rotation = Quat::from_rotation_x(-pitch.to_radians() * 0.6);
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
    mut smoke_puffs: Query<(&bevy::ecs::hierarchy::ChildOf, &mut MeshMaterial3d<StandardMaterial>), With<SmokePuff>>,
    bombs: Query<Entity, With<BombRoot>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<GfxCache>,
    time: Res<Time>,
) {
    // Grenades.
    let sphere = cache.sphere.clone();
    let mut seen = std::collections::HashSet::new();
    for (kind, pos) in rs.grenades.iter().map(|(_, k, p)| (k, p)) {
        seen.insert(());
        let _ = (kind, pos);
    }
    // (re)simplify: despawn all, respawn few — grenade count is tiny.
    for (e, _) in grenades.iter() {
        commands.entity(e).despawn();
    }
    for (_, kind, pos) in &rs.grenades {
        let color = match kind {
            rust_strike_core::grenades::NadeKind::He => Color::srgb(0.2, 0.35, 0.2),
            rust_strike_core::grenades::NadeKind::Flash => Color::srgb(0.85, 0.85, 0.9),
            rust_strike_core::grenades::NadeKind::Smoke => Color::srgb(0.6, 0.6, 0.62),
        };
        commands
            .spawn((
                GrenadeRoot,
                Mesh3d(sphere.clone()),
                MeshMaterial3d(cache.mat(&mut mats, color)),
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
    let mut smoke_mats: Vec<(Entity, Handle<StandardMaterial>)> = Vec::new();
    for (i, (pos, alpha)) in rs.smokes.iter().enumerate() {
        let mat = cache.blend_mat(&mut mats, Color::srgba(0.82, 0.83, 0.85, *alpha));
        let center = *pos + Vec3::new(0.0, rust_strike_core::consts::SMOKE_RADIUS * 0.55, 0.0);
        if let Some(e) = have.get(i) {
            commands
                .entity(*e)
                .insert(Transform::from_translation(center)
                    .with_scale(Vec3::splat(rust_strike_core::consts::SMOKE_RADIUS * 1.1)))
                .insert(MeshMaterial3d(mat.clone()));
            smoke_mats.push((*e, mat));
        } else {
            let root = commands
                .spawn((
                    SmokeRoot,
                    Mesh3d(sphere.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_translation(center)
                        .with_scale(Vec3::splat(rust_strike_core::consts::SMOKE_RADIUS * 1.1)),
                ))
                .id();
            // Deterministic puff cluster around the core (shared material).
            commands.entity(root).with_children(|p| {
                for j in 0..7u32 {
                    let off = rust_strike_core::grenades::smoke_puff_offset(i as u32, j);
                    let s = rust_strike_core::consts::SMOKE_RADIUS * (0.55 + 0.13 * (j % 3) as f32);
                    p.spawn((
                        SmokePuff,
                        Mesh3d(sphere.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_translation(off).with_scale(Vec3::splat(s)),
                    ));
                }
            });
            smoke_mats.push((root, mat));
        }
    }
    // Puffs share their root's fading material.
    for (parent, mut mm) in smoke_puffs.iter_mut() {
        if let Some((_, h)) = smoke_mats.iter().find(|(e, _)| *e == parent.parent()) {
            mm.0 = h.clone();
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
                Mesh3d(cache.unit.clone()),
                MeshMaterial3d(cache.mat(&mut mats, Color::srgb(0.85, 0.12, 0.1))),
                Transform::from_translation(pos + Vec3::new(0.0, 6.0, 0.0))
                    .with_scale(Vec3::new(12.0, 8.0, 8.0)),
            ));
        }
    } else if let Some(pos) = bomb_pos {
        let pulse = 1.0 + ((time.elapsed_secs() * 6.0).sin() * 0.12 + 0.12) * rs.bomb_expl_in.clamp(0.0, 1.0);
        for e in bombs.iter() {
            commands
                .entity(e)
                .insert(Transform::from_translation(pos + Vec3::new(0.0, 6.0, 0.0))
                    .with_scale(Vec3::new(12.0, 8.0, 8.0) * pulse));
        }
    }
    let _ = seen;
}

/// First-person camera; menu orbit when not playing.
pub fn update_camera(
    mut q: Query<(&mut Transform, &mut Projection), (With<Camera3d>, Without<crate::viewmodels::ViewModelRoot>)>,
    pred: Option<Res<Prediction>>,
    rs: Res<RenderState>,
    state: Res<State<crate::AppState>>,
    time: Res<Time>,
    mut bfx: ResMut<BattleFx>,
    cfg: Res<crate::config::Config>,
) {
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
    // Explosion screen shake (cvar cl_shake), exponentially decaying.
    if cfg.get_f32("cl_shake") > 0.5 && bfx.shake > 0.001 {
        let t = time.elapsed_secs();
        let a = bfx.shake * 6.0;
        tf.translation += Vec3::new((t * 61.0).sin() * a, (t * 47.0).sin() * a * 0.6, (t * 53.0).cos() * a);
        bfx.shake *= (-6.0 * time.delta_secs()).exp();
    } else {
        bfx.shake = 0.0;
    }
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

