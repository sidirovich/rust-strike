//! Grenade projectiles (HE / flash / smoke) and smoke clouds.

use crate::consts::*;
use crate::events::GameEvent;
use crate::map::Map;
use crate::math::rand01;
use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NadeKind {
    He,
    Flash,
    Smoke,
}

#[derive(Debug, Clone)]
pub struct Grenade {
    pub entity_id: u32,
    pub owner: u8,
    pub kind: NadeKind,
    pub pos: Vec3,
    pub vel: Vec3,
    pub fuse_ticks: u32,
    pub resting: bool,
}

#[derive(Debug, Clone)]
pub struct SmokeCloud {
    pub pos: Vec3,
    pub spawn_tick: u64,
    pub expire_tick: u64,
}

impl Grenade {
    pub fn new(entity_id: u32, owner: u8, kind: NadeKind, pos: Vec3, vel: Vec3, tick_rate: f32) -> Grenade {
        let fuse = match kind {
            NadeKind::He => HE_FUSE_SECS,
            NadeKind::Flash => FLASH_FUSE_SECS,
            NadeKind::Smoke => 5.0, // smokes detonate on rest or after max flight
        };
        Grenade {
            entity_id,
            owner,
            kind,
            pos,
            vel,
            fuse_ticks: (fuse * tick_rate) as u32,
            resting: false,
        }
    }

    /// One tick of physics. Returns events (bounce).
    pub fn step(&mut self, map: &Map, dt: f32) -> Option<GameEvent> {
        if self.fuse_ticks > 0 {
            self.fuse_ticks -= 1;
        }
        if self.resting {
            return None;
        }
        self.vel.y -= GRAVITY * dt;
        let half = Vec3::splat(GRENADE_RADIUS);
        let (trace, _) = crate::collision::sweep_box(map.solids(), self.pos, -half, half, self.vel * dt);
        self.pos = trace.end;
        if trace.hit {
            let n = trace.normal;
            let vn = self.vel.dot(n);
            let vt = self.vel - n * vn;
            self.vel = vt * (1.0 - GRENADE_FRICTION) - n * (vn * GRENADE_BOUNCE);
            if self.vel.length() < GRENADE_REST_SPEED && n.y > 0.7 {
                self.vel = Vec3::ZERO;
                self.resting = true;
            }
            return Some(GameEvent::GrenadeBounced { pos: self.pos });
        }
        None
    }
}

/// LOS between two points blocked by an active (bloomed) smoke cloud.
pub fn smoke_blocks(smokes: &[SmokeCloud], tick: u64, a: Vec3, b: Vec3) -> bool {
    for s in smokes {
        if tick < s.spawn_tick + (SMOKE_BLOOM_SECS * 128.0) as u64 || tick >= s.expire_tick {
            continue;
        }
        let c = s.pos + Vec3::new(0.0, SMOKE_RADIUS * 0.55, 0.0);
        if segment_sphere(a, b, c, SMOKE_RADIUS) {
            return true;
        }
    }
    false
}

fn segment_sphere(a: Vec3, b: Vec3, center: Vec3, r: f32) -> bool {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 < 1e-8 {
        return (center - a).length() <= r;
    }
    let t = ((center - a).dot(ab) / len2).clamp(0.0, 1.0);
    let closest = a + ab * t;
    (closest - center).length_squared() <= r * r
}

/// Deterministic jitter helper for client-side smoke rendering.
pub fn smoke_puff_offset(entity: u32, i: u32) -> Vec3 {
    let s = (entity as u64) << 8 | i as u64;
    Vec3::new(
        (rand01(s) - 0.5) * SMOKE_RADIUS * 1.2,
        rand01(s ^ 7) * SMOKE_RADIUS * 1.1,
        (rand01(s ^ 13) - 0.5) * SMOKE_RADIUS * 1.2,
    )
}
