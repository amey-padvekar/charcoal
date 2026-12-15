# Charcoal Engine --- Technical Specification

**Document status:** Initial architecture baseline\
**Project type:** Rust-based, cross-platform 2D and 3D game engine with
a visual editor\
**Working name:** Charcoal Engine\
**Primary objective:** Build a modular engine and editor suitable for
developing and shipping indie games.

> **Status (ADR-0001):** This document is the **post-MVP vision** of the
> general engine. `ARCHITECTURE.md` governs priorities, scope and the
> MVP (the chase-tag game); `TS_ENGINE_LOOK.md` governs the rendering
> look. Where this document disagrees with them or with
> `adr/0001-resolve-doc-conflicts.md`, they win. Sections marked
> *Superseded* are kept for the long-term vision only.

## 1. Product vision

Charcoal Engine is a Rust game-development platform with two-dimensional
and three-dimensional game support, a standalone runtime, and a full
visual editor. The editor is a development tool; exported games must run
without the editor installed.

The engine should provide: - A productive visual workflow for scenes,
entities, components, assets, materials, animation, and debugging. - A
shared foundation for 2D and 3D rather than two unrelated engines. - A
stable public API that hides implementation details and third-party
library types. - A practical asset-import, hot-reload, build, and
packaging pipeline. - Cross-platform architecture with Windows as the
first delivery target.

### 1.1 Initial platform priorities

  ------------------------------------------------------------------------
  Platform                                  Priority Notes
  --------------------- ---------------------------- ---------------------
  Windows                                         P0 First editor and
                                                     game-export target

  Linux                                           P1 Runtime and editor
                                                     support after core
                                                     foundation

  macOS                                           P0 Runtime and editor
                                                     support after core
                                                     foundation

  WebAssembly                                     P2 Evaluate after
                                                     renderer and platform
                                                     abstractions
                                                     stabilize

  Android                                         P3 Later platform;
                                                     validate input,
                                                     lifecycle, and
                                                     packaging
                                                     requirements first
  ------------------------------------------------------------------------

These are roadmap priorities, not claims that every subsystem already
supports every platform.

> *Superseded in part (ADR-0001 D5):* the MVP targets Windows and macOS
> together, with cross-play between them. macOS is the development
> machine. Linux follows after the MVP.

## 2. Architectural principles

1.  **Runtime/editor separation:** exported games never depend on editor
    crates.
2.  **Modular crates:** each subsystem has explicit ownership and narrow
    interfaces.
3.  **Data-oriented gameplay:** use an established ECS implementation
    initially.
4.  **Renderer independence at the API boundary:** gameplay and scene
    code should not depend on low-level GPU objects.
5.  **2D and 3D share foundations:** time, input, assets, ECS, scenes,
    audio, and lifecycle are shared; rendering and physics expose
    dimension-specific functionality where necessary.
6.  **Stable asset identity:** reference assets by UUID/handle, not
    fragile absolute paths.
7.  **Versioned project data:** serialized formats must support
    validation and migrations.
8.  **Observable systems:** logging, diagnostics, profiling, and
    actionable errors are first-class features.
9.  **Incremental delivery:** build vertical slices and working examples
    before adding advanced features.
10. **Third-party containment:** wrap external libraries behind
    Charcoal-owned interfaces where practical.

## 3. High-level system architecture

The product is divided into four logical layers.

### 3.1 Engine Core

Owns foundational services: - Application lifecycle and frame
scheduling - Time and fixed-step clock - Logging, diagnostics, and error
types - Event/message infrastructure - Task execution and background
work - Configuration and platform capability reporting - Math and common
identifiers

### 3.2 Engine Runtime

Owns systems required to execute a game: - ECS and world state - Scene
loading and transitions - Renderer and render extraction - Physics -
Input - Audio - Animation - Runtime asset access - In-game UI -
Rollback networking (ADR-0001 D2) - Navigation and AI

### 3.3 Engine API

Provides the stable developer-facing surface: - `App`, `Game`, `World`,
`Entity`, typed component access - Asset handles and loading APIs -
Input/action mapping APIs - Scene and resource APIs - Logging and
diagnostics - A curated prelude

The public API should not expose `wgpu`, `rapier`, `bevy_ecs`, or other
implementation-specific types as mandatory user-facing types.

### 3.4 Editor

A separate application that hosts and controls the runtime: - Project
manager - Scene and hierarchy editor - Inspector and component editing -
Asset browser and import pipeline - Game preview / play mode - Material,
animation, and UI tools - Console, profiler, and physics debugger -
Build and export workflow

The editor may depend on runtime and editor-specific crates. Runtime
crates must never depend on editor crates.

## 4. Subsystem architecture

### 4.1 Core

Responsibilities: - Startup/shutdown lifecycle - Main-loop
coordination - Frame and fixed-step clocks - Structured logging and
diagnostics - Engine-wide event types - Task scheduling interfaces -
Configuration and error reporting

Keep the core small. Do not turn it into a miscellaneous crate for
unrelated functionality.

### 4.2 Platform and windowing

Use `winit` for window creation and event handling, with
`raw-window-handle` where integration requires it.

Responsibilities: - Window creation, resize, focus, close, DPI, and
input events - Platform capability abstraction - Monitor and display
information - OS-specific integration behind platform modules

Keep OS-specific code out of gameplay and scene crates.

### 4.3 Renderer: shared foundation, 2D and 3D paths

Use `wgpu` as the initial GPU abstraction.

Shared renderer responsibilities: - GPU device/queue and surface
lifecycle - Resource creation and lifetime tracking - Shader and
pipeline management - Render graph or explicit render-pass
orchestration - Texture, buffer, sampler, and material resource
management - Resize and device-loss handling where supported - Render
diagnostics

2D feature path: - Sprites and sprite batching - Cameras and coordinate
transforms - Tilemaps - Text rendering - 2D lights and shadows as a
later capability - Particles and 2D debug drawing

3D feature path: - Meshes and model loading - Materials and physically
based rendering foundation - Cameras and lights - Shadow mapping -
Frustum culling and visibility - Skeletal animation integration - 3D
debug drawing

The renderer should consume render data extracted from the world. Avoid
making ECS storage itself the renderer's internal resource model.

### 4.4 ECS

Use `bevy_ecs` initially rather than creating a custom ECS.

Responsibilities: - Entity and component storage - Systems and
schedules - Resource access - Change detection where useful - System
ordering and parallel execution where safe

Define Charcoal-facing wrappers and conventions so the engine can evolve
without requiring game projects to understand ECS internals. Do not
promise parallel execution for systems with conflicting access.

### 4.5 Scene and world

Responsibilities: - Scene serialization and loading - Entity hierarchy
and parent-child relationships - Transform propagation - Scene
instantiation and transitions - Prefabs and reusable entity
compositions - Multiple worlds or isolated runtime contexts where
required - Scene validation and migration

The scene model should be independent of editor selection state and
viewport state.

### 4.6 Physics

Use `rapier2d` and `rapier3d` behind Charcoal-owned physics interfaces.

Initial capabilities: - Rigid bodies - Colliders - Collision and trigger
events - Ray casts and shape queries - Physics materials - Debug
visualization

Use a fixed physics timestep. Establish clear ownership of transforms
and define how physics results are synchronized back to the ECS. Avoid
hidden frame-order dependencies.

### 4.7 Input

Responsibilities: - Keyboard, mouse, and gamepad input - Action maps and
named actions - Rebinding - Input contexts and priority - Per-frame
state and edge-triggered events

Gameplay should query actions rather than hard-code physical keys
wherever possible.

### 4.8 Audio

Use `kira` as the initial audio backend behind an Charcoal audio API.

Initial capabilities: - Play, pause, stop, and volume controls -
One-shot and looping sounds - Spatial audio foundation for 3D - Audio
buses/groups and basic mixing - Asset streaming where appropriate

### 4.9 Animation

Responsibilities: - 2D sprite animation - 3D skeletal animation -
Animation clips and blending - State-machine foundation - Root motion as
a later feature - Editor timeline and preview integration

### 4.10 Asset pipeline

Responsibilities: - Import and validation - Stable UUID assignment -
Source metadata and import settings - Dependency tracking - Content
hashing and cache invalidation - Asynchronous loading - Hot reload -
Runtime-ready asset representation

Initial import targets: - PNG/JPEG textures - WAV/OGG audio - GLB/glTF
models - Common shader source formats - Fonts and basic text assets

Do not serialize raw Rust struct memory as an asset format. Use
explicit, versioned serialization and runtime-specific derived data.

### 4.11 Scripting (dropped)

No scripting language (ADR-0001 D8). Gameplay code is Rust, in a game
crate on the public API. Iteration comes from hot-reloading RON tuning
data. A future scripting layer needs a new ADR; the candidates to
compare are WASM and Rhai.

### 4.12 UI

Keep two distinct concepts: - **Editor UI:** built with `egui` and
`egui_dock` initially. - **In-game UI:** a runtime UI system with its
own layout, input, styling, and rendering integration.

Do not make game UI depend on editor widgets.

### 4.13 Navigation and AI

Later-phase capabilities may include navigation meshes, pathfinding,
steering, behavior trees, and utility AI. Keep these out of the initial
MVP unless a demo requires them.

### 4.14 Networking

Rollback netcode over a deterministic fixed-step simulation is P0 and
designed in from M1 (ADR-0001 D2; `ARCHITECTURE.md` §3.14).
Server-authoritative MMO-style networking stays out of scope.

### 4.15 Debugging and profiling

Initial tools: - Structured console and log filtering - Frame-time and
FPS display - Entity and component counts - Draw-call and resource
diagnostics - Physics debug rendering - Scene validation messages -
Basic memory/resource tracking

GPU timing and deep profiling depend on backend/platform support and
should be added incrementally.

### 4.16 Build and packaging

Responsibilities: - Project validation - Target selection - Asset
cooking/bundling - Shader compilation or validation - Runtime
configuration - Standalone executable packaging - Build logs and
reproducible build metadata

An exported game must not require the editor to run.

## 5. Editor architecture

### 5.1 Initial technology

-   `egui` for editor UI
-   `egui_dock` for dockable panels
-   Shared editor services for selection, commands, project state, and
    asset operations

### 5.2 Main panels

-   Project Manager
-   Scene Viewport
-   Hierarchy
-   Inspector
-   Asset Browser
-   Game View
-   Console
-   Profiler
-   Physics Debugger
-   Material Editor
-   Animation Editor
-   Build Manager

These panels can be delivered incrementally; they are not all MVP
requirements.

### 5.3 Editing model

-   Drag-and-drop assets into scenes
-   Entity selection and multi-selection
-   Transform gizmos
-   Component add/remove/edit
-   Undo/redo using a command pattern
-   Scene save/revert
-   Dockable and persistent layouts
-   Clear dirty-state indicators

### 5.4 Edit mode and play mode

Play mode must run in an isolated runtime world or a well-defined
snapshot/clone. Runtime changes should not silently overwrite the
authoring scene. Stopping play mode should restore the edit state unless
the user explicitly applies changes through a designed workflow.

## 6. Proposed Cargo workspace

``` text
charcoal/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── crates/
│   ├── charcoal-core/
│   ├── charcoal-platform/
│   ├── charcoal-math/
│   ├── charcoal-ecs/
│   ├── charcoal-scene/
│   ├── charcoal-renderer/
│   ├── charcoal-physics/
│   ├── charcoal-audio/
│   ├── charcoal-animation/
│   ├── charcoal-input/
│   ├── charcoal-assets/
│   ├── charcoal-ui/
│   ├── charcoal-debug/
│   ├── charcoal-network/
│   ├── charcoal-runtime/
│   └── charcoal-api/
├── editor/
│   ├── charcoal-editor/
│   ├── charcoal-editor-ui/
│   ├── charcoal-editor-assets/
│   └── charcoal-editor-debugger/
├── tools/
│   ├── charcoal-cli/
│   ├── asset-importer/
│   ├── shader-compiler/
│   └── game-packager/
├── templates/
│   ├── empty-project/
│   ├── 2d-project/
│   └── 3d-project/
├── examples/
│   ├── hello-world/
│   ├── 2d-platformer/
│   └── 3d-exploration/
├── tests/
│   ├── integration/
│   ├── physics/
│   ├── rendering/
│   └── editor/
└── docs/
    ├── architecture/
    ├── api/
    ├── tutorials/
    └── development/
```

Crates should be created when there is a real ownership boundary, not
merely to maximize crate count. The workspace above is a target
organization; early prototypes may begin with fewer crates and split
when boundaries become clear.

## 7. Technology choices

  -----------------------------------------------------------------------
  Area                    Initial choice          Rationale / boundary
  ----------------------- ----------------------- -----------------------
  Language                Rust                    Core implementation
                                                  language

  GPU                     `wgpu`                  Cross-platform graphics
                                                  abstraction

  Windowing               `winit`                 Window and event
                                                  handling

  ECS                     `bevy_ecs`              Mature ECS foundation

  Math                    `glam`                  Common vector/matrix
                                                  types internally

  Physics                 `rapier2d`, `rapier3d`  Separate 2D/3D physics
                                                  backends

  Audio                   `kira`                  Audio playback and
                                                  control

  Editor UI               `egui`, `egui_dock`     Immediate-mode editor
                                                  interface

  Serialization           `serde`, `ron`          Versionable project
                                                  data

  IDs                     `uuid`                  Stable asset/entity
                                                  identifiers where
                                                  appropriate

  File watching           `notify`                Asset hot reload

  Images                  `image`                 Common image import

  Models                  `gltf`                  glTF/GLB import

  Compression             `zstd`                  Optional cooked-asset
                                                  compression

  Logging                 `tracing`               Structured diagnostics

  Errors                  `thiserror`, `anyhow`   Typed library errors
                                                  and application context

  CLI                     `clap`                  Project/build tooling

  Async/runtime           Selective use           Avoid introducing an
                                                  async runtime without a
                                                  clear need
  -----------------------------------------------------------------------

Pin compatible dependency versions, commit `Cargo.lock` for
applications/tools, and review upstream breaking changes deliberately.
Verify current crate versions and platform support during implementation
rather than copying stale version numbers into this architecture
document.

## 8. Runtime execution model

A typical frame follows this conceptual sequence:

1.  Poll platform events.
2.  Update input state and dispatch input events.
3.  Advance frame clock and clamp unusually large frame deltas.
4.  Run gameplay/update systems.
5.  Run physics at a fixed timestep, potentially with multiple catch-up
    steps.
6.  Synchronize physics results and transforms.
7.  Advance animation and other time-dependent systems in a documented
    order.
8.  Extract render data from the world.
9.  Execute render passes and present the frame.

Use a fixed physics timestep near 1/60 second as an initial default.
Rendering may run at a variable rate and interpolate between physics
states. Clamp excessive frame delta (for example, around 250 ms) to
avoid pathological catch-up after pauses or debugger stops. These are
starting defaults and must be validated with profiling and gameplay
tests.

### 8.1 Threading model

-   Main thread: window events, input integration, GPU submission,
    presentation, and APIs that require main-thread affinity.
-   Worker pool: eligible ECS systems, asset processing, decompression,
    and background jobs.
-   IO workers: file reads and asset discovery.
-   Audio: backend-managed audio thread or callback.
-   GPU: asynchronous device execution.

Never assume all ECS systems can execute in parallel. Respect data
access conflicts and explicit ordering.

## 9. Resource and asset lifecycle

A resource may move through the following conceptual states:

`Unloaded → Loading → Ready → InUse → Released`

Use typed handles and explicit ownership/lifetime rules. Define behavior
for: - Failed imports - Missing dependencies - Asset reload while
referenced - Scene unload - Duplicate imports - Cache invalidation -
Shutdown with background tasks still running

Use stable UUIDs for asset identity. File paths are locations, not
identity. Asset metadata should include a schema version and import
settings.

## 10. Game project format

Suggested project layout:

``` text
MyGame/
├── project.charcoal
├── Assets/
├── Scenes/
├── Prefabs/
├── Settings/
├── Builds/
└── .charcoal/
    ├── AssetDatabase/
    ├── Imported/
    ├── Cache/
    └── Logs/
```

`project.charcoal` should contain project identity, schema version, engine
compatibility range, startup scene, asset roots, and project settings.
RON is a reasonable initial human-readable format, but the format must
be versioned and validated.

Keep generated/imported cache data separate from source assets. Decide
which generated directories are ignored by version control and document
the policy. Asset references should resolve through stable IDs and a
project asset database.

## 11. Public API direction

Illustrative shape only; exact signatures should be decided after the
runtime lifecycle and world ownership model are prototyped.

``` rust
use charcoal::prelude::*;

struct MyGame;

impl Game for MyGame {
    fn startup(&mut self, world: &mut World) {
        // Create initial entities and resources.
    }

    fn update(&mut self, world: &mut World, dt: f32) {
        // Update gameplay.
    }
}

fn main() -> CharcoalResult<()> {
    App::new()
        .with_game(MyGame)
        .run()
}
```

The public API should be ergonomic, documented, and stable relative to
internal implementation. Avoid exposing internal renderer handles or ECS
storage details unless there is a deliberate extension API.

## 12. MVP scope

> *Superseded (ADR-0001 D3):* the MVP is the chase-tag game in
> `ARCHITECTURE.md` §10. The list below is a post-MVP target.

The MVP should prove a complete authoring-to-export workflow, not
attempt to match mature commercial engines.

### 12.1 Required MVP capabilities

-   Windows editor and standalone runtime
-   Basic 2D sprites and cameras
-   Basic 3D mesh/model display and camera
-   ECS entities and components
-   Scene hierarchy and serialization
-   Transform editing
-   Input actions
-   Basic 2D and 3D collision/rigid-body support
-   Basic audio playback
-   PNG, WAV/OGG, and GLB/glTF import
-   Asset browser and inspector
-   Console and FPS/frame-time display
-   Play/stop workflow with edit-state isolation
-   Windows standalone game export

### 12.2 MVP demonstration projects

1.  A small 2D platformer demonstrating sprites, input, collision,
    audio, scenes, and export.
2.  A small 3D exploration scene demonstrating model import, camera,
    materials, lighting, and export.

A feature is not complete merely because an internal API exists. It
should be demonstrated through an editor workflow or a documented
example.

## 13. Roadmap and milestones

> *Superseded (ADR-0001 D3):* the roadmap to the MVP is
> `ARCHITECTURE.md` §11.

The following schedule is an indicative solo-development estimate, not a
delivery commitment.

  ------------------------------------------------------------------------
  Milestone                        Indicative period Exit criteria
  --------------------- ---------------------------- ---------------------
  M1 --- Foundation                       Weeks 1--3 Workspace, CI,
                                                     logging, window, GPU
                                                     initialization,
                                                     clear-screen example

  M2 --- Rendering                        Weeks 4--8 Basic 2D sprites and
                                                     basic 3D mesh
                                                     rendering

  M3 --- ECS and scenes                  Weeks 9--12 Entities, transforms,
                                                     hierarchy, scene
                                                     save/load

  M4 --- Gameplay                       Weeks 13--18 Input, physics,
  systems                                            audio, asset handles

  M5 --- Editor                         Weeks 19--25 Project opening,
  foundation                                         viewport, hierarchy,
                                                     inspector, save/load

  M6 --- Editor tooling                 Weeks 26--31 Asset browser, play
                                                     mode, console, basic
                                                     gizmos and undo/redo

  M7 --- Packaging                      Weeks 32--35 Validated Windows
                                                     standalone export and
                                                     demo projects

  M8 --- Polish                         Weeks 36--40 Stability,
                                                     documentation, tests,
                                                     profiling, release
                                                     candidate
  ------------------------------------------------------------------------

Re-estimate after each milestone using actual implementation data.
Reduce scope rather than sacrificing runtime/editor separation or
project-data integrity.

## 14. Explicitly deferred features

Do not make these MVP blockers: - Custom ECS implementation - Custom
physics engine - Custom low-level GPU backend - Server-authoritative network
replication (rollback is in scope, ADR-0001 D2) - Any scripting
language, including visual scripting (ADR-0001 D8) - Advanced terrain and world streaming -
Global illumination and advanced rendering effects - Custom model
format - Mobile export - AI-assisted game generation

Revisit only when a concrete use case and maintenance budget justify
them.

## 15. Risks and mitigations

  -----------------------------------------------------------------------
  Risk                                Mitigation
  ----------------------------------- -----------------------------------
  ECS and editor become tightly       Keep editor state outside runtime
  coupled                             world data; use explicit editor
                                      services

  Renderer leaks into gameplay APIs   Use render extraction and
                                      Charcoal-owned handles/material
                                      abstractions

  Asset references break after moves  Use UUID identity and an asset
                                      database

  Play mode corrupts authoring data   Use snapshot/clone or isolated
                                      runtime world

  Physics and rendering drift         Fixed-step physics and explicit
                                      transform synchronization

  Asset imports freeze editor         Run imports and expensive
                                      processing in background workers

  Dependency changes destabilize      Pin versions, commit lockfiles,
  engine                              test upgrades deliberately

  2D and 3D become separate           Share lifecycle, ECS, scenes,
  architectures                       assets, input, and diagnostics
  -----------------------------------------------------------------------

## 16. Engineering quality requirements

-   `cargo fmt --check` and `cargo clippy` in CI.
-   Unit tests for core data structures and serialization.
-   Integration tests for scene load/save, asset resolution, and runtime
    lifecycle.
-   Physics tests for collision and transform synchronization.
-   Example projects that compile and run.
-   Versioned serialized formats and migration tests.
-   Structured logs and actionable error messages.
-   No blocking asset import on the editor UI thread.
-   Windows and macOS CI from M1, including a cross-platform replay
    checksum test (ADR-0001 D5); add Linux CI after the MVP.
-   Benchmark representative workloads before claiming performance
    targets.

### 16.1 Initial performance targets (provisional)

-   60 FPS target for small demonstration scenes on a documented
    reference PC.
-   16.67 ms frame budget at 60 FPS.
-   10,000 simple 2D sprites as an optimization target.
-   1,000 visible 3D objects as an initial test target.

These are provisional engineering goals, not guaranteed specifications.
Define hardware, scene complexity, resolution, and measurement
methodology before evaluating them.

## 17. First implementation sprint

> *Superseded (ADR-0001 D5):* the first sprint and its definition of
> done are `ARCHITECTURE.md` §11.2, which adds the deterministic tick
> and the cross-platform replay test.

Start with the smallest end-to-end vertical slice:

1.  Create the Cargo workspace and toolchain configuration.
2.  Add formatting, linting, tests, and CI.
3.  Implement `charcoal-core` lifecycle, logging, and error conventions.
4.  Implement `charcoal-platform` window creation using `winit`.
5.  Initialize `wgpu` and handle surface resize.
6.  Open a window, clear the screen, and present frames.
7.  Handle close events and clean shutdown.
8.  Add a small runnable example and document setup.

**Definition of done:** a clean checkout builds, launches a window,
initializes the GPU, renders frames, responds to resize/close events,
shuts down cleanly, and passes the configured checks.

## 18. Documentation set

Recommended repository documents: - `README.md` --- overview, goals,
status, setup, roadmap - `AGENTS.md` --- instructions for AI coding
agents and contributors - `TECHNICAL_SPEC.md` --- this architecture
baseline - `CRATE_DESIGN.md` --- crate ownership and dependency
direction - `RENDERING_SPEC.md` --- render graph, resource model, 2D/3D
pipelines - `EDITOR_SPEC.md` --- editor state, panels, commands, play
mode - `ASSET_PIPELINE.md` --- import, metadata, UUIDs, cache, hot
reload - `ROADMAP.md` --- milestones and tracked progress -
`CONTRIBUTING.md` --- development workflow and code standards

## 19. Final architectural recommendation

Treat Charcoal as three deliverable products in one repository:

1.  **Charcoal Runtime:** the engine that runs games.
2.  **Charcoal Editor:** the visual authoring application.
3.  **Charcoal Tools:** importers, command-line utilities, validators, and
    packagers.

Keep the runtime small enough to ship with games, the editor powerful
enough to support authoring, and the tools reusable in CI and automated
workflows. Prioritize a reliable 2D/3D vertical slice and a complete
Windows export pipeline before expanding into advanced engine features.
