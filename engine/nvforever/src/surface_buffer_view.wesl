// The surface buffer's developer view (#6151, slice S2; nvforever surface_buffer/view.rs)
// [design]: one channel of the buffer (nvf_assets surface_buffer.wesl) over the whole screen, the
// main pass's rectangle stretched over it. The normal and the roughness are drawn wherever a kind
// or a mark is set, the mark and the weight where a mark is set, the bounce light's kind (#8634)
// where a kind is set; any other pixel is dark purple.

import nvf_assets::surface_buffer::{
    nvf_surface_bounce, nvf_surface_decode_flags, nvf_surface_decode_normal, nvf_surface_has_data,
    nvf_surface_mark, nvf_surface_metallic, FLAG_EMISSIVE, FLAG_EYE, FLAG_FIRST_PERSON,
    FLAG_FOLIAGE, FLAG_HAIR, FLAG_SKIN, FLAG_TERRAIN, KIND_FOLIAGE, KIND_NONE, KIND_SOLID,
};

@group(0) @binding(0) var surface_0: texture_2d<f32>;
@group(0) @binding(1) var surface_1: texture_2d<f32>;
@group(0) @binding(2) var surface_2: texture_2d<f32>;
// The main pass's rectangle from the origin (x, y).
@group(0) @binding(3) var<uniform> rect: vec4<u32>;

@fragment
// `uv`: bevy_core_pipeline's full-screen triangle's (FullscreenVertexOutput, location 0).
fn view(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let size = max(rect.xy, vec2(1u));
    let xy = min(vec2<u32>(uv * vec2<f32>(size)), size - 1u);
    let t0 = textureLoad(surface_0, xy, 0);
    let t1 = textureLoad(surface_1, xy, 0);
    let t2 = textureLoad(surface_2, xy, 0);
    let mark = nvf_surface_mark(t0);
    let has_data = nvf_surface_has_data(t0, t1);
    let kind = nvf_surface_bounce(t1);
    var colour = vec3(0.12, 0.0, 0.12);
    if has_data {
        @if(VIEW_NORMAL)
        colour = nvf_surface_decode_normal(t0.rg) * 0.5 + 0.5;
        @if(VIEW_ROUGHNESS)
        colour = vec3(t0.b);
        @if(VIEW_ALBEDO)
        colour = t2.rgb;
        @if(VIEW_METALLIC)
        colour = vec3(nvf_surface_metallic(t2));
        @if(VIEW_FLAGS) {
            let flags = nvf_surface_decode_flags(t1);
            colour = vec3(0.55, 0.60, 0.65);
            if (flags & FLAG_TERRAIN) != 0u { colour = vec3(0.65, 0.45, 0.25); }
            if (flags & FLAG_FOLIAGE) != 0u { colour = vec3(0.20, 0.80, 0.25); }
            if (flags & FLAG_SKIN) != 0u { colour = vec3(1.0, 0.55, 0.50); }
            if (flags & FLAG_HAIR) != 0u { colour = vec3(0.95, 0.75, 0.15); }
            if (flags & FLAG_EYE) != 0u { colour = vec3(1.0, 1.0, 1.0); }
            if (flags & FLAG_EMISSIVE) != 0u { colour = vec3(1.0, 0.15, 0.85); }
            if (flags & FLAG_FIRST_PERSON) != 0u { colour = vec3(0.0, 0.85, 0.95); }
        }
    }
    // White solid, green foliage, orange the kind kept for later.
    @if(VIEW_BOUNCE)
    if kind != KIND_NONE {
        colour = select(select(vec3(1.0, 0.55, 0.0), vec3(1.0), kind == KIND_SOLID), vec3(0.2, 0.8, 0.1), kind == KIND_FOLIAGE);
    }
    if mark != 0u {
        @if(VIEW_MARK)
        colour = select(select(vec3(1.0), vec3(1.0, 0.55, 0.0), mark == 2u), vec3(0.0, 0.55, 1.0), mark == 1u);
        @if(VIEW_WEIGHT)
        colour = t1.rgb;
    }
    return vec4(colour, 1.0);
}
