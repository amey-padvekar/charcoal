//! Cross-platform determinism check (ADR-0001 D5).
//!
//! Replays committed input recordings and compares every tick's checksum
//! with committed expected values. CI runs this on Windows x86-64 and macOS
//! ARM64, so a pass on both means the platforms agree bit for bit.
//!
//! Two recordings: `chase` is 20 s of varied random input from the arena's
//! spawns; `course` is scripted from spawns next to the tall obstacles, so
//! the moves random input rarely reaches (ledge grab, hang, climb) are
//! covered too.
//!
//! Regenerate the fixtures only on purpose, when the simulation changes:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test golden_replay`

use std::fs;
use std::path::PathBuf;

use charcoal_core::{InputFrame, Pcg32, Replay, Simulation, run_replay};
use charcoal_math::Vec3;
use chase::ChaseSim;
use chase::arena::{Arena, GREYBOX};
use chase::runner::{JUMP_BIT, Move, TUNING, Tuning, view_basis};

const SEED: u64 = 0x00C4_A2C0;
const TICKS: u32 = 1200; // 20 s, one full chase.

/// The greybox arena, or with runner 0 next to the 2.5 m pillar and runner
/// 1 next to the 3 m centre block for the course.
fn arena(course: bool) -> Arena {
    let text = if course {
        GREYBOX.replace(
            "spawns: [(-4.5, 0.0, -4.5), (4.5, 0.0, 4.5)]",
            "spawns: [(2.3, 0.0, -3.5), (0.0, 0.0, -2.5)]",
        )
    } else {
        GREYBOX.to_string()
    };
    let arena = Arena::from_ron(&text).unwrap();
    assert_eq!(arena.spawns.len(), 2);
    arena
}

fn sim(course: bool, seed: u64) -> ChaseSim {
    ChaseSim::new(&arena(course), Tuning::from_ron(TUNING).unwrap(), seed).unwrap()
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Varied two-player input: held directions that change every few ticks,
/// sprint, jump and view toggles, and some idle stretches.
fn random_replay() -> Replay {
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

/// Stick input (view 0) that runs along a world direction on the ground.
fn stick(dir: Vec3, buttons: u16) -> InputFrame {
    let (right, away) = view_basis(0);
    InputFrame {
        buttons,
        move_x: (dir.dot(right) * 127.0) as i8,
        move_y: (dir.dot(away) * 127.0) as i8,
    }
}

/// Both runners run at their wall, jump, grab the ledge, hang, climb up
/// (runner 0 by holding toward the wall, runner 1 with a second jump), then
/// run off the top and drop back to the floor.
fn course_replay() -> Replay {
    let mut replay = Replay::new(SEED, 2);
    let (a, b) = (Vec3::X, Vec3::Z);
    let mut push = |n: usize, f: [InputFrame; 2]| {
        for _ in 0..n {
            replay.push_tick(&f);
        }
    };
    let idle = InputFrame::default();
    push(5, [idle, idle]);
    push(4, [stick(a, 0), stick(b, 0)]);
    push(1, [stick(a, JUMP_BIT), stick(b, JUMP_BIT)]);
    push(30, [stick(a, 0), stick(b, 0)]);
    push(20, [idle, idle]);
    push(30, [stick(a, 0), stick(b, JUMP_BIT)]);
    push(40, [idle, idle]);
    push(60, [stick(a, 0), stick(b, 0)]);
    push(40, [idle, idle]);
    replay
}

fn format_checksums(sums: &[u64]) -> String {
    sums.iter().map(|s| format!("{s:016x}\n")).collect()
}

fn check_golden(name: &str, course: bool, generate: fn() -> Replay) {
    let replay_path = golden_dir().join(format!("{name}.replay"));
    let sums_path = golden_dir().join(format!("{name}.checksums"));

    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        let replay = generate();
        let sums = run_replay(&mut sim(course, replay.seed), &replay);
        fs::create_dir_all(golden_dir()).unwrap();
        let mut bytes = Vec::new();
        replay.write_to(&mut bytes).unwrap();
        fs::write(&replay_path, bytes).unwrap();
        fs::write(&sums_path, format_checksums(&sums)).unwrap();
        return;
    }

    let bytes = fs::read(&replay_path).expect("missing fixture; run with CHARCOAL_BLESS=1");
    let replay = Replay::read_from(bytes.as_slice()).unwrap();
    // Guards against the fixture and the generator silently drifting apart.
    assert_eq!(replay, generate(), "{name}.replay is not the generated one");
    let expected: Vec<u64> = fs::read_to_string(&sums_path)
        .expect("missing fixture; run with CHARCOAL_BLESS=1")
        .lines()
        .map(|l| u64::from_str_radix(l.trim(), 16).unwrap())
        .collect();

    let got = run_replay(&mut sim(course, replay.seed), &replay);
    assert_eq!(got.len(), expected.len(), "tick count differs");
    if let Some(tick) = got.iter().zip(&expected).position(|(g, e)| g != e) {
        panic!(
            "{name} desync at tick {tick}: got {:016x}, expected {:016x}",
            got[tick], expected[tick]
        );
    }
}

#[test]
fn golden_replay_matches_on_this_platform() {
    check_golden("chase", false, random_replay);
}

#[test]
fn golden_course_matches_on_this_platform() {
    check_golden("course", true, course_replay);
}

#[test]
fn runners_actually_move() {
    // A sim that never moves would pass the golden test trivially.
    let replay = random_replay();
    let mut sim = sim(false, replay.seed);
    let start = sim.state.runners;
    let mut airborne = [false; 2];
    let mut moves = 0;
    for inputs in replay.ticks() {
        sim.step(inputs);
        for (i, r) in sim.state.runners.iter().enumerate() {
            airborne[i] |= r.feet.y > 0.3 && !r.grounded;
            moves += usize::from(r.path.is_some_and(|v| v.tick == 1));
            assert!(r.feet.y > -0.05, "runner {i} fell through the floor");
            assert!(r.feet.x.abs() <= 6.0 && r.feet.z.abs() <= 6.0);
        }
    }
    for (a, b) in sim.state.runners.iter().zip(&start) {
        assert!(a.feet.distance(b.feet) > 1.0);
    }
    assert_eq!(airborne, [true; 2], "both runners jumped");
    assert!(moves > 0, "the replay exercises vaults or climbs");
}

#[test]
fn course_hangs_climbs_and_comes_back_down() {
    let replay = course_replay();
    let mut sim = sim(true, replay.seed);
    let (mut hung, mut climbed, mut top) = ([false; 2], [false; 2], [0.0_f32; 2]);
    for inputs in replay.ticks() {
        sim.step(inputs);
        for (i, r) in sim.state.runners.iter().enumerate() {
            hung[i] |= r.hang.is_some();
            climbed[i] |= r.path.is_some_and(|m| m.kind == Move::Climb);
            if r.grounded {
                top[i] = top[i].max(r.feet.y);
            }
        }
    }
    assert_eq!(hung, [true; 2], "both runners grabbed a ledge");
    assert_eq!(climbed, [true; 2], "both climbed up from the hang");
    // Stood on the pillar (2.5 m) and the centre block (3 m).
    assert!(
        (top[0] - 2.5).abs() < 0.03 && (top[1] - 3.0).abs() < 0.03,
        "{top:?}"
    );
    for r in &sim.state.runners {
        assert!(
            r.grounded && r.feet.y.abs() < 0.02,
            "back on the floor: {r:?}"
        );
    }
}
