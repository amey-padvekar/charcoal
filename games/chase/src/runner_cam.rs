//! The runner cam: the end of a match again, through the evader's eyes, behind
//! the match summary. Render side only: it replays recorded runner states, so
//! the sim, its input and the replays never know about it.

use std::collections::VecDeque;

use charcoal_math::Vec3;
use charcoal_renderer::PerspectiveCamera;

use crate::SimState;
use crate::rules::Phase;
use crate::runner::Runner;
use crate::tag::body_height;

const TICKS_PER_SECOND: f32 = 60.0;
/// How much of the last chase it keeps, in ticks (4 s).
const KEEP: usize = 240;
/// How long it holds the last moment before starting over, in seconds.
const HOLD: f32 = 1.5;
/// Eyes and chest, as fractions of the body height.
const EYES: f32 = 0.92;
const CHEST: f32 = 0.7;

/// The last moments of a chase, and where its replay is.
#[derive(Default)]
pub struct RunnerCam {
    frames: VecDeque<[Runner; 2]>,
    evader: usize,
    /// Seconds into the replay.
    time: f32,
}

impl RunnerCam {
    /// Call after every sim tick.
    pub fn record(&mut self, before: &SimState, now: &SimState) {
        match (before.game.phase, now.game.phase) {
            (Phase::Chase(_), _) => {
                // The roles may already have swapped in `now`.
                self.evader = usize::from(before.game.evader());
                if self.frames.len() == KEEP {
                    self.frames.pop_front();
                }
                self.frames.push_back(now.runners);
                self.time = 0.0;
            }
            (_, Phase::Ready(_)) => self.frames.clear(),
            _ => {}
        }
    }

    /// Whose eyes it looks through.
    pub fn evader(&self) -> usize {
        self.evader
    }

    /// Moves the replay on by `dt` seconds. Returns the two ticks to draw
    /// between and how far along, or `None` with nothing recorded.
    pub fn advance(&mut self, dt: f32) -> Option<([Runner; 2], [Runner; 2], f32)> {
        let last = self.frames.len().checked_sub(1)?;
        let length = last as f32 / TICKS_PER_SECOND + HOLD;
        self.time = (self.time + dt) % length;
        let at = (self.time * TICKS_PER_SECOND).min(last as f32);
        let i = at as usize;
        let next = (i + 1).min(last);
        Some((self.frames[i], self.frames[next], at.fract()))
    }
}

/// At the evader's eyes, looking back at the chaser: straight ahead would
/// miss the hand that decides the chase. `feet` are the drawn positions.
pub fn camera(runners: &[Runner; 2], feet: &[Vec3], evader: usize) -> PerspectiveCamera {
    let at = |i: usize, share: f32| feet[i] + Vec3::Y * body_height(&runners[i]) * share;
    PerspectiveCamera {
        eye: at(evader, EYES),
        target: at(1 - evader, CHEST),
        fov_y: PerspectiveCamera::DEFAULT_FOV_Y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, GREYBOX};
    use crate::rules::Rules;
    use crate::runner::{TUNING, Tuning};
    use crate::{ChaseSim, InputFrame, Simulation};

    #[test]
    fn replays_the_end_of_the_last_chase() {
        let rules = Rules {
            chases: 1,
            chase_ticks: 300,
            ready_ticks: 5,
            best_of: 1,
        };
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new_match(&arena, tuning, 1, rules).unwrap();
        let mut cam = RunnerCam::default();
        assert!(cam.advance(0.1).is_none());
        let evader = usize::from(sim.state.game.evader());
        // The evader walks to and fro and survives; the chaser stands still.
        let input = |tick: u32| {
            let mut inputs = [InputFrame::default(); 2];
            inputs[evader].move_x = if (tick / 50).is_multiple_of(2) {
                60
            } else {
                -60
            };
            inputs
        };
        while !matches!(sim.state.game.phase, Phase::Over { .. }) {
            let before = sim.state.clone();
            sim.step(&input(before.tick));
            cam.record(&before, &sim.state);
        }
        assert_eq!(cam.frames.len(), KEEP);
        assert_eq!(cam.evader(), evader);

        // It ends on the final state, holds it, then starts over.
        let end = sim.state.runners;
        let (first, ..) = cam.advance(0.0).unwrap();
        assert_ne!(first, end);
        let (a, b, _) = cam.advance(4.5).unwrap();
        assert_eq!((a, b), (end, end));
        let (again, ..) = cam.advance(1.0).unwrap();
        assert_ne!(again, end);

        // The chaser is in the middle of the picture.
        let feet = end.map(|r| r.feet);
        let c = camera(&end, &feet, evader);
        let chest = feet[1 - evader] + Vec3::Y * 1.2;
        let p = c.view_proj(1.6).project_point3(chest);
        assert!(p.x.abs() < 0.05 && p.y.abs() < 0.05 && p.z < 1.0, "{p}");

        // A rematch forgets it.
        sim.restart();
        let before = sim.state.clone();
        sim.step(&input(0));
        cam.record(&before, &sim.state);
        assert!(cam.advance(0.1).is_none());
    }
}
