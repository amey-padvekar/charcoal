//! Kinematic runner controller on Rapier shape casts (ARCHITECTURE.md M3).
//!
//! First slice: camera-relative run and sprint, braking for sharp turns,
//! gravity, collide-and-slide against the static arena, ground snap on
//! slopes, and jumps with coyote time and input buffering. Vault, climb,
//! ledge hang, wall-run and wall-jump come next. Everything here runs inside
//! the deterministic tick: float maths only through `libm` or IEEE-exact
//! operations, no frame time, no unordered iteration.

use charcoal_core::InputFrame;
use charcoal_math::Vec3;
use charcoal_physics::{Capsule, StaticWorld};
use serde::Deserialize;

pub const DT: f32 = 1.0 / 60.0;
pub const SPRINT_BIT: u16 = 1;
pub const JUMP_BIT: u16 = 2;
/// Orbit the shared camera 90 degrees left or right (ADR-0002).
pub const VIEW_LEFT_BIT: u16 = 4;
pub const VIEW_RIGHT_BIT: u16 = 8;

/// Runner collision shape: 0.3 m radius, 1.8 m tall.
pub const CAPSULE: Capsule = Capsule {
    half_height: 0.6,
    radius: 0.3,
};
/// Capsule centre above the feet.
const CENTER: f32 = CAPSULE.half_height + CAPSULE.radius;
/// Gap kept between the capsule and surfaces, so sliding never starts inside one.
const SKIN: f32 = 0.01;
const MAX_SLIDES: usize = 4;

/// Number of camera views: isometric, 90 degrees apart (ADR-0002).
pub const VIEWS: u8 = 4;

/// Camera yaw of a view, for the renderer: 45 degrees plus 90 per step.
pub fn view_yaw(view: u8) -> f32 {
    core::f32::consts::FRAC_PI_4 + f32::from(view % VIEWS) * core::f32::consts::FRAC_PI_2
}

/// Screen right and screen up (away from the camera) on the ground plane
/// for a view. Built from exact swaps and sign flips, no trigonometry, so
/// every platform gets the same bits.
pub fn view_basis(view: u8) -> (Vec3, Vec3) {
    let h = core::f32::consts::FRAC_1_SQRT_2;
    let (mut right, mut away) = (Vec3::new(h, 0.0, -h), Vec3::new(-h, 0.0, -h));
    // Each step turns both 90 degrees about +Y, as the camera yaw does.
    let turn = |v: Vec3| Vec3::new(v.z, 0.0, -v.x);
    for _ in 0..view % VIEWS {
        right = turn(right);
        away = turn(away);
    }
    (right, away)
}

/// Movement tuning, loaded from RON. The version guards the format.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tuning {
    pub version: u32,
    pub run_speed: f32,
    pub sprint_speed: f32,
    pub ground_accel: f32,
    pub ground_brake: f32,
    pub air_accel: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub max_fall_speed: f32,
    pub coyote_ticks: u8,
    pub jump_buffer_ticks: u8,
    pub max_slope_deg: f32,
    pub ground_snap: f32,
}

pub const TUNING_VERSION: u32 = 1;
/// The tuning the game ships with today.
pub const TUNING: &str = include_str!("../assets/tuning.ron");

#[derive(Debug, thiserror::Error)]
pub enum TuningError {
    #[error("tuning RON: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("tuning format version {0} is not supported (expected {TUNING_VERSION})")]
    Version(u32),
    #[error("tuning: {0} must be finite and positive")]
    Invalid(&'static str),
}

impl Tuning {
    pub fn from_ron(text: &str) -> Result<Self, TuningError> {
        let t: Tuning = ron::from_str(text)?;
        if t.version != TUNING_VERSION {
            return Err(TuningError::Version(t.version));
        }
        let fields = [
            ("run_speed", t.run_speed),
            ("sprint_speed", t.sprint_speed),
            ("ground_accel", t.ground_accel),
            ("ground_brake", t.ground_brake),
            ("air_accel", t.air_accel),
            ("gravity", t.gravity),
            ("jump_speed", t.jump_speed),
            ("max_fall_speed", t.max_fall_speed),
            ("max_slope_deg", t.max_slope_deg),
            ("ground_snap", t.ground_snap),
        ];
        if let Some((name, _)) = fields.iter().find(|(_, v)| !(v.is_finite() && *v > 0.0)) {
            return Err(TuningError::Invalid(name));
        }
        Ok(t)
    }
}

/// One runner's movement state: part of the rollback snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Runner {
    /// Bottom of the capsule.
    pub feet: Vec3,
    pub velocity: Vec3,
    /// Facing about +Y in radians; 0 faces +X.
    pub heading: f32,
    pub grounded: bool,
    /// Normal of the ground under a grounded runner.
    pub ground_normal: Vec3,
    /// Ticks left in which a jump still works after leaving the ground.
    pub coyote: u8,
    /// Ticks left in which a buffered jump press still fires.
    pub jump_buffer: u8,
    /// Jump was held last tick (jumps fire on the press, not the hold).
    pub jump_held: bool,
}

impl Runner {
    pub fn at(feet: Vec3) -> Self {
        Self {
            feet,
            ground_normal: Vec3::Y,
            ..Self::default()
        }
    }
}

/// World-space direction for a camera-relative stick in `view`: +x is
/// screen right, +y is screen up (away from the camera). Length is at most 1.
pub fn wish_direction(input: &InputFrame, view: u8) -> Vec3 {
    let (right, away) = view_basis(view);
    let x = f32::from(input.move_x) / 127.0;
    let y = f32::from(input.move_y) / 127.0;
    (right * x + away * y).clamp_length_max(1.0)
}

/// Advance one runner by one tick.
pub fn step(
    r: &mut Runner,
    input: &InputFrame,
    view: u8,
    world: &StaticWorld,
    t: &Tuning,
    bounds_half: f32,
) {
    let wish = wish_direction(input, view);
    let jump_down = input.pressed(JUMP_BIT);
    if jump_down && !r.jump_held {
        r.jump_buffer = t.jump_buffer_ticks;
    } else {
        r.jump_buffer = r.jump_buffer.saturating_sub(1);
    }
    r.jump_held = jump_down;
    if r.grounded {
        r.coyote = t.coyote_ticks;
    } else {
        r.coyote = r.coyote.saturating_sub(1);
    }

    // Horizontal velocity eases toward the stick's target velocity.
    let top = if input.pressed(SPRINT_BIT) {
        t.sprint_speed
    } else {
        t.run_speed
    };
    let target = wish * top;
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    let accel = if !r.grounded {
        t.air_accel
    } else if wish.length_squared() < 0.01 || target.dot(flat) < 0.0 {
        // Stopping, or reversing: brake hard so sharp turns feel sharp.
        t.ground_brake
    } else {
        t.ground_accel
    };
    let flat = move_toward(flat, target, accel * DT);
    r.velocity.x = flat.x;
    r.velocity.z = flat.z;

    let jumped = r.jump_buffer > 0 && (r.grounded || r.coyote > 0);
    if jumped {
        r.velocity.y = t.jump_speed;
        r.jump_buffer = 0;
        r.coyote = 0;
        r.grounded = false;
    } else if r.grounded {
        // Run along the ground plane at full horizontal speed, so slopes
        // neither slow the runner nor launch it off their top.
        let n = r.ground_normal;
        r.velocity.y = -(n.x * r.velocity.x + n.z * r.velocity.z) / n.y;
    } else {
        r.velocity.y = (r.velocity.y - t.gravity * DT).max(-t.max_fall_speed);
    }

    depenetrate(r, world);
    let was_grounded = r.grounded;
    let motion = r.velocity * DT;
    for n in move_and_slide(&mut r.feet, motion, world) {
        // Lose the velocity that pushed into the surface.
        r.velocity -= n * r.velocity.dot(n).min(0.0);
    }

    // Ground check, and snap down to stay on slopes and small drops.
    // Sliding up a slope gives upward velocity, so a grounded runner checks
    // even then; only a jump or an airborne rise skips the check.
    r.grounded = false;
    if !jumped && (was_grounded || r.velocity.y <= 0.0) {
        let reach = if was_grounded && !jumped {
            t.ground_snap
        } else {
            2.0 * SKIN
        };
        let min_up = libm::cosf(t.max_slope_deg.to_radians());
        if let Some(hit) =
            world.sweep_capsule(CAPSULE, r.feet + Vec3::Y * CENTER, Vec3::NEG_Y * reach)
            && hit.normal.y >= min_up
        {
            r.feet.y -= (hit.fraction * reach - SKIN).max(0.0);
            r.velocity.y = 0.0;
            r.grounded = true;
            r.ground_normal = hit.normal;
        }
    }

    // shortcut: bounds are invisible walls; M4 turns leaving them into a lost chase.
    let edge = bounds_half - CAPSULE.radius;
    if r.feet.x.abs() > edge {
        r.feet.x = r.feet.x.clamp(-edge, edge);
        r.velocity.x = 0.0;
    }
    if r.feet.z.abs() > edge {
        r.feet.z = r.feet.z.clamp(-edge, edge);
        r.velocity.z = 0.0;
    }

    if r.velocity.x * r.velocity.x + r.velocity.z * r.velocity.z > 0.01 {
        r.heading = libm::atan2f(-r.velocity.z, r.velocity.x);
    }
}

/// Push the runner out of anything it overlaps.
fn depenetrate(r: &mut Runner, world: &StaticWorld) {
    for _ in 0..MAX_SLIDES {
        let pushes = world.capsule_penetrations(CAPSULE, r.feet + Vec3::Y * CENTER);
        let Some(p) = pushes.first() else {
            return;
        };
        r.feet += p.normal * (p.depth + SKIN);
    }
}

/// Move the feet by `motion`, sliding along whatever is hit. Returns the
/// normals of the surfaces hit, in order.
fn move_and_slide(feet: &mut Vec3, motion: Vec3, world: &StaticWorld) -> Vec<Vec3> {
    let mut normals = Vec::new();
    let mut rest = motion;
    for _ in 0..MAX_SLIDES {
        let len = rest.length();
        if len < 1e-6 {
            break;
        }
        let Some(hit) = world.sweep_capsule(CAPSULE, *feet + Vec3::Y * CENTER, rest) else {
            *feet += rest;
            break;
        };
        // Stop SKIN short of the surface, measured along the motion.
        *feet += rest * ((hit.fraction * len - SKIN).max(0.0) / len);
        rest *= 1.0 - hit.fraction;
        rest -= hit.normal * rest.dot(hit.normal).min(0.0);
        normals.push(hit.normal);
    }
    normals
}

fn move_toward(from: Vec3, to: Vec3, max_step: f32) -> Vec3 {
    let d = to - from;
    let len = d.length();
    if len <= max_step {
        to
    } else {
        from + d * (max_step / len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, GREYBOX};

    struct Rig {
        world: StaticWorld,
        tuning: Tuning,
        runner: Runner,
    }

    impl Rig {
        fn at(feet: Vec3) -> Self {
            let arena = Arena::from_ron(GREYBOX).unwrap();
            Self {
                world: arena.world().unwrap(),
                tuning: Tuning::from_ron(TUNING).unwrap(),
                runner: Runner::at(feet),
            }
        }

        /// Hold a stick pointing along a world direction (unit, on the ground plane).
        fn run(&mut self, toward: Vec3, buttons: u16, ticks: usize) {
            let (right, away) = view_basis(0);
            let input = InputFrame {
                buttons,
                move_x: (toward.dot(right) * 127.0) as i8,
                move_y: (toward.dot(away) * 127.0) as i8,
            };
            for _ in 0..ticks {
                step(&mut self.runner, &input, 0, &self.world, &self.tuning, 6.0);
                let center = self.runner.feet + Vec3::Y * CENTER;
                assert!(
                    self.world
                        .capsule_penetrations(CAPSULE, center)
                        .iter()
                        .all(|p| p.depth < 0.02),
                    "runner sank into a collider at {:?}",
                    self.runner.feet
                );
            }
        }

        fn idle(&mut self, ticks: usize) {
            self.run(Vec3::ZERO, 0, ticks);
        }
    }

    #[test]
    fn shipped_tuning_loads() {
        let t = Tuning::from_ron(TUNING).unwrap();
        assert!(t.sprint_speed > t.run_speed);
        let bad = TUNING.replace("gravity: 25.0", "gravity: -1.0");
        assert!(matches!(
            Tuning::from_ron(&bad),
            Err(TuningError::Invalid("gravity"))
        ));
    }

    #[test]
    fn stick_is_camera_relative() {
        // Up on the stick runs away from the camera, which sits at +X +Z.
        let away = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 0,
                move_y: 127,
            },
            0,
        );
        assert!(away.x < -0.7 && away.z < -0.7, "{away:?}");
        let right = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 127,
                move_y: 0,
            },
            0,
        );
        assert!(right.dot(away).abs() < 1e-6 && (right.length() - 1.0).abs() < 1e-6);
        let diagonal = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 127,
                move_y: 127,
            },
            0,
        );
        assert!(diagonal.length() <= 1.0 + 1e-6, "diagonals are not faster");
    }

    #[test]
    fn views_turn_the_stick_with_the_camera() {
        let up = InputFrame {
            buttons: 0,
            move_x: 0,
            move_y: 127,
        };
        let dirs: Vec<Vec3> = (0..VIEWS).map(|v| wish_direction(&up, v)).collect();
        for v in 0..4 {
            // Each view is the previous one turned a quarter about +Y.
            let a = dirs[v];
            let b = dirs[(v + 1) % 4];
            assert!(a.dot(b).abs() < 1e-6 && a.cross(b).y > 0.0, "{a:?} {b:?}");
            // The basis matches the yaw the renderer uses.
            let yaw = view_yaw(v as u8);
            let away = Vec3::new(-libm::sinf(yaw), 0.0, -libm::cosf(yaw));
            assert!(view_basis(v as u8).1.distance(away) < 1e-6);
        }
    }

    #[test]
    fn falls_and_lands_on_the_floor() {
        let mut rig = Rig::at(Vec3::new(0.0, 2.0, 4.5));
        rig.idle(60);
        assert!(rig.runner.grounded);
        assert!(rig.runner.feet.y.abs() < 0.02, "{:?}", rig.runner.feet);
        assert_eq!(rig.runner.velocity, Vec3::ZERO);
    }

    #[test]
    fn stops_at_a_wall_and_slides_along_it() {
        // The tall centre block spans x and z in -1..1.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -3.0));
        rig.run(Vec3::Z, 0, 90);
        let face = -1.0 - CAPSULE.radius;
        assert!(
            (rig.runner.feet.z - face).abs() < 0.03 && rig.runner.feet.x.abs() < 1e-3,
            "{:?}",
            rig.runner.feet
        );
        // Pushing diagonally into the wall slides along it.
        rig.run((Vec3::X + Vec3::Z).normalize(), 0, 20);
        assert!((rig.runner.feet.z - face).abs() < 0.03);
        assert!(rig.runner.feet.x > 0.5, "{:?}", rig.runner.feet);
    }

    #[test]
    fn walks_up_the_ramp_onto_the_block() {
        // Ramp at x 3.5 rises toward +Z onto a 1.5 m block.
        let mut rig = Rig::at(Vec3::new(3.5, 0.0, -1.2));
        rig.idle(5);
        for _ in 0..120 {
            rig.run(Vec3::Z, 0, 1);
            assert!(
                rig.runner.grounded,
                "stays on the slope at {:?}",
                rig.runner.feet
            );
            if rig.runner.feet.z > 2.2 {
                break;
            }
        }
        rig.idle(30);
        assert!(rig.runner.grounded);
        assert!(
            (rig.runner.feet.y - 1.5).abs() < 0.03 && rig.runner.feet.z > 1.6,
            "{:?}",
            rig.runner.feet
        );
    }

    #[test]
    fn jump_reaches_the_tuned_height_and_lands() {
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        let mut peak: f32 = 0.0;
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        for _ in 0..80 {
            rig.idle(1);
            peak = peak.max(rig.runner.feet.y);
        }
        let expected = 7.5 * 7.5 / (2.0 * 25.0);
        assert!((peak - expected).abs() < 0.1, "peak {peak}");
        assert!(rig.runner.grounded && rig.runner.feet.y.abs() < 0.02);
    }

    #[test]
    fn holding_jump_jumps_once() {
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        rig.run(Vec3::ZERO, JUMP_BIT, 120);
        assert!(rig.runner.grounded, "a held button does not bounce");
    }

    #[test]
    fn jumps_onto_the_low_box() {
        // Low box: x -3.75..-2.25, z 1.1..1.9, 1 m tall. Approach from -Z.
        let mut rig = Rig::at(Vec3::new(-3.0, 0.0, -0.4));
        rig.idle(5);
        rig.run(Vec3::Z, 0, 10);
        rig.run(Vec3::Z, JUMP_BIT, 1);
        rig.run(Vec3::Z, 0, 18);
        rig.idle(40);
        assert!(rig.runner.grounded);
        assert!(
            (rig.runner.feet.y - 1.0).abs() < 0.03,
            "{:?}",
            rig.runner.feet
        );
    }

    #[test]
    fn coyote_time_allows_a_late_jump() {
        // Walk off the 1.5 m block's -X edge (x = -4.5) and jump just after.
        let mut rig = Rig::at(Vec3::new(-3.5, 1.5, -2.5));
        rig.idle(5);
        let mut airborne = 0;
        while airborne < 3 {
            rig.run(Vec3::NEG_X, 0, 1);
            if !rig.runner.grounded {
                airborne += 1;
            }
        }
        rig.run(Vec3::NEG_X, JUMP_BIT, 1);
        assert!(rig.runner.velocity.y > 5.0, "late jump fired");
        // Too late: the same press after the window does nothing.
        let mut rig = Rig::at(Vec3::new(-3.5, 1.5, -2.5));
        rig.idle(5);
        while rig.runner.grounded {
            rig.run(Vec3::NEG_X, 0, 1);
        }
        rig.run(Vec3::NEG_X, 0, 10);
        rig.run(Vec3::NEG_X, JUMP_BIT, 1);
        assert!(rig.runner.velocity.y < 0.0, "no jump after the window");
    }

    #[test]
    fn buffered_jump_fires_on_landing() {
        let mut rig = Rig::at(Vec3::new(0.0, 1.0, 4.5));
        // Fall until just above the floor, then press jump before landing.
        while rig.runner.feet.y > 0.15 {
            rig.idle(1);
        }
        assert!(!rig.runner.grounded);
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        rig.run(Vec3::ZERO, JUMP_BIT, 6);
        assert!(rig.runner.feet.y > 0.3, "buffered jump fired on landing");
    }
}
