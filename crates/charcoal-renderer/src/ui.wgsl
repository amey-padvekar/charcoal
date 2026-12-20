// HUD pass (TS_ENGINE_LOOK.md §9): a separate glyph grid of text cells,
// drawn over the finished frame in both looks. Cells without text keep
// what is under them; text cells draw their glyph on an opaque background.

struct UiGlobals {
    // cols, rows, cell_w, cell_h.
    grid: vec4<u32>,
    // Background behind text, linear RGB.
    bg: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: UiGlobals;
// Per cell: linear RGB, then code + 1 (0: no text).
@group(0) @binding(1) var cells: texture_2d<f32>;
@group(0) @binding(2) var atlas: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_ui(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<u32>(pos.xy);
    let size = u.grid.zw;
    let cell = px / size;
    if cell.x >= u.grid.x || cell.y >= u.grid.y {
        discard;
    }
    let c = textureLoad(cells, vec2<i32>(cell), 0);
    let code = u32(round(c.a * 255.0));
    if code == 0u {
        discard;
    }
    let local = px % size;
    let ink = textureLoad(atlas, vec2<i32>(i32((code - 1u) * size.x + local.x), i32(local.y)), 0).r;
    return vec4<f32>(mix(u.bg.rgb, c.rgb, ink), 1.0);
}
