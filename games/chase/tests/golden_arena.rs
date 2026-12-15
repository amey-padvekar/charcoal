//! Cross-platform determinism of arena collision queries (ADR-0001 D5, D6).
//!
//! Casts a fixed fan of rays into the greybox arena and hashes every hit
//! bit for bit. CI runs this on Windows x86-64 and macOS ARM64; a pass on
//! both means Rapier answers the controller's queries identically.
//!
//! Regenerate only when the arena or the ray set changes on purpose:
//! `CHARCOAL_BLESS=1 cargo test -p chase --test golden_arena`

use std::fs;
use std::path::PathBuf;

use charcoal_core::Checksum;
use charcoal_math::Vec3;
use chase::arena::{Arena, GREYBOX};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/arena_rays.checksum")
}

/// Rays on a 0.25 m grid over the whole floor, straight down and at two
/// slants, so box tops, box sides and both ramp slopes all get hit.
fn ray_checksum(arena: &Arena) -> (u64, u32) {
    let world = arena.world().unwrap();
    let dirs = [
        Vec3::NEG_Y,
        Vec3::new(0.5, -1.0, 0.3).normalize(),
        Vec3::new(-0.4, -1.0, -0.6).normalize(),
    ];
    let mut sum = Checksum::new();
    let mut hits = 0;
    for ix in -26..=26 {
        for iz in -26..=26 {
            let origin = Vec3::new(ix as f32 * 0.25, 8.0, iz as f32 * 0.25);
            for dir in dirs {
                match world.cast_ray(origin, dir, 20.0) {
                    Some(hit) => {
                        hits += 1;
                        sum.write_u8(1);
                        sum.write_f32(hit.distance);
                        for c in hit.normal.to_array() {
                            sum.write_f32(c);
                        }
                    }
                    None => sum.write_u8(0),
                }
            }
        }
    }
    (sum.finish(), hits)
}

#[test]
fn arena_ray_hits_match_on_this_platform() {
    let arena = Arena::from_ron(GREYBOX).unwrap();
    let (sum, hits) = ray_checksum(&arena);
    assert!(
        hits > 5000,
        "most rays should hit the floor or an obstacle, got {hits}"
    );
    let got = format!("{sum:016x}\n");
    if std::env::var_os("CHARCOAL_BLESS").is_some() {
        fs::write(fixture(), &got).unwrap();
        return;
    }
    let expected =
        fs::read_to_string(fixture()).expect("missing fixture; run with CHARCOAL_BLESS=1");
    assert_eq!(
        got, expected,
        "arena ray casts differ from the committed fixture"
    );
}

#[test]
fn ramp_slope_is_halfway_up_at_its_middle() {
    let arena = Arena::from_ron(GREYBOX).unwrap();
    let world = arena.world().unwrap();
    // Ramp centred at (3.5, 0.75, 0.5), 1.5 m tall: its middle is 0.75 m up.
    let hit = world
        .cast_ray(Vec3::new(3.5, 5.0, 0.5), Vec3::NEG_Y, 10.0)
        .unwrap();
    assert!((5.0 - hit.distance - 0.75).abs() < 1e-4);
    // The yawed copy slopes the other way: higher at lower z.
    let high = world
        .cast_ray(Vec3::new(-3.5, 5.0, -1.0), Vec3::NEG_Y, 10.0)
        .unwrap();
    let low = world
        .cast_ray(Vec3::new(-3.5, 5.0, 0.0), Vec3::NEG_Y, 10.0)
        .unwrap();
    assert!(high.distance < low.distance);
}
