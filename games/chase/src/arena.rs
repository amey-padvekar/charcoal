//! Arena definition, loaded from RON (ARCHITECTURE.md M2).
//!
//! An arena is a floor, a square bounds region (leaving it loses the chase)
//! and static box and ramp obstacles. Y is up; the floor top is at y = 0.

use charcoal_math::{Quat, Vec3};
use charcoal_physics::{PhysicsError, StaticCollider, StaticShape, StaticWorld};
use serde::{Deserialize, Serialize};

use crate::cpu::Difficulty;

pub const FORMAT_VERSION: u32 = 1;
/// The largest floor half side: the CPU's map grows with its square.
const MAX_FLOOR_HALF: f32 = 50.0;

/// Floor slab thickness below y = 0.
pub const FLOOR_DEPTH: f32 = 0.5;

/// The arena the game ships with today.
pub const GREYBOX: &str = include_str!("../assets/arenas/greybox.ron");
/// The M3 training course: one station per parkour move.
pub const TRAINING: &str = include_str!("../assets/arenas/training.ron");

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Box with these half extents, centred on `at`.
    Box { half: [f32; 3] },
    /// Wedge with these half extents, centred on `at`; the slope rises
    /// from the bottom of the -Z face to the top of the +Z face.
    Ramp { half: [f32; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Obstacle {
    pub shape: Shape,
    pub at: [f32; 3],
    /// Rotation about +Y, in degrees.
    #[serde(default)]
    pub yaw_deg: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arena {
    pub version: u32,
    pub name: String,
    /// Half the side of the square play area, centred on the origin.
    pub bounds_half: f32,
    /// Floor half side; at least `bounds_half`, so the floor shows past the edge.
    pub floor_half: f32,
    pub spawns: Vec<[f32; 3]>,
    /// Starting camera view, `0..4`: 45 degrees plus 90 per step (ADR-0002).
    #[serde(default)]
    pub view: u8,
    /// The CPU to beat here, which also places the level on the ladder.
    #[serde(default)]
    pub cpu: Difficulty,
    pub obstacles: Vec<Obstacle>,
}

#[derive(Debug, thiserror::Error)]
pub enum ArenaError {
    #[error("arena RON: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("arena format version {0} is not supported (expected {FORMAT_VERSION})")]
    Version(u32),
    #[error("arena: {0}")]
    Invalid(String),
    #[error("arena collider: {0}")]
    Physics(#[from] PhysicsError),
}

impl Arena {
    pub fn from_ron(text: &str) -> Result<Self, ArenaError> {
        let arena: Arena = ron::from_str(text)?;
        if arena.version != FORMAT_VERSION {
            return Err(ArenaError::Version(arena.version));
        }
        let finite = |v: &[f32]| v.iter().all(|x| x.is_finite());
        if !(arena.bounds_half > 0.0 && arena.floor_half >= arena.bounds_half) {
            return Err(ArenaError::Invalid(
                "need 0 < bounds_half <= floor_half".into(),
            ));
        }
        if arena.floor_half > MAX_FLOOR_HALF {
            return Err(ArenaError::Invalid(format!(
                "floor_half is more than {MAX_FLOOR_HALF}"
            )));
        }
        if arena.view >= 4 {
            return Err(ArenaError::Invalid(format!(
                "view {} is not one of 0..4",
                arena.view
            )));
        }
        if arena.spawns.len() < 2 {
            return Err(ArenaError::Invalid("need at least 2 spawns".into()));
        }
        for (i, s) in arena.spawns.iter().enumerate() {
            if !finite(s) || s[0].abs() > arena.bounds_half || s[2].abs() > arena.bounds_half {
                return Err(ArenaError::Invalid(format!("spawn {i} is outside bounds")));
            }
        }
        for (i, o) in arena.obstacles.iter().enumerate() {
            let (Shape::Box { half } | Shape::Ramp { half }) = o.shape;
            if !finite(&half) || !finite(&o.at) || !o.yaw_deg.is_finite() {
                return Err(ArenaError::Invalid(format!(
                    "obstacle {i} has a non-finite value"
                )));
            }
            if half.iter().any(|h| *h <= 0.0) {
                return Err(ArenaError::Invalid(format!("obstacle {i} has no size")));
            }
        }
        Ok(arena)
    }

    /// The floor followed by every obstacle, in file order.
    pub fn colliders(&self) -> Vec<StaticCollider> {
        let floor = StaticCollider {
            shape: StaticShape::Box {
                half_extents: Vec3::new(self.floor_half, FLOOR_DEPTH / 2.0, self.floor_half),
            },
            position: Vec3::new(0.0, -FLOOR_DEPTH / 2.0, 0.0),
            rotation: Quat::IDENTITY,
        };
        std::iter::once(floor)
            .chain(self.obstacles.iter().map(Obstacle::collider))
            .collect()
    }

    pub fn world(&self) -> Result<StaticWorld, ArenaError> {
        Ok(StaticWorld::new(self.colliders())?)
    }

    /// True while a point's ground position is inside the play area.
    pub fn in_bounds(&self, p: Vec3) -> bool {
        p.x.abs() <= self.bounds_half && p.z.abs() <= self.bounds_half
    }
}

impl Obstacle {
    pub fn half(&self) -> [f32; 3] {
        let (Shape::Box { half } | Shape::Ramp { half }) = self.shape;
        half
    }

    pub fn top(&self) -> f32 {
        self.at[1] + self.half()[1]
    }

    pub fn bottom(&self) -> f32 {
        self.at[1] - self.half()[1]
    }

    /// Half extents along x and z of the ground it takes up, as turned.
    pub fn reach(&self) -> [f32; 2] {
        let [x, _, z] = self.half();
        let (s, c) = self.yaw_deg.to_radians().sin_cos();
        [(x * c).abs() + (z * s).abs(), (z * c).abs() + (x * s).abs()]
    }

    /// Is part of one above part of the other?
    pub fn overlaps(&self, o: &Obstacle) -> bool {
        let (a, b) = (self.reach(), o.reach());
        (self.at[0] - o.at[0]).abs() < a[0] + b[0] - 0.01
            && (self.at[2] - o.at[2]).abs() < a[1] + b[1] - 0.01
    }

    /// Does this take up all the ground `o` does?
    pub fn covers(&self, o: &Obstacle) -> bool {
        let (a, b) = (self.reach(), o.reach());
        (self.at[0] - o.at[0]).abs() + b[0] < a[0] + 0.01
            && (self.at[2] - o.at[2]).abs() + b[1] < a[1] + 0.01
    }

    /// Does it stand on top of `o`?
    pub fn rests_on(&self, o: &Obstacle) -> bool {
        matches!(o.shape, Shape::Box { .. })
            && (self.bottom() - o.top()).abs() < 0.05
            && self.overlaps(o)
    }

    pub fn collider(&self) -> StaticCollider {
        let shape = match self.shape {
            Shape::Box { half } => StaticShape::Box {
                half_extents: Vec3::from(half),
            },
            Shape::Ramp { half: [x, y, z] } => StaticShape::Convex {
                points: vec![
                    Vec3::new(-x, -y, -z),
                    Vec3::new(x, -y, -z),
                    Vec3::new(-x, -y, z),
                    Vec3::new(x, -y, z),
                    Vec3::new(-x, y, z),
                    Vec3::new(x, y, z),
                ],
            },
        };
        StaticCollider {
            shape,
            position: Vec3::from(self.at),
            rotation: Quat::from_rotation_y(self.yaw_deg.to_radians()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn greybox() -> Arena {
        Arena::from_ron(GREYBOX).unwrap()
    }

    #[test]
    fn greybox_loads_and_builds_colliders() {
        let arena = greybox();
        assert_eq!(
            arena.bounds_half, 12.0,
            "24 x 24 m since 2026-12-20 (was 12 x 12 m)"
        );
        assert_eq!(arena.colliders().len(), arena.obstacles.len() + 1);
        arena.world().unwrap();
    }

    #[test]
    fn spawns_stand_on_open_floor() {
        for text in [GREYBOX, TRAINING] {
            let arena = Arena::from_ron(text).unwrap();
            let world = arena.world().unwrap();
            for s in &arena.spawns {
                let hit = world
                    .cast_ray(Vec3::new(s[0], 10.0, s[2]), Vec3::NEG_Y, 20.0)
                    .unwrap();
                assert!(
                    (10.0 - hit.distance).abs() < 1e-4,
                    "spawn {s:?} is not on the floor"
                );
            }
        }
    }

    #[test]
    fn rejects_bad_files() {
        let bump = GREYBOX.replace("version: 1", "version: 2");
        assert!(matches!(
            Arena::from_ron(&bump),
            Err(ArenaError::Version(2))
        ));
        assert!(matches!(Arena::from_ron("("), Err(ArenaError::Parse(_))));
        let out = GREYBOX.replace("bounds_half: 12.0", "bounds_half: 1.0");
        assert!(matches!(Arena::from_ron(&out), Err(ArenaError::Invalid(_))));
        let view = GREYBOX.replace("view: 0", "view: 4");
        assert!(matches!(
            Arena::from_ron(&view),
            Err(ArenaError::Invalid(_))
        ));
    }

    #[test]
    fn bounds_edge_is_inclusive() {
        let arena = greybox();
        assert!(arena.in_bounds(Vec3::new(12.0, 0.0, -12.0)));
        assert!(!arena.in_bounds(Vec3::new(12.01, 0.0, 0.0)));
    }
}
