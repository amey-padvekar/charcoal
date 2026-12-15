//! Static collision world for the game simulation (ADR-0001 D6).
//!
//! Rapier holds only static arena colliders and answers queries for the
//! kinematic controller. There are no dynamic bodies, so nothing here is
//! ever snapshotted on rollback. Rapier types stay inside this crate.

use charcoal_math::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, PhysicsWorld, Pose, QueryFilter, Ray};

/// The shape of one static collider, in its local frame.
#[derive(Debug, Clone, PartialEq)]
pub enum StaticShape {
    /// A box centred on the collider's position.
    Box { half_extents: Vec3 },
    /// The convex hull of these points.
    Convex { points: Vec<Vec3> },
}

/// One static collider placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticCollider {
    pub shape: StaticShape,
    pub position: Vec3,
    pub rotation: Quat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance along the ray direction, in units of its length.
    pub distance: f32,
    /// Outward surface normal at the hit.
    pub normal: Vec3,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PhysicsError {
    #[error("collider {index}: points do not form a convex hull with volume")]
    DegenerateHull { index: usize },
    #[error("collider {index}: box half extents must be positive, got {half_extents}")]
    BadBox { index: usize, half_extents: Vec3 },
}

/// Immutable set of static colliders with spatial queries.
pub struct StaticWorld {
    world: PhysicsWorld,
    colliders: Vec<StaticCollider>,
}

impl StaticWorld {
    pub fn new(colliders: Vec<StaticCollider>) -> Result<Self, PhysicsError> {
        let mut world = PhysicsWorld::new();
        for (index, c) in colliders.iter().enumerate() {
            let builder = match &c.shape {
                StaticShape::Box { half_extents: h } => {
                    if !h.is_finite() || h.min_element() <= 0.0 {
                        return Err(PhysicsError::BadBox {
                            index,
                            half_extents: *h,
                        });
                    }
                    ColliderBuilder::cuboid(h.x, h.y, h.z)
                }
                StaticShape::Convex { points } => has_volume(points)
                    .then(|| ColliderBuilder::convex_hull(points))
                    .flatten()
                    .ok_or(PhysicsError::DegenerateHull { index })?,
            };
            world.insert_collider(
                builder.position(Pose::from_parts(c.position, c.rotation)),
                None,
            );
        }
        // Rapier builds its query structures during a step; with no bodies
        // this moves nothing.
        world.step();
        Ok(Self { world, colliders })
    }

    /// The colliders as given, for the debug overlay.
    pub fn colliders(&self) -> &[StaticCollider] {
        &self.colliders
    }

    /// First hit along `origin + t * dir` for `t` in `0..=max_distance`.
    /// A ray starting inside a collider hits it at distance 0.
    pub fn cast_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        let ray = Ray::new(origin, dir);
        self.world
            .cast_ray_and_get_normal(&ray, max_distance, true, QueryFilter::default())
            .map(|(_, hit)| RayHit {
                distance: hit.time_of_impact,
                normal: hit.normal,
            })
    }
}

/// True if the points span 3D space (not all on one plane or line).
/// Rapier builds a flat hull from coplanar points instead of failing.
fn has_volume(points: &[Vec3]) -> bool {
    const EPS: f32 = 1e-4;
    let Some(&p0) = points.first() else {
        return false;
    };
    let Some(&p1) = points.iter().find(|p| p.distance(p0) > EPS) else {
        return false;
    };
    let Some(n) = points
        .iter()
        .map(|p| (p1 - p0).cross(*p - p0))
        .find(|n| n.length() > EPS)
    else {
        return false;
    };
    let n = n.normalize();
    points.iter().any(|p| n.dot(*p - p0).abs() > EPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_box_at(position: Vec3, rotation: Quat) -> StaticCollider {
        StaticCollider {
            shape: StaticShape::Box {
                half_extents: Vec3::splat(0.5),
            },
            position,
            rotation,
        }
    }

    #[test]
    fn ray_hits_box_top() {
        let world = StaticWorld::new(vec![unit_box_at(Vec3::ZERO, Quat::IDENTITY)]).unwrap();
        let hit = world
            .cast_ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 100.0)
            .unwrap();
        assert!((hit.distance - 4.5).abs() < 1e-5);
        assert!((hit.normal - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn ray_misses_and_respects_max_distance() {
        let world = StaticWorld::new(vec![unit_box_at(Vec3::ZERO, Quat::IDENTITY)]).unwrap();
        assert!(
            world
                .cast_ray(Vec3::new(3.0, 5.0, 0.0), Vec3::NEG_Y, 100.0)
                .is_none()
        );
        assert!(
            world
                .cast_ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 4.0)
                .is_none()
        );
    }

    #[test]
    fn rotation_is_applied() {
        // A box turned 45 degrees about Y reaches 0.707 along X, not 0.5.
        let rot = Quat::from_rotation_y(core::f32::consts::FRAC_PI_4);
        let world = StaticWorld::new(vec![unit_box_at(Vec3::ZERO, rot)]).unwrap();
        assert!(
            world
                .cast_ray(Vec3::new(0.6, 5.0, 0.0), Vec3::NEG_Y, 100.0)
                .is_some()
        );
    }

    #[test]
    fn convex_wedge_slope_height() {
        // Wedge rising from y=0 at z=-1 to y=1 at z=1.
        let points = vec![
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0),
        ];
        let world = StaticWorld::new(vec![StaticCollider {
            shape: StaticShape::Convex { points },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }])
        .unwrap();
        let hit = world
            .cast_ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 100.0)
            .unwrap();
        // Halfway along the slope the surface is at y = 0.5.
        assert!((hit.distance - 4.5).abs() < 1e-4);
        assert!(hit.normal.y > 0.8 && hit.normal.z < 0.0);
    }

    #[test]
    fn invalid_shapes_are_rejected() {
        let flat = StaticCollider {
            shape: StaticShape::Convex {
                points: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        };
        assert!(matches!(
            StaticWorld::new(vec![flat]),
            Err(PhysicsError::DegenerateHull { index: 0 })
        ));
        let zero = StaticCollider {
            shape: StaticShape::Box {
                half_extents: Vec3::new(1.0, 0.0, 1.0),
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        };
        assert!(matches!(
            StaticWorld::new(vec![zero]),
            Err(PhysicsError::BadBox { index: 0, .. })
        ));
    }
}
