// Screen-space reflections on authored materials (#6151, slice S3; nvforever
// surface_buffer/reflect.rs, docs/design/graphics-enhanced.md §3.28 "The reader") [design]:
// NVForever's own, not a fact about the original. One full-screen triangle after the opaque
// pass, the surface buffer's first-sample resolve and the skin pass, before the transmissive
// pass, drawn with additive blending into the view's main colour attachment (on a multisampled
// view into the samples of the pixel that lie on sample 0's surface, `same_surface`, so its
// resolve gains that share of the change).
//
// For each pixel the NIF main pass marked (nvf_assets surface_buffer.wesl: a mark above 0, an
// authored material that read the view's reflection cube) with a perceptual roughness under the
// reach (`ssr.params.y`): its position from the depth prepass, the view vector reflected about
// the buffer's world normal, a march of the depth prepass along it (`march`), and where it hits,
// the opaque picture there, blurred by the reflection's cone (`opaque`: a copy of the main
// texture taken just before this pass, the samples resolved into it on a multisampled view, with
// a mip pyramid of 2x2 averages; `hit_level` picks the level). What the forward shading added for
// the cube along the same direction (`cube_term`: Bevy's own inputs, environment_map.wesl, at the
// roughness's own level, so a rough pixel compares a blurred screen with a blurred cube) is
// replaced by the hit by the same weight:
//
//     picture += trust x W x (hit - cube_term)
//
// with W the buffer's weight squared back (the split-sum weight, the specular occlusion, the
// ambient occlusion's factor on the cube's light as the lighting applied it, the holes'
// edge and this pixel's fog share: the post-lighting step's secant from black to white, exact
// indoors and with the fog off, an approximation outdoors, nvf_assets surface_buffer.wesl
// `nvf_surface_fog_share`) and cube_term = the cube's
// radiance x Bevy's intensity for the view x the view's exposure, as the forward shading wrote it
// (the hit is a picture value, after the exposure, so the exposure goes with the cube's term).
// So at full trust the pixel holds what it had without the cube's light plus W x hit, never less
// for a hit at or above 0; a guard still keeps the change from taking the picture below 0. A
// miss, or a pixel the pass leaves out, adds nothing (discarded). Under the self-test
// (`ssr.flags.x`) the hit is replaced by cube_term itself, every pixel of the main pass is drawn
// and each adds exactly zero: the picture must come out bit-for-bit as without the pass
// (surface_reflections_check.wesl counts the pixels that changed).
//
// A view with a temporal filter of its own (temporal anti-aliasing, an upscaler) draws the change
// straight (`trace_reflections`): its jitter averages what varies pixel to pixel. A view without
// one draws it in two passes: `trace_deferred` writes each traced pixel's change before its own
// weight, the march's start stratified over 3 x 3 pixels (`stratum`, fixed from frame to frame),
// into a texture, and `filter_reflections` adds to each traced pixel the edge-aware mean of its
// 3 x 3 (`filter_weight`) times its own share and W.

import bevy_render::view::View;
import bevy_render::maths::quat_rotate;
import nvf_assets::surface_buffer::{nvf_surface_decode_normal, nvf_surface_mark, nvf_surface_weight, MARK_NONE, MARK_PROBES};
import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;

struct Ssr {
    // x: the roughness under which the pass is at full strength, y: the roughness from which it
    // adds nothing (the reach; surface_buffer/reflect.rs `ReflectionReach::cut`), z: Bevy's
    // intensity for the view's cube (EnvironmentMapLight::intensity, light_probes.intensity_for_view),
    // w: the trust kept where room probes may have been read (mark 2, `PROBE_TRUST`).
    params: vec4<f32>,
    // The view cube's rotation as Bevy hands it to the forward shading (light_probes.view_rotation:
    // the inverse of EnvironmentMapLight::rotation).
    rotation: vec4<f32>,
    // x: 1 under the self-test; y: the cube's smallest specular mip level (its levels - 1, Bevy's
    // smallest_specular_mip_level_for_view); z: 1 on a view without temporal anti-aliasing (the
    // march's start stratified, `stratum`, and the change filtered, `filter_reflections`); w: 1
    // under Physical lighting (the forward shading's roughness floor is then
    // PHYSICAL_ROUGHNESS_FLOOR, `perceptual_roughness_to_roughness`).
    flags: vec4<u32>,
}

@group(0) @binding(0) var<uniform> view: View;
@if(MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED) @group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var surface_0: texture_2d<f32>;
@group(0) @binding(3) var surface_1: texture_2d<f32>;
@group(0) @binding(4) var opaque: texture_2d<f32>;
@group(0) @binding(5) var cube: texture_cube<f32>;
@group(0) @binding(6) var cube_sampler: sampler;
@group(0) @binding(7) var<uniform> ssr: Ssr;
// Linear within and between the pyramid's levels, clamped at the edges.
@group(0) @binding(8) var opaque_sampler: sampler;
// On a multisampled view, the buffer's target 0 with its samples (`surface_0` holds sample 0
// alone): which samples of an edge pixel lie on sample 0's surface (`same_surface`).
@if(MULTISAMPLED) @group(0) @binding(9) var surface_0_samples: texture_multisampled_2d<f32>;
// The filter (`filter_reflections`, a view without temporal anti-aliasing): each traced pixel's
// change before its own weight (`trace_deferred`: rgb, trust x cone x (hit - cube term); a 1 where
// traced, a miss included; 0 where not), single-sample at the view's size.
@if(FILTER && !MULTISAMPLED) @group(0) @binding(9) var changes: texture_2d<f32>;
@if(FILTER && MULTISAMPLED) @group(0) @binding(10) var changes: texture_2d<f32>;

// The pass's output: the change, and on a multisampled view the samples it goes to.
struct Output {
    @location(0) colour: vec4<f32>,
    @if(MULTISAMPLED)
    @builtin(sample_mask) mask: u32,
}

// The march (surface_buffer/reflect.rs holds the same numbers and tests them): STEPS steps along
// the reflected ray in view space, the first FIRST units long, each GROWTH times the one before
// (about 6,550 units in all), then REFINE halvings of the step that went behind the depth. A
// sample counts as a hit when the ray is behind the depth there by less than THICKNESS_STEP times
// the step plus THICKNESS_UNITS, and only while the ray has been seen in front of a world surface
// (the origin counts) since it last went behind one by the thickness or more.
const STEPS: i32 = 28;
const FIRST: f32 = 8.0;
const GROWTH: f32 = 1.2;
const REFINE: i32 = 4;
const THICKNESS_STEP: f32 = 1.5;
const THICKNESS_UNITS: f32 = 16.0;
// The trust's fades (surface_buffer/reflect.rs `trust`): the hit's distance from the picture's
// edge (in UV), the ray's slope toward the camera (view-space z of the unit direction), the
// share of the march spent and the depth gap at the hit over the thickness of the last halving's
// interval.
const EDGE_FADE: f32 = 0.08;
const FACING_START: f32 = 0.2;
const FACING_END: f32 = 0.6;
const MARCH_FADE_START: f32 = 0.6;
const GAP_FADE_START: f32 = 0.5;
// The blur (`hit_level`): the reflection's cone has a half-angle whose tangent is CONE_SCALE
// times Bevy's roughness (perceptual squared); its width at the hit, in pixels, picks the
// pyramid's level (log2). The leak guard (`guarded_level`) holds the level to what the hit's
// surface around it allows: the four corners of a footprint lie on the hit's surface when none is
// more than LEAK_TOLERANCE of the hit's depth away, the sky or the first-person shapes; the level
// is the highest whose reach (`level_reach`) is clear, found continuously (out level by level, at
// most GUARD_STEPS, then GUARD_HALVINGS halvings between the last clear level and the first that
// is not), so neighbouring hits get neighbouring levels. A cone wider than the pyramid's top
// level by CONE_FADE levels is not trusted at all.
const CONE_SCALE: f32 = 1.0;
const LEAK_TOLERANCE: f32 = 0.05;
const CONE_FADE: f32 = 2.0;
const GUARD_STEPS: i32 = 8;
const GUARD_HALVINGS: i32 = 3;
// The texels of level n reach PROBE_SCALE x 2^n pixels from the hit on each axis (a bilinear read
// there takes the texels around the hit, each 2^n pixels wide; surface_buffer/reflect.rs
// `level_reach`).
const PROBE_SCALE: f32 = 1.5;
// The ray against the surface it leaves (surface_buffer/reflect.rs `above_trust`, `on_own_plane`):
// the surface's geometric normal comes from the prepass depth around the pixel (`depth_normal`),
// not from the buffer's normal, which a normal map tips. A ray under that plane is not marched,
// and the trust fades in over a cosine of ABOVE_FADE above it (about 3 degrees). A sample whose
// surface lies within PLANE_UNITS + PLANE_SHARE x the origin's distance + PLANE_SLOPE x its own
// distance from the origin of the origin's plane is the origin's own surface: never a hit.
const ABOVE_FADE: f32 = 0.05;
const PLANE_UNITS: f32 = 0.5;
const PLANE_SHARE: f32 = 0.002;
const PLANE_SLOPE: f32 = 0.02;
// A neighbour the geometric normal does not take (off the rectangle, the sky, a first-person shape).
const NO_SIDE: f32 = 1.0e30;
// An axis whose two neighbours both lie behind the pixel in depth (or both before it), the nearer's
// depth jump more than RIDGE_SLOPE x the sideways step to it at the pixel's depth (about one
// pixel's width there), is a ridge (`ridge`): the buffer's normal.
const RIDGE_SLOPE: f32 = 1.0;
// The filter on a view without temporal anti-aliasing (`filter_reflections`; surface_buffer/
// reflect.rs `filter_weight`): a 3 x 3 binomial kernel over the traced pixels, each neighbour
// weighted down to nothing as its view depth leaves the pixel's by FILTER_DEPTH of it (from half
// that), as its normal leaves the pixel's (from 1 down to SAME_SURFACE_COS) and as its perceptual
// roughness leaves the pixel's by FILTER_ROUGHNESS (from half that: its change holds the cube's
// term at its own roughness's level and the hit at its own cone's); and left out where its point
// is off the pixel's plane (`on_plane`).
const FILTER_DEPTH: f32 = 0.03;
const FILTER_ROUGHNESS: f32 = 0.1;
// A multisampled view (`same_surface`): a sample of the pixel takes the change only where its
// target 0 has a mark and a normal within this cosine of sample 0's (about 26 degrees).
const SAME_SURFACE_COS: f32 = 0.9;

// A hit of the march: where it is (UV in the main pass's rectangle), how far along the ray, the
// view-space depth of the surface hit (the depth prepass there), and the trust of the march's
// terms (0: none).
struct Hit {
    uv: vec2<f32>,
    t: f32,
    z: f32,
    trust: f32,
}

// The depth prepass at a pixel (sample 0 on a multisampled view, as every reader takes it).
fn depth_at(p: vec2<i32>) -> f32 {
    return textureLoad(depth, p, 0);
}

// A world surface: not the sky (0) and not the first-person arms and weapon, whose depth is
// squeezed into the nearest share of the range (first_person_depth.wesl; water.wesl's march
// skips them the same way).
fn is_world_depth(d: f32) -> bool {
    return d > 0.0 && d <= 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

// The pixel of the main pass's rectangle under view-space point `p` and its UV in the rectangle.
fn project(p: vec3<f32>) -> vec2<f32> {
    let clip = view.clip_from_view * vec4(p, 1.0);
    let ndc = clip.xy / clip.w;
    return vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn pixel_of(uv: vec2<f32>) -> vec2<i32> {
    let size = view.main_pass_viewport.zw;
    return vec2<i32>(view.main_pass_viewport.xy + clamp(uv * size, vec2(0.0), size - 1.0));
}

// Where sample `s` of `count` lies in its pixel, from its top left corner in pixels (y down): the
// standard sample locations (surface_buffer/reflect.rs `standard_location`) [documented: the
// Vulkan specification, Multisampling, "Standard Sample Locations", Vulkan-Docs
// chapters/primsrast.adoc; the same pattern as Direct3D's standard one; hypothesis: wgpu's other
// back ends place their samples so too]; the centre for a count it does not list.
fn standard_location(count: u32, s: u32) -> vec2<f32> {
    var two = array<vec2<f32>, 2>(vec2(0.75, 0.75), vec2(0.25, 0.25));
    var four = array<vec2<f32>, 4>(vec2(0.375, 0.125), vec2(0.875, 0.375), vec2(0.125, 0.625), vec2(0.625, 0.875));
    var eight = array<vec2<f32>, 8>(vec2(0.5625, 0.3125), vec2(0.4375, 0.6875), vec2(0.8125, 0.5625), vec2(0.3125, 0.1875), vec2(0.1875, 0.8125), vec2(0.0625, 0.4375), vec2(0.6875, 0.9375), vec2(0.9375, 0.0625));
    if count == 2u {
        return two[min(s, 1u)];
    }
    if count == 4u {
        return four[min(s, 3u)];
    }
    if count == 8u {
        return eight[min(s, 7u)];
    }
    return vec2(0.5);
}

// Where sample 0, whose depth every reader takes, lies from its pixel's centre: off the centre on
// a multisampled view (in the standard 4x pattern an eighth of a pixel left and three eighths up).
fn sample_0_offset() -> vec2<f32> {
    var offset = vec2(0.0);
    @if(MULTISAMPLED) offset = standard_location(textureNumSamples(depth), 0u) - 0.5;
    return offset;
}

// The view-space point of pixel `p` (in the target) at prepass depth `d`, at sample 0's place in
// the pixel (its depth is sample 0's).
fn position_at(p: vec2<i32>, d: f32) -> vec3<f32> {
    return point_at(vec2<f32>(p) + 0.5 + sample_0_offset(), d);
}

// The view-space point at `xy` in the target (pixels) at prepass depth `d`.
fn point_at(xy: vec2<f32>, d: f32) -> vec3<f32> {
    let uv = (xy - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;
    let ndc = vec2(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let h = view.view_from_clip * vec4(ndc, d, 1.0);
    return h.xyz / h.w;
}

// One neighbour of pixel `p` for the geometric normal, `step` away: the difference from `o` (xyz)
// and its size in depth (w), or NO_SIDE in w where it is off the rectangle or not a world surface.
fn side(o: vec3<f32>, p: vec2<i32>, step: vec2<i32>) -> vec4<f32> {
    let q = p + step;
    let start = vec2<i32>(view.main_pass_viewport.xy);
    let end = start + vec2<i32>(view.main_pass_viewport.zw);
    if any(q < start) || any(q >= end) {
        return vec4(0.0, 0.0, 0.0, NO_SIDE);
    }
    let d = depth_at(q);
    if !is_world_depth(d) {
        return vec4(0.0, 0.0, 0.0, NO_SIDE);
    }
    let v = position_at(q, d) - o;
    return vec4(v, abs(v.z));
}

// Whether an axis's two neighbours (`side`) of origin `o` both lie on the same side of it in depth,
// the nearer's depth jump steeper than RIDGE_SLOPE against the sideways step to it: the pixel is a
// ridge or a feature one pixel wide (a rail before a wall, both neighbours the wall), and neither
// neighbour is on its surface (surface_buffer/reflect.rs `depth_normal`). The step is measured at
// the origin's depth (the neighbour taken along its own view ray to it: one pixel's width there),
// not between the two points, whose sideways distance off the screen's centre grows with the jump
// itself. On a plane the two lie on opposite sides; on a gently curved surface at its nearest
// pixel on the same side at a slope of about the step over twice the radius.
fn ridge(o: vec3<f32>, a: vec4<f32>, b: vec4<f32>) -> bool {
    if max(a.w, b.w) >= NO_SIDE || a.z * b.z <= 0.0 {
        return false;
    }
    let near = select(b, a, a.w <= b.w);
    let q = o + near.xyz;
    return near.w > RIDGE_SLOPE * length(q.xy * (o.z / q.z) - o.xy);
}

// The geometric normal at pixel `p` (view space, facing the eye) from the prepass depth
// (surface_buffer/reflect.rs `depth_normal`, its CPU mirror): on each axis the neighbour nearer
// `o` in depth, so at an edge the other surface is not taken; `fallback` (the buffer's normal in
// view space) where an axis has no neighbour, where it is a ridge (`ridge`: both neighbours across
// an edge, so the nearer would not be on the pixel's surface either) or the two differences are
// parallel.
fn depth_normal(p: vec2<i32>, o: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let right = side(o, p, vec2(1, 0));
    let left = side(o, p, vec2(-1, 0));
    let down = side(o, p, vec2(0, 1));
    let up = side(o, p, vec2(0, -1));
    if min(right.w, left.w) >= NO_SIDE || min(down.w, up.w) >= NO_SIDE {
        return fallback;
    }
    if ridge(o, right, left) || ridge(o, down, up) {
        return fallback;
    }
    let dx = select(-left.xyz, right.xyz, right.w <= left.w);
    let dy = select(-up.xyz, down.xyz, down.w <= up.w);
    let c = cross(dx, dy);
    if dot(c, c) <= 1.0e-12 * dot(dx, dx) * dot(dy, dy) {
        return fallback;
    }
    let n = normalize(c);
    return select(n, -n, dot(n, o) > 0.0);
}

// Whether pixel `p`'s surface (at prepass depth `d`) is the origin's own: within the tolerance of
// the plane through `o` with normal `n` (surface_buffer/reflect.rs `on_own_plane`).
fn on_own_plane(p: vec2<i32>, d: f32, o: vec3<f32>, n: vec3<f32>) -> bool {
    return on_plane(position_at(p, d), o, n);
}

// Whether view-space point `q` lies on the plane through `o` with normal `n`, within the tolerance
// (surface_buffer/reflect.rs `on_own_plane`).
fn on_plane(q: vec3<f32>, o: vec3<f32>, n: vec3<f32>) -> bool {
    return abs(dot(q - o, n)) <= PLANE_UNITS + PLANE_SHARE * (-o.z) + PLANE_SLOPE * distance(q, o);
}

// Bevy's conversions, as environment_map.wesl and pbr_lighting.wesl write them (vendored
// bevy_pbr; surface_buffer/reflect.rs tests that their text there is unchanged). Under Physical
// lighting the forward shading's floor is PHYSICAL_ROUGHNESS_FLOOR in place of Bevy's 0.089
// (lights/display_shader.rs `ROUGHNESS_FLOOR_EDIT`; #8336), so the cube's direction and the cone
// are those it took.
const PHYSICAL_ROUGHNESS_FLOOR: f32 = 0.045;

fn perceptual_roughness_to_roughness(perceptual_roughness: f32) -> f32 {
    let clamped = clamp(perceptual_roughness, select(0.089, PHYSICAL_ROUGHNESS_FLOOR, ssr.flags.w != 0u), 1.0);
    return clamped * clamped;
}

// The largest finite half float (IEEE 754 binary16): `changes` and the HDR target are half floats.
const HALF_MAX: f32 = 65504.0;

// `v` as a half float holds it: a part that is not finite (an infinity or a NaN in the picture or
// the cube) is 0, the rest held within HALF_MAX (#8336). Without it, an overflowed part reached
// `changes` as an infinity, the filter's mean made a NaN of +inf and -inf, and `finish` added it
// to the picture. The test is on the bits (exponent all ones), which no compiler folds away as it
// may `x != x`. Finite values within the range are returned unchanged.
fn finite_half(v: vec3<f32>) -> vec3<f32> {
    let finite = (bitcast<vec3<u32>>(v) & vec3(0x7f800000u)) != vec3(0x7f800000u);
    return select(vec3(0.0), clamp(v, vec3(-HALF_MAX), vec3(HALF_MAX)), finite);
}

fn radiance_sample_direction(N: vec3<f32>, R: vec3<f32>, roughness: f32) -> vec3<f32> {
    let smoothness = saturate(1.0 - roughness);
    let lerp_factor = smoothness * (sqrt(smoothness) + roughness);
    return mix(N, R, lerp_factor);
}

// How much to trust a hit (surface_buffer/reflect.rs `trust`, its CPU mirror): `uv` the hit in
// the rectangle, `dz` the ray's view-space z (toward the camera above 0), `spent` the share of
// the march's steps taken, `gap` the depth gap at the hit over the thickness there.
fn trust(uv: vec2<f32>, dz: f32, spent: f32, gap: f32) -> f32 {
    let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    return smoothstep(0.0, EDGE_FADE, edge)
        * (1.0 - smoothstep(FACING_START, FACING_END, dz))
        * (1.0 - smoothstep(MARCH_FADE_START, 1.0, spent))
        * (1.0 - smoothstep(GAP_FADE_START, 1.0, gap));
}

// The march: from view-space point `o` along unit direction `d`, `n` the geometric normal of the
// surface it leaves (`depth_normal`; the ray is above its plane). The origin counts as in front:
// a surface the ray meets within its first step (a rail standing on the traced top, a vise's base)
// can be hit; the origin's own surface never is (`on_own_plane`).
// `j` the march's stratum (0, or `stratum` on a view without temporal anti-aliasing): the samples
// lie at T(i + 1 - j) of the march's sum T(x) = FIRST (GROWTH^x - 1) / (GROWTH - 1), so j = 0 is
// the march of a view with temporal anti-aliasing and a j in 0..1 puts each sample within its
// step (surface_buffer/reflect.rs `march_positions`).
fn march(o: vec3<f32>, d: vec3<f32>, n: vec3<f32>, j: f32) -> Hit {
    var none: Hit;
    // Reverse infinite z: distance along the view axis = near / depth.
    let near = view.clip_from_view[3][2];
    let shrink = pow(GROWTH, -j);
    var t0 = 0.0;
    var t = select(FIRST * (GROWTH * shrink - 1.0) / (GROWTH - 1.0), FIRST, j == 0.0);
    var stride = t;
    var next = FIRST * GROWTH * shrink;
    var seen_front = true;
    for (var i = 0; i < STEPS; i++) {
        let p = o + d * t;
        if p.z >= -near {
            return none;
        }
        let uv = project(p);
        if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
            return none;
        }
        let pixel = pixel_of(uv);
        let scene = depth_at(pixel);
        let ray_z = -p.z;
        let thickness = stride * THICKNESS_STEP + THICKNESS_UNITS;
        // One sample (surface_buffer/reflect.rs `march_sample`, its CPU mirror). The sky and the
        // first-person shapes are never hit and say nothing of the ray (it is not "in front" of
        // them): the ray passes on (behind the gun it finds nothing it can show and so misses).
        // In front of a world surface, the ray is seen in front; behind it by the thickness or
        // more, it passed behind something and must be seen in front again before a hit;
        // behind it by less, once seen in front, it hits, unless what is there is the origin's own
        // surface (then it neither hits nor changes what the ray was seen as).
        let world = is_world_depth(scene);
        // How far the ray is behind the depth there (in front below 0).
        let behind = ray_z - near / select(1.0, scene, world);
        if world && behind <= 0.0 {
            seen_front = true;
        } else if world && behind >= thickness {
            seen_front = false;
        } else if world && seen_front && !on_own_plane(pixel, scene, o, n) {
            var lo = t0;
            var hi = t;
            // The halvings take a midpoint as the coarse samples do (surface_buffer/reflect.rs
            // `refine`): behind a world surface that is not the origin's own pulls the hit back;
            // the origin's own surface (a concave one curving up within the tolerance) does not.
            for (var k = 0; k < REFINE; k++) {
                let m = 0.5 * (lo + hi);
                let pm = o + d * m;
                let qm = pixel_of(project(pm));
                let sm = depth_at(qm);
                if is_world_depth(sm) && -pm.z > near / sm && !on_own_plane(qm, sm, o, n) {
                    hi = m;
                } else {
                    lo = m;
                }
            }
            let ph = o + d * hi;
            let uh = project(ph);
            let ph_pixel = pixel_of(uh);
            let sh = depth_at(ph_pixel);
            // The gap is measured against the thickness of the last halving's interval, not the
            // coarse step's (`hit_gap`): a ray crossing a surface within that interval is behind
            // it by about the interval at most; one that was already behind it before (passing
            // behind the near face of an edge whose underside is off the screen) is far more, and
            // is not trusted.
            let fine = (hi - lo) * THICKNESS_STEP + THICKNESS_UNITS;
            // The surface's depth there, divided only where it is the world's (`behind` above: a
            // depth of 0, the sky, is never divided by, though `select` evaluates both sides).
            let zh = near / select(1.0, sh, is_world_depth(sh));
            let gap = select(1.0, max(-ph.z - zh, 0.0) / fine, is_world_depth(sh));
            // The share spent counts the steps before this one, so the last step's trust is
            // small, not 0 (`march_spent`).
            // The hit's depth is the surface's there (the depth prepass), not the ray's, which
            // overshoots it by up to the gap: the leak guard compares the footprint with it.
            return Hit(uh, hi, select(-ph.z, zh, is_world_depth(sh)), trust(uh, d.z, f32(i) / f32(STEPS), gap));
        }
        t0 = t;
        stride = next;
        next *= GROWTH;
        t += stride;
    }
    return none;
}

// The march's stratum for pixel `p` on a view without temporal anti-aliasing (surface_buffer/
// reflect.rs `stratum`): one of nine, laid as a 3 x 3 tile, so every 3 x 3 window of pixels (the
// filter's) holds each stratum once. Fixed, not a random of the frame: a still view without a
// temporal filter does not shimmer.
fn stratum(p: vec2<i32>) -> f32 {
    var order = array<u32, 9>(0u, 7u, 3u, 6u, 5u, 2u, 4u, 1u, 8u);
    let q = vec2<u32>(max(p, vec2(0))) % 3u;
    return (f32(order[q.x + 3u * q.y]) + 0.5) / 9.0;
}

// Whether the depth at `p` (clamped to the rectangle) is the hit's surface: a world surface
// within LEAK_TOLERANCE of view-space depth `z`.
fn on_surface(p: vec2<f32>, z: f32) -> bool {
    let start = view.main_pass_viewport.xy;
    let q = clamp(p, start, start + view.main_pass_viewport.zw - 1.0);
    let d = depth_at(vec2<i32>(q));
    let near = view.clip_from_view[3][2];
    return is_world_depth(d) && abs(near / d - z) <= LEAK_TOLERANCE * z;
}

// How far a trilinear read at `level` reaches from the hit, in pixels on each axis
// (surface_buffer/reflect.rs `level_reach`, its CPU mirror): at n + f it takes 1 - f of level n,
// reaching PROBE_SCALE x 2^n, and f of level n + 1, reaching twice that; the reach is the share
// weighted sum, continuous and rising with the level, the texels' own at a whole level.
fn level_reach(level: f32) -> f32 {
    let n = floor(level);
    return PROBE_SCALE * exp2(n) * (1.0 + level - n);
}

// Whether the four corners `r` pixels from `centre` on each axis lie on the surface at depth `z`.
fn clear_at(centre: vec2<f32>, r: f32, z: f32) -> bool {
    return on_surface(centre + vec2(-r, -r), z) && on_surface(centre + vec2(r, -r), z) && on_surface(centre + vec2(-r, r), z) && on_surface(centre + vec2(r, r), z);
}

// The leak guard (surface_buffer/reflect.rs `guarded_level`, its CPU mirror): `level` (the cone's,
// at most the top) where its reach is clear; else the highest level whose reach is clear, found
// out from the hit level by level (1, 2, ... up to the first not clear) and then by GUARD_HALVINGS
// halvings between the last clear level and that one, so the level follows the distance to the
// nearest depth edge in steps of 1 / 2^GUARD_HALVINGS of a level, never below 0.
fn guarded_level(level: f32, centre: vec2<f32>, z: f32) -> f32 {
    if level <= 0.0 || clear_at(centre, level_reach(level), z) {
        return max(level, 0.0);
    }
    var lo = 0.0;
    var hi = ceil(level);
    for (var k = 1; k <= GUARD_STEPS; k++) {
        if f32(k) >= hi {
            break;
        }
        if !clear_at(centre, level_reach(f32(k)), z) {
            hi = f32(k);
            break;
        }
        lo = f32(k);
    }
    for (var h = 0; h < GUARD_HALVINGS; h++) {
        let mid = 0.5 * (lo + hi);
        if clear_at(centre, level_reach(mid), z) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    return min(level, lo);
}

// The pyramid's level for a hit (x) and the cone's own level before the pyramid's top and the
// leak guard (y): the cone's width at the hit in pixels, for Bevy's `roughness`.
fn hit_level(hit: Hit, roughness: f32) -> vec2<f32> {
    let focal_px = view.clip_from_view[1][1] * view.main_pass_viewport.w * 0.5;
    let width = 2.0 * hit.t * CONE_SCALE * roughness * focal_px / max(hit.z, 1.0e-3);
    let wanted = log2(max(width, 1.0));
    let top = f32(textureNumLevels(opaque) - 1u);
    let centre = view.main_pass_viewport.xy + hit.uv * view.main_pass_viewport.zw;
    return vec2(guarded_level(min(wanted, top), centre, hit.z), wanted);
}

// The samples of the pixel that take its change, on a multisampled view (surface_buffer/
// reflect.rs `same_surface_mask` is the CPU mirror): sample 0, whose surface was traced, and
// every other sample whose target 0 has a mark and a normal within SAME_SURFACE_COS of `n0`,
// sample 0's. The pass runs once a pixel; without this every sample would take sample 0's
// change, and at an edge the samples on another surface (an object standing on the traced one, a
// shape without data) would be darkened or lit by a reflection that is not theirs. The depth
// alone cannot tell them apart where an object touches the surface; the normal can. The normal
// alone cannot part a face parallel to the traced one (the top of a vise's base plate, of a rail
// standing on the traced top); the depth can: each sample's point, at its own place in the pixel
// (`standard_location`) with its own depth, must lie on sample 0's plane (`on_plane`, the
// geometric normal from the depth, `depth_normal`; surface_buffer/reflect.rs
// `same_surface_mask_planar`). The limit [hypothesis, not checked on any back end but Vulkan's
// documented pattern]: on a back end or GPU whose samples lie elsewhere in the pixel, each point
// is placed up to a pixel off where its depth was taken, so on a sloped surface it lies off sample
// 0's plane by that offset times the slope; past the tolerance a sample of the traced triangle is
// left out (its share of the change lost at that edge pixel, nothing added where it should not
// be). Not changed without a run that shows it.
@if(MULTISAMPLED) fn same_surface(pixel: vec2<i32>, n0: vec3<f32>) -> u32 {
    var mask = 1u;
    let count = min(textureNumSamples(surface_0_samples), 32u);
    let o = position_at(pixel, depth_at(pixel));
    let plane = depth_normal(pixel, o, normalize((view.view_from_world * vec4(n0, 0.0)).xyz));
    for (var s = 1u; s < count; s++) {
        let t = textureLoad(surface_0_samples, pixel, i32(s));
        if nvf_surface_mark(t) != MARK_NONE && dot(nvf_surface_decode_normal(t.rg), n0) >= SAME_SURFACE_COS {
            let ds = textureLoad(depth, pixel, i32(s));
            if is_world_depth(ds) && on_plane(point_at(vec2<f32>(pixel) + standard_location(count, s), ds), o, plane) {
                mask |= 1u << s;
            }
        }
    }
    return mask;
}

// The pass's output for a change: every sample on a single-sample view; on a multisampled one
// the samples in `mask`.
fn output(change: vec3<f32>, mask: u32) -> Output {
    var out: Output;
    out.colour = vec4(change, 0.0);
    @if(MULTISAMPLED) out.mask = mask;
    return out;
}

// What a pixel's trace found (`trace`): whether it is traced at all (a mark, under the reach, a
// world surface), its share by roughness and mark (`amount`), its weight W and normal, and the
// reflection's change before them, `delta` = trust x cone x (hit - cube term) (0 for a miss); the
// hit's trust (with the cone's) and the level read, for the developer view.
struct Traced {
    traced: bool,
    delta: vec3<f32>,
    amount: f32,
    W: vec3<f32>,
    N: vec3<f32>,
    trust: f32,
    level: f32,
}

// The share a pixel takes by its roughness and mark (surface_buffer/reflect.rs `amount`).
fn amount_at(perceptual_roughness: f32, mark: u32) -> f32 {
    var amount = 1.0 - smoothstep(ssr.params.x, ssr.params.y, perceptual_roughness);
    // A room probe may have taken the place of the view's cube here (mark 2): the cube's term is
    // then not exactly what was added, so the change is held back.
    return amount * select(1.0, ssr.params.w, mark == MARK_PROBES);
}

// The trace of the pixel at `position` (its centre in the target), the march's stratum `j`.
fn trace(position: vec2<f32>, j: f32) -> Traced {
    var out: Traced;
    let pixel = vec2<i32>(position);
    let t0 = textureLoad(surface_0, pixel, 0);
    let mark = nvf_surface_mark(t0);
    let perceptual_roughness = t0.b;
    let d = depth_at(pixel);
    if mark == MARK_NONE || perceptual_roughness >= ssr.params.y || !is_world_depth(d) {
        return out;
    }
    out.traced = true;
    // The position, normal and view vector the forward shading had, in world space (Bevy's R =
    // reflect(-V, N), pbr_functions.wesl), and the ray in view space for the march. The position
    // is sample 0's, where its depth was taken (`position_at`; until S3's fourth fix round the
    // pixel's centre with sample 0's depth).
    let o = position_at(pixel, d);
    let world = (view.world_from_view * vec4(o, 1.0)).xyz;
    let N = nvf_surface_decode_normal(t0.rg);
    out.N = N;
    let V = normalize(view.world_position - world);
    let R = reflect(-V, N);
    // The cube's term the forward shading added along this direction: environment_map.wesl's
    // `compute_radiances` for the view's cube (its direction, level and intensity), times the
    // view's exposure (pbr_functions.wesl, the indirect light's).
    var dir = radiance_sample_direction(N, R, perceptual_roughness_to_roughness(perceptual_roughness));
    dir = quat_rotate(ssr.rotation, dir);
    dir.z = -dir.z;
    let level = perceptual_roughness * f32(ssr.flags.y);
    let cube_term = finite_half(textureSampleLevel(cube, cube_sampler, dir, level).rgb * ssr.params.z * view.exposure);
    out.W = nvf_surface_weight(textureLoad(surface_1, pixel, 0));
    out.amount = amount_at(perceptual_roughness, mark);
    let d_view = normalize((view.view_from_world * vec4(R, 0.0)).xyz);
    // The surface's geometric normal from the depth (the buffer's normal is the normal-mapped
    // one): a ray under its plane is not marched, and one just above it is trusted less.
    let n_geometric = depth_normal(pixel, o, normalize((view.view_from_world * vec4(N, 0.0)).xyz));
    let above = dot(d_view, n_geometric);
    var hit: Hit;
    if d_view.z < FACING_END && above > 0.0 {
        hit = march(o, d_view, n_geometric, j);
        hit.trust *= smoothstep(0.0, ABOVE_FADE, above);
    }
    if hit.trust <= 0.0 && ssr.flags.x == 0u {
        // A miss: the change is 0 (the self-test goes on, adding exactly 0 all the same).
        return out;
    }
    // The hit's colour at the cone's level, and less trust where the cone is wider than the
    // pyramid's top level. On a single-sample view `opaque` is cropped to `main_pass_viewport`,
    // so `hit.uv` indexes it directly (clamped to [0, 1] by the sampler); on a multisampled view
    // `opaque` is the full resolved target.
    let levels = hit_level(hit, perceptual_roughness_to_roughness(perceptual_roughness));
    let top = f32(textureNumLevels(opaque) - 1u);
    let cone = 1.0 - smoothstep(top, top + CONE_FADE, levels.y);
    @if(!MULTISAMPLED) let texel = hit.uv;
    @if(MULTISAMPLED) let texel = (view.main_pass_viewport.xy + hit.uv * view.main_pass_viewport.zw) / vec2<f32>(textureDimensions(opaque));
    var colour = finite_half(textureSampleLevel(opaque, opaque_sampler, texel, levels.x).rgb);
    // The self-test: the hit is the cube's term itself (the very value taken away), so the change
    // is exactly zero whatever the march, the level, the blur or the filter found.
    if ssr.flags.x != 0u {
        colour = cube_term;
    }
    out.trust = hit.trust * cone;
    out.level = levels.x;
    // Both within HALF_MAX, their difference may not be: held again for `changes`.
    out.delta = finite_half(out.trust * (colour - cube_term));
    return out;
}

// The picture before this pass at target `pixel` (the copy's level 0): on a single-sample view
// the copy starts at `view.main_pass_viewport.xy`; on a multisampled view it covers the full
// resolved target.
fn opaque_picture(pixel: vec2<i32>) -> vec3<f32> {
    @if(!MULTISAMPLED) return textureLoad(opaque, pixel - vec2<i32>(view.main_pass_viewport.xy), 0).rgb;
    @if(MULTISAMPLED) return textureLoad(opaque, pixel, 0).rgb;
}

// The output for a pixel's `change`: held so it never takes the picture below zero, to the
// samples on the traced surface.
fn finish(pixel: vec2<i32>, change: vec3<f32>, N: vec3<f32>) -> Output {
    // A guard, not the fix: the change never takes the picture below zero (surface_buffer/
    // reflect.rs `added`). W holds every factor the forward shading put on the cube's light, the
    // ambient occlusion's too, so the picture less the cube's share is never negative and a hit
    // of zero leaves at least that; what this catches is only a mismatch left (the 10-bit normal
    // and roughness, a room probe read in place of the cube). The picture is the copy's level 0
    // at the pixel (on a multisampled view the samples' average). Under the self-test the change
    // is zero and so is what this returns: max(0, -picture) is 0 (or -0, which adds nothing) for
    // a picture at or above 0. Both are held finite first (`finite_half`): a NaN in either would
    // otherwise pass through `max` into the picture.
    let picture = finite_half(opaque_picture(pixel));
    var mask = 0xffffffffu;
    @if(MULTISAMPLED) mask = same_surface(pixel, N);
    return output(max(finite_half(change), -picture), mask);
}

// Whether the fragment at `position` lies outside the main pass's rectangle.
fn outside(position: vec2<f32>) -> bool {
    let rect_start = view.main_pass_viewport.xy;
    return any(position < rect_start) || any(position >= rect_start + view.main_pass_viewport.zw);
}

// A view with temporal anti-aliasing: the change of each pixel straight into the picture (the
// march not stratified; the view's own temporal filter smooths what varies pixel to pixel).
@fragment
fn trace_reflections(@builtin(position) position: vec4<f32>) -> Output {
    let self_test = ssr.flags.x != 0u;
    if outside(position.xy) {
        discard;
    }
    let found = trace(position.xy, 0.0);
    if !found.traced || (found.trust <= 0.0 && !self_test) {
        // Nothing to trace, or a miss. The self-test draws it all the same, adding zero, so the
        // blend and the resolve are checked on every pixel (and every sample).
        if self_test {
            return output(vec3(0.0), 0xffffffffu);
        }
        discard;
    }
    let pixel = vec2<i32>(position.xy);
    return finish(pixel, found.amount * found.W * found.delta, found.N);
}

// A view without temporal anti-aliasing, first pass: each traced pixel's `delta` (a miss's 0
// included) and a 1 into `changes` (cleared to 0), the march's start stratified.
@fragment
fn trace_deferred(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if outside(position.xy) {
        discard;
    }
    let found = trace(position.xy, select(0.0, stratum(vec2<i32>(position.xy)), ssr.flags.z != 0u));
    if !found.traced {
        discard;
    }
    return vec4(found.delta, 1.0);
}

// The filter's weight of a neighbour (surface_buffer/reflect.rs `filter_weight`, its CPU mirror):
// `z` and `zq` the pixel's and the neighbour's view depths, `cos` the cosine between their normals,
// `r` and `rq` their perceptual roughnesses.
fn filter_weight(z: f32, zq: f32, cos: f32, r: f32, rq: f32) -> f32 {
    return (1.0 - smoothstep(0.5 * FILTER_DEPTH, FILTER_DEPTH, abs(zq - z) / z)) * smoothstep(SAME_SURFACE_COS, 1.0, cos)
        * (1.0 - smoothstep(0.5 * FILTER_ROUGHNESS, FILTER_ROUGHNESS, abs(rq - r)));
}

// A view without temporal anti-aliasing, second pass: each traced pixel takes the weighted mean
// of the `delta` of the traced pixels in its 3 x 3 (binomial 1 2 1, by `filter_weight` and the
// plane: so not across a depth edge, a crease or a step to a parallel face, nor from a pixel of
// another roughness or one the reach leaves out), times its own share and
// weight, into the picture; the self-test draws every pixel, adding zero.
@if(FILTER) @fragment
fn filter_reflections(@builtin(position) position: vec4<f32>) -> Output {
    let self_test = ssr.flags.x != 0u;
    if outside(position.xy) {
        discard;
    }
    let pixel = vec2<i32>(position.xy);
    let own = textureLoad(changes, pixel, 0);
    if own.a <= 0.0 {
        if self_test {
            return output(vec3(0.0), 0xffffffffu);
        }
        discard;
    }
    let t0 = textureLoad(surface_0, pixel, 0);
    let N = nvf_surface_decode_normal(t0.rg);
    let filtered = filter_mean(pixel, own.rgb, N, t0.b);
    let change = amount_at(t0.b, nvf_surface_mark(t0)) * nvf_surface_weight(textureLoad(surface_1, pixel, 0)) * filtered;
    return finish(pixel, change, N);
}

// The filter's mean at traced pixel `pixel` (its own change `own`, its buffer normal `N` and
// perceptual roughness `r`, from the target 0 its caller has already read): the
// weighted mean of the changes of the traced pixels in its 3 x 3 (surface_buffer/reflect.rs
// `filtered`, its CPU mirror). A neighbour must also lie on the pixel's plane (the geometric
// normal from the depth, as the march's): a face parallel to the pixel's a step above it passes
// the depth and the normal (a vise's base plate 2 units above the bench top at 150 units is 1.3 %
// nearer, inside FILTER_DEPTH's full weight) but not the plane.
@if(FILTER) fn filter_mean(pixel: vec2<i32>, own: vec3<f32>, N: vec3<f32>, r: f32) -> vec3<f32> {
    let near = view.clip_from_view[3][2];
    let d = depth_at(pixel);
    let z = near / d;
    let o = position_at(pixel, d);
    let plane = depth_normal(pixel, o, normalize((view.view_from_world * vec4(N, 0.0)).xyz));
    let start = vec2<i32>(view.main_pass_viewport.xy);
    let end = start + vec2<i32>(view.main_pass_viewport.zw);
    var sum = vec3(0.0);
    var weight = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = pixel + vec2(x, y);
            if any(q < start) || any(q >= end) {
                continue;
            }
            let c = textureLoad(changes, q, 0);
            let dq = depth_at(q);
            if c.a <= 0.0 || !is_world_depth(dq) {
                continue;
            }
            let tq = textureLoad(surface_0, q, 0);
            let nq = nvf_surface_decode_normal(tq.rg);
            let w = f32((2 - abs(x)) * (2 - abs(y))) * filter_weight(z, near / dq, dot(N, nq), r, tq.b);
            // A neighbour that weighs nothing is skipped, not added times 0 (0 x a change that
            // overflowed the texture's half floats is not 0).
            if w <= 0.0 || !on_plane(position_at(q, dq), o, plane) {
                continue;
            }
            sum += w * c.rgb;
            weight += w;
        }
    }
    return select(own, sum / weight, weight > 0.0);
}

// The developer view (surface_buffer/reflect.rs `VIEW_AID`, `NVF_PLAY_DEBUG_SSR_VIEW`): per pixel
// what the pass found, into the view's own texture (cleared to 0; drawn over the screen after the
// post-processing, surface_reflections_view.wesl, and counted): red the hit's trust (with the
// cone's), green the level read over the pyramid's top, blue 1 where the guard holds the change
// (the pixel's change, the filter's mean on a view without temporal anti-aliasing, would take the
// picture below zero), else 0.25 for a miss and 0 for a hit; alpha 1 where traced. A pixel not
// traced: dark purple, alpha 0. The same trace as the pass's (the same stratum), drawn again.
@fragment
fn trace_view(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if outside(position.xy) {
        discard;
    }
    let pixel = vec2<i32>(position.xy);
    let found = trace(position.xy, select(0.0, stratum(pixel), ssr.flags.z != 0u));
    if !found.traced {
        return vec4(0.12, 0.0, 0.12, 0.0);
    }
    var delta = found.delta;
    @if(FILTER) delta = filter_mean(pixel, found.delta, found.N, textureLoad(surface_0, pixel, 0).b);
    let change = finite_half(found.amount * found.W * delta);
    let clamped = any(change < -finite_half(opaque_picture(pixel)));
    let top = max(f32(textureNumLevels(opaque) - 1u), 1.0);
    let hit = found.trust > 0.0;
    return vec4(found.trust, select(0.0, found.level / top, hit), select(select(0.25, 0.0, hit), 1.0, clamped), 1.0);
}
