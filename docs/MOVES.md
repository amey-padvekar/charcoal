# Moves

Every move a runner has, plans to have, or might get, with its controls, its risk and what it needs. Moves run inside the deterministic sim (`games/chase/src/runner.rs`), with state in `Runner` and the checksum. Poses are render-side on the mannequin (`mannequin.rs`). Tuning values live in `assets/tuning.ron`.

**Design rule:** every move needs a cost: a commitment, a cooldown or a recovery. That way using it is a decision, and the other player can read and punish it. This follows how World Chase Tag recognises techniques: a chaser move counts if it directly leads to the tag, and an evader move counts if it keeps the evader free for at least 5 seconds afterwards. Moves done only for show do not count ([Tag Index](https://worldchasetag.com/tag-index)).

**Readability rule:** a runner is 8 to 12 glyph cells tall. Each move needs a pose that reads as distinct at that size: low for crouch and slide, stretched for the lunge, tucked for vaults.

## Controls

Decided with the project owner: running is the default and walking is held (2026-12-21, after a playtest; the reverse of the 2026-12-20 choice). One action button does different things by role.

| Action | Gamepad | Keyboard P1 | Keyboard P2 |
| --- | --- | --- | --- |
| Move | Left stick (or d-pad) | WASD | Arrows |
| Walk (hold) | Push the stick lightly | Left Shift | Right Shift |
| Jump (tap: hop, hold: full jump) | South (A / Cross) | Space | Enter |
| Crouch / slide / roll | East (B / Circle) | C | Right Ctrl |
| Action: juke (evader), lunge (chaser) | West (X / Square) | F | Right Alt |
| Orbit camera | Shoulders | Q / E | none |

- **Run by default:** the keys, the d-pad and a full stick push run at full speed. In the sim running is still the sprint bit, so replays keep their meaning.
- **Following walls:** pushing slantwise into a wall runs along it at full speed, so one key follows the diagonal walls.
- **Obstacle colours show the move:** brown vaults, green climbs or is a ramp, purple is slid under, grey is tall (wall-run, or grab where the top is in reach).
- **Two players on one keyboard** run into keyboard ghosting: many keyboards cannot register several held keys at once. Gamepads are the main couch setup and the keyboard is the fallback.

## Status

- **Have:** built, tested, in the golden replays.
- **Moveset 2:** agreed, being built now (before the M5 game loop).
- **Suggested:** candidates for later, ranked by value for chase tag.

## Locomotion

| Move | Status | How it works | Cost / counter |
| --- | --- | --- | --- |
| Walk | Have (held) | About 3.5 m/s. Precise for ledges and positioning | Slow: only for setting up |
| Sprint | Have (default) | Full speed, 7.5 m/s. Needed for wall-runs and long jumps | Wide turns at speed |
| Sharp turn / brake | Have | Hard braking on reversal makes direction changes quick | Speed is lost on the turn |
| Crouch | Have | Hold crouch: body about 1 m tall, slow, fits under low gaps. Cannot stand under a ceiling | Slow and low: caught in the open |
| Slide | Have | Crouch while sprinting: keeps speed, then slows over about 0.6 s, low body, passes under bars | Locked direction: its end is readable |

## Jumps and air

| Move | Status | How it works | Cost / counter |
| --- | --- | --- | --- |
| Jump | Have | Coyote time and input buffering | Committed once airborne |
| Run jump | Have, tuned in moveset 2 | A sprint jump carries speed: longer and flatter | More committed than a hop |
| Variable jump | Have | A tap gives a short hop, holding gives a full jump | None: control quality |
| Landing roll | Have | Crouch just before landing from a big drop keeps speed. Missing it gives a short stumble | Timing skill |
| Precision landing | Suggested | Landing on a narrow top (a rail or wall edge) without overshooting: air control and a small sticky edge assist | Slower approach |

## Vaults, climbs and walls

| Move | Status | How it works | Cost / counter |
| --- | --- | --- | --- |
| Vault | Have (automatic) | Over low, thin obstacles at speed, like a speed vault ([vault types](https://en.wikipedia.org/wiki/Vault_(urban_movement))) | Path is predictable |
| Kong vault | Suggested | Over long low obstacles, diving forward with both hands: longer and faster than a vault, ends slightly airborne | Needs a run-up and a clear landing |
| Climb-up | Have | Onto obstacles up to 1.6 m | Slow: about half a second |
| Ledge grab and hang | Have | Grab a ledge in the air; climb, drop or wall-jump from it | Stationary while hanging |
| Ledge shimmy | Suggested | Move sideways while hanging | Slow, exposed |
| Drop to hang | Suggested | Walk off an edge while holding crouch to catch the ledge, then drop: a safe way down | Slow |
| Wall-run | Have | Sprinting along a tall wall in the air | Ends at the wall's end |
| Wall-run up | Suggested | Sprint straight at a wall and jump: run a few steps up it to reach a higher ledge, like a cat leap to a grab ([parkour basics](https://en.wikibooks.org/wiki/Category:Book:Parkour)) | Committed upward, slow if it fails |
| Wall-jump | Have | From a wall-run, a hang or a wall touched in the air. Once per wall until landing | Limited uses |
| Tic-tac | Suggested | Kick off a wall at an angle to change direction or clear an obstacle beside it ([tic tac](https://en.wikibooks.org/wiki/Parkour/Basic_Moves/Tic_Tac)) | Needs a wall at the right angle |

## Evasion (the action button while evading)

| Move | Status | How it works | Cost / counter |
| --- | --- | --- | --- |
| Juke (sidestep) | Have | Quick burst to the side relative to facing | Cooldown: no second one right away |
| Stutter step (feint) | Suggested | A short stop-start that fakes a direction change without spending the juke | Loses ground if read |
| Corner pivot | Suggested, high value | A hand on an obstacle corner or pole turns the runner sharply around it without losing speed. Core to looping around obstacles in a chase | Only at corners and poles |
| Pole swing | Suggested, high value | Grab a pole or bar and swing around it, leaving at a new angle. The format's arena is "full of obstacles to vault, climb and swing around" (`ARCHITECTURE.md` §1.4) | Needs poles in the arena |
| Underbar | Suggested | Feet-first through a gap between bars or under a high bar: a slide variant through narrower gaps ([vault types](https://en.wikipedia.org/wiki/Vault_(urban_movement))) | Needs bars, committed line |
| Quick 180 | Suggested | Turn on the spot from a sprint with a short plant, faster than the brake | Momentary stop |

## Chasing (the action button while chasing)

| Move | Status | How it works | Cost / counter |
| --- | --- | --- | --- |
| Lunge / dive | Have | Dive forward: hand reach grows by about 1 m for the dive | Long recovery on the ground if it misses |
| Cut-off burst | Suggested | A short acceleration when changing direction toward the evader, to close a corner | Cooldown |

## Arena pieces the moves need

Moves need places to be used. The greybox and training course gain:

- **Low bars and crawl gaps** (about 1.0 to 1.2 m clearance): crouch, slide, underbar.
- **Poles** (thin vertical posts): corner pivot, pole swing.
- **Long low boxes:** kong vault.
- **Narrow tops (rails, wall edges):** precision landing.
- **Taller walls (3 m or more):** wall-run up, longer wall-runs.

Each new move gets a training-course station and a check in the course bot test, like the M3 moves.

## Build order

1. **Controls rework (done):** walk as default, sprint held, the crouch and action buttons mapped (no effect yet), variable jump.
2. **Crouch and slide (done),** with a 1.0 m body capsule (also the tag body), a headroom check before standing or jumping, and a low bar station on the training course.
3. **Juke and lunge (done)** on the action button by role. Juke: about 1 m sideways in 8 ticks, keeping the run, 1 s cooldown. Lunge: a 9 m/s dive with the arms out (hands about 1 m ahead), then 0.67 s down after landing and a 0.5 s cooldown.
4. **Landing roll and stumble (done).** Landing faster than 8 m/s (a drop of about 1.3 m) rolls if crouch was pressed in the last 8 ticks: speed kept, low, and a jump comes straight out of it. Otherwise a 20-tick stumble at crouch speed, with no jump.
5. **Arena pieces** (bars, gaps), training stations and bot checks for each move.
6. **Suggested moves,** best first: corner pivot and pole swing, then kong vault, wall-run up, tic-tac, stutter step, ledge shimmy, quick 180, cut-off burst, drop to hang, precision landing, underbar.

## Sources

- [World Chase Tag: Tag Index](https://worldchasetag.com/tag-index): how official techniques are recognised. It names moves such as Ghost, Luty Dive, Sam Stutter and Naïm's U-Turn but does not describe them, so none is copied here.
- [Vault (urban movement), Wikipedia](https://en.wikipedia.org/wiki/Vault_(urban_movement)): speed, kong and other vaults, underbar variants.
- [Parkour, Wikibooks](https://en.wikibooks.org/wiki/Category:Book:Parkour) and [Tic Tac](https://en.wikibooks.org/wiki/Parkour/Basic_Moves/Tic_Tac): basic parkour moves, cat leap, precision jump, roll.
- [PC Gamer: Mirror's Edge and parkour](https://www.pcgamer.com/mirrors-edge-is-still-the-undisputed-queen-of-parkour): momentum-driven movement that chains jumps, drops and rolls.
- [PC Gamer: Dying Light's parkour](https://pcgamer.com/dying-lights-parkour-has-me-running-back-to-mirrors-edge): practical movement over showy tricks.
