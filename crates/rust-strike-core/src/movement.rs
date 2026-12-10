//! Source-style player movement: friction, ground/air acceleration, jump with
//! stamina, ducking, step-up walking, plane-clipped sliding. Matches CS feel:
//! counter-strafing, air-strafing and bunny-hopping all work like in CS2.

use crate::collision::sweep_box;
use crate::consts::*;
use crate::events::GameEvent;
use crate::map::Map;
use crate::math::{clamp_pitch, forward_flat, right_vector};
use crate::player::{btn, PlayerCmd, PlayerState};
use glam::{Vec3, Vec3Swizzles};

/// Simulate one tick of movement for a player. Pure w.r.t. the map;
/// deterministic. May push Footstep / FallDamage events.
pub fn simulate(map: &Map, p: &mut PlayerState, cmd: &PlayerCmd, dt: f32, events: &mut Vec<GameEvent>) {
    p.yaw = cmd.yaw;
    p.pitch = clamp_pitch(cmd.pitch);

    handle_duck(map, p, cmd.buttons, dt);

    // Wish direction from buttons + yaw.
    let b = cmd.buttons;
    let wish_f = (b & btn::FORWARD != 0) as i32 as f32 - (b & btn::BACK != 0) as i32 as f32;
    let wish_r = (b & btn::MOVERIGHT != 0) as i32 as f32 - (b & btn::MOVELEFT != 0) as i32 as f32;
    let mut wishdir = forward_flat(p.yaw) * wish_f + right_vector(p.yaw) * wish_r;
    let mut wishspeed = p.max_speed(b);
    if wishdir.length_squared() > 1e-8 {
        wishspeed *= wishdir.length(); // diagonal moves are slower, like CS
        wishdir = wishdir.normalize();
    } else {
        wishspeed = 0.0;
    }

    let was_on_ground = p.on_ground;

    if p.on_ground {
        apply_friction(p, dt);
        // Jump (with bhop stamina).
        if b & btn::JUMP != 0 {
            let scale = 1.0 - JUMP_STAMINA_PENALTY * p.jump_stamina;
            p.velocity.y = JUMP_VELOCITY * scale;
            p.on_ground = false;
            p.jump_stamina = 1.0;
        }
    }

    // Half gravity before the move (Source integrates in two halves).
    if !p.on_ground {
        p.velocity.y -= GRAVITY * 0.5 * dt;
    }

    if p.on_ground {
        accelerate(p, wishdir, wishspeed, GROUND_ACCEL, dt);
        p.velocity.y = 0.0;
        walk_move(map, p, dt);
        stay_on_ground(map, p);
    } else {
        accelerate(p, wishdir, wishspeed.min(AIR_SPEED_CAP), AIR_ACCEL, dt);
        try_move(map, p, p.velocity * dt);
        categorize_position(map, p, was_on_ground, events);
    }

    // Other half of gravity.
    if !p.on_ground {
        p.velocity.y -= GRAVITY * 0.5 * dt;
    }

    // Jump stamina decay.
    if p.jump_stamina > 0.0 {
        p.jump_stamina = (p.jump_stamina - dt / JUMP_STAMINA_DECAY).max(0.0);
    }

    // Recoil punch recovery (also here so it runs on every moving tick).
    let recovery = (6.0 * dt).min(1.0);
    p.fire.punch_pitch -= p.fire.punch_pitch * recovery;
    p.fire.punch_yaw -= p.fire.punch_yaw * recovery;

    // Footsteps.
    if p.on_ground && !p.ducking && (b & btn::WALK == 0) && p.horizontal_speed() > 150.0 {
        if p.next_footstep_tick <= cmd.tick {
            events.push(GameEvent::Footstep { pid: p.id });
            let interval = (0.42 * p.horizontal_speed() / 250.0).max(0.25);
            p.next_footstep_tick = cmd.tick + (interval / dt) as u64;
        }
    }
}

fn handle_duck(map: &Map, p: &mut PlayerState, buttons: u16, dt: f32) {
    let want = buttons & btn::DUCK != 0;
    if want {
        p.duck_amount = (p.duck_amount + dt / DUCK_TIME).min(1.0);
    } else if p.duck_amount > 0.0 {
        // Require headroom before standing up.
        if headroom_free(map, p) {
            p.duck_amount = (p.duck_amount - dt / DUCK_TIME).max(0.0);
        }
    }
    p.ducking = p.duck_amount > 0.5;
}

fn headroom_free(map: &Map, p: &PlayerState) -> bool {
    let mins = Vec3::new(-HULL_WIDTH * 0.5, 0.0, -HULL_WIDTH * 0.5);
    let maxs = Vec3::new(HULL_WIDTH * 0.5, HULL_STAND_HEIGHT, HULL_WIDTH * 0.5);
    let (t, _) = sweep_box(map.solids(), p.origin, mins, maxs, Vec3::new(0.0, 2.0, 0.0));
    !t.hit
}

fn apply_friction(p: &mut PlayerState, dt: f32) {
    let speed = p.horizontal_speed();
    if speed < 0.1 {
        return;
    }
    let control = speed.max(STOP_SPEED);
    let drop = control * FRICTION * dt;
    let newspeed = (speed - drop).max(0.0);
    if newspeed != speed {
        let scale = newspeed / speed;
        p.velocity.x *= scale;
        p.velocity.z *= scale;
    }
}

fn accelerate(p: &mut PlayerState, wishdir: Vec3, wishspeed: f32, accel: f32, dt: f32) {
    if wishspeed <= 0.0 {
        return;
    }
    let current = p.velocity.x * wishdir.x + p.velocity.z * wishdir.z;
    let addspeed = wishspeed - current;
    if addspeed <= 0.0 {
        return;
    }
    let accelspeed = (accel * dt * wishspeed).min(addspeed);
    p.velocity += wishdir * accelspeed;
}

fn hull_mins_height(p: &PlayerState) -> (Vec3, Vec3, f32) {
    let h = p.hull_height();
    (
        Vec3::new(-HULL_WIDTH * 0.5, 0.0, -HULL_WIDTH * 0.5),
        Vec3::new(HULL_WIDTH * 0.5, h, HULL_WIDTH * 0.5),
        h,
    )
}

/// Multi-bump, plane-clipped move (Source `TryPlayerMove`).
fn try_move(map: &Map, p: &mut PlayerState, delta: Vec3) {
    let (mins, maxs, _) = hull_mins_height(p);
    let solids = map.solids();
    let mut pos = p.origin;
    let mut left = delta;
    let mut planes: Vec<Vec3> = Vec::with_capacity(3);
    for _ in 0..4 {
        if left.length_squared() < 1e-6 {
            break;
        }
        let (trace, _) = sweep_box(solids, pos, mins, maxs, left);
        pos = trace.end;
        if !trace.hit {
            break;
        }
        left *= 1.0 - trace.frac;
        let mut n = trace.normal;
        // Clip against previously accumulated planes, then the new one.
        for pl in planes.iter().chain(std::iter::once(&n)) {
            let d = left.dot(*pl);
            if d < 0.0 {
                left -= *pl * d;
            }
        }
        // Avoid zeroing everything out on valley corners.
        if left.length_squared() < 1e-6 && planes.len() == 2 {
            let cross = planes[0].cross(planes[1]);
            if cross.length_squared() > 1e-6 {
                left = cross.normalize() * delta.length() * 0.01;
            }
        }
        planes.push(n);
        let _ = &mut n;
        if left.length_squared() < 1e-6 {
            break;
        }
    }
    p.origin = pos;
}

/// Ground move with step-up (Source `WalkMove`).
fn walk_move(map: &Map, p: &mut PlayerState, dt: f32) {
    let delta = p.velocity * dt;
    if delta.x == 0.0 && delta.z == 0.0 {
        return;
    }
    let (mins, maxs, height) = hull_mins_height(p);
    let solids = map.solids();
    let start = p.origin;

    // Attempt 1: straight.
    let mut pos_a = start;
    try_move_on(solids, &mut pos_a, mins, maxs, delta);

    // Attempt 2: step up, move, come back down.
    let mut pos_b = start;
    let (up, _) = sweep_box(solids, pos_b, mins, maxs, Vec3::Y * STEP_HEIGHT);
    pos_b = up.end;
    try_move_on(solids, &mut pos_b, mins, maxs, delta);
    let (down, _) = sweep_box(solids, pos_b, mins, maxs, Vec3::Y * -(STEP_HEIGHT + up.frac * STEP_HEIGHT + 2.0));
    pos_b = down.end;
    if !down.hit {
        // nothing below: don't accept the stepped path (we're walking, not falling)
        pos_b = pos_a;
    }

    let prog_a = (pos_a - start).xz().length_squared();
    let prog_b = (pos_b - start).xz().length_squared();
    p.origin = if prog_b > prog_a + 0.01 { pos_b } else { pos_a };
    let _ = height;
}

fn try_move_on(solids: &[crate::map::Brush], pos: &mut Vec3, mins: Vec3, maxs: Vec3, delta: Vec3) {
    let mut left = delta;
    let mut planes: Vec<Vec3> = Vec::with_capacity(3);
    for _ in 0..4 {
        if left.length_squared() < 1e-6 {
            break;
        }
        let (trace, _) = sweep_box(solids, *pos, mins, maxs, left);
        *pos = trace.end;
        if !trace.hit {
            break;
        }
        left *= 1.0 - trace.frac;
        for pl in planes.iter().chain(std::iter::once(&trace.normal)) {
            let d = left.dot(*pl);
            if d < 0.0 {
                left -= *pl * d;
            }
        }
        planes.push(trace.normal);
        if left.length_squared() < 1e-6 {
            break;
        }
    }
}

/// Snap down to the floor if close below (keeps players glued on stairs).
/// Must also CLEAR the ground flag when the probe misses: otherwise walking
/// off a ledge latches `on_ground = true` forever and the player floats at
/// the old height (gravity only runs in the air branch).
fn stay_on_ground(map: &Map, p: &mut PlayerState) {
    let (mins, maxs, _) = hull_mins_height(p);
    let (t, _) = sweep_box(map.solids(), p.origin, mins, maxs, Vec3::Y * -2.0);
    if t.hit {
        p.origin = t.end;
        p.on_ground = true;
    } else {
        p.on_ground = false;
    }
}

/// Probe the floor; handles landing (fall damage, ground state).
fn categorize_position(map: &Map, p: &mut PlayerState, was_on_ground: bool, events: &mut Vec<GameEvent>) {
    let (mins, maxs, _) = hull_mins_height(p);
    let (t, _) = sweep_box(map.solids(), p.origin, mins, maxs, Vec3::Y * -2.0);
    if t.hit && p.velocity.y <= 180.0 {
        let fall_speed = -p.velocity.y;
        p.origin = t.end;
        p.velocity.y = 0.0;
        if !was_on_ground {
            p.jump_stamina = 1.0;
            if fall_speed > 350.0 {
                events.push(GameEvent::LandThud { pid: p.id });
            }
            if fall_speed > FALL_DAMAGE_SPEED {
                let dmg = (fall_speed - FALL_DAMAGE_SPEED) * FALL_DAMAGE_SCALE;
                events.push(GameEvent::FallDamage { pid: p.id, dmg });
            }
        }
        p.on_ground = true;
    } else {
        p.on_ground = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::PlayerCmd;

    fn flat_map() -> Map {
        Map::parse(
            "map t\nbrush floor -1000 -64 -1000 1000 0 1000\nbrush wall 200 -100 0 232 100 256\n",
        )
        .unwrap()
    }

    fn dt() -> f32 {
        TICK_DT
    }

    fn tick_cmd(tick: u64, buttons: u16, yaw: f32) -> PlayerCmd {
        PlayerCmd { tick, buttons, yaw, pitch: 0.0, events: vec![] }
    }

    fn grounded_player() -> PlayerState {
        let mut p = PlayerState::new(0, "p".into());
        p.origin = Vec3::new(0.0, 0.0, 0.0);
        p.on_ground = true;
        p
    }

    #[test]
    fn accelerates_to_run_speed() {
        let map = flat_map();
        let mut p = grounded_player();
        let mut ev = vec![];
        let target = p.max_speed(btn::FORWARD); // default pistol: 240
        for t in 0..200u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, 0.0), dt(), &mut ev);
        }
        assert!((p.velocity.x - target).abs() < 2.0, "speed={}", p.velocity.x);
    }

    #[test]
    fn stops_with_friction() {
        let map = flat_map();
        let mut p = grounded_player();
        p.velocity = Vec3::new(250.0, 0.0, 0.0);
        let mut ev = vec![];
        for t in 0..300u64 {
            simulate(&map, &mut p, &tick_cmd(t, 0, 0.0), dt(), &mut ev);
        }
        assert!(p.horizontal_speed() < 1.0, "speed={}", p.horizontal_speed());
    }

    #[test]
    fn counter_strafe_stops_fast() {
        let map = flat_map();
        let mut p = grounded_player();
        p.velocity = Vec3::new(250.0, 0.0, 0.0);
        let mut ev = vec![];
        // Facing -x while moving +x and pressing forward = counter-strafe.
        let mut min_speed = f32::MAX;
        for t in 0..40u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, 180.0), dt(), &mut ev);
            min_speed = min_speed.min(p.horizontal_speed());
        }
        assert!(min_speed < 30.0, "counter-strafe must kill speed fast, min={min_speed}");
    }

    #[test]
    fn walk_button_slows() {
        let map = flat_map();
        let mut p = grounded_player();
        let mut ev = vec![];
        let target = p.max_speed(btn::FORWARD | btn::WALK);
        for t in 0..300u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD | btn::WALK, 0.0), dt(), &mut ev);
        }
        assert!((p.velocity.x - target).abs() < 2.0, "speed={}", p.velocity.x);
    }

    #[test]
    fn jump_and_gravity() {
        let map = flat_map();
        let mut p = grounded_player();
        let mut ev = vec![];
        simulate(&map, &mut p, &tick_cmd(0, btn::JUMP, 0.0), dt(), &mut ev);
        assert!(!p.on_ground);
        // A full tick of gravity is split half-before/half-after the move.
        assert!((p.velocity.y - (JUMP_VELOCITY - GRAVITY * dt())).abs() < 1.0);
        let mut t = 1;
        while !p.on_ground && t < 400 {
            simulate(&map, &mut p, &tick_cmd(t, 0, 0.0), dt(), &mut ev);
            t += 1;
        }
        assert!(p.on_ground, "must land");
        assert!(p.origin.y.abs() < 0.5, "landed at y={}", p.origin.y);
    }

    #[test]
    fn air_strafe_gains_speed() {
        let map = flat_map();
        let mut p = grounded_player();
        p.velocity = Vec3::new(250.0, 0.0, 0.0);
        let mut ev = vec![];
        simulate(&map, &mut p, &tick_cmd(0, btn::JUMP, 0.0), dt(), &mut ev);
        let speed0 = p.velocity.x;
        // Strafe right while slowly turning right (into the strafe) — classic D+right.
        for t in 1..60u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::MOVERIGHT, (t as f32) * 0.5), dt(), &mut ev);
        }
        let speed1 = p.horizontal_speed();
        assert!(speed1 > speed0 + 10.0, "air strafe should gain speed: {speed0} -> {speed1}");
    }

    #[test]
    fn w_moves_along_view_direction() {
        // THE input invariant: holding W must move the player exactly along
        // the camera forward vector at ANY yaw (caught a sin-sign mismatch
        // between the camera and movement conventions).
        let map = flat_map();
        for yaw in [0.0f32, 37.0, 90.0, 145.0, 180.0, -90.0, -137.0] {
            let mut p = grounded_player();
            p.yaw = yaw;
            let mut ev = vec![];
            let start = p.origin;
            for t in 0..128u64 {
                simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, yaw), dt(), &mut ev);
            }
            let moved = p.origin - start;
            let horiz = Vec3::new(moved.x, 0.0, moved.z);
            assert!(horiz.length() > 100.0, "yaw={yaw}: barely moved {moved:?}");
            let view = crate::math::angle_vectors(0.0, yaw);
            let dot = horiz.normalize().dot(view);
            assert!(dot > 0.999, "yaw={yaw}: moved {horiz:?} but view {view:?} (dot={dot})");
        }
    }

    #[test]
    fn d_strafes_to_screen_right() {
        // Facing north (-Z at yaw -90), D must push +X (east).
        let map = flat_map();
        let mut p = grounded_player();
        p.yaw = -90.0;
        let mut ev = vec![];
        let start = p.origin;
        for t in 0..128u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::MOVERIGHT, -90.0), dt(), &mut ev);
        }
        let moved = p.origin - start;
        assert!(moved.x > 100.0 && moved.z.abs() < 1.0, "D pushed {moved:?}, expected +X");
    }

    #[test]
    fn wall_slide_no_stuck() {
        let map = flat_map();
        let mut p = grounded_player();
        let mut ev = vec![];
        for t in 0..200u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, 0.0), dt(), &mut ev);
        }
        // wall at x=200: hull half 16 → stop at 200-16
        assert!(p.origin.x <= 184.5 && p.origin.x > 170.0, "x={}", p.origin.x);
        // sliding along the wall works
        p.velocity = Vec3::ZERO;
        for t in 200..300u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD | btn::MOVELEFT, 0.0), dt(), &mut ev);
        }
        assert!(p.origin.z.abs() > 1.0, "should slide along wall, z={}", p.origin.z);
    }

    #[test]
    fn stairs_climbable() {
        // Terraced steps along x: 16u plateau from x=100, 32u from x=300.
        let map = Map::parse(
            "map t\nbrush floor -500 -64 -500 500 0 500\nbrush steps 100 0 -100 500 16 100\nbrush steps 300 16 -100 500 32 100\n",
        )
        .unwrap();
        let mut p = grounded_player();
        let mut ev = vec![];
        // 200 ticks lands the runner on the top plateau (x~350); running
        // longer would walk off its far edge at x=500 and fall (by design).
        for t in 0..200u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, 0.0), dt(), &mut ev);
        }
        assert!(p.on_ground);
        assert!((p.origin.y - 32.0).abs() < 0.5, "should be on top step, y={}", p.origin.y);
    }

    #[test]
    fn walking_off_ledge_falls() {
        // Regression: stepping off a crate must clear on_ground and fall to
        // the floor instead of walking on air at the crate height.
        let map = Map::parse(
            "map t\nbrush floor -500 -64 -500 500 0 500\nbrush crate 100 0 -100 164 40 100\n",
        )
        .unwrap();
        let mut p = grounded_player();
        p.origin = Vec3::new(150.0, 40.0, 0.0);
        let mut ev = vec![];
        let mut fell = false;
        for t in 0..160u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD, 0.0), dt(), &mut ev);
            // hull half-width 16: support ends once origin.x > 164+16
            if p.origin.x > 181.0 && !p.on_ground && p.origin.y < 39.0 {
                fell = true;
            }
        }
        assert!(fell, "must leave the ground and fall after walking off the crate");
        assert!(p.on_ground && p.origin.y.abs() < 0.5, "must land on the floor, y={}", p.origin.y);
    }

    #[test]
    fn duck_reduces_speed_and_height() {
        let map = flat_map();
        let mut p = grounded_player();
        let mut ev = vec![];
        let target = p.max_speed(0) * DUCK_FACTOR;
        for t in 0..300u64 {
            simulate(&map, &mut p, &tick_cmd(t, btn::FORWARD | btn::DUCK, 0.0), dt(), &mut ev);
        }
        assert!(p.duck_amount > 0.9);
        assert!((p.velocity.x - target).abs() < 3.0, "speed={}", p.velocity.x);
        assert!((p.eye_height() - EYE_DUCK).abs() < 0.5);
    }
}
