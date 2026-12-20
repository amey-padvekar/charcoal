# Charcoal Engine: Architecture Reference

Version 1.0 (proposal). Rust. 2D and 3D. Full visual editor.

Charcoal Engine is a standalone, extensible game engine. It has its own runtime, visual editor, asset pipeline, physics, debugging and packaging tools. It is built in Rust on wgpu, with the runtime and the editor kept independent.

Developers make games with Charcoal without touching its internal implementation.

Accepted decisions in [`adr/0001-resolve-doc-conflicts.md`](adr/0001-resolve-doc-conflicts.md) amend this document and take precedence over it. All code is written new; nothing is ported from earlier engines or experiments (ADR-0001 D7).

---

## 1. Product vision

### 1.1 Objective

Indie developers can:

- Create 2D and 3D games.
- Build worlds in a visual scene editor.
- Import and manage game assets.
- Create entities and attach components.
- Configure physics, collisions and animations.
- Write gameplay code in Rust.
- Preview games inside the editor.
- Debug and profile running games.
- Export standalone game builds.

### 1.2 Target platforms

| Platform      | Priority | Purpose                              |
| ------------- | -------- | ------------------------------------ |
| Windows 10/11 | P0       | Primary development and game runtime |
| Linux         | P1       | Development and game runtime         |
| macOS         | P0       | Development machine and game runtime |
| WebAssembly   | P2       | Possible browser game export         |
| Android       | P3       | Future mobile runtime                |

### 1.3 Design principles

1. **Modular.** Each subsystem has one defined responsibility.
2. **Data-oriented.** An ECS manages entities and components.
3. **Renderer-independent.** Gameplay never depends directly on wgpu.
4. **Editor-independent.** Games run without the editor.
5. **Extensible.** New systems are added without rewriting the engine.
6. **Performance-conscious.** Multithreading, batching and resource caching.
7. **Developer-friendly.** Useful error messages, debugging and documentation.
8. **Cross-platform.** No unnecessary operating-system dependencies.

### 1.4 Target game

Charcoal exists to ship one game first: a 3D parkour chase-tag game in the style of competitive chase tag. Every priority in this document is judged against it. The game uses its own name, arena and look, never a real league's name or branding.

**Format**

- A chase lasts 60 seconds: one chaser against one evader. (Changed from 20 seconds on 2026-12-20 at the project owner's request.)
- The evader scores 1 point by surviving the full 60 seconds. The winner of a chase stays on as evader.
- A tag counts only when made with a hand. Leaving the arena loses the chase.
- A match is a fixed number of chases (default 16). Teams have up to 5 players. Only 2 players are on the arena at a time.
- A tie goes to sudden death: each team evades once, and the longer evasion wins.
- The arena is a square full of obstacles to vault, climb and swing around: 24 x 24 m since 2026-12-20, at the project owner's request (originally about 12 x 12 m, with an 8 x 8 m variant). A shared camera frames both runners, zooming between a 13 m region and the whole floor, so runners stay readable.

**Modes**

- **Online multiplayer**: 1v1 and team matches against other players.
- **VS CPU**: single-player against AI chasers and evaders.

**Camera**

- Isometric camera: orthographic projection with a fixed pitch and yaw. It frames the whole arena, so both players are always visible.
- Requirements that follow from it:
  - Obstacles between the camera and a player fade or cut away.
  - Height has to be readable: drop shadows, height rings and outlines show where a player is in the air or on top of an obstacle.
  - Controls are relative to the camera (up on the stick means up the screen).
  - Rotation in 90-degree steps: each arena sets its starting view, and Q/E orbit the camera during play (ADR-0002).

**What it demands from the engine**

| Need | Engine consequence | Priority |
| ---- | ------------------ | -------- |
| Tight parkour movement: sprint, vault, climb, wall-run, jump, sharp turns | Custom kinematic character controller on Rapier queries; parkour animation with blending and IK | P0 |
| Hand-only tags | Hit volumes attached to hand bones, checked every fixed step | P0 |
| Online play where input lag decides the outcome | Deterministic fixed-step simulation and rollback netcode, designed in from M1 | P0 |
| VS CPU | AI chaser and evader that plan routes over parkour links (vault, climb, jump) on a nav graph | P1 |
| Isometric view | Orthographic camera, occlusion fade, height cues | P0 |
| Match rules: timer, scoring, out of bounds, sudden death | Game code on top of the public API, never in the engine | n/a |
| One small arena per match | Arena editor and a few hand-built maps are enough. The 2D pipeline, tilemaps, large worlds and streaming are not needed for the first game | Deferred |

**Networking decision**

- Rollback netcode (GGRS-style) over the deterministic fixed-step simulation. Only 2 players move at a time, so a full-state snapshot is small and cheap to save and restore.
- Fixed tick: 60 Hz. Inputs are the only data sent during a chase.
- The simulation must be deterministic: fixed timestep, no wall-clock time or unordered iteration in gameplay, a seeded RNG, and Rapier's `enhanced-determinism` feature.
- A lobby and matchmaking service handles session setup. A relay is used when peer-to-peer connection fails.

---

## 2. High-level architecture

The engine has four layers.

```
                    GAME PROJECT
                         |
              +----------+----------+
              |                     |
         ENGINE EDITOR          GAME CLIENT
              |                     |
              +----------+----------+
                         |
                    ENGINE API
                         |
              +----------+----------+
              |                     |
          ENGINE RUNTIME       EDITOR SERVICES
              |                     |
    +---------+----------+     +----+----------+
    |         |          |     |               |
 Renderer   ECS       Assets  Inspector      Viewport
 Physics   Audio     Animation Hierarchy      Gizmos
 Input     Scene     Network   Asset Browser  Profiler
    |         |          |     |               |
    +---------+----------+-----+---------------+
                         |
                     ENGINE CORE
                         |
              +----------+----------+
              |          |          |
           Platform   Scheduling  Resources
              |          |          |
              +----------+----------+
                         |
                    OS / HARDWARE
```

| Layer          | Responsibility                       |
| -------------- | ------------------------------------ |
| Engine Core    | Fundamental engine services          |
| Engine Runtime | Runs games and manages game systems  |
| Engine API     | Public interface for game developers |
| Editor         | Visual game development environment  |

**Rule:** the editor may depend on the runtime. The runtime must never depend on the editor. A game ships without the editor.

---

## 3. Subsystems

Sixteen subsystems. Priority: P0 essential, P1 core gameplay or release, P2 advanced.

### 3.1 Core (P0)

The foundation for every other subsystem.

- Application lifecycle.
- Engine initialization and shutdown.
- Frame scheduling.
- Time management.
- Logging and diagnostics.
- Event bus.
- Task scheduling.
- Configuration management.
- Platform abstraction.
- Error handling.

```rust
pub struct EngineConfig {
    pub application_name: String,
    pub window_width: u32,
    pub window_height: u32,
    pub target_fps: u32,
    pub enable_vsync: bool,
}

pub struct Engine {
    // Internal engine services
}

impl Engine {
    pub fn new(config: EngineConfig) -> Result<Self>;
    pub fn run(&mut self) -> Result<()>;
    pub fn shutdown(&mut self);
}
```

The core knows nothing about game-specific concepts such as entities' roles, weapons, enemies or levels.

### 3.2 Platform and windowing (P0)

- Window creation and resizing.
- Fullscreen.
- Keyboard and mouse events.
- Gamepad events.
- Display information.
- OS-specific functionality.
- Clipboard and file dialogs where needed.

Dependencies: `winit` (windows and events), `raw-window-handle` (native window interop).

The platform layer exposes one interface on every operating system.

### 3.3 Renderer (P0)

One unified renderer with separate 2D and 3D pipelines.

**Shared renderer**

- Graphics device management.
- GPU resource management.
- Texture loading.
- Shader management.
- Render targets.
- Render graph.
- GPU synchronization.
- Draw-call management.
- Render statistics.

**2D pipeline**

- Sprite batching, sprite sheets, texture atlases.
- 2D camera.
- Layering and sorting.
- Tilemaps.
- 2D lighting.
- 2D particles.
- Nine-patch rendering.
- Text rendering.

**3D pipeline**

- Mesh rendering and materials.
- PBR.
- Perspective and orthographic cameras.
- Directional, point and spot lights.
- Shadow mapping.
- Skeletal animation.
- Frustum culling.
- Instanced rendering.
- Skyboxes and environment maps.

```
Renderer
   |
   +-- Render Graph
   |      +-- Shadow Pass
   |      +-- Geometry Pass
   |      +-- Lighting Pass
   |      +-- Transparency Pass
   |      +-- Post Processing
   |      +-- UI Pass
   |
   +-- 2D Pipeline
   |      +-- Sprite Renderer
   |      +-- Tilemap Renderer
   |      +-- Text Renderer
   |
   +-- 3D Pipeline
          +-- Mesh Renderer
          +-- Material Renderer
          +-- Sky Renderer
```

Graphics API: **wgpu**. Do not write separate Vulkan or DirectX backends.

**Glyph look (ADR-0001 D4).** The game's final image is the glyph look specified in `TS_ENGINE_LOOK.md`. The 3D pipeline above renders the scene pass: lit colour plus a normal and material-ID target, sized at cells × 4×6 texels, as one pass with two render targets. Cell-sized full-screen passes (AO, summary, select, blur) then choose a glyph per cell, and a final full-resolution pass draws glyphs from a font atlas. Implement it new from the spec (D7). Readability gate: M2 checks height and hand-tag readability on the lit scene pass, then again on the glyph version; if the glyph version fails, the lit renderer becomes the game's look. A headless cell-grid readback with stored snapshots tests the look from M2.

### 3.4 Entity Component System (P0)

The ECS is the primary world representation. Dependency: `bevy_ecs`.

| Concept   | Meaning                          |
| --------- | -------------------------------- |
| Entity    | Unique identifier                |
| Component | Data attached to an entity       |
| System    | Operates on components           |
| World     | Holds entities and components    |
| Schedule  | Decides system execution order   |

```rust
#[derive(Component)]
pub struct Transform {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

#[derive(Component)]
pub struct Camera {
    pub fov: f32,
    pub near: f32,
    pub far: f32,
}
```

Example entity (gameplay components such as `Health` and `PlayerController` belong to the game, not the engine):

```
Player
├── Transform
├── MeshRenderer
├── Rigidbody
├── CapsuleCollider
├── Camera
├── Health
└── PlayerController
```

**Rule:** the ECS never depends on the renderer. An entity with only a `Transform` exists without a renderer. This enables headless simulation, testing and dedicated servers.

**Simulation state (ADR-0001 D6).** The game simulation is the exception to "ECS is the primary world representation". Its rollback source of truth is a compact, plain `SimState`: the two active players' kinematic and animation state, chase timer, score, roles and RNG state. `step(state, inputs) -> state` runs headless at a fixed 60 Hz. A rollback snapshot is a clone of `SimState`. The ECS holds presentation, scene and editor-facing data, and reads from `SimState` each frame. Sim code does not use ECS queries.

### 3.5 Scene and world management (P0)

- Scene creation, loading and unloading.
- Entity creation and deletion.
- Scene hierarchy and parent-child relationships.
- Transform propagation.
- Scene serialization.
- Prefabs.
- Scene transitions.
- Multiple loaded worlds.

```
Game Scene
├── Environment
│   ├── Terrain
│   ├── Trees
│   └── Buildings
├── Characters
│   ├── Player
│   └── Enemies
├── Lighting
│   ├── Sun
│   └── PointLight
└── Cameras
    └── MainCamera
```

Persistent asset and scene references use stable UUIDs. ECS runtime entity ids are never persistent identities.

### 3.6 Physics (P0: parkour controller)

Use Rapier. Do not write a solver.

| Dependency | Responsibility |
| ---------- | -------------- |
| `rapier2d` | 2D physics     |
| `rapier3d` | 3D physics     |

- Rigid bodies, static and dynamic.
- Collision detection and response.
- Triggers.
- Raycasting.
- Character controllers.
- Joints and constraints.
- Gravity.
- Physics debug drawing.

Game code sees engine types, never Rapier types:

```rust
physics.create_rigidbody(entity, RigidBodyType::Dynamic);
physics.add_collider(entity, ColliderShape::Box);
physics.apply_force(entity, Vec3::new(0.0, 10.0, 0.0));
```

Physics runs on a fixed timestep, independent of the render frame rate.

For the game simulation (ADR-0001 D6), Rapier holds only the static arena colliders and serves shape-cast queries for the kinematic controller. It holds no dynamic bodies, so it is never snapshotted on rollback. Use Rapier's `enhanced-determinism` feature. Dynamic bodies inside the simulation need a new decision.

### 3.7 Input (P0)

Action-based input.

- Keyboard, mouse, gamepad.
- Input mapping and rebinding.
- Input contexts.
- Axis input and button states.
- Input recording for debugging.

```
Input Map
├── Gameplay
│   ├── Move
│   ├── Jump
│   ├── Attack
│   └── Interact
└── UI
    ├── Navigate
    ├── Confirm
    └── Cancel
```

Controls change in the editor without changes to gameplay code.

### 3.8 Audio (P1)

Dependency: `kira`.

- Audio sources and listeners.
- 2D audio and 3D spatial audio.
- Music streaming.
- Sound effect playback.
- Volume groups and buses.
- Effects and filters.
- Audio events.

```
Audio
└── Master
    ├── Music
    ├── SFX
    ├── Voice
    └── Ambient
```

### 3.9 Animation (P1)

2D:

- Sprite animation.
- Animation states.
- Frame sequencing.
- Animation events.

3D:

- Skeletal animation and bone hierarchy.
- Animation clips.
- Blending.
- State machines.
- Root motion.

Animation operates on ECS components and feeds data to the renderer.

### 3.10 Assets and resource pipeline (P0)

| Category     | Formats                  |
| ------------ | ------------------------ |
| 3D models    | glTF / GLB               |
| 2D images    | PNG, JPEG, WebP          |
| GPU textures | KTX2                     |
| Audio        | WAV, OGG                 |
| Fonts        | TTF, OTF                 |
| Shaders      | WGSL                     |
| Scenes       | RON                      |
| Materials    | Engine-defined RON       |
| Animation    | glTF animation initially |

```
Source Asset
  -> Asset Importer
  -> Validation
  -> Metadata Generation
  -> Conversion / Optimization
  -> Engine Asset Database
  -> Resource Cache
  -> Runtime Resource
```

Every imported asset has:

- A stable UUID.
- Original source path.
- Import settings.
- Asset type.
- Dependency references.
- Import status.
- Generated resource location.

```
assets/
  characters/
    player.glb
    player.glb.meta
  textures/
    player.png
    player.png.meta
```

The editor reimports and hot-reloads assets when source files change.

### 3.11 Scripting (dropped)

No scripting language (ADR-0001 D8). Gameplay code is Rust, in a game crate on `charcoal-api`. Iteration comes from hot-reloading RON tuning data. Keeping gameplay in Rust keeps all simulation code under the determinism rules, with no VM state to snapshot on rollback. A future scripting layer needs a new ADR; the candidates to compare are WASM and Rhai.

### 3.12 UI (P1)

Two separate UI systems:

1. **Editor UI**: menus, panels, inspector, tooling. Built with `egui`.
2. **In-game UI**: HUDs, buttons, health bars, menus. An independent engine subsystem.

The editor UI framework is never the game UI framework.

In-game UI features:

- Layout, anchors, containers.
- Text and images.
- Buttons and input fields.
- Event handling.
- Resolution scaling.

### 3.13 AI and navigation (P1: VS CPU)

- Navigation meshes.
- A* pathfinding.
- Grid navigation.
- Behavior trees.
- Finite-state machines.
- Steering behaviors.
- Basic perception.

Start with a nav graph of the arena that includes parkour links (vault, climb, jump), plus state machines for the chaser and evader roles.

### 3.14 Networking (P0: online multiplayer)

- Rollback netcode over a deterministic fixed-step simulation (see 1.4).
- Input serialization and sync.
- Save and restore of the simulation state.
- Visual smoothing when a rollback corrects the state.
- Lobby, matchmaking and relay fallback.
- Desync detection with state checksums.

Determinism is a rule from M1: no wall-clock time or unordered iteration in gameplay systems.

### 3.15 Debugging and profiling (P0)

- Runtime console.
- Structured logs.
- Frame-time statistics and FPS display.
- Memory usage.
- Entity count.
- Draw-call statistics.
- Physics and collision visualization.
- GPU timing where supported.
- System execution timing.
- Resource loading diagnostics.

### 3.16 Build and export (P1)

A standalone packaging tool:

- Project validation.
- Asset bundling.
- Shader compilation.
- Resource packaging.
- Runtime compilation.
- Platform selection.
- Build configuration.
- Release packaging.

Output: an independent game executable plus its resources. No editor dependency.

---

## 4. Editor

A development environment comparable in concept to Godot or Unity.

### 4.1 Layout

Dockable panels:

```
+--------------------------------------------------------------+
| File  Edit  Scene  Project            [ Play | Pause | Stop ] |
+-------------+----------------------------------+-------------+
| Hierarchy   | Scene Viewport                   | Inspector   |
| ▾ Scene     | interactive 2D / 3D scene        | Transform   |
|  ▾ Env      | [Move] [Rotate] [Scale]          |  Position   |
|    Ground   |                                  |  Rotation   |
|    Trees    |                                  |  Scale      |
|  ▾ Player   |                                  | Components  |
|    Camera   |                                  |  Mesh       |
|  ▾ Lighting |                                  |  Collider   |
|             |                                  | + Add       |
+-------------+----------------------------------+-------------+
| Asset Browser: Scenes Textures Models Audio Arenas           |
| Console: Errors · Warnings · Logs                            |
+--------------------------------------------------------------+
```

Conceptual layout, not a final UI design.

### 4.2 Modules

| Module           | Function                           |
| ---------------- | ---------------------------------- |
| Project Manager  | Create, open and manage projects   |
| Scene Editor     | Build 2D and 3D scenes             |
| Hierarchy        | View entity relationships          |
| Inspector        | Edit component properties          |
| Asset Browser    | Browse, import and organize assets |
| Material Editor  | Configure materials and shaders    |
| Animation Editor | Create and edit animations         |
| Game View        | Preview the running game           |
| Console          | View logs and errors               |
| Profiler         | Analyze performance                |
| Physics Debugger | Visualize collision shapes         |
| Build Manager    | Configure and export games         |

### 4.3 Interactions

- Drag and drop assets into the viewport.
- Select and multi-select entities.
- Translate, rotate and scale gizmos.
- Undo and redo.
- Copy, paste and duplicate entities.
- Parent and unparent.
- Search and filter components.
- Add and remove components.
- Save and restore scenes.
- Multiple open scenes.
- Keyboard shortcuts.
- Dock and resize panels.

### 4.4 Undo and redo

Command-based editing. Every edit is a reversible command.

```rust
pub trait EditorCommand {
    fn execute(&mut self, world: &mut World);
    fn undo(&mut self, world: &mut World);
}
```

Commands: `CreateEntity`, `DeleteEntity`, `MoveEntity`, `RotateEntity`, `AddComponent`, `RemoveComponent`, `ModifyProperty`, `DuplicateEntity`.

### 4.5 Edit mode and play mode

- **Edit mode**: changes go to the editable scene.
- **Play mode**: a runtime instance runs on a copy of the scene state.

First implementation: the game runs inside the editor process, in an isolated runtime world.

```
EDITOR
  +-- Editor World
  |     +-- User modifications
  +-- Play Session
        +-- Runtime World
        +-- Physics
        +-- Audio
        +-- Renderer
```

Stopping play mode discards the runtime state, so gameplay never modifies the source scene. A separate game process for debugging and release builds comes later.

---

## 5. Cargo workspace

```
charcoal/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── README.md
├── LICENSE
│
├── crates/
│   ├── charcoal-core/
│   │   └── src/{application,time,events,logging,tasks}/, lib.rs
│   ├── charcoal-platform/
│   │   └── src/{window,input,filesystem}/, lib.rs
│   ├── charcoal-math/
│   ├── charcoal-ecs/
│   ├── charcoal-scene/
│   ├── charcoal-renderer/
│   │   └── src/{device,render_graph,resources,shaders,
│   │            pipeline_2d,pipeline_3d,materials}/, lib.rs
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
│
├── editor/
│   ├── charcoal-editor/
│   │   └── src/{panels,viewport,hierarchy,inspector,asset_browser,
│   │            project_manager,gizmos,commands}/, main.rs
│   ├── charcoal-editor-ui/
│   ├── charcoal-editor-assets/
│   └── charcoal-editor-debugger/
│
├── tools/
│   ├── charcoal-cli/
│   ├── asset-importer/
│   ├── shader-compiler/
│   └── game-packager/
│
├── templates/{empty-project,2d-project,3d-project}/
├── examples/{hello-world,2d-platformer,3d-demo}/
├── tests/{integration,physics,rendering,editor}/
└── docs/{architecture,api,tutorials,development}/
```

### 5.1 Dependency rules

Enforced to prevent cycles.

| Crate             | May depend on                  | Must not depend on     |
| ----------------- | ------------------------------ | ---------------------- |
| charcoal-core     | Basic Rust libraries           | Editor, game API       |
| charcoal-platform | Core                           | Editor                 |
| charcoal-math     | glam                           | Runtime, editor        |
| charcoal-ecs      | Core, math                     | Renderer               |
| charcoal-scene    | ECS, math, asset abstractions  | Editor                 |
| charcoal-renderer | Core, math, ECS interfaces     | Editor                 |
| charcoal-physics  | Core, math, ECS interfaces     | Editor                 |
| charcoal-assets   | Core                           | Editor                 |
| charcoal-runtime  | Engine subsystems              | Editor                 |
| charcoal-api      | Runtime-facing abstractions    | Editor                 |
| charcoal-editor   | Runtime, editor services       | Game project internals |

Keep `charcoal-api` small. It is the supported public surface for game developers.

### 5.2 Three products in one repository

- **Charcoal Runtime**: the engine that runs games.
- **Charcoal Editor**: the visual environment for building games.
- **Charcoal Tools**: importers, build tools, project manager and packaging.

---

## 6. Technology stack

| Category       | Crate / technology    | Reason                         |
| -------------- | --------------------- | ------------------------------ |
| Language       | Rust                  | Systems programming            |
| Graphics       | `wgpu`                | Cross-platform GPU abstraction |
| Windowing      | `winit`               | Cross-platform windows         |
| ECS            | `bevy_ecs`            | Mature ECS                     |
| Math           | `glam`                | Vectors and matrices           |
| Physics 2D     | `rapier2d`            | 2D physics                     |
| Physics 3D     | `rapier3d`            | 3D physics                     |
| Audio          | `kira`                | Game-oriented audio            |
| Editor UI      | `egui`                | Immediate-mode editor UI       |
| Editor docking | `egui_dock`           | Dockable panels                |
| Serialization  | `serde`               | Data serialization             |
| Scene format   | `ron`                 | Human-readable scene data      |
| Asset ids      | `uuid`                | Stable asset identifiers       |
| Asset watching | `notify`              | File change detection          |
| Image loading  | `image`               | Image import                   |
| 3D assets      | `gltf`                | glTF parsing                   |
| Compression    | `zstd`                | Asset packaging                |
| Logging        | `tracing`             | Structured diagnostics         |
| Errors         | `thiserror`, `anyhow` | Error management               |
| CLI            | `clap`                | Command-line tools             |
| Async tasks    | `tokio`, selectively  | Background I/O and services    |
| Testing        | `cargo test`          | Automated tests                |

Pin compatible crate versions in the workspace and commit `Cargo.lock`. Third-party crates are replaceable adapters: their types never leak through the public API. Game code uses `charcoal_physics::RigidBody`, never `rapier3d::RigidBody`.

---

## 7. Execution model

### 7.1 Main loop

```
APPLICATION START
  -> INITIALIZE ENGINE
  -> LOAD PROJECT
  -> LOAD SCENE
  -> MAIN LOOP
       1. Poll OS events
       2. Process input
       3. Update time
       4. Run gameplay systems
       5. Update physics
       6. Update animations
       7. Prepare rendering
       8. Render frame
       9. Present frame
  -> APPLICATION EXIT
  -> CLEANUP RESOURCES
```

Physics uses a fixed timestep. Rendering uses a variable or interpolated timestep.

**Determinism rules for simulation code (ADR-0001 D5, D6).** Fixed 60 Hz tick. Seeded RNG stored in `SimState`. No wall-clock time. No unordered iteration (no `HashMap` iteration). Portable float maths: no platform `sin`/`cos`/`exp` (use a portable implementation such as `libm`), no implicit FMA. The same input recording must give identical per-tick checksums on Windows x86-64 and macOS ARM64.

| Setting             | Initial default   |
| ------------------- | ----------------- |
| Rendering           | 60 FPS target     |
| Physics             | 60 updates/second |
| Fixed timestep      | 16.67 ms          |
| Physics substeps    | Configurable      |
| VSync               | Configurable      |
| Maximum frame delta | 250 ms clamp      |

These are defaults, not performance guarantees.

### 7.2 Threading

| Thread      | Work                                                             |
| ----------- | ---------------------------------------------------------------- |
| Main        | Window events, input, lifecycle, GPU submission, presentation    |
| Worker pool | Asset processing, parallel systems, resource preparation         |
| I/O worker  | File loading, asset watching, serialization                      |
| Audio       | Mixing, playback scheduling                                      |
| GPU         | Rendering, shader execution, GPU resource processing             |

- No expensive asset imports or blocking filesystem calls in the frame loop.
- Do not assume all ECS systems run concurrently. Declare scheduling dependencies and resource access explicitly.

### 7.3 Resource lifecycle

```
UNLOADED -> LOADING -> READY -> IN USE -> RELEASED
```

Resources are passed by handle, never by value:

```rust
pub struct Handle<T> {
    id: AssetId,
    marker: PhantomData<T>,
}
```

Many entities share one resource without duplicating CPU or GPU data.

### 7.4 Gameplay world and render world

The ECS world holds gameplay data. The renderer receives an extracted snapshot of render-relevant data each frame. Rendering evolves without any gameplay system knowing about GPU resources.

---

## 8. Game project format

A developer creates a game without reading engine source.

```
MyGame/
├── project.charcoal
├── Assets/
│   ├── Models/
│   ├── Textures/
│   ├── Materials/
│   ├── Audio/
│   ├── Animations/
│   └── Fonts/
├── Scenes/
│   ├── MainScene.charcoal
│   ├── MenuScene.charcoal
│   └── Level01.charcoal
├── Prefabs/
│   ├── Player.charcoal
│   └── Enemy.charcoal
├── Settings/
│   ├── Input.charcoal
│   ├── Physics.charcoal
│   └── Graphics.charcoal
├── Builds/
└── .charcoal/
    ├── AssetDatabase
    ├── Imported/
    ├── Cache/
    └── Logs/
```

### 8.1 Project configuration

```ron
(
    name: "MyGame",
    engine_version: "0.1.0",
    startup_scene: "Scenes/MainScene.charcoal",

    window: (
        width: 1280,
        height: 720,
        fullscreen: false,
        vsync: true,
    ),

    rendering: (
        mode: "3d",
        shadows: true,
    ),
)
```

Engine-owned configuration and scene data are RON, with explicit schema versions and migrations. Never serialize raw Rust memory layouts.

### 8.2 Asset identity

Persistent references use UUIDs, not paths. The `.meta` file beside each asset holds:

```ron
(
    uuid: "generated-asset-uuid",
    importer: "gltf",
    import_version: 1,
)
```

The UUID survives renames and moves.

---

## 9. Public API

Target shape (illustrative, not yet implemented):

```rust
use charcoal::prelude::*;

struct MyGame;

impl Game for MyGame {
    fn on_start(&mut self, world: &mut World) {
        let player = world.spawn();
        world.insert(player, Transform::default());
        world.insert(player, SpriteRenderer::default());
    }

    fn on_update(&mut self, world: &mut World, delta_time: f32) {
        // Gameplay logic
    }
}

fn main() {
    App::new().with_game(MyGame).run();
}
```

Requirements:

- Stable, documented interfaces.
- Component, resource and system registration.
- Scene and asset loading.
- Event handling.
- Input access.
- Physics queries.
- Audio playback.

The API hides the renderer, ECS implementation and physics library behind engine abstractions wherever practical.

---

## 10. MVP

The MVP is the target game (1.4) at its smallest complete form: one player can play a full match online or against the CPU, in a standalone build. The engine grows only as far as this game needs. General-purpose features wait until after the MVP.

| Subsystem  | MVP scope                                                                 |
| ---------- | ------------------------------------------------------------------------- |
| Core       | Lifecycle, fixed 60 Hz simulation tick, render interpolation, seeded RNG  |
| Platform   | Windows and macOS windows (macOS is the development machine); Linux after |
| Renderer   | Glyph look over a lit scene pass (ADR-0001 D4), 3D meshes, skinned meshes, isometric orthographic camera, lighting, drop shadows, occlusion fade, height cues, in-game UI and HUD |
| ECS        | Entities, components, systems, deterministic system order                 |
| Scene      | Arenas loaded from RON; no general scene editor                           |
| Input      | Keyboard, mouse, gamepad; action mapping; rebinding                       |
| Physics    | Rapier static colliders and queries; custom kinematic parkour controller; `enhanced-determinism` |
| Animation  | Skeletal clips, blending, state machine, foot and hand IK                 |
| Networking | Rollback 1v1, state snapshot and restore, desync checksums, lobby, relay  |
| AI         | Nav graph with parkour links; chaser and evader CPU; difficulty levels    |
| Audio      | Footsteps, landings, tag, chase whistle and timer, crowd ambience         |
| Assets     | GLB, PNG, WAV, OGG; UUID meta files; hot reload of tuning data            |
| Tools      | Arena editor (place obstacles, validate, save); debug overlay             |
| Debugging  | FPS, tick time, rollback count, ping, collider and nav-graph overlay      |
| Export     | Standalone builds for Windows and macOS                                   |

**Out of MVP:** the 2D pipeline, tilemaps, the full dockable editor, large worlds, PBR beyond basic lit materials, ranked matchmaking, spectating, replays shared online.

**MVP game content:**

- 1 playable character with full parkour moveset (several outfits are content, not engine work).
- 3 arenas: one standard size, one small variant, one training course.
- Modes: online 1v1, online team match (up to 5 per team, 2 on the arena), VS CPU, training.

---

## 11. Roadmap

Indicative, for one developer working consistently. About 10-11 months to the MVP; not a guaranteed schedule. Each milestone ends with something playable or measurable.

**Superseded order:** ADR-0003 moves online rollback after the couch game loop, VS CPU, characters, solo progression and arena tools, and makes local two-player a product mode. The table below is the original plan; the milestone descriptions still apply where ADR-0003 does not change them. The gameplay loop is in `docs/GAME_LOOP.md`.

| Milestone                      | Weeks | Outcome                                           |
| ------------------------------ | ----- | ------------------------------------------------- |
| M1 Deterministic foundation    | 1-3   | Window, GPU, fixed tick, replay checksums         |
| M2 Isometric greybox arena     | 4-7   | Arena renders and collides under the iso camera   |
| M3 Parkour controller          | 8-14  | Greybox runner traverses the arena well           |
| M4 Chase rules (test harness)  | 15-17 | A full match plays on one machine                 |
| M5 Online rollback             | 18-23 | A full match plays between two machines           |
| M6 Characters and animation    | 24-29 | Animated runners, real hand tags, sound           |
| M7 VS CPU                      | 30-34 | CPU chaser and evader that use parkour routes     |
| M8 Arena tools                 | 35-38 | Arena editor and 3 arenas                         |
| M9 Release build               | 39-44 | Menus, settings, standalone builds, playtest      |

**M1 Deterministic foundation.** Cargo workspace, CI, `charcoal-core`, `charcoal-platform`, winit, wgpu clear, logging. Fixed 60 Hz simulation tick separate from the render frame. Inputs sampled per tick. Seeded RNG. Per-tick state checksum. Input recording and replay.
Accept: an input recording made on one platform replays on the other (Windows x86-64 and macOS ARM64) with identical checksums on every tick (ADR-0001 D5).

**M2 Isometric greybox arena.** Mesh renderer, GLB loading, basic lit materials, directional light with drop shadows. Isometric orthographic camera that frames the arena. Arena defined in RON: floor, bounds, box and ramp obstacles. Rapier static colliders. Collider debug overlay. Occlusion fade for obstacles in front of a player. Then the glyph passes and headless cell-grid snapshot tests, with the readability check run on the lit version and again on the glyph version (ADR-0001 D4).
Accept: a 12 x 12 m arena renders at 60 FPS; the collider overlay matches the meshes; a capsule placed behind a tall obstacle stays visible.

**M3 Parkour controller.** Custom kinematic controller on Rapier shape casts: run, sprint, sharp turn, jump with coyote time and input buffering, vault, climb-up, ledge hang, wall-run, wall-jump, fall and land. Camera-relative input. Height cues: drop shadow, height ring, outline. All tuning values in RON with hot reload. Movement runs inside the deterministic tick.
Accept: a greybox capsule completes a training course of every move; replay checksums still match; a blind playtest rates control "responsive".

**M4 Chase rules (test harness).** Two players on one machine (keyboard plus gamepad), only for development. Hand tag volumes (placeholder sockets until M6). 60 s chase timer, role swap, scoring, out of bounds, 16-chase match, sudden death. HUD: timer, score, roles.
Accept: a full match, including sudden death, plays start to finish with correct scores.

**M5 Online rollback.** GGRS-style rollback session over the M1 tick. State snapshot and restore. Input delay setting. Visual smoothing after corrections. Desync detection with checksums. Lobby, join by code, relay fallback. Network simulator for latency, jitter and loss.
Accept: two machines play 20 full matches at 100 ms round trip and 2 % packet loss with zero desyncs; rollback cost stays under 4 ms per frame.

**M6 Characters and animation.** Skinned GLB runner. Parkour clips for every move, blending, state machine, foot IK and hand IK on ledges and vaults. Tag volumes on the hand bones. Animation that affects tags runs inside the deterministic tick. Kira audio: footsteps, landings, tag, whistle, timer, crowd.
Accept: no visible foot sliding, checked with filmstrips and a foot-slide metric; tags register only on hand contact; M5 desync test still passes.

**M7 VS CPU.** Nav graph of the arena with parkour links (vault, climb, jump, wall-run). Chaser AI: pursue, cut off, predict. Evader AI: keep distance, use loops and obstacles. Three difficulty levels. The AI uses the same controller and inputs as a player, so it never cheats on movement.
Accept: the CPU finishes 50 matches without getting stuck; on "hard" it beats a scripted baseline; on "easy" a new player can win.

**M8 Arena tools.** Arena editor built on the engine: place, move and rotate obstacles from a library; snap to grid; validate bounds, reachability and the nav graph; save RON. Undo and redo with editor commands (4.4).
Accept: a new arena is built and played without hand-editing RON; 3 arenas ship.

**M9 Release build.** Main menu, mode select, settings (graphics, audio, controls with rebinding), training mode. Standalone builds for Windows and macOS. Crash reports. Error handling for missing or invalid assets.
Accept: a player on a clean machine installs the build, finds an online match or plays the CPU, and finishes a match with no crash.

### 11.1 Build order

1. **Critical path:** Core with the deterministic tick, Platform, Renderer (3D, isometric), ECS, Physics queries, parkour controller.
2. **Game loop:** chase rules, rollback netcode, animation, audio.
3. **Single-player and content:** AI and navigation, arena editor, arenas.
4. **After the MVP:** the full dockable editor, the 2D pipeline, advanced rendering, ranked matchmaking, spectating.

Rule: determinism is checked from M1 onward, on every milestone. Retrofitting it after the game exists is the most expensive mistake this project can make.

### 11.2 First sprint

- Initialize the Cargo workspace.
- Configure the Rust toolchain and CI (Windows and macOS).
- Create `charcoal-core` and `charcoal-platform`.
- Integrate winit and wgpu.
- Open a window and clear the screen.
- Handle resizing and clean shutdown.
- Fixed 60 Hz tick loop with render interpolation.
- Input recording, replay and per-tick checksum.
- Logging and basic tests.

Done when: the workspace launches a window on Windows and macOS, renders a frame, and an input recording made on one platform replays on the other with identical per-tick checksums.

---

## 12. Engineering standards

| Area           | Requirement                       |
| -------------- | --------------------------------- |
| Code quality   | Clippy and rustfmt                |
| Testing        | Unit and integration tests        |
| Documentation  | Public API documented             |
| Error handling | No silent failures                |
| Serialization  | Versioned schemas                 |
| Asset loading  | Background processing             |
| Performance    | Frame-time and memory profiling   |
| Stability      | No crash on invalid user assets   |
| Compatibility  | Windows and macOS with cross-play; Linux after the MVP |
| CI/CD          | Automated builds and tests        |

### 12.1 Performance targets

Goals to benchmark on a defined reference PC, not promises.

| Metric             | Initial target          |
| ------------------ | ----------------------- |
| Runtime frame rate | 60 FPS                  |
| Editor viewport    | 60 FPS                  |
| Frame budget       | 16.67 ms                |
| Simple 2D scene    | 10,000 sprites          |
| Simple 3D scene    | 1,000 visible objects   |
| Scene loading      | Asynchronous            |
| Asset reload       | Without editor restart  |

Profile before optimizing for object counts. Cost depends on materials, draw calls, overdraw, geometry and GPU.

---

## 13. Not built initially

| Feature                   | Decision | Reason                        |
| ------------------------- | -------- | ----------------------------- |
| Custom ECS                | Avoid    | Use Bevy ECS                  |
| Custom physics solver     | Avoid    | Use Rapier                    |
| Custom GPU backend        | Avoid    | Use wgpu                      |
| Server-authoritative MMO-style networking | Avoid | 1v1 rollback is enough |
| Any scripting language    | Avoid    | Gameplay is Rust (ADR-0001 D8) |
| Advanced terrain          | Defer    | Expensive subsystem           |
| Global illumination       | Defer    | Advanced rendering            |
| Custom model format       | Avoid    | Support glTF                  |
| Mobile export             | Defer    | Desktop first                 |
| AI-assisted game creation | Defer    | Not core engine functionality |

The early differentiator is a clean, usable engine, not feature count.

---

## 14. Risks

| Risk                                       | Mitigation                                               |
| ------------------------------------------ | -------------------------------------------------------- |
| ECS and editor integration gets complicated | Stable entity/component reflection interfaces           |
| Renderer coupled to ECS                    | Render extraction and a separate render world            |
| Asset references break on rename           | Persistent UUIDs                                         |
| Editor edits corrupt runtime state         | Isolated play-session worlds                             |
| Physics and rendering drift apart          | Fixed timestep plus transform interpolation              |
| Asset imports freeze the editor            | Background import workers                                |
| Dependency upgrades break the build        | Pinned versions and integration tests                    |
| 2D and 3D become two engines               | Shared resources, cameras, scheduling and scene system   |

---

## 15. Baseline decisions

| Decision             | Choice                       |
| -------------------- | ---------------------------- |
| Architecture         | Modular, layered             |
| Language             | Rust                         |
| Workspace            | Cargo workspace              |
| Graphics             | wgpu                         |
| Windowing            | winit                        |
| ECS                  | Bevy ECS                     |
| Scene representation | ECS + hierarchy              |
| Serialization        | Serde + RON                  |
| Physics              | Rapier 2D + 3D               |
| Audio                | Kira                         |
| Editor               | egui + egui_dock             |
| Scripting            | None; gameplay in Rust (ADR-0001 D8) |
| 3D assets            | glTF / GLB                   |
| 2D assets            | PNG / WebP                   |
| Shaders              | WGSL                         |
| Asset identifiers    | UUID                         |
| Resource loading     | Handles + asset database     |
| Build system         | Cargo + custom CLI           |
| Initial targets      | Windows + macOS, cross-play (ADR-0001 D5) |
| Initial game type    | 3D isometric parkour chase tag (see 1.4) |
| Networking           | Rollback, deterministic 60 Hz sim |
| Camera               | Isometric orthographic       |
| Rendering look       | Glyph look over a lit scene pass (ADR-0001 D4) |
| Simulation state     | Compact `SimState` outside the ECS; Rapier static-only (ADR-0001 D6) |
| Code origin          | All new; nothing ported (ADR-0001 D7) |

---

## 16. End-state workflow

1. Open Charcoal.
2. Create a 2D or 3D project.
3. Import models, textures, audio and animations.
4. Drag assets into a scene.
5. Configure entities in the inspector.
6. Attach physics components and the game's own Rust components.
7. Press Play.
8. Debug and profile.
9. Export a standalone executable.

---

## 17. Companion documents

| Document            | Purpose                              |
| ------------------- | ------------------------------------ |
| `README.md`         | Product introduction                 |
| `ARCHITECTURE.md`   | This document                        |
| `TECHNICAL_SPEC.md` | Post-MVP vision of the general engine |
| `TS_ENGINE_LOOK.md` | Specification of the glyph look      |
| `adr/`              | Accepted architecture decisions      |
| `CRATE_DESIGN.md`   | Crate boundaries and dependencies    |
| `RENDERING_SPEC.md` | 2D and 3D rendering design           |
| `EDITOR_SPEC.md`    | Editor UI and interactions           |
| `ASSET_PIPELINE.md` | Asset import and resource lifecycle  |
| `ROADMAP.md`        | Milestones                           |
| `CONTRIBUTING.md`   | Coding and development standards     |

Next deliverable: an implementation spec that breaks each crate into modules, defines traits and public APIs, and gives a dependency-ordered task checklist with verification tests.
