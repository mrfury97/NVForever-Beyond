// Physical 32×16×32 camera-frustum Aerial Perspective LUT compute pass (physical_aerial.rs;
// Hillaire, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique", EGSR 2020,
// §5.5) [documented: cited paper]. Clean-room implementation for Physical lighting only.
//
// Each thread (x, y) in 32×16 marches front-to-back across 32 quadratic depth slices up to
// `params.x` (360,000 game units), sampling the packed 256×96 Hillaire transmittance +
// multi-scattering LUT from `atmo_luts.rs` with full Cornette-Shanks Mie forward scattering
// toward the sun, and writes `(inscatter_rgb, mean_transmittance)` to the 3D Rgba16Float LUT.
// Shared identically by world geometry (pbr_functions.wesl `apply_fog`) and volumetric clouds
// (medium_trace.wesl at transmittance-weighted `hit_distance`).

struct PhysicalAerialUniform {
    world_from_clip: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    // xyz: unit sun direction (Bevy world), w: weather clearness [0, 1].
    sun_dir: vec4<f32>,
    // x: max_distance (game units), y: km_per_unit (used for each step's optical length and
    // for the sampled altitude), z: phys_weight [0, 1], w: weather fog alpha.
    params: vec4<f32>,
    // rgb: weather fog linear colour, w: weather fog near (game units).
    weather_fog: vec4<f32>,
    // x: weather fog far (game units), y: weather fog power, z: camera_altitude_km, w: active (>0.5).
    weather_range: vec4<f32>,
    // x: overcast [0, 1], y: rain [0, 1], z: mist extinction (km^-1), w: mist scale height (km).
    mist: vec4<f32>,
    // x: a visual preset's sky brightness, y its sky saturation (both 1 unchanged); z the
    // twilight gate's lower edge for the half of the day (sky.rs `SkyState::twilight_gate_low`,
    // #8403); w unused.
    preset: vec4<f32>,
    // The air's description (physical_aerial.rs `PhysicalAerialUniform`, #6469). rgb: the clouds'
    // haze colour, w: the sunbeams' g (the cloud trace's, not read here).
    air_haze: vec4<f32>,
    // x: Mie scattering per km, y: Mie extinction per km, z: the Cornette-Shanks g, w: the share
    // of the direct sun the single scattering takes (physical_aerial/medium.rs `PhysicalAir`).
    air_mie: vec4<f32>,
    // The sunbeams below the cloud deck and their light (the cloud trace's, not read here).
    air_beam: vec4<f32>,
    air_sun: vec4<f32>,
    // The far air floor below: x 1 gathers the low air along a rising ray, 0 takes the end's
    // height alone (the floor before it, NVF_PLAY_DEBUG_LOW_AIR=0); y, z, w unused.
    air_floor: vec4<f32>,
}

@group(0) @binding(0) var<uniform> aerial: PhysicalAerialUniform;
@group(0) @binding(1) var atmo_lut_texture: texture_2d<f32>;
@group(0) @binding(2) var atmo_lut_sampler: sampler;
@group(0) @binding(3) var aerial_lut_out: texture_storage_3d<rgba16float, write>;

const LUT_X: u32 = 32u;
const LUT_Y: u32 = 16u;
const LUT_Z: u32 = 32u;

const ATMO_RE: f32 = 6360.0;
const ATMO_RA: f32 = 6460.0;
const ATMO_HR: f32 = 8.0;
const ATMO_HM: f32 = 1.25;
const ATMO_SUN_IRRADIANCE: f32 = 9.0;
const BETA_R: vec3<f32> = vec3<f32>(5.802e-3, 13.558e-3, 33.100e-3);
const BETA_O: vec3<f32> = vec3<f32>(0.650e-3, 1.881e-3, 0.085e-3);
const ATMO_LUT_W: f32 = 256.0;
const ATMO_TRANS_H: f32 = 64.0;
const ATMO_MS_N: f32 = 32.0;
const ATMO_LUT_H: f32 = 96.0;
const SKY_PI: f32 = 3.14159265;
// The share of the air's light handed to the dome's horizon colour at the twilight gate's
// peak: a look choice, the same as physical_aerial.rs `TWILIGHT_AIR_SHARE` [design].
const TWILIGHT_AIR_SHARE: f32 = 0.8;
// How much the light the air adds toward the dome's horizon colour (the twilight lean above
// and the far air floor below) is dimmed at the twilight gate's peak: with the sun at the
// horizon little sunlight scatters into the path, so far land stays a dark silhouette against
// the bright horizon, only somewhat lifted. A look choice to fit by picture [design; a CPU
// simulation of NVWastelandClear at 19:57 put a far range at value 0.67 with none, 0.47 at
// 0.7, 0.37 at 0.85, against a horizon of 0.80]. 0 by day (the gate is 0 there).
const TWILIGHT_AIR_DIM: f32 = 0.9;
// The far air floor (look choices to fit by picture; physical_aerial.rs test `far_air_hidden` is
// the same arithmetic): under clear air the air hides at least AIR_FLOOR_SHARE of what the
// weather's own fog curve (WTHR fog near, far and power) hides at that distance, from
// AIR_FLOOR_START game units (none) to AIR_FLOOR_FULL (all of the share, a smoothstep), and
// only in the low air: none of a stretch once the ray has risen AIR_FLOOR_RISE_END units above
// the eye, all of it below AIR_FLOOR_RISE_START (a smoothstep), what a rising ray crossed lower
// down kept (`gather_low_air`) [design].
const AIR_FLOOR_SHARE: f32 = 0.6;
const AIR_FLOOR_START: f32 = 30000.0;
const AIR_FLOOR_FULL: f32 = 80000.0;
const AIR_FLOOR_RISE_START: f32 = 8000.0;
const AIR_FLOOR_RISE_END: f32 = 20000.0;

fn ray_sphere_exit(r: f32, mu: f32, rad: f32) -> f32 {
    let disc = max(r * r * (mu * mu - 1.0) + rad * rad, 0.0);
    return max(-r * mu + sqrt(disc), 0.0);
}

fn atmo_sample_transmittance(r_in: f32, mu_s_in: f32) -> vec3<f32> {
    var earth_vis = 1.0;
    if mu_s_in < 0.0 {
        let min_r = r_in * sqrt(max(1.0 - mu_s_in * mu_s_in, 0.0));
        // The Earth's shadow band (km below and above the surface radius): a look choice, the
        // same as atmo_luts.rs `LIMB_SHADOW_*_KM` and sky.wesl [design].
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

@compute @workgroup_size(8, 8, 1)
fn aerial_lut_compute(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= LUT_X || gid.y >= LUT_Y {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(f32(LUT_X), f32(LUT_Y));
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let p_world = aerial.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let ray_dir = normalize(p_world.xyz / p_world.w);

    let s = normalize(aerial.sun_dir.xyz);
    let clearness = clamp(aerial.sun_dir.w, 0.0, 1.0);
    let d_max = max(aerial.params.x, 1.0);
    let km_per_unit = max(aerial.params.y, 1e-7);
    let phys_weight = clamp(aerial.params.z, 0.0, 1.0);
    let fog_alpha = clamp(aerial.params.w, 0.0, 1.0);
    let weather_fog_rgb = max(aerial.weather_fog.rgb, vec3<f32>(0.0));
    let fog_near = aerial.weather_fog.w;
    let fog_far = max(aerial.weather_range.x, fog_near + 1.0);
    let fog_power = max(aerial.weather_range.y, 0.01);
    let h0 = max(aerial.weather_range.z, 0.05);
    let overcast_amt = clamp(aerial.mist.x, 0.0, 1.0);
    let mist_density = max(aerial.mist.z, 0.0);
    let mist_scale_h = max(aerial.mist.w, 0.15);
    let aerial_strength = 1.0;

    let cos_t = clamp(dot(ray_dir, s), -1.0, 1.0);
    // The air's Mie terms, written by the CPU (physical_aerial/medium.rs `PhysicalAir::from_sky`,
    // #6469): scattering by the clearness between atmo_luts.rs `MIE_HAZY` and `MIE_CLEAR` (the
    // same ends as sky.wesl), extinction 1.11 times it, the asymmetry g lower under overcast, and
    // the share of the direct solar beam an overcast or storm deck leaves.
    let beta_m_s = aerial.air_mie.x;
    let beta_m_e = aerial.air_mie.y;
    let phase_r = (3.0 / (16.0 * SKY_PI)) * (1.0 + cos_t * cos_t);
    let g = aerial.air_mie.z;
    let hg_d = max(1.0 + g * g - 2.0 * g * cos_t, 0.025);
    let phase_m = (3.0 / (8.0 * SKY_PI)) * ((1.0 - g * g) * (1.0 + cos_t * cos_t)) / ((2.0 + g * g) * hg_d * sqrt(hg_d));
    let direct_vis = aerial.air_mie.w;
    let clear_air = phys_weight * (1.0 - overcast_amt);
    // The sun-elevation gate of sky.wesl's twilight glow (zero below a sun elevation sine of
    // `aerial.preset.z`, sky.rs `SkyState::twilight_gate_low`: -0.15, about -8.6 degrees, in
    // the evening, -0.11 in the morning and before #8403, so this gate is unchanged before
    // sunrise; the colour the air leans toward, `weather_fog_rgb`, is not: it takes the night
    // floor's blend and the dawn hold's glow; zero above 0.11; full from -0.01 to 0.015), times
    // clearness and (1 - overcast). Gates the air's lean toward the horizon colour below
    // [design].
    let twilight = smoothstep(aerial.preset.z, -0.01, s.y) * (1.0 - smoothstep(0.015, 0.11, s.y)) * clearness * (1.0 - overcast_amt);
    // A look choice, not physics [design]: only with a short authored weather fog (far under
    // 45,000 units fully, none from 110,000) does the weather fog's own cutoff still darken
    // far geometry below the physical transmittance (`base_t`, 0.85 of phys_weight as it was
    // for every fog before); with long fog the physical transmittance is kept as it is.
    let short_fog = 1.0 - smoothstep(45000.0, 110000.0, fog_far);
    let cutoff_keep = mix(1.0, 0.85, short_fog);

    let r0 = ATMO_RE + h0;
    var accum = vec3<f32>(0.0);
    var trans_v = vec3<f32>(1.0);
    var mist_od = 0.0;
    var prev_d = 0.0;
    // The far air floor gathered along a rising ray (below): the level reached so far and the
    // share of it the ray has crossed in the low air.
    let gather_low_air = aerial.air_floor.x > 0.5 && ray_dir.y > 0.0;
    var prev_level = 0.0;
    var gathered = 0.0;

    for (var z: u32 = 0u; z < LUT_Z; z++) {
        let w_end = (f32(z) + 0.5) / f32(LUT_Z);
        let cur_d = d_max * w_end * w_end;
        let seg_d = max(cur_d - prev_d, 0.0);

        // Two sub-steps per slice for smooth integration near the horizon.
        for (var sub: u32 = 0u; sub < 2u; sub++) {
            let sub_d0 = prev_d + seg_d * (f32(sub) * 0.5);
            let sub_d1 = prev_d + seg_d * (f32(sub + 1u) * 0.5);
            let mid_d = 0.5 * (sub_d0 + sub_d1);
            // A look choice, not physical [design]: under clear air (`clear_air`) each step's
            // optical depth is scaled down near the camera, to 14% up to 3,500 units, rising
            // (smoothstep) to the full amount at 34,000 units, so the near and middle ground
            // stays crisp; extinction and in-scatter both shrink with it. The sampled position
            // (`mid_km`) and the mist's optical depth use the unscaled step.
            let near_clarity = mix(1.0, 0.14 + 0.86 * smoothstep(3500.0, 34000.0, mid_d), clear_air);
            let dt_km = (sub_d1 - sub_d0) * km_per_unit * near_clarity;
            let mid_km = mid_d * km_per_unit;

            let p = vec3<f32>(ray_dir.x * mid_km, r0 + ray_dir.y * mid_km, ray_dir.z * mid_km);
            let r = max(length(p), ATMO_RE);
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
            let step_t = exp(-ext * dt_km);

            let single = t_sun * (scat_r * phase_r + scat_m * phase_m) * direct_vis;
            let multi = (scat_r + scat_m) * psi_ms;
            let s_tot = single + multi;
            let integ = (s_tot - s_tot * step_t) / max(ext, vec3<f32>(1e-6));
            accum += trans_v * integ;
            trans_v *= step_t;

            // Height-stratified overcast/rain horizon mist optical depth (0 on clear skies).
            let rho_mist = exp(-max(h - h0, 0.0) / mist_scale_h);
            mist_od += mist_density * rho_mist * ((sub_d1 - sub_d0) * km_per_unit);
        }
        prev_d = cur_d;

        var phys_l = accum * ATMO_SUN_IRRADIANCE;
        var phys_t = clamp(dot(trans_v, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
        // At twilight the air's light leans toward the horizon colour the dome shows
        // (`weather_fog_rgb`, sky.rs `physical_horizon_color`: the physical sky 4 degrees up
        // across the sun plus its twilight glow in the weather's colour), as a thick slab of
        // that air would show it: (1 - mean transmittance) times that colour, by `twilight`
        // above times TWILIGHT_AIR_SHARE. A look choice, not part of the scattering integral; it
        // replaces a fixed violet added to the air, so far ridges at dusk fade into the sky's
        // own horizon colour [design].
        // Both that lean and the far air floor's added light are dimmed by `dusk_light`
        // (TWILIGHT_AIR_DIM at the gate's peak, nothing by day).
        let dusk_light = 1.0 - TWILIGHT_AIR_DIM * twilight;
        let air_rgb = weather_fog_rgb * dusk_light;
        phys_l = mix(phys_l, air_rgb * (1.0 - phys_t), twilight * TWILIGHT_AIR_SHARE);
        // The far air floor (constants above): the clear air near the camera stays as thin as
        // the scattering integral and `near_clarity` make it, but far land is hidden at least
        // as the weather's own fog distance says, the added part in the dome's horizon colour,
        // so far ranges fade into the horizon.
        let floor_fog_t = clamp((cur_d * aerial_strength - fog_near) / max(fog_far - fog_near, 1.0), 0.0, 1.0);
        let rise = max(ray_dir.y, 0.0) * cur_d;
        let low_air = 1.0 - smoothstep(AIR_FLOOR_RISE_START, AIR_FLOOR_RISE_END, rise);
        let floor_level = select(0.0, pow(floor_fog_t, fog_power), floor_fog_t > 0.0) * fog_alpha * AIR_FLOOR_SHARE
            * smoothstep(AIR_FLOOR_START, AIR_FLOOR_FULL, cur_d);
        var floor_t = 1.0 - floor_level * low_air * clear_air;
        // A rising ray keeps the low air it has crossed [design, #6469]: by the end's height
        // alone (above), a sightline whose end climbs out of the low air (a low cloud over a
        // ridge) lost its whole floor. Here only the increase of the level across this slice is
        // weighted by the low air at the slice's middle and added to what the ray gathered
        // before, held at the level: it never falls back as the ray climbs, and is never less
        // than the end's floor. Level and falling rays, and `air_floor.x` 0, keep the line above.
        if gather_low_air {
            let mid_rise = ray_dir.y * (cur_d - 0.5 * seg_d);
            let crossed = 1.0 - smoothstep(AIR_FLOOR_RISE_START, AIR_FLOOR_RISE_END, mid_rise);
            gathered += max(floor_level - prev_level, 0.0) * crossed;
            prev_level = floor_level;
            floor_t = 1.0 - min(gathered, floor_level) * clear_air;
        }
        // The added part takes the dome's horizon colour (`air_rgb`: `weather_fog_rgb`, dimmed
        // at twilight), not the thin air's own in-scatter scaled up: over a short path that is
        // a saturated blue, and scaled to the floor it drew far ranges brighter and bluer than
        // the horizon they should fade into [design: judged in NVForever's own frame,
        // Goodsprings toward New Vegas at 17:00, 2026-12-04].
        if floor_t < phys_t {
            phys_l += air_rgb * (phys_t - floor_t);
            phys_t = floor_t;
        }

        // Weather fog curve for smooth harmonization on hazy/overcast/stormy weathers.
        let fog_t = clamp((cur_d - fog_near) / max(fog_far - fog_near, 1.0), 0.0, 1.0);
        let fog_share = select(0.0, pow(fog_t, fog_power), fog_t > 0.0) * fog_alpha;
        let w_t = clamp(1.0 - fog_share, 0.0, 1.0);
        let w_l = weather_fog_rgb * fog_share;

        // Blend physical atmospheric transport with weather fog by clearness-derived phys_weight;
        // preserve short-range authored fog cutoffs while keeping clear long-range skies pure.
        let blended_t = mix(w_t, phys_t, phys_weight);
        let base_t = min(blended_t, mix(w_t, 1.0, phys_weight * cutoff_keep));
        let extra_ext = max(blended_t - base_t, 0.0);
        let base_l = mix(w_l, phys_l, phys_weight) + weather_fog_rgb * extra_ext;

        // Layer overcast/rain horizon mist cleanly on top (identity when mist_density == 0).
        let mist_t = exp(-mist_od);
        let out_t = base_t * mist_t;
        var out_l = base_l * mist_t + weather_fog_rgb * (1.0 - mist_t);
        // A visual preset's sky brightness and saturation on the air's light, as sky.rs grades
        // the fog colour this replaces (`apply_sky_color_preset`); neutral values skip it.
        if aerial.preset.x != 1.0 || aerial.preset.y != 1.0 {
            let luma = dot(out_l, vec3<f32>(0.2126, 0.7152, 0.0722));
            out_l = max(vec3<f32>(luma) + (out_l - vec3<f32>(luma)) * aerial.preset.y, vec3<f32>(0.0)) * aerial.preset.x;
        }

        textureStore(aerial_lut_out, vec3<i32>(i32(gid.x), i32(gid.y), i32(z)), vec4<f32>(max(out_l, vec3<f32>(0.0)), out_t));
    }
}
