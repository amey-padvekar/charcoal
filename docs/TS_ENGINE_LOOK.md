# The TypeScript engine's look: rendering and graphic style

This note records how the TypeScript Charcoal Engine draws its worlds, so the Rust engine can
reproduce the look on purpose instead of by accident. The source is in the private repo
`amey-padvekar/charcoal-engine-ts` (pushed 2026-12-15). The renderer lives in `src/render/`:
`AsciiRenderer.ts` (passes and settings), `shaders.ts` (all GLSL), `atlas.ts` (glyphs and fonts) and
`materials.ts` (glyph materials). Paths below are in that repo.

## 1. The idea in one paragraph

A normal 3D scene (three.js meshes, lights, shadows, glTF characters) is rendered into a small
off-screen image. That image is then read back as a grid of character cells. Every cell becomes one
coloured glyph drawn from a font atlas, chosen by the cell's light pattern, surface type and edges.
Everything runs on the GPU in full-screen passes. The world is 3D, but what the player sees is text.

## 2. The cell grid

| Setting | Default | Notes |
|---|---|---|
| Cell width | 4 CSS px | `cellWidth`; small cells give fine detail |
| Cell aspect | 1.8 (height / width) | Cells are tall, like terminal cells |
| Device pixel ratio | capped at 2 | Cell size in device px = CSS px × DPR |
| Font | Menlo, Consolas, DejaVu Sans Mono, monospace; **bold**; glyph height 0.78 of the cell | `DEFAULT_FONT` in `atlas.ts` |
| Background | linear rgb (0.02, 0.024, 0.04) | Near-black blue; empty cells show it |

The grid is `ceil(width / cellW) × ceil(height / cellH)`. At 1280×800 with DPR 2 that is about
320×111 cells.

## 3. Pass structure

### Scene passes (both styles)

Two renders of the same scene into the same small targets, with nearest filtering:

1. **Colour pass.** Ordinary lit rendering: three.js lights and PCF soft shadow maps (the shadow map
   updates by hand once per frame, not automatically). This target also carries depth.
2. **Aux pass.** The same meshes, each swapped to an aux material that writes the **view-space normal**
   in rgb and the **glyph material ID** in alpha (8 bits, ID / 255). Lines (hair, strands) get normals
   facing the camera. Points (sparks) have their own aux material. Untagged meshes get material 0,
   "unassigned", which uses a plain brightness ramp.

The scene targets are sized at **cells × samples per cell**, not at screen resolution:

- Detailed style: 4×6 texels per cell ("normal") or 6×9 ("high", about twice the cost).
- Classic style: 3×3 texels per cell.

Only the last pass, which draws the glyphs, runs at full screen resolution.

### Classic style (the original look)

`colour + aux → CELL pass → GLYPH pass`

- **CELL pass** (one texel per cell): average the 3×3 samples, pick a glyph from the material's
  brightness ramp, and add outlines and grass. Effects win the cell over nearer surfaces; otherwise the
  nearest surface does.
- **Outlines** go only on characters. A character cell next to a non-character cell gets a silhouette
  glyph (`| - / \`), and so does a strong depth step inside a character (a limb over the body).
  **Creases** are drawn where the normal turns sharply (straps, rims, folds).
- Codes are 8 bits (255 = empty), so the classic glyph rows come first in the atlas.
- **GLYPH pass**: each screen pixel reads its cell's colour and code, then looks the glyph up in the atlas.

### Detailed style (the default)

`colour + aux → AO → SUMMARY → (OVERLAY) → SELECT → BLUR ×2 → DETAILED GLYPH`

1. **AO.** Screen-space ambient occlusion at the supersampled resolution. It samples a disc of nearby
   depths against the normal's hemisphere, with a fixed 4×4 rotation pattern so averaging into cells
   smooths the noise away. It works with orthographic and perspective cameras. Lit surfaces darken in
   creases and contact areas, and ground keeps AO in its light value so grass shows contact shadows.
2. **SUMMARY** (one texel per cell, 4 float targets). It stores the average colour, the nearest surface
   (material ID, normal, depth) and the **brightness of six regions** (2 wide × 3 tall, each 2×2 texels).
3. **OVERLAY.** Particles are drawn as one-pixel points at cell resolution. Each writes its own glyph
   code, colour, glow and depth, and shows where it is in front of the surface.
4. **SELECT** chooses the glyph for every cell, in this order:
   - **Edges.** Depth steps against farther surfaces or empty space, and creases where the surface turns
     (`depthEdge` 0.3 m, growing slowly with distance; `creaseLimit` 0.62 = 1 − cos angle). Edge glyphs:
     `| - / \ _`.
   - **Shape matching.** Each glyph has a precomputed descriptor: how much ink falls in each of the six
     regions, normalised per region by the inkiest glyph. The cell's six brightnesses are
     contrast-sharpened (`contrast` 1.6), pushed darker next to brighter neighbouring cells so strokes
     lean away from boundaries (`edgeContrast` 2.2), scaled by `density` 0.7, and matched to the closest
     glyph. Only cells whose light is uneven enough (`shapeThreshold` 0.35) are shape-matched. Flat
     cells use the material's ramp, which acts as the surface's texture.
   - **Hysteresis** against last frame (`hysteresis` 0.12): keep the old glyph unless the new one is
     clearly better. This cuts flicker. It only works when an orthographic camera moved by a whole
     number of cells: the renderer tracks the camera and shifts the previous grid. Rotation, zoom or a
     perspective camera turns it off for that frame.
   - **Brightness ramp** for materials that opt out of shapes (or when palettes are off).
   - **Two-tone cells.** Each cell also gets a background colour: a fraction of the surface colour
     (default 0.22 of it; 0 for ground and effects).
   - **Glyph colour.** Hue stays readable in dim cells, because the glyph's ink density already carries
     brightness.
   - **Glow emission** from effect materials and very bright surfaces (`bloom` 0.6).
   - **Grass**, **fog**, **mist** and **darkness** (sections 7 and 8).
5. **BLUR ×2.** A separable blur of the glow, one cell per tap. The vertical pass uses fewer cells,
   because cells are tall.
6. **DETAILED GLYPH** (full resolution). It draws the background, then the glow (`glowAmount` 0.8), then
   the glyph from the atlas. **Colour grading** happens per cell: exposure, contrast, saturation, split
   toning (shadow and highlight tints) and vignette. Grading per cell keeps it on the grid. The UI layer
   is composited on top here.

Glyph codes in the detailed style are floats, so the atlas can hold many glyphs. `renderer.cells()`
reads the finished grid back (8 bytes per cell: fg rgb, code low byte, bg rgb, code high byte;
0xFFFF = empty). Tests and the snapshot compare tool use this.

## 4. Glyph sets and ramps

All glyphs are rasterised into one atlas texture, one cell-sized slot each, with code = row × cols + index.

**Shape sets** (what the detailed style matches against):

- `SHAPE_GLYPHS` (default): `` .,:;'`"^~-_=+*|/\()<>[]{}#%@vxoc`` plus corner, fork, tick and dot
  shapes that follow edges and folds. Letters are mostly left out, because letters on flat surfaces
  read as text noise.
- `BLOCK_GLYPHS`: halves, quadrants and shades (`▀▄▌▐▘▝▖▗▚▞▛▜▙▟░▒▓█`) for chunky detail.
- `SEXTANT_GLYPHS`: every 2×3 filled pattern. These match the six regions exactly, for a
  pixel-art-like look.
- `ASCII_GLYPHS`: all printable ASCII, for special looks.

Box-drawing characters, block elements, quadrants and sextants are **drawn as exact shapes reaching the
cell edges**, not taken from the font, so frames and bars join without gaps in any font.

**Ramps** (dark to bright), in `RAMPS`:

| Ramp | Characters | Use |
|---|---|---|
| `fine` | the classic 70-step ramp `` .'`^",:;Il!i><~+_-?][}{1)(\|\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$`` | finest shading |
| `masonry` | `.,:;-=+*%#&8$@MWB` | stone, walls |
| `smooth` | `` .`',:;-~=+*co%# `` | skin, cloth, leather |
| `foliage` | `` .,'`:;"*^v%&#@ `` | leaves, bushes |
| `metal` | `.,:;-=+*xX#%@M` | hard, bright surfaces |
| `soil` | `` (4 spaces)..,`':;" `` | bare ground, mostly empty |

`renderer.ramp(chars)` sorts any character pool by **measured ink in the actual font** (equal ink keeps
the given order). A material therefore gets evenly spaced shades whatever font is in use. Ramps for solid
things start with a visible mark, not a space, so dark parts never draw as holes.

Fixed rows: `LUMINANCE` ` .:-=+*#%@` (fallback), `OUTLINE` `|-/\`, `GRASS` ``|/\_~-,'`.;"*o``,
`EDGES` `|-/\_`, `MIST` `~-.`. Glyphs added at runtime (particles, UI) are appended to the atlas, and their
codes are rebuilt with it.

## 5. Glyph materials

Every surface type is a named **glyph material** with a numeric ID (at most 64; 0 = unassigned). Meshes
carry the ID through the aux pass. Options (`GlyphMaterialDef` in `materials.ts`):

| Option | Meaning | Default |
|---|---|---|
| `glyphs` | brightness ramp, dark to bright | required |
| `character` | silhouette outlines, inner depth edges, creases, own exposure | false |
| `exposure` | brightness multiplier before choosing a glyph | 3 for characters (`characterExposure`), else 1 |
| `effect` | wins its cell over nearer surfaces (slashes, shockwaves, sparks); draws even with little coverage; carries its own light | false |
| `ground` | grass grows on it; its lit colour is read as light and shadow | false |
| `tint` | fixed glyph colour scaled by brightness (telegraphs, warnings) | none |
| `shape` | detailed: choose by shape instead of the ramp | true, except ground |
| `edges` | `none`, `outline` (silhouette against farther or empty), `all` (adds creases) | `all` for characters, `none` for ground and effects, else `outline` |
| `background` | two-tone background as a fraction of surface colour | 0.22; 0 for ground and effects |
| `glow` | light spread into neighbouring cells | 0.6 for effects, else 0 |

Character materials get a high exposure (3) so dark costumes still use the whole ramp. This is a
deliberate art choice: characters read brighter and more detailed than the world.

**Per-model looks.** The model editor saves an `ascii-look` JSON file next to each glTF. It maps each
source material ("part") to glyph options, an optional colour override and visibility. Games load it with
the model:

```json
{ "format": "ascii-look", "version": 1, "model": "knight.glb",
  "parts": { "Leather": { "glyphs": ".,:;-=+*", "character": true, "color": "#7a5236" } } }
```

## 6. Default tuning (detailed style)

`contrast 1.6, density 0.7, shapeThreshold 0.35, edgeContrast 2.2, depthEdge 0.3, creaseLimit 0.62,
hysteresis 0.12, bloom 0.6, glowAmount 0.8, ao { radius 0.5, strength 3 }, supersample normal (4×6)`.

Runtime toggles, all on by default: outlines, palettes (per-material ramps), creases, grass, shapes,
two-tone, glow, stable (hysteresis).

## 7. Light and atmosphere

- **Day cycle** (`lights/DayCycle.ts`, `skyAt(hour)`). The key light is the sun from about 6 to 19 and
  the moon otherwise, crossing along an azimuth that lights an isometric camera from the front left.
  The values are hand-tuned for glyphs: **by day the sun carries about 5× the fill**, so shadows and
  slopes read through thin glyph strokes, and **at night ambient is kept low so torches dominate**.
  The sky state also gives matching fog, mist and empty-cell colours, and a 0..1 night factor for
  torches, darkness and grading.
- **Torches** (`lights/Torch.ts`): point lights with small shadow maps (256 px by default).
- **Shadow fitter** (`lights/ShadowFitter.ts`): fits a 2048 px directional shadow map around the
  camera's view, with a texel-snapped box so shadows don't swim. A shadow budget (`ShadowBudget.ts`) gives cube-map shadows to only the `count` point lights nearest
  the player each frame, always exactly `count`, so shaders never recompile as shadows move.
- **Fog**: distance and height fog (density, start, height, falloff). Off by default.
- **Mist**: drifting ground mist that fades colours and, where it is thick, **draws its own wisps**
  (`~ - .`). Off by default.
- **Darkness thinning**: dim cells drop glyphs out instead of only getting darker. Below `low` (0.04)
  a cell almost never draws; above `high` (0.32) it always does. The pattern is **world-anchored**, so it
  doesn't crawl when the camera moves. Off by default. This is the "glyphs fade into the dark" look.

## 8. Grass

Grass is procedural: no grass meshes exist. In the SELECT pass, every cell over a `ground` material
works out where its view ray meets the ground and which blades grow there.

- Blades are **world-anchored** (hashed from the root position), so they stay put as the camera moves.
  On hills, the cell's depth gives the local ground height, quantised to 2 cm so depth noise doesn't
  change which blades grow.
- Each blade roots on the ground and grows **up the screen through several rows**. The front-most blade
  covering a cell wins, and a blade only covers another surface when its root is nearer the camera.
- **Tufts**: blades grow in clumps around jittered centres, taller in the middle and fanning outward
  (`\|/`), with bare gaps between clumps. **Lush**: a dense meadow up to about knee height that
  swallows feet and shins, with white flowers.
- **Wind**: a steady lean, gusts rolling across the field, and per-blade flutter. **Movers** (up to 32
  bodies, footsteps or sweeps) push grass aside. **Bend physics** (a texture from `GrassPhysics`) keeps
  grass bent after something passes, then lets it spring back. A painted **mask** thins and shortens
  grass on paths and clearings.
- Glyphs are chosen by blade lean (`| / \ _ ~ - , ' ` . ; " * o`). Blades get root, low, high and dry
  colours. Slopes facing the light brighten and slopes facing away darken, more than plain lighting
  would (`relief`), so hills read through the grass. Each blade faces its own way, so some catch the
  light. Dense tufts shade their bases.
- Behind the blades, the lit ground colour shows as a dim **soil background** (`soil` 0.13, moss tint),
  so pools of light, sun and shade still read. Bare paths show warm dirt with specks and grit.
- Grass needs no extra geometry, but it depends on an exact cell-to-world mapping. The classic style
  supports only orthographic cameras; the detailed style supports any camera.

## 9. Interface and particles

- **Glyph UI** (`ui/GlyphUI.ts`, `UIGrid.ts`): the HUD and menus are a separate glyph grid with its
  own atlas and cell size, composited over the world in the final pass. Boxes use box-drawing frames
  (`single`, `double`, `heavy`, `round`, `ascii`) with optional translucent backgrounds. Text is drawn in cells.
- **Particles** land on single cells with their own glyphs through the overlay target. They are not
  blended sprites.

## 10. Graphic style (art direction as approved)

From the ASCII Wanderer prototype, which the user approved, and the lab built on this engine:

- **Dark, mostly night scenes.** A near-black blue background, warm torch or lantern light as the main
  colour, and low ambient so light pools read. Shadows are dim glyph shadows, not black holes.
- **An isometric, orthographic camera** (`camera/IsoCamera.ts`), pulled back so **characters are
  small** in a wide world.
- **Fine-glyph characters**: small, detailed, outlined, brighter than the world (exposure 3), with
  creases on straps and rims. The user wanted the "Folk Heroes"-style fine character look.
- **Grass as tiny glyph strokes** that move with wind and bodies. The user approved this ("grass looks
  good for now").
- **Colour comes from the scene**: glyph colour is the lit surface colour, with a dim tinted cell
  background (two-tone). Effects glow into neighbouring cells. The palette is muted except for light
  sources and effects.
- **Stable, not shimmering**: hysteresis, world-anchored dithering and grass, and texel-snapped shadows
  all exist to stop glyphs crawling as the camera moves. Keep this in the Rust version; flicker was the
  main failure mode.
- **Two looks share one engine**: `classic` (brightness ramps plus character outlines, the original lab
  look) and `detailed` (shape-matched, edges everywhere, two-tone, glow). Games choose.

## 11. Notes for the Rust port

Design guidance only. The Rust engine is written new from this spec; no code is ported (ADR-0001 D7).

- **Port the pass chain, not three.js.** Only the colour and aux scene passes need a real mesh renderer.
  Everything after them is full-screen passes over small cell-sized targets, which map one to one to
  wgpu render or compute passes.
- **Keep the two-pass scene setup** (lit colour plus normal and material ID), or merge it into one pass
  with two render targets (MRT), which wgpu supports. Merging halves the scene cost.
- **Shape descriptors and ink ramps** are measured from the font at startup. Do the same with a Rust
  rasteriser such as fontdue. Draw box, block and sextant glyphs as exact shapes, as now.
- **Memory**: the scene targets are small (cells × 4×6). On 2026-12-15, the game in Chrome used about
  820 MB in total and Chrome alone about 240 MB, and the Rust spike (`experiments/charcoal-rs-spike`)
  used about 160 MB. The rest of the game's memory has not been broken down yet: measure before assuming
  where it goes.
- **Determinism and tests**: `cells()` readback and snapshot comparisons (`tests/`, `npm run compare`)
  made look changes reviewable. Rebuild that early in Rust: a headless render to a cell grid, compared
  against stored snapshots.
