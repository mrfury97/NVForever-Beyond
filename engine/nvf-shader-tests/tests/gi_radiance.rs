//! Two-Level Radiance Caching GI-1.0 offline shader validation (`nvforever/src/gi/`).
//!
//! Verifies through Naga 30 (`wgsl-in` + validator):
//! 1. All 6 compute WGSL shaders (`prepare` single/MSAA, `probes_place`, `trace` with & without
//!    `wgpu_ray_query_vertex_return`, `hash_resolve`, `resolve`, `history_copy`) with
//!    `Capabilities::RAY_QUERY | Capabilities::RAY_HIT_VERTEX_POSITION`.
//! 2. World materials with `pbr_functions.wesl` patched for both display-value and Physical PBR
//!    lighting, verifying bindings 58-60 are declared iff `NVF_GI_RADIANCE && !FIRST_PERSON_DEPTH`.

mod support;
use support::{Compiled, Compiler};

#[path = "../../nvforever/src/gi/shaders.rs"]
mod production_gi_shaders;

fn binds(compiled: &Compiled, group: u32, binding: u32) -> bool {
    compiled
        .module
        .global_variables
        .iter()
        .any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == group && b.binding == binding))
}

fn validate_wgsl(name: &str, wgsl: &str, caps: naga::valid::Capabilities) -> naga::Module {
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{name}: WGSL parse failed:\n{}", e.emit_to_string(wgsl)));
    let _info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: Naga validation failed:\n{}", e.emit_to_string(wgsl)));
    assert!(
        module
            .entry_points
            .iter()
            .any(|ep| ep.stage == naga::ShaderStage::Compute && ep.name == "cs_main"),
        "{name}: missing compute entry point cs_main"
    );
    module
}

#[test]
fn compute_shaders_validate_with_naga_ray_query() {
    assert!(production_gi_shaders::SHARC_CAPACITY.is_power_of_two());
    let base_caps = naga::valid::Capabilities::default();
    let rq_caps = naga::valid::Capabilities::RAY_QUERY;
    let vr_caps = rq_caps | naga::valid::Capabilities::RAY_HIT_VERTEX_POSITION;

    validate_wgsl("prepare_single", &production_gi_shaders::prepare_wgsl(false), base_caps);
    validate_wgsl("prepare_msaa", &production_gi_shaders::prepare_wgsl(true), base_caps);
    validate_wgsl("probes_place", &production_gi_shaders::probes_place_wgsl(), base_caps);
    validate_wgsl("trace_fallback", &production_gi_shaders::trace_wgsl(false), rq_caps);
    validate_wgsl("trace_vertex_return", &production_gi_shaders::trace_wgsl(true), vr_caps);
    validate_wgsl("hash_resolve", &production_gi_shaders::hash_resolve_wgsl(), base_caps);
    validate_wgsl("probe_filter", &production_gi_shaders::probe_filter_wgsl(), base_caps);
    validate_wgsl("resolve", &production_gi_shaders::resolve_wgsl(), base_caps);
    validate_wgsl("denoise", &production_gi_shaders::denoise_wgsl(), base_caps);
    validate_wgsl("history_copy", &production_gi_shaders::history_copy_wgsl(), base_caps);
}

#[test]
fn world_materials_compile_with_gi_radiance_in_display_and_physical_lighting() {
    for physical in [false, true] {
        let mut compiler = Compiler::with_gi(physical);
        for (shader, extra) in [
            ("nvf_assets/nif_material.wesl", &[][..]),
            ("nvf_assets/nif_material.wesl", &["FIRST_PERSON_DEPTH"][..]),
            ("nvforever/terrain.wesl", &[][..]),
            ("nvforever/grass.wesl", &[][..]),
            ("nvforever/tree.wesl", &["TREE_LEAVES", "NVF_CROWN_SHADOW"][..]),
            ("bevy_pbr/render/pbr.wesl", &["FORWARD_DECAL", "DEPTH_PREPASS"][..]),
        ] {
            for on in [false, true] {
                let mut defs = extra.to_vec();
                defs.push("NVF_AMBIENT_OCCLUSION");
                defs.push("NVF_BEND_SHADOWS");
                if on {
                    defs.push("NVF_GI_RADIANCE");
                }
                let compiled = compiler.compile(shader, &defs);
                let first_person = defs.contains(&"FIRST_PERSON_DEPTH");
                assert_eq!(
                    binds(&compiled, 0, 62),
                    on && !first_person,
                    "physical={physical} {shader} {defs:?}: binding 62 iff NVF_GI_RADIANCE && !FIRST_PERSON_DEPTH"
                );
                assert_eq!(
                    binds(&compiled, 0, 63),
                    on && !first_person,
                    "physical={physical} {shader} {defs:?}: binding 63 iff NVF_GI_RADIANCE && !FIRST_PERSON_DEPTH"
                );
                assert_eq!(
                    binds(&compiled, 0, 64),
                    on && !first_person,
                    "physical={physical} {shader} {defs:?}: binding 64 iff NVF_GI_RADIANCE && !FIRST_PERSON_DEPTH"
                );
                assert!(
                    compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "physical={physical} {shader} {defs:?}: fragment entry point"
                );
            }
        }
    }
}

#[test]
fn split_skin_sss_composes_with_gi_radiance_and_bend_shadows() {
    let mut compiler = Compiler::with_all_hooks(true);
    let defs = [
        "NVF_PHYSICAL_PBR",
        "NVF_AMBIENT_OCCLUSION",
        "NVF_BEND_SHADOWS",
        "NVF_GI_RADIANCE",
        "NVF_SKIN_SSS",
        "NVF_SKIN_SPLIT",
        "NVF_SKIN_ALBEDO",
        "DEPTH_PREPASS",
        "ENVIRONMENT_MAP",
    ];
    let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
    assert!(binds(&compiled, 0, 51), "skin albedo binding 51");
    assert!(binds(&compiled, 0, 52), "skin spec binding 52");
    assert!(binds(&compiled, 0, 57), "bend shadow binding 57");
    assert!(binds(&compiled, 0, 62), "gi binding 62");
    assert!(binds(&compiled, 0, 63), "gi binding 63");
    assert!(binds(&compiled, 0, 64), "gi binding 64");
    assert!(
        compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
        "split skin + GI + Bend fragment entry point"
    );
}
