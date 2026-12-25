//! #8261's siblings: the NIF main pass takes every screen derivative of the fragment's position
//! of the camera-relative rebuild (bevy_pbr `pbr_fragment.wesl`
//! `parallax_camera_relative_position`; nif_material.wesl `camera_p` and `soft_fade`), not of the
//! absolute f32 `in.world_position`. Composed through Bevy's cache and validated with Naga
//! (support/mod.rs), against the same file with those lines put back as they were:
//!
//! - a variant that takes none of these derivatives composes exactly the text it composed before
//!   (the rebuild, its import and every fed site are behind `@if`s; nvf-assets
//!   `position_derivatives_are_camera_relative` checks the gates over every def combination);
//! - a variant that does takes the rebuild among `nif_fragment`'s own top-level statements
//!   (uniform control flow, before any discard), or twice in `soft_fade` for the soft
//!   intersections' two facings; the anti-tiled landscape's coordinate change comes from the
//!   rebuild's derivatives through terrain_pbr.wesl `terrain_footprint_from_derivatives`;
//! - a shader with the ray-traced lighting compiled in (`NVF_RT_SHADOWS`, `NVF_RTGI_VOLUME`)
//!   calls no rebuild at all (#8437: a Radeon 780M lost the device with the rebuild beside the
//!   ray queries; pbr_fragment.wesl's `parallax_p` keeps the absolute position there too): its
//!   `camera_p` is `in.world_position.xyz`, and one without a site, or with only the soft fade,
//!   composes exactly the text it did. The bounce volume's face is of the absolute position.
//!
//! The mesh-to-terrain blend variant (`MESH_TERRAIN_BLEND`) is composed by nvforever
//! mesh_blend_shader_tests.rs, which has the blend's own bindings; the skin curvature's
//! fallback needs a mesh without `VERTEX_UVS_B`, which this harness always gives.

mod support;
use support::{Compiled, Compiler};

const NIF: &str = "nvf_assets/nif_material.wesl";
const REBUILD: &str = "parallax_camera_relative_position";
/// The gate's tail that keeps a line out of a shader with the ray-traced lighting (#8437), and
/// the one that keeps it to such a shader.
const NOT_RAY_TRACED: &str = " && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME)";
const RAY_TRACED: &str = " && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)";

fn nif_source() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("nvf-assets/src/nif_material.wesl");
    std::fs::read_to_string(path).expect("the NIF shader").replace("\r\n", "\n")
}

/// `source` with every derivative of the position taken of the absolute `in.world_position`
/// again, as before #8261's siblings (comments aside, which composing drops).
fn before_the_rebuild(source: &str) -> String {
    let mut out = source.to_owned();
    let mut swap = |from: &str, to: &str| {
        assert_eq!(out.matches(from).count(), 1, "{from}");
        out = out.replacen(from, to, 1);
    };
    swap("import nvf_assets::terrain_pbr::{terrain_footprint_from_derivatives, terrain_pbr_standard};", "import nvf_assets::terrain_pbr::{terrain_footprint, terrain_pbr_standard};");
    swap(
        "terrain_footprint_from_derivatives(in.world_position, dpdx(camera_p), dpdy(camera_p), nif_surface",
        "terrain_footprint(in.world_position, nif_surface",
    );
    // Whole lines: both `camera_p` statements, and every line kept out of a ray-traced shader
    // (the import, the soft fade's two rebuilds and its camera-relative facing). The soft fade's
    // absolute lines, which only a ray-traced shader has, take the gate they had.
    let mut kept: Vec<String> = Vec::new();
    let (mut cut, mut opened) = (0, 0);
    for line in out.split_inclusive('\n') {
        let code = line.trim_start();
        let gated = code.starts_with("@if(");
        if gated && (code.contains("let camera_p = ") || code.contains(NOT_RAY_TRACED)) {
            cut += 1;
        } else if gated && code.contains(RAY_TRACED) {
            opened += 1;
            kept.push(line.replacen(RAY_TRACED, "", 1));
        } else {
            kept.push(line.to_owned());
        }
    }
    assert_eq!((cut, opened), (6, 2), "cut: the two camera_p, the import, the soft fade's two rebuilds and its facing; opened: its absolute two");
    let out = kept.concat().replace("camera_p)", "in.world_position.xyz)");
    for line in out.lines().filter(|l| !l.trim_start().starts_with("//")) {
        assert!(!line.contains(REBUILD) && !line.contains("camera_p") && !line.contains("NVF_RT_SHADOWS"), "left in: {line}");
    }
    out
}

/// The composed WGSL's top-level items, each whole, sorted (rt_spike.rs: two shader caches can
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

/// How many times `caller` calls the rebuild among its own top-level statements (not inside a
/// branch or a loop).
fn top_level_rebuilds(compiled: &Compiled, caller: &str) -> usize {
    let named = |name: Option<&String>, needle: &str| name.is_some_and(|n| n.contains(needle));
    let found: Vec<_> = compiled.module.functions.iter().filter(|(_, f)| named(f.name.as_ref(), caller)).collect();
    assert_eq!(found.len(), 1, "{caller}: one function of that name");
    let (_, function) = found[0];
    function
        .body
        .iter()
        .filter(|statement| {
            matches!(statement, naga::Statement::Call { function, .. }
                if named(compiled.module.functions[*function].name.as_ref(), REBUILD))
        })
        .count()
}

/// The main pass's view def (blended_discard.rs `VIEW`) and an alpha blend, for the soft fade.
const SOFT: [&str; 5] = ["VIEW_TRANSMISSION_TEXTURE", "BLEND_ALPHA", "NVF_SOFT_FADE", "DEPTH_PREPASS", "DISTANCE_FOG"];

/// The compilers: 0 the display-value light, 1 with the RT hooks (the RTGI volume's), 2 the
/// skin, eye, hair and outfit shading on Physical lighting (sss.rs).
fn compiler(kind: u8) -> Compiler {
    match kind {
        0 => Compiler::with_ambient_occlusion_hook(),
        1 => Compiler::with_rt_shadows_hook(),
        _ => Compiler::with_sss(true),
    }
}

/// Whether any function of the module calls the rebuild, at any depth.
fn calls_rebuild(compiled: &Compiled) -> bool {
    fn block(b: &naga::Block, module: &naga::Module) -> bool {
        b.iter().any(|statement| match statement {
            naga::Statement::Call { function, .. } => module.functions[*function].name.as_ref().is_some_and(|n| n.contains(REBUILD)),
            naga::Statement::Block(inner) => block(inner, module),
            naga::Statement::If { accept, reject, .. } => block(accept, module) || block(reject, module),
            naga::Statement::Switch { cases, .. } => cases.iter().any(|case| block(&case.body, module)),
            naga::Statement::Loop { body, continuing, .. } => block(body, module) || block(continuing, module),
            _ => false,
        })
    }
    let module = &compiled.module;
    module.functions.iter().any(|(_, f)| block(&f.body, module)) || module.entry_points.iter().any(|e| block(&e.function.body, module))
}

/// The soft fade's defs in a shader with the RT lamp shadows.
const SOFT_RT: [&str; 6] = ["VIEW_TRANSMISSION_TEXTURE", "BLEND_ALPHA", "NVF_SOFT_FADE", "DEPTH_PREPASS", "DISTANCE_FOG", "NVF_RT_SHADOWS"];

/// The variants that take none of these derivatives, and those with the ray-traced lighting
/// compiled in that have no site but the soft fade (#8437: no rebuild there, the text as it was).
const UNCHANGED: [(u8, &[&str]); 13] = [
    (0, &[]),
    (0, &["MAY_DISCARD"]),
    (0, &["FIRST_PERSON_DEPTH", "SHADE_LIGHT"]),
    (0, &["NVF_AMBIENT_OCCLUSION"]),
    (0, &["ENVIRONMENT_MAP", "NVF_PBR_REFLECT"]),
    // A soft shape without the depth prepass, and a blended one with it but no soft distance.
    (0, &["VIEW_TRANSMISSION_TEXTURE", "BLEND_ALPHA", "NVF_SOFT_FADE", "DISTANCE_FOG"]),
    (0, &["VIEW_TRANSMISSION_TEXTURE", "BLEND_ALPHA", "DEPTH_PREPASS", "DISTANCE_FOG"]),
    (1, &["NVF_RT_SHADOWS"]),
    (2, &["NVF_PHYSICAL_PBR"]),
    (2, &["NVF_PHYSICAL_PBR", "FIRST_PERSON_DEPTH", "SHADE_LIGHT"]),
    (1, &["NVF_RTGI_VOLUME"]),
    (1, &["NVF_RTGI_VOLUME", "NVF_AMBIENT_OCCLUSION", "NVF_RT_SHADOWS"]),
    (1, &SOFT_RT),
];

/// The variants that take them: (compiler, defs, rebuilds at nif_fragment's top level, in
/// soft_fade's).
const CHANGED: [(u8, &[&str], usize, usize); 6] = [
    // The landscape's own NIF materials with anti-tiling (nvf-assets terrain_sampling.rs
    // `anti_tiling_defs`): the footprint from the rebuild's derivatives.
    (0, &["TERRAIN_ANTI_TILING"], 1, 0),
    (0, &SOFT, 0, 2),
    (2, &["NVF_SKIN_SSS", "NVF_PHYSICAL_PBR"], 1, 0),
    (2, &["NVF_EYE", "STANDARD_MATERIAL_CLEARCOAT", "NVF_PHYSICAL_PBR"], 1, 0),
    (2, &["NVF_HAIR", "NVF_PHYSICAL_PBR", "VERTEX_UVS", "VERTEX_UVS_A", "STANDARD_MATERIAL_BASE_COLOR_TEXTURE"], 1, 0),
    (2, &["NVF_OUTFIT", "NVF_PHYSICAL_PBR", "VERTEX_UVS", "VERTEX_UVS_A", "STANDARD_MATERIAL_BASE_COLOR_TEXTURE", "FIRST_PERSON_DEPTH", "SHADE_LIGHT"], 1, 0),
];

/// A variant of each site kind with the ray-traced lighting compiled in (#8437): the site is
/// there, of the absolute position, and nothing calls the rebuild. The soft fade's is in
/// UNCHANGED (its text is as it was).
const RAY_TRACED_SITES: [(u8, &[&str]); 6] = [
    (1, &["TERRAIN_ANTI_TILING", "NVF_RT_SHADOWS"]),
    (1, &["TERRAIN_ANTI_TILING", "NVF_RTGI_VOLUME"]),
    (2, &["NVF_SKIN_SSS", "NVF_PHYSICAL_PBR", "NVF_RTGI_VOLUME"]),
    (2, &["NVF_EYE", "STANDARD_MATERIAL_CLEARCOAT", "NVF_PHYSICAL_PBR", "NVF_RTGI_VOLUME"]),
    (2, &["NVF_HAIR", "NVF_PHYSICAL_PBR", "VERTEX_UVS", "VERTEX_UVS_A", "STANDARD_MATERIAL_BASE_COLOR_TEXTURE", "NVF_RTGI_VOLUME"]),
    (2, &["NVF_OUTFIT", "NVF_PHYSICAL_PBR", "VERTEX_UVS", "VERTEX_UVS_A", "STANDARD_MATERIAL_BASE_COLOR_TEXTURE", "FIRST_PERSON_DEPTH", "SHADE_LIGHT", "NVF_RTGI_VOLUME"]),
];

fn now_and_then(kind: u8, extra: &[&'static str], before: &str) -> (std::sync::Arc<Compiled>, std::sync::Arc<Compiled>) {
    let now = compiler(kind).compile(NIF, extra);
    let mut then = compiler(kind);
    then.register(NIF, before.to_owned());
    (now, then.compile(NIF, extra))
}

#[test]
fn a_variant_without_these_derivatives_composes_the_text_it_did() {
    let before = before_the_rebuild(&nif_source());
    for (kind, extra) in UNCHANGED {
        let (now, then) = now_and_then(kind, extra, &before);
        assert_eq!(now.wgsl.len(), then.wgsl.len(), "{extra:?}: the composed text's length");
        let (now, then) = (items(&now.wgsl), items(&then.wgsl));
        assert!(now.len() > 100, "{extra:?}: {} items: the split found the declarations", now.len());
        if let Some(item) = now.iter().find(|i| !then.contains(i)) {
            panic!("{extra:?}: composed now but not before the rebuild:\n{item}");
        }
        assert!(now == then, "{extra:?}: the composed items differ");
    }
}

#[test]
fn a_variant_with_them_takes_the_rebuild_at_the_top_level() {
    let before = before_the_rebuild(&nif_source());
    for (kind, extra, in_fragment, in_soft_fade) in CHANGED {
        let (now, then) = now_and_then(kind, extra, &before);
        assert!(items(&now.wgsl) != items(&then.wgsl), "{extra:?}: the rebuild changes the composed text");
        assert_eq!(top_level_rebuilds(&now, "nif_fragment"), in_fragment, "{extra:?}: nif_fragment's rebuild");
        assert_eq!(top_level_rebuilds(&now, "soft_fade"), in_soft_fade, "{extra:?}: soft_fade's rebuilds");
        assert_eq!(top_level_rebuilds(&then, "nif_fragment"), 0, "{extra:?}: none before");
    }
}

#[test]
fn a_ray_traced_variant_calls_no_rebuild() {
    let before = before_the_rebuild(&nif_source());
    for (kind, extra) in UNCHANGED.into_iter().chain(RAY_TRACED_SITES) {
        if !extra.iter().any(|d| *d == "NVF_RT_SHADOWS" || *d == "NVF_RTGI_VOLUME") {
            continue;
        }
        let (now, then) = now_and_then(kind, extra, &before);
        assert!(!calls_rebuild(&now), "{extra:?}: #8437: no rebuild beside the ray queries");
        assert!(!calls_rebuild(&then), "{extra:?}: none before either");
    }
    // The sites are there (the variants are not empty of them): the soft fade's facings and the
    // landscape footprint, by name.
    let soft = compiler(1).compile(NIF, &SOFT_RT);
    assert!(soft.module.functions.iter().any(|(_, f)| f.name.as_ref().is_some_and(|n| n.contains("soft_fade"))), "soft_fade");
    let landscape = compiler(1).compile(NIF, &["TERRAIN_ANTI_TILING", "NVF_RT_SHADOWS"]);
    assert!(landscape.module.functions.iter().any(|(_, f)| f.name.as_ref().is_some_and(|n| n.contains("terrain_footprint_from_derivatives"))), "the footprint");
}
