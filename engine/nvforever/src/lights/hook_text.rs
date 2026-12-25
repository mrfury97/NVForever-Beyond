//! The vendored `pbr_functions.wesl` as one run's hooks leave it, for tests that read its
//! text (#6219): its `NVF_LIGHTS_*` defs resolved for the run's defs
//! ([`super::pbr_functions_defs`]) by `hook_resolve.rs`. The composition itself is the
//! shader cache's (wesl's conditional compilation); `nvf-shader-tests/tests/pbr_hooks.rs`
//! proves it equals what the six text patchers made.

pub(crate) use super::hook_resolve::{resolve, vendored};
use super::{pbr_functions_defs, PbrFunctionsRun};

/// The vendored file with `run`'s hooks resolved.
pub(crate) fn hooked(run: PbrFunctionsRun) -> String {
    resolve(&vendored(), &pbr_functions_defs(run))
}

/// The display-value sum with the gate (no SSS, no RT shadows).
pub(crate) fn display() -> String {
    hooked(PbrFunctionsRun { physical: false, sss: false, rt_hard: false, pairing: false })
}

/// Physical lighting without the pairing or SSS.
pub(crate) fn physical() -> String {
    hooked(PbrFunctionsRun { physical: true, sss: false, rt_hard: false, pairing: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_leaves_no_run_def_and_balanced_braces() {
        for physical in [false, true] {
            for sss in [false, true] {
                for other in [false, true] {
                    let run = PbrFunctionsRun { physical, sss, rt_hard: other && !physical, pairing: other && physical };
                    let text = hooked(run);
                    assert!(!text.contains("@if(NVF_LIGHTS_") && !text.lines().any(|l| l.contains("@if(") && l.contains("NVF_LIGHTS_")), "{run:?} left a run def");
                    assert_eq!(text.matches('{').count(), text.matches('}').count(), "{run:?}");
                }
            }
        }
    }

    /// The player's flashlight's near ramp (#5647) on the display sum's diffuse: its own copy
    /// of the ramp in `nvf_flashlight_near_diffuse`, the constants display_shader.rs's
    /// `flashlight_near_factor` mirrors, on the attenuation of `nvf_point_display` (which
    /// `nvf_spot_display` goes through); not in Physical lighting.
    #[test]
    fn the_display_sum_carries_the_flashlights_near_ramp() {
        let ramp = crate::lights::display_shader::tests::ramp_text();
        let sum = display();
        assert_eq!(sum.matches("fn nvf_flashlight_near_diffuse(").count(), 1);
        assert_eq!(sum.matches("* nvf_flashlight_near_diffuse(light_id, d2);").count(), 1);
        assert_eq!(sum.matches(&ramp).count(), 1, "the sum's own copy of the ramp: {ramp}");
        assert!(!sum.contains("lighting::nvf_flashlight_near("), "the sum composes with an unpatched lighting module");
        // Physical lighting is left as it was: neither the function nor its call (its comment,
        // outside the `@if`, stays in the text).
        let physical = physical();
        assert!(!physical.contains("fn nvf_flashlight_near_diffuse(") && !physical.contains("nvf_flashlight_near_diffuse(light_id"), "Physical lighting is left as it was");
        assert!(!physical.contains("nvf_flashlight_near("), "nor the highlight's ramp");
    }
}
