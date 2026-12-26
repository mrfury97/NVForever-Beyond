// Sky parts (sky.rs): Bevy's unlit standard fragment, then the colour is mapped so that
// the camera's tonemapper (Tony McMapface) gives back the sky's display value.
//
// The weather's sky colours are display values that the game grades directly; the
// renderer's lit surfaces go through the tonemapper first. The mapping is the shared
// tonemapper input (nvf_assets tone_input.wesl `to_tonemap_input`), the curve's code in
// sky.glow.w (lights.rs `ToneCurve`). Under Physical lighting the dome's own physical sky
// is linear light already and skips it.

import bevy_pbr::{
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{alpha_discard, premultiply_alpha},
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_types::{STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD},
    render::mesh_view_bindings::{view, globals},
    render::mesh_functions::get_world_from_local,
};
import nvf_assets::tone_input::to_tonemap_input;
import nvf_assets::tone_input::is_tone_clipped;

// sky.rs SkyLight: daylight on the sky's colours, and the sun.
struct SkyLight {
    // x scale, y 1 additive weighted by texture alpha (Add) or moon disc linear-alpha/HDR mode (Blend),
    // z 1 if sky daylight applies to this part, w 2 sun disc and glare, 1 glare.
    params: vec4<f32>,
    glow: vec4<f32>,
    sun_dir: vec4<f32>,
    // rgb colour × strength, w tan(half size)
    sun: vec4<f32>,
    glare: vec4<f32>,
    // Night sky detail (night_sky.rs; all zero with its switch off): xyz where the moon disc is
    // drawn from the sky's centre (sky.rs SUN_DISTANCE out), w the Henyey-Greenstein g of the
    // moon's lobe.
    moon: vec4<f32>,
    // By part: the stars x the twinkle's amplitude, y lattice cells per unit of direction;
    // the dome and clouds rgb the moon term's gain, w its cap (0: none).
    night: vec4<f32>,
    // The sun's disc enlarged over the volume sky (sky.rs FairSun): x the magnification of the
    // texture's middle, 0 for none; y the radius of that middle in the texture (uv); z the
    // factor on the sun texture outside the disc.
    disc: vec4<f32>,
    // Physical lighting only (zero otherwise): rgb the colour of the twilight glow's horizon
    // band and (`twilight_upper`) of its arch, the weather's own (sky.rs
    // `SkyState::twilight_colours`); twilight.w the physical night's lunar scatter strength
    // (0 by day and without a moon), twilight_upper.w the twilight gate's lower edge for
    // the half of the day (sky.rs `SkyState::twilight_gate_low`).
    twilight: vec4<f32>,
    twilight_upper: vec4<f32>,
    // Visual preset sky overrides (tone_presets.rs): x sky brightness scale (1 unchanged),
    // y sky saturation multiplier (1 unchanged).
    preset: vec4<f32>,
    // Physical Moon star occlusion (physical_celestial.rs; zero when off): x SUN_DISTANCE
    // (distance from sky centre to moon disc for reflection-safe aim), w cos(angular_radius)
    // of the opaque lunar disc (> 0 activates depth-free angular star masking behind the moon).
    moon_disc: vec4<f32>,
    // Physical Moon atmospheric sky aureole (physical_celestial.rs; zero when off): rgb lunar
    // Rayleigh+Mie scatter radiance, w effective haze factor.
    moon_atmo: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> sky: SkyLight;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var sun_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var sun_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var glare_texture: texture_2d<f32>;
// The glare is read with `sun_sampler` (102), and one fewer keeps the sky's pipelines within
// 16 fragment samplers. On the cloud layers, which carry no sun texture, 102 is the fallback
// image's sampler (repeat): only the outermost bilinear taps differ (sky.rs `SkyDisplay`).
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var atmo_lut_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var atmo_lut_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var<storage, read> smooth_sun: vec4<f32>;

fn live_sun_dir() -> vec3<f32> {
    return normalize(select(sky.sun_dir.xyz, smooth_sun.xyz, smooth_sun.w > 0.5));
}

// A texture spread over the angular square of half-size atan(half_tan) around the sun
// (as on a billboard facing the camera), added as colour × alpha.
fn sun_texel(t: texture_2d<f32>, s: sampler, dir: vec3<f32>, half_tan: f32, disc: vec3<f32>) -> vec3<f32> {
    let sd = live_sun_dir();
    let c = dot(dir, sd);
    if c <= 0.0 {
        return vec3(0.0);
    }
    // Point on the plane through the sun's direction, perpendicular to it.
    let p = dir / c - sd;
    var up = vec3(0.0, 1.0, 0.0);
    if abs(sd.y) > 0.999 {
        up = vec3(0.0, 0.0, 1.0);
    }
    let u = normalize(cross(up, sd));
    let v = cross(sd, u);
    let uv = vec2(dot(p, u), -dot(p, v)) / (2.0 * half_tan) + 0.5;
    if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
        return vec3(0.0);
    }
    if disc.x > 1.0 {
        // The middle (radius disc.y) drawn disc.x times as large, easing back to the texture's
        // own scale further out; the radius read never falls as the radius drawn grows.
        let q = uv - 0.5;
        let r = length(q);
        let edge = disc.x * disc.y;
        let scale = mix(1.0 / disc.x, 1.0, smoothstep(edge * 1.2, min(edge * 4.0, 0.48), r));
        let w = textureSampleLevel(t, s, q * scale + 0.5, 0.0);
        return w.rgb * w.a * mix(1.0, disc.z, smoothstep(edge * 0.85, edge * 1.15, r));
    }
    let texel = textureSampleLevel(t, s, uv, 0.0);
    return texel.rgb * texel.a;
}


const ATMO_RE: f32 = 6360.0;
const ATMO_RA: f32 = 6460.0;
const ATMO_H0: f32 = 1.1;
const ATMO_HR: f32 = 8.0;
const ATMO_HM: f32 = 1.25;
const ATMO_SUN_IRRADIANCE: f32 = 9.0;
const BETA_R: vec3<f32> = vec3<f32>(5.802e-3, 13.558e-3, 33.100e-3);
const BETA_O: vec3<f32> = vec3<f32>(0.650e-3, 1.881e-3, 0.085e-3);
const ATMO_LUT_W: f32 = 256.0;
const ATMO_TRANS_H: f32 = 64.0;
const ATMO_MS_N: f32 = 32.0;
const ATMO_LUT_H: f32 = 96.0;

fn ray_sphere_exit(r: f32, mu: f32, rad: f32) -> f32 {
    let disc = max(r * r * (mu * mu - 1.0) + rad * rad, 0.0);
    return max(-r * mu + sqrt(disc), 0.0);
}

// Hillaire (EGSR 2020) packed 256×96 LUT lookups (matching atmo_luts.rs 1:1).
fn atmo_sample_transmittance(r_in: f32, mu_s_in: f32) -> vec3<f32> {
    var earth_vis = 1.0;
    if mu_s_in < 0.0 {
        let min_r = r_in * sqrt(max(1.0 - mu_s_in * mu_s_in, 0.0));
        // The Earth's shadow band (km below and above the surface radius): a look choice, the
        // same as atmo_luts.rs `LIMB_SHADOW_*_KM` and physical_aerial_lut.wesl [design].
        earth_vis = smoothstep(ATMO_RE - 18.0, ATMO_RE + 4.0, min_r);
        if earth_vis <= 1e-4 {
            return vec3<f32>(0.0);
        }
    }
    let r = clamp(r_in, ATMO_RE, ATMO_RA);
    let mu = clamp(mu_s_in, -1.0, 1.0);
    let h_top = sqrt(ATMO_RA * ATMO_RA - ATMO_RE * ATMO_RE);
    let rho = sqrt(max(r * r - ATMO_RE * ATMO_RE, 0.0));
    let d = ray_sphere_exit(r, mu, ATMO_RA);
    let d_min = ATMO_RA - r;
    let d_max = rho + h_top;
    let u = clamp((d - d_min) / max(d_max - d_min, 1e-6), 0.0, 1.0);
    let v = clamp(rho / h_top, 0.0, 1.0);
    let uv = vec2<f32>(
        (0.5 + u * (ATMO_LUT_W - 1.0)) / ATMO_LUT_W,
        (0.5 + v * (ATMO_TRANS_H - 1.0)) / ATMO_LUT_H,
    );
    return textureSampleLevel(atmo_lut_texture, atmo_lut_sampler, uv, 0.0).rgb * earth_vis;
}

fn atmo_sample_multiscatter(h: f32, mu_s: f32) -> vec3<f32> {
    let u = clamp(0.5 * mu_s + 0.5, 0.0, 1.0);
    let v = clamp(h / (ATMO_RA - ATMO_RE), 0.0, 1.0);
    let uv = vec2<f32>(
        (0.5 + u * (ATMO_MS_N - 1.0)) / ATMO_LUT_W,
        (ATMO_TRANS_H + 0.5 + v * (ATMO_MS_N - 1.0)) / ATMO_LUT_H,
    );
    return textureSampleLevel(atmo_lut_texture, atmo_lut_sampler, uv, 0.0).rgb;
}

fn eval_physical_sky(dir: vec3<f32>, sun_dir: vec3<f32>, clearness: f32) -> vec3<f32> {
    let d = normalize(dir);
    let s = normalize(sun_dir);
    let c_clamped = clamp(clearness, 0.0, 1.0);
    var d_sky = d;
    if d.y < 0.004 {
        let h2 = d.x * d.x + d.z * d.z;
        let h_dir = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(d.x, 0.0, d.z) * inverseSqrt(max(h2, 1e-8)), h2 > 1e-8);
        d_sky = normalize(h_dir + vec3<f32>(0.0, 0.004, 0.0));
    }
    let mu_v = max(d_sky.y, 0.004);
    let cos_t = clamp(dot(d_sky, s), -1.0, 1.0);

    // Hazy and clear-day Mie scattering (atmo_luts.rs `MIE_HAZY`, `MIE_CLEAR`).
    let beta_m_s = mix(18.0e-3, 2.7e-3, c_clamped);
    let beta_m_e = beta_m_s * 1.11;
    let sky_pi = 3.14159265;
    let phase_r = (3.0 / (16.0 * sky_pi)) * (1.0 + cos_t * cos_t);
    let g = 0.68 + 0.10 * c_clamped;
    let hg_d = max(1.0 + g * g - 2.0 * g * cos_t, 0.025);
    let phase_m = (3.0 / (8.0 * sky_pi)) * ((1.0 - g * g) * (1.0 + cos_t * cos_t)) / ((2.0 + g * g) * hg_d * sqrt(hg_d));

    let r0 = ATMO_RE + ATMO_H0;
    let t_max = ray_sphere_exit(r0, mu_v, ATMO_RA);
    var accum = vec3<f32>(0.0);
    var trans_v = vec3<f32>(1.0);
    var prev_t = 0.0;
    // atmo_luts.rs `SKY_MARCH_STEPS` steps.
    for (var i: u32 = 0u; i < 32u; i++) {
        let u = f32(i + 1u) / 32.0;
        let cur_t = t_max * u * u;
        let dt = cur_t - prev_t;
        let mid_t = 0.5 * (prev_t + cur_t);
        prev_t = cur_t;
        let p = vec3<f32>(d_sky.x * mid_t, r0 + d_sky.y * mid_t, d_sky.z * mid_t);
        let r = length(p);
        let h = max(r - ATMO_RE, 0.0);
        let rho_r = exp(-h / ATMO_HR);
        let rho_m = exp(-h / ATMO_HM);
        let rho_o = max(0.0, 1.0 - abs(h - 25.0) / 15.0);
        let mu_s = clamp(dot(p, s) / max(r, 1.0), -1.0, 1.0);
        let t_sun = atmo_sample_transmittance(r, mu_s);
        let psi_ms = atmo_sample_multiscatter(h, mu_s);
        let scat_r = BETA_R * rho_r;
        let scat_m = vec3<f32>(beta_m_s * rho_m);
        let ext = scat_r + vec3<f32>(beta_m_e * rho_m) + BETA_O * rho_o;
        let step_t = exp(-ext * dt);
        let single = t_sun * (scat_r * phase_r + scat_m * phase_m);
        let multi = (scat_r + scat_m) * psi_ms;
        let s_tot = single + multi;
        let integ = (s_tot - s_tot * step_t) / max(ext, vec3<f32>(1e-6));
        accum += trans_v * integ;
        trans_v *= step_t;
    }

    // The scattering integral and a faint night floor, nothing painted (atmo_luts.rs
    // `eval_physical_sky`); the dusk glow, coloured by the weather, is added by the caller.
    let night_factor = 1.0 - mu_v;
    let night = vec3<f32>(0.0007, 0.0016, 0.0040) * (0.6 + 0.5 * night_factor * night_factor);
    var sky_col = accum * ATMO_SUN_IRRADIANCE + night;
    if d.y < 0.0 {
        let ground_tint = smoothstep(0.0, 0.15, -d.y);
        sky_col = mix(sky_col, sky_col * vec3<f32>(0.30, 0.24, 0.17), ground_tint);
    }
    return sky_col;
}

// Gains of the twilight glow's horizon band and upper arch on the weather's colour: look
// choices to fit by picture, the same as atmo_luts.rs `TWILIGHT_HORIZON_GAIN` and
// `TWILIGHT_ARCH_GAIN` (test `shared_literals_match_the_shaders`) [design].
const TWILIGHT_HORIZON_GAIN: f32 = 2.4;
const TWILIGHT_ARCH_GAIN: f32 = 0.5;

// The twilight glow (atmo_luts.rs `twilight_glow`, number for number): the weather's own
// colours (`sky.twilight`, `sky.twilight_upper`), `horizon` in a horizon band (view
// elevation sine below 0.24, brighter on the sun's side) and `upper` in an arch (about 0.02
// to 0.78), times a gate on the sun's elevation sine: zero below `gate_low` (sky.rs
// `SkyState::twilight_gate_low`: -0.15, about -8.6 degrees, in the evening, -0.11 in the
// morning and before #8403) and above 0.11 (about +6.3 degrees), full from -0.01 to 0.015,
// times clearness. The shape and gate are look choices, not computed by the scattering
// integral; the colour follows the weather [design].
fn twilight_glow(dir: vec3<f32>, sun_dir: vec3<f32>, clearness: f32, horizon: vec3<f32>, upper: vec3<f32>, gate_low: f32) -> vec3<f32> {
    let s = normalize(sun_dir);
    let twilight = smoothstep(gate_low, -0.01, s.y) * (1.0 - smoothstep(0.015, 0.11, s.y)) * clamp(clearness, 0.0, 1.0);
    if twilight <= 0.0 {
        return vec3<f32>(0.0);
    }
    let d = normalize(dir);
    var d_sky = d;
    if d.y < 0.004 {
        let h2 = d.x * d.x + d.z * d.z;
        let h_dir = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(d.x, 0.0, d.z) * inverseSqrt(max(h2, 1e-8)), h2 > 1e-8);
        d_sky = normalize(h_dir + vec3<f32>(0.0, 0.004, 0.0));
    }
    let mu_v = max(d_sky.y, 0.004);
    let cos_t = clamp(dot(d_sky, s), -1.0, 1.0);
    let horizon_band = pow(1.0 - smoothstep(0.0, 0.24, mu_v), 1.35);
    let arch = smoothstep(0.02, 0.26, mu_v) * (1.0 - smoothstep(0.28, 0.78, mu_v));
    let sun_az = 0.65 + 0.35 * (0.5 + 0.5 * cos_t);
    var glow = max(horizon, vec3<f32>(0.0)) * (TWILIGHT_HORIZON_GAIN * horizon_band * sun_az * twilight)
        + max(upper, vec3<f32>(0.0)) * (TWILIGHT_ARCH_GAIN * arch * twilight);
    if d.y < 0.0 {
        let ground_tint = smoothstep(0.0, 0.15, -d.y);
        glow = mix(glow, glow * vec3<f32>(0.30, 0.24, 0.17), ground_tint);
    }
    return glow;
}

// ---- Night sky detail (night_sky.rs, docs/design/graphics-enhanced.md §3.19) ----
// An engineering choice for the enhanced look, not the original's behaviour. Every value
// comes from `sky.moon` / `sky.night`, zero with the switch off (the branches are skipped).

const NIGHT_TAU: f32 = 6.2831855;
// Below this added light (linear) a star fragment is not twinkled (most of the sky).
const NIGHT_TWINKLE_SKIP: f32 = 0.0001;

// MurmurHash3's 32-bit finaliser (fmix32, A. Appleby's published constants).
fn night_mix(x: u32) -> u32 {
    var h = x;
    h ^= h >> 16u;
    h *= 0x85ebca6bu;
    h ^= h >> 13u;
    h *= 0xc2b2ae35u;
    h ^= h >> 16u;
    return h;
}

// A lattice cell's hash: the cell's coordinates times Teschner et al.'s primes ("Optimized
// Spatial Hashing for Collision Detection of Deformable Objects", 2003), xor-ed, then mixed.
fn night_cell_hash(c: vec3<i32>) -> u32 {
    let u = bitcast<vec3<u32>>(c);
    return night_mix((u.x * 73856093u) ^ (u.y * 19349663u) ^ (u.z * 83492791u));
}

// One lattice corner's wave at `hour` (the clock's fraction of its one-hour wrap): the mean of
// two sines whose phases and rates (3600..14400 whole cycles an hour, 1 to 4 Hz) come from the
// corner's hash. Whole cycles an hour, so the clock's wrap at 3600 s joins without a jump.
// Mean 0 over time, within -1..1.
fn night_wave(cell: vec3<i32>, hour: f32) -> f32 {
    let h = night_cell_hash(cell);
    let r = night_mix(h ^ 0x9e3779b9u);
    let k1 = f32(3600u + r % 10801u);
    let k2 = f32(3600u + (r >> 16u) % 10801u);
    let p1 = f32(h & 0xffffu) / 65536.0;
    let p2 = f32(h >> 16u) / 65536.0;
    return 0.5 * (sin(NIGHT_TAU * fract(k1 * hour + p1)) + sin(NIGHT_TAU * fract(k2 * hour + p2)));
}

// The sky part's centre in the world: the main camera's place, which every sky part follows
// (sky.rs). Another camera (the water reflection's, mirrored below the water) sees the sky
// from elsewhere, so what belongs to the dome is measured from here, not from the eye.
fn night_centre(instance_index: u32) -> vec3<f32> {
    return get_world_from_local(instance_index)[3].xyz;
}

// The factor on a star's added light along the dome direction `dir` (world axes, from the
// star dome's centre; the dome never turns, so the lattice is anchored to it, not to the
// screen or the eye): lattice value
// noise in time (the corner waves, smoothstep-interpolated over the 3D cell of dir × cells),
// times the amplitude, times 1 - 1/X with X Rozenberg's air mass, 0 at the zenith and 0.975
// at the horizon. Mean 1 over time; within 1 ± amplitude.
fn night_twinkle(dir: vec3<f32>) -> f32 {
    let p = dir * sky.night.y;
    let cell = floor(p);
    let f = p - cell;
    let w = f * f * (3.0 - 2.0 * f);
    let c0 = vec3<i32>(cell);
    let hour = globals.time / 3600.0;
    var s = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let o = vec3<u32>(i & 1u, (i >> 1u) & 1u, (i >> 2u) & 1u);
        let wo = select(vec3(1.0) - w, w, o == vec3(1u));
        s += wo.x * wo.y * wo.z * night_wave(c0 + vec3<i32>(o), hour);
    }
    let up = clamp(dir.y, 0.0, 1.0);
    let air = clamp(1.0 - (up + 0.025 * exp(-11.0 * up)), 0.0, 1.0);
    return 1.0 + clamp(sky.night.x, 0.0, 1.0) * air * s;
}

// The moon's light added along the view ray `dir` to a part whose colour is `base` (1 on the
// dome: the glow; the cloud's own colour on the clouds): `night.rgb` × a Henyey-Greenstein
// lobe about `to_moon`, the ray from the eye to the disc's centre, divided by its value on the
// axis (1 there), the result scaled down so that no channel exceeds `night.w`.
fn night_moon(base: vec3<f32>, dir: vec3<f32>, to_moon: vec3<f32>) -> vec3<f32> {
    if dot(to_moon, to_moon) < 1e-8 {
        return vec3(0.0);
    }
    let g = clamp(sky.moon.w, 0.0, 0.99);
    let cos_t = dot(dir, normalize(to_moon));
    // (1 - g)² + 2 g (1 - cos): 1 + g² - 2 g cos without its cancellation near the axis.
    let d = max((1.0 - g) * (1.0 - g) + 2.0 * g * (1.0 - cos_t), 1e-6);
    let lobe = pow(min((1.0 - g) * (1.0 - g) / d, 1.0), 1.5);
    var add = base * sky.night.rgb * lobe;
    let most = max(add.r, max(add.g, add.b));
    if most > sky.night.w {
        add *= sky.night.w / most;
    }
    return max(add, vec3(0.0));
}

// The Night sky detail's moonlight on a sky part along the view ray `dir`: on the atmosphere
// dome (params.w 2) the glow, on a cloud layer (params.w 1) moonlight in the cloud's own colour
// `own` (without the lightning flash in `glow`: the flash lights the sky once, not again
// through the moon). Aimed from this eye at the disc (drawn at the sky's centre + moon.xyz),
// so a mirrored eye sees the glow round the disc. Zero with the row off. Both of the
// fragment's paths add it: the Physical branch and the display-value one (#6478).
fn night_moon_part(instance_index: u32, own: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    if sky.night.w <= 0.0 {
        return vec3(0.0);
    }
    let moon_offset = select(sky.moon.xyz, -live_sun_dir() * length(sky.moon.xyz), smooth_sun.w > 0.5);
    let to_moon = night_centre(instance_index) + moon_offset - view.world_position.xyz;
    return night_moon(select(own, vec3(1.0), sky.params.w > 1.5), dir, to_moon);
}

// The Night sky detail's twinkle on what a star adds (`added`): on the additive parts the
// daylight does not apply to (params.z 0) with the twinkle on, the factor along the star
// dome's own direction (night_twinkle); 1 elsewhere and on the dark sky between the stars.
// Both of the fragment's paths take it (#6478).
fn night_star_factor(instance_index: u32, world_position: vec3<f32>, added: vec3<f32>) -> f32 {
    if sky.params.z < 0.5 && sky.night.x > 0.0 && max(added.r, max(added.g, added.b)) > NIGHT_TWINKLE_SKIP {
        let dir = normalize(world_position - night_centre(instance_index));
        return night_twinkle(dir);
    }
    return 1.0;
}

// Depth-free angular star occlusion behind the opaque lunar disc (physical_celestial.rs):
// hides stars behind the dark crescent without writing depth into the sky prepass. Aims from
// the active camera toward the moon billboard so planar water reflections stay aligned.
fn physical_moon_star_mask(instance_index: u32, dir: vec3<f32>) -> f32 {
    let cos_thresh = sky.moon_disc.w;
    if cos_thresh <= 0.0 || sky.params.z >= 0.5 {
        return 1.0;
    }
    let moon_dist = max(sky.moon_disc.x, 1.0);
    let to_moon = night_centre(instance_index) - live_sun_dir() * moon_dist - view.world_position.xyz;
    let len2 = dot(to_moon, to_moon);
    if len2 < 1e-8 {
        return 1.0;
    }
    let m_cos = dot(dir, to_moon * inverseSqrt(len2));
    return 1.0 - smoothstep(cos_thresh - 0.00025, cos_thresh + 0.00025, m_cos);
}

// Physical lunar Rayleigh + Henyey-Greenstein Mie sky aureole (physical_celestial.rs):
// active in both Physical PBR and Display lighting modes whenever `sky.moon_atmo.w > 0`.
fn physical_moon_sky_aureole(dir: vec3<f32>, sd: vec3<f32>, display_scale: f32) -> vec3<f32> {
    if sky.moon_atmo.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let md = -sd;
    let cos_m = clamp(dot(dir, md), -1.0, 1.0);
    let mu_m = max(dir.y, 0.0);
    let above_h = smoothstep(-0.08, 0.02, dir.y);
    let ray_col = mix(BETA_R / BETA_R.b, vec3<f32>(1.0), 0.30);
    let ray_phase = 0.22 * (1.0 + cos_m * cos_m) * (0.40 + 0.60 * pow(1.0 - mu_m, 3.0));
    let g = 0.82;
    let d = max((1.0 - g) * (1.0 - g) + 2.0 * g * (1.0 - cos_m), 1e-5);
    let mie_phase = pow(min((1.0 - g) * (1.0 - g) / d, 1.0), 1.5);
    let ray = ray_col * (0.045 * ray_phase);
    let mie = mix(ray_col, vec3<f32>(1.0), 0.65) * (0.12 * sky.moon_atmo.w * mie_phase);
    return sky.moon_atmo.rgb * (ray + mie) * (above_h * display_scale);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);
    var c = pbr_input.material.base_color;
    let base_rgb = c.rgb;
    let sky_gain = select(1.0, sky.disc.w, sky.disc.w > 0.0);
    let clearness = sky.sun_dir.w;
    if sky.params.z > 0.5 {
        let dome_gain = select(1.0, sky_gain, clearness <= 0.0 && sky.params.w > 1.5);
        if sky.params.w > 0.5 && sky.params.w < 1.5 && (sky.preset.x != 1.0 || sky.preset.y != 1.0) {
            // The cloud layers (daylight on, glare only) follow a visual preset's sky brightness
            // and saturation as the dome does (sky.rs apply_sky_color_preset), before the
            // lightning flash is added, as on the dome; neutral values take the line below.
            let lit = c.rgb * (sky.params.x * dome_gain);
            let luma = dot(lit, vec3<f32>(0.2126, 0.7152, 0.0722));
            let graded = max(vec3<f32>(luma) + (lit - vec3<f32>(luma)) * sky.preset.y, vec3<f32>(0.0)) * sky.preset.x;
            c = vec4(graded + sky.glow.rgb, c.a);
        } else {
            c = vec4(c.rgb * (sky.params.x * dome_gain) + sky.glow.rgb, c.a);
        }
    }
    let dir = normalize(in.world_position.xyz - view.world_position.xyz);
    if clearness > 0.0 {
        let sd = live_sun_dir();
        let day_vis = smoothstep(-0.04, 0.25, sd.y);
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        var out: FragmentOutput;
        let alpha_mode = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
        if alpha_mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
            var a = c.rgb * select(1.0, c.a, sky.params.y > 0.5);
            // Night sky detail: the stars twinkle (#6478; the display-value path below too).
            a *= night_star_factor(in.instance_index, in.world_position.xyz, a);
            a *= physical_moon_star_mask(in.instance_index, dir);
            out.color = vec4(a * 1.35, 1.0);
        } else if sky.params.y > 0.5 {
            let a = clamp(c.a, 0.0, 1.0);
            let moon_alpha = select(0.0, pow(a, 2.6), a > 1e-5);
            out.color = vec4(c.rgb * 4.5, moon_alpha);
        } else if sky.params.w > 1.5 {
            var phys_sky = eval_physical_sky(dir, sd, clearness) + twilight_glow(dir, sd, clearness, sky.twilight.rgb, sky.twilight_upper.rgb, sky.twilight_upper.w);
            // Physical lunar Rayleigh + Mie scattering in the night atmosphere (zero by day and
            // on moonless climates; driven by BETA_R and phase/visibility in `sky.twilight.w`).
            if sky.twilight.w > 0.0 {
                let md = -sd;
                let cos_m = clamp(dot(dir, md), -1.0, 1.0);
                let mu_m = max(dir.y, 0.0);
                let above_h = smoothstep(-0.08, 0.02, dir.y);
                // Mix physical Rayleigh (BETA_R) with wavelength-neutral aerosol Mie so the night
                // sky reads as cool midnight blue-slate without pushing into violet.
                let ray_col = mix(BETA_R / BETA_R.b, vec3<f32>(1.0), 0.30);
                let ray_phase = 0.50 + 0.50 * (0.5 + 0.5 * cos_m) * (0.5 + 0.5 * cos_m);
                let horizon_lift = 0.45 + 1.15 * pow(1.0 - mu_m, 1.8);
                let g_in = 0.92;
                let d_in = max((1.0 - g_in) * (1.0 - g_in) + 2.0 * g_in * (1.0 - cos_m), 1e-5);
                let lobe_in = pow(min((1.0 - g_in) * (1.0 - g_in) / d_in, 1.0), 1.5);
                let g_out = 0.54;
                let d_out = max((1.0 - g_out) * (1.0 - g_out) + 2.0 * g_out * (1.0 - cos_m), 1e-5);
                let lobe_out = pow(min((1.0 - g_out) * (1.0 - g_out) / d_out, 1.0), 1.5);
                let ray_sky = ray_col * (0.018 * ray_phase * horizon_lift);
                let mie_aura = mix(ray_col, vec3<f32>(1.0), 0.55) * (0.046 * lobe_out);
                let mie_core = mix(ray_col, vec3<f32>(1.0), 0.80) * (0.14 * lobe_in);
                phys_sky += (ray_sky + mie_aura + mie_core) * (sky.twilight.w * above_h);
            }
            phys_sky += physical_moon_sky_aureole(dir, sd, 1.0);
            // A visual preset grades the whole physical dome once: the sky, the twilight glow and
            // the lunar scatter above (as main grades the weather dome).
            if sky.preset.x != 1.0 || sky.preset.y != 1.0 {
                let luma = dot(phys_sky, vec3<f32>(0.2126, 0.7152, 0.0722));
                phys_sky = max(vec3<f32>(luma) + (phys_sky - vec3<f32>(luma)) * sky.preset.y, vec3<f32>(0.0)) * sky.preset.x;
            }
            let scaled_base = select(base_rgb, base_rgb * sky.params.x, sky.params.z > 0.5);
            let weather_sky = scaled_base * mix(0.45, 1.35, day_vis);
            var sky_rad = (mix(weather_sky, phys_sky, phys_weight) + sky.glow.rgb) * sky_gain;
            let sun_tex = sun_texel(sun_texture, sun_sampler, dir, sky.sun.w, sky.disc.xyz);
            let glare_tex = sun_texel(glare_texture, sun_sampler, dir, sky.glare.w, vec3(0.0));
            let disc_core = smoothstep(0.99978, 0.99993, dot(dir, sd)) * 18.0;
            sky_rad += sky.sun.rgb * (sun_tex * 2.4 + vec3<f32>(disc_core)) + sky.glare.rgb * glare_tex * 1.1;
            // Night sky detail: the moon's glow, drawn with the sun's disc and glare as in the
            // display-value path. Skipped on the dome when Physical Moon's `moon_atmo` aureole
            // is active so the two lunar halos do not stack.
            if sky.moon_atmo.w <= 0.0 {
                sky_rad += night_moon_part(in.instance_index, vec3(1.0), dir);
            }
            out.color = vec4(sky_rad, 1.0);
        } else if sky.params.w > 0.5 {
            let clear_day = day_vis * phys_weight;
            let shaped_a = smoothstep(0.22, 0.72, c.a);
            let cloud_alpha = mix(c.a, shaped_a, clear_day);
            let density_gain = mix(0.65, 2.30, shaped_a);
            let cloud_gain = mix(1.0, density_gain, clear_day) * mix(1.0, 1.55, day_vis * (1.0 - phys_weight));
            let silver = 1.0 + 0.50 * pow(max(dot(dir, sd), 0.0), 8.0) * day_vis;
            let glare_tex = sun_texel(glare_texture, sun_sampler, dir, sky.glare.w, vec3(0.0));
            let scaled_cloud = select(base_rgb, base_rgb * sky.params.x, sky.params.z > 0.5);
            var cloud_rad = scaled_cloud * (cloud_gain * silver) + sky.glow.rgb + sky.glare.rgb * glare_tex * 1.1;
            // Night sky detail: moonlight on the clouds, in their own colour (the blend weighs it
            // by the cloud's alpha), as in the display-value path.
            cloud_rad += night_moon_part(in.instance_index, pbr_input.material.base_color.rgb * sky.params.x, dir);
            out.color = vec4(cloud_rad, cloud_alpha);
        } else {
            out.color = c;
        }
        @if(PREMULTIPLY_ALPHA) out.color = premultiply_alpha(pbr_input.material.flags, out.color);
        return out;
    }
    var moon_aureole = vec3<f32>(0.0);
    if sky.params.w > 0.5 {
        // The sky is centred on the camera: the view ray is the fragment's direction.
        var add = sky.glare.rgb * sun_texel(glare_texture, sun_sampler, dir, sky.glare.w, vec3(0.0));
        if sky.params.w > 1.5 {
            add += sky.sun.rgb * sun_texel(sun_texture, sun_sampler, dir, sky.sun.w, sky.disc.xyz);
            moon_aureole = physical_moon_sky_aureole(dir, live_sun_dir(), 0.75);
        }
        // Night sky detail: the moon's glow on the dome (behind the clouds, skipped when
        // Physical Moon's `moon_atmo` aureole is active so halos don't double-stack), and
        // moonlight on the clouds (their colour; the blend weighs it by the texture's alpha).
        if sky.params.w <= 1.5 || sky.moon_atmo.w <= 0.0 {
            add += night_moon_part(in.instance_index, pbr_input.material.base_color.rgb * sky.params.x, dir);
        }
        c = vec4(c.rgb + add, c.a);
    }
    var out: FragmentOutput;
    let alpha_mode = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if alpha_mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        // Additive parts: map what is added (colour, × alpha when params.y is 1), not the colour.
        var a = c.rgb * select(1.0, c.a, sky.params.y > 0.5);
        // Night sky detail: the stars (the additive parts the light does not apply to) twinkle.
        a *= night_star_factor(in.instance_index, in.world_position.xyz, a);
        a *= physical_moon_star_mask(in.instance_index, dir);
        // Under HDR tonemappers (!is_tone_clipped), keep `to_tonemap_input` below its 0.9875
        // asymptote and carry excess star brightness linearly so high `star_strength` stays crisp.
        if !is_tone_clipped(sky.glow.w) {
            let base_star = min(a, vec3<f32>(0.90));
            let excess_star = max(a - base_star, vec3<f32>(0.0));
            out.color = vec4(to_tonemap_input(base_star, sky.glow.w) + excess_star * 3.5, 1.0);
        } else {
            out.color = vec4(to_tonemap_input(a, sky.glow.w), 1.0);
        }
    } else if sky.params.y > 0.5 {
        // Moon disc (masser_*.dds): authored with a bright background behind a faint DXT5
        // alpha halo intended for D3D9 sRGB blending (~alpha^2.2 in linear light). Convert
        // alpha to linear space so the noisy DXT5 halo disappears; under linear-HDR
        // tonemapping (`!is_tone_clipped(sky.glow.w)`: Tony McMapface, AgX, Blender Filmic)
        // emit direct HDR lunar radiance so optical Bloom produces a smooth phase-matched
        // halo without inverse-curve asymptote shifts.
        let a = clamp(c.a, 0.0, 1.0);
        let clipped = is_tone_clipped(sky.glow.w);
        let moon_exp = select(2.6, 2.2, clipped);
        let moon_gain = select(4.5, 1.5, clipped);
        let moon_alpha = select(0.0, pow(a, moon_exp), a > 1e-5);
        out.color = vec4(c.rgb * moon_gain, moon_alpha);
    } else {
        // Add Physical Moon's linear sky aureole after `to_tonemap_input` under HDR tonemappers
        // so bright twilight + high `physical_moon_sky_glow` never hit the inverse asymptote.
        if !is_tone_clipped(sky.glow.w) {
            out.color = vec4(to_tonemap_input(c.rgb, sky.glow.w) + moon_aureole, c.a);
        } else {
            out.color = vec4(to_tonemap_input(c.rgb + moon_aureole, sky.glow.w), c.a);
        }
    }
    @if(PREMULTIPLY_ALPHA) out.color = premultiply_alpha(pbr_input.material.flags, out.color);
    return out;
}
