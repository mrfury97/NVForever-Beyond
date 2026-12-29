import package::{
    render::{
        pbr_types,
        pbr_bindings,
        mesh_view_bindings as view_bindings,
        mesh_view_types,
        pbr_lighting as lighting,
        pbr_lighting::{LAYER_BASE, LAYER_CLEARCOAT},
        clustered_forward as clustering,
        shadows,
        pbr_ambient as ambient,
        view_transformations,
        utils,
        mesh_types::{
            MESH_FLAGS_SHADOW_RECEIVER_BIT,
            MESH_FLAGS_SIGN_DETERMINANT_MODEL_3X3_BIT,
            MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT,
        },
    },
    ssr::raymarch,
};
import package::render::mesh_view_bindings::globals;
import package::render::view_transformations::{position_world_to_ndc};
import bevy_render::maths::{E, powsafe};
// NVForever Bend screen-space shadows (nvforever bend_shadows.rs).
@if(NVF_BEND_SHADOWS) import nvforever::bend_shadows_lighting::{nvf_bend_shadow, nvf_bend_debug_texel};
// NVForever world-space skylighting + micro-shadowing (nvforever skylighting.rs).
@if(NVF_SKYLIGHTING) import nvforever::skylighting_sample::{nvf_micro_shadow, nvf_world_sky_vis, nvf_combine_sky_vis, nvf_skylight_debug_color};
// NVForever light loop hooks (#6219; engine/vendor/README.md, bevy_pbr "Light loop hooks"):
// nvforever lights.rs sets NVF_LIGHTS_DISPLAY (the display-value sum, with the reflection gate)
// or NVF_LIGHTS_PHYSICAL (Physical lighting) on this shader for the run, with NVF_LIGHTS_SSS
// (subsurface scattering), NVF_LIGHTS_RT_SHADOWS (the RT lamp shadows' hard arm, display-value
// only) and NVF_LIGHTS_PAIRING (Physical lighting's reflection pairing) where the run has them.
// Without them the lighting is Bevy's (apply_pbr_lighting calls nvf_apply_pbr_lighting
// with weights of 1, which only the hooks read).
// NVForever RT lamp shadows (nvforever rt_shadows.rs).
@if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS) import nvforever::rt_shadows::{nvf_rt_visibility, nvf_rt_slot_of, nvf_rt_debug, nvf_rt_debug_colour};
// NVForever RTGI volume (nvforever rtgi_volume.rs).
@if(NVF_LIGHTS_DISPLAY && NVF_RTGI_VOLUME) import nvforever::rtgi_volume::{nvf_rtgi_light, nvf_rtgi_view};
@if(NVF_LIGHTS_DISPLAY && NVF_RTGI_VOLUME && NVF_RT_CONTACT_AO) import nvforever::rt_shadows::{nvf_contact_albedo, nvf_contact_material_ao};
@if(NVF_LIGHTS_PHYSICAL && NVF_RTGI_VOLUME) import nvforever::rtgi_volume::{nvf_rtgi_physical, nvf_rtgi_view};
// NVForever subsurface scattering (nvforever sss.rs).
@if(NVF_LIGHTS_SSS && NVF_SKIN_SSS) import nvforever::sss::{nvf_sss_point_skin, nvf_sss_spot_skin, nvf_sss_directional_skin};
@if(NVF_LIGHTS_SSS && NVF_FOLIAGE_SSS) import nvforever::sss::{nvf_sss_point_foliage, nvf_sss_spot_foliage, nvf_sss_directional_foliage};
@if(NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT) import nvforever::sss::nvf_skin_last_diffuse;
@if(NVF_LIGHTS_SSS && NVF_SKIN_SSS && ENVIRONMENT_MAP) import nvforever::sss::nvf_skin_sky;
@if(NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT) import nvforever::sss::nvf_skin_post_scatter;
@if(NVF_LIGHTS_SSS && NVF_HAIR && NVF_SKIN_ALBEDO && DEPTH_PREPASS) import nvforever::sss::nvf_hair_mark;
@if(NVF_LIGHTS_SSS && NVF_HAIR) import nvforever::sss::{nvf_sss_point_hair, nvf_sss_spot_hair, nvf_sss_directional_hair};
@if(NVF_LIGHTS_SSS && NVF_OUTFIT) import nvforever::sss::{nvf_sss_point_outfit, nvf_sss_spot_outfit, nvf_sss_directional_outfit};
@if(NVF_LIGHTS_SSS && NVF_OUTFIT && ENVIRONMENT_MAP) import nvforever::sss::nvf_outfit_sheen_sky;
// NVForever ambient occlusion (nvforever ssao_lighting.rs).
@if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_display, nvf_ao_multibounce_linear, nvf_lamp_visibility, nvf_shadowed_lamp_visibility, nvf_specular_visibility};
@if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;
@if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_linear, nvf_lamp_visibility, nvf_physical_bent_normal, nvf_physical_occlusion, nvf_shadowed_lamp_visibility};
@if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;
// NVForever sun visibility (nvforever sun_visibility.rs).
@if(NVF_SUN_VISIBILITY) import nvforever::sun_visibility::{nvf_sun_visibility, nvf_sun_visibility_parts, nvf_sun_debug_value, nvf_sun_debug_mode};

@if(STANDARD_MATERIAL_SPECULAR_TRANSMISSION) import package::transmission;

@if(IRRADIANCE_VOLUME) import package::light_probe::irradiance_volume;

@if(MESHLET_MESH_MATERIAL_PASS) import package::meshlet::visibility_buffer_resolve::VertexOutput;
@elif(PREPASS_PIPELINE) import package::prepass::io::VertexOutput;
@else import package::render::forward_io::VertexOutput;

@if(ENVIRONMENT_MAP) import package::light_probe::environment_map;

@if(TONEMAP_IN_SHADER) import bevy_core_pipeline::tonemapping::{tone_mapping, screen_space_dither};


/// Biasing info needed to sample from a texture. How this is done depends on
/// whether we're rendering meshlets or regular meshes.
struct SampleBias {
    @if(MESHLET_MESH_MATERIAL_PASS)
    ddx_uv: vec2<f32>,
    @if(MESHLET_MESH_MATERIAL_PASS)
    ddy_uv: vec2<f32>,
    @else   // MESHLET_MESH_MATERIAL_PASS
    mip_bias: f32,
}

/// This is the standard 4x4 ordered dithering pattern from [1].
///
/// We can't use `array<vec4<u32>, 4>` because they can't be indexed dynamically
/// due to Naga limitations. So instead we pack into a single `vec4` and extract
/// individual bytes.
///
/// [1]: https://en.wikipedia.org/wiki/Ordered_dithering#Threshold_map
const DITHER_THRESHOLD_MAP: vec4<u32> = vec4(
    0x0a020800,
    0x060e040c,
    0x09010b03,
    0x050d070f
);

/// Processes a visibility range dither value and discards the fragment if
/// needed.
///
/// Visibility ranges, also known as HLODs, are crossfades between different
/// levels of detail.
///
/// The `dither` value ranges from [-16, 16]. When zooming out, positive values
/// are used for meshes that are in the process of disappearing, while negative
/// values are used for meshes that are in the process of appearing. In other
/// words, when the camera is moving backwards, the `dither` value counts up from
/// -16 to 0 when the object is fading in, stays at 0 while the object is
/// visible, and then counts up to 16 while the object is fading out.
/// Distinguishing between negative and positive values allows the dither
/// patterns for different LOD levels of a single mesh to mesh together properly.
@if(VISIBILITY_RANGE_DITHER)
fn visibility_range_dither(frag_coord: vec4<f32>, dither: i32) {
    // If `dither` is 0, the object is visible.
    if (dither == 0) {
        return;
    }

    // If `dither` is less than -15 or greater than 15, the object is culled.
    if (dither <= -16 || dither >= 16) {
        discard;
    }

    // Otherwise, check the dither pattern.
    let coords = vec2<u32>(floor(frag_coord.xy)) % 4u;
    let threshold = i32((DITHER_THRESHOLD_MAP[coords.y] >> (coords.x * 8)) & 0xff);
    if ((dither >= 0 && dither + threshold >= 16) || (dither < 0 && 1 + dither + threshold <= 0)) {
        discard;
    }
}

fn alpha_discard(material_flags: u32, alpha_cutoff: f32, output_color: vec4<f32>) -> vec4<f32> {
    var color = output_color;
    let alpha_mode = material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_OPAQUE {
        // NOTE: If rendering as opaque, alpha should be ignored so set to 1.0
        color.a = 1.0;
    }

    else {
        // NOTE: `MAY_DISCARD` is only defined in the alpha to coverage case if MSAA
        // was off. This special situation causes alpha to coverage to fall back to
        // alpha mask.
        @if(MAY_DISCARD)
        if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MASK ||
                alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ALPHA_TO_COVERAGE {
            if color.a >= alpha_cutoff {
                // NOTE: If rendering as masked alpha and >= the cutoff, render as fully opaque
                color.a = 1.0;
            } else {
                // NOTE: output_color.a < in.material.alpha_cutoff should not be rendered
                discard;
            }
        }
    }

    return color;
}

fn prepare_world_normal(
    world_normal: vec3<f32>,
    double_sided: bool,
    is_front: bool,
) -> vec3<f32> {
    var output: vec3<f32> = world_normal;
    @if(!VERTEX_TANGENTS && !STANDARD_MATERIAL_NORMAL_MAP)
    // NOTE: When NOT using normal-mapping, if looking at the back face of a double-sided
    // material, the normal needs to be inverted. This is a branchless version of that.
    output = (f32(!double_sided || is_front) * 2.0 - 1.0) * output;
    return output;
}

fn winding_corrected_front_facing(mesh_flags: u32, is_front: bool) -> bool {
    let positive_determinant = (mesh_flags & MESH_FLAGS_SIGN_DETERMINANT_MODEL_3X3_BIT) != 0u;
    return is_front == positive_determinant;
}

/// Calculates the three TBN vectors according to [mikktspace]. Returns a matrix
/// with T, B, N columns in that order.
///
/// [mikktspace]: http://www.mikktspace.com/
fn calculate_tbn_mikktspace(world_normal: vec3<f32>, world_tangent: vec4<f32>) -> mat3x3<f32> {
    // NOTE: The mikktspace method of normal mapping explicitly requires that the world normal NOT
    // be re-normalized in the fragment shader. This is primarily to match the way mikktspace
    // bakes vertex tangents and normal maps so that this is the exact inverse. Blender, Unity,
    // Unreal Engine, Godot, and more all use the mikktspace method. Do not change this code
    // unless you really know what you are doing.
    // http://www.mikktspace.com/
    var N: vec3<f32> = world_normal;

    // NOTE: The mikktspace method of normal mapping explicitly requires that these NOT be
    // normalized nor any Gram-Schmidt applied to ensure the vertex normal is orthogonal to the
    // vertex tangent! Do not change this code unless you really know what you are doing.
    // http://www.mikktspace.com/
    var T: vec3<f32> = world_tangent.xyz;
    var B: vec3<f32> = world_tangent.w * cross(N, T);

@if(MESHLET_MESH_MATERIAL_PASS) {
    // https://www.jeremyong.com/graphics/2023/12/16/surface-gradient-bump-mapping/#a-note-on-mikktspace-usage
    let inverse_length_n = 1.0 / length(N);
    T *= inverse_length_n;
    B *= inverse_length_n;
    N *= inverse_length_n;
}

    return mat3x3(T, B, N);
}

fn apply_normal_mapping(
    standard_material_flags: u32,
    TBN: mat3x3<f32>,
    double_sided: bool,
    is_front: bool,
    in_Nt: vec3<f32>,
) -> vec3<f32> {
    // Unpack the TBN vectors.
    var T = TBN[0];
    var B = TBN[1];
    var N = TBN[2];

    // Nt is the tangent-space normal.
    var Nt = in_Nt;
    if (standard_material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_TWO_COMPONENT_NORMAL_MAP) != 0u {
        // Only use the xy components and derive z for 2-component normal maps.
        Nt = vec3<f32>(Nt.rg * 2.0 - 1.0, 0.0);
        // NVForever two-channel normal clamp: XY outside the unit disk (BC5 endpoints,
        // filtering) gives Z 0 instead of a NaN (#2981, engine/vendor/README.md).
        Nt.z = sqrt(max(1.0 - Nt.x * Nt.x - Nt.y * Nt.y, 0.0));
    } else {
        Nt = Nt * 2.0 - 1.0;
    }
    // Normal maps authored for DirectX require flipping the y component
    if (standard_material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_FLIP_NORMAL_MAP_Y) != 0u {
        Nt.y = -Nt.y;
    }

    if double_sided && !is_front {
        Nt = -Nt;
    }

    // NOTE: The mikktspace method of normal mapping applies maps the tangent-space normal from
    // the normal map texture in this way to be an EXACT inverse of how the normal map baker
    // calculates the normal maps so there is no error introduced. Do not change this code
    // unless you really know what you are doing.
    // http://www.mikktspace.com/
    N = Nt.x * T + Nt.y * B + Nt.z * N;

    return normalize(N);
}

/// Modifies the normal to achieve a better approximate direction from the
/// environment map when using anisotropy.
///
/// This follows the suggested implementation in the `KHR_materials_anisotropy` specification:
/// https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Khronos/KHR_materials_anisotropy/README.md#image-based-lighting
@if(STANDARD_MATERIAL_ANISOTROPY)
fn bend_normal_for_anisotropy(lighting_input: ptr<function, lighting::LightingInput>) {
    // Unpack.
    let N = (*lighting_input).layers[LAYER_BASE].N;
    let roughness = (*lighting_input).layers[LAYER_BASE].roughness;
    let V = (*lighting_input).V;
    let anisotropy = (*lighting_input).anisotropy;
    let Ba = (*lighting_input).Ba;

    var bent_normal = normalize(cross(cross(Ba, V), Ba));

    // The `KHR_materials_anisotropy` spec states:
    //
    // > This heuristic can probably be improved upon
    let bendFactor = 1.0 - anisotropy * (1.0 - roughness);
    let bendFactorPow4 = bendFactor * bendFactor * bendFactor * bendFactor;
    bent_normal = normalize(mix(bent_normal, N, bendFactorPow4));

    // The `KHR_materials_anisotropy` spec states:
    //
    // > Mixing the reflection with the normal is more accurate both with and
    // > without anisotropy and keeps rough objects from gathering light from
    // > behind their tangent plane.
    let R = normalize(mix(reflect(-V, bent_normal), bent_normal, roughness * roughness));

    (*lighting_input).layers[LAYER_BASE].N = bent_normal;
    (*lighting_input).layers[LAYER_BASE].R = R;
}

/// NOTE: Correctly calculates the view vector depending on whether
/// the projection is orthographic or perspective.
fn calculate_view(
    world_position: vec4<f32>,
    is_orthographic: bool,
) -> vec3<f32> {
    var V: vec3<f32>;
    if is_orthographic {
        // Orthographic view vector
        V = normalize(vec3<f32>(view_bindings::view.clip_from_world[0].z, view_bindings::view.clip_from_world[1].z, view_bindings::view.clip_from_world[2].z));
    } else {
        // Only valid for a perspective projection
        V = normalize(view_bindings::view.world_position.xyz - world_position.xyz);
    }
    return V;
}

/// Diffuse strength is inversely related to metallicity, specular and diffuse transmission
fn calculate_diffuse_color(
    base_color: vec3<f32>,
    metallic: f32,
    specular_transmission: f32,
    diffuse_transmission: f32
) -> vec3<f32> {
    return base_color * (1.0 - metallic) * (1.0 - specular_transmission) *
        (1.0 - diffuse_transmission);
}

/// Remapping [0,1] reflectance to F0 for dielectrics
fn calculate_F0_dielectric(reflectance: vec3<f32>) -> vec3<f32> {
    return 0.16 * reflectance * reflectance;
}

/// Remapping [0,1] reflectance to F0
/// See https://google.github.io/filament/Filament.md.html#materialsystem/parameterization/remapping
fn calculate_F0(base_color: vec3<f32>, metallic: f32, reflectance: vec3<f32>) -> vec3<f32> {
    return mix(calculate_F0_dielectric(reflectance), base_color, metallic);
}

@if(CONTACT_SHADOWS && DEPTH_PREPASS)
fn calculate_contact_shadow(
    world_position: vec3<f32>,
    frag_coord: vec2<f32>,
    light_dir: vec3<f32>,
    contact_shadow_steps: u32,
) -> f32 {
    @if(BLUE_NOISE_TEXTURE)
    let noise_size = textureDimensions(view_bindings::blue_noise_texture, 0);
    @if(BLUE_NOISE_TEXTURE)
    let noise_layers = textureNumLayers(view_bindings::blue_noise_texture);
    @if(BLUE_NOISE_TEXTURE)
    let noise = textureLoad(
        view_bindings::blue_noise_texture,
        vec2<i32>(frag_coord) % vec2<i32>(noise_size),
        i32(view_bindings::globals.frame_count % noise_layers),
        0
    ).x;
    @else
    let noise = utils::interleaved_gradient_noise(frag_coord, view_bindings::globals.frame_count);

    let depth_size = vec2<f32>(textureDimensions(view_bindings::depth_prepass_texture));
    var rm = raymarch::depth_ray_march_new_from_depth(depth_size);
    // NVForever (main pass viewport): drawn below its output size (FSR, DLSS), the view fills
    // only `main_pass_viewport` of the depth texture (`DepthRayMarch::depth_uv_scale`).
    rm.depth_uv_scale = view_bindings::view.main_pass_viewport.zw / depth_size;
    rm.depth_uv_offset = view_bindings::view.main_pass_viewport.xy / depth_size;
    raymarch::depth_ray_march_from_cs(&rm, position_world_to_ndc(world_position));
    raymarch::depth_ray_march_to_ws(&rm, world_position + light_dir * view_bindings::contact_shadows_settings.length);
    rm.linear_steps = contact_shadow_steps;
    rm.depth_thickness_linear_z = view_bindings::contact_shadows_settings.thickness;
    rm.march_behind_surfaces = true;
    rm.jitter = noise;

    let rm_result = raymarch::depth_ray_march_march(&rm);
    if rm_result.hit {
        return clamp((rm_result.hit_penetration_frac - 0.5) / (1.0 - 0.5), 0.0, 1.0);
    }
    return 1.0;
}

// NVForever light loop hooks (#6219): the helpers of the display-value sum (NVF_LIGHTS_DISPLAY) and
// of Physical lighting (NVF_LIGHTS_PHYSICAL). Whether the view is a world view, which takes the
// game's lighting (nvforever lights.rs).
@if(!PREPASS_FRAGMENT)
fn nvf_display_lighting() -> bool {
    return view_bindings::lights.ambient_color.a < 0.0;
}

// The sRGB transfer, both ways (the texture's and the frame's own curve, IEC 61966-2-1):
// the display value of a linear colour, and back.
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_linear_to_display(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_display_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(pow((x + 0.055) / 1.055, vec3(2.4)), x / 12.92, x <= vec3(0.04045));
}

// Physical lighting: what is left of Bevy's ambient light in a fallback view without an environment cubemap,
// taking the ambient colour as exact IEC sRGB linear light.
@if(NVF_LIGHTS_PHYSICAL && !PREPASS_FRAGMENT)
fn nvf_ambient_ratio() -> vec3<f32> {
    let scaled = max(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure, vec3(1e-6));
    return lighting::nvf_srgb_to_linear_hdr(scaled) / scaled;
}

// Lagarde & de Rousiers (2014) Frostbite roughness-dependent specular AO.
@if(NVF_LIGHTS_PHYSICAL && !PREPASS_FRAGMENT)
fn nvf_specular_ao(NdotV: f32, ao: f32, roughness: f32) -> f32 {
    return saturate(pow(max(NdotV + ao, 1e-4), exp2(-16.0 * roughness - 1.0)) - 1.0 + ao);
}

// Whether a clustered light is the player's flashlight: the one light with Bevy's
// lightmapped-diffuse flag cleared (nvforever flashlight.rs `made`; no lightmaps are drawn).
@if(!PREPASS_FRAGMENT)
fn nvf_is_flashlight(light_id: u32) -> bool {
    return (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) == 0u;
}

// First-person shapes (`FIRST_PERSON_DEPTH`: arms, weapon, Pip-Boy) sit inside the
// flashlight's inner core when aimed in; the flashlight, spot or point, with shadows or
// without, is scaled down there so bright weapons and hands do not wash out to white
// (#3121, #3280). The diffuse scale for a light; 1 elsewhere.
@if(!PREPASS_FRAGMENT)
fn nvf_first_person_diffuse(light_id: u32) -> f32 {
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp_scale = 1.0;
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp_scale = select(1.0, 0.15, nvf_is_flashlight(light_id));
    return nvf_fp_scale;
}

// The player's flashlight's near ramp on the display sum's diffuse (#5647), the same as
// `lighting::nvf_flashlight_near` on its highlight (nvforever lights/display_shader.rs
// `flashlight_near_factor`): 0.15 of its brightness at the light, rising by a smoothstep to
// full at 400 units; 1 for every other light, and on first-person shapes, which take
// their own share (`nvf_first_person_diffuse`). Kept here so the sum does not depend on
// the lighting module's patch.
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_flashlight_near_diffuse(light_id: u32, distance_square: f32) -> f32 {
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp = true;
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp = false;
    if nvf_fp || !nvf_is_flashlight(light_id) {
        return 1.0;
    }
    let x = saturate(sqrt(max(distance_square, 0.0)) / 400.0);
    return 0.15 + 0.85 * (x * x * (3.0 - 2.0 * x));
}

// A clustered point or spot light's diffuse light on a surface at P facing N, as display
// values: colour × fade × attenuation × N.L (the uniform holds colour × fade × pi × light
// unit, nvforever lights.rs `lumens`), the flashlight's taken down near the light
// (`nvf_flashlight_near_diffuse`, #5647) and scaled on first-person shapes
// (`nvf_first_person_diffuse`).
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_point_display(light_id: u32, P: vec3<f32>, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::clustered_lights.data[light_id];
    let to_light = (*light).position_radius.xyz - P;
    let d2 = dot(to_light, to_light);
    let attenuation = lighting::getDistanceAttenuation(d2, (*light).color_inverse_square_range.w) * nvf_flashlight_near_diffuse(light_id, d2);
    let n_dot_l = saturate(dot(N, to_light * inverseSqrt(max(d2, 0.0001))));
    return (*light).color_inverse_square_range.rgb * (attenuation * n_dot_l * nvf_first_person_diffuse(light_id) * view_bindings::view.exposure / 3.14159265);
}

// The same for a spot light, with Bevy's cone falloff (bevy_pbr::lighting::spot_light).
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_spot_display(light_id: u32, P: vec3<f32>, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::clustered_lights.data[light_id];
    var spot_dir = vec3<f32>((*light).light_custom_data.x, 0.0, (*light).light_custom_data.y);
    spot_dir.y = sqrt(max(0.0, 1.0 - spot_dir.x * spot_dir.x - spot_dir.z * spot_dir.z));
    if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE) != 0u {
        spot_dir.y = -spot_dir.y;
    }
    let cd = dot(-spot_dir, normalize((*light).position_radius.xyz - P));
    let cone = saturate(cd * (*light).light_custom_data.z + (*light).light_custom_data.w);
    return nvf_point_display(light_id, P, N) * (cone * cone);
}

// The display-value sum: what is left of Bevy's ambient light in a world view, its highlight, takes the ambient
// colour as linear light: the factor from the display value to it (a^2.2 / a).
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_ambient_ratio() -> vec3<f32> {
    return pow(max(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure, vec3(1e-6)), vec3(1.2));
}

// A directional light's diffuse light on a surface facing N, as display values.
@if(NVF_LIGHTS_DISPLAY && !PREPASS_FRAGMENT)
fn nvf_directional_display(i: u32, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::lights.directional_lights[i];
    return (*light).color.rgb * (saturate(dot(N, (*light).direction_to_light.xyz)) * view_bindings::view.exposure / 3.14159265);
}

// The player's flashlight on first-person shapes takes the display sum's share (#3121,
// #3280, #5133): Bevy's light_contrib holds a light's diffuse and specular light together
// here, so the flashlight's specular part is evaluated again alone (`specular`, diffuse
// off) and the diffuse part takes nvf_first_person_diffuse, the specular part 0.10,
// as the display-value sum gives them. 1 for every other light and shape.
@if(NVF_LIGHTS_PHYSICAL && !PREPASS_FRAGMENT)
fn nvf_first_person_physical(light_id: u32, light_contrib: vec3<f32>, specular: vec3<f32>) -> vec3<f32> {
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp_specular = 1.0;
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp_specular = select(1.0, 0.10, nvf_is_flashlight(light_id));
    return max(light_contrib - specular, vec3(0.0)) * nvf_first_person_diffuse(light_id) + specular * nvf_fp_specular;
}

@if(!PREPASS_FRAGMENT)
fn apply_pbr_lighting(
    in: pbr_types::PbrInput,
) -> vec4<f32> {
    return nvf_apply_pbr_lighting(in, vec2(1.0));
}

// NVForever: Bevy's apply_pbr_lighting with the game's hooks, and the display-value sum's
// weights of the ambient and the direct light (x, y; nvforever grass, the one caller with
// others).
@if(!PREPASS_FRAGMENT)
fn nvf_apply_pbr_lighting(
    in: pbr_types::PbrInput,
    nvf_weights: vec2<f32>,
) -> vec4<f32> {
    var output_color: vec4<f32> = in.material.base_color;

    let emissive = in.material.emissive;

    // calculate non-linear roughness from linear perceptualRoughness
    let metallic = in.material.metallic;
    let perceptual_roughness = in.material.perceptual_roughness;
    let roughness = lighting::perceptualRoughnessToRoughness(perceptual_roughness);
    let ior = in.material.ior;
    let thickness = in.material.thickness;
    let reflectance = in.material.reflectance;
    let diffuse_transmission = in.material.diffuse_transmission;
    let specular_transmission = in.material.specular_transmission;

    let specular_transmissive_color = specular_transmission * in.material.base_color.rgb;

    let diffuse_occlusion = in.diffuse_occlusion;
    let specular_occlusion = in.specular_occlusion;

    // Neubelt and Pettineo 2013, "Crafting a Next-gen Material Pipeline for The Order: 1886"
    let NdotV = max(dot(in.N, in.V), 0.0001);
    let R = reflect(-in.V, in.N);

    // Do the above calculations again for the clearcoat layer. Remember that
    // the clearcoat can have its own roughness and its own normal.
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat = in.material.clearcoat;
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat_perceptual_roughness = in.material.clearcoat_perceptual_roughness;
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat_roughness = lighting::perceptualRoughnessToRoughness(clearcoat_perceptual_roughness);
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat_N = in.clearcoat_N;
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat_NdotV = max(dot(clearcoat_N, in.V), 0.0001);
    @if(STANDARD_MATERIAL_CLEARCOAT)
    let clearcoat_R = reflect(-in.V, clearcoat_N);

    let diffuse_color = calculate_diffuse_color(
        output_color.rgb,
        metallic,
        specular_transmission,
        diffuse_transmission
    );

    // Diffuse transmissive strength is inversely related to metallicity and specular transmission, but directly related to diffuse transmission
    let diffuse_transmissive_color = output_color.rgb * (1.0 - metallic) * (1.0 - specular_transmission) * diffuse_transmission;

    // Calculate the world position of the second Lambertian lobe used for diffuse transmission, by subtracting material thickness
    let diffuse_transmissive_lobe_world_position = in.world_position - vec4<f32>(in.world_normal, 0.0) * thickness;

    let F0 = calculate_F0(output_color.rgb, metallic, reflectance);
    let F_ab = lighting::F_AB(perceptual_roughness, NdotV);

    var direct_light: vec3<f32> = vec3<f32>(0.0);

    // Transmitted Light (Specular and Diffuse)
    var transmitted_light: vec3<f32> = vec3<f32>(0.0);

    // Pack all the values into a structure.
    var lighting_input: lighting::LightingInput;
    lighting_input.layers[LAYER_BASE].NdotV = NdotV;
    lighting_input.layers[LAYER_BASE].N = in.N;
    lighting_input.layers[LAYER_BASE].R = R;
    lighting_input.layers[LAYER_BASE].perceptual_roughness = perceptual_roughness;
    lighting_input.layers[LAYER_BASE].roughness = roughness;
    lighting_input.P = in.world_position.xyz;
    lighting_input.V = in.V;
    // NVForever light loop hooks: whether this is a world view (the game's lighting), and the
    // display-value sum's direct light, added up beside Bevy's. Bevy's diffuse light is the
    // display-value sum's in a world view; subsurface scattering (Physical lighting) puts its
    // own in place of the skin's, the hair's and part of the foliage's.
    @if(NVF_LIGHTS_DISPLAY || NVF_LIGHTS_PHYSICAL)
    let nvf_display = nvf_display_lighting();
    @if(NVF_LIGHTS_DISPLAY)
    var nvf_direct = vec3(0.0);
    @if(NVF_LIGHTS_DISPLAY)
    lighting_input.diffuse_color = select(diffuse_color, vec3(0.0), nvf_display);
    @if(!NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_SSS)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && !NVF_SKIN_SSS && !NVF_FOLIAGE_SSS && !NVF_HAIR)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS)
    lighting_input.diffuse_color = vec3(0.0);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_HAIR)
    lighting_input.diffuse_color = vec3(0.0);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_FOLIAGE_SSS)
    lighting_input.diffuse_color = diffuse_color * 0.78;
    lighting_input.metallic = metallic;
    lighting_input.F0_dielectric = calculate_F0_dielectric(reflectance);
    lighting_input.F0_metallic = output_color.rgb;
    lighting_input.F_ab = F_ab;
    // NVForever Physical lighting: the EON diffuse's precomputed term (pbr_lighting.wesl).
    @if(NVF_LIGHTS_PHYSICAL)
    lighting_input.nvf_eon_o_over_avg = lighting::nvf_eon_precompute(lighting_input.F0_dielectric, perceptual_roughness, F_ab);
@if(STANDARD_MATERIAL_CLEARCOAT) {
    lighting_input.layers[LAYER_CLEARCOAT].NdotV = clearcoat_NdotV;
    lighting_input.layers[LAYER_CLEARCOAT].N = clearcoat_N;
    lighting_input.layers[LAYER_CLEARCOAT].R = clearcoat_R;
    lighting_input.layers[LAYER_CLEARCOAT].perceptual_roughness = clearcoat_perceptual_roughness;
    lighting_input.layers[LAYER_CLEARCOAT].roughness = clearcoat_roughness;
    lighting_input.clearcoat_strength = clearcoat;
}
@if(STANDARD_MATERIAL_ANISOTROPY) {
    lighting_input.anisotropy = in.anisotropy_strength;
    lighting_input.Ta = in.anisotropy_T;
    lighting_input.Ba = in.anisotropy_B;
}

    // And do the same for transmissive if we need to.
    @if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION)
    var transmissive_lighting_input: lighting::LightingInput;
@if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION) {
    transmissive_lighting_input.layers[LAYER_BASE].NdotV = 1.0;
    transmissive_lighting_input.layers[LAYER_BASE].N = -in.N;
    transmissive_lighting_input.layers[LAYER_BASE].R = vec3(0.0);
    transmissive_lighting_input.layers[LAYER_BASE].perceptual_roughness = 1.0;
    transmissive_lighting_input.layers[LAYER_BASE].roughness = 1.0;
    transmissive_lighting_input.P = diffuse_transmissive_lobe_world_position.xyz;
    transmissive_lighting_input.V = -in.V;
    transmissive_lighting_input.diffuse_color = diffuse_transmissive_color;
    transmissive_lighting_input.metallic = 0.0;
    transmissive_lighting_input.F0_dielectric = vec3(0.0);
    transmissive_lighting_input.F0_metallic = vec3(0.0);
    transmissive_lighting_input.F_ab = vec2(0.1);
@if(STANDARD_MATERIAL_CLEARCOAT) {
    transmissive_lighting_input.layers[LAYER_CLEARCOAT].NdotV = 0.0;
    transmissive_lighting_input.layers[LAYER_CLEARCOAT].N = vec3(0.0);
    transmissive_lighting_input.layers[LAYER_CLEARCOAT].R = vec3(0.0);
    transmissive_lighting_input.layers[LAYER_CLEARCOAT].perceptual_roughness = 0.0;
    transmissive_lighting_input.layers[LAYER_CLEARCOAT].roughness = 0.0;
    transmissive_lighting_input.clearcoat_strength = 0.0;
}
@if(STANDARD_MATERIAL_ANISOTROPY) {
    transmissive_lighting_input.anisotropy = in.anisotropy_strength;
    transmissive_lighting_input.Ta = in.anisotropy_T;
    transmissive_lighting_input.Ba = in.anisotropy_B;
}
}

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z
    ), in.world_position);
    let cluster_index = clustering::view_fragment_cluster_index(in.frag_coord.xy, view_z, in.is_orthographic);
    var clusterable_object_index_ranges =
        clustering::unpack_clusterable_object_index_ranges(cluster_index);

    @if(CONTACT_SHADOWS)
    let contact_shadow_steps = view_bindings::contact_shadows_settings.linear_steps;
    @if(CONTACT_SHADOWS)
    let contact_shadow_enabled = contact_shadow_steps > 0u;

    // NVForever ambient occlusion (nvforever ssao_lighting.rs), the display-value sum: the
    // ambient's factor, read once, and from it the factor on the light of lamps that cast no
    // shadow here (1 while NVF_PLAY_DEBUG_AO_LAMPS is 0). First-person shapes (the arms, the
    // weapon, the Pip-Boy; nvf_assets nif_material.rs FIRST_PERSON_DEPTH) take none: only the
    // world is occluded.
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    let nvf_ao_ambient = nvf_ambient_visibility(in.frag_coord.xy, -view_z);
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION && FIRST_PERSON_DEPTH)
    let nvf_ao_ambient = 1.0;
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_lamps = nvf_ao_multibounce_display(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);
    // And the factor on lamps whose shadow is looked up here: a share of it.
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_shadowed = nvf_shadowed_lamp_visibility(nvf_ao_lamps);
    // The factor on the lamps' highlights, and its share for lamps whose shadow is looked up.
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_spec = nvf_specular_visibility(nvf_ao_ambient, NdotV, roughness);
    @if(NVF_LIGHTS_DISPLAY && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_spec_shadowed = nvf_shadowed_lamp_visibility(vec3(nvf_ao_spec)).x;
    // NVForever ambient occlusion (nvforever ssao_lighting.rs), Physical lighting: the local
    // occlusion, the sky visibility and the sun's contact shadow, read once (first-person
    // shapes take 1), and the lamps' factors by the plain fit on linear light.
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    let nvf_ao_phys = nvf_physical_occlusion(in.frag_coord.xy, -view_z);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && FIRST_PERSON_DEPTH)
    let nvf_ao_phys = vec3<f32>(1.0);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_ambient = nvf_ao_phys.x;
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_sky_vis = nvf_ao_phys.y;
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_sun_contact = nvf_ao_phys.z;
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_lamps = nvf_ao_multibounce_linear(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_ao_shadowed = nvf_shadowed_lamp_visibility(nvf_ao_lamps);

    // NVForever subsurface scattering (nvforever sss.rs): the foliage's direct-light weight,
    // grass's in the display-value sum; under Physical lighting direct_light *= nvf_w.y
    // follows below.
    @if(NVF_LIGHTS_DISPLAY && NVF_LIGHTS_SSS && NVF_FOLIAGE_SSS)
    let nvf_sss_weight = select(1.0, pow(max(nvf_weights.y, 0.0), 2.2), nvf_display);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_FOLIAGE_SSS)
    let nvf_sss_weight = 1.0;
    // NVF_SKIN_SPLIT (sss/screen.rs): the skin's diffuse light, direct and indirect, added
    // up apart from the rest, which is its specular light.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    var nvf_skin_d_direct = vec3(0.0);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    var nvf_skin_d_indirect = vec3(0.0);
    // NVF_HAIR: no isotropic highlight from Bevy's direct lights; the strand BSDF gives it.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_HAIR)
    lighting_input.F0_dielectric = vec3(0.0);
    // NVForever RT lamp shadows (nvforever rt_shadows.rs): the visibility of the view's slotted
    // lamps from its RT pass, read once.
    @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS && !FIRST_PERSON_DEPTH)
    let nvf_rt_vis = nvf_rt_visibility(in.frag_coord.xy, -view_z);
    @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS && FIRST_PERSON_DEPTH)
    let nvf_rt_vis = vec4<f32>(1.0);

    // Point lights (direct)
    for (var i: u32 = clusterable_object_index_ranges.first_point_light_index_offset;
            i < clusterable_object_index_ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);

        // If we're lightmapped, disable diffuse contribution from the light if
        // requested, to avoid double-counting light.
        @if(LIGHTMAP)
        let enable_diffuse =
            (view_bindings::clustered_lights.data[light_id].flags &
                mesh_view_types::POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) != 0u;
        @else   // LIGHTMAP
        let enable_diffuse = true;

        // NVForever shadow early-out: where this light adds nothing (beyond its range, or
        // behind the shading normal) its shadow is 0 and no map is read nor contact
        // marched; the contribution there is 0 either way (Bevy's range falloff and N.L,
        // and the display sum's), so the picture is unchanged.
        let nvf_to_light = view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz;
        @if(STANDARD_MATERIAL_CLEARCOAT)
        let nvf_lit = true;
        // NVForever skin and hair (nvforever sss.wesl): their light wraps past the terminator
        // (to N.L = -0.45) and a normal map's bumps tip the shading normal away from a light
        // the surface faces, so the test is the geometric normal's, to 30 degrees past it.
        @elif(NVF_SKIN_SSS || NVF_HAIR)
        let nvf_lit = dot(nvf_to_light, nvf_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w < 1.0
            && (dot(in.world_normal, nvf_to_light) > -0.5 * length(nvf_to_light) || view_bindings::clustered_lights.data[light_id].position_radius.w > 0.0);
        @else
        let nvf_lit = dot(nvf_to_light, nvf_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w < 1.0
            && (dot(in.N, nvf_to_light) > 0.0 || view_bindings::clustered_lights.data[light_id].position_radius.w > 0.0);
        var shadow: f32 = select(0.0, 1.0, nvf_lit);
        if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            if nvf_lit {
                // NVForever held light shadow maps: by its weight, under 0 past a weight of
                // 1 (shadows.wesl `nvf_weigh_shadow`); the sums below take it as they need.
                shadow = shadows::nvf_fetch_point_shadow_weighed(light_id, in.world_position, in.world_normal, in.frag_coord.xy);
            }
        }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp's ray-traced
        // visibility on a receiver.
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS)
        let nvf_rt_slot = nvf_rt_slot_of(light_id);
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS)
        if nvf_rt_slot < 4u && nvf_lit && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u {
            shadow = min(shadow, nvf_rt_vis[nvf_rt_slot]);
        }

        @if(CONTACT_SHADOWS && DEPTH_PREPASS)
        if contact_shadow_enabled && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u &&
                shadow > shadows::nvf_shadow_floor(light_id) &&
                (view_bindings::clustered_lights.data[light_id].flags &
                    mesh_view_types::POINT_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT) != 0u {
            let L = normalize(view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz);
            // NVForever held light shadow maps: the contact shadow takes the light's weight
            // with its map's shadow (shadows.wesl `nvf_shadow_weight`: 1 for a light without
            // one), once for both: `shadow` is 1 - weight + weight * map, and the march takes
            // its share of the weighed part alone, 1 - weight + weight * map * contact.
            // Weighed apart they multiplied (at a weight of 0.75 a place both shade kept 6% of
            // the light, the map's shadow 25%); and a place the map shades in full (the test
            // above) needs no march.
            shadow = mix(shadows::nvf_shadow_floor(light_id), shadow, calculate_contact_shadow(in.world_position.xyz, in.frag_coord.xy, L, contact_shadow_steps));
        }

        let light_contrib = lighting::point_light(light_id, &lighting_input, enable_diffuse, true);
        // NVForever subsurface scattering (nvforever sss.rs): skin, foliage, hair and cloth take
        // their own diffuse light from the lamp (under Physical lighting the flashlight's
        // first-person share too, #5133), each with the lamps' ambient occlusion factor.
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_skin_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_skin_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_point_skin(light_id, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, nvf_display, false, in.material.attenuation_distance) * nvf_skin_pt_ao;
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse * nvf_skin_pt_ao;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_point_foliage(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, shadow, nvf_display, false) * nvf_sss_weight * nvf_foliage_pt_ao;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_skin_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_skin_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_point_skin(light_id, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, nvf_display, true, in.material.attenuation_distance) * nvf_skin_pt_ao * nvf_first_person_diffuse(light_id);
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse * nvf_skin_pt_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_point_foliage(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, shadow, nvf_display, true) * nvf_sss_weight * nvf_foliage_pt_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR && NVF_AMBIENT_OCCLUSION)
        let nvf_hair_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR && !NVF_AMBIENT_OCCLUSION)
        let nvf_hair_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR)
        if enable_diffuse {
            direct_light += nvf_sss_point_hair(light_id, in.world_position.xyz, in.N, in.anisotropy_T, in.V, diffuse_color, perceptual_roughness, shadow, nvf_display) * nvf_hair_pt_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT && NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_pt_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT && !NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_pt_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT)
        if enable_diffuse {
            direct_light += nvf_sss_point_outfit(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, thickness, shadow, nvf_display) * nvf_outfit_pt_ao * nvf_first_person_diffuse(light_id);
        }
        @if(!NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_PHYSICAL)
        direct_light += light_contrib * shadow;
        // NVForever display-value sum (nvforever lights.rs, lights/display_shader.rs): Bevy's light (the
        // highlight in a world view) with the shadow held to 0, the flashlight's share on
        // first-person shapes, and the lamp's diffuse light added up as a display value.
        @if(NVF_LIGHTS_DISPLAY && !FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0);
        @if(NVF_LIGHTS_DISPLAY && FIRST_PERSON_DEPTH)
        direct_light += light_contrib * (max(shadow, 0.0) * select(1.0, 0.10, nvf_is_flashlight(light_id)));
        @if(NVF_LIGHTS_DISPLAY && !NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow; }
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): lamps without a shadow here,
        // and a share of it with a shadow fading in. The lamp's highlight (Bevy's
        // `direct_light` holds only that in a world view) by the highlights' factor: what the
        // line above added without it is taken back (the highlight took the shadow held to 0,
        // light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        @if(NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp on a receiver is a
        // shadowed lamp here, its shadow in full (no ALC fade).
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))))); }
        // NVForever Physical lighting (nvforever lights.rs, lights/display_shader.rs): the lamp's whole
        // linear light with the shadow held to 0, the lamps' ambient occlusion factor in a world
        // view (a share of it with a shadow here), and the flashlight's share on first-person
        // shapes (#5133).
        @if(NVF_LIGHTS_PHYSICAL && !FIRST_PERSON_DEPTH && !NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_point
        @if(NVF_LIGHTS_PHYSICAL && !FIRST_PERSON_DEPTH && NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0) * select(vec3(1.0), select(nvf_ao_lamps, nvf_ao_shadowed, (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u), nvf_display);
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        var nvf_fp_contrib = light_contrib;
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        if nvf_is_flashlight(light_id) {
            nvf_fp_contrib = nvf_first_person_physical(light_id, light_contrib, lighting::point_light(light_id, &lighting_input, false, true));
        }
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        direct_light += nvf_fp_contrib * max(shadow, 0.0); // nvf_physical_point

@if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION) {
        // NOTE: We use the diffuse transmissive color, the second Lambertian lobe's calculated
        // world position, inverted normal and view vectors, and the following simplified
        // values for a fully diffuse transmitted light contribution approximation:
        //
        // roughness = 1.0;
        // NdotV = 1.0;
        // R = vec3<f32>(0.0) // doesn't really matter
        // F_ab = vec2<f32>(0.1)
        // F0 = vec3<f32>(0.0)
        var transmitted_shadow: f32 = 1.0;
        if ((in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            transmitted_shadow = shadows::fetch_point_shadow(light_id, diffuse_transmissive_lobe_world_position, -in.world_normal, in.frag_coord.xy);
        }

        let transmitted_light_contrib =
            lighting::point_light(light_id, &transmissive_lighting_input, enable_diffuse, true);
        transmitted_light += transmitted_light_contrib * transmitted_shadow;
}
    }

    // Spot lights (direct)
    for (var i: u32 = clusterable_object_index_ranges.first_spot_light_index_offset;
            i < clusterable_object_index_ranges.first_rect_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);

        // If we're lightmapped, disable diffuse contribution from the light if
        // requested, to avoid double-counting light.
        @if(LIGHTMAP)
        let enable_diffuse =
            (view_bindings::clustered_lights.data[light_id].flags &
                mesh_view_types::POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) != 0u;
        @else   // LIGHTMAP
        let enable_diffuse = true;

        // NVForever shadow early-out: where this light adds nothing (beyond its range, or
        // behind the shading normal) its shadow is 0 and no map is read nor contact
        // marched; the contribution there is 0 either way (Bevy's range falloff and N.L,
        // and the display sum's), so the picture is unchanged.
        let nvf_to_light = view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz;
        @if(STANDARD_MATERIAL_CLEARCOAT)
        let nvf_lit = true;
        // NVForever skin and hair (nvforever sss.wesl): their light wraps past the terminator
        // (to N.L = -0.45) and a normal map's bumps tip the shading normal away from a light
        // the surface faces, so the test is the geometric normal's, to 30 degrees past it.
        @elif(NVF_SKIN_SSS || NVF_HAIR)
        let nvf_lit = dot(nvf_to_light, nvf_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w < 1.0
            && (dot(in.world_normal, nvf_to_light) > -0.5 * length(nvf_to_light) || view_bindings::clustered_lights.data[light_id].position_radius.w > 0.0);
        @else
        let nvf_lit = dot(nvf_to_light, nvf_to_light) * view_bindings::clustered_lights.data[light_id].color_inverse_square_range.w < 1.0
            && (dot(in.N, nvf_to_light) > 0.0 || view_bindings::clustered_lights.data[light_id].position_radius.w > 0.0);
        var shadow: f32 = select(0.0, 1.0, nvf_lit);
        if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::clustered_lights.data[light_id].flags &
                    mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            if nvf_lit {
                // NVForever held light shadow maps: by its weight, as the point light's.
                shadow = shadows::nvf_fetch_spot_shadow_weighed(
                    light_id,
                    in.world_position,
                    in.world_normal,
                    view_bindings::clustered_lights.data[light_id].shadow_map_near_z,
                    in.frag_coord.xy,
                );
            }
        }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp's ray-traced
        // visibility on a receiver.
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS)
        let nvf_rt_slot = nvf_rt_slot_of(light_id);
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS)
        if nvf_rt_slot < 4u && nvf_lit && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u {
            shadow = min(shadow, nvf_rt_vis[nvf_rt_slot]);
        }

        @if(CONTACT_SHADOWS && DEPTH_PREPASS)
        if contact_shadow_enabled && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u &&
                shadow > shadows::nvf_shadow_floor(light_id) &&
                (view_bindings::clustered_lights.data[light_id].flags &
                    mesh_view_types::POINT_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT) != 0u {
            let L = normalize(view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz);
            // NVForever held light shadow maps: the contact shadow takes the light's weight
            // with its map's shadow (shadows.wesl `nvf_shadow_weight`: 1 for a light without
            // one), once for both: `shadow` is 1 - weight + weight * map, and the march takes
            // its share of the weighed part alone, 1 - weight + weight * map * contact.
            // Weighed apart they multiplied (at a weight of 0.75 a place both shade kept 6% of
            // the light, the map's shadow 25%); and a place the map shades in full (the test
            // above) needs no march.
            shadow = mix(shadows::nvf_shadow_floor(light_id), shadow, calculate_contact_shadow(in.world_position.xyz, in.frag_coord.xy, L, contact_shadow_steps));
        }

        let light_contrib = lighting::spot_light(light_id, &lighting_input, enable_diffuse);
        // NVForever subsurface scattering (nvforever sss.rs): skin, foliage, hair and cloth take
        // their own diffuse light from the lamp (under Physical lighting the flashlight's
        // first-person share too, #5133), each with the lamps' ambient occlusion factor.
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_skin_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_skin_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_spot_skin(light_id, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, nvf_display, false, in.material.attenuation_distance) * nvf_skin_sp_ao;
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse * nvf_skin_sp_ao;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_spot_foliage(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, shadow, nvf_display, false) * nvf_sss_weight * nvf_foliage_sp_ao;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_skin_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_skin_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_spot_skin(light_id, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, nvf_display, true, in.material.attenuation_distance) * nvf_skin_sp_ao * nvf_first_person_diffuse(light_id);
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse * nvf_skin_sp_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_spot_foliage(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, shadow, nvf_display, true) * nvf_sss_weight * nvf_foliage_sp_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR && NVF_AMBIENT_OCCLUSION)
        let nvf_hair_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR && !NVF_AMBIENT_OCCLUSION)
        let nvf_hair_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR)
        if enable_diffuse {
            direct_light += nvf_sss_spot_hair(light_id, in.world_position.xyz, in.N, in.anisotropy_T, in.V, diffuse_color, perceptual_roughness, shadow, nvf_display) * nvf_hair_sp_ao * nvf_first_person_diffuse(light_id);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT && NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_sp_ao = select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT && !NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_sp_ao = vec3(1.0);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT)
        if enable_diffuse {
            direct_light += nvf_sss_spot_outfit(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, thickness, shadow, nvf_display) * nvf_outfit_sp_ao * nvf_first_person_diffuse(light_id);
        }
        @if(!NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_PHYSICAL)
        direct_light += light_contrib * shadow;
        // NVForever display-value sum (nvforever lights.rs, lights/display_shader.rs): Bevy's light (the
        // highlight in a world view) with the shadow held to 0, the flashlight's share on
        // first-person shapes, and the lamp's diffuse light added up as a display value.
        @if(NVF_LIGHTS_DISPLAY && !FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0);
        @if(NVF_LIGHTS_DISPLAY && FIRST_PERSON_DEPTH)
        direct_light += light_contrib * (max(shadow, 0.0) * select(1.0, 0.10, nvf_is_flashlight(light_id)));
        @if(NVF_LIGHTS_DISPLAY && !NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow; }
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): lamps without a shadow here,
        // and a share of it with a shadow fading in. The lamp's highlight (Bevy's
        // `direct_light` holds only that in a world view) by the highlights' factor: what the
        // line above added without it is taken back (the highlight took the shadow held to 0,
        // light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        @if(NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp on a receiver is a
        // shadowed lamp here, its shadow in full (no ALC fade).
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))); }
        @if(NVF_LIGHTS_RT_SHADOWS && NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))))); }
        // NVForever Physical lighting (nvforever lights.rs, lights/display_shader.rs): the lamp's whole
        // linear light with the shadow held to 0, the lamps' ambient occlusion factor in a world
        // view (a share of it with a shadow here), and the flashlight's share on first-person
        // shapes (#5133).
        @if(NVF_LIGHTS_PHYSICAL && !FIRST_PERSON_DEPTH && !NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_spot
        @if(NVF_LIGHTS_PHYSICAL && !FIRST_PERSON_DEPTH && NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0) * select(vec3(1.0), select(nvf_ao_lamps, nvf_ao_shadowed, (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u), nvf_display);
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        var nvf_fp_contrib = light_contrib;
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        if nvf_is_flashlight(light_id) {
            nvf_fp_contrib = nvf_first_person_physical(light_id, light_contrib, lighting::spot_light(light_id, &lighting_input, false));
        }
        @if(NVF_LIGHTS_PHYSICAL && FIRST_PERSON_DEPTH)
        direct_light += nvf_fp_contrib * max(shadow, 0.0); // nvf_physical_spot

@if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION) {
        // NOTE: We use the diffuse transmissive color, the second Lambertian lobe's calculated
        // world position, inverted normal and view vectors, and the following simplified
        // values for a fully diffuse transmitted light contribution approximation:
        //
        // roughness = 1.0;
        // NdotV = 1.0;
        // R = vec3<f32>(0.0) // doesn't really matter
        // F_ab = vec2<f32>(0.1)
        // F0 = vec3<f32>(0.0)
        var transmitted_shadow: f32 = 1.0;
        if ((in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            transmitted_shadow = shadows::fetch_spot_shadow(
                light_id,
                diffuse_transmissive_lobe_world_position,
                -in.world_normal,
                view_bindings::clustered_lights.data[light_id].shadow_map_near_z,
                in.frag_coord.xy,
            );
        }

        let transmitted_light_contrib =
            lighting::spot_light(light_id, &transmissive_lighting_input, enable_diffuse);
        transmitted_light += transmitted_light_contrib * transmitted_shadow;
}
    }

    // NVForever sun visibility: what the debug view shows (nvforever sun_visibility.rs).
    @if(NVF_SUN_VISIBILITY)
    var nvf_sun_debug = 1.0;

    // directional lights (direct)
    let n_directional_lights = view_bindings::lights.n_directional_lights;
    for (var i: u32 = 0u; i < n_directional_lights; i = i + 1u) {
        // check if this light should be skipped, which occurs if this light does not intersect with the view
        // note point and spot lights aren't skippable, as the relevant lights are filtered in `assign_lights_to_clusters`
        let light = &view_bindings::lights.directional_lights[i];

        // If we're lightmapped, disable diffuse contribution from the light if
        // requested, to avoid double-counting light.
        @if(LIGHTMAP)
        let enable_diffuse =
            ((*light).flags &
                mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) !=
                0u;
        @else   // LIGHTMAP
        let enable_diffuse = true;

        // NVForever shadow early-out: a receiver facing away from the light gets shadow 0
        // without reading the cascades or marching (its contribution is 0 there: N.L).
        @if(STANDARD_MATERIAL_CLEARCOAT)
        let nvf_faces = true;
        // NVForever skin and hair (nvforever sss.wesl): as the point lights' above.
        @elif(NVF_SKIN_SSS || NVF_HAIR)
        let nvf_faces = dot(in.world_normal, (*light).direction_to_light) > -0.5;
        @else
        let nvf_faces = dot(in.N, (*light).direction_to_light) > 0.0;
        var shadow: f32 = 1.0;
        // NVForever (first-person shade light, nvf_assets nif_material.wesl): take the
        // shade light + past-body shadow directly on the sun and zero the auxiliary shade
        // light inside this single lighting pass, avoiding two-pass extrapolation across
        // GAME_CLIP.
        var nvf_shade_override = false;
        @if(SHADE_LIGHT)
        if in.nvf_shade_shadow >= 0.0 && (i == in.nvf_shade_sun || i == in.nvf_shade_aux) {
            nvf_shade_override = true;
            if i == in.nvf_shade_sun {
                shadow = select(0.0, in.nvf_shade_shadow * in.directional_shadow_factor, nvf_faces);
            } else {
                shadow = 0.0;
            }
        }
        if (!nvf_shade_override
                && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            if nvf_faces {
                shadow = shadows::fetch_directional_shadow(i, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
            } else {
                shadow = 0.0;
            }
            shadow *= in.directional_shadow_factor;
            // NVForever sun contact shadow (nvforever ssao_lighting.rs, Physical lighting):
            // bypassed when full-resolution Bend screen-space shadows are active.
            @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS)
            if (((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT) != 0u && nvf_display) { shadow *= nvf_sun_contact; }
        }

        // NVForever (crown shadow, nvforever tree.wesl): SpeedTree leaf cards are no shadow
        // receivers (in the shadow pass they face the light, in the main pass the camera, so
        // their own cards would blacken them in mismatched blocks), yet other objects must
        // shade them. They take the directional shadow at the point where the ray towards
        // the light leaves the tree's crown sphere: past their own cards, before anything
        // else in the way.
        @if(NVF_CROWN_SHADOW)
        if in.nvf_crown.w > 0.0
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            let nvf_l = view_bindings::lights.directional_lights[i].direction_to_light;
            let nvf_oc = in.world_position.xyz - in.nvf_crown.xyz;
            let nvf_b = dot(nvf_oc, nvf_l);
            let nvf_disc = nvf_b * nvf_b - (dot(nvf_oc, nvf_oc) - in.nvf_crown.w * in.nvf_crown.w);
            let nvf_lift = select(0.0, max(sqrt(max(nvf_disc, 0.0)) - nvf_b, 0.0), nvf_disc > 0.0);
            shadow = shadows::fetch_directional_shadow(i, vec4<f32>(in.world_position.xyz + nvf_l * nvf_lift, 1.0), nvf_l, view_z, in.frag_coord.xy);
        }

        @if(CONTACT_SHADOWS && DEPTH_PREPASS)
        if contact_shadow_enabled && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && shadow > 0.0 &&
                (view_bindings::lights.directional_lights[i].flags &
                    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT) != 0u {
            let L = view_bindings::lights.directional_lights[i].direction_to_light;
            shadow *= calculate_contact_shadow(in.world_position.xyz, in.frag_coord.xy, L, contact_shadow_steps);
        }

        // NVForever sun visibility (nvforever sun_visibility.rs): the outdoor sun's shadow
        // becomes V = K * Vsolid, outside the shadow-receiver condition, so that receivers
        // and non-receivers (leaves, tree cards, water) alike take the clouds and terrain.
        @if(NVF_SUN_VISIBILITY)
        if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            let nvf_parts = nvf_sun_visibility_parts(in.world_position.xyz, (*light).direction_to_light, shadow, view_z);
            nvf_sun_debug = nvf_sun_debug_value(nvf_parts);
            shadow = nvf_parts.w;
        }
        // NVForever Bend screen-space shadows (nvforever bend_shadows.rs): full-res
        // wave-parallel screen-space shadow on the outdoor sun, skipped on first-person shapes.
        @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
        if !nvf_shade_override && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            shadow *= nvf_bend_shadow(in.frag_coord.xy);
        }
        // NVForever Phase S1 + M1 directional AO/normal micro-shadowing (nvforever skylighting.rs):
        // carves surface relief under low-angle sunlight on world props, masonry, terrain, and
        // first-person weapons (passing screen_ao = 1.0 on 1P since GTAO skips first-person depth).
        @if(NVF_LIGHTS_PHYSICAL && NVF_SKYLIGHTING && !NVF_SKIN_SSS && !NVF_FOLIAGE_SSS)
        if !nvf_shade_override && shadow > 0.0 {
            @if(NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
            let nvf_micro_screen_ao = nvf_ao_ambient;
            @if(!NVF_AMBIENT_OCCLUSION || FIRST_PERSON_DEPTH)
            let nvf_micro_screen_ao = 1.0;
            shadow *= nvf_micro_shadow(in.N, in.world_normal, (*light).direction_to_light, diffuse_occlusion.x, nvf_micro_screen_ao);
        }
        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);
        // NVForever subsurface scattering (nvforever sss.rs): skin, foliage, hair and cloth take
        // their own diffuse light from the sun and moon.
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS)
        let nvf_skin_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && !NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = 1.0;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS && NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = select(1.0, nvf_sun_visibility(in.world_position.xyz, (*light).direction_to_light, 1.0, view_z), ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_directional_skin(i, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, view_z, nvf_skin_has_shadow, nvf_skin_macro_vis, nvf_display, false, in.material.attenuation_distance);
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        let nvf_fol_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        var nvf_fol_shadow = shadow;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        if nvf_fol_has_shadow {
            let nvf_sun_pos = in.world_position + vec4<f32>((*light).direction_to_light.xyz * 6.0, 0.0);
            let nvf_sun_n = select(in.world_normal, -in.world_normal, dot(in.N, (*light).direction_to_light.xyz) < 0.0);
            var nvf_back_sh = shadows::fetch_directional_shadow(i, nvf_sun_pos, nvf_sun_n, view_z, in.frag_coord.xy) * in.directional_shadow_factor;
            @if(NVF_SUN_VISIBILITY)
            if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                nvf_back_sh = nvf_sun_visibility(nvf_sun_pos.xyz, (*light).direction_to_light, nvf_back_sh, view_z);
            }
            @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
            if !nvf_shade_override && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                nvf_back_sh *= nvf_bend_shadow(in.frag_coord.xy);
            }
            nvf_fol_shadow = max(nvf_fol_shadow, nvf_back_sh);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_DISPLAY && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_directional_foliage(i, in.N, in.V, diffuse_color, nvf_fol_shadow, nvf_display, false) * nvf_sss_weight;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS)
        let nvf_skin_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && !NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = 1.0;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS && NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = select(1.0, nvf_sun_visibility(in.world_position.xyz, (*light).direction_to_light, 1.0, view_z), ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u);
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_SKIN_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_directional_skin(i, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, view_z, nvf_skin_has_shadow, nvf_skin_macro_vis, nvf_display, true, in.material.attenuation_distance);
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        let nvf_fol_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        var nvf_fol_shadow = shadow;
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        if nvf_fol_has_shadow {
            let nvf_sun_pos = in.world_position + vec4<f32>((*light).direction_to_light.xyz * 6.0, 0.0);
            let nvf_sun_n = select(in.world_normal, -in.world_normal, dot(in.N, (*light).direction_to_light.xyz) < 0.0);
            var nvf_back_sh = shadows::fetch_directional_shadow(i, nvf_sun_pos, nvf_sun_n, view_z, in.frag_coord.xy) * in.directional_shadow_factor;
            @if(NVF_SUN_VISIBILITY)
            if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                nvf_back_sh = nvf_sun_visibility(nvf_sun_pos.xyz, (*light).direction_to_light, nvf_back_sh, view_z);
            }
            @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
            if !nvf_shade_override && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                nvf_back_sh *= nvf_bend_shadow(in.frag_coord.xy);
            }
            nvf_fol_shadow = max(nvf_fol_shadow, nvf_back_sh);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_FOLIAGE_SSS)
        if enable_diffuse {
            direct_light += nvf_sss_directional_foliage(i, in.N, in.V, diffuse_color, nvf_fol_shadow, nvf_display, true) * nvf_sss_weight;
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_HAIR)
        if enable_diffuse {
            direct_light += nvf_sss_directional_hair(i, in.N, in.anisotropy_T, in.V, diffuse_color, perceptual_roughness, shadow);
        }
        @if(NVF_LIGHTS_SSS && NVF_LIGHTS_PHYSICAL && NVF_OUTFIT)
        if enable_diffuse {
            direct_light += nvf_sss_directional_outfit(i, in.N, in.V, diffuse_color, thickness, shadow);
        }

        @if(DIRECTIONAL_LIGHT_SHADOW_MAP_DEBUG_CASCADES)
        light_contrib = shadows::cascade_debug_visualization(light_contrib, i, view_z);
        direct_light += light_contrib * shadow;
        // NVForever display-value sum: the light's diffuse light as a display value.
        @if(NVF_LIGHTS_DISPLAY)
        if nvf_display { nvf_direct += nvf_directional_display(i, in.N) * shadow; }

@if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION) {
        // NOTE: We use the diffuse transmissive color, the second Lambertian lobe's calculated
        // world position, inverted normal and view vectors, and the following simplified
        // values for a fully diffuse transmitted light contribution approximation:
        //
        // roughness = 1.0;
        // NdotV = 1.0;
        // R = vec3<f32>(0.0) // doesn't really matter
        // F_ab = vec2<f32>(0.1)
        // F0 = vec3<f32>(0.0)
        var transmitted_shadow: f32 = 1.0;
        if ((in.flags & (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)) == (MESH_FLAGS_SHADOW_RECEIVER_BIT | MESH_FLAGS_TRANSMITTED_SHADOW_RECEIVER_BIT)
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            transmitted_shadow = shadows::fetch_directional_shadow(i, diffuse_transmissive_lobe_world_position, -in.world_normal, view_z, in.frag_coord.xy);
        }

        // NVForever sun visibility: the transmitted lobe takes it too.
        @if(NVF_SUN_VISIBILITY)
        if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            transmitted_shadow = nvf_sun_visibility(diffuse_transmissive_lobe_world_position.xyz, (*light).direction_to_light, transmitted_shadow, view_z);
        }
        let transmitted_light_contrib =
            lighting::directional_light(i, &transmissive_lighting_input, enable_diffuse);
        transmitted_light += transmitted_light_contrib * transmitted_shadow;
}
    }

@if(AREA_LIGHT_LUTS) {
    // Rect lights
    // This combines a clustered path if AVAILABLE_STORAGE_BUFFER_BINDINGS >= 3
    // and a non-clustered fallback for WebGL2.
@if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
    let rect_light_start = clusterable_object_index_ranges.first_rect_light_index_offset;
@if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
    let rect_light_end = clusterable_object_index_ranges.first_reflection_probe_index_offset;
@if(!AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
    let rect_light_start = 0u;
@if(!AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
    let rect_light_end = view_bindings::lights.n_rect_lights;
    for (var i: u32 = rect_light_start; i < rect_light_end; i = i + 1u) {
@if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
        var light = lighting::unpack_clustered_rect_light(clustering::get_clusterable_object_id(i));
@if(!AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
        var light = view_bindings::lights.rect_lights[i];
        let enable_diffuse = true;
        let light_contrib = lighting::rect_light(&light, &lighting_input, enable_diffuse);
        direct_light += light_contrib;

    @if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION) {
        let transmitted_light_contrib =
            lighting::rect_light(&light, &transmissive_lighting_input, enable_diffuse);
        transmitted_light += transmitted_light_contrib;
    }
    }
}

    @if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION)
    // NOTE: We use the diffuse transmissive color, the second Lambertian lobe's calculated
    // world position, inverted normal and view vectors, and the following simplified
    // values for a fully diffuse transmitted light contribution approximation:
    //
    // perceptual_roughness = 1.0;
    // NdotV = 1.0;
    // F0 = vec3<f32>(0.0)
    // diffuse_occlusion = vec3<f32>(1.0)
    transmitted_light += ambient::ambient_light(diffuse_transmissive_lobe_world_position, -in.N, -in.V, 1.0, diffuse_transmissive_color, vec3<f32>(0.0), 1.0, vec3<f32>(1.0));

    // Diffuse indirect lighting can come from a variety of sources. The
    // priority goes like this:
    //
    // 1. Lightmap (highest)
    // 2. Irradiance volume
    // 3. Environment map (lowest)
    //
    // When we find a source of diffuse indirect lighting, we stop accumulating
    // any more diffuse indirect light. This avoids double-counting if, for
    // example, both lightmaps and irradiance volumes are present.

    // NVForever subsurface scattering (nvforever sss.rs), Physical lighting: restore the
    // unattenuated diffuse albedo for indirect IBL before environment_map_light.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_FOLIAGE_SSS)
    lighting_input.diffuse_color = diffuse_color;
    // NVF_HAIR: the strand BSDF took the direct lights; the sky's light is Bevy's again.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_HAIR)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_HAIR)
    lighting_input.F0_dielectric = calculate_F0_dielectric(reflectance);
    var indirect_light = vec3(0.0f);
    var found_diffuse_indirect = false;

@if(LIGHTMAP) {
    indirect_light += in.lightmap_light * diffuse_color;
    found_diffuse_indirect = true;
}

    @if(IRRADIANCE_VOLUME)
    // Irradiance volume light (indirect)
    if (!found_diffuse_indirect) {
        let irradiance_volume_light = irradiance_volume::irradiance_volume_light(
            in.world_position.xyz,
            in.N,
            &clusterable_object_index_ranges,
        );
        indirect_light += irradiance_volume_light * diffuse_color * diffuse_occlusion;
        found_diffuse_indirect = true;
    }

    // Environment map light (indirect)
    // NVForever reflection gate (nvforever lights.rs; engine/vendor/README.md), the display-value sum:
    // an opted-in fragment only (NVF_PBR_REFLECT), and no cube lookup where its weight is 0.
@if(ENVIRONMENT_MAP && NVF_LIGHTS_DISPLAY && NVF_PBR_REFLECT) {
    if specular_occlusion > 0.0 {
    // If screen space reflections are going to be used for this material, only
    // accumulate the diffuse part of the environment map light. The SSR shader
    // will accumulate the specular part (including the environment map fallback
    // if SSR misses).
    @if(SCREEN_SPACE_REFLECTIONS)
    let use_ssr = perceptual_roughness <= view_bindings::ssr_settings.max_perceptual_roughness
        && perceptual_roughness >= view_bindings::ssr_settings.min_perceptual_roughness;
    @else   // SCREEN_SPACE_REFLECTIONS
    let use_ssr = false;

    @if(STANDARD_MATERIAL_ANISOTROPY)
    var bent_normal_lighting_input = lighting_input;
    @if(STANDARD_MATERIAL_ANISOTROPY)
    bend_normal_for_anisotropy(&bent_normal_lighting_input);
    @if(STANDARD_MATERIAL_ANISOTROPY)
    let environment_map_lighting_input = &bent_normal_lighting_input;
    @else   // STANDARD_MATERIAL_ANISOTROPY
    let environment_map_lighting_input = &lighting_input;

    @if(!NVF_AMBIENT_OCCLUSION)
    let environment_light = environment_map::environment_map_light(
        environment_map_lighting_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
    // NVForever ambient occlusion (nvforever ssao_lighting.rs): occlude environment-map
    // reflections (both specular and multi-scatter specular in `.diffuse`) in display-value
    // lighting without altering diffuse_occlusion or specular_occlusion.
    @if(NVF_AMBIENT_OCCLUSION)
    var environment_light = environment_map::environment_map_light(
        environment_map_lighting_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
    @if(NVF_AMBIENT_OCCLUSION)
    if nvf_display {
        environment_light.diffuse *= nvf_ao_spec;
        environment_light.specular *= nvf_ao_spec;
        nvf_cube_spec_ao = nvf_ao_spec;
    }

    indirect_light += environment_light.diffuse * diffuse_occlusion;
    if (!use_ssr) {
        indirect_light += environment_light.specular * specular_occlusion;
    }
    }
}
    // Bevy's, and Physical lighting's (the sky's light on every surface; nvforever
    // physical_ibl.rs) with its own occlusion, skin's and cloth's sky light, the bounce light
    // and the reflection pairing.
@if(ENVIRONMENT_MAP && !NVF_LIGHTS_DISPLAY) {
    // If screen space reflections are going to be used for this material, only
    // accumulate the diffuse part of the environment map light. The SSR shader
    // will accumulate the specular part (including the environment map fallback
    // if SSR misses).
    @if(SCREEN_SPACE_REFLECTIONS)
    let use_ssr = perceptual_roughness <= view_bindings::ssr_settings.max_perceptual_roughness
        && perceptual_roughness >= view_bindings::ssr_settings.min_perceptual_roughness;
    @else   // SCREEN_SPACE_REFLECTIONS
    let use_ssr = false;

    @if(STANDARD_MATERIAL_ANISOTROPY)
    var bent_normal_lighting_input = lighting_input;
    @if(STANDARD_MATERIAL_ANISOTROPY)
    bend_normal_for_anisotropy(&bent_normal_lighting_input);
    @if(STANDARD_MATERIAL_ANISOTROPY)
    let environment_map_lighting_input = &bent_normal_lighting_input;
    @else   // STANDARD_MATERIAL_ANISOTROPY
    let environment_map_lighting_input = &lighting_input;

    @if(!NVF_LIGHTS_PHYSICAL || !NVF_AMBIENT_OCCLUSION)
    let environment_light = environment_map::environment_map_light(
        environment_map_lighting_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
    // NVForever ambient occlusion (nvforever ssao_lighting.rs, Physical lighting): the sky's
    // image-based light looked up along the GTAO bent normal where the surface is occluded.
    // R is kept, but the specular lookup turns the normal toward R by smoothness
    // (radiance_sample_direction), so rough reflections bend with it; smooth ones keep R.
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    var nvf_bent_ibl_input = *environment_map_lighting_input;
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    if nvf_display {
        nvf_bent_ibl_input.layers[LAYER_BASE].N = nvf_physical_bent_normal(
            in.frag_coord.xy,
            -view_z,
            nvf_bent_ibl_input.layers[LAYER_BASE].N,
        );
    }
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let environment_light = environment_map::environment_map_light(
        &nvf_bent_ibl_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );

    @if(!NVF_LIGHTS_PHYSICAL)
    let nvf_ibl_diff_ao = diffuse_occlusion; // nvf_physical_ibl_diff_ao
    @if(!NVF_LIGHTS_PHYSICAL)
    let nvf_ibl_spec_ao = specular_occlusion; // nvf_physical_ibl_spec_ao
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && !NVF_SKYLIGHTING)
    let nvf_ibl_diff_ao = diffuse_occlusion; // nvf_physical_ibl_diff_ao
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && !NVF_SKYLIGHTING)
    let nvf_ibl_spec_ao = specular_occlusion; // nvf_physical_ibl_spec_ao
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && !FIRST_PERSON_DEPTH)
    let nvf_no_ao_sky_vis = nvf_world_sky_vis(in.world_position.xyz, in.N);
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && FIRST_PERSON_DEPTH)
    let nvf_no_ao_sky_vis = nvf_world_sky_vis(view_bindings::view.world_position.xyz, vec3<f32>(0.0, 1.0, 0.0));
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING)
    let nvf_ibl_diff_ao = diffuse_occlusion * nvf_no_ao_sky_vis;
    @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING)
    let nvf_ibl_spec_ao = specular_occlusion * mix(0.25, 1.0, nvf_no_ao_sky_vis);
    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the local occlusion (multi-bounce) and the sky visibility on the sky's light and reflection.
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && !NVF_SKYLIGHTING)
    let nvf_ibl_sky_factor = mix(0.28, 1.0, clamp(nvf_sky_vis, 0.0, 1.0));
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && !FIRST_PERSON_DEPTH)
    let nvf_ibl_sky_factor = nvf_combine_sky_vis(nvf_sky_vis, in.world_position.xyz, in.N);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && FIRST_PERSON_DEPTH)
    let nvf_ibl_sky_factor = nvf_combine_sky_vis(nvf_sky_vis, view_bindings::view.world_position.xyz, vec3<f32>(0.0, 1.0, 0.0));
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_diff_ao = diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_ibl_sky_factor, diffuse_color);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    nvf_cube_spec_ao = nvf_specular_ao(NdotV, nvf_ao_ambient * nvf_ibl_sky_factor, roughness);
    @if(NVF_LIGHTS_PHYSICAL && NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_spec_ao = specular_occlusion * nvf_cube_spec_ao;
    // NVForever RTGI volume (nvforever rtgi_volume.rs), Physical lighting: the cube's diffuse
    // light with the volume's bounce; skin's (subsurface scattering) is its own below.
    @if(!NVF_LIGHTS_SSS) {
    @if(!NVF_LIGHTS_PHYSICAL || !NVF_RTGI_VOLUME)
    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;
    @if(NVF_LIGHTS_PHYSICAL && NVF_RTGI_VOLUME)
    indirect_light += nvf_rtgi_physical(environment_light.diffuse, diffuse_color, nvf_ibl_diff_ao, view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
    }
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && !NVF_SKIN_SSS) {
    @if(!NVF_RTGI_VOLUME)
    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;
    @if(NVF_RTGI_VOLUME)
    indirect_light += nvf_rtgi_physical(environment_light.diffuse, diffuse_color, nvf_ibl_diff_ao, view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
    }
    // NVForever subsurface scattering (nvforever sss.rs): on skin the sky's light's normal is
    // smoothed per channel and the oil lobe reflects the sky (sss.wesl `nvf_skin_sky`); the
    // diffuse share is skin's diffuse light too (NVF_SKIN_SPLIT); cloth's sheen of the sky.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS)
    let nvf_skin_sky_light = nvf_skin_sky(environment_map_lighting_input, &clusterable_object_index_ranges, found_diffuse_indirect, in.world_normal, in.material.attenuation_distance);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && !NVF_RTGI_VOLUME)
    let nvf_rtgi_skin_diffuse = environment_light.diffuse * nvf_skin_sky_light.diffuse_scale * nvf_ibl_diff_ao;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_RTGI_VOLUME)
    let nvf_rtgi_skin_diffuse = nvf_rtgi_physical(environment_light.diffuse * nvf_skin_sky_light.diffuse_scale, diffuse_color, nvf_ibl_diff_ao, view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS)
    indirect_light += nvf_rtgi_skin_diffuse + nvf_skin_sky_light.sebum * nvf_ibl_spec_ao;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    nvf_skin_d_indirect += nvf_rtgi_skin_diffuse;
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_OUTFIT)
    indirect_light += nvf_outfit_sheen_sky(NdotV, diffuse_color, thickness, environment_light.diffuse) * nvf_ibl_diff_ao;
    if (!use_ssr) {
        @if(!NVF_LIGHTS_PAIRING)
        indirect_light += environment_light.specular * nvf_ibl_spec_ao;
        // NVForever reflection pairing under Physical lighting (nvforever lights.rs; engine/vendor/README.md):
        // the view's specular cube is the reflection cube, made for authored materials. An
        // opted-in fragment with a weight above 0 reads it; every other one takes the sky's
        // linear diffuse cube along its reflection instead.
        @if(NVF_LIGHTS_PAIRING)
        var nvf_reads_cube = false;
        @if(NVF_LIGHTS_PAIRING && NVF_PBR_REFLECT)
        nvf_reads_cube = specular_occlusion > 0.0;
        @if(NVF_LIGHTS_PAIRING)
        if nvf_reads_cube {
            indirect_light += environment_light.specular * nvf_ibl_spec_ao;
        } else {
            var nvf_sky_layer = lighting_input.layers[LAYER_BASE];
            nvf_sky_layer.N = R;
            let nvf_sky_r = environment_map::compute_radiances(nvf_sky_layer, &clusterable_object_index_ranges, in.world_position.xyz, false).irradiance;
            var nvf_sky_spec_ao = diffuse_occlusion.x;
            @if(NVF_AMBIENT_OCCLUSION)
            nvf_sky_spec_ao = nvf_sky_spec_ao * nvf_specular_ao(NdotV, nvf_ao_ambient * nvf_ibl_sky_factor, roughness);
            @if(NVF_LIGHTS_PHYSICAL && !NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING)
            nvf_sky_spec_ao = nvf_sky_spec_ao * mix(0.25, 1.0, nvf_no_ao_sky_vis);
            let nvf_sky_fss = (F0 * F_ab.x + F_ab.y) * saturate(dot(F0, vec3(50.0 * 0.33)));
            indirect_light += nvf_sky_fss * nvf_sky_r * nvf_sky_spec_ao; // nvf_physical_sky_specular
        }
    }
}

    // Ambient light (indirect)
    // If we are lightmapped, disable the ambient contribution if requested.
    // This is to avoid double-counting ambient light. (It might be part of the lightmap)
    @if(LIGHTMAP)
    let enable_ambient = (view_bindings::lights.ambient_light_flags & mesh_view_types::AMBIENT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESHES_BIT) != 0u;
    @else   // LIGHTMAP
    let enable_ambient = true;
    // NVForever light loop hooks: in a world view the display-value sum takes the ambient's
    // diffuse light (below) and Bevy's keeps its highlight; Physical lighting's sky light
    // (the environment map) stands in for the flat ambient, which stays where there is none.
    @if(!NVF_LIGHTS_DISPLAY && !NVF_LIGHTS_PHYSICAL)
    if (enable_ambient) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);
    }
    @if(NVF_LIGHTS_DISPLAY)
    if (enable_ambient) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, select(diffuse_color, vec3(0.0), nvf_display), F0, perceptual_roughness, diffuse_occlusion) * select(vec3(1.0), nvf_ambient_ratio(), nvf_display);
    }
    @if(NVF_LIGHTS_PHYSICAL && ENVIRONMENT_MAP)
    if (enable_ambient && !nvf_display) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);
    }
    @if(NVF_LIGHTS_PHYSICAL && !ENVIRONMENT_MAP)
    if (enable_ambient) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, select(diffuse_color, vec3(0.0), nvf_display), F0, perceptual_roughness, diffuse_occlusion) * select(vec3(1.0), nvf_ambient_ratio(), nvf_display);
    }

    // we'll use the specular component of the transmitted environment
    // light in the call to `specular_transmissive_light()` below
    var specular_transmitted_environment_light = vec3<f32>(0.0);

// NVForever reflection gate (nvforever lights.rs; engine/vendor/README.md), the display-value sum:
// opted-in fragments only.
@if(ENVIRONMENT_MAP && (!NVF_LIGHTS_DISPLAY || NVF_PBR_REFLECT)) {

@if(STANDARD_MATERIAL_DIFFUSE_OR_SPECULAR_TRANSMISSION) {
    // NOTE: We use the diffuse transmissive color, inverted normal and view vectors,
    // and the following simplified values for the transmitted environment light contribution
    // approximation:
    //
    // diffuse_color = vec3<f32>(1.0) // later we use `diffuse_transmissive_color` and `specular_transmissive_color`
    // NdotV = 1.0;
    // R = T // see definition below
    // F0 = vec3<f32>(1.0) (using F0_dielectric = 1, F0_metallic = 0 and metallic = 0)
    // diffuse_occlusion = 1.0
    //
    // (This one is slightly different from the other light types above, because the environment
    // map light returns both diffuse and specular components separately, and we want to use both)

    let T = -normalize(
        in.V + // start with view vector at entry point
        refract(in.V, -in.N, 1.0 / ior) * thickness // add refracted vector scaled by thickness, towards exit point
    ); // normalize to find exit point view vector

    var transmissive_environment_light_input: lighting::LightingInput;
    transmissive_environment_light_input.diffuse_color = vec3(1.0);
    transmissive_environment_light_input.layers[LAYER_BASE].NdotV = 1.0;
    transmissive_environment_light_input.P = in.world_position.xyz;
    transmissive_environment_light_input.layers[LAYER_BASE].N = -in.N;
    transmissive_environment_light_input.V = in.V;
    transmissive_environment_light_input.layers[LAYER_BASE].R = T;
    transmissive_environment_light_input.layers[LAYER_BASE].perceptual_roughness = perceptual_roughness;
    transmissive_environment_light_input.layers[LAYER_BASE].roughness = roughness;
    transmissive_environment_light_input.metallic = 0.0;
    transmissive_environment_light_input.F0_dielectric = vec3<f32>(1.0);
    transmissive_environment_light_input.F0_metallic = vec3<f32>(0.0);
    transmissive_environment_light_input.F_ab = vec2(0.1);
@if(STANDARD_MATERIAL_CLEARCOAT) {
    // No clearcoat.
    transmissive_environment_light_input.clearcoat_strength = 0.0;
    transmissive_environment_light_input.layers[LAYER_CLEARCOAT].NdotV = 0.0;
    transmissive_environment_light_input.layers[LAYER_CLEARCOAT].N = in.N;
    transmissive_environment_light_input.layers[LAYER_CLEARCOAT].R = vec3(0.0);
    transmissive_environment_light_input.layers[LAYER_CLEARCOAT].perceptual_roughness = 0.0;
    transmissive_environment_light_input.layers[LAYER_CLEARCOAT].roughness = 0.0;
}

    @if(!NVF_LIGHTS_DISPLAY)
    let transmitted_environment_light = environment_map::environment_map_light(
        &transmissive_environment_light_input,
        &clusterable_object_index_ranges,
        false,
    );
    // NVForever reflection gate: no cube lookup where the weight is 0 (the light stays zero).
    @if(NVF_LIGHTS_DISPLAY)
    var transmitted_environment_light: environment_map::EnvironmentMapLight;
    @if(NVF_LIGHTS_DISPLAY)
    if specular_occlusion > 0.0 {
    transmitted_environment_light = environment_map::environment_map_light(
        &transmissive_environment_light_input,
        &clusterable_object_index_ranges,
        false,
    );
    }

    @if(STANDARD_MATERIAL_DIFFUSE_TRANSMISSION)
    transmitted_light += transmitted_environment_light.diffuse * diffuse_transmissive_color;
    @if(STANDARD_MATERIAL_SPECULAR_TRANSMISSION)
    specular_transmitted_environment_light = transmitted_environment_light.specular * specular_transmissive_color;

}

}

    var emissive_light = emissive.rgb * output_color.a;

    // "The clearcoat layer is on top of emission in the layering stack.
    // Consequently, the emission is darkened by the Fresnel term."
    //
    // <https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Khronos/KHR_materials_clearcoat/README.md#emission>
    @if(STANDARD_MATERIAL_CLEARCOAT) {
    let clearcoat_fresnel = lighting::F_Schlick(0.04, 1.0, clearcoat_NdotV);
    emissive_light = emissive_light * (1.0 - clearcoat * clearcoat_fresnel);
    }

    emissive_light = emissive_light * mix(1.0, view_bindings::view.exposure, emissive.a);

@if(STANDARD_MATERIAL_SPECULAR_TRANSMISSION) {
    transmitted_light += transmission::specular_transmissive_light(in.world_position, in.frag_coord.xyz, view_z, in.N, in.V, F0, ior, thickness, perceptual_roughness, specular_transmissive_color, specular_transmitted_environment_light).rgb;

    if (in.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_ATTENUATION_ENABLED_BIT) != 0u
        && in.material.attenuation_distance != 0.0 {
        // Compute light attenuation using Beer's law.
        let transmittance = pow(
            in.material.attenuation_color.rgb,
            vec3<f32>(thickness / in.material.attenuation_distance),
        );
        transmitted_light *= transmittance;
    }
}

    // NVForever display-value sum (nvforever lights.rs, lights/display_shader.rs): the ambient's and the
    // lamps' diffuse light, summed as display values and shown as the original shows its lit
    // colour, in a world view.
    @if(NVF_LIGHTS_DISPLAY)
    if nvf_display {
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): on the display-value
        // ambient alone, never on the direct lights nor on Bevy's ambient highlight above.
        @if(!NVF_AMBIENT_OCCLUSION)
        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion;
        @if(NVF_AMBIENT_OCCLUSION)
        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion * nvf_ao_multibounce_display(nvf_ao_ambient, diffuse_color);
        let nvf_sum = max(nvf_weights.x * nvf_ambient + nvf_weights.y * nvf_direct, vec3(0.0));
        // Held to 1 per channel, as the original's lit colour is (lights.rs GAME_CLIP).
        @if(!NVF_RTGI_VOLUME)
        direct_light += nvf_display_to_linear(min(nvf_linear_to_display(diffuse_color) * nvf_sum, vec3(1.0))) / view_bindings::view.exposure;
        // NVForever RTGI volume (nvforever rtgi_volume.rs): the light with the volume's bounce.
        @if(NVF_RTGI_VOLUME && !NVF_AMBIENT_OCCLUSION)
        let nvf_rtgi_occlusion = diffuse_occlusion;
        @if(NVF_RTGI_VOLUME && NVF_AMBIENT_OCCLUSION)
        let nvf_rtgi_occlusion = diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient, diffuse_color);
        @if(NVF_RTGI_VOLUME && NVF_RT_CONTACT_AO) {
            nvf_contact_albedo = diffuse_color;
            nvf_contact_material_ao = diffuse_occlusion;
        }
        @if(NVF_RTGI_VOLUME)
        direct_light += nvf_display_to_linear(min(nvf_linear_to_display(diffuse_color) * pow(max(nvf_rtgi_light(nvf_weights.x * nvf_ambient, nvf_sum, nvf_rtgi_occlusion, in.world_position.xyz, in.N, in.V), vec3(0.0)), vec3(1.0 / 2.2)), vec3(1.0))) / view_bindings::view.exposure;
    }

    // NVForever subsurface scattering (nvforever sss.rs), Physical lighting: before the display
    // weights, the skin's specular light is what is not its diffuse light, scaled as the
    // weights scale direct and indirect light. The fallback ambient the block below adds is
    // diffuse, so not in it.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_w = select(vec2(1.0), pow(max(nvf_weights, vec2(0.0)), vec2(2.2)), nvf_display);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_spec = max(direct_light - nvf_skin_d_direct, vec3(0.0)) * nvf_skin_w.y + max(indirect_light - nvf_skin_d_indirect, vec3(0.0)) * nvf_skin_w.x;
    // NVForever Physical lighting (nvforever lights.rs, lights/display_shader.rs): the display-value sum's
    // weights on linear light in a world view, and the flat ambient where the view has no
    // cube (with the ambient occlusion and the bounce light).
    @if(NVF_LIGHTS_PHYSICAL)
    if nvf_display {
        let nvf_w = pow(max(nvf_weights, vec2(0.0)), vec2(2.2));
        direct_light *= nvf_w.y;
        @if(ENVIRONMENT_MAP) {
            indirect_light *= nvf_w.x;
            if (view_bindings::light_probes.view_cubemap_index < 0) {
                let nvf_env_fallback_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion;
                indirect_light += diffuse_color * nvf_env_fallback_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);
            }
        }
        @if(!ENVIRONMENT_MAP) {
            // NVForever ambient occlusion (nvforever ssao_lighting.rs): on the fallback linear
            // ambient alone, never on the directional lights nor on Bevy's ambient highlight.
            @if(!NVF_AMBIENT_OCCLUSION)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion; // nvf_physical_fallback_ambient
            @if(NVF_AMBIENT_OCCLUSION && !NVF_SKYLIGHTING)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * mix(0.28, 1.0, clamp(nvf_sky_vis, 0.0, 1.0)), diffuse_color);
            @if(NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && !FIRST_PERSON_DEPTH)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_combine_sky_vis(nvf_sky_vis, in.world_position.xyz, in.N), diffuse_color);
            @if(NVF_AMBIENT_OCCLUSION && NVF_SKYLIGHTING && FIRST_PERSON_DEPTH)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_combine_sky_vis(nvf_sky_vis, view_bindings::view.world_position.xyz, vec3<f32>(0.0, 1.0, 0.0)), diffuse_color);
            @if(!NVF_RTGI_VOLUME)
            indirect_light = indirect_light * nvf_w.x + diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);
            // NVForever RTGI volume (nvforever rtgi_volume.rs): the flat ambient's light with the volume's bounce.
            @if(NVF_RTGI_VOLUME)
            indirect_light = indirect_light * nvf_w.x + nvf_rtgi_physical(diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6), diffuse_color * (diffuse_occlusion * nvf_w.x), vec3(1.0), view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
        }
    }

    // Total light
    output_color = vec4<f32>(
        (view_bindings::view.exposure * (transmitted_light + direct_light + indirect_light)) + emissive_light,
        output_color.a
    );
    // NVForever subsurface scattering (nvforever sss.rs), Physical lighting: the skin's mark in
    // the picture's alpha, which the screen-space scattering reads and puts back to 1
    // (sss_screen.wesl `SKIN_MARK`): -1.0 for skin.
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_spec_hdr = view_bindings::view.exposure * nvf_skin_spec;
    // The diffuse share leaves with the colour's post-scatter part divided out, which the
    // pass multiplies back in; the exact HDR RGB specular is kept for the fog, which
    // nif_material.wesl applies to both before the specular goes to binding 52
    // (sss.wesl `nvf_skin_post_scatter`, `nvf_skin_split_fogged`).
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_post = nvf_skin_post_scatter(in.frag_coord, diffuse_color, in.material.ior, nvf_skin_spec_hdr);
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    output_color = vec4(max(output_color.rgb - nvf_skin_spec_hdr, vec3(0.0)) / nvf_skin_post, -1.0);
    // Hair marks its pixels for the hairline's shade on the skin beside it (sss.wesl).
    @if(NVF_LIGHTS_PHYSICAL && NVF_LIGHTS_SSS && NVF_HAIR && NVF_SKIN_ALBEDO && DEPTH_PREPASS)
    nvf_hair_mark(in.frag_coord);

    output_color = clustering::cluster_debug_visualization(
        output_color,
        view_z,
        in.is_orthographic,
        clusterable_object_index_ranges,
        cluster_index,
    );

    // NVForever sun visibility: the debug view draws the factor alone.
    @if(NVF_SUN_VISIBILITY)
    if nvf_sun_debug_mode() != 0u {
        output_color = vec4<f32>(vec3<f32>(nvf_sun_debug), output_color.a);
    }

    return output_color;
}

@if(DISTANCE_FOG)
fn apply_fog(
    fog_params: mesh_view_types::Fog,
    input_color: vec4<f32>,
    fragment_world_position: vec3<f32>,
    view_world_position: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> vec4<f32> {
    let view_to_world = fragment_world_position.xyz - view_world_position.xyz;

    // `length()` is used here instead of just `view_to_world.z` since that produces more
    // high quality results, especially for denser/smaller fogs. we get a "curved"
    // fog shape that remains consistent with camera rotation, instead of a "linear"
    // fog shape that looks a bit fake
    let distance = length(view_to_world);

    // Calculate view_z for shadow cascade selection
    let view_pos = view_transformations::position_world_to_view(fragment_world_position);
    let view_z = view_pos.z;

    // Approximate surface normal using view direction for shadow sampling
    let view_direction_normal = normalize(-view_to_world);
    let fragment_world_position_vec4 = vec4<f32>(fragment_world_position, 1.0);

    var scattering = vec3<f32>(0.0);
    if fog_params.directional_light_color.a > 0.0 {
        let view_to_world_normalized = view_to_world / distance;
        let n_directional_lights = view_bindings::lights.n_directional_lights;
        for (var i: u32 = 0u; i < n_directional_lights; i = i + 1u) {
            let light = view_bindings::lights.directional_lights[i];
            let scattering_contribution = pow(
                max(
                    dot(view_to_world_normalized, light.direction_to_light),
                    0.0
                ),
                fog_params.directional_light_exponent
            ) * light.color.rgb * view_bindings::view.exposure;

            // Sample shadow map to attenuate inscattering in shadowed areas
            var shadow: f32 = 1.0;
            if ((light.flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
                shadow = shadows::fetch_directional_shadow(i, fragment_world_position_vec4, view_direction_normal, view_z, frag_coord_xy);
            }
            scattering += scattering_contribution * shadow;
        }
    }

    if fog_params.mode == mesh_view_types::FOG_MODE_LINEAR {
        return package::render::fog::linear_fog(fog_params, input_color, distance, scattering);
    } else if fog_params.mode == mesh_view_types::FOG_MODE_EXPONENTIAL {
        return package::render::fog::exponential_fog(fog_params, input_color, distance, scattering);
    } else if fog_params.mode == mesh_view_types::FOG_MODE_EXPONENTIAL_SQUARED {
        return package::render::fog::exponential_squared_fog(fog_params, input_color, distance, scattering);
    } else if fog_params.mode == mesh_view_types::FOG_MODE_ATMOSPHERIC {
        return package::render::fog::atmospheric_fog(fog_params, input_color, distance, scattering);
    } else {
        return input_color;
    }
}

@if(PREMULTIPLY_ALPHA)
fn premultiply_alpha(standard_material_flags: u32, color: vec4<f32>) -> vec4<f32> {
// `Blend`, `Premultiplied` and `Alpha` all share the same `BlendState`. Depending
// on the alpha mode, we premultiply the color channels by the alpha channel value,
// (and also optionally replace the alpha value with 0.0) so that the result produces
// the desired blend mode when sent to the blending operation.
@if(BLEND_PREMULTIPLIED_ALPHA) {
    // For `BlendState::PREMULTIPLIED_ALPHA_BLENDING` the blend function is:
    //
    //     result = 1 * src_color + (1 - src_alpha) * dst_color
    let alpha_mode = standard_material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        // Here, we premultiply `src_color` by `src_alpha`, and replace `src_alpha` with 0.0:
        //
        //     src_color *= src_alpha
        //     src_alpha = 0.0
        //
        // We end up with:
        //
        //     result = 1 * (src_alpha * src_color) + (1 - 0) * dst_color
        //     result = src_alpha * src_color + 1 * dst_color
        //
        // Which is the blend operation for additive blending
        return vec4<f32>(color.rgb * color.a, 0.0);
    } else {
        // Here, we don't do anything, so that we get premultiplied alpha blending. (As expected)
        return color.rgba;
    }
}
// `Multiply` uses its own `BlendState`, but we still need to premultiply here in the
// shader so that we get correct results as we tweak the alpha channel
@if(BLEND_MULTIPLY) {
    // The blend function is:
    //
    //     result = dst_color * src_color + (1 - src_alpha) * dst_color
    //
    // We premultiply `src_color` by `src_alpha`:
    //
    //     src_color *= src_alpha
    //
    // We end up with:
    //
    //     result = dst_color * (src_color * src_alpha) + (1 - src_alpha) * dst_color
    //     result = src_alpha * (src_color * dst_color) + (1 - src_alpha) * dst_color
    //
    // Which is the blend operation for multiplicative blending with arbitrary mixing
    // controlled by the source alpha channel
    return vec4<f32>(color.rgb * color.a, color.a);
}
}

/// fog, alpha premultiply
/// for non-hdr cameras, tonemapping and debanding
fn main_pass_post_lighting_processing(
    pbr_input: pbr_types::PbrInput,
    input_color: vec4<f32>,
) -> vec4<f32> {
    var output_color = input_color;

    @if(DISTANCE_FOG && !NVF_SUN_VISIBILITY)
    // fog
    if ((pbr_input.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT) != 0u) {
        output_color = apply_fog(
            view_bindings::fog,
            output_color,
            pbr_input.world_position.xyz,
            view_bindings::view.world_position.xyz,
            pbr_input.frag_coord.xy,
        );
    }
    // NVForever sun visibility: no fog over the debug view (nvforever sun_visibility.rs).
    @if(DISTANCE_FOG && NVF_SUN_VISIBILITY)
    if ((pbr_input.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT) != 0u && nvf_sun_debug_mode() == 0u) {
        output_color = apply_fog(
            view_bindings::fog,
            output_color,
            pbr_input.world_position.xyz,
            view_bindings::view.world_position.xyz,
            pbr_input.frag_coord.xy,
        );
    }

@if(TONEMAP_IN_SHADER) {
    output_color = tone_mapping(output_color, view_bindings::view.color_grading);
@if(DEBAND_DITHER) {
    var output_rgb = output_color.rgb;
    output_rgb = powsafe(output_rgb, 1.0 / 2.2);
    output_rgb += screen_space_dither(pbr_input.frag_coord.xy);
    // This conversion back to linear space is required because our output texture format is
    // SRGB; the GPU will assume our output is linear and will apply an SRGB conversion.
    output_rgb = powsafe(output_rgb, 2.2);
    output_color = vec4(output_rgb, output_color.a);
}
}
    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the debug view draws the
    // factor this fragment's ambient light took, after everything else (first-person shapes
    // take none and keep their colour).
    @if((NVF_LIGHTS_DISPLAY || NVF_LIGHTS_PHYSICAL) && NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    if nvf_ao_debug() {
        let nvf_view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z
        ), pbr_input.world_position);
        output_color = vec4<f32>(vec3<f32>(nvf_ambient_visibility(pbr_input.frag_coord.xy, -nvf_view_z)), output_color.a);
    }
    // NVForever RTGI volume (nvforever rtgi_volume.rs): F8's bounce and k views, after
    // everything else.
    @if((NVF_LIGHTS_DISPLAY || NVF_LIGHTS_PHYSICAL) && NVF_RTGI_VOLUME)
    output_color = nvf_rtgi_view(output_color);
    // NVForever RT lamp shadows (nvforever rt_shadows.rs): the slots' debug view (F6), after
    // everything else.
    @if(NVF_LIGHTS_RT_SHADOWS && NVF_RT_SHADOWS && !FIRST_PERSON_DEPTH)
    if nvf_rt_debug() {
        let nvf_rt_view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z
        ), pbr_input.world_position);
        output_color = vec4<f32>(nvf_rt_debug_colour(nvf_rt_visibility(pbr_input.frag_coord.xy, -nvf_rt_view_z)), output_color.a);
    }
    // NVForever Bend screen-space shadows debug view (NVF_PLAY_DEBUG_BEND_SHADOWS=1):
    // draws the raw screen-space shadow mask in place of the lit colour.
    @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
    {
        let nvf_bend_dbg = nvf_bend_debug_texel(pbr_input.frag_coord.xy);
        if nvf_bend_dbg.y > 0.5 {
            output_color = vec4<f32>(vec3<f32>(nvf_bend_dbg.x), output_color.a);
        }
    }
    // NVForever world-space skylighting / roof-rain occlusion debug view:
    @if(NVF_SKYLIGHTING && !FIRST_PERSON_DEPTH)
    {
        let nvf_sky_dbg = nvf_skylight_debug_color(pbr_input.world_position.xyz, pbr_input.N);
        if nvf_sky_dbg.a > 0.5 {
            output_color = vec4<f32>(nvf_sky_dbg.rgb, output_color.a);
        }
    }
    @if(PREMULTIPLY_ALPHA)
    output_color = premultiply_alpha(pbr_input.material.flags, output_color);
    return output_color;
}
