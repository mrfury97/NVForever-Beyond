// The bounce light of a probe volume (nvforever rtgi_volume.rs, docs/design/rtgi-volume.md,
// #3009): what a fragment's ambient light becomes where the view has a volume [design], an
// engineering choice, not the original game's.
//
// Imported by bevy_pbr's `apply_pbr_lighting` (patched in by rtgi_volume/hook.rs `HOOK_EDITS`)
// and by nvf_assets nif_material.wesl, both only with the shader def NVF_RTGI_VOLUME, which
// only NIF surfaces' pipelines take (nif_material.rs `reads_rtgi_volume`) in a view whose mesh
// view bind group holds bindings 47-49 (bevy_pbr mesh_view_bindings.rs
// `NvfRtgiVolumeBindings`).
//
// The texture holds four slabs along z, each of the grid's dimensions with a texel of zeros
// all around: (C0, m), (Cx, m v), (Cy, 0), (Cz, 0), everything times m, which is 1 at a point
// that counts and 0 at one that does not (rtgi-volume.md "The texture"). Four filtered reads,
// all of explicit level, so they need no uniform control flow. The exterior window's volume
// (`sky.x` 1) has the sky moments in the last two alphas, (Cy, m S0) and (Cz, m S_up)
// (rtgi-volume.md "The exterior window"); a room's has 0 there, and its light never reads them.

@if(NVF_RT_BOUNCE_CONTACT) import nvforever::rt_shadows::nvf_overhead_visibility;
@if(NVF_RT_BOUNCE_CONTACT && NVF_RT_CONTACT_AO) import nvforever::rt_shadows::nvf_contact_occlusion;

struct NvfRtgiVolume {
    // xyz: the first point that is not of the shell (Bevy's world, game units); w: 1 / spacing.
    origin: vec4<f32>,
    // xyz: the grid's points, without the shell; w: how far a read is moved off the surface.
    dimensions: vec4<f32>,
    // xyz: 1 / the texture's sides; w: a slab's texels along z.
    atlas: vec4<f32>,
    // pay, least, thin (the support taken as all there is), pull.
    fit: vec4<f32>,
    // b, g, share (0 the stock light, 1 all of the new one), the view (F8, a developer's: 0
    // the light, 1 the bounce alone, 2 k).
    light: vec4<f32>,
    // Strength of the directional spill experiment, zero for the faithful read.
    direction: f32,
    // NVForever exterior sky (#3009 exterior S3): on (0 a room's volume, 1 the exterior
    // window's), the strength of the sky's removal, the gain on its bounce (the sun's), the
    // look's openness (how much of the bounce is added where the sky is seen, 0..1).
    sky: vec4<f32>,
    // Under Physical lighting (`nvf_rtgi_physical`), the last field: the floor (the part of the
    // cube's diffuse light kept where the volume has support), the bounce's gain, 0, 0.
    physical: vec4<f32>,
}

@group(0) @binding(47) var<uniform> nvf_rtgi: NvfRtgiVolume;
@group(0) @binding(48) var nvf_rtgi_texture: texture_3d<f32>;
@group(0) @binding(49) var nvf_rtgi_sampler: sampler;

// The triangle's normal, of either side and any length (`nvf_rtgi_face`).
var<private> nvf_rtgi_face_normal: vec3<f32>;

// The filtered support (c0's alpha) of the last read, 0 outside the shell (`nvf_rtgi_physical`).
var<private> nvf_rtgi_support: f32 = 0.0;

// What the light took last (the linear bounce B, and k), for the views (`nvf_rtgi_view`).
var<private> nvf_rtgi_taken: vec4<f32>;
var<private> nvf_rtgi_lit: bool = false;

// Keeps the triangle's normal from the world position's derivatives: called by the fragment
// shader before anything is discarded.
fn nvf_rtgi_face(p: vec3<f32>) {
    nvf_rtgi_face_normal = cross(dpdx(p), dpdy(p));
}

struct NvfRtgiRead {
    // The irradiance, clamped after the filter.
    e: vec3<f32>,
    // The light around.
    v: f32,
}

// The read at `p` with the geometric normal `g`, unit and on the side the camera sees, and
// the shading normal `n`. Outside the shell all is zero.
fn nvf_rtgi_read(p: vec3<f32>, g: vec3<f32>, n: vec3<f32>) -> NvfRtgiRead {
    nvf_rtgi_support = 0.0;
    let q = (p + nvf_rtgi.dimensions.w * g - nvf_rtgi.origin.xyz) * nvf_rtgi.origin.w;
    if !(all(q > vec3(-1.0)) && all(q < nvf_rtgi.dimensions.xyz)) {
        nvf_rtgi_sky_moments = vec3(0.0);
        return NvfRtgiRead(vec3(0.0), 0.0);
    }
    let t = q + 1.5;
    let slab = vec3(0.0, 0.0, nvf_rtgi.atlas.w);
    let c0 = textureSampleLevel(nvf_rtgi_texture, nvf_rtgi_sampler, t * nvf_rtgi.atlas.xyz, 0.0);
    nvf_rtgi_support = c0.a;
    let cx = textureSampleLevel(nvf_rtgi_texture, nvf_rtgi_sampler, (t + slab) * nvf_rtgi.atlas.xyz, 0.0);
    let cy = textureSampleLevel(nvf_rtgi_texture, nvf_rtgi_sampler, (t + 2.0 * slab) * nvf_rtgi.atlas.xyz, 0.0);
    let cz = textureSampleLevel(nvf_rtgi_texture, nvf_rtgi_sampler, (t + 3.0 * slab) * nvf_rtgi.atlas.xyz, 0.0);
    // The exterior window's sky moments, of the same four reads (kept aside; a room's light
    // never reads them).
    nvf_rtgi_sky_moments = vec3(c0.a, cy.a, cz.a);
    let w = 1.0 / max(c0.a, nvf_rtgi.fit.z);
    let e = max(w * (c0.rgb + cx.rgb * n.x + cy.rgb * n.y + cz.rgb * n.z), vec3(0.0));
    if nvf_rtgi.direction > 0.0 {
        // Compare with the filtered RGB constant moment itself. cx.a stores its
        // luminance rounded separately to f16; using that as the denominator
        // could change an exactly isotropic colour. The floor fades out the
        // adjustment near black. k still uses the original support/luminance.
        let mean = max(w * c0.rgb, vec3(0.0));
        let delta = nvf_rtgi_luminance(e - mean) / max(nvf_rtgi_luminance(mean), 1e-4);
        let gain = 1.0 + nvf_rtgi.direction * clamp(delta, -0.5, 0.5);
        return NvfRtgiRead(e * gain, w * cx.a);
    }
    return NvfRtgiRead(e, w * cx.a);
}

fn nvf_rtgi_linear(x: vec3<f32>) -> vec3<f32> {
    return pow(max(x, vec3(0.0)), vec3(2.2));
}

fn nvf_rtgi_luminance(x: vec3<f32>) -> f32 {
    return dot(x, vec3(0.2126, 0.7152, 0.0722));
}

// ---------------------------------------------------------------------------------------
// NVForever exterior sky visibility (#3009 exterior S3, docs/design/rtgi-volume.md "The
// exterior window") [design]. A block of its own: the window's light, read only where
// `sky.x` is 1.

// The filtered support and sky moments of the last read, (m, m S0, m S_up); 0 outside.
var<private> nvf_rtgi_sky_moments: vec3<f32>;
// V of the last light, for F8's view 3.
var<private> nvf_rtgi_sky_seen: f32 = 1.0;

// V(n): the sky a surface facing up by `n_up` sees, relative to open flat ground (S0 1/2,
// S_up 1/2 there: V 1 for every normal that does not face down past -1/2).
fn nvf_rtgi_sky_visibility(s0: f32, s_up: f32, n_up: f32) -> f32 {
    return clamp((s0 + s_up * n_up) / max(0.5 + 0.5 * n_up, 0.25), 0.0, 1.0);
}

// [design] The window's support taken as all there is (as a room's read takes `fit.z`,
// nvf_rtgi::THIN; a constant here, so the window's light reads nothing of a room's fit), and the
// spacings over which the window's light fades out towards the window's faces.
const NVF_RTGI_SKY_THIN: f32 = 0.25;
const NVF_RTGI_SKY_EDGE: f32 = 6.0;

// How far `p` is inside the window's points' box, in spacings over NVF_RTGI_SKY_EDGE: 0 on and
// beyond its faces (its outer points), 1 from NVF_RTGI_SKY_EDGE spacings in. The window's light
// fades out by it, so its edge is no line that jumps 8 spacings at each recentre.
fn nvf_rtgi_sky_edge(p: vec3<f32>) -> f32 {
    let q = (p - nvf_rtgi.origin.xyz) * nvf_rtgi.origin.w;
    let inside = min(q, nvf_rtgi.dimensions.xyz - 1.0 - q);
    return clamp(min(min(inside.x, inside.y), inside.z) / NVF_RTGI_SKY_EDGE, 0.0, 1.0);
}

// The window's light, in the place of S^2.2, for the fragment at `p`: the ambient alone shaded
// by the sky visibility and strength, the bounce (gains `light.y` and `sky.z`, the sun's aid; the
// window's kernel bounces the sun and the lamps) added with the weight mix(1 - V, 1, open), the
// look's openness `sky.w` (Faithful 0: the bounce only gives back what the sky's shadowing took,
// so where V is 1 nothing is added), the whole faded to the stock light by the support (taken as
// all there is from NVF_RTGI_SKY_THIN up, as a room's read), the share and the distance to the
// window's faces (`nvf_rtgi_sky_edge`). With V 1 and open 0 it is the stock light exactly, and
// where no point counts (m 0) or on the window's faces too. Bevy's world is Y up.
fn nvf_rtgi_sky_light(ambient: vec3<f32>, sum: vec3<f32>, occlusion: vec3<f32>, read: NvfRtgiRead, n: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let support = nvf_rtgi_sky_moments.x;
    let per = 1.0 / max(support, 1e-4);
    let visible = nvf_rtgi_sky_visibility(nvf_rtgi_sky_moments.y * per, nvf_rtgi_sky_moments.z * per, n.y);
    let removed = (1.0 - visible) * nvf_rtgi.sky.y;
    let sky_bounce = nvf_rtgi.light.y * nvf_rtgi.sky.z * mix(1.0 - visible, 1.0, nvf_rtgi.sky.w) * read.e * occlusion;
    nvf_rtgi_taken = vec4(sky_bounce, removed);
    nvf_rtgi_lit = true;
    nvf_rtgi_sky_seen = visible;
    let stock = nvf_rtgi_linear(sum);
    let q = 1.0 - removed;
    var base = stock;
    if q < 1.0 {
        // [design] DIFFUSE_LINE_HOOKED passes nvf_weights.x * nvf_ambient, including the
        // occlusion already in the sum. P(S) - P(A) is the stock increment from direct lights.
        let direct = stock - nvf_rtgi_linear(ambient);
        base = clamp(direct + nvf_rtgi_linear(q * ambient), vec3(0.0), stock);
    }
    let lit = base + sky_bounce;
    let here = min(support / NVF_RTGI_SKY_THIN, 1.0) * clamp(nvf_rtgi.light.z, 0.0, 1.0) * nvf_rtgi_sky_edge(p);
    // At full weight keep lit exactly, including very dark ambient-only channels.
    if here == 1.0 {
        return lit;
    }
    return stock + here * (lit - stock);
}
// End of the exterior sky block.
// ---------------------------------------------------------------------------------------

// The geometric normal of the fragment with the shading normal `n`, seen from `to_view`: the
// triangle's own normal (the shading normal where the triangle is too small to have one of its
// own), unit, on the side the camera sees.
fn nvf_rtgi_side(n: vec3<f32>, to_view: vec3<f32>) -> vec3<f32> {
    let face2 = dot(nvf_rtgi_face_normal, nvf_rtgi_face_normal);
    let face = select(n, nvf_rtgi_face_normal * inverseSqrt(max(face2, 1e-30)), face2 > 1e-30 && face2 < 1e30);
    let g = select(face, -face, dot(face, to_view) < 0.0);
    return g;
}

// The read at the fragment at `p` with the shading normal `n`, seen from `to_view`, off its
// geometric normal (`nvf_rtgi_side`).
fn nvf_rtgi_at(p: vec3<f32>, n: vec3<f32>, to_view: vec3<f32>) -> NvfRtgiRead {
    return nvf_rtgi_read(p, nvf_rtgi_side(n, to_view), n);
}

// The light the diffuse colour is multiplied by, in the place of S^2.2: `ambient` the ambient
// part A of the display-value sum `sum` S (0 or more), `occlusion` the occlusion that is in A
// (the bounce takes it once, in linear light), the fragment at `p` with the shading normal
// `n`, seen from `to_view`.
fn nvf_rtgi_light(ambient: vec3<f32>, sum: vec3<f32>, occlusion: vec3<f32>, p: vec3<f32>, n: vec3<f32>, to_view: vec3<f32>) -> vec3<f32> {
    let g = nvf_rtgi_side(n, to_view);
    let read = nvf_rtgi_read(p, g, n);
    // The exterior window's light (its own block above): none of the room's fit.
    if nvf_rtgi.sky.x > 0.5 {
        return nvf_rtgi_sky_light(ambient, sum, occlusion, read, n, p);
    }
    let k = nvf_rtgi.fit.y + (1.0 - nvf_rtgi.fit.y) * min(nvf_rtgi.fit.x * read.v, 1.0);
    @if(!NVF_RT_BOUNCE_CONTACT) let bounce = nvf_rtgi.light.y * read.e * occlusion;
    @if(NVF_RT_BOUNCE_CONTACT && !NVF_RT_CONTACT_AO) var bounce = nvf_rtgi.light.y * read.e * occlusion;
    // F8 Off and the removal view ignore the bounce. A zero gain, empty probe read or
    // complete occlusion also leaves no bounce to attenuate.
    @if(NVF_RT_BOUNCE_CONTACT && !NVF_RT_CONTACT_AO) if nvf_rtgi.light.z > 0.0 && nvf_rtgi.light.w < 1.5 && any(bounce > vec3(0.0)) {
        bounce *= nvf_overhead_visibility(p, g);
    }
    @if(NVF_RT_BOUNCE_CONTACT && NVF_RT_CONTACT_AO) var bounce_ao = occlusion;
    @if(NVF_RT_BOUNCE_CONTACT && NVF_RT_CONTACT_AO) if nvf_rtgi.light.z > 0.0 && nvf_rtgi.light.w < 1.5 {
        bounce_ao = nvf_contact_occlusion(occlusion, g);
    }
    @if(NVF_RT_BOUNCE_CONTACT && NVF_RT_CONTACT_AO) let bounce = nvf_rtgi.light.y * read.e * bounce_ao;
    nvf_rtgi_taken = vec4(bounce, k);
    nvf_rtgi_lit = true;
    var light = nvf_rtgi_linear(sum - (1.0 - nvf_rtgi.light.x) * k * ambient) + bounce;
    let was = nvf_rtgi_linear(sum);
    let before = nvf_rtgi_luminance(was);
    if before > 0.0 {
        light += nvf_rtgi.fit.w * (nvf_rtgi_luminance(light) * was / before - light);
    }
    // The whole change of it, the ambient's and the colour's too. At 0 it is the light that
    // was, at 1 all of the new one, both exactly.
    if nvf_rtgi.light.z < 1.0 {
        light = was + nvf_rtgi.light.z * (light - was);
    }
    return light;
}

// Under Physical lighting (rtgi_volume/hook.rs `PHYSICAL_DIFFUSE_LINE_HOOKED`), what stands in
// the place of the environment cube's diffuse light [design]: `cube` the cube's diffuse light
// (Bevy's, the diffuse colour already in it), `occlusion` its occlusion, `albedo` the diffuse
// colour, `exposure` the view's (Bevy multiplies the whole sum by it), the fragment at `p` with
// the shading normal `n`, seen from `to_view`. Where the volume has support (up to the thin
// support, `fit.z`) and at the uniform's share, the cube's light is taken down to its floor
// (`physical.x`) and the volume's bounce added on the albedo. The volume's irradiance is in
// display-linear light (what the screen shows), hence the division by the exposure; it takes
// the gain `physical.y` and none of the display fit's constants (b, g, pay, least, pull). At
// share 0 (the empty uniform, F8 off) or outside the shell the cube's light exactly; and with
// the exterior window bound (`sky.x` 1) the cube's light exactly too: the window's volume holds
// display-value light and sky moments, not a room's physical bounce (rtgi-volume.md "Under
// Physical lighting").
fn nvf_rtgi_physical(cube: vec3<f32>, albedo: vec3<f32>, occlusion: vec3<f32>, exposure: f32, p: vec3<f32>, n: vec3<f32>, to_view: vec3<f32>) -> vec3<f32> {
    let stock = cube * occlusion;
    if nvf_rtgi.sky.x > 0.5 {
        return stock;
    }
    let read = nvf_rtgi_at(p, n, to_view);
    let here = min(nvf_rtgi_support / nvf_rtgi.fit.z, 1.0) * nvf_rtgi.light.z;
    let bounce = nvf_rtgi.physical.y * read.e * occlusion;
    // F8's views: the bounce alone (before the albedo), and as k the part of the cube's light
    // taken away.
    nvf_rtgi_taken = vec4(bounce, (1.0 - nvf_rtgi.physical.x) * here);
    nvf_rtgi_lit = true;
    if !(here > 0.0) {
        return stock;
    }
    return mix(stock, nvf_rtgi.physical.x * stock + albedo * bounce / max(exposure, 1e-6), here);
}

// A value in 0..1 as the screen should show it (the inverse of the sRGB encoding).
fn nvf_rtgi_shown(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

// `color`, or in its place the view F8 asks for (a developer's): 1 the linear bounce B alone,
// before the retint, the albedo and the clip (all the volume adds, the Pip-Boy light's too where
// the transient lane wrote it); 2 k, the part of the ambient taken away, as a grey (shown as 255 k).
// The light (0) is the colour as it is.
fn nvf_rtgi_view(color: vec4<f32>) -> vec4<f32> {
    if nvf_rtgi.light.w < 0.5 || !nvf_rtgi_lit {
        return color;
    }
    if nvf_rtgi.light.w < 1.5 {
        return vec4(nvf_rtgi_taken.rgb, color.a);
    }
    // 3: the exterior window's V as a grey (white where nothing of the sky's removal is
    // computed: a room's volume).
    if nvf_rtgi.light.w > 2.5 {
        return vec4(vec3(nvf_rtgi_shown(nvf_rtgi_sky_seen)), color.a);
    }
    return vec4(vec3(nvf_rtgi_shown(nvf_rtgi_taken.a)), color.a);
}
