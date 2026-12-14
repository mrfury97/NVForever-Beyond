//! Offline Naga validation for Phase 3 GPU-culled static shadow shaders:
//!   1. `static_shadow_cull.wgsl`: compute frustum, light-range, fixture-proximity,
//!      place-slot, and small-caster culling + 4-bucket `DrawIndexedIndirectArgs` compaction.
//!   2. `static_shadow_draw.wgsl`: vertex-only opaque depth pass, alpha-masked bindless
//!      cutout fragment pass, and unclipped-depth ortho emulation fallback entry points.

#[test]
fn static_shadow_cull_wgsl_parses_and_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nvforever/src/static_shadow_cull.wgsl");
    let src = std::fs::read_to_string(&path).expect("read static_shadow_cull.wgsl");
    let module = naga::front::wgsl::parse_str(&src)
        .unwrap_or_else(|e| panic!("WGSL parse failed:\n{}", e.emit_to_string(&src)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .unwrap_or_else(|e| panic!("Naga validation failed:\n{}", e.emit_to_string(&src)));

    assert!(
        module
            .entry_points
            .iter()
            .any(|e| e.stage == naga::ShaderStage::Compute && e.name == "cs_shadow_cull"),
        "missing compute entry point cs_shadow_cull"
    );
}

#[test]
fn static_shadow_draw_wgsl_parses_and_validates_with_bindless_textures() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nvforever/src/static_shadow_draw.wgsl");
    let src = std::fs::read_to_string(&path).expect("read static_shadow_draw.wgsl");
    let module = naga::front::wgsl::parse_str(&src)
        .unwrap_or_else(|e| panic!("WGSL parse failed:\n{}", e.emit_to_string(&src)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .unwrap_or_else(|e| panic!("Naga validation failed:\n{}", e.emit_to_string(&src)));

    let required = [
        (naga::ShaderStage::Vertex, "vs_shadow_opaque"),
        (naga::ShaderStage::Vertex, "vs_shadow_opaque_emulated"),
        (naga::ShaderStage::Fragment, "fs_shadow_opaque_emulated"),
        (naga::ShaderStage::Vertex, "vs_shadow_alpha"),
        (naga::ShaderStage::Fragment, "fs_shadow_alpha"),
        (naga::ShaderStage::Fragment, "fs_shadow_alpha_emulated"),
    ];
    for (stage, name) in required {
        assert!(
            module
                .entry_points
                .iter()
                .any(|e| e.stage == stage && e.name == name),
            "missing {stage:?} entry point {name}"
        );
    }
}
