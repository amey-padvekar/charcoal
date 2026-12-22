//! Chase-tag game.
//!
//! `arena` loads the RON arena and builds its static colliders; `runner` is
//! the kinematic parkour controller; `view` turns the arena and runners into
//! greybox meshes and the isometric camera. [`ChaseSim`] is the deterministic
//! simulation (ADR-0001 D5, D6): [`SimState`] is everything a rollback
//! snapshots, and the static world and tuning stay outside it.

pub mod arena;
pub mod cpu;
pub mod editor;
pub mod first_person;
pub mod hud;
pub mod levels;
pub mod mannequin;
pub mod menu;
pub mod nav;
pub mod profile;
pub mod rules;
pub mod runner;
pub mod runner_cam;
pub mod sound;
pub mod tag;
pub mod tutorial;
pub mod view;

use charcoal_core::{Checksum, InputFrame, Pcg32, Simulation};
use charcoal_math::Vec3;
use charcoal_physics::StaticWorld;

use arena::{Arena, ArenaError};
use rules::{End, Match, Phase, Rules};
use runner::{JUMP_BIT, Runner, Tuning, VIEW_LEFT_BIT, VIEW_RIGHT_BIT, VIEWS};

/// Everything a rollback would snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct SimState {
    pub tick: u32,
    /// Unused by movement; chase rules (M4) draw from it.
    pub rng: Pcg32,
    pub runners: [Runner; 2],
    /// Shared camera view, `0..VIEWS` (ADR-0002); controls follow it.
    pub view: u8,
    /// Each player's view and jump buttons held last tick: turns and the
    /// rematch fire on the press.
    pub buttons_held: [u16; 2],
    /// Roles, timer and score. In practice only `game.chaser` is used.
    pub game: Match,
    /// Each runner's hand tips last tick, the start of this tick's hand sweep.
    pub hands: [[Vec3; 2]; 2],
    /// Set on the tick the chaser's hand touches the evader. In a match the
    /// tag ends the chase and the reset clears it; in practice it stays set.
    pub tagged: bool,
    /// A hand is within near-miss range and has not touched yet.
    pub near: bool,
    /// Ticks left to show the last near miss.
    pub near_flash: u8,
}

/// How long the HUD shows a near miss, in ticks.
const NEAR_FLASH: u8 = 45;

pub struct ChaseSim {
    pub state: SimState,
    world: StaticWorld,
    tuning: Tuning,
    bounds_half: f32,
    spawns: [Vec3; 2],
    /// Match rules, or `None` for practice: no timer or score, and the
    /// arena bounds are invisible walls instead of a lost chase.
    rules: Option<Rules>,
}

impl ChaseSim {
    /// The match rules, or `None` in practice.
    pub fn rules(&self) -> Option<&Rules> {
        self.rules.as_ref()
    }

    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    /// Swaps the tuning, for hot reload. Tuning is not `SimState`, so a
    /// change takes effect on the next tick and replays made before it no
    /// longer match.
    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
    }

    /// Practice: runners start on the arena's first two spawns, runner 0
    /// chases, and nothing ends.
    pub fn new(arena: &Arena, tuning: Tuning, seed: u64) -> Result<Self, ArenaError> {
        let spawns = [0, 1].map(|i| Vec3::from(arena.spawns[i]));
        let runners = spawns.map(Runner::at);
        Ok(Self {
            state: SimState {
                tick: 0,
                rng: Pcg32::new(seed, 0),
                hands: runners.map(|r| tag::hands(&r, &tuning)),
                runners,
                view: arena.view,
                buttons_held: [0; 2],
                game: Match::new(0, &Rules::MATCH),
                tagged: false,
                near: false,
                near_flash: 0,
            },
            world: arena.world()?,
            tuning,
            bounds_half: arena.bounds_half,
            spawns,
            rules: None,
        })
    }

    /// A match under `rules`. A coin toss from the sim's RNG picks the
    /// first chaser; the chaser always starts on the first spawn.
    pub fn new_match(
        arena: &Arena,
        tuning: Tuning,
        seed: u64,
        rules: Rules,
    ) -> Result<Self, ArenaError> {
        let mut sim = Self::new(arena, tuning, seed)?;
        sim.rules = Some(rules);
        sim.rematch(&rules);
        Ok(sim)
    }

    /// Puts the chaser on the first spawn and the evader on the second, at rest.
    fn reset_runners(&mut self) {
        let s = &mut self.state;
        let chaser = usize::from(s.game.chaser);
        s.runners[chaser] = Runner::at(self.spawns[0]);
        s.runners[1 - chaser] = Runner::at(self.spawns[1]);
        s.hands = s.runners.map(|r| tag::hands(&r, &self.tuning));
        s.tagged = false;
        s.near = false;
        s.near_flash = 0;
    }

    /// Practice: makes runner `chaser` the chaser and puts both back on the spawns.
    pub fn set_roles(&mut self, chaser: u8) {
        self.state.game.chaser = chaser;
        self.reset_runners();
    }

    /// Starts the match over (the series score stays), or resets practice.
    pub fn restart(&mut self) {
        match self.rules {
            Some(rules) => self.rematch(&rules),
            None => self.reset_runners(),
        }
    }

    /// The next match under the same rules: a new coin toss, a clean score.
    fn rematch(&mut self, rules: &Rules) {
        let chaser = (self.state.rng.next_u32() & 1) as u8;
        self.state.game = self.state.game.next(chaser, rules);
        self.reset_runners();
    }
}

impl Simulation for ChaseSim {
    fn step(&mut self, inputs: &[InputFrame]) {
        let s = &mut self.state;
        // Either player can orbit the camera; controls follow from this tick on.
        let mut jump_pressed = false;
        for (held, input) in s.buttons_held.iter_mut().zip(inputs) {
            let down = input.buttons & (VIEW_LEFT_BIT | VIEW_RIGHT_BIT | JUMP_BIT);
            let pressed = down & !*held;
            if pressed & VIEW_RIGHT_BIT != 0 {
                s.view = (s.view + 1) % VIEWS;
            }
            if pressed & VIEW_LEFT_BIT != 0 {
                s.view = (s.view + VIEWS - 1) % VIEWS;
            }
            jump_pressed |= pressed & JUMP_BIT != 0;
            *held = down;
        }
        // In a match, runners stand frozen while waiting and once it is over.
        let frozen = self.rules.is_some() && !matches!(s.game.phase, Phase::Chase(_));
        let walls = self.rules.is_none().then_some(self.bounds_half);
        let chaser = usize::from(s.game.chaser);
        for (i, (r, input)) in s.runners.iter_mut().zip(inputs).enumerate() {
            if frozen {
                break;
            }
            let before = *r;
            let chasing = i == chaser;
            runner::step(r, input, s.view, &self.world, &self.tuning, walls, chasing);
            let moved = Vec3::new(r.feet.x - before.feet.x, 0.0, r.feet.z - before.feet.z).length();
            let speed = Vec3::new(r.velocity.x, 0.0, r.velocity.z).length();
            r.phase = (r.phase + moved / mannequin::stride(speed, &self.tuning)).fract();
            s.game.stats[i].moves += runner::moves_started(&before, r);
        }
        // Hand tags: the chaser's hands, swept from last tick, against the evader's body.
        let now = s.runners.map(|r| tag::hands(&r, &self.tuning));
        let (chaser, evader) = (usize::from(s.game.chaser), usize::from(s.game.evader()));
        let (feet, height) = (s.runners[evader].feet, tag::body_height(&s.runners[evader]));
        let (from, to) = (s.hands[chaser], now[chaser]);
        let within = |gap| (0..2).any(|h| tag::within(from[h], to[h], feet, height, gap));
        s.near_flash = s.near_flash.saturating_sub(1);
        if within(0.0) {
            s.tagged = true;
            s.near = false;
        } else if !frozen && within(tag::NEAR_MISS) {
            s.near = true;
        } else if s.near && !within(tag::NEAR_CLEAR) {
            s.near = false;
            s.near_flash = NEAR_FLASH;
            s.game.stats[evader].near_misses += 1;
        }
        s.hands = now;

        if let Some(rules) = self.rules {
            let g = &mut s.game;
            let out = |i: usize| {
                let f = s.runners[i].feet;
                f.x.abs() > self.bounds_half || f.z.abs() > self.bounds_half
            };
            if matches!(g.phase, Phase::Chase(_)) && s.tagged {
                g.end(End::Tagged, &rules);
            } else if matches!(g.phase, Phase::Chase(_)) && out(evader) {
                g.end(End::EvaderOut, &rules);
            } else if matches!(g.phase, Phase::Chase(_)) && out(chaser) {
                g.end(End::ChaserOut, &rules);
            } else {
                g.tick(&rules);
            }
            if g.phase == Phase::Ready(rules.ready_ticks) {
                self.reset_runners();
            } else if jump_pressed && matches!(g.phase, Phase::Over { wait: 0, .. }) {
                self.rematch(&rules);
            }
        }
        self.state.tick += 1;
    }

    fn checksum(&self) -> u64 {
        let s = &self.state;
        let mut c = Checksum::new();
        c.write_u32(s.tick);
        let (state, inc) = s.rng.state();
        c.write_u64(state);
        c.write_u64(inc);
        c.write_u8(s.view);
        c.write_u32(u32::from(s.buttons_held[0]) | u32::from(s.buttons_held[1]) << 16);
        for r in &s.runners {
            for v in [r.feet, r.velocity, r.ground_normal] {
                c.write_f32(v.x);
                c.write_f32(v.y);
                c.write_f32(v.z);
            }
            c.write_f32(r.heading);
            c.write_u8(u8::from(r.grounded) | u8::from(r.jump_held) << 1);
            c.write_u8(r.coyote);
            c.write_u8(r.jump_buffer);
            c.write_u8(r.regrab);
            c.write_f32(r.phase);
            c.write_u8(u8::from(r.jump_rising));
            c.write_u8(u8::from(r.crouch_held));
            c.write_u8(u8::from(r.crouched));
            c.write_u8(r.slide_ticks);
            match r.action {
                None => c.write_u8(0),
                Some(a) => {
                    c.write_u8(1 + a.kind as u8);
                    c.write_u8(a.ticks);
                }
            }
            c.write_u8(u8::from(r.action_held));
            c.write_u8(r.action_cooldown);
            c.write_u8(r.roll_buffer);
            c.write_u8(r.wall_cooldown);
            c.write_u8(r.wall_ticks);
            for v in [r.wall_normal, r.last_wall_jump] {
                c.write_f32(v.x);
                c.write_f32(v.y);
                c.write_f32(v.z);
            }
            match r.wall_run {
                None => c.write_u8(0),
                Some(w) => {
                    c.write_u8(1);
                    for v in [w.normal, w.dir] {
                        c.write_f32(v.x);
                        c.write_f32(v.y);
                        c.write_f32(v.z);
                    }
                    c.write_u8(w.ticks);
                }
            }
            match r.hang {
                None => c.write_u8(0),
                Some(h) => {
                    c.write_u8(1);
                    c.write_f32(h.dir.x);
                    c.write_f32(h.dir.y);
                    c.write_f32(h.dir.z);
                    c.write_f32(h.top);
                    c.write_u8(h.ticks);
                }
            }
            match r.path {
                None => c.write_u8(0),
                Some(v) => {
                    c.write_u8(match v.kind {
                        runner::Move::Vault => 1,
                        runner::Move::Climb => 2,
                    });
                    for p in [v.from, v.over, v.to, v.exit] {
                        c.write_f32(p.x);
                        c.write_f32(p.y);
                        c.write_f32(p.z);
                    }
                    c.write_u8(v.tick);
                    c.write_u8(v.rise_ticks);
                    c.write_u8(v.ticks);
                }
            }
        }
        let g = &s.game;
        let (phase, ticks) = match g.phase {
            Phase::Ready(t) => (0, t),
            Phase::Chase(t) => (1, t),
            Phase::Over { winner, wait } => (2, u16::from(winner) << 8 | u16::from(wait)),
        };
        c.write_u8(phase);
        c.write_u32(u32::from(ticks));
        c.write_u8(g.chaser);
        c.write_u8(g.played);
        c.write_u8(g.score[0]);
        c.write_u8(g.score[1]);
        let sd = g.sudden_death.map_or([u32::MAX; 2], |sd| {
            sd.map(|e| e.map_or(u32::MAX - 1, u32::from))
        });
        c.write_u32(sd[0]);
        c.write_u32(sd[1]);
        c.write_u8(g.last.map_or(0, |e| e as u8 + 1));
        c.write_u8(g.streak);
        c.write_u8(g.wins[0]);
        c.write_u8(g.wins[1]);
        for st in &g.stats {
            c.write_u32(u32::from(st.longest_evasion));
            c.write_u32(st.fastest_tag.map_or(u32::MAX, u32::from));
            c.write_u32(u32::from(st.near_misses));
            c.write_u32(u32::from(st.moves));
        }
        c.write_u8(u8::from(s.tagged) | u8::from(s.near) << 1);
        c.write_u8(s.near_flash);
        for v in s.hands.iter().flatten() {
            c.write_f32(v.x);
            c.write_f32(v.y);
            c.write_f32(v.z);
        }
        c.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena::GREYBOX;
    use runner::{TUNING, view_basis};

    /// Greybox arena with both runners in the open south-west corner.
    fn sim_at(a: [f32; 2], b: [f32; 2]) -> ChaseSim {
        let text = GREYBOX.replace(
            "spawns: [(-7.5, 0.0, -7.5), (7.5, 0.0, 7.5)]",
            &format!(
                "spawns: [({}, 0.0, {}), ({}, 0.0, {})]",
                a[0], a[1], b[0], b[1]
            ),
        );
        ChaseSim::new(
            &Arena::from_ron(&text).unwrap(),
            Tuning::from_ron(TUNING).unwrap(),
            1,
        )
        .unwrap()
    }

    /// Stick input (view 0) toward a world direction.
    fn toward(dir: Vec3) -> InputFrame {
        let (right, away) = view_basis(0);
        InputFrame {
            buttons: 0,
            move_x: (dir.dot(right) * 127.0) as i8,
            move_y: (dir.dot(away) * 127.0) as i8,
        }
    }

    #[test]
    fn chaser_running_into_the_evader_tags_it() {
        let mut sim = sim_at([-4.5, -4.5], [-2.0, -4.5]);
        assert_eq!(sim.state.game.chaser, 0);
        let mut ticks = 0;
        while !sim.state.tagged {
            sim.step(&[toward(Vec3::X), InputFrame::default()]);
            ticks += 1;
            assert!(
                ticks < 120,
                "no tag; chaser at {:?}",
                sim.state.runners[0].feet
            );
        }
        // Tagged by a hand, before the bodies (0.6 m apart at contact) meet.
        let gap = sim.state.runners[1].feet.x - sim.state.runners[0].feet.x;
        assert!(gap > 0.3, "tagged at {gap} m");
    }

    #[test]
    fn a_hand_passing_close_is_one_near_miss() {
        // The chaser runs past, 0.8 m to the side: close, but no touch.
        // Twice as far out it is not even close.
        for (side, misses) in [(0.8, 1), (1.6, 0)] {
            let mut sim = sim_at([-4.5, -4.5], [-3.2, -4.5 - side]);
            let mut flashed = false;
            for _ in 0..45 {
                sim.step(&[toward(Vec3::X), InputFrame::default()]);
                flashed |= sim.state.near_flash > 0;
            }
            assert!(!sim.state.tagged);
            assert_eq!(sim.state.game.stats[1].near_misses, misses, "side {side}");
            assert_eq!(flashed, misses > 0);
        }
    }

    #[test]
    fn a_lunge_tags_from_out_of_reach_or_falls_short() {
        let lunge = InputFrame {
            buttons: runner::ACTION_BIT,
            ..toward(Vec3::X)
        };
        let idle = InputFrame::default();
        for (gap, reaches) in [(2.3, true), (4.5, false)] {
            let mut sim = sim_at([-4.5, -4.5], [-4.5 + gap, -4.5]);
            sim.step(&[idle, idle]);
            assert!(!sim.state.tagged);
            sim.step(&[lunge, idle]);
            for _ in 0..60 {
                sim.step(&[idle, idle]);
            }
            assert_eq!(sim.state.tagged, reaches, "gap {gap} m");
        }
    }

    #[test]
    fn no_tag_out_of_reach_or_by_the_evader() {
        // Side by side 1.5 m apart, running the same way: never in reach.
        let mut sim = sim_at([-4.5, -4.5], [-4.5, -3.0]);
        for _ in 0..90 {
            sim.step(&[toward(Vec3::X), toward(Vec3::X)]);
        }
        assert!(!sim.state.tagged);
        // The evader running into the chaser does not tag anyone, and
        // standing still the chaser's hands hang by its own hips.
        let mut sim = sim_at([-2.0, -4.5], [-4.5, -4.5]);
        let mut first = None;
        for tick in 0..60 {
            sim.step(&[InputFrame::default(), toward(Vec3::X)]);
            if sim.state.tagged && first.is_none() {
                first = Some((tick, sim.state.runners[1].feet));
            }
        }
        // Contact happens only when the evader's body reaches the chaser's hands.
        if let Some((_, feet)) = first {
            assert!(
                sim.state.runners[0].feet.x - feet.x < 0.75,
                "tag from too far: {feet:?}"
            );
        }
    }

    #[test]
    fn view_button_turns_the_view_once_per_press() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let mut sim = ChaseSim::new(&arena, Tuning::from_ron(TUNING).unwrap(), 1).unwrap();
        assert_eq!(sim.state.view, arena.view);
        let button = |buttons| InputFrame {
            buttons,
            ..InputFrame::default()
        };
        let (right, left, idle) = (button(VIEW_RIGHT_BIT), button(VIEW_LEFT_BIT), button(0));
        sim.step(&[right, idle]);
        sim.step(&[right, idle]);
        assert_eq!(sim.state.view, 1, "holding does not keep turning");
        sim.step(&[idle, right]);
        assert_eq!(sim.state.view, 2, "either player turns it");
        for _ in 0..2 {
            sim.step(&[idle, idle]);
            sim.step(&[right, idle]);
        }
        assert_eq!(sim.state.view, 0, "wraps after four views");
        sim.step(&[left, idle]);
        assert_eq!(sim.state.view, 3, "left turns back, wrapping below 0");
    }
}
