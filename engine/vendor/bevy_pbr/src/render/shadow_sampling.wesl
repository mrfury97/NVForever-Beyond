import package::render::{
    mesh_view_bindings as view_bindings,
    utils::interleaved_gradient_noise,
    utils,
};
import bevy_render::maths::{orthonormalize, PI};

/// Do the lookup, using HW 2x2 PCF and comparison
fn sample_shadow_map_hardware(light_local: vec2<f32>, depth: f32, array_index: i32) -> f32 {
    @if(NO_ARRAY_TEXTURES_SUPPORT)
    return textureSampleCompare(
        view_bindings::directional_shadow_textures,
        view_bindings::directional_shadow_textures_comparison_sampler,
        light_local,
        depth,
    );
    @else
    return textureSampleCompareLevel(
        view_bindings::directional_shadow_textures,
        view_bindings::directional_shadow_textures_comparison_sampler,
        light_local,
        array_index,
        depth,
    );
}

/// Does a single sample of the blocker search, a part of the PCSS algorithm.
/// This is the variant used for directional lights.
fn search_for_blockers_in_shadow_map_hardware(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
) -> vec2<f32> {
    @if(WEBGL2) {
    // Make sure that the WebGL 2 compiler doesn't see `sampled_depth` sampled
    // with different samplers, or it'll blow up.
    return vec2(0.0);
    } @else {

    @if(PCSS_SAMPLERS_AVAILABLE) {

    @if(NO_ARRAY_TEXTURES_SUPPORT)
    let sampled_depth = textureSampleLevel(
        view_bindings::directional_shadow_textures,
        view_bindings::directional_shadow_textures_linear_sampler,
        light_local,
        0u,
    );
    @else   // NO_ARRAY_TEXTURES_SUPPORT
    let sampled_depth = textureSampleLevel(
        view_bindings::directional_shadow_textures,
        view_bindings::directional_shadow_textures_linear_sampler,
        light_local,
        array_index,
        0u,
    );
    return select(vec2(0.0), vec2(sampled_depth, 1.0), sampled_depth >= depth);

    } @else {
    return vec2(0.0);
    }

    }
}

// Numbers determined by trial and error that gave nice results.
const SPOT_SHADOW_TEXEL_SIZE: f32 = 0.0134277345;
const POINT_SHADOW_SCALE: f32 = 0.003;
const POINT_SHADOW_TEMPORAL_OFFSET_SCALE: f32 = 0.5;

/// These are the standard MSAA sample point positions from D3D. They were chosen
/// to get a reasonable distribution that's not too regular.
///
/// https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_standard_multisample_quality_levels?redirectedfrom=MSDN
const D3D_SAMPLE_POINT_POSITIONS: array<vec2<f32>, 8> = array(
    vec2( 0.125, -0.375),
    vec2(-0.125,  0.375),
    vec2( 0.625,  0.125),
    vec2(-0.375, -0.625),
    vec2(-0.625,  0.625),
    vec2(-0.875, -0.125),
    vec2( 0.375,  0.875),
    vec2( 0.875, -0.875),
);

/// And these are the coefficients corresponding to the probability distribution
/// function of a 2D Gaussian lobe with zero mean and the identity covariance
/// matrix at those points.
const D3D_SAMPLE_POINT_COEFFS: array<f32, 8> = array(
    0.157112,
    0.157112,
    0.138651,
    0.130251,
    0.114946,
    0.114946,
    0.107982,
    0.079001,
);

/// https://web.archive.org/web/20230210095515/http://the-witness.net/news/2013/09/shadow-mapping-summary-part-1
fn sample_shadow_map_castano_thirteen(light_local: vec2<f32>, depth: f32, array_index: i32) -> f32 {
    let shadow_map_size = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let inv_shadow_map_size = 1.0 / shadow_map_size;

    let uv = light_local * shadow_map_size;
    var base_uv = floor(uv + 0.5);
    let s = (uv.x + 0.5 - base_uv.x);
    let t = (uv.y + 0.5 - base_uv.y);
    base_uv -= 0.5;
    base_uv *= inv_shadow_map_size;

    let uw0 = (4.0 - 3.0 * s);
    let uw1 = 7.0;
    let uw2 = (1.0 + 3.0 * s);

    let u0 = (3.0 - 2.0 * s) / uw0 - 2.0;
    let u1 = (3.0 + s) / uw1;
    let u2 = s / uw2 + 2.0;

    let vw0 = (4.0 - 3.0 * t);
    let vw1 = 7.0;
    let vw2 = (1.0 + 3.0 * t);

    let v0 = (3.0 - 2.0 * t) / vw0 - 2.0;
    let v1 = (3.0 + t) / vw1;
    let v2 = t / vw2 + 2.0;

    var sum = 0.0;

    sum += uw0 * vw0 * sample_shadow_map_hardware(base_uv + (vec2(u0, v0) * inv_shadow_map_size), depth, array_index);
    sum += uw1 * vw0 * sample_shadow_map_hardware(base_uv + (vec2(u1, v0) * inv_shadow_map_size), depth, array_index);
    sum += uw2 * vw0 * sample_shadow_map_hardware(base_uv + (vec2(u2, v0) * inv_shadow_map_size), depth, array_index);

    sum += uw0 * vw1 * sample_shadow_map_hardware(base_uv + (vec2(u0, v1) * inv_shadow_map_size), depth, array_index);
    sum += uw1 * vw1 * sample_shadow_map_hardware(base_uv + (vec2(u1, v1) * inv_shadow_map_size), depth, array_index);
    sum += uw2 * vw1 * sample_shadow_map_hardware(base_uv + (vec2(u2, v1) * inv_shadow_map_size), depth, array_index);

    sum += uw0 * vw2 * sample_shadow_map_hardware(base_uv + (vec2(u0, v2) * inv_shadow_map_size), depth, array_index);
    sum += uw1 * vw2 * sample_shadow_map_hardware(base_uv + (vec2(u1, v2) * inv_shadow_map_size), depth, array_index);
    sum += uw2 * vw2 * sample_shadow_map_hardware(base_uv + (vec2(u2, v2) * inv_shadow_map_size), depth, array_index);

    return sum * (1.0 / 144.0);
}

fn map(min1: f32, max1: f32, min2: f32, max2: f32, value: f32) -> f32 {
    return min2 + (value - min1) * (max2 - min2) / (max1 - min1);
}

/// Creates a random rotation matrix using interleaved gradient noise.
///
/// See: https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare/
fn random_rotation_matrix(scale: vec2<f32>, temporal: bool) -> mat2x2<f32> {
    let random_angle = 2.0 * PI * interleaved_gradient_noise(
        scale, select(1u, view_bindings::globals.frame_count, temporal));
    let m = vec2(sin(random_angle), cos(random_angle));
    return mat2x2(
        m.y, -m.x,
        m.x, m.y
    );
}

/// Calculates the distance between spiral samples for the given texel size and
/// penumbra size. This is used for the Jimenez '14 (i.e. temporal) variant of
/// shadow sampling.
fn calculate_uv_offset_scale_jimenez_fourteen(texel_size: f32, blur_size: f32, is_spot: bool) -> vec2<f32> {
    let shadow_map_size = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));

    // NVForever (#6216): world views use game units (70 units/m); convert directional
    // cascade texel_size back to metres for Bevy's metre-calibrated fudge factor, clamped
    // to Bevy's calibrated lower bound (0.00390625 m -> ~3.84 texels) so fine cascades
    // (`ArmsShade`, zoomed C0) do not blow up, while leaving spot lights and non-world
    // views unchanged.
    // NVForever (#7061): the caller says whether it samples a spot light (`is_spot`); the
    // light's kind is no longer guessed from `texel_size`, which on 4096 maps matched
    // `SPOT_SHADOW_TEXEL_SIZE` (55/4096) for a cascade 55 units across.
    let is_world_directional = view_bindings::lights.ambient_color.a < 0.0 && !is_spot;
    let texel_m = select(texel_size, max(texel_size / 70.0, 0.00390625), is_world_directional);
    // Empirically chosen fudge factor to make PCF look better across different CSM cascades
    let f = map(0.00390625, 0.022949219, 0.015, 0.035, texel_m);
    return f * blur_size / (texel_m * shadow_map_size);
}

fn sample_shadow_map_jimenez_fourteen(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
    frag_coord_xy: vec2<f32>,
    texel_size: f32,
    blur_size: f32,
    temporal: bool,
    is_spot: bool,
) -> f32 {
    let rotation_matrix = random_rotation_matrix(frag_coord_xy, temporal);
    let uv_offset_scale = calculate_uv_offset_scale_jimenez_fourteen(texel_size, blur_size, is_spot);

    // https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare (slides 120-135)
    let sample_offset0 = (rotation_matrix * utils::SPIRAL_OFFSET_0_) * uv_offset_scale;
    let sample_offset1 = (rotation_matrix * utils::SPIRAL_OFFSET_1_) * uv_offset_scale;
    let sample_offset2 = (rotation_matrix * utils::SPIRAL_OFFSET_2_) * uv_offset_scale;
    let sample_offset3 = (rotation_matrix * utils::SPIRAL_OFFSET_3_) * uv_offset_scale;
    let sample_offset4 = (rotation_matrix * utils::SPIRAL_OFFSET_4_) * uv_offset_scale;
    let sample_offset5 = (rotation_matrix * utils::SPIRAL_OFFSET_5_) * uv_offset_scale;
    let sample_offset6 = (rotation_matrix * utils::SPIRAL_OFFSET_6_) * uv_offset_scale;
    let sample_offset7 = (rotation_matrix * utils::SPIRAL_OFFSET_7_) * uv_offset_scale;

    var sum = 0.0;
    sum += sample_shadow_map_hardware(light_local + sample_offset0, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset1, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset2, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset3, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset4, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset5, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset6, depth, array_index);
    sum += sample_shadow_map_hardware(light_local + sample_offset7, depth, array_index);
    return sum / 8.0;
}

/// Performs the blocker search portion of percentage-closer soft shadows (PCSS).
/// This is the variation used for directional lights.
///
/// We can't use Castano '13 here because that has a hard-wired fixed size, while
/// the PCSS algorithm requires a search size that varies based on the size of
/// the light. So we instead use the D3D sample point positions, spaced according
/// to the search size, to provide a sample pattern in a similar manner to the
/// cubemap sampling approach we use for PCF.
///
/// `search_size` is the size of the search region in texels.
fn search_for_blockers_in_shadow_map(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
    texel_size: f32,
    search_size: f32,
) -> f32 {
    let shadow_map_size = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_offset_scale = search_size / (texel_size * shadow_map_size);

    let offset0 = D3D_SAMPLE_POINT_POSITIONS[0] * uv_offset_scale;
    let offset1 = D3D_SAMPLE_POINT_POSITIONS[1] * uv_offset_scale;
    let offset2 = D3D_SAMPLE_POINT_POSITIONS[2] * uv_offset_scale;
    let offset3 = D3D_SAMPLE_POINT_POSITIONS[3] * uv_offset_scale;
    let offset4 = D3D_SAMPLE_POINT_POSITIONS[4] * uv_offset_scale;
    let offset5 = D3D_SAMPLE_POINT_POSITIONS[5] * uv_offset_scale;
    let offset6 = D3D_SAMPLE_POINT_POSITIONS[6] * uv_offset_scale;
    let offset7 = D3D_SAMPLE_POINT_POSITIONS[7] * uv_offset_scale;

    var sum = vec2(0.0);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset0, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset1, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset2, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset3, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset4, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset5, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset6, depth, array_index);
    sum += search_for_blockers_in_shadow_map_hardware(light_local + offset7, depth, array_index);

    if (sum.y == 0.0) {
        return 0.0;
    }
    return sum.x / sum.y;
}

// NVForever (#7061): `is_spot` is true for a spot light's map and false for a directional
// cascade; the Temporal filter scales its radius by it.
fn sample_shadow_map(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
    frag_coord_xy: vec2<f32>,
    texel_size: f32,
    is_spot: bool,
) -> f32 {
    @if(SHADOW_FILTER_METHOD_GAUSSIAN)
    return sample_shadow_map_castano_thirteen(light_local, depth, array_index);
    @elif(SHADOW_FILTER_METHOD_TEMPORAL)
    return sample_shadow_map_jimenez_fourteen(
        light_local, depth, array_index, frag_coord_xy, texel_size, 1.0, true, is_spot);
    @elif(SHADOW_FILTER_METHOD_HARDWARE_2X2)
    return sample_shadow_map_hardware(light_local, depth, array_index);
    @else
    // This needs a default return value to avoid shader compilation errors if it's compiled with no SHADOW_FILTER_METHOD_* defined.
    // (eg. if the normal prepass is enabled it ends up compiling this due to the normal prepass depending on pbr_functions, which depends on shadows)
    // This should never actually get used, as anyone using bevy's lighting/shadows should always have a SHADOW_FILTER_METHOD defined.
    // Set to 0 to make it obvious that something is wrong.
    return 0.0;
}

/// Samples the shadow map for a directional light when percentage-closer soft
/// shadows are being used.
///
/// We first search for a *blocker*, which is the average depth value of any
/// shadow map samples that are adjacent to the sample we're considering. That
/// allows us to determine the penumbra size; a larger gap between the blocker
/// and the depth of this sample results in a wider penumbra. Finally, we sample
/// the shadow map the same way we do in PCF, using that penumbra width.
///
/// A good overview of the technique:
/// <https://medium.com/@varunm100/soft-shadows-for-mobile-ar-9e8da2e6f4ba>
fn sample_shadow_map_pcss(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
    frag_coord_xy: vec2<f32>,
    texel_size: f32,
    light_size: f32,
    is_spot: bool,
) -> f32 {
    // Determine the average Z value of the closest blocker.
    let z_blocker = search_for_blockers_in_shadow_map(
        light_local, depth, array_index, texel_size, light_size);

    // Don't let the blur size go below 0.5, or shadows will look unacceptably aliased.
    let blur_size = max((z_blocker - depth) * light_size / depth, 0.5);

    // FIXME: We can't use Castano '13 here because that has a hard-wired fixed
    // size. So we instead use Jimenez '14 unconditionally. In the non-temporal
    // variant this is unfortunately rather noisy. This may be improvable in the
    // future by generating a mip chain of the shadow map and using that to
    // provide better blurs.
    @if(SHADOW_FILTER_METHOD_TEMPORAL)
    return sample_shadow_map_jimenez_fourteen(
        light_local, depth, array_index, frag_coord_xy, texel_size, blur_size, true, is_spot);
    @else   // SHADOW_FILTER_METHOD_TEMPORAL
    return sample_shadow_map_jimenez_fourteen(
        light_local, depth, array_index, frag_coord_xy, texel_size, blur_size, false, is_spot);
}

// Point-sampled directional shadow depth lookup for blocker search (no bilinear silhouette
// bleed across depth discontinuities).
fn nvf_load_directional_depth(
    uv: vec2<f32>,
    map_size: vec2<f32>,
    array_index: i32,
) -> f32 {
    let max_coord = vec2<i32>(map_size) - vec2<i32>(1);
    let coord = clamp(vec2<i32>(floor(uv * map_size)), vec2<i32>(0), max_coord);
    @if(NO_ARRAY_TEXTURES_SUPPORT)
    return textureLoad(view_bindings::directional_shadow_textures, coord, 0);
    @else
    return textureLoad(view_bindings::directional_shadow_textures, coord, array_index, 0);
}

// NVForever Physical lighting directional PCSS (sky.rs `physical_sun_pcss_size`, Cascades 0 & 1):
// orthographic world-unit blocker search (tap 0 at the fragment plus 8 rotated Vogel taps,
// point-sampled via `textureLoad`, with uphill receiver-plane depth adjustment `dz_dtexel`; the
// plain filter where it finds no blocker) followed by an IGN-rotated Vogel-disk
// variable-penumbra PCF.
// The 1+8 search taps, the search radius (2.5 texels plus a blocker 180 units away), the
// penumbra limits (0.75 to 9.5 texels on cascade 0, 6 on cascade 1, held to the search
// radius), and the 16 filter taps (12 under temporal jitter or the temporal filter) are
// engineering choices [design; docs/design/graphics-enhanced.md §3.25].
fn nvf_sample_directional_pcss(
    light_local: vec2<f32>,
    depth: f32,
    array_index: i32,
    frag_coord_xy: vec2<f32>,
    texel_size: f32,
    z_per_unit: f32,
    dz_dtexel: vec2<f32>,
    light_size: f32,
    cascade_index: u32,
) -> f32 {
    @if(PCSS_SAMPLERS_AVAILABLE) {
    let shadow_map_size = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let inv_map = 1.0 / shadow_map_size;
    let max_penumbra = select(6.0, 9.5, cascade_index == 0u);
    let search_texels = clamp(2.5 + 180.0 * light_size / max(texel_size, 0.25), 2.5, max_penumbra);

    @if(TEMPORAL_JITTER || SHADOW_FILTER_METHOD_TEMPORAL)
    let temporal = true;
    @else
    let temporal = false;

    let frame_seed = select(1u, view_bindings::globals.frame_count, temporal);
    let base_angle = interleaved_gradient_noise(frag_coord_xy, frame_seed) * 6.2831853;

    var blocker_dz_sum = 0.0;
    var blocker_count = 0.0;
    for (var i = 0u; i <= 8u; i += 1u) {
        var off_texels = vec2<f32>(0.0);
        if (i > 0u) {
            let r = sqrt((f32(i) - 0.5) / 8.0);
            let theta = f32(i) * NVF_GOLDEN_ANGLE + base_angle;
            off_texels = vec2<f32>(cos(theta), sin(theta)) * (r * search_texels);
        }
        let sampled_z = nvf_load_directional_depth(light_local + off_texels * inv_map, shadow_map_size, array_index);
        let tap_depth = clamp(depth + max(dot(dz_dtexel, off_texels), 0.0), 0.0, 1.0);
        if (sampled_z > tap_depth) {
            blocker_dz_sum += sampled_z - tap_depth;
            blocker_count += 1.0;
        }
    }
    // No blocker among the search taps: the camera's plain filter at the fragment, as Bevy's
    // own PCSS still filters there; a thin caster (a wire, a fence rail, grass) between the
    // taps keeps its shadow instead of the fragment being lit at once.
    if (blocker_count <= 0.0) {
        return sample_shadow_map(light_local, depth, array_index, frag_coord_xy, texel_size, false);
    }

    let blocker_dist = (blocker_dz_sum / blocker_count) / max(z_per_unit, 1e-7);
    let penumbra_texels = clamp((blocker_dist * light_size) / max(texel_size, 1e-4), 0.75, search_texels);

    let n_taps = select(16u, 12u, temporal);
    let inv_n = 1.0 / f32(n_taps);
    var shadow = 0.0;
    for (var i = 0u; i < n_taps; i += 1u) {
        let r = sqrt((f32(i) + 0.5) * inv_n);
        let theta = f32(i) * NVF_GOLDEN_ANGLE + base_angle;
        let off_texels = vec2<f32>(cos(theta), sin(theta)) * (r * penumbra_texels);
        let tap_depth = clamp(depth + max(dot(dz_dtexel, off_texels), 0.0), 0.0, 1.0);
        shadow += sample_shadow_map_hardware(light_local + off_texels * inv_map, tap_depth, array_index);
    }
    return shadow * inv_n;
    } @else {
    return sample_shadow_map(light_local, depth, array_index, frag_coord_xy, texel_size, false);
    }
}

// NVForever held light shadow maps (light.rs `HoldLightShadowMaps`): the cube of the
// point shadow texture a light's map is in. A light the game gives a slot carries slot + 1
// in bits 16..23 of its flags (bits 24..31 hold its fade); any other light's cube is its
// index, as in Bevy.
fn nvf_point_shadow_cube(light_id: u32) -> i32 {
    let slot = (view_bindings::clustered_lights.data[light_id].flags >> 16u) & 0xffu;
    return i32(select(light_id, slot - 1u, slot != 0u));
}

// NVForever ALCS far maps (light.rs `HoldLightShadowMaps::far_slots`, `NVF_FAR_CUBE`): a
// light the game keeps in the far cube texture carries 128 + its slot there; its maps are
// in `nvf_point_shadow_far_textures`, of another side.
const NVF_FAR_CUBE: u32 = 128u;

fn nvf_point_far(light_id: u32) -> bool {
    let slot = (view_bindings::clustered_lights.data[light_id].flags >> 16u) & 0xffu;
    return slot > NVF_FAR_CUBE;
}

// The side of the texture a light's cube is in, texels.
@if(!NO_CUBE_ARRAY_TEXTURES_SUPPORT)
fn nvf_point_side(far: bool) -> f32 {
    if far {
        return f32(textureDimensions(view_bindings::nvf_point_shadow_far_textures).x);
    }
    return f32(textureDimensions(view_bindings::point_shadow_textures).x);
}

// A far light's texels against the first texture's, each way: the lights' normal bias is
// scaled by the first texture's texel (light.rs `extract_lights`).
@if(!NO_CUBE_ARRAY_TEXTURES_SUPPORT)
fn nvf_point_texel_scale(light_id: u32) -> f32 {
    if nvf_point_far(light_id) {
        return nvf_point_side(false) / nvf_point_side(true);
    }
    return 1.0;
}
@if(NO_CUBE_ARRAY_TEXTURES_SUPPORT)
fn nvf_point_texel_scale(light_id: u32) -> f32 {
    return 1.0;
}

// One compared read of a light's cube (hardware 2x2), and one plain read of its depth.
@if(!NO_CUBE_ARRAY_TEXTURES_SUPPORT)
fn nvf_point_compare(dir: vec3<f32>, far: bool, cube: i32, depth: f32) -> f32 {
    if far {
        return textureSampleCompareLevel(
            view_bindings::nvf_point_shadow_far_textures,
            view_bindings::point_shadow_textures_comparison_sampler,
            dir,
            cube,
            depth,
        );
    }
    return textureSampleCompareLevel(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_comparison_sampler,
        dir,
        cube,
        depth,
    );
}

@if(!NO_CUBE_ARRAY_TEXTURES_SUPPORT && PCSS_SAMPLERS_AVAILABLE)
fn nvf_point_depth(dir: vec3<f32>, far: bool, cube: i32) -> f32 {
    if far {
        return textureSampleLevel(
            view_bindings::nvf_point_shadow_far_textures,
            view_bindings::point_shadow_textures_linear_sampler,
            dir,
            cube,
            0u,
        );
    }
    return textureSampleLevel(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_linear_sampler,
        dir,
        cube,
        0u,
    );
}

// NVForever held light shadow maps: the layer of the directional shadow texture a spot
// light's map is in. A light given a slot carries its layer + 1 in bits 16..23 of its
// flags; any other light's layer is its index plus the offset, as in Bevy.
fn nvf_spot_shadow_layer(light_id: u32) -> i32 {
    let layer = (view_bindings::clustered_lights.data[light_id].flags >> 16u) & 0xffu;
    return select(
        i32(light_id) + view_bindings::lights.spot_light_shadowmap_offset,
        i32(layer) - 1,
        layer != 0u,
    );
}

// NOTE: Due to the non-uniform control flow in `shadows::fetch_point_shadow`,
// we must use the Level variant of textureSampleCompare to avoid undefined
// behavior due to some of the fragments in a quad (2x2 fragments) being
// processed not being sampled, and this messing with mip-mapping functionality.
// The shadow maps have no mipmaps so Level just samples from LOD 0.
fn sample_shadow_cubemap_hardware(light_local: vec3<f32>, depth: f32, light_id: u32) -> f32 {
    @if(NO_CUBE_ARRAY_TEXTURES_SUPPORT)
    return textureSampleCompare(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_comparison_sampler,
        light_local,
        depth
    );
    @else
    return textureSampleCompareLevel(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_comparison_sampler,
        light_local,
        nvf_point_shadow_cube(light_id),
        depth
    );
}

/// Performs one sample of the blocker search. This variation of the blocker
/// search function is for point and spot lights.
fn search_for_blockers_in_shadow_cubemap_hardware(
    light_local: vec3<f32>,
    depth: f32,
    light_id: u32,
) -> vec2<f32> {
    @if(WEBGL2) {
    // Make sure that the WebGL 2 compiler doesn't see `sampled_depth` sampled
    // with different samplers, or it'll blow up.
    return vec2(0.0);
    } @else {

    @if(PCSS_SAMPLERS_AVAILABLE) {

    @if(NO_CUBE_ARRAY_TEXTURES_SUPPORT)
    let sampled_depth = textureSample(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_linear_sampler,
        light_local,
    );
    @else
    let sampled_depth = textureSample(
        view_bindings::point_shadow_textures,
        view_bindings::point_shadow_textures_linear_sampler,
        light_local,
        nvf_point_shadow_cube(light_id),
    );

    return select(vec2(0.0), vec2(sampled_depth, 1.0), sampled_depth >= depth);

    } @else {
    return vec2(0.0);
    }

    }
}

fn sample_shadow_cubemap_at_offset(
    position: vec2<f32>,
    coeff: f32,
    x_basis: vec3<f32>,
    y_basis: vec3<f32>,
    light_local: vec3<f32>,
    depth: f32,
    light_id: u32,
) -> f32 {
    return sample_shadow_cubemap_hardware(
        light_local + position.x * x_basis + position.y * y_basis,
        depth,
        light_id
    ) * coeff;
}

/// Computes the search position and performs one sample of the blocker search.
/// This variation of the blocker search function is for point and spot lights.
///
/// `x_basis`, `y_basis`, and `light_local` form an orthonormal basis over which
/// the blocker search happens.
fn search_for_blockers_in_shadow_cubemap_at_offset(
    position: vec2<f32>,
    x_basis: vec3<f32>,
    y_basis: vec3<f32>,
    light_local: vec3<f32>,
    depth: f32,
    light_id: u32,
) -> vec2<f32> {
    return search_for_blockers_in_shadow_cubemap_hardware(
        light_local + position.x * x_basis + position.y * y_basis,
        depth,
        light_id
    );
}

/// This more or less does what Castano13 does, but in 3D space. Castano13 is
/// essentially an optimized 2D Gaussian filter that takes advantage of the
/// bilinear filtering hardware to reduce the number of samples needed. This
/// trick doesn't apply to cubemaps, so we manually apply a Gaussian filter over
/// the standard 8xMSAA pattern instead.
fn sample_shadow_cubemap_gaussian(
    light_local: vec3<f32>,
    depth: f32,
    scale: f32,
    distance_to_light: f32,
    light_id: u32,
) -> f32 {
    // Create an orthonormal basis so we can apply a 2D sampling pattern to a
    // cubemap.
    let basis = orthonormalize(normalize(light_local)) * scale * distance_to_light;

    var sum: f32 = 0.0;
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[0], D3D_SAMPLE_POINT_COEFFS[0],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[1], D3D_SAMPLE_POINT_COEFFS[1],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[2], D3D_SAMPLE_POINT_COEFFS[2],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[3], D3D_SAMPLE_POINT_COEFFS[3],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[4], D3D_SAMPLE_POINT_COEFFS[4],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[5], D3D_SAMPLE_POINT_COEFFS[5],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[6], D3D_SAMPLE_POINT_COEFFS[6],
        basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[7], D3D_SAMPLE_POINT_COEFFS[7],
        basis[0], basis[1], light_local, depth, light_id);
    return sum;
}

/// This is a port of the Jimenez14 filter above to the 3D space. It jitters the
/// points in the spiral pattern after first creating a 2D orthonormal basis
/// along the principal light direction.
fn sample_shadow_cubemap_jittered(
    light_local: vec3<f32>,
    depth: f32,
    frag_coord_xy: vec2<f32>,
    scale: f32,
    distance_to_light: f32,
    light_id: u32,
    temporal: bool,
) -> f32 {
    let rotation_matrix = random_rotation_matrix(frag_coord_xy, temporal);

    let sample_offset0 = rotation_matrix * utils::SPIRAL_OFFSET_0_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset1 = rotation_matrix * utils::SPIRAL_OFFSET_1_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset2 = rotation_matrix * utils::SPIRAL_OFFSET_2_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset3 = rotation_matrix * utils::SPIRAL_OFFSET_3_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset4 = rotation_matrix * utils::SPIRAL_OFFSET_4_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset5 = rotation_matrix * utils::SPIRAL_OFFSET_5_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset6 = rotation_matrix * utils::SPIRAL_OFFSET_6_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;
    let sample_offset7 = rotation_matrix * utils::SPIRAL_OFFSET_7_ *
        POINT_SHADOW_TEMPORAL_OFFSET_SCALE;

    // Create an orthonormal basis so we can apply a 2D sampling pattern to a
    // cubemap.
    let basis = orthonormalize(normalize(light_local)) * scale * distance_to_light;

    var sum: f32 = 0.0;
    sum += sample_shadow_cubemap_at_offset(
        sample_offset0, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset1, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset2, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset3, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset4, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset5, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset6, 0.125, basis[0], basis[1], light_local, depth, light_id);
    sum += sample_shadow_cubemap_at_offset(
        sample_offset7, 0.125, basis[0], basis[1], light_local, depth, light_id);
    return sum;
}

fn sample_shadow_cubemap(
    light_local: vec3<f32>,
    distance_to_light: f32,
    depth: f32,
    light_id: u32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    @if(SHADOW_FILTER_METHOD_GAUSSIAN)
    return sample_shadow_cubemap_gaussian(
        light_local, depth, POINT_SHADOW_SCALE, distance_to_light, light_id);
    @elif(SHADOW_FILTER_METHOD_TEMPORAL)
    return sample_shadow_cubemap_jittered(
        light_local, depth, frag_coord_xy, POINT_SHADOW_SCALE, distance_to_light, light_id, true);
    @elif(SHADOW_FILTER_METHOD_HARDWARE_2X2)
    return sample_shadow_cubemap_hardware(light_local, depth, light_id);
    @else
    // This needs a default return value to avoid shader compilation errors if it's compiled with no SHADOW_FILTER_METHOD_* defined.
    // (eg. if the normal prepass is enabled it ends up compiling this due to the normal prepass depending on pbr_functions, which depends on shadows)
    // This should never actually get used, as anyone using bevy's lighting/shadows should always have a SHADOW_FILTER_METHOD defined.
    // Set to 0 to make it obvious that something is wrong.
    return 0.0;
}

/// Searches for PCSS blockers in a cubemap. This is the variant of the blocker
/// search used for point and spot lights.
///
/// This follows the logic in `sample_shadow_cubemap_gaussian`, but uses linear
/// sampling instead of percentage-closer filtering.
///
/// The `scale` parameter represents the size of the light.
fn search_for_blockers_in_shadow_cubemap(
    light_local: vec3<f32>,
    depth: f32,
    scale: f32,
    distance_to_light: f32,
    light_id: u32,
) -> f32 {
    // Create an orthonormal basis so we can apply a 2D sampling pattern to a
    // cubemap.
    let basis = orthonormalize(normalize(light_local)) * scale * distance_to_light;

    var sum: vec2<f32> = vec2(0.0);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[0], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[1], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[2], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[3], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[4], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[5], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[6], basis[0], basis[1], light_local, depth, light_id);
    sum += search_for_blockers_in_shadow_cubemap_at_offset(
        D3D_SAMPLE_POINT_POSITIONS[7], basis[0], basis[1], light_local, depth, light_id);

    if (sum.y == 0.0) {
        return 0.0;
    }
    return sum.x / sum.y;
}

/// Samples the shadow map for a point or spot light when percentage-closer soft
/// shadows are being used.
///
/// A good overview of the technique:
/// <https://medium.com/@varunm100/soft-shadows-for-mobile-ar-9e8da2e6f4ba>
fn sample_shadow_cubemap_pcss(
    light_local: vec3<f32>,
    distance_to_light: f32,
    depth: f32,
    light_id: u32,
    light_size: f32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let z_blocker = search_for_blockers_in_shadow_cubemap(
        light_local, depth, light_size, distance_to_light, light_id);

    // Don't let the blur size go below 0.5, or shadows will look unacceptably aliased.
    let blur_size = max((z_blocker - depth) * light_size / depth, 0.5);

    @if(SHADOW_FILTER_METHOD_TEMPORAL)
    return sample_shadow_cubemap_jittered(
        light_local, depth, frag_coord_xy, POINT_SHADOW_SCALE * blur_size, distance_to_light, light_id, true);
    @else
    return sample_shadow_cubemap_jittered(
        light_local, depth, frag_coord_xy, POINT_SHADOW_SCALE * blur_size, distance_to_light, light_id, false);
}

// NVForever ALCS soft shadows (2026-11-24): percentage-closer soft shadows of a point light
// in world units, in place of `sample_shadow_cubemap_pcss` for the game's lamps. Bevy's
// version scales its blocker search and its filter by the light's size as a plain number
// (`scale * distance_to_light`, sizes of a fraction of a metre in mind) and compares
// clip-space depths: with the game's units (a lamp's size is 24) the search swept most of
// the cube and the filter grew to many texels, each tap compared against the one depth of
// the fragment, so every surface at an angle to the light shadowed itself in stripes.
//
// Here everything is a distance from the light:
// - `frag_ls`: from the light to the fragment, already offset by the light's biases;
// - `normal`: the fragment's surface normal. A tap to the side of the fragment is compared
//   against where the fragment's own surface (the plane through it) lies along that tap,
//   not against the fragment's distance: a surface does not shadow itself however wide the
//   filter or steep its angle to the light (a receiver-plane bias, exact for a flat one);
// - `proj`: the light's `light_custom_data` (clip z and w from the major-axis distance);
// - `light_size`: the light's radius, world units.
// The search covers `NVF_SOFT_SEARCH_SCALE` times the light as seen from the fragment
// (`light_size / distance`), with a tap at the fragment itself so a small thing next to
// its shadow is always found; the filter's width is the penumbra of the blockers found,
// `light_size * (receiver - blocker) / blocker`, never under `NVF_SOFT_FILTER_MIN` texels
// and never over the search's radius. The taps turn by a per-pixel angle, a new one each
// frame while the view jitters (TAA, FSR, DLSS), which then smooth it.
//
// The filter is held to the search (2026-11-25): seen from the light, a blocker shades the
// fragment from as far to the side as its penumbra is wide, so a filter wider than the
// search blurred a shadow whose outer part the search never found: a faint blob with a
// hard outline in place of the shadow, where a lamp hangs close over what it lights and the
// floor is far below (playtest 2026-11-24: "character shadows look better on Performance").
// The widest filter is `NVF_SOFT_FILTER_MAX` (it was 0.07, 4 degrees: a body's shadow two
// metres from a lamp was blurred over 30 cm and gone; at 0.03 a seated man's shadow on the
// floor under a lamp by his head was still a smudge next to the plain filter's).
//
// With `light_size` 0 (the game's lamps without soft shadows, its Performance choice) there
// is no search: a fixed filter of `NVF_SOFT_FILTER_MIN` texels with fewer taps, smooth
// edges at the cost of Bevy's 8-tap filter. That one spans a fraction of a texel of the
// lamps' maps: a shadow's edge showed each texel as a block, and a moving edge jumped
// block by block (playtest 2026-11-24).
const NVF_SOFT_SEARCH_TAPS: u32 = 8u;
const NVF_SOFT_FILTER_TAPS: u32 = 12u;
const NVF_PLAIN_FILTER_TAPS: u32 = 8u;
// The narrowest filter, in texels of the light's map: wide enough that a map's texels do
// not show as blocks along a shadow's edge.
const NVF_SOFT_FILTER_MIN: f32 = 1.75;
// The widest search and filter, as a tangent from the light (about 0.9 degrees: 5 cm at
// 3.5 m, four times the plain filter of a 1024 map), and the search's radius over the
// light's width as the fragment sees it (2: blockers down to a third of the way from the
// light are found over their whole penumbra).
const NVF_SOFT_FILTER_MAX: f32 = 0.015;
const NVF_SOFT_SEARCH_SCALE: f32 = 2.0;
const NVF_GOLDEN_ANGLE: f32 = 2.39996323;

// The major-axis distance a clip-space depth of the light's projection stands for.
fn nvf_point_shadow_major(depth: f32, proj: vec4<f32>) -> f32 {
    let d = proj.x - depth * proj.y;
    return (proj.z - depth * proj.w) / select(d, 1.0e-12, abs(d) < 1.0e-12);
}

// The clip-space depth of a major-axis distance.
fn nvf_point_shadow_depth(major: f32, proj: vec4<f32>) -> f32 {
    let zw = -major * proj.xy + proj.zw;
    return zw.x / zw.y;
}

// How far from the light the fragment's own surface lies along a tap (`tap`: from the
// light, world axes, any length), less a margin of `margin` texels (`texel`: a texel's
// width as a tangent) for the compare's 2x2 footprint, wider on a slope. `plane` is
// `dot(normal, frag_ls)`: negative where the surface faces the light. Kept within half and
// twice the fragment's distance: a tap along the surface never reaches it.
fn nvf_own_surface(tap: vec3<f32>, normal: vec3<f32>, plane: f32, receiver: f32, texel: f32, margin: f32) -> f32 {
    var own = receiver;
    var slope = 0.0;
    if (plane < 0.0) {
        let facing = dot(normal, tap) / length(tap);
        own = select(2.0 * receiver, clamp(plane / (facing), 0.5 * receiver, 2.0 * receiver), facing < -1.0e-3);
        slope = min(sqrt(max(1.0 - facing * facing, 0.0)) / max(-facing, 0.05), 4.0);
    }
    return own * (1.0 - margin * texel * (1.0 + slope));
}

fn nvf_sample_shadow_cubemap_soft(
    frag_ls: vec3<f32>,
    normal: vec3<f32>,
    proj: vec4<f32>,
    light_size: f32,
    light_id: u32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let flip = vec3(1.0, 1.0, -1.0);
    @if(NO_CUBE_ARRAY_TEXTURES_SUPPORT) {
    let a = abs(frag_ls);
    return sample_shadow_cubemap_hardware(frag_ls * flip, nvf_point_shadow_depth(max(a.x, max(a.y, a.z)), proj), light_id);
    } @else {

    let receiver = max(length(frag_ls), 1.0e-4);
    // From the light to the fragment, world axes; the lookups flip z (cubemaps are
    // left-handed), the fragment's plane is tested in world axes.
    let dir = frag_ls / receiver;
    let basis = orthonormalize(dir);
    let plane = dot(normal, frag_ls);
    // NVForever ALCS far maps: the light's texture and its slot there.
    let far = nvf_point_far(light_id);
    let cube = nvf_point_shadow_cube(light_id) & i32(NVF_FAR_CUBE - 1u);
    let side = nvf_point_side(far);
    // A texel's width as a tangent from the light (a face spans 2 over its side).
    let texel = 2.0 / side;

    @if(TEMPORAL_JITTER)
    let turn = 2.0 * PI * interleaved_gradient_noise(frag_coord_xy, view_bindings::globals.frame_count);
    @else
    let turn = 2.0 * PI * interleaved_gradient_noise(frag_coord_xy, 1u);

    var filter_width = NVF_SOFT_FILTER_MIN * texel;
    var taps = NVF_PLAIN_FILTER_TAPS;
    @if(PCSS_SAMPLERS_AVAILABLE) {
    if (light_size > 0.0) {
    taps = NVF_SOFT_FILTER_TAPS;
    // 1. The blockers between the fragment and the light, over the light's width as the
    // fragment sees it. Tap 0 is the fragment's own direction.
    let search = clamp(NVF_SOFT_SEARCH_SCALE * light_size / receiver, 2.0 * texel, max(NVF_SOFT_FILTER_MAX, 2.0 * texel));
    var blockers = vec2(0.0);
    for (var i = 0u; i <= NVF_SOFT_SEARCH_TAPS; i += 1u) {
        var off = vec2(0.0);
        if (i > 0u) {
            let r = sqrt((f32(i) - 0.5) / f32(NVF_SOFT_SEARCH_TAPS));
            let angle = f32(i) * NVF_GOLDEN_ANGLE + turn;
            off = vec2(cos(angle), sin(angle)) * r * search;
        }
        let tap = dir + basis[0] * off.x + basis[1] * off.y;
        let sampled = nvf_point_depth(tap * flip, far, cube);
        let a = abs(tap);
        // The blocker's distance from the light along this tap.
        let blocker = nvf_point_shadow_major(sampled, proj) * length(tap) / max(a.x, max(a.y, a.z));
        if (blocker < nvf_own_surface(tap, normal, plane, receiver, texel, 2.0)) {
            blockers += vec2(blocker, 1.0);
        }
    }
    if (blockers.y == 0.0) {
        return 1.0;
    }
    let blocker = blockers.x / blockers.y;
    filter_width = clamp(light_size * (receiver - blocker) / max(blocker * receiver, 1.0e-4), NVF_SOFT_FILTER_MIN * texel, search);
    }
    }

    // 2. The share of the light that reaches the fragment's surface over the penumbra's
    // width.
    var lit = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        let r = sqrt((f32(i) + 0.5) / f32(taps));
        let angle = f32(i) * NVF_GOLDEN_ANGLE + turn;
        let off = vec2(cos(angle), sin(angle)) * r * filter_width;
        let tap = dir + basis[0] * off.x + basis[1] * off.y;
        let a = abs(tap);
        let reference = nvf_own_surface(tap, normal, plane, receiver, texel, 1.5);
        let major = reference * max(a.x, max(a.y, a.z)) / length(tap);
        lit += nvf_point_compare(tap * flip, far, cube, nvf_point_shadow_depth(major, proj));
    }
    return lit / f32(taps);

    }
}
