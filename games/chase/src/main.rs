//! Chase runner. M3: two runners on one keyboard, moved by the kinematic
//! controller in the greybox arena under the isometric camera. Movement is
//! camera-relative: up runs away from the camera.
//!
//! Walking is the default; holding sprint runs (docs/MOVES.md). Player 1:
//! WASD, Left Shift sprint, Space jump (tap hops, hold jumps fully), C crouch,
//! F action. Player 2: arrows, Right Shift, Enter, Right Ctrl, Right Alt.
//! Crouch held crouches, pressed at sprint speed slides; the action button
//! jukes for the evader and lunges for the chaser. Q and E orbit the shared
//! camera 90 degrees left or right (ADR-0002); they go through player 1's
//! input, so replays keep them. The orbit animates on the render side only.
//! G switches between the glyph and lit looks; F1 toggles the collider
//! overlay. Escape quits. The simulation ticks at a fixed 60 Hz; drawing
//! interpolates between the last two ticks. Frame rate is logged once a
//! second; `CHARCOAL_VSYNC=0` turns vsync off to show the real frame cost.

mod reload;

use std::error::Error;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use charcoal_core::{FixedClock, InputFrame, Simulation};
use charcoal_math::Vec3;
use charcoal_physics::StaticWorld;
use charcoal_platform::{App, Button, Flow, Gamepad, Key, Keyboard, Window, WindowConfig};
use charcoal_renderer::{Instance, Line, Look, MeshId, Renderer, Scene, Sun};
use chase::arena::{Arena, GREYBOX, TRAINING};
use chase::mannequin;
use chase::rules::{Match, Phase, Rules};
use chase::runner::{
    ACTION_BIT, CROUCH_BIT, JUMP_BIT, SPRINT_BIT, TUNING, Tuning, VIEW_LEFT_BIT, VIEW_RIGHT_BIT,
    view_yaw,
};
use chase::view;
use chase::{ChaseSim, SimState};

/// Hand tag volumes in the collider overlay.
const TAG_COLOR: [f32; 4] = [1.0, 0.25, 0.3, 1.0];
const SEED: u64 = 1;

struct Layout {
    up: Key,
    down: Key,
    left: Key,
    right: Key,
    sprint: Key,
    jump: Key,
    crouch: Key,
    action: Key,
    /// Orbit left and right; only one player needs keys on a shared keyboard.
    view: Option<(Key, Key)>,
}

const PLAYER_1: Layout = Layout {
    up: Key::W,
    down: Key::S,
    left: Key::A,
    right: Key::D,
    sprint: Key::ShiftLeft,
    jump: Key::Space,
    crouch: Key::C,
    action: Key::F,
    view: Some((Key::Q, Key::E)),
};

const PLAYER_2: Layout = Layout {
    up: Key::Up,
    down: Key::Down,
    left: Key::Left,
    right: Key::Right,
    sprint: Key::ShiftRight,
    jump: Key::Enter,
    crouch: Key::ControlRight,
    action: Key::AltRight,
    view: None,
};

/// Gamepad controls (docs/MOVES.md): left stick or d-pad moves, South
/// (A / Cross) jumps, East crouches, West is the action, either trigger
/// sprints, the shoulder buttons orbit the camera.
fn sample_pad(p: &Gamepad) -> InputFrame {
    let bit = |b: Button, bit: u16| if p.is_down(b) { bit } else { 0 };
    let dpad =
        |neg: Button, pos: Button| f32::from(i8::from(p.is_down(pos)) - i8::from(p.is_down(neg)));
    let [mut x, mut y] = p.stick;
    if x == 0.0 && y == 0.0 {
        x = dpad(Button::DPadLeft, Button::DPadRight);
        y = dpad(Button::DPadDown, Button::DPadUp);
    }
    let axis = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    InputFrame {
        buttons: bit(Button::South, JUMP_BIT)
            | bit(Button::East, CROUCH_BIT)
            | bit(Button::West, ACTION_BIT)
            | bit(Button::LeftTrigger, SPRINT_BIT)
            | bit(Button::RightTrigger, SPRINT_BIT)
            | bit(Button::LeftShoulder, VIEW_LEFT_BIT)
            | bit(Button::RightShoulder, VIEW_RIGHT_BIT),
        move_x: axis(x),
        move_y: axis(y),
    }
}

/// One player on a keyboard layout and a gamepad at once: buttons from
/// either, and the stronger of the two moves.
fn merge(a: InputFrame, b: InputFrame) -> InputFrame {
    let len = |f: &InputFrame| i32::from(f.move_x).pow(2) + i32::from(f.move_y).pow(2);
    let moves = if len(&b) > len(&a) { b } else { a };
    InputFrame {
        buttons: a.buttons | b.buttons,
        ..moves
    }
}

fn sample(keys: &Keyboard, l: &Layout) -> InputFrame {
    let axis = |neg: Key, pos: Key| (keys.is_down(pos) as i8 - keys.is_down(neg) as i8) * 127;
    let bit = |key: Key, bit: u16| if keys.is_down(key) { bit } else { 0 };
    InputFrame {
        buttons: bit(l.sprint, SPRINT_BIT)
            | bit(l.jump, JUMP_BIT)
            | bit(l.crouch, CROUCH_BIT)
            | bit(l.action, ACTION_BIT)
            | l.view.map_or(0, |(left, right)| {
                bit(left, VIEW_LEFT_BIT) | bit(right, VIEW_RIGHT_BIT)
            }),
        move_x: axis(l.left, l.right),
        move_y: axis(l.down, l.up),
    }
}

const CLEAR: [f32; 4] = [0.02, 0.024, 0.04, 1.0];
/// How fast an obstacle fades out or back in, per second (exponential approach).
const FADE_RATE: f32 = 12.0;
/// Static instances before the obstacles: the floor slab and the play-area plate.
const FIRST_OBSTACLE: usize = 2;
/// Pause after a frame the window could not show, about one 60 Hz frame.
const SKIPPED_FRAME_WAIT: Duration = Duration::from_millis(16);
/// How fast the camera orbits to a new view, per second (exponential approach).
const ORBIT_RATE: f32 = 14.0;
/// How quickly the follow camera eases toward the runners' region, per second.
const FOLLOW_RATE: f32 = 4.0;
const RUNNER_COLORS: [[f32; 4]; 2] = [[0.95, 0.55, 0.15, 1.0], [0.2, 0.7, 0.95, 1.0]];

/// Logs frame rate once a second: frames, average and worst frame time.
#[derive(Default)]
struct FpsCounter {
    frames: u32,
    elapsed: Duration,
    worst: Duration,
}

impl FpsCounter {
    fn frame(&mut self, dt: Duration, look: Look) {
        self.frames += 1;
        self.elapsed += dt;
        self.worst = self.worst.max(dt);
        if self.elapsed >= Duration::from_secs(1) {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            tracing::info!(
                fps = format_args!("{:.1}", f64::from(self.frames) / self.elapsed.as_secs_f64()),
                avg_ms = format_args!("{:.2}", ms(self.elapsed) / f64::from(self.frames)),
                worst_ms = format_args!("{:.2}", ms(self.worst)),
                ?look,
                "frame rate"
            );
            *self = Self::default();
        }
    }
}

struct Game {
    /// New tuning from `assets/tuning.ron`, if it is being watched.
    tuning: Option<Receiver<Result<Tuning, String>>>,
    arena: Arena,
    world: StaticWorld,
    collider_lines: Vec<Line>,
    show_colliders: bool,
    look: Look,
    /// Keys held last frame, for press edges.
    was_down: [bool; 2],
    /// Current opacity of each obstacle, eased toward its target every frame.
    fade: Vec<f32>,
    sun: Sun,
    /// Camera yaw on screen; eases toward the sim's view while orbiting.
    yaw: f32,
    /// The floor region the shared camera frames (centre, half size), eased
    /// toward both runners (`view::follow_region`).
    focus: Vec3,
    zoom: f32,
    renderer: Option<Renderer<Window>>,
    /// Static arena instances, uploaded once at start.
    statics: Vec<Instance>,
    /// Mannequin bones and height ring, uploaded at start.
    meshes: Option<(Vec<MeshId>, MeshId)>,
    clock: FixedClock,
    last_frame: Instant,
    fps: FpsCounter,
    prev: SimState,
    sim: ChaseSim,
}

impl App for Game {
    fn start(&mut self, window: Window) -> Result<(), Box<dyn Error>> {
        let (w, h) = window.size();
        let mut renderer = Renderer::new(window, w, h, &view::glyph_materials())?;
        self.statics = view::arena_parts(&self.arena)
            .into_iter()
            .map(|p| Instance {
                mesh: renderer.add_mesh(&p.mesh),
                transform: p.transform,
                color: p.color,
                material: p.material,
            })
            .collect();
        // For measuring frame cost: CHARCOAL_VSYNC=0 presents without waiting for the display.
        if std::env::var("CHARCOAL_VSYNC").is_ok_and(|v| v == "0") {
            renderer.set_vsync(false);
        }
        self.meshes = Some((
            mannequin::meshes()
                .iter()
                .map(|m| renderer.add_mesh(m))
                .collect(),
            renderer.add_mesh(&view::ring_mesh()),
        ));
        self.renderer = Some(renderer);
        self.last_frame = Instant::now();
        Ok(())
    }

    fn resized(&mut self, width: u32, height: u32) {
        if let Some(r) = &mut self.renderer {
            r.resize(width, height);
        }
    }

    fn frame(&mut self, keys: &Keyboard, pads: &[Gamepad]) -> Flow {
        if keys.is_down(Key::Escape) {
            return Flow::Exit;
        }
        let down = [keys.is_down(Key::F1), keys.is_down(Key::G)];
        let pressed = |i: usize| down[i] && !self.was_down[i];
        if pressed(0) {
            self.show_colliders = !self.show_colliders;
        }
        if pressed(1) {
            self.look = match self.look {
                Look::Glyph => Look::Lit,
                Look::Lit => Look::Glyph,
            };
        }
        self.was_down = down;

        let now = Instant::now();
        let dt = now - self.last_frame;
        self.fps.frame(dt, self.look);
        let ticks = self.clock.advance(dt);
        self.last_frame = now;

        if let Some(rx) = &self.tuning {
            while let Ok(result) = rx.try_recv() {
                match result {
                    Ok(t) => {
                        self.sim.set_tuning(t);
                        tracing::info!("tuning reloaded");
                    }
                    Err(e) => tracing::warn!("tuning not reloaded, keeping the old one: {e}"),
                }
            }
        }

        // Input is sampled per tick, not per frame (ADR-0001 D6).
        // The first gamepad joins player 2 (who has the smaller keyboard
        // cluster), a second one player 1.
        let pad = |i: usize| pads.get(i).map_or(InputFrame::default(), sample_pad);
        let inputs = [
            merge(sample(keys, &PLAYER_1), pad(1)),
            merge(sample(keys, &PLAYER_2), pad(0)),
        ];
        for _ in 0..ticks {
            self.prev = self.sim.state.clone();
            self.sim.step(&inputs);
            if self.sim.state.tagged && !self.prev.tagged {
                tracing::info!(tick = self.sim.state.tick, "tag");
            }
            log_match(&self.prev.game, &self.sim.state.game);
        }

        let (Some(renderer), Some((bone_meshes, ring_mesh))) = (&mut self.renderer, &self.meshes)
        else {
            return Flow::Continue;
        };
        let ring_mesh = *ring_mesh;
        let alpha = self.clock.alpha();
        let tuning = self.sim.tuning();
        let mut runners: Vec<Instance> = Vec::new();
        let mut feet: Vec<Vec3> = Vec::new();
        for ((a, b), color) in self
            .prev
            .runners
            .iter()
            .zip(&self.sim.state.runners)
            .zip(RUNNER_COLORS)
        {
            let at = a.feet.lerp(b.feet, alpha);
            // Pose and heading come from the newer tick: they are not interpolated.
            let pose = mannequin::pose(b, b.phase, tuning);
            runners.extend(
                mannequin::transforms(b, at, &pose)
                    .into_iter()
                    .zip(bone_meshes)
                    .map(|(transform, mesh)| Instance {
                        mesh: *mesh,
                        transform,
                        color,
                        material: view::RUNNER,
                    }),
            );
            feet.push(at);
        }

        // Fade obstacles that hide a runner (the M2 occlusion rule), on the render side only.
        // Ease along the shortest arc to the view's yaw.
        let target = view_yaw(self.sim.state.view);
        let arc = (target - self.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.yaw = if arc.abs() < 1e-3 {
            target
        } else {
            self.yaw + arc * (1.0 - (-ORBIT_RATE * dt.as_secs_f32()).exp())
        };
        let (center, half) = view::follow_region(&self.arena, &feet);
        let follow = 1.0 - (-FOLLOW_RATE * dt.as_secs_f32()).exp();
        self.focus += (center - self.focus) * follow;
        self.zoom += (half - self.zoom) * follow;
        let camera = view::region_camera(&self.arena, self.focus, self.zoom, self.yaw);
        let sun = self.sun;
        let hiding = view::occluders(&self.world, &camera, &feet);
        let ease = 1.0 - (-FADE_RATE * dt.as_secs_f32()).exp();
        for (i, a) in self.fade.iter_mut().enumerate() {
            let target = if hiding.binary_search(&i).is_ok() {
                view::FADED_ALPHA
            } else {
                1.0
            };
            *a += (target - *a) * ease;
        }
        let mut instances = self.statics.clone();
        for (inst, a) in instances[FIRST_OBSTACLE..].iter_mut().zip(&self.fade) {
            // Snap to opaque when nearly there, so it returns to the opaque draw path.
            inst.color[3] = if *a > 0.995 { 1.0 } else { *a };
        }
        // Height rings: on whatever is below each runner, in its colour.
        let rings: Vec<Instance> = feet
            .iter()
            .zip(RUNNER_COLORS)
            .filter_map(|(f, color)| {
                view::height_ring(&self.world, *f).map(|transform| Instance {
                    mesh: ring_mesh,
                    transform,
                    color,
                    material: view::MARKER,
                })
            })
            .collect();
        instances.extend(runners);
        instances.extend(rings);

        // Overlay: colliders, plus the chaser's hand tag volumes as crosses.
        let mut lines = Vec::new();
        if self.show_colliders {
            lines.extend_from_slice(&self.collider_lines);
            let chaser = usize::from(self.sim.state.game.chaser);
            for h in self.sim.state.hands[chaser] {
                lines.extend(view::cross(h, chase::tag::HAND_RADIUS, TAG_COLOR));
            }
        }
        let (cols, _) = renderer.grid_size();
        let text = chase::hud::hud(&self.sim.state, self.sim.rules(), cols, RUNNER_COLORS);
        let scene = Scene {
            text: &text,
            clear: CLEAR,
            camera,
            sun,
            look: self.look,
            lines: &lines,
            instances: &instances,
        };
        match renderer.render(&scene) {
            Ok(true) => Flow::Continue,
            Ok(false) => {
                // Not shown (window hidden or minimized): no vsync wait, so
                // pace the loop here instead of spinning a core.
                std::thread::sleep(SKIPPED_FRAME_WAIT);
                Flow::Continue
            }
            Err(e) => {
                tracing::error!("render failed: {e}");
                Flow::Exit
            }
        }
    }
}

/// Logs chase starts and ends, the result and rematches.
fn log_match(before: &Match, now: &Match) {
    let runner = |i: u8| if i == 0 { "P1" } else { "P2" };
    if now.played < before.played {
        tracing::info!("rematch");
    } else if now.played != before.played {
        let sd = if now.sudden_death.is_some() || before.sudden_death.is_some() {
            " (sudden death)"
        } else {
            ""
        };
        tracing::info!(
            "chase {} ended{sd}: {:?}; score P1 {} - P2 {}",
            now.played,
            now.last.unwrap(),
            now.score[0],
            now.score[1]
        );
    }
    if matches!(now.phase, Phase::Chase(0)) && !matches!(before.phase, Phase::Chase(_)) {
        tracing::info!(
            "chase {}: {} chases {}",
            now.played + 1,
            runner(now.chaser),
            runner(now.evader())
        );
    }
    if let (Phase::Over { winner, .. }, false) =
        (now.phase, matches!(before.phase, Phase::Over { .. }))
    {
        tracing::info!("match over: {} wins", runner(winner));
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt().init();
    // `CHARCOAL_ARENA=training` loads the M3 training course, in practice
    // (no timer, score or out of bounds); the greybox plays a match.
    let training = std::env::var("CHARCOAL_ARENA").is_ok_and(|v| v == "training");
    let arena = Arena::from_ron(if training { TRAINING } else { GREYBOX })?;
    let world = arena.world()?;
    let tuning = Tuning::from_ron(TUNING)?;
    let sim = if training {
        ChaseSim::new(&arena, tuning, SEED)?
    } else {
        ChaseSim::new_match(&arena, tuning, SEED, Rules::MATCH)?
    };
    // shortcut: watches the source tree's file, so hot reload works only from
    // a checkout (cargo run); a packaged build keeps the embedded tuning.
    let tuning_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/tuning.ron");
    let spawns: Vec<Vec3> = arena.spawns.iter().map(|&p| Vec3::from(p)).collect();
    let (focus, zoom) = view::follow_region(&arena, &spawns);
    let game = Game {
        tuning: tuning_path.exists().then(|| reload::watch(tuning_path)),
        collider_lines: view::collider_lines(&world),
        world,
        show_colliders: false,
        look: Look::default(),
        was_down: [false; 2],
        fade: vec![1.0; arena.obstacles.len()],
        sun: view::sun(&arena),
        yaw: view_yaw(arena.view),
        focus,
        zoom,
        arena,
        renderer: None,
        statics: Vec::new(),
        meshes: None,
        clock: FixedClock::default_60hz(),
        last_frame: Instant::now(),
        fps: FpsCounter::default(),
        prev: sim.state.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamepad_maps_to_input() {
        let f = sample_pad(&Gamepad::new(
            [1.0, -0.5],
            &[Button::South, Button::RightTrigger],
        ));
        assert_eq!((f.move_x, f.move_y), (127, -64));
        assert_eq!(f.buttons, JUMP_BIT | SPRINT_BIT);
        // The d-pad moves when the stick is centred; shoulders orbit.
        let f = sample_pad(&Gamepad::new(
            [0.0; 2],
            &[Button::DPadUp, Button::LeftShoulder],
        ));
        assert_eq!((f.move_x, f.move_y, f.buttons), (0, 127, VIEW_LEFT_BIT));
        // East crouches, West is the role's action.
        let f = sample_pad(&Gamepad::new([0.0; 2], &[Button::East, Button::West]));
        assert_eq!(f.buttons, CROUCH_BIT | ACTION_BIT);
    }

    #[test]
    fn keyboard_and_pad_merge() {
        let keys = InputFrame {
            buttons: SPRINT_BIT,
            move_x: 127,
            move_y: 0,
        };
        let pad = InputFrame {
            buttons: JUMP_BIT,
            move_x: 0,
            move_y: -40,
        };
        let m = merge(keys, pad);
        assert_eq!(
            (m.buttons, m.move_x, m.move_y),
            (SPRINT_BIT | JUMP_BIT, 127, 0)
        );
        assert_eq!(merge(InputFrame::default(), pad).move_y, -40);
    }
}
