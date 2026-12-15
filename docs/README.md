# Charcoal Engine

A Rust-based, cross-platform 2D and 3D game engine with a visual editor,
built first to ship one game.

> **Status:** Architecture and planning baseline. No code yet. Decisions
> in [`adr/0001-resolve-doc-conflicts.md`](adr/0001-resolve-doc-conflicts.md)
> are accepted and take precedence over older text.

## Vision

Charcoal's first deliverable is a 3D isometric parkour chase-tag game
with online rollback multiplayer and a VS CPU mode, drawn in a glyph
(ASCII) look. The engine grows only as far as that game needs. After the
MVP it grows into a modular runtime, full visual editor, and supporting
tools in one Rust workspace. The runtime ships independently of the
editor.

## Core goals

-   A deterministic fixed 60 Hz simulation with rollback netcode,
    designed in from the first milestone
-   Rust implementation and modular Cargo workspace
-   Renderer based on `wgpu`, producing the glyph look specified in
    [`TS_ENGINE_LOOK.md`](TS_ENGINE_LOOK.md)
-   ECS based initially on `bevy_ecs`
-   Physics queries on Rapier, with a custom kinematic parkour controller
-   Asset import, stable UUID references, and hot reload of tuning data
-   Gameplay written in Rust; no scripting language
-   Standalone game builds for Windows and macOS, with cross-play
-   After the MVP: shared 2D/3D foundations and visual scene, hierarchy,
    inspector, and asset workflows

## Architecture

The project is organized around three deliverables:

1.  **Charcoal Runtime** --- runs games without the editor.
2.  **Charcoal Editor** --- visual application for authoring and debugging.
3.  **Charcoal Tools** --- importers, CLI, validators, and packagers.

See [`ARCHITECTURE.md`](ARCHITECTURE.md) for the architecture, MVP and
roadmap. [`TECHNICAL_SPEC.md`](TECHNICAL_SPEC.md) describes the
post-MVP general engine. See [`AGENTS.md`](AGENTS.md) for rules that AI
coding agents and contributors must follow.

All code is written new in this repository. Nothing is copied or ported
from earlier engines or experiments.

## Planned technology

Rust, `wgpu`, `winit`, `bevy_ecs`, `glam`, `rapier2d`, `rapier3d`,
`kira`, `egui`, `egui_dock`, `serde`, and `ron`.

Dependency versions and platform support must be verified during
implementation.

## Initial milestone

M1, deterministic foundation: a clean workspace that opens a window,
initializes the GPU, renders a clear frame, handles resize and close
events, and shuts down cleanly. It also runs a fixed 60 Hz simulation
tick with per-tick checksums. An input recording made on one platform
(Windows or macOS) replays on the other with identical checksums.

## Planned MVP

The chase-tag game at its smallest complete form: one player can play a
full match online or against the CPU, in a standalone build. Details are
in `ARCHITECTURE.md` §10.

-   Isometric 3D arena with the glyph look, height cues, and occlusion
    fade
-   Parkour controller: sprint, vault, climb, wall-run, jump
-   Hand-only tags and chase rules
-   Online 1v1 and team matches with rollback netcode
-   VS CPU on a parkour navigation graph
-   Skeletal animation with IK, and audio
-   Arena editor and 3 arenas
-   Windows and macOS standalone builds

## Development status

This document records intended direction, not completed functionality.
Update this section as implementation progresses.

## License

License not yet selected. Do not assume the project is open source under
a particular license until one is explicitly chosen.
