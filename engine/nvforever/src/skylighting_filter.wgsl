// Phase S2 World-Space Skylighting: 512x512 cone-filter compute pass.
// Reads the top-down Depth32Float max-occluder heightmap and outputs Rgba16Float:
//   .r = normalized max occluder height [0, 1] (0 = empty)
//   .g = cosine-weighted open-sky hemisphere visibility at H_max [0, 1]
//   .b = 0.0 (reserved)
//   .a = 1.0

struct SkylightFilterUniform {
    // x: y_min, y: y_range, z: texel_size (world units), w: map_size (512.0)
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> filter_u: SkylightFilterUniform;
@group(0) @binding(1) var height_depth: texture_depth_2d;
@group(0) @binding(2) var out_map: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_skylight_filter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = i32(filter_u.params.w + 0.5);
    let coord = vec2<i32>(gid.xy);
    if coord.x >= size || coord.y >= size {
        return;
    }

    let h0_norm = textureLoad(height_depth, coord, 0);
    if h0_norm <= 1e-5 {
        textureStore(out_map, coord, vec4<f32>(0.0, 1.0, 0.0, 1.0));
        return;
    }

    let y_min = filter_u.params.x;
    let y_range = filter_u.params.y;
    let texel = filter_u.params.z;
    let h0 = y_min + h0_norm * y_range;

    // 8 azimuth directions x 6 exponentially spaced rings (2..48 texels = ~0.45m..11m).
    var dirs = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.70710678, 0.70710678),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(-0.70710678, 0.70710678),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(-0.70710678, -0.70710678),
        vec2<f32>(0.0, -1.0),
        vec2<f32>(0.70710678, -0.70710678),
    );
    var radii = array<f32, 6>(2.0, 4.0, 8.0, 16.0, 28.0, 48.0);

    var vis_sum = 0.0;
    let max_coord = vec2<i32>(size - 1);
    for (var i = 0u; i < 8u; i += 1u) {
        let d = dirs[i];
        var max_sin_el = 0.0;
        for (var s = 0u; s < 6u; s += 1u) {
            let r_tex = radii[s];
            let offset = vec2<i32>(round(d * r_tex));
            let sc = clamp(coord + offset, vec2<i32>(0), max_coord);
            let hs_norm = textureLoad(height_depth, sc, 0);
            if hs_norm > h0_norm {
                let dh = (hs_norm - h0_norm) * y_range;
                let dist = r_tex * texel;
                // Gentle distance falloff keeps horizon darkening local to real architecture/cliffs.
                let dist_w = exp(-dist * (1.0 / 1100.0));
                let sin_el = (dh * inverseSqrt(dist * dist + dh * dh)) * dist_w;
                max_sin_el = max(max_sin_el, sin_el);
            }
        }
        // Lambertian cosine-weighted hemisphere openness for this azimuth slice: cos^2(horizon).
        vis_sum += 1.0 - max_sin_el * max_sin_el;
    }
    let open_sky_vis = clamp(vis_sum * 0.125, 0.0, 1.0);
    textureStore(out_map, coord, vec4<f32>(h0_norm, open_sky_vis, 0.0, 1.0));
}
