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

use charcoal_core::{InputFrame, Pcg32, Replay, run_replay};
use chase::ToySim;

const SEED: u64 = 0x00C4_A2C0;
const TICKS: u32 = 1200; // 20 s, one full chase.

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Varied two-player input: held directions that change every few ticks,
/// sprint toggles, and some idle stretches.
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
                        buttons: (rng.next_u32() % 2) as u16,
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
    let replay_path = golden_dir().join("toy.replay");
    let sums_path = golden_dir().join("toy.checksums");

    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        let replay = generate_replay();
        let sums = run_replay(&mut ToySim::new(replay.seed), &replay);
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

    let got = run_replay(&mut ToySim::new(replay.seed), &replay);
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
    let bytes = fs::read(golden_dir().join("toy.replay")).unwrap();
    assert_eq!(
        Replay::read_from(bytes.as_slice()).unwrap(),
        generate_replay()
    );
}

#[test]
fn runners_actually_move() {
    // A sim that never moves would pass the golden test trivially.
    let replay = generate_replay();
    let mut sim = ToySim::new(replay.seed);
    let start = sim.runners;
    run_replay(&mut sim, &replay);
    assert!(
        sim.runners
            .iter()
            .zip(&start)
            .all(|(a, b)| a.x != b.x && a.y != b.y)
    );
    assert!(
        sim.runners
            .iter()
            .all(|r| r.x.abs() <= 6.0 && r.y.abs() <= 6.0)
    );
}
