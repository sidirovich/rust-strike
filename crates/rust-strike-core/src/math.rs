//! Angle math. Source convention: yaw 0 = +X? No — Source yaw 0 faces +X is
//! not used here; we use the common FPS convention matching Source:
//! forward = (cos(yaw), 0, -sin(yaw))? Source: forward.x = cos(pitch)*cos(yaw),
//! forward.y = sin(pitch), forward.z = cos(pitch)*sin(yaw), with yaw
//! counter-clockwise seen from above and -Z not involved. We adopt Source's
//! formulas verbatim so sensitivity/aim math matches CS2 exactly.

use glam::{Vec3, Vec3Swizzles};

/// Forward vector from (pitch, yaw) in degrees — THE one yaw convention of
/// the project. pitch positive = looking up; increasing yaw turns RIGHT
/// (+X -> +Z). Movement (`forward_flat`), hitboxes, bullets and the camera
/// all derive from this function.
pub fn angle_vectors(pitch: f32, yaw: f32) -> Vec3 {
    let (p, y) = (pitch.to_radians(), yaw.to_radians());
    let cp = p.cos();
    Vec3::new(cp * y.cos(), p.sin(), cp * y.sin())
}

/// Inverse of [`angle_vectors`].
pub fn vector_angles(dir: Vec3) -> (f32, f32) {
    let (mut pitch, mut yaw) = (0.0f32, 0.0f32);
    if dir.y != 0.0 {
        pitch = (-dir.y.atan2(dir.xz().length())).to_degrees() * -1.0;
    }
    if dir.x != 0.0 || dir.z != 0.0 {
        yaw = dir.z.atan2(dir.x).to_degrees();
    }
    (pitch, yaw)
}

/// Yaw-only right vector: right = forward × up, defined consistently with
/// [`angle_vectors`] — with yaw 0 (facing +X), right points to +Z, and
/// increasing yaw turns the view to the RIGHT (from +X toward +Z).
pub fn right_vector(yaw: f32) -> Vec3 {
    let y = yaw.to_radians();
    Vec3::new(-y.sin(), 0.0, y.cos())
}

pub fn forward_flat(yaw: f32) -> Vec3 {
    let y = yaw.to_radians();
    Vec3::new(y.cos(), 0.0, y.sin())
}

/// Normalize angle into [-180, 180).
pub fn normalize_angle(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a > 180.0 {
        a -= 360.0;
    }
    if a <= -180.0 {
        a += 360.0;
    }
    a
}

pub fn clamp_pitch(p: f32) -> f32 {
    p.clamp(-89.0, 89.0)
}

/// Deterministic hash-based pseudo random in [0, 1). Used for recoil/spread so
/// client prediction reproduces the server exactly.
pub fn rand01(seed: u64) -> f32 {
    let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15).wrapping_add(0xBF58476D1CE4E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58476D1CE4E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D049BB133111EB);
    x ^= x >> 31;
    ((x >> 11) as f64 / (1u64 << 53) as f64) as f32
}

/// Approximate standard normal from two uniforms.
pub fn rand_normal(seed: u64) -> f32 {
    let u1 = rand01(seed).max(1e-6);
    let u2 = rand01(seed.wrapping_add(0x1234_5678_9ABC_DEF0));
    (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_roundtrip() {
        let v = angle_vectors(10.0, 45.0);
        let (p, y) = vector_angles(v);
        assert!((p - 10.0).abs() < 0.01, "pitch {p}");
        assert!((normalize_angle(y - 45.0)).abs() < 0.01, "yaw {y}");
    }

    #[test]
    fn yaw0_forward_is_plus_x() {
        let f = angle_vectors(0.0, 0.0);
        assert!((f.x - 1.0).abs() < 1e-5 && f.z.abs() < 1e-5 && f.y.abs() < 1e-5);
    }

    #[test]
    fn rand_deterministic() {
        assert_eq!(rand01(42), rand01(42));
        assert!(rand01(1) >= 0.0 && rand01(1) < 1.0);
    }
}
