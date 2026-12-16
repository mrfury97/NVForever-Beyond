//! The RT effects' pipeline-cache spike (nvf-assets nif_material.rs `RT_SPIKE_DEF`; nvforever
//! rt_shadows, slice S1a of the RT lamp shadows, docs/design/rt-shadows.md): the NIF main pass
//! with `NVF_RT_SPIKE`, composed through Bevy's shader cache (WESL, as the game's pipelines are)
//! and validated by Naga with ray queries; and without the def, the very text it composed to
//! before the spike was written. No render device is created.

mod support;
use support::{Compiled, Compiler};

const NIF: &str = "nvf_assets/nif_material.wesl";
/// The view's top level structure, group 0 binding 58 (vendored bevy_pbr
/// `NvfRtEffectsBindings`).
const TLAS: (u32, u32) = (0, 58);

/// Whether Naga reports static fragment usage of the global at `group`, `binding`.
fn fragment_reads(compiled: &Compiled, (group, binding): (u32, u32)) -> bool {
    let Some((handle, _)) = compiled
        .module
        .global_variables
        .iter()
        .find(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == group && b.binding == binding))
    else {
        return false;
    };
    compiled
        .module
        .entry_points
        .iter()
        .enumerate()
        .filter(|(_, e)| e.stage == naga::ShaderStage::Fragment)
        .any(|(i, _)| !compiled.info.get_entry_point(i)[handle].is_empty())
}

/// The NIF shader's source as it was before the spike: its guarded lines taken out (the block
/// from its first comment to the end of `nvf_rt_spike`, its import of the view's structure above
/// that block, and the two lines at the fragment's end).
fn without_the_spike(source: &str) -> String {
    let start = source.find("// The RT effects' pipeline-cache spike").expect("the spike's block");
    let tail = "return select(vec3(1.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), hit);\n}\n\n";
    let end = source[start..].find(tail).expect("the spike's function ends") + start + tail.len();
    let mut out = format!("{}{}", &source[..start], &source[end..]);
    for line in [
        "// The spike's structure, binding 58: declared once, in nvforever rt_shadows.wesl.\n",
        "@if(NVF_RT_SPIKE && !PREPASS_PIPELINE) import nvforever::rt_shadows::nvf_contact_scene;\n\n",
        "    // The RT effects' spike (above): the ray's answer in place of the surface's colour.\n",
        "    @if(NVF_RT_SPIKE && !PREPASS_PIPELINE) out.color = vec4(nvf_rt_spike(in.position.xy), out.color.a);\n",
    ] {
        assert_eq!(out.matches(line).count(), 1, "{line}");
        out = out.replacen(line, "", 1);
    }
    assert!(!out.contains("NVF_RT_SPIKE") && !out.contains("ray_query") && !out.contains("rayQuery"), "every spike line found");
    out
}

fn nif_source() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("nvf-assets/src/nif_material.wesl");
    std::fs::read_to_string(path).expect("the NIF shader").replace("\r\n", "\n")
}

#[test]
fn the_spike_composes_with_ray_queries_and_reads_the_views_structure() {
    let mut compiler = Compiler::with_reflection_gate();
    for extra in [
        &["NVF_RT_SPIKE"][..],
        &["NVF_RT_SPIKE", "MAY_DISCARD"][..],
        &["NVF_RT_SPIKE", "ENVIRONMENT_MAP", "NVF_PBR_REFLECT"][..],
        &["NVF_RT_SPIKE", "NVF_AMBIENT_OCCLUSION"][..],
    ] {
        let compiled = compiler.compile(NIF, extra);
        assert!(compiled.wgsl.contains("enable wgpu_ray_query;"), "{extra:?}: the guarded `enable` survives WESL's composition");
        assert!(fragment_reads(&compiled, TLAS), "{extra:?}: the fragment traces the view's structure");
    }
}

#[test]
fn without_the_def_nothing_of_the_spike_is_composed() {
    let mut compiler = Compiler::with_reflection_gate();
    for extra in [&[][..], &["MAY_DISCARD"][..], &["FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..], &["ENVIRONMENT_MAP", "NVF_PBR_REFLECT"][..]] {
        let compiled = compiler.compile(NIF, extra);
        assert!(!compiled.wgsl.contains("ray_query") && !compiled.wgsl.contains("acceleration_structure"), "{extra:?}");
        assert!(!fragment_reads(&compiled, TLAS), "{extra:?}");
    }
    // The first-person arms never get the def (nif_material.rs `traces_rt_effects`); with it
    // on a first-person pipeline anyway, the entry point that squeezes depth still compiles.
    let compiled = compiler.compile(NIF, &["NVF_RT_SPIKE", "FIRST_PERSON_DEPTH"]);
    assert!(fragment_reads(&compiled, TLAS));
}

/// The composed WGSL's top-level items (directives, declarations, functions), each whole,
/// sorted. Two shader caches compose the same source with its items in different orders
/// [observed: nvf-shader-tests rt_spike, 2026-11-27: the very same NIF source composed in two
/// fresh caches gave the same lines in another order], so the identity is held item by item.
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

#[test]
fn the_aid_off_text_is_the_text_before_the_spike() {
    let source = nif_source();
    let before = without_the_spike(&source);
    for extra in [&[][..], &["MAY_DISCARD"][..], &["FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..], &["ENVIRONMENT_MAP", "NVF_PBR_REFLECT"][..], &["NVF_AMBIENT_OCCLUSION"][..]] {
        let now = Compiler::with_reflection_gate().compile(NIF, extra).wgsl.clone();
        let mut then = Compiler::with_reflection_gate();
        then.register(NIF, before.clone());
        let then = then.compile(NIF, extra).wgsl.clone();
        assert_eq!(now.len(), then.len(), "{extra:?}: the composed text's length differs without the def");
        let (now, then) = (items(&now), items(&then));
        assert!(now.len() > 100, "{extra:?}: {} items: the split found the declarations", now.len());
        if let Some(extra_item) = now.iter().find(|i| !then.contains(i)) {
            panic!("{extra:?}: composed without the def but not before the spike:\n{extra_item}");
        }
        assert!(now == then, "{extra:?}: the composed items differ without the def");
    }
}

#[test]
fn the_item_split_keeps_every_item_whole() {
    let text = "enable wgpu_binding_array;\nstruct A {\n    x: f32,\n}\n\nfn f() -> f32 {\n    if true {\n        return 1.0;\n    }\n    return 0.0;\n}\nconst K: u32 = 1u;\n";
    let got = items(text);
    assert_eq!(got.len(), 4);
    assert!(got.iter().any(|i| i.starts_with("fn f()") && i.ends_with("}\n") && i.contains("return 0.0")));
    assert_eq!(items("const B: u32 = 2u;\nconst A: u32 = 1u;\n"), items("const A: u32 = 1u;\nconst B: u32 = 2u;\n"), "order alone is no difference");
    assert_ne!(items("fn f() {\n    a();\n    b();\n}\n"), items("fn f() {\n    b();\n    a();\n}\n"), "order within an item is");
}

#[test]
fn the_effects_probe_parses_and_validates_with_ray_queries() {
    // nvforever rt_shadows/render.rs makes it on the device itself (no WESL, no Bevy cache).
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("nvforever/src/rt_shadows/probe.wgsl");
    let wgsl = std::fs::read_to_string(path).expect("the probe");
    let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default() | naga::valid::Capabilities::RAY_QUERY)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    assert!(module.entry_points.iter().any(|e| e.name == "probe" && e.stage == naga::ShaderStage::Compute));
}
