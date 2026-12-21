//! Kinematic runner controller on Rapier shape casts (ARCHITECTURE.md M3).
//!
//! Camera-relative run and sprint, braking for sharp turns, gravity,
//! collide-and-slide against the static arena, ground snap on slopes, jumps
//! with coyote time and input buffering, automatic vaults and climb-ups,
//! ledge grab and hang, wall-runs and wall-jumps. Everything here runs inside
//! the deterministic tick: float maths only through `libm` or IEEE-exact
//! operations, no frame time, no unordered iteration.

use charcoal_core::InputFrame;
use charcoal_math::Vec3;
use charcoal_physics::{Capsule, StaticWorld};
use serde::Deserialize;

pub const DT: f32 = 1.0 / 60.0;
pub const SPRINT_BIT: u16 = 1;
pub const JUMP_BIT: u16 = 2;
/// Orbit the shared camera 90 degrees left or right (ADR-0002).
pub const VIEW_LEFT_BIT: u16 = 4;
pub const VIEW_RIGHT_BIT: u16 = 8;
/// Crouch; slide when sprinting, roll when landing (docs/MOVES.md, moveset 2).
pub const CROUCH_BIT: u16 = 16;
/// The role's action: juke when evading, lunge when chasing (moveset 2).
pub const ACTION_BIT: u16 = 32;

/// Runner collision shape: 0.3 m radius, 1.8 m tall.
pub const CAPSULE: Capsule = Capsule {
    half_height: 0.6,
    radius: 0.3,
};
/// Capsule centre above the feet.
const CENTER: f32 = CAPSULE.half_height + CAPSULE.radius;
/// Crouched or sliding: 1.0 m tall, same radius and feet.
pub const CROUCHED: Capsule = Capsule {
    half_height: 0.2,
    radius: 0.3,
};
const CROUCHED_CENTER: f32 = CROUCHED.half_height + CROUCHED.radius;
/// Gap kept between the capsule and surfaces, so sliding never starts inside one.
const SKIN: f32 = 0.01;
const MAX_SLIDES: usize = 4;

/// Number of camera views: isometric, 90 degrees apart (ADR-0002).
pub const VIEWS: u8 = 4;

/// Camera yaw of a view, for the renderer: 45 degrees plus 90 per step.
pub fn view_yaw(view: u8) -> f32 {
    core::f32::consts::FRAC_PI_4 + f32::from(view % VIEWS) * core::f32::consts::FRAC_PI_2
}

/// Screen right and screen up (away from the camera) on the ground plane
/// for a view. Built from exact swaps and sign flips, no trigonometry, so
/// every platform gets the same bits.
pub fn view_basis(view: u8) -> (Vec3, Vec3) {
    let h = core::f32::consts::FRAC_1_SQRT_2;
    let (mut right, mut away) = (Vec3::new(h, 0.0, -h), Vec3::new(-h, 0.0, -h));
    // Each step turns both 90 degrees about +Y, as the camera yaw does.
    let turn = |v: Vec3| Vec3::new(v.z, 0.0, -v.x);
    for _ in 0..view % VIEWS {
        right = turn(right);
        away = turn(away);
    }
    (right, away)
}

/// Movement tuning, loaded from RON. The version guards the format.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tuning {
    pub version: u32,
    /// Default speed; holding sprint gives `sprint_speed`.
    pub walk_speed: f32,
    pub sprint_speed: f32,
    pub ground_accel: f32,
    pub ground_brake: f32,
    pub air_accel: f32,
    pub gravity: f32,
    /// Upward speed kept when jump is released early.
    pub jump_release_speed: f32,
    pub jump_speed: f32,
    pub max_fall_speed: f32,
    pub coyote_ticks: u8,
    pub jump_buffer_ticks: u8,
    pub max_slope_deg: f32,
    pub ground_snap: f32,
    pub vault_min_height: f32,
    pub vault_max_height: f32,
    pub vault_max_depth: f32,
    pub vault_reach: f32,
    pub vault_min_speed: f32,
    /// Top speed while crouched.
    pub crouch_speed: f32,
    /// A crouch press while sprinting at least this fast slides.
    pub slide_min_speed: f32,
    /// Speed lost per second while sliding.
    pub slide_decel: f32,
    /// Longest slide.
    pub slide_max_ticks: u8,
    /// Juke: sideways speed, how long it lasts, then the wait before the next.
    pub juke_speed: f32,
    pub juke_ticks: u8,
    pub juke_cooldown_ticks: u8,
    /// Lunge: forward and upward speed of the dive, the time down after
    /// landing, then the wait before the next.
    pub lunge_speed: f32,
    pub lunge_up_speed: f32,
    pub lunge_recover_ticks: u8,
    pub lunge_cooldown_ticks: u8,
    /// Landing faster than this (m/s down) is a big drop: roll or stumble.
    pub roll_min_fall_speed: f32,
    /// A crouch press this close before landing rolls.
    pub roll_window_ticks: u8,
    pub roll_ticks: u8,
    pub stumble_ticks: u8,
    pub vault_speed: f32,
    pub vault_rise_speed: f32,
    pub vault_clearance: f32,
    pub climb_max_height: f32,
    pub climb_speed: f32,
    pub climb_rise_speed: f32,
    pub grab_min_height: f32,
    pub grab_max_height: f32,
    pub grab_reach: f32,
    pub grab_max_rise_speed: f32,
    pub hang_drop: f32,
    pub hang_climb_ticks: u8,
    pub regrab_ticks: u8,
    pub wallrun_min_speed: f32,
    pub wallrun_reach: f32,
    pub wallrun_up_speed: f32,
    pub wallrun_gravity: f32,
    pub wallrun_max_ticks: u8,
    pub wallrun_cooldown_ticks: u8,
    pub wall_jump_push: f32,
    pub wall_jump_up: f32,
    pub wall_jump_window: u8,
}

pub const TUNING_VERSION: u32 = 1;
/// The tuning the game ships with today.
pub const TUNING: &str = include_str!("../assets/tuning.ron");

#[derive(Debug, thiserror::Error)]
pub enum TuningError {
    #[error("tuning RON: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("tuning format version {0} is not supported (expected {TUNING_VERSION})")]
    Version(u32),
    #[error("tuning: {0} must be finite and positive")]
    Invalid(&'static str),
}

impl Tuning {
    pub fn from_ron(text: &str) -> Result<Self, TuningError> {
        let t: Tuning = ron::from_str(text)?;
        if t.version != TUNING_VERSION {
            return Err(TuningError::Version(t.version));
        }
        let fields = [
            ("walk_speed", t.walk_speed),
            ("jump_release_speed", t.jump_release_speed),
            ("sprint_speed", t.sprint_speed),
            ("ground_accel", t.ground_accel),
            ("ground_brake", t.ground_brake),
            ("air_accel", t.air_accel),
            ("gravity", t.gravity),
            ("jump_speed", t.jump_speed),
            ("max_fall_speed", t.max_fall_speed),
            ("max_slope_deg", t.max_slope_deg),
            ("ground_snap", t.ground_snap),
            ("vault_min_height", t.vault_min_height),
            ("vault_max_height", t.vault_max_height),
            ("vault_max_depth", t.vault_max_depth),
            ("vault_reach", t.vault_reach),
            ("vault_min_speed", t.vault_min_speed),
            ("crouch_speed", t.crouch_speed),
            ("slide_min_speed", t.slide_min_speed),
            ("slide_decel", t.slide_decel),
            ("juke_speed", t.juke_speed),
            ("lunge_speed", t.lunge_speed),
            ("lunge_up_speed", t.lunge_up_speed),
            ("roll_min_fall_speed", t.roll_min_fall_speed),
            ("vault_speed", t.vault_speed),
            ("vault_rise_speed", t.vault_rise_speed),
            ("vault_clearance", t.vault_clearance),
            ("climb_max_height", t.climb_max_height),
            ("climb_speed", t.climb_speed),
            ("climb_rise_speed", t.climb_rise_speed),
            ("grab_min_height", t.grab_min_height),
            ("grab_max_height", t.grab_max_height),
            ("grab_reach", t.grab_reach),
            ("grab_max_rise_speed", t.grab_max_rise_speed),
            ("hang_drop", t.hang_drop),
            ("wallrun_min_speed", t.wallrun_min_speed),
            ("wallrun_reach", t.wallrun_reach),
            ("wallrun_up_speed", t.wallrun_up_speed),
            ("wallrun_gravity", t.wallrun_gravity),
            ("wall_jump_push", t.wall_jump_push),
            ("wall_jump_up", t.wall_jump_up),
        ];
        if let Some((name, _)) = fields.iter().find(|(_, v)| !(v.is_finite() && *v > 0.0)) {
            return Err(TuningError::Invalid(name));
        }
        Ok(t)
    }
}

/// One runner's movement state: part of the rollback snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Runner {
    /// Bottom of the capsule.
    pub feet: Vec3,
    pub velocity: Vec3,
    /// Facing about +Y in radians; 0 faces +X.
    pub heading: f32,
    pub grounded: bool,
    /// Normal of the ground under a grounded runner.
    pub ground_normal: Vec3,
    /// Ticks left in which a jump still works after leaving the ground.
    pub coyote: u8,
    /// Ticks left in which a buffered jump press still fires.
    pub jump_buffer: u8,
    /// Jump was held last tick (jumps fire on the press, not the hold).
    pub jump_held: bool,
    /// Crouch was held last tick (a slide starts on the press).
    pub crouch_held: bool,
    /// Low body (`CROUCHED`): crouching or sliding, or kept low by a ceiling.
    pub crouched: bool,
    /// Ticks into a slide; 0 when not sliding.
    pub slide_ticks: u8,
    /// Juke, lunge or lunge recovery in progress, if any.
    pub action: Option<Action>,
    /// Action was held last tick (actions fire on the press).
    pub action_held: bool,
    /// Ticks until the action can be used again.
    pub action_cooldown: u8,
    /// Ticks left in which a landing rolls (crouch pressed in the air).
    pub roll_buffer: u8,
    /// Vault or climb in progress, if any.
    pub path: Option<PathMove>,
    /// Hanging from a ledge, if so.
    pub hang: Option<Hang>,
    /// Ticks before the runner can grab a ledge again after dropping.
    pub regrab: u8,
    /// How far through the run cycle (0..1), advanced by ground distance;
    /// poses the mannequin, whose hands are the tag volumes.
    pub phase: f32,
    /// Rising from a ground jump with jump still held: releasing it cuts the
    /// rise (variable jump height: a tap hops, a hold jumps fully).
    pub jump_rising: bool,
    /// Running along a wall, if so.
    pub wall_run: Option<WallRun>,
    /// Ticks before another wall-run can start.
    pub wall_cooldown: u8,
    /// Normal of the last wall touched in the air, and ticks left in which a
    /// jump still kicks off it.
    pub wall_normal: Vec3,
    pub wall_ticks: u8,
    /// Normal of the wall last kicked off since landing (zero if none), so
    /// one wall cannot be climbed by kicking off it again and again.
    pub last_wall_jump: Vec3,
}

/// Running along a wall: horizontal motion follows `dir`, gravity is weak.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallRun {
    /// Horizontal, out of the wall.
    pub normal: Vec3,
    /// Horizontal, along the wall in the running direction.
    pub dir: Vec3,
    pub ticks: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Vault,
    Climb,
}

/// The role's action button (docs/MOVES.md): the evader jukes, the chaser lunges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// Quick burst to the side.
    Juke,
    /// Dive forward with the arms out: longer reach.
    Lunge,
    /// Down after a lunge, getting up.
    Recover,
    /// Rolling out of a big drop (crouch pressed just before landing): keeps speed.
    Roll,
    /// Landed a big drop without rolling: slowed for a moment.
    Stumble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
    /// Ticks since it started.
    pub ticks: u8,
}

/// A scripted move: the feet follow `from` to `over` (rising to clear the
/// obstacle top), then `over` to `to` (crossing it or stepping onto it), one
/// tick at a time. Collision is off along the path, which was swept clear
/// before the move started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathMove {
    pub kind: Move,
    pub from: Vec3,
    pub over: Vec3,
    pub to: Vec3,
    /// Ticks done so far.
    pub tick: u8,
    /// Ticks to rise, and in all.
    pub rise_ticks: u8,
    pub ticks: u8,
    /// Velocity when the move ends.
    pub exit: Vec3,
}

/// Hanging from a ledge: the feet stay put below it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hang {
    /// Horizontal direction into the wall.
    pub dir: Vec3,
    /// Height of the ledge top.
    pub top: f32,
    /// Ticks spent hanging.
    pub ticks: u8,
}

impl Runner {
    pub fn at(feet: Vec3) -> Self {
        Self {
            feet,
            ground_normal: Vec3::Y,
            ..Self::default()
        }
    }
}

/// World-space direction for a camera-relative stick in `view`: +x is
/// screen right, +y is screen up (away from the camera). Length is at most 1.
pub fn wish_direction(input: &InputFrame, view: u8) -> Vec3 {
    let (right, away) = view_basis(view);
    let x = f32::from(input.move_x) / 127.0;
    let y = f32::from(input.move_y) / 127.0;
    (right * x + away * y).clamp_length_max(1.0)
}

/// A grounded runner pushing slantwise into a wall runs along it at full
/// speed. The walls stand diagonally on screen, so one key follows them.
fn follow_wall(r: &Runner, wish: Vec3, world: &StaticWorld) -> Vec3 {
    /// How near the wall has to be, in metres.
    const NEAR: f32 = 0.1;
    let len = wish.length();
    if len < 0.1 {
        return wish;
    }
    let (body, center) = body(r);
    let n = match world.sweep_capsule(body, r.feet + Vec3::Y * center, wish / len * NEAR) {
        Some(hit) if hit.normal.y.abs() < 0.3 => {
            Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize()
        }
        _ => return wish,
    };
    let along = wish - n * wish.dot(n).min(0.0);
    // Pushing nearly straight in (within 30 degrees) means stop, not follow.
    if along.length() < 0.5 * len {
        return wish;
    }
    along.normalize() * len
}

/// Advance one runner by one tick. `chasing` picks the action button's
/// move: lunge for the chaser, juke for the evader.
pub fn step(
    r: &mut Runner,
    input: &InputFrame,
    view: u8,
    world: &StaticWorld,
    t: &Tuning,
    walls: Option<f32>,
    chasing: bool,
) {
    let wish = wish_direction(input, view);
    let jump_down = input.pressed(JUMP_BIT);
    if jump_down && !r.jump_held {
        r.jump_buffer = t.jump_buffer_ticks;
    } else {
        r.jump_buffer = r.jump_buffer.saturating_sub(1);
    }
    r.jump_held = jump_down;
    let crouch_down = input.pressed(CROUCH_BIT);
    let crouch_pressed = crouch_down && !r.crouch_held;
    r.crouch_held = crouch_down;
    let action_down = input.pressed(ACTION_BIT);
    let action_pressed = action_down && !r.action_held;
    r.action_held = action_down;
    r.action_cooldown = r.action_cooldown.saturating_sub(1);
    r.roll_buffer = r.roll_buffer.saturating_sub(1);
    if crouch_pressed && !r.grounded {
        r.roll_buffer = t.roll_window_ticks;
    }
    if r.grounded {
        r.coyote = t.coyote_ticks;
    } else {
        r.coyote = r.coyote.saturating_sub(1);
    }

    r.regrab = r.regrab.saturating_sub(1);
    r.wall_cooldown = r.wall_cooldown.saturating_sub(1);
    r.wall_ticks = r.wall_ticks.saturating_sub(1);
    if r.grounded {
        r.last_wall_jump = Vec3::ZERO;
    }
    let mut kicked = false;
    if let Some(mut h) = r.hang {
        r.velocity = Vec3::ZERO;
        r.grounded = false;
        r.coyote = 0;
        h.ticks = h.ticks.saturating_add(1);
        let push = wish.dot(h.dir);
        let ledge = Ledge {
            gap: 0.0,
            face: CAPSULE.radius,
            top: h.top,
        };
        let climb = r.jump_buffer > 0 || (push > 0.5 && h.ticks >= t.hang_climb_ticks);
        if push < -0.5 && r.jump_buffer > 0 {
            // Kick off the wall, away and up.
            r.hang = None;
            r.regrab = t.regrab_ticks;
            wall_jump(r, -h.dir, t);
            kicked = true;
        } else if push < -0.5 {
            // Let go and fall.
            r.hang = None;
            r.regrab = t.regrab_ticks;
            return;
        }
        if kicked {
        } else if climb && let Some(m) = climb_onto(r.feet, h.dir, &ledge, t, world) {
            r.jump_buffer = 0;
            r.hang = None;
            r.path = Some(m);
        } else {
            r.hang = Some(h);
            return;
        }
    }
    let sprint = input.pressed(SPRINT_BIT);
    if r.path.is_none() {
        crouch_and_slide(r, crouch_down, crouch_pressed, sprint, world, t);
    }
    if r.path.is_none() {
        advance_action(r, wish, action_pressed, chasing, t);
    }
    if r.path.is_none() && r.grounded && !r.crouched && r.action.is_none() {
        r.path = plan_ground_move(r, wish, world, t);
    }
    if r.path.is_none()
        && r.action.is_none()
        && !r.grounded
        && r.regrab == 0
        && let Some((feet, h)) = try_grab(r, wish, world, t)
    {
        r.feet = feet;
        r.velocity = Vec3::ZERO;
        r.jump_rising = false;
        r.hang = Some(h);
        r.jump_buffer = 0;
        return;
    }
    if let Some(mut v) = r.path {
        v.tick += 1;
        let before = r.feet;
        r.feet = if v.tick <= v.rise_ticks {
            v.from
                .lerp(v.over, f32::from(v.tick) / f32::from(v.rise_ticks))
        } else {
            let cross = v.ticks - v.rise_ticks;
            v.over
                .lerp(v.to, f32::from(v.tick - v.rise_ticks) / f32::from(cross))
        };
        r.velocity = (r.feet - before) / DT;
        r.grounded = false;
        r.coyote = 0;
        if v.tick >= v.ticks {
            // Hand back to the physics: a vault keeps the run speed.
            r.velocity = v.exit;
            r.path = None;
        } else {
            r.path = Some(v);
        }
        return;
    }

    if r.wall_run.is_none()
        && r.action.is_none()
        && !r.grounded
        && !kicked
        && sprint
        && r.wall_cooldown == 0
    {
        r.wall_run = start_wall_run(r, wish, world, t);
        if r.wall_run.is_some() {
            r.velocity.y = r.velocity.y.max(t.wallrun_up_speed);
        }
    }

    // Horizontal velocity eases toward the stick's target velocity.
    let top = if r.crouched {
        t.crouch_speed
    } else if sprint {
        t.sprint_speed
    } else {
        t.walk_speed
    };
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    let flat = if let Some(w) = r.wall_run {
        // Along the wall at sprint speed, pressed lightly into it to keep contact.
        let along = move_toward(
            Vec3::X * flat.dot(w.dir).max(0.0),
            Vec3::X * top,
            t.ground_accel * DT,
        )
        .x;
        w.dir * along - w.normal
    } else if kicked {
        flat
    } else if let Some(a) = r.action {
        // Juke and lunge carry their burst; recovery brakes to a stop.
        match a.kind {
            ActionKind::Juke | ActionKind::Lunge | ActionKind::Roll => flat,
            ActionKind::Recover => move_toward(flat, Vec3::ZERO, t.ground_brake * DT),
            ActionKind::Stumble => move_toward(flat, wish * t.crouch_speed, t.ground_brake * DT),
        }
    } else if r.slide_ticks > 0 {
        // Locked to its direction, slowing down.
        let speed = flat.length();
        flat * ((speed - t.slide_decel * DT).max(0.0) / speed)
    } else {
        let target = if r.grounded {
            follow_wall(r, wish, world) * top
        } else {
            wish * top
        };
        let accel = if !r.grounded {
            t.air_accel
        } else if wish.length_squared() < 0.01 || target.dot(flat) < 0.0 {
            // Stopping, or reversing: brake hard so sharp turns feel sharp.
            t.ground_brake
        } else {
            t.ground_accel
        };
        move_toward(flat, target, accel * DT)
    };
    r.velocity.x = flat.x;
    r.velocity.z = flat.z;

    // A roll can jump straight out; a lunge, its recovery and a stumble can't.
    let diving = r.action.is_some_and(|a| {
        matches!(
            a.kind,
            ActionKind::Lunge | ActionKind::Recover | ActionKind::Stumble
        )
    });
    let jumped = !kicked
        && !diving
        && r.jump_buffer > 0
        && (r.grounded || r.coyote > 0)
        && (!r.crouched || can_stand(r.feet, world));
    let wall = r.wall_run.map_or(r.wall_normal, |w| w.normal);
    let wall_jumped = !jumped
        && !kicked
        && !r.grounded
        && r.jump_buffer > 0
        && (r.wall_run.is_some() || r.wall_ticks > 0)
        && r.last_wall_jump.dot(wall) < 0.9;
    if wall_jumped {
        wall_jump(r, wall, t);
    } else if kicked {
    } else if jumped {
        r.velocity.y = t.jump_speed;
        r.jump_buffer = 0;
        r.coyote = 0;
        r.grounded = false;
        r.jump_rising = true;
        // Jumping stands up, out of a crouch, a slide or a roll.
        r.crouched = false;
        r.slide_ticks = 0;
        if r.action.is_some_and(|a| a.kind == ActionKind::Roll) {
            r.action = None;
        }
    } else if r.grounded {
        // Run along the ground plane at full horizontal speed, so slopes
        // neither slow the runner nor launch it off their top.
        let n = r.ground_normal;
        r.velocity.y = -(n.x * r.velocity.x + n.z * r.velocity.z) / n.y;
    } else {
        let g = if r.wall_run.is_some() {
            t.wallrun_gravity
        } else {
            t.gravity
        };
        r.velocity.y = (r.velocity.y - g * DT).max(-t.max_fall_speed);
        if r.jump_rising && (!jump_down || r.velocity.y <= 0.0) {
            r.velocity.y = r.velocity.y.min(t.jump_release_speed);
            r.jump_rising = false;
        }
    }
    if wall_jumped || kicked || r.grounded {
        r.jump_rising = false;
    }

    // Falling speed before the floor stops it, for big-drop landings.
    let impact = r.velocity.y;
    let (body, center) = body(r);
    depenetrate(r, body, center, world);
    let was_grounded = r.grounded;
    let motion = r.velocity * DT;
    for n in move_and_slide(&mut r.feet, motion, body, center, world) {
        // Lose the velocity that pushed into the surface.
        r.velocity -= n * r.velocity.dot(n).min(0.0);
        // Remember walls touched in the air, for wall-jumps.
        if !was_grounded && n.y.abs() < 0.3 {
            r.wall_normal = Vec3::new(n.x, 0.0, n.z).normalize();
            r.wall_ticks = t.wall_jump_window;
        }
    }

    // Ground check, and snap down to stay on slopes and small drops.
    // Sliding up a slope gives upward velocity, so a grounded runner checks
    // even then; only a jump or an airborne rise skips the check.
    r.grounded = false;
    if !jumped && (was_grounded || r.velocity.y <= 0.0) {
        let reach = if was_grounded && !jumped {
            t.ground_snap
        } else {
            2.0 * SKIN
        };
        let min_up = libm::cosf(t.max_slope_deg.to_radians());
        if let Some(hit) = world.sweep_capsule(body, r.feet + Vec3::Y * center, Vec3::NEG_Y * reach)
            && hit.normal.y >= min_up
        {
            r.feet.y -= (hit.fraction * reach - SKIN).max(0.0);
            r.velocity.y = 0.0;
            r.grounded = true;
            r.ground_normal = hit.normal;
        }
    }

    if let Some(mut w) = r.wall_run {
        w.ticks += 1;
        let center = r.feet + Vec3::Y * CENTER;
        let touching = world
            .sweep_capsule(CAPSULE, center, -w.normal * t.wallrun_reach)
            .is_some_and(|h| h.normal.dot(w.normal) > 0.7);
        let along = Vec3::new(r.velocity.x, 0.0, r.velocity.z).dot(w.dir);
        let done = r.grounded
            || !touching
            || !sprint
            || w.ticks >= t.wallrun_max_ticks
            || wish.dot(w.normal) > 0.5
            || along < 0.6 * t.wallrun_min_speed;
        if done {
            r.wall_run = None;
            r.wall_cooldown = t.wallrun_cooldown_ticks;
        } else {
            r.wall_run = Some(w);
            r.wall_normal = w.normal;
            r.wall_ticks = t.wall_jump_window;
        }
    }

    // Practice keeps runners inside the bounds with invisible walls; in a
    // match there are none, and leaving loses the chase.
    if let Some(half) = walls {
        let edge = half - CAPSULE.radius;
        if r.feet.x.abs() > edge {
            r.feet.x = r.feet.x.clamp(-edge, edge);
            r.velocity.x = 0.0;
        }
        if r.feet.z.abs() > edge {
            r.feet.z = r.feet.z.clamp(-edge, edge);
            r.velocity.z = 0.0;
        }
    }

    // A lunge lands into its recovery.
    if r.grounded
        && let Some(a) = r.action
        && a.kind == ActionKind::Lunge
        && a.ticks > 1
    {
        r.action = Some(Action {
            kind: ActionKind::Recover,
            ticks: 0,
        });
    }
    // A big drop rolls if crouch was pressed just before, else stumbles.
    if r.grounded && !was_grounded && r.action.is_none() && impact < -t.roll_min_fall_speed {
        let kind = if r.roll_buffer > 0 {
            r.crouched = true;
            ActionKind::Roll
        } else {
            let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z).clamp_length_max(t.crouch_speed);
            r.velocity.x = flat.x;
            r.velocity.z = flat.z;
            ActionKind::Stumble
        };
        r.roll_buffer = 0;
        r.action = Some(Action { kind, ticks: 0 });
    }

    // A juke keeps facing its run; everything else faces its motion.
    let juking = r.action.is_some_and(|a| a.kind == ActionKind::Juke);
    if !juking && r.velocity.x * r.velocity.x + r.velocity.z * r.velocity.z > 0.01 {
        r.heading = libm::atan2f(-r.velocity.z, r.velocity.x);
    }
}

/// How many moves (vault, climb, wall-run, wall-jump, slide, juke, lunge,
/// roll) started between two consecutive ticks of a runner.
pub fn moves_started(before: &Runner, now: &Runner) -> u16 {
    let action = now.action.is_some_and(|a| {
        a.ticks == 0
            && matches!(
                a.kind,
                ActionKind::Juke | ActionKind::Lunge | ActionKind::Roll
            )
    });
    [
        before.path.is_none() && now.path.is_some(),
        before.wall_run.is_none() && now.wall_run.is_some(),
        now.last_wall_jump != Vec3::ZERO && now.last_wall_jump != before.last_wall_jump,
        before.slide_ticks == 0 && now.slide_ticks > 0,
        action,
    ]
    .into_iter()
    .map(u16::from)
    .sum()
}

/// Forward along the runner's heading, on the ground plane.
pub fn forward(r: &Runner) -> Vec3 {
    Vec3::new(libm::cosf(r.heading), 0.0, -libm::sinf(r.heading))
}

/// Start an action on a press (on the ground, standing, off cooldown), or
/// advance the one in progress.
fn advance_action(r: &mut Runner, wish: Vec3, pressed: bool, chasing: bool, t: &Tuning) {
    if let Some(mut a) = r.action {
        a.ticks = a.ticks.saturating_add(1);
        let (done, cooldown) = match a.kind {
            ActionKind::Juke => (a.ticks >= t.juke_ticks, t.juke_cooldown_ticks),
            // Ends on landing (see the end of `step`); a ledge or wall can't catch it.
            ActionKind::Lunge => (false, 0),
            ActionKind::Recover => (a.ticks >= t.lunge_recover_ticks, t.lunge_cooldown_ticks),
            ActionKind::Roll => (a.ticks >= t.roll_ticks, 0),
            ActionKind::Stumble => (a.ticks >= t.stumble_ticks, 0),
        };
        if done {
            r.action = None;
            r.action_cooldown = cooldown;
        } else {
            r.action = Some(a);
        }
        return;
    }
    if !pressed || !r.grounded || r.crouched || r.action_cooldown > 0 {
        return;
    }
    let f = forward(r);
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    if chasing {
        // Dive the way the stick points, else straight ahead.
        let dir = if wish.length_squared() > 0.09 {
            wish.normalize()
        } else {
            f
        };
        r.velocity = dir * t.lunge_speed + Vec3::Y * t.lunge_up_speed;
        r.grounded = false;
        r.coyote = 0;
        r.action = Some(Action {
            kind: ActionKind::Lunge,
            ticks: 0,
        });
    } else {
        // Sideways toward the stick's side (left if it has none), keeping
        // the forward run.
        let side = wish - f * wish.dot(f);
        let side = if side.length_squared() > 0.09 {
            side.normalize()
        } else {
            Vec3::Y.cross(f)
        };
        let keep = f * flat.dot(f).max(0.0);
        r.velocity = side * t.juke_speed + keep + Vec3::Y * r.velocity.y;
        r.action = Some(Action {
            kind: ActionKind::Juke,
            ticks: 0,
        });
    }
}

/// The runner's collision capsule and its centre height above the feet.
pub fn body(r: &Runner) -> (Capsule, f32) {
    if r.crouched {
        (CROUCHED, CROUCHED_CENTER)
    } else {
        (CAPSULE, CENTER)
    }
}

/// Is there room to stand up at `feet`?
fn can_stand(feet: Vec3, world: &StaticWorld) -> bool {
    world
        .capsule_penetrations(CAPSULE, feet + Vec3::Y * CENTER)
        .iter()
        .all(|p| p.depth <= SKIN)
}

/// Crouch while held on the ground; a press at sprint speed slides instead.
/// A slide runs until it is too slow, too long or leaves the ground. The
/// runner stays low until crouch is released and there is room to stand.
fn crouch_and_slide(
    r: &mut Runner,
    crouch_down: bool,
    crouch_pressed: bool,
    sprint: bool,
    world: &StaticWorld,
    t: &Tuning,
) {
    let speed = Vec3::new(r.velocity.x, 0.0, r.velocity.z).length();
    if r.slide_ticks > 0 {
        r.slide_ticks = r.slide_ticks.saturating_add(1);
        if !r.grounded || r.slide_ticks > t.slide_max_ticks || speed < t.crouch_speed {
            r.slide_ticks = 0;
        }
    } else if crouch_pressed && r.grounded && sprint && speed >= t.slide_min_speed {
        r.slide_ticks = 1;
    }
    let rolling = r.action.is_some_and(|a| a.kind == ActionKind::Roll);
    if r.slide_ticks > 0 || rolling || (crouch_down && r.grounded) {
        r.crouched = true;
    } else if r.crouched && can_stand(r.feet, world) {
        r.crouched = false;
    }
}

/// Push the runner out of anything it overlaps.
fn depenetrate(r: &mut Runner, body: Capsule, center: f32, world: &StaticWorld) {
    for _ in 0..MAX_SLIDES {
        let pushes = world.capsule_penetrations(body, r.feet + Vec3::Y * center);
        let Some(p) = pushes.first() else {
            return;
        };
        r.feet += p.normal * (p.depth + SKIN);
    }
}

/// Move the feet by `motion`, sliding along whatever is hit. Returns the
/// normals of the surfaces hit, in order.
fn move_and_slide(
    feet: &mut Vec3,
    motion: Vec3,
    body: Capsule,
    center: f32,
    world: &StaticWorld,
) -> Vec<Vec3> {
    let mut normals = Vec::new();
    let mut rest = motion;
    for _ in 0..MAX_SLIDES {
        let len = rest.length();
        if len < 1e-6 {
            break;
        }
        let Some(hit) = world.sweep_capsule(body, *feet + Vec3::Y * center, rest) else {
            *feet += rest;
            break;
        };
        // Stop SKIN short of the surface, measured along the motion.
        *feet += rest * ((hit.fraction * len - SKIN).max(0.0) / len);
        rest *= 1.0 - hit.fraction;
        rest -= hit.normal * rest.dot(hit.normal).min(0.0);
        normals.push(hit.normal);
    }
    normals
}

/// Kick off a wall with outward normal `n`: keep the speed along the wall,
/// push away from it and jump.
fn wall_jump(r: &mut Runner, n: Vec3, t: &Tuning) {
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    let along = flat - n * flat.dot(n);
    r.velocity = along + n * t.wall_jump_push + Vec3::Y * t.wall_jump_up;
    r.jump_buffer = 0;
    r.wall_run = None;
    r.wall_ticks = 0;
    r.wall_cooldown = t.wallrun_cooldown_ticks;
    r.last_wall_jump = n;
}

/// A wall-run along a tall wall beside the runner, if it is moving fast
/// enough, roughly parallel to it.
fn start_wall_run(r: &Runner, wish: Vec3, world: &StaticWorld, t: &Tuning) -> Option<WallRun> {
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    let speed = flat.length();
    if speed < t.wallrun_min_speed {
        return None;
    }
    let dir = flat / speed;
    if wish.dot(dir) < 0.5 {
        return None;
    }
    let center = r.feet + Vec3::Y * CENTER;
    let left = Vec3::new(-dir.z, 0.0, dir.x);
    for side in [left, -left] {
        // A ray from the centre gives the face's own normal (a capsule
        // sweep rounds it at edges) and only hits once the runner is beside it.
        let Some(hit) = world.cast_ray(center, side, CAPSULE.radius + t.wallrun_reach) else {
            continue;
        };
        // A wall face beside the runner, nearly parallel to its run. A corner
        // edge gives a slanted normal and does not count.
        if hit.normal.y.abs() > 0.3
            || hit.normal.dot(side) > -0.7
            || hit.normal.dot(dir).abs() > 0.35
        {
            continue;
        }
        let n = Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize();
        // Tall enough: the wall is there at head height too.
        let head = r.feet + Vec3::Y * (2.0 * CENTER - 0.1);
        if world
            .cast_ray(head, -n, t.wallrun_reach + CAPSULE.radius + 0.1)
            .is_none()
        {
            continue;
        }
        return Some(WallRun {
            normal: n,
            dir: (dir - n * dir.dot(n)).normalize(),
            ticks: 0,
        });
    }
    None
}

/// The edge of an obstacle in front of the feet.
struct Ledge {
    /// Feet travel along `dir` before the capsule touches the face.
    gap: f32,
    /// Distance from the feet to the face along `dir`.
    face: f32,
    /// Height of the top.
    top: f32,
}

/// A wall-like face within `reach` along `dir` whose top is no higher than
/// `max_height` above the feet and has standable ground.
fn ledge_ahead(
    feet: Vec3,
    dir: Vec3,
    reach: f32,
    max_height: f32,
    world: &StaticWorld,
) -> Option<Ledge> {
    let hit = world.sweep_capsule(CAPSULE, feet + Vec3::Y * CENTER, dir * reach)?;
    if hit.normal.y.abs() > 0.3 || hit.normal.dot(dir) > -0.7 {
        return None;
    }
    let gap = (hit.fraction * reach - SKIN).max(0.0);
    let face = gap + CAPSULE.radius;
    let top = top_at(feet, dir, face + 0.05, max_height, world)?;
    Some(Ledge { gap, face, top })
}

/// Height of the walkable top at distance `s` along `dir`, probing down from
/// `max_height` above the feet. `None` if nothing is there, if the probe
/// starts inside a collider (too tall), or the surface is too steep.
fn top_at(feet: Vec3, dir: Vec3, s: f32, max_height: f32, world: &StaticWorld) -> Option<f32> {
    let probe = max_height + 0.05;
    let p = feet + dir * s + Vec3::Y * probe;
    let h = world.cast_ray(p, Vec3::NEG_Y, probe + 0.5)?;
    (h.distance > 1e-4 && h.normal.y > 0.7).then_some(p.y - h.distance)
}

/// How far the top runs past the face, if it ends within `max_depth`.
fn ledge_depth(
    feet: Vec3,
    dir: Vec3,
    l: &Ledge,
    max_depth: f32,
    world: &StaticWorld,
) -> Option<f32> {
    const STEP: f32 = 0.1;
    let height = l.top - feet.y;
    let mut s = 0.05 + STEP;
    while s <= max_depth + STEP {
        if top_at(feet, dir, l.face + s, height + 0.1, world).is_none_or(|y| y < l.top - 0.15) {
            return Some(s);
        }
        s += STEP;
    }
    None
}

/// A scripted move from `from` through `over` to `to`, if the capsule can
/// sweep along it without touching anything.
#[allow(clippy::too_many_arguments)]
fn path_move(
    kind: Move,
    from: Vec3,
    over: Vec3,
    to: Vec3,
    along_speed: f32,
    rise_speed: f32,
    exit: Vec3,
    world: &StaticWorld,
) -> Option<PathMove> {
    let lift = Vec3::Y * CENTER;
    if world
        .sweep_capsule(CAPSULE, from + lift, over - from)
        .is_some()
        || world
            .sweep_capsule(CAPSULE, over + lift, to - over)
            .is_some()
    {
        return None;
    }
    // Each segment takes the longer of its horizontal and vertical times.
    let ticks_for = |a: Vec3, b: Vec3| {
        let flat = Vec3::new(b.x - a.x, 0.0, b.z - a.z).length() / (along_speed * DT);
        let rise = (b.y - a.y).abs() / (rise_speed * DT);
        libm::ceilf(flat.max(rise)).clamp(1.0, 120.0) as u8
    };
    let rise_ticks = ticks_for(from, over);
    Some(PathMove {
        kind,
        from,
        over,
        to,
        tick: 0,
        rise_ticks,
        ticks: rise_ticks + ticks_for(over, to),
        exit,
    })
}

/// Climb from the feet onto the top of `l`: up past the edge, then in far
/// enough to stand. `None` if there is no room or the way is blocked.
fn climb_onto(
    feet: Vec3,
    dir: Vec3,
    l: &Ledge,
    t: &Tuning,
    world: &StaticWorld,
) -> Option<PathMove> {
    let up = Vec3::Y * (l.top + t.vault_clearance - feet.y);
    let over = feet + dir * l.gap + up;
    let to = feet + dir * (l.face + CAPSULE.radius + 0.1) + up;
    path_move(
        Move::Climb,
        feet,
        over,
        to,
        t.climb_speed,
        t.climb_rise_speed,
        Vec3::ZERO,
        world,
    )
}

/// From the ground: vault a low, thin obstacle the runner is running into,
/// or climb onto one too deep or too tall to vault.
fn plan_ground_move(r: &Runner, wish: Vec3, world: &StaticWorld, t: &Tuning) -> Option<PathMove> {
    let flat = Vec3::new(r.velocity.x, 0.0, r.velocity.z);
    let speed = flat.length();
    if speed < t.vault_min_speed {
        return None;
    }
    let dir = flat / speed;
    if wish.dot(dir) < 0.5 {
        return None;
    }
    let max = t.vault_max_height.max(t.climb_max_height);
    let l = ledge_ahead(r.feet, dir, t.vault_reach, max, world)?;
    // Only obstacles that stand on the floor: a bar overhead is no ledge.
    world.cast_ray(r.feet + Vec3::Y * 0.1, dir, l.face + 0.1)?;
    let height = l.top - r.feet.y;
    if height < t.vault_min_height {
        return None;
    }
    if height <= t.vault_max_height
        && let Some(depth) = ledge_depth(r.feet, dir, &l, t.vault_max_depth, world)
    {
        let up = Vec3::Y * (l.top + t.vault_clearance - r.feet.y);
        let over = r.feet + dir * l.gap + up;
        let to = r.feet + dir * (l.face + depth + CAPSULE.radius + 0.05) + up;
        if let Some(m) = path_move(
            Move::Vault,
            r.feet,
            over,
            to,
            speed.max(t.vault_speed),
            t.vault_rise_speed,
            dir * speed,
            world,
        ) {
            return Some(m);
        }
    }
    if height <= t.climb_max_height {
        return climb_onto(r.feet, dir, &l, t, world);
    }
    None
}

/// In the air: grab a ledge the runner is pushing toward, if its top is at
/// hand height and there is room to climb onto it.
fn try_grab(r: &Runner, wish: Vec3, world: &StaticWorld, t: &Tuning) -> Option<(Vec3, Hang)> {
    if r.velocity.y > t.grab_max_rise_speed || wish.length_squared() < 0.25 {
        return None;
    }
    let dir = wish.normalize();
    let l = ledge_ahead(r.feet, dir, t.grab_reach, t.grab_max_height, world)?;
    let height = l.top - r.feet.y;
    if height < t.grab_min_height {
        return None;
    }
    // Hang against the face with the top at hand height.
    let hang = r.feet + dir * l.gap + Vec3::Y * (l.top - t.hang_drop - r.feet.y);
    let lift = Vec3::Y * CENTER;
    if world
        .sweep_capsule(CAPSULE, r.feet + lift, hang - r.feet)
        .is_some()
    {
        return None;
    }
    // Only grab what can be climbed.
    climb_onto(
        hang,
        dir,
        &Ledge {
            gap: 0.0,
            face: CAPSULE.radius,
            top: l.top,
        },
        t,
        world,
    )?;
    Some((
        hang,
        Hang {
            dir,
            top: l.top,
            ticks: 0,
        },
    ))
}

fn move_toward(from: Vec3, to: Vec3, max_step: f32) -> Vec3 {
    let d = to - from;
    let len = d.length();
    if len <= max_step {
        to
    } else {
        from + d * (max_step / len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{Arena, GREYBOX, TRAINING};

    struct Rig {
        world: StaticWorld,
        tuning: Tuning,
        runner: Runner,
        /// Keep jump held while a ground jump rises, like a player holding
        /// the button for a full jump. Off to test the short hop.
        hold_jump: bool,
        /// Last tick's jump was held by the rig, not asked for.
        auto_held: bool,
        /// The runner's role: lunge on the action button, else juke.
        chasing: bool,
        /// Practice walls: the arena's bounds.
        walls: f32,
    }

    impl Rig {
        fn at(feet: Vec3) -> Self {
            Self::in_arena(GREYBOX, feet)
        }

        fn in_arena(ron: &str, feet: Vec3) -> Self {
            let arena = Arena::from_ron(ron).unwrap();
            Self {
                world: arena.world().unwrap(),
                tuning: Tuning::from_ron(TUNING).unwrap(),
                runner: Runner::at(feet),
                hold_jump: true,
                auto_held: false,
                chasing: false,
                walls: arena.bounds_half,
            }
        }

        /// Hold a stick pointing along a world direction (unit, on the ground plane).
        fn run(&mut self, toward: Vec3, buttons: u16, ticks: usize) {
            let (right, away) = view_basis(0);
            let input = InputFrame {
                buttons,
                move_x: (toward.dot(right) * 127.0) as i8,
                move_y: (toward.dot(away) * 127.0) as i8,
            };
            for _ in 0..ticks {
                let mut input = input;
                let asked = buttons & JUMP_BIT != 0;
                if !asked && self.hold_jump && self.runner.jump_rising {
                    input.buttons |= JUMP_BIT;
                } else if asked && self.runner.jump_held && self.auto_held {
                    // A fresh press after an auto-held jump: the player lets go for one tick first.
                    let release = InputFrame {
                        buttons: input.buttons & !JUMP_BIT,
                        ..input
                    };
                    step(
                        &mut self.runner,
                        &release,
                        0,
                        &self.world,
                        &self.tuning,
                        Some(self.walls),
                        self.chasing,
                    );
                }
                self.auto_held = input.buttons & JUMP_BIT != 0 && !asked;
                step(
                    &mut self.runner,
                    &input,
                    0,
                    &self.world,
                    &self.tuning,
                    Some(self.walls),
                    self.chasing,
                );
                let (body, center) = body(&self.runner);
                let center = self.runner.feet + Vec3::Y * center;
                assert!(
                    self.world
                        .capsule_penetrations(body, center)
                        .iter()
                        .all(|p| p.depth < 0.02),
                    "runner sank into a collider at {:?}",
                    self.runner.feet
                );
            }
        }

        fn idle(&mut self, ticks: usize) {
            self.run(Vec3::ZERO, 0, ticks);
        }
    }

    #[test]
    fn shipped_tuning_loads() {
        let t = Tuning::from_ron(TUNING).unwrap();
        assert!(t.sprint_speed > t.walk_speed);
        let bad = TUNING.replace("gravity: 25.0", "gravity: -1.0");
        assert!(matches!(
            Tuning::from_ron(&bad),
            Err(TuningError::Invalid("gravity"))
        ));
    }

    #[test]
    fn stick_is_camera_relative() {
        // Up on the stick runs away from the camera, which sits at +X +Z.
        let away = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 0,
                move_y: 127,
            },
            0,
        );
        assert!(away.x < -0.7 && away.z < -0.7, "{away:?}");
        let right = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 127,
                move_y: 0,
            },
            0,
        );
        assert!(right.dot(away).abs() < 1e-6 && (right.length() - 1.0).abs() < 1e-6);
        let diagonal = wish_direction(
            &InputFrame {
                buttons: 0,
                move_x: 127,
                move_y: 127,
            },
            0,
        );
        assert!(diagonal.length() <= 1.0 + 1e-6, "diagonals are not faster");
    }

    #[test]
    fn views_turn_the_stick_with_the_camera() {
        let up = InputFrame {
            buttons: 0,
            move_x: 0,
            move_y: 127,
        };
        let dirs: Vec<Vec3> = (0..VIEWS).map(|v| wish_direction(&up, v)).collect();
        for v in 0..4 {
            // Each view is the previous one turned a quarter about +Y.
            let a = dirs[v];
            let b = dirs[(v + 1) % 4];
            assert!(a.dot(b).abs() < 1e-6 && a.cross(b).y > 0.0, "{a:?} {b:?}");
            // The basis matches the yaw the renderer uses.
            let yaw = view_yaw(v as u8);
            let away = Vec3::new(-libm::sinf(yaw), 0.0, -libm::cosf(yaw));
            assert!(view_basis(v as u8).1.distance(away) < 1e-6);
        }
    }

    #[test]
    fn falls_and_lands_on_the_floor() {
        let mut rig = Rig::at(Vec3::new(0.0, 2.0, 4.5));
        rig.idle(60);
        assert!(rig.runner.grounded);
        assert!(rig.runner.feet.y.abs() < 0.02, "{:?}", rig.runner.feet);
        assert_eq!(rig.runner.velocity, Vec3::ZERO);
    }

    #[test]
    fn stops_at_a_wall_and_slides_along_it() {
        // The tall centre block spans x and z in -1..1.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -3.0));
        rig.run(Vec3::Z, 0, 90);
        let face = -1.0 - CAPSULE.radius;
        assert!(
            (rig.runner.feet.z - face).abs() < 0.03 && rig.runner.feet.x.abs() < 1e-3,
            "{:?}",
            rig.runner.feet
        );
        // Pushing diagonally into the wall slides along it.
        rig.run((Vec3::X + Vec3::Z).normalize(), 0, 20);
        assert!((rig.runner.feet.z - face).abs() < 0.03);
        assert!(rig.runner.feet.x > 0.5, "{:?}", rig.runner.feet);
    }

    #[test]
    fn one_key_follows_a_diagonal_wall_at_full_speed() {
        let mut rig = Rig::at(Vec3::new(-0.9, 0.0, -1.35));
        rig.run((Vec3::X + Vec3::Z).normalize(), SPRINT_BIT, 15);
        let v = rig.runner.velocity;
        assert!(v.x > 0.98 * rig.tuning.sprint_speed, "{v:?}");
        // Pushing nearly straight in does not run off sideways.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -1.35));
        rig.run(Vec3::new(0.2, 0.0, 1.0).normalize(), SPRINT_BIT, 15);
        let v = rig.runner.velocity;
        assert!(v.x < 0.3 * rig.tuning.sprint_speed, "{v:?}");
    }

    #[test]
    fn walks_up_the_ramp_onto_the_block() {
        // Ramp at x 3.5 rises toward +Z onto a 1.5 m block.
        let mut rig = Rig::at(Vec3::new(3.5, 0.0, -1.2));
        rig.idle(5);
        for _ in 0..120 {
            rig.run(Vec3::Z, 0, 1);
            assert!(
                rig.runner.grounded,
                "stays on the slope at {:?}",
                rig.runner.feet
            );
            if rig.runner.feet.z > 2.2 {
                break;
            }
        }
        rig.idle(30);
        assert!(rig.runner.grounded);
        assert!(
            (rig.runner.feet.y - 1.5).abs() < 0.03 && rig.runner.feet.z > 1.6,
            "{:?}",
            rig.runner.feet
        );
    }

    #[test]
    fn jump_reaches_the_tuned_height_and_lands() {
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        let mut peak: f32 = 0.0;
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        for _ in 0..80 {
            rig.idle(1);
            peak = peak.max(rig.runner.feet.y);
        }
        let expected = 7.5 * 7.5 / (2.0 * 25.0);
        assert!((peak - expected).abs() < 0.1, "peak {peak}");
        assert!(rig.runner.grounded && rig.runner.feet.y.abs() < 0.02);
    }

    #[test]
    fn a_tap_hops_and_a_hold_jumps_fully() {
        let peak = |hold: bool| {
            let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
            rig.hold_jump = hold;
            rig.idle(5);
            rig.run(Vec3::ZERO, JUMP_BIT, 1);
            let mut peak: f32 = 0.0;
            for _ in 0..80 {
                rig.idle(1);
                peak = peak.max(rig.runner.feet.y);
            }
            assert!(rig.runner.grounded);
            peak
        };
        let (hop, full) = (peak(false), peak(true));
        assert!(hop > 0.2 && hop < 0.6, "hop {hop}");
        assert!((full - 7.5 * 7.5 / 50.0).abs() < 0.1, "full {full}");
    }

    #[test]
    fn walk_by_default_sprint_when_held() {
        let t = Tuning::from_ron(TUNING).unwrap();
        // Short runs in open floor, clear of anything to vault.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        rig.run(Vec3::NEG_X, 0, 10);
        let v = rig.runner.velocity.length();
        // The stick is quantised to i8 on the diagonal view axes: up to 1 % slow.
        assert!((v - t.walk_speed).abs() < 0.04, "walk {v}");
        rig.run(Vec3::NEG_X, SPRINT_BIT, 10);
        let v = rig.runner.velocity.length();
        assert!((v - t.sprint_speed).abs() < 0.08, "sprint {v}");
    }

    #[test]
    fn crouch_is_slow_and_low() {
        let t = Tuning::from_ron(TUNING).unwrap();
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        rig.run(Vec3::NEG_X, CROUCH_BIT | SPRINT_BIT, 20);
        let v = rig.runner.velocity.length();
        assert!(rig.runner.crouched && rig.runner.slide_ticks == 0);
        assert!((v - t.crouch_speed).abs() < 0.04, "crouch {v}");
        assert_eq!(body(&rig.runner).0, CROUCHED);
        rig.run(Vec3::NEG_X, 0, 1);
        assert!(!rig.runner.crouched, "stands up when released");
    }

    #[test]
    fn slide_keeps_its_line_and_slows_then_ends() {
        let t = Tuning::from_ron(TUNING).unwrap();
        // The open middle of the training course.
        let mut rig = Rig::in_arena(TRAINING, Vec3::new(-8.0, 0.0, 0.0));
        rig.idle(5);
        rig.run(Vec3::X, SPRINT_BIT, 10);
        rig.run(Vec3::X, SPRINT_BIT | CROUCH_BIT, 1);
        assert!(rig.runner.slide_ticks > 0 && rig.runner.crouched);
        let start = rig.runner.velocity;
        // Steering does not turn a slide, and it slows down.
        rig.run(Vec3::Z, SPRINT_BIT | CROUCH_BIT, 10);
        let v = rig.runner.velocity;
        assert!(v.normalize().dot(start.normalize()) > 0.99, "{v:?}");
        assert!(v.length() < start.length() - 0.5, "{v:?}");
        // It ends; still held, the runner stays crouched.
        rig.run(
            Vec3::X,
            SPRINT_BIT | CROUCH_BIT,
            usize::from(t.slide_max_ticks),
        );
        assert!(rig.runner.slide_ticks == 0 && rig.runner.crouched);
        // A press at walking speed crouches; it does not slide.
        rig.run(Vec3::X, 0, 20);
        rig.run(Vec3::X, CROUCH_BIT, 1);
        assert!(rig.runner.crouched && rig.runner.slide_ticks == 0);
    }

    #[test]
    fn low_bar_blocks_standing_and_keeps_a_crouch_low() {
        // Training bar: x -3.3..-2.7, z 4.5..7.5, 1.1 to 1.4 m up.
        let mut rig = Rig::in_arena(TRAINING, Vec3::new(-1.0, 0.0, 6.0));
        rig.idle(5);
        rig.run(Vec3::NEG_X, SPRINT_BIT, 40);
        assert!(rig.runner.path.is_none() && rig.runner.grounded);
        assert!(
            rig.runner.feet.x > -2.7,
            "ran under the bar: {:?}",
            rig.runner.feet
        );
        // Crouch under it and let go: no room to stand, so it stays low.
        rig.run(Vec3::NEG_X, CROUCH_BIT, 20);
        rig.run(Vec3::ZERO, 0, 5);
        assert!(rig.runner.feet.x < -2.7 && rig.runner.feet.x > -3.3);
        assert!(rig.runner.crouched, "stood up under the bar");
        assert!(!rig.runner.grounded || rig.runner.feet.y.abs() < 0.02);
        // Jumping needs room to stand too.
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        assert!(rig.runner.grounded, "jumped into the bar");
        // Walk out the far side and it stands.
        rig.run(Vec3::NEG_X, 0, 30);
        assert!(!rig.runner.crouched && rig.runner.feet.x < -3.6);
    }

    #[test]
    fn juke_bursts_sideways_then_cools_down() {
        let t = Tuning::from_ron(TUNING).unwrap();
        let mut rig = Rig::in_arena(TRAINING, Vec3::new(-8.0, 0.0, 0.0));
        rig.idle(5);
        rig.run(Vec3::X, SPRINT_BIT, 15);
        let (z0, vx) = (rig.runner.feet.z, rig.runner.velocity.x);
        // A stick with no side to it jukes left (-Z when running +X).
        rig.run(Vec3::X, SPRINT_BIT | ACTION_BIT, 1);
        assert_eq!(rig.runner.action.map(|a| a.kind), Some(ActionKind::Juke));
        rig.run(Vec3::X, SPRINT_BIT, usize::from(t.juke_ticks));
        assert!(rig.runner.action.is_none());
        let dz = rig.runner.feet.z - z0;
        assert!((-1.3..-0.8).contains(&dz), "juked {dz} m");
        assert!(rig.runner.velocity.x > 0.8 * vx, "kept the run");
        // Not again until the cooldown is over; then toward the stick's side.
        rig.run(Vec3::X, SPRINT_BIT | ACTION_BIT, 1);
        assert!(rig.runner.action.is_none());
        rig.run(Vec3::X, SPRINT_BIT, usize::from(t.juke_cooldown_ticks));
        rig.run((Vec3::X + Vec3::Z).normalize(), SPRINT_BIT | ACTION_BIT, 1);
        assert!(rig.runner.action.is_some() && rig.runner.velocity.z > 5.0);
    }

    #[test]
    fn lunge_dives_then_lies_down_to_recover() {
        let t = Tuning::from_ron(TUNING).unwrap();
        let mut rig = Rig::in_arena(TRAINING, Vec3::new(-8.0, 0.0, 0.0));
        rig.chasing = true;
        rig.idle(5);
        rig.run(Vec3::X, ACTION_BIT, 1);
        assert_eq!(rig.runner.action.map(|a| a.kind), Some(ActionKind::Lunge));
        assert!(!rig.runner.grounded);
        let mut ticks = 0;
        while rig.runner.action.map(|a| a.kind) == Some(ActionKind::Lunge) {
            rig.run(Vec3::X, 0, 1);
            ticks += 1;
            assert!(ticks < 60, "never landed");
        }
        let landed = rig.runner.feet;
        assert!(landed.x > -6.0, "dived only to {landed:?}");
        // Down: the stick and jump do nothing until recovered.
        rig.run(
            Vec3::NEG_Z,
            JUMP_BIT,
            usize::from(t.lunge_recover_ticks) - 2,
        );
        assert!(rig.runner.grounded);
        assert!(
            rig.runner.feet.distance(landed) < 0.6,
            "{:?}",
            rig.runner.feet
        );
        rig.run(Vec3::NEG_Z, 0, 3);
        assert!(rig.runner.action.is_none() && rig.runner.action_cooldown > 0);
    }

    #[test]
    fn the_role_picks_the_action() {
        for chasing in [false, true] {
            let mut rig = Rig::in_arena(TRAINING, Vec3::new(-8.0, 0.0, 0.0));
            rig.chasing = chasing;
            rig.idle(5);
            rig.run(Vec3::X, ACTION_BIT, 1);
            let want = if chasing {
                ActionKind::Lunge
            } else {
                ActionKind::Juke
            };
            assert_eq!(rig.runner.action.map(|a| a.kind), Some(want));
        }
    }

    /// Drop a sprinting runner from `height` over the open training floor;
    /// press crouch `press` metres above the floor (None: never). Returns
    /// the rig on the landing tick.
    fn drop_from(height: f32, press: Option<f32>) -> Rig {
        let mut rig = Rig::in_arena(TRAINING, Vec3::new(-8.0, height, 0.0));
        rig.runner.velocity = Vec3::X * 7.5;
        let mut pressed = false;
        for _ in 0..120 {
            let crouch = press.is_some_and(|h| !pressed && rig.runner.feet.y < h);
            pressed |= crouch;
            rig.run(Vec3::X, SPRINT_BIT | if crouch { CROUCH_BIT } else { 0 }, 1);
            if rig.runner.grounded {
                return rig;
            }
        }
        panic!("never landed");
    }

    #[test]
    fn a_big_drop_stumbles_unless_rolled() {
        let t = Tuning::from_ron(TUNING).unwrap();
        // No crouch: a stumble, slowed, and no jumping out of it.
        let mut rig = drop_from(2.5, None);
        assert_eq!(rig.runner.action.map(|a| a.kind), Some(ActionKind::Stumble));
        assert!(rig.runner.velocity.length() <= t.crouch_speed + 1e-3);
        rig.run(Vec3::X, SPRINT_BIT | JUMP_BIT, 1);
        assert!(rig.runner.grounded, "jumped out of a stumble");
        rig.run(Vec3::X, SPRINT_BIT, usize::from(t.stumble_ticks));
        assert!(rig.runner.action.is_none());
        // Crouch just before landing: a roll that keeps the speed, low.
        let mut rig = drop_from(2.5, Some(0.8));
        assert_eq!(rig.runner.action.map(|a| a.kind), Some(ActionKind::Roll));
        assert!(rig.runner.velocity.length() > 7.0 && rig.runner.crouched);
        // A jump comes straight out of it.
        rig.run(Vec3::X, SPRINT_BIT | JUMP_BIT, 1);
        assert!(!rig.runner.grounded && rig.runner.action.is_none());
        // Crouch too early: the window has passed, so it stumbles.
        let rig = drop_from(2.5, Some(2.3));
        assert_eq!(rig.runner.action.map(|a| a.kind), Some(ActionKind::Stumble));
        // A small drop is neither.
        let rig = drop_from(1.0, None);
        assert!(rig.runner.action.is_none());
    }

    #[test]
    fn holding_jump_jumps_once() {
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, 4.5));
        rig.idle(5);
        rig.run(Vec3::ZERO, JUMP_BIT, 120);
        assert!(rig.runner.grounded, "a held button does not bounce");
    }

    #[test]
    fn jumps_onto_the_low_box() {
        // Low box: x -3.75..-2.25, z 1.1..1.9, 1 m tall. Along its long side
        // (1.5 m, too deep to vault) a jump lands on top.
        let mut rig = Rig::at(Vec3::new(-5.5, 0.0, 1.5));
        rig.idle(5);
        rig.run(Vec3::X, SPRINT_BIT, 4);
        rig.run(Vec3::X, SPRINT_BIT | JUMP_BIT, 1);
        rig.run(Vec3::X, SPRINT_BIT, 16);
        rig.idle(40);
        assert!(rig.runner.grounded);
        assert!(
            (rig.runner.feet.y - 1.0).abs() < 0.03,
            "{:?}",
            rig.runner.feet
        );
    }

    #[test]
    fn vaults_the_thin_wall_that_is_too_high_to_jump() {
        // Wall: x -1.7..-1.3, z -5.5..-2.5, 1.2 m tall; a jump peaks at 1.125 m.
        let mut rig = Rig::at(Vec3::new(-3.5, 0.0, -4.0));
        rig.idle(5);
        let mut vaulted = false;
        for _ in 0..80 {
            rig.run(Vec3::X, 0, 1);
            vaulted |= rig.runner.path.is_some() && rig.runner.feet.y > 1.2;
        }
        assert!(vaulted, "went over the top");
        assert!(rig.runner.feet.x > -1.0, "{:?}", rig.runner.feet);
        assert!(rig.runner.grounded && rig.runner.feet.y.abs() < 0.02);
    }

    #[test]
    fn vaults_the_low_box_across_its_short_side() {
        // Low box: x -3.75..-2.25, z 1.1..1.9 (0.8 m deep), 1 m tall.
        let mut rig = Rig::at(Vec3::new(-3.0, 0.0, 3.0));
        rig.idle(5);
        rig.run(Vec3::NEG_Z, 0, 40);
        assert!(rig.runner.feet.z < 0.8, "{:?}", rig.runner.feet);
    }

    #[test]
    fn no_vault_over_deep_or_tall_or_without_a_run_up() {
        // Along the low box's long side (1.5 m deep): too deep to vault, so it climbs on.
        let mut rig = Rig::at(Vec3::new(-5.0, 0.0, 1.5));
        rig.idle(5);
        let mut kinds = Vec::new();
        for _ in 0..25 {
            rig.run(Vec3::X, 0, 1);
            if let Some(m) = rig.runner.path
                && m.tick == 1
            {
                kinds.push(m.kind);
            }
        }
        assert_eq!(kinds, [Move::Climb]);
        rig.idle(20);
        assert!(
            (rig.runner.feet.y - 1.0).abs() < 0.03,
            "{:?}",
            rig.runner.feet
        );
        // The 3 m centre block: too tall.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -3.0));
        rig.run(Vec3::Z, 0, 60);
        assert!(rig.runner.feet.y.abs() < 0.02 && rig.runner.feet.z < -1.2);
        // Standing against the thin wall: pushing never builds speed, no vault.
        let mut rig = Rig::at(Vec3::new(-2.0 + 0.02, 0.0, -4.0));
        rig.idle(5);
        rig.run(Vec3::X, 0, 30);
        assert!(rig.runner.feet.x < -1.9, "{:?}", rig.runner.feet);
    }

    #[test]
    fn climbs_onto_the_block_too_deep_to_vault() {
        // 1.5 m block: x -4.5..-2.5, z -3.5..-1.5 (2 m deep).
        let mut rig = Rig::at(Vec3::new(-5.5, 0.0, -2.5));
        rig.idle(5);
        let mut climbed = false;
        for _ in 0..60 {
            rig.run(Vec3::X, 0, 1);
            climbed |= rig.runner.path.is_some_and(|m| m.kind == Move::Climb);
        }
        rig.idle(20);
        assert!(climbed);
        assert!(rig.runner.grounded && (rig.runner.feet.y - 1.5).abs() < 0.03);
    }

    /// Run at a wall along `dir`, jump, and keep pushing until hanging.
    fn jump_to_hang(rig: &mut Rig, dir: Vec3) {
        rig.idle(5);
        rig.run(dir, 0, 4);
        rig.run(dir, JUMP_BIT, 1);
        for _ in 0..60 {
            rig.run(dir, 0, 1);
            if rig.runner.hang.is_some() {
                return;
            }
        }
        panic!("never grabbed the ledge; at {:?}", rig.runner.feet);
    }

    #[test]
    fn grabs_a_ledge_hangs_and_climbs_up() {
        // Pillar: x 3.5..4.5, z -4..-3, 2.5 m tall: too tall to vault or climb from the ground.
        let mut rig = Rig::at(Vec3::new(2.3, 0.0, -3.5));
        jump_to_hang(&mut rig, Vec3::X);
        let hang = rig.runner.feet;
        assert!((hang.y - (2.5 - 1.9)).abs() < 1e-3, "{hang:?}");
        // Hanging holds still with no input.
        rig.idle(30);
        assert_eq!(rig.runner.feet, hang);
        assert!(rig.runner.hang.is_some());
        // Pushing toward the wall climbs onto the top.
        rig.run(Vec3::X, 0, 1);
        assert!(rig.runner.path.is_some_and(|m| m.kind == Move::Climb));
        rig.idle(60);
        assert!(rig.runner.grounded && (rig.runner.feet.y - 2.5).abs() < 0.03);
        assert!(rig.runner.feet.x > 3.6, "{:?}", rig.runner.feet);
    }

    #[test]
    fn jump_climbs_and_pushing_away_drops() {
        let mut rig = Rig::at(Vec3::new(2.3, 0.0, -3.5));
        jump_to_hang(&mut rig, Vec3::X);
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        assert!(rig.runner.path.is_some(), "jump climbs at once");

        let mut rig = Rig::at(Vec3::new(2.3, 0.0, -3.5));
        jump_to_hang(&mut rig, Vec3::X);
        rig.run(Vec3::NEG_X, 0, 1);
        assert!(rig.runner.hang.is_none() && rig.runner.regrab > 0);
        rig.idle(60);
        assert!(rig.runner.grounded && rig.runner.feet.y.abs() < 0.02);
    }

    #[test]
    fn climbs_the_centre_block_from_a_jump() {
        // 3 m block: the jump peak brings its top within reach.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -2.5));
        jump_to_hang(&mut rig, Vec3::Z);
        rig.run(Vec3::Z, 0, 12);
        rig.idle(60);
        assert!(rig.runner.grounded && (rig.runner.feet.y - 3.0).abs() < 0.03);
    }

    /// Sprint along the centre block's -Z face (z = -1) and jump beside it.
    /// Returns once the wall-run starts.
    fn start_wall_run(rig: &mut Rig) {
        rig.idle(5);
        rig.run(Vec3::X, SPRINT_BIT, 8);
        rig.run(Vec3::X, SPRINT_BIT | JUMP_BIT, 1);
        for _ in 0..30 {
            rig.run(Vec3::X, SPRINT_BIT, 1);
            if rig.runner.wall_run.is_some() {
                return;
            }
        }
        panic!("no wall-run; at {:?}", rig.runner.feet);
    }

    #[test]
    fn wall_runs_along_the_centre_block() {
        let mut rig = Rig::at(Vec3::new(-2.0, 0.0, -1.4));
        start_wall_run(&mut rig);
        let w = rig.runner.wall_run.unwrap();
        assert!(w.normal.distance(Vec3::NEG_Z) < 1e-3 && w.dir.distance(Vec3::X) < 1e-3);
        let start = rig.runner.feet;
        let mut ticks = 0;
        while rig.runner.wall_run.is_some() {
            rig.run(Vec3::X, SPRINT_BIT, 1);
            ticks += 1;
            assert!(ticks < 60);
        }
        // Ran most of the 2 m face in the air, without dropping much; it keeps
        // pressing into the wall, so it drifts a little round the far corner.
        let end = rig.runner.feet;
        assert!(end.x - start.x > 1.5, "{start:?} -> {end:?}");
        assert!(
            end.y > 0.5 && (end.z - start.z).abs() < 0.15,
            "{start:?} -> {end:?}"
        );
        // Releasing sprint ends a wall-run at once.
        let mut rig = Rig::at(Vec3::new(-2.0, 0.0, -1.4));
        start_wall_run(&mut rig);
        rig.run(Vec3::X, 0, 1);
        assert!(rig.runner.wall_run.is_none());
    }

    #[test]
    fn wall_jump_out_of_a_wall_run() {
        let mut rig = Rig::at(Vec3::new(-2.0, 0.0, -1.4));
        start_wall_run(&mut rig);
        rig.run(Vec3::X, SPRINT_BIT | JUMP_BIT, 1);
        let v = rig.runner.velocity;
        assert!(rig.runner.wall_run.is_none());
        assert!(
            v.z < -4.0 && v.y > 5.0 && v.x > 4.0,
            "away, up and still along: {v:?}"
        );
    }

    #[test]
    fn wall_jump_off_a_ledge_hang() {
        let mut rig = Rig::at(Vec3::new(2.3, 0.0, -3.5));
        jump_to_hang(&mut rig, Vec3::X);
        rig.run(Vec3::NEG_X, JUMP_BIT, 1);
        let v = rig.runner.velocity;
        assert!(rig.runner.hang.is_none() && rig.runner.path.is_none());
        assert!(v.x < -4.0 && v.y > 5.0, "{v:?}");
    }

    #[test]
    fn wall_jump_in_the_air_once_per_wall() {
        // Jump into the centre block's -Z face, then kick off it.
        let mut rig = Rig::at(Vec3::new(0.0, 0.0, -2.2));
        rig.idle(5);
        rig.run(Vec3::Z, SPRINT_BIT, 2);
        // Hold jump through the fast part of the rise, then let go, ready to kick.
        rig.hold_jump = false;
        rig.run(Vec3::Z, SPRINT_BIT | JUMP_BIT, 10);
        while rig.runner.wall_ticks == 0 {
            rig.run(Vec3::Z, SPRINT_BIT, 1);
            assert!(!rig.runner.grounded, "never touched the wall in the air");
        }
        rig.run(Vec3::Z, JUMP_BIT, 1);
        assert!(rig.runner.velocity.z < -4.0 && rig.runner.velocity.y > 5.0);
        // Steer back into the same wall: a second kick off it does nothing.
        while rig.runner.wall_ticks == 0 && !rig.runner.grounded {
            rig.run(Vec3::Z, 0, 1);
        }
        if !rig.runner.grounded {
            let vy = rig.runner.velocity.y;
            rig.run(Vec3::Z, JUMP_BIT, 1);
            assert!(
                rig.runner.velocity.y < vy + 1.0,
                "no second kick off the same wall"
            );
        }
    }

    #[test]
    fn coyote_time_allows_a_late_jump() {
        // Walk off the 1.5 m block's -X edge (x = -4.5) and jump just after.
        let mut rig = Rig::at(Vec3::new(-3.5, 1.5, -2.5));
        rig.idle(5);
        let mut airborne = 0;
        while airborne < 3 {
            rig.run(Vec3::NEG_X, 0, 1);
            if !rig.runner.grounded {
                airborne += 1;
            }
        }
        rig.run(Vec3::NEG_X, JUMP_BIT, 1);
        assert!(rig.runner.velocity.y > 5.0, "late jump fired");
        // Too late: the same press after the window does nothing.
        let mut rig = Rig::at(Vec3::new(-3.5, 1.5, -2.5));
        rig.idle(5);
        while rig.runner.grounded {
            rig.run(Vec3::NEG_X, 0, 1);
        }
        rig.run(Vec3::NEG_X, 0, 10);
        rig.run(Vec3::NEG_X, JUMP_BIT, 1);
        assert!(rig.runner.velocity.y < 0.0, "no jump after the window");
    }

    #[test]
    fn buffered_jump_fires_on_landing() {
        let mut rig = Rig::at(Vec3::new(0.0, 1.0, 4.5));
        // Fall until just above the floor, then press jump before landing.
        while rig.runner.feet.y > 0.15 {
            rig.idle(1);
        }
        assert!(!rig.runner.grounded);
        rig.run(Vec3::ZERO, JUMP_BIT, 1);
        rig.run(Vec3::ZERO, JUMP_BIT, 6);
        assert!(rig.runner.feet.y > 0.3, "buffered jump fired on landing");
    }
}
