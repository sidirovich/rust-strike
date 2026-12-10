//! rust-strike-server — dedicated server entry point.
//!
//! Usage:
//!   rust-strike-server [--port 27015] [--map de_bazaar] [+mp_friendlyfire 0]
//!
//! Server console commands: status | say <text> | restart | quit

use std::io::Write as _;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{process, thread};

use rust_strike_core::map::Map;
use rust_strike_server::server::{Server, ServerConfig};

const TICK_HZ: u64 = 128;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port: u16 = 27015;
    let mut map_name = "de_bazaar".to_string();
    let mut friendly_fire = true;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "-p" => {
                i += 1;
                port = args.get(i).and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("bad --port");
                    process::exit(2);
                });
            }
            "--map" | "-m" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    map_name = v.clone();
                }
            }
            "+mp_friendlyfire" => {
                i += 1;
                friendly_fire = args.get(i).map(|v| v != "0").unwrap_or(true);
            }
            other => {
                eprintln!("unknown arg '{other}' (use --port/--map/+mp_friendlyfire)");
                process::exit(2);
            }
        }
        i += 1;
    }

    let map = load_map(&map_name);
    let mut server = match Server::new(map, ServerConfig { port, friendly_fire }) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("failed to bind port {port}: {e}");
            process::exit(1);
        }
    };
    println!("[server] console commands: status | say <text> | restart | quit");

    // Console input on a side thread.
    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        loop {
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if tx.send(line.trim().to_string()).is_err() {
                        return;
                    }
                }
            }
        }
    });

    let tick_dur = Duration::from_nanos(1_000_000_000 / TICK_HZ);
    let mut next_tick = Instant::now() + tick_dur;
    let mut last_report = Instant::now();
    let mut ticks = 0u64;

    loop {
        // Admin console.
        while let Ok(line) = rx.try_recv() {
            let mut parts = line.splitn(2, ' ');
            match parts.next().unwrap_or("") {
                "status" => server.print_status(),
                "say" => server.broadcast_say(parts.next().unwrap_or("")),
                "restart" => {
                    server.world.restart_match();
                    server.broadcast_say("Матч перезапущен (разминка)");
                }
                "quit" | "exit" => {
                    println!("[server] shutting down");
                    return;
                }
                "" => {}
                cmd => println!("[server] unknown command '{cmd}'"),
            }
        }

        server.tick();
        ticks += 1;

        let now = Instant::now();
        if now < next_tick {
            let remaining = next_tick - now;
            if remaining > Duration::from_millis(2) {
                thread::sleep(remaining - Duration::from_millis(1));
            }
            while Instant::now() < next_tick {
                std::hint::spin_loop();
            }
        } else {
            next_tick = now; // fell behind: re-anchor
        }
        next_tick += tick_dur;

        if last_report.elapsed() >= Duration::from_secs(30) {
            last_report = Instant::now();
            let tps = ticks as f32 / 30.0;
            let bad = server.take_bad_packets();
            println!("[server] {:.0} tps, {} players, {} bad packets", tps, server.clients.len(), bad);
            ticks = 0;
            let _ = std::io::stdout().flush();
        }
    }
}

/// Load `assets/maps/<name>.map` from disk (cwd or exe dir), else built-in map.
fn load_map(name: &str) -> Map {
    for base in ["assets/maps", "crates/../assets/maps", "../../assets/maps"] {
        let path = format!("{base}/{name}.map");
        if let Ok(text) = std::fs::read_to_string(&path) {
            match Map::parse(&text) {
                Ok(m) => {
                    println!("[server] loaded map from {path}");
                    return m;
                }
                Err(e) => println!("[server] map parse error in {path}: {e}"),
            }
        }
    }
    let m = Map::parse(rust_strike_core::map::DEFAULT_MAP_TEXT).expect("builtin map");
    if m.name != name {
        println!("[server] map '{name}' not found, falling back to built-in '{}'", m.name);
    }
    m
}
