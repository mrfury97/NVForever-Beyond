// The screen-space reflections' self-test count (#6151, slice S3; nvforever
// surface_buffer/reflect.rs, a developer aid) [design]: of the pixels the main pass drew, those
// whose picture changed between the copy taken before the reflection pass and the one taken after
// it (the samples resolved on a multisampled view), and those the pass traced (a mark above 0 and
// a roughness under the cut). A value counts as changed when its bits differ and it is not equal
// (+0 and -0 are the same picture). One workgroup sums its 8 x 8 pixels, then adds them once.

import nvf_assets::surface_buffer::nvf_surface_mark;

struct CheckParams {
    // x, y: the main pass's rectangle width and height; z: the roughness from which the pass
    // traces nothing.
    rect: vec4<f32>,
    // xy: origin of the active rectangle inside `before` and `after` (0 on single-sample views,
    // where the copies are sized to the active rectangle; `main_pass_viewport.xy` on multisampled
    // views); zw: origin of the active rectangle inside `surface_0` (`main_pass_viewport.xy`).
    origin: vec4<u32>,
}

@group(0) @binding(0) var before: texture_2d<f32>;
@group(0) @binding(1) var after: texture_2d<f32>;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: CheckParams;
// 0: changed
// 1: traced
// 2: pixels
@group(0) @binding(4) var<storage, read_write> counts: array<atomic<u32>, 4>;

var<workgroup> group_counts: array<atomic<u32>, 4>;

@compute @workgroup_size(8, 8, 1)
fn check(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    if local < 4u {
        atomicStore(&group_counts[local], 0u);
    }
    workgroupBarrier();
    if all(vec2<f32>(id.xy) < params.rect.xy) {
        let copy_xy = params.origin.xy + id.xy;
        let a = textureLoad(before, copy_xy, 0);
        let b = textureLoad(after, copy_xy, 0);
        let differs = (bitcast<vec4<u32>>(a) != bitcast<vec4<u32>>(b)) & (a != b);
        if any(differs) {
            atomicAdd(&group_counts[0], 1u);
        }
        let t0 = textureLoad(surface_0, params.origin.zw + id.xy, 0);
        if nvf_surface_mark(t0) != 0u && t0.b < params.rect.z {
            atomicAdd(&group_counts[1], 1u);
        }
        atomicAdd(&group_counts[2], 1u);
    }
    workgroupBarrier();
    if local < 4u {
        atomicAdd(&counts[local], atomicLoad(&group_counts[local]));
    }
}
