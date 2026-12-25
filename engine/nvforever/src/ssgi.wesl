// 1-bounce linear HDR Screen-Space Global Illumination (nvforever ssgi.rs; the `ssgi` row,
// graphics-enhanced.md §3.27). Runs at half the drawn resolution (the render resolution under an
// upscaler, not the picture's) after temporal upscaling and before
// bloom, auto-exposure, and tonemapping: traces indirect diffuse bounce radiance from nearby
// lit surfaces using horizon-based differential form factors, denoises with a reverse-Z
// plane-aware bilateral filter, and composites onto world pixels using estimated diffuse
// reflectance (skipping sky, `SCREEN_MARK` Pip-Boy screen, and `FIRST_PERSON_DEPTH` arms).

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;
import nvf_assets::surface_buffer::{nvf_surface_albedo, nvf_surface_decode_flags, nvf_surface_decode_normal, nvf_surface_has_data, nvf_surface_metallic, FLAG_EMISSIVE, FLAG_FIRST_PERSON, FLAG_FOLIAGE};

struct Ssgi {
    // x: world radius (game units), y: composite strength, z: projection near plane, w: fade end.
    params: vec4<f32>,
    // x, y: projection x and y scale, z: max screen radius (px), w: fade start.
    proj: vec4<f32>,
    // x, y: depth render size, z, w: picture size (all 1 when native).
    render_scale: vec4<f32>,
    // x: 1.0 under Physical lighting, y: 1.0 when 3-target G-buffer is bound,
    // z: emissive bounce boost, w: visibility-bitmask surface thickness scale.
    flags: vec4<f32>,
    // Rows 0..2 of view_from_world rotation (world_from_view right, up, back) for decoding
    // G-buffer world normals into camera view space.
    view_rot_x: vec4<f32>,
    view_rot_y: vec4<f32>,
    view_rot_z: vec4<f32>,
}

@if(MULTISAMPLED) @group(0) @binding(0) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED) @group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> gi: Ssgi;
@group(0) @binding(2) var screen: texture_2d<f32>;
@group(0) @binding(3) var screen_sampler: sampler;
@group(0) @binding(4) var gi_tex: texture_2d<f32>;
// The prefilter's half-resolution light (with its mips) and emitter normals, read by the trace.
@group(0) @binding(5) var light_tex: texture_2d<f32>;
@group(0) @binding(6) var normal_tex: texture_2d<f32>;
// The level a light mip is made from.
@group(0) @binding(7) var mip_src: texture_2d<f32>;
// Resolved 3-target G-buffer (nvf_surface_0/1/2); dummy 1x1 textures when gi.flags.y < 0.5.
@group(0) @binding(8) var surface_0: texture_2d<f32>;
@group(0) @binding(9) var surface_1: texture_2d<f32>;
@group(0) @binding(10) var surface_2: texture_2d<f32>;

const SKY: f32 = 60000.0;
const SCREEN_MARK: f32 = 0.25;
const SSGI_SLICES: i32 = 4;
const SSGI_STEPS: i32 = 8;
const PI: f32 = 3.14159265;
const HALF_PI: f32 = 1.57079633;
const HORIZON_BIAS: f32 = 0.04;
const DENOISE_TOLERANCE: f32 = 0.03;
const FALLBACK_TOLERANCE: f32 = 0.05;
const PLANE_WEIGHT_FEW: f32 = 1.0;
const PLANE_WEIGHT_BLEND: f32 = 2.0;
const SPARSE_FULL: f32 = 3.0;
const SPARSE_NONE: f32 = 8.0;
const SOFT_TOLERANCE: f32 = 0.4;
const SOFT_PULL: f32 = 0.65;
// [engineering choice] The denoise stages skip pixels this far past the fade end (`fade_end()`):
// the trace leaves no bounce from the fade end on and the composite draws none there, so only
// the blur's reach across the fade band could still carry some into these pixels. 1.5 keeps
// that reach (each stage's widest depth tolerance is under half the pixel's distance).
const BEYOND_FADE: f32 = 1.5;

@if(MULTISAMPLED) fn depth_samples() -> i32 { return i32(textureNumSamples(depth)); }
@if(!MULTISAMPLED) fn depth_samples() -> i32 { return 1; }

fn dims() -> vec2<i32> {
    return vec2<i32>(textureDimensions(depth));
}

fn is_first_person(raw_d: f32) -> bool {
    return raw_d > 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

fn raw_depth_at(p: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp(p, vec2(0), dims() - 1), 0);
}

// Picture pixels per drawn texel: 1 when native, the upscaling ratio under an upscaler.
fn pitch() -> vec2<f32> {
    return gi.render_scale.zw / gi.render_scale.xy;
}

// The picture pixel at the centre of half-resolution texel `half`'s first drawn texel. The
// half-resolution targets cover the drawn texels (ssgi.rs `half_size`), two per texel each way,
// so under an upscaler they hold the render resolution's half, not the picture's. Native, this
// is `half * 2`.
fn half_origin(half: vec2<i32>) -> vec2<i32> {
    return vec2<i32>(floor((vec2<f32>(half * 2) + 0.5) * pitch()));
}

fn fade_end() -> f32 {
    return max(gi.params.w, gi.proj.w + 1.0);
}

fn drawn_texel(p: vec2<f32>) -> vec2<f32> {
    return floor(p * gi.render_scale.xy / gi.render_scale.zw);
}

fn texel_centre(t: vec2<f32>) -> vec2<f32> {
    return (t + 0.5) * gi.render_scale.zw / gi.render_scale.xy;
}

fn view_pos(p: vec2<f32>, d: f32) -> vec3<f32> {
    let size = vec2<f32>(dims());
    let ndc = vec2(p.x / size.x * 2.0 - 1.0, 1.0 - p.y / size.y * 2.0);
    let z = gi.params.z / max(d, 1e-7);
    return vec3(ndc.x * z / gi.proj.x, ndc.y * z / gi.proj.y, -z);
}

fn texel_pos(t: vec2<f32>) -> vec3<f32> {
    let c = texel_centre(t);
    return view_pos(c, raw_depth_at(vec2<i32>(floor(c))));
}

fn normal_at(px: vec2<i32>, d: f32) -> vec3<f32> {
    let t = drawn_texel(vec2<f32>(px) + 0.5);
    let p = view_pos(texel_centre(t), d);
    let l = texel_pos(t - vec2(1.0, 0.0));
    let r = texel_pos(t + vec2(1.0, 0.0));
    let u = texel_pos(t - vec2(0.0, 1.0));
    let b = texel_pos(t + vec2(0.0, 1.0));
    let dx = select(p - l, r - p, abs(r.z - p.z) < abs(p.z - l.z));
    let dy = select(p - u, b - p, abs(b.z - p.z) < abs(p.z - u.z));
    let cxy = cross(dx, dy);
    let nlen2 = dot(cxy, cxy);
    var n = select(vec3(0.0, 0.0, 1.0), cxy * inverseSqrt(nlen2), nlen2 > 1e-10);
    if dot(n, -p) < 0.0 {
        n = -n;
    }
    return n;
}

// Symmetric min-depth-delta view-space emitter normal estimate around drawn texel at `st`.
fn emitter_normal_at(st: vec2<f32>, p: vec3<f32>) -> vec3<f32> {
    let td = drawn_texel(st);
    let pl = texel_pos(td - vec2(1.0, 0.0));
    let pr = texel_pos(td + vec2(1.0, 0.0));
    let pu = texel_pos(td - vec2(0.0, 1.0));
    let pb = texel_pos(td + vec2(0.0, 1.0));
    let dx = select(p - pl, pr - p, abs(pr.z - p.z) < abs(p.z - pl.z));
    let dy = select(p - pu, pb - p, abs(pb.z - p.z) < abs(p.z - pu.z));
    let cxy = cross(dx, dy);
    let nlen2 = dot(cxy, cxy);
    if nlen2 <= 1e-10 {
        return normalize(-p);
    }
    var n = cxy * inverseSqrt(nlen2);
    if dot(n, -p) < 0.0 {
        n = -n;
    }
    return n;
}

fn pattern(p: vec2<i32>) -> f32 {
    var b = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let i = (p.y & 3) * 4 + (p.x & 3);
    return (b[i] + 0.5) / 16.0;
}

fn step_offset(p: vec2<i32>) -> f32 {
    let k = i32(pattern(p) * 16.0);
    return (f32((k * 7 + 5) & 15) + 0.5) / 16.0;
}

fn has_gbuffer() -> bool {
    return gi.flags.y > 0.5;
}

// Convert a world-space unit normal from `nvf_surface_0` into Bevy camera view space
// (+X right, +Y up, -Z forward).
fn world_to_view_normal(nw: vec3<f32>) -> vec3<f32> {
    let nv = vec3(
        dot(gi.view_rot_x.xyz, nw),
        dot(gi.view_rot_y.xyz, nw),
        dot(gi.view_rot_z.xyz, nw),
    );
    let len2 = dot(nv, nv);
    return select(vec3(0.0, 0.0, 1.0), nv * inverseSqrt(len2), len2 > 1e-10);
}

// Map a drawn-space texel coordinate `t` into the resolved G-buffer's valid top-left render rect.
fn surface_texel_from_drawn(t: vec2<f32>) -> vec2<i32> {
    let tex_dims = vec2<i32>(textureDimensions(surface_0));
    let draw_max = select(
        tex_dims - 1,
        min(vec2<i32>(gi.render_scale.xy) - 1, tex_dims - 1),
        gi.render_scale.x > 1.5 && gi.render_scale.y > 1.5,
    );
    return clamp(vec2<i32>(floor(t)), vec2(0), max(draw_max, vec2(0)));
}

// Map a picture-space pixel `px` into the resolved G-buffer's valid top-left render rect.
fn surface_texel_from_picture(px: vec2<i32>) -> vec2<i32> {
    return surface_texel_from_drawn(drawn_texel(vec2<f32>(px) + 0.5));
}

// Receiver normal in view space: prefers the normal-mapped G-buffer world normal when bound and
// valid, falling back to depth-reconstructed `normal_at` on views/pixels without G-buffer data.
fn receiver_normal(px: vec2<i32>, raw_d: f32, view_p: vec3<f32>) -> vec3<f32> {
    if has_gbuffer() {
        let st = surface_texel_from_picture(px);
        let t0 = textureLoad(surface_0, st, 0);
        let t1 = textureLoad(surface_1, st, 0);
        if nvf_surface_has_data(t0, t1) {
            var nv = world_to_view_normal(nvf_surface_decode_normal(t0.rg));
            if dot(nv, -view_p) < 0.0 {
                nv = -nv;
            }
            return nv;
        }
    }
    return normal_at(px, raw_d);
}

// Safe 32-bit visibility sector mask: sets `count` consecutive bits starting at `start` in [0, 31]
// without ever shifting by >= 32 (Therrien, Levesque, Gilet 2023 SSILVB).
fn sector_mask(start: u32, count: u32) -> u32 {
    if count == 0u || start >= 32u {
        return 0u;
    }
    let c = min(count, 32u - start);
    let bits = select((1u << c) - 1u, 0xffffffffu, c >= 32u);
    return bits << start;
}

// The light a drawn texel gives off, compressed as the trace has always taken it (1 / (1 + 0.3
// luma)); none off the picture, without a surface, on a first-person shape or the Pip-Boy screen.
fn emitter_light(t: vec2<f32>) -> vec3<f32> {
    let c = texel_centre(t);
    if any(c < vec2(0.0)) || any(c >= vec2<f32>(dims())) {
        return vec3(0.0);
    }
    let p = vec2<i32>(floor(c));
    let d = raw_depth_at(p);
    if d <= 0.0 || is_first_person(d) {
        return vec3(0.0);
    }
    var emissive_gain = 1.0;
    if has_gbuffer() {
        let st = surface_texel_from_drawn(t);
        let t1 = textureLoad(surface_1, st, 0);
        let flags = nvf_surface_decode_flags(t1);
        if (flags & FLAG_FIRST_PERSON) != 0u {
            return vec3(0.0);
        }
        if (flags & FLAG_EMISSIVE) != 0u {
            emissive_gain = max(gi.flags.z, 1.0);
        }
    }
    let s = textureLoad(screen, clamp(p, vec2(0), vec2<i32>(textureDimensions(screen)) - 1), 0);
    if abs(s.a - SCREEN_MARK) < 0.05 {
        return vec3(0.0);
    }
    // NaN and negative channels give no light; a channel that overflowed the half-float target
    // (+Inf) is the brightest emitter there is, so it is held at the largest finite half, not dropped:
    // dropping one channel of (Inf, g, b) would turn a saturated red emitter cyan [design, #8340].
    let safe_l = select(vec3(0.0), min(s.rgb, vec3(65504.0)), s.rgb >= vec3(0.0));
    let lum = dot(safe_l, vec3(0.2126, 0.7152, 0.0722));
    return (safe_l / (1.0 + 0.30 * lum)) * emissive_gain;
}

// #5222: the trace's emitter reads, made once per half texel instead of at every march step.
// Target 0 is the mean light of the half texel's drawn texels (the light mips are made from it);
// target 1 is the emitter view normal (G-buffer normal when available, else depth-derived), with
// alpha tagging surface class: 0 = invalid/1P, 0.5 = foliage, 0.75 = emissive, 1.0 = solid.
struct Prefiltered {
    @location(0) light: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

@fragment
fn prefilter(in: FullscreenVertexOutput) -> Prefiltered {
    let half = vec2<i32>(floor(in.position.xy));
    let t0 = vec2<f32>(half * 2);
    var light = vec3(0.0);
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            light += emitter_light(t0 + vec2(f32(x), f32(y)));
        }
    }
    var out: Prefiltered;
    out.light = vec4(light * 0.25, 1.0);
    out.normal = vec4(0.0);
    let c = texel_centre(t0);
    let d = raw_depth_at(vec2<i32>(floor(c)));
    if d > 0.0 && !is_first_person(d) {
        let p = view_pos(c, d);
        if has_gbuffer() {
            let st = surface_texel_from_drawn(t0);
            let s0 = textureLoad(surface_0, st, 0);
            let s1 = textureLoad(surface_1, st, 0);
            if nvf_surface_has_data(s0, s1) {
                let flags = nvf_surface_decode_flags(s1);
                if (flags & FLAG_FIRST_PERSON) == 0u {
                    var nv = world_to_view_normal(nvf_surface_decode_normal(s0.rg));
                    if dot(nv, -p) < 0.0 {
                        nv = -nv;
                    }
                    let tag = select(
                        select(1.0, 0.5, (flags & FLAG_FOLIAGE) != 0u),
                        0.75,
                        (flags & FLAG_EMISSIVE) != 0u,
                    );
                    out.normal = vec4(nv, tag);
                    return out;
                }
            }
        }
        out.normal = vec4(emitter_normal_at(c, p), 1.0);
    }
    return out;
}

// One light mip from the level above: the bilinear mean at the texel's centre.
@fragment
fn downsample(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return textureSampleLevel(mip_src, screen_sampler, in.uv, 0.0);
}

// A picture point's place in the half-resolution targets, in half texels.
fn half_coord(st: vec2<f32>) -> vec2<f32> {
    return st / pitch() * 0.5;
}

// The emitter light around a march step at `st`, over about the step's length. The five
// full-resolution taps this replaces (with the normal's four depth loads, 14 reads a step, #5222)
// spread `clamp(step_px * 0.55, 2, 16)` pixels along the ray and 0.7 of that across, so that thin
// neon strokes and bulbs integrate instead of point-aliasing. A light mip whose texel is about
// 1.4 times that spread wide does the same in one read [engineering choice].
fn prefiltered_light(st: vec2<f32>, step_px: f32) -> vec3<f32> {
    let spread = clamp(step_px * 0.55, 2.0, 16.0);
    let p = pitch();
    let top = f32(textureNumLevels(light_tex) - 1);
    let level = clamp(log2(0.7 * spread / max(p.x, p.y)), 0.0, top);
    let uv = half_coord(st) / vec2<f32>(textureDimensions(light_tex));
    return textureSampleLevel(light_tex, screen_sampler, uv, level).rgb;
}

// The emitter normal at a march step, from the prefilter; facing the eye where it has none.
fn emitter_normal(st: vec2<f32>, p: vec3<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(normal_tex));
    let n = textureLoad(normal_tex, clamp(vec2<i32>(floor(half_coord(st))), vec2(0), size - 1), 0).xyz;
    if dot(n, n) < 0.25 {
        return normalize(-p);
    }
    return n;
}

// Surface class tag stored in `normal_tex.a` by `prefilter`: 0.5 = foliage, 0.75 = emissive, 1.0 = solid.
fn emitter_tag(st: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(normal_tex));
    return textureLoad(normal_tex, clamp(vec2<i32>(floor(half_coord(st))), vec2(0), size - 1), 0).a;
}

// Marches one side (`side_sign` in {-1.0, +1.0}) of a slice using a 32-sector visibility bitmask
// (Therrien, Levesque, Gilet 2023 SSILVB): each sample covers the horizon sectors from its front
// surface to its thickness-extruded back, so thin foreground occluders (fences, poles, foliage)
// only claim their true angular span instead of blocking background bounce light behind them.
fn march_slice_side(
    c: vec2<f32>,
    dir: vec2<f32>,
    side_sign: f32,
    p: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    gamma: f32,
    on_screen: f32,
    offset: f32,
    size: vec2<f32>,
    radius: f32,
) -> vec3<f32> {
    let n_side_angle = select(-gamma, gamma, side_sign > 0.0);
    var bitmask: u32 = 0u;
    var bounce = vec3(0.0);
    let r2 = radius * radius;
    let phys = gi.flags.x > 0.5;
    let thick_scale = max(gi.flags.w, 0.25);

    for (var j = 0; j < SSGI_STEPS; j++) {
        let f0 = f32(j) / f32(SSGI_STEPS);
        let f1 = f32(j + 1) / f32(SSGI_STEPS);
        let g0 = 0.30 * f0 + 0.70 * f0 * f0;
        let g1 = 0.30 * f1 + 0.70 * f1 * f1;
        let r_start = 2.5 + g0 * (on_screen - 2.5);
        let r_end = 2.5 + g1 * (on_screen - 2.5);
        let step_px = max(r_end - r_start, 1.0);
        let f = (f32(j) + offset) / f32(SSGI_STEPS);
        let reach = 2.5 + (0.30 * f + 0.70 * f * f) * (on_screen - 2.5);
        let q = c + dir * (side_sign * reach);
        if any(q < vec2(0.0)) || any(q >= size) {
            continue;
        }
        let st = texel_centre(drawn_texel(q));
        let qpx = vec2<i32>(floor(st));
        let qd = raw_depth_at(qpx);
        if qd <= 0.0 || is_first_person(qd) {
            continue;
        }
        let q_pos = view_pos(st, qd);
        let delta = q_pos - p;
        let dd = dot(delta, delta);
        if dd < 16.0 || dd >= r2 {
            continue;
        }
        let inv_dist = inverseSqrt(dd);
        let wi = delta * inv_dist;
        let zq = max(-q_pos.z, gi.params.z);
        let thickness = max(0.075 * zq, 0.14 * radius) * thick_scale;
        let delta_back = delta - v * thickness;
        let back_len2 = max(dot(delta_back, delta_back), 1e-6);
        let wi_back = delta_back * inverseSqrt(back_len2);

        let theta_front = acos(clamp(dot(wi, v), -1.0, 1.0)) + HORIZON_BIAS;
        let theta_back = max(acos(clamp(dot(wi_back, v), -1.0, 1.0)), theta_front);
        let u_front_raw = (theta_front - n_side_angle + HALF_PI) / PI;
        let u_back_raw = (theta_back - n_side_angle + HALF_PI) / PI;
        if u_front_raw >= 1.0 || u_back_raw <= 0.0 {
            continue;
        }
        let u_front = clamp(u_front_raw, 0.0, 1.0);
        let u_back = clamp(u_back_raw, u_front, 1.0);
        let b0 = u32(clamp(floor(u_front * 32.0), 0.0, 31.0));
        let b1 = u32(clamp(ceil(u_back * 32.0), 0.0, 32.0));
        let b_cnt = max(b1, b0 + 1u) - b0;
        let smask = sector_mask(b0, b_cnt);
        let new_bits = smask & (~bitmask);
        let recv_cos = max(dot(n, wi) - select(0.02, 0.03, phys), 0.0);
        if new_bits != 0u {
            bitmask = bitmask | smask;
            if recv_cos > 0.0 {
                // Clamp per-step angular claim so a single close grazing step cannot dominate the
                // whole hemisphere, preserving smooth indirect gradients.
                let d_theta = min(f32(countOneBits(new_bits)) * (PI / 32.0), select(0.42, 0.34, phys));
                let df = recv_cos * d_theta;
                let l_clamped = prefiltered_light(st, step_px);
                let max_c = max(l_clamped.r, max(l_clamped.g, l_clamped.b));
                if max_c > 1e-5 {
                    let nq = emitter_normal(st, q_pos);
                    let tag = emitter_tag(st);
                    let emit_facing = smoothstep(-0.15, 0.25, dot(nq, -wi));
                    let emissive_omni = smoothstep(0.65, 2.0, max_c);
                    var eff_facing = mix(emit_facing, max(emit_facing, 0.78), emissive_omni);
                    if tag >= 0.65 && tag <= 0.85 {
                        // Tagged FLAG_EMISSIVE: neon/lamps/fire radiate isotropically.
                        eff_facing = 1.0;
                    } else if tag >= 0.35 && tag < 0.65 {
                        // Tagged FLAG_FOLIAGE: two-sided translucent leaf bounce.
                        eff_facing = max(abs(dot(nq, -wi)), 0.50);
                    }
                    let range = 1.0 - smoothstep(0.30, 1.0, dd / r2);
                    bounce += l_clamped * (df * range * eff_facing);
                }
            }
        }
    }
    return bounce;
}

@fragment
fn resolve_depth(in: FullscreenVertexOutput) -> @builtin(frag_depth) f32 {
    let p = clamp(vec2<i32>(floor(in.position.xy)), vec2(0), dims() - 1);
    let fallback = textureLoad(depth, p, 0);
    var best = 0.0;
    for (var s = 0; s < depth_samples(); s++) {
        let r = textureLoad(depth, p, s);
        if r > 0.0 && !is_first_person(r) && r > best {
            best = r;
        }
    }
    return select(fallback, best, best > 0.0);
}

@fragment
fn trace(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let half = vec2<i32>(floor(in.position.xy));
    let px = half_origin(half);
    let raw_d = raw_depth_at(px);
    if raw_d <= 0.0 {
        return vec4(0.0, 0.0, 0.0, SKY);
    }
    if is_first_person(raw_d) {
        return vec4(0.0, 0.0, 0.0, 0.0);
    }
    let c = vec2<f32>(px) + 0.5;
    let centre = view_pos(texel_centre(drawn_texel(c)), raw_d);
    let dist = -centre.z;
    let fade_end = fade_end();
    if dist >= fade_end {
        return vec4(0.0, 0.0, 0.0, min(dist, SKY));
    }
    let dist_fade = 1.0 - smoothstep(gi.proj.w, fade_end, dist);
    if dist_fade <= 0.0 {
        return vec4(0.0, 0.0, 0.0, min(dist, SKY));
    }
    if has_gbuffer() {
        let st = surface_texel_from_picture(px);
        let s1 = textureLoad(surface_1, st, 0);
        if (nvf_surface_decode_flags(s1) & FLAG_FIRST_PERSON) != 0u {
            return vec4(0.0, 0.0, 0.0, 0.0);
        }
    }
    let n = receiver_normal(px, raw_d, centre);
    let v = normalize(-centre);
    let size = vec2<f32>(dims());
    let radius = gi.params.x;
    let max_px = max(gi.proj.z, 14.0);
    let on_screen = clamp(85.0 * gi.proj.y * 0.5 * size.y / dist, 14.0, max_px);
    let turn = pattern(half);
    let offset = step_offset(half);

    var bounce = vec3(0.0);
    var unblocked = 0.0;
    for (var k = 0; k < SSGI_SLICES; k++) {
        let phi = (f32(k) + turn) * PI / f32(SSGI_SLICES);
        let dir = vec2(cos(phi), sin(phi));
        let along = vec3(dir.x, -dir.y, 0.0);
        let tangent = normalize(along - v * dot(along, v));
        let nt = dot(n, tangent);
        let nv = dot(n, v);
        let np_len = length(vec2(nt, nv));
        let gamma = select(0.0, atan2(nt, nv), np_len > 1e-6);
        let sin_g = sin(gamma);
        let cos_g = cos(gamma);

        bounce += march_slice_side(c, dir, 1.0, centre, n, v, gamma, on_screen, offset, size, radius);
        bounce += march_slice_side(c, dir, -1.0, centre, n, v, gamma, on_screen, offset, size, radius);
        unblocked += np_len * (cos_g + gamma * sin_g);
    }

    let raw_irr = bounce / max(unblocked, 1e-4) * dist_fade;
    let safe_irr = select(vec3(0.0), clamp(raw_irr, vec3(0.0), vec3(8.0)), raw_irr == raw_irr);
    return vec4(safe_irr, min(dist, SKY));
}

fn depth_gradient(px: vec2<i32>, d: f32) -> vec2<f32> {
    let t = drawn_texel(vec2<f32>(px) + 0.5);
    let pitch = gi.render_scale.zw / gi.render_scale.xy;
    let l = raw_depth_at(vec2<i32>(floor(texel_centre(t - vec2(1.0, 0.0)))));
    let r = raw_depth_at(vec2<i32>(floor(texel_centre(t + vec2(1.0, 0.0)))));
    let u = raw_depth_at(vec2<i32>(floor(texel_centre(t - vec2(0.0, 1.0)))));
    let b = raw_depth_at(vec2<i32>(floor(texel_centre(t + vec2(0.0, 1.0)))));
    let gx = select(d - l, r - d, abs(r - d) < abs(d - l));
    let gy = select(d - u, b - d, abs(b - d) < abs(d - u));
    return vec2(gx, gy) / pitch;
}

fn karis_compress(c: vec3<f32>) -> vec3<f32> {
    let s = select(vec3(0.0), max(c, vec3(0.0)), c == c);
    let l = dot(s, vec3(0.2126, 0.7152, 0.0722));
    return s / (1.0 + 0.45 * l);
}

fn karis_expand(c: vec3<f32>) -> vec3<f32> {
    let s = select(vec3(0.0), max(c, vec3(0.0)), c == c);
    let l = dot(s, vec3(0.2126, 0.7152, 0.0722));
    return s / max(1.0 - 0.45 * l, 0.15);
}

// Stage 1: 4x4 reverse-Z plane-aware bilateral denoise with Karis outlier compression.
@fragment
fn denoise(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let half = vec2<i32>(floor(in.position.xy));
    let px = half_origin(half);
    let d = raw_depth_at(px);
    if d <= 0.0 {
        return vec4(0.0, 0.0, 0.0, SKY);
    }
    if is_first_person(d) {
        return vec4(0.0, 0.0, 0.0, 0.0);
    }
    let near = gi.params.z;
    let z = near / d;
    if z >= fade_end() * BEYOND_FADE {
        return vec4(0.0, 0.0, 0.0, min(z, SKY));
    }
    let dist_blur = smoothstep(160.0, 650.0, z);
    let grad = depth_gradient(px, d);
    let size = vec2<i32>(textureDimensions(gi_tex));
    let first = half - 2;
    let to_picture = 2.0 * pitch();
    var total = vec3(0.0);
    var weight = 0.0;
    var dist_total = vec3(0.0);
    var dist_weight = 0.0;
    var nearest = vec3(0.0);
    var nearest_gap = 3.4e38;
    var soft_total = vec3(0.0);
    var soft_count = 0.0;
    var min_lum = 1e6;
    var max_lum = 0.0;
    var valid_minmax = false;
    let own_tol = (FALLBACK_TOLERANCE + 0.25 * dist_blur) * z + 1.0 + 25.0 * dist_blur;
    let soft_tol = (SOFT_TOLERANCE + 0.35 * dist_blur) * z + 1.0 + 35.0 * dist_blur;

    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let q = clamp(first + vec2(x, y), vec2(0), size - 1);
            let t = textureLoad(gi_tex, q, 0);
            if t.a <= 0.0 || t.a >= SKY * 0.99 {
                continue;
            }
            let tc = karis_compress(t.rgb);
            let expected = d + dot(grad, vec2<f32>(q - half) * to_picture);
            let plane = near / max(expected, 1e-7);
            let gap = select(3.4e38, abs(t.a - plane), expected > 0.0);
            let plane_tol = (DENOISE_TOLERANCE + 0.14 * dist_blur) * plane + 1.0 + 18.0 * dist_blur;
            let w = max(1.0 - gap / plane_tol, 0.0);
            total += tc * w;
            weight += w;
            let own_gap = abs(t.a - z);
            let wd = max(1.0 - own_gap / own_tol, 0.0);
            dist_total += tc * wd;
            dist_weight += wd;
            if wd > 0.0 {
                let tl = dot(tc, vec3(0.2126, 0.7152, 0.0722));
                min_lum = min(min_lum, tl);
                max_lum = max(max_lum, tl);
                valid_minmax = true;
            }
            if own_gap < nearest_gap {
                nearest_gap = own_gap;
                nearest = tc;
            }
            if own_gap <= soft_tol {
                soft_total += tc;
                soft_count += 1.0;
            }
        }
    }
    let spread = select(0.0, max_lum - min_lum, valid_minmax);
    let var_pull = smoothstep(0.06, 0.22, spread);
    let planar = smoothstep(PLANE_WEIGHT_FEW, PLANE_WEIGHT_FEW + PLANE_WEIGHT_BLEND, weight) * (1.0 - 0.65 * var_pull) * (1.0 - 0.75 * dist_blur);
    let sum = mix(dist_total, total, planar);
    let sum_w = mix(dist_weight, weight, planar);
    var out_c = select(nearest, sum / sum_w, sum_w > 0.0);
    if soft_count > 0.0 {
        let sparse = 1.0 - smoothstep(SPARSE_FULL, SPARSE_NONE, weight);
        let pull = max(SOFT_PULL * sparse, max(0.50 * var_pull, 0.85 * dist_blur));
        if pull > 0.0 {
            out_c = mix(out_c, soft_total / soft_count, pull);
        }
    }
    let out_rgb = karis_expand(out_c);
    let safe_rgb = select(vec3(0.0), max(out_rgb, vec3(0.0)), out_rgb == out_rgb);
    return vec4(safe_rgb, min(z, SKY));
}

// Stage 2: separable 7+7 distance-adaptive Gaussian a-trous bilateral denoise (14 taps total
// instead of 49), preserving plane-aware depth stopping along each axis.
fn denoise_wide_axis(pos: vec2<f32>, axis: vec2<i32>) -> vec4<f32> {
    let half = vec2<i32>(floor(pos));
    let px = half_origin(half);
    let d = raw_depth_at(px);
    if d <= 0.0 {
        return vec4(0.0, 0.0, 0.0, SKY);
    }
    if is_first_person(d) {
        return vec4(0.0, 0.0, 0.0, 0.0);
    }
    let near = gi.params.z;
    let z = near / d;
    if z >= fade_end() * BEYOND_FADE {
        return vec4(0.0, 0.0, 0.0, min(z, SKY));
    }
    let dist_blur = smoothstep(160.0, 650.0, z);
    let to_picture = 2.0 * pitch();
    let stride = select(2, 3, z > 200.0) + select(0, 1, z > 500.0);
    let grad = depth_gradient(px, d);
    let size = vec2<i32>(textureDimensions(gi_tex));
    let center = textureLoad(gi_tex, clamp(half, vec2(0), size - 1), 0);
    var g_w = array<f32, 7>(1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0);
    let own_tol = (0.08 + 0.35 * dist_blur) * z + 3.0 + 45.0 * dist_blur;

    var plane_sum = vec3(0.0);
    var plane_w = 0.0;
    var dist_sum = vec3(0.0);
    var dist_w = 0.0;
    for (var k = -3; k <= 3; k++) {
        let spatial = g_w[k + 3];
        let q = clamp(half + axis * (k * stride), vec2(0), size - 1);
        let t = textureLoad(gi_tex, q, 0);
        if t.a <= 0.0 || t.a >= SKY * 0.99 {
            continue;
        }
        let tc = karis_compress(t.rgb);
        let expected = d + dot(grad, vec2<f32>(q - half) * to_picture);
        let plane = near / max(expected, 1e-7);
        let gap = select(3.4e38, abs(t.a - plane), expected > 0.0);
        let plane_tol = (0.045 + 0.22 * dist_blur) * plane + 1.5 + 30.0 * dist_blur;
        let wp = max(1.0 - gap / plane_tol, 0.0) * spatial;
        plane_sum += tc * wp;
        plane_w += wp;

        let own_gap = abs(t.a - z);
        let wd = max(1.0 - own_gap / own_tol, 0.0) * spatial;
        dist_sum += tc * wd;
        dist_w += wd;
    }
    let fallback = select(vec3(0.0), karis_compress(center.rgb), center.a > 0.0 && center.a < SKY * 0.99);
    let planar = smoothstep(20.0, 48.0, plane_w) * (1.0 - 0.75 * dist_blur);
    let sum = mix(dist_sum, plane_sum, planar);
    let sum_w = mix(dist_w, plane_w, planar);
    let out_c = select(fallback, sum / sum_w, sum_w > 1e-4);
    let out_rgb = karis_expand(out_c);
    let safe_rgb = select(vec3(0.0), max(out_rgb, vec3(0.0)), out_rgb == out_rgb);
    return vec4(safe_rgb, min(z, SKY));
}

@fragment
fn denoise_wide_h(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return denoise_wide_axis(in.position.xy, vec2(1, 0));
}

@fragment
fn denoise_wide_v(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return denoise_wide_axis(in.position.xy, vec2(0, 1));
}

// Depth-aware 3x3 tent upsample and additive HDR composite onto world geometry.
@fragment
fn composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scr_size = vec2<i32>(textureDimensions(screen));
    let px = vec2<i32>(floor(in.position.xy));
    let src = textureLoad(screen, clamp(px, vec2(0), scr_size - 1), 0);
    let raw_d = raw_depth_at(px);
    if raw_d <= 0.0 || is_first_person(raw_d) || abs(src.a - SCREEN_MARK) < 0.05 {
        return src;
    }
    let dist = gi.params.z / raw_d;
    if dist >= fade_end() {
        return src;
    }

    let gi_size = vec2<i32>(textureDimensions(gi_tex));
    // This pixel's place in the half-resolution targets: drawn texels, then halves.
    let t = vec2<f32>(px) * 0.5 / pitch();
    let center_q = vec2<i32>(round(t));
    let tolerance = 0.06 * dist + 1.5;
    var total = vec3(0.0);
    var weight = 0.0;
    var nearest = vec3(0.0);
    var nearest_gap = 3.4e38;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(center_q + vec2(dx, dy), vec2(0), gi_size - 1);
            let texel = textureLoad(gi_tex, q, 0);
            if texel.a <= 0.0 || texel.a >= SKY * 0.99 {
                continue;
            }
            let off = abs(vec2<f32>(q) - t);
            let tent = max(1.5 - off.x, 0.0) * max(1.5 - off.y, 0.0);
            let gap = abs(texel.a - dist);
            if gap < nearest_gap {
                nearest_gap = gap;
                nearest = texel.rgb;
            }
            let surface = max(1.0 - gap / tolerance, 0.0);
            let w = tent * surface;
            total += texel.rgb * w;
            weight += w;
        }
    }
    if weight <= 0.001 && nearest_gap >= dist * 0.25 + 8.0 {
        return src;
    }
    let irradiance = select(nearest, total / weight, weight > 0.001);
    if gi.params.y < 0.0 {
        let dbg = irradiance * (-gi.params.y);
        return vec4(select(vec3(0.0), max(dbg, vec3(0.0)), dbg == dbg), src.a);
    }
    let safe_src = select(vec3(0.0), max(src.rgb, vec3(0.0)), src.rgb == src.rgb);
    let y_lum = dot(safe_src, vec3(0.2126, 0.7152, 0.0722));
    let phys = gi.flags.x > 0.5;
    var rho_est = vec3(0.0);
    var emissive_mask = 1.0 - smoothstep(1.2, 3.5, y_lum);
    var used_gbuffer = false;
    if has_gbuffer() {
        let st = surface_texel_from_picture(px);
        let s0 = textureLoad(surface_0, st, 0);
        let s1 = textureLoad(surface_1, st, 0);
        if nvf_surface_has_data(s0, s1) {
            let flags = nvf_surface_decode_flags(s1);
            if (flags & FLAG_FIRST_PERSON) != 0u {
                return src;
            }
            let s2 = textureLoad(surface_2, st, 0);
            let albedo = nvf_surface_albedo(s2);
            let metallic = nvf_surface_metallic(s2);
            // True linear diffuse reflectance (albedo * (1 - metallic)) keeps metals specular
            // instead of absorbing muddy diffuse bounce, while dark crevices preserve AO depth.
            let crevice_guard = smoothstep(select(0.0004, 0.0015, phys), select(0.004, 0.016, phys), y_lum);
            rho_est = albedo * (1.0 - metallic) * mix(0.35, 1.0, crevice_guard);
            if (flags & FLAG_EMISSIVE) != 0u {
                emissive_mask = 0.0;
            }
            used_gbuffer = true;
        }
    }
    if !used_gbuffer {
        // Fallback when the 3-target G-buffer is unavailable: estimate reflectance from lit color.
        let y_s = y_lum / (y_lum + select(0.006, 0.028, phys));
        let black_guard = smoothstep(select(0.0008, 0.004, phys), select(0.006, 0.035, phys), y_lum);
        let refl_mag = select(0.68, 0.52, phys) * y_s * black_guard;
        let chroma = clamp(safe_src / max(y_lum, 1e-4), vec3(0.45), vec3(1.6));
        rho_est = refl_mag * mix(vec3(1.0), chroma, 0.30);
    }
    let add = irradiance * rho_est * gi.params.y * emissive_mask;
    let safe_add = select(vec3(0.0), max(add, vec3(0.0)), add == add);
    return vec4(src.rgb + safe_add, src.a);
}
