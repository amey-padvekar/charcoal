//! The level ladder: arenas in order of their CPU's difficulty, each unlocked
//! by beating the one before. A few ship with the game; the player's own are
//! arena RON files in the `levels` folder of the game's data directory.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use crate::arena::Arena;
use crate::cpu::Difficulty;

const BUILT_IN: [(&str, &str); 3] = [
    (
        "built-in/yard",
        include_str!("../assets/arenas/ladder/1-yard.ron"),
    ),
    (
        "built-in/pillars",
        include_str!("../assets/arenas/ladder/2-pillars.ron"),
    ),
    (
        "built-in/walls",
        include_str!("../assets/arenas/ladder/3-walls.ron"),
    ),
];

/// The longest level name shown, in characters.
const NAME_LEN: usize = 16;

pub struct Level {
    /// What the profile remembers a beaten level by: the file name without
    /// `.ron`, or `built-in/...`, which no file name can be.
    pub id: String,
    pub arena: Arena,
}

impl Level {
    fn built_in(&self) -> bool {
        self.id.starts_with("built-in/")
    }
}

/// A level on the ladder screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// In characters the glyph atlas has.
    pub name: String,
    pub difficulty: Difficulty,
    pub beaten: bool,
    pub locked: bool,
}

/// Every level in ladder order: easy to hard, and within a difficulty the
/// built-in ones first, then the player's by file name.
pub fn ladder(dir: Option<&Path>) -> Vec<Level> {
    let mut levels: Vec<Level> = BUILT_IN
        .iter()
        .map(|(id, text)| Level {
            id: (*id).into(),
            arena: Arena::from_ron(text).expect("tested"),
        })
        .collect();
    if let Some(dir) = dir {
        match own(dir) {
            Ok(own) => levels.extend(own),
            Err(e) => tracing::warn!("own levels not loaded: {}: {e}", dir.display()),
        }
    }
    sort(&mut levels);
    levels
}

fn sort(levels: &mut [Level]) {
    let key = |l: &Level| (l.arena.cpu, !l.built_in());
    // The built-in ones keep their order.
    levels.sort_by(|a, b| {
        key(a).cmp(&key(b)).then_with(|| {
            if a.built_in() {
                std::cmp::Ordering::Equal
            } else {
                a.id.cmp(&b.id)
            }
        })
    });
}

/// Puts a saved level on the ladder, in place of its old version.
pub fn put(levels: &mut Vec<Level>, level: Level) {
    levels.retain(|l| l.id != level.id);
    levels.push(level);
    sort(levels);
}

/// The player's own levels: their places on the ladder.
pub fn own_places(levels: &[Level]) -> Vec<usize> {
    (0..levels.len())
        .filter(|&i| !levels[i].built_in())
        .collect()
}

/// Writes a level to its file, or without an `id` to a new `level-N.ron`,
/// which also names it. Goes through a temporary file, so a crash cannot
/// leave half a level. Blocks: not for the frame loop.
pub fn save(dir: &Path, id: Option<String>, mut arena: Arena) -> io::Result<Level> {
    fs::create_dir_all(dir)?;
    let file = |id: &str| dir.join(format!("{id}.ron"));
    let id = id.unwrap_or_else(|| {
        let n = (1..)
            .find(|n| !file(&format!("level-{n}")).exists())
            .expect("some number is free");
        arena.name = format!("Level {n}");
        format!("level-{n}")
    });
    let text = ron::ser::to_string_pretty(&arena, ron::ser::PrettyConfig::default())
        .map_err(io::Error::other)?;
    let tmp = dir.join(format!("{id}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file(&id))?;
    Ok(Level { id, arena })
}

/// A level's name in characters the glyph atlas has.
pub fn shown_name(arena: &Arena) -> String {
    let shown = |c: char| c == ' ' || c.is_ascii_graphic();
    let name = arena.name.chars().take(NAME_LEN);
    name.map(|c| if shown(c) { c } else { '?' })
        .collect::<String>()
        .to_uppercase()
}

/// The player's levels in `dir`, by file name. One that does not load is
/// left out with a warning.
fn own(dir: &Path) -> io::Result<Vec<Level>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut paths = entries
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "ron"));
    paths.sort();
    let load = |path: &Path| -> Result<Level, String> {
        let id = path.file_stem().and_then(|s| s.to_str());
        let id = id.ok_or("the file name is not Unicode")?.to_owned();
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let arena = Arena::from_ron(&text).map_err(|e| e.to_string())?;
        // The colliders have to build too, before anybody picks the level.
        arena.world().map_err(|e| e.to_string())?;
        Ok(Level { id, arena })
    };
    Ok(paths
        .iter()
        .filter_map(|path| match load(path) {
            Ok(level) => Some(level),
            Err(e) => {
                tracing::warn!("level left out: {}: {e}", path.display());
                None
            }
        })
        .collect())
}

/// The ladder screen's rows. A level is open if it is the first, or if it or
/// the one before it is beaten.
pub fn rows(levels: &[Level], beaten: &[String]) -> Vec<Row> {
    let mut before = true;
    levels
        .iter()
        .map(|l| {
            let done = beaten.contains(&l.id);
            let locked = !before && !done;
            before = done;
            Row {
                name: shown_name(&l.arena),
                difficulty: l.arena.cpu,
                beaten: done,
                locked,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::Cpu;
    use crate::nav::Nav;
    use crate::rules::{Phase, Rules};
    use crate::runner::{TUNING, Tuning};
    use crate::{ChaseSim, Simulation};
    use charcoal_math::Vec3;

    #[test]
    fn each_beaten_level_unlocks_the_next() {
        let levels = ladder(None);
        let locked = |beaten: &[&str]| -> Vec<bool> {
            let beaten: Vec<String> = beaten.iter().map(|s| (*s).into()).collect();
            rows(&levels, &beaten).iter().map(|r| r.locked).collect()
        };
        assert_eq!(locked(&[]), [false, true, true]);
        assert_eq!(locked(&["built-in/yard"]), [false, false, true]);
        assert_eq!(locked(&["built-in/pillars"]), [false, false, false]);
    }

    #[test]
    fn saved_levels_get_a_file_and_a_place() {
        let dir = std::env::temp_dir().join(format!("charcoal-save-{}", std::process::id()));
        let mut arena = crate::editor::blank();
        let first = save(&dir, None, arena.clone()).unwrap();
        assert_eq!(
            (first.id.as_str(), first.arena.name.as_str()),
            ("level-1", "Level 1")
        );
        // A new one never takes a file that is there, readable or not.
        fs::write(dir.join("level-2.ron"), "broken").unwrap();
        assert_eq!(save(&dir, None, arena.clone()).unwrap().id, "level-3");
        // Saving again replaces the file and keeps the name.
        arena = first.arena.clone();
        arena.cpu = Difficulty::Hard;
        let again = save(&dir, Some("level-1".into()), arena).unwrap();

        let mut levels = ladder(None);
        put(&mut levels, first);
        assert_eq!(own_places(&levels), [1]);
        put(&mut levels, again);
        assert_eq!(own_places(&levels), [3]);
        let read = ladder(Some(&dir));
        fs::remove_dir_all(&dir).unwrap();
        let ids: Vec<&str> = read.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "built-in/yard",
                "level-3",
                "built-in/pillars",
                "built-in/walls",
                "level-1"
            ]
        );
        assert_eq!(read[4].arena, levels[3].arena);
    }

    #[test]
    fn own_levels_join_the_ladder_and_bad_files_do_not() {
        let dir = std::env::temp_dir().join(format!("charcoal-levels-{}", std::process::id()));
        assert_eq!(ladder(Some(&dir)).len(), 3, "no folder yet");
        fs::create_dir_all(&dir).unwrap();
        let good = BUILT_IN[0].1.replace("The Yard", "Mine é");
        fs::write(
            dir.join("mine.ron"),
            good.replace("cpu: Easy", "cpu: Normal"),
        )
        .unwrap();
        fs::write(dir.join("broken.ron"), "(").unwrap();
        fs::write(
            dir.join("huge.ron"),
            good.replace("floor_half: 9.5", "floor_half: 1e9"),
        )
        .unwrap();
        fs::write(
            dir.join("flat.ron"),
            good.replace("half: (0.2,", "half: (0.0,"),
        )
        .unwrap();
        fs::write(dir.join("notes.txt"), "not a level").unwrap();
        let levels = ladder(Some(&dir));
        fs::remove_dir_all(&dir).unwrap();
        let ids: Vec<&str> = levels.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "built-in/yard",
                "built-in/pillars",
                "mine",
                "built-in/walls"
            ]
        );
        assert_eq!(rows(&levels, &[])[2].name, "MINE ?");
    }

    // One test per level, so they run side by side.
    #[test]
    fn the_yard_can_be_played_out() {
        play_out(0);
    }

    #[test]
    fn pillars_can_be_played_out() {
        play_out(1);
    }

    #[test]
    fn the_walls_can_be_played_out() {
        play_out(2);
    }

    /// CPUs finish matches on built-in level `i`, with tags in them.
    fn play_out(i: usize) {
        let level = &ladder(None)[i];
        let arena = &level.arena;
        let world = arena.world().unwrap();
        for s in &arena.spawns {
            let above = Vec3::new(s[0], 10.0, s[2]);
            let hit = world.cast_ray(above, Vec3::NEG_Y, 20.0).unwrap();
            assert!((10.0 - hit.distance).abs() < 1e-4, "{}: {s:?}", level.id);
        }
        let tuning = Tuning::from_ron(TUNING).unwrap();
        let mut tags = 0;
        for seed in 0..2 {
            let mut sim = ChaseSim::new_match(arena, tuning.clone(), seed, Rules::QUICK).unwrap();
            let mut cpus = [0, 1].map(|i| {
                let nav = Nav::new(arena).unwrap();
                Cpu::new(nav, Difficulty::Hard, seed * 2 + i)
            });
            for _ in 0..20 * 60 * 60 {
                if matches!(sim.state.game.phase, Phase::Over { .. }) {
                    break;
                }
                let [a, b] = &mut cpus;
                let inputs = [a.input(&sim.state, 0), b.input(&sim.state, 1)];
                let before = sim.state.game;
                sim.step(&inputs);
                tags += u32::from(
                    sim.state.game.played > before.played
                        && sim.state.game.last == Some(crate::rules::End::Tagged),
                );
            }
            assert!(
                matches!(sim.state.game.phase, Phase::Over { .. }),
                "{}: seed {seed} never ends",
                level.id
            );
        }
        assert!(tags > 0, "{}: nobody is ever tagged", level.id);
    }
}
