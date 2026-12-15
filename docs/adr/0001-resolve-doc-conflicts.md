# ADR-0001: Resolve conflicts between the planning documents

**Status:** Accepted (2026-12-15)
**Date:** 2026-12-15
**Deciders:** Project owner

## Context

Five planning documents describe Charcoal, and they were written at different times for different goals:

| Document | Goal it describes |
| --- | --- |
| `TECHNICAL_SPEC.md` (and the identical `Charcoal_Engine_Technical_Spec.docx`), `README.md`, `AGENTS.md` | A general-purpose 2D/3D engine with a full editor. Single-player first; networking deferred. MVP: Windows editor, 2D platformer and 3D exploration demos. |
| `ARCHITECTURE.md` | The same engine, but built to ship one game first: a 3D isometric parkour chase-tag game with online rollback multiplayer and VS CPU. |
| `TS_ENGINE_LOOK.md` | How the existing TypeScript engine renders its glyph (ASCII) look, and that the Rust engine should reproduce it. |

They agree on the stack (Rust, wgpu, winit, bevy_ecs, Rapier, kira, egui, mlua, serde/RON), the crate layering, runtime/editor separation, UUID asset identity and versioned formats. They disagree on five points:

1. **Which document sets priorities.** Each claims to be the architecture baseline.
2. **Networking.** `TECHNICAL_SPEC.md` §4.14 and §14 and `AGENTS.md` §7 defer multiplayer. `ARCHITECTURE.md` §1.4, §3.14 and §10 make rollback netcode P0, designed in from M1.
3. **MVP.** `TECHNICAL_SPEC.md` §12 and `README.md` want an authoring-to-export workflow with two demos. `ARCHITECTURE.md` §10 wants the chase-tag game, with the full editor, Lua and 2D left out.
4. **Renderer look.** `ARCHITECTURE.md` §3.3 plans a conventional lit/PBR 3D renderer and never mentions glyphs. `TS_ENGINE_LOOK.md` says the Rust engine should reproduce the glyph look on purpose.
5. **Initial platforms.** `README.md` and `TECHNICAL_SPEC.md` §1.1: Windows first. `ARCHITECTURE.md` §10 and §11.2: Windows and macOS (macOS is the development machine). `ARCHITECTURE.md` §12 and §15: Windows and Linux.

A sixth point follows from point 2. Rollback needs cheap save and restore of simulation state, which conflicts with `ARCHITECTURE.md` §3.4 ("the ECS is the primary world representation") if every rollback has to snapshot the ECS world and a Rapier world.

`AGENTS.md` §1 says conflicts must be raised and resolved explicitly, not silently. This ADR does that.

## Decision

### D1. Document precedence

`ARCHITECTURE.md` sets priorities, scope and the MVP. `TS_ENGINE_LOOK.md` sets the rendering look. `TECHNICAL_SPEC.md` becomes the **post-MVP vision**: its subsystem descriptions and engineering standards still apply wherever they do not contradict `ARCHITECTURE.md` or this ADR. `AGENTS.md` rules stay binding, with the scope amendment in D2. Where documents still disagree, the newer ADR wins.

### D2. Networking is in scope from M1

Rollback netcode over a deterministic 60 Hz simulation is P0, as in `ARCHITECTURE.md` §1.4. Determinism is a design rule from M1, not a later feature. Amend `TECHNICAL_SPEC.md` §4.14 and §14 and the multiplayer line in `AGENTS.md` §7. Server-authoritative MMO-style networking stays out of scope.

### D3. The MVP is the chase-tag game

The MVP is `ARCHITECTURE.md` §10: one full match playable online or against the CPU, in a standalone build. The 2D platformer, 3D exploration demo, general dockable editor and 2D pipeline move to post-MVP. Scripting is dropped (D8). The engine grows only as far as the game needs. Match rules live in a game crate on the public API, never in engine crates.

### D4. The glyph renderer is the game's look (gated)

The game uses the glyph look from `TS_ENGINE_LOOK.md`. The conventional mesh renderer in `ARCHITECTURE.md` §3.3 becomes the **scene pass** that feeds the glyph passes, not a separate final look. Scope it to what the glyph chain needs: lit colour, a normal plus material-ID target, shadows, skinned meshes. PBR stays post-MVP, as `ARCHITECTURE.md` §10 already says.

**Gate:** M2 builds the lit scene pass first, because the glyph passes need it anyway. Check readability on that greybox (isometric camera, two capsules on a 12 x 12 m arena, drop shadows, height rings, occlusion fade), then add the glyph passes and check again. If players cannot read height and a hand tag at gameplay distance in the glyph version, reopen D4. The fallback is the lit renderer that already exists at that point, with the glyph look kept for menus or a style option.

### D7. Fresh start: no code reuse

All code is written new in this repository. Nothing is copied or ported from the TypeScript engine (`charcoal-engine-ts`), `charcoal-rs-spike` or other earlier experiments. `TS_ENGINE_LOOK.md` is a behaviour specification of the target look (passes, glyph sets, tuning values), not source code to translate. Its section 11 ("Notes for the Rust port") is read as design guidance only.

### D8. No scripting language; Lua is dropped

Lua and `mlua` are removed from the plan, not deferred. All gameplay code is Rust, in a game crate on the public API. Fast iteration comes from hot-reloading RON tuning data, which `ARCHITECTURE.md` M3 already plans. Keeping gameplay in Rust also keeps every line of simulation code under the D6 determinism rules, with no VM state to snapshot on rollback. No `charcoal-scripting` crate is created.

If modders or designers later need scripting, open a new ADR. The candidates to compare then are WASM (`wasmtime`: sandboxed, any source language, snapshotable linear memory) and Rhai (pure Rust, simplest embed). This supersedes `TECHNICAL_SPEC.md` §4.11 and `ARCHITECTURE.md` §3.11, and the Lua rows in `ARCHITECTURE.md` §6 and §15.

### D5. Platforms: macOS and Windows, with cross-play

MVP builds and CI target **Windows and macOS**. macOS is the development machine; Windows is the main player platform. Linux is P1, after the MVP. Online play between Windows and macOS is required, so **cross-platform determinism** (x86-64 against ARM64) is an M1 requirement. The M1 acceptance test becomes: an input recording made on one platform replays on the other with identical per-tick checksums. Fix `ARCHITECTURE.md` §12 and §15 and `TECHNICAL_SPEC.md` §1.1 and §16 to match.

### D6. Simulation state lives outside the ECS and outside Rapier

The rollback source of truth is a compact, plain `SimState`: the two active players' kinematic and animation state, chase timer, score, roles and RNG seed. `step(state, inputs) -> state` runs headless at a fixed 60 Hz. Rapier holds only the **static** arena colliders and is used as a query pipeline for the kinematic controller's shape casts; it holds no dynamic bodies, so it never needs to be snapshotted. The ECS holds presentation, scene and editor-facing data, and reads from `SimState` each frame. This narrows `ARCHITECTURE.md` §3.4 for the gameplay simulation only; the ECS remains the world representation for everything else.

Determinism rules for sim code: fixed timestep, seeded RNG, no wall-clock time, no unordered iteration (no `HashMap` iteration), and portable float maths for transcendentals (no platform `sin`/`cos`, no implicit FMA). Rapier uses `enhanced-determinism`.

## Options Considered

### Option A: Game-first (`ARCHITECTURE.md`) with the glyph look, cross-play and a small sim state (chosen)

| Dimension | Assessment |
| --- | --- |
| Complexity | High early: determinism and rollback from M1 |
| Cost | About 10 to 11 months solo to the MVP (`ARCHITECTURE.md` §11), plus the renderer port |
| Scalability | Rollback is cheap because only 2 players move and the arena is static |
| Familiarity | The glyph look is fully specified and was validated in an earlier engine, but the Rust implementation is new; rollback netcode is new |

**Pros:** every engine feature is tested by a real game; determinism is built in, not retrofitted; the renderer targets a look the owner already approved; snapshots stay small.
**Cons:** the general editor and 2D wait until after the MVP; cross-platform float determinism needs discipline from the first line of sim code; the glyph look carries a readability risk for a fast competitive game.

### Option B: Engine-first (`TECHNICAL_SPEC.md`), game later

| Dimension | Assessment |
| --- | --- |
| Complexity | Medium per milestone, high overall: many subsystems with no driving use case |
| Cost | About 40 weeks to an engine MVP (`TECHNICAL_SPEC.md` §13), then the game on top |
| Scalability | Fine for single-player; networking retrofitted later |
| Familiarity | Conventional engine path |

**Pros:** a general engine and editor sooner; simpler early milestones.
**Cons:** `ARCHITECTURE.md` §11.1 calls retrofitting determinism the most expensive mistake this project can make; the editor, 2D and Lua work does not ship the game; nothing validates the features.

### Option C: Game-first, conventional lit renderer

Same as A, but drop the glyph look.

**Pros:** easiest height and tag readability; well-trodden renderer.
**Cons:** throws away the approved art direction; generic look. Kept as the D4 fallback.

### Option D: Game-first, Windows-only MVP, no cross-play

**Pros:** no ARM/x86 determinism problem; simplest CI.
**Cons:** the development machine is macOS, so local testing of the shipping build is not possible; adding cross-play later means auditing every sim maths path.

## Trade-off Analysis

The deciding factor is the cost of retrofitting. Determinism, the snapshot model and cross-platform float behaviour are cheap to design in at M1 and very expensive to add after the controller, animation and AI exist. That favours A over B and D. The renderer choice is the opposite case: the glyph passes are costly to build but cheap to check on the M2 greybox, so D4 is gated on that check instead of being decided on taste alone. D6 gives up a single uniform world model in exchange for snapshots that are one small clone, and for keeping Rapier's internal state out of rollback completely.

## Consequences

- **Easier:** rollback and desync detection (small `SimState`, per-tick checksums); headless CI tests of the simulation; scope decisions, since each feature is judged against the game.
- **Harder:** every sim maths path must stay portable; sim code cannot use ECS queries directly; the general editor and 2D are deferred about a year.
- **Revisit:** D4 after the readability prototype; D6 if the game ever needs dynamic physics bodies (thrown objects, moving platforms) inside the simulation; Linux priority after the MVP; whether `TECHNICAL_SPEC.md` gets rewritten as a vision document or replaced.

## Action Items

1. [x] Owner accepted D1 to D8 on 2026-12-15.
2. [x] Add a note at the top of `TECHNICAL_SPEC.md` and `README.md` pointing to this ADR and stating that `ARCHITECTURE.md` governs the MVP.
3. [x] Amend the multiplayer line in `AGENTS.md` §7 and `TECHNICAL_SPEC.md` §4.14 and §14 (D2).
4. [x] Fix the platform lists in `ARCHITECTURE.md` §12 and §15 and `TECHNICAL_SPEC.md` §1.1 and §16 (D5).
5. [x] Add the glyph renderer and the readability gate to `ARCHITECTURE.md` §3.3 and §10 (D4).
6. [x] Add `SimState`, the static-only Rapier use and the determinism rules to `ARCHITECTURE.md` §3.4, §3.6 and §7 (D6).
7. [ ] Run the readability check on the M2 greybox, lit version then glyph version (D4 gate).
8. [x] Change the M1 acceptance test to a cross-platform replay (D5).
9. [x] Remove Lua, `mlua` and `charcoal-scripting` from `ARCHITECTURE.md` §3.11, §5, §6, §8 and §15, `TECHNICAL_SPEC.md` §4.11, §6, §7 and §12, and `README.md` (D8).
