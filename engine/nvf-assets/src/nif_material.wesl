// NIF surface material (nif_material.rs): Bevy's standard PBR fragment with six changes,
// all [hypothesis, docs/spec-notes/nif.md §6 "Emissive light", "Specular", "View-angle
// falloff", "Multiply blend", "Additive blend", "Alpha"]:
// - the alpha is scaled by the view-angle falloff (blended effect shapes only) and, in the
//   main pass, by the soft intersection with the surface behind (`soft_fade`);
// - a blended shape that is also alpha-tested drops the fragments below its cut;
// - the emissive light is modulated by the surface colour (diffuse texture × vertex
//   colour), as NIF emissive is;
// - ambient light is diffuse only: the specular part Bevy adds for its ambient light is
//   taken out again, since the game's ambient term is a flat colour and highlights come
//   from lights (and environment maps, added after the lighting: NifSurface::env; and, on
//   authored materials with reflections on, from the view's reflection cube: NVF_PBR_REFLECT
//   below);
// - a multiply-blended shape's colour is a factor on what lies behind it: summed in
//   display values, held to 0..1, and neither fogged nor tonemapped;
// - an additive shape adds what it would add to the display values of the opaque frame
//   behind it, read from Bevy's view transmission texture (`add_display`);
// - an unlit alpha-blended shape (smoke, mist, dust, particles) puts about what it would
//   put on display values: its colour term is colour × alpha^1.5 (`blend_colour_scale`).

// Meshes in a crossfade (VisibilityRange; streamed cells fading in and out) are dithered
// first, as Bevy's own PBR fragment does.
//
// SHADE_LIGHT (shapes with NifSurface::shade_light, the player's first-person arms): the
// sun's shadows on the shape are those in the shade light's shadow map, which holds only
// casters near the camera, and those in the sun's own map cast from beyond the player's
// unseen body (`apply_shade_light`, `shadow_past_body`) [engineering choice].
//
// REFRACT (shapes with the Refraction shader flag, main pass): what lies behind the shape
// (Bevy's view transmission texture), shifted on the screen by the shape's normal (normal
// map applied) in view space times `surface.refraction` (the strength already in screen
// UV) [hypothesis, nif_material.rs "Refraction"]; nothing of the shape's own colour or
// lighting. With a fire period the vertex normal's tilt and the normal map's, scrolled
// over time, are used instead (nif_material.rs "Fire refraction").
//
// Holes (nif_material.rs "Holes"): where `surface.holes.x` is 0 or more, the holes
// texture's alpha (0-255) at or above it leaves a hole and the band of `surface.holes.y`
// below it is drawn in `surface.holes_edge`; at 255 or more there are none. With
// `surface.holes.z` 1 the test is turned round (a cut-out): alpha below it leaves a
// hole, and there is no band.
//
// FACEGEN_TINT (an NPC's face and skin shapes, main pass; nif_material.rs "FaceGen tint"):
// the `.egt` colour offset is added to the diffuse texture's stored sRGB value (0-255)
// and held to 0-255, as fnv_actor::facegen::add_offset does to the texture's bytes.
//
// SOFT_EDGES (alpha-tested shapes in the main pass of a multisampled view): instead of
// the alpha test, the fragment's alpha is the share of the pixel's samples it covers
// (nif_material.rs `soft_edges`).
//
// FIRST_PERSON_DEPTH (the arms and weapon in view, main pass of a perspective view;
// nif_material.rs "First-person depth"): the fragment's depth is written squeezed into the
// nearest share of the depth range (first_person_depth.wesl), so the world never hides it.
//
// TERRAIN_ANTI_TILING with TERRAIN_SEPARATE (the landscape's own materials with Terrain
// anti-tiling on, main pass; nif_material.rs "Landscape anti-tiling", [design, #2551]): the
// surface is set up by nvf_assets terrain_pbr.wesl (`terrain_pbr_standard`), its diffuse
// texture and normal map read anti-tiled at the footprint taken first, instead of by Bevy's
// pbr_input_from_standard_material; the rest of the fragment is as for any opaque or
// blended lit shape.
//
// TERRAIN_LAYER (the landscape's own materials, main pass; nif_material.rs "Landscape
// layers"): the alpha is the layer's painted opacity (vertex alpha x material alpha); the
// diffuse texture's alpha is left out, as the original leaves it (#3789).
//
// PIPBOY_SCREEN (the Pip-Boy's screen with the menus on it, main pass; NifSurface::
// pipboy_screen): the texel is the menus' picture as `pipboy_picture` makes it (rolled,
// softened, washed, with noise; NifSurface::pipboy_a, pipboy_b), red stops at a ceiling and
// the pixels are marked for the image-space grade.
//
// NVF_BLENDED (the main pass of a blended, added or multiplied shape that writes nothing but
// its colour; nif_material.rs "Blended fragments that draw nothing", [design, #6502]): a
// fragment that would leave the frame exactly as it is is dropped before the lighting
// (`blended_draws_nothing`), and an added one whose lit colour is exactly black before the
// fog and the read of the frame behind.

import bevy_pbr::{
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::alpha_discard,
};
@if(VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(PREPASS_COVERAGE) import nvf_assets::coverage::{edge_share, sample_mask};
@if(NVF_SURFACE_WEATHER && !PREPASS_PIPELINE) import nvf_assets::terrain_pbr::{wet_ground, wet_clothing};
@if(TERRAIN_ANTI_TILING) import nvf_assets::terrain_pbr::{terrain_footprint_from_derivatives, terrain_pbr_standard};
@if(NVF_TERRAIN_MACRO && !PREPASS_PIPELINE) import nvf_assets::terrain_macro::terrain_macro_apply;

@if(PREPASS_PIPELINE) import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
};
@if(!PREPASS_PIPELINE) import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing, calculate_F0},
    render::pbr_types::{STANDARD_MATERIAL_FLAGS_UNLIT_BIT, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MULTIPLY, STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT, STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT},
    render::pbr_lighting::{EnvBRDFApprox, F_AB},
    render::mesh_view_bindings::{lights, view, globals, view_transmission_texture, view_transmission_sampler, fog},
    render::mesh_view_types::FOG_MODE_ATMOSPHERIC,
    render::view_transformations::{position_ndc_to_world, depth_ndc_to_view_z},
};
// The fragment's camera-relative position (bevy_pbr pbr_fragment.wesl, #8261), only in the
// variants that take screen derivatives of the position (`camera_p` in nif_fragment, and
// soft_fade's two surfaces). Landscape anti-tiling runs in the main pass only. Never in a
// shader with the ray-traced lighting compiled in (#8437; nif_fragment's `camera_p`).
@if((TERRAIN_ANTI_TILING || (!PREPASS_PIPELINE && (MESH_TERRAIN_BLEND || (NVF_SKIN_SSS && !VERTEX_UVS_B) || ((NVF_SKIN_SSS || NVF_EYE || NVF_HAIR || NVF_OUTFIT) && VERTEX_UVS_A) || (NVF_SOFT_FADE && DEPTH_PREPASS)))) && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME) import bevy_pbr::render::pbr_fragment::parallax_camera_relative_position;
@if(!PREPASS_PIPELINE && BLEND_MULTIPLY && DISTANCE_FOG && NVF_PHYSICAL_PBR) import bevy_pbr::render::pbr_functions::apply_fog;
// The surface buffer's writer (#6151, Phase G2): general G-buffer outputs on all opaque
// main-pass NIFs plus reflection cube weight/mark (`nvf_surface_cube_weight` below) on
// reflective authored NIFs.
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) import nvf_assets::surface_buffer::{nvf_surface_0, nvf_surface_2, nvf_surface_encode_flags, MARK_NONE, FLAG_VALID, FLAG_SKIN, FLAG_HAIR, FLAG_EYE, FLAG_EMISSIVE, FLAG_FIRST_PERSON};
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) import nvf_assets::surface_buffer::{nvf_surface_fog_share, MARK_VIEW_CUBE, MARK_PROBES};
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;
@if(!PREPASS_PIPELINE && DEPTH_PREPASS) import bevy_pbr::prepass::utils as prepass_utils;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::mesh_functions::get_world_from_local;
@if(!PREPASS_PIPELINE) import nvf_assets::first_person_depth;
@if(!PREPASS_PIPELINE) import nvf_assets::tone_input::tony_inverse_each;
@if(!PREPASS_PIPELINE && SHADE_LIGHT) import bevy_pbr::{
    render::pbr_types::PbrInput,
    render::mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    render::shadows::{fetch_directional_shadow, get_cascade_index},
    render::shadow_sampling::sample_shadow_map,
};
// The probe volume's bounce light (nvforever rtgi_volume.rs), only in the pipelines that read
// it (nif_material.rs `reads_rtgi_volume`).
@if(!PREPASS_PIPELINE && NVF_RTGI_VOLUME) import nvforever::rtgi_volume::nvf_rtgi_face;
// The screen-space skin split's fog (nvforever sss.wesl `nvf_skin_split_fogged`, #6854), only
// in the skin pipelines that split their light (nif_material.rs `skin_split_applies`).
@if(!PREPASS_PIPELINE && NVF_SKIN_SSS && NVF_SKIN_SPLIT) import nvforever::sss::{nvf_skin_split_post, nvf_skin_split_spec, nvf_skin_split_fogged};
@if(NVF_PHYSICAL_PBR && NVF_SKYLIGHTING && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) import nvforever::skylighting_sample::{
    nvf_normal_relief_strength, nvf_cavity_strength, nvf_world_pbr_strength, nvf_fidelity_stage,
};
@if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && VERTEX_TANGENTS && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) import bevy_pbr::render::pbr_functions::calculate_tbn_mikktspace;

import nvf_assets::nif_surface_bindings::{NifSurface, nif_surface, standard_material, holes_alpha, facegen_size, facegen_texel, base_color_texel, base_color_texel_level, base_color_size, normal_map_texel};
@if(NVF_PBR_VIEW_OCCLUSION && !PREPASS_PIPELINE) import nvf_assets::nif_surface_bindings::occlusion_texel;
@if(NVF_PBR_VIEW_OCCLUSION && !PREPASS_PIPELINE) import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_OCCLUSION_TEXTURE_BIT;
@if((NVF_PBR_VIEW_HEIGHT || NVF_SURFACE_WEATHER) && !PREPASS_PIPELINE) import nvf_assets::nif_surface_bindings::height_texel;
@if((NVF_PBR_VIEW_HEIGHT || NVF_SURFACE_WEATHER) && !PREPASS_PIPELINE) import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT;
@if((NVF_SKIN_SSS || NVF_OUTFIT || NVF_PHYSICAL_PBR) && !PREPASS_PIPELINE) import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT;
@if(NVF_PBR_PARALLAX_MASK && !PREPASS_PIPELINE) import bevy_pbr::render::pbr_types as parallax_mask_types;
@if(MESH_TERRAIN_BLEND) import nvf_assets::nif_surface_bindings::{mesh_terrain_lookup, mesh_terrain_view, mesh_terrain_shading, mesh_terrain_unlit_view, mesh_terrain_diagnostic, mesh_terrain_blend_normal, mesh_terrain_target_colour, mesh_terrain_target_normal, mesh_terrain_face_up, MeshTerrainInputs, LOOKUP_SUCCESS, LAND_ROUGHNESS, LAND_REFLECTANCE};
@if(!NIF_SURFACE_BLEND) import nvf_assets::nif_surface_bindings::{env_cube_texel, env_mask_texel, env_mask_alpha};
// NVF_PBR_VIEW=reflection (nvf-assets authored.rs `PbrView::Reflection`): the view's cube,
// read here only by this opted-in fragment (NVF_PBR_REFLECT) in a view that has one. The
// light probe uniform also for NVF_PBR_METAL (nif_material.rs): nvf_view_has_cube.
@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::light_probes;
@if(NVF_PBR_VIEW_REFLECTION && ENVIRONMENT_MAP && NVF_PBR_REFLECT && !PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::environment_map_sampler;
@if(NVF_PBR_VIEW_REFLECTION && ENVIRONMENT_MAP && NVF_PBR_REFLECT && !PREPASS_PIPELINE && !MULTIPLE_LIGHT_PROBES_IN_ARRAY) import bevy_pbr::render::mesh_view_bindings::specular_environment_map;
@if(NVF_PBR_VIEW_REFLECTION && ENVIRONMENT_MAP && NVF_PBR_REFLECT && !PREPASS_PIPELINE && MULTIPLE_LIGHT_PROBES_IN_ARRAY) import bevy_pbr::render::mesh_view_bindings::specular_environment_maps;
// The spike's structure, binding 58: declared once, in nvforever rt_shadows.wesl.
@if(NVF_RT_SPIKE && !PREPASS_PIPELINE) import nvforever::rt_shadows::nvf_contact_scene;

// The RT effects' pipeline-cache spike (nif_material.rs `RT_SPIKE_DEF`; nvforever rt_shadows,
// slice S1a of the RT lamp shadows): ray queries and the view's top level structure (binding
// 58 of the mesh view group, vendored bevy_pbr `NvfRtEffectsBindings`), only under the def.
@if(NVF_RT_SPIKE && !PREPASS_PIPELINE) enable wgpu_ray_query;

// [design] The spike's colour (nif_material.rs `RT_SPIKE_HIT`, `RT_SPIKE_MISS`): a ray from the
// origin along +z where it is aimed at the spike's one triangle (z = 1, nvforever
// rt_shadows/spike.rs), along -z where it is aimed away, by 64-pixel squares of the screen, so
// that both colours show wherever NIF surfaces are drawn: green for a hit, magenta for a miss.
@if(NVF_RT_SPIKE && !PREPASS_PIPELINE) fn nvf_rt_spike(frag: vec2<f32>) -> vec3<f32> {
    let square = vec2<u32>(frag) / 64u;
    let toward = select(-1.0, 1.0, ((square.x + square.y) & 1u) == 0u);
    var rq: ray_query;
    rayQueryInitialize(&rq, nvf_contact_scene, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, 0.001, 10.0, vec3(0.0, 0.0, 0.0), vec3(0.0, 0.0, toward)));
    while rayQueryProceed(&rq) {
        rayQueryConfirmIntersection(&rq);
    }
    let hit = rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
    return select(vec3(1.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), hit);
}

// [design] Whether the drawing view has a cube of its own. ENVIRONMENT_MAP alone does not say
// so: bevy_pbr also sets it for a view that sees a light-probe volume, and then leaves
// `view_cubemap_index` at -1 (vendor/bevy_pbr/src/light_probe/mod.rs, the view's light probe
// uniform) [documented]. Every use of the cube on authored materials (the effective metallic,
// the reflection weight, the metal base lift, the mirror debug view) asks this too.
@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) fn nvf_view_has_cube() -> bool {
    return light_probes.view_cubemap_index >= 0;
}

// [design] The base colour an authored metal is lit with in a view with a reflection cube
// (#2981, nvf-assets authored.rs `lifted_base` is its CPU mirror): mix(base, lifted,
// metallic), lifted = base x min(gain, 1 / brightest channel), never below base: one gain on
// all three channels, limited so the brightest reaches 1, so the hue is kept. The game's
// diffuse is a painted colour far darker than a metal's reflectance; gain 1 leaves the base
// as it is.
@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) fn nvf_metal_base(base: vec3<f32>, gain: f32, metallic: f32) -> vec3<f32> {
    let brightest = max(max(base.r, base.g), max(base.b, 1e-4));
    let lifted = base * max(min(gain, 1.0 / brightest), 1.0);
    return mix(base, lifted, metallic);
}

// [design, #6151] The thin surface buffer's weight W (nvf_assets surface_buffer.wesl), before
// the fog: what bevy_pbr multiplies the view's specular cube by in apply_pbr_lighting, from the
// very inputs that call takes. pbr_functions.wesl gives environment_map_light F0 (dielectric
// from the reflectance, metallic from the base colour, mixed by the metallic: calculate_F0),
// F_ab = F_AB(perceptual roughness, N.V with N.V held to 0.0001) and adds its `.specular`
// times `specular_occlusion` (the gate's condition, nvforever lights/reflection_gate.rs);
// environment_map.wesl `environment_map_light` makes `.specular` the cube's radiance (its
// intensity included) times FssEss = (F0 F_ab.x + F_ab.y) x the pre-baked occlusion
// saturate(dot(F0, 16.5)), mixed by the metallic, which is linear in F0, so this one product.
// Times the screen-space ambient occlusion's factor on the cube's specular light where the
// ambient occlusion row is on (`nvf_surface_cube_ao`: the very value the lighting call applied,
// which it leaves behind, so W cannot differ from it; without it the reader would take away cube
// light the occlusion had already removed and darken occluded corners below the picture without
// the cube). Only called after that call. The view's exposure is left out (one number a view,
// the reader's to apply), and so is a clearcoat or anisotropy layer (no writer here: the
// import's condition).
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) fn nvf_surface_cube_weight(base_color: vec3<f32>, metallic: f32, reflectance: vec3<f32>, perceptual_roughness: f32, N: vec3<f32>, V: vec3<f32>, specular_occlusion: f32) -> vec3<f32> {
    let NdotV = max(dot(N, V), 0.0001);
    let F_ab = F_AB(perceptual_roughness, NdotV);
    let F0 = calculate_F0(base_color, metallic, reflectance);
    return (F0 * F_ab.x + F_ab.y) * saturate(dot(F0, vec3(50.0 * 0.33))) * specular_occlusion * nvf_surface_cube_ao();
}

// [design, #6151] The ambient occlusion's factor on the cube's specular light in this fragment,
// as `apply_pbr_lighting` applied it: the value the ambient occlusion's hook leaves in nvforever
// ssao_lighting.wesl `nvf_cube_spec_ao` (ssao_lighting/hook.rs: display-value lighting's
// `nvf_ao_spec` in a world view, `ENV_LIGHT_HOOKED`; Physical lighting's specular occlusion of
// the sky's light, `PHYSICAL_IBL_AO_HOOKED`), read, never worked out again here. 1 without the
// ambient occlusion row.
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) fn nvf_surface_cube_ao() -> f32 {
    var ao = 1.0;
    @if(NVF_AMBIENT_OCCLUSION) ao = nvf_cube_spec_ao;
    return ao;
}

// The mark of the cube the fragment reads (surface_buffer.wesl): the view's own, unless Bevy's
// light-probe array has room probes in the view (nvforever reflection_sky/room_probes.rs), whose
// boxes take the fragments they hold (bevy_pbr environment_map.wesl, the array's
// `compute_radiances`).
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) fn nvf_surface_cube_mark() -> u32 {
    @if(MULTIPLE_LIGHT_PROBES_IN_ARRAY) if light_probes.reflection_probe_count > 0 {
        return MARK_PROBES;
    }
    return MARK_VIEW_CUBE;
}

// NVF_PBR_VIEW=reflection: what a white perfect mirror (metallic 1, roughness 0) facing N
// writes for the viewer at V: the view's cube at level 0 along the mirror direction (z
// negated, as bevy_pbr environment_map.wesl samples it; the component's rotation is
// identity, nvf_assets reflection_cube.rs), times the light's intensity and the view's
// exposure, as Bevy's environment term writes it (F ~ 1 there).
@if(NVF_PBR_VIEW_REFLECTION && ENVIRONMENT_MAP && NVF_PBR_REFLECT && !PREPASS_PIPELINE) fn nvf_reflection_view(N: vec3<f32>, V: vec3<f32>) -> vec3<f32> {
    var dir = reflect(-V, N);
    dir.z = -dir.z;
    var texel = vec3(0.0);
    @if(!MULTIPLE_LIGHT_PROBES_IN_ARRAY) if light_probes.view_cubemap_index >= 0 { texel = textureSampleLevel(specular_environment_map, environment_map_sampler, dir, 0.0).rgb; }
    @if(MULTIPLE_LIGHT_PROBES_IN_ARRAY) if light_probes.view_cubemap_index >= 0 { texel = textureSampleLevel(specular_environment_maps[light_probes.view_cubemap_index], environment_map_sampler, dir, 0.0).rgb; }
    return texel * light_probes.intensity_for_view * view.exposure;
}

// The scene light that scales an environment map by default (env_map.rs `scene_light`,
// its CPU mirror; NifSurface::env_how y = 2): the view's ambient colour plus every
// directional light's (the sun or moon, or an interior's directional light), without
// any N.L, as display values held to 0..1 per channel. In a world view (negative ambient
// alpha, nvforever lights.rs DISPLAY_HELPERS) the uniforms hold display values x the
// light unit (x pi for a directional light), which view.exposure and 1/pi undo, as the
// display-value sum does. Point lights are left out. Other views: 1 [hypothesis, from the
// captures of the original; nif.md section 6 "Environment maps on other shapes"].
@if(!PREPASS_PIPELINE && !NIF_SURFACE_BLEND) fn env_scene_light() -> vec3<f32> {
    if lights.ambient_color.a >= 0.0 {
        return vec3(1.0);
    }
    var sum = lights.ambient_color.rgb * view.exposure;
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        sum += lights.directional_lights[i].color.rgb * (view.exposure / 3.14159265);
    }
    return clamp(sum, vec3(0.0), vec3(1.0));
}

// The direction the cube is read in (env_map.rs `lookup`, its CPU mirror): the view reflected
// about the interpolated normal (`mark` 2) or the shading normal (1), turned as `axes` says
// (env_map.rs Axes). Which side the normal faces does not matter: reflect(I, N) is
// reflect(I, -N). An interpolated normal of no length (a vertex stores none, or opposing ones
// meet) falls back to the view direction, so nothing that is not finite is sampled.
@if(!PREPASS_PIPELINE && !NIF_SURFACE_BLEND) fn env_lookup(v: vec3<f32>, shading: vec3<f32>, interpolated: vec3<f32>, axes: f32, mark: f32) -> vec3<f32> {
    var n = shading;
    if mark > 1.5 {
        let squared = dot(interpolated, interpolated);
        n = select(v, interpolated * inverseSqrt(max(squared, 1e-12)), squared > 1e-12);
    }
    let r = reflect(-v, n);
    if axes > 3.5 {
        return vec3(r.x, -r.z, r.y);
    } else if axes > 2.5 {
        return vec3(r.x, r.y, r.z);
    } else if axes > 1.5 {
        return vec3(r.x, -r.y, -r.z);
    } else if axes > 0.5 {
        return vec3(-r.x, r.y, -r.z);
    }
    return vec3(r.x, r.y, -r.z);
}

// Main-pass geometry uses the render viewport, which can be smaller than the
// display attachment when FSR is enabled. Transmission remains a full-size texture.
@if(!PREPASS_PIPELINE) fn frag_coord_to_uv(fc: vec2<f32>) -> vec2<f32> {
    return (fc - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;
}
@if(!PREPASS_PIPELINE) fn frag_coord_to_ndc(fc: vec4<f32>) -> vec3<f32> {
    let uv = frag_coord_to_uv(fc.xy);
    return vec3(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), fc.z);
}
@if(!PREPASS_PIPELINE) fn transmission_uv(uv: vec2<f32>) -> vec2<f32> {
    let pixel = view.main_pass_viewport.xy + uv * view.main_pass_viewport.zw;
    return clamp(pixel, view.main_pass_viewport.xy + 0.5,
        view.main_pass_viewport.xy + view.main_pass_viewport.zw - 0.5)
        / vec2<f32>(textureDimensions(view_transmission_texture));
}

// The FaceGen offset at texture coordinate `uv` (CPU: fnv_actor::facegen::add_offset):
// the offset image stretched over the texture, flipped vertically (its first row is the
// texture's bottom row) and read bilinearly between texel centres, held at its edges. A
// coordinate outside 0..1 reads the offset where the repeated texture is read.
@if(FACEGEN_TINT) fn facegen_offset_at(ii: u32, uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(facegen_size(ii));
    let t = fract(uv);
    let p = clamp(vec2(t.x, 1.0 - t.y) * size - 0.5, vec2(0.0), size - 1.0);
    let p0 = vec2<i32>(floor(p));
    let p1 = min(p0 + 1, vec2<i32>(size) - 1);
    let f = p - floor(p);
    let top = mix(facegen_texel(ii, p0), facegen_texel(ii, vec2(p1.x, p0.y)), f.x);
    let bottom = mix(facegen_texel(ii, vec2(p0.x, p1.y)), facegen_texel(ii, p1), f.x);
    return mix(top, bottom, f.y);
}

// sRGB transfer functions (IEC 61966-2-1), as the GPU applies them to an sRGB texture.
@if(FACEGEN_TINT) fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

@if(FACEGEN_TINT) fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

// PIPBOY_SCREEN: the sRGB transfer functions again, for the Pip-Boy's screen
// (`pipboy_picture`), held at 0 below.
@if(PIPBOY_SCREEN) fn screen_display(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

@if(PIPBOY_SCREEN) fn screen_light(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(pow((x + 0.055) / 1.055, vec3(2.4)), x / 12.92, x <= vec3(0.04045));
}

// PIPBOY_SCREEN: a whole-number hash (PCG), for the screen's noise.
@if(PIPBOY_SCREEN) fn screen_hash(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// PIPBOY_SCREEN: a value in 0..1 for the view pixel `cell` on frame `frame`, the `k`th of
// two.
@if(PIPBOY_SCREEN) fn screen_noise(cell: vec2<u32>, frame: u32, k: u32) -> f32 {
    let h = screen_hash(cell.x ^ screen_hash(cell.y ^ screen_hash(frame * 2u + k)));
    return f32(h >> 8u) / 16777216.0;
}

// PIPBOY_SCREEN (NifSurface::pipboy_a, pipboy_b; nvf-play pipboy/transition.rs and
// pipboy/device_screen.rs): the menus' picture at `uv` (texture coordinates; `dx`, `dy` their
// change across one view pixel), in linear light. Rolled up by a.x of the canvas, wrapping
// inside it (a.w and b.z its share of the texture's height and width; a shudder is the same
// roll, so the rows it uncovers come in from the canvas's other edge [hypothesis: what the
// original shows there is not known, docs/spec-notes/pipboy.md §3]); softened by a 3 x 3
// tent of taps b.x view pixels apart; its display values scaled by 1 - a.y with a.z added; and
// triangular noise of reach b.y added to them, new on every frame, at the view pixel `pixel`.
// Every tap is read inside the canvas: wrapped up and down while it rolls, then held half a
// texel inside its edges, so the filter never reads the image beyond it (the undercoat, or the
// far side of the texture, which the sampler repeats).
@if(PIPBOY_SCREEN) fn pipboy_picture(instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, a: vec4<f32>, b: vec4<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let canvas = vec2(select(1.0, b.z, b.z > 0.0), select(1.0, a.w, a.w > 0.0));
    let half = 0.5 / vec2<f32>(max(base_color_size(instance_index), vec2(1u)));
    let rolling = a.x != 0.0;
    var at = uv;
    if rolling {
        at.y = fract(uv.y / canvas.y + a.x) * canvas.y;
    }
    var sum = vec3(0.0);
    for (var j = -1; j <= 1; j += 1) {
        for (var i = -1; i <= 1; i += 1) {
            let w = f32((2 - abs(i)) * (2 - abs(j)));
            var p = at + (f32(i) * dx + f32(j) * dy) * b.x;
            if rolling {
                p.y = fract(p.y / canvas.y) * canvas.y;
            }
            p = clamp(p, half, max(canvas - half, half));
            sum += w * base_color_texel_level(instance_index, p, 0.0).rgb;
        }
    }
    var d = screen_display(sum / 16.0) * (1.0 - a.y) + vec3(a.z);
    let cell = vec2<u32>(max(pixel, vec2(0.0)));
    let n = screen_noise(cell, globals.frame_count, 0u) + screen_noise(cell, globals.frame_count, 1u) - 1.0;
    d += vec3(n * b.y);
    return screen_light(clamp(d, vec3(0.0), vec3(1.0)));
}

// A texel `texel` (linear, as sampled) with the offset `offset` (colour units) added to
// its stored value and held to 0..255 (CPU mirror: nvforever facegen.rs tests, `tint_texel`).
@if(FACEGEN_TINT) fn facegen_tint(texel: vec3<f32>, offset: vec3<f32>) -> vec3<f32> {
    let stored = linear_to_srgb(saturate(texel)) * 255.0;
    return srgb_to_linear(clamp(stored + offset, vec3(0.0), vec3(255.0)) / 255.0);
}

// View-angle falloff of BSShaderNoLightingProperty (docs/spec-notes/nif.md §6): linear in
// the cosine from the start opacity at the start angle to the stop opacity at the stop
// angle, held beyond either end [hypothesis: linear and clamped].
fn falloff_opacity(cos_angle: f32, p: vec4<f32>) -> f32 {
    let t = clamp((cos_angle - p.y) / (p.x - p.y), 0.0, 1.0);
    return mix(p.w, p.z, t);
}

// The factor a multiply-blended shape puts on what lies behind it (blend factors ZERO and
// SRC_COLOR: result = destination × source colour), for the lit colour and the emissive
// light of the shape, both linear (CPU mirror: nif_material.rs `multiply_factor`). The
// game's shader output is taken as texture × (light + emissive) in display values, held
// to 0..1 when it is written [hypothesis], so the two parts are summed as display values
// (gamma 2.2) and the sum is limited before it goes back to linear.
fn multiply_factor(lit: vec3<f32>, emissive: vec3<f32>) -> vec3<f32> {
    let display = pow(max(lit, vec3(0.0)), vec3(1.0 / 2.2)) + pow(max(emissive, vec3(0.0)), vec3(1.0 / 2.2));
    return pow(saturate(display), vec3(2.2));
}

// Hot light sources (nif.md §6 "Emitted light on screen"). The original draws emitted
// light and clips each channel on screen, so a lamp's glass burns white-yellow with an
// orange edge; the renderer's tonemapper (Bevy's Tony McMapface, in the HDR view) rolls
// very bright orange off to cream. Where a shape emits light, the lit colour plus the
// emitted light is held to HOT_MAX per channel and passed through the inverse of the
// tonemapper's grey response (the same table as nvforever sky.wesl), so after the
// tonemapper it lands where clipping would put it. Lit surfaces without emitted light
// keep the tonemapper [hypothesis from the original's frames of Dead Money's lantern].
const HOT_MAX: f32 = 0.95;

// `lit` plus the emitted light `e` as a hot source: held per channel, mapped through
// the inverse response. Only light that goes past white is a hot source: blended in as
// the emitted light's brightest channel rises from 0.8 to 1.5, so faint effect shapes
// (window light rays, white × 1 under a warm emittance colour) and the dark parts of a
// glow map keep the tonemapper; the lantern glass (× 10) and neon (× 25) burn.
fn hot_light(lit: vec3<f32>, e: vec3<f32>) -> vec3<f32> {
    let hot_share = smoothstep(0.8, 1.5, max(e.r, max(e.g, e.b)));
    // No hot share (the brightest emitted channel at 0.8 or less, nearly every lit pixel):
    // the mix below gives `lit + e`, so the three walks of the inverse table are skipped
    // (#2868). No derivatives here, so the branch may differ between fragments.
    var out = lit + e;
    if hot_share > 0.0 {
        let d = min(lit + e, vec3(HOT_MAX));
        let hot = tony_inverse_each(d);
        out = mix(lit + e, hot, hot_share);
    }
    // HDR output (nvforever hdr.rs): the SDR picture up to white, and above white the light
    // the shape really emits (its emissive multiplier: lantern glass x 10, neon x 25), so
    // the HDR pass shows a neon tube brighter than a lantern. Clipped at 1 per channel, as
    // the SDR picture is, both give the same.
    @if(NVF_HDR) out = min(out, vec3(1.0)) + max(lit + e - vec3(1.0), vec3(0.0));
    return out;
}

// The linear light an additive shape (blend factors SRC_ALPHA or ONE, and ONE) of linear
// colour `colour` and alpha `a` adds over the opaque frame `behind` (linear; CPU mirror
// and the reasons: nif_material.rs `add_display`). The game adds colour × alpha to the
// frame's display values [hypothesis]: the sum is formed in display values (gamma 2.2),
// held to ADD_DISPLAY_MAX (2.0) or the frame's own value if brighter, and the difference
// to the frame returned as linear light.
// The sRGB transfer, display value to linear (as bevy::color's Srgba to LinearRgba;
// CPU mirror: nif_spawn.rs `unlit_vertex_colors`' conversion).
fn display_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3(0.0)) + 0.055) / 1.055, vec3(2.4));
    return select(hi, lo, c <= vec3(0.04045));
}

// The light an additive shape adds once fogged (CPU mirror: nif_material.rs
// `fogged_addition`): its colour through the fog less black through the same fog.
fn fogged_addition(fogged: vec3<f32>, fogged_black: vec3<f32>) -> vec3<f32> {
    return max(fogged - fogged_black, vec3(0.0));
}

// [design, #6248] Which channels are numbers: not NaN or ±infinity (every exponent bit set).
// Told by the bits, which no driver's fast floating-point rules take away (a `v != v` test
// may be folded to false).
fn finite3(v: vec3<f32>) -> vec3<bool> {
    return (bitcast<vec3<u32>>(v) & vec3(0x7f800000u)) != vec3(0x7f800000u);
}

// Values that are no numbers add nothing (nif_material.rs `add_display`, #6248): a channel of
// the frame behind that is not finite gets nothing, a colour channel or an alpha that is not
// finite counts as 0. Finite inputs give what they gave before.
fn add_display(colour: vec3<f32>, a: f32, behind: vec3<f32>) -> vec3<f32> {
    let finite = finite3(behind);
    let b = max(select(vec3(0.0), behind, finite), vec3(0.0));
    let c = select(vec3(0.0), colour, finite3(colour));
    let alpha = select(0.0, a, finite3(vec3(a)).x);
    let shown = pow(b, vec3(1.0 / 2.2));
    let added = pow(max(c, vec3(0.0)), vec3(1.0 / 2.2)) * saturate(alpha);
    let sum = min(shown + added, max(shown, vec3(2.0)));
    return select(vec3(0.0), max(pow(sum, vec3(2.2)) - b, vec3(0.0)), finite);
}

// The factor on the colour of an unlit alpha-blended shape of alpha `a` (CPU mirror and
// the reasons: nif_material.rs `blend_colour_scale`). Bevy's blend is colour × alpha +
// behind × (1 − alpha) in linear light; the game's is the same sum in display values
// [hypothesis], where light smoke over a dark room adds far less. Scaled by √alpha, the
// colour term becomes colour × alpha^1.5, as for additive shapes; the share of what lies
// behind is kept (nif_material.rs BLEND_ALPHA_POWER).
fn blend_colour_scale(a: f32) -> f32 {
    return sqrt(saturate(a));
}

// [design, #6502] Whether a blended fragment of base colour `c` (texture × vertex colour ×
// material colour, its alpha after the falloff and the soft fade) leaves the frame exactly as
// it is, so NVF_BLENDED drops it before the lighting (nif_material.rs "Blended fragments
// that draw nothing"). `flags` the material's, `falloff` and `add_whole` as the additive
// block below reads them, `holes_band` the holes edge band (1 in it).
// - Alpha blend (Bevy's ALPHA_BLENDING: colour × alpha + frame × (1 − alpha)) and multiply
//   (Dst / OneMinusSrcAlpha: frame × colour + frame × (1 − alpha), with the colour
//   premultiplied below as `factor` × alpha): alpha exactly 0, nothing else. The output
//   alpha is the base alpha in both (the lighting keeps it; the holes band changes only the
//   colour), and its channel blends to the frame's as well. Not "below 0.001": a hot colour
//   (neon × 25) at alpha 0.001 still adds 0.025 of linear light to an HDR frame. Exactly 0
//   rather than 0 or below, as a float target does not clamp a negative alpha.
// - Additive (premultiplied, colour ONE: frame + the added colour, whose alpha is 0): the
//   alpha it adds by (`add_a` below) at or below 0, which add_display and the linear add
//   hold to 0 (0 × the colour); or an unlit shape, outside the holes band, whose colour is
//   exactly black: its emitted light is that colour × the emissive colour, so its colour
//   stays black to the fog, where black less fogged black is 0. Not "below 0.0001": the
//   display-value sum turns a linear 0.0001 into 0.015 of display value, some 4 levels over
//   a mid-grey frame. A lit shape is not tested on its colour here (a black surface still
//   takes highlights and reflections): the check after the lighting catches it.
// - Premultiplied (a window pane): never; its colour is added whatever its alpha.
@if(NVF_BLENDED && !PREPASS_PIPELINE) fn blended_draws_nothing(flags: u32, c: vec4<f32>, falloff: f32, add_whole: f32, holes_band: f32) -> bool {
    let mode = flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND || mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MULTIPLY {
        return c.a == 0.0;
    }
    if mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        let unlit_black = (flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u && holes_band <= 0.0 && all(c.rgb == vec3(0.0));
        return select(c.a, falloff, add_whole > 0.5) <= 0.0 || unlit_black;
    }
    return false;
}



// The image space's Emissive Mult over the worldspace base image space's (nvforever
// fog.rs and sky.rs `emissive_scale`), which the view's game fog carries in `bi.y`; 1
// with any other fog, and in a view without fog (the scope's picture, which has no `fog`
// binding).
@if(!PREPASS_PIPELINE) fn view_emissive_scale() -> f32 {
    @if(!PREPASS_PIPELINE && DISTANCE_FOG) return select(1.0, fog.bi.y, fog.mode == FOG_MODE_ATMOSPHERIC && fog.bi.y > 0.0);
    @if(!PREPASS_PIPELINE && !DISTANCE_FOG) return 1.0;
}

// Soft intersections (nif_material.rs module notes): the share of the shape kept at this
// fragment, falling from 1 at `distance` in front of the opaque surface behind it (the
// depth prepass) to 0 on it. Not faded where the shape lies along that surface (the two
// facings, from screen derivatives, within about 25 degrees), nor in front of the sky,
// nor without a prepass. Called in uniform control flow (screen derivatives). Compiled only
// into the main pass of shapes with a soft distance (NVF_SOFT_FADE); 1 for every other shape,
// as the select below gives for a distance of 0, without the prepass read (#2868).
// The near-camera fade of soft shapes (game units from the eye): gone within the first,
// whole from the second [design, #5500: short enough that a first-person muzzle flash,
// some 40 to 60 units out, keeps all of itself].
const NEAR_FADE_GONE: f32 = 8.0;
const NEAR_FADE_FULL: f32 = 32.0;
// nif_material.rs SOFT_DISTANCE, SOFT_SIZE_SHARE, SOFT_SCALE_SAME, SOFT_SCALE_UNIFORM.
const SOFT_DISTANCE: f32 = 160.0;
const SOFT_SIZE_SHARE: f32 = 0.25;
const SOFT_SCALE_SAME: f32 = 0.001;
const SOFT_SCALE_UNIFORM: f32 = 0.01;

// The fade distance of the soft shape drawn as instance `ii` (nif_material.rs
// `placed_soft_distance`, #8385): `soft.x` at the size its model gives it; with its largest
// side (`soft.y`) and its model's own scale of it (`soft.z`) known, a quarter of that side
// times the drawn scale over the model's scale, held to 1..SOFT_DISTANCE. Within
// SOFT_SCALE_SAME of the model's scale (a reference placed at scale 1), or drawn with
// axes that differ by more than SOFT_SCALE_UNIFORM (a stretched beam) or a volume short of
// the longest axis cubed (a sheared one), `soft.x` as it is.
@if(!PREPASS_PIPELINE && NVF_SOFT_FADE) fn placed_soft_distance(soft: vec4<f32>, ii: u32) -> f32 {
    let m = get_world_from_local(ii);
    let axes = vec3(length(m[0].xyz), length(m[1].xyz), length(m[2].xyz));
    let scale = max(axes.x, max(axes.y, axes.z));
    let volume = abs(determinant(mat3x3(m[0].xyz, m[1].xyz, m[2].xyz)));
    let uniform = min(axes.x, min(axes.y, axes.z)) >= scale * (1.0 - SOFT_SCALE_UNIFORM) && volume >= scale * scale * scale * (1.0 - 3.0 * SOFT_SCALE_UNIFORM);
    let ratio = scale / max(soft.z, 1e-6);
    let placed = clamp(soft.y * ratio * SOFT_SIZE_SHARE, 1.0, SOFT_DISTANCE);
    return select(soft.x, placed, soft.x > 0.0 && soft.y > 0.0 && soft.z > 0.0 && uniform && abs(ratio - 1.0) > SOFT_SCALE_SAME);
}

@if(!PREPASS_PIPELINE) fn soft_fade(frag_coord: vec4<f32>, world_pos: vec3<f32>, soft: vec4<f32>, ii: u32) -> f32 {
    // The distance as drawn (`placed_soft_distance`).
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE) let distance = placed_soft_distance(soft, ii);
    // A first-person shape's depth as it was before it was squeezed, so the fade is
    // measured against where it is (nif_material.rs "First-person depth").
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let depth = first_person_depth::unsqueeze(prepass_utils::prepass_depth(frag_coord, 0u));
    // The two facings are of camera-relative positions (#8261's siblings): the surface behind
    // rebuilt at the prepass depth and the shape's own at its frag coord, both through the
    // view's own inverse projection; an absolute f32 position steps 0.0078 units at x ~
    // 70,000, so its per-pixel differences close up came out in blocks. A shader with the
    // ray-traced lighting compiled in keeps the absolute positions (no rebuild there, #8437;
    // nif_fragment's `camera_p`).
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME) let scene = parallax_camera_relative_position(vec4(frag_coord.xy, max(depth, 1e-7), 1.0));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME) let own = parallax_camera_relative_position(frag_coord);
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)) let scene = position_ndc_to_world(frag_coord_to_ndc(vec4(frag_coord.xy, max(depth, 1e-7), 1.0)));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let scene_n = cross(dpdx(scene), dpdy(scene));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME) let own_n = cross(dpdx(own), dpdy(own));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)) let own_n = cross(dpdx(world_pos), dpdy(world_pos));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let lengths = length(scene_n) * length(own_n);
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let along = select(0.0, abs(dot(scene_n, own_n)) / lengths, lengths > 1e-12);
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let gap = depth_ndc_to_view_z(frag_coord.z) - depth_ndc_to_view_z(max(depth, 1e-7));
    // Near the eye too (#5500): a beam the camera runs through fades out before the near
    // plane cuts it, gone within NEAR_FADE_GONE and whole from NEAR_FADE_FULL.
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE) let near = smoothstep(NEAR_FADE_GONE, NEAR_FADE_FULL, length(world_pos - view.world_position));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) let fade = mix(saturate(gap / max(distance, 1e-3)), 1.0, smoothstep(0.85, 0.95, along));
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS) return select(select(fade * near, near, depth <= 0.0), 1.0, distance <= 0.0);
    @if(!PREPASS_PIPELINE && NVF_SOFT_FADE && !DEPTH_PREPASS) return select(near, 1.0, distance <= 0.0);
    // A shape without a soft distance (NifSurfaceKey::soft, #2868): the fade above is 1.
    @if(!PREPASS_PIPELINE && !NVF_SOFT_FADE) return 1.0;
}

// How far past the plane through the eye, square to the sun, a past-body shadow lookup
// starts (game units): the unseen body's half-width and the top of its head
// [engineering choice; nvforever player_body.rs "The shadow"].
const BODY_CLEARANCE: f32 = 24.0;

// The sun's shadow on a fragment from what lies beyond the player's unseen body: the
// sun's own shadow map, read where the fragment is but with the depth of a point moved
// toward the sun past the plane through the eye and BODY_CLEARANCE more. Casters between
// the fragment and that point, the body standing round the eye among them, do not count.
// A point past the cascade's near plane takes a depth just short of it, so casters
// squashed onto that plane still shade (nvforever sky.rs `reach_toward_sun` puts the
// plane well behind the body). One cascade, the one the fragment's depth picks, without
// Bevy's blend into the next (the arms lie in the first) and without the PCSS path
// (NVForever sets no soft shadows).
@if(!PREPASS_PIPELINE && SHADE_LIGHT) fn shadow_past_body(sun: u32, in: PbrInput, view_z: f32) -> f32 {
    let light = &lights.directional_lights[sun];
    let cascade_index = get_cascade_index(sun, view_z);
    if cascade_index >= (*light).num_cascades {
        return 1.0;
    }
    let cascade = &(*light).cascades[cascade_index];
    let to_sun = (*light).direction_to_light.xyz;
    // As in Bevy's sample_directional_cascade.
    let normal_offset = (*light).shadow_normal_bias * (*cascade).texel_size * in.world_normal;
    let at = in.world_position.xyz + normal_offset + (*light).shadow_depth_bias * to_sun;
    // Orthographic: clip space is NDC.
    let ndc = ((*cascade).clip_from_world * vec4(at, 1.0)).xyz;
    if any(ndc.xy < vec2(-1.0)) || any(ndc.xy > vec2(1.0)) || ndc.z < 0.0 {
        return 1.0;
    }
    let past = max(dot(view.world_position - at, to_sun), 0.0) + BODY_CLEARANCE;
    let depth = min(((*cascade).clip_from_world * vec4(at + to_sun * past, 1.0)).z, 0.99999);
    let uv = ndc.xy * vec2(0.5, -0.5) + vec2(0.5);
    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    return sample_shadow_map(uv, depth, array_index, in.frag_coord.xy, (*cascade).texel_size, false);
}

// Prepare `PbrInput` for a fragment whose sun shadows are the darker of the shade light's
// shadow map and the sun's own shadow map beyond the unseen body (nif_material.rs,
// "Shade light"). Of the directional lights with shadows, the brightest is the sun and
// the next is the auxiliary shade light (`ArmsShade`), which carries a tiny share of the
// sun's strength only so Bevy keeps its shadow map active.
//
// Vendored `bevy_pbr::render::pbr_functions::apply_pbr_lighting` reads `nvf_shade_shadow`,
// `nvf_shade_sun`, and `nvf_shade_aux` under `@if(SHADE_LIGHT)`, substituting `wanted`
// directly as the sun's cascade shadow (before `NVF_SUN_VISIBILITY` applies cloud/terrain
// transmittance `V(wanted)`) and zeroing the auxiliary shade light (`shadow = 0.0`).
// Doing this in one lighting pass avoids the earlier two-pass linear extrapolation
// (`lit_d - (lit_d - shadowed_d) * k`, with `k >= 1/share = 1024`), which broke whenever
// `GAME_CLIP` (nvforever lights/display_shader.rs) clamped bright sunlit channels to 1.0
// independently—leaving clipped channels blown out white while multiplying unclipped
// channels into neon red/orange/yellow blotches on bright first-person sleeves and hands.
@if(!PREPASS_PIPELINE && SHADE_LIGHT) fn apply_shade_light(in: PbrInput) -> PbrInput {
    if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) == 0u {
        return in;
    }
    let none = lights.n_directional_lights;
    var sun = none;
    var sun_amount = 0.0;
    var shade_light = none;
    var shade_amount = 0.0;
    for (var i = 0u; i < none; i += 1u) {
        if (lights.directional_lights[i].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
            continue;
        }
        let colour = lights.directional_lights[i].color.rgb;
        let amount = max(colour.r, max(colour.g, colour.b));
        if sun == none || amount > sun_amount {
            shade_light = sun;
            shade_amount = sun_amount;
            sun = i;
            sun_amount = amount;
        } else if shade_light == none || amount > shade_amount {
            shade_light = i;
            shade_amount = amount;
        }
    }
    if shade_light == none || shade_amount <= 0.0 {
        return in;
    }
    var out = in;
    out.nvf_shade_sun = sun;
    out.nvf_shade_aux = shade_light;
    if dot(in.N, lights.directional_lights[sun].direction_to_light) <= 0.0 {
        out.nvf_shade_shadow = 0.0;
        return out;
    }
    // As in apply_pbr_lighting.
    let view_z = dot(vec4(
        view.view_from_world[0].z,
        view.view_from_world[1].z,
        view.view_from_world[2].z,
        view.view_from_world[3].z
    ), in.world_position);
    let shade = fetch_directional_shadow(shade_light, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
    out.nvf_shade_shadow = min(shade, shadow_past_body(sun, in, view_z));
    return out;
}

@if(FIRST_PERSON_DEPTH) struct FirstPersonOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
    // The surface buffer's targets (#6151, Phase G1/G2, bevy_pbr forward_io.wesl's members):
    // first-person arms and weapon write MARK_NONE (masking SSR) plus FLAG_VALID |
    // FLAG_FIRST_PERSON, world normal, roughness, albedo, and metallic from nif_fragment.
    @if(NVF_SURFACE_BUFFER)
    @location(1) nvf_surface_0: vec4<f32>,
    @if(NVF_SURFACE_BUFFER)
    @location(2) nvf_surface_1: vec4<f32>,
    @if(NVF_SURFACE_BUFFER)
    @location(3) nvf_surface_2: vec4<f32>,
}

// NVF_SKIN_SSS: strand noise for the hairline's shade (nvforever sss_screen.wesl `hairline`):
// streaks running along the texture's v, which on a head runs up and down the forehead and
// temples, the way the hair grows out of the hairline [hypothesis: the head texture's
// layout, not measured], about SKIN_STRAND_U across and SKIN_STRAND_V long in texture units
// [engineering choice: about 1.5 mm by 10 mm on an adult head]. Two octaves of value noise,
// its contrast raised; in texture space, so it stays on the skin as the head moves.
const SKIN_STRAND_U: f32 = 400.0;
const SKIN_STRAND_V: f32 = 60.0;

@if((NVF_SKIN_SSS || NVF_OUTFIT) && !PREPASS_PIPELINE) fn skin_strand_hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 1597334677u) ^ (bitcast<u32>(c.y) * 3812015801u);
    h = h * 0x27d4eb2du;
    h = h ^ (h >> 15u);
    return f32(h) * (1.0 / 4294967295.0);
}

@if((NVF_SKIN_SSS || NVF_OUTFIT) && !PREPASS_PIPELINE) fn skin_value_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = skin_strand_hash(i);
    let b = skin_strand_hash(i + vec2(1, 0));
    let c = skin_strand_hash(i + vec2(0, 1));
    let d = skin_strand_hash(i + vec2(1, 1));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

@if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) fn micro_uv_bump(
    uv: vec2<f32>,
    freq: f32,
    dp_dx: vec3<f32>,
    dp_dy: vec3<f32>,
    duv_dx: vec2<f32>,
    duv_dy: vec2<f32>,
    n: vec3<f32>,
) -> vec4<f32> {
    let p = uv * freq;
    let c = skin_value_noise(p);
    let gx = skin_value_noise(p + vec2(0.25, 0.0)) - c;
    let gy = skin_value_noise(p + vec2(0.0, 0.25)) - c;
    let dp2perp = cross(dp_dy, n);
    let dp1perp = cross(n, dp_dx);
    let det = dot(dp_dx, dp2perp);
    if abs(det) < 1e-12 {
        return vec4(0.0, 0.0, 0.0, c);
    }
    let grad_u = (dp2perp * duv_dx.x + dp1perp * duv_dy.x) / det;
    let grad_v = (dp2perp * duv_dx.y + dp1perp * duv_dy.y) / det;
    return vec4(-(grad_u * gx + grad_v * gy) * 4.0, c);
}

@if(NVF_SKIN_SSS && !PREPASS_PIPELINE) fn skin_strand_noise(uv: vec2<f32>) -> f32 {
    let p = uv * vec2(SKIN_STRAND_U, SKIN_STRAND_V);
    let n = 0.65 * skin_value_noise(p) + 0.35 * skin_value_noise(p * vec2(2.3, 1.7) + vec2(17.0, 31.0));
    return smoothstep(0.3, 0.7, n);
}

// NVF_EYE (an eye shape under NVF_SSS, nif_material.rs `NifSurface::eye`): the iris lies
// below a clear cornea (nif_spawn.rs gives the eye a clear coat for it), so it is seen
// through the cornea's refraction, shifting against the white as the view moves, and it
// ends in a dark limbal ring. The game's eye mesh maps its texture along the gaze: its
// foremost vertex has UV (0.51, 0.46), and the iris of the eye textures is a disc of
// radius about 0.19 round (0.50, 0.44) [observed: meshes\characters\head\eyelefthuman.nif
// (49 vertices, facing +Y), textures\characters\eyes\eyeblue.dds and eyedarkbrown.dds,
// 128 x 128]. A texture with its iris elsewhere is only shifted and ringed where these
// say, at worst a faint ring on the white.
const EYE_IRIS_CENTRE: vec2<f32> = vec2(0.50, 0.44);
const EYE_IRIS_RADIUS: f32 = 0.19;
// The iris's depth below the cornea at its centre, game units: about 2.5 mm, the human
// anterior chamber [hypothesis; 14.3 mm per unit, skin_curvature.rs], going to 0 at its
// edge as the cornea meets the white.
const EYE_IRIS_DEPTH: f32 = 0.17;
// Air to cornea (IOR 1.376 [hypothesis: the common textbook figure]).
const EYE_CORNEA_ETA: f32 = 0.7267;
// How much of the iris's colour the limbal ring takes at its darkest, and its half-width
// in iris radii [engineering choice].
const EYE_LIMBUS_DARKEN: f32 = 0.35;
const EYE_LIMBUS_WIDTH: f32 = 0.12;
// The eye's own frame: every human eye mesh looks along its +Y with +Z up, at the shape's
// identity transform, and maps its texture straight along that gaze, v growing downward
// and the corner by the nose at low u in both eyes (the right eye mirrors the left)
// [observed: meshes\characters\head\eyelefthuman.nif, eyerighthuman.nif,
// eyelefthumanfemale.nif, eyerighthumanfemale.nif: foremost vertex at UV (0.51, 0.46),
// topmost at v 0.19, lowest at v 0.88]. An eye is a rigid shape under the head bone
// (actor.rs), so its world-from-local turns these axes with the head.
//
// Sky reflection through the socket (eye_sky_share). Bevy's sky reflection has no
// occlusion of its own, so the cornea's clear coat mirrored the whole open sky over the
// eye and turned it milky grey (owner's screenshot, 2026-11-23). The brow, lids and nose
// hide most of the sky from an eye; it sees out through the opening in front. A
// reflection pointing out of that opening (forward, up to about 20° above the gaze) keeps
// EYE_SKY_OPEN of the sky, which gives the eye its catchlight of the bright sky or a
// window; one pointing up into the brow or off to the sides keeps EYE_SKY_CLOSED
// [engineering choice]. Highlights of the sun and lamps are direct light and keep their
// full strength.
// 0.16 (was 0.3; tightened with grazing NdotV taper so the sclera edges do not flare
// silver from the horizon cubemap): the open sky over the cornea laid a milky veil on the
// pupil, and the upper lid's overhang cuts reflections from about 0.10-0.30 above the gaze.
const EYE_SKY_OPEN: f32 = 0.16;
const EYE_SKY_CLOSED: f32 = 0.03;
// The sky's diffuse light that reaches an eye set back under the brow, beside the nose and
// between the lids: about 35-50% of the hemisphere [hypothesis: skin research notes
// 2026-11-26 §1.6]. On its diffuse occlusion; the socket shading (below) darkens its
// colour on top, sun and lamps alike.
const EYE_SKY_DIFFUSE: f32 = 0.48;
// Lid and socket shading (eye_socket_occlusion): the upper lid overhangs the top of the
// eye and the corners sit deep in the socket, which shadow maps are far too coarse to
// show; the eye texture paints some of it in, the lighting none [engineering choice]. In
// texture space: darkest at EYE_LID_V (the upper lid's line, the painted dark band's lower
// edge in the textures above) and gone by EYE_LID_CLEAR_V; the corners from EYE_CORNER_U
// to EYE_CORNER_DEEP_U away from the iris's centre line.
const EYE_LID_V: f32 = 0.28;
const EYE_LID_CLEAR_V: f32 = 0.54;
const EYE_LID_DARKEN: f32 = 0.48;
// The lower lid's margin: from EYE_LOWER_LID_V down to the mesh's lowest v (0.88, above),
// darkened by up to EYE_LOWER_LID_DARKEN [hypothesis: skin research notes 2026-11-26 §1.6].
const EYE_LOWER_LID_V: f32 = 0.62;
const EYE_LOWER_LID_DARKEN: f32 = 0.32;
const EYE_CORNER_U: f32 = 0.20;
const EYE_CORNER_DEEP_U: f32 = 0.36;
const EYE_CORNER_DARKEN: f32 = 0.30;

// The share of the sky the cornea at world normal `n` reflects toward the viewer `v`, for
// the eye whose mesh is instance `ii`.
@if(NVF_EYE && !PREPASS_PIPELINE) fn eye_sky_share(ii: u32, n: vec3<f32>, v: vec3<f32>) -> f32 {
    let m = get_world_from_local(ii);
    let gaze = normalize((m * vec4(0.0, 1.0, 0.0, 0.0)).xyz);
    let up = normalize((m * vec4(0.0, 0.0, 1.0, 0.0)).xyz);
    let mirrored = reflect(-v, n);
    let facing = smoothstep(0.15, 0.72, max(dot(n, v), 0.0));
    let open = smoothstep(0.25, 0.70, dot(mirrored, gaze)) * (1.0 - smoothstep(0.10, 0.30, dot(mirrored, up))) * facing;
    return mix(EYE_SKY_CLOSED, EYE_SKY_OPEN, open);
}

// Concave iris bowl normal (Jimenez et al. 2012): reflects the radial component across the
// eye's gaze so refracted light illuminates the side of the iris opposite the key light,
// while `clearcoat_N` keeps the smooth convex cornea normal for crisp catchlights.
@if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) fn eye_iris_normal(ii: u32, uv: vec2<f32>, wn: vec3<f32>) -> vec3<f32> {
    let r = distance(uv, EYE_IRIS_CENTRE) / EYE_IRIS_RADIUS;
    let iris_mask = 1.0 - smoothstep(0.85, 1.05, r);
    let m = get_world_from_local(ii);
    let gaze = normalize((m * vec4(0.0, 1.0, 0.0, 0.0)).xyz);
    let n_gaze = dot(wn, gaze);
    let radial = wn - gaze * n_gaze;
    let concave = normalize(gaze * max(n_gaze, 0.35) - radial * 1.15);
    return normalize(mix(wn, concave, iris_mask));
}

// How much light the lids and socket leave the eye at texture coordinates `uv`.
@if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) fn eye_socket_occlusion(uv: vec2<f32>) -> f32 {
    let lid = 1.0 - smoothstep(EYE_LID_V, EYE_LID_CLEAR_V, uv.y);
    let lower = smoothstep(EYE_LOWER_LID_V, 0.88, uv.y);
    let corner = smoothstep(EYE_CORNER_U, EYE_CORNER_DEEP_U, abs(uv.x - EYE_IRIS_CENTRE.x));
    return max(1.0 - EYE_LID_DARKEN * lid - EYE_LOWER_LID_DARKEN * lower - EYE_CORNER_DARKEN * corner, 0.35);
}

// The texture-coordinate shift that shows the iris point seen through the cornea at `uv`:
// the view ray refracted at the surface (normal `n`, toward the viewer `v`) and followed
// down to the iris, carried into texture space by the gradients of u and v along the
// surface (the cotangent frame of the position and coordinate derivatives, Schüler 2013,
// "Followup: Normal Mapping Without Precomputed Tangents"). 0 outside the iris.
@if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) fn eye_iris_shift(uv: vec2<f32>, dp_dx: vec3<f32>, dp_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>, n: vec3<f32>, v: vec3<f32>) -> vec2<f32> {
    let r = distance(uv, EYE_IRIS_CENTRE) / EYE_IRIS_RADIUS;
    let dp2perp = cross(dp_dy, n);
    let dp1perp = cross(n, dp_dx);
    let det = dot(dp_dx, dp2perp);
    if r >= 1.0 || abs(det) < 1e-12 {
        return vec2(0.0);
    }
    let grad_u = (dp2perp * duv_dx.x + dp1perp * duv_dy.x) / det;
    let grad_v = (dp2perp * duv_dx.y + dp1perp * duv_dy.y) / det;
    let t = refract(-v, n, EYE_CORNEA_ETA);
    let down = max(-dot(t, n), 0.25);
    let along = (t + n * down) * (EYE_IRIS_DEPTH * (1.0 - r * r) / down);
    return vec2(dot(grad_u, along), dot(grad_v, along));
}

// The limbal ring's darkening at `uv`: 1 away from the iris's edge.
// The strand direction of a hair-shader shape, in world space, root to tip, unit length
// (0 where there is none). The hair textures paint their strands along curves that turn
// across the texture, so no texture axis is the strand: over the 67 HAIR models the texture
// V axis follows the painted strands no better than a line straight down the head, both
// |cos| 0.74 on average against 0.64 for a random line [observed: structure tensor of the
// diffuse luma against each NoHat shape's UVs, 2026-11-23]. It is read here from the strokes
// themselves: the structure tensor of the colour's luma over 4 x 4 texels at the mip about
// 128 texels across, the strands' broad flow rather than single strokes (at 256 the
// direction turned from stroke to stroke and the glint broke into flecks, owner's frames
// 2026-11-24); the strand runs along the least change. Where the strokes give no
// direction (flat texels), the line down the head; the sign is always down the head, so
// the highlights' shift (sss.wesl) goes towards the root [engineering choice].
@if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) fn hair_strand(ii: u32, uv: vec2<f32>, dp_dx: vec3<f32>, dp_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>, n: vec3<f32>) -> vec3<f32> {
    let size = vec2<f32>(base_color_size(ii));
    let level = max(log2(max(size.x, size.y) / 128.0), 0.0);
    let step = exp2(level) / max(size, vec2(1.0));
    var l: array<f32, 16>;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let c = base_color_texel_level(ii, uv + (vec2(f32(i), f32(j)) - 1.5) * step, level);
            l[j * 4 + i] = dot(c.rgb, vec3(0.2126, 0.7152, 0.0722));
        }
    }
    var jxx = 0.0;
    var jyy = 0.0;
    var jxy = 0.0;
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            let a = l[j * 4 + i];
            let b = l[j * 4 + i + 1];
            let c = l[(j + 1) * 4 + i];
            let d = l[(j + 1) * 4 + i + 1];
            let gx = 0.5 * (b + d - a - c);
            let gy = 0.5 * (c + d - a - b);
            jxx += gx * gx;
            jyy += gy * gy;
            jxy += gx * gy;
        }
    }
    let spread = sqrt((jxx - jyy) * (jxx - jyy) + 4.0 * jxy * jxy);
    let coherence = select(0.0, spread / (jxx + jyy), jxx + jyy > 1e-7);
    // The least change: the gradient's direction turned a quarter, in texels, then in uv.
    let ang = 0.5 * atan2(2.0 * jxy, jxx - jyy) + 1.5707963;
    let s_uv = vec2(cos(ang), sin(ang)) * step;
    // The surface's change per unit u and v, from the view pixel's.
    let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
    let dp_du = (dp_dx * duv_dy.y - dp_dy * duv_dx.y) / det;
    let dp_dv = (dp_dy * duv_dx.x - dp_dx * duv_dy.x) / det;
    var t = dp_du * s_uv.x + dp_dv * s_uv.y;
    t -= n * dot(t, n);
    // Down the head (Bevy's -Y), on the surface.
    var down = vec3(0.0, -1.0, 0.0) - n * -n.y;
    let down_len = length(down);
    down = select(vec3(0.0), down / max(down_len, 1e-6), down_len > 0.05);
    let t_len = length(t);
    if abs(det) < 1e-12 || t_len < 1e-9 || !(t_len < 1e30) {
        return down;
    }
    t = t / t_len;
    t = select(t, -t, dot(t, down) < 0.0);
    let w = smoothstep(0.15, 0.5, coherence);
    let mixed = mix(down, t, w);
    let m_len = length(mixed);
    return select(t, mixed / m_len, m_len > 1e-4);
}

// Phase M2: tangent-space procedural micro-grain for un-authored world/weapon surfaces
// (wood grain, masonry grit, brushed metal scratches), faded out cleanly by UV footprint
// without needing camera-relative position derivatives (`camera_relative_derivatives.rs`).
@if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) fn world_grain_hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 1597334677u) ^ (bitcast<u32>(c.y) * 3812015801u);
    h = h * 0x27d4eb2du;
    h = h ^ (h >> 15u);
    return f32(h) * (1.0 / 4294967295.0);
}

@if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) fn world_grain_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = world_grain_hash(i);
    let b = world_grain_hash(i + vec2<i32>(1, 0));
    let c = world_grain_hash(i + vec2<i32>(0, 1));
    let d = world_grain_hash(i + vec2<i32>(1, 1));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

@if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && VERTEX_TANGENTS && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) fn world_micro_grain(
    uv: vec2<f32>,
    freq: vec2<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    n: vec3<f32>,
) -> vec4<f32> {
    let t_len2 = dot(t, t);
    let b_len2 = dot(b, b);
    if !(t_len2 > 1e-6 && t_len2 < 1e20 && b_len2 > 1e-6 && b_len2 < 1e20) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.5);
    }
    let tn = t * inverseSqrt(t_len2);
    let bn = b * inverseSqrt(b_len2);
    let p = uv * freq;
    let c = world_grain_noise(p);
    let gx = world_grain_noise(p + vec2<f32>(0.25, 0.0)) - c;
    let gy = world_grain_noise(p + vec2<f32>(0.0, 0.25)) - c;
    var bump = -(tn * gx + bn * gy) * 2.5;
    bump -= n * dot(bump, n);
    return vec4<f32>(bump, c);
}

@if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) fn eye_limbus(uv: vec2<f32>) -> f32 {
    let r = distance(uv, EYE_IRIS_CENTRE) / EYE_IRIS_RADIUS;
    let x = (r - 1.0) / EYE_LIMBUS_WIDTH;
    return 1.0 - EYE_LIMBUS_DARKEN * exp(-x * x);
}

// A first-person shape (nif_material.rs "First-person depth"): its colour, at its depth
// squeezed in front of the world.
@if(FIRST_PERSON_DEPTH) @fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FirstPersonOutput {
    let out = nif_fragment(in, is_front);
    @if(!NVF_SURFACE_BUFFER) return FirstPersonOutput(out.color, first_person_depth::squeeze(in.position.z));
    @if(NVF_SURFACE_BUFFER) return FirstPersonOutput(out.color, first_person_depth::squeeze(in.position.z), out.nvf_surface_0, out.nvf_surface_1, out.nvf_surface_2);
}
@if(!FIRST_PERSON_DEPTH) @fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    return nif_fragment(in, is_front);
}

fn nif_fragment(
    in: VertexOutput,
    is_front: bool,
) -> FragmentOutput {
    // The standard material keeps its displaced UV private. Use its transformed
    // input footprint without a second parallax march.
    @if((NVF_PBR_VIEW_HEIGHT || NVF_SURFACE_WEATHER) && !PREPASS_PIPELINE && VERTEX_UVS_A) let map_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
    @if((NVF_PBR_VIEW_HEIGHT || NVF_SURFACE_WEATHER) && !PREPASS_PIPELINE && VERTEX_UVS_A) let map_dx = dpdx(map_uv) * exp2(view.mip_bias);
    @if((NVF_PBR_VIEW_HEIGHT || NVF_SURFACE_WEATHER) && !PREPASS_PIPELINE && VERTEX_UVS_A) let map_dy = dpdy(map_uv) * exp2(view.mip_bias);
    // [design, #8261's siblings] The fragment's position relative to the camera, on world
    // axes (bevy_pbr pbr_fragment.wesl `parallax_camera_relative_position`: the frag coord
    // and depth through the view's own inverse projection), for every screen derivative of
    // the position below, the anti-tiled landscape's coordinate change included (soft_fade
    // rebuilds its own two, where its derivatives are taken). The absolute f32 `in.world_position` steps 0.0078 units at x ~
    // 70,000, against a few hundredths of a unit per pixel close up, so its per-pixel
    // differences came out in blocks of a pixel or two; the camera's position cancels in a
    // difference, so the derivatives mean what they did. Taken first, before any discard,
    // and only in the variants that take such a derivative.
    // Not in a shader with the ray-traced lighting compiled in (NVF_RT_SHADOWS, NVF_RTGI_VOLUME;
    // #8437, as pbr_fragment.wesl's `parallax_p`): [observed] a Radeon 780M under AMD's own
    // Vulkan driver lost the device with the rebuild beside the ray queries, and the rebuild
    // does not go into these shaders without a run on that driver. There `camera_p` is the
    // absolute position, so with the ray-traced rows on these sites keep the old precision.
    @if((TERRAIN_ANTI_TILING || (!PREPASS_PIPELINE && (MESH_TERRAIN_BLEND || (NVF_SKIN_SSS && !VERTEX_UVS_B) || ((NVF_SKIN_SSS || NVF_EYE || NVF_HAIR || NVF_OUTFIT) && VERTEX_UVS_A)))) && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME) let camera_p = parallax_camera_relative_position(in.position);
    @if((TERRAIN_ANTI_TILING || (!PREPASS_PIPELINE && (MESH_TERRAIN_BLEND || (NVF_SKIN_SSS && !VERTEX_UVS_B) || ((NVF_SKIN_SSS || NVF_EYE || NVF_HAIR || NVF_OUTFIT) && VERTEX_UVS_A)))) && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)) let camera_p = in.world_position.xyz;
    // [design] Mesh terrain blend: the derivatives of the fragment's position (camera-relative,
    // above: the same world-axis change per pixel as the world position's), for
    // the face's geometric normal (the steepness fade, nif_surface_bindings.wesl
    // `mesh_terrain_face_up`), and of its game xy (Bevy (x, -z), the same differences
    // picked out) for the landscape layers' explicit-gradient reads, the colour level and
    // the local height reference (`mesh_terrain_detail`). Taken first, in uniform control
    // flow while every fragment of the quad still runs, before the visibility dither and
    // every discard below (terrain.wesl's order); the blend itself stays after the coverage
    // tests. Only the blend variant has these lines.
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_wdx = dpdx(camera_p);
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_wdy = dpdy(camera_p);
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_dx = vec2(terrain_wdx.x, -terrain_wdx.z);
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_dy = vec2(terrain_wdy.x, -terrain_wdy.z);
    // The probe volume's reads are moved off the surface along its geometric normal, taken
    // here for the same reason.
    @if(NVF_RTGI_VOLUME && !PREPASS_PIPELINE) nvf_rtgi_face(in.world_position.xyz);
    // Landscape anti-tiling's footprint, while every fragment of the quad still runs: its
    // coordinate's change across a pixel from the camera-relative position's (terrain_pbr.wesl
    // `terrain_footprint_from_derivatives`), not from a coordinate made of the absolute one.
    @if(TERRAIN_ANTI_TILING) let terrain_fp = terrain_footprint_from_derivatives(in.world_position, dpdx(camera_p), dpdy(camera_p), nif_surface(in.instance_index).terrain.x, standard_material(in.instance_index).uv_transform);
    // Pre-integrated skin curvature (NVF_SKIN_SSS). A skin mesh carries its own, per vertex,
    // in mm^-1 (UV_1 x, nvf-assets skin_curvature.rs); one without falls back to a
    // screen-space estimate, taken in uniform control flow before any discard
    // (1 game unit ≈ 14.3 mm).
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && !VERTEX_UVS_B) let skin_n_len = length(in.world_normal);
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && !VERTEX_UVS_B) let skin_n_unit = select(vec3(0.0, 1.0, 0.0), in.world_normal / skin_n_len, skin_n_len > 1e-6);
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && !VERTEX_UVS_B) let skin_curv_raw = length(fwidth(skin_n_unit)) / max(length(fwidth(camera_p)), 1e-4);
    // An eye's iris shift (eye_iris_shift), its derivatives likewise before any discard.
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) let eye_n = normalize(in.world_normal);
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) let eye_v = normalize(view.world_position - in.world_position.xyz);
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) let eye_shift = eye_iris_shift(in.uv, dpdx(camera_p), dpdy(camera_p), dpdx(in.uv), dpdy(in.uv), select(-eye_n, eye_n, is_front), eye_v);
    // A hair-shader shape's strand direction (hair_strand): its texture coordinates and
    // their change, and the position's, across a view pixel, before any discard.
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) let hair_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) let hair_duv_dx = dpdx(hair_uv);
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) let hair_duv_dy = dpdy(hair_uv);
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) let hair_dp_dx = dpdx(camera_p);
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) let hair_dp_dy = dpdy(camera_p);
    // Micro-pore / fabric / leather grain derivatives captured in uniform control flow.
    @if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) let detail_dp_dx = dpdx(camera_p);
    @if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) let detail_dp_dy = dpdy(camera_p);
    @if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) let detail_duv_dx = dpdx(in.uv);
    @if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) let detail_duv_dy = dpdy(in.uv);
    @if((NVF_SKIN_SSS || NVF_OUTFIT) && VERTEX_UVS_A && !PREPASS_PIPELINE) let detail_uv_fw = length(fwidth(in.uv));
    // Phase M1 + M2: UV derivatives captured in uniform control flow for multi-mip diffuse
    // cavity AO and close-up procedural micro-grain fade (no position derivatives).
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) let world_uv_xform = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) let world_uv_dx = dpdx(world_uv_xform) * exp2(view.mip_bias);
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) let world_uv_dy = dpdy(world_uv_xform) * exp2(view.mip_bias);
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && VERTEX_UVS_A && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) let world_uv_fw = length(fwidth(world_uv_xform));
    @if(VISIBILITY_RANGE_DITHER) visibility_range_dither(in.position, in.visibility_range_dither);
    let surface = nif_surface(in.instance_index);
    // NifSurface::pipboy_screen: the picture's texture coordinates and their change across a
    // view pixel, taken here, before anything can discard (pipboy_picture).
    @if(PIPBOY_SCREEN && VERTEX_UVS_A) let screen_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
    @if(PIPBOY_SCREEN && VERTEX_UVS_A) let screen_dx = dpdx(screen_uv);
    @if(PIPBOY_SCREEN && VERTEX_UVS_A) let screen_dy = dpdy(screen_uv);
    // Holes (nif_material.rs "Holes"): 1 in the edge band, 0 elsewhere.
    var holes_band = 0.0;
    @if(VERTEX_UVS_A) if surface.holes.x >= 0.0 && surface.holes.x < 255.0 {
        let h = holes_alpha(in.instance_index, in.uv) * 255.0;
        let cut_out = (surface.holes.z > 0.5);
        if select((h >= surface.holes.x), (h < surface.holes.x), cut_out) {
            discard;
        }
        holes_band = select(select(0.0, 1.0, h >= surface.holes.x - surface.holes.y), 0.0, cut_out);
    }
    // NifSurface::emissive_rule.z: an unlit shape's vertex colours are display values,
    // blended across its triangles as such and made linear here, per fragment
    // (nif_spawn.rs `unlit_vertex_colors`, nif.md §6 "Unlit vertex colours as display
    // values", #2435). Made linear at the vertices, the blend kept a colour falling to
    // black bright almost to the black edge: a glow card's soft wash became a board.
    var vin = in;
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) vin.uv = in.uv + eye_shift;
    @if(VERTEX_COLORS) if surface.emissive_rule.z > 0.5 {
        vin.color = vec4(display_to_linear(in.color.rgb), in.color.a);
    }
    @if(!TERRAIN_ANTI_TILING) var pbr_input = pbr_input_from_standard_material(vin, is_front);
    @if(TERRAIN_ANTI_TILING) var pbr_input = terrain_pbr_standard(vin, is_front, terrain_fp);
    // A landscape layer's alpha without its texture's (terrain_pbr_standard's is already so).
    @if(TERRAIN_LAYER && !TERRAIN_ANTI_TILING) pbr_input.material.base_color.a = standard_material(in.instance_index).base_color.a;
    @if(TERRAIN_LAYER && !TERRAIN_ANTI_TILING && VERTEX_COLORS) pbr_input.material.base_color.a *= vin.color.a;
    // An authored set's roughness is its scale (0 to 2, fnv-pbr `ROUGHNESS_SCALE_RANGE`) times
    // the ORM's green, so it can pass 1, which Bevy's sampling does not clamp: F_AB's
    // polynomial then leaves its range and the highlight terms blow up to white patches
    // (#2981). No surface is rougher than 1; Bevy raises the low end to 0.089 where the
    // highlight's shape needs it, and 0 here only keeps a signed map's negative out.
    pbr_input.material.perceptual_roughness = clamp(pbr_input.material.perceptual_roughness, 0.0, 1.0);
    // Carry skin curvature (mm^-1) in unused `material.thickness` for opaque skin. The
    // baked curvature is the mesh's own: SKIN_CURVATURE_SCALE makes up for the bends a
    // 2010 head's few polygons flatten, SKIN_CURVATURE_MIN keeps the broad cheek and
    // forehead soft, and 0.45 is the top of the scattering fit (sss.wesl).
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && VERTEX_UVS_B) let SKIN_CURVATURE_SCALE = 1.5;
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && VERTEX_UVS_B) let SKIN_CURVATURE_MIN = 0.10;
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && VERTEX_UVS_B) pbr_input.material.thickness = clamp(in.uv_b.x * SKIN_CURVATURE_SCALE, SKIN_CURVATURE_MIN, 0.45);
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE && !VERTEX_UVS_B) pbr_input.material.thickness = clamp(0.15 + 0.02 * skin_curv_raw, 0.15, 0.18);
    // Skin's specular (nvforever sss.wesl `nvf_skin_sebum_specular`, which reads the oil back
    // from the roughness): a dielectric of F0 0.028 everywhere, IOR about 1.4 [documented:
    // Donner & Jensen 2006, "A Spectral BSSRDF for Shading Human Skin"]; Bevy's F0 is
    // 0.16 x reflectance², so reflectance 0.418. The normal map's alpha, the game's specular
    // mask (nif_spawn.rs `specular`), scaled F0 down to about 0.0002 (mean alpha 16 of 255 on
    // the female head, docs/spec-notes/nif.md), under the 0.02 at which Bevy's sky
    // reflection reads F0 as baked occlusion and puts it out; here it is the skin's
    // oiliness instead: from mean skin (about 0.06) to the nose and lips (about 0.2 and up)
    // [observed: nif.md for the mean; the peaks and the ramp, skin research notes
    // 2026-11-26 §1.2, hypothesis]. Shapes whose alpha is no mask take SKIN_OIL_UNMASKED.
    // Pores: where the normal map tips N off the geometric normal (a pore's walls), its
    // specular is occluded, the rims keeping their glints (Jimenez et al. 2013 cavity
    // occlusion; 2.0 an engineering choice: 2.5 left the face matte, 1.5 wet, owner's frames
    // 2026-11-26). The ramp 0.03 to 0.20: mean skin about 0.15 oil, the nose and lips the top
    // (0 to 0.15 made the whole face oily and wet, 0.02 to 0.22 matte).
    @if(NVF_SKIN_SSS && !PREPASS_PIPELINE) {
        let SKIN_OIL_UNMASKED = 0.25;
        var skin_oil = SKIN_OIL_UNMASKED;
        @if(VERTEX_UVS_A) {
            let skin_mask_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
            let skin_mask = normal_map_texel(in.instance_index, skin_mask_uv).a;
            skin_oil = select(SKIN_OIL_UNMASKED, smoothstep(0.03, 0.20, skin_mask), (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT) != 0u);
        }
        let skin_is_body = surface.terrain.w > 0.5;
        pbr_input.material.attenuation_distance = surface.terrain.w;
        if skin_is_body {
            // Preserve neck tendons, clavicles, and musculature on body meshes.
            let skin_gn = normalize(pbr_input.world_normal);
            let skin_ndg = dot(pbr_input.N, skin_gn);
            let skin_dev = pbr_input.N - skin_gn * skin_ndg;
            pbr_input.N = normalize(skin_gn * max(skin_ndg, 0.1) + skin_dev * 1.38);
            @if(VERTEX_UVS_B) {
                if in.uv_b.y < 0.05 && in.uv_b.x > 0.03 {
                    skin_oil = saturate(skin_oil + 0.10 * smoothstep(0.03, 0.14, in.uv_b.x));
                }
            }
        }
        // The hairline's strand noise for the screen-space pass (nvforever sss.wesl
        // `nvf_skin_post_scatter`), carried in `material.ior`, which skin does not use (Bevy
        // reads it only for specular transmission), as the curvature rides in `thickness`.
        pbr_input.material.ior = 0.5;
        @if(VERTEX_UVS_A) {
            pbr_input.material.ior = skin_strand_noise(in.uv);
        }
        let skin_w_oil = mix(0.10, 0.22, skin_oil);
        let skin_f0_base = 0.028 * (1.0 - skin_w_oil);
        pbr_input.material.reflectance = vec3(sqrt(skin_f0_base / 0.16));
        var skin_roughness = mix(0.66, 0.52, skin_oil);
        @if(VERTEX_UVS_A) {
            let skin_detail_fade = 1.0 - smoothstep(0.0007, 0.0038, detail_uv_fw);
            let skin_bump = micro_uv_bump(in.uv, 420.0, detail_dp_dx, detail_dp_dy, detail_duv_dx, detail_duv_dy, pbr_input.N);
            pbr_input.N = normalize(pbr_input.N + skin_bump.xyz * (select(0.012, 0.045, skin_is_body) * skin_detail_fade));
            skin_roughness = clamp(skin_roughness + (skin_bump.w - 0.5) * select(0.02, 0.08, skin_is_body) * skin_detail_fade, 0.35, 0.85);
        }
        pbr_input.material.perceptual_roughness = skin_roughness;
        let skin_pore = saturate(1.0 - dot(pbr_input.N, normalize(pbr_input.world_normal)));
        pbr_input.specular_occlusion = pbr_input.specular_occlusion * saturate(1.0 - 2.0 * skin_pore);
        var skin_concav = 0.0;
        @if(VERTEX_UVS_B) {
            skin_concav = saturate(in.uv_b.y);
        }
        let skin_ao_w = select(skin_concav * 0.22, saturate(skin_concav * 0.65 + skin_pore * 1.15), skin_is_body);
        pbr_input.diffuse_occlusion = pbr_input.diffuse_occlusion * mix(vec3(1.0), vec3(0.84, 0.72, 0.66), skin_ao_w);
    }
    // NVF_OUTFIT (Pass A + B + C under NVF_PHYSICAL_PBR): reinterprets un-authored vanilla
    // outfit/armor normal-alpha specular masks into physical roughness, clamped dielectric
    // F0 (> 0.02 so shadowed regions keep sky Fresnel), Kaplanyan & Hill (2016) Specular AA,
    // wrinkle cavity/fold AO, procedural micro-grain (leather pebble / cloth twill / brushed
    // metal), metallic hardware / env-mask separation, and cloth sheen strength in `thickness`.
    @if(NVF_OUTFIT && NVF_PHYSICAL_PBR && !PREPASS_PIPELINE) {
        let outfit_dndx = dpdx(pbr_input.N);
        let outfit_dndy = dpdy(pbr_input.N);
        let outfit_n_var = dot(outfit_dndx, outfit_dndx) + dot(outfit_dndy, outfit_dndy);
        @if(VERTEX_UVS_A) let outfit_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
        @if(VERTEX_UVS_A) let outfit_raw_mask = normal_map_texel(in.instance_index, outfit_uv).a;
        @if(!NIF_SURFACE_BLEND && VERTEX_UVS_A) let outfit_env_m = env_mask_texel(in.instance_index, outfit_uv);
        pbr_input.material.thickness = 0.0;
        if surface.emissive_rule.w < 0.5 && surface.terrain.z > 0.5 {
            var outfit_mask = 0.25;
            @if(VERTEX_UVS_A) {
                outfit_mask = select(0.25, outfit_raw_mask, (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT) != 0u);
            }
            let outfit_gn = normalize(pbr_input.world_normal);
            let outfit_tilt = saturate(1.0 - dot(pbr_input.N, outfit_gn));
            let outfit_rgb = pbr_input.material.base_color.rgb;
            let outfit_cmax = max(outfit_rgb.r, max(outfit_rgb.g, outfit_rgb.b));
            let outfit_cmin = min(outfit_rgb.r, min(outfit_rgb.g, outfit_rgb.b));
            let outfit_sat = select(0.0, (outfit_cmax - outfit_cmin) / outfit_cmax, outfit_cmax > 1e-4);
            let outfit_lum = dot(outfit_rgb, vec3(0.2126, 0.7152, 0.0722));
            let outfit_class = surface.terrain.z;
            var r_out = 0.72;
            var f0_out = 0.04;
            var outfit_metal = 0.0;
            var cav_occ = 1.0;
            var m_ao = 1.0;
            var cloth_sheen = 0.0;
            var detail_fade = 0.0;
            @if(VERTEX_UVS_A) {
                detail_fade = 1.0 - smoothstep(0.0008, 0.0045, detail_uv_fw);
            }
            if outfit_class < 1.5 {
                // Leather / hide / biker / raider armor: worn ridges glisten, folds stay matte,
                // only bright achromatic high-mask hardware (buckles/studs) becomes metallic.
                let m = smoothstep(0.08, 0.85, outfit_mask);
                m_ao = m;
                r_out = mix(0.84, 0.38, m);
                f0_out = mix(0.032, 0.046, m);
                let metal_det = smoothstep(0.55, 0.82, outfit_mask)
                    * (1.0 - smoothstep(0.08, 0.18, outfit_sat))
                    * smoothstep(0.10, 0.22, outfit_lum);
                outfit_metal = metal_det * 0.65;
                r_out = mix(r_out, mix(0.46, 0.24, m), outfit_metal);
                cav_occ = mix(0.45, 1.0, m) * saturate(1.0 - 1.4 * outfit_tilt);
                cloth_sheen = 0.0;
                @if(VERTEX_UVS_A) {
                    let leather_bump = micro_uv_bump(outfit_uv, 220.0, detail_dp_dx, detail_dp_dy, detail_duv_dx, detail_duv_dy, pbr_input.N);
                    pbr_input.N = normalize(pbr_input.N + leather_bump.xyz * (0.075 * detail_fade * (1.0 - outfit_metal)));
                    r_out = clamp(r_out + (leather_bump.w - 0.5) * 0.14 * detail_fade, 0.16, 0.96);
                }
            } else if outfit_class < 2.5 {
                // Cloth / Vault suits / coats / shirts: woven twill detail + Charlie fuzz,
                // metallic only if the shape actually carries an FNV env mask.
                let m = smoothstep(0.06, 0.75, outfit_mask);
                m_ao = m;
                r_out = mix(0.94, 0.70, m);
                f0_out = mix(0.024, 0.038, m);
                @if(!NIF_SURFACE_BLEND && VERTEX_UVS_A) {
                    if surface.env.y > 0.5 && surface.env.y < 1.5 {
                        outfit_metal = smoothstep(0.30, 0.75, outfit_env_m) * 0.70;
                        r_out = mix(r_out, mix(0.44, 0.28, m), outfit_metal);
                    }
                }
                cav_occ = mix(0.55, 1.0, m) * saturate(1.0 - 1.1 * outfit_tilt);
                cloth_sheen = (0.48 * (1.0 - 0.65 * m)) * (1.0 - outfit_metal);
                @if(VERTEX_UVS_A) {
                    let weave_p = outfit_uv * 280.0 * 6.2831853;
                    let w_u = sin(weave_p.x);
                    let w_v = sin(weave_p.y);
                    let dp2perp = cross(detail_dp_dy, pbr_input.N);
                    let dp1perp = cross(pbr_input.N, detail_dp_dx);
                    let det = dot(detail_dp_dx, dp2perp);
                    if abs(det) >= 1e-12 {
                        let gu = (dp2perp * detail_duv_dx.x + dp1perp * detail_duv_dy.x) / det;
                        let gv = (dp2perp * detail_duv_dx.y + dp1perp * detail_duv_dy.y) / det;
                        let weave_dir = gu * cos(weave_p.x) + gv * cos(weave_p.y);
                        pbr_input.N = normalize(pbr_input.N - weave_dir * (0.045 * detail_fade * (1.0 - outfit_metal)));
                    }
                    r_out = clamp(r_out + (w_u * w_v) * 0.05 * detail_fade, 0.20, 0.98);
                }
            } else {
                // Metal / env-masked armor (Power Armor, Combat Armor, Metal Armor, Riot Gear).
                var has_env_mask = false;
                var env_m = outfit_mask;
                @if(!NIF_SURFACE_BLEND && VERTEX_UVS_A) {
                    has_env_mask = surface.env.y > 0.5 && surface.env.y < 1.5;
                    if has_env_mask {
                        env_m = outfit_env_m;
                    }
                }
                let metal_mask = select(smoothstep(0.25, 0.72, outfit_mask), smoothstep(0.12, 0.70, env_m), has_env_mask);
                m_ao = metal_mask;
                outfit_metal = metal_mask * 0.85;
                r_out = mix(0.76, 0.28, metal_mask);
                f0_out = 0.04;
                cav_occ = mix(0.50, 1.0, metal_mask) * saturate(1.0 - 1.3 * outfit_tilt);
                cloth_sheen = 0.14 * (1.0 - metal_mask);
                pbr_input.material.base_color = vec4(mix(outfit_rgb, max(outfit_rgb, vec3(0.14)), outfit_metal * 0.65), pbr_input.material.base_color.a);
                @if(VERTEX_UVS_A) {
                    let scratch = skin_value_noise(outfit_uv * vec2(320.0, 48.0)) - 0.5;
                    let edge_burnish = smoothstep(0.05, 0.25, outfit_tilt) * metal_mask;
                    r_out = clamp(r_out + scratch * 0.12 * detail_fade - edge_burnish * 0.06, 0.18, 0.95);
                }
            }
            let a_aa = r_out * r_out;
            let a_filtered = sqrt(clamp(a_aa * a_aa + clamp(0.25 * outfit_n_var, 0.0, 0.18), 0.002, 1.0));
            pbr_input.material.perceptual_roughness = clamp(sqrt(a_filtered), 0.08, 0.98);
            pbr_input.material.reflectance = vec3(sqrt(f0_out / 0.16));
            pbr_input.material.metallic = outfit_metal;
            pbr_input.specular_occlusion = pbr_input.specular_occlusion * cav_occ;
            let fold_ao = mix(0.76, 1.0, saturate(1.0 - 1.25 * outfit_tilt)) * mix(0.90, 1.0, m_ao);
            pbr_input.diffuse_occlusion = pbr_input.diffuse_occlusion * fold_ao;
            pbr_input.material.thickness = cloth_sheen;
        }
    }
    // Phase M1 + M2: Live normal-map relief boost, per-texel multi-mip diffuse cavity AO,
    // 3-layer world & weapon procedural PBR separation (`surface.soft.w` class 1..5),
    // close-up tangent-space micro-grain normals, dry-desert dielectric calibration, and
    // universal Kaplanyan & Hill (2016) Specular AA under Physical lighting.
    // Authored PBR sets (`emissive_rule.w > 0.5`), outfits, skin, eyes, hair, foliage,
    // decals, unlit/emissive, and blended glass/FX remain untouched.
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE) var world_synth_metal = 0.0;
    @if(NVF_PHYSICAL_PBR && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !REFRACT && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !NVF_OUTFIT && !BLEND_MULTIPLY) {
        @if(NVF_SKYLIGHTING) let m_relief = nvf_normal_relief_strength();
        @if(!NVF_SKYLIGHTING) let m_relief = 1.25;
        @if(NVF_SKYLIGHTING) let m_cav_str = nvf_cavity_strength();
        @if(!NVF_SKYLIGHTING) let m_cav_str = 1.0;
        @if(NVF_SKYLIGHTING) let m_pbr_str = nvf_world_pbr_strength();
        @if(!NVF_SKYLIGHTING) let m_pbr_str = 1.0;
        @if(!ENVIRONMENT_MAP) let world_can_metallic = false;
        @if(ENVIRONMENT_MAP && (NVF_PBR_REFLECT || NVF_PBR_METAL)) let world_can_metallic = nvf_view_has_cube();
        @if(ENVIRONMENT_MAP && !NVF_PBR_REFLECT && !NVF_PBR_METAL) let world_can_metallic = true;
        @if(VERTEX_UVS_A) let desert_raw_mask = normal_map_texel(in.instance_index, world_uv_xform).a;
        var desert_has_env = false;
        var world_has_env_mask = false;
        var world_env_m = 0.0;
        @if(!NIF_SURFACE_BLEND) {
            desert_has_env = surface.env.x > 0.0;
            @if(VERTEX_UVS_A) {
                if surface.env.y > 0.5 && surface.env.y < 1.5 {
                    world_has_env_mask = true;
                    world_env_m = env_mask_texel(in.instance_index, world_uv_xform);
                } else if surface.env.y > 1.5 {
                    world_has_env_mask = true;
                    world_env_m = env_mask_alpha(in.instance_index, world_uv_xform);
                }
            }
        }
        let desert_am = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
        let desert_opaque_or_mask = desert_am != STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND
            && desert_am != STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED
            && desert_am != STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD;
        // `surface.soft.w < -0.5` (`WORLD_MAT_EXCLUDED`) marks Layer 1 exclusions (decals,
        // opaque glass/windows, neon/glow, water, FX) that skip M1 relief/cavity and M2 PBR.
        let is_unauthored_lit = surface.emissive_rule.w < 0.5
            && desert_opaque_or_mask
            && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u
            && surface.soft.w >= -0.5;
        let world_gn_len2 = dot(pbr_input.world_normal, pbr_input.world_normal);
        let world_gn = select(pbr_input.N, pbr_input.world_normal * inverseSqrt(max(world_gn_len2, 1e-12)), world_gn_len2 > 1e-12);
        // 1. Live normal-map relief boost on un-authored vanilla normals (protected by Specular AA below).
        @if(!NVF_FOLIAGE_SSS) {
            if is_unauthored_lit && m_relief > 1.001 {
                let ndg = dot(pbr_input.N, world_gn);
                if ndg > 0.05 {
                    let dev = pbr_input.N - world_gn * ndg;
                    pbr_input.N = normalize(world_gn * max(ndg, 0.10) + dev * m_relief);
                }
            }
        }
        // 2. Multi-mip diffuse high-pass + normal-tilt texture cavity AO (`cav in [0.40, 1.0]`).
        var m_hp = 0.0;
        var m_cav_eff = 1.0;
        var m_ridge = 0.0;
        @if(!NVF_FOLIAGE_SSS) {
            if is_unauthored_lit {
                @if(VERTEX_UVS_A) {
                    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
                        let tex_sz = vec2<f32>(base_color_size(in.instance_index));
                        let mip_lod = max(0.0, log2(max(1.0, max(length(world_uv_dx * tex_sz), length(world_uv_dy * tex_sz)))));
                        let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
                        let fine_l = dot(base_color_texel_level(in.instance_index, world_uv_xform, mip_lod).rgb, luma_w);
                        let coarse_l = dot(base_color_texel_level(in.instance_index, world_uv_xform, mip_lod + 2.0).rgb, luma_w);
                        m_hp = (coarse_l - fine_l) / max(coarse_l, 0.06);
                    }
                }
                let n_tilt = saturate(1.0 - dot(pbr_input.N, world_gn));
                let crevice = saturate(m_hp * 0.85) * 0.45 + saturate(n_tilt * 2.2) * 0.35;
                m_ridge = saturate(-m_hp * 0.75);
                let cav_raw = clamp(1.0 - crevice, 0.40, 1.0);
                m_cav_eff = select(mix(1.0, cav_raw, m_cav_str), pow(max(cav_raw, 1e-4), m_cav_str), m_cav_str > 1.0);
                pbr_input.diffuse_occlusion *= mix(0.45, 1.0, m_cav_eff);
                pbr_input.specular_occlusion *= mix(0.30, 1.0, m_cav_eff);
            }
        }
        // 3. Phase M2 Layer 3 per-pixel material separation + close-up tangent-space micro-grain.
        var r_cal = pbr_input.material.perceptual_roughness;
        var world_synthesized = false;
        @if(!NVF_FOLIAGE_SSS) {
            let mat_class = surface.soft.w;
            if is_unauthored_lit && mat_class > 0.5 && m_pbr_str > 1e-4 {
                world_synthesized = true;
                let pbr_w = saturate(m_pbr_str);
                let pbr_boost = max(m_pbr_str - 1.0, 0.0);
                let grain_scale = 1.0 + 0.6 * pbr_boost;
                let rgb = pbr_input.material.base_color.rgb;
                let cmax = max(rgb.r, max(rgb.g, rgb.b));
                let cmin = min(rgb.r, min(rgb.g, rgb.b));
                let sat = select(0.0, (cmax - cmin) / cmax, cmax > 1e-4);
                let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
                let warm = saturate((rgb.r - rgb.b) / max(cmax, 0.05));
                var spec_m = clamp(0.32 + (-m_hp) * 0.35 + (lum - 0.18) * 0.35, 0.08, 0.75);
                @if(VERTEX_UVS_A) {
                    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT) != 0u {
                        spec_m = desert_raw_mask;
                    }
                }
                var r_tgt = r_cal;
                var f0_refl = pbr_input.material.reflectance.x;
                var metal_tgt = pbr_input.material.metallic;
                var detail_fade = 0.0;
                @if(VERTEX_UVS_A) {
                    detail_fade = (1.0 - smoothstep(0.0008, 0.0045, world_uv_fw)) * pbr_w;
                }
                if mat_class < 1.5 {
                    // Class 1: Bare Metal / Weapons / Robots (separates metal receivers from wood/leather stocks).
                    let m_raw = select(
                        smoothstep(0.20, 0.74, spec_m),
                        max(smoothstep(0.14, 0.68, world_env_m), smoothstep(0.35, 0.80, spec_m) * 0.65),
                        world_has_env_mask,
                    );
                    let achrom = 1.0 - smoothstep(0.22, 0.48, sat);
                    let brass = select(0.0, smoothstep(0.35, 0.70, world_env_m) * smoothstep(0.15, 0.45, lum), world_has_env_mask);
                    let is_warm_diel = smoothstep(0.22, 0.50, sat) * smoothstep(0.20, 0.55, warm) * (1.0 - smoothstep(0.45, 0.78, m_raw));
                    let metal_prob = saturate(m_raw * max(achrom, brass * 0.85) * (1.0 - is_warm_diel));
                    metal_tgt = select(0.0, clamp(0.55 + 0.32 * m_raw + 0.06 * pbr_boost, 0.55, 0.92) * metal_prob, world_can_metallic);
                    let r_metal = clamp(mix(0.60, 0.24, m_raw) - 0.06 * pbr_boost, 0.18, 0.62);
                    let r_diel = mix(0.88, 0.64, spec_m);
                    r_tgt = mix(r_diel, r_metal, metal_prob);
                    f0_refl = 0.50;
                    pbr_input.material.base_color = vec4<f32>(
                        mix(rgb, max(rgb, vec3<f32>(0.14)), metal_tgt * 0.65 * pbr_w),
                        pbr_input.material.base_color.a,
                    );
                    @if(VERTEX_UVS_A && VERTEX_TANGENTS) {
                        if detail_fade > 0.005 {
                            let tbn_g = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                            let gr = world_micro_grain(world_uv_xform, vec2<f32>(260.0, 42.0), tbn_g[0], tbn_g[1], pbr_input.N);
                            pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.025 * grain_scale * detail_fade * mix(0.4, 1.0, metal_prob)));
                            r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.10 * grain_scale * detail_fade, 0.18, 0.96);
                        }
                    }
                } else if mat_class < 2.5 {
                    // Class 2: Painted / Weathered Metal & Vehicles (glossy paint vs bare chrome vs matte rust).
                    let m_hi = select(smoothstep(0.24, 0.78, spec_m), max(smoothstep(0.18, 0.70, world_env_m), smoothstep(0.28, 0.78, spec_m)), world_has_env_mask);
                    let bare_trim = m_hi * (1.0 - smoothstep(0.14, 0.26, sat));
                    let glossy_paint = m_hi * smoothstep(0.18, 0.36, sat);
                    metal_tgt = select(0.0, clamp(0.55 + 0.30 * m_hi + 0.06 * pbr_boost, 0.55, 0.88) * bare_trim, world_can_metallic);
                    let r_rust = mix(0.92, 0.72, spec_m);
                    let r_paint = clamp(mix(0.48, 0.28, m_hi) - 0.06 * pbr_boost, 0.22, 0.52);
                    let r_trim = clamp(mix(0.52, 0.22, m_hi) - 0.06 * pbr_boost, 0.18, 0.56);
                    r_tgt = mix(mix(r_rust, r_paint, glossy_paint), r_trim, bare_trim);
                    f0_refl = clamp(mix(0.38, 0.54, max(glossy_paint, bare_trim)) + 0.04 * pbr_boost * max(glossy_paint, bare_trim), 0.38, 0.58);
                    pbr_input.material.base_color = vec4<f32>(
                        mix(rgb, max(rgb, vec3<f32>(0.14)), metal_tgt * 0.60 * pbr_w),
                        pbr_input.material.base_color.a,
                    );
                    @if(VERTEX_UVS_A && VERTEX_TANGENTS) {
                        if detail_fade > 0.005 {
                            let tbn_g = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                            let gr = world_micro_grain(world_uv_xform, vec2<f32>(240.0, 48.0), tbn_g[0], tbn_g[1], pbr_input.N);
                            pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.022 * grain_scale * detail_fade));
                            r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.09 * grain_scale * detail_fade, 0.20, 0.96);
                        }
                    }
                } else if mat_class < 3.5 {
                    // Class 3: Wood / Planks / Crates (anisotropic wood grain + hardware glints).
                    let m = smoothstep(0.10, 0.75, spec_m);
                    let hw = smoothstep(0.72, 0.90, spec_m) * (1.0 - smoothstep(0.10, 0.20, sat));
                    metal_tgt = select(0.0, hw * clamp(0.45 + 0.12 * pbr_boost, 0.45, 0.55), world_can_metallic);
                    r_tgt = clamp(mix(0.90, 0.62, m) - 0.06 * pbr_boost * m, 0.52, 0.94);
                    f0_refl = clamp(mix(0.36, 0.48, m) + 0.04 * pbr_boost * m, 0.36, 0.52);
                    @if(VERTEX_UVS_A && VERTEX_TANGENTS) {
                        if detail_fade > 0.005 {
                            let tbn_g = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                            let gr = world_micro_grain(world_uv_xform, vec2<f32>(240.0, 32.0), tbn_g[0], tbn_g[1], pbr_input.N);
                            pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.055 * grain_scale * detail_fade));
                            r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.10 * grain_scale * detail_fade, 0.45, 0.96);
                        }
                    }
                } else if mat_class < 4.5 {
                    // Class 4: Stone / Brick / Concrete / Asphalt / Plaster (isotropic grit).
                    let m = smoothstep(0.12, 0.80, spec_m);
                    metal_tgt = 0.0;
                    r_tgt = clamp(mix(0.94, 0.68, m) - 0.06 * pbr_boost * m, 0.58, 0.96);
                    f0_refl = clamp(mix(0.35, 0.48, m) + 0.04 * pbr_boost * m, 0.35, 0.52);
                    @if(VERTEX_UVS_A && VERTEX_TANGENTS) {
                        if detail_fade > 0.005 {
                            let tbn_g = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                            let gr = world_micro_grain(world_uv_xform, vec2<f32>(210.0, 210.0), tbn_g[0], tbn_g[1], pbr_input.N);
                            pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.065 * grain_scale * detail_fade));
                            r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.12 * grain_scale * detail_fade, 0.55, 0.98);
                        }
                    }
                } else {
                    // Class 5: Ceramic / Plastic / Rubber.
                    let m = smoothstep(0.20, 0.80, spec_m);
                    let is_rubber = (1.0 - smoothstep(0.18, 0.30, lum)) * (1.0 - smoothstep(0.15, 0.28, sat)) * (1.0 - smoothstep(0.35, 0.55, spec_m));
                    metal_tgt = 0.0;
                    r_tgt = clamp(mix(mix(0.52, 0.22, m), mix(0.84, 0.62, spec_m), is_rubber) - 0.06 * pbr_boost * (1.0 - is_rubber), 0.18, 0.92);
                    f0_refl = clamp(mix(0.52, 0.42, is_rubber) + 0.04 * pbr_boost * (1.0 - is_rubber), 0.40, 0.56);
                    @if(VERTEX_UVS_A && VERTEX_TANGENTS) {
                        if detail_fade > 0.005 {
                            let tbn_g = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                            let gr = world_micro_grain(world_uv_xform, vec2<f32>(280.0, 280.0), tbn_g[0], tbn_g[1], pbr_input.N);
                            pbr_input.N = normalize(pbr_input.N + gr.xyz * (mix(0.006, 0.020, is_rubber) * grain_scale * detail_fade));
                            r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.06 * grain_scale * detail_fade, 0.18, 0.95);
                        }
                    }
                }
                @if(NVF_SKYLIGHTING) if nvf_fidelity_stage() >= 3.0 {
                    // Work only on synthesized surfaces. Require both warm colour and
                    // weak reflection evidence for oxide. Preserve chrome and brass.
                    let oxide = smoothstep(0.13, 0.44, warm) * smoothstep(0.12, 0.40, sat)
                        * (1.0 - smoothstep(0.30, 0.70, spec_m));
                    let exposed = smoothstep(0.36, 0.72, spec_m) * (1.0 - oxide);
                    if mat_class < 2.5 {
                        let dirt = select(0.0, oxide, mat_class > 1.5);
                        metal_tgt *= 1.0 - dirt;
                        // Remove the synthetic metal albedo lift where oxidation
                        // breaks up the coating. Preserve authored alpha and paint.
                        let coated = pbr_input.material.base_color;
                        pbr_input.material.base_color = vec4<f32>(
                            mix(coated.rgb, rgb * 0.78, dirt * pbr_w), coated.a);
                        r_tgt = mix(max(0.23, r_tgt - exposed * 0.10), 0.91, dirt);
                        f0_refl = mix(f0_refl, 0.36, dirt);
                    } else if mat_class < 4.5 {
                        // Integrated normal variation carries relief. Avoid reading
                        // every bright painted stripe as polished material.
                        r_tgt = mix(r_tgt, 0.91, 0.45 * (1.0 - exposed));
                    }
                }
                r_cal = mix(r_cal, r_tgt, pbr_w);
                pbr_input.material.reflectance = mix(pbr_input.material.reflectance, vec3<f32>(f0_refl), pbr_w);
                pbr_input.material.metallic = mix(pbr_input.material.metallic, metal_tgt, pbr_w);
                world_synth_metal = pbr_input.material.metallic;
            }
        }
        // 4. Apply ridge/crevice roughness modulation, default dry dielectric calibration,
        //    and universal Kaplanyan & Hill (2016) Specular AA.
        let desert_dndx = dpdx(pbr_input.N);
        let desert_dndy = dpdy(pbr_input.N);
        let desert_n_var = dot(desert_dndx, desert_dndx) + dot(desert_dndy, desert_dndy);
        if desert_opaque_or_mask && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
            let is_dry_unauthored = surface.emissive_rule.w < 0.5
                && !desert_has_env
                && !world_synthesized
                && pbr_input.material.metallic < 0.05;
            if is_dry_unauthored {
                @if(VERTEX_UVS_A) {
                    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT) != 0u {
                        let mask_r = mix(0.86, r_cal, smoothstep(0.06, 0.78, desert_raw_mask));
                        r_cal = max(r_cal, mask_r);
                    }
                }
                pbr_input.material.reflectance = min(pbr_input.material.reflectance, vec3(0.47));
            }
            @if(!NVF_FOLIAGE_SSS) {
                if is_unauthored_lit {
                    var ridge_polish = 0.08;
                    @if(NVF_SKYLIGHTING) if nvf_fidelity_stage() >= 3.0 && world_synthesized {
                        ridge_polish *= mix(0.16, 1.0, smoothstep(0.48, 0.78, 1.0 - r_cal));
                    }
                    r_cal = clamp(r_cal + 0.12 * (1.0 - m_cav_eff) - ridge_polish * m_ridge * min(m_cav_str, 1.2), 0.14, 0.98);
                }
            }
            let var_cap = select(0.10, 0.18, is_dry_unauthored);
            let a_aa = r_cal * r_cal;
            let a_filtered = sqrt(clamp(a_aa * a_aa + clamp(0.25 * desert_n_var, 0.0, var_cap), 0.002, 1.0));
            pbr_input.material.perceptual_roughness = clamp(sqrt(a_filtered), r_cal, 0.98);
        }
    }
    // NVF_PBR_PARALLAX_MASK (nvf-assets authored.rs `parallax_mask`, a development switch, off
    // unless NVF_PBR_PARALLAX_MASK=1 at the start): an alpha-tested shape may carry a height
    // map. Its alpha (material x vertex x texel) is read again at the unshifted coordinates,
    // as nif_prepass.wesl, Bevy's prepass and the shadow passes read it, and replaces the
    // shifted texel's alpha for the tests below, so the main pass cuts what the depth prepass
    // cut (its equal-depth test then finds every kept fragment) and the soft edges come from
    // the same alpha. The colour, normal and ORM inside the cut stay the shifted texels'.
    @if(NVF_PBR_PARALLAX_MASK && !PREPASS_PIPELINE && VERTEX_UVS_A) if (pbr_input.material.flags & parallax_mask_types::STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT) != 0u && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS) == parallax_mask_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MASK && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let unshifted_standard = standard_material(in.instance_index);
        let unshifted_uv = (unshifted_standard.uv_transform * vec3(in.uv, 1.0)).xy;
        var unshifted_alpha = unshifted_standard.base_color.a * base_color_texel(in.instance_index, unshifted_uv, view.mip_bias).a;
        @if(NVF_PBR_PARALLAX_MASK && !PREPASS_PIPELINE && VERTEX_UVS_A && VERTEX_COLORS) unshifted_alpha *= vin.color.a;
        pbr_input.material.base_color.a = unshifted_alpha;
    }
    // NVF_PBR_VIEW (nvf-assets authored.rs `PbrView`, a debug view, off unless NVF_PBR_VIEW is
    // set at the start): one material input, taken here, right after the standard material's
    // sampling and before the mesh terrain blend, and written over the colour at the end.
    @if(NVF_PBR_VIEW && !PREPASS_PIPELINE) var pbr_view = vec3(0.0);
    @if(NVF_PBR_VIEW_ROUGHNESS && !PREPASS_PIPELINE) pbr_view = vec3(pbr_input.material.perceptual_roughness);
    @if(NVF_PBR_VIEW_METALLIC && !PREPASS_PIPELINE) pbr_view = vec3(pbr_input.material.metallic);
    @if(NVF_PBR_VIEW_OCCLUSION && !PREPASS_PIPELINE) pbr_view = vec3(1.0);
    @if(NVF_PBR_VIEW_OCCLUSION && !PREPASS_PIPELINE && VERTEX_UVS_A) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_OCCLUSION_TEXTURE_BIT) != 0u {
        // The ORM's red alone: pbr_input.diffuse_occlusion may hold the screen-space occlusion.
        let occlusion_uv = (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy;
        pbr_view = vec3(occlusion_texel(in.instance_index, occlusion_uv, view.mip_bias));
    }
    @if(NVF_PBR_VIEW_NORMAL && !PREPASS_PIPELINE) pbr_view = 0.5 + 0.5 * pbr_input.N;
    // The height map as stored (the original height, not the inverted depth the march
    // reads), at the unshifted coordinates; dark blue where the material has none.
    @if(NVF_PBR_VIEW_HEIGHT && !PREPASS_PIPELINE) pbr_view = vec3(0.0, 0.0, 0.3);
    @if(NVF_PBR_VIEW_HEIGHT && !PREPASS_PIPELINE && VERTEX_UVS_A) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT) != 0u {
        pbr_view = vec3(height_texel(in.instance_index, map_uv, map_dx, map_dy));
    }
    @if(NVF_PBR_VIEW_AUTHORED && !PREPASS_PIPELINE) {
        let view_brightness = 0.25 + 0.75 * dot(pbr_input.material.base_color.rgb, vec3(0.2126, 0.7152, 0.0722));
        pbr_view = select(vec3(0.5), vec3(1.0, 0.45, 0.05), surface.emissive_rule.w > 0.5) * view_brightness;
    }
    // reflection: as `authored` (grey, orange where no cube is read), and an authored surface
    // of a view with a cube shows what a white perfect mirror there would write.
    @if(NVF_PBR_VIEW_REFLECTION && !PREPASS_PIPELINE) {
        let reflection_brightness = 0.25 + 0.75 * dot(pbr_input.material.base_color.rgb, vec3(0.2126, 0.7152, 0.0722));
        pbr_view = select(vec3(0.5), vec3(1.0, 0.45, 0.05), surface.emissive_rule.w > 0.5) * reflection_brightness;
        @if(ENVIRONMENT_MAP && NVF_PBR_REFLECT) if surface.emissive_rule.w > 0.5 && nvf_view_has_cube() { pbr_view = nvf_reflection_view(pbr_input.N, pbr_input.V); }
    }
    @if(FACEGEN_TINT && VERTEX_UVS_A) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        // base_color is material colour × vertex colour × texel: the texel is read again
        // as pbr_input_from_standard_material reads it, and its tinted value takes its
        // place in that product.
        // At vin.uv, the coordinates the base colour was read at (an eye's are shifted).
        let standard = standard_material(in.instance_index);
        let uv = (standard.uv_transform * vec3(vin.uv, 1.0)).xy;
        let texel = base_color_texel(in.instance_index, uv, view.mip_bias).rgb;
        var factor = standard.base_color.rgb;
        @if(FACEGEN_TINT && VERTEX_UVS_A && VERTEX_COLORS) factor *= vin.color.rgb;
        let tinted = facegen_tint(texel, facegen_offset_at(in.instance_index, uv));
        pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb + factor * (tinted - texel), pbr_input.material.base_color.a);
    }
    // Procedural dermal vascularity & chromophore variation on body skin (breaking up flat
    // neck/torso/limb peaches without altering calibrated head textures).
    @if(NVF_SKIN_SSS && VERTEX_UVS_A && !PREPASS_PIPELINE) {
        if surface.terrain.w > 0.5 {
            let v_hb = (skin_value_noise(in.uv * 18.0) - 0.5) * 0.08;
            let v_mel = (skin_value_noise(in.uv * 52.0 + vec2(11.3, 7.1)) - 0.5) * 0.06;
            let chromo = vec3(
                1.0 + v_hb + 0.4 * v_mel,
                1.0 - 0.5 * v_hb + 0.15 * v_mel,
                1.0 - 0.7 * v_hb - 0.5 * v_mel,
            );
            pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * chromo, pbr_input.material.base_color.a);
        }
    }
    @if(PIPBOY_SCREEN && VERTEX_UVS_A) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        // NifSurface::pipboy_screen: base_color is material colour x vertex colour x texel;
        // the texel's place in that product is taken by the screen's picture as it is now
        // (pipboy_picture), as FACEGEN_TINT's above.
        let standard = standard_material(in.instance_index);
        var factor = standard.base_color.rgb;
        @if(PIPBOY_SCREEN && VERTEX_UVS_A && VERTEX_COLORS) factor *= vin.color.rgb;
        let picture = pipboy_picture(in.instance_index, screen_uv, screen_dx, screen_dy, surface.pipboy_a, surface.pipboy_b, in.position.xy);
        pbr_input.material.base_color = vec4(factor * picture, pbr_input.material.base_color.a);
    }
    @if(REFRACT) var tilt = (view.view_from_world * vec4(pbr_input.N, 0.0)).xy;
    @if(REFRACT && STANDARD_MATERIAL_NORMAL_MAP && VERTEX_UVS_A) if surface.fire_period != 0.0 {
        // Fire refraction (nif_material.rs "Fire refraction"): the normal map read
        // scrolled up its texture once every `fire_period` seconds (down when negative:
        // fract keeps the offset in 0..1 either way); its tangent-space tilt is added to
        // the tilt of the vertex normal, in place of the unscrolled map's.
        let scrolled = in.uv + vec2(0.0, fract(globals.time / surface.fire_period));
        tilt = (view.view_from_world * vec4(pbr_input.world_normal, 0.0)).xy;
        tilt += normal_map_texel(in.instance_index, scrolled).rg * 2.0 - 1.0;
    }
    // A cut-out (hair, a refracting actor's alpha-tested parts) keeps its outline.
    @if(REFRACT) if pbr_input.material.base_color.a < surface.alpha_cut {
        discard;
    }
    @if(REFRACT) let shifted = clamp(frag_coord_to_uv(in.position.xy) + vec2(tilt.x, -tilt.y) * surface.refraction, vec2(0.0), vec2(1.0));
    @if(REFRACT) var refracted: FragmentOutput;
    @if(REFRACT) refracted.color = vec4(textureSampleLevel(view_transmission_texture, view_transmission_sampler, transmission_uv(shifted), 0.0).rgb, 1.0);
    @if(REFRACT) return refracted;
    // |N·V|: the normal is already flipped towards the viewer on back faces of double-sided
    // shapes; abs() also covers single-sided ones seen edge-on.
    let cos_angle = abs(dot(normalize(pbr_input.world_normal), pbr_input.V));
    @if(PREPASS_PIPELINE) let falloff = falloff_opacity(cos_angle, surface.falloff);
    @if(!PREPASS_PIPELINE) let falloff = falloff_opacity(cos_angle, surface.falloff) * soft_fade(in.position, pbr_input.world_position.xyz, surface.soft, in.instance_index);
    // The alpha before the falloff, as the depth prepass tests it (nif_prepass.wesl leaves
    // the view-angle falloff out): the PREPASS_COVERAGE drop below must agree with the
    // samples the prepass wrote.
    @if(PREPASS_COVERAGE) let prepass_alpha = pbr_input.material.base_color.a;
    pbr_input.material.base_color.a *= falloff;
    if pbr_input.material.base_color.a < surface.alpha_cut {
        discard;
    }
    // Alpha-tested shape in a multisampled view (nif_material.rs `soft_edges`): the share
    // of the pixel's samples the shape covers, 1 at the cutoff and above, falling to 0
    // within a pixel outside it.
    @if(SOFT_EDGES) let edge_alpha = pbr_input.material.base_color.a;
    @if(SOFT_EDGES) let edge = saturate((edge_alpha - pbr_input.material.alpha_cutoff) / max(fwidth(edge_alpha), 0.0001) + 1.0);
    @if(SOFT_EDGES) if edge <= 0.0 {
        discard;
    }
    @if(SOFT_EDGES) pbr_input.material.base_color.a = 1.0;
    // PREPASS_COVERAGE (nif_material.rs `soft_edges`): the depth prepass has written the
    // shape, soft edge included, on the samples it covers, and the depth test is for
    // equality with it. A fragment the prepass covered no sample of is dropped all the
    // same: where another surface lies in the shape's plane, its depth in the prepass is
    // the shape's own, and the equality would let the shape's clear texels through
    // (#5823: the Tops' grime drips as a black panel over the wall under them). The alpha
    // tested is the one before the falloff, as in the prepass.
    @if(PREPASS_COVERAGE) if sample_mask(edge_share(prepass_alpha, pbr_input.material.alpha_cutoff), in.position.xy) == 0u {
        discard;
    }
    @if(PREPASS_COVERAGE) pbr_input.material.base_color.a = 1.0;
    @if(!SOFT_EDGES && !PREPASS_COVERAGE) pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);
    // [design, #6502] NVF_BLENDED: a blended fragment that would leave the frame exactly as
    // it is goes here, before the lighting (`blended_draws_nothing`). After every derivative
    // and implicit-level texture read the fragment's quad needs: past this point the material
    // reads its textures at a given level (the environment map and mask, the frame behind)
    // and the shadow maps have one level. Not with soft edges or prepass coverage (alpha to
    // coverage, an alpha of 1), the Pip-Boy screen (its alpha is a mark), the mesh terrain
    // blend (it changes the colour and the unlit flag below) or hair's strand shading (its
    // lighting writes the hairline mark, nvforever sss.wesl `nvf_hair_mark`, a write besides
    // the colour).
    @if(NVF_BLENDED && !PREPASS_PIPELINE && !SOFT_EDGES && !PREPASS_COVERAGE && !PIPBOY_SCREEN && !MESH_TERRAIN_BLEND && !NVF_HAIR) if blended_draws_nothing(pbr_input.material.flags, pbr_input.material.base_color, falloff, surface.add_whole, holes_band) {
        discard;
    }
    // [design] Mesh terrain blend (nif_surface_blend.rs; the mesh-terrain-blend settings row),
    // forward only: after the existing coverage tests and normal mapping, before lighting.
    // The weight comes from the unperturbed world_normal; alpha, positions, depth and that
    // geometric normal (shadow bias) stay as they are. Full shading moves the material
    // values the lighting reads towards the landscape's (terrain.rs `surface`), so the
    // mesh's normal-map creases, specular and emission fade out where the weight is 1.
    // The weight, normal and status views are drawn as unlit colour without fog (no early
    // return: the lighting code after it keeps uniform control flow), their emission
    // cleared below.
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_unlit = mesh_terrain_unlit_view(mesh_terrain_view(in.instance_index));
    // [design] Round 10a: the lookup's inputs, with the game-xy derivatives captured at the
    // top of nif_fragment (before any discard), passed in for the lookup's branches; #2661
    // review: the face's steepness from the position derivatives captured there (of
    // `camera_p`, #8261's siblings).
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) let terrain_inputs = MeshTerrainInputs(distance(view.world_position, in.world_position.xyz), terrain_dx, terrain_dy, view.mip_bias, mesh_terrain_shading(in.instance_index), mesh_terrain_face_up(terrain_wdx, terrain_wdy, pbr_input.world_normal));
    // [design] Reflections (NVF_PBR_REFLECT, below): the mesh's share of the reflection, 1
    // unless full mesh terrain shading moves the material towards the landscape's, and the
    // mesh's own ORM occlusion captured before full terrain shading blends diffuse_occlusion
    // toward the landscape's 1.0.
    @if(!PREPASS_PIPELINE && NVF_PBR_REFLECT) var reflect_share = 1.0;
    @if(!PREPASS_PIPELINE && NVF_PBR_REFLECT && ENVIRONMENT_MAP) let reflect_occ = pbr_input.diffuse_occlusion.x;
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) {
        let terrain = mesh_terrain_lookup(in.instance_index, in.world_position.xyz, pbr_input.world_normal, terrain_inputs);
        let terrain_view = mesh_terrain_view(in.instance_index);
        if terrain_unlit {
            pbr_input.material.base_color = vec4(mesh_terrain_diagnostic(terrain_view, terrain, pbr_input.material.base_color.rgb), pbr_input.material.base_color.a);
            pbr_input.material.flags = (pbr_input.material.flags | STANDARD_MATERIAL_FLAGS_UNLIT_BIT) & ~STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
        } else if terrain_view == 3u {
            pbr_input.material.base_color = vec4(mesh_terrain_diagnostic(terrain_view, terrain, pbr_input.material.base_color.rgb), pbr_input.material.base_color.a);
        } else if terrain.status == LOOKUP_SUCCESS && terrain.weight > 0.0 {
            let w = terrain.weight;
            pbr_input.material.base_color = vec4(mix(pbr_input.material.base_color.rgb, mesh_terrain_target_colour(terrain), w), pbr_input.material.base_color.a);
            if mesh_terrain_shading(in.instance_index) == 1u {
                pbr_input.N = mesh_terrain_blend_normal(pbr_input.N, mesh_terrain_target_normal(terrain), w);
                pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, LAND_ROUGHNESS, w);
                pbr_input.material.reflectance = mix(pbr_input.material.reflectance, vec3(LAND_REFLECTANCE), w);
                pbr_input.material.metallic = mix(pbr_input.material.metallic, 0.0, w);
                pbr_input.material.emissive = vec4(pbr_input.material.emissive.rgb * (1.0 - w), pbr_input.material.emissive.a);
                pbr_input.material.clearcoat *= 1.0 - w;
                pbr_input.material.anisotropy_strength *= 1.0 - w;
                pbr_input.anisotropy_strength *= 1.0 - w;
                // Authored PBR meshes carry baked ORM occlusion in diffuse_occlusion (and
                // un-authored meshes carry Phase M1 cavity AO in diffuse/specular occlusion)
                // while the landscape has none (1.0), so fade mesh occlusion out across the blend.
                pbr_input.diffuse_occlusion = mix(pbr_input.diffuse_occlusion, vec3(1.0), w);
                pbr_input.specular_occlusion = mix(pbr_input.specular_occlusion, 1.0, w);
                // The reflection fades with the mesh's share, so the dielectric sheen is gone
                // at w = 1 as well as the metal.
                @if(NVF_PBR_REFLECT) reflect_share = 1.0 - w;
            }
        }
    }
    // [design] Reflections on authored materials (#2981 reflections, slice 1; nvf_assets
    // reflection_cube.rs). NVF_PBR_REFLECT is set on every NIF main-pass pipeline while the
    // run's switch is on; ENVIRONMENT_MAP is the view's (bevy_pbr sets it once the view's
    // EnvironmentMapLight has both its images on the GPU, which nvforever environment_light.rs
    // attaches only after the cube's content is written). An authored material's metallic is the
    // ORM's blue (NVF_PBR_VIEW=metallic, taken above, shows it); a view without a cube holds
    // it at 0, so the water mirror, the scope, the minigame views and the first frames before
    // the cube shade it exactly as with the switch off. A view that has ENVIRONMENT_MAP only
    // for a light-probe volume has no cube of its own (nvf_view_has_cube) and holds it too.
    // Under Physical lighting with the switch off, NVF_PBR_METAL (nif_material.rs) keeps the
    // hold and the metal base lift below: authored materials are metallic there too
    // (authored.rs `authored_metallic`), and the view's cube is the sky's image-based light.
    @if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && !ENVIRONMENT_MAP) if surface.emissive_rule.w > 0.5 {
        pbr_input.material.metallic = 0.0;
    }
    @if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) if surface.emissive_rule.w > 0.5 && !nvf_view_has_cube() {
        pbr_input.material.metallic = 0.0;
    }
    // A view with a cube: its reflection (bevy_pbr pbr_functions' environment blocks, compiled
    // for this fragment only by nvforever lights/reflection_gate.rs) is weighted by
    // specular_occlusion, set here for the lighting call below: the authored mark (every other
    // material gets 0, and the gate then skips the cube lookup), the ORM's occlusion (red;
    // pbr_input.diffuse_occlusion holds it alone, Bevy's screen-space occlusion being unused)
    // and the mesh's share under the mesh terrain blend. Under Physical lighting the same 0
    // keeps a material that is not authored off the cube's specular: the physical light loop's
    // pairing (nvforever lights/reflection_gate.rs `PHYSICAL_PAIR_EDITS`, #5367) gives such a
    // fragment the sky's linear diffuse cube along its reflection instead.
    @if(!PREPASS_PIPELINE && NVF_PBR_REFLECT && ENVIRONMENT_MAP) {
        let reflect_weight = select(0.0, reflect_share * reflect_occ, surface.emissive_rule.w > 0.5 && nvf_view_has_cube());
        pbr_input.specular_occlusion = pbr_input.specular_occlusion * reflect_weight;
    }
    // An eye: the socket hides most of the sky from its cornea (eye_sky_share); the lids and
    // socket shade it (eye_socket_occlusion), its light and its sky reflection alike; the
    // iris ends in its limbal ring. Here, after the FaceGen tint, on the final colour.
    @if(NVF_EYE && !PREPASS_PIPELINE) pbr_input.specular_occlusion = pbr_input.specular_occlusion * eye_sky_share(in.instance_index, normalize(in.world_normal), normalize(view.world_position - in.world_position.xyz));
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) let eye_socket = eye_socket_occlusion(in.uv);
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) pbr_input.specular_occlusion = pbr_input.specular_occlusion * eye_socket;
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) {
        let eye_wn = normalize(in.world_normal);
        pbr_input.N = eye_iris_normal(in.instance_index, vin.uv, eye_wn);
        let eye_r = distance(vin.uv, EYE_IRIS_CENTRE) / EYE_IRIS_RADIUS;
        let eye_iris_mask = 1.0 - smoothstep(0.85, 1.05, eye_r);
        pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.85, eye_iris_mask);
    }
    @if(NVF_EYE && STANDARD_MATERIAL_CLEARCOAT && VERTEX_UVS_A && !PREPASS_PIPELINE) {
        let eye_cc_r = distance(vin.uv, EYE_IRIS_CENTRE) / EYE_IRIS_RADIUS;
        let eye_sclera_t = smoothstep(0.95, 1.35, eye_cc_r);
        pbr_input.material.clearcoat = mix(0.65, 0.28, eye_sclera_t);
        pbr_input.material.clearcoat_perceptual_roughness = mix(0.06, 0.18, eye_sclera_t);
    }
    // The socket's shade warms toward the lids' and the tear duct's rose (red least
    // darkened, blue most) [hypothesis: skin research notes 2026-11-26 §1.6].
    @if(NVF_EYE && VERTEX_UVS_A && !PREPASS_PIPELINE) pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * eye_limbus(vin.uv) * pow(vec3(eye_socket), vec3(0.65, 0.92, 1.10)), pbr_input.material.base_color.a);
    @if(NVF_EYE && !PREPASS_PIPELINE) pbr_input.diffuse_occlusion = pbr_input.diffuse_occlusion * EYE_SKY_DIFFUSE;
    // A hair-shader shape: the strand tangent for the strand BSDF (nvforever sss.wesl
    // NVF_HAIR), in anisotropy_T, which Bevy reads only under its anisotropy, not set here.
    @if(NVF_HAIR && !PREPASS_PIPELINE) pbr_input.anisotropy_T = vec3(0.0);
    @if(NVF_HAIR && VERTEX_UVS_A && !PREPASS_PIPELINE) pbr_input.anisotropy_T = hair_strand(in.instance_index, hair_uv, hair_dp_dx, hair_dp_dy, hair_duv_dx, hair_duv_dy, pbr_input.N);
    // base_color already holds texture × vertex colour × material colour.
    // Bevy's pbr_input_from_standard_material fills the emissive light in only for lit
    // materials, so an unlit shape's stays black: it is read from the material here
    // (without the glow map, which unlit effect shapes do not use).
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        pbr_input.material.emissive = standard_material(in.instance_index).emissive;
    }
    // The image space's Emissive Mult; not on additive shapes (light beams, glow cards):
    // the Strip's night adapter raises it to 4 (×2.67 over the Mojave's), and the
    // original's Strip lamp beams stay a faint haze under it where ours, scaled in
    // display values, blew out white (nif.md §6 "Additive blend", 2026-10-25).
    // Unlit shapes without External Emittance and authored cut-out signs also bypass the scale [hypothesis, fitted
    // to the 2026-11-06 frames; nif.md §6 "Unlit shapes that are pictures, and cut-out signs"].
    let emissive_scale = select(view_emissive_scale(), 1.0, surface.emissive_rule.x > 0.5 || (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS) == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD);
    let e = vec4(pbr_input.material.emissive.rgb * emissive_scale, pbr_input.material.emissive.a);
    pbr_input.material.emissive = vec4(e.rgb * pbr_input.material.base_color.rgb, e.a);
    // [design] Metal base colour (#2981; docs/spec-notes/pbr-materials.md "Metal base colour"):
    // in a view with a cube an authored material's base colour for both lighting calls is
    // lifted by its set's metal gain (NifSurface::metal_gain in the uniform's terrain.y;
    // nvf_metal_base), by the effective metallic (after the per-view hold and the terrain
    // mix); the glow above keeps the unlifted colour, alpha is unchanged. One line, so the
    // stripped-source comparison takes it out whole.
    @if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) if surface.emissive_rule.w > 0.5 && nvf_view_has_cube() { pbr_input.material.base_color = vec4(nvf_metal_base(pbr_input.material.base_color.rgb, surface.terrain.y, pbr_input.material.metallic), pbr_input.material.base_color.a); }
    @if(MESH_TERRAIN_BLEND && !PREPASS_PIPELINE) if terrain_unlit { pbr_input.material.emissive = vec4(vec3(0.0), e.a); }

    // Kept out of the lighting sum: multiply_factor adds it in display values.
    @if(BLEND_MULTIPLY) let multiply_emissive = pbr_input.material.emissive.rgb;
    @if(BLEND_MULTIPLY) pbr_input.material.emissive = vec4(vec3(0.0), e.a);

    @if(PREPASS_PIPELINE) let out = deferred_output(in, pbr_input);
    @if(!PREPASS_PIPELINE) var out: FragmentOutput;
    @if(!PREPASS_PIPELINE) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        // Hot light source (hot_light): the emitted light is added after the lighting.
        @if(!PREPASS_PIPELINE && !TONEMAP_IN_SHADER && !BLEND_MULTIPLY) let hot_e = pbr_input.material.emissive.rgb;
        @if(!PREPASS_PIPELINE && !TONEMAP_IN_SHADER && !BLEND_MULTIPLY) pbr_input.material.emissive = vec4(vec3(0.0), pbr_input.material.emissive.a);
        @if(!PREPASS_PIPELINE && NVF_TERRAIN_MACRO) {
            let tm = terrain_macro_apply(
                in.world_position.xyz,
                view.world_position.xyz,
                pbr_input.material.base_color.rgb,
                pbr_input.N,
                pbr_input.material.perceptual_roughness,
            );
            pbr_input.material.base_color = vec4(tm.albedo, pbr_input.material.base_color.a);
            pbr_input.N = tm.normal;
            pbr_input.material.perceptual_roughness = tm.roughness;
            pbr_input.diffuse_occlusion *= mix(0.55, 1.0, tm.cavity);
            pbr_input.specular_occlusion *= mix(0.35, 1.0, tm.cavity);
        }
        @if(!PREPASS_PIPELINE && SHADE_LIGHT) pbr_input = apply_shade_light(pbr_input);
        // [design] The existing outfit classification also covers non-physical views.
        @if(NVF_SURFACE_WEATHER && !PREPASS_PIPELINE && !PIPBOY_SCREEN && !NVF_EYE && !NVF_HAIR && !NVF_SKIN_SSS) if globals.surface_weather != 0u && globals.weather_params.w > 0.0 && surface.terrain.z > 0.5 && surface.terrain.z < 2.5 {
            pbr_input = wet_clothing(pbr_input);
        }
        // [design] Puddles share the landscape coordinates and the live view cube.
        @if(NVF_SURFACE_WEATHER && !FIRST_PERSON_DEPTH && !SKINNED && !NVF_SKIN_SSS && !NVF_OUTFIT && !NVF_EYE && !NVF_HAIR && (!NVF_BLENDED || TERRAIN_LAYER) && !PIPBOY_SCREEN && !PREPASS_PIPELINE) if globals.surface_weather != 0u && (globals.weather_params.w <= 0.0 || surface.terrain.z < 0.5) {
            var sky_weight = pbr_input.specular_occlusion;
            @if(NVF_PBR_REFLECT && ENVIRONMENT_MAP) if nvf_view_has_cube() { sky_weight = reflect_occ; }
            var relief = vec2(0.0);
            @if(VERTEX_UVS_A) if globals.weather_params.w > 0.0 && globals.weather_params.x > 0.0 && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT) != 0u {
                relief = vec2(0.5 - height_texel(in.instance_index, map_uv, map_dx, map_dy), 1.0);
            }
            // [design] Only a local difference from a coarser mip provides
            // relief. Uniform dark and uniform light textures both give zero.
            var colour_depth = 0.0;
            @if(VERTEX_UVS_A) if globals.weather_params.w > 0.0 && globals.weather_params.y > 0.0
                && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT) == 0u
                && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u
                && all(abs((pbr_input.world_position.xz - globals.weather_grid.xy) * globals.weather_grid.z - 7.5) < vec2(7.5)) {
                let size = vec2<f32>(base_color_size(in.instance_index));
                let lod = log2(max(1.0, max(length(map_dx * size), length(map_dy * size))));
                let fine = base_color_texel_level(in.instance_index, map_uv, lod).rgb;
                let coarse = base_color_texel_level(in.instance_index, map_uv, lod + 2.0).rgb;
                colour_depth = dot(coarse - fine, vec3(0.2126, 0.7152, 0.0722));
            }
            pbr_input = wet_ground(pbr_input, sky_weight, relief, colour_depth);
        }
        out.color = apply_pbr_lighting(pbr_input);
        // [design, #6151] The thin surface buffer (nvf_assets surface_buffer.wesl), where the
        // reflection gate let the call above read the cube (its weight above 0): the normal,
        // roughness and cube weight that call used; the weight's fog share at the end. Target
        // 1's alpha (8-bit material flags, Phase G2) is written below and preserved through
        // the fog-share pass.
        @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) if pbr_input.specular_occlusion > 0.0 {
            out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, nvf_surface_cube_mark());
            out.nvf_surface_1 = vec4(nvf_surface_cube_weight(pbr_input.material.base_color.rgb, pbr_input.material.metallic, pbr_input.material.reflectance, pbr_input.material.perceptual_roughness, pbr_input.N, pbr_input.V, pbr_input.specular_occlusion), out.nvf_surface_1.a);
        }
        // Bevy's ambient specular, with the same inputs as in apply_pbr_lighting and
        // bevy_pbr::ambient::ambient_light (no lightmaps are used here). Not under Physical
        // lighting, which keeps the physical specular image-based light.
        @if(!NVF_PHYSICAL_PBR) {
            let m = pbr_input.material;
            let F0 = calculate_F0(m.base_color.rgb, m.metallic, m.reflectance);
            let NdotV = max(dot(pbr_input.N, pbr_input.V), 0.0001);
            let spec = EnvBRDFApprox(F0, F_AB(m.perceptual_roughness, NdotV));
            let spec_occlusion = saturate(dot(F0, vec3(50.0 * 0.33)));
            var ambient_spec = spec * spec_occlusion * lights.ambient_color.rgb * pbr_input.diffuse_occlusion;
            if lights.ambient_color.a < 0.0 {
                // A world view (nvforever lights.rs DISPLAY_HELPERS): the highlight Bevy added
                // took the ambient colour as linear light (`nvf_ambient_ratio`).
                ambient_spec *= pow(max(lights.ambient_color.rgb * view.exposure, vec3(1e-6)), vec3(1.2));
            }
            // Removed in full, also from a metal (metallic 1 with reflections on): the reflection
            // cube's light, where the view has one, takes the highlight's place (#2981 reflections).
            @if(!NVF_PBR_METALLIC) out.color = vec4(max(out.color.rgb - view.exposure * ambient_spec, vec3(0.0)), out.color.a);
            // NVF_PBR_METALLIC (nvf-assets authored.rs `metallic_debug`, a debug switch, not set
            // while reflections are on, which retire it): on a
            // material shaded from an authored set (emissive_rule.w), only the dielectric share
            // (1 - m) of the highlight is removed, m the sampled metallic after the terrain mix,
            // so a metal keeps its ambient highlight; m = 0 removes it all, as above. Other
            // materials remove it all.
            @if(NVF_PBR_METALLIC) let removed = select(1.0, 1.0 - saturate(m.metallic), surface.emissive_rule.w > 0.5);
            @if(NVF_PBR_METALLIC) out.color = vec4(max(out.color.rgb - view.exposure * ambient_spec * removed, vec3(0.0)), out.color.a);
        }
        // The lit colour without the hot light, for the environment map's received-light
        // debug switch below.
        @if(!NIF_SURFACE_BLEND) let lit_rgb = out.color.rgb;
        @if(!PREPASS_PIPELINE && !TONEMAP_IN_SHADER && !BLEND_MULTIPLY && !NVF_PHYSICAL_PBR) out.color = vec4(hot_light(out.color.rgb, hot_e), out.color.a);
        @if(!PREPASS_PIPELINE && !TONEMAP_IN_SHADER && !BLEND_MULTIPLY && NVF_PHYSICAL_PBR) out.color = vec4(out.color.rgb + hot_e, out.color.a);
        // Environment map (nif_material.rs NifSurface::env, env_how; docs/spec-notes/nif.md
        // §6 "Window glass and environment maps", "Environment maps on other shapes"): the
        // cube read in the view direction reflected about the normal (`env_lookup`), × the scale × the
        // mask × the distance fade, added to the lit colour. The game is Z-up and the
        // cube's faces are laid out Y-up: the game-space direction (x, y, z) is looked up
        // as (x, z, y), which from Bevy's Y-up world space (x, z, -y of the game) is
        // (x, y, -z) [hypothesis, window shapes]. env_how.x 4, every other shape by default
        // (#4392): the game-space direction as it is, Bevy's (x, -z, y) [hypothesis, from the
        // original's picture of the Goodsprings camper]; 1 flip x, 2 flip y, 3 flip z are
        // debug switches (env_map.rs Axes). A premultiplied
        // shape (a blended window shape that reflects) has its colour multiplied by its
        // alpha first, so the reflection lies over the blend whatever the alpha; a blended
        // shape is weighted by its alpha, reflection included [hypothesis]. Not in the blend
        // type (nif_surface_blend.rs): it has no environment bindings, and a shape that
        // reflects is never given it (nvforever mesh_terrain_blend.rs `material_reasons`).
        // Distance fade, under the debug switch NVF_PLAY_DEBUG_ENV_DISTANCE_FADE=1 only (off
        // by default: env z = w = 0; env_map.rs ENV_MAP_LOD1, ENV_MAP_LOD2: fEnvMapLOD1/2), linear
        // between the two by the distance from the camera to the shape node's origin (the
        // mesh instance's translation, usually the reference's; a model whose parts sit
        // under nodes of their own fades part by part) [hypothesis], in game units (the
        // world's units); worked out first, so a faded-out shape reads neither its cube
        // nor its mask.
        @if(!NIF_SURFACE_BLEND) var env_fade = 1.0;
        @if(!NIF_SURFACE_BLEND) if surface.env.x > 0.0 && surface.env.w > surface.env.z {
            let d = distance(view.world_position, get_world_from_local(in.instance_index)[3].xyz);
            env_fade = 1.0 - saturate((d - surface.env.z) / (surface.env.w - surface.env.z));
        }
        // A premultiplied environment-mapped shape (a blended window shape, or another under
        // NVF_PLAY_DEBUG_ENV_BLEND=premultiplied; env_how.w marks every env shape) has its
        // colour multiplied by its alpha whether or not it still reflects: Bevy leaves a
        // Premultiplied material's colour as it is and blends it ONE / 1 - alpha, so a
        // faded-out or zero-strength pane would otherwise draw at its full texture colour.
        @if(!NIF_SURFACE_BLEND) if surface.env_how.w > 0.5 {
            let premultiplied = (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS) == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED;
            out.color = vec4(select(out.color.rgb, out.color.rgb * out.color.a, premultiplied), out.color.a);
        }
        @if(!NIF_SURFACE_BLEND) if surface.env.x > 0.0 && env_fade > 0.0 {
            let dir = env_lookup(pbr_input.V, pbr_input.N, pbr_input.world_normal, surface.env_how.x, surface.env_how.w);
            var mask = 1.0;
            @if(VERTEX_UVS_A) if surface.env.y > 0.5 && surface.env.y < 1.5 {
                mask = env_mask_texel(in.instance_index, (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy);
            }
            @if(VERTEX_UVS_A) if surface.env.y > 1.5 {
                mask = env_mask_alpha(in.instance_index, (standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy);
            }
            var reflection = env_cube_texel(in.instance_index, dir) * surface.env.x * mask * env_fade;
            // × the scene light (env_how.y 2, the default for shapes without the window
            // flag; env_scene_light above).
            if surface.env_how.y > 1.5 {
                reflection *= env_scene_light();
            }
            // Debug switch NVF_PLAY_DEBUG_ENV_LIGHT=all|fade-flag (env_map.rs; env_how.y 1):
            // × the light the fragment receives, its lit colour's luminance over its base
            // colour's, at most 1. A rough stand-in for comparing frames, not a model of
            // the original.
            if surface.env_how.y > 0.5 && surface.env_how.y < 1.5 {
                let luma_weights = vec3(0.2126, 0.7152, 0.0722);
                reflection *= saturate(dot(lit_rgb, luma_weights) / max(dot(pbr_input.material.base_color.rgb, luma_weights), 0.02));
            }
            // Non-window environment maps (metallic weapons, armor, props: env_how.z < 0.5):
            // modulate by received fragment lighting (unless NVF_PLAY_DEBUG_ENV_LIGHT already
            // applied it above) and a Schlick-shaped Fresnel weight so dark satin/gunmetal
            // surfaces stay natural head-on and in shade instead of turning into bright chrome
            // in linear HDR space, while keeping window panes (env_how.z >= 0.5) bright [design].
            if surface.env_how.z < 0.5 {
                let ndotv = max(dot(pbr_input.N, pbr_input.V), 0.0001);
                let fresnel_w = select(0.18 + 0.82 * pow(1.0 - ndotv, 3.0), 0.08 + 0.92 * pow(1.0 - ndotv, 4.0), surface.env.y < 0.5);
                if surface.env_how.y > 0.5 && surface.env_how.y < 1.5 {
                    reflection *= fresnel_w;
                } else {
                    let luma_w = vec3(0.2126, 0.7152, 0.0722);
                    let recv = clamp(dot(lit_rgb, luma_w) / max(dot(pbr_input.material.base_color.rgb, luma_w), 0.04), 0.02, 1.0);
                    reflection *= recv * fresnel_w;
                }
            }
            @if(NVF_OUTFIT && NVF_PHYSICAL_PBR) if surface.emissive_rule.w < 0.5 && surface.terrain.z >= 2.5 {
                reflection *= 0.25;
            }
            @if(!NVF_OUTFIT && NVF_PHYSICAL_PBR) if surface.emissive_rule.w < 0.5 && surface.env_how.z < 0.5 && world_synth_metal > 0.15 {
                reflection *= mix(1.0, 0.25, saturate(world_synth_metal * 1.4));
            }
            out.color = vec4(out.color.rgb + reflection, out.color.a);
        }
    } else {
        out.color = pbr_input.material.base_color;
        // An unlit shape with a non-black emissive colour is drawn at its emissive light:
        // surface colour × emissive colour (a display colour, nif_spawn.rs
        // `shape_emissive`) × emissive multiplier, so a warm colour tints a white glow
        // texture (Dead Money's lantern glow) and neon authored at multiplier 25
        // (Gomorrah's tubes) burns far brighter than white and glows in an HDR view, as in
        // the original's frames. A black emissive colour leaves the surface colour
        // [hypothesis from the original's frames, nif.md §6 "Emissive colour of unlit
        // shapes"]. Without the light glow (tonemapped in the shader) it is never
        // brighter than the surface colour.
        @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY) let unlit_e = pbr_input.material.emissive.rgb;
        @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY) if any(unlit_e > vec3(0.0)) {
            @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && TONEMAP_IN_SHADER) out.color = vec4(min(unlit_e, out.color.rgb), out.color.a);
            // Opaque solid emitters burn as hot sources; authored cut-out signs (emissive_rule.y)
            // keep their texture on the plain path [hypothesis, nif.md §6 "Unlit shapes that
            // are pictures, and cut-out signs"];
            // glows and beams that blend or add over the frame stay soft (hot_light), or a
            // lamp's glow card burns into a hard disc on the wall behind it.
            @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !TONEMAP_IN_SHADER) let unlit_blend = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
            @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !TONEMAP_IN_SHADER) if surface.emissive_rule.y > 0.0 || unlit_blend == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD || unlit_blend == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND || unlit_blend == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED {
                out.color = vec4(unlit_e, out.color.a);
            } else {
                out.color = vec4(hot_light(vec3(0.0), unlit_e), out.color.a);
            }
        }
    }
    @if(!PREPASS_PIPELINE) out.color = vec4(mix(out.color.rgb, surface.holes_edge.rgb, holes_band), out.color.a);
    // Physical lighting: a blended unlit colour is scaled before the fog and tonemapping
    // (the original-look order scales it after them, below).
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && NVF_PHYSICAL_PBR) let blend_mode = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && NVF_PHYSICAL_PBR) if blend_mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = vec4(out.color.rgb * blend_colour_scale(out.color.a), out.color.a);
    }
    // The colour is a factor, not light: no fog and no tonemapping. Bevy's multiply blend
    // is destination × colour + destination × (1 − alpha), so the colour is premultiplied
    // as bevy_pbr::pbr_functions::premultiply_alpha does. Under Physical lighting the
    // factor goes towards 1 with the fog's transmittance, so grime and occlusion decals
    // recede behind fog instead of showing through it.
    @if(!PREPASS_PIPELINE && BLEND_MULTIPLY) var factor = multiply_factor(out.color.rgb, multiply_emissive);
    @if(!PREPASS_PIPELINE && BLEND_MULTIPLY && DISTANCE_FOG && NVF_PHYSICAL_PBR) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT) != 0u {
        let fog_black = apply_fog(fog, vec4(0.0, 0.0, 0.0, 1.0), pbr_input.world_position.xyz, view.world_position.xyz, pbr_input.frag_coord.xy).rgb;
        let fog_white = apply_fog(fog, vec4(1.0, 1.0, 1.0, 1.0), pbr_input.world_position.xyz, view.world_position.xyz, pbr_input.frag_coord.xy).rgb;
        let transmittance = saturate(fog_white - fog_black);
        factor = mix(vec3(1.0), factor, transmittance);
    }
    @if(!PREPASS_PIPELINE && BLEND_MULTIPLY) out.color = vec4(factor * out.color.a, out.color.a);
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && BLEND_PREMULTIPLIED_ALPHA) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS) == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        // Additive: fog (and, in views without HDR, the tonemapping) on the colour at
        // alpha 1, which Bevy's premultiplying leaves as it is with alpha 0; then the
        // display-value sum over the opaque frame behind (the anchor in nif_material.rs
        // keeps Bevy's copy of it in every view). A ONE / ONE shape adds its colour whole,
        // faded only by the view-angle falloff.
        let add_a = select(out.color.a, falloff, surface.add_whole > 0.5);
        // [design, #6502] NVF_BLENDED: nothing to add (no alpha to add by, or the lit colour
        // exactly black, which fogs to black less fogged black, 0): dropped before the fog,
        // the read of the frame behind and the display sum, lit shapes included. Not with soft
        // edges or the Pip-Boy screen, whose alpha below is not 0 (the frame would be scaled).
        @if(NVF_BLENDED && !SOFT_EDGES && !PREPASS_COVERAGE && !PIPBOY_SCREEN) if add_a <= 0.0 || all(out.color.rgb == vec3(0.0)) {
            discard;
        }
        // Fog takes the added light away and adds no fog colour of its own: the frame
        // behind is already fogged. Bevy's fog is colour × k + fog term, so the added
        // light is the fogged colour less the fogged black (nif_material.rs
        // `fogged_addition`; nif.md §6 "Additive blend", "Fog on added light", #2435).
        // Fogged as a surface, black vertex colour still added the room's fog colour, and
        // a ONE / ONE glow card with no texture (Gomorrah's wall sconces) was a flat,
        // hard-edged board of fog colour.
        var fogged = main_pass_post_lighting_processing(pbr_input, vec4(out.color.rgb, 1.0)).rgb;
        // [design, #6502] Black through the post-lighting step stays exactly black where the
        // shape takes no fog (its flag clear), the step does not tonemap and dither (no HDR:
        // TONEMAP_IN_SHADER) and no occlusion debug view can draw over it (its hook in the step,
        // NVF_AMBIENT_OCCLUSION): there the second run is skipped and fogged_addition's
        // subtraction of 0 is the hold at 0 alone, the same numbers.
        @if(TONEMAP_IN_SHADER || NVF_AMBIENT_OCCLUSION) let black_moves = true;
        @if(!TONEMAP_IN_SHADER && !NVF_AMBIENT_OCCLUSION) let black_moves = (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT) != 0u;
        if black_moves {
            let fogged_black = main_pass_post_lighting_processing(pbr_input, vec4(0.0, 0.0, 0.0, 1.0));
            fogged = fogged_addition(fogged, fogged_black.rgb);
        } else {
            fogged = max(fogged, vec3(0.0));
        }
        @if(!ADD_LINEAR) let behind = textureSampleLevel(view_transmission_texture, view_transmission_sampler, transmission_uv(frag_coord_to_uv(in.position.xy)), 0.0).rgb;
        @if(!ADD_LINEAR && !NVF_ADD_SHOW_COPY) out.color = vec4(add_display(fogged, add_a, behind), 0.0);
        // The developer aid NVF_ADD_DISPLAY=copy (nif_material.rs `AddDisplayAid`, #6248): the
        // copy of the frame read above in place of the frame, at alpha 1 (the premultiplied
        // blend then keeps none of the frame). A copy that matches the frame leaves the shape
        // unseen; one that does not shows what it holds.
        @if(!ADD_LINEAR && NVF_ADD_SHOW_COPY) out.color = vec4(behind, 1.0);
        // NifSurface::add_linear: the colour added as it is, in linear light.
        @if(ADD_LINEAR) out.color = vec4(fogged * saturate(add_a), 0.0);
    } else {
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    }
    // NifSurface::pipboy_screen: linear red's ceiling, fitted so a bar's red stays near the
    // original's 206 (nvf-play pipboy/device_screen.rs). Before the post-lighting step, which
    // tone maps here when the view has no HDR (the Glow setting off).
    @if(PIPBOY_SCREEN) out.color.r = min(out.color.r, 0.67);
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !BLEND_PREMULTIPLIED_ALPHA && (!NVF_SKIN_SSS || !NVF_SKIN_SPLIT)) out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    // [design, #6854] The screen-space skin split (nvforever sss/hook.rs `SKIN_MARK_TEXT`, the
    // mark alpha -1 that only its lighting writes): the colour here is the skin's diffuse
    // share with its post-scatter colour divided out, which the pass multiplies back in and
    // adds the specular light to (sss_screen.wesl `blur_v`). The fog goes on the whole colour
    // and on the specular light, and the diffuse share leaves as their difference
    // (nvforever sss.wesl `nvf_skin_split_fogged`), so the fog is applied once, to the
    // recombined colour, and never multiplied by the skin's colour. A fragment without the
    // mark (an unlit one) takes the step as above. The step here is the fog (and the
    // occlusion debug view, a constant the difference keeps, though the pass still
    // multiplies it by the hairline's shade beside hair): the split never runs with tone
    // mapping or dithering in the shader (nif_material.rs `skin_split_applies` excludes
    // TONEMAP_IN_SHADER), which the difference would not undo.
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !BLEND_PREMULTIPLIED_ALPHA && NVF_SKIN_SSS && NVF_SKIN_SPLIT) if out.color.a < -0.5 {
        let skin_whole = main_pass_post_lighting_processing(pbr_input, vec4(out.color.rgb * nvf_skin_split_post + nvf_skin_split_spec, 1.0)).rgb;
        let skin_spec = main_pass_post_lighting_processing(pbr_input, vec4(nvf_skin_split_spec, 1.0)).rgb;
        out.color = vec4(nvf_skin_split_fogged(pbr_input.frag_coord, skin_whole, skin_spec), out.color.a);
    } else {
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    }
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !NVF_PHYSICAL_PBR) let blend_mode = pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !NVF_PHYSICAL_PBR) if blend_mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = vec4(out.color.rgb * blend_colour_scale(out.color.a), out.color.a);
    }
    // Every lit alpha-blended shape, glass and any other (nif_material.rs
    // LIT_BLEND_DISPLAY_DEF, which leaves out hair, landscape layers and the Pip-Boy screen;
    // only glass was checked in frames): the same factor, so lit
    // glass over a dark room is not the pale film Bevy's linear blend makes of it
    // [hypothesis, docs/spec-notes/nif.md §6 "Alpha blend of lit glass", #5910].
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && !NVF_PHYSICAL_PBR && NVF_LIT_BLEND_DISPLAY) if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = vec4(out.color.rgb * blend_colour_scale(out.color.a), out.color.a);
    }
    // NifSurface::pipboy_screen: the mark that keeps these pixels out of the image-space grade
    // (imagespace.wesl SCREEN_MARK).
    @if(PIPBOY_SCREEN) out.color.a = 0.25;
    @if(!PREPASS_PIPELINE && !BLEND_MULTIPLY && SOFT_EDGES) out.color.a = edge;
    // NVF_PBR_VIEW: the input taken above in place of the colour; alpha, discards, coverage
    // and depth as drawn. A premultiplied (additive) draw adds it by its alpha, a multiplied
    // one by white: effects fade out of the view.
    @if(NVF_PBR_VIEW && !PREPASS_PIPELINE && !BLEND_MULTIPLY && !BLEND_PREMULTIPLIED_ALPHA) out.color = vec4(pbr_view, out.color.a);
    @if(NVF_PBR_VIEW && !PREPASS_PIPELINE && !BLEND_MULTIPLY && BLEND_PREMULTIPLIED_ALPHA) out.color = vec4(pbr_view * out.color.a, out.color.a);
    @if(NVF_PBR_VIEW && !PREPASS_PIPELINE && BLEND_MULTIPLY) out.color = vec4(vec3(out.color.a), out.color.a);
    // The RT effects' spike (above): the ray's answer in place of the surface's colour.
    @if(NVF_RT_SPIKE && !PREPASS_PIPELINE) out.color = vec4(nvf_rt_spike(in.position.xy), out.color.a);
    // [design, Phase G2] Full G-buffer targets for every opaque main-pass NIF (preserving any
    // reflection cube mark/weight written above on reflective authored materials).
    @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) {
        var nvf_flags = FLAG_VALID;
        @if(NVF_SKIN_SSS || NVF_GBUF_SKIN) nvf_flags |= FLAG_SKIN;
        @if(NVF_HAIR || NVF_GBUF_HAIR) nvf_flags |= FLAG_HAIR;
        @if(NVF_EYE || NVF_GBUF_EYE) nvf_flags |= FLAG_EYE;
        @if(FIRST_PERSON_DEPTH) nvf_flags |= FLAG_FIRST_PERSON;
        if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u || any(e.rgb > vec3(0.0)) {
            nvf_flags |= FLAG_EMISSIVE;
        }
        if out.nvf_surface_0.a == 0.0 {
            out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        }
        out.nvf_surface_1.a = nvf_surface_encode_flags(nvf_flags);
        out.nvf_surface_2 = nvf_surface_2(pbr_input.material.base_color.rgb, pbr_input.material.metallic);
    }
    // [design: approximate, #6151] The surface buffer's weight: W times what the lit colour kept
    // on its way out, the holes' edge band (mixed over it above) and the fog's share, then
    // encoded. Only where the cube was read. The fog's share is the post-lighting step on white
    // less on black (nvf_assets surface_buffer.wesl `nvf_surface_fog_share`), the step's secant
    // from black to white: exact where the step is affine in the colour, indoors (a linear mix)
    // and with the fog off; outdoors it is not (the game's fog mixes in display values, nvforever
    // fog.rs, and the aerial perspective adds a term that depends on the luminance), and the
    // secant approximates the share of the reflection's change (docs/design/graphics-enhanced.md
    // §3.28, its limits). The developer views hooked into the step's end (ambient occlusion's,
    // the RT shadows' F6, the RTGI volume's F8 other than its light view: ssao_lighting/hook.rs,
    // rt_shadows/hook.rs, rtgi_volume/hook.rs) draw a value that does not depend on the colour,
    // so white and black give the same and the share is 0: no reflection is added over those
    // views.
    @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY) if out.nvf_surface_0.a > 0.0 {
        let nvf_fog_white = main_pass_post_lighting_processing(pbr_input, vec4(1.0)).rgb;
        let nvf_fog_black = main_pass_post_lighting_processing(pbr_input, vec4(0.0, 0.0, 0.0, 1.0)).rgb;
        out.nvf_surface_1 = vec4(sqrt(saturate(out.nvf_surface_1.rgb * (1.0 - holes_band) * nvf_surface_fog_share(nvf_fog_white, nvf_fog_black))), out.nvf_surface_1.a);
    }
    return out;
}
