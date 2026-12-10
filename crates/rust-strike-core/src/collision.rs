//! Swept-AABB collision in the spirit of Source's `TracePlayerBBox`:
//! multi-plane clipping, step-up movement, ray casts for bullets/LOS.

use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trace {
    pub hit: bool,
    /// Fraction of delta travelled before the hit (0..=1).
    pub frac: f32,
    pub end: Vec3,
    pub normal: Vec3,
}

impl Trace {
    pub fn miss(end: Vec3) -> Self {
        Trace { hit: false, frac: 1.0, end, normal: Vec3::ZERO }
    }
}

/// Sweep an axis-aligned box (`mins`/`maxs` are offsets from `start`) along
/// `delta` against a list of solid AABBs. Returns the first hit.
///
/// Tolerance: at map-scale coordinates (~4000 u) an f32 ulp is ~0.0005, so a
/// box placed `1e-4` outside a surface can round to "just inside" on the next
/// sweep. Without the negative-entry tolerance below the brush would be
/// skipped and the player would pass through walls. `ENTER_EPS` must stay
/// well above the ulp but far below one tick of movement.
pub const ENTER_EPS: f32 = 0.05;

pub fn sweep_box(
    solids: &[crate::map::Brush],
    start: Vec3,
    mins: Vec3,
    maxs: Vec3,
    delta: Vec3,
) -> (Trace, Option<usize>) {
    let mut best_frac = f32::INFINITY;
    let mut best_normal = Vec3::ZERO;
    let mut best_idx: Option<usize> = None;
    let size = maxs - mins;

    for (i, b) in solids.iter().enumerate() {
        // Minkowski-expand the brush by the box size; sweep the box min-corner.
        let emin = b.min - size;
        let emax = b.max;
        let p0 = start + mins;

        // Anti wall-clip: if the hull already (numerically) overlaps this
        // brush — an f32 ulp at map-scale coordinates can place a box resting
        // on a surface "just inside" it — block the move only when it would
        // GROW the overlap. Sliding along the surface or moving out of it
        // stays allowed, so steps and wall-slide keep working.
        {
            let ov_now = Vec3::new(
                (start.x + maxs.x).min(b.max.x) - (start.x + mins.x).max(b.min.x),
                (start.y + maxs.y).min(b.max.y) - (start.y + mins.y).max(b.min.y),
                (start.z + maxs.z).min(b.max.z) - (start.z + mins.z).max(b.min.z),
            );
            let touching = ov_now.x > -ENTER_EPS && ov_now.y > -ENTER_EPS && ov_now.z > -ENTER_EPS;
            if touching {
                let end = start + delta;
                let ov_end = Vec3::new(
                    (end.x + maxs.x).min(b.max.x) - (end.x + mins.x).max(b.min.x),
                    (end.y + maxs.y).min(b.max.y) - (end.y + mins.y).max(b.min.y),
                    (end.z + maxs.z).min(b.max.z) - (end.z + mins.z).max(b.min.z),
                );
                let grows = (ov_end.x > ov_now.x + 1e-4 && ov_end.x > 0.0)
                    || (ov_end.y > ov_now.y + 1e-4 && ov_end.y > 0.0)
                    || (ov_end.z > ov_now.z + 1e-4 && ov_end.z > 0.0);
                if grows && best_frac > 0.0 {
                    // Normal opposing the dominant movement axis (so sliding works).
                    let mut axis = 0usize;
                    let mut best_d = 0.0f32;
                    for a in 0..3 {
                        if delta[a].abs() > best_d {
                            best_d = delta[a].abs();
                            axis = a;
                        }
                    }
                    let mut n = Vec3::ZERO;
                    n[axis] = if delta[axis] > 0.0 { -1.0 } else { 1.0 };
                    best_frac = 0.0;
                    best_normal = n;
                    best_idx = Some(i);
                }
                // Whether blocked or not, the slab sweep below is meaningless
                // for an overlapping brush.
                continue;
            }
        }

        let mut t_enter = 0.0f32;
        let mut t_exit = 1.0f32;
        let mut axis = -1i32;
        let mut sign = 1.0f32;
        let mut ok = true;
        for a in 0..3 {
            let d = delta[a];
            let lo = emin[a] - p0[a];
            let hi = emax[a] - p0[a];
            if d.abs() < 1e-8 {
                if lo > 0.0 || hi < 0.0 {
                    ok = false;
                    break;
                }
            } else {
                let mut t1 = lo / d;
                let mut t2 = hi / d;
                let mut s = -1.0; // entering from positive side if d > 0
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                    s = 1.0;
                }
                if t1 > t_enter {
                    t_enter = t1;
                    axis = a as i32;
                    sign = s;
                }
                t_exit = t_exit.min(t2);
                if t_enter > t_exit {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || axis < 0 {
            continue;
        }
        // Started (numerically) inside this brush: treat as an immediate hit
        // instead of skipping it — this is what stops wall-clipping.
        if t_enter < -ENTER_EPS || t_enter > 1.0 {
            continue;
        }
        if t_enter < best_frac {
            best_frac = t_enter.max(0.0);
            let mut n = Vec3::ZERO;
            n[axis as usize] = sign;
            best_normal = n;
            best_idx = Some(i);
        }
    }

    if let Some(idx) = best_idx {
        let frac = (best_frac - 1e-4).max(0.0);
        let end = start + delta * frac;
        return (Trace { hit: true, frac, end, normal: best_normal }, Some(idx));
    }
    (Trace::miss(start + delta), None)
}

/// Cast a ray against solids; returns nearest hit (absolute distance, normal, index).
pub fn ray_cast(
    solids: &[crate::map::Brush],
    origin: Vec3,
    dir: Vec3,
    len: f32,
) -> Option<(f32, Vec3, usize)> {
    let mut best: Option<(f32, Vec3, usize)> = None;
    for (i, b) in solids.iter().enumerate() {
        let mut t_enter = 0.0f32;
        let mut t_exit = len;
        let mut axis = -1i32;
        let mut sign = 1.0f32;
        let mut ok = true;
        for a in 0..3 {
            let d = dir[a];
            let o = origin[a];
            if d.abs() < 1e-8 {
                if o < b.min[a] || o > b.max[a] {
                    ok = false;
                    break;
                }
            } else {
                let mut t1 = (b.min[a] - o) / d;
                let mut t2 = (b.max[a] - o) / d;
                let mut s = -1.0f32; // entering through the min face
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                    s = 1.0;
                }
                if t1 > t_enter {
                    t_enter = t1;
                    axis = a as i32;
                    sign = s;
                }
                if t2 < t_exit {
                    t_exit = t2;
                }
                if t_enter > t_exit {
                    ok = false;
                    break;
                }
            }
        }
        if ok && axis >= 0 && t_enter >= 0.0 && t_enter <= len {
            if best.map_or(true, |(bt, _, _)| t_enter < bt) {
                let mut n = Vec3::ZERO;
                n[axis as usize] = sign;
                best = Some((t_enter, n, i));
            }
        }
    }
    best
}

/// Cast a ray with a maximum distance filter.
pub fn ray_cast_max(
    solids: &[crate::map::Brush],
    origin: Vec3,
    dir: Vec3,
    len: f32,
    max: f32,
) -> Option<(f32, Vec3, usize)> {
    ray_cast(solids, origin, dir, len).filter(|(t, _, _)| *t <= max)
}

/// Every brush the ray crosses, nearest first: `(enter_t, exit_t, normal, idx)`.
/// Used by bullet penetration to walk walls along the shot line.
pub fn ray_cast_all(
    solids: &[crate::map::Brush],
    origin: Vec3,
    dir: Vec3,
    len: f32,
) -> Vec<(f32, f32, Vec3, usize)> {
    let mut hits = Vec::new();
    for (i, b) in solids.iter().enumerate() {
        let mut t_enter = 0.0f32;
        let mut t_exit = len;
        let mut axis = -1i32;
        let mut sign = 1.0f32;
        let mut ok = true;
        for a in 0..3 {
            let d = dir[a];
            let o = origin[a];
            if d.abs() < 1e-8 {
                if o < b.min[a] || o > b.max[a] {
                    ok = false;
                    break;
                }
            } else {
                let mut t1 = (b.min[a] - o) / d;
                let mut t2 = (b.max[a] - o) / d;
                let mut s = -1.0f32;
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                    s = 1.0;
                }
                if t1 > t_enter {
                    t_enter = t1;
                    axis = a as i32;
                    sign = s;
                }
                if t2 < t_exit {
                    t_exit = t2;
                }
                if t_enter > t_exit {
                    ok = false;
                    break;
                }
            }
        }
        if ok && axis >= 0 && t_enter >= 0.0 && t_enter <= len {
            let mut n = Vec3::ZERO;
            n[axis as usize] = sign;
            hits.push((t_enter, t_exit, n, i));
        }
    }
    hits.sort_by(|a, c| a.0.total_cmp(&c.0));
    hits
}

/// Whether the segment a→b is blocked by world geometry.
pub fn segment_blocked(solids: &[crate::map::Brush], a: Vec3, b: Vec3) -> bool {
    let d = b - a;
    let len = d.length();
    if len < 1e-4 {
        return false;
    }
    ray_cast(solids, a, d / len, len).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Brush, BrushKind};

    fn wall(min: [f32; 3], max: [f32; 3]) -> Brush {
        Brush { min: min.into(), max: max.into(), kind: BrushKind::Wall }
    }

    #[test]
    fn sweep_hits_front_face() {
        let solids = vec![wall([100.0, -100.0, 0.0], [132.0, 100.0, 160.0])];
        let (t, _) = sweep_box(&solids, Vec3::ZERO, Vec3::splat(-16.0), Vec3::splat(16.0), Vec3::new(200.0, 0.0, 0.0));
        assert!(t.hit);
        assert!((t.frac - (84.0 / 200.0)).abs() < 0.01, "frac={}", t.frac);
        assert!((t.normal.x + 1.0).abs() < 1e-5);
    }

    #[test]
    fn sweep_down_hits_floor() {
        let floor = Brush { min: Vec3::new(-1000.0, -64.0, -1000.0), max: Vec3::new(1000.0, 0.0, 1000.0), kind: BrushKind::Floor };
        let solids = vec![floor];
        let (t, _) = sweep_box(&solids, Vec3::new(0.0, 3.1, 0.0), Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 72.0, 16.0), Vec3::new(0.0, -3.1, 0.0));
        assert!(t.hit, "must hit floor falling");
        assert!(t.frac < 1.0, "frac={}", t.frac);
        assert!(t.end.y >= -0.01, "end={}", t.end.y);
    }

    #[test]
    fn resting_on_surface_blocks_movement() {
        // Box resting EXACTLY on the floor (after the epsilon placement) must
        // not fall through on the next sweep — the ulp-inside case.
        let floor = Brush { min: Vec3::new(-1000.0, -64.0, -1000.0), max: Vec3::new(1000.0, 0.0, 1000.0), kind: BrushKind::Floor };
        let solids = vec![floor];
        let start = Vec3::new(0.0, 0.0, 0.0); // feet exactly at floor level
        // simulate many 1-unit falls: every sweep must hit
        for _ in 0..100 {
            let (t, _) = sweep_box(&solids, start, Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 72.0, 16.0), Vec3::new(0.0, -1.0, 0.0));
            assert!(t.hit, "floor must block");
        }
    }

    #[test]
    fn box_at_wall_edge_cannot_clip_through() {
        // Player pressed against a wall: repeated pushes into the wall must
        // never place the hull past the wall face.
        let wall = Brush { min: Vec3::new(100.0, -100.0, 0.0), max: Vec3::new(132.0, 100.0, 256.0), kind: BrushKind::Wall };
        let solids = vec![wall];
        let mut pos = Vec3::new(0.0, 0.0, 0.0);
        let mins = Vec3::new(-16.0, 0.0, -16.0);
        let maxs = Vec3::new(16.0, 72.0, 16.0);
        for _ in 0..500 {
            let (t, _) = sweep_box(&solids, pos, mins, maxs, Vec3::new(2.0, 0.0, 0.0));
            pos = t.end;
        }
        assert!(pos.x + 16.0 <= 100.0 + 0.01, "clipped into wall: x={}", pos.x);
    }

    #[test]
    fn sliding_out_of_overlapping_start_is_allowed() {
        // Deep overlap start moving away: axis==-1 case must not hang the sweep.
        let wall = Brush { min: Vec3::new(100.0, -100.0, 0.0), max: Vec3::new(132.0, 100.0, 256.0), kind: BrushKind::Wall };
        let solids = vec![wall];
        // hull entirely to the left, moving right and slightly out along z
        let (t, _) = sweep_box(&solids, Vec3::new(84.0, 0.0, -40.0), Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 72.0, 16.0), Vec3::new(0.0, 0.0, -10.0));
        let _ = t; // must not panic / must terminate
    }

    #[test]
    fn sweep_miss() {
        let solids = vec![wall([100.0, -100.0, 0.0], [132.0, 100.0, 160.0])];
        let (t, _) = sweep_box(&solids, Vec3::ZERO, Vec3::splat(-16.0), Vec3::splat(16.0), Vec3::new(0.0, 0.0, -50.0));
        assert!(!t.hit);
    }

    #[test]
    fn ray_hits() {
        let solids = vec![wall([100.0, -100.0, 0.0], [132.0, 100.0, 160.0])];
        let hit = ray_cast(&solids, Vec3::new(0.0, 32.0, 32.0), Vec3::X, 500.0);
        assert!(hit.is_some());
        let (t, n, _) = hit.unwrap();
        assert!((t - 100.0).abs() < 0.01);
        assert!((n.x + 1.0).abs() < 1e-5);
    }
}
