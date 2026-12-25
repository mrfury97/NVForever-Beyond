//! Opt-in subsurface scattering prototype (`NVF_SSS=1`):
//! - Pre-integrated skin shading (`NVF_SKIN_SSS`) for actor faces, bodies, hands, and
//!   first-person arms using an analytic 2-lobe sphere-damped Gaussian-ReLU fit to the
//!   Penner & Borshukov (2011) / d'Eon & Irving (2007) 6-Gaussian skin diffusion integral.
//! - Foliage backlit translucency (`NVF_FOLIAGE_SSS`) for grass, SpeedTree leaf cards and
//!   billboards, and placed NIF plants.

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::prelude::*;
use bevy::shader::Shader;

pub mod screen;

/// `sss.wesl`, imported by `pbr_functions` as `nvforever::sss` when `NVF_SSS=1`.
const SHADER: Handle<Shader> = uuid_handle!("c4a7b29e-6d18-4f3a-9e85-1b37d6f2a904");

pub struct SssPlugin;

impl Plugin for SssPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "sss.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/sss.wesl"));
        // The screen-space skin scattering (sss/screen.rs), loaded as
        // `embedded://nvforever/sss_screen.wesl`.
        if nvf_assets::authored::screen_sss_enabled() {
            bevy::asset::embedded_asset!(app, "sss_screen.wesl");
        }
        app.add_plugins(screen::ScreenSssPlugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::unix_lines;
    use crate::sun_visibility::tests::{balanced, block_after, code, code_lines, resolve_known};

    /// d'Eon & Irving (2007) / Penner (2011) 6-Gaussian human skin diffusion profile
    /// (`variance` in mm^2, RGB weights).
    const GAUSSIANS: [(f32, [f32; 3]); 6] = [
        (0.0064, [0.233, 0.455, 0.649]),
        (0.0484, [0.100, 0.336, 0.344]),
        (0.1870, [0.118, 0.198, 0.000]),
        (0.5670, [0.113, 0.007, 0.007]),
        (1.9900, [0.358, 0.004, 0.000]),
        (7.4100, [0.078, 0.000, 0.000]),
    ];

    fn exact_penner_ring(ndotl: f32, inv_r_mm: f32) -> [f32; 3] {
        let theta = ndotl.clamp(-1.0, 1.0).acos();
        let r = 1.0 / inv_r_mm.max(1e-4);
        let n = 720;
        let dx = std::f32::consts::TAU / n as f32;
        let mut num = [0.0f32; 3];
        let mut den = [0.0f32; 3];
        for i in 0..n {
            let x = -std::f32::consts::PI + (i as f32 + 0.5) * dx;
            let d = 2.0 * r * (x.abs() * 0.5).sin();
            let d2 = d * d;
            let c = (theta + x).cos().max(0.0);
            for (v, w) in GAUSSIANS {
                let g1d = (-d2 / (2.0 * v)).exp() / (std::f32::consts::TAU * v).sqrt();
                for ch in 0..3 {
                    num[ch] += c * w[ch] * g1d;
                    den[ch] += w[ch] * g1d;
                }
            }
        }
        [0, 1, 2].map(|ch| num[ch] / den[ch].max(1e-12))
    }

    fn cpu_skin_lobe(u: f32, sigma: f32) -> f32 {
        let s = sigma.max(1e-4);
        let z = (u / s).clamp(-20.0, 20.0);
        let phi_cdf = 1.0 / (1.0 + (-1.702 * z).exp());
        let phi_pdf = 0.398_942_3 * (-0.5 * z * z).exp();
        ((u * phi_cdf + s * phi_pdf) * (-0.5 * s * s).exp()).max(0.0)
    }

    /// The two-lobe fit with red's second lobe `(w2_r, s2_r)`: the forearm fit to the d'Eon &
    /// Irving profile is (0.549, 1.55); the shader's facial red is [`FACE_RED`].
    fn cpu_preintegrated_skin_with(ndotl: f32, curvature_mm: f32, (w2_r, s2_r): (f32, f32)) -> [f32; 3] {
        let k = curvature_mm.clamp(0.0, 0.45);
        let w1 = [1.0 - w2_r, 0.791, 0.649];
        let w2 = [w2_r, 0.209, 0.351];
        let s1 = [0.20 * k, 0.14 * k, 0.08 * k];
        let s2 = [s2_r * k, 0.50 * k, 0.24 * k];
        [0, 1, 2].map(|ch| (w1[ch] * cpu_skin_lobe(ndotl, s1[ch]) + w2[ch] * cpu_skin_lobe(ndotl, s2[ch])).clamp(0.0, 1.0))
    }

    const FOREARM_RED: (f32, f32) = (0.549, 1.55);
    const FACE_RED: (f32, f32) = (0.64, 1.95);

    fn cpu_preintegrated_skin(ndotl: f32, curvature_mm: f32) -> [f32; 3] {
        cpu_preintegrated_skin_with(ndotl, curvature_mm, FACE_RED)
    }

    #[test]
    fn analytic_preintegrated_skin_matches_penner_diffusion_integral() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        for snippet in [
            "fn nvf_preintegrated_skin(",
            "let w1 = vec3(0.36, 0.791, 0.649);",
            "let w2 = vec3(0.64, 0.209, 0.351);",
            "let s1 = vec3(0.20, 0.14, 0.08) * k;",
            "let s2 = vec3(1.95, 0.50, 0.24) * k;",
        ] {
            assert!(wesl.contains(snippet), "sss.wesl contains {snippet}");
        }
        // Flat surface (curvature 0) matches Lambertian N.L.
        for ndotl in [-0.3f32, 0.0, 0.25, 0.7, 1.0] {
            let flat = cpu_preintegrated_skin(ndotl, 0.0);
            let want = ndotl.max(0.0);
            for ch in 0..3 {
                assert!((flat[ch] - want).abs() < 1e-3, "flat ndotl={ndotl}: {flat:?}");
            }
        }
        // Across curved surfaces (0.02..0.35 mm^-1) the forearm fit matches the exact
        // 6-Gaussian Penner integral within 0.015, and the shader's green and blue are that
        // fit's. Its facial red reaches farther: at least the forearm's from the terminator
        // into the dark side, still under 1. Warm R > G > B at the terminator.
        for inv_r in [0.02f32, 0.08, 0.20, 0.35] {
            let term = cpu_preintegrated_skin(0.0, inv_r);
            assert!(term[0] > term[1] && term[1] > term[2], "R > G > B at terminator for k={inv_r}: {term:?}");
            for ndotl in [-0.4f32, -0.2, -0.1, 0.0, 0.15, 0.4, 0.8, 1.0] {
                let exact = exact_penner_ring(ndotl, inv_r);
                let forearm = cpu_preintegrated_skin_with(ndotl, inv_r, FOREARM_RED);
                let err = [0, 1, 2].map(|ch| (exact[ch] - forearm[ch]).abs()).into_iter().fold(0.0f32, f32::max);
                assert!(err < 0.015, "k={inv_r} ndotl={ndotl}: err={err} exact={exact:?} approx={forearm:?}");
                let face = cpu_preintegrated_skin(ndotl, inv_r);
                assert_eq!(face[1..], forearm[1..], "green and blue are the forearm fit's");
                if ndotl <= 0.0 {
                    assert!(face[0] + 1e-6 >= forearm[0], "facial red reaches at least as far at {ndotl}: {face:?} {forearm:?}");
                }
                assert!(face[0] <= 1.0);
            }
        }
    }

    fn cpu_soft_start(u: f32, sigma: f32) -> f32 {
        let s = sigma.max(1e-4);
        let z = (u / s).clamp(-20.0, 20.0);
        let phi_cdf = 1.0 / (1.0 + (-1.702 * z).exp());
        let phi_pdf = 0.398_942_3 * (-0.5 * z * z).exp();
        (u * phi_cdf + s * phi_pdf).max(0.0)
    }

    /// sss.wesl `nvf_skin_shadow` at width share `share` (`NVF_SKIN_SPLIT_SHARE`).
    fn cpu_skin_penumbra_at(shadow: f32, share: f32) -> [f32; 3] {
        let sigma = [0.34f32 * share, 0.11 * share, 0.05 * share];
        let ramp = |x: f32, s: f32| cpu_soft_start(x, s) - cpu_soft_start(x - 1.0, s);
        let x = (shadow.clamp(0.0, 1.0) - 0.5) * 2.0 + 0.5;
        let blurred = [0, 1, 2].map(|ch| {
            let (g0, g1) = (ramp(-0.5, sigma[ch]), ramp(1.5, sigma[ch]));
            ((ramp(x, sigma[ch]) - g0) / (g1 - g0).max(1e-4)).clamp(0.0, 1.0)
        });
        let r = blurred[0].max(blurred[2]);
        let g = blurred[1].max(blurred[2]).min(r);
        [r, g, blurred[2]]
    }

    /// The shadow as sharpened, unblurred: what blue (the narrowest) nearly is.
    fn cpu_sharpened(shadow: f32) -> f32 {
        ((shadow.clamp(0.0, 1.0) - 0.5) * 2.0 + 0.5).clamp(0.0, 1.0)
    }

    fn cpu_skin_penumbra(shadow: f32) -> [f32; 3] {
        cpu_skin_penumbra_at(shadow, 1.0)
    }

    #[test]
    fn skin_penumbra_keeps_its_ends_runs_warm_into_the_shadow_and_never_cools_the_lit_side() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        for snippet in [
            "const NVF_SKIN_PENUMBRA_SIGMA: vec3<f32> = vec3(0.34, 0.11, 0.05);",
            "@if(NVF_SKIN_SPLIT) const NVF_SKIN_SPLIT_SHARE: f32 = 0.40;",
            "@if(SHADE_LIGHT) fn nvf_skin_shadow(shadow: f32, curvature_mm: f32) -> vec3<f32> {",
            "@if(!SHADE_LIGHT) fn nvf_skin_shadow(shadow: f32, curvature_mm: f32) -> vec3<f32> {",
            "let x = (saturate(shadow) - 0.5) * 2.0 + 0.5;",
            "let r = max(blurred.r, blurred.b);",
            "let gr = min(max(blurred.g, blurred.b), r);",
        ] {
            assert!(wesl.contains(snippet), "sss.wesl contains {snippet}");
        }
        // Fully shadowed and fully lit skin are untouched.
        for ch in 0..3 {
            assert!(cpu_skin_penumbra(0.0)[ch].abs() < 1e-5);
            assert!((cpu_skin_penumbra(1.0)[ch] - 1.0).abs() < 1e-5);
        }
        // Monotone in the shadow, per channel.
        let mut last = [0.0f32; 3];
        for i in 0..=100 {
            let v = cpu_skin_penumbra(i as f32 / 100.0);
            for ch in 0..3 {
                assert!(v[ch] + 1e-5 >= last[ch], "monotone ch={ch} at {i}");
            }
            last = v;
        }
        // The dark side of the edge runs warm: red over green, green at least blue (deep in
        // it only red reaches, the narrower green and blue both 0). Toward the edge's middle
        // the channels meet (all 0.5 there), so only the dark side is checked.
        for s in [0.10f32, 0.20, 0.30] {
            let v = cpu_skin_penumbra(s);
            assert!(v[0] > v[1] && v[1] >= v[2], "warm at shadow {s}: {v:?}");
        }
        assert!(cpu_skin_penumbra(0.25)[0] > 0.05, "red reaches into the shadow: {:?}", cpu_skin_penumbra(0.25));
        // Warm everywhere (R >= G >= B), and on the lit side no channel below blue (the old
        // symmetric blur took red there, an olive band); blue near the sharpened shadow; at
        // the split's narrower share too.
        for share in [1.0f32, 0.40] {
            for i in 0..=100 {
                let s = i as f32 / 100.0;
                let v = cpu_skin_penumbra_at(s, share);
                assert!(v[0] + 1e-6 >= v[1] && v[1] + 1e-6 >= v[2], "R >= G >= B at {s} share {share}: {v:?}");
                assert!((v[2] - cpu_sharpened(s)).abs() < 0.03, "blue is the sharpened shadow at {s}: {v:?}");
                if s > 0.5 {
                    assert!(v[0] - v[2] < 1e-6 && v[1] - v[2] < 1e-6, "neutral on the lit side at {s}: {v:?}");
                }
            }
            let v = cpu_skin_penumbra_at(0.0, share);
            assert!(v.iter().all(|c| c.abs() < 1e-5), "full shadow stays dark at share {share}: {v:?}");
        }
    }

    /// sss.wesl `nvf_skin_shadow_physical` at width share `share`.
    fn cpu_skin_shadow_physical_at(shadow: f32, share: f32) -> [f32; 3] {
        let s = shadow.clamp(0.0, 1.0);
        let pen = cpu_skin_penumbra_at(s, share);
        let t = (s / 0.25).clamp(0.0, 1.0);
        let fade = t * t * (3.0 - 2.0 * t);
        [0, 1, 2].map(|ch| s + (pen[ch] - pen[2]) * fade)
    }

    fn luminance(c: [f32; 3]) -> f32 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    /// #6466: under Physical lighting the skin's penumbra term was the only shadow the sun's
    /// diffuse light took, and it sharpens the filtered shadow by 2: in the filter ramp's dark
    /// quarter green and blue were 0 and only red's bleed was left, so the dark half of a
    /// Gaussian-filtered shadow on skin (most of a hat brim's or an arm's shadow) drew a dark
    /// maroon where the plain shadow is a dim neutral. Physical lighting now takes the plain
    /// shadow with only the term's warmth over its blue, faded out below the sharpened ramp's
    /// start: neutral inside, warm only at the edge, never darker than the plain shadow. The
    /// display-value path keeps the term as it was.
    #[test]
    fn physical_skin_shadow_is_neutral_inside_and_warm_only_at_its_edge() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        for snippet in [
            "fn nvf_skin_shadow_physical(shadow: f32, curvature_mm: f32) -> vec3<f32> {",
            "let pen = nvf_skin_shadow(s, curvature_mm);",
            "return vec3(s) + (pen - vec3(pen.b)) * smoothstep(0.0, 0.25, s);",
            "let shadow_phys = nvf_skin_shadow_physical(s, curvature_mm);",
            "let diffuse = (skin_brdf_pi * (preint * shadow_phys) + diffuse_color * back_scatter) * t_oil * light_rad;",
            // The display-value path and the path without the physical BRDF keep the term.
            "let skin_scatter = preint * shadow_rgb + back_scatter;",
        ] {
            assert!(wesl.contains(snippet), "sss.wesl contains {snippet}");
        }
        assert!(!wesl.contains("skin_brdf_pi * (preint * shadow_rgb)"), "the physical BRDF no longer takes the sharpened penumbra");

        for share in [1.0f32, 0.40] {
            // The ends hold.
            for ch in 0..3 {
                assert!(cpu_skin_shadow_physical_at(0.0, share)[ch].abs() < 1e-6, "full shadow dark at share {share}");
                assert!((cpu_skin_shadow_physical_at(1.0, share)[ch] - 1.0).abs() < 1e-5, "full light at share {share}");
            }
            let mut last = [0.0f32; 3];
            for i in 0..=200 {
                let s = i as f32 / 200.0;
                let v = cpu_skin_shadow_physical_at(s, share);
                let old = cpu_skin_penumbra_at(s, share);
                // Blue is the plain shadow; warm only (R >= G >= B); monotone per channel.
                assert!((v[2] - s).abs() < 1e-6, "blue is the plain shadow at {s} share {share}: {v:?}");
                assert!(v[0] + 1e-6 >= v[1] && v[1] + 1e-6 >= v[2], "R >= G >= B at {s} share {share}: {v:?}");
                for ch in 0..3 {
                    assert!(v[ch] + 1e-5 >= last[ch], "monotone ch={ch} at {s} share {share}");
                }
                last = v;
                // Inside the shadow no redder than the plain shadow but for a trace (the
                // issue's rule): red at most 11% over it with the pre-integration alone,
                // none to speak of under the screen-space scattering's narrower share.
                if s <= 0.10 {
                    assert!(v[0] <= 1.11 * s + 1e-6, "neutral inside at {s} share {share}: {v:?}");
                    if share < 1.0 {
                        assert!(v[0] - s < 1e-3, "neutral inside under the split at {s}: {v:?}");
                    }
                }
                // The lit half is the plain shadow.
                if s >= 0.5 {
                    assert!((v[0] - s).abs() < 2e-3 && (v[1] - s).abs() < 2e-3, "plain on the lit side at {s} share {share}: {v:?}");
                }
                // The dark half never darker than the sharpened term drew it, and where that
                // ran red (green above 0) never redder.
                if s <= 0.5 {
                    assert!(luminance(v) + 1e-6 >= luminance(old), "no darker than before at {s} share {share}: {v:?} {old:?}");
                }
                if (0.05..=0.30).contains(&s) && old[1] > 0.0 {
                    assert!(v[0] / v[1] <= old[0] / old[1] + 1e-6, "no redder than before at {s} share {share}: {v:?} {old:?}");
                }
            }
            // The warm edge is kept on the dark side of the edge.
            let edge = cpu_skin_shadow_physical_at(0.25, share);
            assert!(edge[0] - edge[1] > 0.025, "warm at the edge at share {share}: {edge:?}");
        }
        // The old term drew the dark quarter red alone (the bug's colour): kept as the
        // display-value path's, and checked here so the test shows what changed.
        let old = cpu_skin_penumbra_at(0.15, 1.0);
        assert!(old[0] > 0.04 && old[1] < 1e-3, "the sharpened term's dark quarter is red alone: {old:?}");
        let new = cpu_skin_shadow_physical_at(0.15, 1.0);
        assert!(luminance(new) > 5.0 * luminance(old), "Physical lighting's is not: {new:?}");
    }

    fn cpu_skin_transmittance(d_mm: f32) -> [f32; 3] {
        let s2 = d_mm * d_mm;
        let mut out = [0.0f32; 3];
        for (v, w) in GAUSSIANS {
            let g = (-s2 / (2.0 * v)).exp();
            for ch in 0..3 {
                out[ch] += w[ch] * g;
            }
        }
        out
    }

    /// Fujii's Oren-Nayar single scattering times PI over the albedo, as display_shader.rs
    /// `nvf_diffuse_brdf_with_eon` computes it from its clamped cosines.
    fn cpu_fujii_shape(r: f32, ndotv: f32, ndotl: f32, vdotl: f32) -> f32 {
        let (nv, nl) = (ndotv.max(1e-4), ndotl.max(1e-4));
        let s = vdotl - nl * nv;
        let t = if s > 0.0 { 1.0 / nl.max(nv) } else { 1.0 };
        (1.0 + r * s * t) / (1.0 + 0.287_793_4 * r)
    }

    /// Under Physical lighting skin and hair weight each light by a cosine of their own (the
    /// pre-integration, the wrap), which stays above 0 past the terminator. The BRDF given
    /// N·L held at 1e-4 there blew up on a silhouette (N·V near 0) turned from the light: a
    /// red edge on faces and shoulders (the pre-integration's red reaches farthest). Now the
    /// BRDF is taken at the weight (`nvf_sss_weighted_cos`) and the light that is not direct
    /// leaves diffusely (`nvf_sss_scattered`): past the terminator the edge gets no more than
    /// a Lambertian surface would from the weight, and on the lit side, where the weight is
    /// at or under N·L, the BRDF is as before.
    #[test]
    fn skin_and_hair_take_the_physical_brdf_at_their_own_cosine() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        assert!(wesl.contains("fn nvf_sss_weighted_cos(") && wesl.contains("fn nvf_sss_scattered("));
        assert!(wesl.contains("let skin_weight = max(preint.r, max(preint.g, preint.b));"));
        assert!(wesl.contains("nvf_sss_weighted_cos(dot(N, L), skin_weight),"), "skin at the pre-integration's cosine");
        assert!(wesl.contains(") * PI, diffuse_color, dot(N, L), skin_weight);"), "skin's scattered light diffuse");
        assert!(wesl.contains("let hair_weight = mix(wrapped, 0.5 * (ndl + 1.0), 0.33);"));
        assert!(wesl.contains("nvf_sss_weighted_cos(ndl, hair_weight),"), "hair at its weight's cosine");
        assert!(wesl.contains("), albedo * (1.0 / PI), ndl, hair_weight);"), "hair's wrapped light diffuse");
        assert!(!wesl.contains("max(dot(N, L), 0.0001),\n            saturate(dot(N, h_skin))"), "no N·L at 1e-4 for skin");
        assert!(!wesl.contains("max(ndl, 0.0001),\n        saturate(dot(N, h_hair))"), "no N·L at 1e-4 for hair");

        let weighted = |ndotl: f32, weight: f32| ndotl.max(weight).max(1e-4);
        // `nvf_sss_scattered` on the shape (Lambert's is 1).
        let scattered = |shape: f32, ndotl: f32, weight: f32| 1.0 + (shape - 1.0) * (ndotl / weight.max(1e-4)).clamp(0.0, 1.0);
        for r in [0.45, 0.52, 0.66, 1.0] {
            // A silhouette turned from the light, the light near the view's side: the weight
            // still 0.1 past the terminator.
            let (ndotv, ndotl, vdotl, weight) = (0.002, -0.05, 0.95, 0.1);
            let old = cpu_fujii_shape(r, ndotv, ndotl, vdotl) * weight;
            let new = scattered(cpu_fujii_shape(r, ndotv, weighted(ndotl, weight), vdotl), ndotl, weight) * weight;
            assert!(old > 10.0, "r {r}: the old light at the edge {old}");
            assert!((new - weight).abs() < 1e-6, "r {r}: diffuse at the edge {new}");
            // The lit side: the weight at or under N·L, the BRDF as before.
            for (ndotv, ndotl, vdotl) in [(0.8, 0.6, 0.3), (0.3, 0.5, 0.7), (0.05, 0.9, 0.2)] {
                let w = ndotl * 0.95;
                let shape = cpu_fujii_shape(r, ndotv, ndotl, vdotl);
                assert_eq!(scattered(cpu_fujii_shape(r, ndotv, weighted(ndotl, w), vdotl), ndotl, w), shape);
            }
        }
    }

    #[test]
    fn skin_transmittance_profile_is_monotone_spectrally_ordered_and_rejects_thick_occluders() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        for sym in [
            "fn nvf_skin_sebum_specular(",
            "fn nvf_dir_skin_thickness_mm(",
            "fn nvf_skin_transmittance_profile(",
            "fn nvf_foliage_direct(",
        ] {
            assert!(wesl.contains(sym), "sss.wesl defines {sym}");
        }
        let t1 = cpu_skin_transmittance(1.5);
        let t3 = cpu_skin_transmittance(3.0);
        let t15 = cpu_skin_transmittance(15.0);
        assert!(t1[0] > t1[1] && t1[1] > t1[2], "red > green > blue at 1.5 mm: {t1:?}");
        for ch in 0..3 {
            assert!(t1[ch] >= t3[ch] && t3[ch] >= t15[ch], "monotone falloff ch={ch}");
        }
        assert!(t1[0] > 0.20, "thin ear rim transmits warm red: {t1:?}");
        assert!(t15[0] < 1e-4, "thick torso/wall shadow rejects glow: {t15:?}");
    }

    #[test]
    fn sss_hook_resolves_for_both_lighting_modes_and_is_identity_without_defs() {
        use crate::lights::{hook_text, PbrFunctionsRun};
        for physical in [false, true] {
            // The vendored pbr_functions.wesl in the run without the scattering's hook and
            // with it (`NVF_LIGHTS_SSS`, #6219).
            let ao = hook_text::hooked(PbrFunctionsRun { physical, sss: false, rt_hard: false, pairing: false });
            let hooked = hook_text::hooked(PbrFunctionsRun { physical, sss: true, rt_hard: false, pairing: false });
            assert!(balanced(&hooked), "physical={physical}: balanced brackets");

            for env_map in [false, true] {
                for ao_on in [false, true] {
                    for sun_on in [false, true] {
                        let resolve = |src: &str, defs: &[(&str, bool)]| {
                            let inner = resolve_known(src, defs);
                            resolve_known(&inner, &[("ENVIRONMENT_MAP", env_map)])
                        };
                        // Identity when neither SSS def is enabled.
                        let off = resolve(
                            &hooked,
                            &[
                                ("NVF_SKIN_SSS", false),
                                ("NVF_FOLIAGE_SSS", false),
                                ("NVF_HAIR", false),
                                ("NVF_OUTFIT", false),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        // The ambient occlusion's hook names the SSS defs too (skin's own
                        // occlusion and contact shadow), so the reference resolves them off.
                        let want = resolve(
                            &ao,
                            &[
                                ("NVF_SKIN_SSS", false),
                                ("NVF_FOLIAGE_SSS", false),
                                ("NVF_HAIR", false),
                                ("NVF_OUTFIT", false),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        assert_eq!(code_lines(&off), code_lines(&want), "physical={physical} env={env_map} ao={ao_on} sun={sun_on}: identity when SSS defs are off");
                        assert!(!code(&off).contains("nvf_sss_"), "no SSS calls when off");

                        // Skin enabled alone.
                        let skin = resolve(
                            &hooked,
                            &[
                                ("NVF_SKIN_SSS", true),
                                ("NVF_FOLIAGE_SSS", false),
                                ("NVF_HAIR", false),
                                ("NVF_OUTFIT", false),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        assert!(balanced(&skin), "skin physical={physical} env={env_map} ao={ao_on} sun={sun_on}");
                        let lighting = block_after(&skin, "fn nvf_apply_pbr_lighting(");
                        assert!(lighting.contains("nvf_sss_point_skin("));
                        assert!(lighting.contains("nvf_sss_spot_skin("));
                        assert!(lighting.contains("nvf_sss_directional_skin("));
                        let want_fade = "select(vec3(1.0), mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id), (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)), nvf_display)";
                        for ao_var in ["pt", "sp"] {
                            let expected = if ao_on {
                                format!("let nvf_skin_{ao_var}_ao = {want_fade};")
                            } else {
                                format!("let nvf_skin_{ao_var}_ao = vec3(1.0);")
                            };
                            assert!(lighting.contains(&expected), "skin physical={physical} ao={ao_on}: {expected}");
                        }
                        let has_shadow_line = lighting
                            .lines()
                            .find(|l| l.contains("let nvf_skin_has_shadow ="))
                            .expect("nvf_skin_has_shadow binding");
                        assert!(
                            !has_shadow_line.contains("NVF_MESH_FLAGS_NO_DIRECTIONAL_SHADOWS_BIT"),
                            "nvf_skin_has_shadow must not branch differently between lit and shadowed passes: {has_shadow_line}"
                        );
                        assert!(!code(&skin).contains("nvf_sss_point_foliage("));
                        if physical {
                            let zero_at = lighting.find("lighting_input.diffuse_color = vec3(0.0);").expect("physical skin zeros direct diffuse");
                            let restore_at = lighting.find("lighting_input.diffuse_color = diffuse_color;").expect("physical skin restores IBL diffuse");
                            let indirect_at = lighting.find("var indirect_light = vec3(0.0f);").expect("indirect_light decl");
                            assert!(zero_at < restore_at && restore_at < indirect_at);
                        }

                        // Foliage enabled alone.
                        let foliage = resolve(
                            &hooked,
                            &[
                                ("NVF_SKIN_SSS", false),
                                ("NVF_FOLIAGE_SSS", true),
                                ("NVF_HAIR", false),
                                ("NVF_OUTFIT", false),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        assert!(balanced(&foliage), "foliage physical={physical} env={env_map} ao={ao_on} sun={sun_on}");
                        let lighting = block_after(&foliage, "fn nvf_apply_pbr_lighting(");
                        assert!(lighting.contains("nvf_sss_point_foliage("));
                        assert!(lighting.contains("nvf_sss_spot_foliage("));
                        assert!(lighting.contains("nvf_sss_directional_foliage("));
                        for ao_var in ["pt", "sp"] {
                            let expected = if ao_on {
                                format!("let nvf_foliage_{ao_var}_ao = {want_fade};")
                            } else {
                                format!("let nvf_foliage_{ao_var}_ao = vec3(1.0);")
                            };
                            assert!(lighting.contains(&expected), "foliage physical={physical} ao={ao_on}: {expected}");
                        }
                        let fol_shadow_line = lighting
                            .lines()
                            .find(|l| l.contains("let nvf_fol_has_shadow ="))
                            .expect("nvf_fol_has_shadow binding");
                        assert!(
                            !fol_shadow_line.contains("NVF_MESH_FLAGS_NO_DIRECTIONAL_SHADOWS_BIT"),
                            "nvf_fol_has_shadow must not reference removed NVF_MESH_FLAGS_NO_DIRECTIONAL_SHADOWS_BIT: {fol_shadow_line}"
                        );
                        assert!(!code(&foliage).contains("nvf_sss_point_skin("));
                        if physical {
                            let front_at = lighting.find("lighting_input.diffuse_color = diffuse_color * 0.78;").expect("physical foliage scales direct diffuse");
                            let restore_at = lighting.find("lighting_input.diffuse_color = diffuse_color;").expect("physical foliage restores IBL diffuse");
                            let indirect_at = lighting.find("var indirect_light = vec3(0.0f);").expect("indirect_light decl");
                            assert!(front_at < restore_at && restore_at < indirect_at);
                        }

                        // Hair enabled alone: the strand BSDF under physical PBR only.
                        let hair = resolve(
                            &hooked,
                            &[
                                ("NVF_SKIN_SSS", false),
                                ("NVF_FOLIAGE_SSS", false),
                                ("NVF_HAIR", true),
                                ("NVF_OUTFIT", false),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        assert!(balanced(&hair), "hair physical={physical} env={env_map} ao={ao_on} sun={sun_on}");
                        let lighting = block_after(&hair, "fn nvf_apply_pbr_lighting(");
                        assert!(!code(&hair).contains("nvf_sss_point_skin(") && !code(&hair).contains("nvf_sss_point_foliage("));
                        if physical {
                            for f in ["nvf_sss_point_hair(", "nvf_sss_spot_hair(", "nvf_sss_directional_hair("] {
                                assert!(lighting.contains(f), "{f}");
                            }
                            for ao_var in ["pt", "sp"] {
                                let expected = if ao_on {
                                    format!("let nvf_hair_{ao_var}_ao = {want_fade};")
                                } else {
                                    format!("let nvf_hair_{ao_var}_ao = vec3(1.0);")
                                };
                                assert!(lighting.contains(&expected), "hair ao={ao_on}: {expected}");
                            }
                            let zero_at = lighting.find("lighting_input.diffuse_color = vec3(0.0);").expect("hair zeros direct diffuse");
                            let f0_zero_at = lighting.find("lighting_input.F0_dielectric = vec3(0.0);").expect("hair zeros direct F0");
                            let point_at = lighting.find("nvf_sss_point_hair(").unwrap();
                            let restore_at = lighting.find("lighting_input.F0_dielectric = calculate_F0_dielectric(reflectance);\n    var indirect_light").expect("hair restores F0 for the sky's light");
                            assert!(zero_at < point_at && f0_zero_at < point_at && point_at < restore_at);
                        } else {
                            assert!(!lighting.contains("nvf_sss_point_hair("), "no strand BSDF in display lighting");
                        }

                        // Outfit enabled alone: Charlie cloth sheen under physical PBR only.
                        let outfit = resolve(
                            &hooked,
                            &[
                                ("NVF_SKIN_SSS", false),
                                ("NVF_FOLIAGE_SSS", false),
                                ("NVF_HAIR", false),
                                ("NVF_OUTFIT", true),
                                ("NVF_AMBIENT_OCCLUSION", ao_on),
                                ("NVF_SUN_VISIBILITY", sun_on),
                            ],
                        );
                        assert!(balanced(&outfit), "outfit physical={physical} env={env_map} ao={ao_on} sun={sun_on}");
                        let lighting = block_after(&outfit, "fn nvf_apply_pbr_lighting(");
                        if physical {
                            for f in ["nvf_sss_point_outfit(", "nvf_sss_spot_outfit(", "nvf_sss_directional_outfit("] {
                                assert!(lighting.contains(f), "{f}");
                            }
                            for ao_var in ["pt", "sp"] {
                                let expected = if ao_on {
                                    format!("let nvf_outfit_{ao_var}_ao = {want_fade};")
                                } else {
                                    format!("let nvf_outfit_{ao_var}_ao = vec3(1.0);")
                                };
                                assert!(lighting.contains(&expected), "outfit ao={ao_on}: {expected}");
                            }
                        } else {
                            assert!(!lighting.contains("nvf_sss_point_outfit("), "no outfit sheen in display lighting");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn skin_eval_is_linear_in_shadow_and_stable_under_shade_light_amplification() {
        let wesl = unix_lines(include_str!("sss.wesl"));
        for snippet in [
            "return vec3(saturate(shadow));",
            "if delta_z <= 1e-5 {",
            "if d_world < 0.20 {",
            "let eff_mm = select(d_est, max(thickness_mm, d_est), thickness_mm >= 0.0);",
            "let rim_grazing = pow(1.0 - saturate(dot(N, V)), 2.0);",
            "@if(SHADE_LIGHT) let back_shadow = s;",
            "let back_scatter = nvf_skin_transmittance_profile(eff_mm) * (back_wrap * phase_fwd * back_shadow * saturate(macro_vis) * 0.45);",
        ] {
            assert!(wesl.contains(snippet), "sss.wesl contains {snippet}");
        }

        #[allow(clippy::too_many_arguments)]
        fn cpu_skin_eval(
            dot_nl: f32,
            dot_nv: f32,
            dot_v_neg_l: f32,
            curvature_mm: f32,
            shadow: f32,
            thickness_mm: f32,
            physical: bool,
        ) -> [f32; 3] {
            let s = shadow.clamp(0.0, 1.0);
            let preint = cpu_preintegrated_skin(dot_nl, curvature_mm);
            let phase_fwd = 0.35 + 0.65 * dot_v_neg_l.clamp(0.0, 1.0).powi(3);
            let d_est = (0.65 / curvature_mm.max(0.04)).clamp(3.5, 18.0);
            let eff_mm = if thickness_mm >= 0.0 { thickness_mm.max(d_est) } else { d_est };
            let rim_grazing = (1.0 - dot_nv.clamp(0.0, 1.0)).powi(2);
            let back_wrap = (-dot_nl * 0.5 + 0.25).clamp(0.0, 1.0) * (0.35 + 0.65 * rim_grazing);
            let trans = cpu_skin_transmittance(eff_mm);
            let diffuse_color = [0.55f32, 0.36, 0.28];
            let spec_oil = 0.08 * dot_nl.max(0.0) * (s * std::f32::consts::PI);
            let base = dot_nl.clamp(0.0, 1.0) * s;
            [0, 1, 2].map(|ch| {
                let back_scatter = trans[ch] * (back_wrap * phase_fwd * s * 0.45);
                let skin_scatter = preint[ch] * s + back_scatter;
                if physical {
                    diffuse_color[ch] * 0.94 * skin_scatter + spec_oil
                } else {
                    diffuse_color[ch] * (skin_scatter - base).max(0.0) + spec_oil * 0.5
                }
            })
        }

        // The path of SHADE_LIGHT shapes (the first-person arms), whose penumbra is the
        // plain shadow (`nvf_skin_shadow`): with_shade_light needs:
        // 1. Strict homogeneity f(shadow) == shadow * f(1.0).
        // 2. First-person `with_shade_light` subtraction+amplification at share = 1 / 1024.0
        //    reconstructs `wanted * f(1.0)` cleanly with zero negative or > 1 blowups.
        let share = 1.0f32 / 1024.0;
        for physical in [false, true] {
            for curvature_mm in [0.15f32, 0.18] {
                for thickness_mm in [-1.0f32, 4.0, 12.0] {
                    for dot_nl in [-0.4f32, -0.1, 0.0, 0.35, 0.85] {
                        for dot_nv in [0.1f32, 0.5, 0.9] {
                            let f1 = cpu_skin_eval(dot_nl, dot_nv, 0.75, curvature_mm, 1.0, thickness_mm, physical);
                            for s in [0.0f32, 0.05, 0.25, 0.5, 0.75, 0.999, 1.0] {
                                let fs = cpu_skin_eval(dot_nl, dot_nv, 0.75, curvature_mm, s, thickness_mm, physical);
                                for ch in 0..3 {
                                    assert!(
                                        (fs[ch] - s * f1[ch]).abs() < 1e-6,
                                        "non-linear skin eval physical={physical} s={s} ch={ch}: fs={} want={}",
                                        fs[ch],
                                        s * f1[ch]
                                    );
                                }
                            }
                            for (v_own, shade, wanted) in [
                                (1.0f32, 0.0, 0.0),
                                (1.0, 0.0, 0.35),
                                (1.0, 0.25, 0.15),
                                (0.6, 0.0, 0.0),
                                (0.4, 0.8, 0.4),
                            ] {
                                let missing = (1.0 - v_own) + share * (1.0 - shade);
                                let k = (1.0 + share - wanted) / missing;
                                let lit = [0, 1, 2].map(|ch| f1[ch] + share * f1[ch]);
                                let f_own = cpu_skin_eval(dot_nl, dot_nv, 0.75, curvature_mm, v_own, thickness_mm, physical);
                                let f_shade = cpu_skin_eval(dot_nl, dot_nv, 0.75, curvature_mm, shade, thickness_mm, physical);
                                for ch in 0..3 {
                                    let shadowed = f_own[ch] + share * f_shade[ch];
                                    let out = lit[ch] - (lit[ch] - shadowed) * k;
                                    let want = wanted * f1[ch];
                                    assert!(
                                        (out - want).abs() < 1e-4,
                                        "with_shade_light amplification error physical={physical} v_own={v_own} shade={shade} wanted={wanted} ch={ch}: out={out} want={want}"
                                    );
                                    let clamped = out.max(0.0);
                                    assert!((0.0..=1.0).contains(&clamped), "out-of-range HDR blowup clamped={clamped}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

