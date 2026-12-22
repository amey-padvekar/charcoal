//! Headless glyph-look snapshot of the greybox arena (TS_ENGINE_LOOK.md §11).
//!
//! Renders the arena with two runners and their height rings off-screen, reads the cell grid back
//! and compares it with the committed text snapshot. Different GPUs may round
//! a few cells across a ramp step, so a small share of differing cells is
//! allowed. Without any GPU adapter the test is skipped, unless
//! `CHARCOAL_REQUIRE_GPU=1` is set (CI sets it, so a skip there fails).
//! Regenerate after an intended look change:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test golden_glyph`, then review the
//! text diff and commit it.

use std::fs;
use std::path::PathBuf;

use charcoal_math::Vec3;
use charcoal_renderer::{Headless, Instance, Look, Scene};
use chase::arena::{Arena, GREYBOX};
use chase::mannequin;
use chase::runner::{Runner, TUNING, Tuning};
use chase::view;

/// Largest share of cells allowed to differ from the snapshot.
const TOLERANCE: f64 = 0.02;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/glyph_greybox.txt")
}

#[test]
fn greybox_glyph_grid_matches_snapshot() {
    // 160 x 56 cells of 8 x 14 px.
    let mut gpu = match Headless::new(1280, 784, &view::glyph_materials()) {
        Ok(gpu) => gpu,
        Err(e) => {
            assert!(
                std::env::var_os("CHARCOAL_REQUIRE_GPU").is_none(),
                "no GPU adapter, but CHARCOAL_REQUIRE_GPU is set: {e}"
            );
            eprintln!("skipped: no GPU adapter ({e})");
            return;
        }
    };
    let arena = Arena::from_ron(GREYBOX).unwrap();
    let world = arena.world().unwrap();

    let tuning = Tuning::from_ron(TUNING).unwrap();
    let mut instances: Vec<Instance> = view::arena_parts(&arena, &tuning)
        .into_iter()
        .map(|p| Instance {
            mesh: gpu.add_mesh(&p.mesh),
            transform: p.transform,
            color: p.color,
            material: p.material,
        })
        .collect();
    // One runner in the open, one hidden behind the tall centre block.
    let feet = [Vec3::new(-4.5, 0.0, 4.0), Vec3::new(-1.3, 0.0, -1.3)];
    // The game's follow camera, framing both runners.
    let (center, half) = view::follow_region(&arena, &feet);
    let camera = view::region_camera(&arena, center, half, chase::runner::view_yaw(arena.view));
    for i in view::occluders(&world, &camera, &feet) {
        instances[i + 2].color[3] = view::FADED_ALPHA;
    }
    let ring = gpu.add_mesh(&view::ring_mesh());
    instances.extend(feet.iter().map(|f| Instance {
        mesh: ring,
        transform: view::height_ring(&world, *f).unwrap(),
        color: [0.95, 0.55, 0.15, 1.0],
        material: view::MARKER,
    }));
    // Mannequins: the open one mid-sprint, the hidden one standing.
    let bones: Vec<_> = mannequin::meshes()
        .iter()
        .map(|m| gpu.add_mesh(m))
        .collect();
    for (f, speed) in feet.iter().zip([tuning.sprint_speed, 0.0]) {
        let r = Runner {
            feet: *f,
            velocity: Vec3::new(speed, 0.0, 0.0),
            grounded: true,
            ..Runner::default()
        };
        let pose = mannequin::pose(&r, 0.25, &tuning);
        instances.extend(
            mannequin::transforms(&r, *f, &pose)
                .into_iter()
                .zip(&bones)
                .map(|(transform, mesh)| Instance {
                    mesh: *mesh,
                    transform,
                    color: [0.95, 0.55, 0.15, 1.0],
                    material: view::RUNNER,
                }),
        );
    }

    let grid = gpu.cells(&Scene {
        clear: [0.02, 0.024, 0.04, 1.0],
        camera: charcoal_renderer::Camera::Ortho(camera),
        sun: view::sun(&arena),
        look: Look::Glyph,
        instances: &instances,
        lines: &[],
        // Runs the HUD pass too; the cell snapshot is the world grid, so it stays the same.
        text: &[charcoal_renderer::Text {
            col: -12,
            row: 0,
            text: "┌ HUD 0:20 ┐".into(),
            color: [1.0; 4],
        }],
    });
    assert_eq!((grid.cols, grid.rows), (160, 56));
    let got = grid.text();
    assert!(
        // '|' appears only as a character outline; the ramps never use it.
        got.contains('|'),
        "runner outlines are drawn"
    );

    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        fs::write(fixture(), &got).unwrap();
        return;
    }
    let expected =
        fs::read_to_string(fixture()).expect("missing snapshot; run with CHARCOAL_BLESS=1");
    // Compare cells, ignoring line-ending differences from checkouts.
    let cells = |s: &str| s.lines().flat_map(str::chars).collect::<Vec<_>>();
    let (a, b) = (cells(&got), cells(&expected));
    assert_eq!(a.len(), b.len(), "grid size changed");
    let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    let share = differ as f64 / a.len() as f64;
    assert!(
        share <= TOLERANCE,
        "{differ} of {} cells differ from the snapshot ({:.1} %); got:\n{got}",
        a.len(),
        share * 100.0
    );
}
