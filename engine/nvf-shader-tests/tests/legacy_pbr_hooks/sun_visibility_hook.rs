//! sun_visibility.rs's hook (frozen copy, #6219).
/// The hook in bevy_pbr's `apply_pbr_lighting` [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl (bevy_pbr 0.20.1) with lights.rs
/// `DISPLAY_EDITS` made; the tests here apply both to that file], in order, each at the first
/// occurrence of its anchor after the last edit: (anchor, text, where the text goes).
/// Every statement it adds is under `@if(NVF_SUN_VISIBILITY)`, and the fog block is kept
/// word for word under `@if(DISTANCE_FOG && !NVF_SUN_VISIBILITY)`, so without the shader
/// def the text a pipeline compiles is the display-value patch's.
pub const HOOK_EDITS: [(&str, &str, Place); 6] = [
    (
        "import bevy_render::maths::{E, powsafe};\n",
        "// NVForever sun visibility (nvforever sun_visibility.rs).
@if(NVF_SUN_VISIBILITY) import nvforever::sun_visibility::{nvf_sun_visibility, nvf_sun_visibility_parts, nvf_sun_debug_value, nvf_sun_debug_mode};
",
        Place::After,
    ),
    (
        "    // directional lights (direct)\n",
        "    // NVForever sun visibility: what the debug view shows (nvforever sun_visibility.rs).
    @if(NVF_SUN_VISIBILITY)
    var nvf_sun_debug = 1.0;

",
        Place::Before,
    ),
    (
        "        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);\n",
        "        // NVForever sun visibility (nvforever sun_visibility.rs): the outdoor sun's shadow
        // becomes V = K * Vsolid, outside the shadow-receiver condition, so that receivers
        // and non-receivers (leaves, tree cards, water) alike take the clouds and terrain.
        @if(NVF_SUN_VISIBILITY)
        if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            let nvf_parts = nvf_sun_visibility_parts(in.world_position.xyz, (*light).direction_to_light, shadow, view_z);
            nvf_sun_debug = nvf_sun_debug_value(nvf_parts);
            shadow = nvf_parts.w;
        }
",
        Place::Before,
    ),
    (
        "        let transmitted_light_contrib =\n            lighting::directional_light(i, &transmissive_lighting_input, enable_diffuse);\n",
        "        // NVForever sun visibility: the transmitted lobe takes it too.
        @if(NVF_SUN_VISIBILITY)
        if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            transmitted_shadow = nvf_sun_visibility(diffuse_transmissive_lobe_world_position.xyz, (*light).direction_to_light, transmitted_shadow, view_z);
        }
",
        Place::Before,
    ),
    (
        "    return output_color;\n}\n",
        "    // NVForever sun visibility: the debug view draws the factor alone.
    @if(NVF_SUN_VISIBILITY)
    if nvf_sun_debug_mode() != 0u {
        output_color = vec4<f32>(vec3<f32>(nvf_sun_debug), output_color.a);
    }

",
        Place::Before,
    ),
    (FOG_BLOCK, FOG_BLOCK_HOOKED, Place::Replace),
];

/// Where an edit's text goes against its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
    Replace,
}

/// `main_pass_post_lighting_processing`'s fog [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl, bevy_pbr 0.20.1].
const FOG_BLOCK: &str = "    @if(DISTANCE_FOG)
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
";

/// The same, left out while the sun visibility's debug view is drawn.
const FOG_BLOCK_HOOKED: &str = "    @if(DISTANCE_FOG && !NVF_SUN_VISIBILITY)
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
";

/// `source` (lights.rs's display-value patch made) with [`HOOK_EDITS`]; `None` when an
/// anchor is missing (Bevy changed), and the caller keeps `source`.
pub fn hook_patched(source: &str) -> Option<String> {
    let mut out = String::with_capacity(source.len() + 4096);
    let mut rest = source;
    for (anchor, text, place) in HOOK_EDITS {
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

