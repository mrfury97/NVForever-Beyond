// Screen-Space Wetness & Puddles (Phase G3c; surface_buffer/wetness.rs).
// Clean-room procedural G-buffer wetness pass running right after `first_sample_resolve` and
// before `ssr_pbr_pass` / `surface_reflections`:
//   1. `wetness_compute`: reads View, depth, nvf_surface_0/1/2, reconstructs world position,
//      computes upward-facing puddle pools + shoreline wetness + animated concentric raindrop
//      ripples + porous dielectric darkening, and outputs:
//        @location(0) updated_surface_0: flattened/rippled world normal + wet roughness + mark
//        @location(1) wet_film:          (wet_mask, puddle_mask, ripple_spec, darken_factor)
//   2. `wetness_writeback`: copies `updated_surface_0` back into `nvf_surface_0.resolved` so
//      Universal PBR SSR, SSGI, and G-buffer debug views all see puddles, low wet roughness,
//      and animated rain ripples automatically.
//   3. `wetness_darken`: applies premultiplied porosity darkening + grazing sky/sun wet sheen
//      directly onto single-sample or MSAA HDR `ViewTarget` (or renders `WETNESS_DEBUG`).

import bevy_render::view::View;
import nvf_assets::surface_buffer::{
    nvf_surface_0, nvf_surface_albedo, nvf_surface_decode_flags, nvf_surface_decode_normal,
    nvf_surface_has_data, nvf_surface_mark, nvf_surface_metallic, FLAG_EMISSIVE, FLAG_EYE,
    FLAG_FIRST_PERSON, FLAG_FOLIAGE, FLAG_HAIR, FLAG_SKIN,
};
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;

struct Wetness {
    // x: global wetness (0..1), y: rain_rate (0..1.5), z: puddle_coverage (0..1), w: porosity (0..1).
    params: vec4<f32>,
    // x: puddle_roughness, y: water_height_bevy, z: waterline_height (0 = disabled), w: elapsed_secs.
    water: vec4<f32>,
    // xyz: sky/horizon tint for wet grazing sheen, w: 1.0 if outdoors, 0.0 if indoors.
    sky_color: vec4<f32>,
    // xyz: sun direction (world space), w: sun specular sheen scale.
    sun_dir: vec4<f32>,
}

struct WetSkylight {
    origin_span: vec4<f32>,
    y_range_strength: vec4<f32>,
    params: vec4<f32>,
    extra: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@if(MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var surface_1: texture_2d<f32>;
@group(0) @binding(4) var surface_2: texture_2d<f32>;
@group(0) @binding(5) var<uniform> wet: Wetness;
@group(0) @binding(6) var wet_src: texture_2d<f32>;
@group(0) @binding(7) var wet_film: texture_2d<f32>;
@group(0) @binding(8) var<uniform> skylight: WetSkylight;
@group(0) @binding(9) var skylight_map: texture_2d<f32>;
@group(0) @binding(10) var skylight_sampler: sampler;

fn rain_occlusion_at(wp: vec3<f32>, n: vec3<f32>) -> f32 {
    let rain_str = clamp(skylight.params.y, 0.0, 1.0);
    if skylight.params.w < 0.5 || rain_str <= 1e-4 {
        return 1.0;
    }
    let y_bias = select(n.y * 6.0, n.y * 8.0, n.y >= 0.0);
    let biased_p = wp + vec3<f32>(n.x * 10.0, y_bias, n.z * 10.0);
    let rel_xz = biased_p.xz - skylight.origin_span.xy;
    let uv = rel_xz * skylight.origin_span.z + vec2<f32>(0.5);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let box_fade = smoothstep(0.0, 0.08, edge_d);
    if box_fade <= 1e-4 {
        return 1.0;
    }
    let y_min = skylight.y_range_strength.x;
    let y_range = skylight.y_range_strength.y;
    let step_uv = 1.5 * skylight.extra.y;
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
        let h_norm = textureSampleLevel(skylight_map, skylight_sampler, s_uv, 0.0).r;
        if h_norm > 1e-5 {
            let clearance = (y_min + h_norm * y_range) - biased_p.y;
            dry += smoothstep(6.0, 28.0, clearance);
        }
    }
    let rain_vis = (1.0 - (dry * 0.2)) * smoothstep(-0.20, 0.15, n.y);
    return mix(1.0, rain_vis, rain_str * box_fade);
}

struct WetComputeOut {
    @location(0) updated_s0: vec4<f32>,
    @location(1) film: vec4<f32>,
}

struct WetDarkenOut {
    @location(0) colour: vec4<f32>,
    @if(MULTISAMPLED)
    @builtin(sample_mask) mask: u32,
}

fn depth_at(p: vec2<i32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2(0), dims - 1), 0);
}

fn is_world_depth(d: f32) -> bool {
    return d > 0.0 && d <= 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

fn world_pos_at(pixel: vec2<i32>, d: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + 0.5 - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;
    let ndc = vec2(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let view_h = view.view_from_clip * vec4(ndc, d, 1.0);
    let view_p = view_h.xyz / view_h.w;
    return (view.world_from_view * vec4(view_p, 1.0)).xyz;
}

// Fast deterministic 2D hash -> [0, 1).
fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2(1.0, 0.0));
    let c = hash21(i + vec2(0.0, 1.0));
    let d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Multi-octave world-space puddle height field (in Bevy XZ horizontal plane).
fn puddle_field(xz: vec2<f32>) -> f32 {
    let n0 = value_noise(xz * 0.0055); // ~180u broad puddles
    let n1 = value_noise(xz * 0.022 + vec2(17.3, -9.1)); // ~45u pockets
    let n2 = value_noise(xz * 0.078 + vec2(-4.7, 23.4)); // ~13u edges
    return n0 * 0.58 + n1 * 0.28 + n2 * 0.14;
}

// Procedural concentric expanding raindrop ripple slope (dx, dz) in world XZ.
fn rain_ripple_layer(xz: vec2<f32>, time: f32, cell_scale: f32, seed: vec2<f32>) -> vec2<f32> {
    let p = xz * cell_scale + seed;
    let cell = floor(p);
    let f = fract(p);
    let rnd = hash22(cell);
    let phase = fract(time * (0.75 + 0.45 * rnd.x) + rnd.y);
    let center = 0.20 + 0.60 * rnd;
    let diff = f - center;
    let dist = length(diff);
    let ring_r = phase * 0.44;
    let band = abs(dist - ring_r);
    let env = (1.0 - phase) * (1.0 - phase) * smoothstep(0.0, 0.05, phase);
    let ring = exp(-band * band * 260.0) * sin((dist - ring_r) * 38.0) * env;
    let dir = diff / max(dist, 1e-4);
    return dir * ring;
}

fn rain_ripples_slope(xz: vec2<f32>, time: f32) -> vec2<f32> {
    let r0 = rain_ripple_layer(xz, time, 0.045, vec2(0.0, 0.0));
    let r1 = rain_ripple_layer(xz, time * 1.13, 0.068, vec2(31.7, -14.2));
    return (r0 + r1 * 0.7) * 0.22;
}

@fragment
fn wetness_compute(@builtin(position) position: vec4<f32>) -> WetComputeOut {
    let pixel = vec2<i32>(position.xy);
    let t0 = textureLoad(surface_0, pixel, 0);
    var out: WetComputeOut;
    out.updated_s0 = t0;
    out.film = vec4(0.0, 0.0, 0.0, 1.0);

    let d = depth_at(pixel);
    if !is_world_depth(d) {
        return out;
    }
    let t1 = textureLoad(surface_1, pixel, 0);
    if !nvf_surface_has_data(t0, t1) {
        return out;
    }
    let flags = nvf_surface_decode_flags(t1);
    if (flags & (FLAG_FIRST_PERSON | FLAG_EMISSIVE | FLAG_SKIN | FLAG_HAIR | FLAG_EYE)) != 0u {
        return out;
    }

    let wp = world_pos_at(pixel, d);
    let cam_dist = distance(wp, view.world_position);
    let dist_fade = 1.0 - smoothstep(2600.0, 5200.0, cam_dist);
    if dist_fade <= 1e-4 {
        return out;
    }

    let n = nvf_surface_decode_normal(t0.rg);
    let old_rough = saturate(t0.b);
    let mark = nvf_surface_mark(t0);
    let t2 = textureLoad(surface_2, pixel, 0);
    let albedo = nvf_surface_albedo(t2);
    let metallic = nvf_surface_metallic(t2);
    let albedo_luma = dot(albedo, vec3(0.2126, 0.7152, 0.0722));
    let is_foliage = (flags & FLAG_FOLIAGE) != 0u;

    // 1. Rain wetness modulated by upward facing AND Phase S2 overhead roof/rain occlusion
    // (ground/porches under roofs and bridges stay dry during rain).
    let up = saturate(n.y);
    let rain_occ = rain_occlusion_at(wp, n);
    let rain_wet_base = wet.params.x * select(0.0, 1.0, wet.sky_color.w > 0.5) * rain_occ;
    let slope_wet = mix(0.28, 1.0, smoothstep(-0.05, 0.65, n.y));
    var local_wet = rain_wet_base * slope_wet;

    // 2. Wet shoreline band right above cell water height (works even in dry weather).
    // Never apply air-interface rain ripples or puddles below the water surface.
    var shore_wet = 0.0;
    if wet.water.z > 0.5 && wet.sky_color.w > 0.5 {
        let above_water = wp.y - wet.water.y;
        if above_water < -1.0 {
            return out;
        }
        if above_water <= wet.water.z {
            shore_wet = 1.0 - smoothstep(0.0, wet.water.z, max(above_water, 0.0));
            local_wet = max(local_wet, shore_wet);
        }
    }
    local_wet = saturate(local_wet * dist_fade);
    if local_wet <= 0.005 {
        return out;
    }

    // 3. Procedural world-space puddles on flat upward-facing non-foliage surfaces.
    var puddle = 0.0;
    if !is_foliage && wet.params.z > 0.01 {
        let flat_mask = smoothstep(0.84, 0.97, up);
        let field = puddle_field(wp.xz);
        // Slightly favor darker/low-albedo hollows so puddles settle naturally into terrain/asphalt.
        let relief_bias = (0.35 - clamp(albedo_luma, 0.0, 0.7)) * 0.14;
        let fill = saturate(local_wet * wet.params.z * 1.15);
        let threshold = 1.0 - fill;
        puddle = smoothstep(threshold - 0.09, threshold + 0.07, field + relief_bias) * flat_mask;
    }

    // 4. Normal modification: puddles flatten toward world +Y and receive animated rain ripples.
    var wet_n = n;
    var ripple_spec = 0.0;
    if puddle > 0.01 {
        var flat_n = vec3(0.0, 1.0, 0.0);
        let ripple_fade = (1.0 - smoothstep(450.0, 1400.0, cam_dist)) * rain_occ;
        if wet.params.y > 0.01 && ripple_fade > 0.01 {
            let slope = rain_ripples_slope(wp.xz, wet.water.w) * (wet.params.y * ripple_fade * puddle);
            flat_n = normalize(vec3(slope.x, 1.0, slope.y));
            ripple_spec = saturate(length(slope) * 4.5);
        }
        wet_n = normalize(mix(n, flat_n, puddle));
    }

    // 5. Roughness drop: damp surfaces smooth significantly; puddles become glossy mirrors feeding SSR.
    let damp_rough = old_rough * mix(1.0, 0.42, local_wet * (1.0 - 0.5 * metallic));
    let wet_rough = mix(damp_rough, min(damp_rough, wet.water.x), puddle);

    // 6. Porosity darkening on wet non-metals (water fills micro-pores, increasing internal absorption).
    let porosity = wet.params.w * (1.0 - metallic) * select(1.0, 0.45, is_foliage);
    let darken = 1.0 - saturate(porosity * 0.52 * max(local_wet, puddle * 1.15));

    out.updated_s0 = nvf_surface_0(wet_n, wet_rough, mark);
    out.film = vec4(local_wet, puddle, max(ripple_spec, shore_wet * 0.5), darken);
    return out;
}

@fragment
fn wetness_writeback(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    return textureLoad(wet_src, pixel, 0);
}

@if(MULTISAMPLED)
fn world_sample_mask(pixel: vec2<i32>) -> u32 {
    let count = min(textureNumSamples(depth), 32u);
    var mask = 0u;
    for (var s = 0u; s < count; s++) {
        if is_world_depth(textureLoad(depth, pixel, i32(s))) {
            mask |= 1u << s;
        }
    }
    return mask;
}

@fragment
fn wetness_darken(@builtin(position) position: vec4<f32>) -> WetDarkenOut {
    var out: WetDarkenOut;
    out.colour = vec4(0.0);
    @if(MULTISAMPLED) out.mask = 0xffffffffu;

    let pixel = vec2<i32>(position.xy);
    let film = textureLoad(wet_film, pixel, 0);
    let local_wet = film.r;
    let puddle = film.g;
    let ripple_or_shore = film.b;
    let darken = film.a;

    @if(WETNESS_DEBUG) {
        if local_wet <= 0.005 {
            out.colour = vec4(0.03, 0.03, 0.04, 1.0);
            return out;
        }
        let c_damp = vec3(0.08, 0.25, 0.65) * local_wet;
        let c_puddle = vec3(0.05, 0.90, 0.95) * puddle;
        let c_ripple = vec3(1.0, 0.95, 0.55) * (ripple_or_shore * puddle);
        out.colour = vec4(c_damp + c_puddle + c_ripple, 1.0);
        return out;
    }

    if local_wet <= 0.005 {
        discard;
    }

    // Subtle physical Fresnel sky/sun wet sheen so damp streets & puddles gleam naturally even
    // where SSR misses (or when SSR is off).
    let d = depth_at(pixel);
    var sheen = vec3(0.0);
    if is_world_depth(d) {
        let t0 = textureLoad(surface_0, pixel, 0);
        let n = nvf_surface_decode_normal(t0.rg);
        let wp = world_pos_at(pixel, d);
        let v = normalize(view.world_position - wp);
        let ndotv = clamp(dot(n, v), 0.0, 1.0);
        let fresnel = 0.02 + 0.98 * pow(1.0 - ndotv, 5.0);
        let up_vis = smoothstep(-0.1, 0.6, n.y);
        let gloss = mix(local_wet * 0.22, 0.85, puddle);
        sheen = wet.sky_color.rgb * (fresnel * up_vis * gloss * 0.45 * view.exposure);

        // Tight sun glint on puddles & rain ripples when sun is above the horizon.
        let sun_d = wet.sun_dir.xyz;
        if wet.sun_dir.w > 0.001 && sun_d.y > 0.02 {
            let h = normalize(v + sun_d);
            let ndoth = clamp(dot(n, h), 0.0, 1.0);
            let exp_pow = mix(36.0, 180.0, puddle);
            let spec = pow(ndoth, exp_pow) * (0.18 + 0.55 * puddle + 0.65 * ripple_or_shore * puddle);
            sheen += wet.sky_color.rgb * (spec * wet.sun_dir.w * view.exposure);
        }
    }

    // Premultiplied blend: `out = sheen + dst * darken` -> `alpha = 1 - darken`.
    let alpha = clamp(1.0 - darken, 0.0, 0.75);
    out.colour = vec4(min(sheen, vec3(8.0)), alpha);
    @if(MULTISAMPLED) out.mask = world_sample_mask(pixel);
    return out;
}
