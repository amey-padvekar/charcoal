//! The HUD (M4): timer, score and roles, as text cells for the renderer.
//! Render side only; built fresh every frame from the sim state.

use charcoal_renderer::Text;

use crate::SimState;
use crate::rules::{End, Phase, Rules};

const WHITE: [f32; 4] = [0.9, 0.9, 0.92, 1.0];
const DIM: [f32; 4] = [0.45, 0.47, 0.52, 1.0];
/// Inside width of the panel, in cells.
const WIDTH: usize = 30;
const TICKS_PER_SECOND: u16 = 60;

fn name(i: u8) -> &'static str {
    if i == 0 { "P1" } else { "P2" }
}

fn text(col: i32, row: i32, s: impl Into<String>, color: [f32; 4]) -> Text {
    Text {
        col,
        row,
        text: s.into(),
        color,
    }
}

/// Seconds as `m:ss.s`.
fn clock(ticks: u16) -> String {
    let tenths = u32::from(ticks) * 10 / u32::from(TICKS_PER_SECOND);
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// The HUD for a grid `cols` wide. `rules` is `None` in practice; `colors`
/// are the runners' colours.
pub fn hud(s: &SimState, rules: Option<&Rules>, cols: u32, colors: [[f32; 4]; 2]) -> Vec<Text> {
    let g = &s.game;
    let (chaser, evader) = (g.chaser, g.evader());
    let Some(rules) = rules else {
        let mut out = vec![text(1, 0, " PRACTICE ", DIM)];
        let roles = format!(" {} CHASES {} ", name(chaser), name(evader));
        out.push(text(11, 0, roles, colors[usize::from(chaser)]));
        if s.tagged {
            out.push(text(26, 0, " TAGGED ", WHITE));
        }
        return out;
    };

    // A framed panel at the top centre.
    let left = (cols as i32 - WIDTH as i32 - 2) / 2;
    let bar = "─".repeat(WIDTH);
    let blank = " ".repeat(WIDTH);
    let mut out = vec![
        text(left, 0, format!("┌{bar}┐"), DIM),
        text(left, 1, format!("│{blank}│"), DIM),
        text(left, 2, format!("│{blank}│"), DIM),
        text(left, 3, format!("└{bar}┘"), DIM),
    ];
    let at = |col: usize| left + 1 + col as i32;

    // Row 1: score, then the clock on the right.
    out.push(text(at(1), 1, format!("P1 {:>2}", g.score[0]), colors[0]));
    out.push(text(at(7), 1, ":", WHITE));
    out.push(text(at(9), 1, format!("{:<2} P2", g.score[1]), colors[1]));
    let time = match g.phase {
        Phase::Ready(_) => clock(rules.chase_ticks),
        Phase::Chase(t) => clock(rules.chase_ticks.saturating_sub(t)),
        Phase::Over { .. } => String::from("--:--.-"),
    };
    out.push(text(at(WIDTH - 1 - time.len()), 1, time, WHITE));

    // Row 2: roles, then which chase.
    let roles = format!("{} CHASES {}", name(chaser), name(evader));
    out.push(text(at(1), 2, roles, colors[usize::from(chaser)]));
    let which = if g.sudden_death.is_some() {
        String::from("SUDDEN DEATH")
    } else {
        format!(
            "CHASE {}/{}",
            (g.played + 1).min(rules.chases),
            rules.chases
        )
    };
    out.push(text(at(WIDTH - 1 - which.len()), 2, which, DIM));

    // Below the panel: how the last chase ended and the countdown, or the result.
    let message = match g.phase {
        Phase::Ready(left_ticks) => {
            let seconds = left_ticks.div_ceil(TICKS_PER_SECOND);
            let last = match g.last {
                Some(End::Survived) => "SURVIVED!  ",
                Some(End::Tagged) => "TAGGED!  ",
                Some(End::ChaserOut | End::EvaderOut) => "OUT OF BOUNDS!  ",
                None => "",
            };
            Some((format!(" {last}READY {seconds} "), WHITE))
        }
        Phase::Over { winner } => Some((
            format!(
                " {} WINS {}-{} ",
                name(winner),
                g.score[usize::from(winner)],
                g.score[usize::from(1 - winner)]
            ),
            colors[usize::from(winner)],
        )),
        Phase::Chase(_) => None,
    };
    if let Some((m, color)) = message {
        let col = (cols as i32 - m.chars().count() as i32) / 2;
        out.push(text(col, 5, m, color));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChaseSim;
    use crate::arena::{Arena, GREYBOX};
    use crate::runner::{TUNING, Tuning};

    const COLORS: [[f32; 4]; 2] = [[1.0, 0.5, 0.1, 1.0], [0.2, 0.6, 1.0, 1.0]];

    fn all(texts: &[Text]) -> String {
        texts
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(20 * 60), "0:20.0");
        assert_eq!(clock(143), "0:02.3");
        assert_eq!(clock(0), "0:00.0");
    }

    #[test]
    fn match_hud_shows_timer_score_and_roles() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut sim = ChaseSim::new_match(&arena, tuning, 1, Rules::MATCH).unwrap();
        let s = &mut sim.state;
        s.game.chaser = 1;
        s.game.score = [3, 2];
        s.game.played = 5;
        s.game.phase = Phase::Chase(6 * 60);
        let h = all(&hud(s, Some(&Rules::MATCH), 160, COLORS));
        for want in ["P1  3", "2  P2", "0:54.0", "P2 CHASES P1", "CHASE 6/16"] {
            assert!(h.contains(want), "{want:?} missing from {h}");
        }
        assert!(!h.contains("READY"));

        s.game.phase = Phase::Ready(70);
        s.game.last = Some(End::Tagged);
        let h = all(&hud(s, Some(&Rules::MATCH), 160, COLORS));
        assert!(h.contains("TAGGED!  READY 2"), "{h}");

        s.game.sudden_death = Some([None; 2]);
        s.game.phase = Phase::Over { winner: 0 };
        let h = all(&hud(s, Some(&Rules::MATCH), 160, COLORS));
        assert!(
            h.contains("SUDDEN DEATH") && h.contains("P1 WINS 3-2"),
            "{h}"
        );

        // Everything fits a narrow window, inside the grid.
        for t in hud(s, Some(&Rules::MATCH), 40, COLORS) {
            assert!(
                t.col >= 0 && t.col as usize + t.text.chars().count() <= 40,
                "{t:?}"
            );
        }
    }

    #[test]
    fn practice_hud() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let mut sim = ChaseSim::new(&arena, Tuning::from_ron(TUNING).unwrap(), 1).unwrap();
        sim.state.tagged = true;
        let h = all(&hud(&sim.state, None, 160, COLORS));
        assert!(h.contains("PRACTICE") && h.contains("P1 CHASES P2") && h.contains("TAGGED"));
    }
}
