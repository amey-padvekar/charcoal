//! Hand tag volumes (M4): the chaser tags the evader when a hand touches
//! the evader's body. Checked every fixed step, in the simulation.
//!
//! Placeholder sockets until M6: the hands are the mannequin's hand tips,
//! posed from sim state with deterministic math. Each hand is a sphere
//! swept from its last position, so a fast swing cannot pass through.

use charcoal_math::Vec3;

use crate::mannequin;
use crate::runner::{Runner, Tuning};

/// Tag sphere around each hand tip, in metres.
pub const HAND_RADIUS: f32 = 0.12;
/// Body volume that can be tagged: a capsule around the mannequin, feet to
/// head, a little slimmer than the movement capsule.
pub const BODY_RADIUS: f32 = 0.25;
pub const BODY_HEIGHT: f32 = 1.8;

/// Both hand tips of a runner this tick (left, right).
pub fn hands(r: &Runner, t: &Tuning) -> [Vec3; 2] {
    mannequin::hands(r, r.feet, &mannequin::pose(r, r.phase, t))
}

/// Body height while crouched or sliding: a swipe overhead misses.
pub const CROUCHED_HEIGHT: f32 = 1.0;

/// The tag body's height for a runner.
pub fn body_height(r: &Runner) -> f32 {
    if r.crouched {
        CROUCHED_HEIGHT
    } else {
        BODY_HEIGHT
    }
}

/// A hand this close to the body without touching it is a near miss, in metres.
pub const NEAR_MISS: f32 = 0.3;
/// The hands must get this far away again before the miss counts, so arms
/// swinging at the edge of `NEAR_MISS` count once.
pub const NEAR_CLEAR: f32 = 0.6;

/// Does a hand moving from `from` to `to` touch a body `height` tall standing on `feet`?
pub fn touches(from: Vec3, to: Vec3, feet: Vec3, height: f32) -> bool {
    within(from, to, feet, height, 0.0)
}

/// Like [`touches`], but true up to `gap` metres short of a touch.
pub fn within(from: Vec3, to: Vec3, feet: Vec3, height: f32, gap: f32) -> bool {
    let axis = (
        feet + Vec3::Y * BODY_RADIUS,
        feet + Vec3::Y * (height - BODY_RADIUS),
    );
    let reach = HAND_RADIUS + BODY_RADIUS + gap;
    segment_distance_sq((from, to), axis) <= reach * reach
}

/// Squared distance between the closest points of two segments.
fn segment_distance_sq((p1, q1): (Vec3, Vec3), (p2, q2): (Vec3, Vec3)) -> f32 {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    const EPS: f32 = 1e-9;
    let (s, t) = if a <= EPS && e <= EPS {
        (0.0, 0.0)
    } else if a <= EPS {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= EPS {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > EPS {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    let gap = (p1 + d1 * s) - (p2 + d2 * t);
    gap.dot(gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_distance() {
        let x = |v: f32| Vec3::new(v, 0.0, 0.0);
        let y = Vec3::Y;
        // Crossing at right angles, 1 apart.
        let d = segment_distance_sq((x(-1.0), x(1.0)), (Vec3::Z - y, Vec3::Z + y));
        assert!((d - 1.0).abs() < 1e-6);
        // Parallel and overlapping, 2 apart.
        let d = segment_distance_sq((x(0.0), x(1.0)), (x(0.5) + 2.0 * y, x(3.0) + 2.0 * y));
        assert!((d - 4.0).abs() < 1e-6);
        // End to end along a line, gap 0.5; and a point against a segment.
        assert!((segment_distance_sq((x(0.0), x(1.0)), (x(1.5), x(2.0))) - 0.25).abs() < 1e-6);
        assert!((segment_distance_sq((y, y), (x(-1.0), x(1.0))) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_fast_swipe_through_the_body_counts() {
        let feet = Vec3::ZERO;
        // From 1 m in front to 1 m behind in one tick: neither end touches.
        let (a, b) = (Vec3::new(1.0, 1.2, 0.0), Vec3::new(-1.0, 1.2, 0.0));
        let h = BODY_HEIGHT;
        assert!(!touches(a, a, feet, h) && !touches(b, b, feet, h));
        assert!(touches(a, b, feet, h));
        // Above the head or just out of reach does not.
        assert!(!touches(
            Vec3::new(0.0, 2.2, 0.0),
            Vec3::new(0.0, 2.2, 0.0),
            feet,
            h
        ));
        // A swipe at chest height passes over a crouched body.
        assert!(!touches(a, b, feet, CROUCHED_HEIGHT));
        let out = Vec3::new(HAND_RADIUS + BODY_RADIUS + 0.01, 1.0, 0.0);
        assert!(!touches(out, out, feet, h));
    }
}
