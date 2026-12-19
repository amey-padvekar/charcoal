// Glyph look, classic style (TS_ENGINE_LOOK.md §3): the CELL pass turns
// SAMPLES x SAMPLES scene texels into one glyph code and colour per cell;
// the GLYPH pass draws each cell's glyph from the atlas at full resolution.

struct GlyphGlobals {
    clear: vec4<f32>,
    // cols, rows, cell_w, cell_h.
    grid: vec4<u32>,
    // outline code, samples per cell, unused, unused.
    misc: vec4<u32>,
    // Per material: ramp start, ramp length, flags (1 character, 2 effect), exposure.
    materials: array<vec4<f32>, 64>,
};

const EMPTY: u32 = 255u;
const NONE: u32 = 255u;

@group(0) @binding(0) var<uniform> g: GlyphGlobals;
// CELL pass: scene colour and aux. GLYPH pass: cells and atlas.
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn material_at(texel: vec2<i32>) -> u32 {
    return u32(round(textureLoad(tex_b, texel, 0).a * 255.0));
}

fn flags(m: u32) -> u32 {
    if m == NONE {
        return 0u;
    }
    return u32(g.materials[m].z);
}

fn is_character(m: u32) -> bool {
    return (flags(m) & 1u) != 0u;
}

fn is_effect(m: u32) -> bool {
    return (flags(m) & 2u) != 0u;
}

// The material that wins a cell: the most common one among its samples,
// characters winning ties so small runners keep their cells.
fn cell_material(cell: vec2<i32>) -> u32 {
    let n = i32(g.misc.y);
    var best = NONE;
    var best_count = 0;
    // An effect wins the cell however few samples it covers.
    for (var i = 0; i < n * n; i++) {
        let m = material_at(cell * n + vec2<i32>(i % n, i / n));
        if is_effect(m) {
            return m;
        }
    }
    for (var i = 0; i < n * n; i++) {
        let m = material_at(cell * n + vec2<i32>(i % n, i / n));
        var count = 0;
        for (var j = 0; j < n * n; j++) {
            if material_at(cell * n + vec2<i32>(j % n, j / n)) == m {
                count++;
            }
        }
        let wins = count > best_count || (count == best_count && is_character(m) && !is_character(best));
        if wins {
            best = m;
            best_count = count;
        }
    }
    return best;
}

fn in_grid(cell: vec2<i32>) -> bool {
    return all(cell >= vec2<i32>(0)) && all(cell < vec2<i32>(g.grid.xy));
}

// Silhouette glyph for a character cell next to non-character cells, or EMPTY.
fn outline(cell: vec2<i32>) -> u32 {
    let centre = vec2<i32>(i32(g.misc.y) / 2);
    let open = vec4<bool>(
        !in_grid(cell + vec2<i32>(-1, 0)) || !is_character(material_at((cell + vec2<i32>(-1, 0)) * i32(g.misc.y) + centre)),
        !in_grid(cell + vec2<i32>(1, 0)) || !is_character(material_at((cell + vec2<i32>(1, 0)) * i32(g.misc.y) + centre)),
        !in_grid(cell + vec2<i32>(0, -1)) || !is_character(material_at((cell + vec2<i32>(0, -1)) * i32(g.misc.y) + centre)),
        !in_grid(cell + vec2<i32>(0, 1)) || !is_character(material_at((cell + vec2<i32>(0, 1)) * i32(g.misc.y) + centre)),
    );
    let side = open.x || open.y;
    let end = open.z || open.w;
    let base = g.misc.x; // OUTLINE "|-/\"
    if side && end {
        // Screen y grows down: top-left and bottom-right corners run "/".
        if (open.x && open.z) || (open.y && open.w) {
            return base + 2u;
        }
        return base + 3u;
    }
    if side {
        return base;
    }
    if end {
        return base + 1u;
    }
    return EMPTY;
}

@fragment
fn fs_cell(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let cell = vec2<i32>(pos.xy);
    let m = cell_material(cell);
    if m == NONE {
        return vec4<f32>(0.0, 0.0, 0.0, f32(EMPTY) / 255.0);
    }
    // Average the samples of the winning material.
    let n = i32(g.misc.y);
    var sum = vec3<f32>(0.0);
    var count = 0.0;
    for (var i = 0; i < n * n; i++) {
        let texel = cell * n + vec2<i32>(i % n, i / n);
        if material_at(texel) == m {
            sum += textureLoad(tex_a, texel, 0).rgb;
            count += 1.0;
        }
    }
    let mat = g.materials[m];
    let lit = sum / count * mat.w;
    let lum = dot(lit, vec3<f32>(0.2126, 0.7152, 0.0722));
    let len = u32(mat.y);
    var code = u32(mat.x) + min(u32(max(lum, 0.0) * f32(len)), len - 1u);
    if is_character(m) {
        let edge = outline(cell);
        if edge != EMPTY {
            code = edge;
        }
    }
    // Ink density carries brightness, so keep the hue readable in dim cells.
    let fg = clamp(lit / max(max(lit.r, max(lit.g, lit.b)), 0.35), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(fg, f32(code) / 255.0);
}

@fragment
fn fs_glyph(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<u32>(pos.xy);
    let size = g.grid.zw;
    let cell = px / size;
    let c = textureLoad(tex_a, vec2<i32>(cell), 0);
    let code = u32(round(c.a * 255.0));
    if code == EMPTY {
        return g.clear;
    }
    let local = px % size;
    let ink = textureLoad(tex_b, vec2<i32>(i32(code * size.x + local.x), i32(local.y)), 0).r;
    return vec4<f32>(mix(g.clear.rgb, c.rgb, ink), 1.0);
}
