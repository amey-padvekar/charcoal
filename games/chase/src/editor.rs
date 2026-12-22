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
    /// From the mouse on the ground to the piece's centre.
    offset: Vec3,
    /// It has moved, so there is an undo step for the drag.
    moved: bool,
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

/// Turns a piece by a quarter. Boxes swap sides, so they stay exact.
fn turn(o: &mut Obstacle) {
    match &mut o.shape {
        Shape::Box { half } if o.yaw_deg == 0.0 => half.swap(0, 2),
        _ => o.yaw_deg = (o.yaw_deg + 90.0).rem_euclid(360.0),
    }
}

/// `at` on the grid, with the whole piece inside the play area.
fn fit(arena: &Arena, o: &Obstacle, at: Vec3) -> [f32; 3] {
    let (Shape::Box { half } | Shape::Ramp { half }) = o.shape;
    let (s, c) = o.yaw_deg.to_radians().sin_cos();
    let reach = |a: f32, b: f32| (arena.bounds_half - (a * c).abs() - (b * s).abs()).max(0.0);
    let (x, z) = (reach(half[0], half[2]), reach(half[2], half[0]));
    [snap(at.x).clamp(-x, x), o.at[1], snap(at.z).clamp(-z, z)]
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
        self.ground = None;
        let Some((from, dir)) = ray.filter(|(_, dir)| dir.y < 0.0) else {
            return;
        };
        let ground = from + dir * (-from.y / dir.y);
        self.ground = Some(ground);
        if let Some(mut grab) = self.grab {
            let piece = &self.arena.obstacles[grab.piece];
            let at = fit(&self.arena, piece, ground + grab.offset);
            if at != piece.at {
                if !grab.moved {
                    self.remember();
                    grab.moved = true;
                    self.grab = Some(grab);
                }
                self.arena.obstacles[grab.piece].at = at;
            }
            self.hover = Some(grab.piece);
        } else if let Some(hit) = world.cast_ray(from, dir, 200.0) {
            // Up to the first hit there is only the collider hit; 0 is the floor.
            self.hover = world
                .colliders_on_ray(from, dir, hit.distance + 1e-3)
                .into_iter()
                .find_map(|c| c.checked_sub(1))
                .filter(|&i| i < self.arena.obstacles.len());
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
                offset: Vec3::from(self.arena.obstacles[piece].at) - ground,
                moved: false,
            });
        } else if self.arena.obstacles.len() >= MAX_PIECES {
            self.message = Some((format!("{MAX_PIECES} PIECES IS THE MOST"), RED));
        } else if let Some(o) = self.ghost() {
            self.remember();
            self.arena.obstacles.push(o);
        }
    }

    pub fn release(&mut self) {
        self.grab = None;
    }

    /// Removes the piece under the mouse.
    pub fn delete(&mut self) {
        if self.grab.is_none()
            && let Some(i) = self.hover.take()
        {
            self.remember();
            self.arena.obstacles.remove(i);
        }
    }

    /// The piece a click would place, where it would go.
    pub fn ghost(&self) -> Option<Obstacle> {
        if self.hover.is_some() {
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
        o.at = fit(&self.arena, &o, self.ground?);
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
        let star = if self.unsaved() { " (NOT SAVED)" } else { "" };
        centred(
            0,
            format!("{name}{star}   CPU: {}", self.arena.cpu.name()),
            WHITE,
        );
        if let Some((message, color)) = &self.message {
            centred(1, message.clone(), *color);
        }
        centred(
            -3,
            "CLICK: PLACE   DRAG: MOVE   RIGHT CLICK: DELETE   R: TURN   Z/Y: UNDO/REDO".into(),
            DIM,
        );
        centred(
            -2,
            "Q/E: VIEW   C: CPU LEVEL   SPACE: TEST   ENTER: SAVE   ESC: LEAVE".into(),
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

        // A click on a piece takes hold of it and places nothing.
        point(&mut e, 2.0, -1.0);
        assert_eq!((e.highlight(), e.ghost()), (Some(0), None));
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
