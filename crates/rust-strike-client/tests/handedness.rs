//! THE critical input invariant: the camera, WASD and strafing must share ONE
//! yaw convention. `angle_vectors` is the single source of truth (the camera
//! looks along it, bullets fly along it); `forward_flat`/`right_vector` (WASD)
//! must agree with it at EVERY yaw, and the rendered screen-right (Bevy
//! `look_to` local +X) must equal the movement right vector.

use bevy::math::Vec3;
use bevy::prelude::Transform;
use rust_strike_core::math::{angle_vectors, forward_flat, right_vector};

#[test]
fn view_and_movement_share_one_convention() {
    for yaw in [-180.0f32, -135.0, -90.0, -30.0, 0.0, 45.0, 90.0, 137.0, 180.0] {
        let view = angle_vectors(0.0, yaw);
        let move_fwd = forward_flat(yaw);
        assert!(
            view.distance(move_fwd) < 1e-5,
            "yaw={yaw}: camera looks {view:?} but W pushes {move_fwd:?}"
        );
    }
}

#[test]
fn screen_right_matches_movement_right() {
    for yaw in [-180.0f32, -90.0, -30.0, 0.0, 45.0, 90.0, 180.0] {
        let view = angle_vectors(0.0, yaw);
        let mut tf = Transform::IDENTITY;
        tf.look_to(view, Vec3::Y);
        let screen_right = tf.rotation * Vec3::X;
        let move_right = right_vector(yaw);
        assert!(
            screen_right.distance(move_right) < 1e-4,
            "yaw={yaw}: screen right {screen_right:?} but D pushes {move_right:?}"
        );
    }
}

#[test]
fn right_vector_is_forward_cross_up() {
    for yaw in [-135.0f32, -30.0, 0.0, 17.0, 90.0, 200.0] {
        let f = forward_flat(yaw);
        let r = right_vector(yaw);
        let expect = f.cross(Vec3::Y);
        assert!(r.distance(expect) < 1e-5, "yaw={yaw}: {r:?} vs {expect:?}");
    }
}

#[test]
fn mouse_right_turns_right() {
    // increasing yaw must rotate the view from +X toward +Z (right turn)
    let a = angle_vectors(0.0, 0.0);
    let b = angle_vectors(0.0, 10.0);
    // right vector at yaw 0 is +Z; the view should gain +Z when yaw grows
    assert!(b.z > a.z && (b.x - a.x).abs() < 0.2);
}
