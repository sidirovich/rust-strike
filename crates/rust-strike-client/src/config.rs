//! CS2-compatible configuration: cvar registry, key binds, config.cfg /
//! autoexec.cfg execution and CS2 config import.
//!
//! Sensitivity math matches CS2 exactly: degrees per mouse count =
//! sensitivity * m_yaw (0.022), so eDPI transfers 1:1.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;

/// Default binds mirror CS2 defaults.
const DEFAULT_BINDS: &[(&str, &str)] = &[
    ("w", "+forward"),
    ("s", "+back"),
    ("a", "+moveleft"),
    ("d", "+moveright"),
    ("space", "+jump"),
    ("ctrl", "+duck"),
    ("shift", "+walk"),
    ("e", "+use"),
    ("r", "+reload"),
    ("g", "drop"),
    ("b", "buymenu"),
    ("f", "+lookatweapon"),
    ("tab", "+scores"),
    ("q", "lastinv"),
    ("1", "slot1"),
    ("2", "slot2"),
    ("3", "slot3"),
    ("4", "slot4"),
    ("5", "slot5"),
    ("6", "slot6"),
    ("7", "slot7"),
    ("8", "slot8"),
    ("9", "slot9"),
    ("0", "slot0"),
    ("y", "say"),
    ("u", "say_team"),
    ("m", "teammenu"),
    ("mouse1", "+attack"),
    ("mouse2", "+attack2"),
    ("grave", "toggleconsole"),
];

/// (name, default, description)
const CVARS: &[(&str, &str, &str)] = &[
    // Mouse (CS2-compatible)
    ("sensitivity", "2.5", "mouse sensitivity (CS2 scale)"),
    ("m_yaw", "0.022", "deg per count horizontally"),
    ("m_pitch", "0.022", "deg per count vertically"),
    ("zoom_sensitivity_ratio", "1.0", "zoom sensitivity multiplier (CS2)"),
    ("m_invert", "0", "invert vertical mouse movement"),
    ("m_flip_horizontal", "0", "flip horizontal mouse movement (diagnostics)"),
    // Net (CS2-compatible names)
    ("cl_interp", "0.015625", "minimum interpolation time (s)"),
    ("cl_interp_ratio", "2.0", "interp = ratio / updaterate"),
    ("cl_updaterate", "128", "snapshots requested per second"),
    ("cl_cmdrate", "128", "cmd packets per second"),
    ("rate", "786432", "bytes/s bandwidth cap"),
    // Renderer
    ("fps_max", "0", "fps limit (0 = unlimited)"),
    ("viewmodel_fov", "68", "viewmodel fov"),
    ("cl_righthand", "1", "right-handed viewmodel"),
    ("cl_showfps", "1", "show fps counter (top right)"),
    ("cl_showpos", "0", "show position/velocity"),
    ("cl_blood", "1", "blood puffs on hit"),
    ("cl_shake", "1", "explosion screen shake"),
    // Crosshair (CS2 family)
    ("cl_crosshairsize", "3.0", "crosshair arm length"),
    ("cl_crosshairgap", "0.0", "gap between arms"),
    ("cl_crosshairthickness", "1.0", "arm thickness"),
    ("cl_crosshairdot", "0", "center dot"),
    ("cl_crosshaircolor", "1", "0 red 1 green 2 yellow 3 blue 4 cyan 5 custom"),
    ("cl_crosshaircolor_r", "50", "custom color R"),
    ("cl_crosshaircolor_g", "250", "custom color G"),
    ("cl_crosshaircolor_b", "50", "custom color B"),
    ("cl_crosshair_drawoutline", "1", "outline around crosshair"),
    ("cl_crosshair_outlinethickness", "1.0", "outline thickness"),
    ("cl_crosshairusealpha", "1", "respect cl_crosshairalpha"),
    ("cl_crosshairalpha", "255", "crosshair alpha (0-255)"),
    // Custom (not CS2)
    ("name", "player", "player name"),
    ("connect_target", "127.0.0.1:27015", "address used by the Connect button"),
    ("volume", "1.0", "master volume"),
];

#[derive(Resource, Default, Clone)]
pub struct Config {
    pub cvars: HashMap<String, (String, String)>, // name -> (value, default)
    pub binds: HashMap<String, String>,           // key name -> command
}

impl Config {
    pub fn new() -> Config {
        let mut cfg = Config::default();
        for (name, def, _desc) in CVARS {
            cfg.cvars.insert(name.to_string(), (def.to_string(), def.to_string()));
        }
        for (key, cmd) in DEFAULT_BINDS {
            cfg.binds.insert(key.to_string(), cmd.to_string());
        }
        cfg
    }

    pub fn get(&self, name: &str) -> String {
        self.cvars.get(name).map(|(v, _)| v.clone()).unwrap_or_default()
    }
    pub fn get_f32(&self, name: &str) -> f32 {
        self.get(name).parse().unwrap_or(0.0)
    }
    pub fn get_u32(&self, name: &str) -> u32 {
        self.get(name).parse().unwrap_or(0)
    }
    pub fn get_bool(&self, name: &str) -> bool {
        self.get(name).parse().map(|v: i32| v != 0).unwrap_or(false)
    }
    pub fn set(&mut self, name: &str, value: &str) {
        if let Some(entry) = self.cvars.get_mut(name) {
            entry.0 = value.to_string();
        }
    }
    pub fn is_cvar(&self, name: &str) -> bool {
        self.cvars.contains_key(name)
    }

    /// Execute a console line. Returns log lines.
    pub fn exec_line(&mut self, line: &str, ctx: &mut ExecContext) {
        for stmt in split_statements(line) {
            self.exec_statement(&stmt, ctx);
        }
    }

    fn exec_statement(&mut self, stmt: &str, ctx: &mut ExecContext) {
        let stmt = stmt.trim();
        if stmt.is_empty() || stmt.starts_with("//") {
            return;
        }
        let toks = tokenize(stmt);
        if toks.is_empty() {
            return;
        }
        match toks[0].as_str() {
            "bind" => {
                if toks.len() >= 3 {
                    let cmd = toks[2..].join(" ");
                    let key = toks[1].trim_matches('"').to_string();
                    self.binds.insert(key, cmd.trim_matches('"').to_string());
                } else if toks.len() == 2 {
                    let line = self
                        .binds
                        .get(&toks[1])
                        .cloned()
                        .unwrap_or_else(|| "not bound".into());
                    ctx.log(format!("\"{}\" = \"{}\"", toks[1], line));
                }
            }
            "unbind" => {
                if toks.len() >= 2 {
                    self.binds.remove(&toks[1]);
                }
            }
            "bindlist" => {
                let mut keys: Vec<_> = self.binds.iter().collect();
                keys.sort();
                for (k, v) in keys {
                    ctx.log(format!("bind \"{k}\" \"{v}\""));
                }
            }
            "exec" => {
                if let Some(file) = toks.get(1) {
                    let path = PathBuf::from("cfg").join(file);
                    ctx.log(format!("exec {path:?}"));
                    ctx.exec_file = Some(path);
                }
            }
            "echo" => ctx.log(toks[1..].join(" ")),
            "clear" => ctx.clear_console = true,
            "find" => {
                let needle = toks.get(1).map(|s| s.as_str()).unwrap_or("");
                for (n, _, d) in CVARS {
                    if needle.is_empty() || n.contains(needle) || d.contains(needle) {
                        ctx.log(format!("{n} = \"{}\" — {d}", self.get(n)));
                    }
                }
            }
            "help" => ctx.log("commands: bind unbind bindlist exec echo clear find help sensitivity name connect disconnect quit cs2_import cs2_import_keys".to_string()),
            _ => {
                if self.is_cvar(&toks[0]) {
                    if toks.len() >= 2 {
                        let val = toks[1..].join(" ").trim_matches('"').to_string();
                        self.set(&toks[0], &val);
                    } else {
                        ctx.log(format!("\"{}\" = \"{}\"", toks[0], self.get(&toks[0])));
                    }
                } else {
                    // Commands handled by the app (connect, quit, ...) are
                    // forwarded through the context.
                    ctx.command(format!("{}", toks.join(" ")));
                }
            }
        }
    }
}

/// Side-channel outputs of config execution (console log, app commands).
#[derive(Default)]
pub struct ExecContext {
    pub lines: Vec<String>,
    pub clear_console: bool,
    pub exec_file: Option<PathBuf>,
    pub app_commands: Vec<String>,
}

impl ExecContext {
    fn log(&mut self, line: String) {
        if self.lines.len() < 400 {
            self.lines.push(line);
        }
    }
    fn command(&mut self, cmd: String) {
        self.app_commands.push(cmd);
    }
}

fn split_statements(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in line.chars() {
        match c {
            '"' => {
                in_quote = !in_quote;
                cur.push(c);
            }
            ';' if !in_quote => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Split into tokens, respecting double quotes. Quoted tokens keep their
/// surrounding quotes (callers trim them).
pub fn tokenize(line: &str) -> Vec<String> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in line.chars() {
        match c {
            '"' => {
                if in_quote {
                    cur.push('"');
                    toks.push(std::mem::take(&mut cur));
                    in_quote = false;
                } else {
                    if !cur.is_empty() {
                        toks.push(std::mem::take(&mut cur));
                    }
                    cur.push('"');
                    in_quote = true;
                }
            }
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks
}

/// Execute a config file (config.cfg / autoexec.cfg format).
pub fn exec_file(cfg: &mut Config, path: &Path, ctx: &mut ExecContext) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        cfg.exec_line(line, ctx);
    }
    Ok(())
}

/// Save current settings in config.cfg format.
pub fn save_config(cfg: &Config, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(f, "// rust-strike config.cfg")?;
    writeln!(f, "// sensitivity uses the CS2 scale (m_yaw 0.022); eDPI transfers 1:1")?;
    let mut names: Vec<_> = cfg.cvars.keys().cloned().collect();
    names.sort();
    for n in names {
        let (v, d) = &cfg.cvars[&n];
        if v != d {
            writeln!(f, "{n} \"{v}\"")?;
        }
    }
    writeln!(f)?;
    let mut binds: Vec<_> = cfg.binds.iter().collect();
    binds.sort();
    for (k, v) in binds {
        writeln!(f, "bind \"{k}\" \"{v}\"")?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// CS2 import
// ---------------------------------------------------------------------------

/// Probe common CS2 install locations and import convars (and best-effort
/// binds). Returns a report for the console.
pub fn import_cs2_config(cfg: &mut Config) -> Vec<String> {
    let mut report = Vec::new();
    let mut candidates: Vec<PathBuf> = Vec::new();

    let steam_root = PathBuf::from("C:/Program Files (x86)/Steam");
    // CS2 user convars: userdata/<id>/730/local/cfg/cs2_user_convars_0_slot0.vcfg
    if let Ok(rd) = std::fs::read_dir(steam_root.join("userdata")) {
        for u in rd.flatten() {
            let dir = u.path().join("730/local/cfg");
            if let Ok(files) = std::fs::read_dir(&dir) {
                let mut vcfgs: Vec<PathBuf> = files
                    .flatten()
                    .map(|f| f.path())
                    .filter(|p| p.file_name().map_or(false, |n| n.to_string_lossy().starts_with("cs2_user_convars")))
                    .collect();
                vcfgs.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                if let Some(latest) = vcfgs.pop() {
                    candidates.push(latest);
                }
            }
        }
    }
    // CS:GO style plain configs.
    candidates.push(PathBuf::from(
        "C:/Program Files (x86)/Steam/steamapps/common/Counter-Strike Global Offensive/game/csgo/cfg/config.cfg",
    ));
    candidates.push(PathBuf::from(
        "C:/Program Files (x86)/Steam/steamapps/common/Counter-Strike Global Offensive/csgo/cfg/config.cfg",
    ));

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                report.push(format!("не удалось прочитать {}: {e}", path.display()));
                continue;
            }
        };
        let imported = import_kv_text(cfg, &text);
        report.push(format!(
            "импортировано {imported} параметров из {}",
            path.display()
        ));
        if imported > 0 {
            // Try the matching keys file (CS2 binds).
            if let Some(keys) = cs2_keys_neighbor(&path) {
                if let Ok(ktext) = std::fs::read_to_string(&keys) {
                    let kb = import_cs2_keys(cfg, &ktext);
                    report.push(format!("импортировано {kb} биндов из {}", keys.display()));
                }
            }
            return report;
        }
    }
    report.push("CS2 конфиг не найден — проверьте Steam путь".to_string());
    report
}

fn cs2_keys_neighbor(convars_path: &Path) -> Option<PathBuf> {
    let name = convars_path.file_name()?.to_string_lossy();
    let keys_name = name.replacen("convars", "keys", 1);
    Some(convars_path.with_file_name(keys_name))
}

/// Map CS2 convar name/value pairs onto our registry (1:1 where names match).
fn import_kv_text(cfg: &mut Config, text: &str) -> usize {
    let mut count = 0;
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut pending: Option<(String, bool)> = None; // token, is_quoted
    let tokens: Vec<(String, bool)> = {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        let mut in_comment = false;
        while i < bytes.len() {
            let c = bytes[i];
            if in_comment {
                if c == '\n' {
                    in_comment = false;
                }
                i += 1;
                continue;
            }
            match c {
                '/' if bytes.get(i + 1) == Some(&'/') => in_comment = true,
                '"' => {
                    if quoted {
                        out.push((std::mem::take(&mut cur), true));
                        quoted = false;
                    } else {
                        quoted = true;
                        let _ = std::mem::take(&mut cur);
                    }
                }
                '{' | '}' => {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), false));
                    }
                }
                c if c.is_whitespace() && !quoted => {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), false));
                    }
                }
                c => cur.push(c),
            }
            i += 1;
        }
        if !cur.is_empty() {
            out.push((std::mem::take(&mut cur), false));
        }
        out
    };

    for (tok, _q) in tokens {
        if let Some((name, _)) = pending.take() {
            if cfg.is_cvar(&name) {
                let val = tok.trim_matches('"').to_string();
                cfg.set(&name, &val);
                count += 1;
            }
        } else if cfg.is_cvar(&tok) {
            pending = Some((tok, true));
        }
    }
    count
}

/// Parse CS2 keys vcfg: looks for `"key" { ... "command" "value" }` groups.
fn import_cs2_keys(cfg: &mut Config, text: &str) -> usize {
    let mut count = 0;
    let mut cur_key: Option<String> = None;
    let mut expect_command = false;
    for tok in tokenize(text) {
        let t = tok.trim_matches('"').to_string();
        match tok.as_str() {
            "{" | "}" => {}
            "\"command\"" => expect_command = true,
            _ => {
                if expect_command {
                    expect_command = false;
                    if let Some(key) = cur_key.take() {
                        cfg.binds.insert(map_cs2_key(&key), t.clone());
                        count += 1;
                    }
                    continue;
                }
                if tok.starts_with('"') && t.len() <= 16 {
                    cur_key = Some(t);
                }
            }
        }
    }
    count
}

/// Map CS2 key names onto winit-derived names used by our binds.
fn map_cs2_key(k: &str) -> String {
    match k.to_ascii_lowercase().as_str() {
        "space" => "space".into(),
        "lctrl" | "ctrl" => "ctrl".into(),
        "lshift" | "shift" => "shift".into(),
        "lalt" | "alt" => "alt".into(),
        "tab" => "tab".into(),
        "mouse1" | "mouse_left" => "mouse1".into(),
        "mouse2" | "mouse_right" => "mouse2".into(),
        "mwheeldown" => "mwheeldown".into(),
        "mwheelup" => "mwheelup".into(),
        other => other.to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_and_binds() {
        let mut cfg = Config::new();
        let mut ctx = ExecContext::default();
        cfg.exec_line("sensitivity 1.37", &mut ctx);
        assert_eq!(cfg.get_f32("sensitivity"), 1.37);
        cfg.exec_line("bind \"k\" \"+jump\"", &mut ctx);
        assert_eq!(cfg.binds["k"], "+jump");
        cfg.exec_line("unbind k", &mut ctx);
        assert!(!cfg.binds.contains_key("k"));
    }

    #[test]
    fn tokenize_quotes() {
        let toks = tokenize("bind \"mouse1\" \"+attack\"");
        assert_eq!(toks, vec!["bind", "\"mouse1\"", "\"+attack\""]);
    }

    #[test]
    fn import_vcfg_pairs() {
        let mut cfg = Config::new();
        let text = r#"
"config"
{
    "convars"
    {
        "sensitivity"   "1.040000"
        "cl_crosshairgap" "-2.000000"
        "unknown_cvar_kept_out" "1"
    }
}"#;
        let n = import_kv_text(&mut cfg, text);
        assert_eq!(n, 2);
        assert_eq!(cfg.get_f32("sensitivity"), 1.04);
        assert_eq!(cfg.get_f32("cl_crosshairgap"), -2.0);
    }

    #[test]
    fn import_keys() {
        let mut cfg = Config::new();
        let text = r#"
"config"
{
    "bindings"
    {
        "w"    { "command" "+forward" }
        "space"  { "command" "+jump" }
    }
}"#;
        let n = import_cs2_keys(&mut cfg, text);
        assert_eq!(n, 2);
        assert_eq!(cfg.binds["w"], "+forward");
        assert_eq!(cfg.binds["space"], "+jump");
    }
}
