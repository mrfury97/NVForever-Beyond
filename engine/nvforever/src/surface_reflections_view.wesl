// The screen-space reflections' developer view (#6151, slice S3; nvforever
// surface_buffer/reflect.rs `VIEW_AID`, a developer aid) [design]: what the pass found per pixel
// (surface_reflections.wesl `trace_view`: red the hit's trust, green the level read over the
// pyramid's top, blue 1 where the guard holds the change, 0.25 for a miss; a pixel not traced dark
// purple) over the whole screen after the post-processing, the main pass's rectangle stretched
// over it; and its count, one workgroup summing its 8 x 8 pixels, then adding them once.

@group(0) @binding(0) var shown: texture_2d<f32>;
// xy: the main pass's rectangle width and height; zw: its origin inside `shown`.
@group(0) @binding(1) var<uniform> rect: vec4<u32>;
// 0..3: the self-test's (surface_reflections_check.wesl)
// 4: traced
// 5: hits
// 6: clamped
// 7: pixels
@group(0) @binding(2) var<storage, read_write> counts: array<atomic<u32>, 8>;

@fragment
// `uv`: bevy_core_pipeline's full-screen triangle's (FullscreenVertexOutput, location 0).
fn view(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let size = max(rect.xy, vec2(1u));
    let xy = min(vec2<u32>(uv * vec2<f32>(size)), size - 1u);
    return vec4(textureLoad(shown, rect.zw + xy, 0).rgb, 1.0);
}

var<workgroup> group_counts: array<atomic<u32>, 4>;

@compute @workgroup_size(8, 8, 1)
fn count(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    if local < 4u {
        atomicStore(&group_counts[local], 0u);
    }
    workgroupBarrier();
    if all(id.xy < rect.xy) {
        let c = textureLoad(shown, rect.zw + id.xy, 0);
        if c.a > 0.5 {
            atomicAdd(&group_counts[0], 1u);
            if c.r > 0.0 {
                atomicAdd(&group_counts[1], 1u);
            }
            if c.b > 0.5 {
                atomicAdd(&group_counts[2], 1u);
            }
        }
        atomicAdd(&group_counts[3], 1u);
    }
    workgroupBarrier();
    if local < 4u {
        atomicAdd(&counts[4u + local], atomicLoad(&group_counts[local]));
    }
}
