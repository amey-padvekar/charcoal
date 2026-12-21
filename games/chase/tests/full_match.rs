//! M4 acceptance: a full match, including sudden death, plays start to
//! finish with correct scores (ARCHITECTURE.md M4).
//!
//! A bot plays both runners from sim state with stick input only, chase by
//! chase from a script: the chaser runs the evader down (a hand tag), or
//! stands still (the evader survives), or the evader runs out of the arena.
//! The match uses short chases so the test stays fast; the rules are the
//! same as a real match. Like `golden_replay`, the bot's inputs and per-tick
//! checksums must match the committed fixture on every platform. Bless:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test full_match`.

use std::fs;
use std::path::PathBuf;

use charcoal_core::{InputFrame, Replay, Simulation, run_replay};
use charcoal_math::Vec3;
use chase::ChaseSim;
use chase::arena::{Arena, GREYBOX};
use chase::rules::{End, Match, Phase, REMATCH_WAIT, Rules};
use chase::runner::{JUMP_BIT, TUNING, Tuning, view_basis};

const SEED: u64 = 0x3A7C_4001;
const RULES: Rules = Rules {
    chases: 4,
    chase_ticks: 150,
    ready_ticks: 20,
    best_of: 1,
};

/// What the bot does in each chase, in order (sudden death included).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plan {
    /// The chaser runs at the evader and tags it.
    Tag,
    /// Nobody moves: the evader survives.
    Survive,
    /// The evader runs out of the arena.
    Out,
}

/// Runner A evades first. Chase 1: A survives (1-0) and evades again.
/// Chase 2: A is tagged, roles swap. Chase 3: B survives (1-1). Chase 4: B
/// runs out, roles swap: 1-1 after four, sudden death with A evading first.
/// Both are tagged after the same time (same spawns, same run): equal, so
/// again; then A survives and B is caught, and A wins.
const SCRIPT: [Plan; 8] = [
    Plan::Survive,
    Plan::Tag,
    Plan::Survive,
    Plan::Out,
    Plan::Tag,
    Plan::Tag,
    Plan::Survive,
    Plan::Tag,
];

fn sim() -> ChaseSim {
    // Both spawns on the open south lane: the chaser 2.5 m behind the
    // evader, who is 1.5 m from the south edge.
    let text = GREYBOX.replace(
        "spawns: [(-7.5, 0.0, -7.5), (7.5, 0.0, 7.5)]",
        "spawns: [(-4.5, 0.0, -4.5), (-2.0, 0.0, -4.5)]",
    );
    let arena = Arena::from_ron(&text).unwrap();
    ChaseSim::new_match(&arena, Tuning::from_ron(TUNING).unwrap(), SEED, RULES).unwrap()
}

fn stick(dir: Vec3) -> InputFrame {
    let (right, away) = view_basis(0);
    InputFrame {
        buttons: 0,
        move_x: (dir.dot(right) * 127.0) as i8,
        move_y: (dir.dot(away) * 127.0) as i8,
    }
}

fn bot(sim: &ChaseSim) -> [InputFrame; 2] {
    let s = &sim.state;
    let mut out = [InputFrame::default(); 2];
    let Some(plan) = SCRIPT.get(usize::from(s.game.played)) else {
        return out;
    };
    let (c, e) = (usize::from(s.game.chaser), usize::from(s.game.evader()));
    match plan {
        Plan::Tag => {
            let to = s.runners[e].feet - s.runners[c].feet;
            out[c] = stick(Vec3::new(to.x, 0.0, to.z).normalize_or_zero());
        }
        Plan::Survive => {}
        Plan::Out => out[e] = stick(Vec3::NEG_Z),
    }
    out
}

fn generate() -> Replay {
    let mut sim = sim();
    let mut replay = Replay::new(SEED, 2);
    for _ in 0..5000 {
        if matches!(sim.state.game.phase, Phase::Over { .. }) {
            return replay;
        }
        let inputs = bot(&sim);
        replay.push_tick(&inputs);
        sim.step(&inputs);
    }
    panic!("the match never ended: {:?}", sim.state.game);
}

#[test]
fn full_match_with_sudden_death() {
    let replay = generate();
    let mut sim = sim();
    let first_chaser = sim.state.game.chaser;
    let mut ends = Vec::new();
    let mut played = 0;
    for inputs in replay.ticks() {
        sim.step(inputs);
        let g = &sim.state.game;
        if g.played != played {
            played = g.played;
            ends.push(g.last.unwrap());
        }
    }
    let g = &sim.state.game;
    use End::*;
    assert_eq!(
        ends,
        [
            Survived, Tagged, Survived, EvaderOut, Tagged, Tagged, Survived, Tagged
        ]
    );
    let a = 1 - first_chaser;
    assert_eq!(
        g.score,
        [1, 1],
        "one survival each; sudden death scores nothing"
    );
    assert_eq!(g.played, 8, "four chases, then sudden death twice over");
    assert!(matches!(g.phase, Phase::Over { winner, .. } if winner == a));
    let evasions = [0, 1].map(|i| g.stats[i].longest_evasion);
    assert_eq!(evasions, [RULES.chase_ticks; 2]);
    assert!(g.stats.iter().all(|s| s.fastest_tag.is_some()));

    // Jump starts a rematch, but only a press after the summary has shown.
    let jump = [
        InputFrame::default(),
        InputFrame {
            buttons: JUMP_BIT,
            ..InputFrame::default()
        },
    ];
    let idle = [InputFrame::default(); 2];
    sim.step(&jump);
    for _ in 0..REMATCH_WAIT {
        sim.step(&jump);
    }
    assert!(matches!(sim.state.game.phase, Phase::Over { wait: 0, .. }));
    sim.step(&idle);
    sim.step(&jump);
    let chaser = sim.state.game.chaser;
    assert_eq!(sim.state.game, Match::new(chaser, &RULES));
    for _ in 0..=RULES.ready_ticks {
        sim.step(&idle);
    }
    assert!(matches!(sim.state.game.phase, Phase::Chase(_)));
}

#[test]
fn full_match_matches_on_this_platform() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let (replay_path, sums_path) = (dir.join("match.replay"), dir.join("match.checksums"));
    let replay = generate();
    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        let sums = run_replay(&mut sim(), &replay);
        let mut bytes = Vec::new();
        replay.write_to(&mut bytes).unwrap();
        fs::write(&replay_path, bytes).unwrap();
        let text: String = sums.iter().map(|s| format!("{s:016x}\n")).collect();
        fs::write(&sums_path, text).unwrap();
        return;
    }
    let bytes = fs::read(&replay_path).expect("missing fixture; run with CHARCOAL_BLESS=1");
    let fixture = Replay::read_from(bytes.as_slice()).unwrap();
    assert_eq!(fixture, replay, "the match bot's inputs changed");
    let expected: Vec<u64> = fs::read_to_string(&sums_path)
        .expect("missing fixture; run with CHARCOAL_BLESS=1")
        .lines()
        .map(|l| u64::from_str_radix(l.trim(), 16).unwrap())
        .collect();
    let got = run_replay(&mut sim(), &fixture);
    assert_eq!(got.len(), expected.len(), "tick count differs");
    if let Some(tick) = got.iter().zip(&expected).position(|(g, e)| g != e) {
        panic!("match desync at tick {tick}");
    }
}
