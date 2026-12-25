//! The runtime text patching of `pbr_functions.wesl` as nvforever made it until #6219 (lights.rs
//! `patch_display_sum`), frozen with the vendored file it was made against, so `pbr_hooks.rs`
//! can show that the vendored `@if(NVF_PBR_*)` hooks give the same shader in every variant.
//! The patchers are copies of nvforever's at the commit before the hooks were vendored; nothing
//! here is used by the game. `display_shader.rs` is main's as it was when the branch last took
//! main in (after #5647, the flashlight's near ramp, 27b6ccf80), its unit tests left out: what
//! the patchers would make today, so a change main made to a retired patch must reach the hooks.

#![allow(dead_code)]

#[path = "display_shader.rs"]
mod display_shader;
#[path = "reflection_gate.rs"]
mod reflection_gate;
#[path = "rt_shadows_hook.rs"]
mod rt_shadows_hook;
#[path = "rtgi_volume_hook.rs"]
mod rtgi_volume_hook;
#[path = "ssao_lighting_hook.rs"]
mod ssao_lighting_hook;
#[path = "sss_hook.rs"]
mod sss_hook;
#[path = "sun_visibility_hook.rs"]
mod sun_visibility_hook;

/// `pbr_functions.wesl` as it was vendored before #6219.
pub const BASE: &str = include_str!("pbr_functions.wesl");

/// One run's choices that decided which patches went in (lights.rs `patch_display_sum`).
#[derive(Clone, Copy, Debug)]
pub struct Run {
    /// Physical lighting (`nvf_assets::authored::physical_pbr`), else the display-value sum.
    pub physical: bool,
    /// `nvf_assets::authored::sss_enabled`.
    pub sss: bool,
    /// The RT lamp shadows' hard arm (`rt_shadows::arm() == Arm::Hard`; display-value only).
    pub rt_hard: bool,
    /// Physical lighting with the reflection cube (`reflection_cube::enabled`): the pairing.
    pub pairing: bool,
}

/// The text `patch_display_sum` stored for `run`, every stage's anchors found (each stage's
/// failure left its edits out; the vendored hooks cannot fail).
pub fn patched(run: Run) -> String {
    let source = display_shader::unix_lines(BASE);
    let mut text = if run.physical {
        display_shader::physical_patched(&source).expect("physical patch")
    } else {
        display_shader::display_patched(&source).expect("display patch")
    };
    text = sun_visibility_hook::hook_patched(&text).expect("sun visibility hook");
    text = if run.physical {
        ssao_lighting_hook::physical_hook_patched(&text)
    } else {
        ssao_lighting_hook::hook_patched(&text)
    }
    .expect("ambient occlusion hook");
    if run.sss {
        text = sss_hook::hook_patched(&text, run.physical).expect("subsurface scattering hook");
    }
    text = if run.physical {
        rtgi_volume_hook::physical_hook_patched(&text)
    } else {
        rtgi_volume_hook::hook_patched(&text)
    }
    .expect("RTGI volume hook");
    if run.rt_hard && !run.physical {
        text = rt_shadows_hook::hook_patched(&text).expect("RT lamp shadows hook");
    }
    if run.physical {
        if run.pairing {
            text = reflection_gate::physical_pair_patched(&text).expect("reflection pairing");
        }
    } else {
        text = reflection_gate::gate_patched(&text).expect("reflection gate");
    }
    text
}
