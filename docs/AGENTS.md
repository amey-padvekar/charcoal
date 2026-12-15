# AGENTS.md --- Charcoal Engine Agent Instructions

This file defines working rules for AI coding agents and human
contributors. Follow it before making changes.

## 1. Source of truth

-   Read `README.md` for project purpose and current status.
-   Read `ARCHITECTURE.md` for the architecture, scope and MVP, and
    `TS_ENGINE_LOOK.md` for the rendering look.
-   Read `TECHNICAL_SPEC.md` for the post-MVP vision of the general
    engine.
-   Accepted ADRs in `adr/` take precedence over older text in any of
    these documents.
-   Write all code new. Do not copy or port code from earlier engines
    or experiments (ADR-0001 D7).
-   Read the relevant subsystem document before changing that subsystem,
    if one exists.
-   The actual code is authoritative for what currently exists; the
    technical specification describes intended direction. If they
    disagree, do not silently rewrite architecture. Explain the
    discrepancy and propose a small, explicit update.

## 2. Before changing code

1.  Inspect the repository tree and relevant source files.
2.  Read workspace and crate `Cargo.toml` files.
3.  Identify the owning crate and its public API.
4.  Trace callers and tests before changing signatures or data formats.
5.  Check existing conventions and avoid introducing a second pattern
    for the same problem.
6.  State assumptions when requirements are incomplete; ask before
    making irreversible or broad architectural decisions.

## 3. Architecture rules

-   Preserve runtime/editor separation. Runtime crates must not depend
    on editor crates.
-   Keep dependencies flowing toward lower-level foundations. Avoid
    circular crate dependencies.
-   Keep platform-specific code behind platform abstractions.
-   Keep third-party library types out of public APIs unless explicitly
    approved.
-   Gameplay and scene code must not depend on low-level GPU resources.
-   Keep editor-only state (selection, panels, viewport state, undo
    history) out of serialized runtime gameplay state unless explicitly
    designed otherwise.
-   Use stable asset UUIDs/typed handles; do not use absolute paths as
    persistent identity.
-   Version serialized project and asset formats. Do not serialize raw
    Rust memory layouts.
-   Respect fixed-step physics and explicit transform synchronization.
-   Do not add a new dependency without explaining why it is needed and
    checking whether an existing dependency already solves the problem.
-   Do not implement deferred features as part of MVP work without
    explicit approval.

## 4. Implementation approach

-   Prefer small, reviewable changes and working vertical slices.
-   Implement the smallest complete path before adding abstractions for
    hypothetical future requirements.
-   Keep modules cohesive and names consistent with existing crates.
-   Make ownership, error handling, threading, and resource lifetime
    explicit.
-   Avoid blocking the editor's UI thread for file IO, imports,
    compilation, or expensive processing.
-   Do not use `unsafe` unless necessary; document the safety invariants
    and keep unsafe blocks narrow.
-   Do not add placeholder APIs that imply unsupported functionality.
-   Avoid `unwrap()`/`expect()` in production paths unless the invariant
    is documented and genuinely cannot fail.

## 5. Testing and verification

For each change: - Add or update focused unit tests. - Add integration
tests when behavior crosses crate boundaries. - Test serialization
compatibility when changing project or asset data. - Run relevant tests
and checks, preferably: - `cargo fmt --check` -
`cargo clippy --workspace --all-targets` - `cargo test --workspace` - If
a command cannot run, report why. Never claim a check passed unless it
actually ran successfully. - Include manual verification steps for
editor or rendering changes that cannot be fully automated.

## 6. Documentation and compatibility

-   Update documentation when architecture, public APIs, project
    formats, workflows, or setup steps change.
-   Document public APIs and non-obvious invariants.
-   Treat project/asset format changes as migrations, not casual
    refactors.
-   Explain breaking changes and compatibility implications.
-   Keep examples compiling when public APIs change.

## 7. Scope control

-   Do not silently expand the task.
-   Do not replace a selected technology without explaining the
    trade-off and obtaining approval when the change affects
    architecture.
-   Do not create a custom ECS, physics engine, or GPU backend for the
    MVP.
-   Rollback multiplayer over the deterministic simulation is in scope
    (ADR-0001 D2). Do not add server-authoritative networking, any
    scripting language (ADR-0001 D8), visual scripting, advanced
    terrain, mobile export, or AI game generation unless requested.
-   Keep simulation code deterministic: fixed timestep, seeded RNG, no
    wall-clock time, no unordered iteration, portable float maths
    (ADR-0001 D6).
-   If the requested feature conflicts with the technical specification,
    describe the conflict and offer the smallest viable resolution.

## 8. Required completion report

At the end of a task, report: 1. What changed and why. 2. Files/crates
changed. 3. Tests and commands actually run, with outcomes. 4. Known
limitations or unverified behavior. 5. Follow-up work, if any.

Never claim the engine is cross-platform, production-ready, performant,
or complete based solely on compiling a small example.
