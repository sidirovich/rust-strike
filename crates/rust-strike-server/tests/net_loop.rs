//! End-to-end test over real UDP loopback: two bot clients connect, pick
//! teams, the match starts, one moves, the other shoots and hits.

use std::net::UdpSocket;
use std::time::Instant;

use rust_strike_core::math::vector_angles;
use rust_strike_core::player::{btn, CmdEvent};
use rust_strike_core::round::Phase;
use rust_strike_core::PlayerCmd;
use rust_strike_net::{
    decode_server_packet, encode_client_packet, ClientPacket, ClientRelMsg, NetPlayer,
    ReliableAcks, ReliableSender, ServerPacket,
};

use rust_strike_server::server::{Server, ServerConfig};

struct Bot {
    socket: UdpSocket,
    id: u8,
    tick: u64,
    seq: u32,
    time_ms: u32,
    rel_send: ReliableSender<ClientRelMsg>,
    last_acks: ReliableAcks,
}

impl Bot {
    fn new(server_addr: std::net::SocketAddr) -> Bot {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(server_addr).unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut b = Bot {
            socket,
            id: 255,
            tick: 0,
            seq: 0,
            time_ms: 0,
            rel_send: ReliableSender::new(),
            last_acks: ReliableAcks { ack: 0, mask: 0 },
        };
        b.send_client(&ClientPacket::Connect { proto: rust_strike_net::PROTOCOL_VERSION, name: "bot".into() });
        b
    }

    fn send_client(&mut self, p: &ClientPacket) {
        self.socket.send(&encode_client_packet(p)).unwrap();
    }

    fn pump(&mut self) -> Vec<ServerPacket> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = self.socket.recv(&mut buf) {
            if let Ok(p) = decode_server_packet(&buf[..n]) {
                match &p {
                    ServerPacket::Welcome { player_id, .. } => self.id = *player_id,
                    ServerPacket::Snapshot(s) => {
                        self.last_acks = s.acks.clone();
                        self.rel_send.on_acks(&s.acks);
                    }
                    ServerPacket::Reliable { acks, .. } => self.rel_send.on_acks(acks),
                    _ => {}
                }
                out.push(p);
            }
        }
        out
    }

    fn send_tick(&mut self, cmd: PlayerCmd) {
        self.tick += 1;
        self.time_ms = self.time_ms.wrapping_add(1000 / 128);
        self.seq = self.seq.wrapping_add(1);
        self.send_client(&ClientPacket::Cmd {
            seq: self.seq,
            cmds: vec![cmd],
            client_time_ms: self.time_ms,
            rtt_ms: 5,
            acks: self.rel_recv_acks(),
        });
    }

    fn rel_recv_acks(&self) -> ReliableAcks {
        // The bot doesn't receive reliable msgs in this test; empty acks are fine.
        ReliableAcks { ack: 0, mask: 0 }
    }

    fn send_reliable(&mut self, msg: ClientRelMsg) {
        let now = Instant::now();
        self.rel_send.send(msg, now);
        self.drain_reliable(now);
    }

    fn drain_reliable(&mut self, now: Instant) {
        let due = self.rel_send.due(now);
        if !due.is_empty() {
            self.send_client(&ClientPacket::Reliable { acks: self.rel_recv_acks(), msgs: due });
        }
    }
}

fn player<'a>(packets: &'a [ServerPacket], id: u8) -> Option<&'a NetPlayer> {
    packets.iter().rev().find_map(|p| match p {
        ServerPacket::Snapshot(s) => s.players.iter().find(|pl| pl.id == id),
        _ => None,
    })
}

fn snapshot_of(packets: &[ServerPacket]) -> Option<&rust_strike_net::Snapshot> {
    packets.iter().rev().find_map(|p| match p {
        ServerPacket::Snapshot(s) => Some(s.as_ref()),
        _ => None,
    })
}

#[test]
fn two_bots_connect_move_and_shoot() {
    let mut server =
        Server::new(rust_strike_core::map::default_map(), ServerConfig { port: 0, friendly_fire: true }).unwrap();
    let addr = server.addr;

    let mut bot_t = Bot::new(addr);
    let mut bot_ct = Bot::new(addr);

    // Pump until both are welcomed.
    for _ in 0..5000 {
        server.tick();
        bot_t.pump();
        bot_ct.pump();
        if bot_t.id != 255 && bot_ct.id != 255 {
            break;
        }
    }
    assert_ne!(bot_t.id, 255, "bot T never welcomed");
    assert_ne!(bot_ct.id, 255, "bot CT never welcomed");

    // Pick teams (reliable).
    bot_t.send_reliable(ClientRelMsg::JoinTeam { team: 0 });
    bot_ct.send_reliable(ClientRelMsg::JoinTeam { team: 1 });

    let mut saw_freeze = false;
    let mut saw_live = false;
    let mut live_ticks = 0u64;
    let mut pos_start: Option<glam::Vec3> = None;
    let mut pos_after: Option<glam::Vec3> = None;
    let mut t_hurt = false;
    let mut last_t_pos = glam::Vec3::ZERO;
    let mut last_ct_pos = glam::Vec3::ZERO;
    let mut last_t_alive = false;
    let mut last_ct_alive = false;
    let mut shots_seen = 0;
    let mut last_t_health = 100;

    let mut tick = 0u64;
    while tick < 120_000 {
        tick += 1;

        // bot T: run north while Live (first 300 live ticks).
        let run = saw_live && live_ticks < 300;
        let cmd_t = if run {
            // face north (-Z): yaw -90 in the project convention
            PlayerCmd { tick: bot_t.tick + 1, buttons: btn::FORWARD, yaw: -90.0, pitch: 0.0, events: vec![] }
        } else {
            PlayerCmd::empty(bot_t.tick + 1)
        };
        bot_t.send_tick(cmd_t);

        // bot CT: once Live and target known, aim at T's chest and fire.
        // (Aiming at the feet would graze the floor; lag comp rewinds hitboxes
        // ~18 ticks, so leading a moving target is out of scope here.)
        let cmd_ct = if saw_live && !t_hurt && live_ticks > 400 && last_t_alive && last_ct_alive {
            let target = last_t_pos + glam::Vec3::new(0.0, 50.0, 0.0);
            let origin = last_ct_pos + glam::Vec3::new(0.0, 64.0, 0.0);
            let to = target - origin;
            let dist = to.length();
            if dist > 1.0 {
                let (pitch, yaw) = vector_angles(to / dist);
                PlayerCmd {
                    tick: bot_ct.tick + 1,
                    buttons: 0,
                    yaw,
                    pitch,
                    events: vec![CmdEvent::Shoot { frac: 0.5 }],
                }
            } else {
                PlayerCmd::empty(bot_ct.tick + 1)
            }
        } else {
            PlayerCmd::empty(bot_ct.tick + 1)
        };
        bot_ct.send_tick(cmd_ct);

        server.tick();

        let pt = bot_t.pump();
        let pc = bot_ct.pump();

        if let Some(s) = snapshot_of(&pt) {
            match s.phase {
                Phase::Freeze => saw_freeze = true,
                Phase::Live => saw_live = true,
                _ => {}
            }
        }
        if saw_live {
            live_ticks += 1;
        }
        if saw_live && live_ticks == 1 {
            if let Some(t) = player(&pt, bot_t.id) {
                pos_start = Some(t.pos);
            }
        }
        if saw_live && live_ticks == 250 {
            if let Some(t) = player(&pt, bot_t.id) {
                pos_after = Some(t.pos);
            }
        }
        if let Some(t) = player(&pt, bot_t.id) {
            last_t_pos = t.pos;
            last_t_alive = t.alive;
        }
        if let Some(me) = player(&pc, bot_ct.id) {
            last_ct_pos = me.pos;
            last_ct_alive = me.alive;
        }
        if let Some(s) = snapshot_of(&pc) {
            for e in &s.events {
                if let rust_strike_core::GameEvent::ShotFired { pid, weapon, .. } = e {
                    if *pid == bot_ct.id && shots_seen < 5 {
                        println!("[dbg] ct fired {:?} at live_tick {live_ticks}", weapon);
                        shots_seen += 1;
                    }
                }
            }
            if let Some(t) = s.players.iter().find(|p| p.id == bot_t.id) {
                if t.health < 100 {
                    t_hurt = true;
                }
                if t.health != last_t_health {
                    println!("[dbg] t health {} at live_tick {live_ticks}", t.health);
                    last_t_health = t.health;
                }
            }
        }

        let now = Instant::now();
        bot_t.drain_reliable(now);
        bot_ct.drain_reliable(now);

        if saw_live && t_hurt && pos_start.is_some() && pos_after.is_some() {
            break;
        }
    }

    assert!(saw_freeze, "never entered freeze phase (roster/teams applied? clients={} teams={:?})",
        server.clients.len(),
        server.world.players.iter().filter_map(|p| p.team).collect::<Vec<_>>());
    assert!(saw_live, "never entered live phase");

    let p0 = pos_start.expect("no start pos");
    let p1 = pos_after.expect("no pos at live tick 250");
    let moved = p0.distance(p1);
    assert!(moved > 100.0, "bot T moved only {moved:.1} units through the netcode");

    assert!(t_hurt, "bot CT shots never damaged bot T through the netcode");
}
