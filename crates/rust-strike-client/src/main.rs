//! rust-strike-client — Bevy front-end: raw-ish mouse input with CS2 sensitivity
//! math, 128 Hz client prediction, interpolation, HUD, console, menus.

mod audio;
mod config;
mod hud;
mod hud_fx;
mod net;
mod render;
mod sim;
mod textures;
mod viewmodels;

use std::collections::VecDeque;

use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::input::ButtonInput;
use bevy::prelude::*;

use rust_strike_core::player::btn;
use rust_strike_core::player::{CmdEvent, PlayerState};
use rust_strike_core::{movement, weapons, Map, PlayerCmd};
use rust_strike_net::Snapshot;

use audio::{LocalSoundQueue, SoundAssets, SoundQueue};
use config::{Config, ExecContext};
use net::{FromNet, NetHandle, ToNet};
use sim::{NetWorld, Prediction};

// ---------------------------------------------------------------------------
// App state & resources
// ---------------------------------------------------------------------------

#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppState {
    #[default]
    Menu,
    Playing,
}

/// Transient input state assembled from binds.
#[derive(Resource, Default)]
pub struct InputState {
    pub name: String,
    pub connect_target: String,
    pub buttons: u16,
    /// One-shot command events for the next tick.
    pub events: Vec<CmdEvent>,
    pub scores_held: bool,
    pub buy_open: bool,
    pub console_open: bool,
    pub chat_open: bool,
    pub chat_team_only: bool,
    pub chat_buf: String,
    pub console_buf: String,
    pub team_menu_open: bool,
    pub pause_open: bool,
    pub settings_open: bool,
    /// Rows of the buy menu currently hovered/purchase requests.
    pub buy_requests: Vec<rust_strike_core::round::BuyItem>,
}

impl InputState {
    /// Drop held movement/fire buttons when an overlay takes over input,
    /// so keys released while typing can't stick (M2u).
    pub fn clear_held_buttons(&mut self) {
        self.buttons &= !(btn::FORWARD | btn::BACK | btn::MOVELEFT | btn::MOVERIGHT
            | btn::JUMP | btn::DUCK | btn::WALK | btn::ATTACK | btn::ATTACK2);
    }

    fn press_command(&mut self, cmd: &str, tick_frac: f32, predicted: &PlayerState) {
        match cmd {
            "+forward" => self.buttons |= btn::FORWARD,
            "+back" => self.buttons |= btn::BACK,
            "+moveleft" => self.buttons |= btn::MOVELEFT,
            "+moveright" => self.buttons |= btn::MOVERIGHT,
            "+jump" => self.buttons |= btn::JUMP,
            "+duck" => self.buttons |= btn::DUCK,
            "+walk" => self.buttons |= btn::WALK,
            "+use" => self.buttons |= btn::USE,
            "+reload" => self.buttons |= btn::RELOAD,
            "+attack" => {
                // Menus own the input: no firing through buy/settings/pause (M3u).
                if self.buy_open || self.settings_open || self.pause_open {
                    return;
                }
                self.buttons |= btn::ATTACK;
                self.events.push(CmdEvent::Shoot { frac: tick_frac });
            }
            "+attack2" => {
                if self.buy_open || self.settings_open || self.pause_open {
                    return;
                }
                self.buttons |= btn::ATTACK2;
                if weapons::def(predicted.inv.active_id()).scoped {
                    self.events.push(CmdEvent::ZoomToggle);
                } else if predicted.inv.active_id() == rust_strike_core::WeaponId::Knife {
                    self.events.push(CmdEvent::AltShoot { frac: tick_frac });
                }
            }
            "+scores" => self.scores_held = true,
            "slot1" => self.events.push(CmdEvent::SelectSlot { slot: 1 }),
            "slot2" => self.events.push(CmdEvent::SelectSlot { slot: 2 }),
            "slot3" => self.events.push(CmdEvent::SelectSlot { slot: 3 }),
            "slot4" => self.events.push(CmdEvent::SelectSlot { slot: 4 }),
            "slot5" => self.events.push(CmdEvent::SelectSlot { slot: 5 }),
            "slot6" => self.events.push(CmdEvent::SelectSlot { slot: 6 }),
            "slot7" => self.events.push(CmdEvent::SelectSlot { slot: 7 }),
            "slot8" => self.events.push(CmdEvent::SelectSlot { slot: 8 }),
            "slot9" => self.events.push(CmdEvent::SelectSlot { slot: 9 }),
            "slot0" => self.events.push(CmdEvent::SelectSlot { slot: 0 }),
            "drop" => self.events.push(CmdEvent::DropWeapon),
            "buymenu" => {
                self.buy_open = !self.buy_open;
                if self.buy_open {
                    self.clear_held_buttons();
                }
                println!("[input] buy menu -> {}", if self.buy_open { "open" } else { "closed" });
            }
            "toggleconsole" => {
                self.console_open = !self.console_open;
                if self.console_open {
                    self.clear_held_buttons();
                }
            }
            "lastinv" => {} // handled by HUD-less shortcut below (MVP: slot cycle)
            "say" => {
                self.chat_open = true;
                self.chat_team_only = false;
                self.chat_buf.clear();
                self.clear_held_buttons();
            }
            "say_team" => {
                self.chat_open = true;
                self.chat_team_only = true;
                self.chat_buf.clear();
                self.clear_held_buttons();
            }
            "teammenu" => self.team_menu_open = !self.team_menu_open,
            _ => {}
        }
    }

    fn release_command(&mut self, cmd: &str) {
        match cmd {
            "+forward" => self.buttons &= !btn::FORWARD,
            "+back" => self.buttons &= !btn::BACK,
            "+moveleft" => self.buttons &= !btn::MOVELEFT,
            "+moveright" => self.buttons &= !btn::MOVERIGHT,
            "+jump" => self.buttons &= !btn::JUMP,
            "+duck" => self.buttons &= !btn::DUCK,
            "+walk" => self.buttons &= !btn::WALK,
            "+use" => self.buttons &= !btn::USE,
            "+reload" => self.buttons &= !btn::RELOAD,
            "+attack" => self.buttons &= !btn::ATTACK,
            "+attack2" => self.buttons &= !btn::ATTACK2,
            "+scores" => self.scores_held = false,
            _ => {}
        }
    }
}

/// Snapshot-derived render state (interpolated).
#[derive(Resource, Clone)]
pub struct RenderState {
    pub players: Vec<render::PlayerView>,
    pub grenades: Vec<(u32, rust_strike_core::grenades::NadeKind, glam::Vec3)>,
    pub smokes: Vec<(glam::Vec3, f32)>,
    pub bomb_pos: Option<glam::Vec3>,
    pub bomb_planted: bool,
    pub bomb_expl_in: f32,
    pub phase: rust_strike_core::Phase,
    pub round_num: u32,
    pub score_t: u32,
    pub score_ct: u32,
    pub phase_left_secs: f32,
}

impl Default for RenderState {
    fn default() -> Self {
        RenderState {
            players: Vec::new(),
            grenades: Vec::new(),
            smokes: Vec::new(),
            bomb_pos: None,
            bomb_planted: false,
            bomb_expl_in: 0.0,
            phase: rust_strike_core::Phase::Warmup,
            round_num: 0,
            score_t: 0,
            score_ct: 0,
            phase_left_secs: 0.0,
        }
    }
}

#[derive(Resource)]
pub struct AppArgs {
    pub connect: Option<String>,
    /// Auto-join a side after connect: "T" / "CT".
    pub team: Option<String>,
    /// Open the buy menu right after connecting (--buy, testing).
    pub open_buy: bool,
    /// Hold W forever (--autorun, testing).
    pub autorun: bool,
    /// Select a slot N seconds after connect (--slot N, testing).
    pub select_slot: Option<u8>,
    /// Buy an item after connect (--buy <name>, testing).
    pub buy_item: Option<String>,
    /// Open the settings screen after connect (--settings, testing).
    pub open_settings: bool,
    /// Save 3 frames to disk after connect (--autoshot, testing).
    pub autoshot: bool,
}

/// Whether the primary window currently has keyboard/mouse focus.
/// `generation` increments on every change (used to re-apply the cursor grab,
/// which Windows silently drops on unfocus).
#[derive(Resource, Default)]
pub struct WindowFocus {
    pub focused: bool,
    pub generation: u32,
}

/// Previous window mode for the F11 fullscreen toggle.
#[derive(Resource)]
pub struct FullscreenToggle {
    pub saved_mode: bevy::window::WindowMode,
}

/// Saves a frame to disk once, N seconds after connect (smoke-test helper).
#[derive(Resource)]
pub struct AutoShot {
    pub at_secs: f64,
    pub done: bool,
    pub path: String,
    pub seq: u32,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut connect = None;
    let mut team = None;
    let mut open_buy = false;
    let mut autorun = false;
    let mut select_slot = None;
    let mut buy_item = None;
    let mut open_settings = false;
    let mut autoshot = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "connect" => connect = args.get(i + 1).cloned(),
            "--team" | "-t" => team = args.get(i + 1).cloned(),
            "--autorun" => autorun = true,
            "--slot" => {
                i += 1;
                select_slot = args.get(i).and_then(|v| v.parse().ok());
            }
            "--buy" => {
                // `--buy <item>` auto-purchases that item after spawn; a bare
                // `--buy` opens the buy menu.
                match args.get(i + 1) {
                    Some(v) if !v.starts_with('-') => {
                        i += 1;
                        buy_item = Some(v.clone());
                    }
                    _ => open_buy = true,
                }
            }
            "--settings" => open_settings = true,
            "--autoshot" => autoshot = true,
            other => {
                let _ = other;
            }
        }
        i += 1;
    }

    let mut cfg = Config::new();
    // +cvar overrides from CLI.
    let mut j = 0;
    while j < args.len() {
        if args[j].starts_with('+') {
            let name = args[j].trim_start_matches('+').to_string();
            if let Some(val) = args.get(j + 1) {
                cfg.set(&name, val);
            }
        }
        j += 1;
    }
    // Load config.cfg + autoexec.cfg from ./cfg.
    {
        let mut ctx = ExecContext::default();
        for f in ["config.cfg", "autoexec.cfg"] {
            let p = std::path::Path::new("cfg").join(f);
            if p.exists() {
                let _ = config::exec_file(&mut cfg, &p, &mut ctx);
            }
        }
    }

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "rust-strike".into(),
            mode: bevy::window::WindowMode::Windowed,
            present_mode: bevy::window::PresentMode::Immediate, // минимальная задержка
            ..default()
        }),
        ..default()
    }))
    .insert_resource(ClearColor(Color::srgb(0.55, 0.65, 0.78)))
    .insert_resource(cfg)
    .insert_resource(NetWorld::new())
    .insert_resource(InputState::default())
    .insert_resource(RenderState::default())
    .insert_resource(KillFeed::default())
    .insert_resource(SoundQueue::default())
    .insert_resource(LocalSoundQueue::default())
    .insert_resource(viewmodels::VmSpring::default())
    .init_resource::<SoundAssets>()
    .init_resource::<render::GfxCache>()
    .init_resource::<render::MapAssets>()
    .init_resource::<render::BattleFx>()
    .init_resource::<hud_fx::Feedback>()
    .insert_resource(AppArgs {
        connect,
        team,
        open_buy,
        autorun,
        select_slot,
        buy_item,
        open_settings,
        autoshot,
    })
    .insert_resource(WindowFocus::default())
    .insert_resource(FullscreenToggle {
        saved_mode: bevy::window::WindowMode::Windowed,
    })
    .insert_resource(AutoShot {
        at_secs: 3.0,
        done: false,
        path: "client_frame.png".into(),
        seq: 0,
    })
    .init_state::<AppState>();

    // Net thread: address from CLI arg or connect_target cvar.
    let connect_arg = app.world_mut().resource::<AppArgs>().connect.clone();
    let (target, name) = {
        let cfg = app.world_mut().resource::<Config>();
        (
            connect_arg.clone().unwrap_or_else(|| cfg.get("connect_target")),
            if connect_arg.is_some() { cfg.get("name") } else { String::new() },
        )
    };
    app.insert_resource(spawn_handle(target.clone(), name))
        .insert_resource(NetTarget(target))
        .add_message::<KillFeedRow>()
        .add_message::<ConsoleLine>()
        .add_systems(
            Startup,
            (
                render::setup_scene,
                (hud::setup_ui, hud::spawn_settings_ui).chain(),
                audio::startup_sounds,
            ),
        )
        .add_systems(Update, (render::bind_ui_camera, track_focus))
        .add_systems(Update, render::scene_census)
        .add_systems(
            Startup,
            init_input_state,
        )
        // The latency-critical pipeline MUST run in a fixed order every frame:
        // net -> input -> sim -> interpolation -> map -> camera. Without these
        // constraints the multithreaded executor may reorder them per frame,
        // which shows up as view jitter while moving.
        .add_systems(
            Update,
            (
                handle_net_messages,
                audio::dispatch_game_events,
                input_system,
                sim_tick,
                interp_players,
                render::update_map,
                render::spawn_players,
                render::move_players,
                render::animate_soldiers,
                render::update_held_weapons,
                render::update_fx,
                render::update_battle_fx,
                render::animate_battle_fx,
                render::update_camera,
                viewmodels::update_viewmodel,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                hud::update_texts,
                hud::update_buy_menu_text,
                hud::update_killfeed,
                hud::update_scoreboard,
                hud::update_console,
            ),
        )
        .add_systems(Update, (hud::update_crosshair, hud::update_settings, hud::update_radar, hud::update_overlays, hud_fx::draw_feedback).chain())
        .add_systems(Update, (hud::update_menus, auto_screenshot, fps_limiter))
        .add_systems(Update, (audio::play_sounds, audio::bomb_beeps));

    println!(
        "[app] plugins: ui={} render={} sprite={}",
        app.is_plugin_added::<bevy::ui::UiPlugin>(),
        app.is_plugin_added::<bevy::render::RenderPlugin>(),
        app.is_plugin_added::<bevy::sprite::SpritePlugin>(),
    );
    app.run();
}

#[derive(Resource)]
pub struct NetTarget(pub String);

fn spawn_handle(target: String, name: String) -> NetHandle {
    net::spawn(target, name)
}

fn welcome_age() -> bool {
    // The team menu dismisses ~immediately after --team; give it a moment.
    true
}

fn track_focus(
    mut focus: ResMut<WindowFocus>,
    mut events: MessageReader<bevy::window::WindowFocused>,
) {
    for e in events.read() {
        focus.focused = e.focused;
        focus.generation += 1;
        println!("[window] focus={}", e.focused);
    }
}

/// Cache name/connect_target into InputState for console use.
fn init_input_state(mut input: ResMut<InputState>, cfg: Res<Config>) {
    input.name = cfg.get("name");
    input.connect_target = cfg.get("connect_target");
}

// ---------------------------------------------------------------------------
// Net message pump
// ---------------------------------------------------------------------------

fn handle_net_messages(
    handle: Res<NetHandle>,
    app_team: Res<AppArgs>,
    mut input: ResMut<InputState>,
    mut buy_timer_started: Local<bool>,
    mut buy_opened: Local<bool>,
    mut world: ResMut<NetWorld>,
    mut pred: Option<ResMut<Prediction>>,
    cfg: Res<Config>,
    mut state: ResMut<NextState<AppState>>,
    mut killfeed: MessageWriter<KillFeedRow>,
    mut commands: Commands,
) {
    if *buy_timer_started && !*buy_opened && welcome_age() {
        *buy_opened = true;
        input.buy_open = true;
        println!("[input] buy menu -> open (--buy)");
    }
    while let Ok(msg) = handle.from_net.try_recv() {
        match msg {
            FromNet::Welcome { player_id, map_name, tick_rate, .. } => {
                println!("[client] welcome: id={player_id} map={map_name} rate={tick_rate}");
                world.connected = true;
                let team_arg = app_team.team.clone();
                if let Some(t) = team_arg {
                    let team = match t.to_ascii_uppercase().as_str() {
                        "T" => 0u8,
                        "CT" => 1,
                        _ => 2,
                    };
                    handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team })).ok();
                }
                if app_team.open_buy && !*buy_timer_started {
                    *buy_timer_started = true;
                }
                world.my_id = player_id;
                world.map_name = map_name.clone();
                world.tick_rate = tick_rate;
                world.connect_error = None;
                let map = load_map(&map_name);
                world.map = Some(map.clone());
                let name = cfg.get("name");
                commands.insert_resource(Prediction::new(player_id));
                let _ = name;
                state.set(AppState::Playing);
                world.add_chat(format!("Подключено: {} ({})", map_name, tick_rate), [0.6, 1.0, 0.6]);
            }
            FromNet::Snapshot(snap) => {
                world.server_tick = snap.tick;
                for e in &snap.events {
                    world.events.push(e.clone());
                    if let rust_strike_core::GameEvent::PlayerDied { pid, attacker, weapon, headshot } = e {
                        killfeed.write(KillFeedRow {
                            killer: *attacker,
                            victim: *pid,
                            weapon: *weapon,
                            headshot: *headshot,
                            at: std::time::Instant::now(),
                        });
                    }
                }
                if let Some(pred) = pred.as_mut() {
                    if let Some(map) = world.map.clone() {
                        pred.reconcile(&snap, &map);
                    }
                }
                world.snaps.push_back(snap);
                while world.snaps.len() > 512 {
                    world.snaps.pop_front();
                }
            }
            FromNet::Chat { pid, text, team_only } => {
                let name = world
                    .roster
                    .iter()
                    .find(|(id, _, _)| *id == pid)
                    .map(|(_, _, n)| n.clone())
                    .unwrap_or_else(|| format!("player{pid}"));
                let color = if team_only { [0.6, 0.9, 0.6] } else { [0.9, 0.9, 0.9] };
                world.add_chat(format!("{name}: {text}"), color);
            }
            FromNet::Notice(text) => world.add_chat(text, [1.0, 0.85, 0.4]),
            FromNet::Roster(players) => {
                world.roster = players
                    .into_iter()
                    .map(|(id, team, name)| (id, rust_strike_net::team_from_u8(team), name))
                    .collect();
            }
            FromNet::Rtt(rtt) => world.rtt_ms = rtt,
            FromNet::Connected => {}
            FromNet::Disconnected(reason) => {
                world.connected = false;
                world.connect_error = Some(reason.clone());
                world.snaps.clear();
                world.add_chat(format!("Отключено: {reason}"), [1.0, 0.5, 0.4]);
                state.set(AppState::Menu);
                commands.remove_resource::<Prediction>();
                pred = None;
            }
        }
    }
}

pub fn load_map(name: &str) -> Map {
    for base in ["assets/maps", "../../assets/maps"] {
        let path = format!("{base}/{name}.map");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(m) = Map::parse(&text) {
                return m;
            }
        }
    }
    Map::parse(rust_strike_core::map::DEFAULT_MAP_TEXT).expect("builtin map")
}

// ---------------------------------------------------------------------------
// Input → binds
// ---------------------------------------------------------------------------

/// `shift` only affects text input (uppercase, `_`, `:`); bind lookup always
/// passes false so shifted keys keep their binds. Cyrillic is wave 2
/// (ReceivedCharacter), not here.
fn key_name(code: KeyCode, shift: bool) -> Option<&'static str> {
    use KeyCode::*;
    let (lo, up) = match code {
        KeyA => ("a", "A"),
        KeyB => ("b", "B"),
        KeyC => ("c", "C"),
        KeyD => ("d", "D"),
        KeyE => ("e", "E"),
        KeyF => ("f", "F"),
        KeyG => ("g", "G"),
        KeyH => ("h", "H"),
        KeyI => ("i", "I"),
        KeyJ => ("j", "J"),
        KeyK => ("k", "K"),
        KeyL => ("l", "L"),
        KeyM => ("m", "M"),
        KeyN => ("n", "N"),
        KeyO => ("o", "O"),
        KeyP => ("p", "P"),
        KeyQ => ("q", "Q"),
        KeyR => ("r", "R"),
        KeyS => ("s", "S"),
        KeyT => ("t", "T"),
        KeyU => ("u", "U"),
        KeyV => ("v", "V"),
        KeyW => ("w", "W"),
        KeyX => ("x", "X"),
        KeyY => ("y", "Y"),
        KeyZ => ("z", "Z"),
        _ => ("", ""),
    };
    if !lo.is_empty() {
        return Some(if shift { up } else { lo });
    }
    Some(match code {
        Space => "space",
        ControlLeft | ControlRight => "ctrl",
        ShiftLeft | ShiftRight => "shift",
        AltLeft | AltRight => "alt",
        Tab => "tab",
        Digit1 => "1",
        Digit2 => "2",
        Digit3 => "3",
        Digit4 => "4",
        Digit5 => "5",
        Digit6 => "6",
        Digit7 => "7",
        Digit8 => "8",
        Digit9 => "9",
        Digit0 => "0",
        Escape => "escape",
        Backquote => "grave",
        Enter => "enter",
        Minus => if shift { "_" } else { "-" },
        Equal => "=",
        Period => ".",
        Semicolon => if shift { ":" } else { ";" },
        Slash => "/",
        _ => return None,
    })
}

fn input_system(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut cfg: ResMut<Config>,
    mut input: ResMut<InputState>,
    mut pred: Option<ResMut<Prediction>>,
    handle: Res<NetHandle>,
    mut console_log: MessageWriter<ConsoleLine>,
    mut app_exit: MessageWriter<AppExit>,
    app_state: Res<State<AppState>>,
    focus: Res<WindowFocus>,
    app_args: Res<AppArgs>,
    mut fullscreen: ResMut<FullscreenToggle>,
    mut windows: Query<(Entity, &mut bevy::window::Window)>,
    mut commands: Commands,
) {
    // --- mouse look (CS2 sensitivity math: deg = counts × sens × m_yaw) ---
    // Deltas come from raw device events which arrive even when the window is
    // unfocused — ignore them (and drop them) unless we own the mouse.
    if let Some(pred) = pred.as_mut() {
        let typing = input.chat_open || input.console_open;
        // Menus own the mouse: no camera spin while buy/settings/team/pause (M3u).
        let own_mouse = focus.focused && pred.active && !typing && !input.pause_open
            && !input.buy_open && !input.settings_open && !input.team_menu_open;
        if own_mouse {
            let sens = cfg.get_f32("sensitivity");
            let myaw = cfg.get_f32("m_yaw");
            let mpitch = cfg.get_f32("m_pitch");
            let invert = cfg.get_bool("m_invert");
            let flip_x = cfg.get_bool("m_flip_horizontal");
            let scale = if pred.scoped {
                let ratio = cfg.get_f32("zoom_sensitivity_ratio");
                let fov_scale = match pred.state.fire.zoom {
                    1 => 40.0 / 90.0,
                    2 => 10.0 / 90.0,
                    _ => 1.0,
                };
                ratio * fov_scale
            } else {
                1.0
            };
            let dx = if flip_x { -motion.delta.x } else { motion.delta.x } as f64;
            let dy = if invert { -motion.delta.y } else { motion.delta.y } as f64;
            // increasing yaw turns RIGHT in our convention -> mouse right = +
            pred.state.yaw = rust_strike_core::math::normalize_angle(pred.state.yaw + (dx * (sens * myaw * scale) as f64) as f32);
            pred.state.pitch = rust_strike_core::math::clamp_pitch(pred.state.pitch - (dy * (sens * mpitch * scale) as f64) as f32);
        } else {
            // Drop accumulated deltas so they don't fire on focus return.
        }
    }

    // --- F12: instant screenshot ---
    if keys.just_pressed(KeyCode::F12) {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_millis()).unwrap_or(0);
        let path = format!("screenshot_f12_{}.png", n);
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(path.clone()));
        println!("[client] screenshot -> {path}");
    }

    // --- F10: vsync on/off (Immediate = minimal latency, may tear) ---
    if keys.just_pressed(KeyCode::F10) {
        for (_, mut win) in windows.iter_mut() {
            win.present_mode = match win.present_mode {
                bevy::window::PresentMode::Immediate => bevy::window::PresentMode::Fifo,
                _ => bevy::window::PresentMode::Immediate,
            };
            println!("[window] present_mode -> {:?}", win.present_mode);
        }
    }

    // --- F11: fullscreen toggle ---
    if keys.just_pressed(KeyCode::F11) {
        for (ent, mut win) in windows.iter_mut() {
            fullscreen.saved_mode = win.mode.clone();
            win.mode = match win.mode {
                bevy::window::WindowMode::Windowed => {
                    bevy::window::WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current)
                }
                _ => fullscreen.saved_mode.clone(),
            };
            let _ = ent;
            println!("[window] mode -> {:?}", win.mode);
        }
    }

    // --- releases: always processed, even while typing/menus are open, ---
    // --- otherwise keys stick after the overlay closes (M2u).           ---
    for code in keys.get_just_released() {
        if let Some(name) = key_name(*code, false) {
            if let Some(cmd) = cfg.binds.get(name).cloned() {
                input.release_command(&cmd);
            }
        }
    }
    for btn_code in mouse.get_just_released() {
        let name = match btn_code {
            MouseButton::Left => "mouse1",
            MouseButton::Right => "mouse2",
            MouseButton::Middle => "mouse3",
            _ => continue,
        };
        if let Some(cmd) = cfg.binds.get(name).cloned() {
            input.release_command(&cmd);
        }
    }

    // --- console typing ---
    if input.console_open {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        for code in keys.get_just_pressed() {
            if let Some(name) = key_name(*code, shift) {
                match name {
                    "enter" => {
                        let line = std::mem::take(&mut input.console_buf);
                        console_log.write(ConsoleLine { text: format!("] {line}") });
                        let mut cfg_mut = (*cfg).clone();
                        let mut ctx = ExecContext::default();
                        cfg_mut.exec_line(&line, &mut ctx);
                        for l in ctx.lines {
                            console_log.write(ConsoleLine { text: l });
                        }
                        for cmd in ctx.app_commands {
                            run_app_command(&cmd, &mut input, &handle, &mut app_exit, &mut cfg, &mut console_log);
                        }
                    }
                    "space" => input.console_buf.push(' '),
                    "escape" => input.console_open = false,
                    other => {
                        if other.len() == 1 {
                            input.console_buf.push_str(other);
                        }
                    }
                }
            }
        }
        if keys.just_pressed(KeyCode::Backspace) {
            input.console_buf.pop();
        }
        return;
    }

    // --- chat typing ---
    if input.chat_open {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        for code in keys.get_just_pressed() {
            if let Some(name) = key_name(*code, shift) {
                match name {
                    "enter" => {
                        let text = std::mem::take(&mut input.chat_buf);
                        input.chat_open = false;
                        if !text.is_empty() {
                            handle
                                .to_net
                                .send(ToNet::Reliable(rust_strike_net::ClientRelMsg::Say { text, team_only: input.chat_team_only }))
                                .ok();
                        }
                    }
                    "escape" => {
                        input.chat_open = false;
                        input.chat_buf.clear();
                    }
                    "space" => input.chat_buf.push(' '),
                    other => {
                        if other.len() == 1 {
                            input.chat_buf.push_str(other);
                        }
                    }
                }
            }
        }
        if keys.just_pressed(KeyCode::Backspace) {
            input.chat_buf.pop();
        }
        return;
    }

    // --- keyboard & mouse binds ---
    // Sub-tick: fraction of the current simulation tick already elapsed at
    // press time (prediction accumulator) — the server back-extrapolates the
    // shot origin by (1 - frac) of a tick.
    let tick_frac = pred
        .as_ref()
        .map(|p| (p.accum * rust_strike_core::consts::DEFAULT_TICK_RATE as f32).clamp(0.0, 1.0))
        .unwrap_or(0.5);
    if let Some(pred_ref) = pred.as_ref() {
        for code in keys.get_just_pressed() {
            if let Some(name) = key_name(*code, false) {
                if let Some(cmd) = cfg.binds.get(name).cloned() {
                    input.press_command(&cmd, tick_frac, &pred_ref.state);
                }
            }
        }
        for btn_code in mouse.get_just_pressed() {
            let name = match btn_code {
                MouseButton::Left => "mouse1",
                MouseButton::Right => "mouse2",
                MouseButton::Middle => "mouse3",
                _ => continue,
            };
            if let Some(cmd) = cfg.binds.get(name).cloned() {
                input.press_command(&cmd, tick_frac, &pred_ref.state);
            }
        }
    }

    // Test helper: walk forward and fire.
    if app_args.autorun && app_state.get() == &AppState::Playing {
        input.buttons |= btn::FORWARD | btn::ATTACK;
    }

    // Escape closes menus (settings first, then pause).
    if keys.just_pressed(KeyCode::Escape) {
        if input.settings_open {
            input.settings_open = false;
        } else if app_state.get() == &AppState::Playing {
            input.pause_open = !input.pause_open;
            if input.pause_open {
                input.clear_held_buttons();
            }
            input.buy_open = false;
            input.team_menu_open = false;
        }
    }
}

fn run_app_command(
    cmd: &str,
    input: &mut InputState,
    handle: &NetHandle,
    exit: &mut MessageWriter<AppExit>,
    cfg: &mut Config,
    console_log: &mut MessageWriter<ConsoleLine>,
) {
    let mut toks = cmd.split_whitespace();
    match toks.next().unwrap_or("") {
        "connect" => {
            let target = toks.next().map(|s| s.to_string()).unwrap_or_else(|| input.connect_target.clone());
            input.connect_target = target;
            handle.to_net.send(ToNet::Connect { name: input.name.clone() }).ok();
        }
        "disconnect" => { handle.to_net.send(ToNet::Disconnect).ok(); }
        "quit" | "exit" => {
            exit.write(AppExit::Success);
        }
        "kill" => { handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::Kill)).ok(); }
        "jointeam_t" => { handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team: 0 })).ok(); }
        "jointeam_ct" => { handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::JoinTeam { team: 1 })).ok(); }
        "restart" => { handle.to_net.send(ToNet::Reliable(rust_strike_net::ClientRelMsg::Restart)).ok(); }
        "cs2_import" => {
            // Import into the ACTIVE config (same mechanism as the menu button);
            // persisting stays with the SettingsSave button.
            for l in config::import_cs2_config(cfg) {
                console_log.write(ConsoleLine { text: format!("[cs2_import] {l}") });
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Simulation tick (128 Hz): mouse already applied per-frame; build & send cmd.
// ---------------------------------------------------------------------------

fn sim_tick(
    time: Res<Time>,
    app_args: Res<AppArgs>,
    mut did_auto: Local<bool>,
    mut pred: Option<ResMut<Prediction>>,
    world: ResMut<NetWorld>,
    mut input: ResMut<InputState>,
    mut local_sounds: ResMut<LocalSoundQueue>,
    handle: Res<NetHandle>,
    cfg: Res<Config>,
    app_state: Res<State<AppState>>,
    autorun: Res<AppArgs>,
) {
    let Some(pred) = pred.as_mut() else { return };
    let Some(map) = world.map.clone() else { return };
    if app_state.get() != &AppState::Playing {
        return;
    }
    pred.active = true;
    let dt = 1.0 / 128.0;
    pred.accum += time.delta_secs();

    let mut guard = 0;
    while pred.accum >= dt && guard < 8 {
        guard += 1;
        pred.accum -= dt;
        pred.local_tick += 1;

        // Weapon switch via slot keys while buy menu digits are free.
        let mut events = std::mem::take(&mut input.events);
        if !*did_auto && pred.state.alive && time.elapsed_secs_f64() > 4.0 {
            *did_auto = true;
            if let Some(slot) = app_args.select_slot {
                events.push(CmdEvent::SelectSlot { slot });
                println!("[auto] selected slot {slot}");
            }
            if let Some(item) = &app_args.buy_item {
                if let Some(b) = rust_strike_core::round::BuyItem::parse(item) {
                    events.push(CmdEvent::Buy { item: b });
                    println!("[auto] bought {item}");
                }
            }
        }
        if app_args.open_settings && time.elapsed_secs_f64() > 5.0 {
            input.settings_open = true;
        }
        if autorun.autorun && pred.local_tick % 15 == 0 {
            events.push(CmdEvent::Shoot { frac: 0.5 });
        }
        if input.buy_open {
            // number keys buy items when the menu is open
            for e in events.iter_mut() {
                if let CmdEvent::SelectSlot { slot } = e {
                    if let Some(item) = buy_slot_item(*slot) {
                        *e = CmdEvent::Buy { item };
                    }
                }
            }
        }

        // Local movement prediction.
        let cmd = PlayerCmd {
            tick: pred.local_tick,
            buttons: input.buttons,
            yaw: pred.state.yaw,
            pitch: pred.state.pitch,
            events: events.clone(),
        };
        if pred.state.alive {
            // Camera interpolation endpoint: position before this tick.
            pred.prev_origin = pred.state.origin;
            movement::simulate(&map, &mut pred.state, &cmd, dt, &mut Vec::new());
            // Predict fire state (punch, ammo) for instant feedback.
            let local_tick = pred.local_tick;
            // Reload prediction (server confirms via snapshot). Finish first,
            // same order as the server, so a held R can't re-arm the timer.
            if pred.state.fire.reload_end_tick != 0 && local_tick >= pred.state.fire.reload_end_tick {
                weapons::finish_reload(&mut pred.state);
            }
            if input.buttons & btn::RELOAD != 0 {
                if weapons::start_reload(&mut pred.state, local_tick) {
                    local_sounds.reload_started = true;
                }
            }
            let auto = weapons::def(pred.state.inv.active_id()).auto && input.buttons & btn::ATTACK != 0;
            let mut fired = false;
            for e in &events {
                match e {
                    CmdEvent::ZoomToggle => {
                        local_sounds.zoomed = true;
                    }
                    CmdEvent::Shoot { .. } | CmdEvent::AltShoot { .. } => {
                        let was_empty =
                            pred.state.inv.active_inst().map(|i| i.mag == 0).unwrap_or(false);
                        let shot = weapons::fire(&mut pred.state, local_tick, false);
                        if shot.is_none() && was_empty {
                            local_sounds.dry_fire = true;
                        }
                        fired = true;
                    }
                    _ => {}
                }
            }
            if auto && !fired {
                let _ = weapons::fire(&mut pred.state, local_tick, false);
            }
        }
        let local_tick = pred.local_tick;
        // Gate cmd sending until the server has spawned us. The server applies
        // cmd.yaw/pitch as ABSOLUTE values (world.rs tick loop), so early cmds
        // carrying the default yaw=0 would overwrite the spawn view angles the
        // server assigned from the map. The first snapshot containing our alive
        // entry carries the spawn yaw; reconcile adopts it on the alive
        // transition, and handle_net_messages runs before sim_tick in the same
        // frame -- so by the time this gate opens, pred.state.yaw is correct.
        let synced = world
            .latest()
            .map(|s| s.my_id != 255 && s.players.iter().any(|p| p.id == s.my_id && p.alive))
            .unwrap_or(false);
        if synced {
            pred.pending.push_back((local_tick, cmd.clone()));
            while pred.pending.len() > 256 {
                pred.pending.pop_front();
            }
            handle.to_net.send(ToNet::Cmd(cmd)).ok();
        }
    }

    // Reload prediction (visual only, server authoritative).
    let _ = &cfg;
}

fn buy_slot_item(slot: u8) -> Option<rust_strike_core::round::BuyItem> {
    use rust_strike_core::round::BuyItem::*;
    Some(match slot {
        1 => Deagle,
        2 => Kevlar,
        3 => KevlarHelmet,
        4 => Flash,
        5 => He,
        6 => Smoke,
        7 => Ak47,
        8 => M4a1s,
        9 => Awp,
        0 => DefuseKit,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Interpolation of remote players into RenderState
// ---------------------------------------------------------------------------

fn interp_players(world: ResMut<NetWorld>, cfg: Res<Config>, mut rs: ResMut<RenderState>) {
    rs.players.clear();
    rs.grenades.clear();
    rs.smokes.clear();
    rs.bomb_pos = None;
    rs.bomb_planted = false;

    let Some(latest) = world.latest() else { return };
    let interp_ticks = world.interp_delay_ticks(&cfg).max(1);
    let render_tick = latest.tick.saturating_sub(interp_ticks);

    // find bracketing snapshots
    let mut older: Option<&Snapshot> = None;
    let mut newer: Option<&Snapshot> = None;
    for s in world.snaps.iter().rev() {
        if s.tick <= render_tick {
            older = Some(s.as_ref());
            newer = world.snaps.iter().rev().find(|n| n.tick >= render_tick).map(|b| b.as_ref());
            break;
        }
    }
    let (older, newer) = match (older, newer) {
        (Some(a), Some(b)) if a.tick < b.tick => (a, b),
        _ => (latest, latest),
    };
    let span = (newer.tick - older.tick).max(1) as f32;
    let f = ((render_tick as f32 - older.tick as f32) / span).clamp(0.0, 1.0);

    rs.phase = newer.phase;
    rs.round_num = newer.round_num as u32;
    rs.score_t = newer.score_t as u32;
    rs.score_ct = newer.score_ct as u32;
    rs.phase_left_secs = newer.phase_ticks_left as f32 / 128.0;

    use rust_strike_net::NetPlayer;
    fn find<'a>(s: &'a Snapshot, id: u8) -> Option<&'a NetPlayer> {
        s.players.iter().find(|p| p.id == id)
    }

    for b in &newer.players {
        if b.id == world.my_id {
            continue;
        }
        let a = find(older, b.id);
        let lerp_pos = |av: Option<&NetPlayer>| {
            av.map(|a| a.pos + (b.pos - a.pos) * f).unwrap_or(b.pos)
        };
        let mut yaw = b.yaw;
        if let Some(a) = a {
            let d = ((b.yaw - a.yaw + 540.0) % 360.0) - 180.0;
            yaw = a.yaw + d * f;
        }
        let speed = a.map(|av| av.vel.xz().length()).unwrap_or(b.vel.xz().length());
        rs.players.push(render::PlayerView {
            id: b.id,
            weapon: b.weapon_id,
            team: b.team,
            pos: lerp_pos(a),
            yaw,
            pitch: b.pitch,
            ducking: b.ducking,
            alive: b.alive,
            health: b.health,
            has_bomb: b.has_bomb,
            has_c4_visible: matches!(newer.bomb, rust_strike_core::round::BombState::Planted { .. }) == false && b.has_bomb,
            speed,
            on_ground: b.on_ground,
        });
    }

    for g in &newer.grenades {
        rs.grenades.push((g.entity_id, g.kind, g.pos));
    }
    let tick = newer.tick;
    for sm in &newer.smokes {
        let age = 1.0 - (sm.ticks_left as f32 / (rust_strike_core::consts::SMOKE_DURATION_SECS * 128.0));
        let alpha = if age < 0.08 { age / 0.08 } else if sm.ticks_left < 128 { sm.ticks_left as f32 / 128.0 } else { 1.0 };
        rs.smokes.push((sm.pos, alpha.clamp(0.0, 1.0) * 0.92));
    }
    match &newer.bomb {
        rust_strike_core::round::BombState::Planted { pos, explode_tick, .. } => {
            rs.bomb_pos = Some(*pos);
            rs.bomb_planted = true;
            rs.bomb_expl_in = (explode_tick.saturating_sub(tick)) as f32 / 128.0;
        }
        rust_strike_core::round::BombState::Dropped { pos } | rust_strike_core::round::BombState::Defused { pos } => {
            rs.bomb_pos = Some(*pos);
        }
        rust_strike_core::round::BombState::Carried => {}
    }
}


// ---------------------------------------------------------------------------
// Frame limiter
// ---------------------------------------------------------------------------

fn fps_limiter(cfg: Res<Config>, time: Res<Time>) {
    let max = cfg.get_f32("fps_max");
    if max <= 0.0 {
        return;
    }
    let min_dt = (1.0 / max) as f64;
    let elapsed = time.delta_secs_f64();
    if elapsed < min_dt {
        let wait = (min_dt - elapsed) * 0.9;
        std::thread::sleep(std::time::Duration::from_secs_f64(wait));
    }
}

// ---------------------------------------------------------------------------
// Kill feed
// ---------------------------------------------------------------------------

#[derive(Message, Clone)]
pub struct KillFeedRow {
    pub killer: Option<u8>,
    pub victim: u8,
    pub weapon: rust_strike_core::WeaponId,
    pub headshot: bool,
    pub at: std::time::Instant,
}

#[derive(Resource, Default)]
pub struct KillFeed {
    pub rows: VecDeque<KillFeedRow>,
}

#[derive(Message)]
pub struct ConsoleLine {
    pub text: String,
}

fn auto_screenshot(
    time: Res<Time>,
    world: Res<NetWorld>,
    args: Res<AppArgs>,
    mut shot: ResMut<AutoShot>,
    mut commands: Commands,
) {
    // Opt-in only (--autoshot): GPU readback stalls normal sessions (M5u).
    // F12 manual screenshots stay available regardless.
    if !args.autoshot || shot.done || !world.connected {
        return;
    }
    if time.elapsed_secs_f64() >= shot.at_secs {
        shot.seq += 1;
        let path = format!("frame_p{}_{}.png", world.my_id, shot.seq);
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(path.clone()));
        println!("[client] screenshot requested -> {path}");
        if shot.seq >= 3 {
            shot.done = true;
        }
        shot.at_secs += 3.0;
    }
}
