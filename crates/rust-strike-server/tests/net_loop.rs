//! End-to-end test over real UDP loopback: two bot clients connect, pick
//! teams, the match starts, one moves, the other shoots and hits.

use std::net::UdpSocket;
use std::time::Instant;

use rust_strike_core::math::vector_angles;
use rust_strike_core::player::{btn, CmdEvent};
use rust_strike_core::round::{BuyItem, Phase};
use rust_strike_core::{GameEvent, PlayerCmd};
use rust_strike_net::{
    decode_server_packet, encode_client_packet, ClientPacket, ClientRelMsg, NetPlayer,
    ReliableAcks, ReliableSender, ServerPacket, SnapshotFilter,
};

use rust_strike_server::client::{clamp_rtt, ClientConn};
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
        let mut buf = [0u8; 65535];
        while let Ok(n) = self.socket.recv(&mut buf) {
            if let Ok(p) = decode_server_packet(&buf[..n]) {
                match &p {
                    ServerPacket::Welcome { player_id, .. } => self.id = *player_id,
                    ServerPacket::Snapshot(s) => {
                        self.last_acks = s.acks.clone();
                        self.rel_send.on_acks(&s.acks);
                    }
                    ServerPacket::Reliable { acks, .. } => self.rel_send.on_acks(acks),
                    ServerPacket::Ping { t_ms } => {
                        // Echo the server's RTT probe immediately.
                        let pkt = encode_client_packet(&ClientPacket::Pong { t_ms: *t_ms });
                        let _ = self.socket.send(&pkt);
                    }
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
    let mut last_t_health = 100;

    let mut tick = 0u64;
    while tick < 120_000 {
        tick += 1;

        // bot T: run EAST along the T spawn so the CT keeps a clear firing
        // line that passes east of the Market building (from the x=+300 first
        // respawn pair the west lane is blocked by Market's south wall), then stop.
        let run = saw_live && live_ticks < 400;
        let cmd_t = if run {
            // face east (+X): yaw 0 in the project convention
            PlayerCmd { tick: bot_t.tick + 1, buttons: btn::FORWARD, yaw: 0.0, pitch: 0.0, events: vec![] }
        } else {
            PlayerCmd::empty(bot_t.tick + 1)
        };
        bot_t.send_tick(cmd_t);

        // bot CT: once Live and target known, aim at T's chest and fire.
        // (Aiming at the feet would graze the floor; lag comp rewinds hitboxes
        // ~18 ticks, so leading a moving target is out of scope here.)
        let cmd_ct = if saw_live && !t_hurt && live_ticks > 450 && last_t_alive && last_ct_alive {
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
        if saw_live && live_ticks == 380 {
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
                    let _ = (pid, weapon);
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

// ---------------------------------------------------------------------------
// Wave 0 regressions
// ---------------------------------------------------------------------------

/// Server + one bot that joined T and is alive in warmup (buy anywhere,
/// shots allowed, no match auto-start with a single team).
fn warmup_bot() -> (Server, Bot) {
    let mut server =
        Server::new(rust_strike_core::map::default_map(), ServerConfig { port: 0, friendly_fire: true }).unwrap();
    let mut bot = Bot::new(server.addr);
    for _ in 0..5000 {
        server.tick();
        bot.pump();
        if bot.id != 255 {
            break;
        }
    }
    assert_ne!(bot.id, 255, "bot never welcomed");
    bot.send_reliable(ClientRelMsg::JoinTeam { team: 0 });
    for _ in 0..5000 {
        server.tick();
        let pk = bot.pump();
        if let Some(p) = player(&pk, bot.id) {
            if p.alive {
                // Let weapon deploy finish before any shot test.
                for _ in 0..300 {
                    server.tick();
                    bot.pump();
                }
                return (server, bot);
            }
        }
    }
    panic!("bot never alive after JoinTeam");
}

fn cmd_packet(seq: u32, cmds: Vec<PlayerCmd>) -> ClientPacket {
    ClientPacket::Cmd {
        seq,
        cmds,
        client_time_ms: 0,
        rtt_ms: 5,
        acks: ReliableAcks { ack: 0, mask: 0 },
    }
}

#[test]
fn rtt_clamp_bounds() {
    assert_eq!(clamp_rtt(0), 0);
    assert_eq!(clamp_rtt(100), 100);
    assert_eq!(clamp_rtt(200), 200);
    assert_eq!(clamp_rtt(5000), 200);
    assert_eq!(clamp_rtt(u64::MAX), 200);
}

#[test]
fn cmd_watermark_rejects_replayed_ticks() {
    let mut c = ClientConn::new("127.0.0.1:1".parse().unwrap(), 0, "x".into());
    let shoot = PlayerCmd { tick: 10, buttons: 0, yaw: 0.0, pitch: 0.0, events: vec![CmdEvent::Shoot { frac: 0.5 }] };
    c.queue_cmds(vec![shoot.clone(), PlayerCmd::empty(11)]);
    assert_eq!(c.cmd_queue.len(), 2);
    let got = c.pop_cmd(10, 0.0, 0.0);
    assert_eq!(got.tick, 10);
    // Retransmitted cmd at a consumed tick must not re-enter the queue.
    c.queue_cmds(vec![shoot]);
    assert_eq!(c.cmd_queue.len(), 1, "replayed consumed tick must be rejected");
    // A duplicate of a still-queued tick is rejected too.
    c.queue_cmds(vec![PlayerCmd::empty(11)]);
    assert_eq!(c.cmd_queue.len(), 1);
    // Fresh ticks still flow.
    c.queue_cmds(vec![PlayerCmd::empty(12)]);
    assert_eq!(c.cmd_queue.len(), 2);
}

#[test]
fn duplicate_cmd_packet_does_not_reexecute_buy() {
    let (mut server, mut bot) = warmup_bot();
    let money0 = server.world.player(bot.id).money;
    let price = BuyItem::Flash.price();
    assert!(money0 >= price * 2);
    // Flash can be bought twice (MAX_FLASHES=2), so a re-executed duplicate
    // WOULD deduct money again — unlike a full-weapon rebuy which is a no-op.

    bot.tick += 1;
    bot.seq += 1;
    let buy = PlayerCmd {
        tick: bot.tick,
        buttons: 0,
        yaw: 0.0,
        pitch: 0.0,
        events: vec![CmdEvent::Buy { item: BuyItem::Flash }],
    };
    let pkt = cmd_packet(bot.seq, vec![buy.clone()]);
    bot.send_client(&pkt);
    bot.send_client(&pkt); // exact duplicate packet (same seq)
    for _ in 0..20 {
        server.tick();
        bot.pump();
    }
    assert_eq!(server.world.player(bot.id).money, money0 - price, "duplicate packet re-executed Buy");

    // New seq but the SAME consumed tick: the watermark must reject it.
    bot.seq += 1;
    let pkt2 = cmd_packet(bot.seq, vec![buy]);
    bot.send_client(&pkt2);
    for _ in 0..20 {
        server.tick();
        bot.pump();
    }
    assert_eq!(server.world.player(bot.id).money, money0 - price, "watermark let a replayed tick re-buy");
}

#[test]
fn lost_cmd_recovered_by_redundancy() {
    let (mut server, mut bot) = warmup_bot();
    let mag0 = server.world.player(bot.id).inv.active_inst().map(|w| w.mag).unwrap();

    // Cmd A (a shot) goes into packet seq+1 which is LOST: never sent.
    bot.tick += 1;
    bot.seq += 1;
    let cmd_a = PlayerCmd {
        tick: bot.tick,
        buttons: 0,
        yaw: 0.0,
        pitch: 0.0,
        events: vec![CmdEvent::Shoot { frac: 0.5 }],
    };
    // The next packet re-attaches A (client redundancy) plus the new cmd B.
    bot.tick += 1;
    bot.seq += 1;
    let cmd_b = PlayerCmd::empty(bot.tick);
    bot.send_client(&cmd_packet(bot.seq, vec![cmd_a, cmd_b]));
    for _ in 0..20 {
        server.tick();
        bot.pump();
    }
    let mag = server.world.player(bot.id).inv.active_inst().map(|w| w.mag).unwrap();
    assert_eq!(mag, mag0 - 1, "lost shot cmd was not recovered by redundancy");
    assert!(server.clients[0].ack_tick >= bot.tick, "redundant cmds were not consumed");
}

#[test]
fn critical_event_survives_single_snapshot_loss() {
    let (mut server, mut bot) = warmup_bot();
    bot.send_reliable(ClientRelMsg::Kill);

    let mut filter = SnapshotFilter::new();
    let mut delivered_deaths = 0usize;
    let mut raw_death_snaps = 0usize;
    let mut dropped_first = false;
    for _ in 0..1000 {
        server.tick();
        for p in bot.pump() {
            if let ServerPacket::Snapshot(mut s) = p {
                let has_death = s.events.iter().any(|e| matches!(e, GameEvent::PlayerDied { .. }));
                if has_death {
                    raw_death_snaps += 1;
                    if !dropped_first {
                        dropped_first = true;
                        continue; // simulate the lost snapshot
                    }
                }
                if filter.accept(&mut s) {
                    delivered_deaths += s.events.iter().filter(|e| matches!(e, GameEvent::PlayerDied { .. })).count();
                }
            }
        }
        if dropped_first && raw_death_snaps >= 3 {
            break;
        }
    }
    assert!(dropped_first, "never saw the PlayerDied event");
    assert!(raw_death_snaps >= 2, "server must repeat events across snapshots (saw {raw_death_snaps})");
    assert_eq!(delivered_deaths, 1, "death must be delivered exactly once despite the lost snapshot");
}
