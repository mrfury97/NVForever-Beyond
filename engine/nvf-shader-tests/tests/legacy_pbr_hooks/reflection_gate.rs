//! The reflection gate in bevy_pbr's `pbr_functions` (#2981 reflections;
//! docs/spec-notes/pbr-materials.md "Reflections on authored materials") [design].
//! Plain text and the standard library only, so the shader compile checks
//! (engine/nvf-shader-tests) apply the very same edits before composing.
//!
//! Bevy's `apply_pbr_lighting` adds a view's environment map light (the cube of
//! `EnvironmentMapLight`, shader def `ENVIRONMENT_MAP`, which bevy_pbr sets from the view's
//! key) for every lit shader of that view: terrain, trees and their bark (Bevy's own
//! fragment), grass, water, impact decals and every NIF surface alike. NVForever wants it on
//! authored materials only, so both environment blocks of the function are compiled only
//! where the fragment opts in with the def `NVF_PBR_REFLECT` as well, which only the NIF
//! surface's main pass sets (nvf_assets nif_material.rs, while the run's switch is on). The
//! first block, the ordinary reflection, also skips its cube lookup where its weight
//! (`specular_occlusion`, which the NIF fragment sets to the authored mark times its other
//! factors) is 0, so a legacy NIF shape of a view with a cube reads nothing. The second, the
//! transmitted environment light, compiles where a transmission def is set as well: NIF
//! refraction sets specular transmission (nvf_assets nif_spawn.rs `refraction_material`, and
//! the transmission anchor nif_material.rs makes), so a refracting NIF main pass compiles it
//! with the opt-in. That is harmless today, since nif_material.wesl's REFRACT path returns
//! before any lighting; the gate's fourth edit also skips its cube lookup where the weight is
//! 0, as the first block's, so no non-authored material could read the cube through it.
//!
//! Without `NVF_PBR_REFLECT` the edited text compiles to what it compiled to without
//! `ENVIRONMENT_MAP`: nothing of the environment map is read, whatever the view has.
//!
//! Under Physical lighting the view's diffuse cube is the sky's and stays on every surface;
//! only the specular cube is paired (#5367, [`PHYSICAL_PAIR_EDITS`]).

/// The edits [documented: engine/vendor/bevy_pbr/src/render/pbr_functions.wesl, bevy_pbr
/// 0.20.1, after lights/display_shader.rs `DISPLAY_EDITS`, the sun visibility's and the
/// ambient occlusion's hooks; the ambient occlusion's hook rewrites the environment map light
/// lookup (ssao_lighting/hook.rs `ENV_LIGHT_HOOKED`) but keeps these anchors word for word], in order, each at the
/// first occurrence of its anchor after the last edit: (anchor, replacement).
pub const GATE_EDITS: [(&str, &str); 4] = [
    (
        "    // Environment map light (indirect)\n@if(ENVIRONMENT_MAP) {\n",
        "    // Environment map light (indirect)
    // NVForever reflection gate (nvforever lights/reflection_gate.rs): an opted-in fragment
    // only (NVF_PBR_REFLECT), and no cube lookup where its weight is 0.
@if(ENVIRONMENT_MAP && NVF_PBR_REFLECT) {
    if specular_occlusion > 0.0 {
",
    ),
    (
        "        indirect_light += environment_light.specular * specular_occlusion;\n    }\n}\n",
        "        indirect_light += environment_light.specular * specular_occlusion;\n    }\n    }\n}\n",
    ),
    (
        "@if(ENVIRONMENT_MAP) {\n\n@if(STANDARD_MATERIAL_DIFFUSE_OR_SPECULAR_TRANSMISSION) {\n",
        "// NVForever reflection gate (nvforever lights/reflection_gate.rs): opted-in fragments only.
@if(ENVIRONMENT_MAP && NVF_PBR_REFLECT) {

@if(STANDARD_MATERIAL_DIFFUSE_OR_SPECULAR_TRANSMISSION) {
",
    ),
    (
        "    let transmitted_environment_light = environment_map::environment_map_light(
        &transmissive_environment_light_input,
        &clusterable_object_index_ranges,
        false,
    );
",
        "    // NVForever reflection gate: no cube lookup where the weight is 0 (the light stays zero).
    var transmitted_environment_light: environment_map::EnvironmentMapLight;
    if specular_occlusion > 0.0 {
    transmitted_environment_light = environment_map::environment_map_light(
        &transmissive_environment_light_input,
        &clusterable_object_index_ranges,
        false,
    );
    }
",
    ),
];

/// `source` (lights.rs's patched `pbr_functions`) with [`GATE_EDITS`]; `None` when an anchor
/// is missing (Bevy or an earlier patch changed), and the caller keeps `source` and leaves
/// reflections off. Also `None` if anything but the module's import is left under a plain
/// `@if(ENVIRONMENT_MAP)` afterwards (a new block in a later Bevy would leak the cube to
/// every lit shader).
pub fn gate_patched(source: &str) -> Option<String> {
    let out = apply_edits(source, &GATE_EDITS)?;
    ungated_blocks(&out).is_empty().then_some(out)
}

/// The reflection pairing on the physical light loop (display_shader.rs `PHYSICAL_EDITS`
/// with the ambient occlusion's physical hook; Physical lighting in a run whose world camera
/// gets the reflection cube, lights.rs `pairing`; #5367) [design, graphics-enhanced.md §3.25].
/// The world camera's `EnvironmentMapLight` then holds the sky's linear diffuse cube and the
/// reflection cube as its specular cube (environment_light.rs); one view
/// binds one specular cube, so the sky's own specular cube is not bound there. Every
/// fragment keeps the sky's diffuse light. Only a fragment that opts in (`NVF_PBR_REFLECT`,
/// every NIF main pass in such a run) with a weight above 0 (`specular_occlusion`, which
/// nif_material.wesl sets to 0 for a material that is not authored, as under display-value
/// lighting) reads the cube's specular. Every other fragment (terrain, trees, grass, water,
/// a NIF that is not authored) takes its reflection from the sky's linear diffuse cube read
/// along the reflected direction: the sky's light averaged over a cosine lobe, which stands
/// for the sky's specular light at full roughness, with Bevy's split-sum weight (as
/// environment_map.wesl `environment_map_light`'s `FssEss`) and the occlusion the sky's
/// light takes. Rough surfaces lose little by it; smooth ones that are not authored reflect
/// a blurred sky.
pub const PHYSICAL_PAIR_EDITS: [(&str, &str); 1] = [(
    "    if (!use_ssr) {
        indirect_light += environment_light.specular * nvf_ibl_spec_ao;
    }
",
    "    if (!use_ssr) {
        // NVForever reflection pairing under Physical lighting (nvforever lights/reflection_gate.rs):
        // the view's specular cube is the reflection cube, made for authored materials. An
        // opted-in fragment with a weight above 0 reads it; every other one takes the sky's
        // linear diffuse cube along its reflection instead.
        var nvf_reads_cube = false;
        @if(NVF_PBR_REFLECT)
        nvf_reads_cube = specular_occlusion > 0.0;
        if nvf_reads_cube {
            indirect_light += environment_light.specular * nvf_ibl_spec_ao;
        } else {
            var nvf_sky_layer = lighting_input.layers[LAYER_BASE];
            nvf_sky_layer.N = R;
            let nvf_sky_r = environment_map::compute_radiances(nvf_sky_layer, &clusterable_object_index_ranges, in.world_position.xyz, false).irradiance;
            var nvf_sky_spec_ao = diffuse_occlusion.x;
            @if(NVF_AMBIENT_OCCLUSION)
            nvf_sky_spec_ao = nvf_sky_spec_ao * nvf_specular_ao(NdotV, nvf_ao_ambient * nvf_ibl_sky_factor, roughness);
            let nvf_sky_fss = (F0 * F_ab.x + F_ab.y) * saturate(dot(F0, vec3(50.0 * 0.33)));
            indirect_light += nvf_sky_fss * nvf_sky_r * nvf_sky_spec_ao; // nvf_physical_sky_specular
        }
    }
",
)];

/// `source` (lights.rs's patched physical `pbr_functions`) with [`PHYSICAL_PAIR_EDITS`];
/// `None` when the anchor is missing (Bevy or an earlier patch changed), and the caller
/// keeps `source` and leaves reflections off (no cube is attached, so every surface keeps
/// the sky's light).
pub fn physical_pair_patched(source: &str) -> Option<String> {
    apply_edits(source, &PHYSICAL_PAIR_EDITS)
}

/// `source` with `edits`, each at the first occurrence of its anchor after the last edit.
fn apply_edits(source: &str, edits: &[(&str, &str)]) -> Option<String> {
    let mut out = String::with_capacity(source.len() + 512);
    let mut rest = source;
    for (anchor, text) in edits {
        let at = rest.find(anchor)?;
        out.push_str(&rest[..at]);
        out.push_str(text);
        rest = &rest[at + anchor.len()..];
    }
    out.push_str(rest);
    Some(out)
}

/// The byte offsets of every `@if(ENVIRONMENT_MAP)` in `source` that does not guard the
/// environment map module's import.
pub fn ungated_blocks(source: &str) -> Vec<usize> {
    const PLAIN: &str = "@if(ENVIRONMENT_MAP)";
    source.match_indices(PLAIN).map(|(at, _)| at).filter(|&at| !source[at + PLAIN.len()..].starts_with(" import ")).collect()
}

