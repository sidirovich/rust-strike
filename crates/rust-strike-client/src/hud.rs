//! HUD & UI: health/ammo/money, timer & score, killfeed, chat, radar,
//! CS-style crosshair (cl_crosshair_*), scope, buy menu, scoreboard,
//! console, main/team/pause menus, blind & damage overlays.

use std::collections::HashSet;

use bevy::ecs::hierarchy::ChildSpawnerCommands;

/// Convenience: Visibility setter (Bevy 0.17 removed set_visibility).
trait SetVis { fn set_visibility(&mut self, v: bool); }
impl SetVis for bevy::prelude::Visibility {
    fn set_visibility(&mut self, v: bool) { *self = if v { Visibility::Visible } else { Visibility::Hidden }; }
}
use bevy::prelude::*;
use bevy::window::CursorOptions;

use rust_strike_core::consts;
use rust_strike_core::map::Team;
use rust_strike_core::weapons::def;

use crate::config::{import_cs2_config, Config};
use crate::{AppState, ConsoleLine, InputState, KillFeed, KillFeedRow, NetHandle, NetWorld, RenderState, ToNet};
use crate::sim::Prediction;

// ---------------------------------------------------------------------------
// Tags & resources
// ---------------------------------------------------------------------------

#[derive(Component)] pub struct HpText;
#[derive(Component)] pub struct AmmoText;
#[derive(Component)] pub struct MoneyText;
#[derive(Component)] pub struct TimerText;
#[derive(Component)] pub struct InfoText;
#[derive(Component)] pub struct KillfeedText;
#[derive(Component)] pub struct ChatText;
#[derive(Component)] pub struct ChatInputText;
#[derive(Component)] pub struct ScoreText;
#[derive(Component)] pub struct ConsoleLogText;
#[derive(Component)] pub struct ConsoleInputText;
#[derive(Component)] pub struct FpsText;
#[derive(Component)] pub struct ProgressBar;
#[derive(Component)] pub struct ProgressRoot;
#[derive(Component)] pub struct ProgressLabel;
#[derive(Component)] pub struct BlindNode;
#[derive(Component)] pub struct FlashNode;
#[derive(Component)] pub struct BuyMoneyText;
#[derive(Component)] pub struct RadarDot;
#[derive(Component)] pub struct CrosshairPart;
#[derive(Component)] pub struct RadarRoot;
#[derive(Component)] pub struct ScoreRoot;
#[derive(Component)] pub struct ConsoleRoot;
#[derive(Component)] pub struct BuyRoot;
#[derive(Component)] pub struct MenuRoot;
#[derive(Component)] pub struct TeamRoot;
#[derive(Component)] pub struct PauseRoot;
#[derive(Component)] pub struct ScopeRoot;
#[derive(Component)] pub struct SettingsRoot;
#[derive(Component)] pub struct SettingsValueText(pub &'static str);
#[derive(Component)] pub struct SettingsCrossPart;

#[derive(Component)]
pub struct MenuButton(pub MenuAction);

#[derive(Clone, Copy, PartialEq)]
pub enum MenuAction {
    Connect,
    ImportCs2,
    Quit,
    TeamT,
    TeamCT,
    TeamSpec,
    Resume,
    Disconnect,
    Restart,
    SettingsOpen,
    SettingsClose,
    SettingsSave,
    /// Change a numeric cvar by delta.
    Adjust(&'static str, f32),
    /// Toggle a 0/1 cvar.
    Toggle(&'static str),
    /// Cycle cl_crosshaircolor 0..=5.
    CycleCrosshairColor(f32),
}

#[derive(Resource)]
pub struct Ui {
    pub font: Option<Handle<Font>>,
    pub radar_dots: Vec<Entity>,
    pub crosshair: Vec<Entity>, // 4 outlines, then 4 arms, then dot
}

#[derive(Resource, Default)]
pub struct ConsoleLog {
    pub lines: Vec<String>,
}

#[derive(Resource, Default)]
pub struct FxTimers {
    pub blind_until: f32,
    pub flash_until: f32,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn load_font(fonts: &mut Assets<Font>) -> Option<Handle<Font>> {
    let candidates = [
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "C:/Windows/Fonts/tahoma.ttf",
        "C:/Windows/Fonts/consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = Font::try_from_bytes(bytes) {
                println!("[ui] font: {path}");
                return Some(fonts.add(font));
            }
        }
    }
    println!("[ui] системный шрифт не найден — текст не будет виден");
    None
}

fn make_text_str(font: &Option<Handle<Font>>, size: f32, color: Color, s: &str) -> impl Bundle {
    (
        Text::new(s),
        TextFont { font: font.clone().unwrap_or_default(), font_size: size, ..default() },
        TextColor(color),
    )
}

fn abs_node(left: f32, top: f32, w: Val, h: Val, bg: Color) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(left),
            top: Val::Px(top),
            width: w,
            height: h,
            ..default()
        },
        BackgroundColor(bg),
    )
}

fn menu_button(p: &mut ChildSpawnerCommands, font: &Option<Handle<Font>>, label: &str, action: MenuAction) {
    p.spawn((
        Button,
        MenuButton(action),
        Node {
            margin: UiRect::all(Val::Px(5.0)),
            padding: UiRect::axes(Val::Px(18.0), Val::Px(8.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.15, 0.2, 0.28, 0.95)),
        Interaction::None,
    ))
    .with_children(|p| {
        p.spawn(make_text_str(font, 18.0, Color::WHITE, label));
    });
}

// ---------------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------------

pub fn setup_ui(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let font = load_font(&mut fonts);
    let white = Color::srgb(0.92, 0.92, 0.92);
    let f = font.clone().unwrap_or_default();

    let mut root = commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Name::new("ui_root"),
    ));

    let mut radar_dots: Vec<Entity> = Vec::new();
    let mut crosshair: Vec<Entity> = Vec::new();

    root.with_children(|p| {
        // --- radar ---
        p.spawn((RadarRoot, abs_node(12.0, 12.0, Val::Px(180.0), Val::Px(180.0), Color::srgba(0.05, 0.07, 0.09, 0.55))));
        for i in 0..12 {
            let d = p.spawn((
                RadarDot,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Px(6.0),
                    height: Val::Px(6.0),
                    ..default()
                },
                BackgroundColor(Color::WHITE),
                Visibility::Hidden,
            )).id();
            radar_dots.push(d);
            let _ = i;
        }

        // --- texts ---
        p.spawn((
            TimerText,
            Node { position_type: PositionType::Absolute, left: Val::Percent(42.0), top: Val::Px(10.0), ..default() },
        )).insert(make_text_str(&font, 26.0, white, ""));
        p.spawn((
            InfoText,
            Node { position_type: PositionType::Absolute, left: Val::Percent(38.0), top: Val::Px(44.0), ..default() },
        )).insert(make_text_str(&font, 16.0, Color::srgb(1.0, 0.8, 0.35), ""));
        p.spawn((
            KillfeedText,
            Node { position_type: PositionType::Absolute, right: Val::Px(14.0), top: Val::Px(10.0), ..default() },
        )).insert(make_text_str(&font, 15.0, white, ""));
        p.spawn((
            ChatText,
            Node { position_type: PositionType::Absolute, left: Val::Px(14.0), bottom: Val::Px(120.0), ..default() },
        )).insert(make_text_str(&font, 15.0, Color::srgba(0.95, 0.95, 0.95, 0.9), ""));
        p.spawn((
            ChatInputText,
            Node { position_type: PositionType::Absolute, left: Val::Px(14.0), bottom: Val::Px(94.0), ..default() },
        )).insert(make_text_str(&font, 16.0, Color::srgb(1.0, 1.0, 0.7), ""));
        p.spawn((
            HpText,
            Node { position_type: PositionType::Absolute, left: Val::Px(14.0), bottom: Val::Px(48.0), ..default() },
        )).insert(make_text_str(&font, 28.0, white, ""));
        p.spawn((
            MoneyText,
            Node { position_type: PositionType::Absolute, left: Val::Px(14.0), bottom: Val::Px(16.0), ..default() },
        )).insert(make_text_str(&font, 22.0, Color::srgb(0.55, 0.9, 0.55), ""));
        p.spawn((
            AmmoText,
            Node { position_type: PositionType::Absolute, right: Val::Px(16.0), bottom: Val::Px(16.0), ..default() },
        )).insert(make_text_str(&font, 28.0, white, ""));
        // Below the killfeed (top 10 + first line) so it never overlaps it.
        p.spawn((
            FpsText,
            Node { position_type: PositionType::Absolute, right: Val::Px(12.0), top: Val::Px(38.0), ..default() },
        )).insert(make_text_str(&font, 18.0, Color::srgba(0.75, 1.0, 0.75, 0.95), ""));
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::Percent(30.0), bottom: Val::Px(6.0), ..default() },
            Text::new("B — закупка · ~ — консоль · TAB — таблица · M — команды · ESC — пауза"),
            TextFont { font: f.clone(), font_size: 13.0, ..default() },
            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.35)),
        ));

        // --- progress bar ---
        p.spawn((
            ProgressRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(35.0),
                bottom: Val::Px(120.0),
                width: Val::Percent(30.0),
                height: Val::Px(10.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                ProgressBar,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(0.0),
                    height: Val::Px(10.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.3, 0.7, 0.95)),
            ));
            // Label above the bar (plant/defuse), shown together with the root.
            p.spawn((
                ProgressLabel,
                Node {
                    position_type: PositionType::Absolute,
                    bottom: Val::Px(14.0),
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
            )).insert(make_text_str(&font, 14.0, white, ""));
        });

        // --- crosshair: 4 outlines + 4 arms + dot ---
        for _ in 0..4 {
            crosshair.push(p.spawn((
                CrosshairPart,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(50.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.9)),
                Visibility::Hidden,
            )).id());
        }
        for _ in 0..4 {
            crosshair.push(p.spawn((
                CrosshairPart,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(50.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.1, 0.95, 0.2)),
                Visibility::Hidden,
            )).id());
        }
        crosshair.push(p.spawn((
            CrosshairPart,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                ..default()
            },
            BackgroundColor(Color::srgb(0.1, 0.95, 0.2)),
            Visibility::Hidden,
        )).id());

        // --- scope overlay (4 bars + thin lines) ---
        p.spawn((ScopeRoot, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        }, Visibility::Hidden))
        .with_children(|p| {
            let black = Color::srgba(0.0, 0.0, 0.0, 0.97);
            // top/bottom/left/right bars (circle hole approximation)
            p.spawn((Node { position_type: PositionType::Absolute, top: Val::Px(0.0), left: Val::Percent(35.0), width: Val::Percent(30.0), height: Val::Percent(20.0), ..default() }, BackgroundColor(black)));
            p.spawn((Node { position_type: PositionType::Absolute, bottom: Val::Px(0.0), left: Val::Percent(35.0), width: Val::Percent(30.0), height: Val::Percent(20.0), ..default() }, BackgroundColor(black)));
            p.spawn((Node { position_type: PositionType::Absolute, top: Val::Px(0.0), left: Val::Px(0.0), width: Val::Percent(35.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(black)));
            p.spawn((Node { position_type: PositionType::Absolute, top: Val::Px(0.0), right: Val::Px(0.0), width: Val::Percent(35.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(black)));
            // hairlines
            p.spawn((Node { position_type: PositionType::Absolute, top: Val::Percent(49.9), left: Val::Percent(35.0), width: Val::Percent(30.0), height: Val::Px(1.4), ..default() }, BackgroundColor(Color::BLACK)));
            p.spawn((Node { position_type: PositionType::Absolute, left: Val::Percent(49.9), top: Val::Percent(20.0), height: Val::Percent(60.0), width: Val::Px(1.4), ..default() }, BackgroundColor(Color::BLACK)));
        });

        // --- overlays ---
        p.spawn((BlindNode, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        }, BackgroundColor(Color::NONE)));
        p.spawn((FlashNode, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        }, BackgroundColor(Color::NONE)));

        // --- scoreboard ---
        p.spawn((ScoreRoot, Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(20.0),
            top: Val::Px(60.0),
            width: Val::Percent(60.0),
            ..default()
        }, BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.85)), Visibility::Hidden))
        .with_children(|p| {
            p.spawn((ScoreText, Node { margin: UiRect::all(Val::Px(10.0)), ..default() }))
                .insert(make_text_str(&font, 16.0, white, ""));
        });

        // --- console ---
        p.spawn((ConsoleRoot, Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(45.0),
            ..default()
        }, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.82)), Visibility::Hidden))
        .with_children(|p| {
            p.spawn((ConsoleLogText, Node { margin: UiRect::all(Val::Px(8.0)), ..default() }))
                .insert(make_text_str(&font, 14.0, Color::srgb(0.85, 0.95, 0.85), ""));
            p.spawn((ConsoleInputText, Node {
                position_type: PositionType::Absolute,
                left: Val::Px(8.0),
                bottom: Val::Px(4.0),
                ..default()
            }, Text::new("] "), TextFont { font: f.clone(), font_size: 15.0, ..default() }, TextColor(Color::WHITE)));
        });

        // --- buy menu ---
        p.spawn((BuyRoot, Node {
            position_type: PositionType::Absolute,
            left: Val::Px(14.0),
            top: Val::Percent(16.0),
            width: Val::Px(380.0),
            height: Val::Px(470.0),
            ..default()
        }, BackgroundColor(Color::srgba(0.04, 0.06, 0.1, 0.88)), Visibility::Hidden))
        .with_children(|p| {
            p.spawn((BuyMoneyText, Node { margin: UiRect::all(Val::Px(10.0)), ..default() }))
                .insert(make_text_str(&font, 15.0, white, ""));
        });

        // --- main menu ---
        p.spawn((MenuRoot, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            flex_direction: FlexDirection::Column,
            ..default()
        }, BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.92))))
        .with_children(|p| {
            p.spawn(make_text_str(&font, 44.0, Color::srgb(0.95, 0.8, 0.3), "rust-strike"));
            p.spawn(make_text_str(&font, 15.0, Color::srgba(0.9, 0.9, 0.9, 0.7), "онлайн-шутер в механиках CS2 · 128 тик · MR12"));
            menu_button(p, &font, "Подключиться", MenuAction::Connect);
            menu_button(p, &font, "Настройки (мышь, прицел)", MenuAction::SettingsOpen);
            menu_button(p, &font, "Импорт настроек CS2 (sensitivity, crosshair, бинды)", MenuAction::ImportCs2);
            menu_button(p, &font, "Выход", MenuAction::Quit);
        });

        // --- team menu ---
        p.spawn((TeamRoot, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            flex_direction: FlexDirection::Column,
            ..default()
        }, BackgroundColor(Color::srgba(0.0, 0.0, 0.02, 0.65)), Visibility::Hidden))
        .with_children(|p| {
            menu_button(p, &font, "Террористы (T)", MenuAction::TeamT);
            menu_button(p, &font, "Спецназ (CT)", MenuAction::TeamCT);
            menu_button(p, &font, "Наблюдатель", MenuAction::TeamSpec);
        });

        // --- pause menu ---
        p.spawn((PauseRoot, Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            flex_direction: FlexDirection::Column,
            ..default()
        }, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)), Visibility::Hidden))
        .with_children(|p| {
            menu_button(p, &font, "Продолжить", MenuAction::Resume);
            menu_button(p, &font, "Настройки", MenuAction::SettingsOpen);
            menu_button(p, &font, "Перезапустить матч", MenuAction::Restart);
            menu_button(p, &font, "Отключиться", MenuAction::Disconnect);
            menu_button(p, &font, "Выход", MenuAction::Quit);
        });
    });

    commands.insert_resource(Ui { font, radar_dots, crosshair });
    commands.insert_resource(ConsoleLog::default());
    commands.insert_resource(FxTimers::default());
}

// ---------------------------------------------------------------------------
// Settings screen (mouse + crosshair with live preview)
// ---------------------------------------------------------------------------

fn stepper(
    p: &mut ChildSpawnerCommands,
    font: &Option<Handle<Font>>,
    label: &str,
    cvar: &'static str,
    step: f32,
) {
    p.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(30.0),
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            ..default()
        },
    ))
    .with_children(|row| {
        row.spawn((
            Node { width: Val::Px(190.0), ..default() },
            Text::new(label),
            TextFont { font: font.clone().unwrap_or_default(), font_size: 16.0, ..default() },
            TextColor(Color::srgb(0.9, 0.9, 0.9)),
        ));
        row.spawn((
            Button,
            MenuButton(MenuAction::Adjust(cvar, -step)),
            Node { width: Val::Px(28.0), height: Val::Px(26.0), ..default() },
            BackgroundColor(Color::srgb(0.2, 0.26, 0.34)),
            Interaction::None,
        ))
        .with_children(|b| {
            b.spawn((
                Node::default(),
                Text::new("−"),
                TextFont { font: font.clone().unwrap_or_default(), font_size: 18.0, ..default() },
                TextColor(Color::WHITE),
            ));
        });
        row.spawn((
            SettingsValueText(cvar),
            Node { width: Val::Px(90.0), justify_content: JustifyContent::Center, ..default() },
            Text::new(""),
            TextFont { font: font.clone().unwrap_or_default(), font_size: 16.0, ..default() },
            TextColor(Color::srgb(0.55, 0.95, 0.55)),
        ));
        row.spawn((
            Button,
            menu_action_plus(cvar, step),
            Node { width: Val::Px(28.0), height: Val::Px(26.0), ..default() },
            BackgroundColor(Color::srgb(0.2, 0.26, 0.34)),
            Interaction::None,
        ))
        .with_children(|b| {
            b.spawn((
                Node::default(),
                Text::new("+"),
                TextFont { font: font.clone().unwrap_or_default(), font_size: 18.0, ..default() },
                TextColor(Color::WHITE),
            ));
        });
    });
}

fn menu_action_plus(cvar: &'static str, step: f32) -> MenuButton {
    MenuButton(MenuAction::Adjust(cvar, step))
}

fn toggle_row(
    p: &mut ChildSpawnerCommands,
    font: &Option<Handle<Font>>,
    label: &str,
    cvar: &'static str,
) {
    p.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(30.0),
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            ..default()
        },
    ))
    .with_children(|row| {
        row.spawn((
            Node { width: Val::Px(190.0), ..default() },
            Text::new(label),
            TextFont { font: font.clone().unwrap_or_default(), font_size: 16.0, ..default() },
            TextColor(Color::srgb(0.9, 0.9, 0.9)),
        ));
        row.spawn((
            Button,
            MenuButton(MenuAction::Toggle(cvar)),
            Node {
                width: Val::Px(120.0),
                height: Val::Px(26.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgb(0.16, 0.3, 0.4)),
            Interaction::None,
        ))
        .with_children(|b| {
            b.spawn((
                SettingsValueText(cvar),
                Node::default(),
                Text::new(""),
                TextFont { font: font.clone().unwrap_or_default(), font_size: 15.0, ..default() },
                TextColor(Color::WHITE),
            ));
        });
    });
}

pub fn spawn_settings_ui(mut commands: Commands, ui: Res<Ui>) {
    let font = ui.font.clone();
    let f = font.clone().unwrap_or_default();
    let mut root = commands.spawn((
        SettingsRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(12.0),
            top: Val::Percent(8.0),
            width: Val::Percent(76.0),
            height: Val::Percent(80.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(22.0)),
            row_gap: Val::Px(6.0),
            ..default()
        },
        BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.94)),
        Visibility::Hidden,
    ));
    root.with_children(|p| {
        p.spawn((
            Node::default(),
            Text::new("НАСТРОЙКИ"),
            TextFont { font: f.clone(), font_size: 30.0, ..default() },
            TextColor(Color::srgb(0.95, 0.8, 0.3)),
        ));
        p.spawn((
            Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Row, column_gap: Val::Px(24.0), ..default() },
        )).with_children(|cols| {
            // ---- left column: mouse ----
            cols.spawn((
                Node { width: Val::Percent(48.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() },
            )).with_children(|col| {
                col.spawn((
                    Node::default(),
                    Text::new("Мышь"),
                    TextFont { font: f.clone(), font_size: 20.0, ..default() },
                    TextColor(Color::srgb(0.6, 0.85, 1.0)),
                ));
                stepper(col, &font, "Чувствительность", "sensitivity", 0.05);
                stepper(col, &font, "Чувствит. в зуме", "zoom_sensitivity_ratio", 0.05);
                toggle_row(col, &font, "Инверсия вертикали", "m_invert");
                toggle_row(col, &font, "Зеркало горизонтали", "m_flip_horizontal");
                col.spawn((
                    Node { margin: UiRect::top(Val::Px(14.0)), ..default() },
                    Text::new("Прицел"),
                    TextFont { font: f.clone(), font_size: 20.0, ..default() },
                    TextColor(Color::srgb(0.6, 0.85, 1.0)),
                ));
                stepper(col, &font, "Размер", "cl_crosshairsize", 0.25);
                stepper(col, &font, "Разрыв", "cl_crosshairgap", 0.25);
                stepper(col, &font, "Толщина", "cl_crosshairthickness", 0.25);
                stepper(col, &font, "Прозрачность", "cl_crosshairalpha", 15.0);
            });
            // ---- right column: crosshair extras + preview ----
            cols.spawn((
                Node { width: Val::Percent(52.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() },
            )).with_children(|col| {
                toggle_row(col, &font, "Точка в центре", "cl_crosshairdot");
                // color cycle row
                col.spawn((
                    Node { width: Val::Percent(100.0), height: Val::Px(30.0), align_items: AlignItems::Center, column_gap: Val::Px(8.0), ..default() },
                )).with_children(|row| {
                    row.spawn((
                        Node { width: Val::Px(190.0), ..default() },
                        Text::new("Цвет"),
                        TextFont { font: f.clone(), font_size: 16.0, ..default() },
                        TextColor(Color::srgb(0.9, 0.9, 0.9)),
                    ));
                    row.spawn((
                        Button,
                        MenuButton(MenuAction::CycleCrosshairColor(-1.0)),
                        Node { width: Val::Px(28.0), height: Val::Px(26.0), ..default() },
                        BackgroundColor(Color::srgb(0.2, 0.26, 0.34)),
                        Interaction::None,
                    )).with_children(|b| {
                        b.spawn((Node::default(), Text::new("−"), TextFont { font: f.clone(), font_size: 18.0, ..default() }, TextColor(Color::WHITE)));
                    });
                    row.spawn((
                        SettingsValueText("cl_crosshaircolor"),
                        Node { width: Val::Px(90.0), justify_content: JustifyContent::Center, ..default() },
                        Text::new(""),
                        TextFont { font: f.clone(), font_size: 16.0, ..default() },
                        TextColor(Color::srgb(0.55, 0.95, 0.55)),
                    ));
                    row.spawn((
                        Button,
                        MenuButton(MenuAction::CycleCrosshairColor(1.0)),
                        Node { width: Val::Px(28.0), height: Val::Px(26.0), ..default() },
                        BackgroundColor(Color::srgb(0.2, 0.26, 0.34)),
                        Interaction::None,
                    )).with_children(|b| {
                        b.spawn((Node::default(), Text::new("+"), TextFont { font: f.clone(), font_size: 18.0, ..default() }, TextColor(Color::WHITE)));
                    });
                });
                toggle_row(col, &font, "Обводка", "cl_crosshair_drawoutline");
                stepper(col, &font, "Толщина обводки", "cl_crosshair_outlinethickness", 0.25);

                // live preview box
                col.spawn((
                    Node {
                        width: Val::Px(260.0),
                        height: Val::Px(160.0),
                        margin: UiRect::top(Val::Px(16.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.10, 0.12, 0.10)),
                )).with_children(|pv| {
                    for _ in 0..4 {
                        pv.spawn((
                            SettingsCrossPart,
                            Node { position_type: PositionType::Absolute, left: Val::Percent(50.0), top: Val::Percent(50.0), ..default() },
                            BackgroundColor(Color::srgb(0.1, 0.95, 0.2)),
                            Visibility::Hidden,
                        ));
                    }
                    pv.spawn((
                        SettingsCrossPart,
                        Node { position_type: PositionType::Absolute, left: Val::Percent(50.0), top: Val::Percent(50.0), ..default() },
                        BackgroundColor(Color::srgb(0.1, 0.95, 0.2)),
                        Visibility::Hidden,
                    ));
                    pv.spawn((
                        Node::default(),
                        Text::new("предпросмотр"),
                        TextFont { font: f.clone(), font_size: 12.0, ..default() },
                        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.4)),
                    ));
                });
            });
        });
        // buttons
        p.spawn((
            Node { margin: UiRect::top(Val::Px(12.0)), flex_direction: FlexDirection::Row, column_gap: Val::Px(10.0), ..default() },
        )).with_children(|btns| {
            btns.spawn((
                Button,
                MenuButton(MenuAction::SettingsSave),
                Node { padding: UiRect::axes(Val::Px(16.0), Val::Px(7.0)), ..default() },
                BackgroundColor(Color::srgb(0.2, 0.45, 0.25)),
                Interaction::None,
            )).with_children(|b| {
                b.spawn((Node::default(), Text::new("Сохранить в config.cfg"), TextFont { font: f.clone(), font_size: 16.0, ..default() }, TextColor(Color::WHITE)));
            });
            btns.spawn((
                Button,
                MenuButton(MenuAction::SettingsClose),
                Node { padding: UiRect::axes(Val::Px(16.0), Val::Px(7.0)), ..default() },
                BackgroundColor(Color::srgba(0.15, 0.2, 0.28, 0.95)),
                Interaction::None,
            )).with_children(|b| {
                b.spawn((Node::default(), Text::new("Назад"), TextFont { font: f.clone(), font_size: 16.0, ..default() }, TextColor(Color::WHITE)));
            });
        });
    });
}

/// Shared crosshair geometry: arms (x, y, w, h) and dot flag.
pub fn crosshair_layout(cfg: &crate::config::Config) -> ([(f32, f32, f32, f32); 4], bool) {
    let size = cfg.get_f32("cl_crosshairsize").max(0.0);
    let gap = cfg.get_f32("cl_crosshairgap");
    let th = cfg.get_f32("cl_crosshairthickness").max(0.5);
    (
        [
            (-(gap + size), -(th / 2.0), size, th),
            (gap, -(th / 2.0), size, th),
            (-(th / 2.0), -(gap + size), th, size),
            (-(th / 2.0), gap, th, size),
        ],
        cfg.get_bool("cl_crosshairdot"),
    )
}

/// Refresh value labels + crosshair preview on the settings screen.
pub fn update_settings(
    cfg: Res<Config>,
    input: Res<crate::InputState>,
    mut values: Query<(&SettingsValueText, &mut Text)>,
    mut parts: Query<(&mut Node, &mut BackgroundColor, &mut Visibility), With<SettingsCrossPart>>,
) {
    // Preview parts force their own visibility, so while the screen is closed
    // they must be explicitly hidden — otherwise they render at screen center.
    if !input.settings_open {
        for (_, mut bg, mut vis) in parts.iter_mut() {
            *vis = Visibility::Hidden;
            bg.0 = Color::srgb(0.1, 0.95, 0.2);
        }
        return;
    }
    let fmt_val = |cvar: &str| -> String {
        match cvar {
            "sensitivity" => format!("{:.2}", cfg.get_f32(cvar)),
            "zoom_sensitivity_ratio" => format!("{:.2}", cfg.get_f32(cvar)),
            "cl_crosshairsize" | "cl_crosshairgap" | "cl_crosshairthickness" | "cl_crosshair_outlinethickness" => {
                format!("{:.2}", cfg.get_f32(cvar))
            }
            "cl_crosshairalpha" => format!("{}", cfg.get_f32(cvar) as i32),
            "cl_crosshaircolor" => match cfg.get_u32(cvar) {
                0 => "красный".into(),
                1 => "зелёный".into(),
                2 => "жёлтый".into(),
                3 => "синий".into(),
                4 => "циан".into(),
                _ => "свой".into(),
            },
            other => (if cfg.get_bool(other) { "ВКЛ" } else { "ВЫКЛ" }).to_string(),
        }
    };
    for (tag, mut t) in values.iter_mut() {
        **t = fmt_val(tag.0);
    }
    // preview
    let (arms, dot) = crosshair_layout(&cfg);
    let color = crosshair_color_cfg(&cfg);
    let alpha = if cfg.get_bool("cl_crosshairusealpha") {
        cfg.get_f32("cl_crosshairalpha") / 255.0
    } else {
        1.0
    };
    let outline = cfg.get_bool("cl_crosshair_drawoutline");
    let ot = cfg.get_f32("cl_crosshair_outlinethickness").max(0.5);
    let ch_size = cfg.get_f32("cl_crosshairsize");
    for (i, (mut node, mut bg, mut vis)) in parts.iter_mut().enumerate().take(5) {
        let (x, y, w, h) = arms[i.min(3)];
        let (x, y, w, h, show) = if i < 4 {
            (x, y, w, h, ch_size > 0.0)
        } else {
            let th = cfg.get_f32("cl_crosshairthickness").max(0.5);
            (-(th / 2.0), -(th / 2.0), th, th, dot && ch_size > 0.0)
        };
        node.margin = UiRect { left: Val::Px(x), top: Val::Px(y), ..default() };
        node.width = Val::Px(w.max(0.0));
        node.height = Val::Px(h.max(0.0));
        bg.0 = color.with_alpha(alpha);
        *vis = if show { Visibility::Visible } else { Visibility::Hidden };
    }
    let _ = outline;
    let _ = ot;
}

pub fn crosshair_color_cfg(cfg: &Config) -> Color {
    match cfg.get_u32("cl_crosshaircolor") {
        0 => Color::srgb(0.8, 0.1, 0.1),
        2 => Color::srgb(0.95, 0.9, 0.1),
        3 => Color::srgb(0.2, 0.4, 0.95),
        4 => Color::srgb(0.2, 0.9, 0.9),
        5 => Color::srgb(
            cfg.get_f32("cl_crosshaircolor_r") / 255.0,
            cfg.get_f32("cl_crosshaircolor_g") / 255.0,
            cfg.get_f32("cl_crosshaircolor_b") / 255.0,
        ),
        _ => Color::srgb(0.1, 0.95, 0.2),
    }
}

// ---------------------------------------------------------------------------
// Text systems
// ---------------------------------------------------------------------------

fn name_lookup(world: &NetWorld, id: u8) -> String {
    world
        .roster
        .iter()
        .find(|(rid, _, _)| *rid == id)
        .map(|(_, _, n)| n.clone())
        .unwrap_or_else(|| format!("player{id}"))
}

fn phase_name(p: rust_strike_core::Phase) -> &'static str {
    match p {
        rust_strike_core::Phase::Warmup => "разминка",
        rust_strike_core::Phase::Freeze => "подготовка",
        rust_strike_core::Phase::Live => "раунд",
        rust_strike_core::Phase::PostRound => "конец раунда",
        rust_strike_core::Phase::MatchOver => "матч завершён",
    }
}

pub fn update_texts(
    world: Res<NetWorld>,
    rs: Res<RenderState>,
    cfg: Res<Config>,
    time: Res<Time>,
    mut texts: ParamSet<(
        Query<&mut Text, With<HpText>>,
        Query<&mut Text, With<AmmoText>>,
        Query<&mut Text, With<MoneyText>>,
        Query<&mut Text, With<TimerText>>,
        Query<&mut Text, With<InfoText>>,
        Query<(&mut Text, &mut Visibility), With<FpsText>>,
        Query<&mut Text, With<ChatText>>,
        Query<(&mut Text, &mut Visibility), With<ChatInputText>>,
    )>,
    input: Res<InputState>,
) {
    let me = world.my_snap_state();

    if let Ok(mut t) = texts.p0().single_mut() {
        let (hp_v, ar) = me.map(|m| (m.health, m.armor)).unwrap_or((0, 0));
        **t = format!("{hp_v} HP   {ar} AR");
    }
    if let Ok(mut t) = texts.p1().single_mut() {
        let (mag, res, w) = me
            .map(|m| (m.mag, m.reserve, def(m.weapon_id)))
            .unwrap_or((0, 0, def(rust_strike_core::WeaponId::Knife)));
        **t = if w.kind == rust_strike_core::weapons::WeaponKind::Knife {
            "Нож".to_string()
        } else {
            format!("{}\n{} / {}", w.name, mag, res)
        };
    }
    if let Ok(mut t) = texts.p2().single_mut() {
        **t = format!("${}", me.map(|m| m.money).unwrap_or(0));
    }
    if let Ok(mut t) = texts.p3().single_mut() {
        let secs = rs.phase_left_secs.max(0.0);
        **t = format!("T {} : {} CT   {}:{:02}", rs.score_t, rs.score_ct, (secs / 60.0) as u32, (secs % 60.0) as u32);
    }
    if let Ok(mut t) = texts.p4().single_mut() {
        let mut line = format!("Раунд {} · {}", rs.round_num, phase_name(rs.phase));
        if rs.bomb_planted {
            line = format!("БОМБА УСТАНОВЛЕНА · {:0.1} с", rs.bomb_expl_in);
        } else if me.map(|m| m.has_bomb).unwrap_or(false) {
            line.push_str("  ·  у вас C4 (удерживай E на сайте)");
        }
        **t = line;
    }
    if let Ok((mut t, mut vis)) = texts.p5().single_mut() {
        if cfg.get_bool("cl_showfps") {
            *vis = Visibility::Visible;
            **t = format!(
                "{:.0} fps  ·  {} мс",
                1.0 / time.delta_secs().max(0.0001),
                world.rtt_ms
            );
        } else {
            *vis = Visibility::Hidden;
        }
    }
    if let Ok(mut t) = texts.p6().single_mut() {
        let mut s = String::new();
        for (line, _) in world.chat.iter().rev().take(6).rev() {
            s.push_str(line);
            s.push('\n');
        }
        **t = s;
    }
    if let Ok((mut t, mut vis)) = texts.p7().single_mut() {
        if input.chat_open {
            *vis = Visibility::Visible;
            **t = format!(
                "{}: {}_",
                if input.chat_team_only { "команде" } else { "всем" },
                input.chat_buf
            );
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

pub fn update_buy_menu_text(
    world: Res<NetWorld>,
    input: Res<InputState>,
    mut buy_text: Query<&mut Text, With<BuyMoneyText>>,
) {
    if let Ok(mut t) = buy_text.single_mut() {
        if input.buy_open {
            let money = world.my_snap_state().map(|m| m.money).unwrap_or(0);
            **t = format!(
                "ЗАКУПКА (клавиши 1-9, 0) — деньги: ${}

1 — Desert Eagle   $700
2 — Кевлар   $650
3 — Кевлар+шлем   $1000
4 — Флеш   $200 (макс 2)
5 — HE   $300
6 — Смок   $300
7 — AK-47   $2700 (T)
8 — M4A1-S   $2900 (CT)
9 — AWP   $4750
0 — Набор сапёра   $400 (CT)

B — закрыть",
                money
            );
        } else {
            **t = String::new();
        }
    }
}

pub fn update_killfeed(
    mut res: ResMut<KillFeed>,
    mut msgs: MessageReader<KillFeedRow>,
    world: Res<NetWorld>,
    mut q: Query<&mut Text, With<KillfeedText>>,
) {
    for row in msgs.read() {
        res.rows.push_back(row.clone());
    }
    let now = std::time::Instant::now();
    res.rows.retain(|r| now.duration_since(r.at).as_secs_f32() < 6.0);
    while res.rows.len() > 5 {
        res.rows.pop_front();
    }
    if let Ok(mut t) = q.single_mut() {
        let mut s = String::new();
        for r in &res.rows {
            let kn = r.killer.map(|k| name_lookup(&world, k)).unwrap_or_else(|| "мир".into());
            let vn = name_lookup(&world, r.victim);
            let hs = if r.headshot { " ✷" } else { "" };
            s.push_str(&format!("{kn} [{}{}] {vn}\n", def(r.weapon).name, hs));
        }
        **t = s;
    }
}

pub fn update_scoreboard(input: Res<InputState>, world: Res<NetWorld>, mut score_root: Query<&mut Visibility, With<ScoreRoot>>, mut q: Query<&mut Text, With<ScoreText>>) {
    let show = input.scores_held;
    if let Ok(mut v) = score_root.single_mut() {
        v.set_visibility(show);
    }
    if let Ok(mut t) = q.single_mut() {
        if !show {
            **t = String::new();
            return;
        }
        let mut s = format!("{:<18} {:>3} {:>3} {:>7}  {}\n---\n", "игрок", "K", "D", "$", "ком.");
        if let Some(latest) = world.latest() {
            let mut rows: Vec<_> = latest.players.iter().collect();
            rows.sort_by_key(|p| (p.team.map(|t| t as u8).unwrap_or(9), std::cmp::Reverse(p.kills)));
            for p in rows {
                s.push_str(&format!(
                    "{:<18} {:>3} {:>3} {:>7}  {}{}\n",
                    name_lookup(&world, p.id),
                    p.kills,
                    p.deaths,
                    format!("${}", p.money),
                    match p.team { Some(Team::T) => "T", Some(Team::CT) => "CT", None => "—" },
                    if p.alive { "" } else { "  ☠" }
                ));
            }
        }
        **t = s;
    }
}

pub fn update_console(
    input: Res<InputState>,
    mut log_res: ResMut<ConsoleLog>,
    mut msgs: MessageReader<ConsoleLine>,
    mut root: Query<&mut Visibility, With<ConsoleRoot>>,
    mut texts: ParamSet<(Query<&mut Text, With<ConsoleLogText>>, Query<&mut Text, With<ConsoleInputText>>)>,
) {
    for m in msgs.read() {
        log_res.lines.push(m.text.clone());
        if log_res.lines.len() > 200 {
            log_res.lines.remove(0);
        }
    }
    if let Ok(mut v) = root.single_mut() {
        v.set_visibility(input.console_open);
    }
    if let Ok(mut t) = texts.p0().single_mut() {
        let start = log_res.lines.len().saturating_sub(16);
        **t = log_res.lines[start..].join("\n");
    }
    if let Ok(mut t) = texts.p1().single_mut() {
        **t = format!("] {}", input.console_buf);
    }
}

// ---------------------------------------------------------------------------
// Overlays: crosshair, radar, blind/flash, progress
// ---------------------------------------------------------------------------

pub fn update_crosshair(
    cfg: Res<Config>,
    input: Res<InputState>,
    world: Res<NetWorld>,
    pred: Option<Res<Prediction>>,
    ui: Res<Ui>,
    mut parts: Query<(&mut Node, &mut BackgroundColor, &mut Visibility), With<CrosshairPart>>,
) {
    let me = world.my_snap_state();
    let scoped = pred.as_ref().map(|p| p.scoped).unwrap_or(false);
    let alive = me.map(|m| m.alive).unwrap_or(false);
    let show = alive && !scoped && !input.console_open && !input.chat_open && !input.buy_open;

    let size = cfg.get_f32("cl_crosshairsize").max(0.5);
    let mut gap = cfg.get_f32("cl_crosshairgap");
    // Dynamic spread: gap opens with fire inaccuracy, movement and airtime.
    if let Some(p) = pred.as_ref() {
        let s = &p.state;
        let mut spread = s.fire.inaccuracy_fire * 6.0;
        spread += (s.horizontal_speed() / 250.0).min(1.0) * 4.0;
        if !s.on_ground {
            spread += 6.0;
        }
        if s.ducking {
            spread *= 0.5;
        }
        gap += spread;
    }
    let th = cfg.get_f32("cl_crosshairthickness").max(0.5);
    let dot = cfg.get_bool("cl_crosshairdot");
    let outline = cfg.get_bool("cl_crosshair_drawoutline");
    let ot = cfg.get_f32("cl_crosshair_outlinethickness").max(0.5);
    let mut color = match cfg.get_u32("cl_crosshaircolor") {
        0 => Color::srgb(0.8, 0.1, 0.1),
        2 => Color::srgb(0.95, 0.9, 0.1),
        3 => Color::srgb(0.2, 0.4, 0.95),
        4 => Color::srgb(0.2, 0.9, 0.9),
        5 => Color::srgb(
            cfg.get_f32("cl_crosshaircolor_r") / 255.0,
            cfg.get_f32("cl_crosshaircolor_g") / 255.0,
            cfg.get_f32("cl_crosshaircolor_b") / 255.0,
        ),
        _ => Color::srgb(0.1, 0.95, 0.2),
    };
    if cfg.get_bool("cl_crosshairusealpha") {
        color = color.with_alpha(cfg.get_f32("cl_crosshairalpha") / 255.0);
    }

    // Layout: [0..4] outlines, [4..8] arms, [8] dot.
    let arms: [(f32, f32, f32, f32); 4] = [
        (-(gap + size), -(th / 2.0), size, th),
        (gap, -(th / 2.0), size, th),
        (-(th / 2.0), -(gap + size), th, size),
        (-(th / 2.0), gap, th, size),
    ];
    for i in 0..4 {
        if let Ok((mut node, mut bg, mut vis)) = parts.get_mut(ui.crosshair[i]) {
            let (ox, oy, ow, oh) = arms[i];
            node.margin = UiRect { left: Val::Px(ox - ot), top: Val::Px(oy - ot), ..default() };
            node.width = Val::Px(ow + ot * 2.0);
            node.height = Val::Px(oh + ot * 2.0);
            bg.0 = Color::srgba(0.0, 0.0, 0.0, 0.85);
            *vis = if show && outline { Visibility::Visible } else { Visibility::Hidden };
        }
    }
    for i in 0..4 {
        if let Ok((mut node, mut bg, mut vis)) = parts.get_mut(ui.crosshair[4 + i]) {
            let (ox, oy, ow, oh) = arms[i];
            node.margin = UiRect { left: Val::Px(ox), top: Val::Px(oy), ..default() };
            node.width = Val::Px(ow);
            node.height = Val::Px(oh);
            bg.0 = color;
            *vis = if show { Visibility::Visible } else { Visibility::Hidden };
        }
    }
    if let Ok((mut node, mut bg, mut vis)) = parts.get_mut(ui.crosshair[8]) {
        node.margin = UiRect { left: Val::Px(-(th / 2.0)), top: Val::Px(-(th / 2.0)), ..default() };
        node.width = Val::Px(th);
        node.height = Val::Px(th);
        bg.0 = color;
        *vis = if show && dot { Visibility::Visible } else { Visibility::Hidden };
    }
}

pub fn update_radar(
    ui: Res<Ui>,
    world: Res<NetWorld>,
    rs: Res<RenderState>,
    pred: Option<Res<Prediction>>,
    mut radar: ParamSet<(
        Query<(&mut Node, &mut BackgroundColor, &mut Visibility), With<RadarDot>>,
        Query<&mut Visibility, With<RadarRoot>>,
    )>,
) {
    let playing = world.connected && !world.snaps.is_empty();
    if let Ok(mut v) = radar.p1().single_mut() {
        v.set_visibility(playing);
    }
    if !playing {
        return;
    }
    let mut dots = radar.p0();
    let my = pred.as_ref().map(|p| p.state.origin).unwrap_or(glam::Vec3::ZERO);
    let my_team = pred.as_ref().and_then(|p| p.state.team);
    let scale = 82.0 / 2100.0;
    let mut idx = 0usize;

    let place = |dots: &mut Query<(&mut Node, &mut BackgroundColor, &mut Visibility), With<RadarDot>>,
                     idx: &mut usize,
                     pos: glam::Vec3,
                     color: Color| {
        if *idx >= ui.radar_dots.len() {
            return;
        }
        if let Ok((mut node, mut bg, mut vis)) = dots.get_mut(ui.radar_dots[*idx]) {
            let x = 90.0 + pos.x * scale;
            let y = 90.0 + pos.z * scale * (1500.0 / 2100.0);
            node.left = Val::Px(x.clamp(3.0, 172.0));
            node.top = Val::Px(y.clamp(3.0, 172.0));
            bg.0 = color;
            vis.set_visibility(true);
        }
        *idx += 1;
    };

    place(&mut dots, &mut idx, my, Color::WHITE);
    if let Some(map) = &world.map {
        let my_eye = my + glam::Vec3::new(0.0, consts::EYE_STAND, 0.0);
        for v in &rs.players {
            if !v.alive {
                continue;
            }
            let teammate = v.team == my_team && my_team.is_some();
            let spotted = !teammate
                && {
                    let chest = v.pos + glam::Vec3::new(0.0, 50.0, 0.0);
                    !rust_strike_core::collision::segment_blocked(map.solids(), my_eye, chest)
                };
            if teammate || spotted {
                let color = match v.team {
                    Some(Team::T) => Color::srgb(0.9, 0.55, 0.15),
                    Some(Team::CT) => Color::srgb(0.3, 0.5, 0.95),
                    None => Color::srgb(0.5, 0.5, 0.5),
                };
                place(&mut dots, &mut idx, v.pos, color);
            }
        }
        if rs.bomb_planted {
            if let Some(bpos) = rs.bomb_pos {
                place(&mut dots, &mut idx, bpos, Color::srgb(0.95, 0.1, 0.1));
            }
        }
    }
    for i in idx..ui.radar_dots.len() {
        if let Ok((_, _, mut vis)) = dots.get_mut(ui.radar_dots[i]) {
            vis.set_visibility(false);
        }
    }
}

pub fn update_overlays(
    fx: Res<FxTimers>,
    world: Res<NetWorld>,
    time: Res<Time>,
    pred: Option<Res<Prediction>>,
    mut bgs: ParamSet<(Query<&mut BackgroundColor, With<BlindNode>>, Query<&mut BackgroundColor, With<FlashNode>>)>,
    mut prog_node: Query<&mut Node, With<ProgressBar>>,
    mut prog_root: Query<&mut Visibility, With<ProgressRoot>>,
    mut prog_label: Query<&mut Text, With<ProgressLabel>>,
    input: Res<InputState>,
) {
    // Blind/flash timers are set by audio::dispatch_game_events — the single
    // consumer of world.events.

    // Blind from server state as well.
    let mut blind_alpha = if fx.blind_until > time.elapsed_secs() {
        ((fx.blind_until - time.elapsed_secs()) / 0.9).clamp(0.12, 1.0) * 0.95
    } else {
        0.0
    };
    if let Some(me) = world.my_snap_state() {
        if me.blind_ticks > 26 {
            blind_alpha = blind_alpha.max(0.9);
        } else if me.blind_ticks > 0 {
            blind_alpha = blind_alpha.max(me.blind_ticks as f32 / 26.0);
        }
    }
    if let Ok(mut bg) = bgs.p0().single_mut() {
        bg.0 = Color::srgba(1.0, 1.0, 1.0, blind_alpha);
    }
    let flash_alpha = ((fx.flash_until - time.elapsed_secs()) * 1.4).clamp(0.0, 0.4);
    if let Ok(mut bg) = bgs.p1().single_mut() {
        bg.0 = Color::srgba(0.8, 0.05, 0.05, flash_alpha);
    }

    // Plant / defuse progress.
    let me = world.my_snap_state();
    let (plant, defuse, kit) = me
        .map(|m| (m.plant_progress, m.defuse_progress, m.kit))
        .unwrap_or((0.0, 0.0, false));
    let frac = if plant > 0.01 {
        Some((plant / consts::PLANT_TIME_SECS, "УСТАНОВКА БОМБЫ"))
    } else if defuse > 0.01 {
        let need = if kit { consts::DEFUSE_TIME_KIT_SECS } else { consts::DEFUSE_TIME_SECS };
        Some((defuse / need, "ОБЕЗВРЕЖИВАНИЕ"))
    } else {
        None
    };
    if let Ok(mut node) = prog_node.single_mut() {
        if let Some((f, _)) = frac {
            node.width = Val::Percent((f * 100.0).clamp(0.0, 100.0));
        } else {
            node.width = Val::Percent(0.0);
        }
    }
    if let Ok(mut v) = prog_root.single_mut() {
        v.set_visibility(frac.is_some());
    }
    if let Ok(mut t) = prog_label.single_mut() {
        **t = frac.map(|(_, label)| label.to_string()).unwrap_or_default();
    }
    let _ = (input, pred);
}

// ---------------------------------------------------------------------------
// Menus, cursor, buttons
// ---------------------------------------------------------------------------

pub fn update_menus(
    mut input: ResMut<InputState>,
    focus: Res<crate::WindowFocus>,
    mut cfg: ResMut<crate::config::Config>,
    app_team: Res<crate::AppArgs>,
    handle: Res<NetHandle>,
    world: Res<NetWorld>,
    state: Res<State<AppState>>,
    mut next_state: ResMut<NextState<AppState>>,
    buttons: Query<(Entity, &Interaction, &MenuButton)>,
    mut vis: ParamSet<(
        Query<&mut Visibility, With<MenuRoot>>,
        Query<&mut Visibility, With<TeamRoot>>,
        Query<&mut Visibility, With<PauseRoot>>,
        Query<&mut Visibility, With<BuyRoot>>,
        Query<&mut Visibility, With<ConsoleRoot>>,
        Query<&mut Visibility, With<ScopeRoot>>,
        Query<&mut Visibility, With<SettingsRoot>>,
    )>,
    mut cursor: Query<&mut CursorOptions>,
    mut quit_msg: Option<MessageWriter<AppExit>>,
    mut cursor_gen: Local<u32>,
    mut reapply_frames: Local<u8>,
    mut pressed_prev: Local<HashSet<Entity>>,
) {
    let playing = state.get() == &AppState::Playing;
    let my_team = world.my_snap_state().and_then(|m| m.team);
    let cli_team = app_team.team.is_some();

    // Auto-open team menu when unassigned (unless the client auto-joins).
    if playing && world.connected && my_team.is_none() && !cli_team && !input.pause_open {
        input.team_menu_open = true;
    }
    // Auto-joined via CLI: never show the picker.
    if cli_team {
        input.team_menu_open = false;
    }

    if let Ok(mut v) = vis.p0().single_mut() {
        v.set_visibility(!playing);
    }
    if let Ok(mut v) = vis.p1().single_mut() {
        v.set_visibility(playing && input.team_menu_open);
    }
    if let Ok(mut v) = vis.p2().single_mut() {
        v.set_visibility(playing && input.pause_open);
    }
    if let Ok(mut v) = vis.p3().single_mut() {
        v.set_visibility(playing && input.buy_open);
    }
    if let Ok(mut v) = vis.p4().single_mut() {
        v.set_visibility(playing && input.console_open);
    }
    if let Ok(mut v) = vis.p5().single_mut() {
        v.set_visibility(playing && world.my_snap_state().map(|m| m.zoom > 0).unwrap_or(false));
    }

    if let Ok(mut v) = vis.p5().single_mut() {
        v.set_visibility(playing && world.my_snap_state().map(|m| m.zoom > 0).unwrap_or(false) && !input.settings_open);
    }
    if let Ok(mut v) = vis.p6().single_mut() {
        v.set_visibility(input.settings_open);
    }
    let want_cursor = !playing
        || input.chat_open
        || input.console_open
        || input.pause_open
        || input.team_menu_open
        || input.buy_open
        || input.settings_open;
    // Windows drops the pointer grab when the window loses focus; Bevy only
    // applies CursorOptions on value change, so after Alt-Tab the cursor
    // would stay visible forever. On focus gain: set None for one frame so
    // the next Locked/Hidden assignment registers as a change.
    if focus.generation != *cursor_gen {
        *cursor_gen = focus.generation;
        if !want_cursor {
            *reapply_frames = 2;
        }
    }
    if let Ok(mut c) = cursor.single_mut() {
        if *reapply_frames > 0 {
            *reapply_frames -= 1;
            c.grab_mode = bevy::window::CursorGrabMode::None;
            c.visible = true;
        } else if want_cursor {
            c.grab_mode = bevy::window::CursorGrabMode::None;
            c.visible = true;
        } else {
            c.grab_mode = bevy::window::CursorGrabMode::Locked;
            c.visible = false;
        }
    }

    // Bevy 0.17 keeps Interaction::Pressed every frame the button is held;
    // act only on the press edge (entity newly entered the Pressed set).
    let mut pressed_now = HashSet::new();
    for (ent, interaction, mb) in buttons.iter() {
        if *interaction != Interaction::Pressed {
            continue;
        }
        pressed_now.insert(ent);
        if pressed_prev.contains(&ent) {
            continue;
        }
        match mb.0 {
            MenuAction::Connect => {
                handle.to_net.send(ToNet::Connect { name: connect_name() }).ok();
            }
            MenuAction::ImportCs2 => {
                // Import into the ACTIVE config so settings apply immediately;
                // persisting stays with the SettingsSave button.
                let report = import_cs2_config(&mut cfg);
                for l in report {
                    println!("[cs2_import] {l}");
                }
            }
            MenuAction::Quit => {
                if let Some(w) = quit_msg.as_mut() { w.write(AppExit::Success); }
            }
            MenuAction::TeamT => {
                handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team: 0 })).ok();
                input.team_menu_open = false;
            }
            MenuAction::TeamCT => {
                handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team: 1 })).ok();
                input.team_menu_open = false;
            }
            MenuAction::TeamSpec => {
                handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team: 255 })).ok();
                input.team_menu_open = false;
            }
            MenuAction::Resume => input.pause_open = false,
            MenuAction::Disconnect => {
                handle.to_net.send(ToNet::Disconnect).ok();
                next_state.set(AppState::Menu);
            }
            MenuAction::Restart => {
                handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::Restart)).ok();
                input.pause_open = false;
            }
            MenuAction::SettingsOpen => {
                input.settings_open = true;
                input.pause_open = false;
                input.team_menu_open = false;
                input.buy_open = false;
                input.console_open = false;
                input.clear_held_buttons();
            }
            MenuAction::SettingsClose => input.settings_open = false,
            MenuAction::SettingsSave => {
                let mut cfg2 = cfg.clone();
                match crate::config::save_config(&cfg2, std::path::Path::new("cfg/config.cfg")) {
                    Ok(()) => println!("[cfg] настройки сохранены в cfg/config.cfg"),
                    Err(e) => println!("[cfg] не удалось сохранить: {e}"),
                }
                let _ = &mut cfg2;
            }
            MenuAction::Adjust(cvar, delta) => {
                let v = cfg.get_f32(cvar);
                let nv = match cvar {
                    "sensitivity" => (v + delta).clamp(0.05, 8.0),
                    "zoom_sensitivity_ratio" => (v + delta).clamp(0.1, 3.0),
                    "cl_crosshairsize" => (v + delta).clamp(0.0, 14.0),
                    "cl_crosshairgap" => (v + delta).clamp(-6.0, 14.0),
                    "cl_crosshairthickness" => (v + delta).clamp(0.5, 6.0),
                    "cl_crosshair_outlinethickness" => (v + delta).clamp(0.5, 4.0),
                    "cl_crosshairalpha" => (v + delta).clamp(0.0, 255.0),
                    _ => v,
                };
                cfg.set(cvar, &format!("{:.2}", nv));
            }
            MenuAction::Toggle(cvar) => {
                let nv = !cfg.get_bool(cvar);
                cfg.set(cvar, if nv { "1" } else { "0" });
            }
            MenuAction::CycleCrosshairColor(dir) => {
                let v = cfg.get_u32("cl_crosshaircolor");
                let nv = if dir > 0.0 { v + 1 } else { v + 5 };
                cfg.set("cl_crosshaircolor", &(nv % 6).to_string());
            }
        }
    }
    *pressed_prev = pressed_now;
}

fn connect_name() -> String {
    std::fs::read_to_string("cfg/name.txt")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "player".into())
}
