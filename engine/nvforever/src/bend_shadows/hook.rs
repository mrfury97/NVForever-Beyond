//! The Bend screen-space shadows text hook in `bevy_pbr`'s `pbr_functions.wesl`.
//!
//! Kept for reference; the production hooks now live directly in vendored
//! `engine/vendor/bevy_pbr/src/render/pbr_functions.wesl` guarded by `@if(NVF_BEND_SHADOWS)`.
#![allow(dead_code)]

/// Where an edit's text goes against its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
}

const IMPORT_ANCHOR: &str = "import bevy_render::maths::{E, powsafe};\n";
const IMPORT_TEXT: &str = "// NVForever Bend screen-space shadows (nvforever bend_shadows.rs).
@if(NVF_BEND_SHADOWS) import nvforever::bend_shadows_lighting::{nvf_bend_shadow, nvf_bend_debug_texel};
";

/// Right before `lighting::directional_light` in `apply_pbr_lighting`: applies Bend's
/// screen-space shadow to the outdoor sun (outside `MESH_FLAGS_SHADOW_RECEIVER_BIT`, so
/// terrain, meshes, clutter, decals, and grass all receive it, while squeezed first-person
/// shapes skip it).
const DIRECTIONAL_ANCHOR: &str = "        var light_contrib = lighting::directional_light(i, &lighting_input, enable_diffuse);\n";
const DIRECTIONAL_TEXT: &str = "        // NVForever Bend screen-space shadows (nvforever bend_shadows.rs): full-res
        // wave-parallel screen-space shadow on the outdoor sun, skipped on first-person shapes.
        @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
        if !nvf_shade_override && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
            shadow *= nvf_bend_shadow(in.frag_coord.xy);
        }
";

/// Under Physical PBR, `ssao_lighting/hook.rs` injects a short half-res 12-step sun contact
/// shadow. Guard it with `!NVF_BEND_SHADOWS` so Bend SSS replaces it instead of double-darkening.
const PHYSICAL_SUN_CONTACT_OLD: &str = "            // NVForever sun contact shadow (nvforever ssao_lighting.rs, Physical lighting).
            @if(NVF_AMBIENT_OCCLUSION)
            if (((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT) != 0u && nvf_display) { shadow *= nvf_sun_contact; }
";
const PHYSICAL_SUN_CONTACT_NEW: &str = "            // NVForever sun contact shadow (nvforever ssao_lighting.rs, Physical lighting):
            // bypassed when full-resolution Bend screen-space shadows are active.
            @if(NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS)
            if (((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT) != 0u && nvf_display) { shadow *= nvf_sun_contact; }
";

/// End of `main_pass_post_lighting_processing`, before alpha premultiply.
const DEBUG_ANCHOR: &str = "    @if(PREMULTIPLY_ALPHA)\n    output_color = premultiply_alpha(pbr_input.material.flags, output_color);\n";
const DEBUG_FUNCTION: &str = "\nfn main_pass_post_lighting_processing(";
const DEBUG_TEXT: &str = "    // NVForever Bend screen-space shadows debug view (NVF_PLAY_DEBUG_BEND_SHADOWS=1):
    // draws the raw screen-space shadow mask in place of the lit colour.
    @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
    {
        let nvf_bend_dbg = nvf_bend_debug_texel(pbr_input.frag_coord.xy);
        if nvf_bend_dbg.y > 0.5 {
            output_color = vec4<f32>(vec3<f32>(nvf_bend_dbg.x), output_color.a);
        }
    }
";

pub const HOOK_EDITS: [(&str, &str, Place); 3] = [
    (IMPORT_ANCHOR, IMPORT_TEXT, Place::After),
    (DIRECTIONAL_ANCHOR, DIRECTIONAL_TEXT, Place::Before),
    (DEBUG_ANCHOR, DEBUG_TEXT, Place::Before),
];

/// Patch `pbr_functions.wesl` (display-value or physical-PBR, after `sun_visibility` and
/// `ssao_lighting`). Returns `None` if an expected anchor is missing.
pub fn hook_patched(source: &str, physical: bool) -> Option<String> {
    let mut working = source.to_string();
    if physical && working.contains(PHYSICAL_SUN_CONTACT_OLD) {
        working = working.replacen(PHYSICAL_SUN_CONTACT_OLD, PHYSICAL_SUN_CONTACT_NEW, 1);
    }

    let mut out = String::with_capacity(working.len() + 1024);
    let mut rest = working.as_str();
    for (i, &(anchor, text, place)) in HOOK_EDITS.iter().enumerate() {
        let at = rest.find(anchor)?;
        if i == 2 {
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
        }
        rest = &rest[at + anchor.len()..];
    }
    out.push_str(rest);
    Some(out)
}
