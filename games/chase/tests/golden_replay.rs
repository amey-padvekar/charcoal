//! Cross-platform determinism check (ADR-0001 D5).
//!
//! Replays a committed input recording and compares every tick's checksum
//! with committed expected values. CI runs this on Windows x86-64 and macOS
//! ARM64, so a pass on both means the platforms agree bit for bit.
//!
//! Regenerate the fixtures only on purpose, when the simulation changes:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test golden_replay`

use std::fs;
use std::path::PathBuf;

use charcoal_core::{InputFrame, Pcg32, Replay, Simulation, run_replay};
use chase::ChaseSim;
use chase::arena::{Arena, GREYBOX};
use chase::runner::{TUNING, Tuning};

const SEED: u64 = 0x00C4_A2C0;
const TICKS: u32 = 1200; // 20 s, one full chase.

fn sim(seed: u64) -> ChaseSim {
    let arena = Arena::from_ron(GREYBOX).unwrap();
    ChaseSim::new(&arena, Tuning::from_ron(TUNING).unwrap(), seed).unwrap()
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Varied two-player input: held directions that change every few ticks,
/// sprint and jump toggles, and some idle stretches.
fn generate_replay() -> Replay {
    let mut rng = Pcg32::new(SEED, 7);
    let mut replay = Replay::new(SEED, 2);
    let mut held = [InputFrame::default(); 2];
    for _ in 0..TICKS {
        for f in &mut held {
            if rng.next_u32().is_multiple_of(12) {
                *f = if rng.next_u32().is_multiple_of(5) {
                    InputFrame::default()
                } else {
                    InputFrame {
                        // Bits: sprint, jump, view left, view right.
                        buttons: (rng.next_u32() % 16) as u16,
                        move_x: (rng.next_u32() % 255) as i8,
                        move_y: (rng.next_u32() % 255) as i8,
                    }
                };
            }
        }
        replay.push_tick(&held);
    }
    replay
}

fn format_checksums(sums: &[u64]) -> String {
    sums.iter().map(|s| format!("{s:016x}\n")).collect()
}

#[test]
fn golden_replay_matches_on_this_platform() {
    let replay_path = golden_dir().join("chase.replay");
    let sums_path = golden_dir().join("chase.checksums");

    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        let replay = generate_replay();
        let sums = run_replay(&mut sim(replay.seed), &replay);
        fs::create_dir_all(golden_dir()).unwrap();
        let mut bytes = Vec::new();
        replay.write_to(&mut bytes).unwrap();
        fs::write(&replay_path, bytes).unwrap();
        fs::write(&sums_path, format_checksums(&sums)).unwrap();
        return;
    }

    let bytes = fs::read(&replay_path).expect("missing fixture; run with CHARCOAL_BLESS=1");
    let replay = Replay::read_from(bytes.as_slice()).unwrap();
    let expected: Vec<u64> = fs::read_to_string(&sums_path)
        .expect("missing fixture; run with CHARCOAL_BLESS=1")
        .lines()
        .map(|l| u64::from_str_radix(l.trim(), 16).unwrap())
        .collect();

    let got = run_replay(&mut sim(replay.seed), &replay);
    assert_eq!(got.len(), expected.len(), "tick count differs");
    if let Some(tick) = got.iter().zip(&expected).position(|(g, e)| g != e) {
        panic!(
            "desync at tick {tick}: got {:016x}, expected {:016x}",
            got[tick], expected[tick]
        );
    }
}

#[test]
fn fixture_replay_is_the_generated_one() {
    // Guards against the fixture and the generator silently drifting apart.
    let bytes = fs::read(golden_dir().join("chase.replay")).unwrap();
    assert_eq!(
        Replay::read_from(bytes.as_slice()).unwrap(),
        generate_replay()
    );
}

#[test]
fn runners_actually_move() {
    // A sim that never moves would pass the golden test trivially.
    let replay = generate_replay();
    let mut sim = sim(replay.seed);
    let start = sim.state.runners;
    let mut airborne = [false; 2];
    let mut vaults = 0;
    for inputs in replay.ticks() {
        sim.step(inputs);
        for (i, r) in sim.state.runners.iter().enumerate() {
            airborne[i] |= r.feet.y > 0.3 && !r.grounded;
            vaults += usize::from(r.vault.is_some_and(|v| v.tick == 1));
            assert!(r.feet.y > -0.05, "runner {i} fell through the floor");
            assert!(r.feet.x.abs() <= 6.0 && r.feet.z.abs() <= 6.0);
        }
    }
    for (a, b) in sim.state.runners.iter().zip(&start) {
        assert!(a.feet.distance(b.feet) > 1.0);
    }
    assert_eq!(airborne, [true; 2], "both runners jumped");
    assert!(vaults > 0, "the replay exercises vaults");
}
