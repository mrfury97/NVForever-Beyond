// G-Buffer Burley Normalized Diffusion Screen-Space Skin SSS (Phase G4a).
//
// Two-pass screen-space subsurface scattering driven by the 3-target G-buffer (`nvf_surface_0/1/2`):
//   1. `skin_sss_prep` (!BLUR_PASS): extracts skin pixels (`FLAG_SKIN`), separates specular
//      (using exact `nvf_skin_spec_buf` when available or dichromatic roughness-guided separation
//      on MSAA / non-split views), computes perceptual sRGB dark-texel participation (preserving
//      eyelashes, stubble, and brows), and stores Jimenez pre/post-scatter diffuse radiance +
//      linear view depth into an `Rgba16Float` prep target.
//   2. `skin_sss_blur` (BLUR_PASS): gathers a 24-tap Christensen & Burley (2015) normalized
//      diffusion importance-sampled golden-angle spiral disc with depth + G-buffer normal bilateral
//      weights, participation-weighted energy-conserving normalization, and exact per-sample
//      `FLAG_SKIN` MSAA `@builtin(sample_mask)` coverage.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import bevy_render::view::View;
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;
import nvf_assets::surface_buffer::{
    FLAG_EMISSIVE,
    FLAG_EYE,
    FLAG_FIRST_PERSON,
    FLAG_HAIR,
    FLAG_SKIN,
    FLAG_VALID,
    nvf_surface_albedo,
    nvf_surface_decode_flags,
    nvf_surface_decode_normal,
};

const TAPS: u32 = 24u;
const GOLDEN_ANGLE: f32 = 2.39996323;
const TAU: f32 = 6.283185307;

struct SkinSssUniform {
    // (origin_x, origin_y, end_x, end_y) in texels
    rect: vec4<f32>,
    // x: focal_px, y: d_r_world (game units), z: max_radius_px, w: strength
    params0: vec4<f32>,
    // x: albedo_detail, y: depth_follow, z: normal_follow, w: spec_protect
    params1: vec4<f32>,
    // x: frame_angle (rad), y: has_spec_buf (0 or 1), z: sample_count, w: near_plane
    params2: vec4<f32>,
    // x: r_i / d_r, yzw: R_rgb(r_i) / R_r(r_i)
    taps: array<vec4<f32>, 24>,
}

@group(0) @binding(0) var<uniform> view: View;
@if(!MULTISAMPLED)
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@if(MULTISAMPLED)
@group(0) @binding(1) var depth_ms: texture_depth_multisampled_2d;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var surface_1: texture_2d<f32>;
@group(0) @binding(4) var surface_2: texture_2d<f32>;
@group(0) @binding(5) var scene_tex: texture_2d<f32>;
@group(0) @binding(6) var spec_tex: texture_2d<f32>;
@group(0) @binding(7) var<uniform> sss: SkinSssUniform;
@if(BLUR_PASS)
@group(0) @binding(8) var prep_tex: texture_2d<f32>;
@if(BLUR_PASS && MULTISAMPLED)
@group(0) @binding(9) var surface_1_samples: texture_multisampled_2d<f32>;

fn inside_rect(px: vec2<i32>) -> vec2<i32> {
    return clamp(px, vec2<i32>(sss.rect.xy), vec2<i32>(sss.rect.zw) - vec2(1));
}

fn load_raw_depth(px: vec2<i32>) -> f32 {
    @if(!MULTISAMPLED) {
        return textureLoad(depth_tex, px, 0);
    }
    @if(MULTISAMPLED) {
        return textureLoad(depth_ms, px, 0);
    }
}

fn is_world_depth(raw_d: f32) -> bool {
    return raw_d > 0.0 && raw_d <= 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

fn linear_view_z(raw_d: f32) -> f32 {
    return sss.params2.w / max(raw_d, 1e-12);
}

fn is_skin_flags(flags: u32) -> bool {
    let required = FLAG_VALID | FLAG_SKIN;
    let excluded = FLAG_EYE | FLAG_HAIR | FLAG_FIRST_PERSON | FLAG_EMISSIVE;
    return (flags & required) == required && (flags & excluded) == 0u;
}

// Perceptual sRGB dark-texel participation: drops dark lashes, stubble, and eye rims smoothly
// out of subsurface scatter so dark facial details stay crisp without haloing cheeks.
fn skin_participation(albedo: vec3<f32>) -> f32 {
    let srgb_a = pow(max(albedo, vec3(0.0)), vec3(1.0 / 2.2));
    let lum = dot(srgb_a, vec3(0.2126, 0.7152, 0.0722));
    return smoothstep(0.015, 0.06, lum);
}

// Sanitize NaN/Inf HDR values before scattering so corrupted pixels never smear across a disc.
fn safe_hdr(v: vec3<f32>) -> vec3<f32> {
    return select(vec3(0.0), min(v, vec3(65504.0)), v >= vec3(0.0));
}

// Jimenez et al. (2015) pre/post-scatter albedo split preserving sharp pore/lip/mole texture.
// Floor at 0.015 (matching legacy sss.wesl) to prevent saturated dark-skin division fireflies.
fn skin_albedo_factor(albedo: vec3<f32>) -> vec3<f32> {
    return pow(max(albedo, vec3(0.015)), vec3(sss.params1.x));
}

// Specular separator: uses exact `nvf_skin_spec_buf` when available (single-sample NVF_SKIN_SPLIT),
// and also runs a bounded Shafer dichromatic + roughness-guided specular protector on the residual
// (protecting both MSAA/vanilla highlights and deferred flashlight GGX specular on skin).
fn separate_specular(px: vec2<i32>, raw_rgb: vec3<f32>, albedo: vec3<f32>, roughness: f32) -> vec3<f32> {
    var base_spec = vec3(0.0);
    if sss.params2.y > 0.5 {
        base_spec = min(safe_hdr(textureLoad(spec_tex, px, 0).rgb), raw_rgb);
    }
    let residual = max(raw_rgb - base_spec, vec3(0.0));
    let protect = sss.params1.w;
    if protect <= 1e-4 {
        return base_spec;
    }
    let min_c = min(residual.r, min(residual.g, residual.b));
    let rb_diff = albedo.r - albedo.b;
    let chroma_gate = smoothstep(0.06, 0.18, rb_diff);
    let gloss_gate = smoothstep(0.80, 0.25, roughness);
    let denom = max(rb_diff, 0.08);
    let dichromatic_s = max((residual.b * albedo.r - residual.r * albedo.b) / denom, 0.0);
    let extra_spec = clamp(dichromatic_s, 0.0, min_c * 0.75) * chroma_gate * gloss_gate * protect;
    return min(base_spec + vec3(extra_spec), raw_rgb);
}

fn ign(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2(0.06711056, 0.00583715))));
}

@if(!BLUR_PASS)
@fragment
fn skin_sss_prep(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let px = inside_rect(vec2<i32>(floor(in.position.xy)));
    let s1 = textureLoad(surface_1, px, 0);
    let flags = nvf_surface_decode_flags(s1);
    if !is_skin_flags(flags) {
        return vec4(0.0, 0.0, 0.0, -1.0);
    }
    let raw_d = load_raw_depth(px);
    if !is_world_depth(raw_d) {
        return vec4(0.0, 0.0, 0.0, -1.0);
    }
    let z = linear_view_z(raw_d);
    let s0 = textureLoad(surface_0, px, 0);
    let s2 = textureLoad(surface_2, px, 0);
    let albedo = nvf_surface_albedo(s2);
    let raw_rgb = safe_hdr(textureLoad(scene_tex, px, 0).rgb);
    let spec = separate_specular(px, raw_rgb, albedo, s0.b);
    let diffuse = max(raw_rgb - spec, vec3(0.0));
    let part = skin_participation(albedo);
    let af = skin_albedo_factor(albedo);
    let pre = min(safe_hdr((diffuse * part) / af), vec3(4096.0));
    return vec4(pre, max(z, 1e-3));
}

@if(BLUR_PASS && MULTISAMPLED)
struct BlurOutput {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

@if(BLUR_PASS && MULTISAMPLED)
fn skin_sample_mask(px: vec2<i32>, z0: f32) -> u32 {
    let count = u32(max(sss.params2.z, 1.0));
    let tol = max(z0 * 0.08, 2.0);
    var mask = 0u;
    for (var s = 0u; s < count; s++) {
        let d_s = textureLoad(depth_ms, px, i32(s));
        if !is_world_depth(d_s) {
            continue;
        }
        let s1_s = textureLoad(surface_1_samples, px, i32(s));
        if !is_skin_flags(nvf_surface_decode_flags(s1_s)) {
            continue;
        }
        if abs(linear_view_z(d_s) - z0) <= tol {
            mask |= (1u << s);
        }
    }
    return mask;
}

@if(BLUR_PASS)
fn eval_skin_blur(px: vec2<i32>, frag_xy: vec2<f32>) -> vec4<f32> {
    let centre_prep = textureLoad(prep_tex, px, 0);
    let raw_scene = textureLoad(scene_tex, px, 0);
    let raw_rgb = safe_hdr(raw_scene.rgb);

    @if(DEBUG_VIEW) {
        if centre_prep.a <= 0.0 {
            let lum = dot(raw_rgb, vec3(0.2126, 0.7152, 0.0722));
            return vec4(vec3(lum * 0.16), 1.0);
        }
    }
    if centre_prep.a <= 0.0 {
        return vec4(0.0, 0.0, 0.0, -1.0);
    }

    let z0 = centre_prep.a;
    let s0 = textureLoad(surface_0, px, 0);
    let s2 = textureLoad(surface_2, px, 0);
    let n0 = nvf_surface_decode_normal(s0.rg);
    let albedo0 = nvf_surface_albedo(s2);
    let part0 = skin_participation(albedo0);
    let af0 = skin_albedo_factor(albedo0);
    let spec0 = separate_specular(px, raw_rgb, albedo0, s0.b);
    let diffuse0 = max(raw_rgb - spec0, vec3(0.0));

    let d_r_world = sss.params0.y;
    let px_per_d = min(d_r_world * sss.params0.x / max(z0, 0.05), sss.params0.z);

    @if(DEBUG_VIEW) {
        let radius_vis = saturate(px_per_d / max(sss.params0.z * 0.5, 1.0));
        let spec_vis = saturate(dot(spec0, vec3(0.3333)) * 2.5);
        let base_col = mix(vec3(0.08, 0.45, 0.65), vec3(1.0, 0.48, 0.36), part0);
        let lit_col = base_col * (0.35 + 0.65 * radius_vis) + vec3(0.95, 0.85, 0.25) * spec_vis;
        return vec4(lit_col, 1.0);
    }

    // Distant skin where the red mean free path is sub-pixel needs no disc gather; discard cleanly
    // so native MSAA subsamples in ViewTarget stay completely untouched.
    if px_per_d < 0.35 || sss.params0.w <= 1e-4 {
        return vec4(0.0, 0.0, 0.0, -1.0);
    }

    let depth_follow = max(sss.params1.y, 0.1);
    let normal_follow = saturate(sss.params1.z);
    let base_angle = sss.params2.x + TAU * ign(frag_xy);

    // Seed accumulator with center sample so energy is always conserved even at grazing edges.
    let center_w = vec3(0.25) * part0;
    var sum = safe_hdr(centre_prep.rgb) * 0.25;
    var weight = center_w;

    for (var i = 0u; i < TAPS; i++) {
        let tap = sss.taps[i];
        let angle = base_angle + GOLDEN_ANGLE * f32(i);
        let offset = vec2(cos(angle), sin(angle)) * (tap.x * px_per_d);
        let q = inside_rect(px + vec2<i32>(round(offset)));
        let t = textureLoad(prep_tex, q, 0);
        if t.a <= 0.0 {
            continue;
        }
        let reach = tap.x * d_r_world * 2.0 / depth_follow + 0.05;
        let depth_w = saturate(1.0 - abs(t.a - z0) / reach);
        if depth_w <= 1e-4 {
            continue;
        }
        var nw = 1.0;
        if normal_follow > 1e-3 {
            let n_tap = nvf_surface_decode_normal(textureLoad(surface_0, q, 0).rg);
            let ndot = dot(n0, n_tap);
            nw = mix(1.0, smoothstep(0.05, 0.70, ndot), normal_follow);
        }
        let part_tap = skin_participation(nvf_surface_albedo(textureLoad(surface_2, q, 0)));
        let spatial_w = depth_w * nw;
        let ch_w = tap.yzw * spatial_w;
        sum += safe_hdr(t.rgb) * ch_w;
        weight += ch_w * part_tap;
    }

    let own = diffuse0 / af0;
    let blurred = select(own, sum / max(weight, vec3(1e-5)), weight > vec3(1e-5));
    let scattered = diffuse0 * (1.0 - part0) + part0 * blurred * af0;
    let recomposed = max(spec0 + scattered, vec3(0.0));
    let out_rgb = mix(raw_rgb, recomposed, sss.params0.w);
    return vec4(max(out_rgb, vec3(0.0)), raw_scene.a);
}

@if(BLUR_PASS && !MULTISAMPLED)
@fragment
fn skin_sss_blur(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let px = vec2<i32>(floor(in.position.xy));
    if any(vec2<f32>(px) < sss.rect.xy) || any(vec2<f32>(px) >= sss.rect.zw) {
        discard;
    }
    let res = eval_skin_blur(px, in.position.xy);
    @if(!DEBUG_VIEW) {
        if res.a < 0.0 {
            discard;
        }
    }
    return vec4(res.rgb, 1.0);
}

@if(BLUR_PASS && MULTISAMPLED)
@fragment
fn skin_sss_blur(in: FullscreenVertexOutput) -> BlurOutput {
    let px = vec2<i32>(floor(in.position.xy));
    if any(vec2<f32>(px) < sss.rect.xy) || any(vec2<f32>(px) >= sss.rect.zw) {
        discard;
    }
    let centre_prep = textureLoad(prep_tex, px, 0);
    let res = eval_skin_blur(px, in.position.xy);
    @if(DEBUG_VIEW) {
        return BlurOutput(vec4(res.rgb, 1.0), 0xffffffffu);
    }
    @if(!DEBUG_VIEW) {
        if centre_prep.a <= 0.0 || res.a < 0.0 {
            discard;
        }
        let mask = skin_sample_mask(px, centre_prep.a);
        if mask == 0u {
            discard;
        }
        return BlurOutput(vec4(res.rgb, 1.0), mask);
    }
}
