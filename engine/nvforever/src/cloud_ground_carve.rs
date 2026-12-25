//! The carved ground shadows under the archetype clouds (docs/design/cloud-ground-carve.md):
//! the fair and broken cumulus' ground map carved with the march's own 3D shape noise near the
//! camera, so each drawn heap drops a patch of its own, the envelope map (cloud_archetypes.rs
//! `compose_ground_envelope`) beyond. Physical lighting with Volumetric clouds on only (the
//! archetype march: cloud_shadows.rs `override_archetype_cloud_shadows` is the only caller).
//!
//! [design] The column: the march's density in the form its far and light taps take
//! (cloud_archetype_march.wesl `arch_density_cells` with `detailed` false, and the cells' share in
//! `arch_sample_density`), mirrored here line for line ([`CarveInputs::cell_sigma`]) and read from
//! the march's own uniform, integrated along the light through the slab ([`CarveInputs::column`]).
//! The detail noise is left at its measured mean (what the march's far taps take; its features are
//! near or under the map's texel), the fragments read the maps' level 0 where the march reads
//! level 1, and the deck keeps the envelope's own part.

use bevy::prelude::*;
use fnv_world::sky::smoothstep;

use crate::cloud_archetypes::{
    cells_ease, cloud_body_terms, cloud_edge_terms, cloud_form, cloud_raise, cloud_vars, frag_cap, raise_field, thin_keep, tuft_field,
    BakedCloudArchetypes, CloudArchetypeCpuMaps, CloudArchetypeUniform, GroundEnvelope, ARCHETYPE_MIPS, ARCHETYPE_SIZE, ARCHETYPE_WORLD_SPAN, CELLS_OFF_AT,
    CURL_MIPS, CURL_SIZE, HEIGHT_LUT_H, HEIGHT_LUT_W,
};
use crate::cloud_noise::NoiseVolume;

/// The carved map's side in texels over the maps' 280,000-unit repeat: 273 units a texel, half
/// the envelope's 547 [design: the shape noise's smallest lobe, 2,048 units, is 7.5 texels; 2048 a
/// side would be 4 MiB an upload].
pub const CARVE_SIDE: usize = 1024;
/// The carved region around the camera, texels a side (140,000 units) [design].
pub const REGION: i32 = 512;
/// The band at the region's edge over which the carve blends into the envelope, texels (8,750
/// units) [design].
pub const BAND: f32 = 32.0;
/// How far the region's anchor ([`region_anchor`], the point of the plane the ground around the
/// camera reads) may stray from the region's centre before the next composition recentres it,
/// texels (17,500 units) [design: the carve then reaches at least `REGION / 2 - BAND - RECENTRE` =
/// 160 texels, 43,750 units, from the anchor].
pub const RECENTRE: i32 = 64;
/// Seconds between two carved compositions while nothing else changes [design: the march's carve
/// moves in the clouds' own frame by the boil, the bulge field sliding through the clouds (about
/// 140 units a second) and the sun's motion (about 110 units a second at 30 degrees, timescale
/// 30); 2 s keeps each within about a texel].
pub const CARVE_SECS: f64 = 2.0;
/// Seconds from the last carved start after which a new envelope (a weight or the cover moved by
/// 1/64) or a camera off the region's centre is followed [design: during a weather fade the
/// envelope changes every 0.7 s or so; following each would compose the carved map up to four
/// times a second].
pub const CARVE_FOLLOW_SECS: f64 = 1.0;
/// The longest step along the ground between two samples of a column, world units: half the
/// shape noise's largest lobe (8,192), so a heap's shadow is not cut into copies at a low sun
/// [design].
pub const STEP_ALONG: f32 = 4_096.0;
/// The fewest and most samples of a column [design].
pub const MIN_STEPS: u32 = 8;
pub const MAX_STEPS: u32 = 16;
/// The least sine of the light's elevation a column is traced for: the shadow field's own
/// (cloud_shadow_field.wesl `march_sun_slice`); receivers fade the cloud shadow out under a sine of
/// 0.10 (sun_visibility.rs `CLOUD_FADE_TO`) [design].
pub const LY_MIN: f32 = 0.10;
/// The cells' share at or under which the march does not evaluate the cells (`cell_w > 1e-4` in
/// `arch_sample_density`): their density there is 0, not the share times it.
const CELLS_SKIP: f32 = 1e-4;
/// The fair and broken weights' sum at or under which nothing is carved: the march's cells off
/// (the weights sum to 1, so this is the deck's share at or over `CELLS_OFF_AT`, 0.95,
/// cloud_archetypes.rs, the shaders' `ARCH_CELLS_CUT`) [design].
pub const CELLS_CUT: f32 = 1.0 - CELLS_OFF_AT;
/// The archetype ground map's strength, the carved region and the envelope beyond it alike, so the
/// blend band and the carved map's landing after a load show no step in strength
/// [design, decided by the fork's owner on 15 Dec 2026 from stills at 0.6, 0.8 and 1.0: his eye
/// preferred 1.0, 0.8 chosen to be safe]. The flat cloud layers keep their 0.6
/// (cloud_shadows.rs `STRENGTH`).
pub const ARCHETYPE_STRENGTH: f32 = 0.8;
/// The envelope's clamp on its optical depth (`compose_ground_envelope`).
const OPT_MAX: f32 = 1.25;
/// The depth scale's range for the aid (`NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH`) [design].
const DEPTH_MIN: f32 = 0.25;
const DEPTH_MAX: f32 = 4.0;
/// One repeat of the shape volume, world units: cloud_archetype_march.wesl `ARCH_INV_SHAPE`.
const INV_SHAPE: f32 = 1.0 / 32_768.0;
/// The curl map's level the march's bulge reads within 220,000 units of the camera
/// (`2.0 + map_mip`, `map_mip` 0 there) and its side.
const CURL_LEVEL: usize = 2;
const CURL_LEVEL_SIDE: usize = (CURL_SIZE as usize) >> CURL_LEVEL;
/// The march's deck cut (`ARCH_DECK_CUT`): at or under it the cells' density is returned alone.
const DECK_CUT: f32 = 0.005;

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// What the carved map reads besides the archetype maps' R and G: the shape volume (its CPU copy,
/// 2.3 MiB with its levels), the fair and broken layers' regime (B, level 0, 0.5 MiB), the height
/// LUT (128 x 8 RGBA8) and the curl map's level [`CURL_LEVEL`] (RG, 64 x 64).
pub struct CarveInputs {
    shape: NoiseVolume,
    regime: [Vec<u8>; 2],
    lut: Vec<[u8; 4]>,
    curl: Vec<[u8; 2]>,
}

/// One bilinear lookup on a repeating `side` x `side` grid at `uv` (texel centres at
/// `(i + 0.5) / side`), as a linear repeating sampler reads it: the four texels and their weights.
fn taps_wrap(side: usize, uv: Vec2) -> [(usize, f32); 4] {
    let (x, y) = (uv.x * side as f32 - 0.5, uv.y * side as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let wrap = |c: f32| (c as i64).rem_euclid(side as i64) as usize;
    let (xa, xb, ya, yb) = (wrap(x0), wrap(x0 + 1.0), wrap(y0), wrap(y0 + 1.0));
    [(ya * side + xa, (1.0 - fx) * (1.0 - fy)), (ya * side + xb, fx * (1.0 - fy)), (yb * side + xa, (1.0 - fx) * fy), (yb * side + xb, fx * fy)]
}

impl CarveInputs {
    /// From the bake: the regime of layers 0 and 1, the LUT and the curl map's level from its bytes,
    /// the shape volume as baked.
    pub fn new(baked: &BakedCloudArchetypes, shape: NoiseVolume) -> Self {
        let side = ARCHETYPE_SIZE as usize;
        let mut chain = 0usize;
        let mut s = ARCHETYPE_SIZE as usize;
        for _ in 0..ARCHETYPE_MIPS {
            chain += s * s * 4;
            s = (s / 2).max(1);
        }
        let regime: [Vec<u8>; 2] = [0usize, 1].map(|layer| {
            let base = layer * chain;
            baked.archetype_array_bytes[base..base + side * side * 4].as_chunks::<4>().0.iter().map(|px| px[2]).collect()
        });
        let lut = baked.height_lut_bytes.as_chunks::<4>().0.to_vec();
        let mut offset = 0usize;
        let mut s = CURL_SIZE as usize;
        for _ in 0..CURL_LEVEL.min(CURL_MIPS as usize - 1) {
            offset += s * s * 4;
            s = (s / 2).max(1);
        }
        let curl: Vec<[u8; 2]> = baked.curl_bytes[offset..offset + s * s * 4].as_chunks::<4>().0.iter().map(|px| [px[0], px[1]]).collect();
        Self { shape, regime, lut, curl }
    }

    /// Inputs of constant values (the tests' hand-worked columns): the regime, the LUT's four
    /// channels, the curl's two and the shape volume's byte.
    #[cfg(test)]
    pub(crate) fn constant(regime: u8, lut: [u8; 4], curl: [u8; 2], shape: u8) -> Self {
        let n = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
        Self {
            shape: crate::cloud_noise::volume(vec![shape; 4 * 4 * 4], 4, 1),
            regime: [vec![regime; n], vec![regime; n]],
            lut: vec![lut; (HEIGHT_LUT_W * HEIGHT_LUT_H) as usize],
            curl: vec![curl; CURL_LEVEL_SIDE * CURL_LEVEL_SIDE],
        }
    }

    /// The curl map's RG at `uv` (level [`CURL_LEVEL`], repeating, linear), 0..1.
    fn curl_at(&self, uv: Vec2) -> Vec2 {
        let mut v = Vec2::ZERO;
        for (j, t) in taps_wrap(CURL_LEVEL_SIDE, uv) {
            let [r, g] = self.curl[j];
            v += t * Vec2::new(f32::from(r), f32::from(g));
        }
        v / 255.0
    }

    /// The height LUT at `(h, v)` as the march's clamp sampler reads it (linear, the edge texels
    /// beyond), 0..1 per channel.
    fn lut_at(&self, h: f32, v: f32) -> [f32; 4] {
        let (w, hh) = (HEIGHT_LUT_W as i64, HEIGHT_LUT_H as i64);
        let (x, y) = (h * w as f32 - 0.5, v * hh as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let cx = |c: f32| (c as i64).clamp(0, w - 1) as usize;
        let cy = |c: f32| (c as i64).clamp(0, hh - 1) as usize;
        let (xa, xb, ya, yb) = (cx(x0), cx(x0 + 1.0), cy(y0), cy(y0 + 1.0));
        let wl = w as usize;
        let mut out = [0.0f32; 4];
        for (j, t) in [(ya * wl + xa, (1.0 - fx) * (1.0 - fy)), (ya * wl + xb, fx * (1.0 - fy)), (yb * wl + xa, (1.0 - fx) * fy), (yb * wl + xb, fx * fy)] {
            for (c, o) in out.iter_mut().enumerate() {
                *o += t * f32::from(self.lut[j][c]);
            }
        }
        out.map(|c| c / 255.0)
    }

    /// The shape volume at `q` (in repeats), level 0.
    fn shape_at(&self, q: Vec3) -> f32 {
        self.shape.sample(q.to_array(), 0.0)[0]
    }

    /// `arch_sample_cells`: P, V and the regime of the fair and broken layers at map coordinates
    /// `uv`, blended by their weights (each over 0.005); `None` with neither.
    fn sample_cells(&self, rg: &[Vec<[u8; 2]>], w: Vec4, uv: Vec2) -> Option<Vec3> {
        let taps = taps_wrap(ARCHETYPE_SIZE as usize, uv);
        let (mut acc, mut wc) = (Vec3::ZERO, 0.0f32);
        for (k, wk) in [(0usize, w.x), (1, w.y)] {
            if wk > 0.005 {
                let mut v = Vec3::ZERO;
                for &(j, t) in &taps {
                    let [r, g] = rg[k][j];
                    v += t * Vec3::new(f32::from(r), f32::from(g), f32::from(self.regime[k][j]));
                }
                acc += wk * v / 255.0;
                wc += wk;
            }
        }
        (wc > 0.0).then(|| acc / wc)
    }

    /// `arch_frag_cap`'s read: the fair and broken layers' P at `uv2`, blended (level 0 here, the
    /// march's level 1 [approximation: the ring's pieces are small and thin]).
    fn frag_p(&self, rg: &[Vec<[u8; 2]>], w: Vec4, uv2: Vec2) -> Option<f32> {
        let taps = taps_wrap(ARCHETYPE_SIZE as usize, uv2);
        let (mut pf, mut wf) = (0.0f32, 0.0f32);
        for (k, wk) in [(0usize, w.x), (1, w.y)] {
            if wk > 0.005 {
                let p: f32 = taps.iter().map(|&(j, t)| t * f32::from(rg[k][j][0])).sum();
                pf += wk * p / 255.0;
                wf += wk;
            }
        }
        (wf > 0.0).then_some(pf / wf)
    }

    /// The fair and broken layers' extinction at `pos` (Bevy world, game units) for a camera at
    /// `cam_xz`, as the march's far and light taps have it: `arch_density_cells` with `detailed`
    /// false (the detail at its means `carve.yz`), times the cells' share of the sky
    /// (`arch_sample_density`), read from the march's uniform `u`. The map's level 0 (the march's
    /// within 220,000 units of the camera), the shape volume's level 0 (its level within about
    /// 80,000 units). `rg` the archetype maps' R and G ([`CloudArchetypeCpuMaps::rg`]).
    pub fn cell_sigma(&self, rg: &[Vec<[u8; 2]>], u: &CloudArchetypeUniform, pos: Vec3, cam_xz: Vec2) -> f32 {
        let w = u.weights;
        let w_deck = (w.z + w.w).clamp(0.0, 1.0);
        if w_deck >= CELLS_OFF_AT {
            return 0.0;
        }
        let domain_h = u.domain.y.max(1.0);
        let pxz = Vec2::new(pos.x, pos.z);
        let d = pxz - cam_xz;
        let above = pos.y - u.domain.x + d.dot(d) / (2.0 * u.domain.z.max(1.0));
        if above <= 0.0 || above >= domain_h {
            return 0.0;
        }
        // The march skips the cells when their share is this small (`cell_w`).
        let share = cells_share(w_deck, above);
        if share <= CELLS_SKIP {
            return 0.0;
        }
        let h_norm = above / domain_h;
        let lean = Vec2::new(1.0, 0.55) * (4200.0 * h_norm);
        // 1. The map, its lookup moved by the bulge.
        let wind = Vec2::new(u.wind.x, u.wind.y);
        let bulge = self.curl_at((pxz * 0.6 + pos.y * Vec2::new(0.9, -0.7) + wind) * (1.0 / 49152.0)) * 2.0 - Vec2::ONE;
        let map_xz = pxz + lean + bulge * (3200.0 * u.lab1.w * smoothstep(0.0, 0.25, h_norm));
        let (z, xy) = (u.map_xform.z, Vec2::new(u.map_xform.x, u.map_xform.y));
        let Some(pv) = self.sample_cells(rg, w, map_xz * z + xy) else { return 0.0 };
        let p_b = (0.5 + (pv.x - 0.5) * u.shape.x).clamp(0.0, 1.0);
        let thr = u.shape.y;
        let inv_w = 1.0 / u.shape.z.max(0.01);
        let cloud_uv = (pxz + lean) * z + xy;
        let l17 = u.lab17;
        let d_hi = (p_b - thr) * inv_w + 0.35 * l17.x.clamp(0.0, 1.0) + 0.55 * l17.y.clamp(0.0, 1.0) + 1e-3;
        let empty_at = if l17.w > 0.0 { -0.5 } else { 0.0 };
        if d_hi <= empty_at {
            return 0.0;
        }
        let form = if l17.truncate() == Vec3::ZERO {
            [0.0, 1.0]
        } else {
            let tv = if l17.y > 0.0 { tuft_field(cloud_uv, u.lab15) } else { 0.0 };
            cloud_form(l17, cloud_vars(cloud_uv, u.lab15, 3), tv)
        };
        let d_cap0 = (p_b - thr) * inv_w - form[0];
        // Read only where `arch_frag_cap`'s ring is above 0 (about -0.5..-0.06): elsewhere it
        // returns `d_cap` before its reads, and `frag_cap` the same.
        let ring = smoothstep(-0.5, -0.32, d_cap0) * (1.0 - smoothstep(-0.16, -0.06, d_cap0));
        let d_cap = if l17.w > 0.0 && d_cap0 <= 0.0 && d_cap0 > -0.5 && ring > 0.0 {
            let uv = map_xz * z + xy;
            let uv2 = Vec2::new(3.0 * uv.x + uv.y, 3.0 * uv.y - uv.x) + Vec2::new(0.373, 0.619);
            self.frag_p(rg, w, uv2).map_or(d_cap0, |pf| frag_cap(l17, d_cap0, pf))
        } else {
            d_cap0
        };
        if d_cap <= 0.0 {
            return 0.0;
        }
        // LAB varheight.
        let raise = if u.lab19.x > 0.0 { cloud_raise(u.lab19, w.to_array(), raise_field(pxz * z + xy, u.lab15)) } else { 0.0 };
        let (mut h_c, mut above_c) = (h_norm, above);
        if raise > 0.0 {
            above_c = above - raise * domain_h;
            if above_c <= 0.0 {
                return 0.0;
            }
            h_c = above_c / domain_h;
        }
        // 2. The contour stack.
        let tower_exp = u.lab8.x.max(0.25);
        let vig = pv.y.clamp(0.0, 1.0).powf(tower_exp);
        let regime = pv.z.clamp(0.0, 1.0);
        let top = (mix(u.shape2.x, u.shape2.y, vig) * mix(0.84, 1.18, regime) * form[1]).clamp(0.06, 1.0);
        let top_c = if raise > 0.0 { top.min(1.0 - raise) } else { top };
        let h_local = h_c / top_c;
        if h_local >= 1.0 {
            return 0.0;
        }
        let row = (mix(u.shape2.z, u.shape2.w, vig) + (regime - 0.5) * 0.44).clamp(0.0, 1.0);
        let lut = self.lut_at(h_local, (4.5 + row * 3.0) / 8.0);
        let lip = (1.0 - above_c / 780.0).clamp(0.0, 1.0);
        let close_k = if d_cap0 > 0.0 { (-form[0]).max(0.0) } else { 0.0 };
        let d_prof = (d_cap - (1.0 - thr) * inv_w * lut[0].max(0.55 * lip * lip) - close_k * lut[0]).min(1.0);
        if d_prof <= 0.0 {
            return 0.0;
        }
        let z_soft = (0.35 + 1.4 * lut[1]).max(1.0);
        let wisp = lut[2];
        let edge = edge_terms(u, cloud_uv);
        // 3. The shape noise.
        let adv = Vec3::new(u.wind.x + lean.x, -u.sun_color.w * 18.0, u.wind.y + lean.y);
        let y_stretch = u.lab8.y.max(0.35);
        let mut shape_pos = pos + adv;
        if u.lab10.w > 0.0 {
            shape_pos += Vec3::new(bulge.x, 0.0, bulge.y) * (u.lab10.w * edge.warp);
        }
        let q = shape_pos * Vec3::new(1.0, y_stretch, 1.0);
        let mut n_s = self.shape_at(q * INV_SHAPE);
        let mix_k = edge.mix_share.clamp(0.0, 1.0) * smoothstep(0.25, 0.75, regime);
        if u.lab11.x > 0.0 && mix_k > 0.0 {
            let k = u.lab11.y.clamp(0.2, 0.9);
            let q2 = Vec3::new(0.8 * q.x - 0.6 * q.z, q.y, 0.6 * q.x + 0.8 * q.z) * (INV_SHAPE * k) + Vec3::new(0.37, 0.11, 0.73);
            n_s = mix(n_s, self.shape_at(q2), mix_k);
        }
        let carve_k = (1.0 + u.lab10.z * mix(2.0 * regime - 1.0, edge.carve, u.lab14.y)).max(0.2);
        let c_s = u.carve.x * carve_k * n_s;
        let raw1 = (d_prof - c_s) / (z_soft - c_s).max(0.15);
        let vapour = edge.vapour * smoothstep(0.0, 0.1, d_prof);
        if raw1 <= -vapour {
            return 0.0;
        }
        let s1 = raw1.clamp(0.0, 1.0);
        // 4. The detail at its means (the march's far taps).
        let f_bil = (0.5 + 0.8 * s1 - 1.2 * wisp).clamp(0.0, 1.0);
        let n_d = mix(u.carve.y, u.carve.z, f_bil);
        let c_d = mix(0.60, 0.80, wisp) * n_d * (1.6 * u.lab1.x);
        let s2raw = (raw1.min(1.0) - c_d) / (1.0 - u.lab5.z * c_d).max(0.25);
        let s2 = s2raw.clamp(0.0, 1.0);
        // 5. Extinction.
        let mut z_edge = if u.lab0.y < 0.0 {
            (1.4 * lut[1]).clamp(0.22, 1.0)
        } else if u.lab0.y > 0.0 {
            u.lab0.y
        } else {
            0.45
        };
        if u.lab7.z > 0.0 && u.lab7.w > 0.0 {
            let regime_soft = smoothstep(0.55, 0.95, regime) * 0.14;
            let edge_h = mix(u.lab7.w, u.lab7.z, smoothstep(0.06, 0.55, h_local)) + regime_soft;
            let body_firm = smoothstep(0.10, 0.55, d_cap);
            z_edge = mix(u.lab7.w.max(0.85), edge_h, body_firm).clamp(0.10, 1.0);
        }
        if edge.feather > 0.0 {
            z_edge = mix(z_edge.max(0.85), z_edge, smoothstep(0.0, edge.feather, s2));
        }
        let z_c = z_edge.max(0.05);
        let s3 = ((s2raw + vapour * z_c) / (z_c * (1.0 + vapour))).clamp(0.0, 1.0);
        let core_w = smoothstep(0.25, 0.90, s3);
        let core_mod = mix(1.0, (1.50 - 0.56 * n_s - 0.54 * n_d).clamp(0.34, 1.42), core_w);
        let base_ramp = mix(420.0, 2200.0, n_s);
        let sigma = u.ground_bounce.w
            * (-u.carve.w * (1.0 - s3)).exp2()
            * core_mod
            * smoothstep(0.0, edge.toe, s3)
            * smoothstep(0.0, base_ramp, above_c)
            * edge.dens
            * thin_keep(u.lab16, d_cap);
        sigma * share
    }

    /// The optical depth along the light through the slab of the ray that crosses the receivers'
    /// plane at `q` (world x, z): the straight line through `(q, plane_y)` along the light (every
    /// receiver that projects to `q` lies on it, sun_visibility.wesl `nvf_cloud_weather`), from where
    /// it enters the march's bent shell (`arch_above` 0) to where it leaves it (`arch_above` the
    /// slab's height), [`shell_crossing`], in [`MIN_STEPS`] to [`MAX_STEPS`] equal steps of path,
    /// each step's extinction at its middle times its length (midpoint rule), as the march's light
    /// taps step along a straight ray. The light's elevation held to a sine of [`LY_MIN`]
    /// ([`column_dir`]).
    pub fn column(&self, rg: &[Vec<[u8; 2]>], u: &CloudArchetypeUniform, q: Vec2, geom: &ColumnGeom) -> f32 {
        let dir = column_dir(geom.light);
        let t0 = shell_crossing(u, q, geom, dir, 0.0);
        let t1 = shell_crossing(u, q, geom, dir, u.domain.y.max(1.0));
        let ds = (t1 - t0).max(0.0) / geom.steps as f32;
        let mut tau = 0.0f32;
        for i in 0..geom.steps {
            let t = t0 + (i as f32 + 0.5) * ds;
            let pos = Vec3::new(q.x + dir.x * t, geom.plane_y + dir.y * t, q.y + dir.z * t);
            tau += self.cell_sigma(rg, u, pos, geom.cam_xz);
        }
        tau * ds
    }
}

/// The direction a column is traced along: the light (unit, toward it), its elevation's sine held
/// to at least [`LY_MIN`] with its bearing kept. With no bend the column is the first cut's
/// exactly for `L.y >= LY_MIN` only: under it (between the receivers' fade, 0.02, and 0.10) the
/// first cut took `L.xz / 0.10` as the tilt, this a unit vector's `0.995 / 0.10` on the same
/// bearing, a reach shorter by under 0.5 %.
pub fn column_dir(light: Vec3) -> Vec3 {
    let l = light.normalize_or(Vec3::Y);
    if l.y >= LY_MIN {
        return l;
    }
    let flat = Vec2::new(l.x, l.z).normalize_or(Vec2::X) * (1.0 - LY_MIN * LY_MIN).sqrt();
    Vec3::new(flat.x, LY_MIN, flat.y)
}

/// Where the line `(q, plane_y) + t dir` (`dir` unit, rising) is `target` over the march's bent
/// shell (`arch_above`: `y - floor + |xz - cam|^2 / 2R`): the path length `t` on its rising branch.
/// `arch_above` along the line is `A t^2 + B t + C`, `A = |dir.xz|^2 / 2R`, `B = dir.y + (q - cam)
/// . dir.xz / R`, `C = plane_y - floor + |q - cam|^2 / 2R`; the larger root in the form that holds
/// as `A` goes to 0 (no bend: `(floor + target - plane_y) / dir.y`). Where the line does not come
/// down to `target` on that branch, its lowest point.
pub fn shell_crossing(u: &CloudArchetypeUniform, q: Vec2, geom: &ColumnGeom, dir: Vec3, target: f32) -> f32 {
    let two_r = 2.0 * u.domain.z.max(1.0);
    let h = Vec2::new(dir.x, dir.z);
    let d0 = q - geom.cam_xz;
    let a = h.dot(h) / two_r;
    let b = dir.y + 2.0 * d0.dot(h) / two_r;
    let c = geom.plane_y - u.domain.x + d0.dot(d0) / two_r;
    let disc = b * b + 4.0 * a * (target - c);
    let denom = b + disc.max(0.0).sqrt();
    if disc < 0.0 || denom <= 1e-6 {
        return if a > 0.0 { -b / (2.0 * a) } else { 0.0 };
    }
    2.0 * (target - c) / denom
}

/// The cells' share of the density beside the deck at `above` over the floor for the deck's share
/// `w_deck` (`arch_sample_density`, `cell_w`): 1 at or under the deck cut, else
/// `(1 - w_deck)` times the cells' ease ([`cells_ease`], the ground map's too; `arch_cells_gain`)
/// times the base's blend, so none from the march's cell cutoff.
fn cells_share(w_deck: f32, above: f32) -> f32 {
    if w_deck <= DECK_CUT {
        return 1.0;
    }
    let cell_base_blend = mix(1.0, smoothstep(0.0, 2200.0, above), smoothstep(0.20, 0.55, w_deck));
    (1.0 - w_deck) * cells_ease(w_deck) * cell_base_blend
}

/// One cloud's edge and body terms (`arch_edge_terms`).
struct Edge {
    feather: f32,
    vapour: f32,
    toe: f32,
    dens: f32,
    carve: f32,
    warp: f32,
    mix_share: f32,
}

fn edge_terms(u: &CloudArchetypeUniform, uv: Vec2) -> Edge {
    let mut e = Edge { feather: u.lab9.x, vapour: u.lab9.y.max(0.0), toe: u.lab9.z.max(0.02), dens: 1.0, carve: 0.0, warp: 1.0, mix_share: u.lab11.x };
    if u.lab14 != Vec4::ZERO {
        let cw = cloud_vars(uv, u.lab15, 1);
        let cm = if u.lab14.w > 0.0 { cloud_vars(uv, u.lab15, 2)[0] } else { 0.0 };
        let [dens, carve, warp, mix_share] = cloud_body_terms(u.lab11, u.lab14, cw, cm);
        (e.dens, e.carve, e.warp) = (dens, carve, warp);
        // Without varmix the share is `shapemix` (the march clamps it where it reads it).
        if u.lab14.w > 0.0 {
            e.mix_share = mix_share;
        }
    }
    if u.lab12 != Vec4::ZERO {
        let [feather, _, toe] = cloud_edge_terms(u.lab9, u.lab12, cloud_vars(uv, u.lab15, 0));
        (e.feather, e.toe) = (feather, toe);
    }
    e
}

/// A column's geometry for one composition: the camera (the shell's bend is about it), the
/// receivers' plane (the published `plane_height`), the light (unit, toward it) and the samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnGeom {
    pub cam_xz: Vec2,
    pub plane_y: f32,
    pub light: Vec3,
    pub steps: u32,
}

/// The samples a column takes for a slab `h` high under a light whose elevation's sine is `ly`:
/// at most [`STEP_ALONG`] between two along the ground, [`MIN_STEPS`] to [`MAX_STEPS`].
pub fn steps_for(h: f32, ly: f32) -> u32 {
    let ly = ly.clamp(LY_MIN, 1.0);
    let cot = (1.0 - ly * ly).max(0.0).sqrt() / ly;
    let n = (h.max(0.0) * cot / STEP_ALONG).ceil();
    if n.is_finite() { (n as u32).clamp(MIN_STEPS, MAX_STEPS) } else { MAX_STEPS }
}

/// `v` wrapped into `-half..half` (`half` = `side / 2`).
fn wrap_signed(v: i64, side: i64) -> i64 {
    (v + side / 2).rem_euclid(side) - side / 2
}

/// A point's place on the maps' lattice (the region's anchor, [`region_anchor`], or any point of
/// the plane): its map coordinates `x inv_span + drift` (unwrapped) and, of the carved map's
/// texels, the one it lies in (wrapped into the map).
pub fn camera_texel(cam_xz: Vec2, u: &CloudArchetypeUniform) -> ([f64; 2], [i64; 2]) {
    let inv = f64::from(u.map_xform.z);
    let uv = [f64::from(cam_xz.x) * inv + f64::from(u.map_xform.x), f64::from(cam_xz.y) * inv + f64::from(u.map_xform.y)];
    let s = CARVE_SIDE as f64;
    (uv, uv.map(|c| ((c * s).floor() as i64).rem_euclid(CARVE_SIDE as i64)))
}

/// The point of the receivers' plane (Bevy x, z) the ground around the camera reads: a receiver at
/// `P` reads the map at `P.xz + L.xz (plane_y - P.y) / L.y` (sun_visibility.wesl
/// `nvf_cloud_weather`), here for `P` the camera `cam` (Bevy x, y, z), the light `light` (unit,
/// toward it) taken as the column takes it ([`column_dir`]: its elevation's sine held at
/// [`LY_MIN`], so the point stays within about ten heights of the camera), and `plane_y` the
/// published (raised) plane. Under [`LY_MIN`] the receivers do not hold the sine: the shadow is
/// still mostly there (their fade, `smoothstep(0.02, 0.10, sine)`, keeps 0.84 of it at 0.08), and
/// the ground at the camera reads `(cot_raw - cot_held) x height` beyond this point, out of the
/// region's full weight at a sine under about 0.084 at Default (0.095 at Highest): a known limit
/// (docs/design/cloud-ground-carve.md, "The region's anchor"). A camera at or above the plane (a
/// free or photo camera) takes the height from `ground_y`, the worldspace's ground reference, so
/// the region follows the ground under it rather than its own x, z. The carved region is centred
/// here, not on the camera's own x, z: under a low sun or a raised plane the ground at the camera
/// reads the map that far toward the sun.
pub fn region_anchor(cam: Vec3, light: Vec3, plane_y: f32, ground_y: f32) -> Vec2 {
    let dir = column_dir(light);
    let from = if cam.y < plane_y { cam.y } else { ground_y };
    let h = (plane_y - from).max(0.0);
    Vec2::new(cam.x, cam.z) + Vec2::new(dir.x, dir.z) * (h / dir.y)
}

/// The region's centre for an anchor ([`region_anchor`]) in texel `at` (wrapped) when the last one
/// was `last`: kept while the anchor is within [`RECENTRE`] texels of it on both axes, else the
/// anchor's texel; and whether it moved.
pub fn region_centre(at: [i64; 2], last: Option<[i64; 2]>) -> ([i64; 2], bool) {
    match last {
        Some(c) if (0..2).all(|k| wrap_signed(at[k] - c[k], CARVE_SIDE as i64).abs() <= i64::from(RECENTRE)) => (c, false),
        _ => (at, true),
    }
}

/// Everything one carved composition needs, owned (it runs on the compute pool).
pub struct CarveJob {
    pub envelope: std::sync::Arc<GroundEnvelope>,
    pub maps: CloudArchetypeCpuMaps,
    pub uniform: CloudArchetypeUniform,
    /// The region's anchor ([`region_anchor`], world x, z), its map coordinates (unwrapped,
    /// [`camera_texel`] of it) and the region's centre texel.
    pub anchor: Vec2,
    pub cam_uv: [f64; 2],
    pub centre: [i64; 2],
    pub geom: ColumnGeom,
    /// The region's side in texels ([`REGION`]; the tests take smaller ones).
    pub region: i32,
    pub workers: usize,
    /// The scale on the carved columns' optical depth ([`depth_scale`]: 1, the march's own).
    pub depth: f32,
}

/// A carved composition: the map's bytes ([`CARVE_SIDE`] a side, R8, 255 clear), the depth scale
/// it was made with ([`depth_scale`]), the region's mean transmittance of the envelope and of the
/// carve (every second texel each way), the samples a column took, the workers that composed it,
/// the time it took and whether there was anything to carve (no cloud column in the region:
/// `empty`, the envelope stays published).
#[derive(Clone, Debug)]
pub struct CarvedMap {
    pub bytes: Vec<u8>,
    pub depth: f32,
    pub mean_envelope: f32,
    pub mean_carved: f32,
    pub steps: u32,
    pub workers: usize,
    pub millis: f32,
    pub empty: bool,
}

/// The envelope's transmittance at map coordinates `uv` (its 512 map, bilinear, repeating).
fn envelope_at(env: &GroundEnvelope, uv: Vec2) -> f32 {
    taps_wrap(ARCHETYPE_SIZE as usize, uv).iter().map(|&(j, t)| t * f32::from(env.bytes[j])).sum::<f32>() / 255.0
}

/// The envelope's deck optical depth at `uv` (bilinear, repeating; 0 with no deck in play).
fn deck_at(env: &GroundEnvelope, uv: Vec2) -> f32 {
    if env.deck_opt.is_empty() {
        return 0.0;
    }
    taps_wrap(ARCHETYPE_SIZE as usize, uv).iter().map(|&(j, t)| t * env.deck_opt[j]).sum()
}

/// A texel's transmittance: the envelope's own law (`compose_ground_envelope`:
/// `clamp(exp(-tau clamp(opt, 0, 1.25)) inv_ref, 0, 1)`) with the deck's part as the envelope has it
/// and the carved column entering as its own transmittance, `opt = deck + depth tau_c / tau`, so
/// with no deck and no overcast lift `T = exp(-depth tau_c)`: at `depth` 1 the march's own column
/// transmittance, held at the envelope's floor (`exp(-tau 1.25)`, 0.012 in fair weather).
fn carved_t(env: &GroundEnvelope, deck: f32, tau_c: f32, depth: f32) -> f32 {
    let tau = env.tau.max(1e-3);
    let t = (-tau * (deck + depth * tau_c / tau).clamp(0.0, OPT_MAX)).exp().clamp(0.0, 1.0);
    (t * env.inv_ref).clamp(0.0, 1.0)
}

/// Compose the carved map: the envelope (its 512 map, bilinearly to [`CARVE_SIDE`]) everywhere;
/// in the region around the camera the deck's part plus the carved columns' own transmittance
/// ([`carved_t`] at the job's `depth`), blended into the envelope over [`BAND`] texels at its edge.
/// The region's mean is not held to the envelope's [design, round 2: the march's clouds cover less
/// of the ground than the envelope shades, so even black columns could not reach its mean
/// (logged: 0.820 against 0.758 with every carved column at the floor); both means are reported].
pub fn compose_carved(job: &CarveJob) -> CarvedMap {
    let start = std::time::Instant::now();
    let side = CARVE_SIDE;
    let inv_side = 1.0 / side as f32;
    let env = &*job.envelope;
    let carve = job.maps.carve.as_deref();
    let mut bytes = vec![255u8; side * side];
    // The envelope, everywhere.
    crate::cloud_archetypes::par_rows(&mut bytes, side, job.workers, |y, row| {
        let v = (y as f32 + 0.5) * inv_side;
        for (x, out) in row.iter_mut().enumerate() {
            let t = envelope_at(env, Vec2::new((x as f32 + 0.5) * inv_side, v));
            *out = (t.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    });
    let empty = |bytes: Vec<u8>| CarvedMap {
        bytes,
        depth: job.depth,
        mean_envelope: 0.0,
        mean_carved: 0.0,
        steps: job.geom.steps,
        workers: job.workers,
        millis: start.elapsed().as_secs_f32() * 1000.0,
        empty: true,
    };
    let Some(carve) = carve else { return empty(bytes) };
    // The region: per texel the envelope's transmittance, the deck's depth and the carved column.
    let r = job.region.max(2) as usize;
    let half = (r / 2) as i64;
    let span = f64::from(ARCHETYPE_WORLD_SPAN);
    let rg = &job.maps.rg[..];
    let mut cells = vec![[0.0f32; 3]; r * r];
    crate::cloud_archetypes::par_rows(&mut cells, r, job.workers, |row_i, row| {
        let oy = row_i as i64 - half;
        for (col, out) in row.iter_mut().enumerate() {
            let ox = col as i64 - half;
            let tx = job.centre[0] + ox;
            let ty = job.centre[1] + oy;
            // The texel's map coordinates and, from the anchor's, its place on the receivers' plane
            // (the anchor's own repeat of the map: the region is under half the map).
            let uv = Vec2::new(((tx.rem_euclid(side as i64)) as f32 + 0.5) * inv_side, ((ty.rem_euclid(side as i64)) as f32 + 0.5) * inv_side);
            let du = (tx as f64 + 0.5) / side as f64 - job.cam_uv[0];
            let dv = (ty as f64 + 0.5) / side as f64 - job.cam_uv[1];
            let (du, dv) = (du - du.round(), dv - dv.round());
            let q = job.anchor + Vec2::new((du * span) as f32, (dv * span) as f32);
            *out = [envelope_at(env, uv), deck_at(env, uv), carve.column(rg, &job.uniform, q, &job.geom)];
        }
    });
    if !cells.iter().any(|c| c[2] > 1e-9) {
        return empty(bytes);
    }
    // The region's means, the envelope's and the carve's (every second texel each way).
    let (mut mean_envelope, mut mean_carved, mut n) = (0.0f32, 0.0f32, 0usize);
    for y in (0..r).step_by(2) {
        for x in (0..r).step_by(2) {
            let c = cells[y * r + x];
            mean_envelope += c[0];
            mean_carved += carved_t(env, c[1], c[2], job.depth);
            n += 1;
        }
    }
    mean_envelope /= n.max(1) as f32;
    mean_carved /= n.max(1) as f32;
    // The region into the map, blended into the envelope at its edge.
    for y in 0..r {
        for x in 0..r {
            let c = cells[y * r + x];
            let (ox, oy) = (x as f32 - half as f32 + 0.5, y as f32 - half as f32 + 0.5);
            let edge = half as f32 - ox.abs().max(oy.abs());
            let w = smoothstep(0.0, BAND, edge);
            let t = mix(c[0], carved_t(env, c[1], c[2], job.depth), w);
            let tx = (job.centre[0] + x as i64 - half).rem_euclid(side as i64) as usize;
            let ty = (job.centre[1] + y as i64 - half).rem_euclid(side as i64) as usize;
            bytes[ty * side + tx] = (t.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    CarvedMap {
        bytes,
        depth: job.depth,
        mean_envelope,
        mean_carved,
        steps: job.geom.steps,
        workers: job.workers,
        millis: start.elapsed().as_secs_f32() * 1000.0,
        empty: false,
    }
}

/// Worker threads for a carved composition: half the machine's, one to four [design: it runs
/// beside the game's own threads every 2 s].
pub fn carve_workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4)
}

/// When the carved map is composed (cloud_shadows.rs keeps one beside the envelope's schedule).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct CarveSchedule {
    /// The image holds a carved map for the clouds as they are (since the last reset).
    pub ready: bool,
    /// The epoch the composition in flight was started in. A reset begins a new epoch and keeps
    /// what is in flight: a composition is one synchronous block on the compute pool that dropping
    /// its task cannot stop, so it runs to its end, nothing else starts meanwhile (one at a time),
    /// and it is discarded when it lands ([`Self::landed`]).
    in_flight: Option<u32>,
    epoch: u32,
    /// The march's uniform of this frame is from before the last reset: it is set in `PostUpdate`
    /// (cloud_archetypes.rs `update_cloud_archetype_uniform`), so on the frame the clouds snap the
    /// one read in `Update` is still the old weather's, place's or clock's. Nothing starts until
    /// the next frame ([`Self::new_frame`]).
    stale_uniform: bool,
    started_at: Option<f64>,
    /// The envelope generation the last composition started from.
    env_gen: Option<u64>,
    /// The region's centre (wrapped texel) of the last composition.
    pub centre: Option<[i64; 2]>,
}

impl CarveSchedule {
    /// Forget the map (a snap, the archetype march stopping, nothing to carve): a new epoch, so a
    /// composition in flight is discarded when it lands, and nothing starts this frame.
    pub fn reset(&mut self) {
        *self = Self { in_flight: self.in_flight, epoch: self.epoch.wrapping_add(1), stale_uniform: true, ..Self::default() };
    }

    /// A new frame: the march's uniform read now was set after any reset of an earlier frame.
    pub fn new_frame(&mut self) {
        self.stale_uniform = false;
    }

    /// Whether to start a composition now (`now` real seconds) from envelope generation `env_gen`,
    /// the camera's region having `moved`, the job's other inputs (the march's uniform, the
    /// column's geometry) `unchanged` since the last start: never while one is in flight (also
    /// one of an epoch gone by) or on the frame of a reset; the first after a reset at once
    /// (the frame after); a new envelope or a moved region [`CARVE_FOLLOW_SECS`] after the last
    /// start; nothing when every input is the last composition's (a frozen scroll clock with the
    /// camera and the sun still: it would compose the same map); else every [`CARVE_SECS`], also
    /// after one that found nothing to carve; never sooner than `GROUND_RECOMPOSE_SECS` after the
    /// last start.
    pub fn due(&self, env_gen: u64, now: f64, moved: bool, unchanged: bool) -> bool {
        if self.in_flight.is_some() || self.stale_uniform {
            return false;
        }
        let Some(last_gen) = self.env_gen else { return true };
        let new_envelope = last_gen != env_gen;
        if unchanged && !new_envelope && !moved {
            return false;
        }
        let since = self.started_at.map_or(f64::INFINITY, |t| now - t);
        let wait = if new_envelope || moved { CARVE_FOLLOW_SECS } else { CARVE_SECS };
        since >= wait.max(crate::cloud_shadows::GROUND_RECOMPOSE_SECS)
    }

    pub fn started(&mut self, env_gen: u64, now: f64, centre: [i64; 2]) {
        (self.in_flight, self.started_at, self.env_gen, self.centre) = (Some(self.epoch), Some(now), Some(env_gen), Some(centre));
    }

    /// The composition in flight landed: whether it is of this epoch (else it is for terms gone by
    /// and is discarded). The image holds one of this epoch unless there was nothing to carve.
    pub fn landed(&mut self, carved: bool) -> bool {
        let fresh = self.in_flight.take() == Some(self.epoch);
        if fresh {
            self.ready = carved;
        }
        fresh
    }
}

/// Whether the sun is high enough for the ground to show a cloud shadow: the receivers fade it out
/// to nothing at a sine of [`crate::sun_visibility::CLOUD_FADE_FROM`] (sun_visibility.wesl
/// `nvf_cloud_weather`), so under it no carved map is composed.
pub fn sun_casts(light_y: f32) -> bool {
    light_y > crate::sun_visibility::CLOUD_FADE_FROM
}

/// Which ground map the archetype march's shadows take (`NVF_PLAY_DEBUG_CLOUD_GROUND`, dev-aids
/// builds only): the carved one (default) or the envelope alone, for before/after stills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundMode {
    Carved,
    Envelope,
}

/// The aid's value: `envelope` (any case, spaces trimmed) the envelope alone; anything else, or
/// none, carved.
pub fn parse_ground_mode(text: Option<&str>) -> GroundMode {
    if text.is_some_and(|t| t.trim().eq_ignore_ascii_case("envelope")) { GroundMode::Envelope } else { GroundMode::Carved }
}

/// [`GroundMode`] of this run (read once; logged when the aid asks for the envelope).
pub fn ground_mode() -> GroundMode {
    static MODE: std::sync::OnceLock<GroundMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = parse_ground_mode(crate::dev_aids::var("NVF_PLAY_DEBUG_CLOUD_GROUND").as_deref());
        if mode == GroundMode::Envelope {
            info!("cloud shadows: the archetype ground map is the envelope alone (NVF_PLAY_DEBUG_CLOUD_GROUND=envelope)");
        }
        mode
    })
}

/// The aid's strength (`NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH`, 0..1): `None` unset or not a finite
/// number.
pub fn parse_ground_strength(text: Option<&str>) -> Option<f32> {
    text.and_then(|t| t.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
}

/// The archetype ground map's strength: the aid's (dev-aids builds only; logged once) or
/// [`ARCHETYPE_STRENGTH`] (0.8; the flat layers keep their own 0.6).
pub fn archetype_strength() -> f32 {
    static AID: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let aid = *AID.get_or_init(|| {
        let v = parse_ground_strength(crate::dev_aids::var("NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH").as_deref());
        if let Some(v) = v {
            info!("cloud shadows: the archetype ground map's strength {v:.2} (NVF_PLAY_DEBUG_CLOUD_GROUND_STRENGTH; the flat layers keep theirs)");
        }
        v
    });
    aid.unwrap_or(ARCHETYPE_STRENGTH)
}

/// The aid's depth scale (`NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH`, held to 0.25..4): `None` unset or
/// not a finite number.
pub fn parse_ground_depth(text: Option<&str>) -> Option<f32> {
    text.and_then(|t| t.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(DEPTH_MIN, DEPTH_MAX))
}

/// The scale on the carved columns' optical depth: 1, the march's own column transmittance
/// [design, round 2: the ground sees what the drawn cloud lets through; a scale chosen to match the
/// envelope's mean ran to its cap and still did not reach it], or the aid's in a dev-aids build
/// (thicker or thinner patches for a ladder; logged once).
pub fn depth_scale() -> f32 {
    static AID: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let aid = *AID.get_or_init(|| {
        let v = parse_ground_depth(crate::dev_aids::var("NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH").as_deref());
        if let Some(v) = v {
            info!("cloud shadows: the carved ground map's depth scale {v:.2} (NVF_PLAY_DEBUG_CLOUD_GROUND_DEPTH; 1 the march's own)");
        }
        v
    });
    aid.unwrap_or(1.0)
}

/// Composition times of one kind of ground map: how many, their sum and the worst (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ComposeTimes {
    pub count: u32,
    pub total_ms: f64,
    pub worst_ms: f32,
}

impl ComposeTimes {
    /// Count one of `ms`; whether it is the run's first.
    pub fn add(&mut self, ms: f32) -> bool {
        self.count += 1;
        self.total_ms += f64::from(ms);
        self.worst_ms = self.worst_ms.max(ms);
        self.count == 1
    }

    pub fn mean_ms(&self) -> f64 {
        if self.count == 0 { 0.0 } else { self.total_ms / f64::from(self.count) }
    }
}

/// The archetype ground maps' composition times this run (the envelope's, the carved one's and
/// the carved compositions that found nothing to carve in the region), summed up at exit
/// ([`report_ground_compose`]) [the maintainer's review of #7861 asked for the compose time].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct GroundComposeStats {
    pub envelope: ComposeTimes,
    pub carved: ComposeTimes,
    pub empty: ComposeTimes,
}

/// The exit summary line after `run_secs` of real time, or `None` when no map was composed. The
/// carved maps' rate is per minute of the run's real time (its loading included).
pub fn summary_line(s: &GroundComposeStats, run_secs: f64) -> Option<String> {
    if s.envelope.count == 0 && s.carved.count == 0 && s.empty.count == 0 {
        return None;
    }
    let per_minute = if run_secs > 0.0 { f64::from(s.carved.count) * 60.0 / run_secs } else { 0.0 };
    Some(format!(
        "cloud shadows: ground map summary: envelope {} composed, mean {:.1} ms, worst {:.1} ms; carved {} composed ({:.1} a minute over {:.0} s), mean {:.1} ms, worst {:.1} ms; {} with nothing to carve, mean {:.1} ms",
        s.envelope.count,
        s.envelope.mean_ms(),
        s.envelope.worst_ms,
        s.carved.count,
        per_minute,
        run_secs,
        s.carved.mean_ms(),
        s.carved.worst_ms,
        s.empty.count,
        s.empty.mean_ms()
    ))
}

/// At exit: one line with the compositions' count, mean and worst time of each kind.
pub fn report_ground_compose(mut exit: MessageReader<AppExit>, stats: Res<GroundComposeStats>, real: Res<Time<Real>>) {
    if exit.read().next().is_some() {
        if let Some(line) = summary_line(&stats, real.elapsed_secs_f64()) {
            info!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A uniform with every LAB term off and simple values: fair weather alone, threshold 0.7 over
    /// a window of 0.3, tops at half the slab, carve 0.8, the detail's means 0.3, 4 stops, density
    /// 0.002, the slab 20,000 units over a floor at 10,000, no bend to speak of.
    fn plain_uniform() -> CloudArchetypeUniform {
        CloudArchetypeUniform {
            weights: Vec4::new(1.0, 0.0, 0.0, 0.0),
            map_xform: Vec4::new(0.0, 0.0, 1.0 / ARCHETYPE_WORLD_SPAN, 0.25),
            domain: Vec4::new(10_000.0, 20_000.0, 1.0e12, 620_000.0),
            light_dir: Vec4::new(0.0, 1.0, 0.0, 1.0),
            ground_bounce: Vec4::new(0.0, 0.0, 0.0, 0.002),
            shape: Vec4::new(1.0, 0.7, 0.3, 0.06),
            shape2: Vec4::new(0.5, 0.5, 0.5, 0.5),
            carve: Vec4::new(0.8, 0.3, 0.3, 4.0),
            lab1: Vec4::new(1.0, 0.0, 0.0, 0.0),
            lab8: Vec4::new(1.0, 1.0, 0.0, 0.0),
            lab9: Vec4::new(0.0, 0.0, 0.1, 0.0),
            ..Default::default()
        }
    }

    /// Maps of one value: P 230, V 128 on the fair and broken layers.
    fn plain_maps() -> Vec<Vec<[u8; 2]>> {
        let n = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
        vec![vec![[230, 128]; n]; 4]
    }

    /// The mirror against a column worked by hand (the steps of `arch_density_cells` with
    /// `detailed` false, every LAB term off). P = 230/255 = 0.901961, so `d_cap` =
    /// (0.901961 - 0.7) / 0.3 = 0.673203; V = regime = 128/255 = 0.501961, so the top is 0.5 x
    /// mix(0.84, 1.18, 0.501961) = 0.505333 and at 5,000 units up (h 0.25) `h_local` = 0.494723;
    /// the LUT at 0 (no raise: `d_prof` = `d_cap`; softness 1; no wisp); the lip 0 at 5,000 units.
    /// The shape noise 102/255 = 0.4: `c_s` = 0.32, `raw1` = 0.353203 / 0.68 = 0.519416; `f_bil`
    /// 0.915533, the detail's mean 0.3, `c_d` = 0.6 x 0.3 x 1.6 = 0.288, `s2` = 0.231416; the
    /// edge 0.45, `s3` = 0.514258; `core_w` = smoothstep(0.25, 0.9, s3) = 0.361460, `core_mod` =
    /// 1 + 0.114 x 0.361460 = 1.041206 (1.5 - 0.224 - 0.162 = 1.114); the base's ramp 1,132 units,
    /// passed; the toe passed; 2^(-4 x 0.485742) = 0.260081. sigma = 0.002 x 0.260081 x 1.041206
    /// = 5.41597e-4.
    #[test]
    fn the_cell_density_matches_a_column_worked_by_hand() {
        let inputs = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 102);
        let (u, rg) = (plain_uniform(), plain_maps());
        let far = Vec2::splat(1.0e6);
        let sigma = inputs.cell_sigma(&rg, &u, Vec3::new(0.0, 15_000.0, 0.0), far);
        assert!((sigma - 5.41597e-4).abs() < 5.41597e-7, "{sigma}");
        // Steps 3 to 5 are the tests' older mirror (`cell_extinction_share`) times `core_mod`.
        let e = crate::cloud_archetypes::EdgeLab::OFF;
        let share = crate::cloud_archetypes::cell_extinction_share(0.673203, 1.0, 0.4, 0.8, [0.3; 4], 0.0, 128.0 / 255.0, 0.45, 4.0, 1.6, 0.0, &e, 1.0, [0.0; 3], [0.0; 3]);
        assert!((sigma - 0.002 * share * 1.041206).abs() < 1e-6, "{sigma} against {share}");
        // A shape noise of 1 carves the column away (raw1 = -0.634); outside the slab, nothing.
        let carved = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 255);
        assert_eq!(carved.cell_sigma(&rg, &u, Vec3::new(0.0, 15_000.0, 0.0), far), 0.0);
        assert_eq!(inputs.cell_sigma(&rg, &u, Vec3::new(0.0, 9_000.0, 0.0), far), 0.0);
        assert_eq!(inputs.cell_sigma(&rg, &u, Vec3::new(0.0, 31_000.0, 0.0), far), 0.0);
        // Under its top only: h_local 1 at 10,106.7 units up.
        assert_eq!(inputs.cell_sigma(&rg, &u, Vec3::new(0.0, 20_200.0, 0.0), far), 0.0);
        // A deck alone: no cells.
        let deck = CloudArchetypeUniform { weights: Vec4::new(0.0, 0.0, 1.0, 0.0), ..u };
        assert_eq!(inputs.cell_sigma(&rg, &deck, Vec3::new(0.0, 15_000.0, 0.0), far), 0.0);
    }

    /// The column: 8 samples 2,500 units apart; the four under the top (1,250 to 8,750 units up)
    /// each the hand-worked 5.41597e-4 (the lip and the base's ramp passed, the LUT and the maps
    /// flat), so straight up the depth is 4 x 5.41597e-4 x 2,500 = 5.41597; a light at 30 degrees
    /// over a flat field crosses twice the path, so twice the depth.
    #[test]
    fn a_column_integrates_along_the_light() {
        let inputs = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 102);
        let (u, rg) = (plain_uniform(), plain_maps());
        let geom = ColumnGeom { cam_xz: Vec2::splat(1.0e6), plane_y: 10_000.0, light: Vec3::Y, steps: 8 };
        let up = inputs.column(&rg, &u, Vec2::ZERO, &geom);
        assert!((up - 5.41597).abs() < 5e-3, "{up}");
        let slant = ColumnGeom { light: Vec3::new(0.0, 0.5, -(0.75f32).sqrt()), ..geom };
        let tilted = inputs.column(&rg, &u, Vec2::ZERO, &slant);
        assert!((tilted - 2.0 * up).abs() < 1e-2, "{tilted} against {up}");
        // The samples: 8 at a high sun, up to 16 at a low one, at most 4,096 units apart.
        assert_eq!(steps_for(26_000.0, 1.0), MIN_STEPS);
        assert_eq!(steps_for(26_000.0, 0.5), 11);
        assert_eq!(steps_for(26_000.0, 0.2), MAX_STEPS);
        assert_eq!(steps_for(26_000.0, 0.0), MAX_STEPS);
    }

    /// The tilt's direction: one strip of cloud (the fair layer's P 230 over the map's texel
    /// columns 0 to 7, world x 0 to 4,375 less the tops' lean, nothing elsewhere) under a sun to
    /// +x at a sine of 0.8. The ray from a ground point climbs toward +x (0.75 units a unit up),
    /// so the strip's shadow falls on its side away from the sun: a point 4,000 units to -x is
    /// shaded (its ray reaches the strip about 6,000 units up), one 6,000 units to +x is not (a
    /// flipped tilt would shade it, none would leave the -x point lit).
    #[test]
    fn a_cloud_shades_the_ground_away_from_the_sun() {
        let inputs = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 102);
        let u = plain_uniform();
        let side = ARCHETYPE_SIZE as usize;
        let mut rg = plain_maps();
        for layer in &mut rg {
            for (j, px) in layer.iter_mut().enumerate() {
                if j % side >= 8 {
                    *px = [0, 128];
                }
            }
        }
        let geom = ColumnGeom { cam_xz: Vec2::splat(1.0e6), plane_y: 10_000.0, light: Vec3::new(0.6, 0.8, 0.0), steps: 8 };
        let away = inputs.column(&rg, &u, Vec2::new(-4_000.0, 1_000.0), &geom);
        let toward = inputs.column(&rg, &u, Vec2::new(6_000.0, 1_000.0), &geom);
        assert!(away > 0.5, "the shadow away from the sun: {away}");
        assert_eq!(toward, 0.0, "nothing on the sun's side");
        // Straight up, the strip shades what is under it only.
        let up = ColumnGeom { light: Vec3::Y, ..geom };
        assert!(inputs.column(&rg, &u, Vec2::new(1_000.0, 1_000.0), &up) > 0.5);
        assert_eq!(inputs.column(&rg, &u, Vec2::new(-4_000.0, 1_000.0), &up), 0.0);
    }

    /// Cloud height (#8151) merged in: with the row above Default the march's slab (its floor
    /// `domain.x` and the bend's radius `domain.z`, cloud_archetypes.rs `archetype_plane`) and the
    /// plane the carved columns are traced from (the published plane, cloud_shadows.rs
    /// `archetype_shadow_plane`) rise together. The strip of `a_cloud_shades_the_ground_away_from_the_sun`
    /// under the same sun, the camera at the origin (a real bend), raised by High's 10,000 units:
    /// - in the plane's coordinates the column is the one of before (the same cells over the same
    ///   point, the bend's change a few units here), so the map is re-placed on the raised plane
    ///   without a recompose during the row's ease;
    /// - on the ground the shadow moves away from the sun by the raise times the light's cotangent:
    ///   the receiver that projects onto the raised plane at that point reads what the march's own
    ///   ray from it meets in the raised slab, and the receiver under the old plane's shadow is clear
    ///   (what an un-raised plane under the raised clouds would have shaded);
    /// - the job's inputs change with the raise, so a height change counts for a recompose;
    /// - the override hands the carve the raised plane and publishes the same one.
    #[test]
    fn the_carve_follows_the_cloud_height_row() {
        use crate::cloud_archetypes::archetype_plane;
        use crate::cloud_shadows::{archetype_shadow_plane, projected_uv, PLANE_ABOVE_GROUND};
        let inputs = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 102);
        let side = ARCHETYPE_SIZE as usize;
        let mut rg = plain_maps();
        for layer in &mut rg {
            for (j, px) in layer.iter_mut().enumerate() {
                if j % side >= 8 {
                    *px = [0, 128];
                }
            }
        }
        let (cover_plane, lift) = (10_000.0f32, 0.0f32);
        let raise = crate::cloud_height::raise_for(crate::cloud_height::CHOICES[1].1, PLANE_ABOVE_GROUND);
        assert_eq!(raise, 10_000.0, "High raises the base by half the plane's height");
        let at = |r: f32| {
            let p = archetype_plane(cover_plane, PLANE_ABOVE_GROUND, lift, r);
            let u = CloudArchetypeUniform { domain: Vec4::new(p.plane_height, 20_000.0, p.shell_radius, 620_000.0), ..plain_uniform() };
            let light = Vec3::new(0.6, 0.8, 0.0);
            let geom = ColumnGeom { cam_xz: Vec2::ZERO, plane_y: archetype_shadow_plane(cover_plane, lift, r), light, steps: steps_for(u.domain.y, light.y) };
            assert_eq!(geom.plane_y, u.domain.x, "the plane traced from is the slab's floor at the camera");
            (u, geom)
        };
        let (u0, g0) = at(0.0);
        let (u1, g1) = at(raise);
        assert_eq!((g0.plane_y, g1.plane_y), (10_000.0, 20_000.0));
        let q = Vec2::new(-4_000.0, 1_000.0);
        let before = inputs.column(&rg, &u0, q, &g0);
        let raised = inputs.column(&rg, &u1, q, &g1);
        assert!(before > 0.5, "the strip's shadow at the point: {before}");
        assert!((raised - before).abs() <= 0.01 * before, "the same column in the plane's coordinates: {raised} against {before}");
        // On the ground (y 0): the receiver that reads the point through the raised plane, 0.75 x
        // 20,000 to -x, against the march's ray from it (a column traced from the receiver itself).
        let to_light = g1.light;
        let lit_from = |plane: f32| Vec3::new(q.x - 0.75 * plane, 0.0, q.y);
        let p1 = lit_from(g1.plane_y);
        let hit = projected_uv(p1, to_light, g1.plane_y, Vec2::ONE, Vec2::ZERO).expect("under the plane");
        assert!((hit - q).length() < 0.5, "the receiver projects onto the point: {hit}");
        let ray = inputs.column(&rg, &u1, Vec2::new(p1.x, p1.z), &ColumnGeom { plane_y: p1.y, ..g1 });
        assert!((ray - raised).abs() <= 1e-3 * (1.0 + raised), "the carved column is the receiver's own ray: {raised} against {ray}");
        // The receiver under the un-raised plane's shadow (7,500 units nearer the sun): its ray
        // passes under the raised strip.
        let p0 = lit_from(g0.plane_y);
        let old = inputs.column(&rg, &u1, Vec2::new(p0.x, p0.z), &ColumnGeom { plane_y: p0.y, ..g1 });
        assert!(old < 0.5 * raised, "the old place is clear under the raised clouds: {old} against {raised}");
        // A height change is new input for the carve (`CarveSchedule::due`'s `unchanged`).
        assert_ne!((u0, g0), (u1, g1));
        let src = include_str!("cloud_shadows.rs").replace('\r', "");
        let body = &src[src.find("pub(crate) fn override_archetype_cloud_shadows(").expect("the override")..];
        let body = &body[..body.find("\n}\n").expect("its end")];
        assert!(body.contains("let plane_height = archetype_shadow_plane(base_plane, total_lift, raise);"), "the raised plane");
        assert!(body.contains("carve_ground(&mut cache, &archetypes, uniform, cam_pos, plane_height,"), "handed to the carve");
        assert!(body.contains("        plane_height,\n"), "and published");
        assert!(!body.contains("base_plane + total_lift"), "no un-raised plane left");
    }

    /// The column follows the straight ray through the bent shell: where it enters and leaves the
    /// slab `arch_above` is 0 and the slab's height on the ray itself (the old placement moved the
    /// samples off the ray by the shell's drop times the tilt: about 5,800 units 70,000 from the
    /// camera at a sine of 0.10); with no bend the crossing is `(floor + target - plane) / L.y`.
    #[test]
    fn the_column_crosses_the_bent_shell_on_its_ray() {
        let u = CloudArchetypeUniform { domain: Vec4::new(24_000.0, 26_000.0, 4.2e6, 620_000.0), ..plain_uniform() };
        let light = Vec3::new(0.98, 0.2, 0.0).normalize();
        let geom = ColumnGeom { cam_xz: Vec2::ZERO, plane_y: 24_000.0, light, steps: 16 };
        let above = |q: Vec2, t: f32| {
            let p = Vec3::new(q.x + light.x * t, geom.plane_y + light.y * t, q.y + light.z * t);
            p.y - u.domain.x + Vec2::new(p.x, p.z).length_squared() / (2.0 * u.domain.z)
        };
        for q in [Vec2::new(70_000.0, 0.0), Vec2::new(-70_000.0, 20_000.0), Vec2::new(0.0, -70_000.0)] {
            let dir = column_dir(light);
            let (t0, t1) = (shell_crossing(&u, q, &geom, dir, 0.0), shell_crossing(&u, q, &geom, dir, 26_000.0));
            assert!(above(q, t0).abs() < 1.0, "enters at the floor: {} at {q}", above(q, t0));
            assert!((above(q, t1) - 26_000.0).abs() < 1.0, "leaves at the top: {} at {q}", above(q, t1));
            assert!(t1 > t0);
        }
        let flat = CloudArchetypeUniform { domain: Vec4::new(24_000.0, 26_000.0, 1.0e12, 620_000.0), ..u };
        let t = shell_crossing(&flat, Vec2::new(70_000.0, 0.0), &geom, light, 13_000.0);
        assert!((t - 13_000.0 / light.y).abs() < 1.0, "{t}");
        // The light held to a sine of LY_MIN, its bearing kept, still a unit vector.
        let low = column_dir(Vec3::new(0.0, 0.05, -1.0));
        assert!((low.y - LY_MIN).abs() < 1e-6 && low.x.abs() < 1e-6 && low.z < 0.0 && (low.length() - 1.0).abs() < 1e-5);
        assert_eq!(column_dir(Vec3::Y), Vec3::Y);
    }

    /// The column's samples lie on the ray under a real bend. A thin layer (tops at 0.30 of a
    /// 4,000-unit slab: about 1,210 units over the shell's floor, its density mostly 500 to 1,200
    /// up) in one strip of the map (texel columns 183 to 186: world x 100,078 to 102,266, less the
    /// tops' lean of about 790 at 750 up), the camera at the origin, a shell of radius 1e6: the
    /// floor there has dropped about 5,100 units, so the layer lies about 4,300 units under the
    /// receivers' plane. The ray toward a sun to +x (0.75 along a unit up) meets it `0.75 x 4,300`
    /// to -x of `q`: the shade falls about 3,260 units to +x of the strip (q about 103,700). The
    /// first cut moved its samples by the height over the plane (750 up: 560 to +x), so it shaded
    /// about 560 units to -x of the strip (q about 99,800) and left 103,700 lit. With no bend both
    /// shade the second place.
    #[test]
    fn the_column_samples_on_its_ray_under_a_bend() {
        let inputs = CarveInputs::constant(128, [0, 0, 0, 0], [128, 128], 102);
        let bent = CloudArchetypeUniform { domain: Vec4::new(10_000.0, 4_000.0, 1.0e6, 620_000.0), shape2: Vec4::new(0.3, 0.3, 0.5, 0.5), ..plain_uniform() };
        let side = ARCHETYPE_SIZE as usize;
        let mut rg = plain_maps();
        for layer in &mut rg {
            for (j, px) in layer.iter_mut().enumerate() {
                if !(183..=186).contains(&(j % side)) {
                    *px = [0, 128];
                }
            }
        }
        let geom = ColumnGeom { cam_xz: Vec2::ZERO, plane_y: 10_000.0, light: Vec3::new(0.6, 0.8, 0.0), steps: 8 };
        let on_ray = inputs.column(&rg, &bent, Vec2::new(103_700.0, 0.0), &geom);
        let off_ray = inputs.column(&rg, &bent, Vec2::new(99_800.0, 0.0), &geom);
        assert!(on_ray > 0.05, "the shade where the ray meets the dropped layer: {on_ray}");
        assert_eq!(off_ray, 0.0, "none where the first cut put it");
        let flat = CloudArchetypeUniform { domain: Vec4::new(10_000.0, 4_000.0, 1.0e12, 620_000.0), ..bent };
        assert!(inputs.column(&rg, &flat, Vec2::new(99_800.0, 0.0), &geom) > 0.05, "no bend: under the strip, shifted by the height");
        assert_eq!(inputs.column(&rg, &flat, Vec2::new(103_700.0, 0.0), &geom), 0.0);
    }

    /// The march's lines the mirror follows, read from its source: a change there must come here.
    #[test]
    fn the_mirror_follows_the_marchs_lines() {
        let march = include_str!("cloud_archetype_march.wesl");
        for line in [
            "const ARCH_INV_SHAPE: f32 = 1.0 / 32768.0;",
            "let lean = vec2<f32>(1.0, 0.55) * (4200.0 * h_norm);",
            "let bulge = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pos.xz * 0.6 + pos.y * vec2<f32>(0.9, -0.7) + vc_arch.wind.xy) * (1.0 / 49152.0), 2.0 + map_mip).rg * 2.0 - 1.0;",
            "let map_xz = pos.xz + lean + bulge * (3200.0 * vc_arch.lab1.w * smoothstep(0.0, 0.25, h_norm));",
            "let p_b = clamp(0.5 + (pv.x - 0.5) * vc_arch.shape.x, 0.0, 1.0);",
            "let d_hi = (p_b - thr) * inv_w + 0.35 * clamp(vc_arch.lab17.x, 0.0, 1.0) + 0.55 * clamp(vc_arch.lab17.y, 0.0, 1.0) + 1e-3;",
            "let top = clamp(mix(vc_arch.shape2.x, vc_arch.shape2.y, vig) * mix(0.84, 1.18, regime) * form.y, 0.06, 1.0);",
            "let row = clamp(mix(vc_arch.shape2.z, vc_arch.shape2.w, vig) + (regime - 0.5) * 0.44, 0.0, 1.0);",
            "let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_local, (4.5 + row * 3.0) / 8.0), 0.0);",
            "let d_prof = min(d_cap - (1.0 - thr) * inv_w * max(lut.r, 0.55 * lip * lip) - close_k * lut.r, 1.0);",
            "let z_soft = max(0.35 + 1.4 * lut.g, 1.0);",
            "let adv = vec3<f32>(vc_arch.wind.x + lean.x, -vc_arch.sun_color.w * 18.0, vc_arch.wind.y + lean.y);",
            "shape_pos += vec3<f32>(bulge.x, 0.0, bulge.y) * (vc_arch.lab10.w * edge.warp);",
            "let mix_k = clamp(edge.mix_share, 0.0, 1.0) * smoothstep(0.25, 0.75, regime);",
            "let carve_k = max(1.0 + vc_arch.lab10.z * mix(2.0 * regime - 1.0, edge.carve, vc_arch.lab14.y), 0.2);",
            "let c_s = vc_arch.carve.x * carve_k * n_s;",
            "let raw1 = (d_prof - c_s) / max(z_soft - c_s, ARCH_RAMP_FLOOR);",
            "let f_bil = clamp(0.5 + 0.8 * s1 - 1.2 * wisp, 0.0, 1.0);",
            "var n_d = mix(vc_arch.carve.y, vc_arch.carve.z, f_bil);",
            "let c_d = mix(0.60, 0.80, wisp) * n_d * (ARCH_DETAIL_GAIN * vc_arch.lab1.x);",
            "s2raw = (s2raw - c_d) / max(1.0 - vc_arch.lab5.z * c_d, 0.25);",
            "let s3 = clamp((s2raw + vapour * z_c) / (z_c * (1.0 + vapour)), 0.0, 1.0);",
            "let core_mod = mix(1.0, clamp(1.50 - 0.56 * n_s - 0.54 * n_d_billow, 0.34, 1.42), core_w);",
            "let base_ramp = mix(420.0, 2200.0, n_s);",
            "* smoothstep(0.0, edge.toe, s3) * smoothstep(0.0, base_ramp, above_c) * edge.dens * arch_thin_keep(d_cap);",
            "let cell_base_blend = mix(1.0, smoothstep(0.0, 2200.0, above_mix), smoothstep(0.20, 0.55, w_deck));",
            "const ARCH_DECK_CUT: f32 = 0.005;",
            "if w_deck <= ARCH_DECK_CUT {",
            "const ARCH_CELLS_FULL: f32 = 0.88;",
            "const ARCH_CELLS_CUT: f32 = 0.95;",
            "return (1.0 - w_deck) * (1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck));",
            "if w_deck >= ARCH_CELLS_CUT {",
            "let cell_w = arch_cells_gain(w_deck) * cell_base_blend;",
            "if cell_w > 1e-4 {",
            "let part_cells = cell_w * cells.x;",
        ] {
            assert!(march.contains(line), "the march no longer has: {line}");
        }
        // The deck's share `cell_sigma` takes as `w_deck`, and the deck cut it returns the cells
        // whole under.
        let share = &march[march.find("fn arch_deck_share() -> f32 {").expect("arch_deck_share")..];
        let share = &share[..share.find('}').expect("its end")];
        assert!(share.contains("return clamp(vc_arch.weights.z + vc_arch.weights.w, 0.0, 1.0);"), "{share}");
        assert_eq!(DECK_CUT, 0.005);
        // The far taps take the detail at its means: the lookup only when `detailed`.
        assert!(march.contains("if detailed && detail_mip < 4.5 {"));
        assert!(include_str!("cloud_shadow_field.wesl").contains("let ly = max(ldir.y, 0.10);"), "LY_MIN is the shadow field's");
    }

    /// A texel's transmittance: the carved column's own `exp(-depth tau_c)` with no deck and no
    /// lift, floored at the envelope's `exp(-tau 1.25)`; the deck's part adds as the envelope's.
    #[test]
    fn a_texel_takes_the_columns_own_transmittance() {
        let env = GroundEnvelope { bytes: Vec::new(), deck_opt: Vec::new(), tau: 3.55, inv_ref: 1.0 };
        assert!((carved_t(&env, 0.0, 1.0, 1.0) - (-1.0f32).exp()).abs() < 1e-6);
        assert!((carved_t(&env, 0.0, 0.5, 2.0) - (-1.0f32).exp()).abs() < 1e-6, "the depth scale");
        assert_eq!(carved_t(&env, 0.0, 0.0, 1.0), 1.0);
        let floor = (-3.55f32 * 1.25).exp();
        assert!((carved_t(&env, 0.0, 50.0, 1.0) - floor).abs() < 1e-6, "a core at the envelope's floor");
        assert!((carved_t(&env, 0.4, 1.0, 1.0) - (-3.55f32 * 0.4 - 1.0).exp()).abs() < 1e-5, "the deck's part");
        let lifted = GroundEnvelope { inv_ref: 1.5, ..env.clone() };
        assert!((carved_t(&lifted, 0.0, 1.0, 1.0) - 1.5 * (-1.0f32).exp()).abs() < 1e-5);
        assert_eq!(parse_ground_depth(Some("2")), Some(2.0));
        assert_eq!(parse_ground_depth(Some("10")), Some(DEPTH_MAX));
        assert_eq!(parse_ground_depth(Some("0")), Some(DEPTH_MIN));
        assert_eq!(parse_ground_depth(Some("x")), None);
    }

    /// The region: recentred only off by more than RECENTRE texels (wrapping round the map).
    #[test]
    fn the_region_recentres_with_hysteresis() {
        assert_eq!(region_centre([100, 100], None), ([100, 100], true));
        assert_eq!(region_centre([164, 36], Some([100, 100])), ([100, 100], false));
        assert_eq!(region_centre([165, 100], Some([100, 100])), ([165, 100], true));
        assert_eq!(region_centre([1020, 3], Some([10, 1000])), ([10, 1000], false), "across the map's wrap");
        let u = plain_uniform();
        // Texel centres: (512.5 / 1024) and (-255.5 / 1024) of the 280,000-unit repeat.
        let (uv, t) = camera_texel(Vec2::new(140_136.72, -69_863.28), &u);
        assert!((uv[0] - 512.5 / 1024.0).abs() < 1e-6 && (uv[1] + 255.5 / 1024.0).abs() < 1e-6, "{uv:?}");
        assert_eq!(t, [512, 768]);
    }

    /// The region follows the point of the plane the ground around the camera reads
    /// ([`region_anchor`], the projection of sun_visibility.wesl `nvf_cloud_weather`), not the
    /// camera's own x, z: at a sun of 30 degrees to +x a plane 20,000 units over the camera puts it
    /// 20,000 x cot 30 = 34,641 units toward the sun, a plane raised to 80,000 four times that; under
    /// [`LY_MIN`] the sine is held (about ten heights); a camera at or above the plane projects from
    /// the ground reference.
    #[test]
    fn the_region_follows_where_the_ground_reads_the_map() {
        let sun = |deg: f32| Vec3::new(deg.to_radians().cos(), deg.to_radians().sin(), 0.0);
        let cam = Vec3::new(1_000.0, 150.0, -2_000.0);
        let a = region_anchor(cam, sun(30.0), 20_150.0, 0.0);
        assert!((a - Vec2::new(1_000.0 + 20_000.0 * 3f32.sqrt(), -2_000.0)).length() < 1.0, "{a}");
        let raised = region_anchor(cam, sun(30.0), 80_150.0, 0.0);
        assert!((raised - Vec2::new(1_000.0 + 80_000.0 * 3f32.sqrt(), -2_000.0)).length() < 4.0, "{raised}");
        let low = region_anchor(cam, Vec3::new((1.0f32 - 0.05 * 0.05).sqrt(), 0.05, 0.0), 20_150.0, 0.0);
        let held = 20_000.0 * (1.0 - LY_MIN * LY_MIN).sqrt() / LY_MIN;
        assert!((low.x - 1_000.0 - held).abs() < 2.0 && (low.y + 2_000.0).abs() < 1e-3, "{low}");
        // A camera at or above the plane (free, photo): the ground reference's height, not its own
        // x, z.
        let over = region_anchor(Vec3::new(5.0, 30_000.0, 7.0), sun(30.0), 20_000.0, 0.0);
        assert!((over - Vec2::new(5.0 + 20_000.0 * 3f32.sqrt(), 7.0)).length() < 1.0, "{over}");
        assert_eq!(region_anchor(Vec3::new(5.0, 20_000.0, 7.0), sun(30.0), 20_000.0, 0.0), over, "at the plane too");
        assert_eq!(region_anchor(Vec3::new(5.0, 30_000.0, 7.0), sun(30.0), 20_000.0, 25_000.0), Vec2::new(5.0, 7.0), "a reference over the plane: nothing to project");
    }

    /// The receiver on the ground under the camera reads a texel the carve covers at full weight,
    /// with [`RECENTRE`] texels to spare (so also with the region's centre as far from the anchor as
    /// the hysteresis lets it be), at a sun of 15, 30 and 60 degrees on two bearings, at Default and
    /// at Highest (fair weather's lift; at Highest and 15 degrees the point lies over a repeat of the
    /// map away, wrapped). The camera's own x, z, the centre before, leaves the full-weight region at
    /// 15 degrees even at Default.
    #[test]
    fn the_ground_under_the_camera_reads_the_full_carve() {
        use crate::cloud_shadows::{archetype_shadow_plane, projected_uv, PLANE_ABOVE_GROUND};
        let u = plain_uniform();
        let full = i64::from(REGION / 2) - BAND as i64 - 1;
        let inner = full - i64::from(RECENTRE);
        let ground = -3_000.0f32;
        let cam = Vec3::new(40_000.0, ground + 150.0, -90_000.0);
        let receiver = Vec3::new(cam.x, ground, cam.z);
        let apart = |a: [i64; 2], b: [i64; 2]| (0..2).map(|k| wrap_signed(a[k] - b[k], CARVE_SIDE as i64).abs()).max().unwrap_or(0);
        for factor in [crate::cloud_height::CHOICES[0].1, crate::cloud_height::CHOICES[3].1] {
            let raise = crate::cloud_height::raise_for(factor, PLANE_ABOVE_GROUND);
            let plane = archetype_shadow_plane(ground + PLANE_ABOVE_GROUND, crate::cloud_archetypes::FAIR_ALTITUDE_LIFT, raise);
            for deg in [15.0f32, 30.0, 60.0] {
                for bearing in [0.0f32, 2.0] {
                    let e = deg.to_radians();
                    let light = Vec3::new(e.cos() * bearing.cos(), e.sin(), e.cos() * bearing.sin());
                    let (_, centre) = camera_texel(region_anchor(cam, light, plane, ground), &u);
                    let hit = projected_uv(receiver, light, plane, Vec2::ONE, Vec2::ZERO).expect("under the plane");
                    let (_, read) = camera_texel(hit, &u);
                    let off = apart(read, centre);
                    assert!(off <= inner, "x{factor} at {deg} degrees, bearing {bearing}: {off} texels from the centre");
                    if factor == 1.0 && deg == 15.0 && bearing == 0.0 {
                        let (_, own) = camera_texel(Vec2::new(cam.x, cam.z), &u);
                        assert!(apart(read, own) > full, "the camera's own texel as the centre: {} texels", apart(read, own));
                    }
                }
            }
        }
    }

    /// The schedule: the first at once, one in flight at a time, every CARVE_SECS, a new envelope or
    /// a moved region after CARVE_FOLLOW_SECS; a reset forgets the map.
    #[test]
    fn the_carved_schedule_follows_its_cadence() {
        let mut s = CarveSchedule::default();
        assert!(s.due(1, 0.0, false, false), "the first: at once");
        s.started(1, 0.0, [0, 0]);
        assert!(!s.due(2, 5.0, true, false), "one in flight");
        assert!(s.landed(true), "of this epoch");
        assert!(s.ready);
        assert!(!s.due(1, 1.9, false, false) && s.due(1, 2.0, false, false));
        assert!(!s.due(2, 0.9, false, false) && s.due(2, 1.0, false, false), "a new envelope");
        assert!(s.due(1, 1.0, true, false), "a moved region");
        s.started(2, 3.0, [0, 0]);
        assert!(s.landed(false));
        assert!(!s.ready, "nothing carved: not ready");
        s.reset();
        assert!(!s.ready && s.centre.is_none());
        s.new_frame();
        assert!(s.due(9, 4.1, false, false));
    }

    /// A snap (finding of the review, 15 Dec 2026): nothing starts on the frame of the reset (the
    /// march's uniform of that frame is the old one), the frame after at once.
    #[test]
    fn nothing_starts_on_the_frame_of_a_snap() {
        let mut s = CarveSchedule::default();
        s.started(1, 0.0, [0, 0]);
        s.landed(true);
        s.reset();
        assert!(!s.due(2, 10.0, false, false), "the snap's frame");
        s.new_frame();
        assert!(s.due(2, 10.0, false, false), "the frame after");
        // A frame with no reset does not hold.
        let mut t = CarveSchedule::default();
        t.new_frame();
        assert!(t.due(1, 0.0, false, false));
    }

    /// A composition in flight at a reset runs to its end and is discarded when it lands; nothing
    /// else starts meanwhile, so one runs at a time; a later reset discards it as well.
    #[test]
    fn a_composition_of_an_epoch_gone_by_is_discarded() {
        let mut s = CarveSchedule::default();
        s.started(1, 0.0, [0, 0]);
        s.reset();
        s.new_frame();
        assert!(!s.due(2, 0.5, false, false), "the old one still runs: none beside it");
        s.reset();
        s.new_frame();
        assert!(!s.landed(true), "for terms gone by: discarded");
        assert!(!s.ready, "nothing published from it");
        assert!(s.due(2, 0.6, false, false), "then a new one at once");
        s.started(2, 0.6, [0, 0]);
        assert!(s.landed(true) && s.ready);
    }

    /// The cadence when there is nothing new: a region with nothing to carve waits the long
    /// interval; a composition whose inputs are all the last one's is not started (a frozen clock
    /// with the camera and the sun still); none under the receivers' fade.
    #[test]
    fn nothing_is_composed_again_for_nothing() {
        let mut s = CarveSchedule::default();
        s.started(1, 0.0, [0, 0]);
        assert!(s.landed(false), "nothing to carve");
        assert!(!s.due(1, 1.5, false, false) && s.due(1, CARVE_SECS, false, false), "the long interval");
        assert!(!s.due(1, 60.0, false, true), "the same inputs: never");
        assert!(s.due(2, 60.0, false, true) && s.due(1, 60.0, true, true), "a new envelope or region still counts");
        assert!(!sun_casts(crate::sun_visibility::CLOUD_FADE_FROM) && !sun_casts(0.0) && sun_casts(0.05));
    }

    /// The owner's decision of 15 Dec 2026: the archetype ground map at 0.8, the flat layers at 0.6;
    /// one strength for the whole published map (the override takes it, not the producer's).
    #[test]
    fn the_archetype_map_ships_at_its_own_strength() {
        assert_eq!(ARCHETYPE_STRENGTH, 0.8);
        assert_eq!(crate::cloud_shadows::STRENGTH, 0.6, "the flat layers keep theirs");
        let src = include_str!("cloud_shadows.rs").replace('\r', "");
        let body = &src[src.find("pub(crate) fn override_archetype_cloud_shadows(").expect("the override")..];
        assert!(body.contains("strength: crate::cloud_ground_carve::archetype_strength()\n            * crate::cloud_archetypes::drawn_share(mean_cover),"));
        // The cells' share: whole under the deck cut, eased out over 0.88..0.95 (at 0.9:
        // 0.1 x (1 - smoothstep(0.88, 0.95, 0.9)) = 0.1 x 0.801749, the blend 1 at 5,000 units up
        // and 0.5 at 1,100), none from the march's cell cutoff.
        assert_eq!(cells_share(0.0, 100.0), 1.0);
        assert!((cells_share(0.5, 5_000.0) - 0.5).abs() < 1e-6);
        assert!((cells_share(0.9, 5_000.0) - 0.080_175).abs() < 1e-6, "{}", cells_share(0.9, 5_000.0));
        assert!((cells_share(0.9, 1_100.0) - 0.040_087).abs() < 1e-6, "{}", cells_share(0.9, 1_100.0));
        assert_eq!(cells_share(CELLS_OFF_AT, 5_000.0), 0.0);
        assert_eq!(cells_share(0.97, 5_000.0), 0.0);
        assert_eq!((crate::cloud_archetypes::CELLS_FULL, CELLS_OFF_AT, CELLS_SKIP), (0.88, 0.95, 1e-4), "the march's constants");
        assert_eq!(CELLS_CUT, 1.0 - CELLS_OFF_AT);
    }

    #[test]
    fn the_aids_parse() {
        assert_eq!(parse_ground_mode(None), GroundMode::Carved);
        assert_eq!(parse_ground_mode(Some(" Envelope ")), GroundMode::Envelope);
        assert_eq!(parse_ground_mode(Some("carved")), GroundMode::Carved);
        assert_eq!(parse_ground_strength(Some("0.8")), Some(0.8));
        assert_eq!(parse_ground_strength(Some("3")), Some(1.0));
        assert_eq!(parse_ground_strength(Some("nan")), None);
        assert_eq!(parse_ground_strength(None), None);
        let mut s = GroundComposeStats::default();
        assert_eq!(summary_line(&s, 60.0), None);
        assert!(s.carved.add(120.0) && !s.carved.add(80.0));
        assert_eq!((s.carved.count, s.carved.mean_ms(), s.carved.worst_ms), (2, 100.0, 120.0));
        assert!(summary_line(&s, 60.0).is_some_and(|l| l.contains("carved 2 composed (2.0 a minute over 60 s), mean 100.0 ms, worst 120.0 ms; 0 with nothing to carve")));
        let empty = GroundComposeStats { empty: ComposeTimes { count: 1, total_ms: 50.0, worst_ms: 50.0 }, ..Default::default() };
        assert!(summary_line(&empty, 60.0).is_some_and(|l| l.contains("; 1 with nothing to carve, mean 50.0 ms")));
    }

    /// The baked maps and noise at a fair amount of 0.25 with the shipped look ([`quarter`] at other
    /// weights), a 192-texel region round a camera: the composition, the envelope, the camera's
    /// texel, and the inner region's texels (inside the band, `2 x inner` a side, row by row) of the
    /// carved map and of the envelope as the map publishes it (its bytes, upsampled) at the same
    /// places; the maps, and the region's texels' uv.
    struct FairQuarter {
        map: CarvedMap,
        maps: CloudArchetypeCpuMaps,
        uvs: Vec<Vec2>,
        envelope: std::sync::Arc<GroundEnvelope>,
        at: [i64; 2],
        side: usize,
        carved: Vec<f32>,
        plain: Vec<f32>,
    }

    fn fair_quarter() -> FairQuarter {
        quarter([1.0, 0.0, 0.0, 0.0], 0.25)
    }

    /// The baked maps with the carve's inputs, the shipped look's uniform for `weights` at `amount`
    /// (a floor at 24,000 units, a bend of radius 4.2e6, the sun at (0.3, 0.9, 0.2)) and the
    /// envelope.
    fn quarter_setup(weights: [f32; 4], amount: f32) -> (CloudArchetypeCpuMaps, CloudArchetypeUniform, std::sync::Arc<GroundEnvelope>) {
        use crate::cloud_archetypes as ca;
        let baked = ca::bake_all();
        let maps = CloudArchetypeCpuMaps::from_baked(&baked).with_carve(CarveInputs::new(&baked, crate::cloud_noise::production_volumes().shape.clone()));
        let lab = ca::CloudLab::shipped();
        let e = lab.edges;
        let [l9, l10, l11, l12] = e.uniform();
        let shape = ca::shape_params(weights, amount);
        let l15 = ca::day_deal_terms(0.0, e.dayvar);
        let u = CloudArchetypeUniform {
            weights: Vec4::from_array(weights),
            map_xform: Vec4::new(0.0, 0.0, 1.0 / ARCHETYPE_WORLD_SPAN, amount),
            domain: Vec4::new(24_000.0, ca::slab_height(1.0), 4.2e6, 620_000.0),
            light_dir: Vec4::new(0.3, 0.9, 0.2, 1.0),
            ground_bounce: Vec4::new(0.0, 0.0, 0.0, 0.0019),
            wind: Vec4::new(1_000.0, 2_000.0, lab.detmip, lab.sunset),
            shape: Vec4::new(1.0, shape.t, shape.window, lab.bodywarp),
            shape2: Vec4::new(shape.top[0], shape.top[1], shape.row[0], shape.row[1]),
            carve: Vec4::new(shape.carve, 0.3, 0.3, shape.stops),
            lab0: Vec4::from_array(lab.lab0),
            lab1: Vec4::from_array(lab.lab1),
            lab5: Vec4::from_array(lab.lab5),
            lab7: Vec4::from_array(lab.lab7),
            lab8: Vec4::from_array(lab.lab8),
            lab9: l9,
            lab10: l10,
            lab11: l11,
            lab12: l12,
            lab14: e.uniform_cloud(lab.dens),
            lab15: l15,
            lab16: e.uniform_thin(),
            lab17: e.uniform_form(),
            lab19: e.uniform_height(),
            ..Default::default()
        };
        let envelope = std::sync::Arc::new(maps.compose_ground_envelope(weights, amount, &ca::ground_lab(0.0), ca::ENVELOPE_WORKERS));
        (maps, u, envelope)
    }

    fn quarter(weights: [f32; 4], amount: f32) -> FairQuarter {
        let (maps, u, envelope) = quarter_setup(weights, amount);
        let light = Vec3::new(0.3, 0.9, 0.2).normalize();
        let cam = Vec2::new(10_000.0, -20_000.0);
        let (cam_uv, at) = camera_texel(cam, &u);
        let region = 192;
        let job = CarveJob {
            envelope: envelope.clone(),
            maps: maps.clone(),
            uniform: u,
            anchor: cam,
            cam_uv,
            centre: at,
            geom: ColumnGeom { cam_xz: cam, plane_y: 24_000.0, light, steps: steps_for(u.domain.y, light.y) },
            region,
            workers: 2,
            depth: 1.0,
        };
        let map = compose_carved(&job);
        // The texels whose band weight is 1: offsets -inner..inner from the centre (compose_carved
        // writes offset `x - region / 2` with `edge = region / 2 - |offset + 0.5|`, at least BAND
        // here).
        let side = CARVE_SIDE as i64;
        let inner = (region as i64) / 2 - BAND as i64;
        let (mut carved, mut plain, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
        for oy in -inner..inner {
            for ox in -inner..inner {
                let (tx, ty) = ((at[0] + ox).rem_euclid(side), (at[1] + oy).rem_euclid(side));
                carved.push(f32::from(map.bytes[(ty * side + tx) as usize]) / 255.0);
                let uv = Vec2::new((tx as f32 + 0.5) / side as f32, (ty as f32 + 0.5) / side as f32);
                plain.push(f32::from((envelope_at(&envelope, uv) * 255.0 + 0.5) as u8) / 255.0);
                uvs.push(uv);
            }
        }
        FairQuarter { map, maps, uvs, envelope, at, side: (2 * inner) as usize, carved, plain }
    }

    /// The columns are traced about the anchor, not the camera: with the anchor one map repeat
    /// (280,000 units) from the camera, every full-weight texel holds the column of its own point
    /// of the plane nearest the anchor (`carved_t` of `column(q)`, within a byte), the shell's bend
    /// about the camera taken there (a drop of 280,000^2 / 2 x 4.2e6 = 9,333 units, inside the
    /// 26,000-unit slab); the same texel's point nearest the camera gives another map. In the game
    /// the anchor lies a repeat from the camera at Highest under a sun of about 17 degrees (83,350
    /// cot(e) = 280,000). A whole repeat keeps the region on the quarter's own texels, which hold
    /// cells (`the_carved_map_has_harder_patches_and_the_envelope_beyond`); this test's first cut
    /// put it 1.3 and 0.4 of a repeat away, on another patch of the fair map, and found nothing to
    /// carve there [hypothesis, from the arithmetic: that column's slab segment, from 18,000 units
    /// of path before `q` to 9,100 after, samples the same heights as the quarter's, so the patch
    /// held no cell over the threshold]. The quarter's high sun keeps the columns short.
    #[test]
    fn the_columns_are_traced_about_a_distant_anchor() {
        let (maps, u, envelope) = quarter_setup([1.0, 0.0, 0.0, 0.0], 0.25);
        let carve = maps.carve.as_deref().expect("the carve's inputs");
        let span = ARCHETYPE_WORLD_SPAN;
        let light = Vec3::new(0.3, 0.9, 0.2).normalize();
        let cam = Vec2::new(10_000.0, -20_000.0);
        let anchor = cam + Vec2::new(span, 0.0);
        let (cam_uv, at) = camera_texel(anchor, &u);
        let region = 192;
        let geom = ColumnGeom { cam_xz: cam, plane_y: 24_000.0, light, steps: steps_for(u.domain.y, light.y) };
        let job = CarveJob { envelope: envelope.clone(), maps: maps.clone(), uniform: u, anchor, cam_uv, centre: at, geom, region, workers: 2, depth: 1.0 };
        let map = compose_carved(&job);
        assert!(!map.empty, "fair cumulus at 0.25: something to carve");
        let side = CARVE_SIDE as i64;
        let inner = i64::from(region) / 2 - BAND as i64;
        let byte = |tau: f32, uv: Vec2| (carved_t(&envelope, deck_at(&envelope, uv), tau, 1.0).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        // A point of the plane moved by whole repeats to the one nearest `to`.
        let nearest = |p: Vec2, to: Vec2| p + ((to - p) / span).round() * span;
        let (mut checked, mut apart) = (0usize, 0usize);
        for oy in (-inner..inner).step_by(3) {
            for ox in (-inner..inner).step_by(3) {
                let (tx, ty) = ((at[0] + ox).rem_euclid(side), (at[1] + oy).rem_euclid(side));
                let uv = Vec2::new((tx as f32 + 0.5) / side as f32, (ty as f32 + 0.5) / side as f32);
                // The texel's point of the plane in the map's first repeat (no drift here).
                let p = uv * span;
                let got = map.bytes[(ty * side + tx) as usize];
                let want = byte(carve.column(&maps.rg[..], &u, nearest(p, anchor), &geom), uv);
                assert!(got.abs_diff(want) <= 1, "texel ({tx}, {ty}): {got} against the anchor's column {want}");
                let by_cam = byte(carve.column(&maps.rg[..], &u, nearest(p, cam), &geom), uv);
                apart += usize::from(by_cam.abs_diff(want) > 2);
                checked += 1;
            }
        }
        assert!(apart * 100 >= checked && apart > 0, "the camera's repeat gives another map: {apart} of {checked} texels differ");
    }

    /// The game's geometry far from the camera: a receiver on the ground reference under the
    /// camera, the sun at 60, 30 and 15 degrees, the plane and the bend of Default and of Highest
    /// in fair weather (`archetype_plane`: 23,500 and 83,500 units over the reference, radii
    /// 420,000^2 / 2H of 3.75e6 and 1.06e6). Its ray meets the bent floor where `d tan(e) = H -
    /// d^2 / 2R`, `d = 420,000 (sqrt(T^2 + 4 H^2) - T) / 2H` with `T = 420,000 tan(e)`: at Default
    /// 13,540, 40,330 and 84,180 units out, at Highest 47,590, 130,640 and 223,430 (the flat plane's
    /// crossing, where `q` and the anchor lie: 13,570, 40,700, 87,700 and 48,210, 144,630, 311,630).
    /// Since the floor meets the reference's horizontal at 420,000 units, every rising ray from the
    /// ground meets it: the carve never loses the slab with distance. `shell_crossing` from the
    /// receiver's `q` on the plane finds that entry behind `q` (`t0 < 0` once the floor has dropped
    /// under the plane by more than nothing), at `above` 0, on the receiver's own ray, and the exit
    /// after it.
    #[test]
    fn the_column_finds_the_bent_slab_far_from_the_camera() {
        use crate::cloud_archetypes::{archetype_plane, FAIR_ALTITUDE_LIFT};
        use crate::cloud_shadows::PLANE_ABOVE_GROUND;
        let cases = [(1.0f32, [13_540.0f32, 40_330.0, 84_180.0]), (4.0, [47_590.0, 130_640.0, 223_430.0])];
        for (factor, entries) in cases {
            let raise = crate::cloud_height::raise_for(factor, PLANE_ABOVE_GROUND);
            let p = archetype_plane(PLANE_ABOVE_GROUND, PLANE_ABOVE_GROUND, FAIR_ALTITUDE_LIFT, raise);
            let u = CloudArchetypeUniform { domain: Vec4::new(p.plane_height, 26_000.0, p.shell_radius, 620_000.0), ..plain_uniform() };
            for (deg, entry) in [60.0f32, 30.0, 15.0].into_iter().zip(entries) {
                let e = deg.to_radians();
                let light = Vec3::new(e.cos(), e.sin(), 0.0);
                let dir = column_dir(light);
                let q = region_anchor(Vec3::ZERO, light, p.plane_height, 0.0);
                let geom = ColumnGeom { cam_xz: Vec2::ZERO, plane_y: p.plane_height, light, steps: steps_for(u.domain.y, light.y) };
                let (t0, t1) = (shell_crossing(&u, q, &geom, dir, 0.0), shell_crossing(&u, q, &geom, dir, u.domain.y));
                let at = |t: f32| Vec3::new(q.x + dir.x * t, p.plane_height + dir.y * t, q.y + dir.z * t);
                let above = |v: Vec3| v.y - u.domain.x + (v.x * v.x + v.z * v.z) / (2.0 * u.domain.z);
                let (enter, leave) = (at(t0), at(t1));
                let terms = format!("x{factor} at {deg} degrees: t0 {t0}, t1 {t1}, enter {enter}");
                assert!(t0 < 0.0 && t0 < t1, "{terms}");
                assert!(above(enter).abs() < 2.0 && (above(leave) - u.domain.y).abs() < 2.0, "{terms}");
                // On the receiver's ray (it starts at the origin, on the ground) and above the ground.
                assert!(enter.y > 0.0 && (enter.x * light.y - enter.y * light.x).abs() < 1.0 && enter.z.abs() < 1e-3, "{terms}");
                assert!((enter.x - entry).abs() < 0.005 * entry, "{terms}: the floor met {} units out, worked {entry}", enter.x);
            }
        }
    }

    /// A field's mean absolute step between neighbouring texels (across and down) and its mean
    /// shade `1 - mean`, for a `side` x `side` field stored row by row.
    fn steps_and_shade(v: &[f32], side: usize) -> (f32, f32) {
        let (mut sum, mut count) = (0.0f32, 0usize);
        for y in 0..side {
            for x in 0..side {
                let a = v[y * side + x];
                if x + 1 < side {
                    sum += (v[y * side + x + 1] - a).abs();
                    count += 1;
                }
                if y + 1 < side {
                    sum += (v[(y + 1) * side + x] - a).abs();
                    count += 1;
                }
            }
        }
        (sum / count.max(1) as f32, 1.0 - v.iter().sum::<f32>() / v.len().max(1) as f32)
    }

    /// The region's pattern is made of the drawn heaps' own compact patches with lit ground
    /// between, where the envelope (the 2D maps' low-pass, their cells 9 to 35 km) has broad soft
    /// shade; both means are reported, not held; outside the region the map is the envelope's.
    ///
    /// The measure is the edge per unit of shade: the mean absolute step between neighbouring
    /// texels over the mean shade `1 - mean T`, in 1/texel, the inverse of the shade's length scale
    /// (a disc of even shade D texels across gives 4/D). Scaling the shade `1 - T` by any factor
    /// leaves it, so it does not follow the mean. Not the variance: since the carved column takes its
    /// own transmittance (66e6ef7fe8) the mean is not held, the carved region is lighter than the
    /// envelope in fair weather (the march's clouds cover less ground than the envelope shades:
    /// docs/design/cloud-ground-carve.md, "The land's brightness"), and a field in `lo..1` with mean
    /// `m` has a variance of at most `(1 - m)(m - lo)` (Bhatia-Davis): a carved mean over about 0.86
    /// could not reach the envelope's variance here (0.118) however hard its edges were.
    #[test]
    fn the_carved_map_has_harder_patches_and_the_envelope_beyond() {
        let f = fair_quarter();
        let map = &f.map;
        assert!(!map.empty, "fair cumulus at 0.25: something to carve");
        // The means are reported, not held to each other; both are transmittances.
        assert!((0.0..=1.0).contains(&map.mean_carved) && (0.0..=1.0).contains(&map.mean_envelope), "{} {}", map.mean_carved, map.mean_envelope);
        assert_eq!((map.depth, map.workers), (1.0, 2));
        let (c_step, c_shade) = steps_and_shade(&f.carved, f.side);
        let (p_step, p_shade) = steps_and_shade(&f.plain, f.side);
        let terms = format!("carved: step {c_step} shade {c_shade}; envelope: step {p_step} shade {p_shade}");
        assert!(c_shade > 0.01 && p_shade > 0.01, "shade in both to compare: {terms}");
        assert!(c_step / c_shade > p_step / p_shade, "compact patches (edge per unit of shade): {} against {}; {terms}", c_step / c_shade, p_step / p_shade);
        // Outside the region: the envelope, upsampled.
        let side = CARVE_SIDE as i64;
        let (tx, ty) = ((f.at[0] + side / 2).rem_euclid(side), (f.at[1] + side / 2).rem_euclid(side));
        let uv = Vec2::new((tx as f32 + 0.5) / side as f32, (ty as f32 + 0.5) / side as f32);
        assert_eq!(map.bytes[(ty * side + tx) as usize], (envelope_at(&f.envelope, uv) * 255.0 + 0.5) as u8);
    }

    /// What is published is continuous across the march's cell cutoff (a deck share of 0.95): just
    /// under it the carve is on and its cells' share under the march's skip, so the carved map lands
    /// empty and the envelope is shown, whose cells the ease has all but taken; at the cutoff the
    /// envelope, the deck alone. The two agree at every texel of the region, those under a 2D
    /// cell included (before the ease the envelope's cells there had a weight of 0.05 at the cut,
    /// up to about 13 % of the ground's light).
    #[test]
    fn the_ground_map_is_continuous_across_the_cell_cutoff() {
        let under = [0.031, 0.02, 0.949, 0.0];
        assert!(under[0] + under[1] > CELLS_CUT, "the carve is on just under the cutoff");
        for above in [10.0f32, 1_000.0, 2_500.0, 6_000.0] {
            assert!(cells_share(0.949, above) <= CELLS_SKIP, "{above}");
            assert!(cells_share(0.945, above) <= 1e-3, "{above}");
        }
        let q = quarter(under, 0.85);
        assert!(q.map.empty, "nothing carved: the march skips the cells there");
        let published = &q.plain;
        let at = [0.03, 0.02, 0.95, 0.0];
        assert!(at[0] + at[1] <= CELLS_CUT, "the carve is off at the cutoff");
        let envelope = q.maps.compose_ground_envelope(at, 0.85, &crate::cloud_archetypes::ground_lab(0.0), 2);
        let side = ARCHETYPE_SIZE as usize;
        let (mut worst, mut under_cells) = (0.0f32, 0usize);
        for (k, uv) in q.uvs.iter().enumerate() {
            let shown = f32::from((envelope_at(&envelope, *uv) * 255.0 + 0.5) as u8) / 255.0;
            worst = worst.max((published[k] - shown).abs());
            let j = ((uv.y * side as f32) as usize).min(side - 1) * side + ((uv.x * side as f32) as usize).min(side - 1);
            if q.maps.rg[0][j][0] > 200 {
                under_cells += 1;
            }
        }
        assert!(under_cells > 100, "the region holds 2D cells: {under_cells}");
        assert!(worst <= 0.02, "no step across the cutoff: {worst}");
    }
}
