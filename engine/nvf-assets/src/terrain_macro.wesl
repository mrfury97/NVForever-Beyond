// World-space macro terrain variation, distance-faded meso detail normals, and slope-driven
// biplanar sedimentary cliff strata breakup (nvf-assets terrain_macro.rs; #6176) [design].
// Plain WGSL (no imports or shader defs) so unit tests validate this module directly with Naga
// and both loaded terrain (`terrain.wesl`, `nif_material.wesl` with `TERRAIN_LAYER`) and distant
// LOD terrain (`lod.rs`, `NVF_TERRAIN_MACRO`) evaluate the exact same world-space field under
// Physical lighting, keeping the loaded-to-LOD transition seamless with zero extra texture reads.

struct TerrainMacroResult {
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    cavity: f32,
}

fn tm_hash_u32(x: u32) -> u32 {
    var h = x;
    h ^= h >> 16u;
    h *= 0x85ebca6bu;
    h ^= h >> 13u;
    h *= 0xc2b2ae35u;
    h ^= h >> 16u;
    return h;
}

fn tm_cell_rand(c: vec2<i32>) -> f32 {
    let u = bitcast<vec2<u32>>(c);
    let h = tm_hash_u32((u.x * 73856093u) ^ (u.y * 19349663u) ^ 0x9e3779b9u);
    return f32(h & 0x00ffffffu) * (1.0 / 16777216.0);
}

// Smooth C1 quintic value noise returning (value in [0, 1], d/dx, d/dy).
fn tm_noise2d_deriv(p: vec2<f32>) -> vec3<f32> {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let f2 = f * f;
    let f3 = f2 * f;
    let u = f3 * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f2 * (f * (f - 2.0) + 1.0);

    let a = tm_cell_rand(i);
    let b = tm_cell_rand(i + vec2<i32>(1, 0));
    let c = tm_cell_rand(i + vec2<i32>(0, 1));
    let d = tm_cell_rand(i + vec2<i32>(1, 1));

    let k0 = a;
    let k1 = b - a;
    let k2 = c - a;
    let k3 = a - b - c + d;

    let val = k0 + k1 * u.x + k2 * u.y + k3 * u.x * u.y;
    let dx = (k1 + k3 * u.y) * du.x;
    let dy = (k2 + k3 * u.x) * du.y;
    return vec3<f32>(val, dx, dy);
}

// Project a world-space gradient onto the tangent plane orthogonal to `n` and tilt `n`.
fn tm_perturb_normal(n: vec3<f32>, grad: vec3<f32>, strength: f32) -> vec3<f32> {
    let tangent = grad - n * dot(grad, n);
    return normalize(n - tangent * strength);
}

// Apply world-space macro albedo/roughness variation, distance-faded meso rock relief, and
// slope-driven biplanar cliff strata to a terrain fragment (Bevy world space: Y up, ~70 u/m).
fn terrain_macro_apply(
    world_pos: vec3<f32>,
    cam_pos: vec3<f32>,
    base_albedo: vec3<f32>,
    base_normal: vec3<f32>,
    base_roughness: f32,
) -> TerrainMacroResult {
    let cam_dist = distance(world_pos, cam_pos);
    let n_len2 = dot(base_normal, base_normal);
    let n0 = select(vec3<f32>(0.0, 1.0, 0.0), base_normal * inverseSqrt(max(n_len2, 1e-12)), n_len2 > 1e-12);

    // 1. Broad world-XZ macro albedo and roughness variation (~31 m and ~130 m patches) [design].
    let m1 = tm_noise2d_deriv(world_pos.xz * (1.0 / 2200.0)).x;
    let m2 = tm_noise2d_deriv(world_pos.xz * (1.0 / 9000.0) + vec2<f32>(17.3, -9.1)).x;
    let macro_v = (m1 * 0.62 + m2 * 0.38) - 0.5;
    let macro_warm = m2 - m1;
    let macro_fade = 0.45 + 0.55 * smoothstep(350.0, 2200.0, cam_dist);
    let macro_luma = clamp(1.0 + macro_v * (0.72 * macro_fade), 0.74, 1.24);
    let macro_tint = vec3<f32>(
        1.0 + macro_warm * (0.11 * macro_fade),
        1.0 + macro_warm * (0.03 * macro_fade),
        1.0 - macro_warm * (0.13 * macro_fade),
    );
    var albedo = max(base_albedo * macro_luma * macro_tint, vec3<f32>(0.0));
    var roughness = clamp(base_roughness + macro_v * (0.12 * macro_fade), 0.68, 0.99);
    var n = n0;
    var cavity = 1.0;

    // 1b. Close-range (0-25m, fading out over 600..2400u as meso fades in) multi-octave
    //     world-XZ pebble/grit micro-normal, micro-roughness (±0.14), and micro-cavity [design].
    let near_w = 1.0 - smoothstep(600.0, 2400.0, cam_dist);
    if near_w > 1e-4 {
        let g1 = tm_noise2d_deriv(world_pos.xz * (1.0 / 14.0));
        let g2 = tm_noise2d_deriv(world_pos.xz * (1.0 / 4.5) + vec2<f32>(31.7, -19.3));
        let micro_v = (g1.x * 0.58 + g2.x * 0.42) - 0.5;
        let mgx = g1.y * (0.58 / 14.0) + g2.y * (0.42 / 4.5);
        let mgz = g1.z * (0.58 / 14.0) + g2.z * (0.42 / 4.5);
        n = tm_perturb_normal(n, vec3<f32>(mgx, 0.0, mgz), 2.4 * near_w);
        roughness = clamp(roughness - micro_v * (0.28 * near_w), 0.58, 0.99);
        cavity = mix(1.0, clamp(0.86 + micro_v * 0.44, 0.64, 1.0), near_w);
    }

    // 2. Distance-faded meso rock/gravel detail normal: fills in relief where near normal maps
    //    mip out and across smooth LOD terrain chunks, tapering out cleanly on the far horizon [design].
    let meso_in = smoothstep(900.0, 4800.0, cam_dist);
    let meso_out = 1.0 - smoothstep(48000.0, 165000.0, cam_dist);
    let meso_w = meso_in * meso_out;
    if meso_w > 1e-4 {
        let d1 = tm_noise2d_deriv(world_pos.xz * (1.0 / 180.0));
        let d2 = tm_noise2d_deriv(world_pos.xz * (1.0 / 580.0) + vec2<f32>(-11.7, 23.4));
        let gx = d1.y * (0.55 / 180.0) + d2.y * (0.45 / 580.0);
        let gz = d1.z * (0.55 / 180.0) + d2.z * (0.45 / 580.0);
        n = tm_perturb_normal(n, vec3<f32>(gx, 0.0, gz), 74.0 * meso_w);
    }

    // 3. Slope-driven biplanar cliff and mountain strata breakup (ramping from ~20 deg to ~46 deg) [design].
    //    Uses `n0` (the decoded normal, not vertex normal) so game LOD terrain chunks without
    //    vertex normals get true ridge/cliff slope masks.
    let slope = smoothstep(0.06, 0.30, 1.0 - clamp(n0.y, 0.0, 1.0));
    let strata_dist = 1.0 - smoothstep(65000.0, 210000.0, cam_dist);
    let cliff_w = slope * strata_dist;
    if cliff_w > 1e-4 {
        let ax = abs(n0.x);
        let az = abs(n0.z);
        let bi_sum = max(ax + az, 1e-4);
        // Dominant wall-horizontal coordinate blended cleanly across XY (Z-facing) and ZY (X-facing) planes.
        let wx = ax / bi_sum;
        let wz = az / bi_sum;

        // Low-frequency geological fold warping horizontal sedimentary bands along ridges.
        let fold = tm_noise2d_deriv(world_pos.xz * (1.0 / 3200.0) + vec2<f32>(5.1, -13.7));
        let y_strat = world_pos.y + (fold.x - 0.5) * 420.0;

        // Biplanar XY (Z-facing) + ZY (X-facing) strata & vertical fracture bands.
        let s1_xy = tm_noise2d_deriv(vec2<f32>(y_strat * (1.0 / 115.0), world_pos.x * (1.0 / 920.0)));
        let s1_zy = tm_noise2d_deriv(vec2<f32>(y_strat * (1.0 / 115.0), world_pos.z * (1.0 / 920.0) + 19.3));
        let s2_xy = tm_noise2d_deriv(vec2<f32>(y_strat * (1.0 / 38.0) + 9.4, world_pos.x * (1.0 / 280.0) - 7.2));
        let s2_zy = tm_noise2d_deriv(vec2<f32>(y_strat * (1.0 / 38.0) + 9.4, world_pos.z * (1.0 / 280.0) + 31.1));

        let s1_val = s1_xy.x * wz + s1_zy.x * wx;
        let s2_val = s2_xy.x * wz + s2_zy.x * wx;
        let strata_val = s1_val * 0.62 + s2_val * 0.38;

        // Analytic world-space gradient of the blended biplanar strata field,
        // including the chain-rule fold terms (`dy_strat/dx`, `dy_strat/dz`).
        let gy = (s1_xy.y * wz + s1_zy.y * wx) * (0.62 / 115.0)
               + (s2_xy.y * wz + s2_zy.y * wx) * (0.38 / 38.0);
        let fold_scale = 420.0 / 3200.0;
        let gx = (s1_xy.z * (0.62 / 920.0) + s2_xy.z * (0.38 / 280.0)) * wz + gy * fold.y * fold_scale;
        let gz = (s1_zy.z * (0.62 / 920.0) + s2_zy.z * (0.38 / 280.0)) * wx + gy * fold.z * fold_scale;

        n = tm_perturb_normal(n, vec3<f32>(gx, gy, gz), 58.0 * cliff_w);

        // Crevice darkening in recessed bedding seams and sunlit ledge lift,
        // multiplying the authored diffuse so each biome keeps its own palette.
        let strata_centered = clamp((strata_val - 0.5) * 2.4, -1.0, 1.0);
        let strata_shade = mix(1.0, 0.96 + 0.24 * strata_centered, cliff_w);
        albedo *= strata_shade;
        roughness = max(roughness, mix(0.74, 0.96, cliff_w));
    }

    return TerrainMacroResult(albedo, n, roughness, cavity);
}
