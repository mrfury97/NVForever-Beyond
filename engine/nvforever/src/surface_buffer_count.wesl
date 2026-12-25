// The surface buffer's count (#6151, slices S2 and S3; nvforever surface_buffer/view.rs, a
// developer aid) [design]: of the pixels the main pass drew, those with data, and of those the
// ones with a roughness under 0.3, 0.45, 0.6 and 0.75, and the ones the screen-space reflections
// trace at the current reach (under it; none while they do not run); and the pixels with bounce
// data (a kind in target 1's alpha, #8634 slice a) and the foliage among them. One workgroup sums
// its 8 x 8 pixels, then adds them once.

import nvf_assets::surface_buffer::{nvf_surface_mark, nvf_surface_bounce, KIND_NONE, KIND_FOLIAGE};

@group(0) @binding(0) var surface_0: texture_2d<f32>;
@group(0) @binding(1) var surface_1: texture_2d<f32>;
// The main pass's rectangle from the origin (x, y); z: the reach's bits (0: the reflections do
// not run).
@group(0) @binding(2) var<uniform> rect: vec4<u32>;
// 0: data
// 1: under 0.3
// 2: under 0.45
// 3: pixels
// 4: under 0.6
// 5: under 0.75
// 6: traced
// 7: reach
// 8: bounce
// 9: foliage
@group(0) @binding(3) var<storage, read_write> counts: array<atomic<u32>, 10>;

// The counts summed in a workgroup (all but the reach, 7, which stays 0 here).
var<workgroup> group_counts: array<atomic<u32>, 10>;

@compute @workgroup_size(8, 8, 1)
fn count(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    if local < 10u {
        atomicStore(&group_counts[local], 0u);
    }
    workgroupBarrier();
    let reach = bitcast<f32>(rect.z);
    if all(id.xy < rect.xy) {
        let t0 = textureLoad(surface_0, id.xy, 0);
        atomicAdd(&group_counts[3], 1u);
        if nvf_surface_mark(t0) != 0u {
            atomicAdd(&group_counts[0], 1u);
            if t0.b < 0.3 {
                atomicAdd(&group_counts[1], 1u);
            }
            if t0.b < 0.45 {
                atomicAdd(&group_counts[2], 1u);
            }
            if t0.b < 0.6 {
                atomicAdd(&group_counts[4], 1u);
            }
            if t0.b < 0.75 {
                atomicAdd(&group_counts[5], 1u);
            }
            if t0.b < reach {
                atomicAdd(&group_counts[6], 1u);
            }
        }
        let kind = nvf_surface_bounce(textureLoad(surface_1, id.xy, 0));
        if kind != KIND_NONE {
            atomicAdd(&group_counts[8], 1u);
            if kind == KIND_FOLIAGE {
                atomicAdd(&group_counts[9], 1u);
            }
        }
    }
    workgroupBarrier();
    if local < 10u && local != 7u {
        atomicAdd(&counts[local], atomicLoad(&group_counts[local]));
    }
    if all(id.xy == vec2(0u)) {
        atomicStore(&counts[7], rect.z);
    }
}
