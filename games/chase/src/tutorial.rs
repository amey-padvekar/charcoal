//! The tutorial: player 1 learns one move at a time on the training course,
//! then to tag and to dodge against a slowed-down CPU. Runs outside the sim,
//! in practice: it watches the state for each move and only swaps the roles.

use charcoal_math::Vec3;
use charcoal_renderer::Text;

use crate::cpu::{Cpu, Difficulty};
use crate::nav::Nav;
use crate::rules::Phase;
use crate::runner::{ActionKind, Move, Runner, SPRINT_BIT, view_basis};
use crate::{ChaseSim, SimState};
use charcoal_core::InputFrame;

const WHITE: [f32; 4] = [0.9, 0.9, 0.92, 1.0];
const DIM: [f32; 4] = [0.45, 0.47, 0.52, 1.0];
const GOOD: [f32; 4] = [0.4, 0.95, 0.45, 1.0];
const RED: [f32; 4] = [1.0, 0.25, 0.2, 1.0];

/// How near the ring counts as there, in metres.
const THERE: f32 = 0.7;
/// A lunge or a dodge counts with the other runner this near.
const CLOSE: f32 = 3.0;
/// How long to stay free in the last lesson, in ticks.
const EVADE_TICKS: u32 = 15 * 60;
/// How long a message shows, in ticks.
const MESSAGE_TICKS: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lesson {
    Run,
    Vault,
    Climb,
    Jump,
    Hang,
    Roll,
    WallRun,
    WallJump,
    Slide,
    Lunge,
    Tag,
    Dodge,
    Evade,
}

const LESSONS: [Lesson; 13] = [
    Lesson::Run,
    Lesson::Vault,
    Lesson::Climb,
    Lesson::Jump,
    Lesson::Hang,
    Lesson::Roll,
    Lesson::WallRun,
    Lesson::WallJump,
    Lesson::Slide,
    Lesson::Lunge,
    Lesson::Tag,
    Lesson::Dodge,
    Lesson::Evade,
];

/// Directions of the course's three lanes (`assets/arenas/training.ron`).
const LANE_1: Vec3 = Vec3::X;
const LANE_2: Vec3 = Vec3::Z;
const LANE_3: Vec3 = Vec3::NEG_X;

impl Lesson {
    /// What to do, in two short lines.
    fn text(self) -> (&'static str, [&'static str; 2]) {
        match self {
            Lesson::Run => ("RUN", ["RUN TO THE WHITE RING", "WASD (PAD: STICK)"]),
            Lesson::Vault => (
                "VAULT",
                ["RUN STRAIGHT INTO THE LOW WALL", "YOU VAULT IT BY YOURSELF"],
            ),
            Lesson::Climb => (
                "CLIMB",
                ["RUN STRAIGHT INTO THE BLOCK", "YOU CLIMB IT BY YOURSELF"],
            ),
            Lesson::Jump => (
                "JUMP",
                [
                    "JUMP OVER THE HURDLE: SPACE (PAD: SOUTH)",
                    "HOLD IT TO JUMP HIGHER",
                ],
            ),
            Lesson::Hang => (
                "LEDGE GRAB",
                [
                    "RUN AND JUMP AT THE TALL BLOCK",
                    "KEEP PUSHING: YOU GRAB THE EDGE AND CLIMB",
                ],
            ),
            Lesson::Roll => (
                "LANDING ROLL",
                [
                    "RUN OFF THE FAR SIDE OF THE TALL BLOCK",
                    "PRESS C (PAD: EAST) JUST BEFORE YOU LAND",
                ],
            ),
            Lesson::WallRun => (
                "WALL RUN",
                [
                    "RUN CLOSE BESIDE THE LONG WALL",
                    "JUMP AND KEEP RUNNING ALONG IT",
                ],
            ),
            Lesson::WallJump => (
                "WALL JUMP",
                ["RUN ALONG THE WALL AGAIN", "JUMP ONCE MORE TO KICK OFF IT"],
            ),
            Lesson::Slide => (
                "SLIDE",
                [
                    "RUN AT THE LOW BAR PAST THE RAMP",
                    "PRESS C (PAD: EAST) TO SLIDE UNDER IT",
                ],
            ),
            Lesson::Lunge => (
                "LUNGE",
                [
                    "RUN AT THE BLUE RUNNER",
                    "PRESS F (PAD: WEST) WHEN YOU ARE CLOSE",
                ],
            ),
            Lesson::Tag => (
                "TAG",
                [
                    "YOU CHASE: TOUCH THE BLUE RUNNER",
                    "A MISSED LUNGE LEAVES YOU LYING DOWN",
                ],
            ),
            Lesson::Dodge => (
                "DODGE",
                [
                    "BLUE CHASES YOU: LET IT COME CLOSE",
                    "THEN STEP ASIDE WITH F (PAD: WEST)",
                ],
            ),
            Lesson::Evade => (
                "GET AWAY",
                [
                    "DO NOT GET TAGGED FOR 15 SECONDS",
                    "USE EVERYTHING YOU LEARNED",
                ],
            ),
        }
    }

    /// Where the course wants the runner, and the way to run there.
    fn goal(self) -> Option<(Vec3, Vec3)> {
        let at = |x, z, way| Some((Vec3::new(x, 0.0, z), way));
        match self {
            Lesson::Run => at(-8.5, -4.5, LANE_2),
            Lesson::Vault => at(-5.0, -8.0, LANE_1),
            Lesson::Climb => at(-1.5, -8.0, LANE_1),
            Lesson::Jump => at(3.2, -8.0, LANE_1),
            Lesson::Hang => at(5.5, -8.0, LANE_1),
            Lesson::Roll => at(7.3, -8.0, LANE_1),
            Lesson::WallRun | Lesson::WallJump => at(8.25, 1.5, LANE_2),
            Lesson::Slide => at(-4.5, 6.0, LANE_3),
            Lesson::Lunge | Lesson::Tag | Lesson::Dodge | Lesson::Evade => None,
        }
    }

    /// The chaser, in the lessons that start from the spawns with a role.
    fn chaser(self) -> Option<u8> {
        match self {
            Lesson::Run | Lesson::Tag => Some(0),
            Lesson::Dodge | Lesson::Evade => Some(1),
            _ => None,
        }
    }

    /// Whether the other runner moves.
    fn opponent(self) -> bool {
        matches!(self, Lesson::Tag | Lesson::Dodge | Lesson::Evade)
    }

    fn done(self, before: &Runner, s: &SimState, ticks: u32) -> bool {
        let (a, b) = (before, &s.runners[0]);
        let close = b.feet.distance(s.runners[1].feet) < CLOSE;
        let began = |kind| {
            b.action.is_some_and(|n| n.kind == kind) && a.action.is_none_or(|o| o.kind != kind)
        };
        let path = |kind| a.path.is_none() && b.path.is_some_and(|p| p.kind == kind);
        match self {
            Lesson::Run => self
                .goal()
                .is_some_and(|(at, _)| at.distance(b.feet) < THERE),
            Lesson::Vault => path(Move::Vault),
            Lesson::Climb => path(Move::Climb),
            Lesson::Jump => b.jump_rising && !a.jump_rising,
            Lesson::Hang => a.hang.is_some() && path(Move::Climb),
            Lesson::Roll => began(ActionKind::Roll),
            Lesson::WallRun => b.wall_run.is_some() && a.wall_run.is_none(),
            Lesson::WallJump => {
                b.last_wall_jump != a.last_wall_jump && b.last_wall_jump != Vec3::ZERO
            }
            Lesson::Slide => b.slide_ticks > 0 && a.slide_ticks == 0,
            Lesson::Lunge => close && began(ActionKind::Lunge),
            Lesson::Tag => s.tagged,
            Lesson::Dodge => close && began(ActionKind::Juke),
            Lesson::Evade => ticks >= EVADE_TICKS,
        }
    }
}

/// The WASD keys that run in world direction `way` in `view`; `along_walls`
/// if single keys run along the walls (`main.rs`).
fn keys(way: Vec3, view: u8, along_walls: bool) -> String {
    let (mut right, mut away) = view_basis(view);
    if along_walls {
        (right, away) = (right - away, right + away);
    }
    let (x, y) = (way.dot(right), way.dot(away));
    let held: Vec<&str> = [(y, "W"), (-y, "S"), (-x, "A"), (x, "D")]
        .into_iter()
        .filter(|(push, _)| *push > 0.3)
        .map(|(_, key)| key)
        .collect();
    held.join("+")
}

pub struct Tutorial {
    /// Index into `LESSONS`; past the end once all are done.
    lesson: usize,
    /// Ticks into this try of the lesson.
    ticks: u32,
    message: Option<(&'static str, [f32; 4], u32)>,
    cpu: Cpu,
}

impl Tutorial {
    /// Starts at the first lesson. `sim` is practice on the training course.
    pub fn new(nav: Nav, seed: u64, sim: &mut ChaseSim) -> Self {
        let mut t = Tutorial {
            lesson: 0,
            ticks: 0,
            message: None,
            cpu: Cpu::new(nav, Difficulty::Easy, seed),
        };
        t.begin(0, sim);
        t
    }

    fn current(&self) -> Option<Lesson> {
        LESSONS.get(self.lesson).copied()
    }

    pub fn finished(&self) -> bool {
        self.current().is_none()
    }

    fn begin(&mut self, lesson: usize, sim: &mut ChaseSim) {
        self.lesson = lesson;
        self.ticks = 0;
        if let Some(chaser) = self.current().and_then(Lesson::chaser) {
            sim.set_roles(chaser);
            // Practice is never in a chase, so this makes the CPU forget.
            self.cpu.input(&sim.state, 1);
        }
    }

    pub fn restart(&mut self, sim: &mut ChaseSim) {
        self.message = None;
        self.begin(0, sim);
    }

    /// Goes on to the next lesson without the move.
    pub fn skip(&mut self, sim: &mut ChaseSim) {
        if !self.finished() {
            self.message = None;
            self.begin(self.lesson + 1, sim);
        }
    }

    /// The other runner's input for the next tick.
    pub fn opponent(&mut self, s: &SimState) -> InputFrame {
        let Some(lesson) = self.current().filter(|l| l.opponent()) else {
            return InputFrame::default();
        };
        let mut s = s.clone();
        s.game.phase = Phase::Chase(0);
        let mut input = self.cpu.input(&s, 1);
        if lesson != Lesson::Evade {
            input.buttons &= !SPRINT_BIT;
        }
        input
    }

    /// Call after each tick. Returns true when a lesson was just learned.
    pub fn update(&mut self, before: &SimState, sim: &mut ChaseSim) -> bool {
        self.ticks += 1;
        if let Some((_, _, left)) = &mut self.message {
            *left -= 1;
            if *left == 0 {
                self.message = None;
            }
        }
        let Some(lesson) = self.current() else {
            return false;
        };
        if lesson.done(&before.runners[0], &sim.state, self.ticks) {
            self.message = Some(("GOOD!", GOOD, MESSAGE_TICKS));
            self.begin(self.lesson + 1, sim);
            return true;
        }
        if lesson.chaser() == Some(1) && sim.state.tagged {
            self.message = Some(("TAGGED! TRY AGAIN", RED, MESSAGE_TICKS));
            self.begin(self.lesson, sim);
        }
        false
    }

    /// Whether the camera has to show the other runner too.
    pub fn shows_opponent(&self) -> bool {
        self.current().is_none_or(|l| l.goal().is_none())
    }

    /// A point above the spot to run to, for the ring that marks it.
    pub fn target(&self) -> Option<Vec3> {
        let (at, _) = self.current()?.goal()?;
        Some(at + Vec3::Y * 4.0)
    }

    /// The instructions, for a grid `cols` wide.
    pub fn text(&self, view: u8, cols: u32, along_walls: bool) -> Vec<Text> {
        let mut out = Vec::new();
        let mut line = |row: i32, s: String, color| {
            let s = format!(" {s} ");
            out.push(Text {
                col: (cols as i32 - s.chars().count() as i32) / 2,
                row,
                text: s,
                color,
            });
        };
        let Some(lesson) = self.current() else {
            line(1, "TUTORIAL COMPLETE".into(), GOOD);
            line(2, "NOW TRY VS CPU ON EASY".into(), WHITE);
            line(-2, "ENTER (PAD: NORTH): TITLE SCREEN".into(), WHITE);
            return out;
        };
        let (name, [first, second]) = lesson.text();
        let (n, all) = (self.lesson + 1, LESSONS.len());
        line(0, format!("TUTORIAL {n}/{all}: {name}"), DIM);
        line(1, first.into(), WHITE);
        line(2, second.into(), WHITE);
        if let Some((_, way)) = lesson.goal() {
            line(
                3,
                format!("THIS WAY: {}", keys(way, view, along_walls)),
                DIM,
            );
        } else if lesson == Lesson::Evade {
            let left = EVADE_TICKS.saturating_sub(self.ticks).div_ceil(60);
            line(3, format!("{left} SECONDS LEFT"), WHITE);
        }
        if let Some((message, color, _)) = self.message {
            line(5, message.into(), color);
        }
        line(-2, "ENTER (PAD: NORTH): SKIP   ESC: PAUSE".into(), DIM);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, TRAINING};
    use crate::runner::{ACTION_BIT, TUNING, Tuning};
    use charcoal_core::{Replay, Simulation};

    fn start() -> (Tutorial, ChaseSim) {
        let arena = Arena::from_ron(TRAINING).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new(&arena, tuning, 1).unwrap();
        let t = Tutorial::new(Nav::new(&arena).unwrap(), 1, &mut sim);
        (t, sim)
    }

    fn tick(t: &mut Tutorial, sim: &mut ChaseSim, input: InputFrame) -> bool {
        let before = sim.state.clone();
        let other = t.opponent(&sim.state);
        sim.step(&[input, other]);
        t.update(&before, sim)
    }

    fn skip_to(t: &mut Tutorial, sim: &mut ChaseSim, lesson: Lesson) {
        while t.current() != Some(lesson) {
            t.skip(sim);
        }
    }

    #[test]
    fn running_the_course_teaches_every_move() {
        // The course bot's recording does each move once, in course order.
        let bytes = include_bytes!("../tests/golden/training.replay");
        let replay = Replay::read_from(bytes.as_slice()).unwrap();
        let (mut t, mut sim) = start();
        skip_to(&mut t, &mut sim, Lesson::Vault);
        for inputs in replay.ticks() {
            tick(&mut t, &mut sim, inputs[0]);
        }
        assert_eq!(t.current(), Some(Lesson::Lunge));
    }

    #[test]
    fn the_first_ring_is_reached_by_the_hinted_keys() {
        let (mut t, mut sim) = start();
        // S+A in the starting view.
        let input = InputFrame {
            buttons: SPRINT_BIT,
            move_x: -127,
            move_y: -127,
        };
        assert_eq!(keys(LANE_2, 0, false), "S+A");
        assert!((0..120).any(|_| tick(&mut t, &mut sim, input)));
    }

    #[test]
    fn a_player_can_finish_the_chase_lessons() {
        let (mut t, mut sim) = start();
        skip_to(&mut t, &mut sim, Lesson::Lunge);
        let nav = Nav::new(&Arena::from_ron(TRAINING).unwrap()).unwrap();
        let mut player = Cpu::new(nav, Difficulty::Hard, 5);
        for _ in 0..3 * 60 * 60 {
            let mut s = sim.state.clone();
            s.game.phase = Phase::Chase(0);
            let mut input = player.input(&s, 0);
            if t.current() == Some(Lesson::Dodge) {
                // As told: wait for the chaser, then step aside.
                let gap = s.runners[0].feet.distance(s.runners[1].feet);
                let buttons = if gap < 2.0 { ACTION_BIT } else { 0 };
                input = InputFrame {
                    buttons,
                    ..InputFrame::default()
                };
            }
            if tick(&mut t, &mut sim, input) {
                player.input(&sim.state, 0);
            }
            if t.finished() {
                return;
            }
        }
        panic!("stuck at {:?}", t.current());
    }

    #[test]
    fn being_tagged_starts_the_lesson_over() {
        let (mut t, mut sim) = start();
        skip_to(&mut t, &mut sim, Lesson::Evade);
        let spawn = sim.state.runners[0].feet;
        for _ in 0..EVADE_TICKS {
            tick(&mut t, &mut sim, InputFrame::default());
            if t.message.is_some() {
                assert_eq!(t.current(), Some(Lesson::Evade));
                assert_eq!((t.ticks, sim.state.tagged), (0, false));
                assert_eq!(sim.state.runners[0].feet, spawn);
                return;
            }
        }
        panic!("the CPU never tagged a runner standing still");
    }

    #[test]
    fn hints_follow_the_view_and_text_fits() {
        assert_eq!(keys(LANE_1, 0, false), "S+D");
        assert_eq!(keys(LANE_3, 0, false), "W+A");
        assert_eq!(keys(LANE_1, 2, false), "W+A");
        // Along the walls, one key does.
        assert_eq!(keys(LANE_1, 0, true), "D");
        assert_eq!(keys(LANE_2, 0, true), "S");
        assert_eq!(keys(LANE_3, 0, true), "A");
        let (mut t, mut sim) = start();
        loop {
            let shown = t.text(0, 48, false);
            assert!(shown.iter().all(|l| l.col >= 0), "{shown:?}");
            if t.finished() {
                break;
            }
            t.skip(&mut sim);
        }
    }
}
