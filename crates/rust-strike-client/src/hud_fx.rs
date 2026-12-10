//! Combat feedback overlay (wave 1): hitmarker, damage-direction arc,
//! low-HP vignette, round banners and death notice. Fed by
//! `audio::dispatch_game_events` (single consumer of world.events) through
//! the `Feedback` resource; drawn on its own UI camera so it never
//! interferes with the main HUD layout.

use bevy::prelude::*;

use crate::sim::{NetWorld, Prediction};

#[derive(Resource, Default)]
pub struct Feedback {
    pub hit_until: f32,
    pub hurt_until: f32,
    /// World-space direction from me to my attacker (for the edge arc).
    pub hurt_dir: Option<Vec3>,
    pub banner: Option<(String, Color, f32)>,
}

#[derive(Component)]
pub struct FxUiRoot;
#[derive(Component)]
pub struct HitMark;
#[derive(Component)]
pub struct HurtArc;
#[derive(Component)]
pub struct Vignette;
#[derive(Component)]
pub struct BannerText;
#[derive(Component)]
pub struct DeathText;

/// Overlay camera bundle. `ClearColorConfig::None` is load-bearing: a clearing
/// camera at order > 0 wipes the 3D scene with the default clear color.
pub fn fx_camera_bundle() -> (Camera2d, Camera) {
    (
        Camera2d,
        Camera { order: 5, clear_color: ClearColorConfig::None, ..default() },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_camera_never_clears() {
        let (_, cam) = fx_camera_bundle();
        assert!(
            matches!(cam.clear_color, ClearColorConfig::None),
            "overlay camera must not clear the 3D render"
        );
        assert!(cam.order > 0, "overlay draws above the world camera");
    }
}

fn load_font(fonts: &mut Assets<Font>) -> Option<Handle<Font>> {
    for p in [
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(font) = Font::try_from_bytes(bytes) {
                return Some(fonts.add(font));
            }
        }
    }
    None
}

pub fn draw_feedback(
    mut commands: Commands,
    mut fb: ResMut<Feedback>,
    time: Res<Time>,
    pred: Option<Res<Prediction>>,
    world: Res<NetWorld>,
    roots: Query<Entity, With<FxUiRoot>>,
    marks: Query<Entity, With<HitMark>>,
    mut arcs: Query<(Entity, &mut Node, &mut BackgroundColor), (With<HurtArc>, Without<Vignette>)>,
    mut vign: Query<&mut BackgroundColor, (With<Vignette>, Without<HurtArc>)>,
    mut banners: Query<(Entity, &mut Text, &mut TextColor), With<BannerText>>,
    mut deaths: Query<(Entity, &mut Visibility), With<DeathText>>,
    mut fonts: ResMut<Assets<Font>>,
) {
    let now = time.elapsed_secs();
    // One-time UI scaffolding on its own camera (order above main HUD).
    if roots.is_empty() {
        let font = load_font(&mut fonts);
        // Must NOT clear: a clearing UI camera at higher order would wipe the
        // 3D render with the default clear color (the "empty blue void" bug).
        let cam = commands.spawn(fx_camera_bundle()).id();
        let root = commands
            .spawn((
                FxUiRoot,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
            ))
            .id();
        commands.entity(cam).insert(ChildOf(root));
        // Hitmarker: four diagonal ticks around the crosshair.
        for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            commands.entity(root).with_children(|p| {
                p.spawn((
                    HitMark,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(50.0),
                        top: Val::Percent(50.0),
                        width: Val::Px(10.0),
                        height: Val::Px(3.0),
                        margin: UiRect::left(Val::Px(dx * 8.0 - 5.0)).with_top(Val::Px(dy * 8.0 - 1.5)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                    Transform::from_rotation(Quat::from_rotation_z(dx * dy * std::f32::consts::FRAC_PI_4)),
                    Visibility::Hidden,
                ));
            });
        }
        // Damage arc at the screen edge.
        commands.entity(root).with_children(|p| {
            p.spawn((
                HurtArc,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(50.0),
                    width: Val::Px(70.0),
                    height: Val::Px(10.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.85, 0.10, 0.10, 0.0)),
            ));
        });
        // Low-HP vignette (full-screen tint pulse).
        commands.entity(root).with_children(|p| {
            p.spawn((
                Vignette,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.6, 0.0, 0.0, 0.0)),
            ));
        });
        if let Some(f) = font.clone() {
            commands.entity(root).with_children(|p| {
                p.spawn((
                    BannerText,
                    Text::new(""),
                    TextFont { font: f.clone(), font_size: 34.0, ..default() },
                    TextColor(Color::WHITE),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Percent(18.0),
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                ));
                p.spawn((
                    DeathText,
                    Text::new("Вы погибли · наблюдение за союзником"),
                    TextFont { font: f, font_size: 22.0, ..default() },
                    TextColor(Color::srgba(0.9, 0.9, 0.9, 0.85)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Percent(62.0),
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    Visibility::Hidden,
                ));
            });
        }
        return;
    }

    // Hitmarker flash.
    let hit_on = now < fb.hit_until;
    for e in marks.iter() {
        commands.entity(e).insert(if hit_on { Visibility::Inherited } else { Visibility::Hidden });
    }

    // Damage direction arc: project attacker direction onto screen angle.
    let mut arc_alpha = 0.0;
    let mut angle = 0.0f32;
    if now < fb.hurt_until {
        if let (Some(dir), Some(p)) = (fb.hurt_dir, pred.as_ref()) {
            let yaw = p.state.yaw.to_radians();
            // screen angle: 0 = up (forward), clockwise right
            let fwd = Vec3::new(yaw.cos(), 0.0, yaw.sin());
            let right = Vec3::new(-yaw.sin(), 0.0, yaw.cos());
            let d = dir.normalize_or_zero();
            let x = d.dot(right);
            let y = d.dot(fwd);
            angle = x.atan2(y);
            arc_alpha = 0.75 * (1.0 - (now - (fb.hurt_until - 0.6)) / 0.6).clamp(0.0, 1.0);
        }
    }
    for (e, mut node, mut bg) in arcs.iter_mut() {
        let r = 300.0;
        let px = angle.sin() * r;
        let py = -angle.cos() * r;
        node.left = Val::Percent(50.0);
        node.top = Val::Percent(50.0);
        node.margin = UiRect::left(Val::Px(px - 35.0)).with_top(Val::Px(py - 5.0));
        *bg = BackgroundColor(Color::srgba(0.85, 0.10, 0.10, arc_alpha));
        commands.entity(e).insert(Transform::from_rotation(Quat::from_rotation_z(-angle)));
    }

    // Low-HP pulse vignette.
    let hp = pred.as_ref().map(|p| p.state.health).unwrap_or(100);
    let v = if (1..30).contains(&hp) {
        0.10 + 0.10 * (now * 4.0).sin().abs() * (1.0 - hp as f32 / 30.0)
    } else {
        0.0
    };
    for mut bg in vign.iter_mut() {
        *bg = BackgroundColor(Color::srgba(0.6, 0.0, 0.0, v));
    }

    // Round banner.
    let banner = fb.banner.as_ref().filter(|(_, _, until)| now < *until).cloned();
    if banner.is_none() && fb.banner.is_some() {
        fb.banner = None;
    }
    for (_, mut text, mut color) in banners.iter_mut() {
        match &banner {
            Some((s, c, _)) => {
                **text = s.clone();
                *color = TextColor(*c);
            }
            None => **text = String::new(),
        }
    }

    // Death notice.
    let dead = pred.as_ref().map(|p| !p.state.alive && p.state.team.is_some()).unwrap_or(false)
        && world.connected;
    for (_, mut vis) in deaths.iter_mut() {
        *vis = if dead { Visibility::Inherited } else { Visibility::Hidden };
    }
}