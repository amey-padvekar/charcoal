// Glyph look (TS_ENGINE_LOOK.md §3): the CELL pass turns SX x SY scene texels
// into one glyph code, colour and background per cell; the GLYPH pass draws
// each cell's glyph from the atlas at full resolution.
//
// Edges come from the detailed style: a texel is on an edge where its surface
// ends in front of something farther, or folds. The edge texels in each sixth
// of the cell pick the line glyph with its ink in the same places.

struct GlyphGlobals {
    clear: vec4<f32>,
    // cols, rows, cell_w, cell_h.
    grid: vec4<u32>,
    // near, far, 1 for a perspective camera, unused.
    depth: vec4<f32>,
    // edge shape count, unused, unused, unused.
    misc: vec4<u32>,
    // Per material: ramp start, ramp length, flags (1 character, 2 effect, 4 edges), exposure.
    materials: array<vec4<f32>, 64>,
    // Per material: background share, unused, unused, unused.
    tones: array<vec4<f32>, 64>,
    // Two vectors per edge shape: ink per sixth of the cell (unit length), glyph code, unused.
    edges: array<vec4<f32>, 32>,
};

const EMPTY: u32 = 255u;
const NONE: u32 = 255u;
// Samples per cell, the same as SAMPLES in gpu.rs.
const SX: i32 = 4;
const SY: i32 = 6;
const N: i32 = 24;
// Depth steps that draw an edge, in metres: limbs over a body are close.
const STEP: f32 = 0.3;
const CHARACTER_STEP: f32 = 0.1;
// 1 - cos of the turn that draws a fold.
const CREASE: f32 = 0.62;
// How strongly surface texture shows against its background.
const TEXTURE: f32 = 0.35;

@group(0) @binding(0) var<uniform> g: GlyphGlobals;
// CELL pass: scene colour, aux and depth. GLYPH pass: cells, atlas and backgrounds.
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var tex_c: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn material_at(texel: vec2<i32>) -> u32 {
    return u32(round(textureLoad(tex_b, texel, 0).a * 255.0));
}

fn has(m: u32, flag: u32) -> bool {
    return m != NONE && (u32(g.materials[m].z) & flag) != 0u;
}

fn is_character(m: u32) -> bool {
    return has(m, 1u);
}

// A small difference in depth buffer value near `d`, in metres.
fn metres(delta: f32, d: f32) -> f32 {
    let near = g.depth.x;
    let far = g.depth.y;
    if g.depth.z == 0.0 {
        return delta * (far - near);
    }
    let z = near * far / (far - d * (far - near));
    return delta * (far - near) * z * z / (near * far);
}

fn on_edge(p: vec2<i32>, m: u32) -> bool {
    var steps = array<vec2<i32>, 4>(
        vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(-1, 0), vec2<i32>(0, -1),
    );
    let last = vec2<i32>(g.grid.xy) * vec2<i32>(SX, SY) - 1;
    let d = textureLoad(tex_c, p, 0).r;
    let normal = textureLoad(tex_b, p, 0).rgb * 2.0 - 1.0;
    let limit = select(STEP, CHARACTER_STEP, is_character(m));
    for (var i = 0; i < 4; i++) {
        let q = clamp(p + steps[i], vec2<i32>(0), last);
        let aux = textureLoad(tex_b, q, 0);
        let other = u32(round(aux.a * 255.0));
        if other == NONE {
            return true;
        }
        // Zero across any flat surface, however steep: only a break counts.
        let ahead = textureLoad(tex_c, q, 0).r;
        let behind = textureLoad(tex_c, clamp(p - steps[i], vec2<i32>(0), last), 0).r;
        if ahead > d && metres(ahead - 2.0 * d + behind, d) > limit {
            return true;
        }
        // One side of a fold draws it, or the line would be two texels wide.
        if i < 2 && other == m && dot(normal, aux.rgb * 2.0 - 1.0) < 1.0 - CREASE {
            return true;
        }
    }
    return false;
}

struct Cell {
    @location(0) glyph: vec4<f32>,
    @location(1) back: vec4<f32>,
};

@fragment
fn fs_cell(@builtin(position) pos: vec4<f32>) -> Cell {
    let origin = vec2<i32>(pos.xy) * vec2<i32>(SX, SY);
    var materials: array<u32, 24>;
    for (var i = 0; i < N; i++) {
        materials[i] = material_at(origin + vec2<i32>(i % SX, i / SX));
    }

    // The material that wins the cell: an effect however little it covers,
    // else the most common one, characters winning ties.
    var m = NONE;
    var best = 0;
    var effect = false;
    for (var i = 0; i < N; i++) {
        let mine = materials[i];
        if has(mine, 2u) {
            m = mine;
            effect = true;
            break;
        }
        var count = 0;
        for (var j = 0; j < N; j++) {
            count += i32(materials[j] == mine);
        }
        if count > best || (count == best && is_character(mine) && !is_character(m)) {
            m = mine;
            best = count;
        }
    }

    // Edge texels, and the nearest surface that has one. It takes the cell,
    // so a line is not broken where its surface covers little of a cell.
    var edges: array<bool, 24>;
    var front = NONE;
    var front_depth = 2.0;
    if !effect {
        for (var i = 0; i < N; i++) {
            let p = origin + vec2<i32>(i % SX, i / SX);
            edges[i] = has(materials[i], 4u) && on_edge(p, materials[i]);
            let d = textureLoad(tex_c, p, 0).r;
            if edges[i] && d < front_depth {
                front = materials[i];
                front_depth = d;
            }
        }
    }
    var code = EMPTY;
    if front != NONE {
        var sixths = array<f32, 6>();
        var count = 0;
        for (var i = 0; i < N; i++) {
            if edges[i] && materials[i] == front {
                sixths[(i / SX) / 2 * 2 + (i % SX) / 2] += 1.0;
                count++;
            }
        }
        // Fewer are a corner poking in from the next cell.
        if count >= 3 {
            m = front;
            let a = vec4<f32>(sixths[0], sixths[1], sixths[2], sixths[3]);
            let b = vec2<f32>(sixths[4], sixths[5]);
            var match_best = -1.0;
            for (var e = 0u; e < g.misc.x; e++) {
                let fit = dot(a, g.edges[2u * e]) + dot(b, g.edges[2u * e + 1u].xy);
                if fit > match_best {
                    match_best = fit;
                    code = u32(g.edges[2u * e + 1u].z);
                }
            }
        }
    }

    var out: Cell;
    out.back = g.clear;
    if m == NONE {
        out.glyph = vec4<f32>(0.0, 0.0, 0.0, f32(EMPTY) / 255.0);
        return out;
    }
    // Average the samples of the winning material.
    var sum = vec3<f32>(0.0);
    var count = 0.0;
    for (var i = 0; i < N; i++) {
        if materials[i] == m {
            sum += textureLoad(tex_a, origin + vec2<i32>(i % SX, i / SX), 0).rgb;
            count += 1.0;
        }
    }
    let mat = g.materials[m];
    let surface = sum / count;
    let lit = surface * mat.w;
    // Edges and characters stand out from the texture of the world's surfaces.
    let texture = code == EMPTY && has(m, 4u) && !is_character(m);
    if code == EMPTY {
        let lum = dot(lit, vec3<f32>(0.2126, 0.7152, 0.0722));
        let len = u32(mat.y);
        code = u32(mat.x) + min(u32(max(lum, 0.0) * f32(len)), len - 1u);
    }
    // Ink density carries brightness, so keep the hue readable in dim cells.
    let fg = clamp(lit / max(max(lit.r, max(lit.g, lit.b)), 0.35), vec3<f32>(0.0), vec3<f32>(1.0));
    let back = g.clear.rgb + surface * g.tones[m].x;
    out.glyph = vec4<f32>(select(fg, mix(back, fg, TEXTURE), texture), f32(code) / 255.0);
    out.back = vec4<f32>(back, 1.0);
    return out;
}

@fragment
fn fs_glyph(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<u32>(pos.xy);
    let size = g.grid.zw;
    let cell = vec2<i32>(px / size);
    let c = textureLoad(tex_a, cell, 0);
    let back = textureLoad(tex_c, cell, 0).rgb;
    let code = u32(round(c.a * 255.0));
    if code == EMPTY {
        return vec4<f32>(back, 1.0);
    }
    let local = px % size;
    let ink = textureLoad(tex_b, vec2<i32>(i32(code * size.x + local.x), i32(local.y)), 0).r;
    return vec4<f32>(mix(back, c.rgb, ink), 1.0);
}
