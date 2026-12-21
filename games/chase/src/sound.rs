//! What the game sounds like. [`cues`] compares two ticks and says what to
//! play; [`samples`] makes each sound from noise and sine waves. Feedback
//! only: the sim never knows about it.

use charcoal_core::Pcg32;

use crate::SimState;
use crate::rules::{End, Phase, Rules};
use crate::runner::{ActionKind, Move, Runner};

pub const RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Step,
    Jump,
    Land,
    /// Hands on an obstacle: vault, climb, ledge grab.
    Grab,
    Slide,
    /// Juke, lunge, roll, wall-jump.
    Whoosh,
    Tag,
    NearMiss,
    /// The chase starts.
    Whistle,
    /// The chase ends without a tag.
    End,
    /// Get ready, and each of the last seconds.
    Beep,
    Win,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Step,
        Kind::Jump,
        Kind::Land,
        Kind::Grab,
        Kind::Slide,
        Kind::Whoosh,
        Kind::Tag,
        Kind::NearMiss,
        Kind::Whistle,
        Kind::End,
        Kind::Beep,
        Kind::Win,
    ];
}

/// A sound to play now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub kind: Kind,
    /// The runner it comes from; `None` for the referee.
    pub runner: Option<usize>,
    pub gain: f32,
}

/// The sounds of the tick from `before` to `now`.
pub fn cues(before: &SimState, now: &SimState, rules: Option<&Rules>) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut referee = |kind, gain| {
        out.push(Cue {
            kind,
            runner: None,
            gain,
        });
    };
    if let Some(rules) = rules {
        let (a, b) = (&before.game, &now.game);
        match (a.phase, b.phase) {
            (Phase::Ready(_), Phase::Ready(60)) => referee(Kind::Beep, 0.5),
            (Phase::Ready(_), Phase::Chase(_)) => referee(Kind::Whistle, 0.6),
            (Phase::Chase(_), Phase::Chase(t)) => {
                let left = rules.chase_ticks.saturating_sub(t);
                if left > 0 && left <= 5 * 60 && left.is_multiple_of(60) {
                    referee(Kind::Beep, 0.7);
                }
            }
            _ => {}
        }
        if let Phase::Chase(_) = a.phase
            && !matches!(b.phase, Phase::Chase(_))
        {
            match b.last {
                Some(End::Tagged) => referee(Kind::Tag, 1.0),
                _ => referee(Kind::End, 0.6),
            }
            if matches!(b.phase, Phase::Over { .. }) {
                referee(Kind::Win, 0.7);
            }
            // The runners may be back at the spawns: that is no move.
            return out;
        }
    } else if now.tagged && !before.tagged {
        referee(Kind::Tag, 1.0);
    }
    if now.near_flash > before.near_flash {
        referee(Kind::NearMiss, 0.8);
    }
    for (i, (a, b)) in before.runners.iter().zip(&now.runners).enumerate() {
        out.extend(runner_cues(a, b).into_iter().map(|(kind, gain)| Cue {
            kind,
            runner: Some(i),
            gain,
        }));
    }
    out
}

fn runner_cues(a: &Runner, b: &Runner) -> Vec<(Kind, f32)> {
    let mut out = Vec::new();
    // The front foot lands a quarter and three quarters into the run cycle.
    let half = |phase: f32| ((phase + 0.25) * 2.0).floor() as i32;
    let speed = (b.velocity.x * b.velocity.x + b.velocity.z * b.velocity.z).sqrt();
    let running = b.grounded && b.slide_ticks == 0 && b.action.is_none() || b.wall_run.is_some();
    if running && speed > 0.5 && half(a.phase) != half(b.phase) {
        let quiet = if b.crouched { 0.4 } else { 1.0 };
        out.push((Kind::Step, quiet * (speed / 7.5).clamp(0.25, 1.0) * 0.45));
    }
    if b.jump_rising && !a.jump_rising {
        out.push((Kind::Jump, 0.4));
    }
    let fall = -a.velocity.y;
    if b.grounded && !a.grounded && a.path.is_none() && fall > 2.0 {
        out.push((Kind::Land, (fall / 12.0).clamp(0.2, 1.0)));
    }
    if let (None, Some(p)) = (a.path, b.path) {
        out.push((Kind::Grab, if p.kind == Move::Vault { 0.6 } else { 0.5 }));
    }
    if b.hang.is_some() && a.hang.is_none() {
        out.push((Kind::Grab, 0.5));
    }
    if b.slide_ticks > 0 && a.slide_ticks == 0 {
        out.push((Kind::Slide, 0.5));
    }
    let kicked = b.last_wall_jump != a.last_wall_jump && b.last_wall_jump != Default::default();
    let started = b.action.is_some_and(|n| {
        a.action.is_none_or(|o| o.kind != n.kind)
            && matches!(
                n.kind,
                ActionKind::Juke | ActionKind::Lunge | ActionKind::Roll
            )
    });
    if kicked || started {
        out.push((Kind::Whoosh, 0.6));
    }
    out
}

/// White noise through a low-pass whose cutoff goes from `from` to `to` hertz.
fn noise(seconds: f32, from: f32, to: f32) -> Vec<f32> {
    let mut rng = Pcg32::new(7, 1);
    let n = (seconds * RATE as f32) as usize;
    let mut low = 0.0;
    (0..n)
        .map(|i| {
            let cutoff = from + (to - from) * i as f32 / n as f32;
            let k = 1.0 - (-std::f32::consts::TAU * cutoff / RATE as f32).exp();
            low += k * (rng.next_f32() * 2.0 - 1.0 - low);
            // A narrower band is quieter; make up for it.
            low * (0.3 / k.sqrt())
        })
        .collect()
}

/// A sine going from `from` to `to` hertz.
fn tone(seconds: f32, from: f32, to: f32) -> Vec<f32> {
    let n = (seconds * RATE as f32) as usize;
    let mut turn = 0.0f32;
    (0..n)
        .map(|i| {
            turn = (turn + (from + (to - from) * i as f32 / n as f32) / RATE as f32).fract();
            (turn * std::f32::consts::TAU).sin()
        })
        .collect()
}

/// Fades in over `attack` seconds, then dies away, down to silence at the end.
fn shape(mut s: Vec<f32>, attack: f32, decay: f32) -> Vec<f32> {
    let n = s.len() as f32;
    for (i, v) in s.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        *v *= (t / attack).min(1.0) * (-t / decay).exp() * (1.0 - i as f32 / n);
    }
    s
}

/// Adds `b`, scaled and starting `at` seconds in, to `a`.
fn mix(mut a: Vec<f32>, b: &[f32], gain: f32, at: f32) -> Vec<f32> {
    let start = (at * RATE as f32) as usize;
    a.resize(a.len().max(start + b.len()), 0.0);
    for (x, y) in a[start..].iter_mut().zip(b) {
        *x += y * gain;
    }
    a
}

/// One sound, mono, at [`RATE`].
pub fn samples(kind: Kind) -> Vec<f32> {
    let mut s =
        match kind {
            Kind::Step => mix(
                shape(noise(0.07, 1800.0, 500.0), 0.002, 0.018),
                &shape(tone(0.07, 120.0, 70.0), 0.002, 0.025),
                0.8,
                0.0,
            ),
            Kind::Jump => shape(noise(0.16, 700.0, 2600.0), 0.03, 0.06),
            Kind::Land => mix(
                shape(tone(0.22, 110.0, 45.0), 0.002, 0.07),
                &shape(noise(0.12, 1500.0, 300.0), 0.002, 0.03),
                0.7,
                0.0,
            ),
            Kind::Grab => {
                let slap = shape(noise(0.06, 3000.0, 900.0), 0.001, 0.014);
                mix(slap.clone(), &slap, 0.7, 0.045)
            }
            Kind::Slide => shape(noise(0.5, 2400.0, 700.0), 0.03, 0.25),
            Kind::Whoosh => shape(noise(0.26, 500.0, 3200.0), 0.07, 0.12),
            Kind::Tag => {
                let slap = shape(noise(0.08, 5000.0, 1200.0), 0.001, 0.02);
                let ring = shape(tone(0.45, 880.0, 880.0), 0.002, 0.12);
                let high = shape(tone(0.45, 1320.0, 1320.0), 0.002, 0.14);
                mix(mix(slap, &ring, 0.6, 0.01), &high, 0.6, 0.09)
            }
            Kind::NearMiss => mix(
                shape(noise(0.2, 1200.0, 5000.0), 0.05, 0.07),
                &shape(tone(0.12, 1500.0, 2100.0), 0.004, 0.05),
                0.35,
                0.05,
            ),
            Kind::Whistle => whistle(0.5),
            Kind::End => mix(whistle(0.22), &whistle(0.6), 1.0, 0.3),
            Kind::Beep => shape(tone(0.12, 660.0, 660.0), 0.004, 0.06),
            Kind::Win => [523.25, 659.25, 783.99, 1046.5].iter().enumerate().fold(
                Vec::new(),
                |all, (i, &hz)| {
                    let note = shape(tone(0.5, hz, hz), 0.005, 0.16);
                    mix(all, &note, 1.0, 0.35 + 0.12 * i as f32)
                },
            ),
        };
    // All as loud as each other at the peak; the cues set the balance.
    let peak = s.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    for v in &mut s {
        *v *= 0.8 / peak;
    }
    s
}

/// A referee's whistle: a high tone with a rattle.
fn whistle(seconds: f32) -> Vec<f32> {
    let mut s = tone(seconds, 2700.0, 2650.0);
    for (i, v) in s.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        let rattle = 0.7 + 0.3 * (t * 32.0 * std::f32::consts::TAU).sin();
        *v *= rattle * (t / 0.01).min(1.0) * ((seconds - t) / 0.05).clamp(0.0, 1.0);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, GREYBOX};
    use crate::runner::{JUMP_BIT, SPRINT_BIT, TUNING, Tuning};
    use crate::{ChaseSim, InputFrame, Simulation};

    #[test]
    fn sounds_are_clean() {
        for kind in Kind::ALL {
            let s = samples(kind);
            let loud = s.iter().fold(0.0f32, |p, v| p.max(v.abs()));
            assert!((loud - 0.8).abs() < 1e-3, "{kind:?} peaks at {loud}");
            // No click where it starts or stops.
            assert!(s[0].abs() < 0.05, "{kind:?} starts at {}", s[0]);
            assert!(s[s.len() - 1].abs() < 0.05, "{kind:?} ends abruptly");
            assert!(s.len() < 2 * RATE as usize, "{kind:?} is long");
        }
    }

    /// Plays a one-chase match with fixed input and returns every cue.
    fn heard(chase_ticks: u16, input: InputFrame) -> Vec<Cue> {
        let rules = Rules {
            chases: 1,
            chase_ticks,
            ready_ticks: 90,
            best_of: 1,
        };
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new_match(&arena, tuning, 1, rules).unwrap();
        let evader = usize::from(sim.state.game.evader());
        let mut all = Vec::new();
        for _ in 0..u32::from(chase_ticks) + 200 {
            let before = sim.state.clone();
            let mut inputs = [InputFrame::default(); 2];
            inputs[evader] = input;
            sim.step(&inputs);
            all.extend(cues(&before, &sim.state, Some(&rules)));
        }
        all
    }

    #[test]
    fn the_referee_calls_the_match_and_idle_runners_are_silent() {
        let all = heard(400, InputFrame::default());
        assert!(all.iter().all(|c| c.runner.is_none()), "{all:?}");
        let kinds: Vec<Kind> = all.iter().map(|c| c.kind).collect();
        let mut want = vec![Kind::Beep, Kind::Whistle];
        want.extend([Kind::Beep; 5]);
        want.extend([Kind::End, Kind::Win]);
        assert_eq!(kinds, want);
    }

    #[test]
    fn running_steps_and_a_jump_lands() {
        let count = |all: &[Cue], kind| all.iter().filter(|c| c.kind == kind).count();
        let run = InputFrame {
            buttons: SPRINT_BIT,
            move_x: 127,
            move_y: 0,
        };
        let steps = count(&heard(50, run), Kind::Step);
        assert!((2..=8).contains(&steps), "{steps} steps in under a second");
        let jump = InputFrame {
            buttons: JUMP_BIT,
            ..InputFrame::default()
        };
        let all = heard(100, jump);
        assert_eq!((count(&all, Kind::Jump), count(&all, Kind::Land)), (1, 1));
        assert_eq!(count(&all, Kind::Step), 0);
    }
}
