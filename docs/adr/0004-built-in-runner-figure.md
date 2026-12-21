# ADR-0004: The runners stay a figure built in code

**Status:** Accepted (2026-12-21)
**Date:** 2026-12-21
**Deciders:** Project owner

## Context

`ARCHITECTURE.md` §11 (M6 there, M7 in ADR-0003) asks for a skinned GLB runner with animation clips. In the normal view, with the glyph look and the 24 x 24 m arena, a runner is only about 5 by 7 glyphs, so a detailed model would show only in the runner cam. A GLB runner also needs an asset with a licence, an importer, skinning in the renderer, and new tuning of the tag rules, since hand positions decide tags.

## Decision

1. The runners stay a figure posed in code (`games/chase/src/mannequin.rs`). M7 improves it: a rounded body shape, feet that plant without sliding, hands that grip ledges and obstacles.
2. Tag volumes stay on its hands, computed in the deterministic tick.
3. No glTF import or skinned meshes in M7. A real model can come later and needs its own ADR.
4. The rest of the milestone stands: sound over kira, no visible foot sliding (checked with a metric), tags only on hand contact, and the rollback tests still pass.

## Consequences

- No outside assets or licences, and no new importer dependency.
- Sounds are generated in code for the same reason (`games/chase/src/sound.rs`); the audio crate reads no files yet.
- `ARCHITECTURE.md` text about a skinned GLB runner is superseded for M7.
