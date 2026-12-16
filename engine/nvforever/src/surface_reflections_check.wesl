// The screen-space reflections' self-test count (#6151, slice S3; nvforever
// surface_buffer/reflect.rs, a developer aid) [design]: of the pixels the main pass drew, those
// whose picture changed between the copy taken before the reflection pass and the one taken after
// it (the samples resolved on a multisampled view), and those the pass traced (a mark above 0 and
// a roughness under the cut). A value counts as changed when its bits differ and it is not equal
// (+0 and -0 are the same picture). One workgroup sums its 8 x 8 pixels, then adds them once.

import nvf_assets::surface_buffer::nvf_surface_mark;

@group(0) @binding(0) var before: texture_2d<f32>;
@group(0) @binding(1) var after: texture_2d<f32>;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
// x, y: the main pass's rectangle from the origin; z: the roughness from which the pass traces
// nothing.
@group(0) @binding(3) var<uniform> rect: vec4<f32>;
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
    if all(vec2<f32>(id.xy) < rect.xy) {
        let a = textureLoad(before, id.xy, 0);
        let b = textureLoad(after, id.xy, 0);
        let differs = (bitcast<vec4<u32>>(a) != bitcast<vec4<u32>>(b)) & (a != b);
        if any(differs) {
            atomicAdd(&group_counts[0], 1u);
        }
        let t0 = textureLoad(surface_0, id.xy, 0);
        if nvf_surface_mark(t0) != 0u && t0.b < rect.z {
            atomicAdd(&group_counts[1], 1u);
        }
        atomicAdd(&group_counts[2], 1u);
    }
    workgroupBarrier();
    if local < 4u {
        atomicAdd(&counts[local], atomicLoad(&group_counts[local]));
    }
}
