//! Player hitboxes: yaw-oriented boxes (head/chest/stomach/legs) with CS2
//! damage multipliers. Rays are transformed into the player's local frame so
//! boxes stay axis-aligned for the slab test.

use crate::consts;
use crate::map::Team;
use crate::player::PlayerState;
use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitGroup {
    Head,
    Chest,    // includes arms
    Stomach,
    Legs,     // armor never protects legs
}

impl HitGroup {
    pub fn multiplier(self) -> f32 {
        match self {
            HitGroup::Head => consts::HITGROUP_HEAD_MULT,
            HitGroup::Chest => consts::HITGROUP_CHEST_MULT,
            HitGroup::Stomach => consts::HITGROUP_STOMACH_MULT,
            HitGroup::Legs => consts::HITGROUP_LEG_MULT,
        }
    }

    /// CS2 team colors for rendering.
    pub fn team_color(team: Team) -> (f32, f32, f32) {
        match team {
            Team::T => (0.94, 0.72, 0.28),
            Team::CT => (0.35, 0.6, 0.95),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HitBox {
    pub center: Vec3,
    pub half: Vec3,
    pub yaw: f32,
    pub group: HitGroup,
}

impl HitBox {
    /// Ray vs yaw-rotated box. Returns hit distance along `dir` (unit) and the
    /// hit group, or None.
    pub fn ray(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        // world -> local: u along forward, v up, w along right
        let f = crate::math::forward_flat(self.yaw);
        let r = crate::math::right_vector(self.yaw);
        let rel = origin - self.center;
        let lo = Vec3::new(rel.dot(f), rel.y, rel.dot(r));
        let ld = Vec3::new(dir.dot(f), dir.y, dir.dot(r));

        let mut t_enter = 0.0f32;
        let mut t_exit = max_t;
        for a in 0..3 {
            let (half, o, d) = (self.half[a], lo[a], ld[a]);
            if d.abs() < 1e-8 {
                if o.abs() > half {
                    return None;
                }
            } else {
                let (t1, t2) = ((-half - o) / d, (half - o) / d);
                let (t1, t2) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
                t_enter = t_enter.max(t1);
                t_exit = t_exit.min(t2);
                if t_enter > t_exit {
                    return None;
                }
            }
        }
        Some(t_enter.max(0.0))
    }
}

/// Compute the 4 hitboxes for a player (world space).
pub fn hitboxes(p: &PlayerState) -> Vec<HitBox> {
    let d = p.duck_amount;
    let lerp = |a: f32, b: f32| a + (b - a) * d;
    // Standing / ducked vertical spans (relative to feet).
    let head = (lerp(64.0, 46.5), lerp(72.0, 54.0));
    let chest = (lerp(46.0, 35.0), lerp(64.0, 46.5));
    let stomach = (lerp(36.0, 27.0), lerp(46.0, 35.0));
    let legs = (0.0, lerp(36.0, 27.0));

    let half_y = |s: (f32, f32)| (s.0 + s.1) * 0.5;
    let mk = |span: (f32, f32), half: Vec3, group: HitGroup| HitBox {
        center: p.origin + Vec3::new(0.0, half_y(span), 0.0),
        half,
        yaw: p.yaw,
        group,
    };
    vec![
        mk(head, Vec3::new(5.0, (head.1 - head.0) * 0.5, 5.0), HitGroup::Head),
        mk(chest, Vec3::new(13.0, (chest.1 - chest.0) * 0.5, 10.0), HitGroup::Chest),
        mk(stomach, Vec3::new(12.0, (stomach.1 - stomach.0) * 0.5, 9.0), HitGroup::Stomach),
        mk(legs, Vec3::new(11.0, (legs.1 - legs.0) * 0.5, 11.0), HitGroup::Legs),
    ]
}

/// Ray against all of a player's hitboxes; returns (distance, group).
pub fn ray_player(p: &PlayerState, origin: Vec3, dir: Vec3, max_t: f32) -> Option<(f32, HitGroup)> {
    let mut best: Option<(f32, HitGroup)> = None;
    for hb in hitboxes(p) {
        if let Some(t) = hb.ray(origin, dir, max_t) {
            if best.map_or(true, |(bt, _)| t < bt) {
                best = Some((t, hb.group));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player_at(origin: Vec3) -> PlayerState {
        let mut p = PlayerState::new(1, "t".into());
        p.origin = origin;
        p
    }

    #[test]
    fn center_chest_hit() {
        let p = player_at(Vec3::ZERO);
        // shoot at chest height from +x toward -x... yaw0 faces +x; shoot from front.
        let hit = ray_player(&p, Vec3::new(500.0, 55.0, 0.0), Vec3::NEG_X, 1000.0);
        let (t, g) = hit.expect("must hit");
        assert_eq!(g, HitGroup::Chest);
        assert!((t - (500.0 - 13.0)).abs() < 1.5, "t={t}");
    }

    #[test]
    fn head_hit_only_when_high() {
        let p = player_at(Vec3::ZERO);
        let hit = ray_player(&p, Vec3::new(500.0, 68.0, 0.0), Vec3::NEG_X, 1000.0);
        assert_eq!(hit.unwrap().1, HitGroup::Head);
        let miss = ray_player(&p, Vec3::new(500.0, 90.0, 0.0), Vec3::NEG_X, 1000.0);
        assert!(miss.is_none());
    }

    #[test]
    fn yaw_rotated_hit() {
        let mut p = player_at(Vec3::ZERO);
        p.yaw = 90.0; // facing -z
        let hit = ray_player(&p, Vec3::new(0.0, 55.0, -500.0), Vec3::Z, 1000.0);
        assert!(hit.is_some(), "must hit front from -z");
    }

    #[test]
    fn legs_low() {
        let p = player_at(Vec3::ZERO);
        let hit = ray_player(&p, Vec3::new(500.0, 10.0, 0.0), Vec3::NEG_X, 1000.0);
        assert_eq!(hit.unwrap().1, HitGroup::Legs);
    }
}
