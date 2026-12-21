//! ADR-0003 guards that keep online rollback cheap to add later: a restored
//! `SimState` re-simulates to the same result, and a sim step stays within
//! its share of the rollback frame budget.

use std::time::{Duration, Instant};

use charcoal_core::{InputFrame, Pcg32, Simulation};
use chase::ChaseSim;
use chase::arena::{Arena, GREYBOX, TRAINING};
use chase::rules::Rules;
use chase::runner::{ActionKind, TUNING, Tuning};

/// Longest rollback to support, in ticks.
const ROLLBACK: usize = 8;
const TICKS: usize = 3600;
/// Rollback cost per frame that online play must stay under (ARCHITECTURE.md M5).
const BUDGET: Duration = Duration::from_millis(4);

/// Short chases, so rollbacks cross tags, role swaps and resets.
const RULES: Rules = Rules {
    chases: 200,
    chase_ticks: 240,
    ready_ticks: 10,
    best_of: 1,
};

fn tuning() -> Tuning {
    Tuning::from_ron(TUNING).unwrap()
}

fn sims() -> [(&'static str, ChaseSim); 3] {
    let greybox = Arena::from_ron(GREYBOX).unwrap();
    let training = Arena::from_ron(TRAINING).unwrap();
    [
        (
            "match",
            ChaseSim::new_match(&greybox, tuning(), 1, RULES).unwrap(),
        ),
        ("practice", ChaseSim::new(&greybox, tuning(), 2).unwrap()),
        ("training", ChaseSim::new(&training, tuning(), 3).unwrap()),
    ]
}

/// Random held input on every button and the whole stick.
fn inputs(seed: u64) -> Vec<[InputFrame; 2]> {
    let mut rng = Pcg32::new(seed, 7);
    let mut held = [InputFrame::default(); 2];
    (0..TICKS)
        .map(|_| {
            for f in &mut held {
                if rng.next_u32().is_multiple_of(12) {
                    *f = InputFrame {
                        buttons: (rng.next_u32() % 64) as u16,
                        move_x: (rng.next_u32() % 255) as i8,
                        move_y: (rng.next_u32() % 255) as i8,
                    };
                }
            }
            held
        })
        .collect()
}

#[test]
fn restored_state_resimulates_identically() {
    let real = inputs(11);
    let wrong = inputs(12);
    let mut actions = Vec::new();
    let (mut slid, mut played) = (false, 0);
    for (name, mut sim) in sims() {
        let (_, mut straight) = sims().into_iter().find(|(n, _)| *n == name).unwrap();
        for start in (0..TICKS).step_by(ROLLBACK) {
            // Predict wrongly, then roll back and apply the real inputs.
            let saved = sim.state.clone();
            for f in &wrong[start..start + ROLLBACK] {
                sim.step(f);
            }
            sim.state = saved;
            for (i, f) in real[start..start + ROLLBACK].iter().enumerate() {
                sim.step(f);
                straight.step(f);
                let tick = start + i;
                assert_eq!(sim.checksum(), straight.checksum(), "{name}, tick {tick}");
                // Also catches state that the checksum leaves out.
                assert_eq!(sim.state, straight.state, "{name}, tick {tick}");
                for r in &sim.state.runners {
                    slid |= r.slide_ticks > 0;
                    if let Some(a) = r.action
                        && !actions.contains(&a.kind)
                    {
                        actions.push(a.kind);
                    }
                }
            }
        }
        played += sim.state.game.played;
    }
    // The input must reach the state worth testing.
    assert!(slid, "never slid");
    assert!(played > 2, "only {played} chases ended");
    for kind in [
        ActionKind::Juke,
        ActionKind::Lunge,
        ActionKind::Recover,
        ActionKind::Roll,
        ActionKind::Stumble,
    ] {
        assert!(actions.contains(&kind), "never saw {kind:?}: {actions:?}");
    }
}

#[test]
fn sim_step_fits_the_rollback_budget() {
    let real = inputs(11);
    for (name, mut sim) in sims() {
        let times: Vec<Duration> = real
            .iter()
            .map(|f| {
                let start = Instant::now();
                let saved = sim.state.clone();
                sim.step(f);
                std::hint::black_box((saved, sim.checksum()));
                start.elapsed()
            })
            .collect();
        // A frame that rolls back re-simulates ROLLBACK ticks plus its own.
        let mut frames: Vec<Duration> = times
            .chunks_exact(ROLLBACK + 1)
            .map(|c| c.iter().sum())
            .collect();
        frames.sort_unstable();
        let (median, p99) = (frames[frames.len() / 2], frames[frames.len() * 99 / 100]);
        println!("{name}: rollback frame median {median:?}, p99 {p99:?}");
        assert!(p99 < BUDGET, "{name}: p99 {p99:?} is over {BUDGET:?}");
    }
}
