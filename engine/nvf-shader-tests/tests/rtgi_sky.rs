//! The exterior window's bounce volume (nvforever rtgi_volume.rs, #3009 exterior S3): the NIF
//! surfaces and the folded landscape (terrain.wesl) compose and validate with `NVF_RTGI_VOLUME`
//! through Bevy's shader cache and Naga, `pbr_functions` hooked as lights.rs makes it, and read the
//! volume's three bindings (group 0, 47-49) in their fragment stage; the uniform has the sky's row
//! last. The window's V is evaluated as a constant from the shader's own expression. No render
//! device is created.

mod support;
use support::{Compiled, Compiler};

const NIF: &str = "nvf_assets/nif_material.wesl";
const TERRAIN: &str = "nvforever/terrain.wesl";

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

/// The uniform at (0, 47): its members' names and offsets, and its size.
fn uniform(compiled: &Compiled) -> (Vec<(String, u32)>, u32) {
    let (_, g) = compiled
        .module
        .global_variables
        .iter()
        .find(|(_, g)| g.binding.as_ref().is_some_and(|b| (b.group, b.binding) == (0, 47)))
        .expect("the uniform");
    let naga::TypeInner::Struct { members, span } = &compiled.module.types[g.ty].inner else { panic!("a struct") };
    (members.iter().map(|m| (m.name.clone().unwrap_or_default(), m.offset)).collect(), *span)
}

#[test]
fn nif_surfaces_and_the_landscape_read_the_volume_with_the_def() {
    // The RTGI hook is in `pbr_functions` with the RT shadows' (which composes to nothing without
    // its def `NVF_RT_SHADOWS`), as lights.rs turns them on.
    let mut compiler = Compiler::with_rt_shadows_hook();
    for (shader, extra) in [
        (NIF, &["NVF_RTGI_VOLUME"][..]),
        (NIF, &["NVF_RTGI_VOLUME", "MAY_DISCARD"][..]),
        (NIF, &["NVF_RTGI_VOLUME", "NVF_AMBIENT_OCCLUSION"][..]),
        // A landscape layer drawn blended (nif_material.rs `reads_rtgi_ground`).
        (NIF, &["NVF_RTGI_VOLUME", "TERRAIN_LAYER", "BLEND_ALPHA"][..]),
        (TERRAIN, &["NVF_RTGI_VOLUME"][..]),
        (TERRAIN, &["NVF_RTGI_VOLUME", "NVF_AMBIENT_OCCLUSION"][..]),
    ] {
        let compiled = compiler.compile(shader, extra);
        for binding in [47, 48, 49] {
            assert!(fragment_reads(&compiled, (0, binding)), "{shader} {extra:?}: binding {binding}");
        }
        let (members, span) = uniform(&compiled);
        let names: Vec<(&str, u32)> = members.iter().map(|(n, o)| (n.as_str(), *o)).collect();
        assert_eq!(names, [("origin", 0), ("dimensions", 16), ("atlas", 32), ("fit", 48), ("light", 64), ("direction", 80), ("sky", 96), ("physical", 112)], "{shader} {extra:?}");
        assert_eq!(span, 128, "{shader} {extra:?}");
        assert!(compiled.wgsl.contains("nvf_rtgi_sky_light"), "{shader} {extra:?}: the window's light is in it");
    }
    // Without the def the landscape reads nothing of it.
    let plain = compiler.compile(TERRAIN, &[]);
    assert!(!(47..=49).any(|b| fragment_reads(&plain, (0, b))));
    assert!(!plain.wgsl.contains("nvf_rtgi"));
}

#[test]
fn the_window_shades_only_the_ambient_before_adding_bounce() {
    let shader = include_str!("../../nvforever/src/rtgi_volume.wesl");
    let (_, window) = shader.split_once("fn nvf_rtgi_sky_light(").unwrap();
    let (window, _) = window.split_once("// End of the exterior sky block.").unwrap();
    for line in [
        "let removed = (1.0 - visible) * nvf_rtgi.sky.y;",
        "let stock = nvf_rtgi_linear(sum);",
        "let q = 1.0 - removed;",
        "var base = stock;",
        "if q < 1.0 {",
        "let direct = stock - nvf_rtgi_linear(ambient);",
        "base = clamp(direct + nvf_rtgi_linear(q * ambient), vec3(0.0), stock);",
        "let lit = base + sky_bounce;",
    ] {
        assert!(window.lines().any(|l| l.trim() == line), "missing window shader line: {line}");
    }
}

/// V of the shader's own expression, as a constant: 1 on open ground (S0 = S_up = 1/2) for every
/// normal from the side to up, 1 in open air, 0 under a roof, 1/2 beside a wall (the kernel's
/// moments, contract "As built" S2).
#[test]
fn the_shaders_v_is_one_on_open_ground_and_zero_under_a_roof() {
    let shader = include_str!("../../nvforever/src/rtgi_volume.wesl");
    let expression = shader
        .lines()
        .skip_while(|l| !l.contains("fn nvf_rtgi_sky_visibility("))
        .find_map(|l| l.trim().strip_prefix("return ")?.strip_suffix(';'))
        .expect("V's expression");
    for (s0, s_up, n_up, want) in [
        (0.5, 0.5, 1.0, 1.0),
        (0.5, 0.5, 0.0, 1.0),
        (0.5, 0.5, 0.5, 1.0),
        (0.5, 0.5, -1.0, 0.0),
        (1.0, 0.0, 0.0, 1.0),
        (1.0, 0.0, 1.0, 1.0),
        (0.0, 0.0, 1.0, 0.0),
        (0.0, 0.0, 0.0, 0.0),
        (0.25, 0.25, 0.0, 0.5),
        (0.25, 0.25, 1.0, 0.5),
    ] {
        let wgsl = format!("const s0 = {s0:?}f; const s_up = {s_up:?}f; const n_up = {n_up:?}f; const v = {expression}; const_assert abs(v - {want:?}f) < 1e-6f;");
        naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    }
}
