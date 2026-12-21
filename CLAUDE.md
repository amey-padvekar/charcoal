# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Current state

M1 done except manual window checks; M2 (isometric greybox arena) built, its readability gate (ADR-0001 D4) awaits a human check; M3 (parkour controller) and M4 (chase rules) built, their playtests await a human. Next is M5, the couch game loop (ADR-0003, `docs/GAME_LOOP.md`). Code so far: `crates/charcoal-core` (fixed tick, PCG32 RNG, FNV-1a checksum, `InputFrame`, replay format, `Simulation` trait). `games/chase` holds the deterministic `ChaseSim` (`SimState` is the rollback snapshot; static world and tuning stay outside) and the cross-platform golden replay test (`tests/golden_replay.rs`: random input `chase.*`, and scripted `course.*` (grab, hang, climb), `walls.*` (wall-run, wall-jumps) and `tag.*` (a hand tag)). `games/chase/src/runner.rs` is the kinematic controller on capsule shape casts: camera-relative walk by default and sprint held (`walk_speed`, `sprint_speed`), variable jump (releasing early caps the rise at `jump_release_speed`; `Runner::jump_rising`), crouch held (`CROUCHED` capsule 1.0 m tall, `crouch_speed`; `Runner::crouched` stays low until there is room to stand, also for jumps) and slide on a crouch press at sprint speed (`Runner::slide_ticks`: locked direction, slows by `slide_decel`, up to `slide_max_ticks`), the action button by role (`runner::step(..., chasing)`; `Runner::action`: the evader jukes sideways, the chaser lunges with the arms out and then lies down to recover; cooldowns in tuning), landing roll (a big drop with crouch pressed just before keeps the speed; without it, `ActionKind::Stumble` slows the runner) (docs/MOVES.md); vaults and climbs only for obstacles standing on the floor, braking on sharp turns, gravity, collide-and-slide, slope-following ground movement with snap, jump with coyote time and input buffering, automatic vault over low thin obstacles and climb-up onto deeper or taller ones up to 1.6 m (path swept clear first, then a scripted rise-and-cross `PathMove` in `Runner::path`), ledge grab in the air with hang (`Runner::hang`; jump or holding toward the wall climbs, pushing away drops, jump while pushing away wall-jumps), wall-run while sprinting in the air beside a tall wall (`Runner::wall_run`, weak gravity, up to 0.75 s) and wall-jump from a wall-run, a hang or a wall touched in the air (once per wall until landing); tuning in `assets/tuning.ron` (versioned; `src/reload.rs` hot-reloads it in the running game from a checkout: a thread polls the file and the frame loop applies valid versions, rejected ones log a warning). Four isometric views (ADR-0002): the arena RON sets the starting `view`, `VIEW_LEFT_BIT`/`VIEW_RIGHT_BIT` orbit it on a press (animated render-side, sun fixed in the world); the view is `SimState`, and `runner::view_basis` maps the stick without trigonometry. The M3 moves are all in. `assets/arenas/training.ron` is the training course, one station per move (the last, a low bar, is slid under); `tests/training_course.rs` has a bot steer a runner through it with input only, checks every move happens in order, and compares checksums with `tests/golden/training.*`. A playtest remains. Regenerate fixtures only when the sim changes on purpose: `CHARCOAL_BLESS=1 cargo test -p chase --test golden_replay`, and commit them. `crates/charcoal-platform` wraps winit 0.30 (window, event loop, `Keyboard`, `App` trait) and gilrs 0.11 (`Gamepad` snapshots per frame, radial dead zone, passed to `App::frame`); winit and gilrs types never leave it, the renderer gets a `Window` that implements the `raw-window-handle` traits. `crates/charcoal-renderer` wraps wgpu 31: a lit scene pass (flat-shaded meshes from `MeshData::from_faces`, per-instance rigid transforms, depth buffer, one directional `Sun` with a 2048² shadow map, 3×3 PCF and normal-offset bias) seen through `OrthoCamera` (isometric yaw/pitch, widens to the window aspect); the game uploads meshes once with `add_mesh` and passes a `Scene` snapshot per frame; translucent instances draw last, farthest first; `Scene.lines` is an x-ray debug line overlay. `Scene.text` is HUD text (TS_ENGINE_LOOK.md §9): a UI pass draws it in cells over the finished frame in both looks, with its own atlas (`glyph::UI_CHARS`: printable ASCII and box drawing), on an opaque background; negative positions count from the right/bottom; UI cells scale with the output (`glyph::ui_cell`, about 32 rows) and `Renderer::ui_size` gives their grid. The glyph look (`Look::Glyph`, default; classic style of `docs/TS_ENGINE_LOOK.md`) renders the scene into cell-grid targets (3×3 samples per 8×14 px cell, lit colour plus normal and glyph material ID), then a CELL pass picks one glyph per cell from its material ramp (characters get silhouette outlines) and a GLYPH pass draws the atlas (`fontdue` + bundled DejaVu Sans Mono Bold in `crates/charcoal-renderer/assets/fonts/`). `Headless` renders without a window and reads the cell grid back; `games/chase/tests/golden_glyph.rs` compares it with a text snapshot (bless the same way; skips without a GPU). `crates/charcoal-math` re-exports glam built with `libm` + `scalar-math` (same glam as Rapier, so types are shared). `crates/charcoal-physics` is a static-only Rapier 0.36 world (`StaticWorld`: boxes, convex hulls, `cast_ray`, `sweep_capsule`, `capsule_penetrations`, `colliders_on_ray`, `collider_edges` for the debug overlay); Rapier types never leave it. `games/chase/src/arena.rs` loads the versioned RON arena (`assets/arenas/greybox.ron`: 24 x 24 m, the original 12 x 12 m layout in the middle and a mirrored ring of wall-run walls, low bars, platforms, vault walls, climb blocks and pillars around it); `tests/golden_arena.rs` checks ray casts bit for bit across platforms (bless the same way). `games/chase/src/view.rs` builds the greybox meshes and capsule runners, fits the shadow region to the arena and frames the shared follow camera (`follow_region`, `region_camera`: around both runners, between a 13 m region and the whole floor, eased in the game), lists obstacles that hide a runner (rays toward the eye) and the collider overlay lines; `height_ring` puts a ring (glyph `effect` material, wins any cell it touches) on the surface below each runner, tilted to it (render side only; obstacle poses come from `Obstacle::collider`). `games/chase/src/mannequin.rs` is the character stand-in until M6: 11 jointed boxes posed each frame from runner state (run cycle advanced by ground distance, jump, fall, vault, climb, hang, wall-run lean; render side only), with `hands` giving the hand tips. M4 started: `src/tag.rs` makes those hand tips the tag volumes (spheres swept from last tick against the evader's body capsule), checked every tick in `ChaseSim::step`; `Runner::phase` (run cycle, libm trig) and `SimState` `chaser`, `hands`, `tagged` are rollback state; F1 shows the chaser's hands. `src/rules.rs` is the match: `Rules` (16 chases of 60 s, 2 s ready; static like tuning) and `Match` in `SimState` (phase, roles, score, sudden death); `ChaseSim::new` is practice (bounds are invisible walls, nothing ends), `ChaseSim::new_match` plays a match (RNG coin toss for the first chaser; tags, leaving the bounds and the timer end chases, runners reset to the spawns). `Match` also keeps the evader's survival streak and per-runner `Stats` (longest evasion, fastest tag, near misses, moves); a hand within `tag::NEAR_MISS` that leaves again without touching is a near miss; a jump press once `Phase::Over`'s `wait` is up starts a rematch. All of it is `SimState`; the HUD shows streaks, near misses, a pulsing clock for the last 5 s and the post-match summary. `src/menu.rs` is the title screen (quick match of 6 chases, standard of 16, series best of 3 or 5 quick matches), controller assignment and pause: a state machine outside the sim, which is simply not stepped while a menu is up. Series wins are `Match::wins` under `Rules::best_of`. `tests/rollback.rs` holds the ADR-0003 guards (a restored `SimState` re-simulates identically after wrong predictions; a 9-tick rollback frame stays under 4 ms). `tests/full_match.rs` has a bot play a short match through sudden death and checks scores and `tests/golden/match.*`. `src/hud.rs` builds the HUD (framed panel: score, clock, roles, chase count or sudden death; last result and countdown between chases; the winner) as `charcoal_renderer::Text` cells, rebuilt each frame from `SimState`; the game also logs match events. `games/chase/src/main.rs` runs `ChaseSim` at a fixed 60 Hz and draws it interpolated in the greybox arena: `cargo run -p chase` (P1 WASD + Left Shift sprint + Space jump + C crouch + F action, P2 arrows + Right Shift + Enter + Right Ctrl + Right Alt; a first gamepad joins P2 and a second P1 by default, changed on the controllers screen; pads keep an id, and losing one pauses (stick or d-pad, South jumps, East crouches, West action, triggers sprint, shoulders orbit), Q/E orbit the camera 90°, G glyph/lit look, F1 collider overlay, Esc or Start pauses, Esc on the title quits; obstacles hiding a runner fade; frame rate logs once a second, `CHARCOAL_VSYNC=0` uncaps it, `CHARCOAL_ARENA=training` loads the training course in practice; the greybox opens on the title screen). Design documents:

- `docs/ARCHITECTURE.md` — Charcoal Engine architecture reference (the most game-specific and most recent plan).
- `docs/TECHNICAL_SPEC.md` — post-MVP vision of the general engine (originally named "Ember Engine"); superseded sections are marked.
- `docs/README.md` — overview and status. `docs/AGENTS.md` — rules for agents and contributors; follow them.
- `docs/adr/` — accepted architecture decisions. ADR-0003 reorders the roadmap: couch 1v1 and VS CPU first, online rollback after polish.
- `docs/MOVES.md` — every runner move (have, moveset 2 in progress, suggested), controls (walk default, sprint held, one action button by role: juke or lunge), costs and the arena pieces they need.
- `docs/GAME_LOOP.md` — the gameplay loop (chase, match, session, long term) for couch and VS CPU, quick and long sessions, pay once.
- `docs/TS_ENGINE_LOOK.md` — how the existing TypeScript Charcoal engine (private repo `amey-padvekar/charcoal-engine-ts`) renders its ASCII/glyph look; the target look, as a spec.

**Precedence:** `docs/adr/0001-resolve-doc-conflicts.md` is accepted and wins over older text. `docs/ARCHITECTURE.md` governs scope and the MVP, `docs/TS_ENGINE_LOOK.md` governs the look, `docs/TECHNICAL_SPEC.md` is the post-MVP vision. Key decisions: rollback multiplayer in scope from M1; MVP is the chase-tag game; glyph look (gated at M2); Windows + macOS with cross-play; compact `SimState` outside the ECS with Rapier static-only; no scripting language. If docs still disagree, flag it; do not resolve silently.

**Fresh start.** Write all code new in this repo. Do not copy or port code from the TypeScript engine, `../charcoal-rs-spike`, `../charcoal-engine` or any other sibling dir. `docs/TS_ENGINE_LOOK.md` is a behaviour spec for the look, not a source to translate.

## Commands

Toolchain is pinned in `rust-toolchain.toml` (1.97.1, minimal profile); rustup installs it on first use. CI (`.github/workflows/ci.yml`) runs the same three checks on `windows-latest` and `macos-latest` (x86-64 and ARM64, for cross-platform determinism).

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p charcoal-core <test_name>   # single test
cargo run -p chase                        # run the game
```

Commit `Cargo.lock`. Add dependencies in the crate that needs them, with a reason (`docs/AGENTS.md` §3).

## Determinism conventions (in code)

- Simulation code implements `charcoal_core::Simulation`; `run_replay` gives per-tick checksums.
- Randomness only from `Pcg32` held in sim state. Checksums only through `Checksum` (FNV-1a, explicit little-endian), never `std::hash::DefaultHasher`.
- Input enters the sim only as `InputFrame` (axes quantized to `i8`).
- `FixedClock` decides how many ticks run per frame; the sim never sees frame time.
- Workspace lint `clippy::iter_over_hash_type` flags hash-map iteration.

## Planned architecture (big picture)

Rust, 2D + 3D, with a visual editor. Stack: `wgpu`, `winit`, `bevy_ecs`, `glam`, `rapier2d`/`rapier3d`, `kira`, `egui` + `egui_dock`, `serde` + `ron`, `uuid`, `tracing`. Shaders in WGSL. Verify dependency versions when adding them.

Three products in one Cargo workspace (`docs/ARCHITECTURE.md` §5):
- **Runtime** — `crates/charcoal-*` (core, platform, math, ecs, scene, renderer, physics, audio, animation, input, assets, ui, debug, network, runtime, api).
- **Editor** — `editor/charcoal-editor*`.
- **Tools** — `tools/` (CLI, asset importer, shader compiler, packager).

Layering: Core → Runtime subsystems → `charcoal-api` (small public surface for game code) → Editor / Game client. The dependency table in `docs/ARCHITECTURE.md` §5.1 is the rule set; consult it before adding a crate dependency.

### Target game drives priorities

Charcoal exists to ship one game first: a 3D isometric parkour chase-tag game (`docs/ARCHITECTURE.md` §1.4). Consequences:
- **Determinism from M1.** Fixed 60 Hz tick, seeded RNG, no wall-clock time or unordered iteration in gameplay, Rapier `enhanced-determinism`. Rollback netcode (GGRS-style) sits on top. Retrofitting determinism is called out as the most expensive possible mistake.
- Custom kinematic character controller on Rapier queries; hand-bone hit volumes checked every fixed step.
- Orthographic isometric camera with occlusion fade and height cues.
- Match rules belong in game code on the public API, never in the engine.
- Deferred for the first game: 2D pipeline, tilemaps, streaming, full dockable editor. No scripting language: Lua is dropped, gameplay is Rust (ADR-0001 D8).

Build order and first-sprint definition of done: `docs/ARCHITECTURE.md` §11.1–11.2 (window + clear frame on Windows and macOS, fixed tick with render interpolation, an input recording made on one platform replaying on the other with identical per-tick checksums).

### Rendering look

The renderer targets the glyph look specified there: a 3D scene rendered to a small off-screen target, then converted by full-screen passes into a grid of coloured glyphs from a font atlas. Implement it new in wgpu from the spec. Build headless cell-grid snapshot tests early. Details: `docs/TS_ENGINE_LOOK.md`.

## Rules (from `docs/AGENTS.md` and `docs/ARCHITECTURE.md`)

- Code is authoritative for what exists; specs describe intent. On disagreement, explain the discrepancy instead of rewriting architecture.
- Runtime crates never depend on editor crates. No circular crate deps. Platform-specific code stays behind platform abstractions.
- Third-party types stay out of public APIs (game code uses `charcoal_physics::RigidBody`, never `rapier3d::RigidBody`).
- Gameplay/scene code never touches GPU resources. The renderer gets an extracted per-frame snapshot (separate render world).
- Editor-only state (selection, panels, undo) stays out of serialized runtime state.
- Persistent asset identity is UUID / typed `Handle<T>`, never absolute paths. Serialized formats are versioned; never serialize raw memory layouts.
- No blocking I/O or asset imports in the frame loop.
- No custom ECS, physics solver or GPU backend. Do not swap a chosen technology without explaining the trade-off and getting approval.
- Explain why before adding any new dependency.
- Completion report: what changed and why, files/crates changed, commands actually run with outcomes, known limitations, follow-ups. Never claim cross-platform, production-ready or performant from compiling a small example.
