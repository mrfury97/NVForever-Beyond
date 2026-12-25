//! Offline Naga validation for Phase 2 GPU-driven static outer-world shaders:
//!   1. `outer_world_cull.wgsl`: compute frustum + reach-band fade/dither + Hi-Z occlusion
//!      culling + 4-bucket `DrawIndexedIndirectArgs` compaction (`cs_cull`).
//!   2. `outer_world_draw.wesl`: prepass (depth-only, normal, motion-vector, opaque &
//!      alpha/dither) and main opaque/alpha-mask PBR shaders across both display-value and
//!      Physical PBR lighting stacks, with bindless texture arrays and full NVForever view
//!      hooks (AO, Bend shadows, GI radiance, aerial LUT, RTGI volume, reflection gate).

mod support;
use support::Compiler;

#[test]
fn outer_world_cull_wgsl_parses_and_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nvforever/src/outer_world_cull.wgsl");
    let src = std::fs::read_to_string(&path).expect("read outer_world_cull.wgsl");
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
            .any(|e| e.stage == naga::ShaderStage::Compute && e.name == "cs_cull"),
        "missing compute entry point cs_cull"
    );
}

#[test]
fn outer_world_draw_prepass_variants_validate() {
    let mut compiler = Compiler::with_all_hooks_bindless(false, false);

    // 1. Depth-only opaque (vertex stage only; fragment entry point omitted).
    let depth_opaque = compiler.compile("nvforever/outer_world_draw.wesl", &["PREPASS_PIPELINE"]);
    assert!(
        depth_opaque
            .module
            .entry_points
            .iter()
            .any(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex"),
        "prepass opaque must have vertex entry point"
    );

    // 2. Depth-only alpha/dither (vertex + void fragment discard).
    let depth_alpha = compiler.compile(
        "nvforever/outer_world_draw.wesl",
        &["PREPASS_PIPELINE", "OUTER_ALPHA_OR_DITHER"],
    );
    assert!(
        depth_alpha
            .module
            .entry_points
            .iter()
            .any(|e| e.stage == naga::ShaderStage::Fragment && e.name == "fragment"),
        "prepass depth alpha/dither must have fragment entry point"
    );

    // 3. Normal + Motion Vector prepass (DLSS/FSR/TAA), both opaque and alpha/dither.
    for alpha in [false, true] {
        let mut defs = vec![
            "PREPASS_PIPELINE",
            "NORMAL_PREPASS",
            "MOTION_VECTOR_PREPASS",
        ];
        if alpha {
            defs.push("OUTER_ALPHA_OR_DITHER");
        }
        let compiled = compiler.compile("nvforever/outer_world_draw.wesl", &defs);
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex"),
            "prepass {defs:?}: missing vertex entry point"
        );
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Fragment && e.name == "fragment"),
            "prepass {defs:?}: missing fragment entry point"
        );
    }
}

#[test]
fn outer_world_draw_main_pass_validates_in_display_and_physical_pbr() {
    for physical in [false, true] {
        for reflection_gate in [false, true] {
            let mut compiler = Compiler::with_all_hooks_bindless(physical, reflection_gate);
            for alpha_or_dither in [false, true] {
                for hdr in [false, true] {
                    for multisampled in [false, true] {
                        let mut defs = vec![
                            "DEPTH_PREPASS",
                            "DISTANCE_FOG",
                            "ENVIRONMENT_MAP",
                            "MULTIPLE_LIGHT_PROBES_IN_ARRAY",
                            "NVF_AMBIENT_OCCLUSION",
                            "NVF_BEND_SHADOWS",
                            "NVF_RTGI_VOLUME",
                            "NVF_AERIAL_LUT",
                            "NVF_CROWN_SHADOW",
                        ];
                        if physical {
                            defs.push("NVF_PHYSICAL_PBR");
                            defs.push("NVF_PBR_METAL");
                            defs.push("NVF_CANOPY");
                        }
                        if reflection_gate {
                            defs.push("NVF_PBR_REFLECT");
                        }
                        if alpha_or_dither {
                            defs.push("OUTER_ALPHA_OR_DITHER");
                        }
                        if hdr {
                            defs.push("NVF_HDR");
                        }
                        if multisampled {
                            defs.push("MULTISAMPLED");
                        } else {
                            defs.push("NVF_SURFACE_BUFFER");
                        }
                        let compiled = compiler.compile("nvforever/outer_world_draw.wesl", &defs);
                        assert!(
                            compiled
                                .module
                                .entry_points
                                .iter()
                                .any(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex"),
                            "main physical={physical} refl={reflection_gate} {defs:?}: missing vertex"
                        );
                        assert!(
                            compiled
                                .module
                                .entry_points
                                .iter()
                                .any(|e| e.stage == naga::ShaderStage::Fragment && e.name == "fragment"),
                            "main physical={physical} refl={reflection_gate} {defs:?}: missing fragment"
                        );
                        if !multisampled {
                            assert!(
                                compiled.wgsl.contains("nvf_surface_0")
                                    && compiled.wgsl.contains("nvf_surface_1")
                                    && compiled.wgsl.contains("nvf_surface_2"),
                                "main physical={physical} refl={reflection_gate}: missing G-buffer outputs"
                            );
                        }
                        // Verify vertex clip_position carries `@invariant` matching Bevy prepass.
                        let vertex_ep = compiled
                            .module
                            .entry_points
                            .iter()
                            .find(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex")
                            .unwrap();
                        let ret_ty = vertex_ep.function.result.as_ref().expect("vertex return").ty;
                        let naga::TypeInner::Struct { members, .. } = &compiled.module.types[ret_ty].inner else {
                            panic!("vertex output must be struct");
                        };
                        let has_invariant_pos = members.iter().any(|m| {
                            matches!(
                                m.binding,
                                Some(naga::Binding::BuiltIn(naga::BuiltIn::Position { invariant: true }))
                            )
                        });
                        assert!(has_invariant_pos, "vertex clip_position must be @invariant");
                    }
                }
            }
        }
    }
}

#[test]
fn outer_world_draw_terrain_blend_validates() {
    use bevy_shader::ShaderDefVal;

    let mut compiler = Compiler::with_all_hooks_bindless(true, true);
    for sub in [1u32, 2u32] {
        let grid = 32u32;
        let h_grid = grid * sub;
        let tile_w = h_grid * 6;
        let tile_h = h_grid + 1;
        let vals = vec![
            ShaderDefVal::UInt("MESH_TERRAIN_GRID".into(), grid),
            ShaderDefVal::UInt("MESH_TERRAIN_SUB".into(), sub),
            ShaderDefVal::Bool("MESH_TERRAIN_SUBDIVIDED".into(), sub > 1),
            ShaderDefVal::UInt("MESH_TERRAIN_HEIGHT_TILE_WIDTH".into(), tile_w),
            ShaderDefVal::UInt("MESH_TERRAIN_HEIGHT_TILE_HEIGHT".into(), tile_h),
            ShaderDefVal::UInt("MESH_TERRAIN_CELL_SIZE".into(), 4096),
            ShaderDefVal::UInt("MESH_TERRAIN_SPACING".into(), 128),
            ShaderDefVal::UInt("MESH_TERRAIN_COS_FULL_E6".into(), 819_152),
            ShaderDefVal::UInt("MESH_TERRAIN_COS_NONE_E6".into(), 965_926),
            ShaderDefVal::UInt("MESH_TERRAIN_PENETRATION_E6".into(), 2_000_000),
            ShaderDefVal::UInt("MESH_TERRAIN_V2_COS_PARALLEL_E6".into(), 996_195),
            ShaderDefVal::UInt("MESH_TERRAIN_V2_COS_STEEP_E6".into(), 258_819),
            ShaderDefVal::UInt("MESH_TERRAIN_STEEP_COS_FULL_E6".into(), 500_000),
            ShaderDefVal::UInt("MESH_TERRAIN_STEEP_COS_NONE_E6".into(), 173_648),
            ShaderDefVal::UInt("MESH_TERRAIN_ROUGHNESS_E6".into(), 950_000),
            ShaderDefVal::UInt("MESH_TERRAIN_REFLECTANCE_E6".into(), 200_000),
            ShaderDefVal::UInt("MESH_TERRAIN_HEIGHT_WIDTH".into(), 3 * tile_w),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_ROW".into(), 3 * tile_h),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_QUADRANT_WORDS".into(), 32),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_VERTEX_WORDS".into(), 11),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_QUADRANTS".into(), 36),
            ShaderDefVal::UInt("MESH_TERRAIN_QUAD_VERTICES".into(), 289),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_MAX_OVERLAYS".into(), 12),
            ShaderDefVal::UInt("MESH_TERRAIN_PALETTE_IMAGES".into(), 384),
            ShaderDefVal::UInt("MESH_TERRAIN_PALETTE_ENTRIES".into(), 400),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_NEAR".into(), 2048),
            ShaderDefVal::UInt("MESH_TERRAIN_DETAIL_FAR".into(), 4096),
            ShaderDefVal::UInt("MESH_TERRAIN_FLAG_TWO_COMPONENT".into(), 1 << 9),
            ShaderDefVal::UInt("MESH_TERRAIN_FLAG_FLIP_Y".into(), 1 << 10),
        ];
        let defs = [
            "DEPTH_PREPASS",
            "DISTANCE_FOG",
            "ENVIRONMENT_MAP",
            "MULTIPLE_LIGHT_PROBES_IN_ARRAY",
            "NVF_PHYSICAL_PBR",
            "NVF_PBR_METAL",
            "NVF_PBR_REFLECT",
            "NVF_CANOPY",
            "NVF_CROWN_SHADOW",
            "NVF_AMBIENT_OCCLUSION",
            "NVF_BEND_SHADOWS",
            "NVF_RTGI_VOLUME",
            "NVF_AERIAL_LUT",
            "MESH_TERRAIN_BLEND",
            "OUTER_TERRAIN_BLEND",
            "BINDLESS",
            "OUTER_ALPHA_OR_DITHER",
        ];
        let compiled = compiler.compile_with_vals("nvforever/outer_world_draw.wesl", &defs, &vals);
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Fragment && e.name == "fragment"),
            "terrain blend sub={sub}: missing fragment entry point"
        );
    }
}
