//! Greybox view of the arena: meshes, placements and the isometric camera.
//!
//! Render side only. The simulation never reads anything here; obstacle
//! placements come from the same `Obstacle::collider` the physics world uses,
//! so meshes and colliders cannot drift apart.

use charcoal_math::{Mat4, Quat, Vec2, Vec3};
use charcoal_renderer::{MeshData, OrthoCamera, Sun};

use crate::arena::{Arena, FLOOR_DEPTH, Shape};

/// Runner stand-in: a box 0.7 m along its heading, 0.5 m wide, 1.8 m tall.
pub const RUNNER_HALF: Vec3 = Vec3::new(0.35, 0.9, 0.25);

/// Blank space around the arena in the view, in metres.
const MARGIN: f32 = 0.5;

/// Sunlight travels down and away from +X, so the two visible box sides shade differently.
const LIGHT_DIR: Vec3 = Vec3::new(-0.5, -1.0, -0.25);

const FLOOR_COLOR: [f32; 4] = [0.05, 0.055, 0.07, 1.0];
const BOUNDS_COLOR: [f32; 4] = [0.16, 0.17, 0.2, 1.0];
const OBSTACLE_COLOR: [f32; 4] = [0.55, 0.56, 0.6, 1.0];

/// One mesh to upload and where to draw it.
pub struct Part {
    pub mesh: MeshData,
    pub transform: Mat4,
    pub color: [f32; 4],
}

/// Floor slab, the play-area plate on top of it, then every obstacle in file order.
pub fn arena_parts(arena: &Arena) -> Vec<Part> {
    let slab = |half: f32, thick: f32, top: f32, color| Part {
        mesh: mesh(&box_faces(Vec3::new(half, thick / 2.0, half))),
        transform: Mat4::from_translation(Vec3::new(0.0, top - thick / 2.0, 0.0)),
        color,
    };
    let mut parts = vec![
        slab(arena.floor_half, FLOOR_DEPTH, 0.0, FLOOR_COLOR),
        // Raised 1 cm so it never z-fights the floor; thinner than any step a runner notices.
        slab(arena.bounds_half, 0.01, 0.01, BOUNDS_COLOR),
    ];
    parts.extend(arena.obstacles.iter().map(|o| {
        let c = o.collider();
        Part {
            mesh: mesh(&shape_faces(o.shape)),
            transform: Mat4::from_rotation_translation(c.rotation, c.position),
            color: OBSTACLE_COLOR,
        }
    }));
    parts
}

pub fn runner_mesh() -> MeshData {
    mesh(&box_faces(RUNNER_HALF))
}

/// Places a toy-sim runner: sim (x, y) is world (x, -z), heading 0 faces +X.
pub fn runner_transform(x: f32, y: f32, heading: f32) -> Mat4 {
    Mat4::from_rotation_translation(
        Quat::from_rotation_y(heading),
        Vec3::new(x, RUNNER_HALF.y, -y),
    )
}

/// Height of the tallest thing in the arena: an obstacle top or a runner.
fn top(arena: &Arena) -> f32 {
    arena
        .obstacles
        .iter()
        .map(|o| {
            let (Shape::Box { half } | Shape::Ramp { half }) = o.shape;
            o.at[1] + half[1]
        })
        .fold(2.0 * RUNNER_HALF.y, f32::max)
}

/// The sun, casting shadows over the whole floor and everything on it.
pub fn sun(arena: &Arena) -> Sun {
    let (low, high) = (-FLOOR_DEPTH, top(arena));
    let half = Vec3::new(arena.floor_half, (high - low) / 2.0, arena.floor_half);
    Sun {
        dir: LIGHT_DIR,
        shadow_center: Vec3::new(0.0, (high + low) / 2.0, 0.0),
        shadow_radius: half.length(),
    }
}

/// Isometric camera that frames the whole floor and everything standing on it.
pub fn camera(arena: &Arena) -> OrthoCamera {
    let top = top(arena);
    let mut cam = OrthoCamera {
        target: Vec3::ZERO,
        yaw: OrthoCamera::ISO_YAW,
        pitch: OrthoCamera::ISO_PITCH,
        half_size: Vec2::ZERO,
    };
    let view = cam.view();
    let f = arena.floor_half;
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for x in [-f, f] {
        for y in [-FLOOR_DEPTH, top] {
            for z in [-f, f] {
                let p = view.transform_point3(Vec3::new(x, y, z)).truncate();
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    // Orthographic: moving the target within the view plane pans the view.
    cam.target = view
        .inverse()
        .transform_vector3(((lo + hi) / 2.0).extend(0.0));
    cam.half_size = (hi - lo) / 2.0 + Vec2::splat(MARGIN);
    cam
}

fn mesh(faces: &[Vec<Vec3>]) -> MeshData {
    let refs: Vec<&[Vec3]> = faces.iter().map(Vec::as_slice).collect();
    MeshData::from_faces(&refs)
}

fn shape_faces(shape: Shape) -> Vec<Vec<Vec3>> {
    match shape {
        Shape::Box { half } => box_faces(Vec3::from(half)),
        Shape::Ramp { half } => ramp_faces(Vec3::from(half)),
    }
}

/// Faces of a box centred on the origin, counter-clockwise from outside.
fn box_faces(h: Vec3) -> Vec<Vec<Vec3>> {
    let p = |x: f32, y: f32, z: f32| Vec3::new(x * h.x, y * h.y, z * h.z);
    vec![
        vec![
            p(1., -1., -1.),
            p(1., 1., -1.),
            p(1., 1., 1.),
            p(1., -1., 1.),
        ],
        vec![
            p(-1., -1., -1.),
            p(-1., -1., 1.),
            p(-1., 1., 1.),
            p(-1., 1., -1.),
        ],
        vec![
            p(-1., 1., -1.),
            p(-1., 1., 1.),
            p(1., 1., 1.),
            p(1., 1., -1.),
        ],
        vec![
            p(-1., -1., -1.),
            p(1., -1., -1.),
            p(1., -1., 1.),
            p(-1., -1., 1.),
        ],
        vec![
            p(-1., -1., 1.),
            p(1., -1., 1.),
            p(1., 1., 1.),
            p(-1., 1., 1.),
        ],
        vec![
            p(-1., -1., -1.),
            p(-1., 1., -1.),
            p(1., 1., -1.),
            p(1., -1., -1.),
        ],
    ]
}

/// Faces of the arena ramp wedge (same corners as its collider): the slope
/// rises from the bottom of the -Z face to the top of the +Z face.
fn ramp_faces(h: Vec3) -> Vec<Vec<Vec3>> {
    let p = |x: f32, y: f32, z: f32| Vec3::new(x * h.x, y * h.y, z * h.z);
    vec![
        vec![
            p(-1., -1., -1.),
            p(1., -1., -1.),
            p(1., -1., 1.),
            p(-1., -1., 1.),
        ],
        vec![
            p(-1., -1., 1.),
            p(1., -1., 1.),
            p(1., 1., 1.),
            p(-1., 1., 1.),
        ],
        vec![
            p(-1., -1., -1.),
            p(-1., 1., 1.),
            p(1., 1., 1.),
            p(1., -1., -1.),
        ],
        vec![p(-1., -1., -1.), p(-1., -1., 1.), p(-1., 1., 1.)],
        vec![p(1., -1., -1.), p(1., 1., 1.), p(1., -1., 1.)],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::GREYBOX;

    /// Faces of a convex shape wind outward: every corner of the shape lies
    /// on or behind each face's plane, and the face is planar.
    fn assert_outward(faces: &[Vec<Vec3>]) {
        let corners = faces.concat();
        for f in faces {
            let n = (f[1] - f[0]).cross(f[2] - f[0]);
            assert!(
                corners.iter().all(|p| (*p - f[0]).dot(n) <= 1e-5),
                "face {f:?} winds inward"
            );
            assert!(
                f.iter().all(|p| (*p - f[0]).dot(n).abs() < 1e-5),
                "face {f:?} not planar"
            );
        }
    }

    #[test]
    fn box_and_ramp_faces_wind_outward() {
        let h = Vec3::new(1.0, 0.75, 0.5);
        assert_outward(&box_faces(h));
        assert_outward(&ramp_faces(h));
    }

    #[test]
    fn ramp_mesh_uses_collider_corners() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        for o in &arena.obstacles {
            let Shape::Ramp { half } = o.shape else {
                continue;
            };
            let charcoal_physics::StaticShape::Convex { points } = o.collider().shape else {
                panic!("ramp collider is not convex");
            };
            for corner in ramp_faces(Vec3::from(half)).concat() {
                assert!(
                    points.contains(&corner),
                    "{corner} is not a collider corner"
                );
            }
        }
    }

    #[test]
    fn camera_frames_the_whole_arena() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let cam = camera(&arena);
        let f = arena.floor_half;
        for aspect in [0.75, 1.6, 2.4] {
            let m = cam.view_proj(aspect);
            let mut reach = 0.0_f32;
            for x in [-f, f] {
                for y in [-FLOOR_DEPTH, 3.0] {
                    for z in [-f, f] {
                        let c = m.project_point3(Vec3::new(x, y, z));
                        assert!(c.x.abs() < 1.0 && c.y.abs() < 1.0, "corner cut off");
                        assert!(c.z > 0.0 && c.z < 1.0, "corner outside depth range");
                        reach = reach.max(c.x.abs()).max(c.y.abs());
                    }
                }
            }
            assert!(reach > 0.85, "arena fills the view at aspect {aspect}");
        }
    }

    #[test]
    fn runner_stands_on_floor_facing_its_heading() {
        let m = runner_transform(1.0, 2.0, 0.0);
        assert_eq!(
            m.transform_point3(Vec3::new(0.0, -RUNNER_HALF.y, 0.0)),
            Vec3::new(1.0, 0.0, -2.0)
        );
        // Heading a quarter turn: sim +y, which is world -Z.
        let fwd =
            runner_transform(0.0, 0.0, core::f32::consts::FRAC_PI_2).transform_vector3(Vec3::X);
        assert!(fwd.distance(Vec3::NEG_Z) < 1e-6);
    }
}
