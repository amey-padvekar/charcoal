//! The HUD (M4): timer, score and roles, as text cells for the renderer.
//! Render side only; built fresh every frame from the sim state.

use charcoal_renderer::Text;

use crate::SimState;
use crate::rules::{End, Phase, Rules};

const WHITE: [f32; 4] = [0.9, 0.9, 0.92, 1.0];
const RED: [f32; 4] = [1.0, 0.25, 0.2, 1.0];
const DIM: [f32; 4] = [0.45, 0.47, 0.52, 1.0];
/// Inside width of the panel, in cells.
const WIDTH: usize = 30;
const TICKS_PER_SECOND: u16 = 60;
/// The clock pulses for the last this many ticks of a chase.
const FINAL_TICKS: u16 = 5 * TICKS_PER_SECOND;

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
pub(crate) fn clock(ticks: u16) -> String {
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
    let time_color = match g.phase {
        Phase::Chase(t) => {
            let left = rules.chase_ticks.saturating_sub(t);
            let lit = left % 30 >= 15;
            if left <= FINAL_TICKS && lit {
                RED
            } else {
                WHITE
            }
        }
        _ => WHITE,
    };
    out.push(text(at(WIDTH - 1 - time.len()), 1, time, time_color));

    // Row 2: roles, then which chase.
    // Once the match is over the roles may already have swapped.
    if !matches!(g.phase, Phase::Over { .. }) {
        let roles = format!("{} CHASES {}", name(chaser), name(evader));
        out.push(text(at(1), 2, roles, colors[usize::from(chaser)]));
    }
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
        Phase::Over { winner, .. } => Some((
            format!(
                " {} WINS {}-{} ",
                name(winner),
                g.score[usize::from(winner)],
                g.score[usize::from(1 - winner)]
            ),
            colors[usize::from(winner)],
        )),
        Phase::Chase(_) if s.near_flash > 0 => {
            Some((String::from(" NEAR MISS! "), colors[usize::from(evader)]))
        }
        Phase::Chase(_) => None,
    };
    let series = format!("{}-{}", g.wins[0], g.wins[1]);
    let mut centred = |row: i32, m: String, color| {
        let col = (cols as i32 - m.chars().count() as i32) / 2;
        out.push(text(col, row, m, color));
    };
    if rules.best_of > 1 {
        centred(3, format!(" BEST OF {}: {series} ", rules.best_of), WHITE);
    }
    if g.streak >= 2 && !matches!(g.phase, Phase::Over { .. }) {
        let m = format!(" {} SURVIVED {} IN A ROW ", name(evader), g.streak);
        centred(4, m, colors[usize::from(evader)]);
    }
    if let Some((m, color)) = message {
        centred(5, m, color);
    }
    if let Phase::Over { winner, wait } = g.phase {
        let prompt = match (rules.best_of > 1, g.series_over(rules)) {
            (true, true) => " JUMP: NEW SERIES ",
            (true, false) => " JUMP: NEXT MATCH ",
            (false, _) => " JUMP: REMATCH ",
        };
        if rules.best_of > 1 && g.series_over(rules) {
            let m = format!(" {} WINS THE SERIES ", name(winner));
            centred(6, m, colors[usize::from(winner)]);
        }
        let line = |label: &str, a: String, b: String| format!(" {label:<16}{a:>8}{b:>8} ");
        let [a, b] = &g.stats;
        let tag = |t: Option<u16>| t.map_or(String::from("-"), clock);
        for (i, m) in [
            line("", String::from("P1"), String::from("P2")),
            line(
                "LONGEST EVASION",
                clock(a.longest_evasion),
                clock(b.longest_evasion),
            ),
            line("FASTEST TAG", tag(a.fastest_tag), tag(b.fastest_tag)),
            line(
                "NEAR MISSES",
                a.near_misses.to_string(),
                b.near_misses.to_string(),
            ),
            line("MOVES", a.moves.to_string(), b.moves.to_string()),
        ]
        .into_iter()
        .enumerate()
        {
            centred(7 + i as i32, m, WHITE);
        }
        if wait == 0 {
            // At the bottom: the runner cam plays in the middle.
            centred(-3, String::from(prompt), WHITE);
        }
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

        // Last seconds, a streak and a near miss.
        s.game.phase = Phase::Chase(60 * 60 - 200);
        s.game.streak = 3;
        s.near_flash = 10;
        let texts = hud(s, Some(&Rules::MATCH), 160, COLORS);
        assert!(texts.iter().any(|t| t.text == "0:03.3" && t.color == RED));
        let h = all(&texts);
        assert!(h.contains("P1 SURVIVED 3 IN A ROW") && h.contains("NEAR MISS!"));

        s.game.phase = Phase::Ready(70);
        s.game.last = Some(End::Tagged);
        let h = all(&hud(s, Some(&Rules::MATCH), 160, COLORS));
        assert!(h.contains("TAGGED!  READY 2"), "{h}");

        s.game.sudden_death = Some([None; 2]);
        s.game.phase = Phase::Over { winner: 0, wait: 0 };
        s.game.stats[0].fastest_tag = Some(150);
        let h = all(&hud(s, Some(&Rules::MATCH), 160, COLORS));
        assert!(
            h.contains("SUDDEN DEATH") && h.contains("P1 WINS 3-2"),
            "{h}"
        );
        assert!(!h.contains("CHASES"), "{h}");
        for want in ["FASTEST TAG       0:02.5       -", "JUMP: REMATCH"] {
            assert!(h.contains(want), "{want:?} missing from {h}");
        }

        // In a series: its score, and what jump does next.
        let rules = Rules::series(3);
        s.game.wins = [1, 1];
        let h = all(&hud(s, Some(&rules), 160, COLORS));
        assert!(h.contains("BEST OF 3: 1-1") && h.contains("NEXT MATCH"));
        s.game.wins = [2, 1];
        let h = all(&hud(s, Some(&rules), 160, COLORS));
        assert!(h.contains("P1 WINS THE SERIES") && h.contains("NEW SERIES"));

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
