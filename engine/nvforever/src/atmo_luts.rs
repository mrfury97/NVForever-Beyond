//! Hillaire (EGSR 2020) physically based atmosphere transmittance and isotropic multi-scattering
//! LUTs for the Physical lighting sky dome (`sky.wesl`, `sky.rs`), IBL (`physical_ibl.rs`),
//! and aerial perspective (`physical_aerial.rs`) [documented: Sébastien Hillaire, "A Scalable
//! and Production Ready Sky and Atmosphere Rendering Technique", EGSR 2020].
//!
//! Clean-room implementation from the published equations; nothing from any other project.
//!
//! Packed into a single `256 × 96` `Rgba16Float` 2D texture so the sky material adds only one
//! texture/sampler binding pair (`@binding(105)/(106)` on `SkyDisplay`) and Slice 3b's aerial
//! perspective compute pass shares the exact same GPU texture:
//! - Rows `0..64` (`256 × 64`): Transmittance LUT `T(r, mu_s)` using Hillaire's horizon-focused
//!   spherical parameterization (40-step quadrature per texel).
//! - Rows `64..96`, columns `0..32` (`32 × 32`): Isotropic multi-scattering transfer `Psi_ms(h, mu_s)`
//!   (64 Fibonacci-sphere directions × 20 steps per texel, with Mojave desert ground bounce).
//!
//! Recomputed on the CPU when `clearness` moves to another hundredth ([`cached_luts`]; a weather
//! fade passes through many) and, past [`CLEARNESS_STEP`], streamed in-place into the existing
//! GPU texture via `RenderQueue::write_texture`, matching `physical_ibl.rs`. Under display-value
//! lighting (`!physical_pbr`), no GPU texture or update runs.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect,
    TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::tasks::{ComputeTaskPool, ParallelSliceMut, TaskPool};
use fnv_world::sky::smoothstep;
use half::f16;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex, OnceLock};

/// Packed LUT dimensions (`256 × 96` `Rgba16Float`, 196 KiB).
pub const LUT_WIDTH: u32 = 256;
pub const TRANS_HEIGHT: u32 = 64;
pub const MS_SIZE: u32 = 32;
pub const LUT_HEIGHT: u32 = TRANS_HEIGHT + MS_SIZE;
const BYTES_PER_TEXEL: u32 = 8;

/// Spherical planet & atmosphere geometry (km) [documented: Hillaire 2020, Table 1; H0 = Mojave].
pub const ATMO_RE: f32 = 6360.0;
pub const ATMO_RA: f32 = 6460.0;
pub const ATMO_H0: f32 = 1.1;
pub const ATMO_HR: f32 = 8.0;
/// Arid desert aerosol scale height (km) [design: slightly lofted desert boundary layer].
pub const ATMO_HM: f32 = 1.25;
/// Top-of-atmosphere solar spectral irradiance multiplier calibrated to NVForever's Physical
/// exposure and `physical_ibl.rs` [design].
pub const ATMO_SUN_IRRADIANCE: f32 = 9.0;
/// Rayleigh scattering coefficients (km⁻¹) [documented: Hillaire 2020, Table 1].
pub const BETA_R: Vec3 = Vec3::new(5.802e-3, 13.558e-3, 33.100e-3);
/// Ozone Chappuis-band absorption coefficients (km⁻¹) [documented: Hillaire 2020, Table 1].
pub const BETA_O: Vec3 = Vec3::new(0.650e-3, 1.881e-3, 0.085e-3);
/// Sunlit Mojave sand/ochre ground albedo feeding multi-scattering ground bounce [design].
pub const MOJAVE_GROUND_ALBEDO: Vec3 = Vec3::new(0.32, 0.24, 0.16);
/// Re-bake threshold for weather clearness changes [design].
const CLEARNESS_STEP: f32 = 0.02;

/// Clear-day Mie scattering coefficient (km⁻¹) [design: fitted by picture for a deep blue
/// zenith with a bright horizon; lowered from `3.6e-3`]. Also in sky.wesl and
/// physical_aerial_lut.wesl (test `shared_literals_match_the_shaders`).
pub const MIE_CLEAR: f32 = 2.7e-3;
/// Hazy/stormy-weather Mie scattering coefficient (km⁻¹) [design]. Also in both shaders.
pub const MIE_HAZY: f32 = 18.0e-3;
/// The Earth's shadow band on the sun's transmittance: fully shadowed when the sun ray's
/// lowest point is this many km below the surface radius, unshadowed this many km above it
/// (a smoothstep) [design: a look choice softening the terminator, not a physical penumbra].
/// Also in sky.wesl and physical_aerial_lut.wesl.
pub const LIMB_SHADOW_BELOW_KM: f32 = 18.0;
pub const LIMB_SHADOW_ABOVE_KM: f32 = 4.0;
/// Quadratically spaced view-ray steps of the physical sky march ([`eval_physical_sky`]);
/// sky.wesl `eval_physical_sky` takes the same count [design].
pub const SKY_MARCH_STEPS: usize = 32;
/// The sun-elevation gate of the twilight glow ([`twilight_gate`]), as sines of the sun's
/// elevation: 0 below the lower edge (`[0]` in the evening, about -8.6 degrees;
/// [`TWILIGHT_GATE_LOW_DAWN`] in the morning, about -6.3 degrees), rising (smoothstep) to 1 at
/// `[1]` (about -0.6 degrees), 1 up to `[2]` (about +0.9 degrees), falling (smoothstep) to 0 at
/// `[3]` (about +6.3 degrees) [design: a look choice]. `[1..]` are also literals in sky.wesl
/// `twilight_glow` and physical_aerial_lut.wesl (test `shared_literals_match_the_shaders`); the
/// lower edge of the half of the day ([`TwilightColours::gate_low`], sky.rs
/// `SkyState::twilight_gate_low`) reaches both shaders as a value (sky.rs `SkyLight`
/// `twilight_upper.w`, physical_aerial.rs `PhysicalAerialUniform` `preset.z`).
///
/// The evening's lower edge was -0.11 (about -6.3 degrees, [`TWILIGHT_GATE_LOW_BEFORE_8403`]):
/// the glow ended at 20:21 in the Mojave, its relative fall steepening without bound as it
/// ended, while the original still has western light at 20:20 and is near night by 20:30
/// [observed in the original, #8279, observer job o45x3_dawn_horizon_5857]. At -0.15 it ends near 20:29, a quarter
/// of it is left at 20:20, and its steepest change is about 0.028 of the glow per half game
/// minute instead of 0.039 [design, #8403].
pub const TWILIGHT_GATE: [f32; 4] = [-0.15, -0.01, 0.015, 0.11];
/// The twilight gate's lower edge in the morning (the half of the day in which the sun climbs,
/// sky.rs `sun_climbing`): -0.11 as before #8403, so the gate of the aerial perspective's lean
/// toward the horizon colour, which has no dawn hold, is unchanged before sunrise (the
/// evening's wider edge raised it about 8 minutes earlier and stronger: 0.21 against 0.001 at
/// 05:39, 0.53 against 0.25 at 05:45), keeping the early cool dawn [design, #8403]. The colour
/// the air leans toward (sky.rs `physical_horizon_color`) does change: it takes the night
/// floor's blend over 05:44-05:54 and, from 06:00, the dawn hold's glow.
pub const TWILIGHT_GATE_LOW_DAWN: f32 = -0.11;
/// The twilight gate's lower edge before #8403, morning and evening, for the developer aid
/// sky.rs `SKY_STEPS_AID`.
pub const TWILIGHT_GATE_LOW_BEFORE_8403: f32 = -0.11;
/// Gain on [`TwilightColours::horizon`] in the twilight glow's horizon band
/// ([`twilight_glow`]) [design: a look choice to fit by picture; in a CPU simulation of this
/// sky with an AgX curve (2026-12-04, NVWastelandClear at 19:57, preset sky 1.7 and
/// saturation 1.32) 1.4 gives a peach band of hue 24-27, saturation 0.19]. Raise it for a
/// brighter, paler horizon at dusk; lower it to let more of the physical sky's own orange
/// show. Also in sky.wesl.
pub const TWILIGHT_HORIZON_GAIN: f32 = 2.4;
/// Gain on [`TwilightColours::upper`] in the twilight glow's upper arch (view elevation sine
/// about 0.02 to 0.78) [design: a look choice to fit by picture; in the same simulation 0.5
/// gives an upper sky of saturation 0.11-0.13]. Lower it for a darker, bluer upper sky at
/// dusk (more contrast with the horizon band), raise it for a paler, more lilac one. Also in
/// sky.wesl.
pub const TWILIGHT_ARCH_GAIN: f32 = 0.5;

/// The weather's colours the twilight glow takes (linear, times the sky's display scale;
/// sky.rs `SkyState::twilight_colours`): `horizon` for the horizon band, `upper` for the
/// arch above it; and `gate_low`, the lower edge of its gate ([`twilight_gate`]) for the half
/// of the day (sky.rs `SkyState::twilight_gate_low`). Black colours (the default) give no glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TwilightColours {
    pub horizon: Vec3,
    pub upper: Vec3,
    pub gate_low: f32,
}

impl Default for TwilightColours {
    fn default() -> Self {
        Self { horizon: Vec3::ZERO, upper: Vec3::ZERO, gate_low: TWILIGHT_GATE[0] }
    }
}

/// Mie scattering coefficient (km⁻¹) by weather `clearness` in `0..=1`: [`MIE_HAZY`] at 0,
/// [`MIE_CLEAR`] at 1, linear between. Both ends are look choices fitted by picture, not
/// measured Mojave aerosol data [design].
#[inline]
pub fn mie_scattering(clearness: f32) -> f32 {
    let c = clearness.clamp(0.0, 1.0);
    MIE_HAZY + (MIE_CLEAR - MIE_HAZY) * c
}

/// Mie extinction coefficient (km⁻¹): slight desert dust absorption (single-scattering albedo ~0.90).
#[inline]
pub fn mie_extinction(clearness: f32) -> f32 {
    mie_scattering(clearness) * 1.11
}

/// Forward scattering asymmetry parameter `g` for Cornette-Shanks Mie phase.
#[inline]
pub fn mie_g(clearness: f32) -> f32 {
    let c = clearness.clamp(0.0, 1.0);
    0.68 + 0.10 * c
}

/// Distance along a ray starting at radius `r` with zenith cosine `mu` to exit sphere `rad`.
#[inline]
pub fn ray_sphere_exit(r: f32, mu: f32, rad: f32) -> f32 {
    let disc = (r * r * (mu * mu - 1.0) + rad * rad).max(0.0);
    (-r * mu + disc.sqrt()).max(0.0)
}

/// Distance to intersect planet surface `ATMO_RE` from `(r, mu)`, or `None` if ray misses ground.
#[inline]
fn ray_sphere_ground(r: f32, mu: f32) -> Option<f32> {
    if mu >= 0.0 {
        return None;
    }
    let disc = r * r * (mu * mu - 1.0) + ATMO_RE * ATMO_RE;
    if disc < 0.0 {
        return None;
    }
    let t = -r * mu - disc.sqrt();
    (t >= 0.0).then_some(t)
}

/// Atmospheric medium densities `(rho_r, rho_m, rho_o)` at altitude `h` (km).
#[inline]
pub fn medium_densities(h: f32) -> (f32, f32, f32) {
    let h = h.max(0.0);
    let rho_r = (-h / ATMO_HR).exp();
    let rho_m = (-h / ATMO_HM).exp();
    let rho_o = (1.0 - (h - 25.0).abs() / 15.0).max(0.0);
    (rho_r, rho_m, rho_o)
}

/// Map `(r, mu)` to normalized transmittance LUT coordinates `(u, v)` in `[0, 1]^2`
/// [documented: Bruneton 2008 / Hillaire 2020 §5.1].
#[inline]
pub fn transmittance_uv(r: f32, mu: f32) -> (f32, f32) {
    let r = r.clamp(ATMO_RE, ATMO_RA);
    let mu = mu.clamp(-1.0, 1.0);
    let h_top = (ATMO_RA * ATMO_RA - ATMO_RE * ATMO_RE).sqrt();
    let rho = (r * r - ATMO_RE * ATMO_RE).max(0.0).sqrt();
    let d = ray_sphere_exit(r, mu, ATMO_RA);
    let d_min = ATMO_RA - r;
    let d_max = rho + h_top;
    let u = ((d - d_min) / (d_max - d_min).max(1e-6)).clamp(0.0, 1.0);
    let v = (rho / h_top).clamp(0.0, 1.0);
    (u, v)
}

/// Inverse of [`transmittance_uv`]: `(u, v)` in `[0, 1]^2` to `(r, mu)`.
#[inline]
fn uv_to_transmittance_params(u: f32, v: f32) -> (f32, f32) {
    let h_top = (ATMO_RA * ATMO_RA - ATMO_RE * ATMO_RE).sqrt();
    let rho = v.clamp(0.0, 1.0) * h_top;
    let r = (rho * rho + ATMO_RE * ATMO_RE).sqrt().clamp(ATMO_RE, ATMO_RA);
    let d_min = ATMO_RA - r;
    let d_max = rho + h_top;
    let d = d_min + u.clamp(0.0, 1.0) * (d_max - d_min);
    let mu = if d <= 1e-6 {
        1.0
    } else {
        ((h_top * h_top - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0)
    };
    (r, mu)
}

/// Precomputed CPU Hillaire 2020 Transmittance + Multi-Scattering tables for one `clearness`.
#[derive(Clone)]
pub struct AtmoLuts {
    pub trans: Vec<Vec3>,
    pub ms: Vec<Vec3>,
}

impl AtmoLuts {
    /// Bake the `256 × 64` transmittance LUT and `32 × 32` isotropic multi-scattering LUT
    /// for weather `clearness`, done when this returns. The second table's rows are shared out
    /// over `pool` when it has more than one thread: the callers wait for the tables on the
    /// main thread. The bits are the same with or without a pool.
    fn bake(clearness: f32, pool: Option<&TaskPool>) -> Self {
        let c = clearness.clamp(0.0, 1.0);
        let beta_m_s = mie_scattering(c);
        let beta_m_e = mie_extinction(c);

        // 1. Transmittance LUT (256 × 64): the path's optical depths are the same for every
        // weather, so only the extinction is applied here.
        let trans: Vec<Vec3> = optical_depths().iter().map(|od| transmittance(*od, beta_m_e)).collect();

        // 2. Multi-Scattering LUT (32 × 32, 64 Fibonacci-sphere directions × 20 steps).
        let ms_w = MS_SIZE as usize;
        let mut ms = vec![Vec3::ZERO; ms_w * ms_w];
        let dirs = fibonacci_sphere_dirs::<64>();
        let bake_row = |y: usize, row: &mut [Vec3]| bake_multiscatter_row(y, row, &trans, &dirs, beta_m_s, beta_m_e);
        match pool.filter(|p| p.thread_num() > 1) {
            Some(pool) => {
                ms.par_chunk_map_mut(pool, ms_w, bake_row);
            }
            None => ms.chunks_exact_mut(ms_w).enumerate().for_each(|(y, row)| bake_row(y, row)),
        }

        Self { trans, ms }
    }

    /// Sample transmittance `T(r, mu_s)` from the precomputed LUT with smooth horizon shadow.
    #[inline]
    pub fn sample_transmittance(&self, r: f32, mu_s: f32) -> Vec3 {
        let mut earth_vis = 1.0f32;
        if mu_s < 0.0 {
            let min_r = r * (1.0 - mu_s * mu_s).max(0.0).sqrt();
            earth_vis = smoothstep(ATMO_RE - LIMB_SHADOW_BELOW_KM, ATMO_RE + LIMB_SHADOW_ABOVE_KM, min_r);
            if earth_vis <= 1e-4 {
                return Vec3::ZERO;
            }
        }
        sample_2d(&self.trans, LUT_WIDTH as usize, TRANS_HEIGHT as usize, transmittance_uv(r, mu_s)) * earth_vis
    }

    /// Sample isotropic multi-scattering transfer `Psi_ms(h, mu_s)` from the precomputed LUT.
    #[inline]
    pub fn sample_multiscatter(&self, h: f32, mu_s: f32) -> Vec3 {
        let u = (0.5 * mu_s + 0.5).clamp(0.0, 1.0);
        let v = (h / (ATMO_RA - ATMO_RE)).clamp(0.0, 1.0);
        sample_2d(&self.ms, MS_SIZE as usize, MS_SIZE as usize, (u, v))
    }

    /// Pack both tables into a `256 × 96` `Rgba16Float` byte buffer (`8` bytes/texel).
    /// Rows `0..64` hold Transmittance (`256 × 64`); rows `64..96`, cols `0..32` hold
    /// Multi-Scattering (`32 × 32`) with edge replication at col `32` so bilinear filtering
    /// stays clean at the border.
    pub fn pack_rgba16f(&self, out: &mut Vec<u8>) {
        let total = (LUT_WIDTH * LUT_HEIGHT * BYTES_PER_TEXEL) as usize;
        out.clear();
        out.resize(total, 0);
        let write_px = |buf: &mut [u8], x: usize, y: usize, c: Vec3| {
            let off = (y * LUT_WIDTH as usize + x) * BYTES_PER_TEXEL as usize;
            let vals = [
                f16::from_f32(c.x.clamp(0.0, 65000.0)).to_le_bytes(),
                f16::from_f32(c.y.clamp(0.0, 65000.0)).to_le_bytes(),
                f16::from_f32(c.z.clamp(0.0, 65000.0)).to_le_bytes(),
                f16::from_f32(1.0).to_le_bytes(),
            ];
            for (k, b) in vals.iter().enumerate() {
                buf[off + k * 2] = b[0];
                buf[off + k * 2 + 1] = b[1];
            }
        };
        for y in 0..TRANS_HEIGHT as usize {
            for x in 0..LUT_WIDTH as usize {
                write_px(out, x, y, self.trans[y * LUT_WIDTH as usize + x]);
            }
        }
        for y in 0..MS_SIZE as usize {
            for x in 0..MS_SIZE as usize {
                write_px(out, x, TRANS_HEIGHT as usize + y, self.ms[y * MS_SIZE as usize + x]);
            }
            // Clamp padding column 32 to col 31 so hardware bilinear never samples zero at u=31.5.
            let edge = self.ms[y * MS_SIZE as usize + (MS_SIZE as usize - 1)];
            write_px(out, MS_SIZE as usize, TRANS_HEIGHT as usize + y, edge);
        }
    }
}

/// The optical depths `(Rayleigh, Mie, ozone)` (km) along the path of every transmittance
/// texel, row by row (40 steps each). They hold no weather, so they are integrated once.
fn optical_depths() -> &'static [Vec3] {
    static DEPTHS: OnceLock<Vec<Vec3>> = OnceLock::new();
    DEPTHS.get_or_init(|| {
        let (w, h) = (LUT_WIDTH as usize, TRANS_HEIGHT as usize);
        let texel = |i: usize| {
            let (r, mu) = uv_to_transmittance_params(((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32);
            optical_depth(r, mu)
        };
        (0..w * h).map(texel).collect()
    })
}

fn optical_depth(r: f32, mu: f32) -> Vec3 {
    let t_max = ray_sphere_exit(r, mu, ATMO_RA);
    let steps = 40usize;
    let dt = t_max / steps as f32;
    let (mut od_r, mut od_m, mut od_o) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..steps {
        let t = (i as f32 + 0.5) * dt;
        let h = ((r * r + t * t + 2.0 * r * t * mu).max(0.0).sqrt() - ATMO_RE).max(0.0);
        let (rho_r, rho_m, rho_o) = medium_densities(h);
        od_r += rho_r * dt;
        od_m += rho_m * dt;
        od_o += rho_o * dt;
    }
    Vec3::new(od_r, od_m, od_o)
}

#[inline]
fn transmittance(od: Vec3, beta_m_e: f32) -> Vec3 {
    let tau = BETA_R * od.x + Vec3::splat(beta_m_e * od.y) + BETA_O * od.z;
    Vec3::new((-tau.x).exp(), (-tau.y).exp(), (-tau.z).exp())
}

/// The transmittance table read at one radius, for any sun angle: what
/// `sample_2d(trans, .., transmittance_uv(r, mu))` works out from `r` alone, kept.
struct TransmittanceAt {
    r: f32,
    d_min: f32,
    d_span: f32,
    /// Where the two table rows start, and the weight of the second.
    rows: [usize; 2],
    ty: f32,
}

impl TransmittanceAt {
    fn new(r: f32) -> Self {
        let (w, h) = (LUT_WIDTH as usize, TRANS_HEIGHT as usize);
        let r = r.clamp(ATMO_RE, ATMO_RA);
        let h_top = (ATMO_RA * ATMO_RA - ATMO_RE * ATMO_RE).sqrt();
        let rho = (r * r - ATMO_RE * ATMO_RE).max(0.0).sqrt();
        let d_min = ATMO_RA - r;
        let d_max = rho + h_top;
        let fy = (rho / h_top).clamp(0.0, 1.0) * (h as f32 - 1.0);
        let y0 = (fy.floor() as usize).min(h - 1);
        Self { r, d_min, d_span: (d_max - d_min).max(1e-6), rows: [y0 * w, (y0 + 1).min(h - 1) * w], ty: fy - y0 as f32 }
    }

    #[inline]
    fn sample(&self, trans: &[Vec3], mu: f32) -> Vec3 {
        let w = LUT_WIDTH as usize;
        let d = ray_sphere_exit(self.r, mu.clamp(-1.0, 1.0), ATMO_RA);
        // Never negative, so the cast is the floor.
        let fx = ((d - self.d_min) / self.d_span).clamp(0.0, 1.0) * (w as f32 - 1.0);
        let x0 = (fx as usize).min(w - 1);
        let x1 = (x0 + 1).min(w - 1);
        let tx = fx - x0 as f32;
        let [a, b] = self.rows;
        trans[a + x0].lerp(trans[a + x1], tx).lerp(trans[b + x0].lerp(trans[b + x1], tx), self.ty)
    }
}

/// Steps of each of the multi-scattering table's rays.
const MS_STEPS: usize = 20;

/// One step of a multi-scattering ray: what does not depend on the sun.
struct MarchStep {
    p: Vec3,
    r: f32,
    throughput: Vec3,
    scat: Vec3,
    integ_factor: Vec3,
    sun: TransmittanceAt,
}

/// One row of the multi-scattering table (one altitude, every sun angle). The rays, the air
/// along them and the share scattered again are the same for the row's 32 sun angles: they are
/// worked out once, and each texel adds only the sunlight. Every sum is taken in the order of
/// the direct form (one march per texel, kept in the tests), so the bits are the same.
fn bake_multiscatter_row(y: usize, row: &mut [Vec3], trans: &[Vec3], dirs: &[Vec3; 64], beta_m_s: f32, beta_m_e: f32) {
    let ms_w = MS_SIZE as usize;
    let inv_4pi = 1.0 / (4.0 * PI);
    let sphere_weight = (4.0 * PI) / (dirs.len() as f32);
    let h = (y as f32 + 0.5) / ms_w as f32 * (ATMO_RA - ATMO_RE);
    let r0 = ATMO_RE + h.max(0.01);

    let mut march: Vec<MarchStep> = Vec::with_capacity(dirs.len() * MS_STEPS);
    // The ground's normal where a ray meets it, and what is left of the ray there.
    let mut ground: Vec<Option<(Vec3, Vec3)>> = Vec::with_capacity(dirs.len());
    let mut f_ms = Vec3::ZERO;
    for &d in dirs {
        let hit_ground = ray_sphere_ground(r0, d.y);
        let t_max = hit_ground.unwrap_or_else(|| ray_sphere_exit(r0, d.y, ATMO_RA));
        let dt = t_max / MS_STEPS as f32;
        let mut throughput = Vec3::ONE;
        let mut ray_f = Vec3::ZERO;
        for i in 0..MS_STEPS {
            let t = (i as f32 + 0.5) * dt;
            let p = Vec3::new(d.x * t, r0 + d.y * t, d.z * t);
            let r = p.length();
            let (rho_r, rho_m, rho_o) = medium_densities(r - ATMO_RE);
            let scat = BETA_R * rho_r + Vec3::splat(beta_m_s * rho_m);
            let ext = BETA_R * rho_r + Vec3::splat(beta_m_e * rho_m) + BETA_O * rho_o;
            let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());
            let integ_factor = (Vec3::ONE - step_t) / ext.max(Vec3::splat(1e-6));
            march.push(MarchStep { p, r, throughput, scat, integ_factor, sun: TransmittanceAt::new(r) });
            ray_f += throughput * scat * integ_factor;
            throughput *= step_t;
        }
        ground.push(hit_ground.is_some().then(|| {
            let p_g = Vec3::new(d.x * t_max, r0 + d.y * t_max, d.z * t_max);
            (p_g.normalize_or(Vec3::Y), throughput)
        }));
        f_ms += ray_f * (sphere_weight * inv_4pi);
    }
    // Infinite-order geometric series Psi_ms = L_2nd / (1 - f_ms).
    let denom = (Vec3::ONE - f_ms).max(Vec3::splat(0.05));

    let at_ground = TransmittanceAt::new(ATMO_RE + 0.01);
    for (x, out) in row.iter_mut().enumerate() {
        let mu_s = (x as f32 + 0.5) / ms_w as f32 * 2.0 - 1.0;
        let sun_dir = Vec3::new((1.0 - mu_s * mu_s).max(0.0).sqrt(), mu_s, 0.0);
        let mut l_2nd = Vec3::ZERO;
        for (ray, ground) in march.as_chunks::<MS_STEPS>().0.iter().zip(&ground) {
            let mut ray_l = Vec3::ZERO;
            for s in ray {
                let mu_local_s = (s.p.dot(sun_dir) / s.r.max(1.0)).clamp(-1.0, 1.0);
                // The ground hides the sun: the step adds nothing.
                if ray_sphere_ground(s.r, mu_local_s).is_some() {
                    continue;
                }
                let t_sun = s.sun.sample(trans, mu_local_s);
                // Isotropic phase 1 / (4π) for multi-scattering transfer (Hillaire 2020 §5.3).
                ray_l += s.throughput * (t_sun * s.scat * inv_4pi) * s.integ_factor;
            }
            // Ground reflection contribution (sunlit Mojave ground bounce).
            if let Some((n_g, throughput)) = *ground {
                let n_dot_l = n_g.dot(sun_dir).max(0.0);
                if n_dot_l > 0.0 {
                    ray_l += throughput * at_ground.sample(trans, n_dot_l) * MOJAVE_GROUND_ALBEDO * (n_dot_l / PI);
                }
            }
            l_2nd += ray_l * (sphere_weight * inv_4pi);
        }
        *out = (l_2nd / denom).clamp(Vec3::ZERO, Vec3::splat(8.0));
    }
}

fn fibonacci_sphere_dirs<const N: usize>() -> [Vec3; N] {
    let golden = PI * (3.0 - 5.0f32.sqrt());
    std::array::from_fn(|i| {
        let y = 1.0 - (2.0 * (i as f32 + 0.5)) / N as f32;
        let rad = (1.0 - y * y).max(0.0).sqrt();
        let theta = golden * i as f32;
        let (s, c) = theta.sin_cos();
        Vec3::new(c * rad, y, s * rad)
    })
}

#[inline]
fn sample_2d(data: &[Vec3], w: usize, h: usize, (u, v): (f32, f32)) -> Vec3 {
    let fx = u.clamp(0.0, 1.0) * (w as f32 - 1.0);
    let fy = v.clamp(0.0, 1.0) * (h as f32 - 1.0);
    let x0 = (fx.floor() as usize).min(w - 1);
    let y0 = (fy.floor() as usize).min(h - 1);
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let c00 = data[y0 * w + x0];
    let c10 = data[y0 * w + x1];
    let c01 = data[y1 * w + x0];
    let c11 = data[y1 * w + x1];
    c00.lerp(c10, tx).lerp(c01.lerp(c11, tx), ty)
}

static CPU_LUT_CACHE: Mutex<Option<(u32, Arc<AtmoLuts>)>> = Mutex::new(None);

/// Cached CPU Hillaire 2020 LUTs for `clearness`, shared across `sky::eval_physical_sky`,
/// `sky::physical_sun_transmittance`, `physical_ibl`, and unit tests.
pub fn cached_luts(clearness: f32) -> Arc<AtmoLuts> {
    let key = (clearness.clamp(0.0, 1.0) * 100.0).round() as u32;
    if let Ok(guard) = CPU_LUT_CACHE.lock() {
        if let Some((k, ref luts)) = *guard {
            if k == key {
                return Arc::clone(luts);
            }
        }
    }
    let luts = Arc::new(AtmoLuts::bake(key as f32 / 100.0, ComputeTaskPool::try_get().map(|p| &**p)));
    if let Ok(mut guard) = CPU_LUT_CACHE.lock() {
        *guard = Some((key, Arc::clone(&luts)));
    }
    luts
}

/// The direction the physical sky is evaluated along for the unit view direction `d`: `d`
/// itself, or below an elevation sine of 0.004 the level direction of its azimuth lifted to
/// that elevation (the sky below the horizon repeats the horizon's) [design]. sky.wesl does
/// the same in `eval_physical_sky` and `twilight_glow`.
fn sky_view_dir(d: Vec3) -> Vec3 {
    if d.y < 0.004 {
        let h2 = d.x * d.x + d.z * d.z;
        let h_dir = if h2 > 1e-8 { Vec3::new(d.x, 0.0, d.z) / h2.sqrt() } else { Vec3::X };
        (h_dir + Vec3::new(0.0, 0.004, 0.0)).normalize()
    } else {
        d
    }
}

/// The ground's tint on sky light seen below the horizon (view elevation sine `d_y < 0`):
/// `c` toward `c` × a dark ochre, fully from 0.15 down [design]. sky.wesl does the same.
fn below_horizon(c: Vec3, d_y: f32) -> Vec3 {
    if d_y < 0.0 {
        let ground_tint = smoothstep(0.0, 0.15, -d_y);
        c.lerp(c * Vec3::new(0.30, 0.24, 0.17), ground_tint)
    } else {
        c
    }
}

/// Evaluate the [`SKY_MARCH_STEPS`]-step Hillaire 2020 physical sky radiance on the CPU
/// (matching `sky.wesl` `eval_physical_sky` 1:1): the scattering integral and a faint night
/// floor, nothing painted. The twilight glow is [`twilight_glow`], added by the callers that
/// know the weather's colours.
pub fn eval_physical_sky(dir: Vec3, sun_dir: Vec3, clearness: f32) -> Vec3 {
    let d = dir.normalize_or(Vec3::Y);
    let s = sun_dir.normalize_or(Vec3::Y);
    let c_clamped = clearness.clamp(0.0, 1.0);
    let d_sky = sky_view_dir(d);
    let mu_v = d_sky.y.max(0.004);
    let cos_t = d_sky.dot(s).clamp(-1.0, 1.0);

    let luts = cached_luts(c_clamped);
    let beta_m_s = mie_scattering(c_clamped);
    let beta_m_e = mie_extinction(c_clamped);
    let phase_r = (3.0 / (16.0 * PI)) * (1.0 + cos_t * cos_t);
    let g = mie_g(c_clamped);
    let hg_d = (1.0 + g * g - 2.0 * g * cos_t).max(0.025);
    let phase_m = (3.0 / (8.0 * PI)) * ((1.0 - g * g) * (1.0 + cos_t * cos_t)) / ((2.0 + g * g) * hg_d * hg_d.sqrt());

    let r0 = ATMO_RE + ATMO_H0;
    let t_max = ray_sphere_exit(r0, mu_v, ATMO_RA);
    let mut accum = Vec3::ZERO;
    let mut trans_v = Vec3::ONE;
    let mut prev_t = 0.0f32;
    for i in 0..SKY_MARCH_STEPS {
        let u = (i + 1) as f32 / SKY_MARCH_STEPS as f32;
        let cur_t = t_max * u * u;
        let dt = cur_t - prev_t;
        let mid_t = 0.5 * (prev_t + cur_t);
        prev_t = cur_t;

        let p = Vec3::new(d_sky.x * mid_t, r0 + d_sky.y * mid_t, d_sky.z * mid_t);
        let r = p.length();
        let h = (r - ATMO_RE).max(0.0);
        let (rho_r, rho_m, rho_o) = medium_densities(h);
        let mu_s = (p.dot(s) / r.max(1.0)).clamp(-1.0, 1.0);

        let t_sun = luts.sample_transmittance(r, mu_s);
        let psi_ms = luts.sample_multiscatter(h, mu_s);
        let scat_r = BETA_R * rho_r;
        let scat_m = Vec3::splat(beta_m_s * rho_m);
        let ext = scat_r + Vec3::splat(beta_m_e * rho_m) + BETA_O * rho_o;
        let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());

        let single = t_sun * (scat_r * phase_r + scat_m * phase_m);
        let multi = (scat_r + scat_m) * psi_ms;
        let s_tot = single + multi;
        let integ = (s_tot - s_tot * step_t) / ext.max(Vec3::splat(1e-6));
        accum += trans_v * integ;
        trans_v *= step_t;
    }

    let night = Vec3::new(0.0007, 0.0016, 0.0040) * (0.6 + 0.5 * (1.0 - mu_v).powi(2));
    below_horizon(accum * ATMO_SUN_IRRADIANCE + night, d.y)
}

/// [`eval_physical_sky`]'s three parts, for tests: the single scattering, the multiple
/// scattering (the multi-scatter table's share) and the night floor, each with the ground's tint
/// below the horizon; their sum is [`eval_physical_sky`] to rounding (the same march, step for
/// step, with each part's in-scatter integrated on its own). #8403's table asks which part
/// carries the twilight sky.
#[cfg(test)]
pub(crate) fn eval_physical_sky_parts(dir: Vec3, sun_dir: Vec3, clearness: f32) -> [Vec3; 3] {
    let d = dir.normalize_or(Vec3::Y);
    let s = sun_dir.normalize_or(Vec3::Y);
    let c_clamped = clearness.clamp(0.0, 1.0);
    let d_sky = sky_view_dir(d);
    let mu_v = d_sky.y.max(0.004);
    let cos_t = d_sky.dot(s).clamp(-1.0, 1.0);
    let luts = cached_luts(c_clamped);
    let beta_m_s = mie_scattering(c_clamped);
    let beta_m_e = mie_extinction(c_clamped);
    let phase_r = (3.0 / (16.0 * PI)) * (1.0 + cos_t * cos_t);
    let g = mie_g(c_clamped);
    let hg_d = (1.0 + g * g - 2.0 * g * cos_t).max(0.025);
    let phase_m = (3.0 / (8.0 * PI)) * ((1.0 - g * g) * (1.0 + cos_t * cos_t)) / ((2.0 + g * g) * hg_d * hg_d.sqrt());
    let r0 = ATMO_RE + ATMO_H0;
    let t_max = ray_sphere_exit(r0, mu_v, ATMO_RA);
    let (mut single_acc, mut multi_acc) = (Vec3::ZERO, Vec3::ZERO);
    let mut trans_v = Vec3::ONE;
    let mut prev_t = 0.0f32;
    for i in 0..SKY_MARCH_STEPS {
        let u = (i + 1) as f32 / SKY_MARCH_STEPS as f32;
        let cur_t = t_max * u * u;
        let dt = cur_t - prev_t;
        let mid_t = 0.5 * (prev_t + cur_t);
        prev_t = cur_t;
        let p = Vec3::new(d_sky.x * mid_t, r0 + d_sky.y * mid_t, d_sky.z * mid_t);
        let r = p.length();
        let h = (r - ATMO_RE).max(0.0);
        let (rho_r, rho_m, rho_o) = medium_densities(h);
        let mu_s = (p.dot(s) / r.max(1.0)).clamp(-1.0, 1.0);
        let t_sun = luts.sample_transmittance(r, mu_s);
        let psi_ms = luts.sample_multiscatter(h, mu_s);
        let scat_r = BETA_R * rho_r;
        let scat_m = Vec3::splat(beta_m_s * rho_m);
        let ext = scat_r + Vec3::splat(beta_m_e * rho_m) + BETA_O * rho_o;
        let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());
        let single = t_sun * (scat_r * phase_r + scat_m * phase_m);
        let multi = (scat_r + scat_m) * psi_ms;
        let ext = ext.max(Vec3::splat(1e-6));
        single_acc += trans_v * ((single - single * step_t) / ext);
        multi_acc += trans_v * ((multi - multi * step_t) / ext);
        trans_v *= step_t;
    }
    let night = Vec3::new(0.0007, 0.0016, 0.0040) * (0.6 + 0.5 * (1.0 - mu_v).powi(2));
    [single_acc * ATMO_SUN_IRRADIANCE, multi_acc * ATMO_SUN_IRRADIANCE, night].map(|c| below_horizon(c, d.y))
}

/// The twilight gate ([`TWILIGHT_GATE`] with the lower edge `low`, the half of the day's:
/// [`TwilightColours::gate_low`]) at the sun's elevation sine `sun_y`, times the weather's
/// `clearness` (clamped to `0..=1`): 0 by day and by night.
pub fn twilight_gate(low: f32, sun_y: f32, clearness: f32) -> f32 {
    let [_, b, c, d] = TWILIGHT_GATE;
    smoothstep(low, b, sun_y) * (1.0 - smoothstep(c, d, sun_y)) * clearness.clamp(0.0, 1.0)
}

/// The twilight glow toward `dir` (Bevy axes), added to [`eval_physical_sky`] where the dome
/// is drawn or stood in for (sky.wesl `twilight_glow`, sky.rs `SkyState::physical_dome`,
/// `physical_horizon_color`, physical_ibl.rs). Its colours are the weather's own
/// ([`TwilightColours`], sky.rs `SkyState::twilight_colours`), not fixed tints. Its shape is
/// a look choice, not computed by the scattering integral [design]: a horizon band (view
/// elevation sine below 0.24, brighter on the sun's side) in `colours.horizon` times
/// [`TWILIGHT_HORIZON_GAIN`] and an arch (view elevation sine about 0.02 to 0.78) in
/// `colours.upper` times [`TWILIGHT_ARCH_GAIN`], both times [`twilight_gate`]. So it is zero
/// by day, at night and with black colours.
///
/// Why it is there: with the sun within a few degrees of the horizon the scattering integral
/// alone gives a saturated orange-red horizon and a blue upper sky; the painted glow it
/// replaces (2026-12-04) used three fixed colours, and its mauve arch outweighed the
/// scattering four to six times above 8 degrees, so the upper sky came out a flat magenta
/// [hypothesis: worked from a CPU simulation of this sky's shader, NVWastelandClear at 19:57].
pub fn twilight_glow(dir: Vec3, sun_dir: Vec3, clearness: f32, colours: TwilightColours) -> Vec3 {
    let s = sun_dir.normalize_or(Vec3::Y);
    let twilight = twilight_gate(colours.gate_low, s.y, clearness);
    if twilight <= 0.0 {
        return Vec3::ZERO;
    }
    let d = dir.normalize_or(Vec3::Y);
    let d_sky = sky_view_dir(d);
    let mu_v = d_sky.y.max(0.004);
    let cos_t = d_sky.dot(s).clamp(-1.0, 1.0);
    let horizon_band = (1.0 - smoothstep(0.0, 0.24, mu_v)).powf(1.35);
    let arch = smoothstep(0.02, 0.26, mu_v) * (1.0 - smoothstep(0.28, 0.78, mu_v));
    let sun_az = 0.65 + 0.35 * (0.5 + 0.5 * cos_t);
    let glow = colours.horizon.max(Vec3::ZERO) * (TWILIGHT_HORIZON_GAIN * horizon_band * sun_az * twilight)
        + colours.upper.max(Vec3::ZERO) * (TWILIGHT_ARCH_GAIN * arch * twilight);
    below_horizon(glow, d.y)
}

/// GPU resource holding the packed `256 × 96` `Rgba16Float` Hillaire 2020 atmosphere LUT
/// handle shared by `SkyDisplay` (`sky.wesl`) and `PhysicalAerialPlugin`.
#[derive(Resource, Default)]
pub struct AtmoLutState {
    pub handle: Option<Handle<Image>>,
    last_clearness: Option<f32>,
    bytes: Vec<u8>,
    sent: u64,
}

#[derive(Resource, Default)]
struct AtmoLutUpload {
    pending: Option<(Handle<Image>, Vec<u8>)>,
    last_sent: u64,
}

pub struct AtmoLutsPlugin;

impl Plugin for AtmoLutsPlugin {
    fn build(&self, app: &mut App) {
        if !nvf_assets::authored::physical_pbr() {
            return;
        }
        app.init_resource::<AtmoLutState>()
            .add_systems(Startup, init_atmo_lut_image)
            .add_systems(Update, update_atmo_lut.after(crate::sky::update_sky));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .init_resource::<AtmoLutUpload>()
                .add_systems(ExtractSchedule, extract_atmo_lut)
                .add_systems(Render, write_atmo_lut.in_set(RenderSystems::PrepareResources));
        }
    }
}

fn init_atmo_lut_image(mut state: ResMut<AtmoLutState>, mut images: ResMut<Assets<Image>>) {
    let luts = cached_luts(1.0);
    luts.pack_rgba16f(&mut state.bytes);
    let mut img = Image::new(
        Extent3d { width: LUT_WIDTH, height: LUT_HEIGHT, depth_or_array_layers: 1 },
        TextureDimension::D2,
        state.bytes.clone(),
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Nearest,
        ..Default::default()
    });
    state.handle = Some(images.add(img));
    state.last_clearness = Some(1.0);
}

fn update_atmo_lut(
    sky: Option<Res<crate::sky::SkyState>>,
    mut state: ResMut<AtmoLutState>,
    mut mats: ResMut<Assets<crate::sky::SkyMaterial>>,
    sky_parts: Query<&MeshMaterial3d<crate::sky::SkyMaterial>>,
) {
    let Some(sky) = sky else { return };
    let Some(handle) = state.handle.clone() else { return };
    // Ensure every SkyMaterial binds the shared packed atmosphere LUT.
    for mat_h in &sky_parts {
        if let Some(mat) = mats.get(&mat_h.0) {
            if mat.extension.atmo_lut.as_ref() != Some(&handle) {
                if let Some(mut m) = mats.get_mut(&mat_h.0) {
                    m.extension.atmo_lut = Some(handle.clone());
                }
            }
        }
    }
    let clearness = sky.physical_sky_clearness();
    if state.last_clearness.is_some_and(|prev| (prev - clearness).abs() < CLEARNESS_STEP) {
        return;
    }
    let luts = cached_luts(clearness);
    luts.pack_rgba16f(&mut state.bytes);
    state.last_clearness = Some(clearness);
    state.sent += 1;
}

fn extract_atmo_lut(state: Extract<Option<Res<AtmoLutState>>>, mut upload: ResMut<AtmoLutUpload>) {
    let Some(state) = state.as_deref() else { return };
    if state.sent == upload.last_sent {
        return;
    }
    if let Some(handle) = state.handle.clone() {
        upload.pending = Some((handle, state.bytes.clone()));
        upload.last_sent = state.sent;
    }
}

fn write_atmo_lut(
    mut upload: ResMut<AtmoLutUpload>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
) {
    let Some((handle, bytes)) = upload.pending.take() else { return };
    let Some(gpu) = gpu_images.get(handle.id()) else {
        upload.pending = Some((handle, bytes));
        return;
    };
    queue.write_texture(
        TexelCopyTextureInfo {
            texture: &gpu.texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        &bytes,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(LUT_WIDTH * BYTES_PER_TEXEL),
            rows_per_image: Some(LUT_HEIGHT),
        },
        Extent3d { width: LUT_WIDTH, height: LUT_HEIGHT, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::TaskPoolBuilder;

    /// The direct form of [`AtmoLuts::bake`]: every texel marches its own rays.
    fn bake_direct(clearness: f32) -> AtmoLuts {
        let c = clearness.clamp(0.0, 1.0);
        let beta_m_s = mie_scattering(c);
        let beta_m_e = mie_extinction(c);

        // 1. Transmittance LUT (256 × 64, 40 steps per texel).
        let tw = LUT_WIDTH as usize;
        let th = TRANS_HEIGHT as usize;
        let mut trans = vec![Vec3::ZERO; tw * th];
        for y in 0..th {
            let v = (y as f32 + 0.5) / th as f32;
            for x in 0..tw {
                let u = (x as f32 + 0.5) / tw as f32;
                let (r, mu) = uv_to_transmittance_params(u, v);
                trans[y * tw + x] = transmittance(optical_depth(r, mu), beta_m_e);
            }
        }

        // 2. Multi-Scattering LUT (32 × 32, 64 Fibonacci-sphere directions × 20 steps).
        let ms_w = MS_SIZE as usize;
        let mut ms = vec![Vec3::ZERO; ms_w * ms_w];
        let dirs = fibonacci_sphere_dirs::<64>();
        let inv_4pi = 1.0 / (4.0 * PI);
        let sphere_weight = (4.0 * PI) / (dirs.len() as f32);

        for y in 0..ms_w {
            let v = (y as f32 + 0.5) / ms_w as f32;
            let h = v * (ATMO_RA - ATMO_RE);
            let r0 = ATMO_RE + h.max(0.01);
            for x in 0..ms_w {
                let u = (x as f32 + 0.5) / ms_w as f32;
                let mu_s = u * 2.0 - 1.0;
                let sun_dir = Vec3::new((1.0 - mu_s * mu_s).max(0.0).sqrt(), mu_s, 0.0);

                let mut l_2nd = Vec3::ZERO;
                let mut f_ms = Vec3::ZERO;

                for &d in &dirs {
                    let hit_ground = ray_sphere_ground(r0, d.y);
                    let t_max = hit_ground.unwrap_or_else(|| ray_sphere_exit(r0, d.y, ATMO_RA));
                    let steps = 20usize;
                    let dt = t_max / steps as f32;
                    let mut throughput = Vec3::ONE;
                    let mut ray_l = Vec3::ZERO;
                    let mut ray_f = Vec3::ZERO;

                    for i in 0..steps {
                        let t = (i as f32 + 0.5) * dt;
                        let p = Vec3::new(d.x * t, r0 + d.y * t, d.z * t);
                        let r = p.length();
                        let (rho_r, rho_m, rho_o) = medium_densities(r - ATMO_RE);
                        let scat = BETA_R * rho_r + Vec3::splat(beta_m_s * rho_m);
                        let ext = BETA_R * rho_r + Vec3::splat(beta_m_e * rho_m) + BETA_O * rho_o;
                        let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());
                        let integ_factor = (Vec3::ONE - step_t) / ext.max(Vec3::splat(1e-6));

                        let mu_local_s = (p.dot(sun_dir) / r.max(1.0)).clamp(-1.0, 1.0);
                        let sun_vis = if ray_sphere_ground(r, mu_local_s).is_some() { 0.0 } else { 1.0 };
                        let t_sun = sample_2d(&trans, tw, th, transmittance_uv(r, mu_local_s)) * sun_vis;

                        // Isotropic phase 1 / (4π) for multi-scattering transfer (Hillaire 2020 §5.3).
                        ray_l += throughput * (t_sun * scat * inv_4pi) * integ_factor;
                        ray_f += throughput * scat * integ_factor;
                        throughput *= step_t;
                    }

                    // Ground reflection contribution (sunlit Mojave ground bounce).
                    if hit_ground.is_some() {
                        let p_g = Vec3::new(d.x * t_max, r0 + d.y * t_max, d.z * t_max);
                        let n_g = p_g.normalize_or(Vec3::Y);
                        let n_dot_l = n_g.dot(sun_dir).max(0.0);
                        if n_dot_l > 0.0 {
                            let t_g = sample_2d(&trans, tw, th, transmittance_uv(ATMO_RE + 0.01, n_dot_l));
                            ray_l += throughput * t_g * MOJAVE_GROUND_ALBEDO * (n_dot_l / PI);
                        }
                    }

                    l_2nd += ray_l * (sphere_weight * inv_4pi);
                    f_ms += ray_f * (sphere_weight * inv_4pi);
                }

                // Infinite-order geometric series Psi_ms = L_2nd / (1 - f_ms).
                let denom = (Vec3::ONE - f_ms).max(Vec3::splat(0.05));
                ms[y * ms_w + x] = (l_2nd / denom).clamp(Vec3::ZERO, Vec3::splat(8.0));
            }
        }

        AtmoLuts { trans, ms }
    }

    /// Sharing a row's marches and the weather-free optical depths changes no bit of either
    /// table, at any clearness the cache can ask for (hundredths; a spread of them here).
    #[test]
    fn the_shared_marches_bake_the_same_bits_as_one_march_per_texel() {
        let bits = |v: &[Vec3]| v.iter().map(|c| c.to_array().map(f32::to_bits)).collect::<Vec<_>>();
        let pools = [1, 2, 4, 8].map(|n| TaskPoolBuilder::new().num_threads(n).build());
        for key in [0, 1, 5, 25, 50, 55, 73, 99, 100] {
            let clearness = key as f32 / 100.0;
            let want = bake_direct(clearness);
            for pool in std::iter::once(None).chain(pools.iter().map(Some)) {
                let got = AtmoLuts::bake(clearness, pool);
                let threads = pool.map(|p| p.thread_num());
                assert!(bits(&got.trans) == bits(&want.trans), "transmittance at {clearness}, {threads:?} threads");
                assert!(bits(&got.ms) == bits(&want.ms), "multi-scattering at {clearness}, {threads:?} threads");
            }
        }
    }

    #[test]
    fn transmittance_uv_round_trips_above_horizon() {
        for r in [ATMO_RE + 0.1, ATMO_RE + 10.0, ATMO_RE + 60.0] {
            let mu_horizon = -((r * r - ATMO_RE * ATMO_RE).max(0.0).sqrt() / r);
            for mu in [mu_horizon + 0.01, 0.0, 0.25, 0.7, 1.0] {
                let (u, v) = transmittance_uv(r, mu);
                let (r2, mu2) = uv_to_transmittance_params(u, v);
                assert!((r - r2).abs() < 1e-2, "r {r} -> {r2}");
                assert!((mu - mu2).abs() < 1e-2, "r={r} mu {mu} -> {mu2}");
            }
        }
    }

    #[test]
    fn hillaire_luts_produce_physical_desert_transmittance_and_multiscatter() {
        let luts = AtmoLuts::bake(1.0, None);
        let t_zenith = luts.sample_transmittance(ATMO_RE + ATMO_H0, 1.0);
        let t_low = luts.sample_transmittance(ATMO_RE + ATMO_H0, 0.08);
        assert!(t_zenith.x > 0.7 && t_zenith.z > 0.4, "clear overhead transmittance: {t_zenith:?}");
        assert!(t_low.x > t_low.y && t_low.y > t_low.z, "sunset reddening: {t_low:?}");

        let ms_day = luts.sample_multiscatter(ATMO_H0, 0.5);
        let ms_night = luts.sample_multiscatter(ATMO_H0, -0.6);
        assert!(ms_day.x > 0.01 && ms_day.z > ms_day.x, "daytime sky multi-scattering: {ms_day:?}");
        assert!(ms_night.length() < ms_day.length() * 0.1, "night multi-scattering fades: {ms_night:?}");

        // Clear afternoon desert sky invariants (matching sky.rs desert optics test).
        let sun = Vec3::new(0.0, 0.5, -0.866).normalize();
        let zenith = eval_physical_sky(Vec3::Y, sun, 1.0);
        let horizon = eval_physical_sky(Vec3::new(0.0, 0.05, -1.0).normalize(), sun, 1.0);
        let luma = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!(zenith.z > zenith.y * 2.0 && zenith.y > zenith.x * 2.0 && zenith.z > zenith.x * 4.0, "cobalt desert zenith: {zenith:?}");
        assert!(luma(zenith) < luma(horizon), "luminous horizon > zenith: zenith={zenith:?} horizon={horizon:?}");
    }

    #[test]
    fn packed_lut_has_expected_rgba16f_size_and_finite_texels() {
        let luts = AtmoLuts::bake(0.8, None);
        let mut bytes = Vec::new();
        luts.pack_rgba16f(&mut bytes);
        assert_eq!(bytes.len(), (LUT_WIDTH * LUT_HEIGHT * BYTES_PER_TEXEL) as usize);
        for chunk in bytes.as_chunks::<2>().0 {
            let v = f16::from_le_bytes(*chunk).to_f32();
            assert!(v.is_finite() && v >= 0.0);
        }
    }

    /// `src` with all whitespace removed: the shader comparisons below ignore layout.
    fn squash(src: &str) -> String {
        src.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// The body of function `name` in squashed `src`, from its opening brace to the matching one.
    fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
        let at = src.find(&format!("fn{name}(")).unwrap_or_else(|| panic!("fn {name} not found"));
        let open = at + src[at..].find('{').expect("a body");
        let mut depth = 0usize;
        for (i, ch) in src[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &src[open..=open + i];
                    }
                }
                _ => {}
            }
        }
        panic!("fn {name}: no end");
    }

    /// The part of `text` from `start` to the first `end` after it (both included).
    fn span<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        let a = text.find(start).unwrap_or_else(|| panic!("{start} not found"));
        let b = a + text[a..].find(end).unwrap_or_else(|| panic!("{end} not found after {start}"));
        &text[a..b + end.len()]
    }

    /// The numeric literals of squashed text, in order, with their sign when a minus starts
    /// an argument (`(-0.11`, `,-0.01`); digits inside identifiers (`vec3`, `f32`) skipped.
    fn numbers(text: &str) -> Vec<f32> {
        let b = text.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < b.len() {
            if b[i].is_ascii_alphabetic() || b[i] == b'_' {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
            } else if b[i].is_ascii_digit() {
                let start = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                    i += 1;
                    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                        i += 1;
                    }
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let v: f32 = text[start..i].parse().unwrap_or_else(|e| panic!("{}: {e}", &text[start..i]));
                let negative = start >= 2 && b[start - 1] == b'-' && matches!(b[start - 2], b'(' | b',');
                out.push(if negative { -v } else { v });
            } else {
                i += 1;
            }
        }
        out
    }

    /// The numbers hand-copied between this file and the shaders (Mie ends, the Earth's
    /// shadow band, the sky march's step count, the twilight glow's gate, shape and gains)
    /// are the same in every copy, so a tweak to one side alone fails here.
    #[test]
    fn shared_literals_match_the_shaders() {
        let sky = squash(include_str!("sky.wesl"));
        let aerial = squash(include_str!("physical_aerial_lut.wesl"));
        let rust = squash(include_str!("atmo_luts.rs"));
        let sky_fn = fn_body(&sky, "eval_physical_sky");
        let aerial_fn = fn_body(&aerial, "aerial_lut_compute");
        let rust_fn = fn_body(&rust, "eval_physical_sky");

        // Mie scattering: hazy at clearness 0, clear at 1.
        assert_eq!(mie_scattering(0.0), MIE_HAZY);
        assert!((mie_scattering(1.0) - MIE_CLEAR).abs() < 1e-9);
        assert_eq!(numbers(span(sky_fn, "letbeta_m_s=mix(", ";")), [MIE_HAZY, MIE_CLEAR], "sky.wesl: Mie ends");
        // The aerial table takes its Mie scattering from the air's description, written on the
        // CPU (physical_aerial/medium.rs, #6469) with the same ends.
        assert!(aerial_fn.contains("letbeta_m_s=aerial.air_mie.x;"), "physical_aerial_lut.wesl reads the CPU's Mie scattering");
        assert!(!aerial_fn.contains("letbeta_m_s=mix("), "no copy of the ends left in physical_aerial_lut.wesl");
        assert_eq!(crate::physical_aerial::medium::mie_scattering_km(0.0), MIE_HAZY);
        assert_eq!(crate::physical_aerial::medium::mie_scattering_km(1.0), MIE_CLEAR);

        // The Earth's shadow band, once in each shader's transmittance lookup.
        for (name, text) in [("sky.wesl", &sky), ("physical_aerial_lut.wesl", &aerial)] {
            assert_eq!(text.matches("earth_vis=smoothstep(").count(), 1, "{name}");
            assert_eq!(numbers(span(text, "earth_vis=smoothstep(", ";")), [LIMB_SHADOW_BELOW_KM, LIMB_SHADOW_ABOVE_KM], "{name}: shadow band");
        }

        // The physical sky march's step count.
        assert!(sky_fn.contains(&format!("i<{SKY_MARCH_STEPS}u;")) && sky_fn.contains(&format!("/{SKY_MARCH_STEPS}.0;")), "sky.wesl: {SKY_MARCH_STEPS} steps");
        assert!(rust_fn.contains("foriin0..SKY_MARCH_STEPS{"));

        // The twilight glow: nothing painted is left in the scattering integral; the glow's
        // sun elevation gate (also the aerial LUT's), its shape and its gains match.
        for (name, body) in [("sky.wesl", sky_fn), ("atmo_luts.rs", rust_fn)] {
            assert!(!body.contains("twilight"), "{name}: eval_physical_sky holds no glow");
        }
        // The gate's lower edge reaches both shaders as a value (#8403: the half of the day's,
        // and the developer aid sky.rs `SKY_STEPS_AID` puts the old one back), the rest are literals.
        let [_, g1, g2, g3] = TWILIGHT_GATE;
        let gate = [g1, 1.0, g2, g3];
        let sky_glow = fn_body(&sky, "twilight_glow");
        let rust_glow = fn_body(&rust, "twilight_glow");
        let sky_gate = span(sky_glow, "lettwilight=", ";");
        let aerial_gate = span(aerial_fn, "lettwilight=", ";");
        assert!(sky_gate.starts_with("lettwilight=smoothstep(gate_low,"), "sky.wesl gate: {sky_gate}");
        assert!(aerial_gate.starts_with("lettwilight=smoothstep(aerial.preset.z,"), "physical_aerial_lut.wesl gate: {aerial_gate}");
        assert_eq!(&numbers(sky_gate)[..4], gate, "sky.wesl gate");
        assert_eq!(&numbers(aerial_gate)[..4], gate, "physical_aerial_lut.wesl gate");
        assert!(sky.contains("twilight_glow(dir,sd,clearness,sky.twilight.rgb,sky.twilight_upper.rgb,sky.twilight_upper.w)"), "sky.wesl: the edge from SkyLight");
        let sky_rs = squash(include_str!("sky.rs"));
        assert!(sky_rs.contains("twilight_upper:ifclearness>0.0{twilight.upper.extend(twilight.gate_low)}"), "sky.rs writes the edge");
        // The aerial uniform is packed from the air's description (#6469): it reads the edge and
        // packs it into `preset.z`.
        let air_rs = squash(include_str!("physical_aerial/medium.rs"));
        assert!(air_rs.contains("letgate_low=sky.twilight_gate_low();"), "physical_aerial/medium.rs reads the edge");
        assert!(air_rs.contains("preset:Vec4::new(self.preset.x,self.preset.y,self.twilight_gate_low,0.0),"), "physical_aerial/medium.rs writes the edge");
        let rust_gate = fn_body(&rust, "twilight_gate");
        assert!(rust_gate.contains("smoothstep(low,b,sun_y)"), "the CPU gate: {rust_gate}");
        assert!(rust_glow.contains("twilight_gate(colours.gate_low,s.y,clearness)"), "the CPU glow takes the colours' edge");
        assert_eq!(TWILIGHT_GATE[0], -0.15);
        assert_eq!(TWILIGHT_GATE_LOW_DAWN, -0.11);
        assert_eq!(TWILIGHT_GATE_LOW_BEFORE_8403, -0.11);
        let shape = |body: &str| numbers(span(body, "lethorizon_band=", "*cos_t);"));
        assert!(shape(rust_glow).len() > 10, "the whole shape: {:?}", shape(rust_glow));
        assert_eq!(shape(sky_glow), shape(rust_glow), "sky.wesl glow shape");
        assert_eq!(numbers(span(&sky, "constTWILIGHT_HORIZON_GAIN:f32=", ";")), [TWILIGHT_HORIZON_GAIN], "sky.wesl horizon gain");
        assert_eq!(numbers(span(&sky, "constTWILIGHT_ARCH_GAIN:f32=", ";")), [TWILIGHT_ARCH_GAIN], "sky.wesl arch gain");
    }

    /// The physical sky's parts (#8403's table) add up to the sky, by day, at twilight and at
    /// night, above and below the horizon.
    #[test]
    fn physical_sky_parts_add_up_to_the_sky() {
        let sun = |y: f32| Vec3::new((1.0 - y * y).sqrt(), y, 0.0);
        for y in [0.6, 0.05, 0.0, -0.05, -0.1, -0.3] {
            for dir in [Vec3::new(1.0, 0.16, 0.0), Vec3::new(-1.0, 0.2, 0.1), Vec3::new(0.2, 0.8, 0.5), Vec3::new(0.0, -0.2, 1.0)] {
                let [single, multi, night] = eval_physical_sky_parts(dir, sun(y), 1.0);
                let whole = eval_physical_sky(dir, sun(y), 1.0);
                let sum = single + multi + night;
                assert!((sum - whole).abs().max_element() <= 1e-5 + 1e-4 * whole.max_element(), "sun {y} dir {dir}: {sum} against {whole}");
                assert!(single.min_element() >= 0.0 && multi.min_element() >= 0.0);
            }
        }
    }

    /// The twilight glow is zero by day, at night, in a hazy sky's absence of clearness and
    /// with a black weather colour; at its gate's peak it is the weather's colour times the
    /// gains, brighter on the horizon than overhead and on the sun's side than away from it.
    #[test]
    fn twilight_glow_takes_the_weathers_colour_within_its_gate() {
        let peach = Vec3::new(0.6, 0.45, 0.35);
        let lilac = Vec3::new(0.35, 0.3, 0.42);
        let colours = TwilightColours { horizon: peach, upper: lilac, gate_low: TWILIGHT_GATE[0] };
        let level = |y: f32| Vec3::new(0.0, y, -(1.0 - y * y).max(0.0).sqrt());
        for low in [TWILIGHT_GATE[0], TWILIGHT_GATE_LOW_DAWN] {
            assert_eq!(twilight_gate(low, 0.5, 1.0), 0.0, "by day");
            assert_eq!(twilight_gate(low, -0.3, 1.0), 0.0, "at night");
            assert_eq!(twilight_gate(low, 0.0, 1.0), 1.0, "at sunset");
            assert_eq!(twilight_gate(low, 0.0, 0.25), 0.25, "times clearness");
        }
        let horizon_away = Vec3::new(0.0, 0.02, 1.0).normalize();
        assert_eq!(twilight_glow(horizon_away, level(0.5), 1.0, colours), Vec3::ZERO);
        assert_eq!(twilight_glow(horizon_away, level(-0.3), 1.0, colours), Vec3::ZERO);
        assert_eq!(twilight_glow(horizon_away, level(0.0), 1.0, TwilightColours::default()), Vec3::ZERO);
        let away = twilight_glow(horizon_away, level(0.0), 1.0, colours);
        let toward = twilight_glow(Vec3::new(0.0, 0.02, -1.0).normalize(), level(0.0), 1.0, colours);
        let zenith = twilight_glow(Vec3::Y, level(0.0), 1.0, colours);
        let arch = twilight_glow(Vec3::new(0.0, 0.5, 1.0).normalize(), level(0.0), 1.0, colours);
        // The weather's hues: the band is the horizon colour times one factor, the arch the
        // upper colour.
        for (g, c) in [(away, peach), (toward, peach), (arch, lilac)] {
            let k = g.x / c.x;
            assert!(k > 0.0 && (g - c * k).abs().max_element() < 1e-5, "{g} is not the weather's colour {c}");
        }
        assert!(toward.x > away.x, "brighter on the sun's side: toward {toward} away {away}");
        assert_eq!(zenith, Vec3::ZERO, "nothing straight up");
        // Below the horizon it takes the ground's tint, as the physical sky does.
        let below = twilight_glow(Vec3::new(0.0, -0.3, 1.0).normalize(), level(0.0), 1.0, colours);
        assert!(below.x < away.x && below.z / below.x < away.z / away.x, "{below}");
    }
}
