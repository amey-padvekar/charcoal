//! Glyph atlas and glyph materials for the glyph look (TS_ENGINE_LOOK.md §4, §5).
//!
//! CPU only: rasterises glyphs from the bundled font into one cell-sized slot
//! each, measures their ink, and lays out each material's ramp as a run of
//! consecutive codes so the GPU can index it directly.

use fontdue::{Font, FontSettings};

/// DejaVu Sans Mono Bold, one of the spec's default fonts (free license, see
/// `assets/fonts/LICENSE-DejaVu.txt`).
const FONT: &[u8] = include_bytes!("../assets/fonts/DejaVuSansMono-Bold.ttf");

/// Glyph height as a fraction of the cell height (spec §2).
const GLYPH_HEIGHT: f32 = 0.78;

/// Code of an empty cell.
pub const EMPTY: u8 = 255;

/// Glyphs that draw edges, matched by where in the cell their ink lies.
pub const EDGES: &str = "|-/\\_'`,.";

/// Fallback ramp for material 0, "unassigned" (spec §4, `LUMINANCE`).
pub const LUMINANCE: &str = " .:-=+*#%@";

/// Characters the HUD can draw (TS_ENGINE_LOOK.md §9): printable ASCII and
/// box-drawing frames. Code `i` is the `i`-th character; others draw as `?`.
pub const UI_CHARS: &str = concat!(
    " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`",
    "abcdefghijklmnopqrstuvwxyz{|}~",
    "─│┌┐└┘├┤┬┴┼═║╔╗╚╝█▀▄",
);

/// UI cell size in pixels for an output of `width` x `height`: about 32 rows
/// whatever the resolution, so HUD text is as readable on a high-DPI display,
/// but at least 42 columns in a narrow window. Capped so the one-row atlas
/// stays within the 8192-pixel texture limit.
pub fn ui_cell(width: u32, height: u32) -> (u32, u32) {
    let w = (height / 56).min(width / 42).clamp(8, 64);
    (w, w * 7 / 4)
}

/// One surface type of the glyph look.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphMaterial {
    /// Candidate glyphs; sorted dark to bright by measured ink when the atlas is built.
    pub ramp: String,
    /// Characters win cells they share evenly, and get finer edges (a limb
    /// over the body).
    pub character: bool,
    /// Draw lines where the surface ends in front of something farther, and
    /// where it folds.
    pub edges: bool,
    /// Tint of the cell behind the glyph, as a share of the lit colour.
    pub background: f32,
    /// Effects win any cell they touch, over nearer surfaces and with little
    /// coverage (spec §5): markers, slashes, sparks.
    pub effect: bool,
    /// Brightness multiplier before choosing a glyph (spec: 3 for characters).
    pub exposure: f32,
}

/// Rasterised glyphs, one `cell_w` x `cell_h` slot per code, side by side.
#[derive(Debug, Clone)]
pub struct Atlas {
    pub cell_w: u32,
    pub cell_h: u32,
    /// Coverage, row-major, `codes.len() * cell_w` wide and `cell_h` tall.
    pub pixels: Vec<u8>,
    /// The character drawn by each code.
    pub codes: Vec<char>,
    /// First code and length of each material's ramp, dark to bright.
    pub ramps: Vec<(u8, u8)>,
    /// First code of `EDGES`.
    pub edges: u8,
    /// Shapes an edge can have in a cell and the code that draws each: how
    /// much ink lies in each sixth (2 wide, 3 tall, row by row), as a unit
    /// vector.
    pub edge_shapes: Vec<([f32; 6], u8)>,
}

impl Atlas {
    /// Builds the atlas for `materials`; material 0 is always the `LUMINANCE` fallback.
    ///
    /// # Panics
    /// If the ramps need more than 254 glyphs in total.
    pub fn new(cell_w: u32, cell_h: u32, materials: &[GlyphMaterial]) -> Self {
        let font = Font::from_bytes(FONT, FontSettings::default()).expect("bundled font parses");
        let raster = Raster::new(&font, cell_w, cell_h);
        let mut atlas = Atlas {
            cell_w,
            cell_h,
            pixels: Vec::new(),
            codes: Vec::new(),
            ramps: Vec::new(),
            edges: 0,
            edge_shapes: Vec::new(),
        };
        let mut slots: Vec<Vec<u8>> = Vec::new();
        let mut push = |atlas: &mut Atlas, c: char, bitmap: Vec<u8>| {
            atlas.codes.push(c);
            slots.push(bitmap);
            assert!(atlas.codes.len() < EMPTY as usize, "too many glyphs");
        };
        let fallback = GlyphMaterial {
            ramp: LUMINANCE.into(),
            character: false,
            edges: false,
            background: 0.0,
            effect: false,
            exposure: 1.0,
        };
        for m in std::iter::once(&fallback).chain(materials) {
            let start = atlas.codes.len() as u8;
            for (c, bitmap) in raster.ramp(&m.ramp) {
                push(&mut atlas, c, bitmap);
            }
            atlas.ramps.push((start, atlas.codes.len() as u8 - start));
        }
        atlas.edges = atlas.codes.len() as u8;
        for c in EDGES.chars() {
            let bitmap = raster.glyph(c);
            let code = atlas.codes.len() as u8;
            if c == '|' {
                // It stands for an upright line anywhere across the cell.
                let (all, half) = (6f32.sqrt().recip(), 3f32.sqrt().recip());
                atlas.edge_shapes.extend([
                    ([all; 6], code),
                    ([half, 0.0, half, 0.0, half, 0.0], code),
                    ([0.0, half, 0.0, half, 0.0, half], code),
                ]);
            } else {
                atlas
                    .edge_shapes
                    .push((shape(&bitmap, cell_w, cell_h), code));
            }
            push(&mut atlas, c, bitmap);
        }

        atlas.pixels = strip(&slots, cell_w, cell_h);
        atlas
    }

    /// The HUD's own atlas: one slot per [`UI_CHARS`] character, no ramps.
    pub fn ui(cell_w: u32, cell_h: u32) -> Self {
        let font = Font::from_bytes(FONT, FontSettings::default()).expect("bundled font parses");
        let raster = Raster::new(&font, cell_w, cell_h);
        let slots: Vec<Vec<u8>> = UI_CHARS.chars().map(|c| raster.glyph(c)).collect();
        Atlas {
            cell_w,
            cell_h,
            pixels: strip(&slots, cell_w, cell_h),
            codes: UI_CHARS.chars().collect(),
            ramps: Vec::new(),
            edges: 0,
            edge_shapes: Vec::new(),
        }
    }

    pub fn width(&self) -> u32 {
        self.codes.len() as u32 * self.cell_w
    }
}

/// Rasterises single glyphs into cell-sized bitmaps.
struct Raster<'a> {
    font: &'a Font,
    cell_w: u32,
    cell_h: u32,
    px: f32,
    baseline: f32,
}

impl<'a> Raster<'a> {
    fn new(font: &'a Font, cell_w: u32, cell_h: u32) -> Self {
        // Size the font so ascent + descent fill GLYPH_HEIGHT of the cell, centred.
        let probe = font
            .horizontal_line_metrics(100.0)
            .expect("bundled font has horizontal metrics");
        let px = 100.0 * GLYPH_HEIGHT * cell_h as f32 / (probe.ascent - probe.descent);
        let line = font.horizontal_line_metrics(px).expect("metrics");
        let margin = (cell_h as f32 - (line.ascent - line.descent)) / 2.0;
        Self {
            font,
            cell_w,
            cell_h,
            px,
            baseline: margin + line.ascent,
        }
    }

    /// Coverage bitmap of `c`, `cell_w` x `cell_h`, centred horizontally.
    fn glyph(&self, c: char) -> Vec<u8> {
        let (w, h) = (self.cell_w as i32, self.cell_h as i32);
        let mut out = vec![0u8; (w * h) as usize];
        let (m, bitmap) = self.font.rasterize(c, self.px);
        let left = ((w as f32 - m.advance_width) / 2.0).round() as i32 + m.xmin;
        let top = (self.baseline - (m.ymin + m.height as i32) as f32).round() as i32;
        for gy in 0..m.height as i32 {
            for gx in 0..m.width as i32 {
                let (x, y) = (left + gx, top + gy);
                if (0..w).contains(&x) && (0..h).contains(&y) {
                    out[(y * w + x) as usize] = bitmap[(gy * m.width as i32 + gx) as usize];
                }
            }
        }
        out
    }

    /// The distinct glyphs of `chars`, sorted by measured ink (stable for ties).
    fn ramp(&self, chars: &str) -> Vec<(char, Vec<u8>)> {
        let mut seen = Vec::new();
        let mut glyphs: Vec<(char, Vec<u8>)> = chars
            .chars()
            .filter(|c| {
                let new = !seen.contains(c);
                seen.push(*c);
                new
            })
            .map(|c| (c, self.glyph(c)))
            .collect();
        glyphs.sort_by_key(|(_, b)| ink(b));
        glyphs
    }
}

/// Interleaves cell-sized slots row by row into one strip, slot `i` at x = i * cell_w.
fn strip(slots: &[Vec<u8>], cell_w: u32, cell_h: u32) -> Vec<u8> {
    let (w, h) = (cell_w as usize, cell_h as usize);
    let mut pixels = vec![0; slots.len() * w * h];
    for (i, slot) in slots.iter().enumerate() {
        for y in 0..h {
            let dst = y * slots.len() * w + i * w;
            pixels[dst..dst + w].copy_from_slice(&slot[y * w..(y + 1) * w]);
        }
    }
    pixels
}

/// HUD cells for a `cols` x `rows` grid, row-major: linear RGB as bytes,
/// then the [`UI_CHARS`] code plus one (0 where no text is).
pub(crate) fn ui_layout(cols: u32, rows: u32, texts: &[crate::Text]) -> Vec<[u8; 4]> {
    let (cols, rows) = (cols as i32, rows as i32);
    let mut cells = vec![[0u8; 4]; (cols * rows) as usize];
    let unknown = UI_CHARS.chars().position(|c| c == '?').unwrap_or(0);
    for t in texts {
        let row = if t.row < 0 { rows + t.row } else { t.row };
        let col = if t.col < 0 { cols + t.col } else { t.col };
        if !(0..rows).contains(&row) {
            continue;
        }
        let [r, g, b, _] = t.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        for (i, c) in t.text.chars().enumerate() {
            let x = col + i as i32;
            if !(0..cols).contains(&x) {
                continue;
            }
            let code = UI_CHARS.chars().position(|u| u == c).unwrap_or(unknown);
            cells[(row * cols + x) as usize] = [r, g, b, code as u8 + 1];
        }
    }
    cells
}

/// Ink per sixth of the cell, as a unit vector.
fn shape(bitmap: &[u8], cell_w: u32, cell_h: u32) -> [f32; 6] {
    let (w, h) = (cell_w as usize, cell_h as usize);
    let mut out = [0.0f32; 6];
    for (i, v) in bitmap.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        out[y * 3 / h * 2 + x * 2 / w] += f32::from(*v);
    }
    let len = out.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    out.map(|v| v / len)
}

fn ink(bitmap: &[u8]) -> u32 {
    bitmap.iter().map(|&v| u32::from(v)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_text_scales_with_the_output() {
        assert_eq!(ui_cell(1280, 800), (14, 24));
        assert_eq!(ui_cell(2560, 1600), (28, 49));
        // Narrow and tiny windows, and the atlas limit at 8K and beyond.
        assert!(840 / ui_cell(840, 1600).0 >= 42);
        assert_eq!(ui_cell(0, 0), (8, 14));
        let (w, _) = ui_cell(20_000, 20_000);
        assert!(UI_CHARS.chars().count() as u32 * w <= 8192);
    }

    fn atlas() -> Atlas {
        Atlas::new(
            8,
            14,
            &[GlyphMaterial {
                ramp: "@.#:.".into(),
                character: true,
                edges: true,
                background: 0.2,
                effect: false,
                exposure: 3.0,
            }],
        )
    }

    #[test]
    fn ui_atlas_and_layout() {
        let ui = Atlas::ui(8, 14);
        assert_eq!(ui.codes.len(), UI_CHARS.chars().count());
        assert!(ui.codes.len() < 255);
        assert_eq!(ui.pixels.len(), ui.codes.len() * 8 * 14);
        let text = |col, row, s: &str| crate::Text {
            col,
            row,
            text: s.into(),
            color: [1.0, 0.5, 0.0, 1.0],
        };
        let code = |c| UI_CHARS.chars().position(|u| u == c).unwrap() as u8 + 1;
        // "Hi" at the top left, "┐" at the bottom right corner, an unknown
        // character as '?', and text running off the edge clipped.
        let cells = ui_layout(
            4,
            3,
            &[
                text(0, 0, "Hi"),
                text(-1, -1, "┐"),
                text(1, 1, "é"),
                text(3, 0, "xyz"),
            ],
        );
        assert_eq!(cells[0], [255, 128, 0, code('H')]);
        assert_eq!(cells[1][3], code('i'));
        assert_eq!(cells[2][3], 0, "no text here");
        assert_eq!(cells[3][3], code('x'));
        assert_eq!(cells[4 + 1][3], code('?'));
        assert_eq!(cells[11][3], code('┐'));
    }

    #[test]
    fn ramps_are_runs_sorted_by_ink() {
        let a = atlas();
        assert_eq!(a.ramps.len(), 2, "fallback plus one material");
        let (start, len) = a.ramps[1];
        let ramp: String = a.codes[start as usize..(start + len) as usize]
            .iter()
            .collect();
        assert_eq!(ramp, ".:#@", "duplicates dropped, dark to bright");
        assert_eq!(
            a.codes[a.ramps[0].0 as usize], ' ',
            "fallback ramp starts empty"
        );
        let edges: String = a.codes[a.edges as usize..].iter().collect();
        assert_eq!(edges, EDGES);
    }

    #[test]
    fn edge_shapes_say_where_the_ink_is() {
        let a = atlas();
        let of = |c| {
            let has = |s: &&([f32; 6], u8)| a.codes[usize::from(s.1)] == c;
            a.edge_shapes.iter().find(has).unwrap().0
        };
        // Top left, top right, middle left, middle right, bottom left, bottom right.
        let (slash, low, bar) = (of('/'), of('_'), of('|'));
        assert!(slash[1] > slash[0] && slash[4] > slash[5], "{slash:?}");
        assert!(low[4] > 0.5 && low[5] > 0.5, "{low:?}");
        assert!(bar.iter().all(|v| *v > 0.1), "{bar:?}");
    }

    #[test]
    fn glyphs_fit_their_slots() {
        let a = atlas();
        assert_eq!(a.pixels.len() as u32, a.width() * a.cell_h);
        let slot_ink = |code: usize| -> u32 {
            (0..a.cell_h as usize)
                .map(|y| {
                    let row = y * a.width() as usize + code * a.cell_w as usize;
                    ink(&a.pixels[row..row + a.cell_w as usize])
                })
                .sum()
        };
        assert_eq!(slot_ink(0), 0, "space is empty");
        let at = a.codes.iter().position(|&c| c == '@').unwrap();
        let bar = a.edges as usize;
        assert!(slot_ink(at) > slot_ink(bar), "@ inks more than |");
        assert!(slot_ink(bar) > 0);
    }
}
