//! Validates `nvforever/src/treelod_gpu.wgsl` (all 3 compute entry points: `cull`,
//! `prefix_sum`, `compact`) and `nvforever/src/tree.wesl` with `TREE_BILLBOARD_GPU` across
//! both main pass and prepass shader-def permutations via Naga + SPIR-V codegen.

mod support;
use support::Compiler;

#[test]
fn treelod_gpu_compute_wgsl_parses_and_validates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nvforever/src/treelod_gpu.wgsl");
    let src = std::fs::read_to_string(&path).expect("read treelod_gpu.wgsl");
    let module = naga::front::wgsl::parse_str(&src)
        .unwrap_or_else(|e| panic!("WGSL parse failed:\n{}", e.emit_to_string(&src)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    let info = validator
        .validate(&module)
        .unwrap_or_else(|e| panic!("Naga validation failed:\n{}", e.emit_to_string(&src)));

    for entry in ["cull", "prefix_sum", "compact"] {
        assert!(
            module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Compute && e.name == entry),
            "missing compute entry point {entry}"
        );
        naga::back::spv::write_vec(
            &module,
            &info,
            &naga::back::spv::Options::default(),
            Some(&naga::back::spv::PipelineOptions {
                shader_stage: naga::ShaderStage::Compute,
                entry_point: entry.into(),
            }),
        )
        .unwrap_or_else(|e| panic!("SPIR-V codegen failed for {entry}: {e:?}"));
    }
}

#[test]
fn tree_wesl_billboard_gpu_compiles_for_main_and_prepass_variants() {
    let mut compiler = Compiler::with_physical_pbr();

    let main_variants: &[&[&str]] = &[
        &[
            "TREE_BILLBOARD_GPU",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_NORMALS",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
        ],
        &[
            "TREE_BILLBOARD_GPU",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_NORMALS",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
            "SOFT_EDGES",
            "NVF_CANOPY",
            "NVF_PHYSICAL_PBR",
        ],
        &[
            "TREE_BILLBOARD_GPU",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_NORMALS",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
            "PREPASS_COVERAGE",
            "NVF_CANOPY",
            "NVF_PHYSICAL_PBR",
        ],
    ];

    for defs in main_variants {
        let compiled = compiler.compile("nvforever/tree.wesl", defs);
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex"),
            "missing vertex entry for {defs:?}"
        );
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Fragment && e.name == "fragment"),
            "missing fragment entry for {defs:?}"
        );
        naga::back::spv::write_vec(
            &compiled.module,
            &compiled.info,
            &naga::back::spv::Options::default(),
            Some(&naga::back::spv::PipelineOptions {
                shader_stage: naga::ShaderStage::Vertex,
                entry_point: "vertex".into(),
            }),
        )
        .unwrap_or_else(|e| panic!("main vertex SPIR-V failed for {defs:?}: {e:?}"));
    }

    let prepass_variants: &[&[&str]] = &[
        &[
            "TREE_BILLBOARD_GPU",
            "PREPASS_PIPELINE",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
        ],
        &[
            "TREE_BILLBOARD_GPU",
            "PREPASS_PIPELINE",
            "MOTION_VECTOR_PREPASS",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
        ],
        &[
            "TREE_BILLBOARD_GPU",
            "PREPASS_PIPELINE",
            "NORMAL_PREPASS",
            "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
            "MOTION_VECTOR_PREPASS",
            "VISIBILITY_RANGE_DITHER",
            "VERTEX_NORMALS",
            "VERTEX_UVS_A",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
        ],
    ];

    for defs in prepass_variants {
        let compiled = compiler.compile("nvforever/tree.wesl", defs);
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Vertex && e.name == "vertex"),
            "missing prepass vertex entry for {defs:?}"
        );
        naga::back::spv::write_vec(
            &compiled.module,
            &compiled.info,
            &naga::back::spv::Options::default(),
            Some(&naga::back::spv::PipelineOptions {
                shader_stage: naga::ShaderStage::Vertex,
                entry_point: "vertex".into(),
            }),
        )
        .unwrap_or_else(|e| panic!("prepass vertex SPIR-V failed for {defs:?}: {e:?}"));
    }
}
