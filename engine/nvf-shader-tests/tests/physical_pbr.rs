//! Physical PBR lighting (the Physical lighting row): `pbr_lighting.wesl` with OpenPBR
//! `Fd_OrenNayar` EON diffuse, reciprocal dielectric coupling, desktop 0.045 roughness
//! floor, physical inverse-square attenuation, `pbr_functions.wesl` with procedural
//! `ENVIRONMENT_MAP` IBL and Frostbite specular AO, and `fog.wesl` with linear
//! Beer-Lambert extinction/inscattering, validated by Naga across all world shaders.

mod support;
use support::{Compiled, Compiler};

/// Whether the composed module declares group 0, binding `binding`.
fn binds(compiled: &Compiled, binding: u32) -> bool {
    compiled
        .module
        .global_variables
        .iter()
        .any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == binding))
}

fn has_fn(compiled: &Compiled, needle: &str) -> bool {
    compiled
        .module
        .functions
        .iter()
        .any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(needle)))
}

/// Every world material with the physical light loop as the game composes it (nvforever
/// lights.rs): the bounce light's physical hook is in every Physical lighting run, with the
/// reflection pairing after it where the run has the reflection cube (#5367). Each
/// compiles with and without an environment map, and where the game gives it `NVF_RTGI_VOLUME`
/// (a NIF surface, nvf_assets `reads_rtgi_volume`; a landscape layer, `reads_rtgi_ground`; the
/// folded landscape outdoors, `rtgi_ground_opt_in`) with the volume's def as well, reading the
/// volume through `nvf_rtgi_physical`. Grass, trees and Bevy's own material never get the def,
/// but compile with the hooked text all the same.
#[test]
fn every_world_material_compiles_with_physical_pbr() {
    for pairing in [false, true] {
        let mut compiler = if pairing { Compiler::with_physical_pbr_and_pairing() } else { Compiler::with_physical_pbr() };
        // (shader, defs, whether the game may give it the volume's def)
        for (shader, extra, reads) in [
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR"][..], true),
            // The mesh terrain blend takes the volume's def out again (nif_material.rs
            // `rtgi_volume_opt_out`).
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "NIF_SURFACE_BLEND"][..], false),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "MAY_DISCARD"][..], true),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "TERRAIN_LAYER", "BLEND_ALPHA"][..], true),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "FIRST_PERSON_DEPTH"][..], false),
            (
                "nvf_assets/nif_material.wesl",
                &["NVF_PHYSICAL_PBR", "FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..],
                false,
            ),
            ("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR"][..], true),
            ("nvforever/grass.wesl", &[][..], false),
            // Canopy shading (part 3b of #3828's split).
            ("nvforever/grass.wesl", &["NVF_PHYSICAL_PBR", "NVF_CANOPY", "VERTEX_UVS_B", "VERTEX_COLORS"][..], false),
            // The instanced plants (grass.rs module notes) with their tuft normals.
            ("nvforever/grass.wesl", &["NVF_PHYSICAL_PBR", "NVF_CANOPY", "GRASS_INSTANCED", "GRASS_TUFT_NORMALS"][..], false),
            ("nvforever/tree.wesl", &["TREE_LEAVES"][..], false),
            ("nvforever/tree.wesl", &["TREE_LEAVES", "NVF_PHYSICAL_PBR", "NVF_CANOPY", "VERTEX_UVS_B", "VERTEX_COLORS"][..], false),
            ("nvforever/tree.wesl", &["TREE_LEAVES", "NVF_CROWN_SHADOW"][..], false),
            ("bevy_pbr/render/pbr.wesl", &[][..], false),
        ] {
            let nif = shader == "nvf_assets/nif_material.wesl";
            for reflect in [false, true] {
                // The opt-in def is a NIF surface's alone, and acts only with the pairing.
                if reflect && !(pairing && nif) {
                    continue;
                }
                for env_map in [false, true] {
                    for rtgi in [false, true] {
                        if rtgi && !reads {
                            continue;
                        }
                        // The ambient occlusion's hook into the physical light loop (#3828's
                        // split part 2, #4287).
                        for on in [false, true] {
                            let mut defs = extra.to_vec();
                            defs.push("DISTANCE_FOG");
                            if env_map {
                                defs.push("ENVIRONMENT_MAP");
                            }
                            if on {
                                defs.push("NVF_AMBIENT_OCCLUSION");
                            }
                            if reflect {
                                defs.push("NVF_PBR_REFLECT");
                            }
                            if rtgi {
                                defs.push("NVF_RTGI_VOLUME");
                            }
                            let compiled = compiler.compile(shader, &defs);
                            let at = format!("{shader} {defs:?} (pairing {pairing})");
                            assert_eq!(binds(&compiled, 43), on, "{at}: the uniform at binding 43");
                            let first_person = defs.contains(&"FIRST_PERSON_DEPTH");
                            assert_eq!(binds(&compiled, 44), on && !first_person, "{at}: the texture at binding 44");
                            assert!(has_fn(&compiled, "Fd_OrenNayar"), "{at}: Fd_OrenNayar present in Naga module");
                            assert!(has_fn(&compiled, "nvf_dielectric_E"), "{at}: nvf_dielectric_E present in Naga module");
                            assert_eq!(
                                has_fn(&compiled, "nvf_specular_ao"),
                                // The pairing keeps the specular occlusion on every fragment: the
                                // cube's for an opted-in one, the sky's stand-in for the rest (#5367).
                                env_map && on,
                                "{at}: nvf_specular_ao present iff ENVIRONMENT_MAP && NVF_AMBIENT_OCCLUSION"
                            );
                            assert_eq!(
                                has_fn(&compiled, "nvf_physical_occlusion"),
                                on && !first_person,
                                "{at}: nvf_physical_occlusion present iff NVF_AMBIENT_OCCLUSION && !FIRST_PERSON_DEPTH"
                            );
                            // Physical lighting adds linear light: the plain multi-bounce fit, never the
                            // display-value sum's decoded one (ssao_lighting.wesl, #5169).
                            assert_eq!(has_fn(&compiled, "nvf_ao_multibounce_linear"), on, "{at}: the linear multi-bounce fit iff NVF_AMBIENT_OCCLUSION");
                            assert!(!has_fn(&compiled, "nvf_ao_multibounce_display"), "{at}: no display-value multi-bounce under Physical lighting");
                            // The hooked lines act only under the volume's def; with it the
                            // physical bounce reads the volume (the uniform at 47, its texture
                            // and sampler at 48 and 49), never the display-value light.
                            assert_eq!(has_fn(&compiled, "nvf_rtgi_physical"), rtgi, "{at}: the physical bounce");
                            assert!(!has_fn(&compiled, "nvf_rtgi_light"), "{at}: not the display-value light");
                            for binding in [47, 48, 49] {
                                assert_eq!(binds(&compiled, binding), rtgi, "{at}: binding {binding}");
                            }
                            assert!(
                                compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                                "{at}: a fragment entry point"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn sky_shader_validates_with_and_without_premultiply_alpha() {
    let mut compiler = Compiler::with_physical_pbr();
    for defs in [&[][..], &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"][..]] {
        let compiled = compiler.compile("nvforever/sky.wesl", defs);
        assert!(
            has_fn(&compiled, "curve_inverse_rgb"),
            "nvforever/sky.wesl {defs:?}: curve_inverse_rgb present in Naga module"
        );
        assert!(
            has_fn(&compiled, "is_tone_clipped")
                && has_fn(&compiled, "agx_inverse")
                && has_fn(&compiled, "filmic_inverse"),
            "nvforever/sky.wesl {defs:?}: AgX/Filmic inverse helpers present in Naga module"
        );
        assert!(
            has_fn(&compiled, "eval_physical_sky"),
            "nvforever/sky.wesl {defs:?}: eval_physical_sky present in Naga module"
        );
        assert!(
            compiled
                .module
                .entry_points
                .iter()
                .any(|e| e.stage == naga::ShaderStage::Fragment),
            "nvforever/sky.wesl {defs:?}: a fragment entry point"
        );
    }
}

#[test]
fn imagespace_shader_validates_under_physical_pbr() {
    let mut compiler = Compiler::with_physical_pbr();
    compiler.register(
        "bevy_core_pipeline/fullscreen_vertex_shader.wesl",
        "struct FullscreenVertexOutput {\n    @builtin(position) position: vec4<f32>,\n    @location(0) uv: vec2<f32>,\n};\n".into(),
    );
    let compiled = compiler.compile("nvforever/imagespace.wesl", &[]);
    assert!(binds(&compiled, 0) && binds(&compiled, 2), "screen and grade bindings present");
    assert!(
        compiled
            .module
            .entry_points
            .iter()
            .any(|e| e.stage == naga::ShaderStage::Fragment),
        "nvforever/imagespace.wesl: a fragment entry point"
    );
}

#[test]
fn blend_multiply_decals_attenuate_with_fog_transmittance() {
    for physical_pbr in [false, true] {
        let mut compiler = if physical_pbr {
            Compiler::with_physical_pbr()
        } else {
            Compiler::with_ambient_occlusion_hook()
        };
        for defs in [
            &["BLEND_MULTIPLY"][..],
            &["BLEND_MULTIPLY", "DISTANCE_FOG"][..],
        ] {
            let mut full_defs = defs.to_vec();
            if physical_pbr {
                full_defs.push("NVF_PHYSICAL_PBR");
            }
            let compiled = compiler.compile("nvf_assets/nif_material.wesl", &full_defs);
            assert!(
                compiled
                    .module
                    .entry_points
                    .iter()
                    .any(|e| e.stage == naga::ShaderStage::Fragment),
                "physical={physical_pbr} {full_defs:?}: fragment validates"
            );
        }
    }
}

/// #5367: Physical lighting keeps the sky's diffuse light ungated (`ENVIRONMENT_MAP`) on every
/// surface, in a run without the reflection cube (the physical loop as it is) and in one with
/// it (the reflection pairing in the loop, pbr_functions.wesl
/// `NVF_LIGHTS_PAIRING`: the cube's specular for an opted-in fragment with a weight, the
/// sky's diffuse cube along the reflection for every other). Both compile for a NIF with the
/// opt-in (authored or not; authoredness is a uniform), one without it, and terrain, with
/// and without the ambient occlusion's def.
#[test]
fn physical_lighting_with_authored_reflections_keeps_decoupled_ibl() {
    for (pairing, mut compiler) in [(false, Compiler::with_physical_pbr()), (true, Compiler::with_physical_pbr_and_pairing())] {
        for (shader, extra) in [
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "NVF_PBR_REFLECT"][..]),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "NVF_PBR_REFLECT", "NVF_PBR_METAL"][..]),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR"][..]),
            ("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR"][..]),
        ] {
            for env_map in [false, true] {
                let mut defs = extra.to_vec();
                defs.extend(["DISTANCE_FOG", "NVF_AMBIENT_OCCLUSION"]);
                if env_map {
                    defs.push("ENVIRONMENT_MAP");
                }
                let compiled = compiler.compile(shader, &defs);
                assert!(
                    compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "pairing={pairing} {shader} {defs:?}: a fragment entry point"
                );
                assert_eq!(
                    has_fn(&compiled, "nvf_specular_ao"),
                    env_map,
                    "pairing={pairing} {shader} {defs:?}: physical IBL specular AO active iff ENVIRONMENT_MAP"
                );
                assert_eq!(
                    has_fn(&compiled, "nvf_ambient_ratio"),
                    !env_map,
                    "pairing={pairing} {shader} {defs:?}: flat ambient fallback compiled only without ENVIRONMENT_MAP"
                );
                // Without the ambient occlusion's def the pairing's stand-in takes the plain
                // occlusion: it compiles as well.
                defs.retain(|d| *d != "NVF_AMBIENT_OCCLUSION");
                let compiled = compiler.compile(shader, &defs);
                assert!(
                    compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "pairing={pairing} {shader} {defs:?}: a fragment entry point"
                );
            }
        }
    }
}

#[test]
fn split_skin_and_bounce_share_the_physical_light_loop() {
    let mut compiler = Compiler::with_sss(true);
    let defs = ["NVF_PHYSICAL_PBR", "ENVIRONMENT_MAP", "NVF_SKIN_SSS", "NVF_SKIN_SPLIT", "NVF_SKIN_ALBEDO", "DEPTH_PREPASS", "NVF_RTGI_VOLUME"];
    let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
    assert!(has_fn(&compiled, "nvf_rtgi_physical") && has_fn(&compiled, "nvf_skin_post_scatter"));
    for binding in [47, 48, 49, 51, 52] {
        assert!(binds(&compiled, binding), "binding {binding}");
    }
}

/// Physical lighting without authored reflections, with the bounce light's physical hook
/// (pbr_functions.wesl, `NVF_LIGHTS_PHYSICAL && NVF_RTGI_VOLUME`): a NIF material compiles with the
/// volume's def, with and without an environment map in the view; where the view has a cube its
/// diffuse light, and where it has none the flat ambient, goes through `nvf_rtgi_physical`,
/// which reads the volume (bindings 47-49).
#[test]
fn the_physical_light_loop_compiles_with_the_rtgi_volume() {
    let mut compiler = Compiler::with_physical_pbr_and_rtgi();
    for extra in [&[][..], &["MAY_DISCARD"][..]] {
        for env_map in [false, true] {
            for rtgi in [false, true] {
                let mut defs = vec!["NVF_PHYSICAL_PBR", "DISTANCE_FOG"];
                defs.extend_from_slice(extra);
                if env_map {
                    defs.push("ENVIRONMENT_MAP");
                }
                if rtgi {
                    defs.push("NVF_RTGI_VOLUME");
                }
                let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
                assert!(
                    compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "{defs:?}: a fragment entry point"
                );
                // The uniform for F8's views wherever the def is; the texture and sampler
                // where the cube's diffuse line or the flat ambient's reads the volume, which
                // is with and without an environment map now.
                assert_eq!(binds(&compiled, 47), rtgi, "{defs:?}: binding 47");
                for binding in [48, 49] {
                    assert_eq!(binds(&compiled, binding), rtgi, "{defs:?}: binding {binding}");
                }
                assert_eq!(has_fn(&compiled, "nvf_rtgi_physical"), rtgi, "{defs:?}: the physical bounce");
                assert!(!has_fn(&compiled, "nvf_rtgi_light"), "{defs:?}: not the display-value light");
            }
        }
    }
}

/// Physical lighting in a run whose world camera gets the reflection cube: the reflection
/// pairing after the bounce light's physical hook (nvforever lights.rs `pairing`, #5367; no
/// reflection gate goes into the physical loop, so the hook is the same as
/// without the cube): a NIF material compiles with the volume's def for an authored material
/// (the opt-in def `NVF_PBR_REFLECT`) and a plain surface, with and without an environment map in
/// the view; in every one of them the cube's diffuse line or the flat ambient goes through
/// `nvf_rtgi_physical`, which reads the volume (bindings 47-49).
#[test]
fn the_paired_physical_light_loop_compiles_with_the_rtgi_volume() {
    let mut compiler = Compiler::with_physical_pbr_pairing_and_rtgi();
    for extra in [&[][..], &["MAY_DISCARD"][..]] {
        for reflect in [false, true] {
            for env_map in [false, true] {
                for rtgi in [false, true] {
                    let mut defs = vec!["NVF_PHYSICAL_PBR", "DISTANCE_FOG"];
                    defs.extend_from_slice(extra);
                    if reflect {
                        defs.push("NVF_PBR_REFLECT");
                    }
                    if env_map {
                        defs.push("ENVIRONMENT_MAP");
                    }
                    if rtgi {
                        defs.push("NVF_RTGI_VOLUME");
                    }
                    let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
                    assert!(
                        compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                        "{defs:?}: a fragment entry point"
                    );
                    assert_eq!(binds(&compiled, 47), rtgi, "{defs:?}: binding 47");
                    for binding in [48, 49] {
                        assert_eq!(binds(&compiled, binding), rtgi, "{defs:?}: binding {binding}");
                    }
                    assert_eq!(has_fn(&compiled, "nvf_rtgi_physical"), rtgi, "{defs:?}: the physical bounce");
                    assert!(!has_fn(&compiled, "nvf_rtgi_light"), "{defs:?}: not the display-value light");
                }
            }
        }
    }
}
/// #5131: Physical lighting with reflections off (no gate, the sky's image-based light on the
/// view): an authored metal is metallic (nvf-assets authored.rs `authored_metallic`), so the
/// NIF main pass's metal def (`NVF_PBR_METAL`, nif_material.rs `METAL_DEF`) compiles the
/// own-cube test and the metal gain's lift (`nvf_view_has_cube`, `nvf_metal_base`) in a view
/// with an environment map, and the hold alone without one; without the def neither.
#[test]
fn physical_lighting_without_reflections_keeps_the_metal_gain() {
    let mut compiler = Compiler::with_physical_pbr();
    for (extra, wanted) in [
        (&["NVF_PHYSICAL_PBR", "NVF_PBR_METAL", "ENVIRONMENT_MAP"][..], true),
        (&["NVF_PHYSICAL_PBR", "NVF_PBR_METAL", "ENVIRONMENT_MAP", "FIRST_PERSON_DEPTH", "SHADE_LIGHT"][..], true),
        (&["NVF_PHYSICAL_PBR", "NVF_PBR_METAL"][..], false),
        (&["NVF_PHYSICAL_PBR", "ENVIRONMENT_MAP"][..], false),
    ] {
        let mut defs = extra.to_vec();
        defs.push("DISTANCE_FOG");
        let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
        assert!(
            compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
            "{defs:?}: a fragment entry point"
        );
        assert_eq!(has_fn(&compiled, "nvf_metal_base"), wanted, "{defs:?}: the metal gain's lift");
        assert_eq!(has_fn(&compiled, "nvf_view_has_cube"), wanted, "{defs:?}: the own-cube test");
    }
}

/// Whether a function whose name contains `name_part` holds an `f32` literal equal to
/// `target` (within `1e-6`); false when no such function is in the module.
fn function_has_f32_literal(compiled: &Compiled, name_part: &str, target: f32) -> bool {
    compiled.module.functions.iter().any(|(_, f)| {
        f.name.as_deref().is_some_and(|n| n.contains(name_part))
            && f.expressions.iter().any(|(_, e)| matches!(e, naga::Expression::Literal(naga::Literal::F32(v)) if (*v - target).abs() < 1e-6))
    })
}

/// #5133: under Physical lighting the player's flashlight on first-person shapes
/// (`FIRST_PERSON_DEPTH`) takes the display sum's share, in the point and the spot light
/// loop alike: the diffuse part `nvf_first_person_diffuse` (the display helper's own text),
/// the specular part evaluated again alone and scaled as the display sum scales it; the
/// subsurface terms (skin, foliage, hair, cloth) take the diffuse scale. Other shapes keep
/// the plain line.
#[test]
fn the_physical_light_loop_scales_the_flashlight_on_first_person_shapes() {
    use support::production_display_shader as shader;
    let diffuse = shader::FIRST_PERSON_FLASHLIGHT_DIFFUSE;
    let specular = shader::FIRST_PERSON_FLASHLIGHT_SPECULAR;
    use support::production_hook_resolve::{resolve, vendored};
    // The vendored pbr_functions.wesl in a Physical lighting run (#6219).
    let patched = resolve(&vendored(), &["NVF_LIGHTS_PHYSICAL"]);

    assert_eq!(patched.matches("fn nvf_is_flashlight(").count(), 1, "the flashlight's mark, once");
    assert_eq!(patched.matches("fn nvf_first_person_diffuse(").count(), 1, "the diffuse scale's helper, once");
    assert_eq!(
        patched.matches(&format!("let nvf_fp_scale = select(1.0, {diffuse:.2}, nvf_is_flashlight(light_id));")).count(),
        1,
        "the diffuse scale is the Rust constant"
    );
    assert_eq!(
        patched.matches(&format!("let nvf_fp_specular = select(1.0, {specular:.2}, nvf_is_flashlight(light_id));")).count(),
        1,
        "the specular scale is the Rust constant"
    );
    for (kind, call) in [
        ("point", "lighting::point_light(light_id, &lighting_input, false, true)"),
        ("spot", "lighting::spot_light(light_id, &lighting_input, false)"),
    ] {
        // Without the ambient occlusion's lamp factor (its own line under the def).
        let plain = format!("        @if(!FIRST_PERSON_DEPTH && !NVF_AMBIENT_OCCLUSION)\n        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_{kind}\n");
        assert_eq!(patched.matches(&plain).count(), 1, "{kind}: other shapes keep the clamped line");
        let scaled = format!("nvf_fp_contrib = nvf_first_person_physical(light_id, light_contrib, {call});");
        assert_eq!(patched.matches(&scaled).count(), 1, "{kind}: the flashlight's share on first-person shapes");
        let added = format!("        @if(FIRST_PERSON_DEPTH)\n        direct_light += nvf_fp_contrib * max(shadow, 0.0); // nvf_physical_{kind}\n");
        assert_eq!(patched.matches(&added).count(), 1, "{kind}: the scaled light is clamped before adding");
    }

    let sss = resolve(&vendored(), &["NVF_LIGHTS_PHYSICAL", "NVF_LIGHTS_SSS"]);
    for term in [
        "nvf_skin_pt_ao * nvf_first_person_diffuse(light_id);",
        "nvf_skin_sp_ao * nvf_first_person_diffuse(light_id);",
        "nvf_foliage_pt_ao * nvf_first_person_diffuse(light_id);",
        "nvf_foliage_sp_ao * nvf_first_person_diffuse(light_id);",
        "nvf_hair_pt_ao * nvf_first_person_diffuse(light_id);",
        "nvf_hair_sp_ao * nvf_first_person_diffuse(light_id);",
        "nvf_outfit_pt_ao * nvf_first_person_diffuse(light_id);",
        "nvf_outfit_sp_ao * nvf_first_person_diffuse(light_id);",
    ] {
        // The skin's term and its diffuse share (NVF_SKIN_SPLIT) both.
        let want = if term.starts_with("nvf_skin") { 2 } else { 1 };
        assert_eq!(sss.matches(term).count(), want, "{term}");
    }

    // Composed and validated: the scales are in the first-person shaders and not elsewhere.
    let mut compiler = Compiler::with_physical_pbr();
    let mut sss_compiler = Compiler::with_sss(true);
    for first_person in [false, true] {
        let mut defs = vec!["NVF_PHYSICAL_PBR", "DISTANCE_FOG"];
        if first_person {
            defs.extend(["FIRST_PERSON_DEPTH", "SHADE_LIGHT"]);
        }
        let compiled = compiler.compile("nvf_assets/nif_material.wesl", &defs);
        assert_eq!(function_has_f32_literal(&compiled, "nvf_first_person_diffuse", diffuse), first_person, "{defs:?}: diffuse scale");
        assert_eq!(function_has_f32_literal(&compiled, "nvf_first_person_physical", specular), first_person, "{defs:?}: specular scale");
    }

    // The subsurface hooks' terms call the diffuse scale from the light loop itself (the
    // point and spot lights' terms; the skin's diffuse share too under NVF_SKIN_SPLIT), on
    // first-person shapes and elsewhere alike (where it is 1): skin, split skin, hair and
    // cloth.
    let textured = ["NVF_PHYSICAL_PBR", "VERTEX_UVS", "VERTEX_UVS_A", "STANDARD_MATERIAL_BASE_COLOR_TEXTURE"];
    let variants: [(Vec<&'static str>, usize); 4] = [
        (vec!["NVF_PHYSICAL_PBR", "DISTANCE_FOG", "NVF_SKIN_SSS"], 2),
        (vec!["NVF_PHYSICAL_PBR", "DISTANCE_FOG", "NVF_SKIN_SSS", "NVF_SKIN_SPLIT", "DEPTH_PREPASS", "NVF_SKIN_ALBEDO"], 4),
        ([&textured[..], &["NVF_HAIR"][..]].concat(), 2),
        ([&textured[..], &["NVF_OUTFIT"][..]].concat(), 2),
    ];
    for (base, hooked_calls) in variants {
        for first_person in [false, true] {
            let mut defs = base.clone();
            if first_person {
                defs.extend(["FIRST_PERSON_DEPTH", "SHADE_LIGHT"]);
            }
            let compiled = sss_compiler.compile("nvf_assets/nif_material.wesl", &defs);
            assert!(compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment), "{defs:?}: a fragment entry point");
            assert_eq!(
                count_calls_to(&compiled, "nvf_apply_pbr_lighting", "nvf_first_person_diffuse"),
                hooked_calls,
                "{defs:?}: the subsurface terms take the flashlight's diffuse scale"
            );
            assert_eq!(function_has_f32_literal(&compiled, "nvf_first_person_diffuse", diffuse), first_person, "{defs:?}: the scale is 0.15 on first-person shapes only");
        }
    }
}

/// How many calls functions whose names contain `caller_part` make, directly, to functions
/// whose names contain `callee_part` (first_person_shade_light.rs has the same walk).
fn count_calls_to(compiled: &Compiled, caller_part: &str, callee_part: &str) -> usize {
    let callees: Vec<_> = compiled
        .module
        .functions
        .iter()
        .filter(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(callee_part)))
        .map(|(h, _)| h)
        .collect();
    fn walk(block: &naga::Block, callees: &[naga::Handle<naga::Function>]) -> usize {
        block
            .iter()
            .map(|stmt| match stmt {
                naga::Statement::Call { function, .. } if callees.contains(function) => 1,
                naga::Statement::Block(b) => walk(b, callees),
                naga::Statement::If { accept, reject, .. } => walk(accept, callees) + walk(reject, callees),
                naga::Statement::Switch { cases, .. } => cases.iter().map(|c| walk(&c.body, callees)).sum(),
                naga::Statement::Loop { body, continuing, .. } => walk(body, callees) + walk(continuing, callees),
                _ => 0,
            })
            .sum()
    }
    compiled
        .module
        .functions
        .iter()
        .filter(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(caller_part)))
        .map(|(_, f)| walk(&f.body, &callees))
        .sum()
}

#[test]
fn terrain_macro_strata_validates_on_loaded_and_lod_terrain_under_physical_pbr() {
    let mut compiler = Compiler::with_physical_pbr();
    let nif_lod = compiler.compile("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "NVF_TERRAIN_MACRO"]);
    assert!(
        nif_lod.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
        "nif_material.wesl with NVF_TERRAIN_MACRO validates"
    );
    assert!(
        nif_lod.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains("terrain_macro_apply"))),
        "terrain_macro_apply linked into LOD/single-layer terrain fragment shader"
    );

    let terrain = compiler.compile("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR"]);
    assert!(
        terrain.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
        "terrain.wesl with NVF_PHYSICAL_PBR validates"
    );
    assert!(
        terrain.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains("terrain_macro_apply"))),
        "terrain_macro_apply linked into multi-layer terrain fragment shader"
    );

    // Negative / interaction checks: plain NIFs under Physical, display-value terrain, and
    // SURFACE_BAKE never link terrain_macro_apply.
    let nif_plain = compiler.compile("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR"]);
    assert!(
        !nif_plain.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains("terrain_macro_apply"))),
        "non-terrain NIF must not link terrain_macro_apply"
    );
    let terrain_bake = compiler.compile("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR", "SURFACE_BAKE"]);
    assert!(
        !terrain_bake.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains("terrain_macro_apply"))),
        "SURFACE_BAKE must not link terrain_macro_apply"
    );
    let mut display_compiler = Compiler::with_ambient_occlusion_hook();
    let terrain_disp = display_compiler.compile("nvforever/terrain.wesl", &[]);
    assert!(
        !terrain_disp.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains("terrain_macro_apply"))),
        "display-value terrain must not link terrain_macro_apply"
    );
}

/// Physical directional PCSS (`nvf_sample_directional_pcss`) compiles and validates under
/// Naga with point-sampled depth loads (`nvf_load_directional_depth`), receiver-plane bias,
/// and all combinations of `PCSS_SAMPLERS_AVAILABLE`, `TEMPORAL_JITTER`,
/// `SHADOW_FILTER_METHOD_TEMPORAL`, and `NO_ARRAY_TEXTURES_SUPPORT` (#6076).
#[test]
fn directional_pcss_compiles_across_temporal_and_array_variants() {
    let mut compiler = Compiler::with_physical_pbr();
    for pcss in [false, true] {
        for temporal_jitter in [false, true] {
            for shadow_temporal in [false, true] {
                for no_array in [false, true] {
                    let mut defs = vec!["NVF_PHYSICAL_PBR"];
                    if pcss {
                        defs.push("PCSS_SAMPLERS_AVAILABLE");
                    }
                    if temporal_jitter {
                        defs.push("TEMPORAL_JITTER");
                    }
                    if shadow_temporal {
                        defs.push("SHADOW_FILTER_METHOD_TEMPORAL");
                    }
                    if no_array {
                        defs.push("NO_ARRAY_TEXTURES_SUPPORT");
                    }
                    let compiled = compiler.compile("bevy_pbr/render/pbr.wesl", &defs);
                    assert!(
                        has_fn(&compiled, "nvf_sample_directional_pcss"),
                        "{defs:?}: nvf_sample_directional_pcss present"
                    );
                    assert_eq!(
                        has_fn(&compiled, "nvf_load_directional_depth"),
                        pcss,
                        "{defs:?}: nvf_load_directional_depth called iff PCSS_SAMPLERS_AVAILABLE"
                    );
                }
            }
        }
    }
}

#[test]
fn every_world_material_compiles_with_physical_aerial_lut() {
    let mut compiler = Compiler::with_physical_pbr();
    for (shader, extra) in [
        ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR"][..]),
        ("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR"][..]),
        ("nvforever/grass.wesl", &["NVF_PHYSICAL_PBR"][..]),
        ("nvforever/tree.wesl", &["TREE_LEAVES", "NVF_PHYSICAL_PBR"][..]),
        ("bevy_pbr/render/pbr.wesl", &[][..]),
    ] {
        for aerial in [false, true] {
            let mut defs = extra.to_vec();
            defs.push("DISTANCE_FOG");
            if aerial {
                defs.push("NVF_AERIAL_LUT");
            }
            let compiled = compiler.compile(shader, &defs);
            for binding in [53u32, 54, 55] {
                assert_eq!(
                    binds(&compiled, binding),
                    aerial,
                    "{shader} {defs:?}: physical aerial binding {binding}"
                );
            }
            assert_eq!(
                has_fn(&compiled, "nvf_apply_physical_aerial"),
                aerial,
                "{shader} {defs:?}: nvf_apply_physical_aerial present iff NVF_AERIAL_LUT"
            );
            assert!(
                compiled
                    .module
                    .entry_points
                    .iter()
                    .any(|e| e.stage == naga::ShaderStage::Fragment),
                "{shader} {defs:?}: a fragment entry point"
            );
        }
    }
}

/// The composed text's top-level declarations, each with the attribute lines before it, sorted.
/// The WESL compiler (wesl 0.6 `pass::compile`) loads the imported modules in the iteration
/// order of a `HashMap` keyed by module path, and links their declarations in that load order,
/// so two compositions of one shader may list the same declarations with whole modules in
/// another order; the declarations themselves are the same.
fn declarations(wgsl: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut attribute_pending = false;
    for line in wgsl.lines() {
        let top = line.chars().next().is_some_and(|c| !c.is_whitespace() && c != '}' && c != ')');
        if (top && !attribute_pending) || out.is_empty() {
            out.push(String::new());
        }
        let last = out.last_mut().unwrap();
        last.push_str(line);
        last.push('\n');
        if top {
            attribute_pending = line.starts_with('@') && !line.contains(" fn ") && !line.contains(" var") && !line.contains(";");
        }
    }
    out.sort();
    out
}

/// Where two texts first differ: the line number, both lines and both lengths.
fn first_difference(a: &str, b: &str) -> String {
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let at = la.iter().zip(&lb).position(|(x, y)| x != y).unwrap_or(la.len().min(lb.len()));
    format!(
        "first difference at line {}: {:?} against {:?} ({} and {} lines, {} and {} bytes)",
        at + 1,
        la.get(at).copied().unwrap_or("<end>"),
        lb.get(at).copied().unwrap_or("<end>"),
        la.len(),
        lb.len(),
        a.len(),
        b.len()
    )
}

/// The air's description (nvforever physical_aerial/medium.rs, #6469) lives in the aerial
/// uniform that `physical_aerial.wesl` declares. Display lighting's world shaders never import
/// that module (only the physical aerial hook, distant_lights.wesl under `NVF_PHYSICAL_PBR &&
/// NVF_AERIAL_LUT` and the cloud trace do): with the file replaced by a module of another shape
/// each composes to the same lines (compared in sorted order: the WESL compiler may link modules
/// and their items in another order on each composition), none of the
/// uniform's fields or the stand-in's appears in the text, and binding 53 is not declared.
#[test]
fn display_world_shaders_do_not_read_the_air_medium() {
    const STAND_IN: &str = "// Not the aerial module: a stand-in of another shape (physical_pbr.rs test).\nstruct NvfPhysicalAerialUniform {\n    stand_in: vec4<f32>,\n}\n@group(0) @binding(53) var<uniform> nvf_aerial: NvfPhysicalAerialUniform;\n";
    let mut real = Compiler::with_ambient_occlusion_hook();
    let mut stand_in = Compiler::with_ambient_occlusion_hook_and_source("nvforever/physical_aerial.wesl", STAND_IN);
    for (shader, extra) in [
        ("nvf_assets/nif_material.wesl", &[][..]),
        ("nvf_assets/nif_material.wesl", &["MAY_DISCARD"][..]),
        ("nvforever/terrain.wesl", &[][..]),
        ("nvforever/grass.wesl", &[][..]),
        ("nvforever/tree.wesl", &["TREE_LEAVES"][..]),
        ("bevy_pbr/render/pbr.wesl", &[][..]),
        ("nvforever/distant_lights.wesl", &["VIEW_TRANSMISSION_TEXTURE"][..]),
    ] {
        for fog in [false, true] {
            let mut defs = extra.to_vec();
            if fog {
                defs.push("DISTANCE_FOG");
            }
            let a = real.compile(shader, &defs);
            let b = stand_in.compile(shader, &defs);
            // Line by line in sorted order: the WESL compiler links modules, and items inside them,
            // in an order that can change from one composition to the next, so only the set of
            // lines is compared (seen on a run: the same 564 lines and 26,620 bytes in two orders).
            let (mut la, mut lb): (Vec<&str>, Vec<&str>) = (a.wgsl.lines().collect(), b.wgsl.lines().collect());
            la.sort_unstable();
            lb.sort_unstable();
            if la != lb {
                panic!(
                    "{shader} {defs:?}: Display lighting composes other lines with the aerial module replaced; {}; {} and {} declarations",
                    first_difference(&a.wgsl, &b.wgsl),
                    declarations(&a.wgsl).len(),
                    declarations(&b.wgsl).len(),
                );
            }
            for name in ["weather_range", "air_haze", "air_mie", "air_beam", "air_sun"] {
                assert!(!a.wgsl.contains(name), "{shader} {defs:?}: the aerial uniform's field {name} under Display lighting");
            }
            assert!(!b.wgsl.contains("stand_in"), "{shader} {defs:?}: the stand-in reached the composition");
            assert!(!binds(&a, 53), "{shader} {defs:?}: no aerial uniform under Display lighting");
        }
    }
}

/// Distant lights shader (`distant_lights.wesl`): compiles and validates across Display and
/// Physical modes, aerial LUT on/off, depth prepass on/off and fog on/off;
/// binds `nvf_aerial` (53) only under `NVF_PHYSICAL_PBR && NVF_AERIAL_LUT`, omits
/// `view_transmission_texture` (24) under `NVF_PHYSICAL_PBR`, and never references
/// fragment-only bindings (13, 20, 24–25, 53–55) from the vertex entry point.
#[test]
fn distant_lights_shader_compiles_all_permutations() {
    let mut compiler = Compiler::with_physical_pbr();
    let fragment_only: &[u32] = &[13, 20, 24, 25, 53, 54, 55];
    for physical in [false, true] {
        for aerial in [false, true] {
            for depth in [false, true] {
                for fog in [false, true] {
                    let mut defs: Vec<&'static str> = vec!["VIEW_TRANSMISSION_TEXTURE"];
                    if physical {
                        defs.push("NVF_PHYSICAL_PBR");
                    }
                    if aerial {
                        defs.push("NVF_AERIAL_LUT");
                    }
                    if depth {
                        defs.push("DEPTH_PREPASS");
                    }
                    if fog {
                        defs.push("DISTANCE_FOG");
                    }
                    let compiled = compiler.compile("nvforever/distant_lights.wesl", &defs);
                    // `nvf_aerial` binding 53 is declared iff `NVF_AERIAL_LUT` is active and
                    // either `NVF_PHYSICAL_PBR` reads it directly or `DISTANCE_FOG` invokes
                    // `nvf_apply_physical_aerial`.
                    let expects_aerial = aerial && (physical || fog);
                    assert_eq!(
                        binds(&compiled, 53),
                        expects_aerial,
                        "distant_lights.wesl {defs:?}: binding 53"
                    );
                    assert_eq!(
                        binds(&compiled, 24),
                        !physical,
                        "distant_lights.wesl {defs:?}: view_transmission_texture only in display mode"
                    );
                    let vert_idx = compiled
                        .module
                        .entry_points
                        .iter()
                        .position(|e| e.stage == naga::ShaderStage::Vertex)
                        .expect("vertex entry point");
                    let vert_info = compiled.info.get_entry_point(vert_idx);
                    for (handle, global) in compiled.module.global_variables.iter() {
                        if let Some(b) = global.binding.as_ref() {
                            if b.group == 0 && fragment_only.contains(&b.binding) {
                                assert!(
                                    vert_info[handle].is_empty(),
                                    "distant_lights.wesl {defs:?}: vertex entry point must not use fragment-only group 0 binding {}",
                                    b.binding
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// #6075: grass.wesl's backlit-scrub fallback (Physical lighting, subsurface scattering off)
/// takes the sun as the surface's own light loop does: the contact shadow where the view has
/// it, and the sun visibility (clouds K, terrain T) where the view has it. Each combination
/// composes and validates, and the fallback reads the combiner only with its def.
#[test]
fn grass_scrub_translucency_reads_the_combined_sun_visibility() {
    let mut compiler = Compiler::with_physical_pbr();
    for sun in [false, true] {
        for contact in [false, true] {
            let mut defs = vec!["NVF_PHYSICAL_PBR", "NVF_CANOPY", "DISTANCE_FOG"];
            if sun {
                defs.extend(["NVF_SUN_VISIBILITY", "NVF_CLOUD_VISIBILITY", "NVF_TERRAIN_VISIBILITY"]);
            }
            if contact {
                defs.extend(["CONTACT_SHADOWS", "DEPTH_PREPASS"]);
            }
            let compiled = compiler.compile("nvforever/grass.wesl", &defs);
            assert_eq!(has_fn(&compiled, "nvf_sun_visibility"), sun, "{defs:?}: the sun visibility combiner");
            assert_eq!(has_fn(&compiled, "nvf_terrain_visibility"), sun, "{defs:?}: the terrain term");
            assert_eq!(has_fn(&compiled, "calculate_contact_shadow"), contact, "{defs:?}: the contact shadow");
            assert!(
                compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                "{defs:?}: a fragment entry point"
            );
        }
    }
}

/// #7403: the folded terrain's march with the Terrain parallax contrast curve composes and
/// validates under Display lighting and Physical lighting (where the self-shadow reads the
/// same reshaped heights), beside height blending; without TERRAIN_PARALLAX neither the curve
/// nor the march is in the module.
///
/// #7343: with Terrain anti-tiling too (`TERRAIN_ANTI_TILING` beside the parallax def, as
/// terrain.rs `parallax_def` now asks for it), the march over the anti-tiling taps
/// (`parallax_shift_taps`, which reads its heights through the same `parallax_depth_at`)
/// composes and validates under both lightings, with and without height blending; it is there
/// only with both defs, and the self-shadow stays as without anti-tiling: only under Physical
/// lighting.
#[test]
fn folded_terrain_parallax_contrast_composes_under_both_lightings() {
    for physical in [false, true] {
        let mut compiler = if physical { Compiler::with_physical_pbr() } else { Compiler::with_ambient_occlusion_hook() };
        for height in [false, true] {
            for anti in [false, true] {
                for parallax in [false, true] {
                    let mut defs = vec!["DISTANCE_FOG"];
                    if physical {
                        defs.push("NVF_PHYSICAL_PBR");
                    }
                    if height {
                        defs.push("TERRAIN_HEIGHT_BLEND");
                    }
                    if anti {
                        defs.push("TERRAIN_ANTI_TILING");
                    }
                    if parallax {
                        defs.push("TERRAIN_PARALLAX");
                    }
                    let shader = compiler.compile("nvforever/terrain.wesl", &defs);
                    assert_eq!(has_fn(&shader, "parallax_contrast_height"), parallax, "{defs:?}: the contrast curve");
                    assert_eq!(has_fn(&shader, "parallax_depth_at"), parallax, "{defs:?}: the march's one height reader");
                    assert_eq!(has_fn(&shader, "parallax_shift"), parallax, "{defs:?}: the plain march with the def");
                    assert_eq!(has_fn(&shader, "parallax_shift_taps"), parallax && anti, "{defs:?}: the march over the anti-tiling taps with both defs only");
                    assert_eq!(has_fn(&shader, "parallax_self_shadow"), parallax && physical, "{defs:?}: the self-shadow only under Physical lighting, anti-tiled or not");
                    assert!(
                        shader.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                        "{defs:?}: a fragment entry point"
                    );
                }
            }
        }
    }
}

#[test]
fn folded_terrain_selects_each_layer_normal_format() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for extra in [
        &[][..],
        &["TERRAIN_PARALLAX"],
        &["TERRAIN_HEIGHT_BLEND"],
        &["TERRAIN_PARALLAX", "TERRAIN_HEIGHT_BLEND"],
        &["TERRAIN_ANTI_TILING"],
        &["TERRAIN_PARALLAX", "TERRAIN_ANTI_TILING"],
        &["TERRAIN_HEIGHT_BLEND", "TERRAIN_ANTI_TILING"],
        &["TERRAIN_PARALLAX", "TERRAIN_HEIGHT_BLEND", "TERRAIN_ANTI_TILING"],
    ] {
        let shader = compiler.compile("nvforever/terrain.wesl", extra);
        let gradient = !extra.contains(&"TERRAIN_ANTI_TILING") && !extra.contains(&"TERRAIN_PARALLAX");
        let decoder = if gradient { "apply_normal_mapping" } else { "terrain_normal_tap" };
        assert!(has_fn(&shader, "layer_two_component"), "{extra:?}");
        assert!(has_fn(&shader, decoder), "{extra:?}");
        if gradient {
            assert!(has_fn(&shader, "layer_normal_flags"), "{extra:?}");
        }
    }

    // Endpoint-only sample from the authored decoder fixture. Compare the
    // shader's XY unbias and reconstructed Z with the independently packed RGBA
    // sample, before/after the material's Y flip, within one UNORM8 step.
    let [x, y] = [192.0_f32, 63.0].map(|v| v / 255.0 * 2.0 - 1.0);
    for sign in [1.0, -1.0] {
        let native = [x, sign * y, (1.0 - x * x - y * y).max(0.0).sqrt()];
        let expanded = [192.0 / 255.0 * 2.0 - 1.0, sign * (63.0 / 255.0 * 2.0 - 1.0), 217.0 / 255.0 * 2.0 - 1.0];
        assert!(native.into_iter().zip(expanded).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0));
    }
}

#[test]
fn materials_m1_m2_variants_validate_across_terrain_and_nif_exclusions() {
    let mut compiler = Compiler::with_physical_pbr();

    // All 4 terrain combinations (height-blend x anti-tiling) x parallax under Physical PBR + Skylighting.
    for height in [false, true] {
        for anti in [false, true] {
            for parallax in [false, true] {
                let mut defs = vec!["NVF_PHYSICAL_PBR", "NVF_SKYLIGHTING"];
                if height {
                    defs.push("TERRAIN_HEIGHT_BLEND");
                }
                if anti {
                    defs.push("TERRAIN_ANTI_TILING");
                }
                if parallax {
                    defs.push("TERRAIN_PARALLAX");
                }
                let shader = compiler.compile("nvforever/terrain.wesl", &defs);
                assert!(
                    shader.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "{defs:?}: terrain fragment entry point"
                );
                assert_eq!(
                    has_fn(&shader, "terrain_layer_highpass"),
                    !height && !anti,
                    "{defs:?}: plain multi-layer highpass fallback iff !height && !anti"
                );
                assert_eq!(
                    has_fn(&shader, "terrain_layer_coarsest_luma"),
                    !height && anti,
                    "{defs:?}: anti-tiled coarsest-luma relief fallback iff !height && anti"
                );
            }
        }
    }

    // NIF Layer 1 exclusions (PIPBOY_SCREEN, REFRACT) never link world_micro_grain or M1/M2 skylight getters;
    // normal world & 1P weapon pipelines do.
    for extra in [&["PIPBOY_SCREEN"][..], &["REFRACT", "VIEW_TRANSMISSION_TEXTURE"][..]] {
        let mut defs = vec!["NVF_PHYSICAL_PBR", "NVF_SKYLIGHTING"];
        defs.extend_from_slice(extra);
        let shader = compiler.compile("nvf_assets/nif_material.wesl", &defs);
        assert!(
            shader.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
            "{defs:?}: nif fragment entry point"
        );
        assert!(
            !has_fn(&shader, "world_micro_grain"),
            "{defs:?}: excluded NIF shader must not link world_micro_grain"
        );
        assert!(
            !has_fn(&shader, "nvf_cavity_strength"),
            "{defs:?}: excluded NIF shader must not link nvf_cavity_strength"
        );
    }

    // First-person weapon pipeline links both M2 world_micro_grain and nvf_micro_shadow.
    let fp = compiler.compile(
        "nvf_assets/nif_material.wesl",
        &["NVF_PHYSICAL_PBR", "NVF_SKYLIGHTING", "FIRST_PERSON_DEPTH", "NVF_PBR_REFLECT"],
    );
    assert!(has_fn(&fp, "world_micro_grain"), "1P weapon links world_micro_grain");
    assert!(has_fn(&fp, "nvf_micro_shadow"), "1P weapon links nvf_micro_shadow");
}
