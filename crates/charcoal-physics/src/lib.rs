//! Static collision world for the game simulation (ADR-0001 D6).
//!
//! Rapier holds only static arena colliders and answers queries for the
//! kinematic controller. There are no dynamic bodies, so nothing here is
//! ever snapshotted on rollback. Rapier types stay inside this crate.

use charcoal_math::{Quat, Vec3};
use std::collections::BTreeMap;

use rapier3d::parry::query::{self, ShapeCastOptions};
use rapier3d::parry::shape::Capsule as ParryCapsule;
use rapier3d::prelude::{ColliderBuilder, ColliderHandle, PhysicsWorld, Pose, QueryFilter, Ray};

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

/// An upright capsule: a vertical segment of `half_height` either side of
/// its centre, inflated by `radius`. Total height is `2 * (half_height + radius)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capsule {
    pub half_height: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepHit {
    /// Share of the motion travelled before touching, `0..=1`.
    pub fraction: f32,
    /// Surface normal at the contact, pointing out of the collider.
    pub normal: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Penetration {
    /// Direction to push the capsule out of the collider.
    pub normal: Vec3,
    /// How far to push, in metres.
    pub depth: f32,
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
    /// Rapier handle of each entry in `colliders`, same order.
    handles: Vec<ColliderHandle>,
}

impl StaticWorld {
    pub fn new(colliders: Vec<StaticCollider>) -> Result<Self, PhysicsError> {
        let mut world = PhysicsWorld::new();
        let mut handles = Vec::with_capacity(colliders.len());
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
            handles.push(world.insert_collider(
                builder.position(Pose::from_parts(c.position, c.rotation)),
                None,
            ));
        }
        // Rapier builds its query structures during a step; with no bodies
        // this moves nothing.
        world.step();
        Ok(Self {
            world,
            colliders,
            handles,
        })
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

    /// Indices (into [`colliders`](Self::colliders)) of every collider that
    /// `origin + t * dir` touches for `t` in `0..=max_distance`, ascending.
    pub fn colliders_on_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Vec<usize> {
        let mut hits: Vec<usize> = self
            .world
            .intersect_ray(
                Ray::new(origin, dir),
                max_distance,
                true,
                QueryFilter::default(),
            )
            .filter_map(|(handle, _, _)| self.handles.iter().position(|h| *h == handle))
            .collect();
        // The broad phase yields hits in tree order; sort for a stable result.
        hits.sort_unstable();
        hits
    }

    /// First collider a capsule centred at `center` touches while moving by
    /// `motion`. A capsule already overlapping a collider and moving out of
    /// it ignores that collider, so a resting capsule can slide.
    pub fn sweep_capsule(&self, capsule: Capsule, center: Vec3, motion: Vec3) -> Option<SweepHit> {
        let shape = ParryCapsule::new_y(capsule.half_height, capsule.radius);
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        self.world
            .cast_shape(
                &Pose::from_translation(center),
                motion,
                &shape,
                options,
                QueryFilter::default(),
            )
            .map(|(_, hit)| SweepHit {
                fraction: hit.time_of_impact,
                // The world is shape 1 of the cast, so normal1 points out of the collider.
                normal: hit.normal1,
            })
    }

    /// Every collider a capsule centred at `center` overlaps, with the push
    /// that separates it, in collider order.
    pub fn capsule_penetrations(&self, capsule: Capsule, center: Vec3) -> Vec<Penetration> {
        let shape = ParryCapsule::new_y(capsule.half_height, capsule.radius);
        let pose = Pose::from_translation(center);
        let mut hits: Vec<(usize, Penetration)> = self
            .world
            .intersect_shape(pose, &shape, QueryFilter::default())
            .filter_map(|(handle, collider)| {
                let index = self.handles.iter().position(|h| *h == handle)?;
                // Collider first, so normal1 points out of the collider.
                let c = query::contact(collider.position(), collider.shape(), &pose, &shape, 0.0)
                    .ok()
                    .flatten()?;
                (c.dist < 0.0).then_some((
                    index,
                    Penetration {
                        normal: c.normal1,
                        depth: -c.dist,
                    },
                ))
            })
            .collect();
        hits.sort_unstable_by_key(|(i, _)| *i);
        hits.into_iter().map(|(_, p)| p).collect()
    }

    /// Outline edges of every collider in world space, from Rapier's own
    /// shapes, for the debug overlay. Edges between coplanar triangles
    /// (face diagonals) are left out.
    pub fn collider_edges(&self) -> Vec<[Vec3; 2]> {
        let mut edges = Vec::new();
        for (c, handle) in self.colliders.iter().zip(&self.handles) {
            let shape = self.world.colliders[*handle].shape();
            let (points, triangles) = if let Some(cuboid) = shape.as_cuboid() {
                cuboid.to_trimesh()
            } else if let Some(hull) = shape.as_convex_polyhedron() {
                hull.to_trimesh()
            } else {
                unreachable!("StaticWorld only builds cuboids and convex hulls");
            };
            edges.extend(
                outline(&points, &triangles)
                    .into_iter()
                    .map(|e| e.map(|p| c.rotation * p + c.position)),
            );
        }
        edges
    }
}

/// Edges of a closed triangle mesh where the surface bends: shared by two
/// triangles that are not coplanar, or on only one triangle.
fn outline(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<[Vec3; 2]> {
    // Weld equal positions, so meshes that repeat corners per face still share edges.
    let id = |i: u32| {
        points
            .iter()
            .position(|p| *p == points[i as usize])
            .unwrap_or(0)
    };
    let mut normals: BTreeMap<(usize, usize), Vec<Vec3>> = BTreeMap::new();
    for t in triangles {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let n = (b - a).cross(c - a).normalize_or_zero();
        for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (i, j) = (id(i), id(j));
            normals.entry((i.min(j), i.max(j))).or_default().push(n);
        }
    }
    normals
        .into_iter()
        .filter(|(_, ns)| ns.len() < 2 || ns.iter().any(|n| n.dot(ns[0]) < 1.0 - 1e-4))
        .map(|((i, j), _)| [points[i], points[j]])
        .collect()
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
    fn box_outline_has_twelve_edges_and_wedge_nine() {
        let rot = Quat::from_rotation_y(0.3);
        let world = StaticWorld::new(vec![unit_box_at(Vec3::new(2.0, 0.0, 0.0), rot)]).unwrap();
        let edges = world.collider_edges();
        assert_eq!(edges.len(), 12);
        for e in &edges {
            assert!(
                (e[0].distance(e[1]) - 1.0).abs() < 1e-5,
                "unit box edge {e:?}"
            );
        }
        let wedge = StaticCollider {
            shape: StaticShape::Convex {
                points: vec![
                    Vec3::new(-1.0, 0.0, -1.0),
                    Vec3::new(1.0, 0.0, -1.0),
                    Vec3::new(-1.0, 0.0, 1.0),
                    Vec3::new(1.0, 0.0, 1.0),
                    Vec3::new(-1.0, 1.0, 1.0),
                    Vec3::new(1.0, 1.0, 1.0),
                ],
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        };
        let world = StaticWorld::new(vec![wedge]).unwrap();
        assert_eq!(world.collider_edges().len(), 9);
    }

    #[test]
    fn ray_lists_every_collider_it_passes() {
        let world = StaticWorld::new(vec![
            unit_box_at(Vec3::new(0.0, 0.0, 4.0), Quat::IDENTITY),
            unit_box_at(Vec3::new(5.0, 0.0, 0.0), Quat::IDENTITY),
            unit_box_at(Vec3::new(0.0, 0.0, 2.0), Quat::IDENTITY),
        ])
        .unwrap();
        assert_eq!(
            world.colliders_on_ray(Vec3::ZERO, Vec3::Z, 10.0),
            vec![0, 2]
        );
        assert_eq!(world.colliders_on_ray(Vec3::ZERO, Vec3::Z, 3.0), vec![2]);
        assert!(
            world
                .colliders_on_ray(Vec3::ZERO, Vec3::NEG_Z, 10.0)
                .is_empty()
        );
    }

    const RUNNER: Capsule = Capsule {
        half_height: 0.6,
        radius: 0.3,
    };

    #[test]
    fn capsule_sweep_stops_on_the_floor_and_reports_its_normal() {
        let w =
            StaticWorld::new(vec![unit_box_at(Vec3::new(0.0, -0.5, 0.0), Quat::IDENTITY)]).unwrap();
        // Bottom of the capsule starts 0.5 m above the box top (y = 0).
        let hit = w
            .sweep_capsule(RUNNER, Vec3::new(0.0, 1.4, 0.0), Vec3::new(0.0, -1.0, 0.0))
            .unwrap();
        assert!((hit.fraction - 0.5).abs() < 1e-3, "{hit:?}");
        assert!(hit.normal.distance(Vec3::Y) < 1e-3, "{hit:?}");
        // Missing: the motion ends short of the box.
        assert!(
            w.sweep_capsule(RUNNER, Vec3::new(0.0, 1.4, 0.0), Vec3::new(0.0, -0.4, 0.0))
                .is_none()
        );
        // Resting on the box and moving sideways: no hit, so it can slide.
        assert!(
            w.sweep_capsule(RUNNER, Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.3, 0.0, 0.0))
                .is_none()
        );
    }

    #[test]
    fn capsule_sweep_hits_a_wall_side_on() {
        let w =
            StaticWorld::new(vec![unit_box_at(Vec3::new(2.0, 0.5, 0.0), Quat::IDENTITY)]).unwrap();
        let hit = w
            .sweep_capsule(RUNNER, Vec3::new(0.0, 0.9, 0.0), Vec3::new(2.0, 0.0, 0.0))
            .unwrap();
        // The capsule side (x = 0.3) meets the box face (x = 1.5) after 1.2 m.
        assert!((hit.fraction - 0.6).abs() < 1e-3, "{hit:?}");
        assert!(hit.normal.distance(Vec3::NEG_X) < 1e-3, "{hit:?}");
    }

    #[test]
    fn penetration_pushes_the_capsule_out() {
        let w =
            StaticWorld::new(vec![unit_box_at(Vec3::new(0.0, -0.5, 0.0), Quat::IDENTITY)]).unwrap();
        // Capsule bottom 0.1 m inside the box top.
        let p = w.capsule_penetrations(RUNNER, Vec3::new(0.0, 0.8, 0.0));
        assert_eq!(p.len(), 1);
        assert!(p[0].normal.distance(Vec3::Y) < 1e-3, "{p:?}");
        assert!((p[0].depth - 0.1).abs() < 1e-3, "{p:?}");
        assert!(
            w.capsule_penetrations(RUNNER, Vec3::new(0.0, 1.0, 0.0))
                .is_empty()
        );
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
