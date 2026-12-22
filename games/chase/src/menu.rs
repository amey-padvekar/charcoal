//! Title screen, controller assignment and pause. Runs outside the sim: a
//! paused game is a sim that is not stepped, so replays never see a menu.

use charcoal_core::InputFrame;
use charcoal_renderer::Text;

use crate::cpu::Difficulty;
use crate::hud::clock;
use crate::levels::Row;
use crate::profile::Profile;
use crate::rules::Rules;
use crate::runner::{CROUCH_BIT, JUMP_BIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Title,
    /// Choosing how good the CPU is.
    Cpu,
    /// The level ladder.
    Levels,
    /// Choosing a level to edit.
    EditList,
    /// In the level editor, which handles its own input.
    Editing,
    Controllers,
    Records,
    Playing,
    Paused,
}

/// What the game must do after a menu choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    /// Start a new match or series, against the CPU if a difficulty is given.
    Start(Rules, Option<Difficulty>),
    /// Play this ladder level, by its place on the ladder.
    Level(usize),
    /// Edit one of the player's levels, by its place in `own`, or a new one.
    Edit(Option<usize>),
    /// Start the tutorial.
    Tutorial,
    /// Start the current match, or the tutorial, over.
    Restart,
    Quit,
}

/// The controls (`main.rs` maps them), shown before a CPU match, on pause and
/// on the controllers screen.
const KEYS: [&str; 8] = [
    "            P1       P2       PAD   ",
    "RUN         WASD     ARROWS   STICK ",
    "WALK        L SHIFT  R SHIFT  LIGHT ",
    "JUMP        SPACE    ENTER    SOUTH ",
    "DUCK/SLIDE  C        R CTRL   EAST  ",
    "DIVE/DODGE  F        R ALT    WEST  ",
    "TURN VIEW   Q E      -        L1 R1 ",
    "KEY STYLE   T        T        -     ",
];

const MODES: [(&str, Rules); 4] = [
    ("QUICK MATCH", Rules::QUICK),
    ("STANDARD MATCH", Rules::MATCH),
    ("SERIES, BEST OF 3", Rules::series(3)),
    ("SERIES, BEST OF 5", Rules::series(5)),
];
/// The title items after the modes.
const EXTRAS: [&str; 7] = [
    "TUTORIAL",
    "LADDER",
    "LEVEL EDITOR",
    "VS CPU",
    "CONTROLLERS",
    "RECORDS",
    "QUIT",
];
const PAUSE: [&str; 4] = ["RESUME", "RESTART", "CONTROLLERS", "QUIT TO TITLE"];

/// Levels on the ladder screen at once.
const LEVELS_SHOWN: usize = 12;

const UP: u8 = 1;
const DOWN: u8 = 2;
const CONFIRM: u8 = 4;
const BACK: u8 = 8;
const START: u8 = 16;
const ESCAPE: u8 = 32;
/// Stick tilt that counts as a direction.
const TILT: i8 = 64;

const WHITE: [f32; 4] = [0.9, 0.9, 0.92, 1.0];
const DIM: [f32; 4] = [0.45, 0.47, 0.52, 1.0];

/// One gamepad this frame: its id and its input.
pub type Pad = (usize, InputFrame);

#[derive(Debug, Clone)]
pub struct Menu {
    screen: Screen,
    selected: usize,
    /// Where the controllers screen returns to.
    back_to: Screen,
    /// Menu buttons held last frame, for press edges.
    held: u8,
    /// Which player each gamepad plays, by pad id; kept while it is unplugged.
    players: Vec<(usize, usize)>,
    /// Pads connected last frame.
    connected: Vec<usize>,
    /// The ladder.
    pub levels: Vec<Row>,
    /// The names of the player's own levels.
    pub own: Vec<String>,
}

impl Menu {
    pub fn new(screen: Screen) -> Self {
        Menu {
            screen,
            selected: 0,
            back_to: Screen::Title,
            held: 0,
            players: Vec::new(),
            connected: Vec::new(),
            levels: Vec::new(),
            own: Vec::new(),
        }
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The player (0 or 1) a pad plays.
    pub fn player(&self, pad: usize) -> Option<usize> {
        self.players.iter().find(|p| p.0 == pad).map(|p| p.1)
    }

    /// Back to the title screen, when the tutorial is over.
    pub fn title(&mut self) {
        self.go(Screen::Title);
    }

    /// The ladder, at the first level still to beat.
    pub fn ladder(&mut self) {
        self.go(Screen::Levels);
        self.selected = self.levels.iter().position(|l| !l.beaten).unwrap_or(0);
    }

    /// Into the level editor, also back from testing a level.
    pub fn editing(&mut self) {
        self.go(Screen::Editing);
    }

    /// From the editor to playing the level in it.
    pub fn test(&mut self) {
        self.go(Screen::Playing);
    }

    /// Out of the editor, to the levels to edit.
    pub fn edit_list(&mut self) {
        self.go(Screen::EditList);
    }

    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.selected = 0;
    }

    /// Call once per frame, on every screen. `keys` are the two keyboard
    /// players' inputs; `escape` and `start` are the Escape key and any
    /// pad's Start button.
    pub fn update(
        &mut self,
        keys: &[InputFrame],
        pads: &[Pad],
        escape: bool,
        start: bool,
    ) -> Option<Command> {
        self.connect(pads);

        let mut down = if escape { ESCAPE } else { 0 } | if start { START } else { 0 };
        for f in keys.iter().chain(pads.iter().map(|(_, f)| f)) {
            for (on, bit) in [
                (f.move_y > TILT, UP),
                (f.move_y < -TILT, DOWN),
                (f.pressed(JUMP_BIT), CONFIRM),
                (f.pressed(CROUCH_BIT), BACK),
            ] {
                down |= if on { bit } else { 0 };
            }
        }
        let pressed = down & !self.held;
        self.held = down;
        let hit = |bits: u8| pressed & bits != 0;

        let items = match self.screen {
            Screen::Title => MODES.len() + EXTRAS.len(),
            Screen::Cpu => Difficulty::ALL.len(),
            Screen::Levels => self.levels.len().max(1),
            Screen::Paused => PAUSE.len(),
            Screen::EditList => 1 + self.own.len(),
            Screen::Playing | Screen::Editing | Screen::Controllers | Screen::Records => 1,
        };
        if hit(UP) {
            self.selected = (self.selected + items - 1) % items;
        } else if hit(DOWN) {
            self.selected = (self.selected + 1) % items;
        }

        match self.screen {
            Screen::Playing => {
                if hit(ESCAPE | START) {
                    self.go(Screen::Paused);
                }
            }
            Screen::Paused => {
                if hit(ESCAPE | START | BACK) {
                    self.go(Screen::Playing);
                } else if hit(CONFIRM) {
                    match self.selected {
                        0 => self.go(Screen::Playing),
                        1 => {
                            self.go(Screen::Playing);
                            return Some(Command::Restart);
                        }
                        2 => self.controllers(),
                        _ => self.go(Screen::Title),
                    }
                }
            }
            Screen::Controllers => {
                for (id, f) in pads {
                    if f.move_x.unsigned_abs() > TILT.unsigned_abs() {
                        self.assign(*id, usize::from(f.move_x > 0));
                    }
                }
                if hit(ESCAPE | START | BACK | CONFIRM) {
                    self.go(self.back_to);
                }
            }
            Screen::Cpu => {
                if hit(ESCAPE | BACK) {
                    self.go(Screen::Title);
                } else if hit(CONFIRM | START) {
                    let difficulty = Difficulty::ALL[self.selected];
                    self.go(Screen::Playing);
                    return Some(Command::Start(Rules::QUICK, Some(difficulty)));
                }
            }
            Screen::Editing => {}
            Screen::EditList => {
                if hit(ESCAPE | BACK) {
                    self.go(Screen::Title);
                } else if hit(CONFIRM | START) {
                    let own = self.selected.checked_sub(1);
                    self.go(Screen::Editing);
                    return Some(Command::Edit(own));
                }
            }
            Screen::Levels => {
                if hit(ESCAPE | BACK) {
                    self.go(Screen::Title);
                } else if hit(CONFIRM | START) {
                    let level = self.selected;
                    if self.levels.get(level).is_some_and(|l| !l.locked) {
                        self.go(Screen::Playing);
                        return Some(Command::Level(level));
                    }
                }
            }
            Screen::Records => {
                if hit(ESCAPE | START | BACK | CONFIRM) {
                    self.go(Screen::Title);
                }
            }
            Screen::Title => {
                if hit(ESCAPE) {
                    return Some(Command::Quit);
                }
                if hit(CONFIRM | START) {
                    if let Some((_, rules)) = MODES.get(self.selected) {
                        self.go(Screen::Playing);
                        return Some(Command::Start(*rules, None));
                    }
                    match self.selected - MODES.len() {
                        0 => {
                            self.go(Screen::Playing);
                            return Some(Command::Tutorial);
                        }
                        1 => self.ladder(),
                        2 => self.edit_list(),
                        3 => self.go(Screen::Cpu),
                        4 => self.controllers(),
                        5 => self.go(Screen::Records),
                        _ => return Some(Command::Quit),
                    }
                }
            }
        }
        None
    }

    fn controllers(&mut self) {
        self.back_to = self.screen;
        self.go(Screen::Controllers);
    }

    fn assign(&mut self, pad: usize, player: usize) {
        if let Some(p) = self.players.iter_mut().find(|p| p.0 == pad) {
            p.1 = player;
        }
    }

    /// Gives new pads a player, and pauses when a pad is lost while playing.
    fn connect(&mut self, pads: &[Pad]) {
        for (id, _) in pads {
            if self.player(*id).is_none() {
                // The first pad joins player 2, who has the smaller keyboard
                // cluster; the next one player 1.
                let p2_has_one = pads.iter().any(|(i, _)| self.player(*i) == Some(1));
                self.players.push((*id, usize::from(!p2_has_one)));
            }
        }
        let lost = self
            .connected
            .iter()
            .any(|id| !pads.iter().any(|(i, _)| i == id));
        if lost && self.screen == Screen::Playing {
            self.go(Screen::Paused);
        }
        self.connected = pads.iter().map(|(id, _)| *id).collect();
    }

    /// The menu's text for a grid `cols` wide; nothing while playing.
    pub fn text(&self, cols: u32, colors: [[f32; 4]; 2], profile: &Profile) -> Vec<Text> {
        let mut out = Vec::new();
        let mut line = |row: i32, s: String, color| {
            let s = format!(" {s} ");
            out.push(Text {
                col: (cols as i32 - s.chars().count() as i32) / 2,
                row,
                text: s,
                color,
            });
        };
        // Below the match panel and its messages.
        let top = 8;
        let list: Vec<&str> = match self.screen {
            Screen::Playing | Screen::Editing => return out,
            Screen::Title => {
                line(top, "C H A R C O A L".into(), WHITE);
                MODES.iter().map(|m| m.0).chain(EXTRAS).collect()
            }
            Screen::Cpu => {
                line(top, "VS CPU: QUICK MATCH".into(), WHITE);
                Difficulty::ALL.iter().map(|d| d.name()).collect()
            }
            Screen::EditList => {
                line(top, "LEVEL EDITOR".into(), WHITE);
                let first = self.selected.saturating_sub(LEVELS_SHOWN - 1);
                let names = std::iter::once("NEW LEVEL").chain(self.own.iter().map(String::as_str));
                let shown = names.enumerate().skip(first).take(LEVELS_SHOWN);
                for (row, (i, name)) in shown.enumerate() {
                    let on = i == self.selected;
                    let (a, b) = if on { ('>', '<') } else { (' ', ' ') };
                    let color = if on { WHITE } else { DIM };
                    line(top + 2 + row as i32, format!("{a} {name:<17} {b}"), color);
                }
                return out;
            }
            Screen::Paused => {
                line(top, "PAUSED".into(), WHITE);
                PAUSE.to_vec()
            }
            Screen::Levels => {
                line(top, "LADDER: BEAT THE CPU TO GO ON".into(), WHITE);
                // As many as fit, around the selected one.
                let first = self.selected.saturating_sub(LEVELS_SHOWN - 1);
                let shown = self.levels.iter().enumerate().skip(first);
                for (row, (i, l)) in shown.take(LEVELS_SHOWN).enumerate() {
                    let on = i == self.selected;
                    let (a, b) = if on { ('>', '<') } else { (' ', ' ') };
                    let state = match (l.beaten, l.locked) {
                        (true, _) => "BEATEN",
                        (_, true) => "LOCKED",
                        _ => "",
                    };
                    let s = format!(
                        "{a} {:>2} {:<16} {:<6} {state:<6} {b}",
                        i + 1,
                        l.name,
                        l.difficulty.name()
                    );
                    line(top + 2 + row as i32, s, if on { WHITE } else { DIM });
                }
                let last = top + 3 + self.levels.len().min(LEVELS_SHOWN) as i32;
                line(last, "JUMP: PLAY   CROUCH: BACK".into(), DIM);
                return out;
            }
            Screen::Records => {
                line(top, "RECORDS".into(), WHITE);
                let [a, b] = &profile.players;
                let tag = |t: Option<u16>| t.map_or(String::from("-"), clock);
                let rows = [
                    ("", "P1".into(), "P2".into()),
                    ("MATCHES WON", a.matches.to_string(), b.matches.to_string()),
                    ("SERIES WON", a.series.to_string(), b.series.to_string()),
                    ("FASTEST TAG", tag(a.fastest_tag), tag(b.fastest_tag)),
                    (
                        "BEST STREAK",
                        a.best_streak.to_string(),
                        b.best_streak.to_string(),
                    ),
                    (
                        "MOST NEAR MISSES",
                        a.near_misses.to_string(),
                        b.near_misses.to_string(),
                    ),
                ];
                for (i, (label, a, b)) in rows.into_iter().enumerate() {
                    line(
                        top + 2 + i as i32,
                        format!("{label:<17}{a:>8}{b:>8}"),
                        WHITE,
                    );
                }
                line(top + 9, "JUMP: BACK".into(), DIM);
                return out;
            }
            Screen::Controllers => {
                line(top, "CONTROLLERS".into(), WHITE);
                line(top + 2, "KEYBOARD WASD: P1   ARROWS: P2".into(), WHITE);
                for (i, id) in self.connected.iter().enumerate() {
                    let player = self.player(*id).unwrap_or(1);
                    let s = format!("PAD {}: < P{} >", i + 1, player + 1);
                    line(top + 3 + i as i32, s, colors[player]);
                }
                let last = top + 4 + self.connected.len() as i32;
                let help = if self.connected.is_empty() {
                    "NO GAMEPADS CONNECTED"
                } else {
                    "PUSH LEFT FOR P1, RIGHT FOR P2"
                };
                line(last, help.into(), DIM);
                line(last + 1, "JUMP: BACK".into(), DIM);
                for (i, row) in KEYS.iter().enumerate() {
                    line(last + 3 + i as i32, (*row).into(), WHITE);
                }
                return out;
            }
        };
        for (i, item) in list.iter().enumerate() {
            let on = i == self.selected;
            let s = if on {
                format!("> {item:<17} <")
            } else {
                format!("  {item:<17}  ")
            };
            line(top + 2 + i as i32, s, if on { WHITE } else { DIM });
        }
        if matches!(self.screen, Screen::Cpu | Screen::Paused) {
            for (i, row) in KEYS.iter().enumerate() {
                line(top + 4 + (list.len() + i) as i32, (*row).into(), WHITE);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: InputFrame = InputFrame {
        buttons: 0,
        move_x: 0,
        move_y: 0,
    };

    fn stick(x: i8, y: i8) -> InputFrame {
        InputFrame {
            buttons: 0,
            move_x: x,
            move_y: y,
        }
    }

    fn button(b: u16) -> InputFrame {
        InputFrame { buttons: b, ..IDLE }
    }

    /// Presses one keyboard input, then lets go.
    fn tap(m: &mut Menu, f: InputFrame) -> Option<Command> {
        let c = m.update(&[f, IDLE], &[], false, false);
        m.update(&[IDLE; 2], &[], false, false);
        c
    }

    fn escape(m: &mut Menu) -> Option<Command> {
        let c = m.update(&[IDLE; 2], &[], true, false);
        m.update(&[IDLE; 2], &[], false, false);
        c
    }

    #[test]
    fn title_starts_each_mode_and_quits() {
        for (i, (_, rules)) in MODES.iter().enumerate() {
            let mut m = Menu::new(Screen::Title);
            for _ in 0..i {
                assert_eq!(tap(&mut m, stick(0, -127)), None);
            }
            assert_eq!(
                tap(&mut m, button(JUMP_BIT)),
                Some(Command::Start(*rules, None))
            );
            assert_eq!(m.screen(), Screen::Playing);
        }
        // Up from the first item wraps to QUIT; Escape quits too, crouch does not.
        let mut m = Menu::new(Screen::Title);
        tap(&mut m, stick(0, 127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Quit));
        assert_eq!(tap(&mut m, button(CROUCH_BIT)), None);
        assert_eq!(escape(&mut m), Some(Command::Quit));
    }

    #[test]
    fn vs_cpu_asks_for_a_difficulty() {
        let mut m = Menu::new(Screen::Title);
        for _ in 0..MODES.len() {
            tap(&mut m, stick(0, -127));
        }
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Tutorial));
        assert_eq!(m.screen(), Screen::Playing);
        m.title();
        for _ in 0..MODES.len() + 3 {
            tap(&mut m, stick(0, -127));
        }
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        assert_eq!(m.screen(), Screen::Cpu);
        tap(&mut m, stick(0, 127));
        let hard = Command::Start(Rules::QUICK, Some(Difficulty::Hard));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(hard));
        assert_eq!(m.screen(), Screen::Playing);
        m.go(Screen::Cpu);
        assert_eq!(escape(&mut m), None);
        assert_eq!(m.screen(), Screen::Title);
    }

    #[test]
    fn the_ladder_plays_only_open_levels() {
        let row = |beaten, locked| Row {
            name: "THE LONGEST NAME".into(),
            difficulty: Difficulty::Normal,
            beaten,
            locked,
        };
        let mut m = Menu::new(Screen::Title);
        m.levels = vec![row(true, false), row(false, false), row(false, true)];
        for _ in 0..=MODES.len() {
            tap(&mut m, stick(0, -127));
        }
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        assert_eq!((m.screen(), m.selected), (Screen::Levels, 1));
        let shown = m.text(40, [WHITE; 2], &Profile::default());
        assert!(shown.iter().all(|t| t.col >= 0), "fits: {shown:?}");
        tap(&mut m, stick(0, -127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None, "locked");
        assert_eq!(m.screen(), Screen::Levels);
        tap(&mut m, stick(0, 127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Level(1)));
        assert_eq!(m.screen(), Screen::Playing);

        // A long ladder scrolls to the selected level.
        m.levels = vec![row(true, false); 30];
        m.levels.push(row(false, false));
        m.ladder();
        let shown = m.text(40, [WHITE; 2], &Profile::default());
        assert!(shown.iter().any(|t| t.text.contains("> 31")), "{shown:?}");
        assert!(shown.len() < 16);
    }

    #[test]
    fn the_editor_opens_a_new_or_an_own_level() {
        let mut m = Menu::new(Screen::Title);
        m.own = vec!["LEVEL 1".into(), "LEVEL 2".into()];
        for _ in 0..MODES.len() + 2 {
            tap(&mut m, stick(0, -127));
        }
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        assert_eq!(m.screen(), Screen::EditList);
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Edit(None)));
        assert_eq!(m.screen(), Screen::Editing);
        // The editor's keys are not the menu's.
        assert_eq!(escape(&mut m), None);
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        assert_eq!(m.screen(), Screen::Editing);
        m.edit_list();
        tap(&mut m, stick(0, 127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Edit(Some(1))));
    }

    #[test]
    fn records_screen_shows_the_profile() {
        let mut m = Menu::new(Screen::Title);
        tap(&mut m, stick(0, 127));
        tap(&mut m, stick(0, 127));
        tap(&mut m, button(JUMP_BIT));
        assert_eq!(m.screen(), Screen::Records);
        let mut p = Profile::default();
        p.players[0].matches = 12;
        p.players[1].fastest_tag = Some(150);
        let shown = m.text(40, [WHITE; 2], &p);
        for want in [
            " MATCHES WON            12       0 ",
            " FASTEST TAG             -  0:02.5 ",
        ] {
            assert!(shown.iter().any(|t| t.text == want), "{want:?}: {shown:?}");
        }
        assert!(shown.iter().all(|t| t.col >= 0), "fits 40 columns");
        assert_eq!(escape(&mut m), None);
        assert_eq!(m.screen(), Screen::Title);
    }

    #[test]
    fn a_held_stick_moves_once() {
        let mut m = Menu::new(Screen::Title);
        for _ in 0..30 {
            m.update(&[stick(0, -127), IDLE], &[], false, false);
        }
        assert_eq!(m.selected, 1);
    }

    #[test]
    fn pause_resumes_restarts_and_quits_to_title() {
        let mut m = Menu::new(Screen::Playing);
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        escape(&mut m);
        assert_eq!(m.screen(), Screen::Paused);
        escape(&mut m);
        assert_eq!(m.screen(), Screen::Playing);

        escape(&mut m);
        tap(&mut m, stick(0, -127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), Some(Command::Restart));
        assert_eq!(m.screen(), Screen::Playing);

        escape(&mut m);
        tap(&mut m, stick(0, 127));
        assert_eq!(tap(&mut m, button(JUMP_BIT)), None);
        assert_eq!(m.screen(), Screen::Title);
    }

    #[test]
    fn pads_pick_players_and_a_lost_pad_pauses() {
        let mut m = Menu::new(Screen::Playing);
        // Ids need not start at 0. First pad: P2; second: P1.
        m.update(&[], &[(3, IDLE), (5, IDLE)], false, false);
        assert_eq!((m.player(3), m.player(5)), (Some(1), Some(0)));

        // Sticks only pick a player on the controllers screen.
        m.update(&[], &[(3, stick(-127, 0)), (5, IDLE)], false, false);
        assert_eq!(m.player(3), Some(1));
        m.go(Screen::Paused);
        m.controllers();
        m.update(
            &[],
            &[(3, stick(-127, 0)), (5, stick(127, 0))],
            false,
            false,
        );
        assert_eq!((m.player(3), m.player(5)), (Some(0), Some(1)));
        let shown = m.text(160, [WHITE; 2], &Profile::default());
        assert!(shown.iter().any(|t| t.text == " PAD 1: < P1 > "));
        m.update(&[], &[(3, button(CROUCH_BIT)), (5, IDLE)], false, false);
        assert_eq!(m.screen(), Screen::Paused);

        // Pad 3 drops out mid-chase: pause, and it keeps its player.
        m.go(Screen::Playing);
        m.update(&[], &[(5, IDLE)], false, false);
        assert_eq!(m.screen(), Screen::Paused);
        assert_eq!((m.player(3), m.player(5)), (Some(0), Some(1)));
    }
}
