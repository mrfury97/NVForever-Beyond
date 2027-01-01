//! Developer aids that stay out of release builds (docs/design/graphics-enhanced.md §3.23; the
//! launcher's `update::test_aids` is the same idea). They exist in tests, in debug builds and in a
//! build with the `dev-aids` feature:
//!
//! ```text
//! cargo build --release -p nvforever --features dev-aids
//! ```
//!
//! An aid's variable is read through [`var`] (or `var_os`), which looks at the environment only when
//! [`ON`]; in a release build it is `None` without a look, so the aid keeps its default. Code only an
//! aid uses (a tune file's follower, `--preview-weather`) is compiled under the same condition,
//! `#[cfg(any(test, debug_assertions, feature = "dev-aids"))]`.
//!
//! The debug switches older than this module are read in every build, as is `NVF_PLAY_TEST_*`
//! (nvf-play's test_aid.rs) but for `NVF_PLAY_TEST_SHOT_DIFF`, which nvf-play compiles in under the
//! same condition (its own `dev-aids` feature, which this crate's turns on).

/// Whether this build has the developer aids.
pub const ON: bool = cfg!(any(test, debug_assertions, feature = "dev-aids"));

/// An aid's variable as text; `None` in a build without the aids.
#[inline]
pub fn var(name: &str) -> Option<String> {
    if ON { std::env::var(name).ok() } else { None }
}

/// A finite tuning value within the aid's range. Invalid inputs keep its default.
pub(crate) fn bounded(name: &str, default: f32, range: std::ops::RangeInclusive<f32>) -> f32 {
    bounded_text(name, var(name).as_deref(), default, range)
}

/// [`bounded`] of the aid's text as given (none: unset), for a caller that reads its variables
/// through a function of its own (the tests give theirs).
pub(crate) fn bounded_text(name: &str, text: Option<&str>, default: f32, range: std::ops::RangeInclusive<f32>) -> f32 {
    let Some(text) = text else { return default };
    if let Some(value) = text.trim().parse::<f32>().ok().filter(|n| range.contains(n)) {
        return value;
    }
    bevy::log::warn!("{name}={text:?} is outside {range:?}; using {default}");
    default
}

/// [design] Shared by room entries, their live rounds and exterior scene solves.
pub(crate) fn rtgi_emission_gain() -> f32 {
    use nvf_rtgi::GatherConfig;
    static GAIN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *GAIN.get_or_init(|| bounded("NVF_PLAY_DEBUG_RTGI_EMISSION_GAIN", GatherConfig::DEFAULT_EMISSION_GAIN, GatherConfig::EMISSION_GAINS))
}

/// An aid's variable as the system gives it (a path); `None` in a build without the aids.
#[inline]
pub fn var_os(name: &str) -> Option<std::ffi::OsString> {
    if ON { std::env::var_os(name) } else { None }
}

#[cfg(test)]
mod tests {
    /// The volumetric medium's and its sources' aids, the bounce light's (the made volume, the
    /// collected room) and the archetype clouds' (`NVF_CLOUD_LAB`, `NVF_PLAY_DEBUG_CLOUD_DAY`,
    /// `NVF_PLAY_DEBUG_CLOUD_HEIGHT`) and the air's (`NVF_PLAY_DEBUG_LOW_AIR`), come through this
    /// module alone.
    #[test]
    fn the_volumetric_aids_read_the_environment_here_only() {
        let read = ["env", "::var"].concat();
        for (name, text) in [
            ("cloud_archetypes.rs", include_str!("cloud_archetypes.rs")),
            ("cloud_ground_carve.rs", include_str!("cloud_ground_carve.rs")),
            ("cloud_height.rs", include_str!("cloud_height.rs")),
            ("medium.rs", include_str!("medium.rs")),
            ("medium_air.rs", include_str!("medium_air.rs")),
            ("medium_air_compose.rs", include_str!("medium_air_compose.rs")),
            ("medium_air_demand.rs", include_str!("medium_air_demand.rs")),
            ("medium_air_grid.rs", include_str!("medium_air_grid.rs")),
            ("medium_air_light.rs", include_str!("medium_air_light.rs")),
            ("physical_aerial/medium.rs", include_str!("physical_aerial/medium.rs")),
            ("rtgi_collect.rs", include_str!("rtgi_collect.rs")),
            ("rtgi_collect/assemble/translucent.rs", include_str!("rtgi_collect/assemble/translucent.rs")),
            ("rtgi_volume.rs", include_str!("rtgi_volume.rs")),
            ("rtgi_volume/budget.rs", include_str!("rtgi_volume/budget.rs")),
            ("rtgi_volume/entry.rs", include_str!("rtgi_volume/entry.rs")),
            ("rtgi_volume/entry/live.rs", include_str!("rtgi_volume/entry/live.rs")),
            ("rtgi_volume/made.rs", include_str!("rtgi_volume/made.rs")),
            ("rtgi_window.rs", include_str!("rtgi_window.rs")),
            ("rtgi_window/driver.rs", include_str!("rtgi_window/driver.rs")),
            ("rtgi_window/render.rs", include_str!("rtgi_window/render.rs")),
            ("rt_settings.rs", include_str!("rt_settings.rs")),
            ("rt_shadows.rs", include_str!("rt_shadows.rs")),
            ("solid_cores.rs", include_str!("solid_cores.rs")),
            ("surface_buffer.rs", include_str!("surface_buffer.rs")),
            ("surface_buffer/reflect.rs", include_str!("surface_buffer/reflect.rs")),
            ("surface_buffer/view.rs", include_str!("surface_buffer/view.rs")),
            ("volumetric_clouds.rs", include_str!("volumetric_clouds.rs")),
            ("volumetric_clouds_light.rs", include_str!("volumetric_clouds_light.rs")),
            ("volumetric_clouds_lightvol.rs", include_str!("volumetric_clouds_lightvol.rs")),
            ("volumetric_clouds_tune.rs", include_str!("volumetric_clouds_tune.rs")),
            ("volumetric_clouds_wisp.rs", include_str!("volumetric_clouds_wisp.rs")),
        ] {
            assert!(!text.contains(&read), "{name}: use crate::dev_aids::var");
        }
        assert!(!include_str!("sky.rs").contains(&[&read, "(\"NVF_PLAY_DEBUG_FAIR_SUN"].concat()));
        assert!(!include_str!("cloud_shadows.rs").contains(&[&read, "(\"NVF_PLAY_DEBUG_CLOUD_SHADOWS_SOURCE"].concat()));
        // The Physical sky's dawn and dusk steps (#8403, `NVF_PLAY_DEBUG_SKY_STEPS`, read once in
        // sky.rs `SkyStepsAid::get`): neither the file that reads it nor the files whose terms it
        // switches look at the environment themselves (cloud_archetypes.rs reads its preview
        // export folder directly, so only the aid's own name is checked there).
        for (name, text) in [
            ("sky.rs", include_str!("sky.rs")),
            ("atmo_luts.rs", include_str!("atmo_luts.rs")),
            ("nvf-atmosphere", include_str!("../../nvf-atmosphere/src/lib.rs")),
            ("physical_aerial.rs", include_str!("physical_aerial.rs")),
        ] {
            assert!(!text.contains(&read), "{name}: use crate::dev_aids::var");
        }
        assert!(!include_str!("cloud_archetypes.rs").contains(&[&read, "(\"NVF_PLAY_DEBUG_SKY_STEPS"].concat()));
        assert!(include_str!("sky.rs").contains("crate::dev_aids::var(SKY_STEPS_AID)"), "the aid comes through this module");
    }
}
