//! The local profile: each couch player's wins and records, kept between
//! sessions in a versioned RON file. Computed from match state, outside the sim.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::rules::{Match, Phase, Rules};

const VERSION: u32 = 1;

/// One side of the couch: player 1 or player 2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Matches won, those inside a series included.
    pub matches: u32,
    pub series: u32,
    /// Quickest tag, in ticks.
    pub fastest_tag: Option<u16>,
    /// Most chases survived in a row within a match.
    pub best_streak: u8,
    /// Most near misses in one match.
    pub near_misses: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    version: u32,
    pub players: [Record; 2],
    /// Ids of the ladder levels player 1 has beaten (`levels::Level::id`).
    #[serde(default)]
    pub beaten: Vec<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            version: VERSION,
            players: [Record::default(); 2],
            beaten: Vec::new(),
        }
    }
}

impl Profile {
    fn from_ron(text: &str) -> Result<Self, String> {
        let p: Profile = ron::from_str(text).map_err(|e| e.to_string())?;
        if p.version != VERSION {
            return Err(format!("version {} is not {VERSION}", p.version));
        }
        Ok(p)
    }

    /// Marks a ladder level beaten. Returns whether that is new.
    pub fn beat(&mut self, level: &str) -> bool {
        let new = !self.beaten.iter().any(|b| b == level);
        if new {
            self.beaten.push(level.into());
        }
        new
    }

    /// Takes in one tick of a match. Records count when a chase ends, wins
    /// when the match does. Returns whether anything changed.
    pub fn record(&mut self, before: &Match, now: &Match, rules: &Rules) -> bool {
        if now.played <= before.played {
            return false;
        }
        let old = self.clone();
        for (p, stats) in self.players.iter_mut().zip(&now.stats) {
            p.fastest_tag = [p.fastest_tag, stats.fastest_tag]
                .into_iter()
                .flatten()
                .min();
            p.near_misses = p.near_misses.max(stats.near_misses);
        }
        // Whoever has a streak was the evader and stays it.
        let evader = &mut self.players[usize::from(now.evader())];
        evader.best_streak = evader.best_streak.max(now.streak);
        if let Phase::Over { winner, .. } = now.phase {
            let p = &mut self.players[usize::from(winner)];
            p.matches += 1;
            p.series += u32::from(rules.best_of > 1 && now.series_over(rules));
        }
        *self != old
    }
}

/// Reads the profile at `path`; none yet is an empty one. A file that does
/// not parse is moved aside, never overwritten.
///
/// # Errors
/// If the file exists but cannot be read or moved: do not save over it then.
pub fn load(path: &Path) -> io::Result<Profile> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Profile::default()),
        Err(e) => return Err(e),
    };
    match Profile::from_ron(&String::from_utf8_lossy(&bytes)) {
        Ok(p) => Ok(p),
        Err(e) => {
            // Never replaces an earlier one set aside.
            let aside = (1..)
                .map(|i| path.with_extension(format!("bad{i}")))
                .find(|p| !p.exists())
                .expect("some number is free");
            fs::rename(path, &aside)?;
            tracing::warn!("profile not readable ({e}); kept as {}", aside.display());
            Ok(Profile::default())
        }
    }
}

/// Writes to a temporary file first, so a crash cannot leave half a profile.
fn save(path: &Path, profile: &Profile) -> io::Result<()> {
    let text = ron::ser::to_string_pretty(profile, ron::ser::PrettyConfig::default())
        .map_err(io::Error::other)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// Saves each profile sent, on its own thread: the frame loop never waits.
pub fn saver(path: PathBuf) -> Sender<Profile> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for profile in rx {
            if let Err(e) = save(&path, &profile) {
                tracing::warn!("profile not saved: {e}");
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::End;

    #[test]
    fn records_and_wins_come_from_the_match() {
        let rules = Rules {
            chases: 2,
            chase_ticks: 10,
            ready_ticks: 1,
            best_of: 3,
        };
        let mut p = Profile::default();
        let mut m = Match::new(0, &rules);
        for wins in 1..=2 {
            // Player 1 tags player 2, then survives as evader.
            let before = m;
            m.phase = Phase::Chase(7);
            m.stats[1].near_misses = 3;
            m.end(End::Tagged, &rules);
            // The second match only equals the records.
            assert_eq!(p.record(&before, &m, &rules), wins == 1);
            assert!(!p.record(&m, &m, &rules), "only once");
            let before = m;
            m.phase = Phase::Chase(10);
            m.end(End::Survived, &rules);
            assert!(p.record(&before, &m, &rules));
            assert_eq!(p.players[0].matches, wins);
            assert_eq!(p.players[0].series, u32::from(wins == 2));
            let before = m;
            m = m.next(0, &rules);
            assert!(!p.record(&before, &m, &rules), "a rematch is no result");
        }
        assert!(p.players[0].fastest_tag.is_some());
        assert_eq!(p.players[0].best_streak, 1);
        assert_eq!(p.players[1].near_misses, 3);
        assert_eq!((p.players[1].matches, p.players[1].fastest_tag), (0, None));
    }

    #[test]
    fn saves_loads_and_keeps_broken_files() {
        let dir = std::env::temp_dir().join(format!("charcoal-profile-{}", std::process::id()));
        let path = dir.join("nested/profile.ron");
        assert_eq!(load(&path).unwrap(), Profile::default());

        let mut p = Profile::default();
        p.players[1].matches = 4;
        p.players[0].fastest_tag = Some(150);
        assert!(p.beat("built-in/yard") && !p.beat("built-in/yard"));
        save(&path, &p).unwrap();
        save(&path, &p).unwrap(); // replaces the old file on Windows too
        assert_eq!(load(&path).unwrap(), p);

        // A profile from before the ladder still loads.
        let record = "(matches:4,series:0,fastest_tag:None,best_streak:0,near_misses:0)";
        let old = format!("(version:1,players:({record},{record}))");
        assert_eq!(Profile::from_ron(&old).unwrap().players[1].matches, 4);

        // A broken file and one from another version are both kept.
        for (i, text) in ["half a pro", "(version: 99, players: [])"]
            .iter()
            .enumerate()
        {
            fs::write(&path, text).unwrap();
            assert_eq!(load(&path).unwrap(), Profile::default());
            let kept = path.with_extension(format!("bad{}", i + 1));
            assert_eq!(fs::read_to_string(kept).unwrap(), *text);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
