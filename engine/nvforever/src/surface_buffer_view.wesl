// The surface buffer's developer view (#6151, slice S2; nvforever surface_buffer/view.rs)
// [design]: one channel of the buffer (nvf_assets surface_buffer.wesl) over the whole screen, the
// main pass's rectangle stretched over it. A pixel without data is dark purple.

import nvf_assets::surface_buffer::{nvf_surface_decode_normal, nvf_surface_mark};

@group(0) @binding(0) var surface_0: texture_2d<f32>;
@group(0) @binding(1) var surface_1: texture_2d<f32>;
// The main pass's rectangle from the origin (x, y).
@group(0) @binding(2) var<uniform> rect: vec4<u32>;

@fragment
// `uv`: bevy_core_pipeline's full-screen triangle's (FullscreenVertexOutput, location 0).
fn view(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let size = max(rect.xy, vec2(1u));
    let xy = min(vec2<u32>(uv * vec2<f32>(size)), size - 1u);
    let t0 = textureLoad(surface_0, xy, 0);
    let t1 = textureLoad(surface_1, xy, 0);
    let mark = nvf_surface_mark(t0);
    var colour = vec3(0.12, 0.0, 0.12);
    if mark != 0u {
        @if(VIEW_NORMAL)
        colour = nvf_surface_decode_normal(t0.rg) * 0.5 + 0.5;
        @if(VIEW_ROUGHNESS)
        colour = vec3(t0.b);
        @if(VIEW_MARK)
        colour = select(select(vec3(1.0), vec3(1.0, 0.55, 0.0), mark == 2u), vec3(0.0, 0.55, 1.0), mark == 1u);
        @if(VIEW_WEIGHT)
        colour = t1.rgb;
    }
    return vec4(colour, 1.0);
}
