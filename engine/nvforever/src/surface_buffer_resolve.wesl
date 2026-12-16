// The surface buffer's first-sample resolve (#6151, slice S2; nvforever surface_buffer/resolve.rs)
// [design]: sample 0 of a multisampled target's pixel, written whole into the single-sample
// texture readers bind. One full-screen triangle a target.

@group(0) @binding(0) var samples: texture_multisampled_2d<f32>;

@fragment
fn resolve(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(samples, vec2<i32>(position.xy), 0);
}
