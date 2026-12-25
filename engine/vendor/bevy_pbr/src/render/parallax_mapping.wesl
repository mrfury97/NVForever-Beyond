import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

import package::render::{
    pbr_bindings::{depth_map_texture, depth_map_sampler},
    mesh_bindings::mesh
};

@if(BINDLESS)
import package::render::pbr_bindings::material_indices;

fn sample_depth_map(uv: vec2<f32>, material_bind_group_slot: u32) -> f32 {
    // We use `textureSampleLevel` over `textureSample` because the wgpu DX12
    // backend (Fxc) panics when using "gradient instructions" inside a loop.
    // It results in the whole loop being unrolled by the shader compiler,
    // which it can't do because the upper limit of the loop in steep parallax
    // mapping is a variable set by the user.
    // The "gradient instructions" comes from `textureSample` computing MIP level
    // based on UV derivative. With `textureSampleLevel`, we provide ourselves
    // the MIP level, so no gradient instructions are used, and we can use
    // sample_depth_map in our loop.
    // See https://stackoverflow.com/questions/56581141/direct3d11-gradient-instruction-used-in-a-loop-with-varying-iteration-forcing
    @if(BINDLESS)
    let height = textureSampleLevel(
        bindless_textures_2d[material_indices[material_bind_group_slot].depth_map_texture],
        bindless_samplers_filtering[material_indices[material_bind_group_slot].depth_map_sampler],
        uv,
        0.0
    ).r;
    @else
    let height = textureSampleLevel(
        depth_map_texture,
        depth_map_sampler,
        uv,
        0.0
    ).r;
    // NVForever height maps: the texture stores height (white = high, the authored `_p` of
    // docs/spec-notes/pbr-materials.md), the march reads depth (white = deepest); one shared
    // inversion for both bindings. Upstream returns the red channel as it is.
    // NVForever height range (#2979): the height is held to 0..1 first, so a signed texture
    // (a game slot-3 map in BC4/BC5 signed, read through the linear loader) cannot push the
    // depth outside the march's 0..1 layers.
    return 1.0 - clamp(height, 0.0, 1.0);
}

// NVForever monotonic grazing offset limiting & world-space depth cap (#2979, #6375, #8229):
// denom(c) = sqrt(c^2 + PARALLAX_GRAZING_K * (1 - c^2)^2) stays close to exact tan(theta) at
// steep views, is strictly monotonic from 0 to 90 degrees (no backward rubber-band reversal on
// curved rocks/props), and flattens to df/dtheta = 0 at silhouettes (plateau 1 / sqrt(k) ~ 1.58x).
// Mirrored on the CPU by nvf-assets `authored::Parallax::full_depth_shift`, whose test reads these
// lines. PARALLAX_MAX_WORLD_DEPTH caps virtual relief in world units (~11.4 cm) so coarsely UV-mapped
// rocks, vehicles, and scaled references cannot turn a UV-unit depth into 30-90 cm shifts.
const PARALLAX_GRAZING_K: f32 = 0.40;
const PARALLAX_MAX_WORLD_DEPTH: f32 = 8.0;

fn parallax_grazing_denom(view_steepness: f32) -> f32 {
    let c = clamp(abs(view_steepness), 0.0, 1.0);
    let s2 = max(1.0 - c * c, 0.0);
    return sqrt(c * c + PARALLAX_GRAZING_K * s2 * s2);
}

// Compute the full-depth UV shift (xy) and smooth-normal view steepness (z) for a mesh fragment
// (#8229): uses the smooth-normal screen-space UV Jacobian (grad_u, grad_v from dpdx/dpdy,
// Schuler 2013; dp_dx/dp_dy are world-axis position changes per pixel, taken by pbr_fragment.wesl
// of a camera-relative rebuild, not of the absolute f32 world position, whose steps serrated
// close-up relief edges, #8261) so mixed vertex handedness (w = +/-1), unnormalized/non-orthogonal TBN, flipped
// stored tangents, anisotropic UV stretch/skew, and uv_transform all shift accurately, with a
// world-space depth cap and a Gram-Schmidt orthonormalized vertex-TBN fallback on degenerate
// triangles.
fn parallax_full_shift(
    depth_scale: f32,
    V: vec3<f32>,
    world_normal: vec3<f32>,
    world_tangent: vec4<f32>,
    dp_dx: vec3<f32>,
    dp_dy: vec3<f32>,
    duv_dx: vec2<f32>,
    duv_dy: vec2<f32>,
) -> vec3<f32> {
    let n_len2 = dot(world_normal, world_normal);
    if !(depth_scale > 0.0 && depth_scale < 1e6 && n_len2 > 1e-12 && n_len2 < 1e30) {
        return vec3(0.0, 0.0, 1.0);
    }
    let N = world_normal * inverseSqrt(n_len2);
    let v_along_n = dot(V, N);
    let view_steepness = clamp(abs(v_along_n), 0.0, 1.0);
    let denom = parallax_grazing_denom(view_steepness);
    let v_tang = -(V - N * v_along_n);

    let dp2perp = cross(dp_dy, N);
    let dp1perp = cross(N, dp_dx);
    let face_n = cross(dp_dx, dp_dy);
    let face_len2 = dot(face_n, face_n);
    let det = dot(dp_dx, dp2perp);
    if face_len2 > 1e-24 && det * det > 0.01 * face_len2 {
        let inv_det = 1.0 / det;
        let grad_u = (dp2perp * duv_dx.x + dp1perp * duv_dy.x) * inv_det;
        let grad_v = (dp2perp * duv_dx.y + dp1perp * duv_dy.y) * inv_det;
        let gu2 = dot(grad_u, grad_u);
        let gv2 = dot(grad_v, grad_v);
        let max_g2 = max(gu2, gv2);
        if gu2 > 1e-12 && gv2 > 1e-12 && max_g2 < 1e12 {
            let uv_per_world = sqrt(max_g2);
            let world_depth = min(depth_scale / uv_per_world, PARALLAX_MAX_WORLD_DEPTH);
            let world_shift = v_tang * (world_depth / denom);
            let shift = vec2(dot(grad_u, world_shift), dot(grad_v, world_shift));
            return vec3(shift, view_steepness);
        }
    }

    let t_proj = world_tangent.xyz - N * dot(world_tangent.xyz, N);
    let t_len2 = dot(t_proj, t_proj);
    if !(t_len2 > 1e-12 && t_len2 < 1e30) {
        return vec3(0.0, 0.0, view_steepness);
    }
    let T = t_proj * inverseSqrt(t_len2);
    let handed = select(1.0, -1.0, world_tangent.w < 0.0);
    let B = handed * cross(N, T);
    let vt_xy = vec2(dot(v_tang, T), dot(v_tang, B));
    let shift = depth_scale * vt_xy * vec2(1.0, -1.0) / denom;
    return vec3(shift, view_steepness);
}

fn parallaxed_uv_from_shift(
    full_shift: vec2<f32>,
    view_steepness: f32,
    max_layer_count: f32,
    max_steps: u32,
    original_uv: vec2<f32>,
    material_bind_group_slot: u32,
) -> vec2<f32> {
    let shift_len2 = dot(full_shift, full_shift);
    if !(max_layer_count >= 1.0 && shift_len2 > 1e-12 && shift_len2 < 1e12) {
        return original_uv;
    }
    var uv = original_uv;

    // Steep Parallax Mapping
    // ======================
    // Split the depth map into `layer_count` layers.
    // Where `layer_count` is interpolated between `1.0` and
    // `max_layer_count` according to the steepness of the view.
    let steepness = clamp(view_steepness, 0.0, 1.0);
    // We mix with minimum value 1.0 because otherwise,
    // with 0.0, we get a division by zero in surfaces parallel to viewport,
    // resulting in a singularity.
    let layer_count = mix(max_layer_count, 1.0, steepness);
    let layer_depth = 1.0 / layer_count;
    var delta_uv = full_shift * layer_depth;

    var current_layer_depth = 0.0;
    var texture_depth = sample_depth_map(uv, material_bind_group_slot);
    // NVForever top guard (#5134): a texel at full height (depth 0) is hit at the first tap.
    // Upstream's relief refinement then still steps back half a layer and binary-searches
    // forward, ending a sub-texel shift behind the surface and spending its steps; the
    // terrain march returns at once here too (nvforever terrain.wesl `parallax_shift`).
    if texture_depth <= 0.0 {
        return original_uv;
    }

    // texture_depth > current_layer_depth means the depth map depth is deeper
    // than the depth the ray would be at this UV offset so the ray has not
    // intersected the surface
    for (var i: i32 = 0; texture_depth > current_layer_depth && i <= i32(layer_count); i++) {
        current_layer_depth += layer_depth;
        uv += delta_uv;
        texture_depth = sample_depth_map(uv, material_bind_group_slot);
    }

    @if(RELIEF_MAPPING) {
    // Relief Mapping
    // ==============
    // "Refine" the rough result from Steep Parallax Mapping
    // with a **binary search** between the layer selected by steep parallax
    // and the next one to find a point closer to the depth map surface.
    // This reduces the jaggy step artifacts from steep parallax mapping.

    delta_uv *= 0.5;
    var delta_depth = 0.5 * layer_depth;

    uv -= delta_uv;
    current_layer_depth -= delta_depth;

    for (var i: u32 = 0u; i < max_steps; i++) {
        texture_depth = sample_depth_map(uv, material_bind_group_slot);

        // Halve the deltas for the next step
        delta_uv *= 0.5;
        delta_depth *= 0.5;

        // Step based on whether the current depth is above or below the depth map
        if (texture_depth > current_layer_depth) {
            uv += delta_uv;
            current_layer_depth += delta_depth;
        } else {
            uv -= delta_uv;
            current_layer_depth -= delta_depth;
        }
    }
    } @else {
    // Parallax Occlusion mapping
    // ==========================
    // "Refine" Steep Parallax Mapping by interpolating between the
    // previous layer's depth and the computed layer depth.
    // Only requires a single lookup, unlike Relief Mapping, but
    // may skip small details and result in writhing material artifacts.
    let previous_uv = uv - delta_uv;
    let next_depth = texture_depth - current_layer_depth;
    let previous_depth = sample_depth_map(previous_uv, material_bind_group_slot) -
        current_layer_depth + layer_depth;

    // NVForever occlusion guard (#2979): upstream divides by `next_depth - previous_depth`
    // whatever they are. Only when the march brackets a hit (the last layer at or below the
    // surface, the one before above it) is the weight in 0..1; otherwise (the march ran out
    // of layers, or a flat stretch makes the denominator 0) the last layer's coordinates are
    // kept (weight 0) instead of extrapolating or dividing by zero.
    let denominator = next_depth - previous_depth;
    let bracketed = next_depth <= 0.0 && previous_depth >= 0.0 && denominator < -1e-6;
    let weight = select(0.0, next_depth / min(denominator, -1e-6), bracketed);

    uv = mix(uv, previous_uv, weight);

    current_layer_depth += mix(next_depth, previous_depth, weight);
    }

    // Note: `current_layer_depth` is not returned, but may be useful
    // for light computation later on in future improvements of the pbr shader.
    return uv;
}

/// An implementation of parallax mapping, see https://en.wikipedia.org/wiki/Parallax_mapping
/// Code derived from: https://web.archive.org/web/20150419215321/http://sunandblackcat.com/tipFullView.php?l=eng&topicid=28
fn parallaxed_uv(
    depth_scale: f32,
    max_layer_count: f32,
    max_steps: u32,
    /// The original interpolated uv
    original_uv: vec2<f32>,
    /// The vector from the camera to the fragment at the surface in tangent space
    Vt: vec3<f32>,
    material_bind_group_slot: u32,
) -> vec2<f32> {
    if !(depth_scale > 0.0 && depth_scale < 1e6) {
        return original_uv;
    }
    let view_steepness = clamp(abs(Vt.z), 0.0, 1.0);
    let full_shift = depth_scale * Vt.xy * vec2(1.0, -1.0) / parallax_grazing_denom(view_steepness);
    return parallaxed_uv_from_shift(
        full_shift,
        view_steepness,
        max_layer_count,
        max_steps,
        original_uv,
        material_bind_group_slot,
    );
}
