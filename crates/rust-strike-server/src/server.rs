//! The authoritative game server: single-threaded 128 Hz loop over UDP.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use rust_strike_core::lagcomp::{LagComp, LagHistory};
use rust_strike_core::map::{Map, Team};
use rust_strike_core::player::ActiveSlot;
use rust_strike_core::round::Phase;
use rust_strike_core::weapons::WeaponId;
use rust_strike_core::{GameConfig, GameWorld, PlayerCmd};
use rust_strike_net::{
    encode_server_packet, team_u8, ClientPacket, ClientRelMsg, NetGrenade, NetPlayer, NetSmoke,
    ServerPacket, ServerRelMsg, Snapshot,
};

use crate::client::ClientConn;

pub struct ServerConfig {
    pub port: u16,
    pub friendly_fire: bool,
}

pub struct Server {
    socket: UdpSocket,
    pub addr: SocketAddr,
    pub world: GameWorld,
    pub clients: Vec<ClientConn>,
    pub history: LagHistory,
    last_roster: Vec<(u8, u8, String)>,
}

const CLIENT_TIMEOUT: Duration = Duration::from_secs(12);

impl Server {
    pub fn new(map: Map, cfg: ServerConfig) -> std::io::Result<Server> {
        let socket = UdpSocket::bind(("127.0.0.1", cfg.port))?;
        let addr = socket.local_addr()?;
        socket.set_nonblocking(true)?;
        let world = GameWorld::new(map, GameConfig { friendly_fire: cfg.friendly_fire });
        if cfg.port == 0 {
            println!("[server] test server on {addr}");
        } else {
            println!(
                "[server] listening on {} — map '{}' ({} brushes), 128 Hz, friendly_fire={}",
                addr,
                world.map.name,
                world.map.brushes.len(),
                cfg.friendly_fire
            );
        }
        Ok(Server {
            socket,
            addr,
            world,
            clients: Vec::new(),
            history: LagHistory::new(),
            last_roster: Vec::new(),
        })
    }

    /// Drain the socket, advance the sim one tick, send snapshots.
    pub fn tick(&mut self) {
        self.pump_network();
        self.timeouts();
        self.sim_step();
        self.send_snapshots();
        self.flush_reliable();
        self.broadcast_roster_if_changed();
    }

    fn free_slot(&self) -> Option<u8> {
        for id in 0..rust_strike_core::consts::MAX_PLAYERS as u8 {
            if !self.clients.iter().any(|c| c.id == id) {
                return Some(id);
            }
        }
        None
    }

    fn pump_network(&mut self) {
        let mut buf = [0u8; 2048];
        loop {
            let (len, addr) = match self.socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(_) => break,
            };
            match rust_strike_net::decode_client_packet(&buf[..len]) {
                Ok(packet) => self.handle_packet(packet, addr),
                Err(e) => println!("[server] bad packet from {addr}: {e}"),
            }
        }
    }

    fn handle_packet(&mut self, packet: ClientPacket, addr: SocketAddr) {
        match packet {
            ClientPacket::Connect { proto, name } => {
                if proto != rust_strike_net::PROTOCOL_VERSION {
                    self.send(&addr, &ServerPacket::Kick { reason: "protocol mismatch".into() });
                    return;
                }
                if self.clients.iter().any(|c| c.addr == addr) {
                    if let Some(c) = self.clients.iter_mut().find(|c| c.addr == addr) {
                        c.last_seen = Instant::now();
                    }
                    return;
                }
                let Some(id) = self.free_slot() else {
                    self.send(&addr, &ServerPacket::Kick { reason: "server full".into() });
                    return;
                };
                let name = sanitize_name(&name, id);
                println!("[server] connect #{id} '{name}' from {addr}");
                let tick = self.world.tick;
                let map_name = self.world.map.name.clone();
                self.send(&addr, &ServerPacket::Welcome { player_id: id, tick, tick_rate: 128, map_name });
                self.clients.push(ClientConn::new(addr, id, name.clone()));
                self.world.join(id, &name);
                self.world.set_team(id, None); // spectator until a side is picked
                self.send_roster_to_all();
                self.broadcast_notice(&format!("{name} подключился"));
            }
            ClientPacket::Cmd { seq, cmds, client_time_ms, rtt_ms, acks } => {
                let Some(pos) = self.clients.iter().position(|c| c.addr == addr) else { return };
                let c = &mut self.clients[pos];
                c.last_seen = Instant::now();
                if seq != c.cmd_seq {
                    let fresh = seq.wrapping_sub(c.cmd_seq) <= (1u32 << 31);
                    if fresh {
                        c.cmd_seq = seq;
                    } else {
                        return; // stale duplicate
                    }
                }
                c.echo_ms = client_time_ms;
                c.rtt_ms = rtt_ms;
                c.rel_send.on_acks(&acks);
                for cmd in cmds {
                    let newer = cmd.tick > c.cmd_queue.back().map_or(0, |b| b.tick);
                    if newer {
                        c.cmd_queue.push_back(cmd);
                    }
                }
                while c.cmd_queue.len() > 32 {
                    c.cmd_queue.pop_front();
                }
            }
            ClientPacket::Reliable { acks, msgs } => {
                let Some(pos) = self.clients.iter().position(|c| c.addr == addr) else { return };
                let id;
                {
                    let c = &mut self.clients[pos];
                    c.last_seen = Instant::now();
                    c.rel_send.on_acks(&acks);
                    for (seq, m) in msgs {
                        c.rel_recv.receive(seq, m);
                    }
                    id = c.id;
                }
                let msgs = self.clients[pos].rel_recv.drain_delivered();
                for m in msgs {
                    self.handle_reliable(id, m);
                }
            }
            ClientPacket::Ping { client_time_ms } => {
                self.send(&addr, &ServerPacket::Pong { client_time_ms, server_tick: self.world.tick });
                if let Some(c) = self.clients.iter_mut().find(|c| c.addr == addr) {
                    c.last_seen = Instant::now();
                }
            }
            ClientPacket::Disconnect => {
                if let Some(pos) = self.clients.iter().position(|c| c.addr == addr) {
                    let c = self.clients.remove(pos);
                    println!("[server] disconnect #{} '{}'", c.id, c.name);
                    self.world.set_team(c.id, None);
                    self.send_roster_to_all();
                }
            }
        }
    }

    fn handle_reliable(&mut self, id: u8, msg: ClientRelMsg) {
        match msg {
            ClientRelMsg::JoinTeam { team } => {
                let team = match team {
                    0 => Some(Team::T),
                    1 => Some(Team::CT),
                    2 => {
                        let (t, ct) = self.world.team_counts();
                        Some(if t <= ct { Team::T } else { Team::CT })
                    }
                    _ => None,
                };
                self.world.set_team(id, team);
                self.send_roster_to_all();
                let name = self.world.player(id).name.clone();
                let side = match team {
                    Some(Team::T) => "T",
                    Some(Team::CT) => "CT",
                    None => "наблюдатель",
                };
                self.broadcast_notice(&format!("{name} теперь за {side}"));
            }
            ClientRelMsg::Say { text, team_only } => {
                let text: String = text.chars().take(128).collect();
                let name = self.world.player(id).name.clone();
                println!("[chat] {name}: {text}");
                let now = Instant::now();
                for c in &mut self.clients {
                    c.rel_send
                        .send(ServerRelMsg::Chat { pid: id, text: text.clone(), team_only }, now);
                }
            }
            ClientRelMsg::Kill => {
                let mut events = Vec::new();
                self.world.kill_player(id, None, WeaponId::Knife, false, &mut events);
                for c in &mut self.clients {
                    c.push_events(&events);
                }
            }
            ClientRelMsg::SetName { name } => {
                let clean = sanitize_name(&name, id);
                self.world.player_mut(id).name = clean.clone();
                if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
                    c.name = clean;
                }
                self.send_roster_to_all();
            }
            ClientRelMsg::Restart => {
                println!("[server] match restart requested by #{id}");
                self.world.restart_match();
                self.broadcast_notice("Матч перезапущен (разминка)");
            }
        }
    }

    fn timeouts(&mut self) {
        let now = Instant::now();
        let stale: Vec<u8> = self
            .clients
            .iter()
            .filter(|c| now.duration_since(c.last_seen) > CLIENT_TIMEOUT)
            .map(|c| c.id)
            .collect();
        for id in stale {
            if let Some(pos) = self.clients.iter().position(|c| c.id == id) {
                let c = self.clients.remove(pos);
                println!("[server] timeout #{} '{}'", id, c.name);
                self.world.set_team(id, None);
                self.send_roster_to_all();
            }
        }
    }

    fn sim_step(&mut self) {
        let tick = self.world.tick + 1;
        let ids: Vec<u8> = self.clients.iter().map(|c| c.id).collect();
        let mut cmds: Vec<(u8, PlayerCmd)> = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
                cmds.push((id, c.pop_cmd(tick)));
            }
        }

        // Lag compensation: rewind victims to (rtt/2 + interp) before the shooter.
        let mut rewind: HashMap<u8, u64> = HashMap::new();
        for c in &self.clients {
            let interp_ms = 2.0 * 1000.0 / 128.0; // cl_interp_ratio 2 @ 128 Hz
            let back_ms = (c.rtt_ms as f32 * 0.5 + interp_ms).min(200.0);
            let back_ticks = (back_ms * 128.0 / 1000.0) as u64;
            rewind.insert(c.id, self.world.tick.saturating_sub(back_ticks));
        }

        let lag = LagComp { history: &self.history, rewind_ticks: rewind };
        let events = self.world.step_lag(&cmds, Some(&lag));

        // Record hitbox history.
        let tick = self.world.tick;
        for p in &self.world.players {
            if p.team.is_some() && p.alive {
                self.history.push(
                    p.id,
                    rust_strike_core::LagEntry { tick, origin: p.origin, yaw: p.yaw, duck_amount: p.duck_amount },
                );
            }
        }

        for c in &mut self.clients {
            c.push_events(&events);
        }
    }

    fn send_snapshots(&mut self) {
        let tick = self.world.tick;
        let phase = self.world.round.phase;
        let phase_ticks_left = match phase {
            Phase::Freeze | Phase::PostRound => self.world.round.phase_end_tick.saturating_sub(tick) as u32,
            Phase::Live => self.world.round.live_end_tick.saturating_sub(tick) as u32,
            _ => 0,
        };

        let players: Vec<NetPlayer> = self
            .world
            .players
            .iter()
            .filter(|p| p.team.is_some())
            .map(|p| NetPlayer {
                id: p.id,
                team: p.team,
                pos: p.origin,
                vel: p.velocity,
                yaw: p.yaw,
                pitch: p.pitch,
                alive: p.alive,
                ducking: p.ducking,
                on_ground: p.on_ground,
                helmet: p.helmet,
                kit: p.inv.defuse_kit,
                has_bomb: p.has_bomb,
                health: p.health,
                armor: p.armor,
                money: p.money,
                active_slot: match p.inv.active {
                    ActiveSlot::Primary => 1,
                    ActiveSlot::Secondary => 2,
                    ActiveSlot::Knife => 3,
                    ActiveSlot::Grenade(_) => 4,
                    ActiveSlot::C4 => 5,
                },
                weapon_id: p.inv.active_id(),
                mag: p.inv.active_inst().map_or(0, |w| w.mag),
                reserve: p.inv.active_inst().map_or(0, |w| w.reserve),
                kills: p.kills,
                deaths: p.deaths,
                blind_ticks: p.blind_until_tick.saturating_sub(tick) as u32,
                plant_progress: p.plant_progress,
                defuse_progress: p.defuse_progress,
                zoom: p.fire.zoom,
            })
            .collect();
        let grenades: Vec<NetGrenade> = self
            .world
            .grenades
            .iter()
            .map(|g| NetGrenade { entity_id: g.entity_id, kind: g.kind, owner: g.owner, pos: g.pos, vel: g.vel })
            .collect();
        let smokes: Vec<NetSmoke> = self
            .world
            .smokes
            .iter()
            .map(|s| NetSmoke { pos: s.pos, ticks_left: s.expire_tick.saturating_sub(tick) as u32 })
            .collect();
        let bomb = self.world.round.bomb;
        let (round_num, score_t, score_ct) =
            (self.world.round.round_num as u8, self.world.round.score_t as u8, self.world.round.score_ct as u8);

        for ci in 0..self.clients.len() {
            let c = &mut self.clients[ci];
            if c.updaterate > 1 && (tick % c.updaterate as u64) != 0 {
                continue;
            }
            c.snap_seq = c.snap_seq.wrapping_add(1);
            let (seq, ack_tick, echo, my_id) = (c.snap_seq, c.ack_tick, c.echo_ms, c.id);
            let events = std::mem::take(&mut c.pending_events);
            let acks = c.rel_recv.acks();
            let snap = Snapshot {
                seq,
                acks,
                tick,
                ack_tick,
                client_echo_ms: echo,
                my_id,
                phase,
                round_num,
                score_t,
                score_ct,
                phase_ticks_left,
                bomb,
                players: players.clone(),
                grenades: grenades.clone(),
                smokes: smokes.clone(),
                events,
            };
            let pkt = encode_server_packet(&ServerPacket::Snapshot(Box::new(snap)));
            let addr = c.addr;
            let _ = self.socket.send_to(&pkt, addr);
        }
    }

    fn flush_reliable(&mut self) {
        let now = Instant::now();
        for c in &mut self.clients {
            let acks = c.rel_recv.acks();
            let due = c.rel_send.due(now);
            if due.is_empty() {
                continue;
            }
            let pkt = encode_server_packet(&ServerPacket::Reliable { acks, msgs: due });
            let addr = c.addr;
            let _ = self.socket.send_to(&pkt, addr);
        }
    }

    fn send(&self, addr: &SocketAddr, pkt: &ServerPacket) {
        let _ = self.socket.send_to(&encode_server_packet(pkt), addr);
    }

    fn roster(&self) -> Vec<(u8, u8, String)> {
        let mut r: Vec<(u8, u8, String)> = self
            .clients
            .iter()
            .map(|c| (c.id, team_u8(self.world.player(c.id).team), c.name.clone()))
            .collect();
        r.sort();
        r
    }

    fn send_roster_to_all(&mut self) {
        let roster = self.roster();
        let now = Instant::now();
        for c in &mut self.clients {
            c.rel_send.send(ServerRelMsg::Roster { players: roster.clone() }, now);
        }
        self.last_roster = roster;
    }

    fn broadcast_roster_if_changed(&mut self) {
        let roster = self.roster();
        if roster != self.last_roster {
            self.send_roster_to_all();
        }
    }

    fn broadcast_notice(&mut self, text: &str) {
        let now = Instant::now();
        for c in &mut self.clients {
            c.rel_send.send(ServerRelMsg::Notice { text: text.to_string() }, now);
        }
    }

    pub fn print_status(&self) {
        println!(
            "[status] tick {} phase {:?} score {}:{} round {}",
            self.world.tick, self.world.round.phase, self.world.round.score_t, self.world.round.score_ct, self.world.round.round_num
        );
        for c in &self.clients {
            let p = self.world.player(c.id);
            println!(
                "  #{:<2} {:<16} team {:?} hp {:>3} $ {:>5} k/d {}/{} rtt {}ms queue {}",
                c.id, c.name, p.team, p.health, p.money, p.kills, p.deaths, c.rtt_ms, c.cmd_queue.len()
            );
        }
    }

    pub fn broadcast_say(&mut self, text: &str) {
        println!("[chat] server: {text}");
        let now = Instant::now();
        for c in &mut self.clients {
            c.rel_send.send(ServerRelMsg::Notice { text: text.to_string() }, now);
        }
    }
}

fn sanitize_name(name: &str, id: u8) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).take(24).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        format!("player{id}")
    } else {
        cleaned.to_string()
    }
}
