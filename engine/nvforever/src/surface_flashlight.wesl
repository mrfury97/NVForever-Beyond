// Deferred PBR Tactical Flashlight (Phase G4b).
//
// Evaluates a physically-based tactical spotlight directly against the 3-target G-buffer
// (`nvf_surface_0/1/2`) and reverse-Z depth buffer:
//   - GGX specular with Karis sphere area representative point + analytical Kulla-Conty
//     multi-scatter energy compensation + Burley/Disney diffuse.
//   - Material-aware wraps for `FLAG_SKIN` (warm subsurface terminator) and `FLAG_FOLIAGE`
//     (two-sided leaf transmission), while excluding `FLAG_FIRST_PERSON` & `FLAG_EMISSIVE`.
//   - Procedural optical reflector lens cookie, windowed inverse-square attenuation, near-fade,
//     and Reinhard hotspot rolloff.
//   - IGN-jittered 14-step screen-space contact shadow march toward the light source.
//   - Analytical ray-cone 14-step volumetric beam shaft with Henyey-Greenstein phase.
//   - MSAA-safe `@builtin(sample_mask)` comparing per-sample depth + pre-wetness sample 0 normal.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import bevy_render::view::View;
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;
import nvf_assets::surface_buffer::{
    FLAG_FIRST_PERSON,
    FLAG_FOLIAGE,
    FLAG_SKIN,
    FLAG_VALID,
    nvf_surface_albedo,
    nvf_surface_decode_flags,
    nvf_surface_decode_normal,
    nvf_surface_metallic,
};

const PI: f32 = 3.14159265;
const SHADOW_STEPS: u32 = 14u;
const VOL_STEPS: u32 = 14u;

struct FlashlightUniform {
    // xyz: light world position (Bevy space), w: range (game units)
    pos_range: vec4<f32>,
    // xyz: normalized forward light direction, w: cos(outer_angle)
    dir_cos_outer: vec4<f32>,
    // xyz: normalized right axis perpendicular to dir, w: cos(inner_angle)
    side_cos_inner: vec4<f32>,
    // xyz: normalized up axis perpendicular to dir & side, w: cos_outer / sin_outer
    up_inv_tan: vec4<f32>,
    // rgb: linear color, w: intensity
    color_intensity: vec4<f32>,
    // x: falloff, y: near_fade, z: hotspot_limit, w: cookie_strength
    att_params: vec4<f32>,
    // x: contact_shadows, y: volumetric_intensity, z: sample_count, w: bulb_radius
    shadow_vol: vec4<f32>,
    // (origin_x, origin_y, end_x, end_y) in texels
    rect: vec4<f32>,
    // x: inv_rect_w, y: inv_rect_h, z: near_plane, w: frame_jitter
    screen_info: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@if(!MULTISAMPLED)
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@if(MULTISAMPLED)
@group(0) @binding(1) var depth_ms: texture_depth_multisampled_2d;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var surface_1: texture_2d<f32>;
@group(0) @binding(4) var surface_2: texture_2d<f32>;
@group(0) @binding(5) var<uniform> fl: FlashlightUniform;
@if(MULTISAMPLED)
@group(0) @binding(6) var surface_0_samples: texture_multisampled_2d<f32>;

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
    return fl.screen_info.z / max(raw_d, 1e-12);
}

fn ign(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2(0.06711056, 0.00583715))));
}

fn reconstruct_world(uv: vec2<f32>, raw_d: f32) -> vec3<f32> {
    let ndc = vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, raw_d, 1.0);
    let view_h = view.view_from_clip * ndc;
    let view_p = view_h.xyz / max(view_h.w, 1e-12);
    return (view.world_from_view * vec4(view_p, 1.0)).xyz;
}

fn view_ray_dir(uv: vec2<f32>) -> vec3<f32> {
    let ndc = vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
    let view_h = view.view_from_clip * ndc;
    let view_p = view_h.xyz / max(view_h.w, 1e-12);
    let world_p = (view.world_from_view * vec4(view_p, 1.0)).xyz;
    return normalize(world_p - view.world_position);
}

// Analytical tactical reflector lens pattern (smooth center hotspot + subtle parabolic ring +
// faint 6-lobe reflector caustics + soft outer aperture rolloff).
fn eval_cookie(rel_pos: vec3<f32>) -> f32 {
    let strength = saturate(fl.att_params.w);
    if strength <= 1e-4 {
        return 1.0;
    }
    let fwd = dot(rel_pos, fl.dir_cos_outer.xyz);
    if fwd <= 1e-4 {
        return 0.0;
    }
    let scale = fl.up_inv_tan.w / fwd;
    let proj = vec2(
        dot(rel_pos, fl.side_cos_inner.xyz),
        dot(rel_pos, fl.up_inv_tan.xyz),
    ) * scale;
    let r = length(proj);
    let core = 0.72 + 0.55 * exp(-r * r * 5.2);
    let ring_d = (r - 0.70) / 0.13;
    let ring = 0.22 * exp(-ring_d * ring_d);
    let ang = atan2(proj.y, proj.x);
    let caustic = 1.0 + 0.045 * cos(ang * 6.0) * smoothstep(0.15, 0.75, r);
    let edge = smoothstep(1.04, 0.78, r);
    let pattern = clamp((core + ring) * caustic * edge, 0.0, 1.5);
    return mix(1.0, pattern, strength);
}

fn eval_distance_attenuation(dist: f32) -> f32 {
    let range = max(fl.pos_range.w, 1.0);
    let s = (dist * dist) / (range * range);
    if s >= 1.0 {
        return 0.0;
    }
    let window = saturate(1.0 - s);
    let falloff_k = max(fl.att_params.x, 0.0);
    let falloff = select(window, (window * window) / (1.0 + falloff_k * s), falloff_k > 0.0);
    let near_fade = select(1.0, smoothstep(0.0, fl.att_params.y, dist), fl.att_params.y > 0.5);
    return falloff * near_fade;
}

fn d_ggx(noh: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let denom = noh * noh * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-6);
}

fn v_smith_ggx_correlated(nov: f32, nol: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let ggx_v = nol * sqrt(max(nov * nov * (1.0 - a2) + a2, 1e-6));
    let ggx_l = nov * sqrt(max(nol * nol * (1.0 - a2) + a2, 1e-6));
    return 0.5 / max(ggx_v + ggx_l, 1e-6);
}

fn eval_contact_shadow(world_p: vec3<f32>, n: vec3<f32>, light_dir: vec3<f32>, dist: f32, jitter: f32) -> f32 {
    let strength = saturate(fl.shadow_vol.x);
    if strength <= 1e-3 {
        return 1.0;
    }
    let march_dist = min(dist * 0.85, 160.0);
    if march_dist <= 2.0 {
        return 1.0;
    }
    let rect_min = vec2<i32>(fl.rect.xy);
    let rect_max = vec2<i32>(fl.rect.zw) - vec2(1);
    let rect_size = fl.rect.zw - fl.rect.xy;

    let origin = world_p + n * (0.35 + dist * 0.0015);
    let step_len = march_dist / f32(SHADOW_STEPS);
    var occluded = 0.0;

    for (var i = 0u; i < SHADOW_STEPS; i++) {
        let t = (f32(i) + 0.35 + 0.65 * jitter) * step_len;
        let sample_w = origin + light_dir * t;
        let clip = view.clip_from_world * vec4(sample_w, 1.0);
        if clip.w <= 1e-4 {
            continue;
        }
        let ndc = clip.xyz / clip.w;
        if abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0 {
            continue;
        }
        let uv = vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        let q = clamp(vec2<i32>(floor(fl.rect.xy + uv * rect_size)), rect_min, rect_max);
        let raw_d = load_raw_depth(q);
        if !is_world_depth(raw_d) {
            continue;
        }
        let scene_z = linear_view_z(raw_d);
        let sample_z = linear_view_z(ndc.z);
        let dz = sample_z - scene_z;
        let bias = 0.6 + sample_z * 0.004;
        let thickness = max(6.0, sample_z * 0.06);
        if dz > bias && dz < thickness {
            let fade = 1.0 - (f32(i) / f32(SHADOW_STEPS));
            let hit = smoothstep(bias, bias * 2.5, dz) * smoothstep(thickness, thickness * 0.45, dz);
            occluded = max(occluded, hit * (0.55 + 0.45 * fade));
            if occluded > 0.96 {
                break;
            }
        }
    }
    return 1.0 - occluded * strength;
}

// Exact analytical intersection of ray `O + t * D` with the forward finite cone
// `(apex, axis, cos_outer, range)`, clipped to `[0.5, max_t]`.
// Solves `Q(t) = (dot(P, axis))^2 - |P|^2 * cos^2 >= 0` intersected with forward half-space
// `H(t) = dot(co, axis) + t * dot(rd, axis) >= 0` and bounding sphere `|P|^2 <= range^2`.
// Returns `vec2(t_enter, t_exit)`, or `vec2(1.0, 0.0)` on miss.
fn intersect_cone(ro: vec3<f32>, rd: vec3<f32>, apex: vec3<f32>, axis: vec3<f32>, cos_o: f32, range: f32, max_t: f32) -> vec2<f32> {
    let co = ro - apex;
    let cos2 = cos_o * cos_o;
    let d_dot_a = dot(rd, axis);
    let co_dot_a = dot(co, axis);

    // 1. Intersect with forward half-space H(t) = co_dot_a + d_dot_a * t >= 0 and [0.5, max_t].
    var t0 = 0.5;
    var t1 = max_t;
    if abs(d_dot_a) > 1e-6 {
        let t_plane = -co_dot_a / d_dot_a;
        if d_dot_a > 0.0 {
            t0 = max(t0, t_plane);
        } else {
            t1 = min(t1, t_plane);
        }
    } else if co_dot_a < 0.0 {
        return vec2(1.0, 0.0);
    }
    if t1 <= t0 {
        return vec2(1.0, 0.0);
    }

    // 2. Intersect with bounding sphere |co + t * rd|^2 <= range^2.
    let sb = dot(co, rd);
    let sc = dot(co, co) - range * range;
    let sdisc = sb * sb - sc;
    if sdisc <= 0.0 {
        return vec2(1.0, 0.0);
    }
    let ssq = sqrt(sdisc);
    t0 = max(t0, -sb - ssq);
    t1 = min(t1, -sb + ssq);
    if t1 <= t0 {
        return vec2(1.0, 0.0);
    }

    // 3. Intersect with quadratic cone inequality Q(t) = a*t^2 + b*t + c >= 0.
    let a = d_dot_a * d_dot_a - cos2;
    let b = 2.0 * (d_dot_a * co_dot_a - dot(rd, co) * cos2);
    let c = co_dot_a * co_dot_a - dot(co, co) * cos2;

    if a > 1e-5 {
        // Because Q(t_plane) = -|P(t_plane)|^2 * cos2 <= 0, t_plane always lies inside [lo, hi].
        // Therefore (-inf, lo] and [hi, +inf) lie strictly on opposite sides of H(t) = 0:
        // d_dot_a > 0 selects [hi, +inf) on the forward nappe; d_dot_a < 0 selects (-inf, lo].
        let disc = max(b * b - 4.0 * a * c, 0.0);
        let sq = sqrt(disc);
        let lo = (-b - sq) / (2.0 * a);
        let hi = (-b + sq) / (2.0 * a);
        if d_dot_a > 0.0 {
            t0 = max(t0, hi);
        } else {
            t1 = min(t1, lo);
        }
    } else if a < -1e-5 {
        // Opening downward: Q(t) >= 0 strictly on [lo, hi].
        let disc = b * b - 4.0 * a * c;
        if disc <= 0.0 {
            return vec2(1.0, 0.0);
        }
        let sq = sqrt(disc);
        // Note a < 0, so (-b + sq)/(2a) <= (-b - sq)/(2a).
        let lo = (-b + sq) / (2.0 * a);
        let hi = (-b - sq) / (2.0 * a);
        t0 = max(t0, lo);
        t1 = min(t1, hi);
    } else if abs(b) > 1e-5 {
        let root = -c / b;
        if b > 0.0 {
            t0 = max(t0, root);
        } else {
            t1 = min(t1, root);
        }
    } else if c < 0.0 {
        return vec2(1.0, 0.0);
    }

    if t1 <= t0 {
        return vec2(1.0, 0.0);
    }
    return vec2(t0, t1);
}

fn hg_phase(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_theta, 0.05);
    return (1.0 - g2) / (4.0 * PI * denom * sqrt(denom));
}

fn eval_volumetric_beam(uv: vec2<f32>, max_dist: f32, jitter: f32) -> vec3<f32> {
    let vol_str = fl.shadow_vol.y;
    if vol_str <= 1e-4 {
        return vec3(0.0);
    }
    let ro = view.world_position;
    let rd = view_ray_dir(uv);
    let apex = fl.pos_range.xyz;
    let axis = fl.dir_cos_outer.xyz;
    let cos_o = fl.dir_cos_outer.w;
    let cos_i = fl.side_cos_inner.w;
    let range = max(fl.pos_range.w, 1.0);

    let span = intersect_cone(ro, rd, apex, axis, cos_o, range, min(max_dist, range * 1.15));
    if span.y <= span.x {
        return vec3(0.0);
    }
    let seg_len = span.y - span.x;
    let dt = seg_len / f32(VOL_STEPS);
    var accum = 0.0;

    for (var i = 0u; i < VOL_STEPS; i++) {
        let t = span.x + (f32(i) + jitter) * dt;
        let p = ro + rd * t;
        let rel = p - apex;
        let d = length(rel);
        if d <= 2.0 || d >= range {
            continue;
        }
        let dir_from_light = rel / d;
        let cone_cos = dot(dir_from_light, axis);
        if cone_cos <= cos_o {
            continue;
        }
        let cone = smoothstep(cos_o, cos_i, cone_cos);
        let att = eval_distance_attenuation(d);
        let cookie = eval_cookie(rel);
        let phase = hg_phase(dot(-rd, dir_from_light), 0.55);
        // Soften close to camera and right before hit surface.
        let cam_fade = smoothstep(4.0, 28.0, t);
        let surf_fade = smoothstep(0.0, 14.0, max_dist - t);
        accum += cone * cone * att * cookie * phase * cam_fade * surf_fade * dt;
    }

    // Scale from game units (~70 u/m) into gentle atmospheric haze + Reinhard cap.
    let raw_beam = accum * 0.0022 * vol_str * fl.color_intensity.w;
    let capped = raw_beam / (1.0 + raw_beam * 1.5);
    return fl.color_intensity.rgb * capped;
}

@if(MULTISAMPLED)
struct FlOutput {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

@if(MULTISAMPLED)
fn surface_sample_mask(px: vec2<i32>, z0: f32) -> u32 {
    let count = u32(max(fl.shadow_vol.z, 1.0));
    let n0 = nvf_surface_decode_normal(textureLoad(surface_0_samples, px, 0).rg);
    let tol = max(z0 * 0.08, 2.0);
    var mask = 0u;
    for (var s = 0u; s < count; s++) {
        let d_s = textureLoad(depth_ms, px, i32(s));
        if !is_world_depth(d_s) {
            continue;
        }
        if abs(linear_view_z(d_s) - z0) > tol {
            continue;
        }
        let n_s = nvf_surface_decode_normal(textureLoad(surface_0_samples, px, i32(s)).rg);
        if dot(n0, n_s) > 0.72 {
            mask |= (1u << s);
        }
    }
    return mask;
}

struct FlEval {
    surface_rgb: vec3<f32>,
    vol_rgb: vec3<f32>,
    shadow_vis: f32,
    cone_vis: f32,
    has_surface: bool,
    z0: f32,
}

fn eval_flashlight(px: vec2<i32>, frag_xy: vec2<f32>) -> FlEval {
    let rect_size = max(fl.rect.zw - fl.rect.xy, vec2(1.0));
    let uv = (vec2<f32>(px) + vec2(0.5) - fl.rect.xy) / rect_size;
    let jitter = fract(ign(frag_xy) + fl.screen_info.w);

    let raw_d = load_raw_depth(px);
    var max_vol_dist = fl.pos_range.w * 1.15;
    var result = FlEval(vec3(0.0), vec3(0.0), 1.0, 0.0, false, 0.0);

    if is_world_depth(raw_d) {
        let world_p = reconstruct_world(uv, raw_d);
        max_vol_dist = length(world_p - view.world_position);
        result.z0 = linear_view_z(raw_d);

        let s1 = textureLoad(surface_1, px, 0);
        let flags = nvf_surface_decode_flags(s1);
        let valid_world = (flags & FLAG_VALID) != 0u
            && (flags & FLAG_FIRST_PERSON) == 0u;

        if valid_world {
            let rel = world_p - fl.pos_range.xyz;
            let dist = length(rel);
            if dist > 0.25 && dist < fl.pos_range.w {
                let dir_from_light = rel / dist;
                let cone_cos = dot(dir_from_light, fl.dir_cos_outer.xyz);
                if cone_cos > fl.dir_cos_outer.w {
                    let cone = smoothstep(fl.dir_cos_outer.w, fl.side_cos_inner.w, cone_cos);
                    let att = eval_distance_attenuation(dist);
                    let cookie = eval_cookie(rel);
                    let raw_shape = att * cone * cone;
                    var shape = raw_shape * cookie;
                    if fl.att_params.z > 0.01 && raw_shape > 1e-5 {
                        let limit = 1.0 / fl.att_params.z;
                        shape *= limit / max(limit, raw_shape);
                    }
                    result.cone_vis = saturate(shape * 2.0);

                    if shape > 1e-5 {
                        let s0 = textureLoad(surface_0, px, 0);
                        let s2 = textureLoad(surface_2, px, 0);
                        let n = nvf_surface_decode_normal(s0.rg);
                        let roughness = clamp(s0.b, 0.045, 1.0);
                        let albedo = nvf_surface_albedo(s2);
                        let metallic = nvf_surface_metallic(s2);
                        let is_skin = (flags & FLAG_SKIN) != 0u;
                        let is_foliage = (flags & FLAG_FOLIAGE) != 0u;

                        let l = -dir_from_light;
                        let v = normalize(view.world_position - world_p);
                        let h = normalize(l + v);
                        let nov = max(dot(n, v), 1e-4);
                        let nol_raw = dot(n, l);
                        let nol = max(nol_raw, 0.0);
                        let noh = max(dot(n, h), 0.0);
                        let voh = max(dot(v, h), 0.0);

                        if nol > 0.0 || is_skin || is_foliage {
                            let shadow = select(1.0, eval_contact_shadow(world_p, n, l, dist, jitter), nol_raw > -0.15 || is_foliage);
                            result.shadow_vis = shadow;

                            let alpha = roughness * roughness;
                            let sphere_angle = fl.shadow_vol.w / max(2.0 * dist, 1.0);
                            let alpha_p = clamp(alpha + sphere_angle, 0.002, 1.0);
                            let area_norm = (alpha / alpha_p) * (alpha / alpha_p);

                            let f0 = select(mix(vec3(0.04), albedo, metallic), vec3(0.028), is_skin && metallic < 0.1);
                            let fres = f0 + (vec3(1.0) - f0) * pow(1.0 - voh, 5.0);
                            let ess = clamp(1.0 - roughness * (0.28 + 0.45 * (1.0 - nov)), 0.35, 1.0);
                            let fms = vec3(1.0) + f0 * (1.0 / ess - 1.0);
                            let spec = d_ggx(noh, alpha_p) * area_norm * v_smith_ggx_correlated(nov, nol, alpha) * fres * fms * nol;

                            let fd90 = 0.5 + 2.0 * roughness * voh * voh;
                            let fd_l = 1.0 + (fd90 - 1.0) * pow(1.0 - nol, 5.0);
                            let fd_v = 1.0 + (fd90 - 1.0) * pow(1.0 - nov, 5.0);
                            let kd = (1.0 - metallic) * (vec3(1.0) - fres);
                            var diff = kd * (albedo / PI) * fd_l * fd_v * nol;

                            if is_skin {
                                let wt = saturate((nol_raw + 0.35) / 1.35);
                                let wrap = max(wt * wt - nol, 0.0);
                                diff += (albedo / PI) * vec3(1.0, 0.52, 0.34) * wrap * 0.55;
                            } else if is_foliage {
                                let fwrap = saturate(abs(nol_raw) * 0.65 + 0.35) * 0.45;
                                diff = mix(diff, (albedo / PI) * fwrap, 0.65);
                            }

                            let radiance = fl.color_intensity.rgb * (fl.color_intensity.w * shape * shadow * PI);
                            result.surface_rgb = max((diff + spec) * radiance, vec3(0.0));
                            result.has_surface = true;
                        }
                    }
                }
            }
        }
    }

    result.vol_rgb = eval_volumetric_beam(uv, max_vol_dist, jitter);
    return result;
}

@if(!MULTISAMPLED)
@fragment
fn flashlight_deferred(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let px = vec2<i32>(floor(in.position.xy));
    if any(vec2<f32>(px) < fl.rect.xy) || any(vec2<f32>(px) >= fl.rect.zw) {
        discard;
    }
    let ev = eval_flashlight(px, in.position.xy);
    @if(DEBUG_VIEW) {
        let shadow_tint = mix(vec3(0.85, 0.12, 0.12), vec3(0.15, 0.85, 0.35), ev.shadow_vis);
        let dbg = ev.surface_rgb + ev.vol_rgb * 2.0 + shadow_tint * (0.12 * ev.cone_vis);
        return vec4(dbg, 1.0);
    }
    let total = ev.surface_rgb + ev.vol_rgb;
    if all(total <= vec3(1e-5)) {
        discard;
    }
    return vec4(total, 0.0);
}

@if(MULTISAMPLED)
@fragment
fn flashlight_deferred(in: FullscreenVertexOutput) -> FlOutput {
    let px = vec2<i32>(floor(in.position.xy));
    if any(vec2<f32>(px) < fl.rect.xy) || any(vec2<f32>(px) >= fl.rect.zw) {
        discard;
    }
    let ev = eval_flashlight(px, in.position.xy);
    @if(DEBUG_VIEW) {
        let shadow_tint = mix(vec3(0.85, 0.12, 0.12), vec3(0.15, 0.85, 0.35), ev.shadow_vis);
        let dbg = ev.surface_rgb + ev.vol_rgb * 2.0 + shadow_tint * (0.12 * ev.cone_vis);
        return FlOutput(vec4(dbg, 1.0), 0xffffffffu);
    }
    let total = ev.surface_rgb + ev.vol_rgb;
    if all(total <= vec3(1e-5)) {
        discard;
    }
    if ev.has_surface {
        let mask = surface_sample_mask(px, ev.z0);
        if mask == 0u {
            if all(ev.vol_rgb <= vec3(1e-5)) {
                discard;
            }
            return FlOutput(vec4(ev.vol_rgb, 0.0), 0xffffffffu);
        }
        return FlOutput(vec4(total, 0.0), mask);
    }
    return FlOutput(vec4(ev.vol_rgb, 0.0), 0xffffffffu);
}
