//! Chase rules (M4): timer, roles, scoring, out of bounds, the match and
//! sudden death (ARCHITECTURE.md §1.4). Game code, not engine code.
//!
//! - A chase lasts `chase_ticks` (60 s): one chaser against one evader.
//! - The evader scores 1 by surviving it. A hand tag or leaving the arena
//!   loses the chase. The chase's winner evades in the next one, so a tag
//!   swaps the roles.
//! - A match is `chases` chases (16). A tie goes to sudden death: each side
//!   evades once and the longer evasion wins; equal evasions go again.
//!
//! Assumption, not in the spec: a chaser who leaves the arena hands the
//! evader the chase and its point, as if the evader had survived.

/// Match settings. Static, like tuning: not rollback state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    pub chases: u8,
    pub chase_ticks: u16,
    /// Frozen at the spawns before each chase.
    pub ready_ticks: u16,
    /// Matches in the series; the first to win more than half takes it. 1
    /// for a single match.
    pub best_of: u8,
}

impl Rules {
    /// 16 chases of 60 s, 2 s to get ready, at 60 ticks a second.
    pub const MATCH: Rules = Rules {
        chases: 16,
        chase_ticks: 60 * 60,
        ready_ticks: 2 * 60,
        best_of: 1,
    };
    /// 6 chases: the quick couch match.
    pub const QUICK: Rules = Rules {
        chases: 6,
        ..Rules::MATCH
    };

    /// A series of quick matches.
    pub const fn series(best_of: u8) -> Rules {
        Rules {
            best_of,
            ..Rules::QUICK
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Runners wait at the spawns; ticks left.
    Ready(u16),
    /// Chase under way; ticks elapsed.
    Chase(u16),
    /// The match is decided. A rematch can start once `wait` ticks are up.
    Over { winner: u8, wait: u8 },
}

/// How long a finished match ignores the rematch button, so a jump mashed
/// in the last chase does not skip the summary.
pub const REMATCH_WAIT: u8 = 60;

/// One runner's numbers for the post-match summary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Ticks lasted in its best chase as evader.
    pub longest_evasion: u16,
    /// Ticks taken by its quickest tag as chaser.
    pub fastest_tag: Option<u16>,
    /// Hands it slipped as evader.
    pub near_misses: u16,
    /// Parkour moves and actions started.
    pub moves: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Survived,
    Tagged,
    ChaserOut,
    EvaderOut,
}

/// The match in progress: rollback state, part of `SimState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub phase: Phase,
    /// Which runner chases (0 or 1); the other evades.
    pub chaser: u8,
    /// Chases finished, sudden death included.
    pub played: u8,
    pub score: [u8; 2],
    /// In sudden death: each runner's evasion, in ticks, once it has evaded.
    pub sudden_death: Option<[Option<u16>; 2]>,
    /// How the last chase ended, for the HUD and logs.
    pub last: Option<End>,
    /// Chases the current evader has won in a row (not in sudden death).
    pub streak: u8,
    pub stats: [Stats; 2],
    /// Matches won in the series, this one included once it is over.
    pub wins: [u8; 2],
}

impl Match {
    pub fn new(chaser: u8, rules: &Rules) -> Self {
        Match {
            phase: Phase::Ready(rules.ready_ticks),
            chaser,
            played: 0,
            score: [0; 2],
            sudden_death: None,
            last: None,
            streak: 0,
            stats: [Stats::default(); 2],
            wins: [0; 2],
        }
    }

    /// The match after this one: same series, or a new one if it is decided.
    pub fn next(&self, chaser: u8, rules: &Rules) -> Self {
        let wins = if self.series_over(rules) {
            [0; 2]
        } else {
            self.wins
        };
        Match {
            wins,
            ..Match::new(chaser, rules)
        }
    }

    pub fn series_over(&self, rules: &Rules) -> bool {
        self.wins.iter().any(|w| w * 2 > rules.best_of)
    }

    fn win(&mut self, winner: u8) {
        self.wins[usize::from(winner)] += 1;
        self.phase = Phase::Over {
            winner,
            wait: REMATCH_WAIT,
        };
    }

    pub fn evader(&self) -> u8 {
        1 - self.chaser
    }

    /// Advances the clock by one tick. Returns true when a new chase is
    /// starting from the spawns (the caller resets the runners).
    pub fn tick(&mut self, rules: &Rules) -> bool {
        match self.phase {
            Phase::Ready(left) if left > 1 => self.phase = Phase::Ready(left - 1),
            Phase::Ready(_) => self.phase = Phase::Chase(0),
            Phase::Chase(t) if t + 1 >= rules.chase_ticks => self.end(End::Survived, rules),
            Phase::Chase(t) => self.phase = Phase::Chase(t + 1),
            Phase::Over { winner, wait } => {
                self.phase = Phase::Over {
                    winner,
                    wait: wait.saturating_sub(1),
                }
            }
        }
        matches!(self.phase, Phase::Ready(left) if left == rules.ready_ticks)
    }

    /// Ends the chase under way.
    pub fn end(&mut self, how: End, rules: &Rules) {
        let Phase::Chase(t) = self.phase else {
            return;
        };
        let evaded = match how {
            End::Survived => rules.chase_ticks,
            _ => t + 1,
        };
        let evader_won = matches!(how, End::Survived | End::ChaserOut);
        let evader = usize::from(self.evader());
        self.last = Some(how);
        // Sudden death can tie for hours if both players are away.
        self.played = self.played.saturating_add(1);
        let best = &mut self.stats[evader].longest_evasion;
        *best = evaded.max(*best);
        if how == End::Tagged {
            let fastest = &mut self.stats[1 - evader].fastest_tag;
            *fastest = Some(fastest.map_or(evaded, |f| f.min(evaded)));
        }

        if let Some(mut sd) = self.sudden_death {
            sd[evader] = Some(evaded);
            self.sudden_death = Some(sd);
            match sd {
                [Some(a), Some(b)] if a != b => {
                    self.win(u8::from(b > a));
                    return;
                }
                // Equal: both evade once more, in the same order.
                [Some(_), Some(_)] => self.sudden_death = Some([None; 2]),
                _ => {}
            }
            // Each side evades in turn, whoever won.
            self.chaser = 1 - self.chaser;
        } else {
            if evader_won {
                self.score[evader] += 1;
                self.streak += 1;
            } else {
                self.streak = 0;
                self.chaser = 1 - self.chaser;
            }
            if self.played >= rules.chases {
                if self.score[0] != self.score[1] {
                    self.win(u8::from(self.score[1] > self.score[0]));
                    return;
                }
                self.sudden_death = Some([None; 2]);
                self.streak = 0;
            }
        }
        self.phase = Phase::Ready(rules.ready_ticks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Rules = Rules {
        chases: 4,
        chase_ticks: 10,
        ready_ticks: 3,
        best_of: 1,
    };

    /// Runs the ready wait and `t` chase ticks; then ends the chase `how`
    /// (None lets the timer run out).
    fn play(m: &mut Match, t: u16, how: Option<End>) {
        let mut starts = 0;
        while matches!(m.phase, Phase::Ready(_)) {
            m.tick(&SHORT);
        }
        for _ in 0..t {
            if m.tick(&SHORT) {
                starts += 1;
            }
        }
        if let Some(how) = how {
            m.end(how, &SHORT);
        }
        assert!(starts <= 1);
    }

    #[test]
    fn survival_scores_and_a_tag_swaps_roles() {
        let mut m = Match::new(0, &SHORT);
        assert_eq!(m.evader(), 1);
        // Runner 1 survives the full chase: scores, stays evader.
        play(&mut m, SHORT.chase_ticks, None);
        assert_eq!(
            (m.score, m.chaser, m.last),
            ([0, 1], 0, Some(End::Survived))
        );
        assert_eq!(m.phase, Phase::Ready(SHORT.ready_ticks));
        // Runner 0 tags it: no point, roles swap.
        play(&mut m, 4, Some(End::Tagged));
        assert_eq!((m.score, m.chaser), ([0, 1], 1));
        // Evader (0) leaves the arena: loses, roles swap back.
        play(&mut m, 2, Some(End::EvaderOut));
        assert_eq!((m.score, m.chaser), ([0, 1], 0));
        // Chaser (0) leaves the arena: evader 1 gets the chase and the point.
        play(&mut m, 2, Some(End::ChaserOut));
        assert_eq!((m.score, m.played), ([0, 2], 4));
        assert!(matches!(m.phase, Phase::Over { winner: 1, .. }));
        // A decided match ignores everything after.
        m.tick(&SHORT);
        m.end(End::Tagged, &SHORT);
        assert_eq!((m.score, m.played), ([0, 2], 4));
    }

    #[test]
    fn a_series_carries_wins_until_it_is_decided() {
        let rules = Rules {
            best_of: 3,
            ..SHORT
        };
        let mut m = Match::new(0, &rules);
        for wins in 1..=2 {
            // Runner 1 survives everything.
            for _ in 0..rules.chases {
                play(&mut m, SHORT.chase_ticks, None);
            }
            assert_eq!(m.wins, [0, wins]);
            assert_eq!(m.series_over(&rules), wins == 2);
            if wins == 1 {
                m = m.next(0, &rules);
                assert_eq!((m.score, m.wins), ([0, 0], [0, 1]));
            }
        }
        assert_eq!(m.next(1, &rules).wins, [0, 0], "a new series");
    }

    #[test]
    fn streak_and_stats() {
        let mut m = Match::new(0, &SHORT);
        play(&mut m, SHORT.chase_ticks, None);
        play(&mut m, SHORT.chase_ticks, None);
        assert_eq!(m.streak, 2);
        play(&mut m, 6, Some(End::Tagged)); // 0 tags 1 and evades
        assert_eq!(m.streak, 0);
        play(&mut m, 3, Some(End::EvaderOut));
        // Going out is no tag.
        assert_eq!(m.stats[0].fastest_tag, Some(7));
        assert_eq!(m.stats[1].fastest_tag, None);
        assert_eq!(m.stats[0].longest_evasion, 4);
        assert_eq!(m.stats[1].longest_evasion, SHORT.chase_ticks);
    }

    #[test]
    fn ready_wait_then_chase_timer() {
        let mut m = Match::new(1, &SHORT);
        assert!(!m.tick(&SHORT) && !m.tick(&SHORT));
        assert!(!m.tick(&SHORT));
        assert_eq!(m.phase, Phase::Chase(0));
        for _ in 0..SHORT.chase_ticks - 1 {
            m.tick(&SHORT);
        }
        assert!(matches!(m.phase, Phase::Chase(_)));
        // The last tick of the chase ends it and starts the next ready wait.
        assert!(m.tick(&SHORT));
        assert_eq!(m.score, [1, 0]);
    }

    #[test]
    fn tie_goes_to_sudden_death_and_the_longer_evasion_wins() {
        let mut m = Match::new(0, &SHORT);
        // 2-2 after four chases: each evader survives once, each chaser tags once.
        play(&mut m, SHORT.chase_ticks, None); // 1 scores
        play(&mut m, 3, Some(End::Tagged)); // 0 tags 1, 0 evades next
        play(&mut m, SHORT.chase_ticks, None); // 0 scores
        play(&mut m, SHORT.chase_ticks, None); // 0 scores
        assert_eq!(m.score, [2, 1]);
        let mut m = Match::new(0, &SHORT);
        play(&mut m, SHORT.chase_ticks, None); // 1 scores, 1 evades again
        play(&mut m, SHORT.chase_ticks, None); // 1 scores
        play(&mut m, 5, Some(End::Tagged)); // 0 tags, 0 evades
        play(&mut m, SHORT.chase_ticks, None); // 0 scores... 1-2
        assert_eq!(m.score, [1, 2]);
        assert!(matches!(m.phase, Phase::Over { winner: 1, .. }));

        // A tie.
        let mut m = Match::new(0, &SHORT);
        play(&mut m, SHORT.chase_ticks, None); // [0,1]
        play(&mut m, 4, Some(End::Tagged)); // 0 evades
        play(&mut m, SHORT.chase_ticks, None); // [1,1]
        play(&mut m, 6, Some(End::Tagged)); // 1 evades
        assert_eq!((m.score, m.played), ([1, 1], 4));
        assert_eq!(m.sudden_death, Some([None; 2]));
        // Sudden death: 1 evades 7 ticks, then 0 evades 7: equal, go again.
        play(&mut m, 6, Some(End::Tagged));
        assert_eq!((m.chaser, m.sudden_death), (1, Some([None, Some(7)])));
        play(&mut m, 6, Some(End::Tagged));
        assert_eq!(m.sudden_death, Some([None; 2]));
        assert_eq!(m.chaser, 0, "same order again: 1 evades first");
        // Again: 1 survives the full chase, 0 is caught after 3 ticks: 1 wins.
        play(&mut m, SHORT.chase_ticks, None);
        assert_eq!(m.score, [1, 1], "sudden death awards no points");
        play(&mut m, 2, Some(End::Tagged));
        assert!(matches!(m.phase, Phase::Over { winner: 1, .. }));
        assert_eq!(m.played, 8);
    }
}
