// Wave-parallel screen-space shadows compute shader (Bend Studio algorithm).
//
// Copyright 2023 Sony Interactive Entertainment (original algorithm: Bend Studio Screen Space
// Shadows, `bend_sss_gpu.hlsli`, Apache-2.0). Ported cleanly to WESL/WGSL for NVForever.
//
// Runs between `Core3dSystems::Prepass` and `Core3dSystems::MainPass` on the view's reverse-Z
// depth prepass (near = 1.0, far = 0.0), writing an `Rgba8Unorm` shadow mask (`.r` = 1 lit ..
// 0 shadowed, `.g` = debug view flag) read by `bend_shadows_lighting.wesl` at binding 57.

import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;

const WAVE_SIZE: u32 = 64u;
const MAX_SAMPLES: u32 = 512u;
const MAX_READS: u32 = 10u; // MAX_SAMPLES / WAVE_SIZE + 2
const SHARED_SIZE: u32 = 640u; // MAX_READS * WAVE_SIZE
const HARD_SHADOW_SAMPLES: u32 = 4u;
const FADE_OUT_SAMPLES: u32 = 8u;

// Reverse-Z threshold above which depth holds squeezed first-person arms/weapons.
const FIRST_PERSON_THRESHOLD: f32 = 1.0 - FIRST_PERSON_DEPTH_SHARE;

struct BendParams {
    // DispatchList::light_coordinate from CPU build_dispatch_list.
    light_coordinate: vec4<f32>,
    // Per-dispatch tile offset (pixels) and active render rect size (pixels).
    wave_offset: vec2<i32>,
    size: vec2<i32>,
    // x: far_depth_value (0.0 in reverse-Z), y: near_depth_value (1.0),
    // z: surface_thickness, w: bilinear_threshold.
    depth_params: vec4<f32>,
    // x: shadow_contrast, y: debug_flag (0.0 or 1.0), z: horizon_fade (0..1), w: unused.
    shadow_params: vec4<f32>,
    // x: sample_count (multiple of 8, 8..=512), y: read_count (sample_count / 64 + 2), z/w: unused.
    counts: vec4<u32>,
}

@if(MULTISAMPLED) @group(0) @binding(0) var depth_tex: texture_depth_multisampled_2d;
@if(!MULTISAMPLED) @group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var out_tex: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: BendParams;

var<workgroup> depth_data: array<f32, 640>;

fn read_depth(xy: vec2<f32>) -> f32 {
    let p = vec2<i32>(floor(xy));
    if p.x < 0 || p.y < 0 || p.x >= params.size.x || p.y >= params.size.y {
        return params.depth_params.x;
    }
    let d = textureLoad(depth_tex, p, 0);
    // Squeezed first-person geometry is ignored so held weapons do not cast screen-space shadows.
    if d >= FIRST_PERSON_THRESHOLD {
        return params.depth_params.x;
    }
    return d;
}

@compute @workgroup_size(64, 1, 1)
fn raymarch(
    @builtin(workgroup_id) group_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    let in_group_id = vec3<i32>(group_id);
    let tid = i32(local_id.x);
    let wave_i = i32(WAVE_SIZE);
    let wave_f = f32(WAVE_SIZE);

    let far_depth = params.depth_params.x;
    let near_depth = params.depth_params.y;
    let surface_thickness = params.depth_params.z;
    let bilinear_threshold = params.depth_params.w;
    let shadow_contrast = params.shadow_params.x;
    let debug_flag = params.shadow_params.y;
    let horizon_fade = params.shadow_params.z;
    let sample_count = min(params.counts.x, MAX_SAMPLES) & ~3u;
    let reads = min(params.counts.y, MAX_READS);

    // ComputeWavefrontExtents (Bend Studio algorithm)
    var xy = in_group_id.yz * wave_i + params.wave_offset;
    let light_xy = floor(params.light_coordinate.xy) + vec2<f32>(0.5);
    let light_xy_fraction = params.light_coordinate.xy - light_xy;
    let reverse_direction = params.light_coordinate.w > 0.0;

    let sign_xy = vec2<i32>(sign(vec2<f32>(xy)));
    let horizontal = abs(xy.x + sign_xy.y) < abs(xy.y - sign_xy.x);
    let axis = vec2<i32>(
        select(0, sign_xy.y, horizontal),
        select(-sign_xy.x, 0, horizontal),
    );
    xy = axis * in_group_id.x + xy;

    let xy_f = vec2<f32>(xy);
    let x_axis_major = abs(xy_f.x) > abs(xy_f.y);
    let major_axis = select(xy_f.y, xy_f.x, x_axis_major);
    let major_axis_start = abs(major_axis);
    let major_axis_end = major_axis_start - wave_f;
    var ma_light_frac = select(light_xy_fraction.y, light_xy_fraction.x, x_axis_major);
    ma_light_frac = select(ma_light_frac, -ma_light_frac, major_axis > 0.0);

    let start_xy = xy_f + light_xy;
    let end_xy = mix(
        params.light_coordinate.xy,
        start_xy,
        (major_axis_end + ma_light_frac) / (major_axis_start + ma_light_frac),
    );
    let xy_delta = start_xy - end_xy;

    let thread_step = f32(tid ^ select(wave_i - 1, 0, reverse_direction));
    var pixel_xy = mix(start_xy, end_xy, thread_step / wave_f);
    let pixel_distance = major_axis_start - thread_step + ma_light_frac;

    // WriteScreenSpaceShadow
    var sampling_depth: array<f32, 10>;
    var shadowing_depth: array<f32, 10>;
    var depth_thickness_scale: array<f32, 10>;
    var sample_distance: array<f32, 10>;

    let direction = -params.light_coordinate.w;
    let z_sign = select(1.0, -1.0, near_depth > far_depth);
    let write_xy = floor(pixel_xy);

    for (var i = 0u; i < reads; i++) {
        let read_xy = floor(pixel_xy) + vec2<f32>(0.5);
        let minor_axis = select(pixel_xy.x, pixel_xy.y, x_axis_major);
        let bilinear = fract(minor_axis) - 0.5;
        let bias = select(-1.0, 1.0, bilinear > 0.0);
        let offset_xy = vec2<f32>(
            select(bias, 0.0, x_axis_major),
            select(0.0, bias, x_axis_major),
        );

        let d0 = read_depth(read_xy);
        let d1 = read_depth(read_xy + offset_xy);

        let thickness_scale = max(abs(far_depth - d0), 1e-4);
        depth_thickness_scale[i] = thickness_scale;
        // True minor-axis bilinear interpolation between pixel center `d0` and its adjacent
        // neighbor `d1`, falling back to point sample `d0` across sky edges or silhouette
        // discontinuities (`|d0 - d1| > thickness_scale * bilinear_threshold`). Both
        // `sampling_depth` and `shadowing_depth` MUST use the same `filtered_d` so the ray
        // origin and ray samples lie on the same fractional minor-axis coordinate (otherwise
        // sloped surfaces self-shadow in curved stripes whenever `fract(minor_axis) -> 1`).
        let d_bil = mix(d0, d1, abs(bilinear));
        let use_point_filter = d0 == far_depth || d1 == far_depth || abs(d0 - d1) > thickness_scale * bilinear_threshold;
        let filtered_d = select(d_bil, d0, use_point_filter);
        sampling_depth[i] = filtered_d;
        shadowing_depth[i] = filtered_d;
        sample_distance[i] = pixel_distance + f32(WAVE_SIZE * i) * direction;
        pixel_xy += xy_delta * direction;
    }

    for (var i = 0u; i < reads; i++) {
        let valid_dist = sample_distance[i] > 0.0;
        let safe_dist = select(1.0, sample_distance[i], valid_dist);
        let stored = select(1e10, (shadowing_depth[i] - params.light_coordinate.z) / safe_dist, valid_dist);
        depth_data[i * WAVE_SIZE + local_id.x] = stored;
    }

    // Uniform control flow: every thread reaches the barrier before any sky early-out.
    workgroupBarrier();

    var start_depth = sampling_depth[0];
    if start_depth == 0.0 || start_depth == 1.0 {
        return;
    }
    // Guard pixels right on top of an on-screen light where `sample_distance[0] + direction <= 0`
    // would otherwise flip `depth_scale` negative and invert the shadow comparison.
    let next_dist = sample_distance[0] + direction;
    if sample_distance[0] <= 0.0 || next_dist <= 0.0 {
        return;
    }

    // Sub-LSB reverse-Z precision offset to prevent flat-surface self-shadowing.
    start_depth = mix(start_depth, far_depth, -1.0 / 65535.0);
    start_depth = (start_depth - params.light_coordinate.z) / sample_distance[0];

    let sample_index = local_id.x + 1u;
    let depth_scale = min(next_dist, 1.0 / surface_thickness)
        * sample_distance[0]
        / depth_thickness_scale[0];
    start_depth = start_depth * depth_scale - z_sign;

    let fade_start = select(0u, sample_count - FADE_OUT_SAMPLES, sample_count > FADE_OUT_SAMPLES);

    var s0 = 1.0;
    var s1 = 1.0;
    var s2 = 1.0;
    var s3 = 1.0;
    var hard_shadow = 1.0;
    var i = 0u;
    loop {
        if i >= fade_start {
            break;
        }
        let d0 = abs(start_depth - depth_data[sample_index + i] * depth_scale);
        let d1 = abs(start_depth - depth_data[sample_index + i + 1u] * depth_scale);
        let d2 = abs(start_depth - depth_data[sample_index + i + 2u] * depth_scale);
        let d3 = abs(start_depth - depth_data[sample_index + i + 3u] * depth_scale);
        s0 = min(s0, d0);
        s1 = min(s1, d1);
        s2 = min(s2, d2);
        s3 = min(s3, d3);
        if i < HARD_SHADOW_SAMPLES {
            hard_shadow = min(hard_shadow, min(min(d0, d1), min(d2, d3)));
        }
        i += 4u;
    }

    let inv_contrast = 1.0 - shadow_contrast;
    var sv = clamp(
        vec4<f32>(s0, s1, s2, s3) * shadow_contrast + vec4<f32>(inv_contrast),
        vec4<f32>(0.0),
        vec4<f32>(1.0),
    );
    var hs = clamp(hard_shadow * shadow_contrast + inv_contrast, 0.0, 1.0);

    // Smooth distance fade over the final `FADE_OUT_SAMPLES` steps (post-contrast so high
    // `shadow_contrast` never crushes the fade back into a hard cutoff line).
    loop {
        if i >= sample_count {
            break;
        }
        let dv = vec4<f32>(
            abs(start_depth - depth_data[sample_index + i] * depth_scale),
            abs(start_depth - depth_data[sample_index + i + 1u] * depth_scale),
            abs(start_depth - depth_data[sample_index + i + 2u] * depth_scale),
            abs(start_depth - depth_data[sample_index + i + 3u] * depth_scale),
        );
        let cv = clamp(dv * shadow_contrast + vec4<f32>(inv_contrast), vec4<f32>(0.0), vec4<f32>(1.0));
        let rem = vec4<f32>(
            f32(sample_count - i),
            f32(sample_count - (i + 1u)),
            f32(sample_count - (i + 2u)),
            f32(sample_count - (i + 3u)),
        );
        let fade = clamp(rem / f32(FADE_OUT_SAMPLES), vec4<f32>(0.0), vec4<f32>(1.0));
        let faded = mix(vec4<f32>(1.0), cv, fade);
        sv = min(sv, faded);
        if i < HARD_SHADOW_SAMPLES {
            hs = min(hs, min(min(faded.x, faded.y), min(faded.z, faded.w)));
        }
        i += 4u;
    }

    let raw_shadow = min(dot(sv, vec4<f32>(0.25)), hs);
    let result = mix(1.0, raw_shadow, horizon_fade);

    let write_p = vec2<i32>(write_xy);
    if write_p.x >= 0 && write_p.y >= 0 && write_p.x < params.size.x && write_p.y < params.size.y {
        textureStore(out_tex, write_p, vec4<f32>(result, debug_flag, 0.0, 1.0));
    }
}
