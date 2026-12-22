# Gameplay loop

How the chase-tag game keeps players coming back. Scope and decisions come from ADR-0003: couch 1v1 and VS CPU first, quick and long sessions, pay once. Online play comes after this loop is polished. The format itself (20 s chases, scoring, sudden death) is `ARCHITECTURE.md` §1.4 and lives in `games/chase/src/rules.rs`.

## Players and sessions

| Who | Quick session (up to about 6 min) | Long session (30 min or more) |
| --- | --- | --- |
| Two people on one couch | Quick match, then instant rematch | Series (best of 3 or 5), head-to-head record kept between sessions |
| One player against the CPU | Quick match against a chosen CPU | CPU circuit, time trials and the daily challenge |

Match formats, all on the existing rules:

- **Quick match:** 6 chases, up to about 6 minutes (less when tags end chases early).
- **Standard match:** 16 chases (the spec's default), up to about 16 minutes.
- **Series:** best of 3 or 5 quick matches, with a running series score between them.

## Loop 1: the chase (60 s)

The core is reading the opponent, committing to a route, and the near miss. Make it readable and quick to restart:

- **Last 5 seconds feel different:** the clock pulses and the music lifts.
- **Near misses show:** a hand that passes within about 0.3 m of the evader without tagging flashes on screen, and counts for the post-match stats.
- **Each move has a payoff and a risk:** wall-run into kick, vault chains and corner cuts are faster, but they commit the runner. Tuning keeps that true.
- **Fast reset:** 2 s at the spawns, then go. No dead time.

## Loop 2: the match (up to 6-16 min)

The rules already give an arc: the winner stays evader, so survivals build momentum, and a tie goes to sudden death. Show it:

- **Momentum on the HUD:** a survival streak ("3 in a row") and the score gap.
- **Post-match summary:** longest evasion, fastest tag, near misses, moves used, each player's best chase. Numbers to beat next time.
- **Instant rematch:** one button, same players and settings. "One more" must cost nothing.
- **Pause** that both players can see, and a controller assignment screen so each player knows their pad.

## Loop 3: the session (why play today)

Every match is already a deterministic input replay of a few kilobytes, which makes these cheap:

- **Highlights:** the closest chase and the longest evasion of each match are kept as replays, watchable from any of the four camera views.
- **Time trials with ghosts:** the training course and arena routes against your best run, shown as a translucent ghost runner.
- **Daily challenge:** one arena and one condition per day, from a seed made from the date. Local only: no server, and everyone with the same date gets the same challenge.
- **CPU circuit:** a ladder of CPU opponents of rising difficulty across the arenas, with a record per arena. This is the long solo session.

## Loop 4: the long term (mastery and identity)

- **Records:** personal bests (now per player: fastest tag, best streak, most near misses in a match; per arena once there are more), the couch head-to-head record, and circuit progress, in a local profile.
- **Cosmetic unlocks earned by playing,** never bought (pay once): runner colours, glyph styles, trail characters, tag effects. They fit the glyph look and cost little to make. Nothing that changes how a runner moves or tags: the game is a fair 1v1.
- **Arena variety:** the 8 x 8 m variant and new layouts keep routes fresh; the arena editor (M9) could later let players build their own.

## Rules for building it

- Anything that changes gameplay lives in `SimState` and the checksum. Feedback (effects, shake, sound, HUD) stays on the render side, like the mannequin. Online play then works without rework.
- A sim-step cost budget keeps the online rollback target (under 4 ms per frame) in reach while features are added.
- The profile is a versioned RON file. Stats are computed from match events, not stored as raw memory.

## First steps

1. **Done:** rematch, streaks on the HUD, near-miss feedback and the post-match summary: cheap, and they make couch play sticky now.
2. **Done:** title screen, mode select (quick, standard, series), controller assignment and pause.
3. **Done:** local profile with records and the head-to-head record.
4. **Done:** runner cam: the last 4 s of a match replay behind the post-match summary (the tag, or the last-second escape), from the evader's eyes, looking back at the chaser. Render-side only: no sim or input change, so replays stay valid.
5. **Built, waiting for a playtest:** first-person prototype in the training course (practice, one player; V switches), to judge the feel. It is an experiment, not a play mode: first person hides the chaser behind the evader, and needs split screen for couch play. Free look needs no change to `InputFrame`: the look turns the stick before input is sampled, outside the sim. Adopting it as a mode needs its own ADR.
6. **Built, waiting for a playtest:** VS CPU (M6), a quick match on easy, normal or hard, so a solo player always has an opponent.
7. **Built, waiting for a playtest:** tutorial (title, TUTORIAL), because a first playtest showed that nothing teaches the moves. Thirteen lessons on the training course: nine moves with a ring marking where to go, then lunge, tag, dodge and getting away against a slowed-down CPU. Any lesson can be skipped. It runs outside the sim, in practice (`games/chase/src/tutorial.rs`).
8. **Built, waiting for a playtest:** level ladder and level editor (pulled ahead of M8, 2026-12-22). A ladder of arenas, easy to hard: beating a level's CPU in a quick match unlocks the next. Three levels are built in; the player's own are arena RON files in the `levels` folder of the data directory, read at launch, and their `cpu` field places them. The editor (title, LEVEL EDITOR) places and stacks fixed-size pieces and sets both starts with the mouse, changes the size of the area, sets the CPU level, tests the level with one key and saves it onto the ladder; it refuses levels where a start is blocked or the runners cannot reach each other. Not in it: renaming, deleting levels, moving a whole stack at once, two-player matches on own levels.
