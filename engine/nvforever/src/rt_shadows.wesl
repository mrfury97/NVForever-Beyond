// The RT lamp shadows in the main pass (nvforever rt_shadows.rs, docs/design/rt-shadows.md,
// #3009 RT look, slice S1b) [design], an engineering choice, not the original game's.
//
// Imported by bevy_pbr's `apply_pbr_lighting` as rt_shadows/hook.rs patches it, only under the
// shader def NVF_RT_SHADOWS, which only NIF surfaces' main-pass pipelines take (nvf_assets
// nif_material.rs `rt_defs`) in a view whose mesh view bind group holds bindings 58-61 (bevy_pbr
// mesh_view_bindings.rs `NvfRtEffectsBindings`).

@if(NVF_RT_CONTACT_AO) import nvforever::ssao_lighting::nvf_ao_multibounce_linear;

// Binding 58, the view's top level structure, is declared here only (one number, one file:
// nvf-shader-tests slot_table). The pipeline-cache spike (nvf_assets nif_material.wesl, under
// NVF_RT_SPIKE) imports it from this module.
@if((NVF_RT_BOUNCE_CONTACT && !NVF_RT_HALF_CONTACT) || NVF_RT_SPIKE) enable wgpu_ray_query;
@if((NVF_RT_BOUNCE_CONTACT && !NVF_RT_HALF_CONTACT) || NVF_RT_SPIKE) @group(0) @binding(58) var nvf_contact_scene: acceleration_structure;

// Local look experiment: an overhang can be smaller than the bounce grid's spacing.
// Binding 53 traces the opaque geometry at room entry. Direct shadows use a separate
// structure that follows doors and movables. An object moved since entry can therefore
// still give bounce contact at its old pose. Alpha-cut cards are passed through.
@if(NVF_RT_BOUNCE_CONTACT && !NVF_RT_HALF_CONTACT) fn nvf_overhead_block(origin: vec3<f32>, direction: vec3<f32>, reach: f32) -> f32 {
    let dir2 = dot(direction, direction);
    if !(dir2 > 1e-12 && dir2 < 1e30 && reach > 0.15 && reach < 1e6 && all(abs(origin) < vec3<f32>(1e15))) {
        return 0.0;
    }
    var ray: ray_query;
    rayQueryInitialize(&ray, nvf_contact_scene, RayDesc(RAY_FLAG_NONE, 0xffu, 0.15, reach, origin, normalize(direction)));
    while rayQueryProceed(&ray) {}
    let hit = rayQueryGetCommittedIntersection(&ray);
    if hit.kind == RAY_QUERY_INTERSECTION_NONE {
        return 0.0;
    }
    return 1.0 - smoothstep(0.125 * reach, reach, hit.t);
}

// The direct lamp loop resolves the four visibility slots before the diffuse bounce reads
// its contact. The half path takes the matching depth texture's G from those same taps.
@if(NVF_RT_HALF_CONTACT) var<private> nvf_half_blocked: f32;
@if(NVF_RT_CONTACT_AO) var<private> nvf_half_coverage: f32;
@if(NVF_RT_CONTACT_AO) var<private> nvf_contact_albedo: vec3<f32>;
@if(NVF_RT_CONTACT_AO) var<private> nvf_contact_material_ao: vec3<f32>;

@if(NVF_RT_BOUNCE_CONTACT) fn nvf_contact_strength(n: vec3<f32>) -> f32 {
    // The volume supplies the unit normal of the visible side of the triangle.
    // A degenerate triangle can also have no usable fallback normal.
    if !(dot(n, n) >= 1e-8 && dot(n, n) < 1e30) { return 0.0; }
    // Hermite fade between the two limiting slopes (1 - smoothstep).
    let tilt = clamp((abs(n.y) - 0.45) / (0.90 - 0.45), 0.0, 1.0);
    let side = 1.0 - tilt * tilt * (3.0 - 2.0 * tilt);
    return (f32(nvf_rt_slots.counts.w & 255u) / 255.0) * side;
}

@if(NVF_RT_BOUNCE_CONTACT) fn nvf_overhead_visibility(p: vec3<f32>, n: vec3<f32>) -> f32 {
    let strength = nvf_contact_strength(n);
    if !(strength > 0.0) { return 1.0; }
    @if(NVF_RT_HALF_CONTACT) return 1.0 - strength * nvf_half_blocked;
    @if(!NVF_RT_HALF_CONTACT) return nvf_forward_visibility(p, n, nvf_rt_slots.counts.w, strength);
}

// screen includes material AO. Keep that factor on the contact estimate too.
@if(NVF_RT_CONTACT_AO) fn nvf_contact_occlusion(screen: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let strength = nvf_contact_strength(n);
    if !(strength > 0.0 && nvf_half_coverage > 0.0) { return screen; }
    let tune = f32(nvf_rt_slots.counts.w & 255u) / 255.0;
    let weight = nvf_half_coverage * (strength / tune);
    let visibility = 1.0 - strength * nvf_half_blocked;
    let contact = nvf_contact_material_ao * nvf_ao_multibounce_linear(visibility, nvf_contact_albedo);
    @if(NVF_RT_CONTACT_DARKER) let estimate = min(screen, contact);
    @if(!NVF_RT_CONTACT_DARKER) let estimate = contact;
    return screen + weight * (estimate - screen);
}

@if(NVF_RT_BOUNCE_CONTACT && !NVF_RT_HALF_CONTACT) fn nvf_forward_visibility(p: vec3<f32>, n: vec3<f32>, tune: u32, weight: f32) -> f32 {
    let up = normalize(vec3<f32>(0.0, 1.0, 0.0) - n * n.y);
    let side = cross(up, n);
    let origin = p + 0.4 * n;
    let slope = f32((tune >> 8u) & 255u) / 127.5;
    let reach = f32((tune >> 16u) & 255u);
    let pairs = tune >> 24u;
    let central = up + 0.04 * n;
    var blocked = nvf_overhead_block(origin, central, reach);
    if slope > 0.0 {
        // A fixed fan in surface space: no screen-space rotation, temporal history, or
        // random changes as the camera moves. Each wider pair also leans out from the wall.
        for (var i = 1u; i <= pairs; i++) {
            let lateral = slope * f32(i) / f32(pairs);
            let outward = central + 0.65625 * lateral * n;
            blocked += nvf_overhead_block(origin, outward - lateral * side, reach);
            blocked += nvf_overhead_block(origin, outward + lateral * side, reach);
        }
        blocked /= f32(1u + 2u * pairs);
    }
    return 1.0 - weight * blocked;
}

struct NvfRtSlots {
    // The slots' clustered-light indices (0xffffffff: none).
    lamps: vec4<u32>,
    // x: slots resolved; y: K; z: the mode (0 off, 1 hard shadows, 2 the slots' debug view); w: packed bounce contact tuning.
    counts: vec4<u32>,
    // xy: the half-resolution size this frame's RT pass wrote (0: it did not run this frame: fully
    // lit); zw: the main pass's viewport origin.
    size: vec4<u32>,
}

@group(0) @binding(59) var<uniform> nvf_rt_slots: NvfRtSlots;
// The slots' visibility (rgba: slots 0-3, 1 lit, 0 in shadow) and the pass's view distances,
// both half resolution.
@group(0) @binding(60) var nvf_rt_visibility_texture: texture_2d<f32>;
@group(0) @binding(61) var nvf_rt_depth_texture: texture_2d<f32>;

const NVF_RT_NONE: u32 = 0xffffffffu;

// Whether the shadows act (F6 not at off).
fn nvf_rt_on() -> bool {
    return nvf_rt_slots.counts.z != 0u;
}

// Whether the slots' debug view is drawn (F6).
fn nvf_rt_debug() -> bool {
    return nvf_rt_slots.counts.z == 2u;
}

// The slot of a clustered light, 4 for none (or while the shadows are off).
fn nvf_rt_slot_of(light_id: u32) -> u32 {
    if !nvf_rt_on() {
        return 4u;
    }
    for (var k = 0u; k < 4u; k = k + 1u) {
        if nvf_rt_slots.lamps[k] == light_id && light_id != NVF_RT_NONE {
            return k;
        }
    }
    return 4u;
}

// The slots' visibility at a fragment of the main pass (`frag`: its frame coordinates; `dist`:
// its view distance), upsampled from the half-resolution pass: of the four texels around it those
// whose own distance agrees with the fragment's, by their bilinear weights. Fully lit where no
// pass ran at this size, or where no texel agrees (an edge, a shape the pass did not see).
fn nvf_rt_visibility(frag: vec2<f32>, dist: f32) -> vec4<f32> {
    @if(NVF_RT_HALF_CONTACT) nvf_half_blocked = 0.0;
    @if(NVF_RT_CONTACT_AO) nvf_half_coverage = 0.0;
    let size = vec2<i32>(nvf_rt_slots.size.xy);
    if size.x <= 0 || size.y <= 0 || any(vec2<i32>(textureDimensions(nvf_rt_visibility_texture)) != size)
        || any(vec2<i32>(textureDimensions(nvf_rt_depth_texture)) != size) {
        return vec4<f32>(1.0);
    }
    // Texel i holds the main pass's pixel 2i, centre 2i + 0.5 (from the viewport's origin): the
    // fragment at r is at (r - 0.5) / 2 in texels (rt_shadows pass.rs `texel_at`).
    let at = (frag - vec2<f32>(nvf_rt_slots.size.zw) - vec2<f32>(0.5)) * 0.5;
    let base = vec2<i32>(floor(at));
    let part = at - floor(at);
    let tolerance = max(0.02 * dist, 2.0);
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    @if(NVF_RT_HALF_CONTACT) var contact_weight = 0.0;
    for (var j = 0; j < 2; j = j + 1) {
        for (var i = 0; i < 2; i = i + 1) {
            let t = clamp(base + vec2<i32>(i, j), vec2<i32>(0), size - vec2<i32>(1));
            @if(!NVF_RT_HALF_CONTACT) let d = textureLoad(nvf_rt_depth_texture, t, 0).x;
            @if(NVF_RT_HALF_CONTACT) let depth_contact = textureLoad(nvf_rt_depth_texture, t, 0);
            @if(NVF_RT_HALF_CONTACT) let d = depth_contact.x;
            let w = select(1.0 - part.x, part.x, i == 1) * select(1.0 - part.y, part.y, j == 1) + 1e-4;
            @if(NVF_RT_HALF_CONTACT) let bilinear = select(1.0 - part.x, part.x, i == 1) * select(1.0 - part.y, part.y, j == 1);
            // A tighter gate on contact prevents the bar lip's distance from blending into
            // its facade. A negative G is an unreliable reconstructed normal: omit that tap.
            // The legacy contact resolve counted skipped horizontal taps (0) as open.
            @if(NVF_RT_HALF_CONTACT && NVF_RT_CONTACT_AO) let valid_contact = depth_contact.y > 0.0;
            @if(NVF_RT_HALF_CONTACT && !NVF_RT_CONTACT_AO) let valid_contact = depth_contact.y >= 0.0;
            @if(NVF_RT_HALF_CONTACT) let supports_contact = bilinear > 1e-6 && d > 0.0 && valid_contact && abs(d - dist) <= max(0.75, 0.002 * dist);
            @if(NVF_RT_HALF_CONTACT) if supports_contact {
                contact_weight += bilinear;
                let blocked = select(depth_contact.y, 0.0, depth_contact.y == 2.0);
                nvf_half_blocked += bilinear * blocked;
            }
            if d > 0.0 && abs(d - dist) <= tolerance {
                sum += w * textureLoad(nvf_rt_visibility_texture, t, 0);
                weight += w;
            }
        }
    }
    @if(NVF_RT_HALF_CONTACT) if contact_weight > 0.0 {
        nvf_half_blocked /= contact_weight;
    }
    @if(NVF_RT_CONTACT_AO) nvf_half_coverage = min(contact_weight, 1.0);
    if weight <= 0.0 {
        return vec4<f32>(1.0);
    }
    return clamp(sum / weight, vec4<f32>(0.0), vec4<f32>(1.0));
}

// The debug view's colour of a fragment's visibility: slots 0-2 as red, green and blue, slot 3
// as brightness; white where every slot's lamp reaches it unshadowed or does not reach it.
fn nvf_rt_debug_colour(v: vec4<f32>) -> vec3<f32> {
    return v.xyz * (0.5 + 0.5 * v.w);
}
