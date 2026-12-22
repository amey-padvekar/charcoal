# ADR-0005: Import static Blender models as GLB

**Status:** Accepted (2026-12-22), to be built in M9
**Date:** 2026-12-22
**Deciders:** Project owner

## Context

Every mesh is built in code through `MeshData::from_faces`. The owner wants to model in Blender and see the result in the glyph look. ADR-0004 left glTF import out of M7 and asked for a new ADR before adding it.

The glyph look needs no conversion of the model itself. The renderer draws any lit mesh and turns the picture into glyphs, so an imported model only has to become `MeshData`, a colour and a glyph material.

In the normal view a runner is only about 5 by 7 glyphs (ADR-0004). Strong silhouettes and separate materials show; small surface detail does not.

## Decision

1. Blender exports binary glTF (`.glb`). The engine does not read `.blend` files.
2. A new crate, `charcoal-assets`, loads GLB files with the `gltf` crate, the parser named in `ARCHITECTURE.md`. Its types stay inside the crate.
3. The first version covers static meshes only: triangles, node transforms and one base colour per material. It ignores textures. Skins, animations and unsupported mesh modes give a clear error.
4. Each Blender material becomes one mesh part, because an `Instance` has one colour and one glyph material. A versioned RON file next to the model maps material names to glyph materials. Unmapped materials use the plain brightness ramp.
5. Models are visual only. Arena colliders stay in the arena RON file, so replays, checksums and rollback do not change.
6. Models load at startup, never in the frame loop.
7. The work waits for M9 (arena tools), where new arenas need props. The couch and VS CPU playtests come first.

## Steps

1. **Loader.** Read a GLB, apply node transforms, and split it by material. Test with a small model made for this repo: triangle count, bounds, colours, and errors for a broken file.
2. **Renderer input.** Add a triangle constructor to `MeshData`, flat shaded like today. Bake node scale into the vertices, because instance transforms allow only rotation and translation.
3. **Look file.** Load the RON mapping, reject unknown versions and warn about names that match no material.
4. **First use.** Put one decorative prop outside the arena bounds, where it cannot mislead players about collision. Add a glyph snapshot test.
5. **Check in the game.** The owner judges whether the prop reads well in the glyph look. Stop here if it does not.
6. **Obstacle models.** Let an arena obstacle name a model to draw in place of its box. Warn when the model's bounds differ from the collider.

## Not included

- Skinned characters and animation clips. They need skinning in the renderer, and hand positions decide tags, so they need their own ADR.
- Textures, a model editor, hot reload of models, and UUID meta files.

## Consequences

- New dependency: `gltf`. Parsing GLB by hand would be more code and more risk. Check its version and features when adding it.
- Outside models need a licence that allows shipping them.
- Static props can be authored in Blender without touching the simulation.

## Open questions

- Whether flat shading is enough, or curved models need smooth normals. Step 5 answers this.
