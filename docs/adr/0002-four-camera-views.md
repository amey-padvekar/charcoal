# ADR-0002: Four isometric camera views, orbited with Q and E

**Status:** Accepted (2026-12-19)
**Date:** 2026-12-19
**Deciders:** Project owner

## Context

`ARCHITECTURE.md` (Camera) fixes the isometric camera's pitch and yaw and allows "optional rotation in 90-degree steps per arena, if one view leaves blind spots". The project owner wants to see the field from all four isometric sides, both per arena and during play.

Two constraints shape how:

- Controls are camera-relative and both players share one screen, so turning the camera changes both players' controls.
- The simulation turns the stick into a world direction using the camera yaw. If the yaw can change, it must be simulation state, or replays and rollback desync.

## Decision

1. There are four views: yaw 45° plus 90° per step, pitch unchanged. View 0 is the original camera.
2. Each arena's RON sets its starting view (`view: 0..4`, default 0).
3. During play two buttons (`VIEW_LEFT_BIT`, `VIEW_RIGHT_BIT` in `InputFrame`) orbit the camera one step left or right around the arena, on the press, not the hold, as in many isometric games. Either player's input can turn it; on the shared keyboard they are Q and E, sent through player 1's input.
4. The view is part of `SimState` and of the checksum. The stick basis for each view is built from exact swaps and sign flips, never trigonometry, so all platforms agree bit for bit.
5. The orbit is animated on the render side only (the yaw eases to the new view in about a quarter second); controls switch on the press. The ortho frame stays the largest of the four views' fits, so the orbit does not zoom.
6. The sun stays fixed in the world: orbiting moves only the camera, so shadows fall to a different side of the screen in each view.

## Consequences

- Replays and rollback carry view turns like any other input.
- A turn flips both players' controls at once. For development and local play this is accepted; whether online matches allow turning mid-chase is a match rule for M4 or M5 (it could be limited to between chases).
- The glyph look's anti-flicker hysteresis (`TS_ENGINE_LOOK.md`) must reset on a turn, as it does for any rotation. It is not built yet.
