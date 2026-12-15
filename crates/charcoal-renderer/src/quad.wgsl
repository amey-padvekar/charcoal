// Instanced solid-colour quads. Positions arrive already in clip space.

struct Quad {
    @location(0) center: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32, quad: Quad) -> VsOut {
    // Triangle strip corners: (-1,-1), (1,-1), (-1,1), (1,1).
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u)) * 2.0 - 1.0;
    var out: VsOut;
    out.position = vec4<f32>(quad.center + corner * quad.half_size, 0.0, 1.0);
    out.color = quad.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
