// Lit scene pass: flat-shaded meshes, one shadowed directional light plus sky
// ambient. `vs_shadow` renders the same meshes depth-only from the light.

struct Globals {
    view_proj: mat4x4<f32>,
    // World to shadow-map clip space.
    light_view_proj: mat4x4<f32>,
    // Direction the light travels, world space; w unused.
    light_dir: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct Instance {
    @location(2) model_0: vec4<f32>,
    @location(3) model_1: vec4<f32>,
    @location(4) model_2: vec4<f32>,
    @location(5) model_3: vec4<f32>,
    @location(6) color: vec4<f32>,
    @location(7) material: u32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) shadow_pos: vec3<f32>,
    @location(3) @interpolate(flat) material: u32,
};

fn world_position(v: Vertex, i: Instance) -> vec4<f32> {
    let model = mat4x4<f32>(i.model_0, i.model_1, i.model_2, i.model_3);
    return model * vec4<f32>(v.position, 1.0);
}

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.model_0, i.model_1, i.model_2, i.model_3);
    let world = model * vec4<f32>(v.position, 1.0);
    var out: VsOut;
    out.position = globals.view_proj * world;
    // Instance transforms are rigid, so the model matrix rotates normals correctly.
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.color = i.color;
    out.material = i.material;
    // Look up the shadow a little off the surface, along its normal, so a lit
    // face never shadows itself (acne). About 1.5 shadow texels on the arena.
    let lifted = world + vec4<f32>(normalize(out.normal) * 0.015, 0.0);
    // Orthographic light: w stays 1, so no divide is needed.
    out.shadow_pos = (globals.light_view_proj * lifted).xyz;
    return out;
}

@vertex
fn vs_shadow(v: Vertex, i: Instance) -> @builtin(position) vec4<f32> {
    return globals.light_view_proj * world_position(v, i);
}

// Fraction of the light reaching this point, 3x3 percentage-closer filtered.
fn sunlit(shadow_pos: vec3<f32>) -> f32 {
    let uv = shadow_pos.xy * vec2<f32>(0.5, -0.5) + 0.5;
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || shadow_pos.z > 1.0 {
        return 1.0; // Outside the shadow region: lit.
    }
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map));
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let offset = vec2<f32>(f32(x), f32(y)) * texel;
            sum += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset, shadow_pos.z);
        }
    }
    return sum / 9.0;
}

fn shade(in: VsOut) -> vec4<f32> {
    let n = normalize(in.normal);
    let facing = max(dot(n, -normalize(globals.light_dir.xyz)), 0.0);
    // Faces turned away from the light are dark already; skip their lookups.
    var sun = 0.0;
    if facing > 0.0 {
        sun = facing * sunlit(in.shadow_pos);
    }
    let sky = 0.5 + 0.5 * n.y;
    let light = 0.2 + 0.2 * sky + 0.6 * sun;
    return vec4<f32>(in.color.rgb * light, in.color.a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return shade(in);
}

struct GlyphOut {
    @location(0) color: vec4<f32>,
    // World normal in rgb (0..1), glyph material ID / 255 in alpha.
    @location(1) aux: vec4<f32>,
};

@fragment
fn fs_glyph(in: VsOut) -> GlyphOut {
    var out: GlyphOut;
    out.color = shade(in);
    out.aux = vec4<f32>(normalize(in.normal) * 0.5 + 0.5, f32(in.material) / 255.0);
    return out;
}
