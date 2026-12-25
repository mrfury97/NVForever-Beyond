// Universal PBR Screen-Space Reflections (Phase G3b; surface_buffer/ssr_pbr.rs).
// Clean-room implementation reading all three G-buffer targets (nvf_surface_0/1/2),
// reverse-Z depth prepass, and an 8-mip odd-aware opaque HDR pyramid.
//
// Works on vanilla FNV surfaces without requiring an authored reflection cube:
//   - Early-outs on sky, first-person shapes, emissive/skin/hair, matte pixels above
//     `max_roughness`, and (when authored `reflect.rs` is active) cube-marked pixels.
//   - Evaluates Karis analytic split-sum EnvBRDF from `albedo`, `metallic`, `roughness`, `NdotV`.
//   - Exponential view-space ray march + 4 binary refinement steps + 4-corner depth leak guard
//     for cone-width mip selection.
//   - Premultiplied energy-conserving composite (`One` / `OneMinusSrcAlpha`) directly onto
//     single-sample or MSAA HDR `ViewTarget`.

import bevy_render::view::View;
import nvf_assets::surface_buffer::{
    nvf_surface_albedo, nvf_surface_decode_flags, nvf_surface_decode_normal, nvf_surface_has_data,
    nvf_surface_mark, nvf_surface_metallic, FLAG_EMISSIVE, FLAG_FIRST_PERSON, FLAG_FOLIAGE,
    FLAG_HAIR, FLAG_SKIN, MARK_NONE,
};
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;

struct SsrPbr {
    // x: strength, y: max_roughness (fade end), z: thickness_scale, w: edge_fade (UV margin).
    params: vec4<f32>,
    // x: fade_start roughness, y: physical_pbr (1/0), z: frame_phase (0..1), w: skip_marked (1/0).
    extra: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@if(MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var surface_1: texture_2d<f32>;
@group(0) @binding(4) var surface_2: texture_2d<f32>;
@group(0) @binding(5) var opaque: texture_2d<f32>;
@group(0) @binding(6) var opaque_sampler: sampler;
@group(0) @binding(7) var<uniform> ssr: SsrPbr;
@if(MULTISAMPLED) @group(0) @binding(8) var surface_0_samples: texture_multisampled_2d<f32>;

struct Output {
    @location(0) colour: vec4<f32>,
    @if(MULTISAMPLED)
    @builtin(sample_mask) mask: u32,
}

const STEPS: i32 = 28;
const FIRST_STEP: f32 = 8.0;
const GROWTH: f32 = 1.2;
const REFINE_STEPS: i32 = 4;
const THICKNESS_UNITS: f32 = 16.0;
const FACING_START: f32 = 0.15;
const FACING_END: f32 = 0.55;
const MARCH_FADE_START: f32 = 0.65;
const GAP_FADE_START: f32 = 0.50;
const LEAK_TOLERANCE: f32 = 0.05;
const PROBE_SCALE: f32 = 1.5;
const GUARD_STEPS: i32 = 7;
const ABOVE_FADE: f32 = 0.04;
const SAME_SURFACE_COS: f32 = 0.85;
const MAX_HALF_HDR: f32 = 32.0;

struct Hit {
    uv: vec2<f32>,
    t: f32,
    z: f32,
    trust: f32,
}

fn depth_at(p: vec2<i32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2(0), dims - 1), 0);
}

fn is_world_depth(d: f32) -> bool {
    return d > 0.0 && d <= 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

fn project(p: vec3<f32>) -> vec2<f32> {
    let clip = view.clip_from_view * vec4(p, 1.0);
    let ndc = clip.xy / clip.w;
    return vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn pixel_of(uv: vec2<f32>) -> vec2<i32> {
    let size = view.main_pass_viewport.zw;
    return vec2<i32>(view.main_pass_viewport.xy + clamp(uv * size, vec2(0.0), size - 1.0));
}

fn standard_location(count: u32, s: u32) -> vec2<f32> {
    var two = array<vec2<f32>, 2>(vec2(0.75, 0.75), vec2(0.25, 0.25));
    var four = array<vec2<f32>, 4>(vec2(0.375, 0.125), vec2(0.875, 0.375), vec2(0.125, 0.625), vec2(0.625, 0.875));
    var eight = array<vec2<f32>, 8>(
        vec2(0.5625, 0.3125), vec2(0.4375, 0.6875), vec2(0.8125, 0.5625), vec2(0.3125, 0.1875),
        vec2(0.1875, 0.8125), vec2(0.0625, 0.4375), vec2(0.6875, 0.9375), vec2(0.9375, 0.0625),
    );
    if count == 2u { return two[min(s, 1u)]; }
    if count == 4u { return four[min(s, 3u)]; }
    if count == 8u { return eight[min(s, 7u)]; }
    return vec2(0.5);
}

fn sample_0_offset() -> vec2<f32> {
    var offset = vec2(0.0);
    @if(MULTISAMPLED) offset = standard_location(textureNumSamples(depth), 0u) - 0.5;
    return offset;
}

fn point_at(xy: vec2<f32>, d: f32) -> vec3<f32> {
    let uv = (xy - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;
    let ndc = vec2(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let h = view.view_from_clip * vec4(ndc, d, 1.0);
    return h.xyz / h.w;
}

fn position_at(p: vec2<i32>, d: f32) -> vec3<f32> {
    return point_at(vec2<f32>(p) + 0.5 + sample_0_offset(), d);
}

fn on_plane(q: vec3<f32>, o: vec3<f32>, n: vec3<f32>) -> bool {
    return abs(dot(q - o, n)) <= 0.6 + 0.0025 * (-o.z) + 0.025 * distance(q, o);
}

// Karis analytic split-sum GGX environment BRDF approximation: returns integrated specular
// reflectance for a surface with base reflectance `f0`, perceptual roughness `r`, and `NdotV`.
fn env_brdf_approx(f0: vec3<f32>, perceptual_roughness: f32, ndotv: f32) -> vec3<f32> {
    let c0 = vec4(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4(1.0, 0.0425, 1.04, -0.04);
    let r = perceptual_roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndotv)) * r.x + r.y;
    let ab = vec2(-1.04, 1.04) * a004 + r.zw;
    let f90 = saturate(50.0 * max(f0.r, max(f0.g, f0.b)));
    return max(f0 * ab.x + vec3(f90 * ab.y), vec3(0.0));
}

// Interleaved gradient noise (Jimenez 2014) for clean per-pixel march phase jitter.
fn ign(pixel: vec2<i32>, phase: f32) -> f32 {
    let p = vec2<f32>(pixel) + vec2(phase * 5.588238, phase * 11.176476);
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}

fn safe_hdr(c: vec3<f32>) -> vec3<f32> {
    let finite = select(vec3(0.0), min(c, vec3(65504.0)), c >= vec3(0.0));
    let l = dot(finite, vec3(0.2126, 0.7152, 0.0722));
    // Softly roll off extreme sun/sparkle fireflies without shifting color hue.
    let scale = select(1.0, MAX_HALF_HDR / max(l, 1e-4), l > MAX_HALF_HDR);
    return finite * scale;
}

fn march(o: vec3<f32>, r: vec3<f32>, n_plane: vec3<f32>, jitter: f32) -> Hit {
    var miss: Hit;
    miss.trust = 0.0;
    if r.z > FACING_END {
        return miss;
    }
    let thick_mult = max(ssr.params.z, 0.25);
    var t_prev = 0.0;
    var step_len = FIRST_STEP;
    var t = step_len * (0.25 + 0.75 * jitter);
    var in_front = true;

    for (var i = 0; i < STEPS; i++) {
        let p = o + r * t;
        if p.z >= -0.5 {
            break;
        }
        let uv = project(p);
        if any(uv <= vec2(0.0)) || any(uv >= vec2(1.0)) {
            break;
        }
        let q = pixel_of(uv);
        let d = depth_at(q);
        if is_world_depth(d) {
            let s = position_at(q, d);
            let gap = (-p.z) - (-s.z);
            let thick = thick_mult * step_len + THICKNESS_UNITS;
            if gap > 0.0 {
                if in_front && gap < thick && !on_plane(s, o, n_plane) {
                    // Binary refinement between t_prev (in front) and t (behind).
                    var lo = t_prev;
                    var hi = t;
                    var hit_uv = uv;
                    var hit_z = -s.z;
                    var hit_gap = gap;
                    for (var k = 0; k < REFINE_STEPS; k++) {
                        let mid = 0.5 * (lo + hi);
                        let pm = o + r * mid;
                        let uvm = project(pm);
                        if any(uvm <= vec2(0.0)) || any(uvm >= vec2(1.0)) {
                            hi = mid;
                            continue;
                        }
                        let qm = pixel_of(uvm);
                        let dm = depth_at(qm);
                        if is_world_depth(dm) {
                            let sm = position_at(qm, dm);
                            let gm = (-pm.z) - (-sm.z);
                            if gm > 0.0 && gm < thick && !on_plane(sm, o, n_plane) {
                                hi = mid;
                                hit_uv = uvm;
                                hit_z = -sm.z;
                                hit_gap = gm;
                            } else {
                                lo = mid;
                            }
                        } else {
                            lo = mid;
                        }
                    }
                    let edge_m = max(ssr.params.w, 0.01);
                    let edge_d = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
                    let edge_fade = smoothstep(0.0, edge_m, edge_d);
                    let face_fade = 1.0 - smoothstep(FACING_START, FACING_END, r.z);
                    let march_fade = 1.0 - smoothstep(MARCH_FADE_START, 1.0, f32(i) / f32(STEPS));
                    let gap_fade = 1.0 - smoothstep(GAP_FADE_START, 1.0, hit_gap / max(thick, 1.0));
                    var out: Hit;
                    out.uv = hit_uv;
                    out.t = hi;
                    out.z = hit_z;
                    out.trust = edge_fade * face_fade * march_fade * gap_fade;
                    return out;
                }
                if gap >= thick {
                    in_front = false;
                }
            } else {
                in_front = true;
            }
        } else {
            in_front = true;
        }
        t_prev = t;
        step_len *= GROWTH;
        t += step_len;
    }
    return miss;
}

fn level_clear(uv: vec2<f32>, hit_z: f32, level: f32) -> bool {
    let size = view.main_pass_viewport.zw;
    let reach = PROBE_SCALE * exp2(level);
    let step_uv = reach / max(size, vec2(1.0));
    var offsets = array<vec2<f32>, 4>(
        vec2(-step_uv.x, -step_uv.y),
        vec2(step_uv.x, -step_uv.y),
        vec2(-step_uv.x, step_uv.y),
        vec2(step_uv.x, step_uv.y),
    );
    for (var i = 0; i < 4; i++) {
        let cuv = uv + offsets[i];
        if any(cuv <= vec2(0.0)) || any(cuv >= vec2(1.0)) {
            return false;
        }
        let d = depth_at(pixel_of(cuv));
        if !is_world_depth(d) {
            return false;
        }
        let cz = -position_at(pixel_of(cuv), d).z;
        if abs(cz - hit_z) > LEAK_TOLERANCE * hit_z + 2.0 {
            return false;
        }
    }
    return true;
}

fn hit_level(hit: Hit, roughness: f32) -> f32 {
    let max_mip = f32(max(textureNumLevels(opaque), 1u) - 1u);
    let focal_px = view.clip_from_view[1][1] * 0.5 * view.main_pass_viewport.w;
    let cone_px = 2.0 * hit.t * roughness * focal_px / max(hit.z, 1e-3);
    let wanted = clamp(log2(max(cone_px, 1.0)), 0.0, max_mip);
    var safe = 0.0;
    for (var i = 1; i <= GUARD_STEPS; i++) {
        let lvl = f32(i);
        if lvl > wanted {
            return wanted;
        }
        if !level_clear(hit.uv, hit.z, lvl) {
            return safe;
        }
        safe = lvl;
    }
    return min(wanted, safe);
}

fn sample_opaque(uv: vec2<f32>, level: f32) -> vec3<f32> {
    // On single-sample views `opaque` covers `main_pass_viewport` directly; on MSAA views
    // `opaque` covers the whole main texture (`textureDimensions(opaque)`).
    var sample_uv = uv;
    @if(MULTISAMPLED) {
        let tex_sz = max(vec2<f32>(textureDimensions(opaque)), vec2(1.0));
        sample_uv = (view.main_pass_viewport.xy + uv * view.main_pass_viewport.zw) / tex_sz;
    }
    return safe_hdr(textureSampleLevel(opaque, opaque_sampler, sample_uv, level).rgb);
}

@if(MULTISAMPLED)
fn same_surface_mask(pixel: vec2<i32>, o: vec3<f32>, n_plane: vec3<f32>) -> u32 {
    let count = min(textureNumSamples(depth), 32u);
    // Compare against sample 0's pre-wetness normal from `surface_0_samples` so puddles
    // flattened by `wetness_pass` in `surface_0` still cover all matching MSAA subsamples.
    let n_orig0 = nvf_surface_decode_normal(textureLoad(surface_0_samples, pixel, 0).rg);
    var mask = 1u;
    for (var s = 1u; s < count; s++) {
        let t = textureLoad(surface_0_samples, pixel, i32(s));
        let ds = textureLoad(depth, pixel, i32(s));
        if is_world_depth(ds)
            && dot(nvf_surface_decode_normal(t.rg), n_orig0) >= SAME_SURFACE_COS
            && on_plane(point_at(vec2<f32>(pixel) + standard_location(count, s), ds), o, n_plane)
        {
            mask |= 1u << s;
        }
    }
    return mask;
}

@fragment
fn trace_pbr(@builtin(position) position: vec4<f32>) -> Output {
    var out: Output;
    out.colour = vec4(0.0);
    @if(MULTISAMPLED) out.mask = 0u;

    let pixel = vec2<i32>(position.xy);
    let d = depth_at(pixel);
    if !is_world_depth(d) {
        @if(!SSR_DEBUG) discard;
        out.colour = vec4(0.02, 0.02, 0.04, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let t0 = textureLoad(surface_0, pixel, 0);
    let t1 = textureLoad(surface_1, pixel, 0);
    if !nvf_surface_has_data(t0, t1) {
        @if(!SSR_DEBUG) discard;
        out.colour = vec4(0.05, 0.0, 0.05, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let flags = nvf_surface_decode_flags(t1);
    let mark = nvf_surface_mark(t0);
    let skip_marked = ssr.extra.w > 0.5 && mark != MARK_NONE;
    let excluded = (flags & (FLAG_FIRST_PERSON | FLAG_EMISSIVE | FLAG_SKIN | FLAG_HAIR)) != 0u;
    let perceptual_roughness = saturate(t0.b);
    let max_roughness = ssr.params.y;

    if excluded || skip_marked || perceptual_roughness >= max_roughness {
        @if(!SSR_DEBUG) discard;
        out.colour = vec4(0.04, 0.04, 0.04, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let t2 = textureLoad(surface_2, pixel, 0);
    let albedo = nvf_surface_albedo(t2);
    let metallic = nvf_surface_metallic(t2);
    let n_world = nvf_surface_decode_normal(t0.rg);
    let n_view_raw = (view.view_from_world * vec4(n_world, 0.0)).xyz;
    let n_len2 = dot(n_view_raw, n_view_raw);
    let n_view = select(vec3(0.0, 0.0, 1.0), n_view_raw * inverseSqrt(n_len2), n_len2 > 1e-10);

    let o = position_at(pixel, d);
    let v_view = normalize(-o);
    let ndotv = clamp(dot(n_view, v_view), 1e-3, 1.0);
    let r_view = reflect(-v_view, n_view);
    if dot(r_view, n_view) <= 0.0 {
        @if(!SSR_DEBUG) discard;
        out.colour = vec4(0.08, 0.04, 0.02, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let r_floor = select(0.089, 0.045, ssr.extra.y > 0.5);
    let r_clamped = clamp(perceptual_roughness, r_floor, 1.0);
    let roughness = r_clamped * r_clamped;

    let f0 = mix(vec3(0.04), albedo, metallic);
    let spec_brdf = env_brdf_approx(f0, perceptual_roughness, ndotv);
    let foliage_atten = select(1.0, 0.35, (flags & FLAG_FOLIAGE) != 0u);
    let rough_fade = 1.0 - smoothstep(ssr.extra.x, max_roughness, perceptual_roughness);
    let weight = spec_brdf * (rough_fade * foliage_atten * ssr.params.x);
    let max_w = max(weight.r, max(weight.g, weight.b));
    if max_w < 0.004 {
        @if(!SSR_DEBUG) discard;
        out.colour = vec4(0.05, 0.05, 0.08, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let jitter = ign(pixel, ssr.extra.z);
    let hit = march(o, r_view, n_view, jitter);
    if hit.trust <= 1e-4 {
        @if(!SSR_DEBUG) discard;
        // Debug view: muted blue = traced glossy surface that missed.
        out.colour = vec4(0.06, 0.14, 0.28, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let level = hit_level(hit, roughness);
    let hit_col = sample_opaque(hit.uv, level);
    let above_fade = smoothstep(0.0, ABOVE_FADE, dot(r_view, n_view));
    let trust = saturate(hit.trust * above_fade);

    @if(SSR_DEBUG) {
        // Debug view: show reflected radiance weighted by hit trust directly.
        out.colour = vec4(hit_col * trust, 1.0);
        @if(MULTISAMPLED) out.mask = 0xffffffffu;
        return out;
    }

    let refl = safe_hdr(hit_col * weight * trust);
    // Premultiplied energy-conserving composite: attenuate existing diffuse/ambient specular
    // beneath strong mirror/puddle/metal reflections while adding the traced radiance.
    let replace_alpha = clamp(trust * max_w * 0.65, 0.0, 0.85);
    out.colour = vec4(refl, replace_alpha);
    @if(MULTISAMPLED) out.mask = same_surface_mask(pixel, o, n_view);
    return out;
}
