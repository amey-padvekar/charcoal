//! The level editor: places the pieces the moves are made for on a grid with
//! the mouse. This is only the arena being edited and what the player does to
//! it; `main.rs` turns the mouse into rays, draws, tests and saves.

use charcoal_math::Vec3;
use charcoal_physics::StaticWorld;
use charcoal_renderer::Text;

use crate::arena::{Arena, FORMAT_VERSION, Obstacle, Shape};
use crate::cpu::Difficulty;
use crate::nav::{Nav, UNREACHED};
use crate::runner::CAPSULE;

const WHITE: [f32; 4] = [0.9, 0.9, 0.92, 1.0];
const DIM: [f32; 4] = [0.45, 0.47, 0.52, 1.0];
const GOOD: [f32; 4] = [0.4, 0.95, 0.45, 1.0];
const RED: [f32; 4] = [1.0, 0.25, 0.2, 1.0];

/// Pieces snap to this grid, in metres.
const GRID: f32 = 0.5;
/// The top of the highest stack, in metres: two long walls.
pub const MAX_HEIGHT: f32 = 6.0;
/// Half the side of the smallest and the largest play area.
const AREA: [f32; 2] = [5.0, 20.0];
/// How far the mouse moves on the ground before a click is a drag.
const DRAG_START: f32 = 0.25;
/// Undo steps kept.
const HISTORY: usize = 100;
const MAX_PIECES: usize = 200;
/// Room a start keeps to the edge, and the starts to each other.
const START_MARGIN: f32 = 0.5;
const START_GAP: f32 = 4.0;

/// What the number keys pick: each piece's shape and the height of its
/// centre. The sizes are the ones the built-in arenas use.
const PIECES: [(&str, Shape, f32); 7] = [
    (
        "LOW WALL",
        Shape::Box {
            half: [1.5, 0.6, 0.2],
        },
        0.6,
    ),
    (
        "CLIMB BLOCK",
        Shape::Box {
            half: [1.0, 0.75, 1.0],
        },
        0.75,
    ),
    (
        "TALL BLOCK",
        Shape::Box {
            half: [1.5, 1.25, 0.75],
        },
        1.25,
    ),
    (
        "LONG WALL",
        Shape::Box {
            half: [3.0, 1.5, 0.25],
        },
        1.5,
    ),
    (
        "SLIDE BAR",
        Shape::Box {
            half: [1.5, 0.15, 0.3],
        },
        1.25,
    ),
    (
        "RAMP",
        Shape::Ramp {
            half: [1.0, 0.75, 1.0],
        },
        0.75,
    ),
    (
        "PILLAR",
        Shape::Box {
            half: [0.5, 1.25, 0.5],
        },
        1.25,
    ),
];
/// The tools after the pieces: where the chaser and the evader start.
const STARTS: [&str; 2] = ["CHASER START", "RUNNER START"];
pub const TOOLS: usize = PIECES.len() + STARTS.len();

/// A key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Pick a tool, `0..TOOLS`.
    Tool(usize),
    /// Turn the piece under the mouse, or else the next one, by 90 degrees.
    Turn,
    Undo,
    Redo,
    /// The next CPU difficulty.
    Cpu,
    /// The play area, 2 m less or more a side.
    Smaller,
    Larger,
    ViewLeft,
    ViewRight,
    Test,
    Save,
    Leave,
}

/// What the game has to do after a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Test,
    Save,
    Leave,
}

/// A piece being dragged.
#[derive(Debug, Clone, Copy)]
struct Grab {
    piece: usize,
    /// Where the mouse was on the ground when it took hold.
    start: Vec3,
    /// From the mouse, at the height of the piece's bottom, to its centre.
    offset: Vec3,
    /// It has moved, so there is an undo step for the drag.
    moved: bool,
}

/// A place to put a piece: where, and the height it stands on.
#[derive(Debug, Clone, Copy)]
struct Spot {
    at: Vec3,
    floor: f32,
}

pub struct Editor {
    pub arena: Arena,
    /// The level's id, once it has a file.
    pub id: Option<String>,
    /// The arena as last saved.
    saved: Arena,
    tool: usize,
    /// Quarter turns of the next piece.
    turns: u8,
    /// The piece under the mouse.
    hover: Option<usize>,
    /// Where the mouse points on the ground.
    ground: Option<Vec3>,
    /// Where a click puts the next piece.
    spot: Option<Spot>,
    /// The mouse at the height of the hovered piece's bottom.
    held: Vec3,
    grab: Option<Grab>,
    undo: Vec<Arena>,
    redo: Vec<Arena>,
    message: Option<(String, [f32; 4])>,
    /// Escape was just pressed with changes not saved.
    leaving: bool,
}

/// An empty level.
pub fn blank() -> Arena {
    Arena {
        version: FORMAT_VERSION,
        name: "New level".into(),
        bounds_half: 9.0,
        floor_half: 9.5,
        spawns: vec![[-6.5, 0.0, -6.5], [6.5, 0.0, 6.5]],
        view: 0,
        cpu: Difficulty::Easy,
        obstacles: Vec::new(),
    }
}

/// Why nobody could play this arena, if so.
pub fn problem(arena: &Arena) -> Option<&'static str> {
    let Ok(nav) = Nav::new(arena) else {
        return Some("A PIECE HAS A BAD SHAPE");
    };
    let Ok(world) = arena.world() else {
        return Some("A PIECE HAS A BAD SHAPE");
    };
    let starts = [0, 1].map(|i| Vec3::from(arena.spawns[i]));
    let body = Vec3::Y * (0.1 + CAPSULE.half_height + CAPSULE.radius);
    for (start, why) in starts.iter().zip([
        "THE CHASER START IS INSIDE A PIECE",
        "THE RUNNER START IS INSIDE A PIECE",
    ]) {
        if !world
            .capsule_penetrations(CAPSULE, *start + body)
            .is_empty()
        {
            return Some(why);
        }
    }
    if starts[0].distance(starts[1]) < START_GAP {
        return Some("THE STARTS ARE TOO CLOSE TOGETHER");
    }
    let cells = starts.map(|s| nav.cell(s));
    let reach = |a: Option<usize>, b: Option<usize>| {
        a.zip(b)
            .is_some_and(|(a, b)| nav.routes(a, |_, _| true).cost[b] != UNREACHED)
    };
    if !reach(cells[0], cells[1]) || !reach(cells[1], cells[0]) {
        return Some("THE RUNNERS CANNOT REACH EACH OTHER");
    }
    None
}

fn snap(v: f32) -> f32 {
    (v / GRID).round() * GRID
}

/// Stacked heights add up without float noise.
fn millimetres(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// Turns a piece by a quarter. Boxes swap sides, so they stay exact.
fn turn(o: &mut Obstacle) {
    match &mut o.shape {
        Shape::Box { half } if o.yaw_deg == 0.0 => half.swap(0, 2),
        _ => o.yaw_deg = (o.yaw_deg + 90.0).rem_euclid(360.0),
    }
}

/// `at` on the grid, with the whole piece inside the play area.
fn fit(arena: &Arena, o: &Obstacle, at: Vec3) -> [f32; 3] {
    let [x, z] = o.reach().map(|r| (arena.bounds_half - r).max(0.0));
    [snap(at.x).clamp(-x, x), o.at[1], snap(at.z).clamp(-z, z)]
}

/// How far above what it stands on a piece's bottom is (a slide bar hangs in
/// the air). `None` for sizes the editor does not know.
fn lift(o: &Obstacle) -> Option<f32> {
    let [x, y, z] = o.half();
    PIECES.iter().find_map(|(_, shape, height)| {
        let (Shape::Box { half } | Shape::Ramp { half }) = *shape;
        (half == [x, y, z] || half == [z, y, x]).then_some(height - half[1])
    })
}

/// Where `o` goes at `spot`, unless that is too high.
fn rest_at(arena: &Arena, o: &Obstacle, spot: Spot) -> Option<[f32; 3]> {
    let half = o.half()[1];
    let y = millimetres(spot.floor + lift(o).unwrap_or(0.0) + half);
    let [x, _, z] = fit(arena, o, spot.at);
    (y + half <= MAX_HEIGHT + 1e-3).then_some([x, y, z])
}

/// The piece a ray meets first, and the place on it or on the floor. There
/// is no place on a ramp. `None` if it meets nothing.
fn look(
    from: Vec3,
    dir: Vec3,
    world: &StaticWorld,
    pieces: &[Obstacle],
) -> Option<(Option<usize>, Option<Spot>)> {
    let hit = world.cast_ray(from, dir, 200.0)?;
    let at = from + dir * hit.distance;
    // Up to the first hit there is only the collider hit; 0 is the floor.
    let piece = world
        .colliders_on_ray(from, dir, hit.distance + 1e-3)
        .into_iter()
        .find_map(|c| c.checked_sub(1))
        .filter(|&i| i < pieces.len());
    let on_top = hit.normal.y > 0.5;
    let spot = match piece {
        None => Some(Spot { at, floor: 0.0 }),
        Some(mut i) => {
            // From the side: right above, on whatever is stacked there already.
            while !on_top && let Some(up) = pieces.iter().position(|p| p.rests_on(&pieces[i])) {
                i = up;
            }
            let o = &pieces[i];
            matches!(o.shape, Shape::Box { .. }).then(|| Spot {
                at: if on_top { at } else { Vec3::from(o.at) },
                floor: o.top(),
            })
        }
    };
    Some((piece, spot))
}

/// Lets pieces fall whose support has gone, lowest first.
fn settle(pieces: &mut [Obstacle]) {
    let base = |o: &Obstacle| o.bottom() - lift(o).unwrap_or(0.0);
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|&a, &b| base(&pieces[a]).total_cmp(&base(&pieces[b])));
    for n in 0..order.len() {
        let o = pieces[order[n]];
        let Some(lift) = lift(&o) else { continue };
        let floor = order[..n]
            .iter()
            .map(|&i| &pieces[i])
            .filter(|b| matches!(b.shape, Shape::Box { .. }))
            .filter(|b| b.top() <= base(&o) + 0.05 && o.overlaps(b))
            .map(Obstacle::top)
            .fold(0.0, f32::max);
        pieces[order[n]].at[1] = millimetres(floor + lift + o.half()[1]);
    }
}

impl Editor {
    /// Edits `arena`, which has the file `id` if it was saved before.
    pub fn new(arena: Arena, id: Option<String>) -> Self {
        Editor {
            saved: arena.clone(),
            arena,
            id,
            tool: 0,
            turns: 0,
            hover: None,
            ground: None,
            spot: None,
            held: Vec3::ZERO,
            grab: None,
            undo: Vec::new(),
            redo: Vec::new(),
            message: None,
            leaving: false,
        }
    }

    fn unsaved(&self) -> bool {
        // Looking around is no change.
        let view = self.saved.view;
        Arena {
            view,
            ..self.arena.clone()
        } != self.saved
    }

    /// Call before each change.
    fn remember(&mut self) {
        if self.undo.len() == HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(self.arena.clone());
        self.redo.clear();
        self.acted();
    }

    fn acted(&mut self) {
        self.message = None;
        self.leaving = false;
    }

    /// The mouse, as a ray from the camera; `None` outside the window.
    /// `world` is the edited arena's.
    pub fn point(&mut self, ray: Option<(Vec3, Vec3)>, world: &StaticWorld) {
        self.hover = None;
        self.spot = None;
        self.ground = None;
        let Some((from, dir)) = ray.filter(|(_, dir)| dir.y < 0.0) else {
            return;
        };
        let at_height = |y: f32| from + dir * ((y - from.y) / dir.y);
        let ground = at_height(0.0);
        self.ground = Some(ground);
        if let Some(mut grab) = self.grab
            && (grab.moved || ground.distance(grab.start) > DRAG_START)
        {
            self.hover = Some(grab.piece);
            let piece = self.arena.obstacles[grab.piece];
            // What it is dragged over, without the piece itself.
            let mut rest = self.arena.obstacles.clone();
            rest.remove(grab.piece);
            let world = Arena {
                obstacles: rest.clone(),
                ..self.arena.clone()
            };
            let Ok(world) = world.world() else { return };
            let Some((_, Some(mut spot))) = look(from, dir, &world, &rest) else {
                return;
            };
            if spot.floor == 0.0 {
                // It keeps its place under the mouse.
                spot.at += grab.offset;
            }
            let Some(at) = rest_at(&self.arena, &piece, spot) else {
                return;
            };
            if at != piece.at {
                if !grab.moved {
                    self.remember();
                    grab.moved = true;
                    self.grab = Some(grab);
                }
                self.arena.obstacles[grab.piece].at = at;
                settle(&mut self.arena.obstacles);
            }
        } else if let Some((piece, spot)) = look(from, dir, world, &self.arena.obstacles) {
            self.hover = piece;
            self.spot = spot;
            if let (Some(i), None) = (piece, self.grab) {
                self.held = at_height(self.arena.obstacles[i].bottom());
            }
        } else {
            // Past the edge of the floor: the nearest place inside.
            self.spot = Some(Spot {
                at: ground,
                floor: 0.0,
            });
        }
    }

    /// The left button went down: take hold of a piece, or use the tool.
    pub fn press(&mut self) {
        let Some(ground) = self.ground else { return };
        if let Some(i) = self.tool.checked_sub(PIECES.len()) {
            let limit = self.arena.bounds_half - START_MARGIN;
            let at = |v: f32| snap(v).clamp(-limit, limit);
            self.remember();
            self.arena.spawns[i] = [at(ground.x), 0.0, at(ground.z)];
        } else if let Some(piece) = self.hover {
            self.grab = Some(Grab {
                piece,
                start: ground,
                offset: Vec3::from(self.arena.obstacles[piece].at) - self.held,
                moved: false,
            });
        } else {
            self.place();
        }
    }

    /// The left button is up. A click on a piece that did not drag it stacks
    /// the next one on it.
    pub fn release(&mut self) {
        if self.grab.take().is_some_and(|g| !g.moved) {
            self.place();
        }
    }

    fn place(&mut self) {
        if self.arena.obstacles.len() >= MAX_PIECES {
            self.message = Some((format!("{MAX_PIECES} PIECES IS THE MOST"), RED));
        } else if let Some(o) = self.ghost() {
            self.remember();
            self.arena.obstacles.push(o);
        } else {
            self.message = Some(("NOTHING FITS ON TOP OF THAT".into(), RED));
        }
    }

    /// Removes the piece under the mouse.
    pub fn delete(&mut self) {
        if self.grab.is_none()
            && let Some(i) = self.hover.take()
        {
            self.remember();
            self.arena.obstacles.remove(i);
            settle(&mut self.arena.obstacles);
        }
    }

    /// The piece a click would place, where it would go.
    pub fn ghost(&self) -> Option<Obstacle> {
        if self.grab.is_some_and(|g| g.moved) {
            return None;
        }
        let (_, shape, height) = *PIECES.get(self.tool)?;
        let mut o = Obstacle {
            shape,
            at: [0.0, height, 0.0],
            yaw_deg: 0.0,
        };
        for _ in 0..self.turns {
            turn(&mut o);
        }
        o.at = rest_at(&self.arena, &o, self.spot?)?;
        Some(o)
    }

    /// The piece under the mouse, unless the tool sets a start.
    pub fn highlight(&self) -> Option<usize> {
        self.hover.filter(|_| self.tool < PIECES.len())
    }

    pub fn act(&mut self, edit: Edit) -> Option<Request> {
        if edit == Edit::Leave {
            if self.unsaved() && !self.leaving {
                self.leaving = true;
                let m = "NOT SAVED!  ENTER: SAVE   ESC AGAIN: LEAVE WITHOUT SAVING";
                self.message = Some((m.into(), RED));
                return None;
            }
            return Some(Request::Leave);
        }
        self.acted();
        // A drag holds on to a piece by its index.
        if self.grab.is_some() {
            return None;
        }
        match edit {
            Edit::Tool(i) => self.tool = i.min(TOOLS - 1),
            Edit::Turn => match self.highlight() {
                Some(i) => {
                    self.remember();
                    let mut o = self.arena.obstacles[i];
                    turn(&mut o);
                    o.at = fit(&self.arena, &o, Vec3::from(o.at));
                    self.arena.obstacles[i] = o;
                    settle(&mut self.arena.obstacles);
                }
                None => self.turns = (self.turns + 1) % 4,
            },
            Edit::Undo => self.step(true),
            Edit::Redo => self.step(false),
            Edit::Cpu => {
                self.remember();
                self.arena.cpu = match self.arena.cpu {
                    Difficulty::Easy => Difficulty::Normal,
                    Difficulty::Normal => Difficulty::Hard,
                    Difficulty::Hard => Difficulty::Easy,
                };
            }
            Edit::Smaller => self.resize(-1.0),
            Edit::Larger => self.resize(1.0),
            Edit::ViewLeft => self.arena.view = (self.arena.view + 3) % 4,
            Edit::ViewRight => self.arena.view = (self.arena.view + 1) % 4,
            Edit::Test | Edit::Save => {
                if let Some(why) = problem(&self.arena) {
                    self.message = Some((why.into(), RED));
                } else if edit == Edit::Test {
                    return Some(Request::Test);
                } else {
                    return Some(Request::Save);
                }
            }
            Edit::Leave => unreachable!("handled above"),
        }
        None
    }

    /// Moves each edge of the play area out by `by` metres.
    fn resize(&mut self, by: f32) {
        let half = self.arena.bounds_half + by;
        let inside = |x: f32, z: f32, room: [f32; 2]| {
            x.abs() + room[0] <= half + 1e-3 && z.abs() + room[1] <= half + 1e-3
        };
        let why = if by < 0.0 && half < AREA[0] {
            "THIS IS THE SMALLEST AREA"
        } else if by > 0.0 && half > AREA[1] {
            "THIS IS THE LARGEST AREA"
        } else if !self
            .arena
            .obstacles
            .iter()
            .all(|o| inside(o.at[0], o.at[2], o.reach()))
        {
            "MOVE THE PIECES AWAY FROM THE EDGE FIRST"
        } else if !self
            .arena
            .spawns
            .iter()
            .all(|s| inside(s[0], s[2], [START_MARGIN; 2]))
        {
            "MOVE THE STARTS AWAY FROM THE EDGE FIRST"
        } else {
            self.remember();
            self.arena.bounds_half = half;
            self.arena.floor_half += by;
            return;
        };
        self.message = Some((why.into(), RED));
    }

    /// Goes one step back or forward in the history.
    fn step(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(mut arena) = from.pop() {
            arena.view = self.arena.view;
            to.push(std::mem::replace(&mut self.arena, arena));
            self.hover = None;
        }
    }

    pub fn saving(&mut self) {
        self.message = Some(("SAVING...".into(), DIM));
    }

    /// The level is in its file, as `arena`.
    pub fn saved(&mut self, id: &str, arena: &Arena) {
        // Edits made meanwhile stay unsaved; the name is the file's now.
        for a in [&mut self.arena]
            .into_iter()
            .chain(&mut self.undo)
            .chain(&mut self.redo)
        {
            a.name.clone_from(&arena.name);
        }
        self.saved = arena.clone();
        self.id = Some(id.into());
        self.leaving = false;
        let name = crate::levels::shown_name(arena);
        self.message = Some((format!("SAVED AS {name}. IT IS ON THE LADDER"), GOOD));
    }

    pub fn not_saved(&mut self, why: &str) {
        let why: String = why.chars().filter(char::is_ascii).take(50).collect();
        self.message = Some((format!("NOT SAVED: {}", why.to_uppercase()), RED));
    }

    /// Tools, help and messages for a grid `cols` wide.
    pub fn text(&self, cols: u32) -> Vec<Text> {
        let mut out = Vec::new();
        let mut centred = |row: i32, s: String, color| {
            let s = format!(" {s} ");
            out.push(Text {
                col: (cols as i32 - s.chars().count() as i32) / 2,
                row,
                text: s,
                color,
            });
        };
        let name = crate::levels::shown_name(&self.arena);
        let side = 2.0 * self.arena.bounds_half;
        let star = if self.unsaved() { " (NOT SAVED)" } else { "" };
        centred(
            0,
            format!(
                "{name}{star}   CPU: {}   AREA: {side} X {side} M",
                self.arena.cpu.name()
            ),
            WHITE,
        );
        if let Some((message, color)) = &self.message {
            centred(1, message.clone(), *color);
        }
        centred(
            -3,
            "CLICK: PLACE/STACK  DRAG: MOVE  RIGHT CLICK: DELETE  R: TURN  Z/Y: UNDO/REDO".into(),
            DIM,
        );
        centred(
            -2,
            "Q/E: VIEW  C: CPU LEVEL  -/+: AREA  SPACE: TEST  ENTER: SAVE  ESC: LEAVE".into(),
            DIM,
        );
        let names = PIECES.iter().map(|p| p.0).chain(STARTS);
        out.extend(names.enumerate().map(|(i, name)| {
            let on = i == self.tool;
            Text {
                col: 1,
                row: 2 + i as i32,
                text: format!(" {}{} {name:<12} ", if on { '>' } else { ' ' }, i + 1),
                color: if on { WHITE } else { DIM },
            }
        }));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        Editor::new(blank(), None)
    }

    /// Points straight down at a spot on the ground.
    fn point(e: &mut Editor, x: f32, z: f32) {
        let world = e.arena.world().unwrap();
        e.point(Some((Vec3::new(x, 20.0, z), Vec3::NEG_Y)), &world);
    }

    fn click(e: &mut Editor, x: f32, z: f32) {
        point(e, x, z);
        e.press();
        e.release();
    }

    #[test]
    fn places_moves_turns_deletes_and_undoes() {
        let mut e = editor();
        click(&mut e, 2.1, -0.9);
        assert_eq!(e.arena.obstacles.len(), 1);
        assert_eq!(e.arena.obstacles[0].at, [2.0, 0.6, -1.0], "on the grid");

        // Dragging a piece moves it and stacks nothing.
        point(&mut e, 2.0, -1.0);
        let above = e.ghost().map(|o| o.at[1]);
        assert_eq!((e.highlight(), above), (Some(0), Some(1.8)));
        e.press();
        point(&mut e, 4.0, 3.0);
        point(&mut e, 5.0, 3.0);
        e.release();
        assert_eq!(e.arena.obstacles[0].at, [5.0, 0.6, 3.0]);

        point(&mut e, 5.0, 3.0);
        e.act(Edit::Turn);
        let turned = Shape::Box {
            half: [0.2, 0.6, 1.5],
        };
        assert_eq!(e.arena.obstacles[0].shape, turned);
        point(&mut e, 5.0, 3.0);
        e.delete();
        assert!(e.arena.obstacles.is_empty());

        // Delete, turn, the whole drag, place.
        for (pieces, at) in [
            (1, [5.0, 0.6, 3.0]),
            (1, [5.0, 0.6, 3.0]),
            (1, [2.0, 0.6, -1.0]),
        ] {
            e.act(Edit::Undo);
            assert_eq!(e.arena.obstacles.len(), pieces);
            assert_eq!(e.arena.obstacles[0].at, at);
        }
        e.act(Edit::Undo);
        e.act(Edit::Undo);
        assert_eq!(e.arena, blank());
        for _ in 0..9 {
            e.act(Edit::Redo);
        }
        assert!(e.arena.obstacles.is_empty() && e.undo.len() == 4);
    }

    #[test]
    fn pieces_stack_and_fall_when_their_support_goes() {
        let mut e = editor();
        let heights =
            |e: &Editor| -> Vec<f32> { e.arena.obstacles.iter().map(|o| o.at[1]).collect() };
        for _ in 0..3 {
            click(&mut e, 2.0, 2.0);
        }
        assert_eq!(heights(&e), [0.6, 1.8, 3.0]);
        e.act(Edit::Tool(3));
        click(&mut e, 2.0, 2.0);
        assert_eq!(e.arena.obstacles.len(), 3, "6 m is the highest");
        assert!(e.message.is_some());

        // A click on the side of a lower one goes to the top of the stack.
        e.act(Edit::Undo);
        e.act(Edit::Tool(0));
        let world = e.arena.world().unwrap();
        e.point(
            Some((Vec3::new(2.0, 1.0, 8.0), Vec3::new(0.0, -0.1, -1.0))),
            &world,
        );
        assert_eq!(e.highlight(), Some(0));
        e.press();
        e.release();
        assert_eq!(heights(&e), [0.6, 1.8, 3.0]);

        // The lowest one goes; the others come down.
        e.hover = Some(0);
        e.delete();
        assert_eq!(heights(&e), [0.6, 1.8]);
        // Dragged off the stack, the top one lands on the floor; and back on.
        point(&mut e, 2.0, 2.0);
        e.press();
        point(&mut e, -3.0, -3.0);
        assert_eq!(e.arena.obstacles[1].at, [-3.0, 0.6, -3.0]);
        point(&mut e, 2.0, 2.0);
        e.release();
        assert_eq!(heights(&e), [0.6, 1.8]);

        // A slide bar keeps its gap; nothing goes on a ramp.
        let mut e = editor();
        e.act(Edit::Tool(1));
        click(&mut e, 0.0, 0.0);
        e.act(Edit::Tool(4));
        click(&mut e, 0.0, 0.0);
        assert_eq!(e.arena.obstacles[1].at[1], 1.5 + 1.25);
        e.act(Edit::Tool(5));
        click(&mut e, 5.0, 5.0);
        click(&mut e, 5.0, 5.0);
        assert_eq!(e.arena.obstacles.len(), 3);
        assert_eq!(problem(&e.arena), None);
    }

    #[test]
    fn the_area_grows_and_shrinks_around_what_is_there() {
        let mut e = editor();
        e.act(Edit::Smaller);
        assert_eq!(e.arena.bounds_half, 8.0);
        e.act(Edit::Smaller);
        assert_eq!(e.arena.bounds_half, 7.0);
        e.act(Edit::Smaller);
        assert_eq!(e.arena.bounds_half, 7.0, "the starts are in the way");
        for _ in 0..30 {
            e.act(Edit::Larger);
        }
        assert_eq!((e.arena.bounds_half, e.arena.floor_half), (20.0, 20.5));
        click(&mut e, 18.0, 0.0);
        e.act(Edit::Smaller);
        assert_eq!(e.arena.bounds_half, 20.0, "a piece is in the way");
        assert_eq!(problem(&e.arena), None);
        let text = ron::to_string(&e.arena).unwrap();
        assert_eq!(Arena::from_ron(&text).unwrap(), e.arena);
    }

    #[test]
    fn every_piece_stays_inside_and_loads_again() {
        for tool in 0..TOOLS {
            for turns in 0..4 {
                let mut e = editor();
                e.act(Edit::Tool(tool));
                (0..turns).for_each(|_| assert_eq!(e.act(Edit::Turn), None));
                click(&mut e, 30.0, -30.0);
                assert!(e.unsaved());
                for c in e.arena.colliders().iter().skip(1) {
                    let world = StaticWorld::new(vec![c.clone()]).unwrap();
                    for p in world.collider_edges().concat() {
                        let far = p.x.abs().max(p.z.abs());
                        assert!(far < e.arena.bounds_half + 1e-3, "tool {tool}: {p}");
                        assert!(p.y > -1e-3, "tool {tool} is under the floor");
                    }
                }
                let text = ron::to_string(&e.arena).unwrap();
                assert_eq!(Arena::from_ron(&text).unwrap(), e.arena);
            }
        }
    }

    #[test]
    fn unplayable_levels_are_neither_tested_nor_saved() {
        assert_eq!(problem(&blank()), None);
        let mut e = editor();
        e.act(Edit::Tool(1));
        click(&mut e, -6.5, -6.5);
        assert_eq!(e.act(Edit::Test), None);
        assert_eq!(e.act(Edit::Save), None);
        assert!(problem(&e.arena).unwrap().contains("CHASER START"));

        let mut e = editor();
        e.act(Edit::Tool(8));
        click(&mut e, -5.0, -6.0);
        assert!(problem(&e.arena).unwrap().contains("TOO CLOSE"));

        // Walled off from edge to edge.
        let mut e = editor();
        e.act(Edit::Tool(3));
        for x in [-6.0, 0.0, 6.0] {
            click(&mut e, x, 0.0);
        }
        assert!(problem(&e.arena).unwrap().contains("REACH"));
        e.act(Edit::Undo);
        assert_eq!(e.act(Edit::Test), Some(Request::Test));
        assert_eq!(e.act(Edit::Save), Some(Request::Save));
    }

    #[test]
    fn leaving_with_changes_asks_once() {
        let mut e = editor();
        e.act(Edit::ViewRight);
        assert_eq!(e.act(Edit::Leave), Some(Request::Leave), "nothing changed");
        e.act(Edit::Cpu);
        assert_eq!(e.act(Edit::Leave), None);
        assert_eq!(e.act(Edit::Leave), Some(Request::Leave));
        e.act(Edit::Turn);
        assert_eq!(e.act(Edit::Leave), None, "asks again after another key");
        let arena = Arena {
            name: "Level 1".into(),
            ..e.arena.clone()
        };
        e.saved("level-1", &arena);
        assert_eq!(e.act(Edit::Leave), Some(Request::Leave));
    }

    #[test]
    fn text_fits() {
        let mut e = editor();
        e.act(Edit::Cpu);
        e.act(Edit::Leave);
        for t in e.text(80) {
            assert!(t.col >= 0 && t.col as usize + t.text.len() <= 80, "{t:?}");
        }
    }
}
