//! Chase runner. M2: two toy runners on one keyboard, drawn as boxes in the
//! greybox arena under the isometric camera. The toy runners do not collide
//! with obstacles yet (M3 brings the controller).
//!
//! Player 1: WASD, Left Shift to sprint. Player 2: arrow keys, Right Shift.
//! Escape quits. The simulation ticks at a fixed 60 Hz; drawing interpolates
//! between the last two ticks.

use std::error::Error;
use std::time::Instant;

use charcoal_core::{FixedClock, InputFrame, Simulation};
use charcoal_platform::{App, Flow, Key, Keyboard, Window, WindowConfig};
use charcoal_renderer::{Instance, MeshId, OrthoCamera, Renderer, Scene, Sun};
use chase::ToySim;
use chase::arena::{Arena, GREYBOX};
use chase::view;

const SEED: u64 = 1;
const SPRINT_BIT: u16 = 1;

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

const CLEAR: [f32; 4] = [0.02, 0.024, 0.04, 1.0];
const RUNNER_COLORS: [[f32; 4]; 2] = [[0.95, 0.55, 0.15, 1.0], [0.2, 0.7, 0.95, 1.0]];

struct Game {
    arena: Arena,
    camera: OrthoCamera,
    sun: Sun,
    renderer: Option<Renderer<Window>>,
    /// Static arena instances, uploaded once at start.
    statics: Vec<Instance>,
    runner_mesh: Option<MeshId>,
    clock: FixedClock,
    last_frame: Instant,
    prev: ToySim,
    sim: ToySim,
}

impl App for Game {
    fn start(&mut self, window: Window) -> Result<(), Box<dyn Error>> {
        let (w, h) = window.size();
        let mut renderer = Renderer::new(window, w, h)?;
        self.statics = view::arena_parts(&self.arena)
            .into_iter()
            .map(|p| Instance {
                mesh: renderer.add_mesh(&p.mesh),
                transform: p.transform,
                color: p.color,
            })
            .collect();
        self.runner_mesh = Some(renderer.add_mesh(&view::runner_mesh()));
        self.renderer = Some(renderer);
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

        let (Some(renderer), Some(runner_mesh)) = (&mut self.renderer, self.runner_mesh) else {
            return Flow::Continue;
        };
        let alpha = self.clock.alpha();
        let mut instances = self.statics.clone();
        instances.extend(
            self.prev
                .runners
                .iter()
                .zip(&self.sim.runners)
                .zip(RUNNER_COLORS)
                .map(|((a, b), color)| Instance {
                    mesh: runner_mesh,
                    // Heading is not interpolated: it wraps, and one tick of turn is invisible.
                    transform: view::runner_transform(
                        a.x + (b.x - a.x) * alpha,
                        a.y + (b.y - a.y) * alpha,
                        b.heading,
                    ),
                    color,
                }),
        );
        let scene = Scene {
            clear: CLEAR,
            camera: self.camera,
            sun: self.sun,
            instances: &instances,
        };
        match renderer.render(&scene) {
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
    let arena = Arena::from_ron(GREYBOX)?;
    let sim = ToySim::new(SEED);
    let game = Game {
        camera: view::camera(&arena),
        sun: view::sun(&arena),
        arena,
        renderer: None,
        statics: Vec::new(),
        runner_mesh: None,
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
