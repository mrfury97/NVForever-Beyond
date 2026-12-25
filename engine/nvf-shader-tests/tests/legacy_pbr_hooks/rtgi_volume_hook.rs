//! The bounce light's text hook in bevy_pbr's `pbr_functions` (rtgi_volume.rs module notes).
//! Plain text and the standard library only, as ssao_lighting/hook.rs.

/// The line of bevy_pbr's imports the hook's own goes after.
pub const IMPORT_LINE: &str = "import bevy_render::maths::{E, powsafe};\n";

/// The same with the import after it.
pub const IMPORT_LINE_HOOKED: &str = "import bevy_render::maths::{E, powsafe};
// NVForever RTGI volume (nvforever rtgi_volume.rs).
@if(NVF_RTGI_VOLUME) import nvforever::rtgi_volume::{nvf_rtgi_light, nvf_rtgi_view};
@if(NVF_RTGI_VOLUME && NVF_RT_CONTACT_AO) import nvforever::rt_shadows::{nvf_contact_albedo, nvf_contact_material_ao};
";

/// The diffuse light of the display-value sum (lights/display_shader.rs `DISPLAY_EDITS`).
pub const DIFFUSE_LINE: &str = "        direct_light += nvf_display_to_linear(min(nvf_linear_to_display(diffuse_color) * nvf_sum, vec3(1.0))) / view_bindings::view.exposure;\n";

/// The same kept without the def, and its twin with the bounce light under it. The bounce
/// light's function works in the light the 2.2 power gives (`nvf_rtgi_light`, in the place of
/// S^2.2); its result is taken back to a display sum by the 1/2.2 power and then shown as the
/// sum is, by the sRGB curve (lights/display_shader.rs): with the volume's change at 0 that
/// is the sum itself, so the line is the one it replaces. The occlusion
/// is the ambient's own: `diffuse_occlusion`, times the ambient occlusion's factor per colour
/// channel where its hook runs (ssao_lighting/hook.rs `AMBIENT_LINE_HOOKED`; its one read of
/// the texels is used again). The bounce is linear light, so it takes the plain fit on the
/// factor as it is (ssao_lighting.wesl `nvf_ao_multibounce_linear`, the values it took
/// before #5169), not the display sum's decoded and re-encoded one [design].
pub const DIFFUSE_LINE_HOOKED: &str = "        @if(!NVF_RTGI_VOLUME)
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
";

/// The end of `main_pass_post_lighting_processing` (ssao_lighting/hook.rs `DEBUG_ANCHOR`, whose
/// own text goes before it and leaves it whole).
pub const VIEW_LINE: &str = "    @if(PREMULTIPLY_ALPHA)\n    output_color = premultiply_alpha(pbr_input.material.flags, output_color);\n";

/// The same with F8's views before it (a developer's, rtgi_volume.wesl `nvf_rtgi_view`): the
/// colour as it is in the light's own view, the bounce alone or k in the others.
pub const VIEW_LINE_HOOKED: &str = "    // NVForever RTGI volume (nvforever rtgi_volume.rs): F8's bounce and k views, after
    // everything else.
    @if(NVF_RTGI_VOLUME)
    output_color = nvf_rtgi_view(output_color);
    @if(PREMULTIPLY_ALPHA)
    output_color = premultiply_alpha(pbr_input.material.flags, output_color);
";

/// The same with the physical function's import after it (Physical lighting,
/// [`PHYSICAL_HOOK_EDITS`]).
pub const PHYSICAL_IMPORT_LINE_HOOKED: &str = "import bevy_render::maths::{E, powsafe};
// NVForever RTGI volume (nvforever rtgi_volume.rs), Physical lighting.
@if(NVF_RTGI_VOLUME) import nvforever::rtgi_volume::{nvf_rtgi_physical, nvf_rtgi_view};
";

/// The environment map's diffuse light of the physical light loop (lights/display_shader.rs
/// `PHYSICAL_EDITS`): the indirect diffuse light under Physical lighting, the cube of the sky or
/// the interior (physical_ibl.rs).
pub const PHYSICAL_DIFFUSE_LINE: &str = "    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;\n";

/// The same kept without the def, and its twin with the bounce light under it
/// (rtgi_volume.wesl `nvf_rtgi_physical`): the cube's diffuse light where the volume has no
/// support or its share is 0, else a floor of it and the volume's bounce on the diffuse colour,
/// in the light Bevy sums before the view's exposure. The occlusion is the cube's own
/// (`nvf_ibl_diff_ao`, which the ambient occlusion's physical hook scales where it runs,
/// ssao_lighting/hook.rs `PHYSICAL_IBL_AO_ANCHOR`); no ambient occlusion names of its own.
pub const PHYSICAL_DIFFUSE_LINE_HOOKED: &str = "    @if(!NVF_RTGI_VOLUME)
    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;
    // NVForever RTGI volume (nvforever rtgi_volume.rs): the cube's diffuse light with the volume's bounce.
    @if(NVF_RTGI_VOLUME)
    indirect_light += nvf_rtgi_physical(environment_light.diffuse, diffuse_color, nvf_ibl_diff_ao, view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
";

/// The flat ambient's diffuse light where the fragment has no environment map
/// (lights/display_shader.rs `PHYSICAL_EDITS`, `nvf_physical_fallback_ambient`, under
/// `@if(!ENVIRONMENT_MAP)`): a world view's stand-in for the room's ambient.
pub const PHYSICAL_FLAT_LINE: &str = "            indirect_light = indirect_light * nvf_w.x + diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);\n";

/// The same kept without the def, and its twin with the bounce light under it (rtgi_volume.wesl
/// `nvf_rtgi_physical`, the function and floor of [`PHYSICAL_DIFFUSE_LINE_HOOKED`]): the light
/// summed before it keeps its weight. The flat ambient's light, with its occlusion and the weight
/// already in it, is passed whole as the stock light with an occlusion of 1, so where the volume
/// has no support or its share is 0 the line adds that light exactly (x times 1 is x); the
/// occlusion and the weight ride in the albedo instead, so the bounce on the surface is `diffuse
/// colour x occlusion x weight x gain E / exposure`, as the cube's line gives it (whose weight is
/// applied after it). F8's bounce view shows `gain E` here, without the occlusion.
pub const PHYSICAL_FLAT_LINE_HOOKED: &str = "            @if(!NVF_RTGI_VOLUME)
            indirect_light = indirect_light * nvf_w.x + diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);
            // NVForever RTGI volume (nvforever rtgi_volume.rs): the flat ambient's light with the volume's bounce.
            @if(NVF_RTGI_VOLUME)
            indirect_light = indirect_light * nvf_w.x + nvf_rtgi_physical(diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6), diffuse_color * (diffuse_occlusion * nvf_w.x), vec3(1.0), view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);
";

/// What must be in the source already: the ambient occlusion's hook, whose names the hooked
/// line uses.
const BEFORE: &str = "@if(NVF_AMBIENT_OCCLUSION) import ";

/// The hook, (line, what stands in its place) in the file's order [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl (bevy_pbr 0.20.1) with lights.rs
/// `DISPLAY_EDITS`, sun_visibility.rs `HOOK_EDITS` and ssao_lighting/hook.rs `HOOK_EDITS`
/// made]. Every statement it adds is under `@if(NVF_RTGI_VOLUME)`, and the line it replaces is
/// kept word for word under `@if(!NVF_RTGI_VOLUME)`.
pub const HOOK_EDITS: [(&str, &str); 3] = [(IMPORT_LINE, IMPORT_LINE_HOOKED), (DIFFUSE_LINE, DIFFUSE_LINE_HOOKED), (VIEW_LINE, VIEW_LINE_HOOKED)];

/// `source` (lights.rs's patches up to the ambient occlusion's made) with [`HOOK_EDITS`];
/// `None` when the ambient occlusion's hook or a line is missing, or when a line is there
/// twice: the caller keeps `source`, and no view may get a volume.
pub fn hook_patched(source: &str) -> Option<String> {
    if !source.contains(BEFORE) || HOOK_EDITS.iter().any(|(line, _)| source.matches(line).count() != 1) {
        return None;
    }
    Some(HOOK_EDITS.iter().fold(source.to_string(), |text, (line, hooked)| text.replacen(line, hooked, 1)))
}

/// The hook in the physical light loop (Physical lighting; no reflection gate goes in there,
/// #5367), (line, what stands in its place) in the file's order [documented:
/// engine/vendor/bevy_pbr/src/render/pbr_functions.wesl (bevy_pbr 0.20.1) with
/// lights/display_shader.rs `PHYSICAL_EDITS` and sun_visibility.rs `HOOK_EDITS` made] [design]:
/// the cube's diffuse line (the sky's or the interior's cube, physical_ibl.rs) and the flat
/// ambient where the fragment has no environment map (the first frames before the cube is on
/// the GPU). The two never run in one fragment (`@if(ENVIRONMENT_MAP)`, `@if(!ENVIRONMENT_MAP)`).
/// The flat ambient of a view whose environment map has no cube (`nvf_env_fallback_lin`) is
/// not taken here: there is no gate in the physical loop (the pairing, where made, edits only
/// the specular), so the cube's line runs in the same fragment before it (reading nothing
/// there), and the volume's bounce would be added twice. F8's views take the same line
/// as [`HOOK_EDITS`]. Every statement it adds is under `@if(NVF_RTGI_VOLUME)`, and each line it
/// replaces is kept word for word under `@if(!NVF_RTGI_VOLUME)`. The environment map's specular
/// line is not touched: the reflection pairing anchors on it (lights/reflection_gate.rs
/// `PHYSICAL_PAIR_EDITS`, #5367; no reflection gate goes into the physical loop since then, so
/// this one hook serves every Physical lighting run).
pub const PHYSICAL_HOOK_EDITS: [(&str, &str); 4] = [
    (IMPORT_LINE, PHYSICAL_IMPORT_LINE_HOOKED),
    (PHYSICAL_DIFFUSE_LINE, PHYSICAL_DIFFUSE_LINE_HOOKED),
    (PHYSICAL_FLAT_LINE, PHYSICAL_FLAT_LINE_HOOKED),
    (VIEW_LINE, VIEW_LINE_HOOKED),
];

/// `source` with `edits`; `None` when a line is missing or there twice.
fn each_once(source: &str, edits: &[(&str, &str)]) -> Option<String> {
    if edits.iter().any(|(line, _)| source.matches(line).count() != 1) {
        return None;
    }
    let mut text = edits.iter().fold(source.to_string(), |text, (line, hooked)| text.replacen(line, hooked, 1));
    // The skin hook guards the stock cube line and accounts for skin diffuse separately so
    // the diffusion blur leaves specular light alone. Keep both RT alternatives inside that
    // guard, then use the same skin diffuse value for the lighting sum and the split.
    let guarded = format!("    @if(!NVF_SKIN_SSS)\n{PHYSICAL_DIFFUSE_LINE_HOOKED}");
    if text.contains(&guarded) {
        text = text.replacen(&guarded, &format!("    @if(!NVF_SKIN_SSS) {{\n{PHYSICAL_DIFFUSE_LINE_HOOKED}    }}\n"), 1);
        const DIFFUSE: &str = "environment_light.diffuse * nvf_skin_sky_light.diffuse_scale * nvf_ibl_diff_ao";
        const SUM: &str = "    @if(NVF_SKIN_SSS)\n    indirect_light += nvf_rtgi_skin_diffuse";
        if text.matches(DIFFUSE).count() != 2 {
            return None;
        }
        text = text.replace(DIFFUSE, "nvf_rtgi_skin_diffuse");
        let at = text.find(SUM)?;
        text.insert_str(at, &format!("    @if(NVF_SKIN_SSS && !NVF_RTGI_VOLUME)\n    let nvf_rtgi_skin_diffuse = {DIFFUSE};\n    @if(NVF_SKIN_SSS && NVF_RTGI_VOLUME)\n    let nvf_rtgi_skin_diffuse = nvf_rtgi_physical(environment_light.diffuse * nvf_skin_sky_light.diffuse_scale, diffuse_color, nvf_ibl_diff_ao, view_bindings::view.exposure, in.world_position.xyz, in.N, in.V);\n"));
    }
    Some(text)
}

/// `source` (lights.rs's physical patches up to the sun visibility's made) with
/// [`PHYSICAL_HOOK_EDITS`]; `None` when a line is missing
/// or there twice: the caller keeps `source`, and no view may get a volume. The ambient
/// occlusion's hook is not asked for.
pub fn physical_hook_patched(source: &str) -> Option<String> {
    each_once(source, &PHYSICAL_HOOK_EDITS)
}

