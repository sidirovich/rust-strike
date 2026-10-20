//! Game events emitted by the simulation each tick. The server broadcasts
//! them inside snapshots; the client drives killfeed, sound stubs and VFX.

use crate::grenades::NadeKind;
use crate::hitbox::HitGroup;
use crate::map::Team;
use crate::round::WinReason;
use crate::weapons::WeaponId;
use glam::Vec3;

#[derive(Debug, Clone)]
pub enum GameEvent {
    ShotFired { pid: u8, weapon: WeaponId, origin: Vec3, dir: Vec3 },
    BulletImpact { pos: Vec3, normal: Vec3 },
    PlayerHurt { pid: u8, attacker: Option<u8>, dmg: f32, health: i32, hitgroup: HitGroup },
    PlayerDied { pid: u8, attacker: Option<u8>, weapon: WeaponId, headshot: bool },
    Footstep { pid: u8 },
    LandThud { pid: u8 },
    FallDamage { pid: u8, dmg: f32 },
    GrenadeThrown { pid: u8, kind: NadeKind },
    GrenadeBounced { pos: Vec3 },
    GrenadeDetonated { pos: Vec3, kind: NadeKind },
    Blind { pid: u8, secs: f32 },
    BombPlanted { pid: u8, pos: Vec3 },
    BombDefused { pid: u8 },
    BombExploded { pos: Vec3 },
    BombPickedUp { pid: u8 },
    BombDropped { pos: Vec3 },
    RoundStart { round: u32 },
    RoundEnd { winner: Option<Team>, reason: WinReason },
    MatchOver { winner: Option<Team> },
    PlayerSpawned { pid: u8 },
    Chat { pid: u8, text: String, team_only: bool },
}
