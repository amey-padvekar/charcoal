//! The runner's figure (ADR-0004): rounded body parts on joints, posed every
//! frame from the runner's state, with no animation assets. Legs are solved
//! from where the feet are, so a planted foot stays put; hands reach for the
//! ledge or obstacle they hold. The hand tips are the tag volumes
//! (`crate::tag`), so arms and torso are part of the sim; legs are not.
//!
//! Local frame: +X is forward (heading 0 faces +X), +Y up. A limb hangs
//! along -Y from its joint; turning it about +Z swings it forward.

use core::f32::consts::{PI, TAU};

use charcoal_math::{Mat4, Quat, Vec3};
use charcoal_renderer::MeshData;

use crate::runner::{ActionKind, Move, Runner, Tuning};
use crate::view::mesh;

pub const BONES: usize = 13;
const HIPS: usize = 0;
const TORSO: usize = 1;
const HEAD: usize = 2;
/// Upper arm then forearm, left (-Z) then right.
const ARMS: [[usize; 2]; 2] = [[3, 4], [5, 6]];
/// Thigh then shin, left then right.
const LEGS: [[usize; 2]; 2] = [[7, 8], [9, 10]];
const FEET: [usize; 2] = [11, 12];
/// From a forearm's joint to the hand tip.
const HAND: Vec3 = Vec3::new(0.0, -0.28, 0.0);
/// Upper arm and forearm, down to the hand tip.
const ARM: [f32; 2] = [0.3, 0.28];
/// Thigh and shin, down to the ankle.
const LEG: [f32; 2] = [0.44, 0.42];
/// Hip joint and ankle heights, standing.
const HIP: f32 = 0.91;
const ANKLE: f32 = 0.05;
/// Shoulder above the waist joint, which is this high standing.
const SHOULDER: f32 = 0.48;
const WAIST: f32 = 1.0;

struct Bone {
    parent: Option<usize>,
    /// Joint position in the parent's frame (the root's for the hips).
    joint: Vec3,
    /// Box half extents, and the box centre relative to the joint.
    half: Vec3,
    center: Vec3,
    /// Its outline from bottom to top: height, depth and width, as shares of
    /// `half`. Rings of eight points; flat ends.
    outline: &'static [[f32; 3]],
}

const LIMB: &[[f32; 3]] = &[[-1.0, 0.7, 0.7], [0.5, 1.0, 1.0], [1.0, 0.8, 0.8]];
const PELVIS: &[[f32; 3]] = &[[-1.0, 0.75, 0.7], [0.0, 1.0, 1.0], [1.0, 0.85, 0.8]];
const CHEST: &[[f32; 3]] = &[
    [-1.0, 0.8, 0.65],
    [-0.4, 0.8, 0.65],
    [0.45, 1.0, 1.0],
    [0.8, 0.9, 0.95],
    [1.0, 0.45, 0.4],
];
const SKULL: &[[f32; 3]] = &[
    [-1.0, 0.45, 0.5],
    [-0.45, 0.9, 0.85],
    [0.2, 1.0, 1.0],
    [0.75, 0.75, 0.75],
    [1.0, 0.35, 0.35],
];
const SHOE: &[[f32; 3]] = &[[-1.0, 1.0, 1.0], [0.0, 0.95, 0.95], [1.0, 0.6, 0.7]];

const fn bone(
    parent: Option<usize>,
    joint: [f32; 3],
    half: [f32; 3],
    center: [f32; 2],
    outline: &'static [[f32; 3]],
) -> Bone {
    Bone {
        parent,
        joint: Vec3::new(joint[0], joint[1], joint[2]),
        half: Vec3::new(half[0], half[1], half[2]),
        center: Vec3::new(center[0], center[1], 0.0),
        outline,
    }
}

/// 1.8 m tall standing, like the capsule and the controller.
const SKELETON: [Bone; BONES] = [
    bone(
        None,
        [0.0, 0.95, 0.0],
        [0.12, 0.1, 0.17],
        [0.0, 0.0],
        PELVIS,
    ),
    bone(
        Some(HIPS),
        [0.0, 0.05, 0.0],
        [0.13, 0.27, 0.23],
        [0.0, 0.27],
        CHEST,
    ),
    bone(
        Some(TORSO),
        [0.0, 0.55, 0.0],
        [0.12, 0.13, 0.1],
        [0.01, 0.12],
        SKULL,
    ),
    bone(
        Some(TORSO),
        [0.0, SHOULDER, -0.27],
        [0.06, 0.16, 0.06],
        [0.0, -0.14],
        LIMB,
    ),
    bone(
        Some(3),
        [0.0, -ARM[0], 0.0],
        [0.05, 0.15, 0.05],
        [0.0, -0.13],
        LIMB,
    ),
    bone(
        Some(TORSO),
        [0.0, SHOULDER, 0.27],
        [0.06, 0.16, 0.06],
        [0.0, -0.14],
        LIMB,
    ),
    bone(
        Some(5),
        [0.0, -ARM[0], 0.0],
        [0.05, 0.15, 0.05],
        [0.0, -0.13],
        LIMB,
    ),
    bone(
        Some(HIPS),
        [0.0, HIP - 0.95, -0.1],
        [0.09, 0.24, 0.085],
        [0.0, -0.21],
        LIMB,
    ),
    bone(
        Some(7),
        [0.0, -LEG[0], 0.0],
        [0.07, 0.22, 0.065],
        [0.0, -0.2],
        LIMB,
    ),
    bone(
        Some(HIPS),
        [0.0, HIP - 0.95, 0.1],
        [0.09, 0.24, 0.085],
        [0.0, -0.21],
        LIMB,
    ),
    bone(
        Some(9),
        [0.0, -LEG[0], 0.0],
        [0.07, 0.22, 0.065],
        [0.0, -0.2],
        LIMB,
    ),
    bone(
        Some(8),
        [0.0, -LEG[1], 0.0],
        [0.13, 0.04, 0.05],
        [0.05, -0.01],
        SHOE,
    ),
    bone(
        Some(10),
        [0.0, -LEG[1], 0.0],
        [0.13, 0.04, 0.05],
        [0.05, -0.01],
        SHOE,
    ),
];

/// One mesh per bone, centred on its own origin, in [`SKELETON`] order.
pub fn meshes() -> Vec<MeshData> {
    SKELETON.iter().map(|b| mesh(&rounded(b))).collect()
}

/// The faces of a bone: its outline swept round eight sides.
fn rounded(b: &Bone) -> Vec<Vec<Vec3>> {
    const SIDES: usize = 8;
    let rings: Vec<Vec<Vec3>> = b
        .outline
        .iter()
        .map(|[y, depth, width]| {
            (0..SIDES)
                .map(|i| {
                    let (s, c) = ((i as f32 + 0.5) * TAU / SIDES as f32).sin_cos();
                    b.half * Vec3::new(c * depth, *y, s * width)
                })
                .collect()
        })
        .collect();
    let mut faces = vec![rings[0].clone()];
    for w in rings.windows(2) {
        for i in 0..SIDES {
            let n = (i + 1) % SIDES;
            faces.push(vec![w[0][i], w[1][i], w[1][n], w[0][n]]);
        }
    }
    let mut top = rings[rings.len() - 1].clone();
    top.reverse();
    faces.push(top);
    faces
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
    /// Per side: toes up from square to the shin.
    pub ankles: [f32; 2],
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
        // Hands on the ledge, legs hanging loose.
        return Pose {
            legs: [[0.15, 0.3], [0.05, 0.2]],
            ankles: [-0.6; 2],
            ..Pose::default()
        }
        .holding(FACE + 0.04, r.hang.map_or(0.0, |h| h.top) - r.feet.y);
    }
    if let Some(p) = r.path {
        let rising = p.tick <= p.rise_ticks;
        let top = p.over.y - t.vault_clearance - r.feet.y;
        return match (p.kind, rising) {
            // Hands planted on the obstacle, knees tucked through.
            (Move::Vault, _) => {
                // Folds up as it rises.
                let up = (f32::from(p.tick) / f32::from(p.rise_ticks.max(1))).min(1.0);
                Pose {
                    lean: 0.3 + 0.95 * up,
                    legs: [[1.0 + up, 1.3 + 1.3 * up], [0.3 + 1.5 * up, 0.7 + 1.8 * up]],
                    ankles: [0.5; 2],
                    drop: 0.65 * up,
                    ..Pose::default()
                }
                .holding(FACE + 0.1, top)
            }
            // Pull up from overhead, knee up onto the top...
            (Move::Climb, true) => Pose {
                lean: 0.2,
                legs: [[1.3, 1.8], [0.3, 0.5]],
                ..Pose::default()
            }
            .holding(FACE + 0.06, top),
            // ...then push down on it and step through.
            (Move::Climb, false) => Pose {
                lean: 1.25,
                legs: [[1.9, 2.5], [1.6, 2.6]],
                ankles: [0.5, 0.8],
                drop: 0.64,
                ..Pose::default()
            }
            .holding(FACE, top),
        };
    }
    if let Some(w) = r.wall_run {
        // Full run cycle, leaning off the wall, wall-side arm up on it.
        let mut p = run_cycle(phase, 1.0, stride(t.sprint_speed, t), 0.0);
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
                    ankles: [0.9, 1.1],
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
                    legs: [[0.9, 1.4], [-0.2, 0.9]],
                    ankles: [0.5, 0.7],
                    drop: 0.2,
                    ..Pose::default()
                };
            }
            // Leaning into the side step.
            ActionKind::Juke => {
                let mut p = run_cycle(phase, k, stride(speed, t), 0.0);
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
            legs: [[1.35, 0.1], [1.25, 2.6]],
            ankles: [-0.3, -1.0],
            drop: 0.6,
            ..Pose::default()
        };
    }
    if r.crouched && r.grounded {
        // Low, knees deep, leaning in; a short step with the run cycle.
        return Pose {
            lean: 1.0,
            arms: [[0.4, 0.8]; 2],
            drop: 0.42,
            ..Pose::default()
        }
        .stepping(phase, k, stride(speed, t), slope(r));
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
    run_cycle(phase, k, stride(speed, t), slope(r))
}

/// From the middle of the body to the wall it holds: the capsule's radius.
const FACE: f32 = 0.31;

/// How steeply the ground rises ahead of a runner.
fn slope(r: &Runner) -> f32 {
    let n = local(r, r.ground_normal);
    if n.y > 0.5 { -n.x / n.y } else { 0.0 }
}

/// Angles of two hinged parts, `a` then `b` long, that reach (`x` ahead, `y`
/// up): the first part's swing with the pair straight, how far the bend moves
/// it, and the bend. Out of reach points straight at it.
fn reach(x: f32, y: f32, [a, b]: [f32; 2]) -> [f32; 3] {
    let d2 = x * x + y * y;
    let cos = ((d2 - a * a - b * b) / (2.0 * a * b)).clamp(-1.0, 1.0);
    let bend = libm::acosf(cos);
    let aside = libm::atan2f(b * libm::sinf(bend), a + b * cos);
    [libm::atan2f(x, -y), aside, bend]
}

impl Pose {
    /// Puts both hands on a point `x` ahead of the feet and `y` above them.
    fn holding(mut self, x: f32, y: f32) -> Self {
        let (s, c) = (libm::sinf(self.lean), libm::cosf(self.lean));
        let shoulder = (SHOULDER * s, WAIST + SHOULDER * c - self.drop);
        let [swing, aside, bend] = reach(x - shoulder.0, y - shoulder.1, ARM);
        self.arms = [[swing - aside + self.lean, bend]; 2];
        self
    }

    /// Steps through the run cycle at `k` of sprint speed. A planted foot
    /// moves back exactly as fast as the body moves on (a `stride` per
    /// cycle), so it stays where it landed.
    fn stepping(mut self, phase: f32, k: f32, stride: f32, slope: f32) -> Self {
        // The share of a cycle each foot is down.
        let down = 0.36 - 0.14 * k;
        // Standing still both feet are under the hips.
        let moving = (k / 0.2).min(1.0);
        let front = 0.5 * down * stride;
        for side in 0..2 {
            // The left foot lands a quarter into the cycle, the right half a
            // cycle later.
            let at = (phase + 0.75 + 0.5 * side as f32).fract();
            let (x, lift) = if at < down {
                (front - at * stride, 0.0)
            } else {
                let u = (at - down) / (1.0 - down);
                let ease = u * u * (3.0 - 2.0 * u);
                let up = libm::sinf(u * PI) * (0.1 + 0.3 * k);
                (front * (2.0 * ease - 1.0), up)
            };
            let x = x * moving;
            let hip = HIP - self.drop;
            // Where the leg is too short the heel comes up; the foot does not move.
            let far = LEG[0] + LEG[1] - 1e-3;
            let lowest = -libm::sqrtf(far * far - x * x);
            let y = (ANKLE + lift * moving + slope * x - hip).max(lowest);
            let [swing, aside, bend] = reach(x, y, LEG);
            self.legs[side] = [swing + aside, bend];
            // Flat on the ground; toes down as it swings.
            let foot = libm::atan2f(slope, 1.0) - 1.5 * lift * moving;
            self.ankles[side] = foot - (swing + aside - bend);
        }
        self
    }
}

/// Running at `k` of sprint speed (0 stands still).
fn run_cycle(phase: f32, k: f32, stride: f32, slope: f32) -> Pose {
    // libm, not std: the sim poses hands for tags, so this must match on every platform.
    let s = libm::sinf(phase * TAU);
    let swing = 0.75 * k;
    Pose {
        lean: 0.05 + 0.25 * k,
        // Arms swing against the legs.
        arms: [
            [-0.8 * swing * s, 0.2 + 1.0 * k],
            [0.8 * swing * s, 0.2 + 1.0 * k],
        ],
        ..Pose::default()
    }
    .stepping(phase, k, stride, slope)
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
        turn[FEET[side]] = Quat::from_rotation_z(p.ankles[side]);
    }
    let mut out = [Mat4::IDENTITY; BONES];
    // Parents come before children in SKELETON.
    for (i, b) in SKELETON.iter().enumerate() {
        let parent = b.parent.map_or(root, |j| out[j]);
        out[i] = parent * Mat4::from_rotation_translation(turn[i], b.joint);
    }
    out
}

/// Eases between poses on screen, so moves flow into each other. The tag
/// volumes use the pose itself, which this reaches within a tenth of a second.
#[derive(Debug, Clone, Copy, Default)]
pub struct Blend {
    move_now: u8,
    shown: Pose,
    /// What is left of the difference at the last change of move.
    behind: Pose,
}

impl Blend {
    pub fn next(&mut self, r: &Runner, pose: Pose, dt: f32) -> Pose {
        const RATE: f32 = 30.0;
        let move_now = move_kind(r);
        if move_now != self.move_now {
            self.move_now = move_now;
            self.behind = self.shown.plus(&pose, -1.0);
        }
        self.behind = Pose::default().plus(&self.behind, (-RATE * dt).exp());
        self.shown = pose.plus(&self.behind, 1.0);
        self.shown
    }
}

/// Which branch of [`pose`] a runner is in.
fn move_kind(r: &Runner) -> u8 {
    match (r.hang, r.path, r.wall_run, r.action) {
        (Some(_), ..) => 1,
        (_, Some(p), ..) => match (p.kind, p.tick <= p.rise_ticks) {
            (Move::Vault, _) => 2,
            (Move::Climb, true) => 3,
            (Move::Climb, false) => 4,
        },
        (_, _, Some(_), _) => 5,
        (_, _, _, Some(a)) => 6 + a.kind as u8,
        _ if r.slide_ticks > 0 => 20,
        _ if r.crouched && r.grounded => 21,
        _ if !r.grounded => 22 + u8::from(r.velocity.y > 0.0),
        _ => 0,
    }
}

impl Pose {
    /// `self + other * k`, angle by angle.
    fn plus(&self, other: &Pose, k: f32) -> Pose {
        let pair = |a: [f32; 2], b: [f32; 2]| [a[0] + b[0] * k, a[1] + b[1] * k];
        let sides = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| [pair(a[0], b[0]), pair(a[1], b[1])];
        Pose {
            lean: self.lean + other.lean * k,
            roll: self.roll + other.roll * k,
            arms: sides(self.arms, other.arms),
            legs: sides(self.legs, other.legs),
            ankles: pair(self.ankles, other.ankles),
            drop: self.drop + other.drop * k,
        }
    }
}

/// Where to draw each bone's shape (see [`meshes`]).
pub fn transforms(r: &Runner, feet: Vec3, p: &Pose) -> [Mat4; BONES] {
    let j = joints(r, feet, p);
    core::array::from_fn(|i| j[i] * Mat4::from_translation(SKELETON[i].center))
}

/// Hand tips (left, right) in the world: the tag volumes.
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
            assert!((h.y - top).abs() < 0.01, "hand at {h:?}, ledge top {top}");
            // The wall face is a capsule radius (0.3 m) in front of the feet.
            assert!(h.z < -0.3, "hands reach over the wall's edge: {h:?}");
        }
    }

    #[test]
    fn hands_press_on_the_obstacle_crossed() {
        let t = tuning();
        let top = 0.8;
        let over = Vec3::new(0.0, top + t.vault_clearance, 0.0);
        for kind in [Move::Vault, Move::Climb] {
            let r = Runner {
                feet: over,
                path: Some(crate::runner::PathMove {
                    kind,
                    from: Vec3::ZERO,
                    over,
                    to: over,
                    tick: 6,
                    rise_ticks: 5,
                    ticks: 10,
                    exit: Vec3::ZERO,
                }),
                ..Runner::default()
            };
            let p = pose(&r, 0.0, &t);
            for h in hands(&r, r.feet, &p) {
                assert!((h.y - top).abs() < 0.03, "{kind:?} hand at {}", h.y);
            }
            let (lo, _) = extent(&transforms(&r, r.feet, &p));
            assert!(lo > top - 0.1, "{kind:?} reaches {lo} into {top}");
        }
    }

    #[test]
    fn planted_feet_do_not_slide() {
        let t = tuning();
        let ankles = |r: &Runner, phase| {
            let j = joints(r, r.feet, &pose(r, phase, &t));
            FEET.map(|f| j[f].transform_point3(Vec3::ZERO))
        };
        for (speed, crouched) in [
            (t.crouch_speed, true),
            (t.walk_speed, false),
            (t.sprint_speed, false),
        ] {
            let mut r = Runner {
                grounded: true,
                crouched,
                velocity: Vec3::new(speed, 0.0, 0.0),
                ..Runner::default()
            };
            let step = speed / 60.0;
            let (mut phase, mut planted, mut worst) = (0.0f32, 0, 0.0f32);
            let mut before = ankles(&r, phase);
            for _ in 0..240 {
                r.feet.x += step;
                phase = (phase + step / stride(speed, &t)).fract();
                let now = ankles(&r, phase);
                for side in 0..2 {
                    let at = (phase + 0.75 + 0.5 * side as f32).fract();
                    let down = 0.36 - 0.14 * speed / t.sprint_speed;
                    // Down in both ticks.
                    if at < down && at > step / stride(speed, &t) {
                        planted += 1;
                        worst = worst.max((now[side].x - before[side].x).abs());
                        assert!(now[side].y < ANKLE + 0.1, "planted foot up at {now:?}");
                    }
                }
                before = now;
            }
            assert!(planted > 50, "{planted} planted samples at {speed} m/s");
            assert!(worst < 0.002, "slides {worst} m in a tick at {speed} m/s");
        }
    }

    #[test]
    fn moves_on_the_floor_do_not_sink_into_it() {
        for kind in [
            ActionKind::Juke,
            ActionKind::Lunge,
            ActionKind::Recover,
            ActionKind::Roll,
            ActionKind::Stumble,
        ] {
            let r = Runner {
                grounded: true,
                action: Some(crate::runner::Action { kind, ticks: 3 }),
                ..Runner::default()
            };
            let p = pose(&r, 0.1, &tuning());
            let (lo, _) = extent(&transforms(&r, Vec3::ZERO, &p));
            assert!(lo > -0.1, "{kind:?} reaches {lo}");
        }
    }

    #[test]
    fn blending_starts_where_it_was_and_arrives() {
        let t = tuning();
        let run = Runner {
            grounded: true,
            ..Runner::default()
        };
        let slide = Runner {
            slide_ticks: 5,
            ..run
        };
        let mut blend = Blend::default();
        for _ in 0..60 {
            blend.next(&run, pose(&run, 0.0, &t), 1.0 / 60.0);
        }
        let goal = pose(&slide, 0.0, &t);
        let first = blend.next(&slide, goal, 1.0 / 240.0);
        assert!(first.drop < 0.15, "jumped to {}", first.drop);
        let mut last = first;
        for _ in 0..12 {
            last = blend.next(&slide, goal, 1.0 / 60.0);
        }
        assert!((last.drop - goal.drop).abs() < 0.01, "at {}", last.drop);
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
        // The left foot lands ahead while the right leg swings through, bent.
        assert!(p.legs[0][1] < 0.6 && p.legs[1][1] > 1.2, "{p:?}");
        assert!(p.arms[0][0] < 0.0 && p.arms[1][0] > 0.0, "{p:?}");
        assert!((stride(t.sprint_speed, &t) - 2.4).abs() < 1e-6);
    }
}
