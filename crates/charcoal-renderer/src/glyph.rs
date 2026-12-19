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

/// Silhouette outline glyphs for characters (spec §4, `OUTLINE`), in this order.
pub const OUTLINE: &str = "|-/\\";

/// Fallback ramp for material 0, "unassigned" (spec §4, `LUMINANCE`).
pub const LUMINANCE: &str = " .:-=+*#%@";

/// One surface type of the glyph look.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphMaterial {
    /// Candidate glyphs; sorted dark to bright by measured ink when the atlas is built.
    pub ramp: String,
    /// Characters get silhouette outlines where they meet anything else.
    pub character: bool,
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
    /// First code of `OUTLINE`.
    pub outline: u8,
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
            outline: 0,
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
        atlas.outline = atlas.codes.len() as u8;
        for c in OUTLINE.chars() {
            push(&mut atlas, c, raster.glyph(c));
        }

        // Interleave the slots row by row into one strip.
        let (w, h) = (cell_w as usize, cell_h as usize);
        atlas.pixels = vec![0; slots.len() * w * h];
        for (i, slot) in slots.iter().enumerate() {
            for y in 0..h {
                let dst = y * slots.len() * w + i * w;
                atlas.pixels[dst..dst + w].copy_from_slice(&slot[y * w..(y + 1) * w]);
            }
        }
        atlas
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

fn ink(bitmap: &[u8]) -> u32 {
    bitmap.iter().map(|&v| u32::from(v)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas() -> Atlas {
        Atlas::new(
            8,
            14,
            &[GlyphMaterial {
                ramp: "@.#:.".into(),
                character: true,
                effect: false,
                exposure: 3.0,
            }],
        )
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
        let outline: String = a.codes[a.outline as usize..].iter().collect();
        assert_eq!(outline, OUTLINE);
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
        let bar = a.outline as usize;
        assert!(slot_ink(at) > slot_ink(bar), "@ inks more than |");
        assert!(slot_ink(bar) > 0);
    }
}
