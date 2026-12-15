//! Chase runner. M1: two toy runners on one keyboard, drawn as squares.
//!
//! Player 1: WASD, Left Shift to sprint. Player 2: arrow keys, Right Shift.
//! Escape quits. The simulation ticks at a fixed 60 Hz; drawing interpolates
//! between the last two ticks.

use std::error::Error;
use std::time::Instant;

use charcoal_core::{FixedClock, InputFrame, Simulation};
use charcoal_platform::{App, Flow, Key, Keyboard, Window, WindowConfig};
use charcoal_renderer::{Frame, Renderer, Square};
use chase::ToySim;

const SEED: u64 = 1;
const SPRINT_BIT: u16 = 1;
const ARENA_HALF: f32 = 6.0;

struct Layout {
    up: Key,
    down: Key,
    left: Key,
    right: Key,
    sprint: Key,
}

const PLAYER_1: Layout = Layout {
    up: Key::W,
    down: Key::S,
    left: Key::A,
    right: Key::D,
    sprint: Key::ShiftLeft,
};

const PLAYER_2: Layout = Layout {
    up: Key::Up,
    down: Key::Down,
    left: Key::Left,
    right: Key::Right,
    sprint: Key::ShiftRight,
};

fn sample(keys: &Keyboard, l: &Layout) -> InputFrame {
    let axis = |neg: Key, pos: Key| (keys.is_down(pos) as i8 - keys.is_down(neg) as i8) * 127;
    InputFrame {
        buttons: if keys.is_down(l.sprint) {
            SPRINT_BIT
        } else {
            0
        },
        move_x: axis(l.left, l.right),
        move_y: axis(l.down, l.up),
    }
}

struct Game {
    renderer: Option<Renderer<Window>>,
    clock: FixedClock,
    last_frame: Instant,
    prev: ToySim,
    sim: ToySim,
}

impl App for Game {
    fn start(&mut self, window: Window) -> Result<(), Box<dyn Error>> {
        let (w, h) = window.size();
        self.renderer = Some(Renderer::new(window, w, h)?);
        self.last_frame = Instant::now();
        Ok(())
    }

    fn resized(&mut self, width: u32, height: u32) {
        if let Some(r) = &mut self.renderer {
            r.resize(width, height);
        }
    }

    fn frame(&mut self, keys: &Keyboard) -> Flow {
        if keys.is_down(Key::Escape) {
            return Flow::Exit;
        }
        let now = Instant::now();
        let ticks = self.clock.advance(now - self.last_frame);
        self.last_frame = now;

        // Input is sampled per tick, not per frame (ADR-0001 D6).
        let inputs = [sample(keys, &PLAYER_1), sample(keys, &PLAYER_2)];
        for _ in 0..ticks {
            self.prev = self.sim.clone();
            self.sim.step(&inputs);
        }

        let alpha = self.clock.alpha();
        let colors = [[0.95, 0.55, 0.15, 1.0], [0.2, 0.7, 0.95, 1.0]];
        let mut squares = vec![Square {
            center: [0.0, 0.0],
            half_size: ARENA_HALF,
            color: [0.06, 0.07, 0.1, 1.0],
        }];
        squares.extend(
            self.prev
                .runners
                .iter()
                .zip(&self.sim.runners)
                .zip(colors)
                .map(|((a, b), color)| Square {
                    center: [a.x + (b.x - a.x) * alpha, a.y + (b.y - a.y) * alpha],
                    half_size: 0.3,
                    color,
                }),
        );

        let Some(renderer) = &mut self.renderer else {
            return Flow::Continue;
        };
        let frame = Frame {
            clear: [0.02, 0.024, 0.04, 1.0],
            view_half_height: ARENA_HALF + 1.0,
            squares: &squares,
        };
        match renderer.render(&frame) {
            Ok(()) => Flow::Continue,
            Err(e) => {
                tracing::error!("render failed: {e}");
                Flow::Exit
            }
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt().init();
    let sim = ToySim::new(SEED);
    let game = Game {
        renderer: None,
        clock: FixedClock::default_60hz(),
        last_frame: Instant::now(),
        prev: sim.clone(),
        sim,
    };
    charcoal_platform::run(
        WindowConfig {
            title: "Charcoal: chase".into(),
            width: 1280,
            height: 800,
        },
        game,
    )
}
