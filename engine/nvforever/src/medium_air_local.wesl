// Near-field volumetric local lights + ground-hugging Mojave dust and dawn/dusk valley/water
// mist in the Physical froxel grid (medium_air_local.rs; Physical lighting only).
//
// Evaluates into a companion RGBA16F 3D froxel volume matching the main air grid's slice
// curve (`air_local_depth_at`):
// - `.rgb`: cumulative linear HDR in-scattering (local lights + sunlit/ambient dust & mist)
// - `.a`:   Beer-Lambert transmittance (1.0 in clear air, < 1.0 behind ground dust / mist)
//
// Each invocation owns one (i, j) column:
// 1. Per-column ray-sphere culling builds a 32-bit `active_mask` for local point/spot lights.
//    If both `active_mask == 0` and ground haze is off, writes `(0, 0, 0, 1)` immediately.
// 2. Front-to-back march over k = 0..nz:
//    - Injects height-stratified, wind-drifted Mojave ground dust & dawn/dusk valley/water
//      mist anchored to the 1024x1024 terrain heightfield (`terrain_map.a`), shadowed by both
//      the terrain shadow map (`terrain_map.r`) and the cloud shadow map (`cloud_map.r`).
//    - Injects Physical windowed inverse-square local point/spot lamp halos with Mie forward
//      scattering, gently enhanced by dusty air (`haze_sun.w`).

struct AirUniform {
    world_from_view: mat4x4<f32>,
    proj: vec4<f32>,
    grid: vec4<f32>,
    curve: vec4<f32>,
    fog: vec4<f32>,
    phase: vec4<f32>,
    phase2: vec4<f32>,
    light: vec4<f32>,
    fog_colour: vec4<f32>,
    misc: vec4<f32>,
    viewport: vec4<f32>,
    terrain_uv: vec4<f32>,
    terrain: vec4<f32>,
    terrain_light: vec4<f32>,
    cloud_uv: vec4<f32>,
    cloud: vec4<f32>,
    cloud_mode: vec4<f32>,
    rays2: vec4<f32>,
}

struct AirLocalLight {
    // xyz: world position; w: 1 / range^2
    pos_inv_r2: vec4<f32>,
    // rgb: Physical linear HDR radiance; w: range (world units)
    color_range: vec4<f32>,
    // xyz: unit forward direction for spot lights; w: outer_cos (<= -1.5 for point lights)
    dir_outer: vec4<f32>,
    // x: inner_cos for spot cone smoothstep; yzw: unused
    spot: vec4<f32>,
}

struct AirLocalLights {
    // x: light count (0..=32); y: local-light scattering sigma_s; z: local max dist; w: unused
    header: vec4<f32>,
    // x: Mojave ground dust sigma_t (per world unit); y: dawn/dusk valley/water mist sigma_t;
    // z: worldspace water elevation (Bevy Y; < -1e19 when none); w: max haze distance (world units)
    haze_params: vec4<f32>,
    // xy: unused; z: dust scale height; w: mist scale height
    haze_wind: vec4<f32>,
    // Wind drift of the haze noise in cells, each in [0, HAZE_LATTICE_PERIOD):
    // xy the coarse (1850-unit) layer's, zw the fine (680-unit) layer's
    haze_drift: vec4<f32>,
    // rgb: Physical linear HDR sun/moon scatter light for dust/mist; w: local lamp dust boost
    haze_sun: vec4<f32>,
    // rgb: Physical linear HDR horizon/ambient scatter light; w: near camera clear-air fade start
    haze_ambient: vec4<f32>,
    lights: array<AirLocalLight, 32>,
}

@group(0) @binding(0) var<uniform> air: AirUniform;
@group(0) @binding(1) var<uniform> local_lights: AirLocalLights;
@group(0) @binding(2) var local_volume: texture_storage_3d<rgba16float, write>;
// 1024x1024 Rgba32Float terrain shadow/heightfield map: R = shadow height S, B = relief, A = ground height H.
@group(0) @binding(3) var terrain_map: texture_2d<f32>;
// Repeating R8Unorm cloud shadow transmittance map + filtering sampler.
@group(0) @binding(4) var cloud_map: texture_2d<f32>;
@group(0) @binding(5) var cloud_sampler: sampler;

const AIR_LOCAL_HDR_MAX: f32 = 60000.0;
const AIR_LOCAL_MIE_G: f32 = 0.68;
const HAZE_MIN_TRANS: f32 = 0.45;
const INVALID_HEIGHT_CUTOFF: f32 = -1.0e18;
const TERRAIN_NO_SHADOW_CUTOFF: f32 = -60000.0;

fn air_local_depth_at(c: f32) -> f32 {
    let nz = max(air.grid.z, 1.0);
    let cc = clamp(c, 0.0, nz);
    var z = air.grid.w * cc / nz;
    if air.curve.z > 0.0 {
        z = air.curve.x * (exp(cc * air.curve.z) - 1.0) / (air.curve.y - 1.0);
    }
    return clamp(z, 0.0, air.grid.w);
}

fn air_local_ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn air_local_phase(cos_a: f32) -> f32 {
    let g = AIR_LOCAL_MIE_G;
    let d = max(1.0 + g * g - 2.0 * g * cos_a, 0.03);
    let hg = (1.0 - g * g) / (d * sqrt(d));
    return 0.20 + 0.80 * min(hg, 4.5);
}

// Dual-lobe Mie phase for Mojave dust and valley mist (forward golden rim + gentle isotropic body).
fn haze_phase(cos_a: f32) -> f32 {
    let g1 = 0.62;
    let d1 = max(1.0 + g1 * g1 - 2.0 * g1 * cos_a, 0.05);
    let fwd = min((1.0 - g1 * g1) / (d1 * sqrt(d1)), 5.5);
    let g2 = -0.15;
    let d2 = max(1.0 + g2 * g2 - 2.0 * g2 * cos_a, 0.05);
    let back = (1.0 - g2 * g2) / (d2 * sqrt(d2));
    return 0.55 * fwd + 0.45 * back;
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

// The haze noise's lattice repeats every this many cells; the drift phases wrap at the same
// count, so a wrap is invisible (#7925). Must match HAZE_LATTICE_PERIOD in medium_air_local.rs.
const HAZE_LATTICE_PERIOD: f32 = 1024.0;

// A lattice index reduced into [0, HAZE_LATTICE_PERIOD).
fn haze_lattice(i: vec2<f32>) -> vec2<f32> {
    return i - HAZE_LATTICE_PERIOD * floor(i / HAZE_LATTICE_PERIOD);
}

// Value noise whose lattice repeats every HAZE_LATTICE_PERIOD cells on each axis.
fn value_noise_2d_periodic(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(haze_lattice(i));
    let b = hash21(haze_lattice(i + vec2<f32>(1.0, 0.0)));
    let c = hash21(haze_lattice(i + vec2<f32>(0.0, 1.0)));
    let d = hash21(haze_lattice(i + vec2<f32>(1.0, 1.0)));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// 2-octave wind-drifted patchiness in [0.28, 1.38] so dust and valley mist read as organic
// drifting veils rather than a uniform horizontal sheet. `drift_cells`: the uniform's
// haze_drift (each layer's drift already in its own cells).
fn haze_wisps(world_xz: vec2<f32>, drift_cells: vec4<f32>) -> f32 {
    let p1 = world_xz * (1.0 / 1850.0) - drift_cells.xy;
    let p2 = world_xz * (1.0 / 680.0) - drift_cells.zw + vec2<f32>(13.7, -9.2);
    let n = 0.65 * value_noise_2d_periodic(p1) + 0.35 * value_noise_2d_periodic(p2);
    return 0.28 + 1.10 * smoothstep(0.18, 0.85, n);
}

// Bilinear ground height + soft terrain shadow visibility at world position `p`.
// Returns vec3(ground_y, terrain_vis, relief); ground_y < INVALID_HEIGHT_CUTOFF when out of bounds.
fn sample_terrain_haze(p: vec3<f32>) -> vec3<f32> {
    let side = i32(air.terrain.w + 0.5);
    if side <= 1 {
        return vec3<f32>(-1.0e30, 1.0, 0.0);
    }
    let uv = p.xz * air.terrain_uv.xy + air.terrain_uv.zw;
    if any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return vec3<f32>(-1.0e30, 1.0, 0.0);
    }
    let f = uv * f32(side) - vec2<f32>(0.5);
    let b = vec2<i32>(floor(f));
    let frac = clamp(f - vec2<f32>(b), vec2<f32>(0.0), vec2<f32>(1.0));
    let max_i = vec2<i32>(side - 1);
    let t00 = textureLoad(terrain_map, clamp(b, vec2<i32>(0), max_i), 0);
    let t10 = textureLoad(terrain_map, clamp(b + vec2<i32>(1, 0), vec2<i32>(0), max_i), 0);
    let t01 = textureLoad(terrain_map, clamp(b + vec2<i32>(0, 1), vec2<i32>(0), max_i), 0);
    let t11 = textureLoad(terrain_map, clamp(b + vec2<i32>(1, 1), vec2<i32>(0), max_i), 0);

    let base_y = air.terrain_light.w;
    let w00 = (1.0 - frac.x) * (1.0 - frac.y) * select(0.0, 1.0, t00.w > TERRAIN_NO_SHADOW_CUTOFF);
    let w10 = frac.x * (1.0 - frac.y) * select(0.0, 1.0, t10.w > TERRAIN_NO_SHADOW_CUTOFF);
    let w01 = (1.0 - frac.x) * frac.y * select(0.0, 1.0, t01.w > TERRAIN_NO_SHADOW_CUTOFF);
    let w11 = frac.x * frac.y * select(0.0, 1.0, t11.w > TERRAIN_NO_SHADOW_CUTOFF);
    let w_sum = w00 + w10 + w01 + w11;
    if w_sum <= 1e-4 {
        return vec3<f32>(-1.0e30, 1.0, 0.0);
    }
    let ground_y = (t00.w * w00 + t10.w * w10 + t01.w * w01 + t11.w * w11) / w_sum + base_y;
    let relief = (t00.z * w00 + t10.z * w10 + t01.z * w01 + t11.z * w11) / w_sum;

    var t_vis = 1.0;
    if air.terrain.x > 0.5 {
        let p_rel = p.y - base_y;
        let s00 = select(1.0, smoothstep(t00.x - 45.0, t00.x + 75.0, p_rel), t00.x > TERRAIN_NO_SHADOW_CUTOFF);
        let s10 = select(1.0, smoothstep(t10.x - 45.0, t10.x + 75.0, p_rel), t10.x > TERRAIN_NO_SHADOW_CUTOFF);
        let s01 = select(1.0, smoothstep(t01.x - 45.0, t01.x + 75.0, p_rel), t01.x > TERRAIN_NO_SHADOW_CUTOFF);
        let s11 = select(1.0, smoothstep(t11.x - 45.0, t11.x + 75.0, p_rel), t11.x > TERRAIN_NO_SHADOW_CUTOFF);
        t_vis = (s00 * w00 + s10 * w10 + s01 * w01 + s11 * w11) / w_sum;
    }
    return vec3<f32>(ground_y, t_vis, relief);
}

// Cloud shadow transmittance at world position `p` along light direction `l_dir`.
fn sample_cloud_haze(p: vec3<f32>, l_dir: vec3<f32>) -> f32 {
    if air.cloud_mode.x <= 0.5 || l_dir.y <= 0.04 {
        return 1.0;
    }
    let up = max(l_dir.y, 0.05);
    let hit = p.xz + l_dir.xz * ((air.cloud.x - p.y) / up);
    let uv = hit * air.cloud_uv.xy + air.cloud_uv.zw;
    let transmittance = textureSampleLevel(cloud_map, cloud_sampler, uv, 0.0).r;
    let k = clamp(1.0 - air.cloud.y * (1.0 - transmittance), 0.0, 1.0);
    return mix(1.0, k, smoothstep(air.cloud.z, air.cloud.w, up));
}

@compute @workgroup_size(8, 8, 1)
fn air_local(@builtin(global_invocation_id) id: vec3<u32>) {
    let nx = u32(air.grid.x);
    let ny = u32(air.grid.y);
    let nz = u32(air.grid.z);
    if id.x >= nx || id.y >= ny {
        return;
    }

    let count = min(u32(local_lights.header.x + 0.5), 32u);
    let sigma_s = max(local_lights.header.y, 0.0);
    let dust_sigma = max(local_lights.haze_params.x, 0.0);
    let mist_sigma = max(local_lights.haze_params.y, 0.0);
    let haze_max_dist = max(local_lights.haze_params.w, 0.0);
    let haze_on = (dust_sigma > 1e-8 || mist_sigma > 1e-8) && haze_max_dist > 1.0;
    let locals_on = count > 0u && sigma_s > 0.0;

    if !locals_on && !haze_on {
        for (var k = 0u; k < nz; k += 1u) {
            textureStore(local_volume, vec3<u32>(id.x, id.y, k), vec4<f32>(0.0, 0.0, 0.0, 1.0));
        }
        return;
    }

    let ndc = vec2<f32>(
        (f32(id.x) + 0.5) / air.grid.x * 2.0 - 1.0,
        1.0 - (f32(id.y) + 0.5) / air.grid.y * 2.0,
    );
    let ray_view = vec3<f32>(ndc.x / air.proj.x, ndc.y / air.proj.y, -1.0);
    let ray_len = length(ray_view);
    let origin = air.world_from_view[3].xyz;
    let ray_world = (air.world_from_view * vec4<f32>(ray_view, 0.0)).xyz;
    let ray_dir = ray_world / ray_len;
    let max_local_dist = min(air.grid.w * ray_len, max(local_lights.header.z, 1.0));

    // Per-column ray-sphere culling into a 32-bit active mask.
    var active_mask = 0u;
    if locals_on {
        for (var i = 0u; i < count; i += 1u) {
            let l = local_lights.lights[i];
            let to_l = l.pos_inv_r2.xyz - origin;
            let t = dot(to_l, ray_dir);
            let r = l.color_range.w;
            if t + r > 0.0 && t - r < max_local_dist {
                let t_clamped = clamp(t, 0.0, max_local_dist);
                let perp = to_l - ray_dir * t_clamped;
                let pad = max(t_clamped * 0.018, 4.0);
                let rr = r + pad;
                if dot(perp, perp) <= rr * rr {
                    active_mask |= 1u << i;
                }
            }
        }
    }

    if active_mask == 0u && !haze_on {
        for (var k = 0u; k < nz; k += 1u) {
            textureStore(local_volume, vec3<u32>(id.x, id.y, k), vec4<f32>(0.0, 0.0, 0.0, 1.0));
        }
        return;
    }

    let o0 = air_local_ign(vec2<f32>(f32(id.x), f32(id.y)));
    let l_dir = air.light.xyz;
    let phase_h = haze_phase(dot(ray_dir, l_dir));
    let water_y = local_lights.haze_params.z;
    let has_water = water_y > INVALID_HEIGHT_CUTOFF;
    let dust_h_scale = max(local_lights.haze_wind.z, 20.0);
    let mist_h_scale = max(local_lights.haze_wind.w, 20.0);
    let near_start = max(local_lights.haze_ambient.w, 50.0);
    let local_boost = max(local_lights.haze_sun.w, 1.0);
    let sun_rgb = local_lights.haze_sun.rgb;
    let amb_rgb = local_lights.haze_ambient.rgb;

    var accum = vec3<f32>(0.0);
    var trans = 1.0;
    var z0 = 0.0;
    for (var k = 0u; k < nz; k += 1u) {
        let z1 = air_local_depth_at(f32(k) + 1.0);
        let ds_slice = (z1 - z0) * ray_len;
        let ds = 0.5 * ds_slice;

        // 1. Ground-hugging Mojave dust & dawn/dusk valley/water mist (1 stratified tap/slice).
        if haze_on && ds_slice > 0.0 && z0 * ray_len < haze_max_dist {
            let z_mid = mix(z0, z1, 0.25 + 0.5 * o0);
            let dist = z_mid * ray_len;
            if dist > near_start && dist < haze_max_dist {
                let p = origin + ray_world * z_mid;
                let terr = sample_terrain_haze(p);
                let ground_y = terr.x;
                let valid_ground = ground_y > INVALID_HEIGHT_CUTOFF;

                var dust_rho = 0.0;
                var mist_rho = 0.0;
                var wisp = 0.0;
                var need_wisp = false;

                if dust_sigma > 1e-8 && valid_ground {
                    let h_g = p.y - ground_y;
                    if h_g > -40.0 && h_g < 540.0 {
                        need_wisp = true;
                        let h_pos = max(h_g, 0.0);
                        dust_rho = dust_sigma * exp(-h_pos / dust_h_scale) * (1.0 - smoothstep(260.0, 540.0, h_pos));
                    }
                }
                if mist_sigma > 1e-8 {
                    if has_water {
                        let h_w = p.y - water_y;
                        let shore_ok = select(1.0, 1.0 - smoothstep(45.0, 240.0, ground_y - water_y), valid_ground);
                        if h_w > -30.0 && h_w < 500.0 && shore_ok > 0.01 {
                            need_wisp = true;
                            let h_wp = max(h_w, 0.0);
                            mist_rho += mist_sigma
                                * exp(-h_wp / mist_h_scale)
                                * smoothstep(-30.0, 15.0, h_w)
                                * (1.0 - smoothstep(240.0, 500.0, h_wp))
                                * shore_ok;
                        }
                    }
                    if valid_ground {
                        let h_g = p.y - ground_y;
                        let flat_valley = 1.0 - smoothstep(35.0, 110.0, terr.z);
                        if h_g > -30.0 && h_g < 420.0 && flat_valley > 0.01 {
                            need_wisp = true;
                            let h_pos = max(h_g, 0.0);
                            mist_rho += (mist_sigma * 0.32)
                                * exp(-h_pos / (mist_h_scale * 0.85))
                                * (1.0 - smoothstep(190.0, 420.0, h_pos))
                                * flat_valley;
                        }
                    }
                }

                if need_wisp {
                    wisp = haze_wisps(p.xz, local_lights.haze_drift);
                    let near_fade = smoothstep(near_start, near_start * 3.4, dist);
                    let far_fade = 1.0 - smoothstep(haze_max_dist * 0.72, haze_max_dist, dist);
                    let env = wisp * near_fade * far_fade;
                    dust_rho *= env;
                    mist_rho *= env;
                    let total_rho = dust_rho + mist_rho;
                    if total_rho > 1e-8 {
                        let cloud_vis = sample_cloud_haze(p, l_dir);
                        let t_vis = terr.y;
                        let sun_lit = sun_rgb * (phase_h * t_vis * cloud_vis);
                        let amb_lit = amb_rgb * mix(0.65, 1.0, cloud_vis);
                        let dust_col = sun_lit * 1.15 + amb_lit * 0.55;
                        let mist_col = sun_lit * 0.82 + amb_lit * 0.88;
                        let scatter_col = (dust_col * dust_rho + mist_col * mist_rho) / total_rho;
                        let step_trans = exp(-total_rho * ds_slice);
                        let next_trans = max(trans * step_trans, HAZE_MIN_TRANS);
                        let contrib = max(trans - next_trans, 0.0);
                        accum += scatter_col * contrib;
                        trans = next_trans;
                    }
                }
            }
        }

        // 2. Near-field local point/spot lamp halos (2 IGN-stratified sub-samples/slice).
        if active_mask != 0u && ds > 0.0 && z0 * ray_len < max_local_dist {
            for (var s = 0u; s < 2u; s += 1u) {
                let z = mix(z0, z1, (f32(s) + o0) * 0.5);
                let p = origin + ray_world * z;
                var mask = active_mask;
                while mask != 0u {
                    let li = countTrailingZeros(mask);
                    mask &= mask - 1u;
                    let l = local_lights.lights[li];
                    let to_l = l.pos_inv_r2.xyz - p;
                    let d2 = dot(to_l, to_l);
                    let u = d2 * l.pos_inv_r2.w;
                    if u < 1.0 {
                        let w = 1.0 - u;
                        let atten = (w * w) * (0.14 / (max(u, 0.012) + 0.045));
                        let inv_d = inverseSqrt(max(d2, 1.0));
                        let l_dir_pt = to_l * inv_d;
                        var cone = 1.0;
                        if l.dir_outer.w > -1.5 {
                            cone = smoothstep(l.dir_outer.w, l.spot.x, dot(-l_dir_pt, l.dir_outer.xyz));
                        }
                        if cone > 0.0 {
                            let phase = air_local_phase(dot(ray_dir, l_dir_pt));
                            let ds_norm = ds / max(l.color_range.w, 120.0);
                            accum += l.color_range.rgb * (trans * atten * cone * phase * sigma_s * local_boost * ds_norm);
                        }
                    }
                }
            }
        }
        z0 = z1;
        textureStore(local_volume, vec3<u32>(id.x, id.y, k), vec4<f32>(min(accum, vec3<f32>(AIR_LOCAL_HDR_MAX)), trans));
    }
}
