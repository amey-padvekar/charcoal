# ADR-0003: Couch and VS CPU first, online rollback after the game is polished

**Status:** Accepted (2026-12-20)
**Date:** 2026-12-20
**Deciders:** Project owner

## Context

M1 to M4 are done: the deterministic sim, the arena, the parkour controller, and the chase rules with a full match on one machine. `ARCHITECTURE.md` §11 puts online rollback next (M5), then characters (M6) and VS CPU (M7), and treats two players on one machine as "only for development" (M4).

The project owner wants the game to be fun and engaging before it goes online, and has set the product direction:

- **Players:** couch 1v1 on one machine, and one player against the CPU. Both are first-class modes, not test harnesses.
- **Sessions:** both quick (a few minutes) and long (half an hour or more).
- **Business model:** pay once, for now.

Rollback stays in scope (ADR-0001). Its foundations are already in place: the sim is deterministic, `SimState` is a plain snapshot, and golden replays on CI catch drift between Windows and macOS.

## Decision

1. Couch 1v1 and VS CPU are the first product modes. Local two-player is no longer development-only.
2. Online rollback moves after the gameplay loop, VS CPU, characters, solo modes and arena tools. The new order replaces the one in `ARCHITECTURE.md` §11:

   | Milestone | Outcome |
   | --- | --- |
   | M5 Game loop (couch) | Title and mode select (quick, standard, series), controller assignment, pause, rematch, streaks, near-miss feedback, post-match summary, local profile, runner cam for replays, first-person prototype (added 2026-12-20) |
   | M6 VS CPU | CPU chaser and evader on parkour routes, three difficulties (old M7) |
   | M7 Characters, animation and sound | Old M6, with a figure built in code instead of a GLB model (ADR-0004) |
   | M8 Solo progression | Time trials with ghosts, daily challenge, CPU circuit, highlights, cosmetic unlocks |
   | M9 Arena tools | Arena editor and 3 arenas plus the 8 x 8 m variant (old M8) |
   | M10 Online rollback | Old M5, unchanged acceptance |
   | M11 Release build | Old M9, minus what M5 already built |

   The milestone contents and acceptance criteria stay as written in `ARCHITECTURE.md` unless this table changes them. The design of the loop is in `docs/GAME_LOOP.md`.
3. To keep online play cheap to add later, from now on:
   - Anything that changes gameplay lives in `SimState` and its checksum. Feedback (effects, camera shake, sound, HUD) stays render-side.
   - A test restores a past `SimState`, replays the inputs and checks identical checksums, so rollback provably works throughout.
   - A sim-step cost budget is checked, so the rollback target (under 4 ms per frame) stays in reach.
4. Pay once: unlocks are earned by playing and are cosmetic only. Nothing is sold inside the game.

## Consequences

- A complete offline game exists before any networking, so it can be playtested and tuned with real players early.
- Online play waits about four milestones. If the sim drifts from rollback rules meanwhile, the restore test and step budget catch it.
- Whether to release before online play exists is open; M11 assumes online is in.
- `ARCHITECTURE.md` §11 and the M4 text "only for development" are superseded by this ADR where they disagree.
