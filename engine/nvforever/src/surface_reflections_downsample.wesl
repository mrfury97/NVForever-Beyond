// The screen-space reflections' colour pyramid (#6151, slice S3; #8335; nvforever
// surface_buffer/reflect.rs) [design]: one level of the copy of the picture from the level
// below. When both source dimensions are even, one bilinear read averages the 2 x 2 under each
// texel; when either dimension is odd (2n + 1 -> n), a separable box-integral filter over 2 or 3
// texels per axis preserves every source texel with equal weight and avoids the cumulative UV
// drift of dropping the last row or column. Not depth aware: the reflection pass guards against
// what the average mixes across a depth edge by lowering the level it reads
// (surface_reflections.wesl `hit_level`).

// The level below, alone in its view.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

// One axis of the box filter for destination texel `i` in `0..max(src / 2, 1)`: weights
// `(w0, w1, w2)` for source texels `2*i`, `2*i + 1`, `2*i + 2` (clamped to `src - 1`; `w2 == 0`
// when `src` is even, `w1 == w2 == 0` when `src == 1`).
fn axis_weights(src: u32, i: u32) -> vec3<f32> {
    if src <= 1u {
        return vec3(1.0, 0.0, 0.0);
    }
    if (src & 1u) == 0u {
        return vec3(0.5, 0.5, 0.0);
    }
    let n = src / 2u;
    let denom = f32(src);
    return vec3(f32(n - i), f32(n), f32(i + 1u)) / denom;
}

@fragment
fn downsample(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let src = textureDimensions(source);
    if (src.x & 1u) == 0u && (src.y & 1u) == 0u {
        // Both dimensions even: the 2 x 2 under this texel meet at twice its centre, in the level
        // below's texels.
        return textureSampleLevel(source, source_sampler, 2.0 * position.xy / vec2<f32>(src), 0.0);
    }
    let dst = max(src / vec2(2u), vec2(1u));
    let p = min(vec2<u32>(position.xy), dst - vec2(1u));
    let wx = axis_weights(src.x, p.x);
    let wy = axis_weights(src.y, p.y);
    let last = vec2<i32>(src) - vec2(1);
    let base = vec2<i32>(p * 2u);
    var sum = vec4(0.0);
    for (var dy = 0; dy < 3; dy++) {
        let weight_y = wy[dy];
        if weight_y == 0.0 {
            continue;
        }
        let sy = min(base.y + dy, last.y);
        var row = vec4(0.0);
        for (var dx = 0; dx < 3; dx++) {
            let weight_x = wx[dx];
            if weight_x == 0.0 {
                continue;
            }
            let sx = min(base.x + dx, last.x);
            row += weight_x * textureLoad(source, vec2(sx, sy), 0);
        }
        sum += weight_y * row;
    }
    return sum;
}
