//! Subsurface scattering text hook in bevy_pbr's `pbr_functions` (`sss.rs`; `NVF_SSS=1`).
//! Plain text and the standard library only, so `nvf-shader-tests` composes the very
//! same edits before validating skin and foliage shaders.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
    Replace,
}

const IMPORT_ANCHOR: &str = "import bevy_render::maths::{E, powsafe};\n";
const IMPORT_TEXT: &str = "// NVForever subsurface scattering (nvforever sss.rs).
@if(NVF_SKIN_SSS) import nvforever::sss::{nvf_sss_point_skin, nvf_sss_spot_skin, nvf_sss_directional_skin};
@if(NVF_FOLIAGE_SSS) import nvforever::sss::{nvf_sss_point_foliage, nvf_sss_spot_foliage, nvf_sss_directional_foliage};
@if(NVF_SKIN_SSS && NVF_SKIN_SPLIT) import nvforever::sss::nvf_skin_last_diffuse;
@if(NVF_SKIN_SSS && ENVIRONMENT_MAP) import nvforever::sss::nvf_skin_sky;
@if(NVF_SKIN_SSS && NVF_SKIN_SPLIT) import nvforever::sss::nvf_skin_post_scatter;
@if(NVF_HAIR && NVF_SKIN_ALBEDO && DEPTH_PREPASS) import nvforever::sss::nvf_hair_mark;
@if(NVF_HAIR) import nvforever::sss::{nvf_sss_point_hair, nvf_sss_spot_hair, nvf_sss_directional_hair};
@if(NVF_OUTFIT) import nvforever::sss::{nvf_sss_point_outfit, nvf_sss_spot_outfit, nvf_sss_directional_outfit};
@if(NVF_OUTFIT && ENVIRONMENT_MAP) import nvforever::sss::nvf_outfit_sheen_sky;
";

const PHYSICAL_DIFFUSE_ANCHOR: &str = "    lighting_input.diffuse_color = diffuse_color;\n";
const PHYSICAL_DIFFUSE_SSS_TEXT: &str = "    @if(!NVF_SKIN_SSS && !NVF_FOLIAGE_SSS && !NVF_HAIR)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_SKIN_SSS)
    lighting_input.diffuse_color = vec3(0.0);
    @if(NVF_HAIR)
    lighting_input.diffuse_color = vec3(0.0);
    @if(NVF_FOLIAGE_SSS)
    lighting_input.diffuse_color = diffuse_color * 0.78;
";

const INDIRECT_RESTORE_ANCHOR: &str = "    var indirect_light = vec3(0.0f);\n";
const INDIRECT_RESTORE_TEXT: &str = "    // Restore unattenuated diffuse albedo for indirect IBL before environment_map_light.
    @if(NVF_SKIN_SSS)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_FOLIAGE_SSS)
    lighting_input.diffuse_color = diffuse_color;
    // NVF_HAIR: the strand BSDF took the direct lights; the sky's light is Bevy's again.
    @if(NVF_HAIR)
    lighting_input.diffuse_color = diffuse_color;
    @if(NVF_HAIR)
    lighting_input.F0_dielectric = calculate_F0_dielectric(reflectance);
";

const POINT_LOOP_ANCHOR: &str = "    // Point lights (direct)\n";
const FOLIAGE_WEIGHT_DISPLAY: &str = "    // NVForever subsurface scattering (nvforever sss.rs): match grass direct-light weight.
    @if(NVF_FOLIAGE_SSS)
    let nvf_sss_weight = select(1.0, pow(max(nvf_weights.y, 0.0), 2.2), nvf_display);
";
const FOLIAGE_WEIGHT_PHYSICAL: &str = "    // NVForever subsurface scattering (nvforever sss.rs): direct_light *= nvf_w.y follows below.
    @if(NVF_FOLIAGE_SSS)
    let nvf_sss_weight = 1.0;
    // NVF_SKIN_SPLIT (sss/screen.rs): the skin's diffuse light, direct and indirect, added
    // up apart from the rest, which is its specular light.
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    var nvf_skin_d_direct = vec3(0.0);
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    var nvf_skin_d_indirect = vec3(0.0);
    // NVF_HAIR: no isotropic highlight from Bevy's direct lights; the strand BSDF gives it.
    @if(NVF_HAIR)
    lighting_input.F0_dielectric = vec3(0.0);
";

/// Physical PBR: the image-based light's diffuse share (`physical_patched`; the ambient
/// occlusion hook keeps the line). On skin its normal is smoothed per channel and the oil
/// lobe reflects the sky (sss.wesl `nvf_skin_sky`); the diffuse share is skin's diffuse
/// light too (NVF_SKIN_SPLIT), the oil's reflection is specular.
const ENV_DIFFUSE_ANCHOR: &str = "    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;\n";
const ENV_DIFFUSE_SKIN_TEXT: &str = "    @if(!NVF_SKIN_SSS)
    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;
    @if(NVF_SKIN_SSS)
    let nvf_skin_sky_light = nvf_skin_sky(environment_map_lighting_input, &clusterable_object_index_ranges, found_diffuse_indirect, in.world_normal, in.material.attenuation_distance);
    @if(NVF_SKIN_SSS)
    indirect_light += environment_light.diffuse * nvf_skin_sky_light.diffuse_scale * nvf_ibl_diff_ao + nvf_skin_sky_light.sebum * nvf_ibl_spec_ao;
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    nvf_skin_d_indirect += environment_light.diffuse * nvf_skin_sky_light.diffuse_scale * nvf_ibl_diff_ao;
    @if(NVF_OUTFIT)
    indirect_light += nvf_outfit_sheen_sky(NdotV, diffuse_color, thickness, environment_light.diffuse) * nvf_ibl_diff_ao;
";

/// Physical PBR: before the display weights (`physical_patched`), the skin's specular light
/// is what is not its diffuse light, scaled as the weights scale direct and indirect light.
/// The fallback ambient that block adds is diffuse, so not in it.
const DISPLAY_WEIGHTS_ANCHOR: &str = "    if nvf_display {\n        let nvf_w = pow(max(nvf_weights, vec2(0.0)), vec2(2.2));\n";
const SKIN_SPEC_TEXT: &str = "    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_w = select(vec2(1.0), pow(max(nvf_weights, vec2(0.0)), vec2(2.2)), nvf_display);
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_spec_direct = max(direct_light - nvf_skin_d_direct, vec3(0.0)) * nvf_skin_w.y;
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_spec_indirect = max(indirect_light - nvf_skin_d_indirect, vec3(0.0)) * nvf_skin_w.x;
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    var nvf_skin_spec = nvf_skin_spec_direct + nvf_skin_spec_indirect;
";

/// Physical PBR: the skin's mark in the picture's alpha, which the screen-space scattering
/// reads and puts back to 1 (sss_screen.wesl `SKIN_MARK`): -1.0 for skin; the diffuse share is
/// written to the main target divided by its post-scatter colour (`nvf_skin_post_scatter`,
/// which keeps that colour and the full HDR RGB specular light for the fog). The material's
/// post-lighting step then fogs the recombined colour and the specular light, and writes the
/// fogged specular light to binding 52 (`nvf_skin_split_fogged`, nif_material.wesl; #6854).
const TOTAL_ANCHOR: &str = "    output_color = vec4<f32>(
        (view_bindings::view.exposure * (transmitted_light + direct_light + indirect_light)) + emissive_light,
        output_color.a
    );
";
const SKIN_MARK_TEXT: &str = "    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_spec_hdr = view_bindings::view.exposure * nvf_skin_spec;
    // The diffuse share leaves with the colour's post-scatter part divided out, which the
    // pass multiplies back in; the exact HDR RGB specular is kept for the fog, which
    // nif_material.wesl applies to both before the specular goes to binding 52
    // (sss.wesl `nvf_skin_post_scatter`, `nvf_skin_split_fogged`).
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    let nvf_skin_post = nvf_skin_post_scatter(in.frag_coord, diffuse_color, in.material.ior, nvf_skin_spec_hdr);
    @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
    output_color = vec4(max(output_color.rgb - nvf_skin_spec_hdr, vec3(0.0)) / nvf_skin_post, -1.0);
    // Hair marks its pixels for the hairline's shade on the skin beside it (sss.wesl).
    @if(NVF_HAIR && NVF_SKIN_ALBEDO && DEPTH_PREPASS)
    nvf_hair_mark(in.frag_coord);
";

const POINT_ANCHOR: &str = "        let light_contrib = lighting::point_light(light_id, &lighting_input, enable_diffuse, true);\n";
const SPOT_ANCHOR: &str = "        let light_contrib = lighting::spot_light(light_id, &lighting_input, enable_diffuse);\n";
const DIR_ANCHOR: &str = "        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);\n";

/// Clustered-light AO factor matching `ssao_lighting/hook.rs` (`POINT_LINE_HOOKED` /
/// `SPOT_LINE_HOOKED`): smoothly fades between `nvf_ao_lamps` and `nvf_ao_shadowed` by
/// `shadows::nvf_shadow_fade(light_id)` for shadow-casting lamps, in world views (`nvf_display`).
/// The game installs this hook only under Physical lighting (`sss_enabled`), where the other
/// lamps (`PHYSICAL_POINT_LINE_HOOKED`) switch to the shadowed share without the fade.
const CLUSTERED_AO_FADE: &str = "select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display)";
/// Under Physical lighting the player's flashlight takes the display sum's first-person share
/// on these terms too (#5133): `nvf_first_person_diffuse` (lights/display_shader.rs, put in
/// `PHYSICAL_HELPERS` by `physical_patched`), 0.15 on `FIRST_PERSON_DEPTH` shapes and 1
/// elsewhere. Skin's, foliage's, hair's and cloth's light from a lamp is taken as diffuse
/// light, its oil lobe and sheen included [design]. The display sum's own scale is in its
/// direct light already.
const FIRST_PERSON_SCALE: &str = " * nvf_first_person_diffuse(light_id)";

fn clustered_sss_text(kind: &str, ao_var: &str, physical: bool) -> String {
    let p = if physical { "true" } else { "false" };
    let fp = if physical { FIRST_PERSON_SCALE } else { "" };
    let hair = if physical { clustered_hair_text(kind, ao_var) } else { String::new() };
    let outfit = if physical { clustered_outfit_text(kind, ao_var) } else { String::new() };
    format!(
        "        @if(NVF_SKIN_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_skin_{ao_var}_ao = {CLUSTERED_AO_FADE};
        @if(NVF_SKIN_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_skin_{ao_var}_ao = vec3(1.0);
        @if(NVF_SKIN_SSS)
        if enable_diffuse {{
            direct_light += nvf_sss_{kind}_skin(light_id, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, nvf_display, {p}, in.material.attenuation_distance) * nvf_skin_{ao_var}_ao{fp};
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse * nvf_skin_{ao_var}_ao{fp};
        }}
        @if(NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_{ao_var}_ao = {CLUSTERED_AO_FADE};
        @if(NVF_FOLIAGE_SSS && !NVF_AMBIENT_OCCLUSION)
        let nvf_foliage_{ao_var}_ao = vec3(1.0);
        @if(NVF_FOLIAGE_SSS)
        if enable_diffuse {{
            direct_light += nvf_sss_{kind}_foliage(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, shadow, nvf_display, {p}) * nvf_sss_weight * nvf_foliage_{ao_var}_ao{fp};
        }}
{hair}{outfit}"
    )
}

/// NVF_HAIR (physical PBR only): the strand BSDF for one point or spot light, along the
/// strand tangent the fragment put in `anisotropy_T` (nif_material.wesl `hair_strand`).
fn clustered_hair_text(kind: &str, ao_var: &str) -> String {
    format!(
        "        @if(NVF_HAIR && NVF_AMBIENT_OCCLUSION)
        let nvf_hair_{ao_var}_ao = {CLUSTERED_AO_FADE};
        @if(NVF_HAIR && !NVF_AMBIENT_OCCLUSION)
        let nvf_hair_{ao_var}_ao = vec3(1.0);
        @if(NVF_HAIR)
        if enable_diffuse {{
            direct_light += nvf_sss_{kind}_hair(light_id, in.world_position.xyz, in.N, in.anisotropy_T, in.V, diffuse_color, perceptual_roughness, shadow, nvf_display) * nvf_hair_{ao_var}_ao{FIRST_PERSON_SCALE};
        }}
"
    )
}

/// NVF_OUTFIT (physical PBR only): Charlie micro-fiber cloth sheen for one point or spot
/// light, using sheen strength carried in `thickness`.
fn clustered_outfit_text(kind: &str, ao_var: &str) -> String {
    format!(
        "        @if(NVF_OUTFIT && NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_{ao_var}_ao = {CLUSTERED_AO_FADE};
        @if(NVF_OUTFIT && !NVF_AMBIENT_OCCLUSION)
        let nvf_outfit_{ao_var}_ao = vec3(1.0);
        @if(NVF_OUTFIT)
        if enable_diffuse {{
            direct_light += nvf_sss_{kind}_outfit(light_id, in.world_position.xyz, in.N, in.V, diffuse_color, thickness, shadow, nvf_display) * nvf_outfit_{ao_var}_ao{FIRST_PERSON_SCALE};
        }}
"
    )
}

fn directional_sss_text(physical: bool) -> String {
    let p = if physical { "true" } else { "false" };
    let hair = if physical {
        "        @if(NVF_HAIR)
        if enable_diffuse {
            direct_light += nvf_sss_directional_hair(i, in.N, in.anisotropy_T, in.V, diffuse_color, perceptual_roughness, shadow);
        }
"
    } else {
        ""
    };
    let outfit = if physical {
        "        @if(NVF_OUTFIT)
        if enable_diffuse {
            direct_light += nvf_sss_directional_outfit(i, in.N, in.V, diffuse_color, thickness, shadow);
        }
"
    } else {
        ""
    };
    format!(
        "        @if(NVF_SKIN_SSS)
        let nvf_skin_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_SKIN_SSS && !NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = 1.0;
        @if(NVF_SKIN_SSS && NVF_SUN_VISIBILITY)
        let nvf_skin_macro_vis = select(1.0, nvf_sun_visibility(in.world_position.xyz, (*light).direction_to_light, 1.0, view_z), ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u);
        @if(NVF_SKIN_SSS)
        if enable_diffuse {{
            direct_light += nvf_sss_directional_skin(i, in.world_position.xyz, in.N, in.world_normal, in.V, diffuse_color, lighting_input.F0_dielectric, perceptual_roughness, thickness, shadow, view_z, nvf_skin_has_shadow, nvf_skin_macro_vis, nvf_display, {p}, in.material.attenuation_distance);
            @if(NVF_SKIN_SSS && NVF_SKIN_SPLIT)
            nvf_skin_d_direct += nvf_skin_last_diffuse;
        }}
        @if(NVF_FOLIAGE_SSS)
        let nvf_fol_has_shadow = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        @if(NVF_FOLIAGE_SSS)
        var nvf_fol_shadow = shadow;
        @if(NVF_FOLIAGE_SSS)
        if nvf_fol_has_shadow {{
            let nvf_sun_pos = in.world_position + vec4<f32>((*light).direction_to_light.xyz * 6.0, 0.0);
            let nvf_sun_n = select(in.world_normal, -in.world_normal, dot(in.N, (*light).direction_to_light.xyz) < 0.0);
            var nvf_back_sh = shadows::fetch_directional_shadow(i, nvf_sun_pos, nvf_sun_n, view_z, in.frag_coord.xy) * in.directional_shadow_factor;
            @if(NVF_SUN_VISIBILITY)
            if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {{
                nvf_back_sh = nvf_sun_visibility(nvf_sun_pos.xyz, (*light).direction_to_light, nvf_back_sh, view_z);
            }}
            @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
            if !nvf_shade_override && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {{
                nvf_back_sh *= nvf_bend_shadow(in.frag_coord.xy);
            }}
            nvf_fol_shadow = max(nvf_fol_shadow, nvf_back_sh);
        }}
        @if(NVF_FOLIAGE_SSS)
        if enable_diffuse {{
            direct_light += nvf_sss_directional_foliage(i, in.N, in.V, diffuse_color, nvf_fol_shadow, nvf_display, {p}) * nvf_sss_weight;
        }}
{hair}{outfit}"
    )
}

/// Applies the `NVF_SSS=1` edits to `source` (already patched by `display_patched` or
/// `physical_patched`, plus `sun_visibility` and `ssao_lighting` hooks). Returns `None` if
/// any expected anchor is missing.
pub fn hook_patched(source: &str, physical: bool) -> Option<String> {
    let point_text = clustered_sss_text("point", "pt", physical);
    let spot_text = clustered_sss_text("spot", "sp", physical);
    let dir_text = directional_sss_text(physical);

    let mut edits: Vec<(&str, &str, Place)> = Vec::with_capacity(10);
    edits.push((IMPORT_ANCHOR, IMPORT_TEXT, Place::After));
    if physical {
        edits.push((PHYSICAL_DIFFUSE_ANCHOR, PHYSICAL_DIFFUSE_SSS_TEXT, Place::Replace));
    }
    edits.push((
        POINT_LOOP_ANCHOR,
        if physical { FOLIAGE_WEIGHT_PHYSICAL } else { FOLIAGE_WEIGHT_DISPLAY },
        Place::Before,
    ));
    edits.push((POINT_ANCHOR, &point_text, Place::After));
    edits.push((SPOT_ANCHOR, &spot_text, Place::After));
    edits.push((DIR_ANCHOR, &dir_text, Place::After));
    if physical {
        edits.push((INDIRECT_RESTORE_ANCHOR, INDIRECT_RESTORE_TEXT, Place::Before));
        edits.push((ENV_DIFFUSE_ANCHOR, ENV_DIFFUSE_SKIN_TEXT, Place::Replace));
        edits.push((DISPLAY_WEIGHTS_ANCHOR, SKIN_SPEC_TEXT, Place::Before));
        edits.push((TOTAL_ANCHOR, SKIN_MARK_TEXT, Place::After));
    }

    let mut out = String::with_capacity(source.len() + 3072);
    let mut rest = source;
    for (anchor, text, place) in edits {
        let at = rest.find(anchor)?;
        out.push_str(&rest[..at]);
        match place {
            Place::Before => {
                out.push_str(text);
                out.push_str(anchor);
            }
            Place::After => {
                out.push_str(anchor);
                out.push_str(text);
            }
            Place::Replace => out.push_str(text),
        }
        rest = &rest[at + anchor.len()..];
    }
    out.push_str(rest);
    Some(out)
}
