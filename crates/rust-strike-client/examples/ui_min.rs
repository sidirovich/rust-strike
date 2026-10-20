//! Minimal UI render test with the same bevy feature set as the client.

use bevy::prelude::*;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "ui_min".into(),
                ..default()
            }),
            ..default()
        }))
        .add_systems(Startup, setup)
        .add_systems(Update, snap)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn(Camera2d);
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(300.0),
            height: Val::Px(80.0),
            ..default()
        },
        BackgroundColor(Color::srgb(1.0, 0.0, 0.0)),
    ));
}

fn snap(time: Res<Time>, mut commands: Commands, mut done: Local<u32>) {
    if *done >= 2 || time.elapsed_secs_f64() < 3.0 + *done as f64 * 3.0 {
        return;
    }
    *done += 1;
    let path = format!("ui_min_{}.png", *done);
    commands
        .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
        .observe(bevy::render::view::screenshot::save_to_disk(path.clone()));
    println!("shot -> {path}");
}
