//! Wire protocol: packet kinds, snapshot quantization, event serialization.

use crate::codec::{q_ang, q_ang_de, q_pos, q_pos_de, q_vel, q_vel_de, Reader, Writer};
use rust_strike_core::events::GameEvent;
use rust_strike_core::grenades::NadeKind;
use rust_strike_core::hitbox::HitGroup;
use rust_strike_core::map::Team;
use rust_strike_core::player::{CmdEvent, PlayerCmd};
use rust_strike_core::round::{BombState, BuyItem, Phase, WinReason};
use rust_strike_core::weapons::WeaponId;
use glam::Vec3;

pub const PROTOCOL_VERSION: u16 = 2;
pub const PACKET_CONNECT: u8 = 1;
pub const PACKET_CMD: u8 = 2;
pub const PACKET_RELIABLE: u8 = 3;
pub const PACKET_PING: u8 = 4;
pub const PACKET_DISCONNECT: u8 = 5;
/// Client -> server echo of the server's RTT probe.
pub const PACKET_CLIENT_PONG: u8 = 6;
pub const PACKET_WELCOME: u8 = 16;
pub const PACKET_SNAPSHOT: u8 = 17;
/// Server -> client RTT probe (unreliable, ~every 64 ticks).
pub const PACKET_SERVER_PING: u8 = 18;
pub const PACKET_PONG: u8 = 19;
pub const PACKET_KICK: u8 = 20;

#[derive(Debug, Clone)]
pub struct ReliableAcks {
    pub ack: u32,
    pub mask: u32,
}

#[derive(Debug, Clone)]
pub enum ClientPacket {
    Connect { proto: u16, name: String },
    Cmd { seq: u32, cmds: Vec<PlayerCmd>, client_time_ms: u32, rtt_ms: u16, acks: ReliableAcks },
    Reliable { acks: ReliableAcks, msgs: Vec<(u32, ClientRelMsg)> },
    Ping { client_time_ms: u32 },
    /// Immediate echo of `ServerPacket::Ping` (server-measured RTT).
    Pong { t_ms: u32 },
    Disconnect,
}

#[derive(Debug, Clone)]
pub enum ClientRelMsg {
    JoinTeam { team: u8 }, // 0 T, 1 CT, 2 auto, 255 spectator
    Say { text: String, team_only: bool },
    Kill,
    SetName { name: String },
    Restart,
}

#[derive(Debug, Clone)]
pub enum ServerPacket {
    Welcome { player_id: u8, tick: u64, tick_rate: u16, map_name: String },
    Snapshot(Box<Snapshot>),
    Reliable { acks: ReliableAcks, msgs: Vec<(u32, ServerRelMsg)> },
    Pong { client_time_ms: u32, server_tick: u64 },
    /// RTT probe: the client must echo `t_ms` back in `ClientPacket::Pong`.
    Ping { t_ms: u32 },
    Kick { reason: String },
}

#[derive(Debug, Clone)]
pub enum ServerRelMsg {
    Roster { players: Vec<(u8, u8, String)> }, // id, team (255 none), name
    Chat { pid: u8, text: String, team_only: bool },
    Notice { text: String },
}

/// Quantized snapshot (unreliable, sent every server tick or per updaterate).
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub seq: u32,
    pub acks: ReliableAcks,
    pub tick: u64,
    pub ack_tick: u64,
    pub client_echo_ms: u32,
    pub my_id: u8,
    pub phase: Phase,
    pub round_num: u8,
    pub score_t: u8,
    pub score_ct: u8,
    pub phase_ticks_left: u32,
    pub bomb: BombState,
    pub players: Vec<NetPlayer>,
    pub grenades: Vec<NetGrenade>,
    pub smokes: Vec<NetSmoke>,
    pub events: Vec<GameEvent>,
    /// Origin tick of each event (parallel to `events`); the server repeats
    /// recent ticks' events, the client dedups by (tick, index within tick).
    pub event_ticks: Vec<u64>,
}

#[derive(Debug, Clone)]
pub struct NetPlayer {
    pub id: u8,
    pub team: Option<Team>,
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub alive: bool,
    pub ducking: bool,
    pub on_ground: bool,
    pub helmet: bool,
    pub kit: bool,
    pub has_bomb: bool,
    pub health: i32,
    pub armor: i32,
    pub money: u32,
    pub active_slot: u8,
    pub weapon_id: WeaponId,
    pub mag: u16,
    pub reserve: u16,
    pub kills: u32,
    pub deaths: u32,
    pub blind_ticks: u32,
    pub plant_progress: f32,
    pub defuse_progress: f32,
    pub zoom: u8,
}

#[derive(Debug, Clone)]
pub struct NetGrenade {
    pub entity_id: u32,
    pub kind: NadeKind,
    pub owner: u8,
    pub pos: Vec3,
    pub vel: Vec3,
}

#[derive(Debug, Clone)]
pub struct NetSmoke {
    pub pos: Vec3,
    pub ticks_left: u32,
}

fn weapon_u8(w: WeaponId) -> u8 {
    match w {
        WeaponId::Knife => 0,
        WeaponId::Glock => 1,
        WeaponId::UspS => 2,
        WeaponId::Deagle => 3,
        WeaponId::Ak47 => 4,
        WeaponId::M4a1s => 5,
        WeaponId::Awp => 6,
        WeaponId::He => 7,
        WeaponId::Flash => 8,
        WeaponId::Smoke => 9,
        WeaponId::C4 => 10,
    }
}

fn weapon_from_u8(v: u8) -> WeaponId {
    match v {
        1 => WeaponId::Glock,
        2 => WeaponId::UspS,
        3 => WeaponId::Deagle,
        4 => WeaponId::Ak47,
        5 => WeaponId::M4a1s,
        6 => WeaponId::Awp,
        7 => WeaponId::He,
        8 => WeaponId::Flash,
        9 => WeaponId::Smoke,
        10 => WeaponId::C4,
        _ => WeaponId::Knife,
    }
}

pub fn team_u8(t: Option<Team>) -> u8 {
    match t {
        Some(Team::T) => 0,
        Some(Team::CT) => 1,
        None => 255,
    }
}

pub fn team_from_u8(v: u8) -> Option<Team> {
    match v {
        0 => Some(Team::T),
        1 => Some(Team::CT),
        _ => None,
    }
}

fn phase_u8(p: Phase) -> u8 {
    match p {
        Phase::Warmup => 0,
        Phase::Freeze => 1,
        Phase::Live => 2,
        Phase::PostRound => 3,
        Phase::MatchOver => 4,
    }
}

pub fn phase_from_u8(v: u8) -> Phase {
    match v {
        0 => Phase::Warmup,
        1 => Phase::Freeze,
        2 => Phase::Live,
        3 => Phase::PostRound,
        _ => Phase::MatchOver,
    }
}

fn buy_u8(b: BuyItem) -> u8 {
    match b {
        BuyItem::Deagle => 0,
        BuyItem::Ak47 => 1,
        BuyItem::M4a1s => 2,
        BuyItem::Awp => 3,
        BuyItem::Kevlar => 4,
        BuyItem::KevlarHelmet => 5,
        BuyItem::DefuseKit => 6,
        BuyItem::He => 7,
        BuyItem::Flash => 8,
        BuyItem::Smoke => 9,
    }
}

pub fn buy_from_u8(v: u8) -> Option<BuyItem> {
    Some(match v {
        0 => BuyItem::Deagle,
        1 => BuyItem::Ak47,
        2 => BuyItem::M4a1s,
        3 => BuyItem::Awp,
        4 => BuyItem::Kevlar,
        5 => BuyItem::KevlarHelmet,
        6 => BuyItem::DefuseKit,
        7 => BuyItem::He,
        8 => BuyItem::Flash,
        9 => BuyItem::Smoke,
        _ => return None,
    })
}

fn cmd_event_encode(e: &CmdEvent, w: &mut Writer) {
    match e {
        CmdEvent::Shoot { frac } => {
            w.u8(0);
            w.u8((frac.clamp(0.0, 1.0) * 255.0) as u8);
        }
        CmdEvent::AltShoot { frac } => {
            w.u8(1);
            w.u8((frac.clamp(0.0, 1.0) * 255.0) as u8);
        }
        CmdEvent::ZoomToggle => w.u8(2),
        CmdEvent::SelectSlot { slot } => {
            w.u8(3);
            w.u8(*slot);
        }
        CmdEvent::DropWeapon => w.u8(4),
        CmdEvent::Buy { item } => {
            w.u8(5);
            w.u8(buy_u8(*item));
        }
    }
}

fn cmd_event_decode(r: &mut Reader) -> Result<CmdEvent, String> {
    Ok(match r.u8()? {
        0 => CmdEvent::Shoot { frac: r.u8()? as f32 / 255.0 },
        1 => CmdEvent::AltShoot { frac: r.u8()? as f32 / 255.0 },
        2 => CmdEvent::ZoomToggle,
        3 => CmdEvent::SelectSlot { slot: r.u8()? },
        4 => CmdEvent::DropWeapon,
        5 => CmdEvent::Buy { item: buy_from_u8(r.u8()?).ok_or("bad buy")? },
        _ => return Err("bad event".into()),
    })
}

pub fn encode_cmd(c: &PlayerCmd, w: &mut Writer) {
    w.u64(c.tick);
    w.u16(c.buttons);
    w.i16(q_ang(c.yaw));
    w.i16(q_ang(c.pitch));
    w.u8(c.events.len() as u8);
    for e in &c.events {
        cmd_event_encode(e, w);
    }
}

pub fn decode_cmd(r: &mut Reader) -> Result<PlayerCmd, String> {
    let tick = r.u64()?;
    let buttons = r.u16()?;
    let yaw = q_ang_de(r.i16()?);
    let pitch = q_ang_de(r.i16()?);
    let n = r.u8()? as usize;
    let mut events = Vec::with_capacity(n.min(16));
    for _ in 0..n {
        events.push(cmd_event_decode(r)?);
    }
    Ok(PlayerCmd { tick, buttons, yaw, pitch, events })
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

fn vec3_encode(v: Vec3, w: &mut Writer) {
    w.f32(v.x);
    w.f32(v.y);
    w.f32(v.z);
}

fn vec3_decode(r: &mut Reader) -> Result<Vec3, String> {
    Ok(Vec3::new(r.f32()?, r.f32()?, r.f32()?))
}

fn hitgroup_u8(h: HitGroup) -> u8 {
    match h {
        HitGroup::Head => 0,
        HitGroup::Chest => 1,
        HitGroup::Stomach => 2,
        HitGroup::Legs => 3,
    }
}

fn hitgroup_from_u8(v: u8) -> HitGroup {
    match v {
        0 => HitGroup::Head,
        2 => HitGroup::Stomach,
        3 => HitGroup::Legs,
        _ => HitGroup::Chest,
    }
}

fn nade_u8(n: NadeKind) -> u8 {
    match n {
        NadeKind::He => 0,
        NadeKind::Flash => 1,
        NadeKind::Smoke => 2,
    }
}

fn nade_from_u8(v: u8) -> NadeKind {
    match v {
        1 => NadeKind::Flash,
        2 => NadeKind::Smoke,
        _ => NadeKind::He,
    }
}

fn winreason_u8(r: WinReason) -> u8 {
    match r {
        WinReason::Elimination => 0,
        WinReason::BombExploded => 1,
        WinReason::BombDefused => 2,
        WinReason::Timeout => 3,
    }
}

pub fn winreason_from_u8(v: u8) -> WinReason {
    match v {
        1 => WinReason::BombExploded,
        2 => WinReason::BombDefused,
        3 => WinReason::Timeout,
        _ => WinReason::Elimination,
    }
}

fn opt_pid_encode(p: Option<u8>, w: &mut Writer) {
    w.u8(p.unwrap_or(255));
}

fn opt_pid_decode(r: &mut Reader) -> Result<Option<u8>, String> {
    let v = r.u8()?;
    Ok(if v == 255 { None } else { Some(v) })
}

pub fn event_encode(e: &GameEvent, w: &mut Writer) {
    match e {
        GameEvent::ShotFired { pid, weapon, origin, dir } => {
            w.u8(0);
            w.u8(*pid);
            w.u8(weapon_u8(*weapon));
            vec3_encode(*origin, w);
            vec3_encode(*dir, w);
        }
        GameEvent::BulletImpact { pos, normal } => {
            w.u8(1);
            vec3_encode(*pos, w);
            vec3_encode(*normal, w);
        }
        GameEvent::PlayerHurt { pid, attacker, dmg, health, hitgroup } => {
            w.u8(2);
            w.u8(*pid);
            opt_pid_encode(*attacker, w);
            w.f32(*dmg);
            w.i16(*health as i16);
            w.u8(hitgroup_u8(*hitgroup));
        }
        GameEvent::PlayerDied { pid, attacker, weapon, headshot } => {
            w.u8(3);
            w.u8(*pid);
            opt_pid_encode(*attacker, w);
            w.u8(weapon_u8(*weapon));
            w.u8(*headshot as u8);
        }
        GameEvent::Footstep { pid } => {
            w.u8(4);
            w.u8(*pid);
        }
        GameEvent::LandThud { pid } => {
            w.u8(5);
            w.u8(*pid);
        }
        GameEvent::FallDamage { pid, dmg } => {
            w.u8(6);
            w.u8(*pid);
            w.f32(*dmg);
        }
        GameEvent::GrenadeThrown { pid, kind } => {
            w.u8(7);
            w.u8(*pid);
            w.u8(nade_u8(*kind));
        }
        GameEvent::GrenadeBounced { pos } => {
            w.u8(8);
            vec3_encode(*pos, w);
        }
        GameEvent::GrenadeDetonated { pos, kind } => {
            w.u8(9);
            vec3_encode(*pos, w);
            w.u8(nade_u8(*kind));
        }
        GameEvent::Blind { pid, secs } => {
            w.u8(10);
            w.u8(*pid);
            w.f32(*secs);
        }
        GameEvent::BombPlanted { pid, pos } => {
            w.u8(11);
            w.u8(*pid);
            vec3_encode(*pos, w);
        }
        GameEvent::BombDefused { pid } => {
            w.u8(12);
            w.u8(*pid);
        }
        GameEvent::BombExploded { pos } => {
            w.u8(13);
            vec3_encode(*pos, w);
        }
        GameEvent::BombPickedUp { pid } => {
            w.u8(14);
            w.u8(*pid);
        }
        GameEvent::BombDropped { pos } => {
            w.u8(15);
            vec3_encode(*pos, w);
        }
        GameEvent::RoundStart { round } => {
            w.u8(16);
            w.u32(*round);
        }
        GameEvent::RoundEnd { winner, reason } => {
            w.u8(17);
            w.u8(team_u8(*winner));
            w.u8(winreason_u8(*reason));
        }
        GameEvent::MatchOver { winner } => {
            w.u8(18);
            w.u8(team_u8(*winner));
        }
        GameEvent::PlayerSpawned { pid } => {
            w.u8(19);
            w.u8(*pid);
        }
        GameEvent::Chat { pid, text, team_only } => {
            w.u8(20);
            w.u8(*pid);
            w.string(text);
            w.u8(*team_only as u8);
        }
    }
}

pub fn event_decode(r: &mut Reader) -> Result<GameEvent, String> {
    Ok(match r.u8()? {
        0 => GameEvent::ShotFired {
            pid: r.u8()?,
            weapon: weapon_from_u8(r.u8()?),
            origin: vec3_decode(r)?,
            dir: vec3_decode(r)?,
        },
        1 => GameEvent::BulletImpact { pos: vec3_decode(r)?, normal: vec3_decode(r)? },
        2 => GameEvent::PlayerHurt {
            pid: r.u8()?,
            attacker: opt_pid_decode(r)?,
            dmg: r.f32()?,
            health: r.i16()? as i32,
            hitgroup: hitgroup_from_u8(r.u8()?),
        },
        3 => GameEvent::PlayerDied {
            pid: r.u8()?,
            attacker: opt_pid_decode(r)?,
            weapon: weapon_from_u8(r.u8()?),
            headshot: r.u8()? != 0,
        },
        4 => GameEvent::Footstep { pid: r.u8()? },
        5 => GameEvent::LandThud { pid: r.u8()? },
        6 => GameEvent::FallDamage { pid: r.u8()?, dmg: r.f32()? },
        7 => GameEvent::GrenadeThrown { pid: r.u8()?, kind: nade_from_u8(r.u8()?) },
        8 => GameEvent::GrenadeBounced { pos: vec3_decode(r)? },
        9 => GameEvent::GrenadeDetonated { pos: vec3_decode(r)?, kind: nade_from_u8(r.u8()?) },
        10 => GameEvent::Blind { pid: r.u8()?, secs: r.f32()? },
        11 => GameEvent::BombPlanted { pid: r.u8()?, pos: vec3_decode(r)? },
        12 => GameEvent::BombDefused { pid: r.u8()? },
        13 => GameEvent::BombExploded { pos: vec3_decode(r)? },
        14 => GameEvent::BombPickedUp { pid: r.u8()? },
        15 => GameEvent::BombDropped { pos: vec3_decode(r)? },
        16 => GameEvent::RoundStart { round: r.u32()? },
        17 => GameEvent::RoundEnd {
            winner: team_from_u8(r.u8()?),
            reason: winreason_from_u8(r.u8()?),
        },
        18 => GameEvent::MatchOver { winner: team_from_u8(r.u8()?) },
        19 => GameEvent::PlayerSpawned { pid: r.u8()? },
        20 => GameEvent::Chat {
            pid: r.u8()?,
            text: r.string()?,
            team_only: r.u8()? != 0,
        },
        _ => return Err("bad event kind".into()),
    })
}

// ---------------------------------------------------------------------------
// Packets
// ---------------------------------------------------------------------------

pub fn encode_client_packet(p: &ClientPacket) -> Vec<u8> {
    let mut w = Writer::new(256);
    match p {
        ClientPacket::Connect { proto, name } => {
            w.u8(PACKET_CONNECT);
            w.u16(*proto);
            w.string(name);
        }
        ClientPacket::Cmd { seq, cmds, client_time_ms, rtt_ms, acks } => {
            w.u8(PACKET_CMD);
            w.u32(*seq);
            w.u32(*client_time_ms);
            w.u16(*rtt_ms);
            encode_acks(acks, &mut w);
            w.u8(cmds.len() as u8);
            for c in cmds {
                encode_cmd(c, &mut w);
            }
        }
        ClientPacket::Reliable { acks, msgs } => {
            w.u8(PACKET_RELIABLE);
            encode_acks(acks, &mut w);
            w.u8(msgs.len() as u8);
            for (seq, m) in msgs {
                w.u32(*seq);
                match m {
                    ClientRelMsg::JoinTeam { team } => {
                        w.u8(0);
                        w.u8(*team);
                    }
                    ClientRelMsg::Say { text, team_only } => {
                        w.u8(1);
                        w.string(text);
                        w.u8(*team_only as u8);
                    }
                    ClientRelMsg::Kill => w.u8(2),
                    ClientRelMsg::SetName { name } => {
                        w.u8(3);
                        w.string(name);
                    }
                    ClientRelMsg::Restart => w.u8(4),
                }
            }
        }
        ClientPacket::Ping { client_time_ms } => {
            w.u8(PACKET_PING);
            w.u32(*client_time_ms);
        }
        ClientPacket::Pong { t_ms } => {
            w.u8(PACKET_CLIENT_PONG);
            w.u32(*t_ms);
        }
        ClientPacket::Disconnect => w.u8(PACKET_DISCONNECT),
    }
    w.buf
}

fn encode_acks(a: &ReliableAcks, w: &mut Writer) {
    w.u32(a.ack);
    w.u32(a.mask);
}

fn decode_acks(r: &mut Reader) -> Result<ReliableAcks, String> {
    Ok(ReliableAcks { ack: r.u32()?, mask: r.u32()? })
}

pub fn decode_client_packet(buf: &[u8]) -> Result<ClientPacket, String> {
    let mut r = Reader::new(buf);
    Ok(match r.u8()? {
        PACKET_CONNECT => ClientPacket::Connect { proto: r.u16()?, name: r.string()? },
        PACKET_CMD => {
            let seq = r.u32()?;
            let client_time_ms = r.u32()?;
            let rtt_ms = r.u16()?;
            let acks = decode_acks(&mut r)?;
            let n = r.u8()? as usize;
            let mut cmds = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                cmds.push(decode_cmd(&mut r)?);
            }
            ClientPacket::Cmd { seq, cmds, client_time_ms, rtt_ms, acks }
        }
        PACKET_RELIABLE => {
            let acks = decode_acks(&mut r)?;
            let n = r.u8()? as usize;
            let mut msgs = Vec::with_capacity(n.min(16));
            for _ in 0..n {
                let seq = r.u32()?;
                msgs.push((seq, match r.u8()? {
                    0 => ClientRelMsg::JoinTeam { team: r.u8()? },
                    1 => ClientRelMsg::Say { text: r.string()?, team_only: r.u8()? != 0 },
                    2 => ClientRelMsg::Kill,
                    3 => ClientRelMsg::SetName { name: r.string()? },
                    4 => ClientRelMsg::Restart,
                    _ => return Err("bad rel msg".into()),
                }));
            }
            ClientPacket::Reliable { acks, msgs }
        }
        PACKET_PING => ClientPacket::Ping { client_time_ms: r.u32()? },
        PACKET_CLIENT_PONG => ClientPacket::Pong { t_ms: r.u32()? },
        PACKET_DISCONNECT => ClientPacket::Disconnect,
        _ => return Err("bad packet".into()),
    })
}

pub fn encode_server_packet(p: &ServerPacket) -> Vec<u8> {
    let mut w = Writer::new(1024);
    match p {
        ServerPacket::Welcome { player_id, tick, tick_rate, map_name } => {
            w.u8(PACKET_WELCOME);
            w.u8(*player_id);
            w.u64(*tick);
            w.u16(*tick_rate);
            w.string(map_name);
        }
        ServerPacket::Snapshot(s) => {
            w.u8(PACKET_SNAPSHOT);
            w.u32(s.seq);
            encode_acks(&s.acks, &mut w);
            w.u64(s.tick);
            w.u64(s.ack_tick);
            w.u32(s.client_echo_ms);
            w.u8(s.my_id);
            w.u8(phase_u8(s.phase));
            w.u8(s.round_num as u8);
            w.u8(s.score_t as u8);
            w.u8(s.score_ct as u8);
            w.u32(s.phase_ticks_left);
            // bomb
            match s.bomb {
                BombState::Carried => w.u8(0),
                BombState::Dropped { pos } => {
                    w.u8(1);
                    w.i16(q_pos(pos.x));
                    w.i16(q_pos(pos.y));
                    w.i16(q_pos(pos.z));
                }
                BombState::Planted { pos, explode_tick, .. } => {
                    w.u8(2);
                    w.i16(q_pos(pos.x));
                    w.i16(q_pos(pos.y));
                    w.i16(q_pos(pos.z));
                    w.u32(explode_tick.saturating_sub(s.tick) as u32);
                }
                BombState::Defused { pos } => {
                    w.u8(3);
                    w.i16(q_pos(pos.x));
                    w.i16(q_pos(pos.y));
                    w.i16(q_pos(pos.z));
                }
            }
            w.u8(s.players.len() as u8);
            for pl in &s.players {
                w.u8(pl.id);
                w.u8(team_u8(pl.team));
                w.i16(q_pos(pl.pos.x));
                w.i16(q_pos(pl.pos.y));
                w.i16(q_pos(pl.pos.z));
                w.i16(q_vel(pl.vel.x));
                w.i16(q_vel(pl.vel.y));
                w.i16(q_vel(pl.vel.z));
                w.i16(q_ang(pl.yaw));
                w.i16(q_ang(pl.pitch));
                let mut flags = 0u8;
                if pl.alive {
                    flags |= 1;
                }
                if pl.ducking {
                    flags |= 2;
                }
                if pl.on_ground {
                    flags |= 4;
                }
                if pl.helmet {
                    flags |= 8;
                }
                if pl.kit {
                    flags |= 16;
                }
                if pl.has_bomb {
                    flags |= 32;
                }
                w.u8(flags);
                w.i16(pl.health.clamp(0, 3000) as i16);
                w.i16(pl.armor.clamp(0, 3000) as i16);
                w.u16(pl.money.min(65000) as u16);
                w.u8(pl.active_slot);
                w.u8(weapon_u8(pl.weapon_id));
                w.u16(pl.mag);
                w.u16(pl.reserve);
                w.u16(pl.kills.min(65000) as u16);
                w.u16(pl.deaths.min(65000) as u16);
                w.u16(pl.blind_ticks.min(65000) as u16);
                w.u8((pl.plant_progress.clamp(0.0, 4.0) * 64.0) as u8);
                w.u8((pl.defuse_progress.clamp(0.0, 12.0) * 21.0) as u8);
                w.u8(pl.zoom);
            }
            w.u8(s.grenades.len() as u8);
            for g in &s.grenades {
                w.u16(g.entity_id.min(65000) as u16);
                w.u8(nade_u8(g.kind));
                w.u8(g.owner);
                w.i16(q_pos(g.pos.x));
                w.i16(q_pos(g.pos.y));
                w.i16(q_pos(g.pos.z));
                w.i16(q_vel(g.vel.x));
                w.i16(q_vel(g.vel.y));
                w.i16(q_vel(g.vel.z));
            }
            w.u8(s.smokes.len() as u8);
            for sm in &s.smokes {
                w.i16(q_pos(sm.pos.x));
                w.i16(q_pos(sm.pos.y));
                w.i16(q_pos(sm.pos.z));
                w.u16(sm.ticks_left.min(65000) as u16);
            }
            w.u8(s.events.len() as u8);
            for (i, e) in s.events.iter().enumerate() {
                w.u64(s.event_ticks.get(i).copied().unwrap_or(s.tick));
                event_encode(e, &mut w);
            }
        }
        ServerPacket::Reliable { acks, msgs } => {
            w.u8(PACKET_RELIABLE);
            encode_acks(acks, &mut w);
            w.u8(msgs.len() as u8);
            for (seq, m) in msgs {
                w.u32(*seq);
                match m {
                    ServerRelMsg::Roster { players } => {
                        w.u8(0);
                        w.u8(players.len() as u8);
                        for (id, team, name) in players {
                            w.u8(*id);
                            w.u8(*team);
                            w.string(name);
                        }
                    }
                    ServerRelMsg::Chat { pid, text, team_only } => {
                        w.u8(1);
                        w.u8(*pid);
                        w.string(text);
                        w.u8(*team_only as u8);
                    }
                    ServerRelMsg::Notice { text } => {
                        w.u8(2);
                        w.string(text);
                    }
                }
            }
        }
        ServerPacket::Pong { client_time_ms, server_tick } => {
            w.u8(PACKET_PONG);
            w.u32(*client_time_ms);
            w.u64(*server_tick);
        }
        ServerPacket::Ping { t_ms } => {
            w.u8(PACKET_SERVER_PING);
            w.u32(*t_ms);
        }
        ServerPacket::Kick { reason } => {
            w.u8(PACKET_KICK);
            w.string(reason);
        }
    }
    w.buf
}

pub fn decode_server_packet(buf: &[u8]) -> Result<ServerPacket, String> {
    let mut r = Reader::new(buf);
    Ok(match r.u8()? {
        PACKET_WELCOME => ServerPacket::Welcome {
            player_id: r.u8()?,
            tick: r.u64()?,
            tick_rate: r.u16()?,
            map_name: r.string()?,
        },
        PACKET_SNAPSHOT => {
            let seq = r.u32()?;
            let acks = decode_acks(&mut r)?;
            let tick = r.u64()?;
            let ack_tick = r.u64()?;
            let client_echo_ms = r.u32()?;
            let my_id = r.u8()?;
            let phase = phase_from_u8(r.u8()?);
            let round_num = r.u8()?;
            let score_t = r.u8()?;
            let score_ct = r.u8()?;
            let phase_ticks_left = r.u32()?;
            let bomb = match r.u8()? {
                0 => BombState::Carried,
                1 => BombState::Dropped {
                    pos: Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?)),
                },
                2 => {
                    let pos = Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?));
                    let left = r.u32()?;
                    BombState::Planted { pos, explode_tick: tick + left as u64, planted_by: 0 }
                }
                _ => BombState::Defused {
                    pos: Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?)),
                },
            };
            let n = r.u8()? as usize;
            let mut players = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                let id = r.u8()?;
                let team = team_from_u8(r.u8()?);
                let pos = Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?));
                let vel = Vec3::new(q_vel_de(r.i16()?), q_vel_de(r.i16()?), q_vel_de(r.i16()?));
                let yaw = q_ang_de(r.i16()?);
                let pitch = q_ang_de(r.i16()?);
                let flags = r.u8()?;
                let health = r.i16()? as i32;
                let armor = r.i16()? as i32;
                let money = r.u16()? as u32;
                let active_slot = r.u8()?;
                let weapon_id = weapon_from_u8(r.u8()?);
                let mag = r.u16()?;
                let reserve = r.u16()?;
                let kills = r.u16()? as u32;
                let deaths = r.u16()? as u32;
                let blind_ticks = r.u16()? as u32;
                let plant_progress = r.u8()? as f32 / 64.0;
                let defuse_progress = r.u8()? as f32 / 21.0;
                let zoom = r.u8()?;
                players.push(NetPlayer {
                    id,
                    team,
                    pos,
                    vel,
                    yaw,
                    pitch,
                    alive: flags & 1 != 0,
                    ducking: flags & 2 != 0,
                    on_ground: flags & 4 != 0,
                    helmet: flags & 8 != 0,
                    kit: flags & 16 != 0,
                    has_bomb: flags & 32 != 0,
                    health,
                    armor,
                    money,
                    active_slot,
                    weapon_id,
                    mag,
                    reserve,
                    kills,
                    deaths,
                    blind_ticks,
                    plant_progress,
                    defuse_progress,
                    zoom,
                });
            }
            let n = r.u8()? as usize;
            let mut grenades = Vec::with_capacity(n.min(32));
            for _ in 0..n {
                let entity_id = r.u16()? as u32;
                let kind = nade_from_u8(r.u8()?);
                let owner = r.u8()?;
                let pos = Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?));
                let vel = Vec3::new(q_vel_de(r.i16()?), q_vel_de(r.i16()?), q_vel_de(r.i16()?));
                grenades.push(NetGrenade { entity_id, kind, owner, pos, vel });
            }
            let n = r.u8()? as usize;
            let mut smokes = Vec::with_capacity(n.min(16));
            for _ in 0..n {
                let pos = Vec3::new(q_pos_de(r.i16()?), q_pos_de(r.i16()?), q_pos_de(r.i16()?));
                let ticks_left = r.u16()? as u32;
                smokes.push(NetSmoke { pos, ticks_left });
            }
            let n = r.u8()? as usize;
            let mut events = Vec::with_capacity(n.min(64));
            let mut event_ticks = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                event_ticks.push(r.u64()?);
                events.push(event_decode(&mut r)?);
            }
            ServerPacket::Snapshot(Box::new(Snapshot {
                seq,
                acks,
                tick,
                ack_tick,
                client_echo_ms,
                my_id,
                phase,
                round_num,
                score_t,
                score_ct,
                phase_ticks_left,
                bomb,
                players,
                grenades,
                smokes,
                events,
                event_ticks,
            }))
        }
        PACKET_RELIABLE => {
            let acks = decode_acks(&mut r)?;
            let n = r.u8()? as usize;
            let mut msgs = Vec::with_capacity(n.min(16));
            for _ in 0..n {
                let seq = r.u32()?;
                msgs.push((seq, match r.u8()? {
                    0 => {
                        let cnt = r.u8()? as usize;
                        let mut players = Vec::with_capacity(cnt.min(64));
                        for _ in 0..cnt {
                            let id = r.u8()?;
                            let team = r.u8()?;
                            let name = r.string()?;
                            players.push((id, team, name));
                        }
                        ServerRelMsg::Roster { players }
                    }
                    1 => ServerRelMsg::Chat {
                        pid: r.u8()?,
                        text: r.string()?,
                        team_only: r.u8()? != 0,
                    },
                    2 => ServerRelMsg::Notice { text: r.string()? },
                    _ => return Err("bad rel msg".into()),
                }));
            }
            ServerPacket::Reliable { acks, msgs }
        }
        PACKET_PONG => ServerPacket::Pong { client_time_ms: r.u32()?, server_tick: r.u64()? },
        PACKET_SERVER_PING => ServerPacket::Ping { t_ms: r.u32()? },
        PACKET_KICK => ServerPacket::Kick { reason: r.string()? },
        _ => return Err("bad packet".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_roundtrip() {
        let cmd = PlayerCmd {
            tick: 12345,
            buttons: 0b101,
            yaw: -123.456,
            pitch: 33.3,
            events: vec![CmdEvent::Shoot { frac: 0.42 }, CmdEvent::Buy { item: BuyItem::Ak47 }],
        };
        let mut w = Writer::new(64);
        encode_cmd(&cmd, &mut w);
        let got = decode_cmd(&mut Reader::new(&w.buf)).unwrap();
        assert_eq!(got.tick, 12345);
        assert_eq!(got.buttons, 0b101);
        assert!((got.yaw - cmd.yaw).abs() < 0.02);
        assert_eq!(got.events.len(), 2);
        assert!(matches!(got.events[0], CmdEvent::Shoot { frac } if (frac - 0.42).abs() < 0.01));
        assert!(matches!(got.events[1], CmdEvent::Buy { item: BuyItem::Ak47 }));
    }

    #[test]
    fn packet_roundtrip() {
        let snap = Snapshot {
            seq: 7,
            acks: ReliableAcks { ack: 5, mask: 0b110 },
            tick: 999,
            ack_tick: 998,
            client_echo_ms: 42,
            my_id: 3,
            phase: Phase::Live,
            round_num: 5,
            score_t: 2,
            score_ct: 3,
            phase_ticks_left: 1234,
            bomb: BombState::Planted { pos: Vec3::ONE * 100.0, explode_tick: 1500, planted_by: 3 },
            players: vec![NetPlayer {
                id: 3,
                team: Some(Team::CT),
                pos: Vec3::new(10.125, 0.0, -5.5),
                vel: Vec3::NEG_Z * 250.0,
                yaw: 90.0,
                pitch: -10.0,
                alive: true,
                ducking: false,
                on_ground: true,
                helmet: true,
                kit: false,
                has_bomb: false,
                health: 87,
                armor: 50,
                money: 4250,
                active_slot: 1,
                weapon_id: WeaponId::M4a1s,
                mag: 21,
                reserve: 100,
                kills: 3,
                deaths: 1,
                blind_ticks: 0,
                plant_progress: 0.0,
                defuse_progress: 0.0,
                zoom: 0,
            }],
            grenades: vec![],
            smokes: vec![NetSmoke { pos: Vec3::ZERO, ticks_left: 1000 }],
            events: vec![
                GameEvent::ShotFired { pid: 3, weapon: WeaponId::M4a1s, origin: Vec3::ONE, dir: Vec3::X },
                GameEvent::RoundEnd { winner: Some(Team::T), reason: WinReason::BombExploded },
            ],
            event_ticks: vec![998, 999],
        };
        let pkt = ServerPacket::Snapshot(Box::new(snap));
        let bytes = encode_server_packet(&pkt);
        assert!(bytes.len() < 1200, "snapshot too big: {}", bytes.len());
        match decode_server_packet(&bytes).unwrap() {
            ServerPacket::Snapshot(s) => {
                assert_eq!(s.tick, 999);
                assert_eq!(s.players.len(), 1);
                assert!((s.players[0].pos.x - 10.125).abs() < 0.13);
                assert_eq!(s.players[0].weapon_id, WeaponId::M4a1s);
                assert_eq!(s.events.len(), 2);
                assert_eq!(s.event_ticks, vec![998, 999]);
                assert!(matches!(s.bomb, BombState::Planted { .. }));
            }
            _ => panic!("wrong packet"),
        }
    }

    #[test]
    fn server_ping_client_pong_roundtrip() {
        let pkt = encode_server_packet(&ServerPacket::Ping { t_ms: 42 });
        match decode_server_packet(&pkt).unwrap() {
            ServerPacket::Ping { t_ms } => assert_eq!(t_ms, 42),
            _ => panic!("wrong packet"),
        }
        let pkt = encode_client_packet(&ClientPacket::Pong { t_ms: 42 });
        match decode_client_packet(&pkt).unwrap() {
            ClientPacket::Pong { t_ms } => assert_eq!(t_ms, 42),
            _ => panic!("wrong packet"),
        }
    }
}
