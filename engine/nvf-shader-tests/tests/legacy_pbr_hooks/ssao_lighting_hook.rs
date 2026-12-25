//! The ambient occlusion's text hook in bevy_pbr's `pbr_functions` (ssao_lighting.rs module
//! notes). Plain text and the standard library only, so the shader compile checks
//! (engine/nvf-shader-tests) apply the very same edits before composing the shaders that
//! read the occlusion.

/// Where an edit's text goes against its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
    Replace,
}

/// The display-value ambient line of lights/display_shader.rs `DISPLAY_EDITS`, as it
/// stands in the patched `apply_pbr_lighting`.
pub const AMBIENT_LINE: &str = "        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion;\n";

/// The same line kept without the def, and its twin with the occlusion under it, per colour
/// channel by the multi-bounce fit with the surface's diffuse colour, the display-value
/// sum's version (ssao_lighting.wesl `nvf_ao_multibounce_display`: the factor taken as a
/// display value, the fit on its linear light [design]; `diffuse_color` is
/// `apply_pbr_lighting`'s own, declared before the lights). `-view_z`
/// is the fragment's view distance from its own world position (so the first-person arms,
/// drawn at a squeezed depth, still compare their real distance with the texels', which the
/// occlusion pass unsqueezed).
pub const AMBIENT_LINE_HOOKED: &str = "        // NVForever ambient occlusion (nvforever ssao_lighting.rs): on the display-value
        // ambient alone, never on the direct lights nor on Bevy's ambient highlight above.
        @if(!NVF_AMBIENT_OCCLUSION)
        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion;
        @if(NVF_AMBIENT_OCCLUSION)
        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion * nvf_ao_multibounce_display(nvf_ao_ambient, diffuse_color);
";

/// The start of `apply_pbr_lighting`'s point light loop, after `view_z` is declared.
pub const LAMP_ANCHOR: &str = "    // Point lights (direct)\n";

/// Once per fragment, before the light loops: the ambient's factor (the one read of the
/// occlusion texture; the ambient line below uses it) and from it the factor on the light of
/// lamps that cast no shadow here (`NVF_PLAY_DEBUG_AO_LAMPS`), `mix(1, g, w)`.
pub const LAMP_TEXT: &str = "    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the ambient's factor, read
    // once, and from it the factor on the light of lamps that cast no shadow here (1 while
    // NVF_PLAY_DEBUG_AO_LAMPS is 0). First-person shapes (the arms, the weapon, the Pip-Boy;
    // nvf_assets nif_material.rs FIRST_PERSON_DEPTH) take none: only the world is occluded.
    @if(NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    let nvf_ao_ambient = nvf_ambient_visibility(in.frag_coord.xy, -view_z);
    @if(NVF_AMBIENT_OCCLUSION && FIRST_PERSON_DEPTH)
    let nvf_ao_ambient = 1.0;
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_lamps = nvf_ao_multibounce_display(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);
    // And the factor on lamps whose shadow is looked up here: a share of it.
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_shadowed = nvf_shadowed_lamp_visibility(nvf_ao_lamps);
    // The factor on the lamps' highlights, and its share for lamps whose shadow is looked up.
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_spec = nvf_specular_visibility(nvf_ao_ambient, NdotV, roughness);
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_spec_shadowed = nvf_shadowed_lamp_visibility(vec3(nvf_ao_spec)).x;

";

/// A point light's part of the display-value sum (lights/display_shader.rs `DISPLAY_EDITS`).
pub const POINT_LINE: &str = "        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow; }\n";

/// The same kept without the def, and its twin taking the lamps' factor where the light's
/// shadow is not looked up for this fragment (the light casts none, or the surface receives
/// none: exactly the condition under which bevy_pbr leaves `shadow` at 1 above). Lights with
/// a shadow (the Pip-Boy light, flashlight.rs, the ALC shadows row's lamps) take a share of the
/// factor: their shadow already keeps their light out of the way of what blocks it, but not
/// out of the creases a shadow map does not resolve (`nvf_ao_shadowed`, ssao_lighting.rs
/// `SHADOWED_LAMPS`; until 2026-11-24 they took none). A lamp whose shadow is fading in or
/// out (the ALCS row's fade, bevy_pbr shadows.wesl `nvf_shadow_fade`) goes from the one
/// factor to the other by what is left of the fade, its highlight too: until 2026-11-24 it
/// had neither its shadow nor the full factor for the fade's length, and the creases under
/// it popped.
pub const POINT_LINE_HOOKED: &str = "        @if(!NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow; }
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): lamps without a shadow here.
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
";

/// A spot light's part of the display-value sum.
pub const SPOT_LINE: &str = "        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow; }\n";

/// As [`POINT_LINE_HOOKED`], for spot lights.
pub const SPOT_LINE_HOOKED: &str = "        @if(!NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow; }
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): lamps without a shadow here.
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
";

/// The environment map light lookup in `apply_pbr_lighting` [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl, bevy_pbr 0.20.1].
pub const ENV_LIGHT_LINE: &str = "    let environment_light = environment_map::environment_map_light(
        environment_map_lighting_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
";

/// The same kept without the def, and its twin under `NVF_AMBIENT_OCCLUSION` that scales
/// `environment_light.diffuse` and `environment_light.specular` by `nvf_ao_spec` (the
/// highlights' specular occlusion, `nvf_specular_visibility`; not the multi-bounce fit) in
/// display-value lighting, without altering `diffuse_occlusion` or `specular_occlusion` or
/// touching `lights/reflection_gate.rs`'s anchors. In display-value lighting
/// `lighting_input.diffuse_color` is zeroed (`lights/display_shader.rs`), so `kD == 0` in
/// `environment_map.wesl` and `.diffuse` holds only multi-scatter specular energy
/// (`FmsEms * irradiance`); scaling both terms by `nvf_ao_spec` matches the lamp highlights'
/// specular AO treatment. The factor on `.specular` is also kept for the thin surface buffer's
/// writer (ssao_lighting.wesl `nvf_cube_spec_ao`, #6151), whose weight W must take the same.
pub const ENV_LIGHT_HOOKED: &str = "    @if(!NVF_AMBIENT_OCCLUSION)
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
";

/// The end of `main_pass_post_lighting_processing`: after the fog, the tonemapping in the
/// shader and the dither, before the alpha is premultiplied.
pub const DEBUG_ANCHOR: &str = "    @if(PREMULTIPLY_ALPHA)\n    output_color = premultiply_alpha(pbr_input.material.flags, output_color);\n";

/// The function [`DEBUG_ANCHOR`] must lie in.
pub const DEBUG_FUNCTION: &str = "\nfn main_pass_post_lighting_processing(";

/// The debug view (`NVF_PLAY_DEBUG_AO=view-lighting`): the factor this fragment's ambient
/// took, drawn in place of the lit colour at the very end of the material's colour (after
/// whatever the material did to the lit colour, the fog and the dither), so what is seen is
/// exactly what `nvf_ambient_visibility` gave the fragment: the same position, the same
/// distance (`view_z` as `apply_pbr_lighting` forms it).
pub const DEBUG_TEXT: &str = "    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the debug view draws the
    // factor this fragment's ambient light took, after everything else (first-person shapes
    // take none and keep their colour).
    @if(NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    if nvf_ao_debug() {
        let nvf_view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z
        ), pbr_input.world_position);
        output_color = vec4<f32>(vec3<f32>(nvf_ambient_visibility(pbr_input.frag_coord.xy, -nvf_view_z)), output_color.a);
    }
";

/// The hook in bevy_pbr's `pbr_functions` [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl (bevy_pbr 0.20.1) with lights.rs
/// `DISPLAY_EDITS` (and, in the game, sun_visibility.rs `HOOK_EDITS`) made; the tests apply
/// them to that file], in order, each at the first occurrence of its anchor after the last
/// edit: (anchor, text, where the text goes). Deliberately left alone: Bevy's
/// `ambient::ambient_light` call and `let diffuse_occlusion = in.diffuse_occlusion;`, since
/// the NIF and terrain shaders subtract exactly that ambient highlight using the
/// un-occluded `diffuse_occlusion` (nvf_assets nif_material.wesl, terrain.wesl), and an
/// occluded highlight would be over-subtracted there; the directional lights (the sun, the
/// moon, an interior's directional light) and every light's specular part (Bevy's
/// `direct_light`).
pub const HOOK_EDITS: [(&str, &str, Place); 7] = [
    (
        "import bevy_render::maths::{E, powsafe};\n",
        "// NVForever ambient occlusion (nvforever ssao_lighting.rs).
@if(NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_display, nvf_ao_multibounce_linear, nvf_lamp_visibility, nvf_shadowed_lamp_visibility, nvf_specular_visibility};
@if(NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;
",
        Place::After,
    ),
    (LAMP_ANCHOR, LAMP_TEXT, Place::Before),
    (POINT_LINE, POINT_LINE_HOOKED, Place::Replace),
    (SPOT_LINE, SPOT_LINE_HOOKED, Place::Replace),
    (ENV_LIGHT_LINE, ENV_LIGHT_HOOKED, Place::Replace),
    (AMBIENT_LINE, AMBIENT_LINE_HOOKED, Place::Replace),
    (DEBUG_ANCHOR, DEBUG_TEXT, Place::Before),
];

/// The index in [`HOOK_EDITS`] of the debug view's edit.
pub const DEBUG_EDIT: usize = 6;

/// The point light line of lights/display_shader.rs `PHYSICAL_EDITS` (the light's whole
/// linear contribution, diffuse and highlight together), with its gate: first-person shapes
/// keep #5133's flashlight line, where the occlusion is 1 anyway.
pub const PHYSICAL_POINT_LINE: &str = "        @if(!FIRST_PERSON_DEPTH)\n        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_point\n";

/// The same kept without the def, and its twin taking the lamps' factor in a world view: the
/// whole factor where the light's shadow is not looked up for this fragment, the share of it
/// (`nvf_ao_shadowed`, `SHADOWED_LAMPS`) where it is, as [`POINT_LINE_HOOKED`]. Outside a world
/// view (`nvf_display` false: the Pip-Boy, the scopes, the minigames) the light stays whole.
/// The physical loop adds a lamp's diffuse light and highlight as one, so its highlight takes
/// the diffuse factor here, not `nvf_specular_visibility` [design].
pub const PHYSICAL_POINT_LINE_HOOKED: &str = "        @if(!FIRST_PERSON_DEPTH && !NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_point
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): the lamps' factor, a share of it with a shadow here.
        @if(!FIRST_PERSON_DEPTH && NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0) * select(vec3(1.0), select(nvf_ao_lamps, nvf_ao_shadowed, (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u), nvf_display);
";

/// The spot light line of lights/display_shader.rs `PHYSICAL_EDITS`.
pub const PHYSICAL_SPOT_LINE: &str = "        @if(!FIRST_PERSON_DEPTH)\n        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_spot\n";

/// As [`PHYSICAL_POINT_LINE_HOOKED`], for spot lights.
pub const PHYSICAL_SPOT_LINE_HOOKED: &str = "        @if(!FIRST_PERSON_DEPTH && !NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_spot
        // NVForever ambient occlusion (nvforever ssao_lighting.rs): the lamps' factor, a share of it with a shadow here.
        @if(!FIRST_PERSON_DEPTH && NVF_AMBIENT_OCCLUSION)
        direct_light += light_contrib * max(shadow, 0.0) * select(vec3(1.0), select(nvf_ao_lamps, nvf_ao_shadowed, (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u), nvf_display);
";

/// Once per fragment, before the light loops, under Physical lighting: the local occlusion,
/// the sky visibility and the sun's contact shadow from one read of the occlusion texture
/// (ssao_lighting.wesl `nvf_physical_occlusion`, the channels ssao.wesl packs under the row),
/// and from the local occlusion the lamps' factors as in [`LAMP_TEXT`], but by the plain fit
/// on linear light (`nvf_ao_multibounce_linear`): this loop adds linear light, not a display
/// value, so the factor is not decoded first. The sky's light and the fallback ambient below
/// take the same fit.
pub const PHYSICAL_LAMP_TEXT: &str = "    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the local occlusion, the sky
    // visibility and the sun's contact shadow, read once (first-person shapes take 1).
    @if(NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    let nvf_ao_phys = nvf_physical_occlusion(in.frag_coord.xy, -view_z);
    @if(NVF_AMBIENT_OCCLUSION && FIRST_PERSON_DEPTH)
    let nvf_ao_phys = vec3<f32>(1.0);
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_ambient = nvf_ao_phys.x;
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_sky_vis = nvf_ao_phys.y;
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_sun_contact = nvf_ao_phys.z;
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_lamps = nvf_ao_multibounce_linear(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ao_shadowed = nvf_shadowed_lamp_visibility(nvf_ao_lamps);

";

/// The directional light's shadow line in `apply_pbr_lighting` [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl, the directional loop].
pub const PHYSICAL_CONTACT_ANCHOR: &str = "            shadow *= in.directional_shadow_factor;\n";

/// The sun's screen-space contact shadow on the primary key directional light (the outdoor
/// sun or moon, or an interior's key light — marked by `NvfPrimaryKeyLight` / bit 5, #6217,
/// never assuming index 0) in a world view.
pub const PHYSICAL_CONTACT_SHADOW_TEXT: &str = "            // NVForever sun contact shadow (nvforever ssao_lighting.rs, Physical lighting).
            @if(NVF_AMBIENT_OCCLUSION)
            if (((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT) != 0u && nvf_display) { shadow *= nvf_sun_contact; }
";

/// The image-based light's occlusion lines of lights/display_shader.rs `PHYSICAL_EDITS`.
pub const PHYSICAL_IBL_AO_ANCHOR: &str = "    let nvf_ibl_diff_ao = diffuse_occlusion; // nvf_physical_ibl_diff_ao
    let nvf_ibl_spec_ao = specular_occlusion; // nvf_physical_ibl_spec_ao
";

/// The sky's light on a surface takes the local occlusion with the multi-bounce fit times
/// the sky visibility's factor (`mix(0.28, 1, sky)`: a fully hidden sky leaves 28 % [design,
/// tuned by eye on #3828's branch]), and its reflection Lagarde and de Rousiers' specular
/// occlusion of the same (lights/display_shader.rs `nvf_specular_ao`), whose factor beside the
/// specular occlusion is also kept for the thin surface buffer's writer (ssao_lighting.wesl
/// `nvf_cube_spec_ao`, #6151), whose weight W must take the same.
pub const PHYSICAL_IBL_AO_HOOKED: &str = "    @if(!NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_diff_ao = diffuse_occlusion; // nvf_physical_ibl_diff_ao
    @if(!NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_spec_ao = specular_occlusion; // nvf_physical_ibl_spec_ao
    // NVForever ambient occlusion (nvforever ssao_lighting.rs): the local occlusion (multi-bounce) and the sky visibility on the sky's light and reflection.
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_sky_factor = mix(0.28, 1.0, clamp(nvf_sky_vis, 0.0, 1.0));
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_diff_ao = diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_ibl_sky_factor, diffuse_color);
    @if(NVF_AMBIENT_OCCLUSION)
    nvf_cube_spec_ao = nvf_specular_ao(NdotV, nvf_ao_ambient * nvf_ibl_sky_factor, roughness);
    @if(NVF_AMBIENT_OCCLUSION)
    let nvf_ibl_spec_ao = specular_occlusion * nvf_cube_spec_ao;
";

/// The fallback linear ambient line of lights/display_shader.rs `PHYSICAL_EDITS` (a view
/// without the sky's environment map).
pub const PHYSICAL_AMBIENT_LINE: &str = "            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion; // nvf_physical_fallback_ambient\n";

/// The same kept without the def, and its twin with the occlusion as on the sky's light.
pub const PHYSICAL_AMBIENT_LINE_HOOKED: &str = "            // NVForever ambient occlusion (nvforever ssao_lighting.rs): on the fallback linear
            // ambient alone, never on the directional lights nor on Bevy's ambient highlight.
            @if(!NVF_AMBIENT_OCCLUSION)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion; // nvf_physical_fallback_ambient
            @if(NVF_AMBIENT_OCCLUSION)
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * mix(0.28, 1.0, clamp(nvf_sky_vis, 0.0, 1.0)), diffuse_color);
";

/// Under Physical lighting, steer sky/ground IBL along the GTAO bent normal (weighted by the
/// occlusion, ssao_lighting.wesl `nvf_physical_bent_normal`). `R` itself is kept, but Bevy's
/// specular lookup direction mixes the normal with `R` by smoothness
/// (environment_map.wesl `radiance_sample_direction`), so rough reflections bend too.
pub const PHYSICAL_ENV_LIGHT_HOOKED: &str = "    @if(!NVF_AMBIENT_OCCLUSION)
    let environment_light = environment_map::environment_map_light(
        environment_map_lighting_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
    // NVForever ambient occlusion (nvforever ssao_lighting.rs, Physical lighting): the sky's
    // image-based light looked up along the GTAO bent normal where the surface is occluded.
    // R is kept, but the specular lookup turns the normal toward R by smoothness
    // (radiance_sample_direction), so rough reflections bend with it; smooth ones keep R.
    @if(NVF_AMBIENT_OCCLUSION)
    var nvf_bent_ibl_input = *environment_map_lighting_input;
    @if(NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH)
    if nvf_display {
        nvf_bent_ibl_input.layers[LAYER_BASE].N = nvf_physical_bent_normal(
            in.frag_coord.xy,
            -view_z,
            nvf_bent_ibl_input.layers[LAYER_BASE].N,
        );
    }
    @if(NVF_AMBIENT_OCCLUSION)
    let environment_light = environment_map::environment_map_light(
        &nvf_bent_ibl_input,
        &clusterable_object_index_ranges,
        found_diffuse_indirect,
    );
";

/// The hook for Physical lighting's light loop (lights/display_shader.rs `physical_patched`,
/// and in the game the sun visibility's hook, made), as [`HOOK_EDITS`] for the display-value
/// one: carried over from #3828's branch (its split, part 2, #4287).
pub const PHYSICAL_HOOK_EDITS: [(&str, &str, Place); 9] = [
    (
        "import bevy_render::maths::{E, powsafe};\n",
        "// NVForever ambient occlusion (nvforever ssao_lighting.rs).
@if(NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_linear, nvf_lamp_visibility, nvf_physical_bent_normal, nvf_physical_occlusion, nvf_shadowed_lamp_visibility};
@if(NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;
",
        Place::After,
    ),
    (LAMP_ANCHOR, PHYSICAL_LAMP_TEXT, Place::Before),
    (PHYSICAL_POINT_LINE, PHYSICAL_POINT_LINE_HOOKED, Place::Replace),
    (PHYSICAL_SPOT_LINE, PHYSICAL_SPOT_LINE_HOOKED, Place::Replace),
    (PHYSICAL_CONTACT_ANCHOR, PHYSICAL_CONTACT_SHADOW_TEXT, Place::After),
    (ENV_LIGHT_LINE, PHYSICAL_ENV_LIGHT_HOOKED, Place::Replace),
    (PHYSICAL_IBL_AO_ANCHOR, PHYSICAL_IBL_AO_HOOKED, Place::Replace),
    (PHYSICAL_AMBIENT_LINE, PHYSICAL_AMBIENT_LINE_HOOKED, Place::Replace),
    (DEBUG_ANCHOR, DEBUG_TEXT, Place::Before),
];

/// The index in [`PHYSICAL_HOOK_EDITS`] of the debug view's edit.
pub const PHYSICAL_DEBUG_EDIT: usize = 8;

fn apply_edits(source: &str, edits: &[(&str, &str, Place)], debug_edit: usize) -> Option<String> {
    let mut out = String::with_capacity(source.len() + 2048);
    let mut rest = source;
    for (i, &(anchor, text, place)) in edits.iter().enumerate() {
        let at = rest.find(anchor)?;
        if i == debug_edit {
            let head = &rest[..at];
            if !head.rfind("\nfn ").is_some_and(|f| head[f..].starts_with(DEBUG_FUNCTION)) {
                return None;
            }
        }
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

/// `source` (lights.rs's display-value patch, and in the game the sun visibility's hook,
/// made) with [`HOOK_EDITS`]; `None` when an anchor is missing or the debug view's anchor
/// is not in `main_pass_post_lighting_processing` (Bevy or the display patch changed), and
/// the caller keeps `source`.
pub fn hook_patched(source: &str) -> Option<String> {
    apply_edits(source, &HOOK_EDITS, DEBUG_EDIT)
}

/// `source` (lights/display_shader.rs `physical_patched`, and in the game the sun
/// visibility's hook, made) with [`PHYSICAL_HOOK_EDITS`]; `None` as for [`hook_patched`].
pub fn physical_hook_patched(source: &str) -> Option<String> {
    apply_edits(source, &PHYSICAL_HOOK_EDITS, PHYSICAL_DEBUG_EDIT)
}
