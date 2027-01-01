// World-space top-down orthographic skylighting, roof/rain occlusion, and universal
// AO/normal directional micro-shadowing (Phases S1 & S2, nvforever skylighting.rs).
//
// Imported by vendored `bevy_pbr/render/pbr_functions.wesl` only under `NVF_SKYLIGHTING`,
// which is pushed whenever the view carries `NvfSkylightingBindings` (bindings 62-64).
// Every texture read uses `textureSampleLevel(..., 0.0)` because PBR lighting executes in
// non-uniform control flow.

struct NvfSkylighting {
    // xy: snapped ortho center (Bevy world xz), z: 1.0 / world_span, w: texel_size (world units).
    origin_span: vec4<f32>,
    // x: ortho y_min (world units), y: ortho y_range (world units),
    // z: skylight_strength (0..1.5; 0 when off or indoors), w: min_sky_floor (default 0.05).
    y_range_strength: vec4<f32>,
    // x: micro_shadow_strength (0..1.5; Phase S1 Chan 2018 directional micro-shadowing),
    // y: rain_occ_strength (0..1.0),
    // z: debug_mode (0=off, 1=world sky_vis, 2=rain_occ, 3=roof clearance),
    // w: map_valid (1.0 outdoors with populated heightmap, 0.0 indoors/off).
    params: vec4<f32>,
    // x: sky_contrast_power (1.0 default), y: inv_map_size (1/512),
    // z: normal_relief_strength (1.0..1.6, default 1.25; Phase M1),
    // w: cavity_strength (0.0..1.5, default 1.0; Phase M1).
    extra: vec4<f32>,
    // x: world_pbr_strength (0.0..1.5, 0 when off; Phase M2),
    // y: foliage_specular_strength (0.0..1.5, default 1.0; Phase M2),
    // z: initialized flag (>0.5 valid), w: physical fidelity stage (0..3).
    material_pop: vec4<f32>,
}

@group(0) @binding(62) var<uniform> nvf_skylight: NvfSkylighting;
// 512x512 Rgba16Float top-down ortho skylight map:
//   .r = normalized max occluder height in [0, 1] (0 = empty)
//   .g = pre-filtered open-sky cosine-weighted hemisphere visibility in [0, 1]
//   .b = pre-filtered local roof coverage soft mask in [0, 1]
//   .a = unused (1.0)
@group(0) @binding(63) var nvf_skylight_map: texture_2d<f32>;
@group(0) @binding(64) var nvf_skylight_sampler: sampler;

// Phase M1 & M2 live material tuning getters (zero extra bindings, safe fallback if uninitialized).
fn nvf_fidelity_stage() -> f32 {
    return select(0.0, nvf_skylight.material_pop.w, nvf_skylight.material_pop.z > 0.5);
}

fn nvf_normal_relief_strength() -> f32 {
    return select(1.25, clamp(nvf_skylight.extra.z, 1.0, 1.6), nvf_skylight.material_pop.z > 0.5);
}

fn nvf_cavity_strength() -> f32 {
    return select(1.0, clamp(nvf_skylight.extra.w, 0.0, 1.5), nvf_skylight.material_pop.z > 0.5);
}

fn nvf_world_pbr_strength() -> f32 {
    return select(1.0, clamp(nvf_skylight.material_pop.x, 0.0, 1.5), nvf_skylight.material_pop.z > 0.5);
}

fn nvf_foliage_specular_strength() -> f32 {
    return select(1.0, clamp(nvf_skylight.material_pop.y, 0.0, 1.5), nvf_skylight.material_pop.z > 0.5);
}

// Phase S1: Chan (2018) / Activision AO + normal-cavity directional micro-shadowing.
// Carves crisp surface relief in brick mortar, rock crevices, and recessed props under low
// sun while leaving open sunlit surfaces untouched (`aperture = 2 * occ^2 >= 1` when `occ >= 0.71`).
fn nvf_micro_shadow(
    N: vec3<f32>,
    geom_N: vec3<f32>,
    L: vec3<f32>,
    mat_ao: f32,
    screen_ao: f32,
) -> f32 {
    let strength = clamp(nvf_skylight.params.x, 0.0, 1.5);
    if strength <= 1e-4 {
        return 1.0;
    }
    let gn_len2 = dot(geom_N, geom_N);
    let gn = select(N, geom_N * inverseSqrt(max(gn_len2, 1e-12)), gn_len2 > 1e-12);
    let n_cav = saturate(dot(N, gn));
    // Combine authored/vertex AO, gentle normal-map cavity, and local GTAO.
    let occ = saturate(mat_ao)
        * mix(1.0, n_cav, 0.55)
        * mix(1.0, saturate(screen_ao), 0.70);
    let ndotl = max(dot(N, L), 0.0);
    let aperture = 2.0 * occ * occ;
    let raw = saturate(ndotl + aperture - 1.0);
    // Smooth quadratic falloff weighted by live strength (allows pushing > 1.0 cleanly).
    let shaped = raw * raw;
    if strength <= 1.0 {
        return mix(1.0, shaped, strength);
    }
    return pow(max(shaped, 1e-4), strength);
}

// World-space top-down skylight visibility in [min_sky_floor, 1.0].
// Open ground/rooftops take 1 bilinear tap from pre-filtered `.g`; pixels underneath a roof,
// porch, awning, or bridge evaluate exact height-aware side-opening visibility across 8 azimuths.
fn nvf_world_sky_vis(world_pos: vec3<f32>, N: vec3<f32>) -> f32 {
    let strength = clamp(nvf_skylight.y_range_strength.z, 0.0, 1.5);
    if nvf_skylight.params.w < 0.5 || strength <= 1e-4 {
        return 1.0;
    }
    // Bias upward ONLY on upward-facing surfaces (rooftops/ground stay immune to self-occlusion),
    // while downward-facing ceilings/soffits bias slightly downward so thin roofs shade their undersides.
    let y_bias = select(N.y * 6.0, N.y * 8.0, N.y >= 0.0);
    let biased_p = world_pos + vec3<f32>(N.x * 12.0, y_bias, N.z * 12.0);
    let rel_xz = biased_p.xz - nvf_skylight.origin_span.xy;
    let uv = rel_xz * nvf_skylight.origin_span.z + vec2<f32>(0.5);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let box_fade = smoothstep(0.0, 0.08, edge_d);
    if box_fade <= 1e-4 {
        return 1.0;
    }

    let center = textureSampleLevel(nvf_skylight_map, nvf_skylight_sampler, uv, 0.0);
    let y_min = nvf_skylight.y_range_strength.x;
    let y_range = nvf_skylight.y_range_strength.y;
    let h_roof = y_min + center.r * y_range;
    let clearance = select(-1000.0, h_roof - biased_p.y, center.r > 1e-5);
    let down_facing = smoothstep(-0.05, -0.45, N.y);
    let under_roof = max(smoothstep(6.0, 28.0, clearance), down_facing);

    var raw_vis = clamp(center.g, 0.0, 1.0);
    if under_roof > 0.01 {
        let texel = nvf_skylight.origin_span.w;
        let inv_size = nvf_skylight.extra.y;
        let eff_clear = max(clearance, 24.0);
        let clear2 = eff_clear * eff_clear;
        // 8 azimuth directions around the hemisphere.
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
        // 3 radial distances in texels: 3 (~0.7m), 10 (~2.3m), 24 (~5.5m).
        var radii = array<f32, 3>(3.0, 10.0, 24.0);
        var under_sum = 0.0;
        var under_w = 0.0;
        let n_xz_len = length(N.xz);
        let n_xz = select(vec2<f32>(0.0), N.xz / max(n_xz_len, 1e-4), n_xz_len > 0.05);
        for (var i = 0u; i < 8u; i += 1u) {
            let d = dirs[i];
            // Side-facing walls weight openings on the side they face more strongly.
            let dir_w = mix(1.0, 0.35 + 0.65 * saturate(dot(n_xz, d) * 0.5 + 0.5), saturate(n_xz_len));
            var exit_dist = 560.0;
            var open_horizon = 1.0;
            for (var s = 0u; s < 3u; s += 1u) {
                let r_tex = radii[s];
                let s_uv = clamp(uv + d * (r_tex * inv_size), vec2<f32>(0.002), vec2<f32>(0.998));
                let samp = textureSampleLevel(nvf_skylight_map, nvf_skylight_sampler, s_uv, 0.0);
                let h_s = y_min + samp.r * y_range;
                let still_covered = samp.r > 1e-5 && (h_s > biased_p.y + 18.0);
                if !still_covered {
                    exit_dist = r_tex * texel;
                    open_horizon = clamp(samp.g, 0.25, 1.0);
                    break;
                }
            }
            // Cosine-weighted solid angle of the open side gap under a roof of height `eff_clear`
            // extending out to `exit_dist`: sin^2(atan(eff_clear / exit_dist)).
            let side_vis = (clear2 / (clear2 + exit_dist * exit_dist)) * open_horizon;
            under_sum += side_vis * dir_w;
            under_w += dir_w;
        }
        let under_vis = select(0.0, under_sum / under_w, under_w > 1e-4) * mix(1.0, 0.35, down_facing);
        raw_vis = mix(raw_vis, under_vis, under_roof);
    }

    let min_floor = clamp(nvf_skylight.y_range_strength.w, 0.0, 0.45);
    let shaped = pow(max(clamp(raw_vis, 0.0, 1.0), 1e-5), max(nvf_skylight.extra.x, 0.25));
    var floored = mix(min_floor, 1.0, shaped);
    if strength > 1.0 {
        floored = pow(max(floored, 1e-4), strength);
    } else {
        floored = mix(1.0, floored, strength);
    }
    return mix(1.0, floored, box_fade);
}

// World-space overhead rain exposure in [0, 1]: 0 = dry under roof/porch/bridge, 1 = open sky.
fn nvf_world_rain_vis(world_pos: vec3<f32>, N: vec3<f32>) -> f32 {
    let rain_str = clamp(nvf_skylight.params.y, 0.0, 1.0);
    if nvf_skylight.params.w < 0.5 || rain_str <= 1e-4 {
        return 1.0;
    }
    let y_bias = select(N.y * 6.0, N.y * 8.0, N.y >= 0.0);
    let biased_p = world_pos + vec3<f32>(N.x * 10.0, y_bias, N.z * 10.0);
    let rel_xz = biased_p.xz - nvf_skylight.origin_span.xy;
    let uv = rel_xz * nvf_skylight.origin_span.z + vec2<f32>(0.5);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let box_fade = smoothstep(0.0, 0.08, edge_d);
    if box_fade <= 1e-4 {
        return 1.0;
    }

    let y_min = nvf_skylight.y_range_strength.x;
    let y_range = nvf_skylight.y_range_strength.y;
    let step_uv = 1.5 * nvf_skylight.extra.y;
    var offsets = array<vec2<f32>, 5>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(step_uv, 0.0),
        vec2<f32>(-step_uv, 0.0),
        vec2<f32>(0.0, step_uv),
        vec2<f32>(0.0, -step_uv),
    );
    var dry = 0.0;
    for (var i = 0u; i < 5u; i += 1u) {
        let s_uv = clamp(uv + offsets[i], vec2<f32>(0.002), vec2<f32>(0.998));
        let h_norm = textureSampleLevel(nvf_skylight_map, nvf_skylight_sampler, s_uv, 0.0).r;
        if h_norm > 1e-5 {
            let clearance = (y_min + h_norm * y_range) - biased_p.y;
            dry += smoothstep(6.0, 28.0, clearance);
        }
    }
    let rain_vis = (1.0 - (dry * 0.2)) * smoothstep(-0.20, 0.15, N.y);
    return mix(1.0, rain_vis, rain_str * box_fade);
}

// Combine screen-space GTAO sky visibility with Phase S2 world-space skylighting.
// Replaces the legacy hard 0.28 sky floor when S2 is active so overhangs drop to `min_sky_floor`.
fn nvf_combine_sky_vis(ssao_sky_vis: f32, world_pos: vec3<f32>, N: vec3<f32>) -> f32 {
    if nvf_skylight.params.w < 0.5 || nvf_skylight.y_range_strength.z <= 1e-4 {
        return mix(0.28, 1.0, clamp(ssao_sky_vis, 0.0, 1.0));
    }
    let world_vis = nvf_world_sky_vis(world_pos, N);
    // Let GTAO contribute fine near-field sky shadowing without double-crushing open streets.
    let ssao_local = mix(0.55, 1.0, clamp(ssao_sky_vis, 0.0, 1.0));
    let min_floor = clamp(nvf_skylight.y_range_strength.w, 0.0, 0.45);
    let visibility = max(min_floor, world_vis * ssao_local);
    if nvf_fidelity_stage() >= 2.0 {
        // The two visibility estimates overlap under partial shelter. Return a
        // fraction of the overlapping loss, preserving closed and open endpoints.
        let overlap = (1.0 - world_vis) * (1.0 - ssao_local);
        let opening = smoothstep(min_floor, min_floor + 0.25, world_vis);
        return min(1.0, visibility + 0.48 * opening * overlap);
    }
    return visibility;
}

// Debug overlay for `O -> Debug -> Skylighting / Roof Occlusion`:
//   mode 1: World Sky Visibility (grayscale + warm amber highlight on deep overhangs)
//   mode 2: Overhead Rain Exposure (blue = exposed/wet, dark red = roof-sheltered/dry)
fn nvf_skylight_debug_color(world_pos: vec3<f32>, N: vec3<f32>) -> vec4<f32> {
    let mode = u32(nvf_skylight.params.z + 0.5);
    if mode == 0u {
        return vec4<f32>(0.0);
    }
    if mode == 1u {
        let v = nvf_world_sky_vis(world_pos, N);
        return vec4<f32>(vec3<f32>(v), 1.0);
    }
    if mode == 2u {
        let r = nvf_world_rain_vis(world_pos, N);
        let col = mix(vec3<f32>(0.75, 0.12, 0.08), vec3<f32>(0.15, 0.62, 0.95), r);
        return vec4<f32>(col, 1.0);
    }
    return vec4<f32>(0.0);
}
