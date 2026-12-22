//! Chase runner. M3: two runners on one keyboard, moved by the kinematic
//! controller in the greybox arena under the isometric camera. Movement is
//! camera-relative: up runs away from the camera.
//!
//! Running is the default; holding walk is slower (docs/MOVES.md). Player 1:
//! WASD, Left Shift walk, Space jump (tap hops, hold jumps fully), C crouch,
//! F action. Player 2: arrows, Right Shift, Enter, Right Ctrl, Right Alt.
//! Crouch held crouches, pressed while running slides; the action button
//! jukes for the evader and lunges for the chaser. Q and E orbit the shared
//! camera 90 degrees left or right (ADR-0002); they go through player 1's
//! input, so replays keep them. The orbit animates on the render side only.
//! G switches between the glyph and lit looks; F1 toggles the collider
//! overlay; M turns sound off and on; T switches the movement keys between
//! screen directions and along the walls. In the training course V switches to the first-person prototype
//! (mouse, arrows or right stick look). The game opens on the title screen; Escape or a pad's Start
//! pauses, and Escape on the title quits (`chase::menu`). The simulation ticks at a fixed 60 Hz; drawing
//! interpolates between the last two ticks. Frame rate is logged once a
//! second; `CHARCOAL_VSYNC=0` turns vsync off to show the real frame cost.

mod reload;

use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use charcoal_audio::{Audio, Playback, Sound};
use charcoal_core::{FixedClock, InputFrame, Simulation};
use charcoal_math::{Mat4, Vec2, Vec3};
use charcoal_physics::StaticWorld;
use charcoal_platform::{App, Button, Flow, Gamepad, Key, Keyboard, Mouse, Window, WindowConfig};
use charcoal_renderer::{
    Camera, Instance, Line, Look, MeshData, MeshId, Renderer, Scene, Sun, Text,
};
use chase::arena::{Arena, GREYBOX, TRAINING};
use chase::cpu::{Cpu, Difficulty};
use chase::editor::{self, Edit, Editor, Request};
use chase::first_person::FirstPerson;
use chase::levels::{self, Level};
use chase::mannequin;
use chase::menu::{Command, Menu, Screen};
use chase::nav::Nav;
use chase::profile::{self, Profile};
use chase::rules::{Match, Phase, Rules};
use chase::runner::{
    self, ACTION_BIT, CROUCH_BIT, JUMP_BIT, SPRINT_BIT, TUNING, Tuning, VIEW_LEFT_BIT,
    VIEW_RIGHT_BIT, view_yaw,
};
use chase::runner_cam::{self, RunnerCam};
use chase::sound::{self, Cue, Kind};
use chase::tutorial::Tutorial;
use chase::view;
use chase::{ChaseSim, SimState};

/// Hand tag volumes in the collider overlay.
const TAG_COLOR: [f32; 4] = [1.0, 0.25, 0.3, 1.0];

/// A new seed for each match, so launches differ. The sim only sees the
/// seed, so replays still reproduce.
fn new_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

struct Layout {
    up: Key,
    down: Key,
    left: Key,
    right: Key,
    walk: Key,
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
    walk: Key::ShiftLeft,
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
    walk: Key::ShiftRight,
    jump: Key::Enter,
    crouch: Key::ControlRight,
    action: Key::AltRight,
    view: None,
};

/// Stick travel from which a push runs instead of walking.
const RUN_STICK: f32 = 0.75;

/// Gamepad controls (docs/MOVES.md): left stick or d-pad moves, South
/// (A / Cross) jumps, East crouches, West is the action, the
/// shoulder buttons orbit the camera. Pushing the stick lightly walks.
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
    let run = x * x + y * y >= RUN_STICK * RUN_STICK;
    InputFrame {
        buttons: bit(Button::South, JUMP_BIT)
            | bit(Button::East, CROUCH_BIT)
            | bit(Button::West, ACTION_BIT)
            | if run { SPRINT_BIT } else { 0 }
            | bit(Button::LeftShoulder, VIEW_LEFT_BIT)
            | bit(Button::RightShoulder, VIEW_RIGHT_BIT),
        move_x: axis(x),
        move_y: axis(y),
    }
}

/// One player on a keyboard layout and a gamepad at once: buttons from
/// either, and the stronger of the two moves, which says whether to run.
fn merge(a: InputFrame, b: InputFrame) -> InputFrame {
    let len = |f: &InputFrame| i32::from(f.move_x).pow(2) + i32::from(f.move_y).pow(2);
    let moves = if len(&b) > len(&a) { b } else { a };
    InputFrame {
        buttons: (a.buttons | b.buttons) & !SPRINT_BIT | moves.buttons & SPRINT_BIT,
        ..moves
    }
}

fn sample(keys: &Keyboard, l: &Layout) -> InputFrame {
    let axis = |neg: Key, pos: Key| (keys.is_down(pos) as i8 - keys.is_down(neg) as i8) * 127;
    let bit = |key: Key, bit: u16| if keys.is_down(key) { bit } else { 0 };
    let (move_x, move_y) = (axis(l.left, l.right), axis(l.down, l.up));
    let run = (move_x, move_y) != (0, 0) && !keys.is_down(l.walk);
    InputFrame {
        buttons: if run { SPRINT_BIT } else { 0 }
            | bit(l.jump, JUMP_BIT)
            | bit(l.crouch, CROUCH_BIT)
            | bit(l.action, ACTION_BIT)
            | l.view.map_or(0, |(left, right)| {
                bit(left, VIEW_LEFT_BIT) | bit(right, VIEW_RIGHT_BIT)
            }),
        move_x,
        move_y,
    }
}

/// The ring that marks where a tutorial lesson leads.
const TARGET_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// Turns a keyboard move 45 degrees clockwise on screen. The walls stand
/// diagonally, so each single key then runs along them: up goes up and right.
fn along_walls(f: InputFrame) -> InputFrame {
    InputFrame {
        move_x: f.move_x.saturating_add(f.move_y).max(-127),
        move_y: f.move_y.saturating_sub(f.move_x).max(-127),
        ..f
    }
}

/// How long the key style shows after a switch.
const KEY_STYLE_SHOWN: Duration = Duration::from_secs(3);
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

const GREYBOX_STAGE: usize = 0;
const TRAINING_STAGE: usize = 1;
/// The ladder level being played, or the one in the editor.
const LEVEL_STAGE: usize = 2;

const EDIT_KEYS: [(Key, Edit); 20] = [
    (Key::Digit1, Edit::Tool(0)),
    (Key::Digit2, Edit::Tool(1)),
    (Key::Digit3, Edit::Tool(2)),
    (Key::Digit4, Edit::Tool(3)),
    (Key::Digit5, Edit::Tool(4)),
    (Key::Digit6, Edit::Tool(5)),
    (Key::Digit7, Edit::Tool(6)),
    (Key::Digit8, Edit::Tool(7)),
    (Key::Digit9, Edit::Tool(8)),
    (Key::R, Edit::Turn),
    (Key::Z, Edit::Undo),
    (Key::Y, Edit::Redo),
    (Key::C, Edit::Cpu),
    (Key::Minus, Edit::Smaller),
    (Key::Equal, Edit::Larger),
    (Key::Q, Edit::ViewLeft),
    (Key::E, Edit::ViewRight),
    (Key::Space, Edit::Test),
    (Key::Enter, Edit::Save),
    (Key::Escape, Edit::Leave),
];

/// The meshes uploaded so far. The same shape is uploaded once, so rebuilding
/// a level while it is edited does not pile up meshes on the GPU.
#[derive(Default)]
struct Meshes(Vec<(MeshData, MeshId)>);

impl Meshes {
    fn id(&mut self, mesh: MeshData, renderer: &mut Renderer<Window>) -> MeshId {
        if let Some((_, id)) = self.0.iter().find(|(m, _)| *m == mesh) {
            return *id;
        }
        let id = renderer.add_mesh(&mesh);
        self.0.push((mesh, id));
        id
    }
}

/// An arena and what is built from it once.
struct Stage {
    arena: Arena,
    world: StaticWorld,
    collider_lines: Vec<Line>,
    sun: Sun,
    /// Static arena instances, uploaded at start.
    statics: Vec<Instance>,
}

impl Stage {
    fn new(arena: Arena) -> Result<Self, Box<dyn Error>> {
        let world = arena.world()?;
        Ok(Stage {
            collider_lines: view::collider_lines(&world),
            sun: view::sun(&arena),
            statics: Vec::new(),
            world,
            arena,
        })
    }

    fn upload(&mut self, renderer: &mut Renderer<Window>, meshes: &mut Meshes, tuning: &Tuning) {
        self.statics = view::arena_parts(&self.arena, tuning)
            .into_iter()
            .map(|p| Instance {
                mesh: meshes.id(p.mesh, renderer),
                transform: p.transform,
                color: p.color,
                material: p.material,
            })
            .collect();
    }
}

struct Game {
    /// New tuning from `assets/tuning.ron`, if it is being watched.
    tuning: Option<Receiver<Result<Tuning, String>>>,
    /// The greybox, the training course and `LEVEL_STAGE`.
    stages: [Stage; 3],
    /// The stage in use.
    at: usize,
    levels: Vec<Level>,
    /// The ladder level being played.
    level: Option<usize>,
    /// Where the player's levels are saved; none without a data directory.
    levels_dir: Option<PathBuf>,
    /// The level editor, also while its level is tested.
    editor: Option<Editor>,
    testing: bool,
    /// Editor keys held last frame.
    edit_held: [bool; EDIT_KEYS.len()],
    /// A save under way, and whether it is of the level now in the editor.
    saving: Option<(Receiver<Result<Level, String>>, bool)>,
    uploaded: Meshes,
    show_colliders: bool,
    look: Look,
    /// Keys held last frame, for press edges.
    was_down: [bool; 5],
    /// Current opacity of each obstacle, eased toward its target every frame.
    fade: Vec<f32>,
    /// Camera yaw on screen; eases toward the sim's view while orbiting.
    yaw: f32,
    /// The floor region the shared camera frames (centre, half size), eased
    /// toward both runners (`view::follow_region`).
    focus: Vec3,
    zoom: f32,
    renderer: Option<Renderer<Window>>,
    /// Mannequin bones, height ring and pointer, uploaded at start.
    meshes: Option<(Vec<MeshId>, MeshId, MeshId)>,
    clock: FixedClock,
    last_frame: Instant,
    fps: FpsCounter,
    prev: SimState,
    sim: ChaseSim,
    menu: Menu,
    runner_cam: RunnerCam,
    blends: [mannequin::Blend; 2],
    /// The output and each `Kind`'s sound; none without an audio device.
    audio: Option<(Audio, Vec<Sound>)>,
    muted: bool,
    /// Plays runner 2 in a VS CPU match.
    cpu: Option<Cpu>,
    tutorial: Option<Tutorial>,
    /// Movement keys run along the walls instead of up, down and across.
    along_walls: bool,
    /// When the key style was last switched.
    switched: Option<Instant>,
    /// Skip was held last tick.
    skip_held: bool,
    /// Player 1's look, while in first person (practice only).
    first_person: Option<FirstPerson>,
    window: Option<Window>,
    profile: Profile,
    /// Saves the profile; none if it has nowhere safe to go.
    saver: Option<Sender<Profile>>,
    /// Buttons still held from a menu, per player: ignored until released,
    /// so the press that resumes the game is not also a jump.
    ignored: [u16; 2],
}

impl App for Game {
    fn start(&mut self, window: Window) -> Result<(), Box<dyn Error>> {
        let (w, h) = window.size();
        self.window = Some(window.clone());
        let mut renderer = Renderer::new(window, w, h, &view::glyph_materials())?;
        for stage in &mut self.stages {
            stage.upload(&mut renderer, &mut self.uploaded, self.sim.tuning());
        }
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
            renderer.add_mesh(&view::pointer_mesh()),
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

    fn frame(&mut self, keys: &Keyboard, pads: &[Gamepad], mouse: &Mouse) -> Flow {
        let down = [Key::F1, Key::G, Key::V, Key::M, Key::T].map(|k| keys.is_down(k));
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
        if pressed(2)
            && self.sim.rules().is_none()
            && self.tutorial.is_none()
            && self.menu.screen() == Screen::Playing
        {
            let r = &self.sim.state.runners[0];
            self.first_person = match self.first_person {
                None => Some(FirstPerson::new(r, runner::forward(r))),
                Some(_) => None,
            };
        }
        if pressed(3) {
            self.muted = !self.muted;
        }
        if pressed(4) {
            self.along_walls = !self.along_walls;
            self.switched = Some(Instant::now());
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

        self.finish_save();
        let held = EDIT_KEYS.map(|(k, _)| keys.is_down(k));
        let edits: Vec<Edit> = (0..EDIT_KEYS.len())
            .filter(|&i| held[i] && !self.edit_held[i])
            .map(|i| EDIT_KEYS[i].1)
            .collect();
        self.edit_held = held;
        // The key that opens the editor is not also an edit.
        let was_editing = self.menu.screen() == Screen::Editing;

        // Input is sampled per tick, not per frame (ADR-0001 D6).
        let mut inputs = [sample(keys, &PLAYER_1), sample(keys, &PLAYER_2)];
        let pad_inputs: Vec<_> = pads.iter().map(|p| (p.id, sample_pad(p))).collect();
        let start = pads.iter().any(|p| p.is_down(Button::Start));
        let escape = keys.is_down(Key::Escape);
        match self.menu.update(&inputs, &pad_inputs, escape, start) {
            Some(Command::Quit) => return Flow::Exit,
            Some(Command::Restart) => match &mut self.tutorial {
                Some(t) => t.restart(&mut self.sim),
                None => self.sim.restart(),
            },
            Some(Command::Tutorial) => {
                if let Err(e) = self.start_tutorial() {
                    tracing::error!("cannot start the tutorial: {e}");
                    return Flow::Exit;
                }
            }
            Some(Command::Start(rules, difficulty)) => {
                self.level = None;
                self.use_stage(GREYBOX_STAGE);
                if let Err(e) = self.start_match(rules, difficulty) {
                    tracing::error!("cannot start the match: {e}");
                    return Flow::Exit;
                }
            }
            Some(Command::Level(i)) => {
                self.level = Some(i);
                let arena = self.levels[i].arena.clone();
                let difficulty = arena.cpu;
                let started = self
                    .load_level(arena)
                    .and_then(|()| self.start_match(Rules::QUICK, Some(difficulty)));
                if let Err(e) = started {
                    tracing::error!("cannot start the level: {e}");
                    return Flow::Exit;
                }
            }
            Some(Command::Edit(own)) => {
                if let Err(e) = self.open_editor(own) {
                    tracing::error!("cannot open the editor: {e}");
                    return Flow::Exit;
                }
            }
            None => {}
        }
        // After the menu, so the Escape that leaves the editor stops there.
        if was_editing && let Err(e) = self.edit(&edits, mouse) {
            tracing::error!("the editor failed: {e}");
            return Flow::Exit;
        }
        // A test has no pause menu: it goes back to the editor.
        if self.testing && self.menu.screen() == Screen::Paused {
            self.testing = false;
            self.menu.editing();
            if let Err(e) = self.show_edited() {
                tracing::error!("cannot go back to the editor: {e}");
                return Flow::Exit;
            }
        }
        // After the menu, which reads the keys as up and down; sticks point anyway.
        if self.along_walls {
            inputs = inputs.map(along_walls);
        }
        // Leaving a finished level goes back to the ladder, not to the pause menu.
        let finished = matches!(self.sim.state.game.phase, Phase::Over { .. });
        if self.level.is_some() && finished && self.menu.screen() == Screen::Paused {
            self.menu.ladder();
        }
        for (id, f) in &pad_inputs {
            // Alone against the CPU, every pad is player 1.
            let alone = (self.cpu.is_some() || self.tutorial.is_some()).then_some(0);
            if let Some(player) = alone.or(self.menu.player(*id)) {
                inputs[player] = merge(inputs[player], *f);
            }
        }
        let playing = self.menu.screen() == Screen::Playing;
        if let Some(w) = &self.window {
            w.capture_mouse(playing && self.first_person.is_some());
        }
        if let (true, Some(fp)) = (playing, &mut self.first_person) {
            // One player: every pad is player 1, and the arrows look around.
            let axis = |neg, pos| f32::from(keys.is_down(pos)) - f32::from(keys.is_down(neg));
            let arrows = Vec2::new(axis(Key::Left, Key::Right), axis(Key::Down, Key::Up));
            let stick = pads.iter().fold(arrows, |s, p| s + Vec2::from(p.look));
            fp.turn(
                Vec2::from(mouse.moved),
                stick.clamp(Vec2::NEG_ONE, Vec2::ONE),
                dt.as_secs_f32(),
            );
            let one = pad_inputs
                .iter()
                .fold(sample(keys, &PLAYER_1), |a, (_, f)| merge(a, *f));
            inputs = [fp.steer(one, self.sim.state.view), InputFrame::default()];
        }
        // In the tutorial, player 2's jump key and North on a pad skip a lesson.
        if self.tutorial.is_some() && pads.iter().any(|p| p.is_down(Button::North)) {
            inputs[1].buttons |= JUMP_BIT;
        }
        if !playing {
            self.ignored = [u16::MAX; 2];
            // Nothing moves, so there is nothing to interpolate.
            self.prev = self.sim.state.clone();
        }
        for (f, ignored) in inputs.iter_mut().zip(&mut self.ignored) {
            *ignored &= f.buttons;
            f.buttons &= !*ignored;
        }
        for _ in 0..if playing { ticks } else { 0 } {
            self.prev = self.sim.state.clone();
            if let Some(cpu) = &mut self.cpu {
                inputs[1] = cpu.input(&self.sim.state, 1);
            }
            if let Some(t) = &mut self.tutorial {
                let skip = inputs[1].pressed(JUMP_BIT);
                if skip && !self.skip_held {
                    if t.finished() {
                        self.menu.title();
                        break;
                    }
                    t.skip(&mut self.sim);
                    self.prev = self.sim.state.clone();
                }
                self.skip_held = skip;
            }
            // Not `inputs[1]`: the next tick still reads the skip key there.
            let step = match &mut self.tutorial {
                Some(t) => [inputs[0], t.opponent(&self.sim.state)],
                None => inputs,
            };
            self.sim.step(&step);
            if self.sim.state.tagged && !self.prev.tagged {
                tracing::info!(tick = self.sim.state.tick, "tag");
            }
            for cue in sound::cues(&self.prev, &self.sim.state, self.sim.rules()) {
                self.play(cue);
            }
            if let Some(t) = &mut self.tutorial {
                let feet = self.sim.state.runners[0].feet;
                if t.update(&self.prev, &mut self.sim) {
                    self.play(Cue {
                        kind: Kind::Win,
                        runner: None,
                        gain: 0.5,
                    });
                }
                if self.sim.state.runners[0].feet != feet {
                    // Back at the spawns: do not draw the way there.
                    self.prev = self.sim.state.clone();
                }
            }
            let (before, now) = (&self.prev.game, &self.sim.state.game);
            log_match(before, now);
            let won = matches!(now.phase, Phase::Over { winner: 0, .. })
                && !matches!(before.phase, Phase::Over { .. });
            self.runner_cam.record(&self.prev, &self.sim.state);
            // Records are between people.
            if self.cpu.is_none()
                && let Some(rules) = self.sim.rules()
                && self.profile.record(before, now, rules)
                && let Some(saver) = &self.saver
            {
                // Fails only if the saver thread died; play on without it.
                let _ = saver.send(self.profile.clone());
            }
            if let (true, Some(level)) = (won, self.level) {
                self.beat_level(level);
            }
        }

        let (Some(renderer), Some((bone_meshes, ring_mesh, pointer_mesh))) =
            (&mut self.renderer, &self.meshes)
        else {
            return Flow::Continue;
        };
        let (ring_mesh, pointer_mesh) = (*ring_mesh, *pointer_mesh);
        // Behind the match summary, the last moments through the evader's eyes.
        let over = matches!(self.sim.state.game.phase, Phase::Over { .. });
        let in_match = matches!(self.menu.screen(), Screen::Playing | Screen::Paused);
        let replay = if over && in_match {
            self.runner_cam.advance(dt.as_secs_f32())
        } else {
            None
        };
        // The runner whose eyes the camera is at is not drawn.
        let unseen = match &replay {
            Some(_) => Some(self.runner_cam.evader()),
            None => self.first_person.map(|_| 0),
        };
        let replaying = replay.is_some();
        let (from, to, alpha) = replay.unwrap_or((
            self.prev.runners,
            self.sim.state.runners,
            self.clock.alpha(),
        ));
        let tuning = self.sim.tuning();
        let mut runners: Vec<Instance> = Vec::new();
        let mut feet: Vec<Vec3> = Vec::new();
        for (i, ((a, b), color)) in from.iter().zip(&to).zip(RUNNER_COLORS).enumerate() {
            let at = a.feet.lerp(b.feet, alpha);
            feet.push(at);
            if unseen == Some(i) {
                continue;
            }
            // Heading and move come from the newer tick: they are not interpolated.
            // The run cycle moves on with the body, or planted feet would slide.
            let on = (b.phase - a.phase).rem_euclid(1.0);
            let on = if on > 0.5 { 0.0 } else { on };
            let pose = mannequin::pose(b, (a.phase + on * alpha).fract(), tuning);
            let pose = self.blends[i].next(b, pose, dt.as_secs_f32());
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
        let editing = self
            .editor
            .as_ref()
            .filter(|_| self.menu.screen() == Screen::Editing);
        // Alone on the course, the camera stays with player 1.
        let alone = self.tutorial.as_ref().is_some_and(|t| !t.shows_opponent());
        let followed = if alone { &feet[..1] } else { &feet[..] };
        let (center, half) = view::follow_region(&self.stages[self.at].arena, followed);
        let follow = 1.0 - (-FOLLOW_RATE * dt.as_secs_f32()).exp();
        self.focus += (center - self.focus) * follow;
        self.zoom += (half - self.zoom) * follow;
        let arena = &self.stages[self.at].arena;
        let camera = if editing.is_some() {
            view::editor_camera(arena, self.yaw)
        } else {
            view::region_camera(arena, self.focus, self.zoom, self.yaw)
        };
        let sun = self.stages[self.at].sun;
        let hiding = view::occluders(&self.stages[self.at].world, &camera, &feet);
        let ease = 1.0 - (-FADE_RATE * dt.as_secs_f32()).exp();
        for (i, a) in self.fade.iter_mut().enumerate() {
            let target =
                if unseen.is_none() && editing.is_none() && hiding.binary_search(&i).is_ok() {
                    view::FADED_ALPHA
                } else {
                    1.0
                };
            *a += (target - *a) * ease;
        }
        let mut instances = self.stages[self.at].statics.clone();
        for (inst, a) in instances[FIRST_OBSTACLE..].iter_mut().zip(&self.fade) {
            // Snap to opaque when nearly there, so it returns to the opaque draw path.
            inst.color[3] = if *a > 0.995 { 1.0 } else { *a };
        }
        // Height rings, on whatever is below each runner, in its colour, with
        // a pointer to where it faces.
        let rings: Vec<Instance> = feet
            .iter()
            .zip(RUNNER_COLORS)
            .enumerate()
            .filter(|(i, _)| unseen != Some(*i))
            .filter_map(|(i, (f, color))| {
                let ring = view::height_ring(&self.stages[self.at].world, *f)?;
                let facing = ring * Mat4::from_rotation_y(to[i].heading);
                Some(
                    [(ring_mesh, ring), (pointer_mesh, facing)].map(|(mesh, transform)| Instance {
                        mesh,
                        transform,
                        color,
                        material: view::MARKER,
                    }),
                )
            })
            .flatten()
            .collect();
        instances.extend(runners);
        instances.extend(rings);
        let target = self.tutorial.as_ref().and_then(Tutorial::target);
        if let Some(transform) =
            target.and_then(|at| view::height_ring(&self.stages[self.at].world, at))
        {
            instances.push(Instance {
                mesh: ring_mesh,
                transform,
                color: TARGET_COLOR,
                material: view::MARKER,
            });
        }

        if let Some(e) = editing {
            if let Some(inst) = e
                .highlight()
                .and_then(|i| instances.get_mut(FIRST_OBSTACLE + i))
            {
                for c in &mut inst.color[..3] {
                    *c = (*c * 1.8).min(1.0);
                }
            }
            if let Some(o) = e.ghost() {
                let p = view::obstacle_part(&o, &e.arena.obstacles, tuning);
                let [r, g, b, _] = p.color;
                instances.push(Instance {
                    mesh: self.uploaded.id(p.mesh, renderer),
                    transform: p.transform,
                    color: [r, g, b, 0.5],
                    material: p.material,
                });
            }
        }

        // Overlay: colliders, plus the chaser's hand tag volumes as crosses.
        let mut lines = Vec::new();
        if self.show_colliders {
            lines.extend_from_slice(&self.stages[self.at].collider_lines);
            let chaser = usize::from(self.sim.state.game.chaser);
            for h in self.sim.state.hands[chaser] {
                lines.extend(view::cross(h, chase::tag::HAND_RADIUS, TAG_COLOR));
            }
        }
        let (cols, _) = renderer.ui_size();
        // The pause menu would cover the match summary, so it replaces it.
        let mut text = match self.menu.screen() {
            Screen::Paused if over => Vec::new(),
            // The pause menu would cover the instructions.
            Screen::Playing | Screen::Paused if self.tutorial.is_some() => {
                let t = self.tutorial.iter().filter(|_| playing);
                t.flat_map(|t| t.text(self.sim.state.view, cols, self.along_walls))
                    .collect()
            }
            Screen::Playing | Screen::Paused => {
                chase::hud::hud(&self.sim.state, self.sim.rules(), cols, RUNNER_COLORS)
            }
            Screen::Editing => editing.map(|e| e.text(cols)).unwrap_or_default(),
            Screen::Title
            | Screen::Cpu
            | Screen::EditList
            | Screen::Levels
            | Screen::Controllers
            | Screen::Records => Vec::new(),
        };
        if self.sim.rules().is_none()
            && self.tutorial.is_none()
            && self.menu.screen() == Screen::Playing
        {
            text.push(Text {
                col: 1,
                row: -2,
                text: " V: SWITCH VIEW ".into(),
                color: [0.9, 0.9, 0.92, 1.0],
            });
        }
        if let (Some(cpu), Screen::Playing) = (&self.cpu, self.menu.screen()) {
            text.push(Text {
                col: 1,
                row: -2,
                text: format!(" P2: CPU, {} ", cpu.difficulty.name()),
                color: RUNNER_COLORS[1],
            });
        }
        if self.testing {
            let s = " TESTING. ESC: BACK TO THE EDITOR ";
            text.push(Text {
                col: (cols as i32 - s.len() as i32) / 2,
                row: -2,
                text: s.into(),
                color: [0.9, 0.9, 0.92, 1.0],
            });
        }
        if let (Some(level), true, Screen::Playing) = (self.level, over, self.menu.screen()) {
            let won = matches!(self.sim.state.game.phase, Phase::Over { winner: 0, .. });
            let s = match (won, level + 1 < self.levels.len()) {
                (true, true) => " LEVEL BEATEN! ESC: NEXT LEVEL ",
                (true, false) => " YOU BEAT THE WHOLE LADDER! ESC: LADDER ",
                (false, _) => " NOT THIS TIME. ESC: LADDER ",
            };
            text.push(Text {
                col: (cols as i32 - s.len() as i32) / 2,
                row: -4,
                text: s.into(),
                color: [0.9, 0.9, 0.92, 1.0],
            });
        }
        if self.switched.is_some_and(|t| t.elapsed() < KEY_STYLE_SHOWN) {
            let s = if self.along_walls {
                " KEYS: ALONG THE WALLS "
            } else {
                " KEYS: UP, DOWN, LEFT, RIGHT "
            };
            text.push(Text {
                col: (cols as i32 - s.len() as i32) / 2,
                row: 6,
                text: s.into(),
                color: [0.9, 0.9, 0.92, 1.0],
            });
        }
        text.extend(self.menu.text(cols, RUNNER_COLORS, &self.profile));
        let scene = Scene {
            text: &text,
            clear: CLEAR,
            camera: match (replaying, &mut self.first_person) {
                (true, _) => {
                    let evader = self.runner_cam.evader();
                    Camera::Perspective(runner_cam::camera(&to, &feet, evader))
                }
                (_, Some(fp)) => Camera::Perspective(fp.camera(&to[0], feet[0], dt.as_secs_f32())),
                _ => Camera::Ortho(camera),
            },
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

impl Game {
    fn use_stage(&mut self, at: usize) {
        self.at = at;
        self.fade = vec![1.0; self.stages[at].arena.obstacles.len()];
    }

    /// Puts `arena` on the level stage and switches to it.
    fn load_level(&mut self, arena: Arena) -> Result<(), Box<dyn Error>> {
        let mut stage = Stage::new(arena)?;
        if let Some(renderer) = &mut self.renderer {
            stage.upload(renderer, &mut self.uploaded, self.sim.tuning());
        }
        self.stages[LEVEL_STAGE] = stage;
        self.use_stage(LEVEL_STAGE);
        Ok(())
    }

    /// Shows the levels as they are now in the menus.
    fn list_levels(&mut self) {
        self.menu.levels = levels::rows(&self.levels, &self.profile.beaten);
        self.menu.own = levels::own_places(&self.levels)
            .into_iter()
            .map(|i| levels::shown_name(&self.levels[i].arena))
            .collect();
    }

    /// Opens the editor on one of the player's levels, or on a new one.
    fn open_editor(&mut self, own: Option<usize>) -> Result<(), Box<dyn Error>> {
        let level = own.map(|i| &self.levels[levels::own_places(&self.levels)[i]]);
        self.editor = Some(match level {
            Some(l) => Editor::new(l.arena.clone(), Some(l.id.clone())),
            None => Editor::new(editor::blank(), None),
        });
        if let Some((_, current)) = &mut self.saving {
            *current = false;
        }
        self.show_edited()
    }

    /// Shows the edited level, with the runners standing on their starts.
    fn show_edited(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(editor) = &self.editor else {
            return Ok(());
        };
        let arena = editor.arena.clone();
        self.sim = ChaseSim::new(&arena, self.sim.tuning().clone(), new_seed())?;
        self.prev = self.sim.state.clone();
        self.load_level(arena)?;
        self.level = None;
        self.cpu = None;
        self.tutorial = None;
        self.first_person = None;
        Ok(())
    }

    /// One frame of the editor's input.
    fn edit(&mut self, edits: &[Edit], mouse: &Mouse) -> Result<(), Box<dyn Error>> {
        let (Some(editor), Some(window)) = (&mut self.editor, &self.window) else {
            return Ok(());
        };
        let stage = &self.stages[LEVEL_STAGE];
        let (w, h) = window.size();
        let camera = view::editor_camera(&stage.arena, self.yaw);
        let ray = mouse
            .at
            .map(|at| camera.ray(at, w as f32 / h.max(1) as f32));
        editor.point(ray, &stage.world);
        if mouse.left_pressed {
            editor.press();
        }
        if !mouse.left {
            editor.release();
        }
        if mouse.right_pressed {
            editor.delete();
        }
        let request = edits.iter().find_map(|e| editor.act(*e));
        let changed = editor.arena != stage.arena;
        match request {
            Some(Request::Leave) => {
                self.editor = None;
                self.menu.edit_list();
                return Ok(());
            }
            Some(Request::Save) => self.save_level(),
            Some(Request::Test) => {
                let arena = editor.arena.clone();
                let difficulty = arena.cpu;
                self.load_level(arena)?;
                self.start_match(Rules::QUICK, Some(difficulty))?;
                self.testing = true;
                self.menu.test();
                return Ok(());
            }
            None => {}
        }
        if changed { self.show_edited() } else { Ok(()) }
    }

    /// Saves the edited level on another thread; `finish_save` gets the result.
    fn save_level(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(dir) = self.levels_dir.clone() else {
            editor.not_saved("no user data directory");
            return;
        };
        if self.saving.is_some() {
            editor.not_saved("still saving, try again");
            return;
        }
        editor.saving();
        let (id, arena) = (editor.id.clone(), editor.arena.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // Fails only if the game is gone.
            let _ = tx.send(levels::save(&dir, id, arena).map_err(|e| e.to_string()));
        });
        self.saving = Some((rx, true));
    }

    /// Takes in a finished save, if there is one.
    fn finish_save(&mut self) {
        let Some((rx, current)) = &self.saving else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the save stopped".into()),
        };
        let editor = self.editor.as_mut().filter(|_| *current);
        self.saving = None;
        match result {
            Ok(level) => {
                tracing::info!("level saved: {}", level.id);
                if let Some(e) = editor {
                    e.saved(&level.id, &level.arena);
                }
                // The level being played may move on the ladder.
                let playing = self.level.map(|i| self.levels[i].id.clone());
                levels::put(&mut self.levels, level);
                self.level = playing.and_then(|id| self.levels.iter().position(|l| l.id == id));
                self.list_levels();
            }
            Err(e) => {
                tracing::error!("level not saved: {e}");
                if let Some(editor) = editor {
                    editor.not_saved(&e);
                }
            }
        }
    }

    /// Starts a match on the stage in use, against the CPU if a difficulty is given.
    fn start_match(
        &mut self,
        rules: Rules,
        difficulty: Option<Difficulty>,
    ) -> Result<(), Box<dyn Error>> {
        let arena = &self.stages[self.at].arena;
        self.cpu = match difficulty {
            Some(d) => Some(Cpu::new(Nav::new(arena)?, d, new_seed())),
            None => None,
        };
        self.sim = ChaseSim::new_match(arena, self.sim.tuning().clone(), new_seed(), rules)?;
        self.prev = self.sim.state.clone();
        self.tutorial = None;
        self.first_person = None;
        Ok(())
    }

    /// Player 1 beat the ladder level: remember it and open the next one.
    fn beat_level(&mut self, level: usize) {
        if self.profile.beat(&self.levels[level].id) {
            self.list_levels();
            if let Some(saver) = &self.saver {
                // Fails only if the saver thread died; play on without it.
                let _ = saver.send(self.profile.clone());
            }
        }
    }

    fn start_tutorial(&mut self) -> Result<(), Box<dyn Error>> {
        self.use_stage(TRAINING_STAGE);
        self.level = None;
        let nav = Nav::new(&self.stages[self.at].arena)?;
        self.sim = ChaseSim::new(
            &self.stages[self.at].arena,
            self.sim.tuning().clone(),
            new_seed(),
        )?;
        self.tutorial = Some(Tutorial::new(nav, new_seed(), &mut self.sim));
        self.prev = self.sim.state.clone();
        self.skip_held = false;
        self.cpu = None;
        self.first_person = None;
        Ok(())
    }

    fn play(&mut self, cue: Cue) {
        let Some((audio, sounds)) = self.audio.as_mut().filter(|_| !self.muted) else {
            return;
        };
        let mut p = Playback {
            gain: cue.gain,
            ..Playback::default()
        };
        if let Some(i) = cue.runner {
            // From where the runner is on screen, and a little lower for
            // player 2, so they can be told apart.
            let (right, _) = runner::view_basis(self.sim.state.view);
            let aside = (self.sim.state.runners[i].feet - self.focus).dot(right);
            p.pan = (aside / self.zoom * 0.7).clamp(-0.7, 0.7);
            p.pitch = [1.0, 0.88][i];
        }
        let n = Kind::ALL.iter().position(|k| *k == cue.kind);
        audio.play(&sounds[n.expect("ALL has every kind")], p);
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
    // (no timer, score or out of bounds); the greybox opens on the title.
    let training = std::env::var("CHARCOAL_ARENA").is_ok_and(|v| v == "training");
    let data = charcoal_platform::data_dir("Charcoal");
    let levels_dir = data.as_ref().map(|d| d.join("levels"));
    let levels = levels::ladder(levels_dir.as_deref());
    let stages = [
        Stage::new(Arena::from_ron(GREYBOX)?)?,
        Stage::new(Arena::from_ron(TRAINING)?)?,
        Stage::new(editor::blank())?,
    ];
    let at = if training {
        TRAINING_STAGE
    } else {
        GREYBOX_STAGE
    };
    let arena = &stages[at].arena;
    let tuning = Tuning::from_ron(TUNING)?;
    let sim = if training {
        ChaseSim::new(arena, tuning, new_seed())?
    } else {
        ChaseSim::new_match(arena, tuning, new_seed(), Rules::QUICK)?
    };
    // shortcut: watches the source tree's file, so hot reload works only from
    // a checkout (cargo run); a packaged build keeps the embedded tuning.
    let tuning_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/tuning.ron");
    let spawns: Vec<Vec3> = arena.spawns.iter().map(|&p| Vec3::from(p)).collect();
    let (focus, zoom) = view::follow_region(arena, &spawns);
    let audio = match Audio::new() {
        Ok(audio) => {
            let make = |k| Sound::from_samples(sound::RATE, &sound::samples(k));
            Some((audio, Kind::ALL.map(make).to_vec()))
        }
        Err(e) => {
            tracing::warn!("no sound: {e}");
            None
        }
    };
    let path = data.map(|d| d.join("profile.ron"));
    let (profile, saver) = match path.map(|p| (profile::load(&p), p)) {
        Some((Ok(profile), path)) => (profile, Some(profile::saver(path))),
        Some((Err(e), path)) => {
            tracing::warn!("records will not be saved: {}: {e}", path.display());
            (Profile::default(), None)
        }
        None => {
            tracing::warn!("records will not be saved: no user data directory");
            (Profile::default(), None)
        }
    };
    let menu = Menu::new(if training {
        Screen::Playing
    } else {
        Screen::Title
    });
    let mut game = Game {
        profile,
        saver,
        tuning: tuning_path.exists().then(|| reload::watch(tuning_path)),
        show_colliders: false,
        look: Look::default(),
        was_down: [false; 5],
        fade: vec![1.0; arena.obstacles.len()],
        yaw: view_yaw(arena.view),
        focus,
        zoom,
        stages,
        at,
        levels,
        level: None,
        levels_dir,
        editor: None,
        testing: false,
        edit_held: [false; EDIT_KEYS.len()],
        saving: None,
        uploaded: Meshes::default(),
        renderer: None,
        meshes: None,
        clock: FixedClock::default_60hz(),
        last_frame: Instant::now(),
        fps: FpsCounter::default(),
        prev: sim.state.clone(),
        sim,
        menu,
        ignored: [0; 2],
        runner_cam: RunnerCam::default(),
        blends: Default::default(),
        audio,
        muted: false,
        cpu: None,
        tutorial: None,
        along_walls: false,
        switched: None,
        skip_held: false,
        first_person: None,
        window: None,
    };
    game.list_levels();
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
        let f = sample_pad(&Gamepad::new([1.0, -0.5], &[Button::South]));
        assert_eq!((f.move_x, f.move_y), (127, -64));
        assert_eq!(f.buttons, JUMP_BIT | SPRINT_BIT);
        // A light push walks.
        let f = sample_pad(&Gamepad::new([0.4, 0.4], &[]));
        assert_eq!(f.buttons, 0);
        // The d-pad runs when the stick is centred; shoulders orbit.
        let f = sample_pad(&Gamepad::new(
            [0.0; 2],
            &[Button::DPadUp, Button::LeftShoulder],
        ));
        assert_eq!((f.move_x, f.move_y), (0, 127));
        assert_eq!(f.buttons, VIEW_LEFT_BIT | SPRINT_BIT);
        // East crouches, West is the role's action.
        let f = sample_pad(&Gamepad::new([0.0; 2], &[Button::East, Button::West]));
        assert_eq!(f.buttons, CROUCH_BIT | ACTION_BIT);
    }

    #[test]
    fn single_keys_run_along_the_walls() {
        let turned = |x, y| {
            let f = along_walls(InputFrame {
                buttons: 0,
                move_x: x,
                move_y: y,
            });
            (f.move_x, f.move_y)
        };
        // Up, right, down, left: one step clockwise on screen.
        assert_eq!(turned(0, 127), (127, 127));
        assert_eq!(turned(127, 0), (127, -127));
        assert_eq!(turned(0, -127), (-127, -127));
        assert_eq!(turned(-127, 0), (-127, 127));
        // Two keys go straight across the screen.
        assert_eq!(turned(127, 127), (127, 0));
        assert_eq!(turned(-127, -127), (-127, 0));
        assert_eq!(turned(0, 0), (0, 0));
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
        // Whichever moves decides between running and walking.
        let nudge = InputFrame { move_x: 20, ..keys };
        assert_eq!(merge(nudge, pad).buttons, JUMP_BIT);
    }
}
