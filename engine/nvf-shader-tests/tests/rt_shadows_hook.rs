//! The RT lamp shadows (nvforever rt_shadows, slice S1b): `pbr_functions` with the display-value
//! patch, the ambient occlusion's hook, the RT shadows' hook and the gate, composed through Bevy's
//! shader cache and validated by Naga; and the visibility pass's shader, as the game makes it on the
//! device. No render device is created.
//!
//! With `NVF_RT_SHADOWS` the NIF main pass reads the view's slots, visibility and distances (group
//! 0, bindings 59-61); without it, its composed items are those of a `pbr_functions` without the hook
//! (the hook is made only in a run with the aid's hard arm; even then, without the def, nothing).

mod support;
use support::{Compiled, Compiler};

const NIF: &str = "nvf_assets/nif_material.wesl";
const RT_SHADER: &str = include_str!("../../nvforever/src/rt_shadows.wesl");

fn expression<'a>(shader: &'a str, prefix: &str) -> &'a str {
    shader.lines().find_map(|l| l.trim().strip_prefix(prefix)?.strip_suffix(';')).unwrap_or_else(|| panic!("missing {prefix}"))
}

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

/// The composed WGSL's top-level items, sorted (two caches compose the same source in different
/// orders: rt_spike.rs `items`).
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
    out.sort();
    out
}

#[test]
fn the_nif_main_pass_with_the_def_reads_the_slots_visibility_and_distances() {
    let mut compiler = Compiler::with_rt_shadows_hook();
    for extra in [
        &["NVF_RT_SHADOWS"][..],
        &["NVF_RT_SHADOWS", "MAY_DISCARD"][..],
        &["NVF_RT_SHADOWS", "NVF_AMBIENT_OCCLUSION"][..],
        &["NVF_RT_SHADOWS", "NVF_AMBIENT_OCCLUSION", "ENVIRONMENT_MAP", "NVF_PBR_REFLECT"][..],
    ] {
        let compiled = compiler.compile(NIF, extra);
        for binding in [59, 60, 61] {
            assert!(fragment_reads(&compiled, (0, binding)), "{extra:?}: binding {binding}");
        }
        assert!(!compiled.wgsl.contains("ray_query"), "{extra:?}: the main pass traces nothing itself");
    }
}

#[test]
fn contact_reads_the_room_only_in_the_opt_in_bounce_variant() {
    let mut compiler = Compiler::with_rt_shadows_hook();
    let faithful = compiler.compile(NIF, &["NVF_RT_SHADOWS", "NVF_RTGI_VOLUME"]);
    assert!(!fragment_reads(&faithful, (0, 58)));
    let contact = compiler.compile(NIF, &["NVF_RT_SHADOWS", "NVF_RTGI_VOLUME", "NVF_RT_BOUNCE_CONTACT"]);
    assert!(fragment_reads(&contact, (0, 58)));
    assert!(contact.wgsl.contains("rayQueryInitialize"));
    let half = compiler.compile(NIF, &["NVF_RT_SHADOWS", "NVF_RTGI_VOLUME", "NVF_RT_BOUNCE_CONTACT", "NVF_RT_HALF_CONTACT"]);
    assert!(!fragment_reads(&half, (0, 58)), "the half-resolution contact path has no forward rays");
    assert!(fragment_reads(&half, (0, 61)), "depth/contact share binding 61");
    assert!(!half.wgsl.contains("rayQueryInitialize"));
}

#[test]
fn half_contact_requires_support_in_the_actual_bilinear_footprint() {
    // Evaluate the shader's tap expressions as constants to exercise this edge without a GPU.
    let bilinear = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT) let bilinear = ");
    let valid = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT && NVF_RT_CONTACT_AO) let valid_contact = ");
    let supports = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT) let supports_contact = ");
    let half = include_str!("../../nvforever/src/rt_shadows/half_contact.wgsl");
    let traced = expression(half.split_once("fn half_contact(").unwrap().1, "return ");
    let decoded = expression(RT_SHADER, "let blocked = ");
    for amount in [0.0, 0.25, 1.0] {
        let wgsl = format!("const blocked = {amount:?}f; const depth_contact = vec2f(10.0, {traced});
            const_assert {valid}; const_assert (({decoded}) == blocked);");
        naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    }
    for (fraction, tap, depth, blocked, expected) in [
        // At a texel centre the current tap has no valid normal. Its valid, fully
        // blocked neighbour carries no weight. Both must leave the fragment lit.
        (0.0, 0, 10.0, -1.0, false),
        (0.0, 1, 10.0, 1.0, false),
        (0.0000001, 1, 10.0, 1.0, false),
        // Inside the footprint a matching surface contributes, a depth edge cannot.
        (0.5, 1, 10.0, 1.0, true),
        (0.5, 1, 20.0, 1.0, false),
        (0.5, 1, 10.0, 0.0, false), // skipped surface or direct-only target
        (0.5, 1, 10.0, 2.0, true),  // traced miss
    ] {
        let wgsl = format!("const i = {tap}; const j = 0; const part = vec2<f32>({fraction:?}, 0.0);
            const dist = 10.0f; const d = {depth:?}f; const depth_contact = vec2<f32>(d, {blocked:?});
            const bilinear = {bilinear}; const valid_contact = {valid}; const_assert (({supports}) == {expected});");
        naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    }
}

#[test]
fn contact_coverage_sums_only_matching_bilinear_taps() {
    let bilinear = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT) let bilinear = ");
    let valid = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT && NVF_RT_CONTACT_AO) let valid_contact = ");
    let supports = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT) let supports_contact = ");
    let add = expression(RT_SHADER, "contact_weight += ");
    let (_, after_taps) = RT_SHADER.split_once("nvf_half_blocked /= contact_weight;").unwrap();
    let coverage = expression(after_taps, "@if(NVF_RT_CONTACT_AO) nvf_half_coverage = ");
    let mut wgsl = String::from("const part = vec2f(0.25, 0.5); const dist = 10f;");
    // Two matching taps, a mismatched depth and an untraced tap.
    for (k, (depth, sample)) in [(10, 2), (10, 1), (20, 1), (10, 0)].into_iter().enumerate() {
        let w = bilinear.replace("i == 1", if k % 2 == 1 { "true" } else { "false" })
            .replace("j == 1", if k / 2 == 1 { "true" } else { "false" });
        let valid = valid.replace("depth_contact.y", &format!("{sample}f"));
        let support = supports.replace("bilinear", &format!("bilinear{k}")).replace("valid_contact", &format!("({valid})"))
            .replace("d >", &format!("{depth}f >")).replace("(d - dist)", &format!("({depth}f - dist)"));
        let add = add.replace("bilinear", &format!("bilinear{k}"));
        wgsl.push_str(&format!("const bilinear{k} = {w}; const tap{k} = select(0f, {add}, {support});"));
    }
    wgsl.push_str(&format!("const contact_weight = tap0 + tap1 + tap2 + tap3; const_assert {coverage} == 0.5;"));
    naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
}

#[test]
fn indoor_contact_ao_modes_use_the_supported_estimate() {
    let strength_fn = RT_SHADER.split_once("fn nvf_contact_strength(").unwrap().1;
    let degenerate = strength_fn.lines().find_map(|l| l.trim().strip_prefix("if ")?.strip_suffix(" { return 0.0; }")).unwrap();
    let tilt = expression(strength_fn, "let tilt = ");
    let side = expression(strength_fn, "let side = ");
    let strength = expression(strength_fn, "return ");
    let ao = RT_SHADER.split_once("fn nvf_contact_occlusion(").unwrap().1;
    let fallback = ao.lines().find_map(|l| l.trim().strip_suffix(" { return screen; }")?.strip_prefix("if ")).unwrap();
    let tune = expression(ao, "let tune = ");
    let weight = expression(ao, "let weight = ");
    let visibility = expression(ao, "let visibility = ");
    let contact = expression(ao, "let contact = ").replace("nvf_ao_multibounce_linear(visibility, nvf_contact_albedo)", "multibounced");
    let lighting = include_str!("../../nvforever/src/ssao_lighting.wesl");
    let fit = lighting.split_once("fn nvf_ao_multibounce_linear(").unwrap().1;
    let polynomial = fit.split_once("    let a = ").unwrap().1.split_once("\n}").unwrap().0;
    let polynomial = format!("const a = {polynomial}").replace("let ", "const ").replace("return ", "const coloured = ");
    let replace = expression(ao, "@if(!NVF_RT_CONTACT_DARKER) let estimate = ");
    let darker = expression(ao, "@if(NVF_RT_CONTACT_DARKER) let estimate = ");
    let blend = expression(ao, "return ");
    let stack = expression(RT_SHADER, "@if(NVF_RT_HALF_CONTACT) return ");
    // Packed tuning of 1, with blockage and the side weight varied independently.
    for (normal, g, blocked, coverage, expected_strength, expected) in [
        ("1,0,0", 0.75, 0.5, 1.0, 1.0, [0.5, 0.5, 0.375]),
        ("1,0,0", 0.75, 0.5, 0.25, 1.0, [0.6875, 0.6875, 0.375]),
        ("1,0,0", 0.25, 0.5, 1.0, 1.0, [0.5, 0.25, 0.125]),
        ("1,0,0", 0.75, 0.0, 1.0, 1.0, [1.0, 0.75, 0.75]),
        ("1,0,0", 0.75, 0.0, 0.0, 1.0, [0.75; 3]),
        ("0,1,0", 0.75, 0.5, 1.0, 0.0, [0.75; 3]),
        ("0,0,0", 0.75, 0.5, 1.0, 0.0, [0.75; 3]),
        // Three quarters of the way through the Hermite fade: strength = 5/32.
        ("sqrt(1.0 - 0.7875 * 0.7875),0.7875,0", 0.5, 0.0, 1.0, 0.15625, [0.578125, 0.5, 0.5]),
    ] {
        let [r, d, s] = expected;
        let wgsl = format!("struct Slots {{ counts: vec4u }}
            const nvf_rt_slots = Slots(vec4u(255u)); const n = vec3f({normal});
            const tilt = {tilt}; const side = {side}; const tune = {tune};
            const strength = select({strength}, 0f, {degenerate}); const_assert abs(strength - {expected_strength:?}f) < 1e-5;
            const nvf_contact_material_ao = vec3f(1, 0.5, 0.25);
            const screen = nvf_contact_material_ao * {g:?}f;
            const nvf_half_blocked = {blocked:?}f; const nvf_half_coverage = {coverage:?}f;
            const visibility = {visibility}; const x = visibility; const albedo = vec3f(1, 0.5, 0);
            {polynomial}
            const multibounced = vec3f(x); const contact = {contact}; const weight = {weight};
            const coloured_contact = {};
            const_assert abs(coloured_contact.x - coloured.x) < 1e-5;
            const_assert abs(coloured_contact.z - 0.25f * x) < 1e-5;
            const_assert all(abs(select({}, screen, {fallback}) - nvf_contact_material_ao * {r:?}f) < vec3f(1e-5));
            const_assert all(abs(select({}, screen, {fallback}) - nvf_contact_material_ao * {d:?}f) < vec3f(1e-5));
            const_assert all(abs(screen * ({stack}) - nvf_contact_material_ao * {s:?}f) < vec3f(1e-5));",
            contact.replace("multibounced", "coloured"), blend.replace("estimate", replace), blend.replace("estimate", darker));
        naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    }
}

#[test]
fn faithful_keeps_its_composed_text() {
    let mut compiler = Compiler::with_rt_shadows_hook();
    // FNV-1a of sorted items from Compiler::with_rt_shadows_hook at the stack base (the contact
    // AO's parent: 4ed8bb6b0, then rtgi-catchup-pr3 once upstream main b8dd9055c was merged in,
    // whose own shader sources change the composed text, then the outdoor branch at f08c0910f
    // once upstream main e33538e4f and binding 58's single declaration were
    // merged in, then the outdoor branch at 2cf9ae9e4a once upstream main with #4980 and #4985 was merged in
    // and its outdoor row made opt-in, then upstream main 2d9719e714 once the outdoor branch had merged there (#4992)
    // and main's own shader sources had moved on: the base's four values taken there with this test;
    // pinned again for #7061, whose `is_spot` flag on the shadow samplers changes the composed text, and
    // for #5647, whose display-patched pbr_lighting (the flashlight's near ramp) the harness now composes and whose display sum carries its own copy of the ramp,
    // and for #8229, whose monotonic grazing denominator and smooth-normal UV Jacobian update vendored `parallax_mapping.wesl` and `pbr_fragment.wesl`), with the four sets of definitions
    // below. Sorting removes cache traversal order. Every mismatch is said at once, with the
    // value the base gives, so a moved base is pinned again in one run.
    let mut wrong = Vec::new();
    for (ao, shadows, baseline) in [
        (false, false, 0xadda_a8d4_68b9_653bu64), (true, false, 0xcd63_40c3_e5a8_9923),
        (false, true, 0x7834_b75c_0994_6e83), (true, true, 0xf5f8_8c2d_6a35_582b),
    ] {
        let mut defs = vec!["NVF_RTGI_VOLUME"];
        if ao { defs.push("NVF_AMBIENT_OCCLUSION"); }
        if shadows { defs.push("NVF_RT_SHADOWS"); }
        let faithful = compiler.compile(NIF, &defs);
        let hash = items(&faithful.wgsl).concat().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        if hash != baseline {
            wrong.push(format!("Faithful, GTAO {ao}, lamp shadows {shadows}: {hash:#018x}, pinned {baseline:#018x}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_half_contact_receiver_keeps_its_site_counts() {
    let mut compiler = Compiler::with_rt_shadows_hook();
    for (extra, loads) in [
        (&[][..], 2),
        (&["NVF_AMBIENT_OCCLUSION"][..], 3),
        (&["NVF_AMBIENT_OCCLUSION", "NVF_RT_CONTACT_AO"][..], 3),
        (&["NVF_AMBIENT_OCCLUSION", "NVF_RT_CONTACT_AO", "NVF_RT_CONTACT_DARKER"][..], 3),
    ] {
        let mut defs = vec!["NVF_RT_SHADOWS", "NVF_RTGI_VOLUME", "NVF_RT_BOUNCE_CONTACT", "NVF_RT_HALF_CONTACT"];
        defs.extend_from_slice(extra);
        let composed = compiler.compile(NIF, &defs);
        assert_eq!(composed.wgsl.matches("rayQueryInitialize(").count(), 0);
        assert_eq!(composed.wgsl.matches("textureLoad(").count(), loads);
    }
}

#[test]
fn without_the_def_the_hooked_text_composes_to_the_text_without_the_hook() {
    for (shader, extra) in [
        (NIF, &[][..]),
        (NIF, &["MAY_DISCARD"][..]),
        (NIF, &["NVF_AMBIENT_OCCLUSION"][..]),
        (NIF, &["FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..]),
        ("bevy_pbr/render/pbr.wesl", &[][..]),
        ("bevy_pbr/render/pbr.wesl", &["NVF_AMBIENT_OCCLUSION"][..]),
    ] {
        let hooked = Compiler::with_rt_shadows_hook().compile(shader, extra).wgsl.clone();
        let plain = Compiler::with_reflection_gate().compile(shader, extra).wgsl.clone();
        assert_eq!(hooked.len(), plain.len(), "{shader} {extra:?}: the length");
        assert!(items(&hooked) == items(&plain), "{shader} {extra:?}: the composed items differ without the def");
    }
}

#[test]
fn the_visibility_pass_validates_with_ray_queries_for_either_depth() {
    // The file as it stands: its lamp block for slot 0 alone. The game writes the block once per slot
    // (nvforever rt_shadows/pass.rs `shader_text`); that text is validated in rt_shadows/tests.rs.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("nvforever/src/rt_shadows/pass.wgsl");
    let source = std::fs::read_to_string(path).expect("the pass");
    for depth in ["texture_depth_2d", "texture_depth_multisampled_2d"] {
        let wgsl = source.replace("DEPTH_TEXTURE", depth);
        let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{depth}: {}", e.emit_to_string(&wgsl)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default() | naga::valid::Capabilities::RAY_QUERY)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{depth}: {}", e.emit_to_string(&wgsl)));
        assert!(module.entry_points.iter().any(|e| e.name == "visibility_pass" && e.stage == naga::ShaderStage::Compute));
    }
}

#[test]
fn the_effects_door_check_validates_with_ray_queries() {
    // nvforever rt_shadows/effects.rs makes it on the device itself (slice S2, a test aid's).
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("nvforever/src/rt_shadows/check.wgsl");
    let wgsl = std::fs::read_to_string(path).expect("the door check");
    let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default() | naga::valid::Capabilities::RAY_QUERY)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    assert!(module.entry_points.iter().any(|e| e.name == "check" && e.stage == naga::ShaderStage::Compute));
}
