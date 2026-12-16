//! The RT lamp shadows' text hook in bevy_pbr's `pbr_functions` (rt_shadows.rs, slice S1b).
//! Plain text and the standard library only, so the shader compile checks
//! (engine/nvf-shader-tests) apply the very same edits. Made only in a run with the aid's `hard`
//! arm (lights.rs); every statement it adds is under `@if(NVF_RT_SHADOWS)`, and each line it
//! replaces is kept word for word under the def's absence.

/// The line of bevy_pbr's imports the hook's import goes after.
pub const IMPORT_LINE: &str = "import bevy_render::maths::{E, powsafe};\n";
pub const IMPORT_TEXT: &str = "// NVForever RT lamp shadows (nvforever rt_shadows.rs).
@if(NVF_RT_SHADOWS) import nvforever::rt_shadows::{nvf_rt_visibility, nvf_rt_slot_of, nvf_rt_debug, nvf_rt_debug_colour};
";

/// The start of `apply_pbr_lighting`'s point light loop, after `view_z` is declared
/// (ssao_lighting/hook.rs `LAMP_ANCHOR`).
pub const LAMP_ANCHOR: &str = "    // Point lights (direct)\n";
/// Before it: the slotted lamps' visibility, read once a fragment. First-person shapes never take
/// the def (nif_material.rs `traces_rt_effects`); were one to, it would read the world's texels.
pub const LAMP_TEXT: &str = "    // NVForever RT lamp shadows (nvforever rt_shadows.rs): the visibility of the view's slotted
    // lamps from its RT pass, read once.
    @if(NVF_RT_SHADOWS && !FIRST_PERSON_DEPTH)
    let nvf_rt_vis = nvf_rt_visibility(in.frag_coord.xy, -view_z);
    @if(NVF_RT_SHADOWS && FIRST_PERSON_DEPTH)
    let nvf_rt_vis = vec4<f32>(1.0);

";

/// The end of a point light's shadow lookup in the loop (the held light shadow maps' weighed
/// shadow, bevy_pbr shadows.wesl `nvf_fetch_point_shadow_weighed`).
pub const POINT_SHADOW: &str = "                shadow = shadows::nvf_fetch_point_shadow_weighed(light_id, in.world_position, in.world_normal, in.frag_coord.xy);
            }
        }
";

/// The end of a spot light's shadow lookup in the loop (the transmitted lobe's is another; the
/// weighed shadow, `nvf_fetch_spot_shadow_weighed`).
pub const SPOT_SHADOW: &str = "                shadow = shadows::nvf_fetch_spot_shadow_weighed(
                    light_id,
                    in.world_position,
                    in.world_normal,
                    view_bindings::clustered_lights.data[light_id].shadow_map_near_z,
                    in.frag_coord.xy,
                );
            }
        }
";

/// After either: a slotted lamp's ray-traced visibility on a shadow receiver, within its reach
/// and facing (`nvf_lit`, the loop's own early-out), taken with whatever shadow it had.
pub const SLOT_TEXT: &str = "        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp's ray-traced
        // visibility on a receiver.
        @if(NVF_RT_SHADOWS)
        let nvf_rt_slot = nvf_rt_slot_of(light_id);
        @if(NVF_RT_SHADOWS)
        if nvf_rt_slot < 4u && nvf_lit && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u {
            shadow = min(shadow, nvf_rt_vis[nvf_rt_slot]);
        }
";

/// The ambient occlusion's lamp factors on a point light (ssao_lighting/hook.rs
/// `POINT_LINE_HOOKED`, from its first `@if(NVF_AMBIENT_OCCLUSION)` on): the diffuse line and the
/// highlight's, each taking the shadowed lamps' factor by the light's shadow fade where its shadow
/// is looked up here, the lamps' factor elsewhere.
pub const AO_POINT: &str = "        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
";

/// The same kept without the def, and their twins where a slotted lamp on a receiver counts as a
/// shadowed lamp whose shadow has faded in fully: its ray-traced shadow keeps it out of what
/// blocks it, so it takes the shadowed lamps' share of the factor, as an ALC-shadowed lamp does.
pub const AO_POINT_HOOKED: &str = "        @if(NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp on a receiver is a
        // shadowed lamp here, its shadow in full (no ALC fade).
        @if(NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))); }
        @if(NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))))); }
";

/// As [`AO_POINT`], of a spot light.
pub const AO_SPOT: &str = "        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
";

/// As [`AO_POINT_HOOKED`], of a spot light.
pub const AO_SPOT_HOOKED: &str = "        @if(NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)); }
        // The lamp's highlight (Bevy's `direct_light` holds only that in a world view) by the
        // highlights' factor: what the line above added without it is taken back (the
        // highlight took the shadow held to 0, light_shadows.rs SHADOW_STRENGTH).
        @if(NVF_AMBIENT_OCCLUSION && !NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)))); }
        // NVForever RT lamp shadows (nvforever rt_shadows.rs): a slotted lamp on a receiver is a
        // shadowed lamp here, its shadow in full (no ALC fade).
        @if(NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))); }
        @if(NVF_AMBIENT_OCCLUSION && NVF_RT_SHADOWS)
        if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, select(shadows::nvf_shadow_fade(light_id), 1.0, nvf_rt_slot < 4u), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && ((view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u || nvf_rt_slot < 4u))))); }
";

/// The end of `main_pass_post_lighting_processing` (ssao_lighting/hook.rs `DEBUG_ANCHOR`).
pub const DEBUG_ANCHOR: &str = "    @if(PREMULTIPLY_ALPHA)\n    output_color = premultiply_alpha(pbr_input.material.flags, output_color);\n";
/// The function it must lie in.
pub const DEBUG_FUNCTION: &str = "\nfn main_pass_post_lighting_processing(";
/// Before it: the slots' debug view (F6), the colour of the visibility in place of the lit colour.
pub const DEBUG_TEXT: &str = "    // NVForever RT lamp shadows (nvforever rt_shadows.rs): the slots' debug view (F6), after
    // everything else.
    @if(NVF_RT_SHADOWS && !FIRST_PERSON_DEPTH)
    if nvf_rt_debug() {
        let nvf_rt_view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z
        ), pbr_input.world_position);
        output_color = vec4<f32>(nvf_rt_debug_colour(nvf_rt_visibility(pbr_input.frag_coord.xy, -nvf_rt_view_z)), output_color.a);
    }
";

/// Where an edit's text goes against its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
    Replace,
}

/// The edits, in the file's order, each at the first occurrence of its anchor after the last.
pub const HOOK_EDITS: [(&str, &str, Place); 7] = [
    (IMPORT_LINE, IMPORT_TEXT, Place::After),
    (LAMP_ANCHOR, LAMP_TEXT, Place::Before),
    (POINT_SHADOW, SLOT_TEXT, Place::After),
    (AO_POINT, AO_POINT_HOOKED, Place::Replace),
    (SPOT_SHADOW, SLOT_TEXT, Place::After),
    (AO_SPOT, AO_SPOT_HOOKED, Place::Replace),
    (DEBUG_ANCHOR, DEBUG_TEXT, Place::Before),
];

/// The index of the debug view's edit.
const DEBUG_EDIT: usize = 6;

/// `source` (lights.rs's patches up to the bounce light's made: the ambient occlusion's hook is
/// needed, whose names it uses) with [`HOOK_EDITS`]; `None` when an anchor is missing, or found
/// twice where once is expected, or the debug anchor lies outside
/// `main_pass_post_lighting_processing`: the caller keeps `source` and the hard arm is off.
pub fn hook_patched(source: &str) -> Option<String> {
    for anchor in [POINT_SHADOW, SPOT_SHADOW, AO_POINT, AO_SPOT] {
        if source.matches(anchor).count() != 1 {
            return None;
        }
    }
    let mut out = String::with_capacity(source.len() + 4096);
    let mut rest = source;
    for (i, (anchor, text, place)) in HOOK_EDITS.into_iter().enumerate() {
        let at = rest.find(anchor)?;
        if i == DEBUG_EDIT {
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
