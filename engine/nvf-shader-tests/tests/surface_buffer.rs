//! The thin surface buffer's shader side (#6151, slices S1 and S2; nvforever surface_buffer.rs,
//! nvf-assets surface_buffer.wesl, engine/vendor/README.md): bevy_pbr's `FragmentOutput` gains
//! one `nvf_surface_<n>` member a target under the def `NVF_SURFACE_BUFFER`, which the mesh
//! pipeline pushes only with the key bit, and the NIF main pass writes them where it read the
//! view's reflection cube. Held here, without a render device:
//!
//! - without the def, every world material composes to the very text it did before the buffer
//!   (its members and the NIF writer's lines taken out): the switch off is main;
//! - with it, every material that returns `FragmentOutput` composes and validates, with outputs
//!   at locations 1 and 2; the first-person entry point's own struct has them too, written 0;
//! - the NIF writer is in the composed text only with the reflection gate's opt-in and the view's
//!   cube (display-value and Physical lighting; the probe array's binding array is beyond the
//!   validator here), and never for skin,
//!   eyes, hair or a first-person shape; nvforever's passes over the buffer compose and validate;
//! - a `FragmentOutput` local that sets no `nvf_surface_<n>` writes zero on SPIR-V, HLSL and MSL:
//!   Naga's back ends zero-initialise a local declared without a value (plan of #6151, risk 1);
//! - (#8634 slice a) every opaque material's general writer stores both targets from values it
//!   computes, with its kind (solid, or foliage for grass and trees), before the NIF reflection
//!   writer, which passes the kind through; never for a first-person shape.

mod support;
use support::{Compiled, Compiler};

const DEF: &str = "NVF_SURFACE_BUFFER";
const FORWARD_IO: &str = "bevy_pbr/render/forward_io.wesl";
const NIF: &str = "nvf_assets/nif_material.wesl";

/// The world materials whose main pass returns bevy_pbr's forward `FragmentOutput`, with the
/// defs of their common variants (as ambient_occlusion_lighting.rs lists them).
const MATERIALS: &[(&str, &[&str])] = &[
    ("nvf_assets/nif_material.wesl", &[]),
    ("nvf_assets/nif_material.wesl", &["MAY_DISCARD"]),
    ("nvforever/terrain.wesl", &[]),
    ("nvforever/grass.wesl", &[]),
    ("nvforever/tree.wesl", &["TREE_LEAVES"]),
    ("nvforever/codemod_pbr.wesl", &[]),
    ("bevy_pbr/render/pbr.wesl", &[]),
    ("bevy_pbr/render/pbr.wesl", &["ENVIRONMENT_MAP"]),
];

fn source(relative: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join(relative);
    std::fs::read_to_string(path).unwrap_or_else(|_| panic!("{relative}")).replace("\r\n", "\n")
}

fn forward_io_source() -> String {
    source("vendor/bevy_pbr/src/render/forward_io.wesl")
}

fn nif_source() -> String {
    source("nvf-assets/src/nif_material.wesl")
}

/// `text` once in `out`, taken out.
fn cut(out: &mut String, text: &str) {
    assert_eq!(out.matches(text).count(), 1, "{text}");
    *out = out.replacen(text, "", 1);
}

/// From `from` through `through` (the first `through` after it), once in `out`, taken out.
fn cut_span(out: &mut String, from: &str, through: &str) {
    assert_eq!(out.matches(from).count(), 1, "{from}");
    let start = out.find(from).unwrap();
    let end = start + out[start..].find(through).unwrap_or_else(|| panic!("{through} after {from}")) + through.len();
    out.replace_range(start..end, "");
}

/// forward_io.wesl as it was before the buffer: its lines in `FragmentOutput` taken out.
fn without_the_buffer(source: &str) -> String {
    let mut out = source.to_string();
    for line in [
        "    // NVForever surface buffer (engine/vendor/README.md, #6151): one member a target of\n",
        "    // bevy_core_pipeline's `NVF_SURFACE_BUFFER_TARGETS`, in its order, under the def bevy_pbr's\n",
        "    // mesh pipeline pushes with `MeshPipelineKey::NVF_SURFACE_BUFFER`. Unset, it is zero.\n",
        "    @if(NVF_SURFACE_BUFFER)\n    @location(1) nvf_surface_0: vec4<f32>,\n",
        "    @if(NVF_SURFACE_BUFFER)\n    @location(2) nvf_surface_1: vec4<f32>,\n",
        "    @if(NVF_SURFACE_BUFFER)\n    @location(3) nvf_surface_2: vec4<f32>,\n",
    ] {
        cut(&mut out, line);
    }
    assert!(!out.contains(DEF) && !out.contains("nvf_surface_"), "every line of the buffer found");
    out
}

/// Every world material's Phase G2 full G-buffer writer: the shader, its file under the
/// engine folder and the material flag constant it sets.
const GENERAL_WRITERS: &[(&str, &str, &str)] = &[
    (NIF, "nvf-assets/src/nif_material.wesl", "FLAG_VALID"),
    ("nvforever/terrain.wesl", "nvforever/src/terrain.wesl", "FLAG_TERRAIN"),
    ("nvforever/grass.wesl", "nvforever/src/grass.wesl", "FLAG_FOLIAGE"),
    ("nvforever/tree.wesl", "nvforever/src/tree.wesl", "FLAG_FOLIAGE"),
    ("nvforever/codemod_pbr.wesl", "nvforever/src/codemod_pbr.wesl", "FLAG_VALID"),
    (FORWARD_PBR, "vendor/bevy_pbr/src/render/pbr.wesl", "FLAG_VALID"),
];

const FORWARD_PBR: &str = "bevy_pbr/render/pbr.wesl";

/// A material's file as it was before Phase G2's G-buffer writer: its `surface_buffer` import
/// and its `@if(... NVF_SURFACE_BUFFER ...)` write block taken out.
fn without_the_general_writer(source: &str) -> String {
    let mut out = source.to_string();
    for line in [
        "// NVForever surface buffer, the general writer's encoding (#8634).\n",
        "        // [design, #8634] NVForever surface buffer, the general writer (nvf_assets\n        // surface_buffer.wesl): the normal and perceptual roughness the call above lit with, mark\n        // 0, W 0; solid (tree trunks, the code mods' stock content; engine/vendor/README.md).\n        // Unlit: no data.\n",
    ] {
        if out.contains(line) {
            cut(&mut out, line);
        }
    }
    // Strip the `surface_buffer` import statement (single-line or multi-line).
    let import_at = out.find("nvf_assets::surface_buffer::").expect("surface_buffer import");
    let import_start = out[..import_at].rfind('\n').map_or(0, |n| n + 1);
    let import_start = if out[..import_start].ends_with("@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE)\n") {
        import_start - "@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE)\n".len()
    } else {
        import_start
    };
    let import_end = import_at + out[import_at..].find(";\n").expect("import end") + 2;
    out.replace_range(import_start..import_end, "");
    // Strip the `@if(... NVF_SURFACE_BUFFER ...)` write block.
    let block_at = out.find("NVF_SURFACE_BUFFER").expect("NVF_SURFACE_BUFFER block");
    let block_start = out[..block_at].rfind('\n').map_or(0, |n| n + 1);
    let block_end = block_at + out[block_at..].find("out.nvf_surface_2").expect("nvf_surface_2 write");
    let block_end = block_end + out[block_end..].find("}\n").expect("block close") + 2;
    out.replace_range(block_start..block_end, "");
    assert!(!out.contains(DEF) && !out.contains("nvf_surface"), "every line of the G-buffer writer found");
    out
}

/// The condition of every line of the NIF writer (nif_material.wesl).
const WRITER: &str = "@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE && !FIRST_PERSON_DEPTH && NVF_PBR_REFLECT && ENVIRONMENT_MAP && !NVF_SKIN_SSS && !NVF_EYE && !NVF_HAIR && !STANDARD_MATERIAL_CLEARCOAT && !STANDARD_MATERIAL_ANISOTROPY)";

/// nif_material.wesl as it was before the buffer: the writer's import, functions and lines, and
/// the first-person struct's members taken out, its return as it was.
fn nif_without_the_buffer(source: &str) -> String {
    let mut out = source.to_string();
    cut_span(
        &mut out,
        "// The surface buffer's writer (#6151, Phase G2):",
        &format!("{} && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_cube_spec_ao;\n", WRITER.trim_end_matches(')')),
    );
    cut_span(&mut out, "\n// [design, #6151] The thin surface buffer's weight W", "    return MARK_VIEW_CUBE;\n}\n");
    cut_span(&mut out, "    // The surface buffer's targets (#6151, Phase G1/G2,", "    @location(3) nvf_surface_2: vec4<f32>,\n");
    cut(&mut out, "    @if(!NVF_SURFACE_BUFFER) return FirstPersonOutput(out.color, first_person_depth::squeeze(in.position.z));\n    @if(NVF_SURFACE_BUFFER) return FirstPersonOutput(out.color, first_person_depth::squeeze(in.position.z), out.nvf_surface_0, out.nvf_surface_1, out.nvf_surface_2);\n");
    out = out.replacen("    let out = nif_fragment(in, is_front);\n", "    let out = nif_fragment(in, is_front);\n    return FirstPersonOutput(out.color, first_person_depth::squeeze(in.position.z));\n", 1);
    cut_span(&mut out, "        // [design, #6151] The thin surface buffer (nvf_assets surface_buffer.wesl), where the\n", "            out.nvf_surface_1 = vec4(nvf_surface_cube_weight(");
    cut(&mut out, "pbr_input.material.base_color.rgb, pbr_input.material.metallic, pbr_input.material.reflectance, pbr_input.material.perceptual_roughness, pbr_input.N, pbr_input.V, pbr_input.specular_occlusion), out.nvf_surface_1.a);\n        }\n");
    cut_span(&mut out, "    // [design, Phase G2] Full G-buffer targets for every opaque main-pass NIF", "        out.nvf_surface_1 = vec4(sqrt(saturate(out.nvf_surface_1.rgb * (1.0 - holes_band) * nvf_surface_fog_share(nvf_fog_white, nvf_fog_black))), out.nvf_surface_1.a);\n    }\n");
    assert!(!out.contains(DEF) && !out.contains("nvf_surface") && !out.contains("6151"), "every line of the buffer found");
    out
}

/// The composed WGSL's top-level items, each whole, sorted (rt_spike.rs: two shader caches
/// compose the same source with its items in different orders).
fn items(wgsl: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut item, mut depth) = (String::new(), 0i32);
    for line in wgsl.lines() {
        if line.trim().is_empty() && depth == 0 {
            continue;
        }
        item.push_str(line);
        item.push('\n');
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        let t = line.trim_end();
        if depth == 0 && (t.ends_with(';') || t.ends_with('}')) {
            out.push(std::mem::take(&mut item));
        }
    }
    assert!(item.trim().is_empty() && depth == 0, "the composed text ends inside an item: {item}");
    out.sort();
    out
}

/// The locations of the fragment entry point's outputs.
fn fragment_locations(compiled: &Compiled) -> Vec<u32> {
    let entry = compiled
        .module
        .entry_points
        .iter()
        .find(|e| e.stage == naga::ShaderStage::Fragment)
        .expect("a fragment entry point");
    let result = entry.function.result.as_ref().expect("the fragment's output");
    let bindings: Vec<&naga::Binding> = match &compiled.module.types[result.ty].inner {
        naga::TypeInner::Struct { members, .. } => members.iter().filter_map(|m| m.binding.as_ref()).collect(),
        _ => result.binding.iter().collect(),
    };
    bindings
        .into_iter()
        .filter_map(|b| match b {
            naga::Binding::Location { location, .. } => Some(*location),
            _ => None,
        })
        .collect()
}

#[test]
fn no_def_composes_as_main() {
    let before = without_the_buffer(&forward_io_source());
    let mut extras: Vec<(&str, Vec<&str>)> = MATERIALS.iter().map(|(s, d)| (*s, d.to_vec())).collect();
    extras.push(("nvf_assets/nif_material.wesl", vec!["FIRST_PERSON_DEPTH"]));
    // The writer's own variants: with the gate's opt-in and the view's cube (it is compiled out
    // without the def all the same).
    extras.push((NIF, vec!["ENVIRONMENT_MAP", "NVF_PBR_REFLECT"]));
    // Not MULTIPLE_LIGHT_PROBES_IN_ARRAY: its `binding_array` of cubes is beyond the capabilities
    // the support's validator allows (no test of this crate composes the array path).
    extras.push((NIF, vec!["ENVIRONMENT_MAP", "NVF_PBR_REFLECT", "MAY_DISCARD"]));
    let nif_before = nif_without_the_buffer(&nif_source());
    for (shader, extra) in extras {
        let gate = extra.contains(&"NVF_PBR_REFLECT");
        let compiler = || if gate { Compiler::with_reflection_gate() } else { Compiler::with_ambient_occlusion_hook() };
        let now = compiler().compile(shader, &extra).wgsl.clone();
        let mut then = compiler();
        then.register(FORWARD_IO, before.clone());
        then.register(NIF, nif_before.clone());
        for (other, path, _) in GENERAL_WRITERS.iter().filter(|(name, ..)| *name != NIF) {
            then.register(other, without_the_general_writer(&source(path)));
        }
        let then = then.compile(shader, &extra).wgsl.clone();
        assert!(!now.contains("nvf_surface_"), "{shader} {extra:?}: a member of the buffer composed without the def");
        assert_eq!(now.len(), then.len(), "{shader} {extra:?}: the composed text's length differs without the def");
        let (now, then) = (items(&now), items(&then));
        if let Some(item) = now.iter().find(|i| !then.contains(i)) {
            panic!("{shader} {extra:?}: composed without the def but not before the buffer:\n{item}");
        }
        assert!(now == then, "{shader} {extra:?}: the composed items differ without the def");
    }
}

#[test]
fn opaque_materials_write_locations_1_and_2_under_def() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (shader, extra) in MATERIALS {
        let off = compiler.compile(shader, extra);
        assert_eq!(fragment_locations(&off), vec![0], "{shader} {extra:?} without the def");
        let mut defs = extra.to_vec();
        defs.push(DEF);
        // Composed and validated by Naga (support.rs), as the game's pipeline would be.
        let on = compiler.compile(shader, &defs);
        let mut locations = fragment_locations(&on);
        locations.sort();
        assert_eq!(locations, vec![0, 1, 2, 3], "{shader} {defs:?}");
        assert!(
            on.wgsl.contains("nvf_surface_0") && on.wgsl.contains("nvf_surface_1") && on.wgsl.contains("nvf_surface_2"),
            "{shader} {defs:?}"
        );
    }
    // The first-person entry point squeezes its depth and returns its own struct, which has the
    // buffer's outputs under the def (normal/roughness/flags/albedo/metallic with MARK_NONE) and
    // none without it.
    let first_person = compiler.compile(NIF, &["FIRST_PERSON_DEPTH"]);
    assert_eq!(fragment_locations(&first_person), vec![0]);
    let first_person = compiler.compile(NIF, &["FIRST_PERSON_DEPTH", DEF]);
    let mut locations = fragment_locations(&first_person);
    locations.sort();
    assert_eq!(locations, vec![0, 1, 2, 3]);
    assert!(has_function(&first_person, "nvf_surface_0") && has_function(&first_person, "nvf_surface_2"));
}

/// Phase G2: every opaque world shader emits full G-buffer targets (nvf_surface_0, nvf_surface_1,
/// nvf_surface_2) when NVF_SURFACE_BUFFER is defined.
#[test]
fn all_opaque_world_shaders_write_gbuffer_under_def() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (shader, extra) in [
        ("nvf_assets/nif_material.wesl", &[][..]),
        ("nvf_assets/nif_material.wesl", &["FIRST_PERSON_DEPTH"][..]),
        ("nvforever/terrain.wesl", &[][..]),
        ("nvforever/grass.wesl", &[][..]),
        ("nvforever/tree.wesl", &["TREE_LEAVES"][..]),
        ("nvforever/codemod_pbr.wesl", &[][..]),
        (FORWARD_PBR, &[][..]),
    ] {
        let mut defs = extra.to_vec();
        defs.push(DEF);
        let compiled = compiler.compile(shader, &defs);
        assert!(has_function(&compiled, "nvf_surface_0"), "{shader} {defs:?}: missing nvf_surface_0 call");
        assert!(has_function(&compiled, "nvf_surface_2"), "{shader} {defs:?}: missing nvf_surface_2 call");
    }
}

/// Whether `value` is a constant expression of `function` (a literal, a module constant, a zero
/// value, or a vector made of them).
fn constant(function: &naga::Function, value: naga::Handle<naga::Expression>) -> bool {
    match &function.expressions[value] {
        naga::Expression::Literal(_) | naga::Expression::Constant(_) | naga::Expression::ZeroValue(_) => true,
        naga::Expression::Compose { components, .. } => components.iter().all(|c| constant(function, *c)),
        naga::Expression::Splat { value, .. } => constant(function, *value),
        _ => false,
    }
}

/// Whether `function` stores, anywhere in its body, a value that is not a constant into member
/// `member` of its local `local`.
fn stores_into_member(function: &naga::Function, local: naga::Handle<naga::LocalVariable>, member: u32) -> bool {
    fn walk(block: &naga::Block, f: &naga::Function, local: naga::Handle<naga::LocalVariable>, member: u32) -> bool {
        block.iter().any(|s| match s {
            naga::Statement::Store { pointer, value } => {
                let into = matches!(f.expressions[*pointer], naga::Expression::AccessIndex { base, index }
                    if index == member && matches!(f.expressions[base], naga::Expression::LocalVariable(l) if l == local));
                into && !constant(f, *value)
            }
            naga::Statement::Block(b) => walk(b, f, local, member),
            naga::Statement::If { accept, reject, .. } => walk(accept, f, local, member) || walk(reject, f, local, member),
            naga::Statement::Switch { cases, .. } => cases.iter().any(|c| walk(&c.body, f, local, member)),
            naga::Statement::Loop { body, continuing, .. } => walk(body, f, local, member) || walk(continuing, f, local, member),
            _ => false,
        })
    }
    walk(&function.body, function, local, member)
}

/// The buffer's members of the forward `FragmentOutput` that some function of `compiled` stores
/// a computed (not constant) value into, in a local of that type.
fn stored_members(compiled: &Compiled) -> Vec<String> {
    let module = &compiled.module;
    let output = module.types.iter().find_map(|(handle, t)| match &t.inner {
        naga::TypeInner::Struct { members, .. }
            if t.name.as_deref().is_some_and(|n| n.contains("FragmentOutput"))
                && members.iter().any(|m| m.name.as_deref().is_some_and(|n| n.contains("nvf_surface_0"))) =>
        {
            Some((handle, members))
        }
        _ => None,
    });
    let Some((output, members)) = output else { return Vec::new() };
    let mut stored = Vec::new();
    for function in module.functions.iter().map(|(_, f)| f).chain(module.entry_points.iter().map(|e| &e.function)) {
        for (local, _) in function.local_variables.iter().filter(|(_, l)| l.ty == output) {
            for (index, member) in members.iter().enumerate() {
                let name = member.name.clone().unwrap_or_default();
                if name.contains("nvf_surface_") && !stored.contains(&name) && stores_into_member(function, local, index as u32) {
                    stored.push(name);
                }
            }
        }
    }
    stored.sort();
    stored
}

/// Phase G2 + #8634: every opaque material's general writer, under the def, stores all three
/// G-buffer targets from computed values and tags its 8-bit material flag (`FLAG_VALID`,
/// `FLAG_TERRAIN`, `FLAG_FOLIAGE`, etc.). Without the def no variant stores into them.
#[test]
fn every_opaque_material_writes_both_targets_with_its_kind() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (shader, extra) in MATERIALS {
        let mut defs = extra.to_vec();
        defs.push(DEF);
        let on = compiler.compile(shader, &defs);
        let stored = stored_members(&on);
        assert!(
            stored.contains(&"nvf_surface_0".to_string()) && stored.contains(&"nvf_surface_2".to_string()),
            "{shader} {defs:?}: expected G-buffer target stores, got {stored:?}"
        );
        let (_, path, flag) = GENERAL_WRITERS.iter().find(|(name, ..)| name == shader).unwrap_or_else(|| panic!("{shader}: no general writer listed"));
        assert!(source(path).contains(flag), "{path}: expected {flag}");
        assert!(stored_members(&compiler.compile(shader, extra)).is_empty(), "{shader} {extra:?} without the def");
    }
    for (name, ..) in GENERAL_WRITERS {
        assert!(MATERIALS.iter().any(|(shader, _)| shader == name), "{name}: compiled above");
    }
}

/// The NIF material writes the reflection cube's normal/roughness/mark/weight on reflective
/// authored surfaces, then sets target 1's 8-bit flags and target 2's albedo/metallic for every
/// opaque NIF, and preserves target 1's flags through the reflection fog-share encode.
#[test]
fn the_nif_general_writer_comes_before_the_reflection_writer() {
    let nif = nif_source();
    let reflection = nif.find("        // [design, #6151] The thin surface buffer (nvf_assets surface_buffer.wesl), where the\n").unwrap();
    let general = nif.find("    // [design, Phase G2] Full G-buffer targets for every opaque main-pass NIF").unwrap();
    let fog_share = nif.find("    // [design: approximate, #6151] The surface buffer's weight:").unwrap();
    assert!(reflection < general && general < fog_share, "reflection writer, Phase G2 G-buffer fill, then fog-share encode");
    assert!(nif.contains("out.nvf_surface_1.a = nvf_surface_encode_flags(nvf_flags);\n"), "Phase G2 writes 8-bit flags");
    assert!(nif.contains("nvf_surface_fog_share(nvf_fog_white, nvf_fog_black))), out.nvf_surface_1.a);\n"), "fog-share preserves target 1 alpha flags");
    let mut compiler = Compiler::with_reflection_gate();
    let both = compiler.compile(NIF, &["ENVIRONMENT_MAP", "NVF_PBR_REFLECT", DEF]);
    assert!(writes(&both), "the reflection writer with the cube");
    assert_eq!(stored_members(&both), ["nvf_surface_0", "nvf_surface_1", "nvf_surface_2"]);
    let first_person = compiler.compile(NIF, &["FIRST_PERSON_DEPTH", DEF]);
    assert!(has_function(&first_person, "nvf_surface_0") && has_function(&first_person, "nvf_surface_2"));
}

/// Whether the composed module has a function whose name holds `name`.
fn has_function(compiled: &Compiled, name: &str) -> bool {
    compiled.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(name)))
}

/// Whether the composed NIF fragment has the writer (its weight function).
fn writes(compiled: &Compiled) -> bool {
    has_function(compiled, "nvf_surface_cube_weight")
}

/// Whether the writer's fog share (nvf_assets surface_buffer.wesl `nvf_surface_fog_share`, the
/// post-lighting step's secant from black to white) is composed in. Only that it is there: its
/// numbers are held by the CPU mirror's test (nvforever surface_buffer/reflect.rs `fog_share`).
fn takes_the_fog_share(compiled: &Compiled) -> bool {
    has_function(compiled, "nvf_surface_fog_share")
}

/// The NIF writer is there only where the gate lets the fragment read the view's cube, in the
/// display-value and the Physical light loops; never for skin or a first-person shape. Where it
/// is, its fog share (two runs of the post-lighting step) composes and validates with the
/// distance fog and without. Every variant validates. The probe array (MULTIPLE_LIGHT_PROBES_IN_ARRAY, the
/// mark's second value) is left out: its `binding_array` of cubes is beyond the support's
/// validator.
#[test]
fn the_nif_writer_is_where_the_cube_is_read() {
    let cube = ["ENVIRONMENT_MAP", "NVF_PBR_REFLECT", DEF];
    for (physical, mut compiler) in [(false, Compiler::with_reflection_gate()), (true, Compiler::with_physical_pbr_and_pairing())] {
        let mut variants: Vec<(Vec<&'static str>, bool)> = vec![
            (cube.to_vec(), true),
            ([&cube[..], &["MAY_DISCARD"][..]].concat(), true),
            ([&cube[..], &["DISTANCE_FOG", "NVF_AMBIENT_OCCLUSION"][..]].concat(), true),
            // The ambient occlusion row alone (W takes its factor on the cube's light).
            ([&cube[..], &["NVF_AMBIENT_OCCLUSION"][..]].concat(), true),
            // The fog alone. Not TONEMAP_IN_SHADER: bevy_core_pipeline's tonemapping is not
            // registered with the support's compiler.
            ([&cube[..], &["DISTANCE_FOG"][..]].concat(), true),
            ([&cube[..], &["FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..]].concat(), false),
            (vec!["ENVIRONMENT_MAP", DEF], false),
            (vec!["NVF_PBR_REFLECT", DEF], false),
            (cube[..2].to_vec(), false),
        ];
        if physical {
            for (defs, _) in &mut variants {
                defs.push("NVF_PHYSICAL_PBR");
            }
        }
        for (defs, expected) in variants {
            let compiled = compiler.compile(NIF, &defs);
            assert_eq!(writes(&compiled), expected, "physical={physical} {defs:?}");
            assert_eq!(takes_the_fog_share(&compiled), expected, "physical={physical} {defs:?}: the fog's share");
        }
    }
    // Skin: its sky reflection is the subsurface hook's own (nvforever sss/hook.rs), not the
    // cube's plain weight, so no writer (physical_pbr.rs's split skin, with the opt-in).
    let skin = ["NVF_PHYSICAL_PBR", "ENVIRONMENT_MAP", "NVF_SKIN_SSS", "NVF_SKIN_SPLIT", "NVF_SKIN_ALBEDO", "DEPTH_PREPASS", "NVF_PBR_REFLECT", DEF];
    assert!(!writes(&Compiler::with_sss(true).compile(NIF, &skin)), "{skin:?}");
}

/// The global the ambient occlusion's hook leaves its factor on the cube's light in (nvforever
/// ssao_lighting.wesl `nvf_cube_spec_ao`), if composed.
fn cube_ao_global(compiled: &Compiled) -> Option<naga::Handle<naga::GlobalVariable>> {
    compiled.module.global_variables.iter().find(|(_, g)| g.name.as_deref().is_some_and(|n| n.contains("nvf_cube_spec_ao"))).map(|(h, _)| h)
}

/// The composed functions whose names hold `name`.
fn functions<'a>(compiled: &'a Compiled, name: &'a str) -> impl Iterator<Item = &'a naga::Function> + 'a {
    compiled.module.functions.iter().map(|(_, f)| f).filter(move |f| f.name.as_deref().is_some_and(|n| n.contains(name)))
}

/// Whether `function` stores into `global` anywhere in its body.
fn stores_into(function: &naga::Function, global: naga::Handle<naga::GlobalVariable>) -> bool {
    fn walk(block: &naga::Block, f: &naga::Function, g: naga::Handle<naga::GlobalVariable>) -> bool {
        block.iter().any(|s| match s {
            naga::Statement::Store { pointer, .. } => matches!(f.expressions[*pointer], naga::Expression::GlobalVariable(h) if h == g),
            naga::Statement::Block(b) => walk(b, f, g),
            naga::Statement::If { accept, reject, .. } => walk(accept, f, g) || walk(reject, f, g),
            naga::Statement::Switch { cases, .. } => cases.iter().any(|c| walk(&c.body, f, g)),
            naga::Statement::Loop { body, continuing, .. } => walk(body, f, g) || walk(continuing, f, g),
            _ => false,
        })
    }
    walk(&function.body, function, global)
}

/// Whether `function` reads `global` (any expression naming it).
fn names(function: &naga::Function, global: naga::Handle<naga::GlobalVariable>) -> bool {
    function.expressions.iter().any(|(_, e)| matches!(e, naga::Expression::GlobalVariable(h) if *h == global))
}

/// The writer's W takes the ambient occlusion's factor on the cube's light from the lighting
/// itself (#6151): the hook stores the very factor it scales the cube's specular light by in one
/// private global, in the display-value and in the Physical light loop, and the writer reads that
/// global and works out no factor of its own. Without the ambient occlusion row there is no such
/// global and the writer's factor is 1.
#[test]
fn the_writers_occlusion_is_the_lightings() {
    use support::production_hook_resolve::{resolve, vendored};
    // The text of the vendored pbr_functions.wesl's hooks (#6219), resolved for each loop:
    // each loop sets the factor once, to the value it multiplies the cube's light by.
    let display = resolve(&vendored(), &["NVF_LIGHTS_DISPLAY"]);
    let physical = resolve(&vendored(), &["NVF_LIGHTS_PHYSICAL"]);
    assert!(display.contains("        environment_light.specular *= nvf_ao_spec;\n        nvf_cube_spec_ao = nvf_ao_spec;\n"));
    assert!(physical.contains("    nvf_cube_spec_ao = nvf_specular_ao(NdotV, nvf_ao_ambient * nvf_ibl_sky_factor, roughness);\n    @if(NVF_AMBIENT_OCCLUSION)\n    let nvf_ibl_spec_ao = specular_occlusion * nvf_cube_spec_ao;\n"));
    for run in [&display, &physical] {
        assert_eq!(run.matches("nvf_cube_spec_ao = ").count(), 1, "one place sets the factor in each loop");
    }
    let nif = nif_source();
    assert!(nif.contains("* specular_occlusion * nvf_surface_cube_ao();\n}"), "W takes the factor");
    assert!(nif.contains("    @if(NVF_AMBIENT_OCCLUSION) ao = nvf_cube_spec_ao;\n"), "read, as the hook left it");
    let writer = &nif[nif.find("fn nvf_surface_cube_weight(").unwrap()..nif.find("fn nvf_surface_cube_mark(").unwrap()];
    for formula in ["nvf_specular_visibility(", "nvf_specular_ao(", "nvf_ambient_visibility(", "nvf_physical_occlusion("] {
        assert!(!writer.contains(formula), "the writer works out no factor of its own: {formula}");
    }
    // Composed: the lighting stores into the global, the writer reads it, in both loops.
    let cube = ["ENVIRONMENT_MAP", "NVF_PBR_REFLECT", DEF];
    for (physical, mut compiler) in [(false, Compiler::with_reflection_gate()), (true, Compiler::with_physical_pbr_and_pairing())] {
        let loop_def: &[&'static str] = if physical { &["NVF_PHYSICAL_PBR"] } else { &[] };
        let on = compiler.compile(NIF, &[&cube[..], loop_def, &["NVF_AMBIENT_OCCLUSION"][..]].concat());
        let global = cube_ao_global(&on).unwrap_or_else(|| panic!("physical={physical}: the factor's global"));
        let named = on.module.global_variables.iter().filter(|(_, g)| g.name.as_deref().is_some_and(|n| n.contains("nvf_cube_spec_ao"))).count();
        assert_eq!(named, 1, "physical={physical}: exactly one global of the factor's name (the writer reads the one the lighting sets)");
        assert_eq!(on.module.global_variables[global].space, naga::AddressSpace::Private, "physical={physical}");
        assert!(functions(&on, "apply_pbr_lighting").any(|f| stores_into(f, global)), "physical={physical}: the lighting sets it");
        assert!(functions(&on, "nvf_surface_cube_ao").any(|f| names(f, global)), "physical={physical}: the writer reads it");
        let off = compiler.compile(NIF, &[&cube[..], loop_def].concat());
        assert!(writes(&off), "physical={physical}");
        assert!(
            cube_ao_global(&off).is_none_or(|g| !functions(&off, "nvf_surface_cube_ao").any(|f| names(f, g))),
            "physical={physical}: no factor read without the ambient occlusion row"
        );
    }
}

/// nvforever's passes over the buffer: the first-sample resolve, the developer view in each of
/// its channels (the bounce light's kind, #8634, among them) and the count, which binds both
/// targets.
#[test]
fn the_buffer_passes_compose() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    let resolve = compiler.compile("nvforever/surface_buffer_resolve.wesl", &[]);
    assert!(resolve.module.entry_points.iter().any(|e| e.name == "resolve" && e.stage == naga::ShaderStage::Fragment));
    for def in [
        "VIEW_NORMAL",
        "VIEW_ROUGHNESS",
        "VIEW_MARK",
        "VIEW_WEIGHT",
        "VIEW_ALBEDO",
        "VIEW_METALLIC",
        "VIEW_FLAGS",
        "VIEW_BOUNCE",
    ] {
        let view = compiler.compile("nvforever/surface_buffer_view.wesl", &[def]);
        assert!(view.module.entry_points.iter().any(|e| e.name == "view" && e.stage == naga::ShaderStage::Fragment), "{def}");
    }
    let count = compiler.compile("nvforever/surface_buffer_count.wesl", &[]);
    assert!(count.module.entry_points.iter().any(|e| e.name == "count" && e.stage == naga::ShaderStage::Compute));
    let textures = count.module.global_variables.iter().filter(|(_, v)| matches!(count.module.types[v.ty].inner, naga::TypeInner::Image { .. })).count();
    assert_eq!(textures, 2, "the count reads target 0 and target 1");
}

/// The buffer's reader (slice S3): the screen-space reflection pass on a single-sample view and
/// on a multisampled one (the depth prepass read as a multisampled texture), its self-test's
/// count and its colour pyramid's downsample; each composes and validates, and the multisampled
/// variant binds the multisampled depth and target 0's samples and writes a sample mask.
#[test]
fn the_reflection_pass_composes() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (defs, multisampled) in [(&[][..], false), (&["MULTISAMPLED"][..], true)] {
        let pass = compiler.compile("nvforever/surface_reflections.wesl", defs);
        assert!(pass.module.entry_points.iter().any(|e| e.name == "trace_reflections" && e.stage == naga::ShaderStage::Fragment), "{defs:?}");
        let depths: Vec<bool> = pass.module.global_variables.iter().filter_map(|(_, v)| match pass.module.types[v.ty].inner {
            naga::TypeInner::Image { class: naga::ImageClass::Depth { multi }, dim: naga::ImageDimension::D2, .. } => Some(multi),
            _ => None,
        }).collect();
        assert_eq!(depths, [multisampled], "{defs:?}: one depth binding, multisampled with the def");
        // Multisampled: the buffer's target 0 with its samples, and the output's sample mask
        // (the change goes to the samples on sample 0's surface); single-sample: neither.
        let multisampled_colour = pass.module.global_variables.iter().filter(|(_, v)| matches!(pass.module.types[v.ty].inner, naga::TypeInner::Image { class: naga::ImageClass::Sampled { multi: true, .. }, .. })).count();
        assert_eq!(multisampled_colour, usize::from(multisampled), "{defs:?}");
        let entry = pass.module.entry_points.iter().find(|e| e.name == "trace_reflections").unwrap();
        let result = entry.function.result.as_ref().expect("an output");
        let mask = match &pass.module.types[result.ty].inner {
            naga::TypeInner::Struct { members, .. } => members.iter().any(|m| m.binding == Some(naga::Binding::BuiltIn(naga::BuiltIn::SampleMask))),
            _ => false,
        };
        assert_eq!(mask, multisampled, "{defs:?}: the sample mask only on a multisampled view");
    }
    // A view without temporal anti-aliasing: the deferred trace (into the filter's single-sample
    // texture, no sample mask) and, with FILTER, the filter into the picture (the sample mask on a
    // multisampled view), its texture bound as one more sampled 2D texture.
    let sampled_2d = |compiled: &Compiled| {
        compiled
            .module
            .global_variables
            .iter()
            .filter(|(_, v)| matches!(compiled.module.types[v.ty].inner, naga::TypeInner::Image { class: naga::ImageClass::Sampled { multi: false, .. }, dim: naga::ImageDimension::D2, .. }))
            .count()
    };
    let has_mask = |compiled: &Compiled, name: &str| {
        let entry = compiled.module.entry_points.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(entry.stage, naga::ShaderStage::Fragment, "{name}");
        match &compiled.module.types[entry.function.result.as_ref().expect("an output").ty].inner {
            naga::TypeInner::Struct { members, .. } => members.iter().any(|m| m.binding == Some(naga::Binding::BuiltIn(naga::BuiltIn::SampleMask))),
            _ => false,
        }
    };
    for multisampled in [false, true] {
        let base: &[&str] = if multisampled { &["MULTISAMPLED"] } else { &[] };
        let plain = compiler.compile("nvforever/surface_reflections.wesl", base);
        assert!(!has_mask(&plain, "trace_deferred"), "multisampled={multisampled}: the deferred trace writes one sample");
        assert!(!plain.module.entry_points.iter().any(|e| e.name == "filter_reflections"), "multisampled={multisampled}: the filter only with FILTER");
        let filter = compiler.compile("nvforever/surface_reflections.wesl", &[base, &["FILTER"][..]].concat());
        assert_eq!(has_mask(&filter, "filter_reflections"), multisampled, "multisampled={multisampled}: the filter's sample mask");
        assert_eq!(sampled_2d(&filter), sampled_2d(&plain) + 1, "multisampled={multisampled}: the filter's texture");
    }
    // The developer view's trace (with and without the filter's mean), its picture and its count.
    for defs in [&[][..], &["FILTER"][..], &["MULTISAMPLED"][..], &["MULTISAMPLED", "FILTER"][..]] {
        let pass = compiler.compile("nvforever/surface_reflections.wesl", defs);
        assert!(!has_mask(&pass, "trace_view"), "{defs:?}: the view's trace writes one sample");
        assert!(has_function(&pass, "opaque_picture"), "{defs:?}: opaque_picture composed");
    }
    let view = compiler.compile("nvforever/surface_reflections_view.wesl", &[]);
    assert!(view.module.entry_points.iter().any(|e| e.name == "view" && e.stage == naga::ShaderStage::Fragment));
    assert!(view.module.entry_points.iter().any(|e| e.name == "count" && e.stage == naga::ShaderStage::Compute));
    let view_src = source("nvforever/src/surface_reflections_view.wesl");
    assert!(view_src.contains("textureLoad(shown, rect.zw + xy, 0)"), "developer view applies viewport origin");
    assert!(view_src.contains("textureLoad(shown, rect.zw + id.xy, 0)"), "developer view count applies viewport origin");
    let check = compiler.compile("nvforever/surface_reflections_check.wesl", &[]);
    assert!(check.module.entry_points.iter().any(|e| e.name == "check" && e.stage == naga::ShaderStage::Compute));
    let check_params = check.module.global_variables.iter().find_map(|(_, g)| match &check.module.types[g.ty].inner {
        naga::TypeInner::Struct { members, span } if g.space == naga::AddressSpace::Uniform => Some((members.len(), *span)),
        _ => None,
    });
    assert_eq!(check_params, Some((2, 32)), "CheckParams uniform matches 32-byte layout (rect + origin)");
    let downsample = compiler.compile("nvforever/surface_reflections_downsample.wesl", &[]);
    assert!(downsample.module.entry_points.iter().any(|e| e.name == "downsample" && e.stage == naga::ShaderStage::Fragment));
    assert!(has_function(&downsample, "axis_weights"), "odd-aware downsample helper composed");
    assert_eq!(sampled_2d(&downsample), 1, "downsample keeps its source texture binding");
    let downsample_samplers = downsample
        .module
        .global_variables
        .iter()
        .filter(|(_, v)| matches!(downsample.module.types[v.ty].inner, naga::TypeInner::Sampler { .. }))
        .count();
    assert_eq!(downsample_samplers, 1, "downsample keeps its sampler binding for the even fast path");
}

/// The production local is a plain `var out: FragmentOutput;`: no value of its own, so each
/// back end's zero (below) is what a material that sets no `nvf_surface_<n>` writes.
#[test]
fn production_output_locals_have_no_initial_value() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (shader, extra) in MATERIALS {
        let mut defs = extra.to_vec();
        defs.push(DEF);
        let compiled = compiler.compile(shader, &defs);
        let module = &compiled.module;
        let output = module
            .types
            .iter()
            .find(|(_, t)| {
                t.name.as_deref().is_some_and(|n| n.contains("FragmentOutput"))
                    && matches!(&t.inner, naga::TypeInner::Struct { members, .. } if members.iter().any(|m| m.name.as_deref().is_some_and(|n| n.contains("nvf_surface_0"))))
            })
            .map(|(h, _)| h)
            .unwrap_or_else(|| panic!("{shader} {defs:?}: the forward FragmentOutput with the buffer's member"));
        // A local's initial value is an expression of its own function.
        let locals: Vec<(&naga::Function, &naga::LocalVariable)> = module
            .functions
            .iter()
            .map(|(_, f)| f)
            .chain(module.entry_points.iter().map(|e| &e.function))
            .flat_map(|f| f.local_variables.iter().map(move |(_, l)| (f, l)))
            .filter(|(_, l)| l.ty == output)
            .collect();
        assert!(!locals.is_empty(), "{shader} {defs:?}: a local FragmentOutput");
        for (function, local) in locals {
            let zero = match local.init {
                None => true,
                Some(init) => matches!(function.expressions[init], naga::Expression::ZeroValue(_)),
            };
            assert!(zero, "{shader} {defs:?}: {:?} starts with a value", local.name);
        }
    }
}

/// A fragment that sets the colour alone, as every material but the NIF writer does.
const UNWRITTEN: &str = "
struct FragmentOutput {
    @location(0) color: vec4<f32>,
    @location(1) nvf_surface_0: vec4<f32>,
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = vec4<f32>(position.xy, 0.0, 1.0);
    return out;
}
";

fn unwritten() -> (naga::Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(UNWRITTEN).expect("the test shader parses");
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
        .validate(&module)
        .expect("the test shader validates");
    (module, info)
}

#[test]
fn fragment_output_zero_initialised_per_backend() {
    let (module, info) = unwritten();
    let local = module.entry_points[0].function.local_variables.iter().next().expect("the local `out`").1;
    assert!(local.init.is_none(), "the WGSL front end gives `var out: FragmentOutput;` no value: the back ends choose");

    // SPIR-V: the function's variable is declared with an OpConstantNull initialiser, and
    // location 1 is an output.
    let options = naga::back::spv::Options::default();
    let pipeline = naga::back::spv::PipelineOptions { shader_stage: naga::ShaderStage::Fragment, entry_point: "fragment".into() };
    let words = naga::back::spv::write_vec(&module, &info, &options, Some(&pipeline)).expect("SPIR-V");
    let mut at = 5; // the header
    let (mut nulls, mut function_variables, mut location_1) = (Vec::new(), Vec::new(), false);
    while at < words.len() {
        let count = (words[at] >> 16) as usize;
        let opcode = words[at] & 0xffff;
        let operands = &words[at + 1..at + count];
        match opcode {
            // OpConstantNull: result type, result id.
            46 => nulls.push(operands[1]),
            // OpVariable: result type, result id, storage class, initialiser (optional).
            59 if operands[2] == 7 => function_variables.push(operands.get(3).copied()),
            // OpDecorate <id> Location 1.
            71 if operands.get(1..3) == Some(&[30, 1][..]) => location_1 = true,
            _ => {}
        }
        at += count.max(1);
    }
    assert!(!function_variables.is_empty(), "SPIR-V: a function variable for `out`");
    for init in &function_variables {
        assert!(init.is_some_and(|id| nulls.contains(&id)), "SPIR-V: a function variable without a null initialiser: {function_variables:?}");
    }
    assert!(location_1, "SPIR-V: location 1 is written");

    // HLSL: `FragmentOutput out = (FragmentOutput)0;`, and the second render target is written.
    let mut hlsl = String::new();
    let options = naga::back::hlsl::Options::default();
    let pipeline = naga::back::hlsl::PipelineOptions { entry_point: Some((naga::ShaderStage::Fragment, "fragment".into())) };
    naga::back::hlsl::Writer::new(&mut hlsl, &options, &pipeline).write(&module, &info, None).expect("HLSL");
    assert!(hlsl.lines().any(|l| l.contains("FragmentOutput ") && l.trim_end().ends_with("= (FragmentOutput)0;")), "HLSL:\n{hlsl}");
    assert!(hlsl.contains("SV_Target1"), "HLSL:\n{hlsl}");

    // MSL: `FragmentOutput out = {};` (value-initialised: zero), and colour attachment 1.
    let options = naga::back::msl::Options::default();
    let pipeline = naga::back::msl::PipelineOptions { entry_point: Some((naga::ShaderStage::Fragment, "fragment".into())), ..Default::default() };
    let (msl, _) = naga::back::msl::write_string(&module, &info, &options, &pipeline).expect("MSL");
    assert!(msl.lines().any(|l| l.contains("FragmentOutput ") && l.trim_end().ends_with("= {};")), "MSL:\n{msl}");
    assert!(msl.contains("[[color(1)]]"), "MSL:\n{msl}");
}

#[test]
fn gbuf_skin_hair_eye_classification_tags_compile_cleanly() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for tag in ["NVF_GBUF_SKIN", "NVF_GBUF_HAIR", "NVF_GBUF_EYE"] {
        let compiled = compiler.compile(NIF, &[DEF, tag]);
        let mut locations = fragment_locations(&compiled);
        locations.sort();
        assert_eq!(locations, vec![0, 1, 2, 3], "{tag}: expected 4 color targets");
        assert!(has_function(&compiled, "nvf_surface_encode_flags"), "{tag}: missing flag encoding");
    }
}
