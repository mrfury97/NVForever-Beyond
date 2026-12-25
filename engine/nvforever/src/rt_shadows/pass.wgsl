enable wgpu_ray_query;

// The RT lamp shadows' visibility pass (rt_shadows/pass.rs, slice S1b) [design]: per texel of half
// the main pass's resolution, after the depth prepass, the surface the prepass holds there (its
// position from the depth, its normal from the depths around it, lifted along it), and for each of
// the view's slotted lamps whose light reaches it, faces it (conservatively: the depth's normal is
// not the shading normal) and lies in its cone, one ray to the lamp, ended a little short of it so
// that the lamp's own fixture does not shadow it. Hard: the first hit ends the ray; candidates of the
// alpha-tested geometry are held against their cutoff as the bounce light holds them (nvf-rtgi-live
// kernel.wgsl `alpha`, `solid`, in plain floats). Writes the slots' visibility (1 lit, 0 shadow) and
// the texel's view distance, which the main pass upsamples by (rt_shadows.wesl).
//
// Slice S2: the structure is the effects' own (effects.rs: the static copy, the fixtures, each shape
// that may move as an instance where it is now) under a mask that leaves the fixtures out, or the
// bounce light's own under 0xff where the effects have none. A candidate's primitive in the room's
// tables is its structure's geometry's first (the geometry table, `firsts`, from the instance's
// custom data) plus its number in the geometry.
//
// DEPTH_TEXTURE is replaced by `texture_depth_2d` or `texture_depth_multisampled_2d` (its sample 0).

const FACE: u32 = 21u;
const MATERIAL_WORDS: u32 = 17u;
const NONE: u32 = 0xffffffffu;
const UV_ZERO: u32 = 0x80000000u;
// The slots: choose.rs `K`, the times pass.rs writes the lamp block (tests.rs holds the two equal).
const K: u32 = 4u;
// effects.rs `HOUSING_BIT`, `MASK_SLOT` and light_shadows.rs `FIXTURE_MARGIN` (ALC's per-lamp rule).
const HOUSING_BIT: u32 = 8388608u;
const HOUSING_MARGIN: f32 = 16.0;
const MASK_SLOT: u32 = 16u;

struct Pass {
    // The inverse of the prepass's own clip_from_world: its projection jittered as Bevy jitters it
    // (TAA, DLSS, FSR) by the main pass's viewport.
    world_from_clip: mat4x4<f32>,
    // The view_from_world row that gives a point's view z.
    view_z: vec4<f32>,
    // xyz: the eye; w: the lift a unit of distance.
    eye: vec4<f32>,
    // xy: the half-resolution size; zw: the main pass's.
    size: vec4<u32>,
    // xy: the main pass's viewport origin in the depth texture (and the frame); z: the shadow rays'
    // instance mask; w: 0.
    origin: vec4<u32>,
    // x: the triangles of the opaque geometry; y, z: where the textures and the vertex colours begin
    // in `data`; w: the end gap, units.
    room: vec4<u32>,
    // Per slot: (position, reach; 0 none), then (the spot's direction, the cosine of its outer
    // half angle; -2 a point light).
    lamps: array<vec4<f32>, 8>,
}

@group(0) @binding(0) var scene: acceleration_structure;
@group(0) @binding(1) var<storage, read> faces: array<u32>;
@group(0) @binding(2) var<storage, read> data: array<u32>;
@group(0) @binding(3) var<storage, read> texels: array<u32>;
@group(0) @binding(4) var<uniform> params: Pass;
@group(0) @binding(5) var depth: DEPTH_TEXTURE;
@group(0) @binding(6) var visibility: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(7) var distances: texture_storage_2d<r32float, write>;
// Rays, alpha candidates and housings' candidates (a housing's primitives are all candidates), summed
// over the frames (render.rs reads them now and then).
@group(0) @binding(8) var<storage, read_write> counts: array<atomic<u32>, 3>;
// Of each structure's geometries, the first primitive (effects.rs `Layout`).
@group(0) @binding(9) var<storage, read> firsts: array<u32>;
// Of each housing (a small unmarked shape beside a lamp; effects.rs `housing_row`): its world-to-local
// rows, its box's centre, its transform's scale and its box's half sides scaled.
@group(0) @binding(10) var<storage, read> housings: array<vec4<f32>>;

// How far `lamp` lies outside housing `h`'s box (effects.rs `housing_gap`, ALC's box test).
fn housing_gap(h: u32, lamp: vec3<f32>) -> f32 {
    let b = h * 6u;
    let p = vec4<f32>(lamp, 1.0);
    let local = vec3<f32>(dot(housings[b], p), dot(housings[b + 1u], p), dot(housings[b + 2u], p)) - housings[b + 3u].xyz;
    return length(max(abs(local) * housings[b + 4u].xyz - housings[b + 5u].xyz, vec3<f32>(0.0)));
}

var<workgroup> rays_here: atomic<u32>;
var<workgroup> candidates_here: atomic<u32>;
var<workgroup> housings_here: atomic<u32>;

fn df(i: u32) -> f32 {
    return bitcast<f32>(data[i]);
}

fn ff(i: u32) -> f32 {
    return bitcast<f32>(faces[i]);
}

fn wrap(i: i32, n: i32, how: u32) -> i32 {
    if how == 0u {
        return ((i % n) + n) % n;
    }
    if how == 1u {
        let m = ((i % (2 * n)) + 2 * n) % (2 * n);
        return min(m, 2 * n - 1 - m);
    }
    return clamp(i, 0, n - 1);
}

fn texel_alpha(at: u32) -> f32 {
    return f32((texels[at >> 2u] >> (8u * (at & 3u))) & 255u) / 255.0;
}

// Whether an alpha-tested triangle is solid at barycentrics `b` (kernel.wgsl `solid`).
fn solid(tri: u32, b: vec2<f32>) -> bool {
    if tri >= arrayLength(&faces) / FACE {
        return true;
    }
    let w = vec3<f32>(1.0 - b.x - b.y, b.x, b.y);
    let f = tri * FACE;
    let material = faces[f] & 0x7fffffffu;
    let textures_at = params.room.y;
    let colors_at = params.room.z;
    let words = arrayLength(&data);
    if textures_at > colors_at || colors_at > words || material >= textures_at / MATERIAL_WORDS || faces[f + 1u] >= (words - colors_at) / 12u {
        return true;
    }
    let m = material * MATERIAL_WORDS;
    let c = params.room.z + faces[f + 1u] * 12u;
    var a = dot(vec3<f32>(df(c + 3u), df(c + 7u), df(c + 11u)), w) * df(m + 3u);
    let texture = data[m + 11u];
    if texture != NONE && texture < (colors_at - textures_at) / 8u {
        let t = textures_at + texture * 8u;
        let dims = vec2<u32>(data[t + 1u], data[t + 2u]);
        let base = data[t];
        if any(dims == vec2<u32>(0u)) || any(dims > vec2<u32>(16384u)) {
            return a >= df(m + 7u);
        }
        let last = dims.x * dims.y - 1u;
        if last > NONE - base || ((base + last) >> 2u) >= arrayLength(&texels) {
            return a >= df(m + 7u);
        }
        var uv = vec2<f32>(0.0);
        if (faces[f] & UV_ZERO) == 0u {
            let u = dot(vec3<f32>(ff(f + 14u), ff(f + 16u), ff(f + 18u)), w);
            let v = dot(vec3<f32>(ff(f + 15u), ff(f + 17u), ff(f + 19u)), w);
            uv = vec2<f32>(df(m + 4u) * u + df(m + 5u) * v + df(m + 6u), df(m + 8u) * u + df(m + 9u) * v + df(m + 10u));
        }
        let size = vec2<i32>(dims);
        let bits = data[t + 6u];
        let at = uv * vec2<f32>(size) - vec2<f32>(0.5);
        let low = floor(at);
        let part = at - low;
        let x0 = wrap(i32(low.x), size.x, bits & 3u);
        let x1 = wrap(i32(low.x) + 1, size.x, bits & 3u);
        let y0 = wrap(i32(low.y), size.y, (bits >> 2u) & 3u) * size.x;
        let y1 = wrap(i32(low.y) + 1, size.y, (bits >> 2u) & 3u) * size.x;
        let s = mix(
            mix(texel_alpha(base + u32(y0 + x0)), texel_alpha(base + u32(y0 + x1)), part.x),
            mix(texel_alpha(base + u32(y1 + x0)), texel_alpha(base + u32(y1 + x1)), part.x),
            part.y,
        );
        a = a * s;
    }
    return a >= df(m + 7u);
}

// The prepass's depth at the main pass's pixel `p` (relative to the viewport's origin).
fn depth_at(p: vec2<i32>) -> f32 {
    return textureLoad(depth, p + vec2<i32>(params.origin.xy), 0);
}

// Of the two neighbours along an axis, the one whose view distance is nearer the texel's (rt_shadows
// pass.rs `nearer_neighbour`): the surface's own across a silhouette. +1 or -1; 0 where neither
// holds a surface.
fn nearer(dist: f32, minus: f32, plus: f32, minus_ok: bool, plus_ok: bool) -> i32 {
    if !minus_ok && !plus_ok {
        return 0;
    }
    if !minus_ok {
        return 1;
    }
    if !plus_ok {
        return -1;
    }
    return select(-1, 1, abs(plus - dist) < abs(minus - dist));
}

fn view_dist(w: vec3<f32>) -> f32 {
    return -dot(params.view_z, vec4<f32>(w, 1.0));
}

// The neighbour of `p` one pixel along `step`, its world position, and whether it holds a surface.
struct Neighbour {
    world: vec3<f32>,
    ok: bool,
}

fn neighbour(p: vec2<i32>, step: vec2<i32>, full: vec2<i32>) -> Neighbour {
    let q = p + step;
    if any(q < vec2<i32>(0)) || any(q >= full) {
        return Neighbour(vec3<f32>(0.0), false);
    }
    let d = depth_at(q);
    if !(d > 1e-7) || first_person(d) {
        return Neighbour(vec3<f32>(0.0), false);
    }
    let w = world_at(q, d);
    let vd = view_dist(w);
    // 60000 units of view distance: past it the neighbour counts as no sample (fully lit); the main
    // pass takes the darker of this and the shadow map, which still applies there [design, #8340].
    if !(vd > 0.0 && vd < 60000.0 && all(abs(w) < vec3<f32>(1e15))) {
        return Neighbour(vec3<f32>(0.0), false);
    }
    return Neighbour(w, true);
}

// The share of the depth range the first-person shapes (the arms and weapon in view) are squeezed
// into, [1 - share, 1] (reverse z): nvf_assets first_person_depth.wesl, the same value as
// nif_material.rs `FIRST_PERSON_DEPTH_SHARE` (tests.rs holds the two the same).
const FIRST_PERSON_DEPTH_SHARE: f32 = 0.015625;

// A first-person shape's depth: its world position is not where it is drawn, so no ray is traced
// from it and it is no neighbour's surface; the texel is left lit, as nothing drawn (#8342).
fn first_person(d: f32) -> bool {
    return d > 1.0 - FIRST_PERSON_DEPTH_SHARE;
}

// The world position of the main pass's pixel `p` (relative to its viewport's origin) at depth `d`.
fn world_at(p: vec2<i32>, d: f32) -> vec3<f32> {
    let uv = (vec2<f32>(p) + vec2<f32>(0.5)) / vec2<f32>(params.size.zw);
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let w = params.world_from_clip * ndc;
    return w.xyz / w.w;
}

// HALF_CONTACT_FUNCTIONS

@compute @workgroup_size(8, 8)
fn visibility_pass(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    if local == 0u {
        atomicStore(&rays_here, 0u);
        atomicStore(&candidates_here, 0u);
        atomicStore(&housings_here, 0u);
        // HALF: atomicStore(&contact_here, 0u);
    }
    workgroupBarrier();
    let inside = id.x < params.size.x && id.y < params.size.y;
    var rays = 0u;
    var candidates = 0u;
    var housing_candidates = 0u;
    if inside {
        let full = vec2<i32>(params.size.zw);
        let p = min(vec2<i32>(id.xy) * 2, full - vec2<i32>(1));
        let d = depth_at(p);
        var vis = vec4<f32>(1.0);
        var dist = 0.0;
        // HALF: var contact = -1.0;
        // Reverse depth: 0 is nothing drawn; a near-zero depth overflows world_at. The position and
        // its view distance are worked out before the one branch, so the lamp block below sits where
        // it did before #8340 (its comment: the shape is not to change without a run on that driver);
        // what a tiny depth gives is computed and then refused. Past 60000 units of view distance the
        // texel is left lit and its distance 0 (nothing drawn): the main pass takes the darker of
        // this and the shadow map, which still applies there [design, #8340].
        let world = world_at(p, d);
        let raw_dist = -dot(params.view_z, vec4<f32>(world, 1.0));
        if d > 1e-7 && !first_person(d) && raw_dist > 0.0 && raw_dist < 60000.0 && all(abs(world) < vec3<f32>(1e15)) {
            dist = raw_dist;
            // The normal from the neighbour on each axis whose distance is nearer the texel's (the
            // texel's own surface across a silhouette), each difference taken along +x and +y.
            let xl = neighbour(p, vec2<i32>(-1, 0), full);
            let xr = neighbour(p, vec2<i32>(1, 0), full);
            let yu = neighbour(p, vec2<i32>(0, -1), full);
            let yd = neighbour(p, vec2<i32>(0, 1), full);
            let sx = nearer(dist, view_dist(xl.world), view_dist(xr.world), xl.ok, xr.ok);
            let sy = nearer(dist, view_dist(yu.world), view_dist(yd.world), yu.ok, yd.ok);
            let wx = select(world - xl.world, xr.world - world, sx > 0);
            let wy = select(world - yu.world, yd.world - world, sy > 0);
            var n = cross(wx, wy);
            if sx == 0 || sy == 0 {
                n = vec3<f32>(0.0);
            }
            let n2 = dot(n, n);
            let ok = n2 > 1e-12 && n2 < 1e30;
            // A normal that is not usable is 0 (the select drops what normalize gives for it).
            n = select(vec3<f32>(0.0), normalize(n), ok);
            if dot(n, params.eye.xyz - world) < 0.0 {
                n = -n;
            }
            // Contact needs a reliable plane for its near-tangent rays. Skip unresolved
            // silhouette samples; the main pass drops their negative G during the resolve.
            // HALF: if params.origin.w != 0u && ok && abs(dot(params.view_z.xyz, wx)) <= max(0.75, 0.002 * dist) && abs(dot(params.view_z.xyz, wy)) <= max(0.75, 0.002 * dist) {
            // HALF:     contact = half_contact(world, n, params.origin.w);
            // HALF: }
            let origin = world + n * (0.5 + dist * params.eye.w);
            // The lamps, one block a slot and no loop over them [observed]: on a Radeon 780M under AMD's
            // own Vulkan driver (26.8.1 and 26.11.2, LLPC) the game crashed natively in amdvlk64.dll in
            // every form of this lamp loop tried (the unchanged `for` with four `continue`s 7 of 7 and
            // more before, `loop`/`continuing` 3 of 3, the `for` with its exits folded into one
            // condition 1 of 3). The diagnostic variant `unrolled` (a start-up rewrite of the kernel
            // text behind a debug switch on a local branch; the same code lines as this block written
            // once a slot) ran 18 of 18 (two rooms, the lamp shadows, the Pronounced look's contact
            // rays, both together); then this kernel's own text ran 14 of 14 there (driver 26.11.2,
            // runs of 30 s: the saloon with either row and both, Doc Mitchell's house with the lamp
            // shadows). What was varied is the lamp loop alone: its `ray_query` declared in the loop's
            // body, the slot index in the cull mask and in `vis[k]`. The contact kernel
            // (half_contact.wgsl) has its own `for` around ray queries (`pairs` of them: 2 with the
            // Pronounced look's values, rt_settings.rs `LOOKS`) and ran in those runs without a crash.
            // [hypothesis] the driver's compiler fails
            // on something in the lamp loop's shape; which part is not known. A `for` or `loop` must
            // not come back here without running it on that driver.
            // pass.rs `shader_text` writes the block between the two marker lines once per slot
            // (`choose::K` of them), its `k` made the slot's own; the file as it stands is slot 0's alone.
            // LAMP_SLOTS_BEGIN
            {
                let k = 0u;
                let lamp = params.lamps[2u * k];
                let cone = params.lamps[2u * k + 1u];
                let to = lamp.xyz - origin;
                let len = length(to);
                // The condition holds only where len >= 1e-3: every ray cast has `to / len`. A NaN
                // length casts no ray; pass.rs `lamp_words` writes reach 0 for a non-finite or
                // non-positive range or position, so only a NaN origin could give one.
                let dir = to / max(len, 1e-3);
                // In reach, not too near; conservative: only a surface clearly turned away is left lit
                // (the lamp's own N.L takes it away there); in the spot's cone.
                if lamp.w > 0.0 && len < lamp.w && len >= 1e-3 && !(ok && dot(n, dir) < -0.25) && !(cone.w > -1.5 && dot(-dir, cone.xyz) < cone.w) {
                    let end = max(len - min(f32(params.room.w), 0.5 * len), 0.0);
                    var rq: ray_query;
                    // The slot's own bit beside the shadow rays' mask: a movable that is a housing of
                    // this slot's lamp carries the other slots' bits alone (effects.rs `mask_of`).
                    rayQueryInitialize(&rq, scene, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, params.origin.z | (MASK_SLOT << k), 0.0, end, origin, dir));
                    rays += 1u;
                    while rayQueryProceed(&rq) {
                        let c = rayQueryGetCandidateIntersection(&rq);
                        if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
                            // The static copy with housings: its geometries' count first, their firsts,
                            // then each geometry's housing (none: 0xffffffff). A housing's primitives are
                            // all candidates: passed by a ray toward the lamp it sits at, met by any other.
                            let seg = c.instance_custom_data & (HOUSING_BIT - 1u);
                            var first = 0u;
                            var keep = true;
                            if (c.instance_custom_data & HOUSING_BIT) != 0u {
                                let count = firsts[seg];
                                first = firsts[seg + 1u + c.geometry_index];
                                let h = firsts[seg + 1u + count + c.geometry_index];
                                if h != NONE {
                                    keep = housing_gap(h, lamp.xyz) > HOUSING_MARGIN;
                                    housing_candidates += 1u;
                                } else {
                                    candidates += 1u;
                                }
                            } else {
                                first = firsts[seg + c.geometry_index];
                                candidates += 1u;
                            }
                            if keep {
                                let tri = first + c.primitive_index;
                                if tri < params.room.x || solid(tri, c.barycentrics) {
                                    rayQueryConfirmIntersection(&rq);
                                }
                            }
                        }
                    }
                    if rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE {
                        vis[k] = 0.0;
                    }
                }
            }
            // LAMP_SLOTS_END
        }
        textureStore(visibility, vec2<i32>(id.xy), vis);
        textureStore(distances, vec2<i32>(id.xy), vec4<f32>(dist, 0.0, 0.0, 0.0));
    }
    // HALF: if contact_rays > 0u { atomicAdd(&contact_here, contact_rays); }
    if rays > 0u {
        atomicAdd(&rays_here, rays);
    }
    if candidates > 0u {
        atomicAdd(&candidates_here, candidates);
    }
    if housing_candidates > 0u {
        atomicAdd(&housings_here, housing_candidates);
    }
    workgroupBarrier();
    if local == 0u {
        atomicAdd(&counts[0], atomicLoad(&rays_here));
        atomicAdd(&counts[1], atomicLoad(&candidates_here));
        atomicAdd(&counts[2], atomicLoad(&housings_here));
        // HALF: atomicAdd(&counts[3], atomicLoad(&contact_here));
    }
}
