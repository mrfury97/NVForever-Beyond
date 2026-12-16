// The screen-space reflections' colour pyramid (#6151, slice S3; nvforever
// surface_buffer/reflect.rs) [design]: one level of the copy of the picture from the level
// below, each texel the average of the 2 x 2 under it (one bilinear read at the corner they
// share; an odd size's last row or column is left out of its neighbour's average). Not depth
// aware: the reflection pass guards against what the average mixes across a depth edge by
// lowering the level it reads (surface_reflections.wesl `hit_level`).

// The level below, alone in its view.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

@fragment
fn downsample(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let source_size = vec2<f32>(textureDimensions(source));
    // The 2 x 2 under this texel meet at twice its centre, in the level below's texels.
    return textureSampleLevel(source, source_sampler, 2.0 * position.xy / source_size, 0.0);
}
