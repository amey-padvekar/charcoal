//! Chase-tag game.
//!
//! `arena` loads the RON arena and builds its static colliders; `view` turns
//! it into greybox meshes and the isometric camera. The rest is
//! a toy simulation that exercises the determinism
//! rules (ADR-0001 D5, D6): transcendental float maths through `libm`, the
//! seeded RNG, and per-tick checksums. The real `SimState` replaces it in M3.

pub mod arena;
pub mod view;

use charcoal_core::{Checksum, InputFrame, Pcg32, Simulation};

/// Arena half-extent in metres (a 12 x 12 m arena).
const HALF_ARENA: f32 = 6.0;
const DT: f32 = 1.0 / 60.0;
const MAX_SPEED: f32 = 7.0;
const TURN_RATE: f32 = 4.0;
const SPRINT_BIT: u16 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Runner {
    pub x: f32,
    pub y: f32,
    /// Facing angle in radians.
    pub heading: f32,
    pub speed: f32,
}

/// Toy simulation state: everything that a rollback would snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct ToySim {
    pub tick: u32,
    pub rng: Pcg32,
    pub runners: [Runner; 2],
}

impl ToySim {
    pub fn new(seed: u64) -> Self {
        let mut rng = Pcg32::new(seed, 0);
        let runners = [0, 1].map(|_| Runner {
            x: (rng.next_f32() - 0.5) * HALF_ARENA,
            y: (rng.next_f32() - 0.5) * HALF_ARENA,
            heading: rng.next_f32() * core::f32::consts::TAU,
            speed: 0.0,
        });
        Self {
            tick: 0,
            rng,
            runners,
        }
    }
}

impl Simulation for ToySim {
    fn step(&mut self, inputs: &[InputFrame]) {
        for (r, input) in self.runners.iter_mut().zip(inputs) {
            let ix = f32::from(input.move_x) / 127.0;
            let iy = f32::from(input.move_y) / 127.0;
            let stick = libm::sqrtf(ix * ix + iy * iy).min(1.0);

            if stick > 0.1 {
                // Turn toward the stick direction along the shortest arc.
                let target = libm::atan2f(iy, ix);
                let diff = libm::remainderf(target - r.heading, core::f32::consts::TAU);
                r.heading += diff.clamp(-TURN_RATE * DT, TURN_RATE * DT);
            }

            let top = if input.pressed(SPRINT_BIT) {
                MAX_SPEED
            } else {
                MAX_SPEED * 0.6
            };
            let wobble = (self.rng.next_f32() - 0.5) * 0.05;
            r.speed += (top * stick - r.speed) * 0.2 + wobble;
            r.speed = r.speed.max(0.0);

            r.x += libm::cosf(r.heading) * r.speed * DT;
            r.y += libm::sinf(r.heading) * r.speed * DT;
            // Bounce off the arena walls.
            if r.x.abs() > HALF_ARENA {
                r.x = r.x.clamp(-HALF_ARENA, HALF_ARENA);
                r.heading = core::f32::consts::PI - r.heading;
            }
            if r.y.abs() > HALF_ARENA {
                r.y = r.y.clamp(-HALF_ARENA, HALF_ARENA);
                r.heading = -r.heading;
            }
        }
        self.tick += 1;
    }

    fn checksum(&self) -> u64 {
        let mut c = Checksum::new();
        c.write_u32(self.tick);
        let (state, inc) = self.rng.state();
        c.write_u64(state);
        c.write_u64(inc);
        for r in &self.runners {
            c.write_f32(r.x);
            c.write_f32(r.y);
            c.write_f32(r.heading);
            c.write_f32(r.speed);
        }
        c.finish()
    }
}
