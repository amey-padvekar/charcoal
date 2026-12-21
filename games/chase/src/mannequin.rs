//! Jointed box mannequin that stands in for a character until M6.
//!
//! Render side only: eleven boxes (hips, torso, head, two-part arms and
//! legs) posed every frame from the runner's state, with no animation
//! assets. The hand tips are where M4 will put the placeholder tag sockets.
//!
//! Local frame: +X is forward (heading 0 faces +X), +Y up. A limb hangs
//! along -Y from its joint; turning it about +Z swings it forward.

use core::f32::consts::{PI, TAU};

use charcoal_math::{Mat4, Quat, Vec3};
use charcoal_renderer::MeshData;

use crate::runner::{ActionKind, Move, Runner, Tuning};
use crate::view::{box_faces, mesh};

pub const BONES: usize = 11;
const HIPS: usize = 0;
const TORSO: usize = 1;
const HEAD: usize = 2;
/// Upper arm then forearm, left (-Z) then right.
const ARMS: [[usize; 2]; 2] = [[3, 4], [5, 6]];
/// Thigh then shin, left then right.
const LEGS: [[usize; 2]; 2] = [[7, 8], [9, 10]];
/// From a forearm's joint to the hand tip.
const HAND: Vec3 = Vec3::new(0.0, -0.28, 0.0);

struct Bone {
    parent: Option<usize>,
    /// Joint position in the parent's frame (the root's for the hips).
    joint: Vec3,
    /// Box half extents, and the box centre relative to the joint.
    half: Vec3,
    center: Vec3,
}

const fn bone(parent: Option<usize>, joint: [f32; 3], half: [f32; 3], center_y: f32) -> Bone {
    Bone {
        parent,
        joint: Vec3::new(joint[0], joint[1], joint[2]),
        half: Vec3::new(half[0], half[1], half[2]),
        center: Vec3::new(0.0, center_y, 0.0),
    }
}

/// 1.8 m tall standing, like the capsule and the controller.
const SKELETON: [Bone; BONES] = [
    bone(None, [0.0, 0.95, 0.0], [0.11, 0.08, 0.17], 0.0),
    bone(Some(HIPS), [0.0, 0.05, 0.0], [0.11, 0.26, 0.2], 0.26),
    bone(Some(TORSO), [0.0, 0.55, 0.0], [0.11, 0.12, 0.1], 0.13),
    bone(Some(TORSO), [0.0, 0.48, -0.27], [0.055, 0.15, 0.055], -0.15),
    bone(Some(3), [0.0, -0.3, 0.0], [0.05, 0.14, 0.05], -0.14),
    bone(Some(TORSO), [0.0, 0.48, 0.27], [0.055, 0.15, 0.055], -0.15),
    bone(Some(5), [0.0, -0.3, 0.0], [0.05, 0.14, 0.05], -0.14),
    bone(Some(HIPS), [0.0, -0.04, -0.1], [0.075, 0.22, 0.075], -0.22),
    bone(Some(7), [0.0, -0.44, 0.0], [0.065, 0.235, 0.065], -0.235),
    bone(Some(HIPS), [0.0, -0.04, 0.1], [0.075, 0.22, 0.075], -0.22),
    bone(Some(9), [0.0, -0.44, 0.0], [0.065, 0.235, 0.065], -0.235),
];

/// One box mesh per bone, centred on its own origin, in [`SKELETON`] order.
pub fn meshes() -> Vec<MeshData> {
    SKELETON.iter().map(|b| mesh(&box_faces(b.half))).collect()
}

/// Joint angles, in radians.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pose {
    /// Torso pitch forward.
    pub lean: f32,
    /// Whole-body tilt toward local +Z.
    pub roll: f32,
    /// Per side (left, right): shoulder swing forward and elbow bend.
    pub arms: [[f32; 2]; 2],
    /// Per side: hip swing forward and knee bend.
    pub legs: [[f32; 2]; 2],
    /// How far the hips sit below standing height, in metres (crouch, slide).
    pub drop: f32,
}

/// How far a runner travels per full run cycle (two steps), in metres.
pub fn stride(speed: f32, t: &Tuning) -> f32 {
    1.4 + 1.0 * (speed / t.sprint_speed).min(1.0)
}

/// The pose for a runner's state; `phase` (0..1) is how far through its run cycle it is.
pub fn pose(r: &Runner, phase: f32, t: &Tuning) -> Pose {
    let speed = Vec3::new(r.velocity.x, 0.0, r.velocity.z).length();
    let k = (speed / t.sprint_speed).min(1.0);
    if r.hang.is_some() {
        // Arms up and over to the ledge (overhead, a negative elbow bends
        // the forearm forward), legs hanging loose.
        return Pose {
            arms: [[PI - 0.55, -0.4]; 2],
            legs: [[0.15, 0.3], [0.05, 0.2]],
            ..Pose::default()
        };
    }
    if let Some(p) = r.path {
        let rising = p.tick <= p.rise_ticks;
        return match (p.kind, rising) {
            // Hands planted on the obstacle, knees tucked through.
            (Move::Vault, _) => Pose {
                lean: 0.35,
                arms: [[1.0, 0.0]; 2],
                legs: [[1.4, 1.6], [1.2, 1.7]],
                ..Pose::default()
            },
            // Pull up from overhead, knee up onto the top...
            (Move::Climb, true) => Pose {
                lean: 0.2,
                arms: [[PI - 0.35, 0.3]; 2],
                legs: [[1.3, 1.8], [0.3, 0.5]],
                ..Pose::default()
            },
            // ...then push down on it and step through.
            (Move::Climb, false) => Pose {
                lean: 0.4,
                arms: [[0.5, 0.1]; 2],
                legs: [[1.0, 1.2], [0.6, 1.4]],
                ..Pose::default()
            },
        };
    }
    if let Some(w) = r.wall_run {
        // Full run cycle, leaning off the wall, wall-side arm up on it.
        let mut p = run_cycle(phase, 1.0);
        let n = local(r, w.normal);
        p.roll = 0.35 * n.z.signum();
        let wall_side = usize::from(n.z < 0.0);
        p.arms[wall_side] = [2.4, 0.4];
        return p;
    }
    if let Some(a) = r.action {
        match a.kind {
            // Body near flat, arms reaching out ahead past the head.
            ActionKind::Lunge => {
                return Pose {
                    lean: 1.25,
                    arms: [[PI - 0.1, 0.0]; 2],
                    legs: [[-0.3, 0.4], [-0.5, 0.6]],
                    ..Pose::default()
                };
            }
            // Down on the floor, then pushing up.
            ActionKind::Recover => {
                return Pose {
                    lean: 1.2,
                    arms: [[1.2, 0.6]; 2],
                    legs: [[1.3, 2.2], [1.1, 2.2]],
                    drop: 0.5,
                    ..Pose::default()
                };
            }
            // Tucked low through the roll.
            ActionKind::Roll => {
                return Pose {
                    lean: 1.4,
                    arms: [[1.6, 1.4]; 2],
                    legs: [[1.9, 2.4], [1.7, 2.4]],
                    drop: 0.55,
                    ..Pose::default()
                };
            }
            // Staggering, arms out for balance.
            ActionKind::Stumble => {
                return Pose {
                    lean: 0.6,
                    arms: [[1.5, 0.2], [-0.6, 0.3]],
                    legs: [[0.9, 1.4], [-0.2, 0.6]],
                    drop: 0.2,
                    ..Pose::default()
                };
            }
            // Leaning into the side step.
            ActionKind::Juke => {
                let mut p = run_cycle(phase, k);
                let side = local(r, Vec3::new(r.velocity.x, 0.0, r.velocity.z));
                p.roll = 0.35 * side.z.signum();
                return p;
            }
        }
    }
    if r.slide_ticks > 0 {
        // Leaning back, lead leg out straight, trail leg folded under,
        // hands down behind.
        return Pose {
            lean: -0.9,
            arms: [[-0.5, 0.3]; 2],
            legs: [[1.35, 0.1], [1.0, 2.4]],
            drop: 0.6,
            ..Pose::default()
        };
    }
    if r.crouched && r.grounded {
        // Low, knees deep, leaning in; a short step with the run cycle.
        let s = 0.25 * k.min(0.5) * 2.0 * libm::sinf(phase * TAU);
        return Pose {
            lean: 1.0,
            arms: [[0.4, 0.8]; 2],
            legs: [[1.2 + s, 2.0], [1.2 - s, 2.0]],
            drop: 0.42,
            ..Pose::default()
        };
    }
    if !r.grounded {
        return if r.velocity.y > 0.0 {
            // Rising: lead knee up, trail leg back, arms driving up.
            Pose {
                lean: 0.1,
                arms: [[0.9, 0.6], [-0.4, 0.5]],
                legs: [[1.0, 1.1], [-0.3, 0.9]],
                ..Pose::default()
            }
        } else {
            // Falling: legs reach for the ground, arms out for balance.
            Pose {
                lean: 0.05,
                arms: [[1.2, 0.3], [1.0, 0.3]],
                legs: [[0.4, 0.5], [0.2, 0.3]],
                ..Pose::default()
            }
        };
    }
    run_cycle(phase, k)
}

/// Running at `k` of sprint speed (0 stands still).
fn run_cycle(phase: f32, k: f32) -> Pose {
    // libm, not std: the sim poses hands for tags, so this must match on every platform.
    let (s, c) = (libm::sinf(phase * TAU), libm::cosf(phase * TAU));
    let swing = 0.75 * k;
    let knee = 0.2 * k + (0.3 + 1.1 * k) * k;
    Pose {
        lean: 0.05 + 0.25 * k,
        roll: 0.0,
        // Arms swing against the legs.
        arms: [
            [-0.8 * swing * s, 0.2 + 1.0 * k],
            [0.8 * swing * s, 0.2 + 1.0 * k],
        ],
        // A knee bends most while its leg swings through.
        legs: [
            [swing * s, 0.05 + knee * c.max(0.0)],
            [-swing * s, 0.05 + knee * (-c).max(0.0)],
        ],
        drop: 0.0,
    }
}

/// A world direction in the runner's local frame.
fn local(r: &Runner, v: Vec3) -> Vec3 {
    Quat::from_rotation_y(-facing(r)) * v
}

/// The runner's heading; while hanging it faces the wall.
fn facing(r: &Runner) -> f32 {
    match r.hang {
        Some(h) => libm::atan2f(-h.dir.z, h.dir.x),
        None => r.heading,
    }
}

/// Each bone's joint frame in the world.
fn joints(r: &Runner, feet: Vec3, p: &Pose) -> [Mat4; BONES] {
    let root = Mat4::from_rotation_translation(
        Quat::from_rotation_y(facing(r)) * Quat::from_rotation_x(p.roll),
        feet - Vec3::Y * p.drop,
    );
    let mut turn = [Quat::IDENTITY; BONES];
    turn[TORSO] = Quat::from_rotation_z(-p.lean);
    turn[HEAD] = Quat::from_rotation_z(0.5 * p.lean);
    for side in 0..2 {
        let [upper, fore] = ARMS[side];
        turn[upper] = Quat::from_rotation_z(p.arms[side][0]);
        turn[fore] = Quat::from_rotation_z(p.arms[side][1]);
        let [thigh, shin] = LEGS[side];
        turn[thigh] = Quat::from_rotation_z(p.legs[side][0]);
        turn[shin] = Quat::from_rotation_z(-p.legs[side][1]);
    }
    let mut out = [Mat4::IDENTITY; BONES];
    // Parents come before children in SKELETON.
    for (i, b) in SKELETON.iter().enumerate() {
        let parent = b.parent.map_or(root, |j| out[j]);
        out[i] = parent * Mat4::from_rotation_translation(turn[i], b.joint);
    }
    out
}

/// Where to draw each bone's box (see [`meshes`]).
pub fn transforms(r: &Runner, feet: Vec3, p: &Pose) -> [Mat4; BONES] {
    let j = joints(r, feet, p);
    core::array::from_fn(|i| j[i] * Mat4::from_translation(SKELETON[i].center))
}

/// Hand tips (left, right) in the world: the tag sockets M4 will use.
pub fn hands(r: &Runner, feet: Vec3, p: &Pose) -> [Vec3; 2] {
    let j = joints(r, feet, p);
    ARMS.map(|[_, fore]| j[fore].transform_point3(HAND))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{Hang, TUNING};

    fn tuning() -> Tuning {
        Tuning::from_ron(TUNING).unwrap()
    }

    /// Lowest and highest corner over all boxes.
    fn extent(m: &[Mat4; BONES]) -> (f32, f32) {
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for (b, t) in SKELETON.iter().zip(m) {
            for i in 0..8 {
                let s = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
                let c = Vec3::new(s(1), s(2), s(4)) * b.half;
                let y = t.transform_point3(c).y;
                lo = lo.min(y);
                hi = hi.max(y);
            }
        }
        (lo, hi)
    }

    #[test]
    fn lunging_hands_reach_far_ahead() {
        let feet = Vec3::ZERO;
        let stand = Runner {
            grounded: true,
            ..Runner::default()
        };
        let lunge = Runner {
            action: Some(crate::runner::Action {
                kind: ActionKind::Lunge,
                ticks: 3,
            }),
            ..Runner::default()
        };
        // Heading 0 faces +X.
        let reach = |r: &Runner| {
            let [a, b] = hands(r, feet, &pose(r, 0.0, &tuning()));
            a.x.max(b.x)
        };
        assert!(reach(&stand) < 0.4, "standing {}", reach(&stand));
        assert!(reach(&lunge) > 1.0, "lunging {}", reach(&lunge));
    }

    #[test]
    fn crouch_and_slide_are_low_and_on_the_floor() {
        let feet = Vec3::new(1.0, 0.5, -2.0);
        let crouch = Runner {
            grounded: true,
            crouched: true,
            ..Runner::default()
        };
        let slide = Runner {
            slide_ticks: 5,
            ..crouch
        };
        for (r, top) in [(crouch, 1.15), (slide, 1.05)] {
            let p = pose(&r, 0.25, &tuning());
            let (lo, hi) = extent(&transforms(&r, feet, &p));
            assert!((lo - feet.y).abs() < 0.1, "feet at {lo}");
            assert!(hi - feet.y < top, "head top at {}, feet {lo}", hi - feet.y);
        }
    }

    #[test]
    fn standing_mannequin_matches_the_capsule() {
        let r = Runner {
            grounded: true,
            ..Runner::default()
        };
        let feet = Vec3::new(1.0, 0.5, -2.0);
        let p = pose(&r, 0.0, &tuning());
        let (lo, hi) = extent(&transforms(&r, feet, &p));
        assert!((lo - feet.y).abs() < 0.08, "feet at {lo}");
        assert!((hi - feet.y - 1.8).abs() < 0.05, "head top at {hi}");
        // Hands hang beside the hips, one each side.
        let [l, rr] = hands(&r, feet, &p);
        assert!(l.z < feet.z && rr.z > feet.z && l.y > feet.y + 0.6 && l.y < feet.y + 1.0);
    }

    #[test]
    fn hanging_hands_reach_the_ledge() {
        let t = tuning();
        let top = 2.5;
        let r = Runner {
            feet: Vec3::new(0.0, top - t.hang_drop, 0.0),
            hang: Some(Hang {
                dir: Vec3::NEG_Z,
                top,
                ticks: 0,
            }),
            ..Runner::default()
        };
        let p = pose(&r, 0.0, &t);
        for h in hands(&r, r.feet, &p) {
            assert!((h.y - top).abs() < 0.15, "hand at {h:?}, ledge top {top}");
            // The wall face is a capsule radius (0.3 m) in front of the feet.
            assert!(h.z < -0.3, "hands reach over the wall's edge: {h:?}");
        }
    }

    #[test]
    fn running_swings_the_legs_in_opposition() {
        let t = tuning();
        let r = Runner {
            grounded: true,
            velocity: Vec3::new(t.sprint_speed, 0.0, 0.0),
            ..Runner::default()
        };
        let p = pose(&r, 0.25, &t);
        assert!(p.legs[0][0] > 0.5 && p.legs[1][0] < -0.5, "{p:?}");
        assert!(p.arms[0][0] < 0.0 && p.arms[1][0] > 0.0, "{p:?}");
        assert!((stride(t.sprint_speed, &t) - 2.4).abs() < 1e-6);
    }
}
