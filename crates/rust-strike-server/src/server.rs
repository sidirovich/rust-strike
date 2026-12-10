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

use crate::client::{clamp_rtt, is_critical, ClientConn, TickEvents};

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
    /// Bad packets since the last 30 s report (logs are rate-limited).
    bad_packets: u64,
    last_bad_log: Option<Instant>,
}

const CLIENT_TIMEOUT: Duration = Duration::from_secs(12);
/// Max packets drained from the socket per tick (flood must not stretch ticks).
const PUMP_BUDGET: usize = 256;
/// Max encoded snapshot size; older event groups overflow into the backlog.
const MAX_SNAPSHOT_BYTES: usize = 1200;
/// Server-measured RTT probe cadence (ticks).
const PING_EVERY_TICKS: u64 = 64;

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
            bad_packets: 0,
            last_bad_log: None,
        })
    }

    /// Drain the socket, advance the sim one tick, send snapshots.
    pub fn tick(&mut self) {
        self.pump_network();
        self.timeouts();
        self.sim_step();
        self.send_snapshots();
        self.send_pings();
        self.flush_reliable();
        self.broadcast_roster_if_changed();
    }

    /// Bad-packet count since the last call (for the 30 s report).
    pub fn take_bad_packets(&mut self) -> u64 {
        std::mem::take(&mut self.bad_packets)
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
        let mut buf = [0u8; 65535];
        for _ in 0..PUMP_BUDGET {
            let (len, addr) = match self.socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(_) => break,
            };
            match rust_strike_net::decode_client_packet(&buf[..len]) {
                Ok(packet) => self.handle_packet(packet, addr),
                Err(e) => {
                    // Rate-limited log: at most one line per second, the rest
                    // is counted for the 30 s report.
                    self.bad_packets += 1;
                    let now = Instant::now();
                    if self.last_bad_log.map_or(true, |t| now.duration_since(t) >= Duration::from_secs(1)) {
                        self.last_bad_log = Some(now);
                        println!("[server] bad packet from {addr}: {e}");
                    }
                }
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
                if let Some(c) = self.clients.iter_mut().find(|c| c.addr == addr) {
                    c.last_seen = Instant::now();
                    // Duplicate Connect: the original Welcome may have been
                    // lost (unreliable) — resend it instead of deadlocking.
                    let (id, tick, map_name) = (c.id, self.world.tick, self.world.map.name.clone());
                    self.send(&addr, &ServerPacket::Welcome { player_id: id, tick, tick_rate: 128, map_name });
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
            ClientPacket::Cmd { seq, cmds, client_time_ms, rtt_ms: _, acks } => {
                let Some(pos) = self.clients.iter().position(|c| c.addr == addr) else { return };
                let c = &mut self.clients[pos];
                c.last_seen = Instant::now();
                if seq == c.cmd_seq {
                    return; // exact duplicate packet: already fully processed
                }
                let fresh = seq.wrapping_sub(c.cmd_seq) <= (1u32 << 31);
                if !fresh {
                    return; // stale
                }
                c.cmd_seq = seq;
                c.echo_ms = client_time_ms;
                // Client-reported rtt_ms is display/compat only: rewind uses
                // the server-measured RTT (Ping/Pong), clamped to 200 ms.
                c.rel_send.on_acks(&acks);
                // Redundant cmds are deduped by the consumed-tick watermark.
                c.queue_cmds(cmds);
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
            ClientPacket::Pong { t_ms } => {
                if let Some(c) = self.clients.iter_mut().find(|c| c.addr == addr) {
                    c.last_seen = Instant::now();
                    if let Some((nonce, sent_at)) = c.ping_sent {
                        if nonce == t_ms {
                            c.rtt_ms = clamp_rtt(sent_at.elapsed().as_millis() as u64);
                            c.ping_sent = None;
                        }
                    }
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
                let tick = self.world.tick;
                for c in &mut self.clients {
                    c.push_events(tick, &events);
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
            // Read current view angles BEFORE the mutable clients borrow so a
            // starved cmd can preserve them instead of resetting to 0.
            let (yaw, pitch) = (self.world.players[id as usize].yaw, self.world.players[id as usize].pitch);
            if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
                cmds.push((id, c.pop_cmd(tick, yaw, pitch)));
            }
        }

        // Lag compensation: per-SHOOTER rewind target (server-measured
        // rtt/2 + interp). The map is keyed by the shooter's id; world.rs
        // samples EVERY victim's history at the shooter's target tick.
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
            c.push_events(tick, &events);
        }
    }

    /// Server-measured RTT: unreliable probe every ~64 ticks; the client
    /// echoes it immediately and the Pong arrival time sets the rewind RTT.
    fn send_pings(&mut self) {
        if self.world.tick % PING_EVERY_TICKS != 0 {
            return;
        }
        let now = Instant::now();
        for c in &mut self.clients {
            // Keep a pending probe unless it went unanswered for 2 s.
            if c.ping_sent.map_or(false, |(_, t)| now.duration_since(t) < Duration::from_secs(2)) {
                continue;
            }
            c.ping_nonce = c.ping_nonce.wrapping_add(1);
            let nonce = c.ping_nonce;
            c.ping_sent = Some((nonce, now));
            let pkt = encode_server_packet(&ServerPacket::Ping { t_ms: nonce });
            let _ = self.socket.send_to(&pkt, c.addr);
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
            let acks = c.rel_recv.acks();
            // Events: size-deferred backlog + recent tick groups. The last
            // 3 ticks are repeated in every snapshot so a single lost
            // snapshot cannot drop critical events; the client dedups by
            // (tick, index within tick).
            let mut groups: Vec<TickEvents> = c.event_backlog.clone();
            groups.extend(c.event_log.iter().cloned());
            let mut snap = Snapshot {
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
                events: Vec::new(),
                event_ticks: Vec::new(),
            };
            let mut pkt = encode_snapshot_events(&mut snap, &groups);
            let mut deferred: Vec<TickEvents> = Vec::new();
            while pkt.len() > MAX_SNAPSHOT_BYTES && groups.len() > 1 {
                // Over budget: defer the oldest group that is not entirely
                // critical to the next tick's backlog. Critical-only groups
                // are never dropped — send oversize rather than lose them.
                let Some(pos) = groups.iter().position(|g| g.events.iter().any(|e| !is_critical(e))) else {
                    break;
                };
                deferred.push(groups.remove(pos));
                pkt = encode_snapshot_events(&mut snap, &groups);
            }
            let addr = c.addr;
            let _ = self.socket.send_to(&pkt, addr);
            // Commit event bookkeeping: deferred groups move to the backlog
            // (removed from the log so they are not flattened twice); sent
            // groups are marked and pruned once outside the repetition
            // window (last 3 ticks).
            let deferred_ticks: Vec<u64> = deferred.iter().map(|g| g.tick).collect();
            c.event_log.retain(|g| !deferred_ticks.contains(&g.tick));
            for g in c.event_log.iter_mut() {
                if groups.iter().any(|s| s.tick == g.tick) {
                    g.sent = true;
                }
            }
            c.event_log.retain(|g| !(g.sent && g.tick < tick.saturating_sub(2)));
            c.event_backlog = deferred;
            // Bound the backlog; only non-critical events may be dropped.
            let mut total: usize = c.event_backlog.iter().map(|g| g.events.len()).sum();
            for g in c.event_backlog.iter_mut() {
                if total <= 256 {
                    break;
                }
                g.events.retain(|e| {
                    if total > 256 && !is_critical(e) {
                        total -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
            c.event_backlog.retain(|g| !g.events.is_empty());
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

/// Flatten per-tick event groups into the snapshot (parallel tick vector)
/// and encode it.
fn encode_snapshot_events(snap: &mut Snapshot, groups: &[TickEvents]) -> Vec<u8> {
    snap.events.clear();
    snap.event_ticks.clear();
    for g in groups {
        for e in &g.events {
            snap.events.push(e.clone());
            snap.event_ticks.push(g.tick);
        }
    }
    encode_server_packet(&ServerPacket::Snapshot(Box::new(snap.clone())))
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
