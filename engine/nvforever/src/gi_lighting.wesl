// Two-Level Radiance Caching GI-1.0 reader (nvforever gi.rs).
//
// Imported by the patched `bevy_pbr::pbr_functions` only under the shader def
// `NVF_GI_RADIANCE`, which depth-writing pipelines receive when the view's mesh view
// bind group carries `NvfGiBindings` at bindings 62-64.
//
// Every texture read uses `textureLoad` (no implicit derivatives), safe inside
// non-uniform control flow in `apply_pbr_lighting`.

struct NvfGiUniform {
    // x: bounce_strength, y: sky_occlusion, z: debug_view (u32 encoded), w: active (>0.5).
    params: vec4<f32>,
    // xy: half-res GI target active dimensions, zw: render-resolution view dimensions.
    screen: vec4<f32>,
    // x: outdoor sky IBL retention factor (1.0 indoors, <1.0 outdoors to balance directional sky bounce).
    sky: vec4<f32>,
}

@group(0) @binding(62) var<uniform> nvf_gi: NvfGiUniform;
@group(0) @binding(63) var nvf_gi_texture: texture_2d<f32>;
@group(0) @binding(64) var nvf_gi_dir_depth: texture_2d<f32>;

fn nvf_gi_bounce_strength() -> f32 {
    return nvf_gi.params.x;
}

fn nvf_gi_sky_occlusion() -> f32 {
    return nvf_gi.params.y;
}

fn nvf_gi_debug_mode() -> u32 {
    return u32(nvf_gi.params.z + 0.5);
}

fn nvf_gi_active() -> bool {
    return nvf_gi.params.w > 0.5;
}

fn nvf_gi_ibl_balance() -> f32 {
    return nvf_gi.sky.x;
}

fn nvf_gi_split_left(frag: vec2<f32>) -> bool {
    return nvf_gi_debug_mode() == 5u && frag.x < nvf_gi.screen.z * 0.5;
}

fn nvf_gi_split_divider(frag: vec2<f32>) -> bool {
    return nvf_gi_active() && nvf_gi_debug_mode() == 5u && abs(frag.x - nvf_gi.screen.z * 0.5) < 1.5;
}

// Bilinearly sample half-resolution GI irradiance (.rgb) and sky visibility (.a)
// using non-uniform-safe `textureLoad`.
fn nvf_gi_sample(frag: vec2<f32>) -> vec4<f32> {
    if !nvf_gi_active() {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let tex_size = vec2<i32>(textureDimensions(nvf_gi_texture));
    let active_size = max(vec2<i32>(nvf_gi.screen.xy + 0.5), vec2<i32>(1));
    let max_coord = min(tex_size, active_size) - vec2<i32>(1);
    let scale = max(vec2<f32>(active_size) / max(nvf_gi.screen.zw, vec2<f32>(1.0)), vec2<f32>(0.0));
    let uv = frag * scale - vec2<f32>(0.5);
    let base = vec2<i32>(floor(uv));
    let f = clamp(uv - vec2<f32>(base), vec2<f32>(0.0), vec2<f32>(1.0));
    let c00 = clamp(base, vec2<i32>(0), max_coord);
    let c10 = clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_coord);
    let c01 = clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_coord);
    let c11 = clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_coord);
    let v00 = textureLoad(nvf_gi_texture, c00, 0);
    let v10 = textureLoad(nvf_gi_texture, c10, 0);
    let v01 = textureLoad(nvf_gi_texture, c01, 0);
    let v11 = textureLoad(nvf_gi_texture, c11, 0);
    let vx0 = mix(v00, v10, f.x);
    let vx1 = mix(v01, v11, f.x);
    return mix(vx0, vx1, f.y);
}

fn nvf_gi_depth_weight(dd_w: f32, frag_depth: f32) -> f32 {
    if dd_w > 1e-6 && frag_depth > 1e-6 {
        let z_rel = abs(dd_w - frag_depth) / max(frag_depth, 1e-4);
        return exp(-z_rel * 18.0);
    }
    return 0.05;
}

// Depth-aware bilateral upsample + per-pixel normal-mapped directional GI modulation.
fn nvf_gi_sample_bilateral(frag: vec2<f32>, frag_depth: f32, world_normal: vec3<f32>) -> vec4<f32> {
    if !nvf_gi_active() {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let tex_size = vec2<i32>(textureDimensions(nvf_gi_texture));
    let active_size = max(vec2<i32>(nvf_gi.screen.xy + 0.5), vec2<i32>(1));
    let max_coord = min(tex_size, active_size) - vec2<i32>(1);
    let scale = max(vec2<f32>(active_size) / max(nvf_gi.screen.zw, vec2<f32>(1.0)), vec2<f32>(0.0));
    let uv = frag * scale - vec2<f32>(0.5);
    let base = vec2<i32>(floor(uv));
    let f = clamp(uv - vec2<f32>(base), vec2<f32>(0.0), vec2<f32>(1.0));
    let c00 = clamp(base, vec2<i32>(0), max_coord);
    let c10 = clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_coord);
    let c01 = clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_coord);
    let c11 = clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_coord);

    let v00 = textureLoad(nvf_gi_texture, c00, 0);
    let v10 = textureLoad(nvf_gi_texture, c10, 0);
    let v01 = textureLoad(nvf_gi_texture, c01, 0);
    let v11 = textureLoad(nvf_gi_texture, c11, 0);

    let dd00 = textureLoad(nvf_gi_dir_depth, c00, 0);
    let dd10 = textureLoad(nvf_gi_dir_depth, c10, 0);
    let dd01 = textureLoad(nvf_gi_dir_depth, c01, 0);
    let dd11 = textureLoad(nvf_gi_dir_depth, c11, 0);

    let w00 = max((1.0 - f.x) * (1.0 - f.y) * nvf_gi_depth_weight(dd00.w, frag_depth), 1e-4);
    let w10 = max(f.x * (1.0 - f.y) * nvf_gi_depth_weight(dd10.w, frag_depth), 1e-4);
    let w01 = max((1.0 - f.x) * f.y * nvf_gi_depth_weight(dd01.w, frag_depth), 1e-4);
    let w11 = max(f.x * f.y * nvf_gi_depth_weight(dd11.w, frag_depth), 1e-4);
    let w_sum = max(w00 + w10 + w01 + w11, 1e-5);

    let val = (v00 * w00 + v10 * w10 + v01 * w01 + v11 * w11) / w_sum;
    let dir = (dd00.xyz * w00 + dd10.xyz * w10 + dd01.xyz * w01 + dd11.xyz * w11) / w_sum;
    let n_ws = normalize(world_normal);
    let dir_mod = clamp(1.0 + 0.55 * dot(n_ws, dir), 0.45, 1.55);
    return vec4<f32>(max(val.rgb, vec3<f32>(0.0)) * dir_mod, clamp(val.a, 0.0, 1.0));
}
