//! Chase-tag game.
//!
//! `arena` loads the RON arena and builds its static colliders; `runner` is
//! the kinematic parkour controller; `view` turns the arena and runners into
//! greybox meshes and the isometric camera. [`ChaseSim`] is the deterministic
//! simulation (ADR-0001 D5, D6): [`SimState`] is everything a rollback
//! snapshots, and the static world and tuning stay outside it.

pub mod arena;
pub mod mannequin;
pub mod runner;
pub mod view;

use charcoal_core::{Checksum, InputFrame, Pcg32, Simulation};
use charcoal_math::Vec3;
use charcoal_physics::StaticWorld;

use arena::{Arena, ArenaError};
use runner::{Runner, Tuning, VIEW_LEFT_BIT, VIEW_RIGHT_BIT, VIEWS};

/// Everything a rollback would snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct SimState {
    pub tick: u32,
    /// Unused by movement; chase rules (M4) draw from it.
    pub rng: Pcg32,
    pub runners: [Runner; 2],
    /// Shared camera view, `0..VIEWS` (ADR-0002); controls follow it.
    pub view: u8,
    /// Each player's view buttons held last tick (turns fire on the press).
    pub view_held: [u16; 2],
}

pub struct ChaseSim {
    pub state: SimState,
    world: StaticWorld,
    tuning: Tuning,
    bounds_half: f32,
}

impl ChaseSim {
    /// Runners start on the arena's first two spawns.
    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    /// Swaps the tuning, for hot reload. Tuning is not `SimState`, so a
    /// change takes effect on the next tick and replays made before it no
    /// longer match.
    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
    }

    pub fn new(arena: &Arena, tuning: Tuning, seed: u64) -> Result<Self, ArenaError> {
        let spawn = |i: usize| Runner::at(Vec3::from(arena.spawns[i]));
        Ok(Self {
            state: SimState {
                tick: 0,
                rng: Pcg32::new(seed, 0),
                runners: [spawn(0), spawn(1)],
                view: arena.view,
                view_held: [0; 2],
            },
            world: arena.world()?,
            tuning,
            bounds_half: arena.bounds_half,
        })
    }
}

impl Simulation for ChaseSim {
    fn step(&mut self, inputs: &[InputFrame]) {
        let s = &mut self.state;
        // Either player can orbit the camera; controls follow from this tick on.
        for (held, input) in s.view_held.iter_mut().zip(inputs) {
            let down = input.buttons & (VIEW_LEFT_BIT | VIEW_RIGHT_BIT);
            let pressed = down & !*held;
            if pressed & VIEW_RIGHT_BIT != 0 {
                s.view = (s.view + 1) % VIEWS;
            }
            if pressed & VIEW_LEFT_BIT != 0 {
                s.view = (s.view + VIEWS - 1) % VIEWS;
            }
            *held = down;
        }
        for (r, input) in s.runners.iter_mut().zip(inputs) {
            runner::step(
                r,
                input,
                s.view,
                &self.world,
                &self.tuning,
                self.bounds_half,
            );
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
        c.write_u32(u32::from(s.view_held[0]) | u32::from(s.view_held[1]) << 16);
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
        c.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena::GREYBOX;
    use runner::TUNING;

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
