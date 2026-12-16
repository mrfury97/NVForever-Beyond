// Ambient occlusion inside the lighting (nvforever ssao_lighting.rs; #2897 stage two,
// docs/design/graphics-enhanced.md §3.1.2): the factor the occlusion pass (ssao.rs,
// ssao.wesl) worked out at half resolution scales the display-value ambient term and the
// light of lamps that cast no shadow (`nvf_lamp_visibility`), never the sun, the moon or a
// highlight. An engineering choice, not the original game's.
//
// Imported by bevy_pbr's `apply_pbr_lighting` (patched in by ssao_lighting.rs `HOOK_EDITS`)
// only with the shader def NVF_AMBIENT_OCCLUSION, which the view's pipelines that write
// depth have exactly when its mesh view bind group holds bindings 43-44 (bevy_pbr
// mesh_view_bindings.rs `NvfAmbientOcclusionBindings`).
//
// Every texture read is textureLoad, no derivatives: the lighting runs in non-uniform
// control flow (per-fragment branches).

struct NvfAmbientOcclusion {
    // x: the exponent the factor is raised to before it scales the display-value sum (1:
    // the shown value falls by the factor itself, as on the picture; ssao_lighting.rs
    // `EXPONENT`); y: 1 to draw the factor alone in place of the lit
    // colour (the debug view); z: the view distance (game units) from which the effect is
    // off (the occlusion pass's fade end, beyond which its texels hold 1); w: the share of
    // the fragment's distance (plus one unit) within which a texel's distance counts as the
    // same surface.
    params: vec4<f32>,
    // x: the strength the factor was made with; y: the weight of the factor on the light of
    // lamps that cast no shadow (0..1, ssao_lighting.rs `LAMPS`; 0 leaves them whole); z: 1
    // for the multi-bounce fit on the ambient (`nvf_ao_multibounce_linear` and
    // `nvf_ao_multibounce_display`, ssao_lighting.rs
    // `MULTIBOUNCE`), 0 for the factor alone; w: 1 when the texture also holds Physical
    // lighting's sky visibility (.b) and sun contact shadow (.a) (ssao.rs, ssao.wesl), else 0.
    extra: vec4<f32>,
    // x: the share of the lamps' factor that also reaches the light of lamps whose shadow is
    // looked up at the fragment (0..1, ssao_lighting.rs `SHADOWED_LAMPS`; 0 leaves them
    // whole); y: the weight of the factor on the lamps' highlights (0..1, ssao_lighting.rs
    // `HIGHLIGHTS`; 0 leaves them whole); z, w unused.
    more: vec4<f32>,
}

@group(0) @binding(43) var<uniform> nvf_ao: NvfAmbientOcclusion;
// Half the size of the area the depth prepass covers: texel q stands for the pixel 2q of
// the depth prepass (the same pixel coordinates as a fragment's position); r how open
// (1 open, 0 closed), g that pixel's view distance (game units), 0 where nothing was
// written.
@group(0) @binding(44) var nvf_ao_texture: texture_2d<f32>;
// Half resolution world-space GTAO bent normal (xyz in [-1, 1], w confidence in [0, 1];
// populated under Physical lighting, zero fallback otherwise).
@group(0) @binding(56) var nvf_bent_normal_texture: texture_2d<f32>;

// Below this sum of the weights no texel shares the fragment's surface and the factor is
// 1 [engineering choice: a surface the depth prepass does not hold is never darkened].
const NVF_AO_MIN_WEIGHT: f32 = 0.001;

// The factor the occlusion put on the view cube's specular light in this fragment's lighting
// (#6151): the hook (ssao_lighting/hook.rs) sets it to the very value it scales that light by,
// display-value lighting's `nvf_ao_spec` in a world view (`ENV_LIGHT_HOOKED`), Physical
// lighting's specular occlusion of the sky's light, the share of `nvf_ibl_spec_ao` beside the
// specular occlusion (`PHYSICAL_IBL_AO_HOOKED`). The thin surface buffer's writer (nvf_assets
// nif_material.wesl `nvf_surface_cube_ao`) reads it after `apply_pbr_lighting`, so its weight W
// takes the same factor and the two cannot drift. 1 where nothing set it (outside a world view
// under display-value lighting, or the hook not in).
var<private> nvf_cube_spec_ao: f32 = 1.0;

// Whether the debug view is asked for.
fn nvf_ao_debug() -> bool {
    return nvf_ao.params.y > 0.5;
}

// The factor on the ambient light of the fragment at `frag` (its position, pixel centres at
// .5) and view distance `dist` (game units, from its own world position): the 3 x 3 texels
// centred on the nearest half-resolution texel, weighed by squared distance in texel space
// and by how near each texel's distance is to `dist`, so even pixels whose sample-0 texel
// belongs to the other side of an MSAA cut-out edge still match surrounding same-surface
// texels without bleeding across depth edges. 1 beyond the fade, and where no texel matches.
// The 3 x 3 footprint and the Gaussian weight exp2(-2 |offset|^2) in texels are
// [design: engineering choice].
fn nvf_ambient_visibility(frag: vec2<f32>, dist: f32) -> f32 {
    // `dist > 0.0` is false for NaN too.
    if !(dist > 0.0) || dist >= nvf_ao.params.z {
        return 1.0;
    }
    let size = vec2<i32>(textureDimensions(nvf_ao_texture));
    // In texels: the pixel centred at 2q + 0.5 sits on texel q.
    let t = (frag - 0.5) * 0.5;
    let center = vec2<i32>(floor(t + 0.5));
    let tolerance = nvf_ao.params.w * dist + 1.0;
    var total = 0.0;
    var weight = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let offset = center + vec2(dx, dy);
            let q = clamp(offset, vec2(0), size - 1);
            let texel = textureLoad(nvf_ao_texture, q, 0);
            let dxy = vec2<f32>(offset) - t;
            let spatial = exp2(-2.0 * dot(dxy, dxy));
            // A texel with no distance (never written) matches nothing.
            let surface = select(0.0, max(1.0 - abs(texel.g - dist) / tolerance, 0.0), texel.g > 0.0);
            let w = spatial * surface;
            total += texel.r * w;
            weight += w;
        }
    }
    if !(weight >= NVF_AO_MIN_WEIGHT) {
        return 1.0;
    }
    let open = total / weight;
    // Never NaN nor outside 0..1 (comparisons with NaN are false); kept above 0 for pow.
    let safe = select(1.0, clamp(open, 0.0001, 1.0), open >= 0.0);
    return pow(safe, nvf_ao.params.x);
}

// The ambient's factor per colour channel with the light the surface bounces back into its
// own creases, on linear light: the multi-bounce fit of Jimenez, Wu, Pesce and Jarabo
// [documented: "Practical Real-Time Strategies for Accurate Indirect Occlusion", SIGGRAPH
// 2016 course, the cubic fit of the visibility after several bounces against the one-bounce
// visibility, per albedo], applied to `visibility` as it is, so a light surface's creases
// stay lighter than a dark one's and colours do not go muddy. `albedo` is the surface's
// diffuse colour (`apply_pbr_lighting`'s `diffuse_color`, linear). Never below the factor
// itself; exactly the factor while the uniform's `extra.z` is 0, and where the factor is 1
// (open surface), 1. For factors that scale linear light: Physical lighting's lamps, sky
// light and fallback ambient (ssao_lighting/hook.rs `PHYSICAL_HOOK_EDITS`, #4287) and the
// RTGI volume's bounce (rtgi_volume/hook.rs). The display-value sum takes
// `nvf_ao_multibounce_display`.
fn nvf_ao_multibounce_linear(visibility: f32, albedo: vec3<f32>) -> vec3<f32> {
    let x = visibility;
    if !(nvf_ao.extra.z > 0.5) {
        return vec3(x);
    }
    let a = clamp(albedo, vec3(0.0), vec3(1.0));
    let k2 = 2.0404 * a - 0.3324;
    let k1 = -4.7951 * a + 0.6417;
    let k0 = 2.7552 * a + 0.6903;
    return clamp(max(vec3(x), ((x * k2 + k1) * x + k0) * x), vec3(0.0), vec3(1.0));
}

// The sRGB transfer (IEC 61966-2-1), both ways: the same pair, constant for constant, as
// the display-value sum's `nvf_display_to_linear` / `nvf_linear_to_display`
// (lights/display_shader.rs `DISPLAY_HELPERS`; a unit test holds them equal). Those live in
// the patched bevy_pbr `pbr_functions`, which imports this module, so they cannot be
// imported here; this module imports nothing.
fn nvf_ao_display_to_linear(c: f32) -> f32 {
    let x = max(c, 0.0);
    return select(pow((x + 0.055) / 1.055, 2.4), x / 12.92, x <= 0.04045);
}

fn nvf_ao_linear_to_display(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

// `nvf_ao_multibounce_linear` for a factor that scales the display-value sum (the ambient
// term and the lamps' part, ssao_lighting/hook.rs `HOOK_EDITS`): the factor is taken as
// display-encoded, decoded to linear light by the sRGB curve the sum is shown through
// (world.md §8 "Dark values of the sum"), given the fit there with the linear `albedo`, and
// encoded back [design: treating the factor as a display value is NVForever's assumption,
// not the paper's; the fit itself is the paper's, on linear light]. Never below the factor
// itself; exactly the factor while the uniform's `extra.z` is 0; 1 where the factor is 1,
// 0 where it is 0.
fn nvf_ao_multibounce_display(visibility: f32, albedo: vec3<f32>) -> vec3<f32> {
    if !(nvf_ao.extra.z > 0.5) {
        return vec3(visibility);
    }
    let x = clamp(visibility, 0.0, 1.0);
    let lin = nvf_ao_multibounce_linear(nvf_ao_display_to_linear(x), albedo);
    return select(clamp(max(vec3(x), nvf_ao_linear_to_display(lin)), vec3(0.0), vec3(1.0)), vec3(1.0), x >= 1.0);
}

// The factor on the light of lamps (point and spot lights) that cast no shadow at this
// fragment: mix(1, g, w), g the ambient's factor as the caller already has it from
// `nvf_ambient_visibility` (so the texels are read once a fragment; the same display value
// scale as the lamps' part of the sum), w the uniform's weight. Exactly 1 while the weight
// is 0. Never on the directional lights.
fn nvf_lamp_visibility(g: f32) -> f32 {
    let w = clamp(nvf_ao.extra.y, 0.0, 1.0);
    if !(w > 0.0) {
        return 1.0;
    }
    return mix(1.0, g, w);
}

// The factor on the light of a lamp whose shadow is looked up at this fragment, from the
// factor `lamps` on the lamps without one: mix(1, lamps, s), s the uniform's share. A
// lamp's shadow map keeps its light out of what stands in its way, but its texels are
// several units wide and its edges filtered wider: the creases the occlusion finds (a
// skirting board, a book against a shelf's back) are below what it resolves. Until
// 2026-11-24 such a lamp took none of the factor, and with the ALC shadows row on a room's
// occlusion was left on the ambient light alone.
fn nvf_shadowed_lamp_visibility(lamps: vec3<f32>) -> vec3<f32> {
    return mix(vec3(1.0), lamps, clamp(nvf_ao.more.x, 0.0, 1.0));
}

// The factor on a lamp's highlight (the specular part of a point or spot light) from the
// ambient's factor `g`: the specular occlusion of Lagarde and de Rousiers [documented:
// "Moving Frostbite to Physically Based Rendering", SIGGRAPH 2014 course, §4.10.2:
// saturate(pow(N.V + ao, exp2(-16 roughness - 1)) - 1 + ao)], by the uniform's weight. A
// rough surface's highlight falls as its diffuse light does; a smooth one's keeps more of
// it where the view looks straight in and loses it at a grazing view. Exactly 1 while the
// weight is 0, and where the surface is open. Until 2026-11-24 no highlight took the
// factor: a bottle, a metal shelf or a wet floor glinted in a crease as in the open.
fn nvf_specular_visibility(g: f32, n_dot_v: f32, roughness: f32) -> f32 {
    let w = clamp(nvf_ao.more.y, 0.0, 1.0);
    if !(w > 0.0) {
        return 1.0;
    }
    let exponent = exp2(-16.0 * clamp(roughness, 0.0, 1.0) - 1.0);
    let open = clamp(pow(max(n_dot_v, 0.0) + g, exponent) - 1.0 + g, 0.0, 1.0);
    return mix(1.0, open, w);
}

// Physical lighting (#3828's split, part 2): the local occlusion (.x), the sky visibility
// (.y) and the sun's contact shadow (.z) at the fragment at `frag` and view distance `dist`,
// from a 3 x 3 depth-aware tent upsample of the texture. Two depth tolerances: a near one,
// widening with distance, and a soft one, blended toward where few texels share the
// fragment's surface (foliage) and with distance (110 to 420 units), so a leaf's factor does
// not speckle [design: tuned by eye on #3828's branch]. Edges with little weight fade to 1.
// While `extra.w` is 0 the texture holds no .b and .a, and .y and .z are 1.
fn nvf_physical_occlusion(frag: vec2<f32>, dist: f32) -> vec3<f32> {
    if !(dist > 0.0) || dist >= nvf_ao.params.z {
        return vec3(1.0);
    }
    let size = vec2<i32>(textureDimensions(nvf_ao_texture));
    let t = (frag - 0.5) * 0.5;
    let center_q = vec2<i32>(round(t));
    let dist_blur = smoothstep(110.0, 420.0, dist);
    let tol_near = (0.08 + 0.30 * dist_blur) * dist + 10.0;
    let tol_soft = 0.60 * dist + 110.0;
    var sum_near = vec3(0.0);
    var weight_near = 0.0;
    var sum_soft = vec3(0.0);
    var weight_soft = 0.0;
    var tent_sum = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(center_q + vec2(dx, dy), vec2(0), size - 1);
            let texel = textureLoad(nvf_ao_texture, q, 0);
            let off = abs(vec2<f32>(q) - t);
            let tent = max(1.5 - off.x, 0.0) * max(1.5 - off.y, 0.0);
            tent_sum += tent;
            if texel.g <= 0.0 || texel.g >= 59000.0 {
                continue;
            }
            let gap = abs(texel.g - dist);
            let wn = tent * max(1.0 - gap / tol_near, 0.0);
            let ws = tent * max(1.0 - gap / tol_soft, 0.0);
            let v = vec3(texel.r, texel.b, texel.a);
            sum_near += v * wn;
            weight_near += wn;
            sum_soft += v * ws;
            weight_soft += ws;
        }
    }
    if !(weight_soft >= NVF_AO_MIN_WEIGHT) {
        return vec3(1.0);
    }
    let avg_soft = sum_soft / weight_soft;
    let avg_near = select(avg_soft, sum_near / weight_near, weight_near >= NVF_AO_MIN_WEIGHT);
    let vol_blend = max(dist_blur * 0.85, 1.0 - smoothstep(0.35, 0.90, weight_near / max(tent_sum, 1e-4)));
    let chosen = mix(avg_near, avg_soft, vol_blend);
    let edge_conf = smoothstep(NVF_AO_MIN_WEIGHT, 0.12, weight_soft);
    let safe_ao = select(1.0, clamp(chosen.x, 0.0001, 1.0), chosen.x >= 0.0);
    let local_ao = pow(safe_ao, nvf_ao.params.x);
    if !(nvf_ao.extra.w > 0.5) {
        return vec3(mix(1.0, local_ao, edge_conf), 1.0, 1.0);
    }
    let sky_vis = select(1.0, clamp(chosen.y, 0.0, 1.0), chosen.y >= 0.0);
    let sun_contact = select(1.0, clamp(chosen.z, 0.0, 1.0), chosen.z >= 0.0);
    return mix(vec3(1.0), vec3(local_ao, sky_vis, sun_contact), edge_conf);
}

// Physical lighting: depth-aware 3x3 upsample of the half-resolution GTAO bent normal,
// blended with `shading_n` so normal-map micro-detail stays sharp while diffuse IBL steers
// toward the unoccluded hemisphere (walls, overhangs, porches, boulders). The pull is
// weighted by how occluded the texels are (1 - min(local occlusion .r, sky visibility .b),
// upsampled with the bent normal's own weights), so an open surface keeps its shading normal,
// normal map included. Returns `shading_n` untouched (bit for bit) outside Physical
// lighting, beyond the AO fade, when confidence is low, or where the texels are fully open.
fn nvf_physical_bent_normal(frag: vec2<f32>, dist: f32, shading_n: vec3<f32>) -> vec3<f32> {
    if !(nvf_ao.extra.w > 0.5) || !(dist > 0.0) || dist >= nvf_ao.params.z {
        return shading_n;
    }
    let size = vec2<i32>(textureDimensions(nvf_bent_normal_texture));
    let ao_size = vec2<i32>(textureDimensions(nvf_ao_texture));
    if any(size != ao_size) || size.x <= 1 || size.y <= 1 {
        return shading_n;
    }
    let t = (frag - 0.5) * 0.5;
    let center_q = vec2<i32>(round(t));
    let dist_blur = smoothstep(110.0, 420.0, dist);
    let tol_near = (0.08 + 0.30 * dist_blur) * dist + 10.0;
    let tol_soft = 0.60 * dist + 110.0;
    var sum_near = vec4(0.0);
    var weight_near = 0.0;
    var sum_soft = vec4(0.0);
    var weight_soft = 0.0;
    var occ_near = 0.0;
    var occ_soft = 0.0;
    var tent_sum = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(center_q + vec2(dx, dy), vec2(0), size - 1);
            let ao_texel = textureLoad(nvf_ao_texture, q, 0);
            let off = abs(vec2<f32>(q) - t);
            let tent = max(1.5 - off.x, 0.0) * max(1.5 - off.y, 0.0);
            tent_sum += tent;
            if ao_texel.g <= 0.0 || ao_texel.g >= 59000.0 {
                continue;
            }
            let bent_texel = textureLoad(nvf_bent_normal_texture, q, 0);
            if bent_texel.w <= 0.01 {
                continue;
            }
            let gap = abs(ao_texel.g - dist);
            let wn = tent * max(1.0 - gap / tol_near, 0.0);
            let ws = tent * max(1.0 - gap / tol_soft, 0.0);
            // How occluded the texel is: the larger of its local occlusion (.r, the GTAO the
            // bent normal is built from) and its sky occlusion (.b, the macro horizon that
            // tilts it under overhangs), 0 open, 1 closed.
            let occ = clamp(1.0 - min(ao_texel.r, ao_texel.b), 0.0, 1.0);
            sum_near += bent_texel * wn;
            weight_near += wn;
            occ_near += occ * wn;
            sum_soft += bent_texel * ws;
            weight_soft += ws;
            occ_soft += occ * ws;
        }
    }
    if !(weight_soft >= NVF_AO_MIN_WEIGHT) {
        return shading_n;
    }
    let avg_soft = sum_soft / weight_soft;
    let avg_near = select(avg_soft, sum_near / weight_near, weight_near >= NVF_AO_MIN_WEIGHT);
    let vol_blend = max(dist_blur * 0.85, 1.0 - smoothstep(0.35, 0.90, weight_near / max(tent_sum, 1e-4)));
    let chosen = mix(avg_near, avg_soft, vol_blend);
    // The occlusion, upsampled as the bent normal is. All texels open: the sums are 0 and it
    // is exactly 0; all closed: each sum is its weight's sum, added in the same order, so it
    // is exactly 1. Blended as a + (b - a) t so equal ends stay exact.
    let occ_soft_avg = occ_soft / weight_soft;
    let occ_near_avg = select(occ_soft_avg, occ_near / weight_near, weight_near >= NVF_AO_MIN_WEIGHT);
    let occlusion = occ_near_avg + (occ_soft_avg - occ_near_avg) * vol_blend;
    let len2 = dot(chosen.xyz, chosen.xyz);
    if !(len2 > 1e-4) {
        return shading_n;
    }
    let bent_dir = chosen.xyz * inverseSqrt(len2);
    let edge_conf = smoothstep(NVF_AO_MIN_WEIGHT, 0.12, weight_soft);
    let conf = clamp(chosen.w, 0.0, 1.0) * edge_conf;
    // Reject inverted normals (e.g. silhouette depth mismatch); steer at most 65% toward the
    // bent normal, scaled by the occlusion, so normal-map fine relief remains visible (wholly
    // on open surfaces) while macro sky/ground IBL bends away from walls. The 0.65, the
    // alignment smoothstep (-0.15, 0.35), the confidence ramp (to a summed weight of 0.12) and
    // the occlusion weight are look choices of ours [design, #6076].
    let align = smoothstep(-0.15, 0.35, dot(bent_dir, shading_n));
    let pull = 0.65 * conf * align * occlusion;
    if !(pull > 0.0) {
        return shading_n;
    }
    let blended = mix(shading_n, bent_dir, pull);
    let b_len2 = dot(blended, blended);
    return select(shading_n, blended * inverseSqrt(b_len2), b_len2 > 1e-5);
}
