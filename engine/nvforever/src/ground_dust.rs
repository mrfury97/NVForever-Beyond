//! The ground dust's shared density (#7083 slice 1): `ground_dust.wesl`, the noise, height
//! fall-off, phase, colour and near fade of the ground dust that the froxel grid's local pass
//! draws (medium_air_local.wesl imports it as `nvforever::ground_dust`; the mist shares the
//! fade). A later near pass is to evaluate the same dust with the complementary weight; the two
//! weights sum to 1 [design: docs/design/volumetric-medium.md "Ground dust: the shared
//! density"]. The grid's pass is the module's only user.
//!
//! This file registers the module and mirrors its two weights; the near fade's start is
//! medium_air_local.rs `HAZE_NEAR_FADE` (the uniform's `haze_ambient.w`). The mirror (its three
//! functions and the floor constant) has no caller outside the tests until the near pass, so the
//! dead code lint is off outside them for those items alone. `MediumAirPlugin`
//! (medium_air_grid.rs), which loads the local pass, adds [`GroundDustPlugin`].

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::prelude::*;
use fnv_world::sky::smoothstep;

/// ground_dust.wesl, imported by medium_air_local.wesl as `nvforever::ground_dust`.
const SHADER: Handle<Shader> = uuid_handle!("3087be3c-7f0c-4416-b82d-73635c73f519");
/// The module's asset path, which gives its import path `nvforever::ground_dust`.
pub(crate) const SHADER_PATH: &str = "embedded://nvforever/ground_dust.wesl";

/// The dust is full this many times the near fade's start from the camera [design, #6130].
/// Must match `GROUND_DUST_NEAR_FADE_RATIO` in ground_dust.wesl.
pub(crate) const GROUND_DUST_NEAR_FADE_RATIO: f32 = 3.4;

/// The least fade start the grid's pass uses: it starts the fade at
/// `max(haze_ambient.w, 50.0)`, applied at the call site, not in the module
/// (medium_air_local.wesl:236, where the same floored start also gates the samples) [design].
/// A near pass must apply the same floor before calling the weights.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const GROUND_DUST_NEAR_START_MIN: f32 = 50.0;

/// The distance from the camera at which the grid's dust is full, for a fade starting at
/// `near_start`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn near_fade_end(near_start: f32) -> f32 {
    near_start * GROUND_DUST_NEAR_FADE_RATIO
}

/// CPU mirror of ground_dust.wesl `ground_dust_grid_weight`: the froxel grid's share of the
/// dust and mist `dist` units from the camera, 0 up to `near_start`, 1 from [`near_fade_end`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn grid_weight(dist: f32, near_start: f32) -> f32 {
    smoothstep(near_start, near_fade_end(near_start), dist)
}

/// CPU mirror of ground_dust.wesl `ground_dust_near_weight`: the near pass's share, the grid's
/// complement, so the two sum to exactly 1 at every distance.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn near_weight(dist: f32, near_start: f32) -> f32 {
    1.0 - grid_weight(dist, near_start)
}

/// Registers ground_dust.wesl so the passes that import it find it.
pub struct GroundDustPlugin;

impl Plugin for GroundDustPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "ground_dust.wesl", |s, _| Shader::from_wesl(s, SHADER_PATH));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::medium_air_local::HAZE_NEAR_FADE;

    pub(crate) const MODULE: &str = include_str!("ground_dust.wesl");

    /// The pass's floor, made-up fade starts above it (world units) and the grid's own, with
    /// the distances to try against each: 0, the start, the end, between them and far
    /// beyond.
    fn cases() -> Vec<(f32, Vec<f32>)> {
        [GROUND_DUST_NEAR_START_MIN, 75.0, 100.0, 333.0, 1_000.0, HAZE_NEAR_FADE]
            .into_iter()
            .map(|start| {
                assert!(start >= GROUND_DUST_NEAR_START_MIN, "{start}: below the pass's floor");
                let end = near_fade_end(start);
                let mut d = vec![0.0, 1.0, start * 0.5, start, start + 0.001, end - 0.001, end, end * 2.0, 1.0e6];
                d.extend((0..=200).map(|i| start + (end - start) * i as f32 / 200.0));
                (start, d)
            })
            .collect()
    }

    #[test]
    fn the_two_weights_sum_to_exactly_one() {
        for (start, distances) in cases() {
            for d in distances {
                let (g, n) = (grid_weight(d, start), near_weight(d, start));
                assert!((0.0..=1.0).contains(&g) && (0.0..=1.0).contains(&n), "start {start}, distance {d}: {g} {n}");
                assert_eq!(g + n, 1.0, "start {start}, distance {d}: {g} + {n}");
            }
        }
    }

    #[test]
    fn the_grid_weight_is_zero_to_the_start_and_one_from_the_end() {
        for (start, _) in cases() {
            let end = near_fade_end(start);
            for d in [0.0, start * 0.25, start * 0.999, start] {
                assert_eq!(grid_weight(d, start), 0.0, "start {start}, distance {d}");
                assert_eq!(near_weight(d, start), 1.0, "start {start}, distance {d}");
            }
            for d in [end, end * 1.001, end * 10.0, 1.0e7] {
                assert_eq!(grid_weight(d, start), 1.0, "start {start}, distance {d}");
                assert_eq!(near_weight(d, start), 0.0, "start {start}, distance {d}");
            }
            // Between them the grid's share only grows.
            let mut last = 0.0;
            for i in 1..100 {
                let w = grid_weight(start + (end - start) * i as f32 / 100.0, start);
                assert!(w > last && w < 1.0, "start {start}, step {i}: {w}");
                last = w;
            }
        }
    }

    /// Amount 0 gives no dust: at strength 0 (or below) the densities that feed the module's
    /// `ground_dust_density` are 0, whatever the wind, weather or sun, so the pass draws no
    /// haze. How the dust rises with the wind is medium_air_local.rs
    /// `ground_haze_responds_to_wind_rain_and_sun_elevation`.
    #[test]
    fn amount_zero_gives_no_dust() {
        use crate::medium_air_local::compute_ground_haze_densities as densities;
        for strength in [0.0, -0.4] {
            for (wind, rainy, class, sun) in [(0_u8, false, 1_u8, 30.0_f32), (90, false, 1, 8.0), (200, true, 4, -10.0)] {
                assert_eq!(densities(true, strength, wind, rainy, class, sun), (0.0, 0.0, 1.0), "strength {strength}, wind {wind}");
            }
        }
        // Against a strength above 0 at the same made-up inputs: dust.
        assert!(densities(true, 0.4, 90, false, 1, 8.0).0 > 0.0);
    }

    /// One line of the module's text, trimmed (CRLF and LF checkouts alike).
    fn module_has(line: &str) -> bool {
        MODULE.lines().any(|l| l.trim() == line)
    }

    #[test]
    fn the_module_and_the_mirror_agree() {
        assert!(module_has(&format!("const GROUND_DUST_NEAR_FADE_RATIO: f32 = {GROUND_DUST_NEAR_FADE_RATIO:.1};")));
        assert!(module_has("return smoothstep(near_start, near_start * GROUND_DUST_NEAR_FADE_RATIO, dist);"));
        assert!(module_has("return 1.0 - ground_dust_grid_weight(dist, near_start);"));
        // The weights' parameters in the mirror's order (distance, then the fade's start).
        assert!(module_has("fn ground_dust_grid_weight(dist: f32, near_start: f32) -> f32 {"));
        assert!(module_has("fn ground_dust_near_weight(dist: f32, near_start: f32) -> f32 {"));
        // The pass's floor on the fade start, applied at its call site.
        let floor = format!("let near_start = max(local_lights.haze_ambient.w, {GROUND_DUST_NEAR_START_MIN:.1});");
        assert!(include_str!("medium_air_local.wesl").lines().any(|l| l.trim() == floor), "{floor}");
        // The module is plain: no bindings, imports or conditions, so any pass may import it.
        for word in ["@group", "@binding", "import ", "@if"] {
            assert!(!MODULE.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(word)), "{word}");
        }
    }

    /// The local pass composed as its pipeline composes it: both modules registered under their
    /// `embedded://` paths in Bevy's own shader cache, which resolves the WESL import
    /// `nvforever::ground_dust` (as sun_visibility.rs `receivers_compose_with_the_reader_as_the_pipeline_does`
    /// does for the grid), and Naga validates the result: the entry point, its six bindings and
    /// the module's functions reached through the import.
    #[test]
    fn the_local_pass_composes_with_the_module() {
        use bevy::asset::Assets;
        use bevy::shader::{ShaderCache, ShaderCacheSource};
        use wgpu::naga;
        struct Compiled(naga::Module);
        let mut cache: ShaderCache<Compiled, ()> = ShaderCache::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else { panic!("WESL must compose to WGSL") };
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            Ok(Compiled(module))
        });
        let mut assets = Assets::<Shader>::default();
        let mut local = None;
        // The module under the plugin's own path; the pass under the one its pipeline loads.
        for (path, source) in [(SHADER_PATH, MODULE), ("embedded://nvforever/medium_air_local.wesl", include_str!("medium_air_local.wesl"))] {
            let shader = Shader::from_wesl(source.to_string(), path);
            let id = assets.add(shader.clone()).id();
            cache.set_shader(id, shader);
            if path != SHADER_PATH {
                local = Some(id);
            }
        }
        let compiled = cache.get(1, local.expect("the local pass registered"), &[]).unwrap_or_else(|e| panic!("the local pass: {e}"));
        let m = &compiled.0;
        assert!(m.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Compute && e.name == "air_local"), "the entry point");
        for binding in 0..6 {
            assert!(m.global_variables.iter().any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == binding)), "binding {binding}");
        }
        // The dust's terms are reached through the import, not left out (compared without
        // underscores: the linker's names for imported items may escape them).
        let bare = |s: &str| s.replace('_', "");
        let named = |n: &str| m.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|f| bare(f).contains(&bare(n))));
        for name in ["haze_phase", "haze_wisps", "ground_dust_density", "ground_dust_colour", "ground_dust_grid_weight"] {
            assert!(named(name), "{name}");
        }
    }
}
