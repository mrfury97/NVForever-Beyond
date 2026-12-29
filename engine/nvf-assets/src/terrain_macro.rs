//! World-space macro terrain variation, distance-faded meso rock relief, and slope-driven
//! biplanar cliff strata breakup (terrain_macro.wesl; #6176) [design].
//!
//! Shared identically by multi-layer loaded terrain (`nvforever/src/terrain.wesl`),
//! single-layer loaded terrain (`NifSurfaceKey::terrain_layer`), and generated or game-shipped
//! distant LOD terrain chunks (`NifSurface::lod_terrain` set in `nvforever/src/lod.rs`), gated
//! strictly to Physical lighting (`NVF_PHYSICAL_PBR`) so display-value lighting and non-terrain
//! meshes remain untouched.

use bevy::asset::uuid_handle;
use bevy::prelude::*;
use bevy::shader::Shader;

/// Embedded handle for `terrain_macro.wesl` (`nvf_assets::terrain_macro`).
pub const MACRO_SHADER: Handle<Shader> = uuid_handle!("8c3f7e21-4d90-4a12-9b6e-61760a2c8e01");

/// Shader def added to `NifMaterial` main-pass fragment pipelines for loaded single-layer and
/// distant LOD terrain chunks under Physical lighting.
pub const TERRAIN_MACRO_DEF: &str = "NVF_TERRAIN_MACRO";

/// Plain-WGSL module source for validation tests.
pub const MACRO_SOURCE: &str = include_str!("terrain_macro.wesl");

#[cfg(test)]
mod tests {
    use super::*;

    fn tm_hash_u32(x: u32) -> u32 {
        let mut h = x;
        h ^= h >> 16;
        h = h.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        h = h.wrapping_mul(0xc2b2_ae35);
        h ^ (h >> 16)
    }

    fn tm_cell_rand(c: IVec2) -> f32 {
        let ux = c.x as u32;
        let uy = c.y as u32;
        let h = tm_hash_u32(ux.wrapping_mul(73_856_093) ^ uy.wrapping_mul(19_349_663) ^ 0x9e37_79b9);
        (h & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
    }

    fn tm_noise2d_deriv(p: Vec2) -> Vec3 {
        let f_floor = p.floor();
        let i = IVec2::new(f_floor.x as i32, f_floor.y as i32);
        let f = p - f_floor;
        let f2 = f * f;
        let f3 = f2 * f;
        let u = f3 * (f * (f * 6.0 - 15.0) + 10.0);
        let du = 30.0 * f2 * (f * (f - 2.0) + 1.0);

        let a = tm_cell_rand(i);
        let b = tm_cell_rand(i + IVec2::new(1, 0));
        let c = tm_cell_rand(i + IVec2::new(0, 1));
        let d = tm_cell_rand(i + IVec2::new(1, 1));

        let k0 = a;
        let k1 = b - a;
        let k2 = c - a;
        let k3 = a - b - c + d;

        let val = k0 + k1 * u.x + k2 * u.y + k3 * u.x * u.y;
        let dx = (k1 + k3 * u.y) * du.x;
        let dy = (k2 + k3 * u.x) * du.y;
        Vec3::new(val, dx, dy)
    }

    fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    fn eval_macro(world_pos: Vec3, cam_pos: Vec3, base_albedo: Vec3, base_normal: Vec3, base_roughness: f32) -> (Vec3, Vec3, f32, f32) {
        let cam_dist = world_pos.distance(cam_pos);
        let n_len2 = base_normal.length_squared();
        let n0 = if n_len2 > 1e-12 { base_normal / n_len2.sqrt() } else { Vec3::Y };
        let xz = Vec2::new(world_pos.x, world_pos.z);
        let m1 = tm_noise2d_deriv(xz / 2200.0).x;
        let m2 = tm_noise2d_deriv(xz / 9000.0 + Vec2::new(17.3, -9.1)).x;
        let macro_v = (m1 * 0.62 + m2 * 0.38) - 0.5;
        let macro_warm = m2 - m1;
        let macro_fade = 0.45 + 0.55 * smoothstep(350.0, 2200.0, cam_dist);
        let macro_luma = (1.0 + macro_v * (0.72 * macro_fade)).clamp(0.74, 1.24);
        let macro_tint = Vec3::new(
            1.0 + macro_warm * (0.11 * macro_fade),
            1.0 + macro_warm * (0.03 * macro_fade),
            1.0 - macro_warm * (0.13 * macro_fade),
        );
        let mut albedo = (base_albedo * macro_luma * macro_tint).max(Vec3::ZERO);
        let mut roughness = (base_roughness + macro_v * (0.12 * macro_fade)).clamp(0.68, 0.99);
        let mut n = n0;
        let mut cavity = 1.0f32;

        let near_w = 1.0 - smoothstep(600.0, 2400.0, cam_dist);
        if near_w > 1e-4 {
            let g1 = tm_noise2d_deriv(xz / 14.0);
            let g2 = tm_noise2d_deriv(xz / 4.5 + Vec2::new(31.7, -19.3));
            let micro_v = (g1.x * 0.58 + g2.x * 0.42) - 0.5;
            let grad = Vec3::new(g1.y * (0.58 / 14.0) + g2.y * (0.42 / 4.5), 0.0, g1.z * (0.58 / 14.0) + g2.z * (0.42 / 4.5));
            let t = grad - n * grad.dot(n);
            n = (n - t * (2.4 * near_w)).normalize();
            roughness = (roughness - micro_v * (0.28 * near_w)).clamp(0.58, 0.99);
            cavity = 1.0 + ((0.86 + micro_v * 0.44).clamp(0.64, 1.0) - 1.0) * near_w;
        }

        let meso_w = smoothstep(900.0, 4800.0, cam_dist) * (1.0 - smoothstep(48_000.0, 165_000.0, cam_dist));
        if meso_w > 1e-4 {
            let d1 = tm_noise2d_deriv(xz / 180.0);
            let d2 = tm_noise2d_deriv(xz / 580.0 + Vec2::new(-11.7, 23.4));
            let grad = Vec3::new(d1.y * (0.55 / 180.0) + d2.y * (0.45 / 580.0), 0.0, d1.z * (0.55 / 180.0) + d2.z * (0.45 / 580.0));
            let t = grad - n * grad.dot(n);
            n = (n - t * (74.0 * meso_w)).normalize();
        }

        let slope = smoothstep(0.06, 0.30, 1.0 - n0.y.clamp(0.0, 1.0));
        let strata_dist = 1.0 - smoothstep(65_000.0, 210_000.0, cam_dist);
        let cliff_w = slope * strata_dist;
        if cliff_w > 1e-4 {
            let ax = n0.x.abs();
            let az = n0.z.abs();
            let bi_sum = (ax + az).max(1e-4);
            let wx = ax / bi_sum;
            let wz = az / bi_sum;
            let fold = tm_noise2d_deriv(xz / 3200.0 + Vec2::new(5.1, -13.7));
            let y_strat = world_pos.y + (fold.x - 0.5) * 420.0;
            let s1_xy = tm_noise2d_deriv(Vec2::new(y_strat / 115.0, world_pos.x / 920.0));
            let s1_zy = tm_noise2d_deriv(Vec2::new(y_strat / 115.0, world_pos.z / 920.0 + 19.3));
            let s2_xy = tm_noise2d_deriv(Vec2::new(y_strat / 38.0 + 9.4, world_pos.x / 280.0 - 7.2));
            let s2_zy = tm_noise2d_deriv(Vec2::new(y_strat / 38.0 + 9.4, world_pos.z / 280.0 + 31.1));
            let s1_val = s1_xy.x * wz + s1_zy.x * wx;
            let s2_val = s2_xy.x * wz + s2_zy.x * wx;
            let strata_val = s1_val * 0.62 + s2_val * 0.38;
            let gy = (s1_xy.y * wz + s1_zy.y * wx) * (0.62 / 115.0) + (s2_xy.y * wz + s2_zy.y * wx) * (0.38 / 38.0);
            let fold_scale = 420.0 / 3200.0;
            let gx = (s1_xy.z * (0.62 / 920.0) + s2_xy.z * (0.38 / 280.0)) * wz + gy * fold.y * fold_scale;
            let gz = (s1_zy.z * (0.62 / 920.0) + s2_zy.z * (0.38 / 280.0)) * wx + gy * fold.z * fold_scale;
            let grad = Vec3::new(gx, gy, gz);
            let t = grad - n * grad.dot(n);
            n = (n - t * (58.0 * cliff_w)).normalize();
            let strata_centered = ((strata_val - 0.5) * 2.4).clamp(-1.0, 1.0);
            albedo *= 1.0 + ((0.96 + 0.24 * strata_centered) - 1.0) * cliff_w;
            roughness = roughness.max(0.74 + (0.96 - 0.74) * cliff_w);
        }

        (albedo, n, roughness, cavity)
    }

    #[test]
    fn noise_derivatives_match_finite_differences() {
        let eps = 1e-3;
        for p in [Vec2::new(1.37, -4.82), Vec2::new(-120.4, 83.25), Vec2::new(0.12, 0.91)] {
            let v = tm_noise2d_deriv(p);
            assert!((0.0..=1.0).contains(&v.x), "value out of range at {p:?}: {}", v.x);
            let dx = (tm_noise2d_deriv(p + Vec2::new(eps, 0.0)).x - tm_noise2d_deriv(p - Vec2::new(eps, 0.0)).x) / (2.0 * eps);
            let dy = (tm_noise2d_deriv(p + Vec2::new(0.0, eps)).x - tm_noise2d_deriv(p - Vec2::new(0.0, eps)).x) / (2.0 * eps);
            assert!((v.y - dx).abs() < 1e-3, "dx mismatch at {p:?}: analytic={} fd={dx}", v.y);
            assert!((v.z - dy).abs() < 1e-3, "dy mismatch at {p:?}: analytic={} fd={dy}", v.z);
        }
    }

    #[test]
    fn flat_near_ground_adds_pebble_micro_detail_and_fades_cleanly() {
        let base = Vec3::new(0.42, 0.35, 0.24);
        let p = Vec3::new(1203.7, 200.0, -3401.3);
        let (a, n, r, cav) = eval_macro(p, p + Vec3::new(120.0, 30.0, 80.0), base, Vec3::Y, 0.78);
        assert!(n.is_normalized());
        assert!((n - Vec3::Y).length() > 1e-3, "near ground gets pebble/grit micro-normal relief: {n:?}");
        assert!((0.58..=0.99).contains(&r), "near roughness stays bounded: {r}");
        assert!((0.64..=1.0).contains(&cav), "near cavity stays bounded: {cav}");
        assert!((a / base).x > 0.7 && (a / base).x < 1.25);

        let (_, _, _, cav_far) = eval_macro(p, p + Vec3::new(3000.0, 200.0, 0.0), base, Vec3::Y, 0.78);
        assert!((cav_far - 1.0).abs() < 1e-5, "micro-cavity fades cleanly past 2400u: {cav_far}");
    }

    #[test]
    fn steep_cliffs_add_strata_normal_and_shading_while_far_horizon_tapers() {
        let base = Vec3::new(0.38, 0.30, 0.22);
        let cliff_n = Vec3::new(0.8, 0.35, 0.48).normalize();
        let p = Vec3::new(42_000.0, 6_400.0, -18_000.0);
        let (_, n_mid, r_mid, _) = eval_macro(p, p + Vec3::new(4_000.0, 200.0, 0.0), base, cliff_n, 0.78);
        assert!(n_mid.is_normalized());
        assert!((n_mid - cliff_n).length() > 1e-3, "mid-range cliff gets strata normal relief");
        assert!(r_mid >= 0.90, "steep cliff stays matte dry rock: {r_mid}");

        let (_, n_far, _, cav_far) = eval_macro(p, p + Vec3::new(250_000.0, 200.0, 0.0), base, cliff_n, 0.78);
        assert!((n_far - cliff_n).length() < 1e-5, "extreme horizon tapers normal detail to avoid shimmer");
        assert!((cav_far - 1.0).abs() < 1e-5);
    }

    #[test]
    fn zero_normal_does_not_produce_nan() {
        let (a, n, r, cav) = eval_macro(Vec3::new(5_000.0, 400.0, 2_000.0), Vec3::ZERO, Vec3::splat(0.4), Vec3::ZERO, 0.78);
        assert!(a.is_finite() && n.is_finite() && r.is_finite() && cav.is_finite());
        assert!(n.is_normalized());
    }

    #[test]
    fn shader_module_validates_with_naga() {
        assert!(MACRO_SOURCE.contains("fn terrain_macro_apply("));
        assert!(MACRO_SOURCE.contains("struct TerrainMacroResult"));
        let module = naga::front::wgsl::parse_str(MACRO_SOURCE).expect("terrain_macro.wesl parses as WGSL");
        let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        validator.validate(&module).expect("terrain_macro.wesl validates in Naga");
    }
}
