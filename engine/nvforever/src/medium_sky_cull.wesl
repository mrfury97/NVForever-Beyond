// Scene-depth sky culling for the volumetric cloud trace pass (medium.rs; #8587 slice 1).
// Two fullscreen passes run between Core3dSystems::Prepass and medium_trace_pass:
// 1. `sky_reduce` (`!SKY_DILATE`, single-sampled or `MULTISAMPLED`): reduces the view's reversed-Z
//    prepass depth across each trace tile's conservative full-res pixel footprint (aligned to the
//    far buffer's `tile * side` grid) into an R8Unorm mask (`1.0` if any pixel/MSAA sample sees
//    cleared sky or the opaque SkyDome `depth <= depth_params.x`, `0.0` if 100% foreground opaque).
// 2. `sky_dilate` (`SKY_DILATE`): dilates the tile sky mask by `grid_info.w` tiles (1 tile for
//    side >= 2, 2 tiles for side == 1 / Reference) into a Depth32Float attachment (`0.0` for sky
//    and silhouette margin, `1.0` for deep opaque tiles), so `medium_trace` skips deep opaque
//    tiles via hardware Early-Z (`CompareFunction::Equal` against fullscreen z = 0.0) without
//    clipping silhouettes or polluting `medium_resolve`'s 3x3 neighbourhood / bicubic upsample.
// [design: Bauer 2019, SIGGRAPH Advances in Real-Time Rendering, slide 50]

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct SkyCull {
    // x, y: depth prepass viewport origin (pixels); z, w: depth prepass render size (pixels).
    depth_rect: vec4<u32>,
    // x, y: far buffer size (texels); z: tile side (1..=3); w: dilation radius in tiles (1 or 2).
    grid_info: vec4<u32>,
    // x: conservative reversed-Z NDC depth cutoff for sky (<= cutoff counts as sky); y, z, w unused.
    depth_params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cull: SkyCull;

@if(!SKY_DILATE && !MULTISAMPLED)
@group(0) @binding(1) var depth_tex: texture_depth_2d;

@if(!SKY_DILATE && MULTISAMPLED)
@group(0) @binding(1) var depth_tex: texture_depth_multisampled_2d;

@if(!SKY_DILATE && !MULTISAMPLED)
fn pixel_has_sky(coord: vec2<i32>, cutoff: f32) -> bool {
    return textureLoad(depth_tex, coord, 0) <= cutoff;
}

@if(!SKY_DILATE && MULTISAMPLED)
fn pixel_has_sky(coord: vec2<i32>, cutoff: f32) -> bool {
    let samples = max(textureNumSamples(depth_tex), 1u);
    for (var s = 0u; s < samples; s = s + 1u) {
        if textureLoad(depth_tex, coord, i32(s)) <= cutoff {
            return true;
        }
    }
    return false;
}

@if(!SKY_DILATE)
@fragment
fn sky_reduce(in: FullscreenVertexOutput) -> @location(0) f32 {
    let tile = vec2<u32>(in.position.xy);
    let bw = max(cull.grid_info.x, 1u);
    let bh = max(cull.grid_info.y, 1u);
    let side = clamp(cull.grid_info.z, 1u, 3u);
    let dw = max(cull.depth_rect.z, 1u);
    let dh = max(cull.depth_rect.w, 1u);
    let bx0 = min(tile.x * side, bw - 1u);
    let by0 = min(tile.y * side, bh - 1u);
    let bx1 = min(max((tile.x + 1u) * side, bx0 + 1u), bw);
    let by1 = min(max((tile.y + 1u) * side, by0 + 1u), bh);
    let px0 = min((bx0 * dw) / bw, dw - 1u);
    let py0 = min((by0 * dh) / bh, dh - 1u);
    let px1 = min(max((bx1 * dw + bw - 1u) / bw, px0 + 1u), dw);
    let py1 = min(max((by1 * dh + bh - 1u) / bh, py0 + 1u), dh);
    let origin = vec2<i32>(cull.depth_rect.xy);
    let cutoff = cull.depth_params.x;
    for (var py = py0; py < py1; py = py + 1u) {
        for (var px = px0; px < px1; px = px + 1u) {
            if pixel_has_sky(origin + vec2<i32>(i32(px), i32(py)), cutoff) {
                return 1.0;
            }
        }
    }
    return 0.0;
}

@if(SKY_DILATE)
@group(0) @binding(1) var sky_mask: texture_2d<f32>;

@if(SKY_DILATE)
@fragment
fn sky_dilate(in: FullscreenVertexOutput) -> @builtin(frag_depth) f32 {
    let tile = vec2<i32>(in.position.xy);
    let last = vec2<i32>(textureDimensions(sky_mask, 0)) - vec2<i32>(1);
    let r = i32(clamp(cull.grid_info.w, 1u, 2u));
    for (var dy = -r; dy <= r; dy = dy + 1) {
        for (var dx = -r; dx <= r; dx = dx + 1) {
            let at = clamp(tile + vec2<i32>(dx, dy), vec2<i32>(0), last);
            if textureLoad(sky_mask, at, 0).r > 0.5 {
                return 0.0;
            }
        }
    }
    return 1.0;
}
