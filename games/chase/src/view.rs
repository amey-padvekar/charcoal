//! Greybox view of the arena: meshes, placements and the isometric camera.
//!
//! Render side only. The simulation never reads anything here; obstacle
//! placements come from the same `Obstacle::collider` the physics world uses,
//! so meshes and colliders cannot drift apart.

use charcoal_math::{Mat4, Quat, Vec2, Vec3};
use charcoal_physics::StaticWorld;
use charcoal_renderer::{GlyphMaterial, Line, MaterialId, MeshData, OrthoCamera, Sun};

use crate::arena::{Arena, FLOOR_DEPTH, Obstacle, Shape};
use crate::runner::Tuning;

/// Runner stand-in: an upright capsule.
pub const RUNNER_RADIUS: f32 = 0.3;
pub const RUNNER_HEIGHT: f32 = 1.8;

/// Opacity of an obstacle that hides a runner from the camera.
pub const FADED_ALPHA: f32 = 0.3;

const COLLIDER_COLOR: [f32; 4] = [0.3, 1.0, 0.45, 1.0];

/// Blank space around the arena in the view, in metres.
const MARGIN: f32 = 0.5;

/// Sunlight travels down and away from +X, so the two visible box sides shade differently.
const LIGHT_DIR: Vec3 = Vec3::new(-0.5, -1.0, -0.25);

const FLOOR_COLOR: [f32; 4] = [0.05, 0.055, 0.07, 1.0];
const BOUNDS_COLOR: [f32; 4] = [0.16, 0.17, 0.2, 1.0];
// Muted, and away from the runners' orange and blue.
const STONE_COLOR: [f32; 4] = [0.55, 0.56, 0.6, 1.0];
const WOOD_COLOR: [f32; 4] = [0.62, 0.5, 0.3, 1.0];
const MOSS_COLOR: [f32; 4] = [0.36, 0.6, 0.38, 1.0];
const METAL_COLOR: [f32; 4] = [0.66, 0.4, 0.62, 1.0];

/// Glyph materials, in the order [`glyph_materials`] lists them.
pub const GROUND: MaterialId = MaterialId(1);
pub const STONE: MaterialId = MaterialId(2);
pub const RUNNER: MaterialId = MaterialId(3);
pub const MARKER: MaterialId = MaterialId(4);
/// Vaulted over: low and thin.
pub const WOOD: MaterialId = MaterialId(5);
/// Climbed or walked onto: blocks and ramps.
pub const MOSS: MaterialId = MaterialId(6);
/// Slid under: raised bars.
pub const METAL: MaterialId = MaterialId(7);

/// Glyph materials for the glyph look (TS_ENGINE_LOOK.md §4, §5).
pub fn glyph_materials() -> Vec<GlyphMaterial> {
    vec![
        // Bare ground: mostly empty, so obstacles and runners stand out.
        GlyphMaterial {
            ramp: "    ..,`':;\"".into(),
            character: false,
            edges: false,
            background: 0.06,
            effect: false,
            exposure: 1.0,
        },
        GlyphMaterial {
            ramp: ".,:;-=+*%#&8$@MWB".into(),
            character: false,
            edges: true,
            background: 0.22,
            effect: false,
            exposure: 1.5,
        },
        // Characters read brighter and more detailed than the world.
        GlyphMaterial {
            ramp: ".`',:;-~=+*co%#".into(),
            character: true,
            edges: true,
            background: 0.3,
            effect: false,
            exposure: 3.0,
        },
        // Height rings: an effect, so a thin ring still wins its cells.
        GlyphMaterial {
            ramp: "+*o%#@".into(),
            character: false,
            edges: false,
            background: 0.0,
            effect: true,
            exposure: 3.0,
        },
        surface(".,:-~=+*"),
        surface(".,'`:;\"*^v%&"),
        surface(".:-=xX#"),
    ]
}

/// A world surface with its own texture.
fn surface(ramp: &str) -> GlyphMaterial {
    GlyphMaterial {
        ramp: ramp.into(),
        character: false,
        edges: true,
        background: 0.22,
        effect: false,
        exposure: 1.5,
    }
}

/// The surface that shows which move an obstacle is for, from its size, what
/// it is stacked with in `all`, and the runner's limits. Tall walls and
/// pillars stay plain stone.
fn obstacle_surface(o: &Obstacle, all: &[Obstacle], t: &Tuning) -> (MaterialId, [f32; 4]) {
    if matches!(o.shape, Shape::Ramp { .. }) {
        return (MOSS, MOSS_COLOR);
    }
    let half = o.half();
    let thin = 2.0 * half[0].min(half[2]) <= t.vault_max_depth;
    let below = all.iter().find(|b| o.rests_on(b));
    if o.bottom() > 0.1 && below.is_none() {
        return (METAL, METAL_COLOR);
    }
    // A stack with no room to stand on the lower piece is one tall wall.
    let stand = match below {
        Some(b) if o.covers(b) => b.bottom(),
        Some(b) => b.top(),
        None => 0.0,
    };
    let height = o.top() - stand;
    if all.iter().any(|a| a.rests_on(o) && a.covers(o)) {
        (STONE, STONE_COLOR)
    } else if thin && height <= t.vault_max_height {
        (WOOD, WOOD_COLOR)
    } else if height <= t.climb_max_height {
        (MOSS, MOSS_COLOR)
    } else {
        (STONE, STONE_COLOR)
    }
}

/// One mesh to upload and where to draw it.
pub struct Part {
    pub mesh: MeshData,
    pub transform: Mat4,
    pub color: [f32; 4],
    pub material: MaterialId,
}

/// Floor slab, the play-area plate on top of it, then every obstacle in file order.
pub fn arena_parts(arena: &Arena, t: &Tuning) -> Vec<Part> {
    let slab = |half: f32, thick: f32, top: f32, color| Part {
        mesh: mesh(&box_faces(Vec3::new(half, thick / 2.0, half))),
        transform: Mat4::from_translation(Vec3::new(0.0, top - thick / 2.0, 0.0)),
        color,
        material: GROUND,
    };
    let mut parts = vec![
        slab(arena.floor_half, FLOOR_DEPTH, 0.0, FLOOR_COLOR),
        // Raised 1 cm so it never z-fights the floor; thinner than any step a runner notices.
        slab(arena.bounds_half, 0.01, 0.01, BOUNDS_COLOR),
    ];
    parts.extend(
        arena
            .obstacles
            .iter()
            .map(|o| obstacle_part(o, &arena.obstacles, t)),
    );
    parts
}

/// `o`, coloured as one of the obstacles `all`.
pub fn obstacle_part(o: &Obstacle, all: &[Obstacle], t: &Tuning) -> Part {
    let c = o.collider();
    let (material, color) = obstacle_surface(o, all, t);
    Part {
        mesh: mesh(&shape_faces(o.shape)),
        transform: Mat4::from_rotation_translation(c.rotation, c.position),
        color,
        material,
    }
}

pub fn runner_mesh() -> MeshData {
    mesh(&capsule_faces(RUNNER_RADIUS, RUNNER_HEIGHT, 12, 3))
}

/// Height ring: a flat band around the spot under a runner, a little wider
/// than the runner, so its offset from the body shows height.
pub fn ring_mesh() -> MeshData {
    const SEGMENTS: usize = 24;
    let (inner, outer) = (RUNNER_RADIUS + 0.08, RUNNER_RADIUS + 0.22);
    let at = |r: f32, j: usize| {
        let (s, c) = (j as f32 / SEGMENTS as f32 * core::f32::consts::TAU).sin_cos();
        Vec3::new(r * c, 0.0, r * s)
    };
    let faces: Vec<Vec<Vec3>> = (0..SEGMENTS)
        .map(|j| {
            vec![
                at(outer, j),
                at(inner, j),
                at(inner, j + 1),
                at(outer, j + 1),
            ]
        })
        .collect();
    mesh(&faces)
}

/// A flat arrowhead just outside the height ring, pointing along +X: turned
/// by a runner's heading, it shows which way the runner faces.
pub fn pointer_mesh() -> MeshData {
    let (base, tip, half) = (RUNNER_RADIUS + 0.3, RUNNER_RADIUS + 0.95, 0.35);
    mesh(&[vec![
        Vec3::new(tip, 0.0, 0.0),
        Vec3::new(base, 0.0, -half),
        Vec3::new(base, 0.0, half),
    ]])
}

/// Where to draw a runner's height ring: on the first surface below its
/// feet, tilted to that surface and lifted 2 cm so it never z-fights.
/// `None` when nothing is below (off the arena).
pub fn height_ring(world: &StaticWorld, feet: Vec3) -> Option<Mat4> {
    // Start just above the feet, so standing on a surface finds that surface.
    let origin = feet + Vec3::Y * 0.05;
    let hit = world.cast_ray(origin, Vec3::NEG_Y, 100.0)?;
    let ground = origin + Vec3::NEG_Y * hit.distance;
    Some(Mat4::from_rotation_translation(
        Quat::from_rotation_arc(Vec3::Y, hit.normal),
        ground + hit.normal * 0.02,
    ))
}

/// Collider outlines for the debug overlay, straight from the physics world.
pub fn collider_lines(world: &StaticWorld) -> Vec<Line> {
    world
        .collider_edges()
        .into_iter()
        .map(|[a, b]| Line {
            a,
            b,
            color: COLLIDER_COLOR,
        })
        .collect()
}

/// Three axis lines through `at`, `radius` each way: marks a point in the overlay.
pub fn cross(at: Vec3, radius: f32, color: [f32; 4]) -> [Line; 3] {
    [Vec3::X, Vec3::Y, Vec3::Z].map(|d| Line {
        a: at - d * radius,
        b: at + d * radius,
        color,
    })
}

/// Indices of the obstacles that stand between the camera and any of the
/// runners (given as feet positions). A runner counts as hidden if a ray
/// toward the eye from its feet, waist or head passes through an obstacle.
pub fn occluders(world: &StaticWorld, camera: &OrthoCamera, runners: &[Vec3]) -> Vec<usize> {
    let toward_eye = camera.toward_eye();
    let mut hidden: Vec<usize> = runners
        .iter()
        .flat_map(|feet| [0.2, 0.5, 0.9].map(|f| *feet + Vec3::Y * (f * RUNNER_HEIGHT)))
        .flat_map(|p| world.colliders_on_ray(p, toward_eye, 100.0))
        // Collider 0 is the floor; collider k + 1 is obstacle k.
        .filter_map(|c| c.checked_sub(1))
        .collect();
    hidden.sort_unstable();
    hidden.dedup();
    hidden
}

/// Places a runner capsule standing on `feet`; heading 0 faces +X.
pub fn runner_transform(feet: Vec3, heading: f32) -> Mat4 {
    Mat4::from_rotation_translation(
        Quat::from_rotation_y(heading),
        feet + Vec3::Y * (RUNNER_HEIGHT / 2.0),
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
        .fold(RUNNER_HEIGHT, f32::max)
}

/// The sun, casting shadows over the whole floor and everything on it.
pub fn sun(arena: &Arena) -> Sun {
    let (low, high) = (-FLOOR_DEPTH, top(arena));
    let half = Vec3::new(arena.floor_half, (high - low) / 2.0, arena.floor_half);
    Sun {
        // Fixed in the world: orbiting the camera does not move the light.
        dir: LIGHT_DIR,
        shadow_center: Vec3::new(0.0, (high + low) / 2.0, 0.0),
        shadow_radius: half.length(),
    }
}

/// Isometric camera that frames the whole floor and everything standing on it.
/// At `yaw` (a view's, or one between views while orbiting; ADR-0002).
pub fn camera(arena: &Arena, yaw: f32) -> OrthoCamera {
    fit(Vec3::ZERO, arena.floor_half, top(arena), yaw)
}

/// The level editor's camera: the whole floor, and always the same, whatever
/// is placed, so nothing moves under the mouse.
pub fn editor_camera(arena: &Arena, yaw: f32) -> OrthoCamera {
    fit(Vec3::ZERO, arena.floor_half, crate::editor::MAX_HEIGHT, yaw)
}

/// Frames the square floor region `half` around `center` (with everything up
/// to `top` on it) at `yaw`.
fn fit(center: Vec3, half: f32, top: f32, yaw: f32) -> OrthoCamera {
    let mut cam = OrthoCamera {
        target: Vec3::ZERO,
        yaw,
        pitch: OrthoCamera::ISO_PITCH,
        half_size: Vec2::ZERO,
    };
    let view = cam.view();
    let f = half;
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
    cam.target = center
        + view
            .inverse()
            .transform_vector3(((lo + hi) / 2.0).extend(0.0));
    cam.half_size = (hi - lo) / 2.0 + Vec2::splat(MARGIN);
    cam
}

/// Closest zoom of the follow camera: a floor region this many metres
/// across, the size of the original 12 m arena.
pub const FOLLOW_MIN_HALF: f32 = 6.5;
/// Floor kept around the runners, in metres.
pub const FOLLOW_PAD: f32 = 4.0;

/// The floor region (centre, half size) the shared couch camera frames for
/// runners at `feet`: around their midpoint, wide enough for both plus
/// `FOLLOW_PAD`, between `FOLLOW_MIN_HALF` and the whole floor, and kept
/// over the floor.
pub fn follow_region(arena: &Arena, feet: &[Vec3]) -> (Vec3, f32) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for f in feet {
        lo = lo.min(*f);
        hi = hi.max(*f);
    }
    let floor = arena.floor_half;
    let span = (hi - lo).max(Vec3::ZERO);
    let half = (span.x.max(span.z) / 2.0 + FOLLOW_PAD).clamp(FOLLOW_MIN_HALF.min(floor), floor);
    let room = floor - half;
    let mid = (lo + hi) / 2.0;
    let center = Vec3::new(mid.x.clamp(-room, room), 0.0, mid.z.clamp(-room, room));
    (center, half)
}

/// The camera for a floor region, at the same zoom in every view so an
/// orbit pans without zooming.
pub fn region_camera(arena: &Arena, center: Vec3, half: f32, yaw: f32) -> OrthoCamera {
    let top = top(arena);
    let mut cam = fit(center, half, top, yaw);
    cam.half_size = (0..crate::runner::VIEWS)
        .map(|v| fit(Vec3::ZERO, half, top, crate::runner::view_yaw(v)).half_size)
        .fold(Vec2::ZERO, Vec2::max);
    cam
}

pub(crate) fn mesh(faces: &[Vec<Vec3>]) -> MeshData {
    let refs: Vec<&[Vec3]> = faces.iter().map(Vec::as_slice).collect();
    MeshData::from_faces(&refs)
}

fn shape_faces(shape: Shape) -> Vec<Vec<Vec3>> {
    match shape {
        Shape::Box { half } => box_faces(Vec3::from(half)),
        Shape::Ramp { half } => ramp_faces(Vec3::from(half)),
    }
}

/// Faces of an upright capsule centred on the origin: `segments` around,
/// `cap_rings` bands per hemisphere, counter-clockwise from outside.
fn capsule_faces(radius: f32, height: f32, segments: usize, cap_rings: usize) -> Vec<Vec<Vec3>> {
    use core::f32::consts::{FRAC_PI_2, TAU};
    let half_cylinder = height / 2.0 - radius;
    // (y, ring radius) from the bottom pole to the top pole.
    let mut rings = Vec::new();
    for (sign, centre) in [(-1.0, -half_cylinder), (1.0, half_cylinder)] {
        for i in 0..=cap_rings {
            // Bottom: pole up to the equator; top: equator up to the pole.
            let k = if sign < 0.0 { cap_rings - i } else { i };
            let (s, c) = (k as f32 / cap_rings as f32 * FRAC_PI_2).sin_cos();
            rings.push((centre + sign * radius * s, radius * c));
        }
    }
    let point = |(y, r): (f32, f32), j: usize| {
        let (s, c) = (j as f32 / segments as f32 * TAU).sin_cos();
        Vec3::new(r * c, y, r * s)
    };
    let mut faces = Vec::new();
    for band in rings.windows(2) {
        let (low, high) = (band[0], band[1]);
        for j in 0..segments {
            let face = [
                point(low, j),
                point(high, j),
                point(high, j + 1),
                point(low, j + 1),
            ];
            // At a pole two corners coincide: keep it a triangle.
            let mut face = face.to_vec();
            face.dedup_by(|a, b| a.distance(*b) < 1e-6);
            if face.len() == 4 && face[0].distance(face[3]) < 1e-6 {
                face.pop();
            }
            faces.push(face);
        }
    }
    faces
}

/// Faces of a box centred on the origin, counter-clockwise from outside.
pub(crate) fn box_faces(h: Vec3) -> Vec<Vec<Vec3>> {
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
    use crate::runner::view_yaw;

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
    fn follow_camera_keeps_both_runners_in_view() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let f = arena.floor_half;
        // Close together: the closest zoom, centred on them.
        let near = [Vec3::new(1.0, 0.0, 1.0), Vec3::new(2.0, 0.0, 1.5)];
        let (c, h) = follow_region(&arena, &near);
        assert_eq!(h, FOLLOW_MIN_HALF);
        assert!((c - Vec3::new(1.5, 0.0, 1.25)).length() < 1e-5);
        // Opposite corners: the whole floor. In a corner: kept over the floor.
        let far = [Vec3::new(-11.0, 0.0, -11.0), Vec3::new(11.0, 0.0, 11.0)];
        assert_eq!(follow_region(&arena, &far), (Vec3::ZERO, f));
        let corner = [Vec3::new(11.0, 0.0, 11.0), Vec3::new(10.0, 1.5, 10.0)];
        let (c, h) = follow_region(&arena, &corner);
        assert!((c.x + h - f).abs() < 1e-5 && (c.z + h - f).abs() < 1e-5);
        // Both runners, feet and heads, on screen in every view.
        let apart = [Vec3::new(-6.0, 0.0, 2.0), Vec3::new(5.0, 1.5, -7.0)];
        let (c, h) = follow_region(&arena, &apart);
        for v in 0..crate::runner::VIEWS {
            let m = region_camera(&arena, c, h, view_yaw(v)).view_proj(1.6);
            for p in apart.iter().flat_map(|&p| [p, p + Vec3::Y * 1.8]) {
                let q = m.project_point3(p);
                assert!(
                    q.x.abs() < 0.95 && q.y.abs() < 0.95,
                    "{p:?} off screen: {q:?}"
                );
            }
        }
    }

    #[test]
    fn camera_frames_the_whole_arena() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let cam = camera(&arena, view_yaw(0));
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
    fn capsule_faces_wind_outward_and_span_its_height() {
        let faces = capsule_faces(RUNNER_RADIUS, RUNNER_HEIGHT, 12, 3);
        assert_outward(&faces);
        let ys = faces.concat().into_iter().map(|p| p.y);
        let (lo, hi) = ys.fold((f32::MAX, f32::MIN), |(l, h), y| (l.min(y), h.max(y)));
        assert!((lo + RUNNER_HEIGHT / 2.0).abs() < 1e-5 && (hi - RUNNER_HEIGHT / 2.0).abs() < 1e-5);
    }

    #[test]
    fn surfaces_show_the_move_an_obstacle_is_for() {
        let t = Tuning::from_ron(crate::runner::TUNING).unwrap();
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let at = |x: f32, z: f32| {
            let o = arena
                .obstacles
                .iter()
                .find(|o| o.at[0] == x && o.at[2] == z);
            obstacle_surface(o.unwrap(), &arena.obstacles, &t).0
        };
        assert_eq!(at(0.0, 0.0), STONE, "the tall centre block");
        assert_eq!(at(10.0, -3.0), STONE, "a wall-run wall");
        assert_eq!(at(-1.5, -4.0), WOOD, "a thin wall to vault");
        assert_eq!(at(3.5, 2.5), MOSS, "a block to climb");
        assert_eq!(at(3.5, 0.5), MOSS, "the ramp onto it");
        assert_eq!(at(-3.0, 9.0), METAL, "a bar to slide under");
    }

    #[test]
    fn stacked_pieces_show_what_the_stack_is_for() {
        let t = Tuning::from_ron(crate::runner::TUNING).unwrap();
        let piece = |half, y| Obstacle {
            shape: Shape::Box { half },
            at: [0.0, y, 0.0],
            yaw_deg: 0.0,
        };
        let (low, block) = ([1.5, 0.6, 0.2], [2.0, 0.75, 2.0]);
        let wall = [piece(low, 0.6), piece(low, 1.8)];
        for o in &wall {
            assert_eq!(obstacle_surface(o, &wall, &t).0, STONE, "too tall to vault");
        }
        let on_block = [piece(block, 0.75), piece(low, 2.1)];
        assert_eq!(obstacle_surface(&on_block[0], &on_block, &t).0, MOSS);
        assert_eq!(obstacle_surface(&on_block[1], &on_block, &t).0, WOOD);
    }

    #[test]
    fn overlay_edges_lie_on_the_meshes() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let world = arena.world().unwrap();
        let corners: Vec<Vec3> =
            arena_parts(&arena, &Tuning::from_ron(crate::runner::TUNING).unwrap())
                .iter()
                .enumerate()
                // Part 1 is the play-area plate, which has no collider.
                .filter(|(i, _)| *i != 1)
                .flat_map(|(_, p)| {
                    p.mesh
                        .positions()
                        .map(|v| p.transform.transform_point3(v))
                        .collect::<Vec<_>>()
                })
                .collect();
        for line in collider_lines(&world) {
            for end in [line.a, line.b] {
                assert!(
                    corners.iter().any(|c| c.distance(end) < 1e-4),
                    "collider corner {end} has no mesh corner"
                );
            }
        }
    }

    #[test]
    fn height_ring_lands_on_what_is_below() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let world = arena.world().unwrap();
        let ground = |m: Mat4| m.transform_point3(Vec3::ZERO);
        let up = |m: Mat4| m.transform_vector3(Vec3::Y);
        // Open floor: on the floor, flat.
        let floor = height_ring(&world, Vec3::new(0.0, 0.0, 4.5)).unwrap();
        assert!(ground(floor).distance(Vec3::new(0.0, 0.02, 4.5)) < 1e-4);
        // In the air above the 3 m centre block: on the block top, not the floor.
        let block = height_ring(&world, Vec3::new(0.0, 5.0, 0.0)).unwrap();
        assert!((ground(block).y - 3.02).abs() < 1e-4);
        // On the ramp at (3.5, _, 0.5): tilted to the slope.
        let ramp = height_ring(&world, Vec3::new(3.5, 2.0, 0.5)).unwrap();
        assert!(
            up(ramp).y < 0.95 && up(ramp).z < 0.0,
            "ring follows the slope"
        );
        // Off the arena: nothing below.
        assert!(height_ring(&world, Vec3::new(20.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn the_editor_camera_points_where_the_mouse_is() {
        let arena = Arena::from_ron(crate::arena::GREYBOX).unwrap();
        for view in 0..4 {
            let camera = editor_camera(&arena, crate::runner::view_yaw(view));
            let spot = Vec3::new(3.0, 0.0, -5.5);
            let p = camera.view_proj(1.6).project_point3(spot);
            let at = [(p.x + 1.0) / 2.0, (1.0 - p.y) / 2.0];
            let (from, dir) = camera.ray(at, 1.6);
            let ground = from + dir * (-from.y / dir.y);
            assert!(ground.distance(spot) < 1e-2, "view {view}: {ground}");
        }
    }

    #[test]
    fn pointer_faces_up_and_points_ahead() {
        let mut r = crate::runner::Runner::at(Vec3::ZERO);
        r.heading = 1.0;
        let points: Vec<Vec3> = pointer_mesh().positions().collect();
        let normal = (points[1] - points[0]).cross(points[2] - points[0]);
        assert!(normal.y > 0.0, "faces down");
        let tip = Quat::from_rotation_y(r.heading) * points[0];
        assert!(tip.normalize().dot(crate::runner::forward(&r)) > 0.999);
    }

    #[test]
    fn ring_faces_up_and_surrounds_the_runner() {
        let mesh = ring_mesh();
        let tris: Vec<Vec3> = mesh.positions().collect();
        for t in tris.chunks(3) {
            assert!((t[1] - t[0]).cross(t[2] - t[0]).y > 0.0, "ring faces up");
        }
        assert!(
            tris.iter()
                .all(|p| p.y == 0.0 && p.length() > RUNNER_RADIUS)
        );
    }

    #[test]
    fn tall_block_hides_a_runner_behind_it() {
        let arena = Arena::from_ron(GREYBOX).unwrap();
        let world = arena.world().unwrap();
        let cam = camera(&arena, view_yaw(0));
        // Obstacle 0 is the 3 m centre block at the origin; the eye is on +X+Z.
        assert!(occluders(&world, &cam, &[Vec3::new(-1.3, 0.0, -1.3)]).contains(&0));
        // Open floor near the camera-side edge: nothing hides the runner.
        assert!(occluders(&world, &cam, &[Vec3::new(0.0, 0.0, 4.5)]).is_empty());
    }

    #[test]
    fn runner_stands_on_floor_facing_its_heading() {
        let m = runner_transform(Vec3::new(1.0, 0.5, -2.0), 0.0);
        assert_eq!(
            m.transform_point3(Vec3::new(0.0, -RUNNER_HEIGHT / 2.0, 0.0)),
            Vec3::new(1.0, 0.5, -2.0)
        );
        // Heading a quarter turn faces world -Z, as the controller's atan2(-z, x).
        let fwd =
            runner_transform(Vec3::ZERO, core::f32::consts::FRAC_PI_2).transform_vector3(Vec3::X);
        assert!(fwd.distance(Vec3::NEG_Z) < 1e-6);
    }

    #[test]
    fn mesh_and_controller_agree() {
        use crate::runner::{CAPSULE, VIEWS, wish_direction};
        assert_eq!(RUNNER_RADIUS, CAPSULE.radius);
        assert!((RUNNER_HEIGHT - 2.0 * (CAPSULE.half_height + CAPSULE.radius)).abs() < 1e-6);
        // Stick right is screen right, stick up is screen up.
        let arena = Arena::from_ron(GREYBOX).unwrap();
        assert_eq!(camera(&arena, view_yaw(0)).yaw, OrthoCamera::ISO_YAW);
        for v in 0..VIEWS {
            let cam = camera(&arena, view_yaw(v));
            let screen = |x: i8, y: i8| {
                let input = charcoal_core::InputFrame {
                    buttons: 0,
                    move_x: x,
                    move_y: y,
                };
                cam.view().transform_vector3(wish_direction(&input, v))
            };
            let right = screen(127, 0);
            assert!(
                right.x > 0.99 && right.y.abs() < 1e-5,
                "view {v}: {right:?}"
            );
            let up = screen(0, 127);
            assert!(up.y > 0.0 && up.x.abs() < 1e-5, "view {v}: {up:?}");
        }
    }
}
