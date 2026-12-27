//! The run-wide hooks of the vendored `bevy_pbr/render/pbr_functions.wesl` (#6219): nvforever
//! lights.rs sets the `NVF_LIGHTS_*` shader defs on that shader once a run, where until #6219
//! six text patchers edited it in turn (the display-value or physical light loop, the sun
//! visibility's, the ambient occlusion's, the subsurface scattering's, the bounce light's and
//! the RT lamp shadows' hooks, and the reflection gate or pairing).
//!
//! `every_run_composes_what_the_patches_made` is the refactor's proof: for every set of run-wide
//! choices it resolves the vendored file's `NVF_LIGHTS_*` conditions the way Bevy's shader cache
//! does (WESL conditional translation), and compares the result with what the frozen patchers
//! (`legacy_pbr_hooks/`) made of the file they were written against. Both are compared as WESL
//! syntax trees (comments and layout aside): once with every other condition kept as written, and
//! again with each of 64 seeded assignments of all the conditions' flags. It is pinned to the
//! file as it was vendored when the hooks went in: a later intended change to
//! `pbr_functions.wesl` makes it fail, and then this one test (with `legacy_pbr_hooks/`) is to be
//! deleted; the other tests here keep the hooks checked.

mod legacy_pbr_hooks;
mod support;

use legacy_pbr_hooks::Run;
use support::production_hook_resolve::resolve;
use support::Compiler;
use std::collections::BTreeSet;

use wesl::syntax::TranslationUnit;
use wesl::{Feature, Features};

const VENDORED: &str = include_str!("../../vendor/bevy_pbr/src/render/pbr_functions.wesl");

/// The run-wide defs (nvforever lights.rs `pbr_functions_defs`).
const DISPLAY: &str = "NVF_LIGHTS_DISPLAY";
const PHYSICAL: &str = "NVF_LIGHTS_PHYSICAL";
const SSS: &str = "NVF_LIGHTS_SSS";
const RT_SHADOWS: &str = "NVF_LIGHTS_RT_SHADOWS";
const PAIRING: &str = "NVF_LIGHTS_PAIRING";
const RUN_DEFS: [&str; 5] = [DISPLAY, PHYSICAL, SSS, RT_SHADOWS, PAIRING];

/// Every run's choices the game can make (lights.rs): the display-value sum with or without
/// subsurface scattering and the RT lamp shadows' hard arm (the reflection gate always), and
/// Physical lighting with or without subsurface scattering and the reflection pairing.
fn runs() -> Vec<Run> {
    let mut runs = Vec::new();
    for physical in [false, true] {
        for sss in [false, true] {
            for third in [false, true] {
                runs.push(Run { physical, sss, rt_hard: third && !physical, pairing: third && physical });
            }
        }
    }
    runs
}

/// The defs lights.rs gives `pbr_functions` for `run`.
fn run_defs(run: Run) -> Vec<&'static str> {
    let mut defs = vec![if run.physical { PHYSICAL } else { DISPLAY }];
    if run.sss {
        defs.push(SSS);
    }
    if run.rt_hard && !run.physical {
        defs.push(RT_SHADOWS);
    }
    if run.pairing && run.physical {
        defs.push(PAIRING);
    }
    defs
}

/// `source` after WESL's conditional translation with `features`, printed.
fn translated(source: &str, features: &Features) -> String {
    let mut unit: TranslationUnit = source.parse().unwrap_or_else(|e| panic!("WESL parse: {e}"));
    wesl::pass::condcomp(&mut unit, features).unwrap_or_else(|e| panic!("conditional translation: {e}"));
    unit.to_string()
}

/// Every flag named in an `@if` or `@elif` of `source`.
fn flags(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in source.lines() {
        for (at, _) in line.match_indices("@if(").chain(line.match_indices("@elif(")) {
            let rest = &line[at..];
            let open = rest.find('(').unwrap();
            let mut depth = 0;
            let mut end = rest.len();
            for (i, c) in rest[open..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = open + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            for word in rest[open + 1..end].split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                if word.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && word != "true" && word != "false" {
                    out.insert(word.to_string());
                }
            }
        }
    }
    out
}

/// The first line where two printed texts differ, with some lines around it.
fn first_difference(old: &str, new: &str) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let from = at.saturating_sub(3);
    format!(
        "line {at}:\n--- patched\n{}\n--- vendored hooks\n{}",
        a[from..(at + 6).min(a.len())].join("\n"),
        b[from..(at + 6).min(b.len())].join("\n")
    )
}

fn keep_all_but(run: &[&str]) -> Features {
    let mut features = Features { default: Feature::Keep, ..Default::default() };
    for def in RUN_DEFS {
        features.set(def, run.contains(&def));
    }
    features
}

#[test]
fn every_run_composes_what_the_patches_made() {
    // (what the run is called, the defs lights.rs gives, the text the patchers made)
    let mut cases = Vec::new();
    for run in runs() {
        cases.push((format!("{run:?}"), run_defs(run), legacy_pbr_hooks::patched(run)));
    }
    let vendored = VENDORED.replace("\r\n", "\n");
    for (name, defs, patched) in &cases {
        assert!(!patched.contains("NVF_LIGHTS_"), "{name}: the patchers never named a run def");
        // Every other condition kept as written (with fork-only `NVF_BEND_SHADOWS` and
        // `NVF_SKYLIGHTING` disabled on both sides so the frozen upstream legacy patchers compare
        // apples-to-apples).
        let mut old_f = Features { default: Feature::Keep, ..Default::default() };
        old_f.set("NVF_BEND_SHADOWS", false);
        old_f.set("NVF_SKYLIGHTING", false);
        let mut new_f = keep_all_but(defs);
        new_f.set("NVF_BEND_SHADOWS", false);
        new_f.set("NVF_SKYLIGHTING", false);
        let old = translated(patched, &old_f);
        let new = translated(&vendored, &new_f);
        assert!(old == new, "{name}, other conditions kept: {}", first_difference(&old, &new));
        // Every flag set: 64 assignments from a fixed seed, the run defs as the run has them.
        let names: Vec<String> =
            flags(patched).union(&flags(&vendored)).filter(|f| !RUN_DEFS.contains(&f.as_str())).cloned().collect();
        let mut seed = 0x6219_u64;
        for round in 0..64 {
            let mut features = Features::default();
            for def in RUN_DEFS {
                features.set(def, defs.contains(&def));
            }
            let mut assignment = Vec::new();
            for flag in &names {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let on = if flag == "NVF_BEND_SHADOWS" || flag == "NVF_SKYLIGHTING" {
                    false
                } else {
                    match round {
                        0 => false,
                        1 => true,
                        _ => (seed >> 33) & 1 == 1,
                    }
                };
                features.set(flag, on);
                if on {
                    assignment.push(flag.as_str());
                }
            }
            let old = translated(patched, &features);
            let new = translated(&vendored, &features);
            assert!(old == new, "{name}, flags on {assignment:?}: {}", first_difference(&old, &new));
        }
    }
}

/// The text resolver nvforever's tests read the hooks with (lights/hook_resolve.rs) gives what
/// WESL's conditional translation gives for every run, other conditions kept.
#[test]
fn the_tests_resolver_agrees_with_wesl() {
    let vendored = VENDORED.replace("\r\n", "\n");
    let keep = Features { default: Feature::Keep, ..Default::default() };
    for run in runs() {
        let defs = run_defs(run);
        let text = resolve(&vendored, &defs);
        assert!(!flags(&text).iter().any(|f| RUN_DEFS.contains(&f.as_str())), "{run:?}: a run def left");
        let old = translated(&text, &keep);
        let new = translated(&vendored, &keep_all_but(&defs));
        assert!(old == new, "{run:?}: {}", first_difference(&old, &new));
    }
}

/// Every run's `pbr_functions`, its defs on the shader as lights.rs sets them, composes and
/// validates through Bevy's shader cache for the NIF material and Bevy's own fragment, with its
/// hooks' feature defs off and on.
#[test]
fn every_run_composes_and_validates() {
    for run in runs() {
        let mut compiler = Compiler::for_run(run.physical, run.sss, run.rt_hard, run.pairing);
        assert_eq!(compiler.pbr_functions_defs(), run_defs(run), "{run:?}");
        let mut on = vec!["DISTANCE_FOG", "DEPTH_PREPASS", "NVF_AMBIENT_OCCLUSION", "NVF_SUN_VISIBILITY", "NVF_CLOUD_VISIBILITY", "NVF_TERRAIN_VISIBILITY", "ENVIRONMENT_MAP", "NVF_PBR_REFLECT"];
        if run.physical {
            on.push("NVF_PHYSICAL_PBR");
        }
        if run.sss {
            on.push("NVF_SKIN_SSS");
        }
        if run.rt_hard {
            on.push("NVF_RT_SHADOWS");
        }
        for extra in [&[][..], &on[..]] {
            for shader in ["nvf_assets/nif_material.wesl", "bevy_pbr/render/pbr.wesl"] {
                let compiled = compiler.compile(shader, extra);
                assert!(
                    compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                    "{run:?} {shader} {extra:?}: a fragment entry point"
                );
            }
        }
    }
}

/// Phase S1 + S2: world materials compose and validate cleanly in Naga with `NVF_SKYLIGHTING`
/// (bindings 62-64) under Physical PBR across AO on/off, environment map on/off, and 1P depth.
#[test]
fn world_materials_compose_with_nvf_skylighting() {
    for pairing in [false, true] {
        let mut compiler = if pairing {
            Compiler::with_physical_pbr_and_pairing()
        } else {
            Compiler::with_physical_pbr()
        };
        for (shader, base) in [
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR"][..]),
            ("nvf_assets/nif_material.wesl", &["NVF_PHYSICAL_PBR", "FIRST_PERSON_DEPTH"][..]),
            ("nvforever/terrain.wesl", &["NVF_PHYSICAL_PBR"][..]),
            ("nvforever/grass.wesl", &["NVF_PHYSICAL_PBR"][..]),
            ("nvforever/tree.wesl", &["TREE_LEAVES", "NVF_PHYSICAL_PBR"][..]),
            ("bevy_pbr/render/pbr.wesl", &[][..]),
        ] {
            for ao in [false, true] {
                for env in [false, true] {
                    let mut defs = base.to_vec();
                    defs.push("NVF_SKYLIGHTING");
                    defs.push("DISTANCE_FOG");
                    if ao {
                        defs.push("NVF_AMBIENT_OCCLUSION");
                    }
                    if env {
                        defs.push("ENVIRONMENT_MAP");
                    }
                    let compiled = compiler.compile(shader, &defs);
                    assert!(
                        compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
                        "pairing={pairing} {shader} {defs:?}: missing fragment entry point"
                    );
                }
            }
        }
    }
}
