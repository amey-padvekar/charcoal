//! Cross-platform determinism check (ADR-0001 D5).
//!
//! Replays committed input recordings and compares every tick's checksum
//! with committed expected values. CI runs this on Windows x86-64 and macOS
//! ARM64, so a pass on both means the platforms agree bit for bit.
//!
//! Three recordings: `chase` is 20 s of varied random input from the
//! arena's spawns; `course` and `walls` are scripted from spawns next to the
//! tall obstacles, so the moves random input rarely reaches (ledge grab,
//! hang, climb, wall-run, wall-jump) are covered too.
//!
//! Regenerate the fixtures only on purpose, when the simulation changes:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test golden_replay`

use std::fs;
use std::path::PathBuf;

use charcoal_core::{InputFrame, Pcg32, Replay, Simulation, run_replay};
use charcoal_math::Vec3;
use chase::ChaseSim;
use chase::arena::{Arena, GREYBOX};
use chase::runner::{JUMP_BIT, Move, SPRINT_BIT, TUNING, Tuning, view_basis};

const SEED: u64 = 0x00C4_A2C0;
const TICKS: u32 = 3600; // 60 s, one full chase.

const SPAWNS: &str = "spawns: [(-7.5, 0.0, -7.5), (7.5, 0.0, 7.5)]";
/// Runner 0 beside the 2.5 m pillar, runner 1 beside the 3 m centre block.
const COURSE: &str = "spawns: [(2.3, 0.0, -3.5), (0.0, 0.0, -2.5)]";
/// Runner 0 lined up along the centre block's -Z face, runner 1 beside the pillar.
const WALLS: &str = "spawns: [(-2.0, 0.0, -1.4), (2.3, 0.0, -3.5)]";

/// Chaser (runner 0) 2.5 m behind the evader in the open.
const TAG: &str = "spawns: [(-4.5, 0.0, -4.5), (-2.0, 0.0, -4.5)]";

/// The greybox arena with these spawns.
fn arena(spawns: &str) -> Arena {
    let text = GREYBOX.replace(SPAWNS, spawns);
    assert!(text.contains(spawns));
    Arena::from_ron(&text).unwrap()
}

fn sim(spawns: &str, seed: u64) -> ChaseSim {
    ChaseSim::new(&arena(spawns), Tuning::from_ron(TUNING).unwrap(), seed).unwrap()
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Varied two-player input: held directions that change every few ticks,
/// every button, and some idle stretches.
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
                        // Bits: sprint, jump, view left, view right, crouch, action.
                        buttons: (rng.next_u32() % 64) as u16,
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
    // Hold jump through the rise for a full jump (a tap only hops).
    push(10, [stick(a, JUMP_BIT), stick(b, JUMP_BIT)]);
    push(21, [stick(a, 0), stick(b, 0)]);
    push(20, [idle, idle]);
    push(30, [stick(a, 0), stick(b, JUMP_BIT)]);
    push(40, [idle, idle]);
    push(60, [stick(a, 0), stick(b, 0)]);
    push(40, [idle, idle]);
    replay
}

/// Runner 0 sprints along the centre block, wall-runs it and kicks off;
/// runner 1 jumps to a hang on the pillar and wall-jumps off it.
fn walls_replay() -> Replay {
    let idle = InputFrame::default();
    let (x, nx) = (Vec3::X, Vec3::NEG_X);
    // One timeline per runner: (ticks, input).
    let script = |parts: &[(usize, InputFrame)]| -> Vec<InputFrame> {
        parts
            .iter()
            .flat_map(|&(n, f)| std::iter::repeat_n(f, n))
            .collect()
    };
    let a = script(&[
        (5, idle),
        (8, stick(x, SPRINT_BIT)),
        // A full jump (held through the rise), then let go and kick.
        (10, stick(x, SPRINT_BIT | JUMP_BIT)),
        (3, stick(x, SPRINT_BIT)),
        (1, stick(x, SPRINT_BIT | JUMP_BIT)),
        (100, idle),
    ]);
    let b = script(&[
        (5, idle),
        (4, stick(x, 0)),
        (10, stick(x, JUMP_BIT)),
        // Grabs within 21 ticks; then hang without input (holding on climbs).
        (11, stick(x, 0)),
        (20, idle),
        (1, stick(nx, JUMP_BIT)),
        (76, idle),
    ]);
    let mut replay = Replay::new(SEED, 2);
    for (fa, fb) in a.iter().zip(&b) {
        replay.push_tick(&[*fa, *fb]);
    }
    replay
}

/// The chaser runs at the standing evader and tags it with a hand.
fn tag_replay() -> Replay {
    let mut replay = Replay::new(SEED, 2);
    for tick in 0..90 {
        let chaser = if tick < 60 {
            stick(Vec3::X, 0)
        } else {
            InputFrame::default()
        };
        replay.push_tick(&[chaser, InputFrame::default()]);
    }
    replay
}

fn format_checksums(sums: &[u64]) -> String {
    sums.iter().map(|s| format!("{s:016x}\n")).collect()
}

fn check_golden(name: &str, spawns: &str, generate: fn() -> Replay) {
    let replay_path = golden_dir().join(format!("{name}.replay"));
    let sums_path = golden_dir().join(format!("{name}.checksums"));

    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        let replay = generate();
        let sums = run_replay(&mut sim(spawns, replay.seed), &replay);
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

    let got = run_replay(&mut sim(spawns, replay.seed), &replay);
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
    check_golden("chase", SPAWNS, random_replay);
}

#[test]
fn golden_course_matches_on_this_platform() {
    check_golden("course", COURSE, course_replay);
}

#[test]
fn golden_walls_match_on_this_platform() {
    check_golden("walls", WALLS, walls_replay);
}

#[test]
fn golden_tag_matches_on_this_platform() {
    check_golden("tag", TAG, tag_replay);
}

#[test]
fn tag_replay_tags() {
    let replay = tag_replay();
    let mut sim = sim(TAG, replay.seed);
    for inputs in replay.ticks() {
        sim.step(inputs);
    }
    assert!(sim.state.tagged, "the chaser's hand reached the evader");
}

#[test]
fn walls_wall_run_and_wall_jump() {
    let replay = walls_replay();
    let mut sim = sim(WALLS, replay.seed);
    let (mut ran, mut hung, mut kicked) = (false, false, [false; 2]);
    let mut prev = sim.state.runners;
    for inputs in replay.ticks() {
        sim.step(inputs);
        let r = &sim.state.runners;
        ran |= r[0].wall_run.is_some();
        hung |= r[1].hang.is_some();
        for i in 0..2 {
            // A kick: from rising slowly or still to the wall-jump's upward speed.
            kicked[i] |= r[i].velocity.y > 6.5 && prev[i].velocity.y < 6.0 && !prev[i].grounded;
        }
        prev = *r;
    }
    assert!(ran && hung, "wall-run {ran}, hang {hung}");
    assert_eq!(kicked, [true; 2], "both runners wall-jumped");
}

#[test]
fn runners_actually_move() {
    // A sim that never moves would pass the golden test trivially.
    let replay = random_replay();
    let mut sim = sim(SPAWNS, replay.seed);
    let start = sim.state.runners;
    let mut airborne = [false; 2];
    let mut roamed = [0.0_f32; 2];
    let mut moves = 0;
    for inputs in replay.ticks() {
        sim.step(inputs);
        for (i, r) in sim.state.runners.iter().enumerate() {
            airborne[i] |= r.feet.y > 0.3 && !r.grounded;
            roamed[i] = roamed[i].max(r.feet.distance(start[i].feet));
            moves += usize::from(r.path.is_some_and(|v| v.tick == 1));
            assert!(r.feet.y > -0.05, "runner {i} fell through the floor");
            assert!(r.feet.x.abs() <= 12.0 && r.feet.z.abs() <= 12.0);
        }
    }
    assert!(roamed.iter().all(|&d| d > 1.0), "roamed {roamed:?} m");
    assert_eq!(airborne, [true; 2], "both runners jumped");
    assert!(moves > 0, "the replay exercises vaults or climbs");
}

#[test]
fn course_hangs_climbs_and_comes_back_down() {
    let replay = course_replay();
    let mut sim = sim(COURSE, replay.seed);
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
