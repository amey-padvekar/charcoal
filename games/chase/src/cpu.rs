//! The CPU player (ADR-0003, M6). It plays through the same controller and
//! input as a person: it reads the state, a moment late, and returns an
//! [`InputFrame`]. Not part of the sim, so replays hold only its input.
//!
//! It does not wall-run, slide or wall-jump yet, and vaults and climbs only
//! because running at an obstacle does.

use std::collections::VecDeque;

use charcoal_core::{InputFrame, Pcg32};
use charcoal_math::Vec3;

use crate::SimState;
use crate::nav::{COST_STEP, Nav, UNREACHED};
use serde::{Deserialize, Serialize};

use crate::rules::Phase;
use crate::runner::{ACTION_BIT, ActionKind, CROUCH_BIT, JUMP_BIT, Runner, SPRINT_BIT, view_basis};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Difficulty {
    #[default]
    Easy,
    Normal,
    Hard,
}

impl Difficulty {
    pub const ALL: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Easy => "EASY",
            Difficulty::Normal => "NORMAL",
            Difficulty::Hard => "HARD",
        }
    }

    fn skill(self) -> Skill {
        match self {
            Difficulty::Easy => Skill {
                delay: 24,
                sprint: 60,
                lunge: 1.2,
                juke: 0.0,
                lead: 0.0,
            },
            Difficulty::Normal => Skill {
                delay: 14,
                sprint: 100,
                lunge: 1.6,
                juke: 0.0,
                lead: 0.15,
            },
            Difficulty::Hard => Skill {
                delay: 6,
                sprint: SPRINT_CYCLE,
                lunge: 2.0,
                juke: 3.0,
                lead: 0.35,
            },
        }
    }
}

/// Difficulty changes how well the CPU plays, never how its runner moves.
#[derive(Debug, Clone, Copy)]
struct Skill {
    /// How late it sees the other runner, in ticks.
    delay: usize,
    /// Ticks out of every `SPRINT_CYCLE` it sprints; it walks the rest.
    sprint: u32,
    /// How near the evader is when it lunges, in metres; 0 never lunges.
    lunge: f32,
    /// How near the chaser is when it jukes; 0 never jukes.
    juke: f32,
    /// How far ahead it aims at a moving evader, in seconds at most.
    lead: f32,
}

const SPRINT_CYCLE: u32 = 120;
/// Ticks between route plans.
const REPLAN: u32 = 8;
const NEAR: f32 = 0.7;
/// Without this much progress in `STUCK_TICKS`, it tries something else.
const STUCK_DISTANCE: f32 = 0.4;
const STUCK_TICKS: u32 = 45;
const UNSTICK_TICKS: u32 = 20;
/// Falling this fast, it presses crouch to roll on landing.
const ROLL_FALL: f32 = 6.0;
/// How far ahead along its routes an evader compares its ways out: 3 m.
const AHEAD: u32 = 6 * COST_STEP;

pub struct Cpu {
    nav: Nav,
    skill: Skill,
    pub difficulty: Difficulty,
    rng: Pcg32,
    /// The other runner over the last `delay` ticks, oldest first.
    seen: VecDeque<Runner>,
    ticks: u32,
    /// Where it is running to.
    point: Vec3,
    /// Where it was `STUCK_TICKS` ago, and what it does when stuck.
    mark: Vec3,
    unstick: Option<(Vec3, u32)>,
    times_stuck: u32,
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

fn stick(dir: Vec3, view: u8) -> InputFrame {
    let (right, up) = view_basis(view);
    InputFrame {
        buttons: 0,
        move_x: (dir.dot(right) * 127.0).round() as i8,
        move_y: (dir.dot(up) * 127.0).round() as i8,
    }
}

impl Cpu {
    pub fn new(nav: Nav, difficulty: Difficulty, seed: u64) -> Self {
        Cpu {
            nav,
            skill: difficulty.skill(),
            difficulty,
            rng: Pcg32::new(seed, 2),
            seen: VecDeque::new(),
            ticks: 0,
            point: Vec3::ZERO,
            mark: Vec3::ZERO,
            unstick: None,
            times_stuck: 0,
        }
    }

    /// Runner `me`'s input for the next tick. Call once per tick.
    pub fn input(&mut self, s: &SimState, me: usize) -> InputFrame {
        if !matches!(s.game.phase, Phase::Chase(_)) {
            // A new chase starts from the spawns with nothing remembered.
            self.seen.clear();
            self.ticks = 0;
            self.unstick = None;
            return InputFrame::default();
        }
        let r = &s.runners[me];
        self.seen.push_back(s.runners[1 - me]);
        if self.seen.len() > self.skill.delay + 1 {
            self.seen.pop_front();
        }
        let mut other = self.seen[0];
        if self.skill.lead > 0.0 {
            // It knows its picture is late and carries it forward.
            let late = (self.seen.len() - 1) as f32 / 60.0;
            other.feet = self.nav.inside(other.feet + flat(other.velocity) * late);
        }
        let chasing = usize::from(s.game.chaser) == me;
        if self.ticks == 0 {
            self.mark = r.feet;
            self.point = r.feet;
        }
        // On time, and before it would stop at a point on the way.
        let near = flat(self.point - r.feet).length() < NEAR;
        if near || self.ticks.is_multiple_of(REPLAN) {
            if chasing {
                self.chase(r, &other);
            } else {
                self.flee(r, &other);
            }
        }
        let gap = flat(other.feet - r.feet);
        let to = flat(self.point - r.feet);
        let arrived = to.length() < 0.2;
        self.watch_progress(r, arrived);
        self.ticks += 1;

        let mut dir = to.normalize_or_zero();
        let mut buttons = 0;
        if let Some((way, ticks)) = self.unstick {
            dir = way;
            // Pressed on the first tick only.
            buttons |= if ticks == UNSTICK_TICKS { JUMP_BIT } else { 0 };
            self.unstick = (ticks > 1).then_some((way, ticks - 1));
        } else if arrived {
            return InputFrame::default();
        }
        if self.ticks % SPRINT_CYCLE < self.skill.sprint {
            buttons |= SPRINT_BIT;
        }

        // Roll out of a big drop.
        if !r.grounded && r.velocity.y < -ROLL_FALL && self.skill.lead > 0.0 {
            buttons |= CROUCH_BIT;
        }
        let ready = r.grounded && r.action.is_none() && r.action_cooldown == 0 && !r.action_held;
        let level = (other.feet.y - r.feet.y).abs() < 0.6;
        if ready && level && chasing && gap.length() < self.skill.lunge {
            let ahead = flat(r.velocity).normalize_or_zero();
            if ahead.dot(gap.normalize_or_zero()) > 0.9 {
                buttons |= ACTION_BIT;
            }
        }
        let diving = matches!(other.action, Some(a) if a.kind == ActionKind::Lunge);
        if ready && diving && !chasing && gap.length() < self.skill.juke {
            // A juke goes to the side the stick points to.
            let side = gap.normalize_or_zero().cross(Vec3::Y);
            let side = if self.rng.next_u32() & 1 == 0 {
                side
            } else {
                -side
            };
            // Not out of the arena.
            let landing = r.feet + side * 2.0;
            dir = if self.nav.inside(landing) == landing {
                side
            } else {
                -side
            };
            buttons |= ACTION_BIT;
        }
        InputFrame {
            buttons,
            ..stick(self.nav.keep_in(r.feet, r.velocity, dir), s.view)
        }
    }

    fn chase(&mut self, r: &Runner, evader: &Runner) {
        // Aim ahead of a moving evader, less so the nearer it is.
        let gap = flat(evader.feet - r.feet).length();
        let lead = (gap / 10.0).min(self.skill.lead);
        let ahead = self.nav.inside(evader.feet + flat(evader.velocity) * lead);
        for target in [ahead, evader.feet] {
            if self.nav.walkable(r.feet, target) {
                self.point = target;
                return;
            }
        }
        let (Some(start), Some(mut goal)) = (self.nav.cell(r.feet), self.nav.cell(ahead)) else {
            self.point = evader.feet;
            return;
        };
        let routes = self.nav.routes(start, |_, _| true);
        if routes.cost[goal] == UNREACHED {
            // The evader is somewhere unreachable: wait as near as possible.
            goal = (0..self.nav.len())
                .filter(|&i| routes.cost[i] != UNREACHED)
                .min_by(|&a, &b| {
                    let d = |i| self.nav.position(i).distance_squared(evader.feet);
                    d(a).total_cmp(&d(b))
                })
                .unwrap_or(start);
        }
        self.point = self.nav.next_point(&routes, goal, r.feet);
    }

    fn flee(&mut self, r: &Runner, chaser: &Runner) {
        let away = flat(r.feet - chaser.feet).normalize_or(Vec3::X);
        let cells = (self.nav.cell(r.feet), self.nav.cell(chaser.feet));
        let (Some(start), Some(danger)) = cells else {
            self.point = self.nav.inside(r.feet + away * 2.0);
            return;
        };
        let threat = self.nav.routes(danger, |_, _| true).cost;
        // Only through cells it reaches before the chaser does, and without a
        // sharp turn at the start: that costs the speed that keeps it ahead.
        let running = flat(r.velocity);
        let routes = self.nav.routes(start, |i, cost| {
            let step = flat(self.nav.position(i) - r.feet);
            let sharp = running.length() > 4.0
                && step.length() < 1.6
                && step.dot(running) < 0.3 * step.length() * running.length();
            cost + COST_STEP / 2 < threat[i] && !sharp
        });
        // Head for where most of the ground it can still get to first lies:
        // each cell counts for the cell the route to it passes at `AHEAD`.
        let open = |i: usize| {
            let p = self.nav.position(i);
            let edge = (p.x.abs().max(p.z.abs()) - 7.0).max(0.0);
            let lead = (threat[i] - routes.cost[i]).min(6 * COST_STEP) as f32;
            lead / (1.0 + edge)
        };
        let mut ground = vec![0.0; self.nav.len()];
        for i in (0..self.nav.len()).filter(|&i| routes.cost[i] != UNREACHED) {
            ground[routes.passes(i, AHEAD)] += open(i);
        }
        // A little whim, so no two chases go the same way, and a liking for
        // the way it already runs: changing its mind costs time.
        let whim = [(); 16].map(|()| 1.0 + 0.3 * self.rng.next_f32());
        let ahead = running.normalize_or_zero();
        for (i, g) in ground.iter_mut().enumerate().filter(|(_, g)| **g > 0.0) {
            let way = flat(self.nav.position(i) - r.feet).normalize_or_zero();
            *g *= whim[i % 16] * (1.0 + 0.4 * way.dot(ahead).max(0.0));
        }
        ground[start] = 0.0;
        let goal = (0..self.nav.len())
            .max_by(|&a, &b| ground[a].total_cmp(&ground[b]).then(b.cmp(&a)))
            .unwrap_or(start);
        self.point = if ground[goal] == 0.0 {
            self.nav.inside(r.feet + away * 2.0)
        } else {
            self.nav.next_point(&routes, goal, r.feet)
        };
    }

    fn watch_progress(&mut self, r: &Runner, arrived: bool) {
        // Mid-move, lying after a lunge or where it wants to be is not stuck.
        if arrived || r.path.is_some() || r.action.is_some() {
            self.mark = r.feet + Vec3::Y * 100.0;
        }
        if !self.ticks.is_multiple_of(STUCK_TICKS) || self.ticks == 0 {
            return;
        }
        if r.feet.distance(self.mark) < STUCK_DISTANCE {
            let ways = [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z];
            let way = ways[(self.rng.next_u32() % 4) as usize];
            self.unstick = Some((way, UNSTICK_TICKS));
            self.times_stuck += 1;
        }
        self.mark = r.feet;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, GREYBOX};
    use crate::rules::{End, Rules};
    use crate::runner::{TUNING, Tuning};
    use crate::{ChaseSim, Simulation};

    enum Player {
        Cpu(Box<Cpu>),
        /// Runs straight at the evader, or straight away from the chaser.
        Baseline,
    }

    fn cpu(difficulty: Difficulty, seed: u64) -> Player {
        let nav = Nav::new(&Arena::from_ron(GREYBOX).unwrap()).unwrap();
        Player::Cpu(Box::new(Cpu::new(nav, difficulty, seed)))
    }

    impl Player {
        fn input(&mut self, s: &SimState, me: usize) -> InputFrame {
            match self {
                Player::Cpu(c) => c.input(s, me),
                Player::Baseline => {
                    let gap = flat(s.runners[1 - me].feet - s.runners[me].feet);
                    let chasing = usize::from(s.game.chaser) == me;
                    let dir = if chasing { gap } else { -gap }.normalize_or_zero();
                    InputFrame {
                        buttons: SPRINT_BIT,
                        ..stick(dir, s.view)
                    }
                }
            }
        }
    }

    /// Plays a match out, at most `limit` ticks of it, and returns it with
    /// how often the CPUs got stuck.
    fn play(players: &mut [Player; 2], rules: Rules, seed: u64, limit: u32) -> (SimState, u32) {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new_match(&arena, tuning, seed, rules).unwrap();
        for _ in 0..limit {
            if matches!(sim.state.game.phase, Phase::Over { .. }) {
                break;
            }
            let inputs = [0, 1].map(|i| players[i].input(&sim.state, i));
            sim.step(&inputs);
        }
        let stuck = players
            .iter()
            .map(|p| match p {
                Player::Cpu(c) => c.times_stuck,
                Player::Baseline => 0,
            })
            .sum();
        (sim.state, stuck)
    }

    /// One 60 s chase: how it ended, when, and how often a CPU got stuck.
    fn chase(chaser: Player, evader: Player, seed: u64) -> (End, u16, u32) {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new_match(&arena, tuning, seed, Rules::QUICK).unwrap();
        let c = usize::from(sim.state.game.chaser);
        let mut players = [chaser, evader];
        loop {
            let mut inputs = [InputFrame::default(); 2];
            inputs[c] = players[0].input(&sim.state, c);
            inputs[1 - c] = players[1].input(&sim.state, 1 - c);
            let before = sim.state.game.phase;
            sim.step(&inputs);
            if let (Phase::Chase(t), Some(end)) = (before, sim.state.game.last) {
                let stuck = players.iter().map(|p| match p {
                    Player::Cpu(c) => c.times_stuck,
                    Player::Baseline => 0,
                });
                return (end, t, stuck.sum());
            }
        }
    }

    /// The M6 acceptance: 50 matches, all played out, nobody stuck for long.
    /// Shorter chases than the game's, so the check stays quick.
    #[test]
    fn fifty_matches_finish_without_getting_stuck() {
        let rules = Rules {
            chases: 2,
            chase_ticks: 10 * 60,
            ready_ticks: 2,
            best_of: 1,
        };
        std::thread::scope(|scope| {
            for part in 0..5 {
                scope.spawn(move || {
                    let mut stuck = 0;
                    for seed in (0..50).filter(|s| s % 5 == part) {
                        let level = |i: u64| Difficulty::ALL[(i % 3) as usize];
                        let mut p = [cpu(level(seed), seed), cpu(level(seed / 3), seed + 100)];
                        // Ties go to sudden death, so allow for some of it.
                        let (s, n) = play(&mut p, rules, seed, 40 * 600);
                        let over = matches!(s.game.phase, Phase::Over { .. });
                        assert!(over || s.game.sudden_death.is_some(), "match {seed}");
                        assert!(s.game.played >= 2, "match {seed}");
                        stuck += n;
                    }
                    assert!(stuck <= 5, "stuck {stuck} times in 10 matches");
                });
            }
        });
    }

    #[test]
    fn hard_beats_the_baseline_and_easy() {
        for seed in 0..4 {
            let (end, ..) = chase(cpu(Difficulty::Hard, seed), cpu(Difficulty::Easy, 9), seed);
            assert_eq!(end, End::Tagged, "seed {seed}");
        }
        let lasted = |d, seed| {
            let (end, t, _) = chase(Player::Baseline, cpu(d, seed), seed);
            assert_ne!(end, End::EvaderOut);
            u32::from(t)
        };
        let total = |d| (0..4).map(|seed| lasted(d, seed)).sum::<u32>();
        let (easy, hard) = (total(Difficulty::Easy), total(Difficulty::Hard));
        assert!(
            hard > 2 * easy,
            "lasted {hard} ticks on hard, {easy} on easy"
        );
    }

    #[test]
    fn the_same_seed_plays_the_same() {
        let run = || chase(cpu(Difficulty::Hard, 5), cpu(Difficulty::Normal, 6), 7);
        assert_eq!(run(), run());
    }

    /// Prints how the levels do against each other; for tuning them.
    /// `cargo test --release -p chase --lib cpu_table -- --ignored --nocapture`
    #[test]
    #[ignore = "a report, not a check"]
    fn cpu_table() {
        let names = ["base", "easy", "normal", "hard"];
        let make = |i: usize, seed| match i {
            0 => Player::Baseline,
            i => cpu(Difficulty::ALL[i - 1], seed),
        };
        println!("chaser v evader: tagged survived evader-out chaser-out, mean seconds to a tag");
        std::thread::scope(|scope| {
            for (a, b) in (0..4).flat_map(|a| (0..4).map(move |b| (a, b))) {
                scope.spawn(move || {
                    let (mut ends, mut time, mut stuck) = ([0; 4], 0, 0);
                    for seed in 0..20 {
                        let (end, t, s) = chase(make(a, seed), make(b, seed + 100), seed);
                        stuck += s;
                        let kinds = [End::Tagged, End::Survived, End::EvaderOut, End::ChaserOut];
                        ends[kinds.iter().position(|k| *k == end).unwrap()] += 1;
                        time += if end == End::Tagged { u32::from(t) } else { 0 };
                    }
                    let mean = time as f32 / 60.0 / ends[0].max(1) as f32;
                    println!(
                        "{:>6} v {:<6} {ends:?} {mean:.1} stuck {stuck}",
                        names[a], names[b]
                    );
                });
            }
        });
    }
}
