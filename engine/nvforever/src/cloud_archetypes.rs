//! Curated 512×512 startup-baked weather-archetype Cloud Maps, 128×4 Height-Density LUT,
//! and 256×256 2D Curl-Noise displacement texture for Physical lighting (Bauer, SIGGRAPH 2019,
//! slides 14–18, 64) [documented;
//! clean-room implementation].
//!
//! - Display-value / Enhanced lighting never binds or reads these assets.
//! - Under Physical lighting, four art-directed tileable 512×512 RGBA8 weather archetypes
//!   (0: Fair Desert Cumulus, 1: Broken Mojave Convective, 2: Stratified Overcast, 3: Desert
//!   Storm Anvil) are baked deterministically on startup (~15–35 ms in release across up to 8
//!   threads, ~5.5 MiB VRAM including full mip chains) and crossfaded strictly from generic
//!   `WTHR` coverage (`amount`) and classification bitflags (never hardcoded weather EDIDs).
//! - The fair and broken layers (0, 1) are fields of noise, not pictures of clouds [design]:
//!   - `R`: the potential P, stored as its own percentile, so the share of the map above a
//!     threshold `t` is `1 - t`; the weather's cloud amount sets `t` ([`shape_params`])
//!   - `G`: the vigour V (a percentile too): the column's top and its cloud type
//!   - `B`: 0.5 (kept for the softness channel)
//!   - `A`: independent 8 km high-altitude cirrus / altostratus veil (`0..1`)
//! - The overcast and storm layers (2, 3) keep a coverage baked with its thresholds:
//!   - `R`: macro coverage & soft wispy penumbra (`0..1`)
//!   - `G`: local cloud top height / vertical build-up (`0..1`)
//!   - `B`: cloud type selector (`0` stratus .. `0.5` cumulus .. `1` storm anvil)
//!   - `A`: the cirrus veil

use bevy::asset::{load_internal_asset, uuid_handle, RenderAssetUsages};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use crate::cloud_noise::VolumeImage;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_2d_array, texture_3d, texture_storage_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    FilterMode, PipelineCache, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, StorageTextureAccess, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
    UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use fnv_world::sky::smoothstep;

/// Side length of each tileable archetype cloud map (512×512, 10 mip levels).
pub const ARCHETYPE_SIZE: u32 = 512;
pub const ARCHETYPE_MIPS: u32 = 10;
pub const ARCHETYPE_COUNT: u32 = 4;

/// Height LUT: 128 altitude samples × 4 canonical cloud types, twice: rows 0..3 the density
/// profiles the overcast and storm layers read, rows 4..7 the threshold profiles the fair and
/// broken layers read ([`bake_height_lut`]).
pub const HEIGHT_LUT_W: u32 = 128;
pub const HEIGHT_LUT_H: u32 = 8;

/// Tileable 2D displacement map (256×256 RGBA8 with its level chain): RG a divergence-free curl
/// vector, B and A two independent smooth fBm fields (used by the high cloud layer and warp
/// helpers) [design].
pub const CURL_SIZE: u32 = 256;
pub const CURL_MIPS: u32 = 9;

/// World-space span of one 512×512 archetype tile in game units (~46.7 km visual Mojave span
/// at 6,000 units/km) so grand asymmetric desert cloud formations & open sky corridors span
/// mid-sky to horizon without a repeating picket-fence pattern [design].
pub const ARCHETYPE_WORLD_SPAN: f32 = 280_000.0;

/// Side length of the periodic 256×256 GPU blurred Cloud Shadow Field (Bauer 2019 slides 33–36).
pub const SHADOW_FIELD_SIZE: u32 = 256;

/// Baked CPU bytes for all Slice 5 cloud archetype textures.
#[derive(Clone)]
pub struct BakedCloudArchetypes {
    /// 4 layers × 10 mip levels of 512×512 RGBA8 (layer-major order for Bevy/wgpu D2Array).
    pub archetype_array_bytes: Vec<u8>,
    /// 128×4 RGBA8 height-density profile LUT.
    pub height_lut_bytes: Vec<u8>,
    /// 256×256 RGBA8 tileable 2D curl-noise displacement map, [`CURL_MIPS`] levels, largest first.
    pub curl_bytes: Vec<u8>,
}

/// GPU image handles for the baked archetype cloud maps, height LUT, and 2D curl map, and for
/// the shape and detail volumes once their bake (a thread of its own) has finished.
#[derive(Resource, Clone)]
pub struct CloudArchetypeAssets {
    pub archetype_array: Handle<Image>,
    pub height_lut: Handle<Image>,
    pub curl_map: Handle<Image>,
    /// The fair and broken layers' shape volume (cloud_noise.rs `bake_volumes`); `None` until baked.
    pub shape: Option<Handle<Image>>,
    /// Their detail volume; `None` until baked.
    pub detail: Option<Handle<Image>>,
    /// The detail's measured means as the shader mixes it: wisp, billow (`CloudVolumes::detail_means`).
    pub detail_means: [f32; 2],
}

/// Generic WTHR-metric crossfade weights across the 4 archetypes `[fair, broken, overcast, storm]`.
/// Never branches on weather EDIDs; driven solely by live `amount` (`0..1`) and WTHR `DATA`
/// classification bits (`1 = Pleasant, 2 = Cloudy, 4 = Rainy, 8 = Snow`).
pub fn archetype_weights(amount: f32, classification: u8) -> [f32; 4] {
    let a = amount.clamp(0.0, 1.0);
    let rainy = (classification & 4) != 0;
    let cloudy = (classification & 2) != 0;
    let pleasant = (classification & 1) != 0;

    // Base continuous progression by sky cloud coverage.
    let fair_base = 1.0 - smoothstep(0.32, 0.58, a);
    let overcast_base = smoothstep(0.56, 0.84, a);
    let broken_base = (1.0 - fair_base - overcast_base).max(0.0);

    let mut w = [fair_base, broken_base, overcast_base, 0.0];

    if pleasant && !rainy {
        // Keep pleasant Mojave clear weathers open and sculpted.
        w[0] += 0.20 * (1.0 - smoothstep(0.45, 0.72, a));
        w[2] *= 0.80;
    }
    if cloudy && !rainy {
        // Bias cloudy weathers toward broad undulating stratocumulus bands.
        let c_lift = smoothstep(0.38, 0.72, a);
        w[2] += 0.35 * c_lift;
        w[1] += 0.15 * (1.0 - c_lift);
    }
    if rainy {
        // Rainy / storm classification brings in towering storm anvils.
        let storm = 0.45 + 0.55 * smoothstep(0.30, 0.75, a);
        w[3] += storm;
        w[0] *= 0.20;
    }

    let sum = (w[0] + w[1] + w[2] + w[3]).max(1e-6);
    [w[0] / sum, w[1] / sum, w[2] / sum, w[3] / sum]
}

/// LAB `rainstorm` (0..1): [`archetype_weights`] with the storm taking over sooner when the
/// weather's rainy bit is set [design]: the storm's share moves `rainstorm` of the way from
/// today's toward at least `0.7 + 0.3 smoothstep(0.25, 0.6, amount)` (0.7 at any amount, all of
/// it from 0.6), the other three shares scaled down together so the four still sum to one. 0, or
/// a weather without the rainy bit: [`archetype_weights`] exactly.
pub fn archetype_weights_rain(amount: f32, classification: u8, rainstorm: f32) -> [f32; 4] {
    let w = archetype_weights(amount, classification);
    let k = rainstorm.clamp(0.0, 1.0);
    if k <= 0.0 || (classification & 4) == 0 {
        return w;
    }
    let a = amount.clamp(0.0, 1.0);
    let want = 0.7 + 0.3 * smoothstep(0.25, 0.6, a);
    let storm = w[3] + (w[3].max(want) - w[3]) * k;
    let rest = 1.0 - w[3];
    if rest <= 1e-6 {
        return w;
    }
    let scale = (1.0 - storm) / rest;
    [w[0] * scale, w[1] * scale, w[2] * scale, storm]
}

/// The weights the clouds are drawn with: [`archetype_weights_rain`] with the cloud lab's
/// `rainstorm` ([`archetype_weights`] without the lab).
pub(crate) fn lab_archetype_weights(amount: f32, classification: u8) -> [f32; 4] {
    archetype_weights_rain(amount, classification, cloud_lab().edges.rainstorm)
}

// ---- Deterministic Periodic 2D Noise & Torus Primitives ----

#[inline]
fn hash2(ix: i32, iy: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(0x27d4_eb2d)
        ^ (iy as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

#[inline]
fn hash_f32(ix: i32, iy: i32, seed: u32) -> f32 {
    (hash2(ix, iy, seed) & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn fade5(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn wrap_i32(v: i32, period: i32) -> i32 {
    let m = v % period;
    if m < 0 { m + period } else { m }
}

/// Periodic 2D gradient noise in `[-1, 1]` on the unit torus `[0, 1)^2` with integer `period`.
fn perlin2(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let x = u.rem_euclid(1.0) * period as f32;
    let y = v.rem_euclid(1.0) * period as f32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fade5(fx);
    let uy = fade5(fy);

    let grad = |cx: i32, cy: i32, dx: f32, dy: f32| -> f32 {
        let h = hash2(wrap_i32(cx, period), wrap_i32(cy, period), seed);
        let ang = (h & 0x3ff) as f32 * (std::f32::consts::TAU / 1024.0);
        ang.cos() * dx + ang.sin() * dy
    };

    let n00 = grad(ix, iy, fx, fy);
    let n10 = grad(ix + 1, iy, fx - 1.0, fy);
    let n01 = grad(ix, iy + 1, fx, fy - 1.0);
    let n11 = grad(ix + 1, iy + 1, fx - 1.0, fy - 1.0);
    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    (nx0 + (nx1 - nx0) * uy) * std::f32::consts::SQRT_2
}

/// Multi-octave periodic 2D fBM in `[0, 1]`.
fn fbm2(u: f32, v: f32, base_period: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut p = base_period;
    for o in 0..octaves {
        sum += amp * (0.5 + 0.5 * perlin2(u, v, p, seed.wrapping_add(o * 97)));
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    (sum / norm).clamp(0.0, 1.0)
}

/// Periodic 2D Worley cellular field (`1.0 - min_dist`, billowing inverted cells in `[0, 1]`).
fn worley2(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let x = u.rem_euclid(1.0) * period as f32;
    let y = v.rem_euclid(1.0) * period as f32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let mut best = 4.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = wrap_i32(ix + dx, period);
            let cy = wrap_i32(iy + dy, period);
            let ox = dx as f32 + 0.12 + 0.76 * hash_f32(cx, cy, seed);
            let oy = dy as f32 + 0.12 + 0.76 * hash_f32(cx, cy, seed.wrapping_add(1337));
            let d2 = (ox - fx) * (ox - fx) + (oy - fy) * (oy - fy);
            if d2 < best {
                best = d2;
            }
        }
    }
    (1.0 - best.sqrt().min(1.0)).clamp(0.0, 1.0)
}

/// Divergence-free 2D curl vector of a multi-octave periodic streamfunction `psi(u, v)`.
fn curl2(u: f32, v: f32, base_period: i32, octaves: u32, seed: u32) -> (f32, f32) {
    let eps = 0.5 / 512.0;
    let psi = |x: f32, y: f32| {
        let mut s = 0.0;
        let mut amp = 1.0;
        let mut p = base_period;
        for o in 0..octaves {
            s += amp * perlin2(x, y, p, seed.wrapping_add(o * 131));
            amp *= 0.5;
            p *= 2;
        }
        s
    };
    let dpsi_dy = (psi(u, v + eps) - psi(u, v - eps)) / (2.0 * eps);
    let dpsi_dx = (psi(u + eps, v) - psi(u - eps, v)) / (2.0 * eps);
    // Normalize by base frequency so amplitude stays ~O(1).
    let inv = 1.0 / (base_period as f32 * std::f32::consts::TAU);
    (dpsi_dy * inv, -dpsi_dx * inv)
}

// ---- The fair and broken layers: a potential field made of noise [design] ----
//
// These two maps hold no picture of clouds. R is a potential built from noise and stored as its
// own percentile P, so the share of a map above a threshold t is 1 - t and the weather's cloud
// amount sets t ([`shape_params`]). G is the vigour V (the column's top and type), a percentile
// too. Both layers come from the same fields and seeds, so a change of weather morphs one sky
// instead of cross-fading two unrelated ones.

/// Octave gain of [`fbm_h`]: 2^-0.65, a rougher outline than the 0.5 of [`fbm2`] gives [design].
const FBM_H_GAIN: f32 = 0.637;

/// Signed fBm on the unit torus: like [`fbm2`], with octave amplitudes falling by
/// [`FBM_H_GAIN`]. In `[-1, 1]`.
fn fbm_h(u: f32, v: f32, base_period: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut p = base_period;
    for o in 0..octaves {
        sum += amp * perlin2(u, v, p, seed.wrapping_add(o * 97));
        norm += amp;
        amp *= FBM_H_GAIN;
        p *= 2;
    }
    sum / norm
}

/// Cells of unequal strength on the unit torus: the highest of the 3×3 neighbouring cells'
/// domes, `height * (1 - d^2 / radius^2)`, in `[0, 1]`. Centres as [`worley2`]; radius 0.75 to
/// 1.12 cells (no dome reaches past the neighbours looked at, so the field has no steps);
/// height `0.35 + 0.65 hash^1.7`: few strong cells, many weak ones [design].
fn bump2(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let x = u.rem_euclid(1.0) * period as f32;
    let y = v.rem_euclid(1.0) * period as f32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let mut best = 0.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = wrap_i32(ix + dx, period);
            let cy = wrap_i32(iy + dy, period);
            let ox = dx as f32 + 0.12 + 0.76 * hash_f32(cx, cy, seed);
            let oy = dy as f32 + 0.12 + 0.76 * hash_f32(cx, cy, seed.wrapping_add(1337));
            let radius = 0.75 + 0.37 * hash_f32(cx, cy, seed.wrapping_add(2671));
            let height = 0.35 + 0.65 * hash_f32(cx, cy, seed.wrapping_add(4001)).powf(1.7);
            let d2 = (ox - fx) * (ox - fx) + (oy - fy) * (oy - fy);
            best = best.max(height * (1.0 - d2 / (radius * radius)));
        }
    }
    best.clamp(0.0, 1.0)
}

/// One texel of the fields the fair and broken layers share, `[m, c, f, pc_low]` [design]:
/// `m` the sweeping macro weather fronts (140k, 70k and 35k units), `c` gradient noise dilated
/// by multi-scale cumulus cells (35k, 17.5k and 9k units) so grand banks, hero towers and small
/// scattered puffs coexist instead of uniform-sized lozenges, `f` the fringe (8.7k and 4.4k),
/// `pc_low` the two widest octaves of the gradient noise in `c`, for the vigour.
fn eval_shared(u: f32, v: f32) -> [f32; 4] {
    let (du0, dv0) = curl2(u, v, 2, 2, 11_003);
    let (du1, dv1) = curl2(u, v, 5, 2, 12_007);
    let wu = u + 0.062 * du0 + 0.020 * du1;
    let wv = v + 0.062 * dv0 + 0.020 * dv1;
    let m = fbm_h(wu, wv, 2, 3, 13_001);
    let pc = 0.5 + 0.5 * fbm_h(wu, wv, 5, 4, 14_009);
    let cells = 0.54 * bump2(wu, wv, 8, 15_013)
        + 0.30 * bump2(wu, wv, 16, 16_001)
        + 0.16 * worley2(wu, wv, 31, 17_011);
    let c = pc + (1.0 - pc) * cells;
    let f = fbm_h(wu, wv, 32, 2, 18_013);
    let pc_low = 0.5 + 0.5 * fbm_h(wu, wv, 5, 2, 14_009);
    [m, c, f, pc_low]
}

/// Each value's percentile among `raw`, `0..=1`: 4,096 bins, linear inside a bin. Monotone and
/// pointwise, so a field that tiles still tiles; the share of the result above `t` is `1 - t`.
fn equalise(raw: &[f32]) -> Vec<f32> {
    const BINS: usize = 4096;
    if raw.is_empty() {
        return Vec::new();
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &x in raw {
        lo = lo.min(x);
        hi = hi.max(x);
    }
    let scale = BINS as f32 / (hi - lo).max(1e-12);
    let bin_of = |x: f32| (((x - lo) * scale) as usize).min(BINS - 1);
    let mut hist = vec![0u32; BINS];
    for &x in raw {
        hist[bin_of(x)] += 1;
    }
    let mut below = vec![0u32; BINS];
    for b in 1..BINS {
        below[b] = below[b - 1] + hist[b - 1];
    }
    let inv_n = 1.0 / raw.len() as f32;
    raw.iter()
        .map(|&x| {
            let b = bin_of(x);
            let within = ((x - lo) * scale - b as f32).clamp(0.0, 1.0);
            (below[b] as f32 + within * hist[b] as f32) * inv_n
        })
        .collect()
}

/// A `0..=1` value as a byte, dithered by half a step either way, so a wide ramp read from the
/// map shows no contour lines [design].
fn dither_byte(x: f32, px: usize, py: usize, salt: u32) -> u8 {
    let d = hash_f32(px as i32, py as i32, 0x00d1_7e55 ^ salt);
    (x.clamp(0.0, 1.0) * 255.0 + d).floor().clamp(0.0, 255.0) as u8
}

/// Fill `buf` row by row (`row_len` items a row) on up to `workers` threads: `fill(y, row)`.
pub(crate) fn par_rows<T: Send>(buf: &mut [T], row_len: usize, workers: usize, fill: impl Fn(usize, &mut [T]) + Sync) {
    if workers <= 1 {
        for (y, row) in buf.chunks_mut(row_len).enumerate() {
            fill(y, row);
        }
        return;
    }
    let rows = buf.len() / row_len;
    let rows_per_chunk = rows.div_ceil(workers).max(1);
    let fill = &fill;
    std::thread::scope(|scope| {
        for (chunk_idx, chunk) in buf.chunks_mut(rows_per_chunk * row_len).enumerate() {
            scope.spawn(move || {
                for (dy, row) in chunk.chunks_mut(row_len).enumerate() {
                    fill(chunk_idx * rows_per_chunk + dy, row);
                }
            });
        }
    });
}

/// Level 0 (RGBA8) of the fair (0) and broken (1) layers, in two passes [design]: the shared
/// fields once, then each layer's potential, stored as its percentile. R = P, G = V, B = 0.5
/// (the softness channel, not made yet), A = the cirrus veil as before.
fn bake_cell_layers(workers: usize) -> [Vec<u8>; 2] {
    let side = ARCHETYPE_SIZE as usize;
    let n = side * side;
    let mut shared = vec![[0.0f32; 4]; n];
    par_rows(&mut shared, side, workers, |y, row| {
        let v = (y as f32 + 0.5) / side as f32;
        for (x, out) in row.iter_mut().enumerate() {
            *out = eval_shared((x as f32 + 0.5) / side as f32, v);
        }
    });
    // The systems as a percentile; the cells centred on their mean, about -0.5..0.5.
    let me = equalise(&shared.iter().map(|s| s[0]).collect::<Vec<_>>());
    let (mut lo, mut hi, mut sum) = (f32::MAX, f32::MIN, 0.0f64);
    for s in &shared {
        lo = lo.min(s[1]);
        hi = hi.max(s[1]);
        sum += f64::from(s[1]);
    }
    let mean = (sum / n as f64) as f32;
    let inv_range = 1.0 / (hi - lo).max(1e-6);
    let vigour = equalise(&(0..n).map(|i| 0.65 * me[i] + 0.35 * shared[i][3]).collect::<Vec<_>>());
    // Independent low-frequency spatial cloud-regime field (channel B of layers 0 & 1) so a
    // single clear sky naturally mixes flat-bottomed fair humilis, rounded mediocris, taller
    // congestus, and gently lifted outer altocumulus sheets across the sky dome.
    let mut regime_raw = vec![0.0f32; n];
    par_rows(&mut regime_raw, side, workers, |y, row| {
        let v = (y as f32 + 0.5) / side as f32;
        for (x, out) in row.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / side as f32;
            let (du, dv) = curl2(u, v, 2, 1, 23_011);
            let wu = u + 0.045 * du;
            let wv = v + 0.045 * dv;
            *out = fbm2(wu, wv, 2, 3, 24_007);
        }
    });
    let regime = equalise(&regime_raw);

    [0u32, 1].map(|layer| {
        let raw: Vec<f32> = (0..n)
            .map(|i| {
                let cn = (shared[i][1] - mean) * inv_range;
                // Fair: the cells decide and the systems gate them; broken: the systems fill in.
                let reach = if layer == 0 { 0.55 + 0.25 * me[i] } else { 0.45 };
                me[i] + reach * cn + 0.05 * shared[i][2]
            })
            .collect();
        let p = equalise(&raw);
        let mut level0 = vec![0u8; n * 4];
        par_rows(&mut level0, side * 4, workers, |y, row| {
            let v = (y as f32 + 0.5) / side as f32;
            for x in 0..side {
                let u = (x as f32 + 0.5) / side as f32;
                let i = y * side + x;
                let cirrus = if layer == 0 {
                    eval_cirrus(u, v, 0.04, 3001) * 0.62
                } else {
                    eval_cirrus(u, v, 0.14, 3037) * 0.70
                };
                row[x * 4] = dither_byte(p[i], x, y, layer * 4);
                row[x * 4 + 1] = dither_byte(vigour[i], x, y, layer * 4 + 1);
                row[x * 4 + 2] = dither_byte(regime[i], x, y, layer * 4 + 2);
                row[x * 4 + 3] = (cirrus.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        });
        level0
    })
}

/// Evaluate broad, feathery, wind-brushed 8 km desert cirrus & altocumulus mares'-tail streaks
/// (`0..1`). Multi-scale directional fBm with soft sweeping plume envelopes (no razor-thin
/// squiggly worms, so the shader can sample crisply near mip 0.5 instead of blurring by 3 mips).
fn eval_cirrus(u: f32, v: f32, density_bias: f32, seed: u32) -> f32 {
    // Gentle long-wavelength jet-stream arc (period 1-2 only).
    let (wx, wy) = curl2(u, v, 2, 2, seed.wrapping_add(501));
    let wu = u + wx * 0.032;
    let wv = v + wy * 0.032;
    // Rotate 45° into upper-level jet-stream frame (`along` = wind axis, `across` = cross-wind).
    let along = wu + wv;
    let across = wv - wu;
    // Layered feathery ice plumes + brushed filaments (broad enough to read cleanly without mip-3 blur).
    let plumes = fbm2(along, across * 3.0, 2, 4, seed.wrapping_add(709));
    let fibers = fbm2(along * 2.0, across * 6.0, 2, 4, seed.wrapping_add(919));
    // Sweeping patchy sky corridors so cirrus forms natural high-altitude streaks, not a blanket.
    let corridor = fbm2(along, across * 2.0, 1, 3, seed.wrapping_add(1103));
    let raw = plumes * 0.62 + fibers * 0.38;
    let streaks = smoothstep(0.46 - density_bias * 0.65, 0.82 - density_bias * 0.30, raw);
    let gated = streaks * smoothstep(0.34 - density_bias * 0.25, 0.72, corridor);
    (gated * (0.45 + 0.55 * gated.sqrt())).clamp(0.0, 1.0)
}

/// One texel of the overcast (2) and storm (3) layers, which keep their own recipes and
/// channels: R coverage, G top height, B cloud type, A cirrus.
fn eval_archetype_pixel(layer: u32, u: f32, v: f32) -> [u8; 4] {
    // Multi-scale divergence-free curl warp of the lookups.
    let seed = 1009u32.wrapping_add(layer * 4099);
    let (wx1, wy1) = curl2(u, v, 2, 2, seed);
    let (wx2, wy2) = curl2(u, v, 5, 2, seed.wrapping_add(211));
    let (wx3, wy3) = curl2(u, v, 9, 1, seed.wrapping_add(277));
    let wu = u + wx1 * 0.115 + wx2 * 0.048 + wx3 * 0.016;
    let wv = v + wy1 * 0.115 + wy2 * 0.048 + wy3 * 0.016;

    let (cov, height, kind, cirrus) = match layer {
        // Archetype 2: Stratified Overcast (sweeping altostratus bands with luminous breaks)
        2 => {
            let band_u = wu + wv;
            let band_v = wv - wu;
            // Broad sweeping undulating sky bands + medium rolls.
            let sweep = fbm2(band_u, band_v * 2.0, 2, 4, seed.wrapping_add(733));
            let rolls = fbm2(band_u * 2.0, band_v * 4.0, 3, 3, seed.wrapping_add(857));
            // Bold diagonal sunlit break channels where warm cream light glows through the deck.
            let sunbreak = fbm2(band_u, band_v * 2.0, 1, 3, seed.wrapping_add(971));
            let fissure = smoothstep(0.54, 0.84, sunbreak);
            let bands = smoothstep(0.22, 0.78, sweep * 0.70 + rolls * 0.30);
            let deck = (0.36 + 0.72 * bands - 0.56 * fissure * (1.0 - 0.38 * bands)).clamp(0.08, 1.0);
            let fine_fbm = fbm2(wu, wv, 8, 4, seed.wrapping_add(307));
            let cov = (deck * (0.86 + 0.14 * fine_fbm)).clamp(0.08, 1.0);
            // Thick moody bands (0.82) vs thin glowing sunlit breaks (0.16).
            let height = (0.16 + 0.72 * smoothstep(0.22, 0.92, cov) * (0.76 + 0.28 * rolls)).clamp(0.14, 0.90);
            let kind = (0.06 + 0.34 * smoothstep(0.32, 0.92, rolls)).clamp(0.04, 0.44);
            let cirrus = (0.48 + 0.42 * eval_cirrus(u, v, 0.28, 3089)).clamp(0.0, 1.0);
            (cov, height, kind, cirrus)
        }
        // Archetype 3: Desert Storm / Towering Cumulonimbus Anvil (no Voronoi seams!)
        _ => {
            let front = fbm2(wu, wv, 2, 5, seed.wrapping_add(1013));
            let surge = fbm2(wu + 0.37, wv + 0.19, 4, 4, seed.wrapping_add(1151));
            let billow_cells = worley2(wu, wv, 7, seed.wrapping_add(419));
            let anvil_raw = (front * 0.68 + surge * 0.32 + 0.10 * billow_cells).clamp(0.0, 1.0);
            let cov = (0.24 + 0.76 * smoothstep(0.24, 0.82, anvil_raw)).clamp(0.22, 1.0);
            let height = (0.35 + 0.65 * smoothstep(0.24, 0.86, cov * (0.72 + 0.34 * surge))).clamp(0.25, 1.0);
            let kind = (0.70 + 0.30 * smoothstep(0.38, 0.90, height)).clamp(0.65, 1.0);
            let cirrus = (0.55 + 0.45 * eval_cirrus(u, v, 0.34, 3163)).clamp(0.0, 1.0);
            (cov, height, kind, cirrus)
        }
    };

    [
        (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (height.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (kind.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (cirrus.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

fn downsample_rgba8(prev: &[u8], w: u32, h: u32) -> Vec<u8> {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let sy0 = (y * 2).min(h - 1);
        let sy1 = (y * 2 + 1).min(h - 1);
        for x in 0..nw {
            let sx0 = (x * 2).min(w - 1);
            let sx1 = (x * 2 + 1).min(w - 1);
            let dst = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                let s00 = prev[((sy0 * w + sx0) * 4) as usize + c] as u32;
                let s10 = prev[((sy0 * w + sx1) * 4) as usize + c] as u32;
                let s01 = prev[((sy1 * w + sx0) * 4) as usize + c] as u32;
                let s11 = prev[((sy1 * w + sx1) * 4) as usize + c] as u32;
                out[dst + c] = ((s00 + s10 + s01 + s11 + 2) / 4) as u8;
            }
        }
    }
    out
}

/// The softness `z` the height LUT's G holds as `(z - Z_MIN) / Z_SPAN`: the stretch of the
/// profile over which a cloud goes from its edge to its core (`cloud_archetype_march.wesl`).
const Z_MIN: f32 = 0.35;
const Z_SPAN: f32 = 1.4;

/// The fair and broken layers' height profile for cloud type `kind` (0 stratus, 1 humilis,
/// 2 mediocris, 3 anvil) at the column's local height `h` [design, starting values]:
/// `(raise, z, wisp)`. The raise is how far the height lifts the threshold on the map, 0 at the
/// widest level and 1 at the column's top: a cloud is the stack of the map's contours, wide at
/// the base and closing over the map's peaks; an exponent over 1 gives bulging flanks. `z` is
/// the softness (firm crowns, torn bases), `wisp` how far the detail noise reaches.
fn cell_profile(kind: u32, h: f32) -> (f32, f32, f32) {
    let rise = |h0: f32, e: f32| ((h - h0) / (1.0 - h0)).clamp(0.0, 1.0).powf(e);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    match kind {
        0 => (rise(0.10, 1.0), lerp(1.25, 0.95, smoothstep(0.05, 0.60, h)), 0.45),
        1 => (
            rise(0.10, 1.5),
            lerp(1.35, 0.60, smoothstep(0.03, 0.50, h)),
            0.15 + 0.75 * (1.0 - smoothstep(0.05, 0.35, h)),
        ),
        2 => (
            rise(0.08, 1.9),
            lerp(1.30, 0.45, smoothstep(0.03, 0.40, h)),
            0.10 + 0.75 * (1.0 - smoothstep(0.04, 0.28, h)),
        ),
        _ => {
            // The dip under the anvil is its overhang.
            let bell = (-((h - 0.80) / 0.10).powi(2)).exp();
            let anvil = smoothstep(0.70, 0.90, h);
            (
                (rise(0.05, 2.4) - 0.22 * bell).max(0.0),
                0.50 + 0.80 * (1.0 - smoothstep(0.03, 0.30, h)) + 0.60 * anvil,
                (0.10 + 0.75 * (1.0 - smoothstep(0.03, 0.25, h)) + 0.60 * anvil).min(1.0),
            )
        }
    }
}

/// Bake the `128×8` RGBA8 height LUT.
///
/// Rows 0..3, the overcast and storm layers' density profiles:
/// - `R`: vertical density envelope `density(h)`
/// - `G`: erosion softness (`1.0` = strong wispy carving at base/crown, lower in dense core)
/// - `B`: 2D curl-wisp warp amplitude (stronger wispy shear at base & anvil top)
/// - `A`: ambient vertical lift (`0.28` at flat base -> `1.0` at sunlit crown)
///
/// Rows 4..7, the fair and broken layers' threshold profiles ([`cell_profile`]): `R` the raise
/// (1 in the last texel, so every column closes), `G` the softness `(z - Z_MIN) / Z_SPAN`, `B`
/// the wisp share, `A` the ambient lift of the same cloud type above.
fn bake_height_lut() -> Vec<u8> {
    let mut out = vec![0u8; (HEIGHT_LUT_W * HEIGHT_LUT_H * 4) as usize];
    for row in 0..HEIGHT_LUT_H {
        for x in 0..HEIGHT_LUT_W {
            let h = (x as f32 + 0.5) / HEIGHT_LUT_W as f32;
            let (density, erode, curl, amb) = match row {
                4..=7 => {
                    let kind = row - 4;
                    let (raise, z, wisp) = cell_profile(kind, h);
                    let raise = if x + 1 == HEIGHT_LUT_W { 1.0 } else { raise };
                    let a = match kind {
                        0 => 0.35 + 0.65 * smoothstep(0.05, 0.50, h),
                        1 => 0.28 + 0.72 * smoothstep(0.04, 0.72, h),
                        2 => 0.24 + 0.76 * smoothstep(0.04, 0.85, h),
                        _ => 0.18 + 0.82 * smoothstep(0.04, 0.90, h),
                    };
                    (raise, (z - Z_MIN) / Z_SPAN, wisp, a)
                }
                // Row 0: Stratus / Altostratus Overcast deck (broad flat base & gentle layered top)
                0 => {
                    let d = smoothstep(0.02, 0.16, h) * (1.0 - smoothstep(0.32, 0.62, h));
                    let e = 0.55 + 0.35 * (1.0 - d);
                    let c = 0.55 + 0.35 * smoothstep(0.25, 0.58, h);
                    let a = 0.35 + 0.65 * smoothstep(0.05, 0.50, h);
                    (d, e, c, a)
                }
                // Row 1: Cumulus Humilis (classic soft-bottomed desert puff tapering into rounded peak)
                1 => {
                    let d = smoothstep(0.02, 0.18, h) * (1.0 - smoothstep(0.50, 0.92, h));
                    let e = 0.46 + 0.44 * (1.0 - d * 0.75);
                    let c = 0.75 * (1.0 - smoothstep(0.0, 0.34, h)) + 0.40 * smoothstep(0.45, 0.85, h);
                    let a = 0.28 + 0.72 * smoothstep(0.04, 0.72, h);
                    (d, e, c, a)
                }
                // Row 2: Cumulus Mediocris (hero sculpted New Austin desert cumulus dome, never flat-topped)
                2 => {
                    let d = smoothstep(0.02, 0.16, h) * (1.0 - smoothstep(0.58, 0.99, h));
                    let e = 0.40 + 0.52 * (1.0 - d * 0.80);
                    let c = 0.80 * (1.0 - smoothstep(0.0, 0.30, h)) + 0.50 * smoothstep(0.55, 0.98, h);
                    let a = 0.24 + 0.76 * smoothstep(0.04, 0.85, h);
                    (d, e, c, a)
                }
                // Row 3: Cumulonimbus / Desert Storm Anvil (tall column + sheared anvil crown)
                _ => {
                    let col = smoothstep(0.01, 0.10, h) * (1.0 - smoothstep(0.76, 0.99, h));
                    let anvil = smoothstep(0.66, 0.82, h) * (1.0 - smoothstep(0.88, 1.0, h)) * 0.85;
                    let d = col.max(anvil);
                    let e = 0.32 + 0.56 * (1.0 - d * 0.82);
                    let c = 0.65 * (1.0 - smoothstep(0.0, 0.22, h)) + 0.85 * smoothstep(0.68, 0.95, h);
                    let a = 0.18 + 0.82 * smoothstep(0.04, 0.90, h);
                    (d, e, c, a)
                }
            };
            let dst = ((row * HEIGHT_LUT_W + x) * 4) as usize;
            out[dst] = (density.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out[dst + 1] = (erode.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out[dst + 2] = (curl.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out[dst + 3] = (amb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    out
}

/// Bake the `256×256` RGBA8 tileable 2D displacement map with its level chain. RG: the curl of
/// a periodic stream function, level 0 the bytes the map always had (the overcast and storm
/// layers and the cirrus read them). B and A: two scalars unrelated to it and to each other,
/// each spread about one half by its own largest deviation; B displaces the detail lookup
/// vertically [design].
fn bake_curl_map() -> Vec<u8> {
    let texels = (CURL_SIZE * CURL_SIZE) as usize;
    let mut raw = vec![[0.0f32; 4]; texels];
    let mut max_abs = [1e-5f32; 3];
    for y in 0..CURL_SIZE {
        let v = (y as f32 + 0.5) / CURL_SIZE as f32;
        for x in 0..CURL_SIZE {
            let u = (x as f32 + 0.5) / CURL_SIZE as f32;
            let (cx, cy) = curl2(u, v, 4, 3, 7919);
            let b = fbm2(u, v, 4, 3, 30_011) - 0.5;
            let a = fbm2(u, v, 2, 3, 31_013) - 0.5;
            raw[(y * CURL_SIZE + x) as usize] = [cx, cy, b, a];
            max_abs[0] = max_abs[0].max(cx.abs()).max(cy.abs());
            max_abs[1] = max_abs[1].max(b.abs());
            max_abs[2] = max_abs[2].max(a.abs());
        }
    }
    let inv = max_abs.map(|m| 0.5 / m);
    let mut level = vec![0u8; texels * 4];
    for (px, t) in level.as_chunks_mut::<4>().0.iter_mut().zip(&raw) {
        for (c, byte) in px.iter_mut().enumerate() {
            *byte = ((0.5 + t[c] * inv[c.saturating_sub(1)]).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    let mut out = Vec::with_capacity(texels * 4 * 4 / 3 + 4);
    let mut side = CURL_SIZE;
    for mip in 0..CURL_MIPS {
        out.extend_from_slice(&level);
        if mip + 1 < CURL_MIPS {
            level = downsample_rgba8(&level, side, side);
            side = (side / 2).max(1);
        }
    }
    out
}

/// Deterministically bake all 4 512×512 archetype maps (with full 10-mip chains), the 128×4
/// height LUT, and the 256×256 curl-noise map in parallel across up to 8 worker threads.
pub fn bake_all() -> BakedCloudArchetypes {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let side = ARCHETYPE_SIZE as usize;

    let mut level0s: Vec<Vec<u8>> = bake_cell_layers(workers).into();
    for layer in 2..ARCHETYPE_COUNT {
        let mut level0 = vec![0u8; side * side * 4];
        par_rows(&mut level0, side * 4, workers, |y, row| {
            let v = (y as f32 + 0.5) / side as f32;
            for x in 0..side {
                let u = (x as f32 + 0.5) / side as f32;
                row[x * 4..x * 4 + 4].copy_from_slice(&eval_archetype_pixel(layer, u, v));
            }
        });
        level0s.push(level0);
    }

    let mut per_layer_mips: Vec<Vec<u8>> = Vec::with_capacity(ARCHETYPE_COUNT as usize);
    for level0 in level0s {
        let mut chain = Vec::with_capacity(side * side * 4 * 4 / 3 + 64);
        let mut cur = level0;
        let mut cw = ARCHETYPE_SIZE;
        let mut ch = ARCHETYPE_SIZE;
        for mip in 0..ARCHETYPE_MIPS {
            chain.extend_from_slice(&cur);
            if mip + 1 < ARCHETYPE_MIPS {
                cur = downsample_rgba8(&cur, cw, ch);
                cw = (cw / 2).max(1);
                ch = (ch / 2).max(1);
            }
        }
        per_layer_mips.push(chain);
    }

    let total: usize = per_layer_mips.iter().map(Vec::len).sum();
    let mut archetype_array_bytes = Vec::with_capacity(total);
    for chain in per_layer_mips {
        archetype_array_bytes.extend_from_slice(&chain);
    }

    let height_lut_bytes = bake_height_lut();
    let curl_bytes = bake_curl_map();
    BakedCloudArchetypes { archetype_array_bytes, height_lut_bytes, curl_bytes }
}

fn build_gpu_images(images: &mut Assets<Image>, baked: &BakedCloudArchetypes) -> CloudArchetypeAssets {
    let mut array_img = Image {
        data: Some(baked.archetype_array_bytes.clone()),
        texture_descriptor: bevy::render::render_resource::TextureDescriptor {
            label: Some("nvf_cloud_archetypes_array"),
            size: Extent3d {
                width: ARCHETYPE_SIZE,
                height: ARCHETYPE_SIZE,
                depth_or_array_layers: ARCHETYPE_COUNT,
            },
            mip_level_count: ARCHETYPE_MIPS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: bevy::render::render_resource::TextureUsages::TEXTURE_BINDING
                | bevy::render::render_resource::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            address_mode_w: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        }),
        texture_view_descriptor: Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..default()
        }),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    array_img.data_order = bevy::render::render_resource::TextureDataOrder::LayerMajor;
    let archetype_array = images.add(array_img);

    let mut lut_img = Image::new(
        Extent3d { width: HEIGHT_LUT_W, height: HEIGHT_LUT_H, depth_or_array_layers: 1 },
        TextureDimension::D2,
        baked.height_lut_bytes.clone(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    lut_img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    let height_lut = images.add(lut_img);

    // Full mip chain (mip-major order for a single 2D layer).
    let mut curl_img = Image {
        data: Some(baked.curl_bytes.clone()),
        texture_descriptor: bevy::render::render_resource::TextureDescriptor {
            label: Some("nvf_cloud_curl_map"),
            size: Extent3d { width: CURL_SIZE, height: CURL_SIZE, depth_or_array_layers: 1 },
            mip_level_count: CURL_MIPS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: bevy::render::render_resource::TextureUsages::TEXTURE_BINDING
                | bevy::render::render_resource::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        }),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    curl_img.data_order = bevy::render::render_resource::TextureDataOrder::MipMajor;
    let curl_map = images.add(curl_img);

    CloudArchetypeAssets { archetype_array, height_lut, curl_map, shape: None, detail: None, detail_means: [0.5; 2] }
}

const MARCH_SHADER_HANDLE: Handle<Shader> = uuid_handle!("e4a7c812-3f91-4b6e-9d2a-5c18f0e23a64");
const SHADOW_SHADER_HANDLE: Handle<Shader> = uuid_handle!("b7c3e904-2d18-4f5a-8e31-9a40d6f2c1b8");

/// Uniform uploaded to `@group(2) @binding(0)` of `medium_trace.wesl` (via
/// `cloud_archetype_march.wesl`) under Physical lighting. Layout: 576 bytes (36 × vec4: 14
/// the look's, 22 the lab's).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct CloudArchetypeUniform {
    pub weights: Vec4,
    pub map_xform: Vec4,
    pub domain: Vec4,
    pub light_dir: Vec4,
    pub sun_color: Vec4,
    pub sky_upper: Vec4,
    pub sky_horizon: Vec4,
    pub ground_bounce: Vec4,
    /// rgb: linear lightning flash radiance from `SkyState::flash` (zero when not flashing);
    /// w: overcast/storm billow contrast gain.
    pub flash: Vec4,
    /// xyz: world-space (Bevy) center of the active lightning strike inside the cloud shell
    /// (Bauer 2019 slide 40); w: inverse falloff radius (`1.0 / LIGHTNING_STRIKE_RADIUS`).
    pub flash_pos: Vec4,
    /// xy: [`archetype_wind`], the drift in world units for the noise and the curl;
    /// z: detail mip bias offset (default -1.0); w: low-sun underside grazing gain (`sunset`, default 1.0).
    pub wind: Vec4,
    /// [`ShapeParams`] for the fair and broken layers: y the threshold `t` on their percentile,
    /// z the window; x (1.0); w body curl-warp floor (`bodywarp`, default 0.25).
    pub shape: Vec4,
    /// xy: the column's top at vigour 0 and 1; zw: the cloud type at vigour 0 and 1.
    pub shape2: Vec4,
    /// The fair and broken layers: x the shape noise's carve, y and z the detail volume's
    /// measured means as wisps and as billows ([`CloudArchetypeAssets::detail_means`]), w the
    /// stops of the mantle ([`mantle_extinction`]).
    pub carve: Vec4,
    /// LAB ([`cloud_lab`]): light model, edge ramp, sun reach, second octave's depth share.
    pub lab0: Vec4,
    /// LAB: detail carve gain, ambient gain, direct gain, height bend gain.
    pub lab1: Vec4,
    /// LAB: back-scatter floor, up/down tap reach, curl displacement gain, sky light floor.
    pub lab2: Vec4,
    /// LAB light 2: the two lobes, the second octave's weight, the cap on a lobe's peak.
    pub lab3: Vec4,
    /// LAB light 2: gains on the zenith, the horizon ring, the ground and the low-sun veil.
    pub lab4: Vec4,
    /// LAB: in-cloud step share, ambient dimming by sun depth, detail carve rescale, cirrus strength.
    pub lab5: Vec4,
    /// LAB: x cirrus mip delta, y cirrus bend gain, z shadow mode (0 legacy 6-tap, 1 blurred shadow
    /// field + 2 local taps, 2 blurred shadow field + 1 local tap), w local billow shadow gain.
    pub lab6: Vec4,
    /// LAB: x 3rd deep diffusion octave attenuation (`att2`), y 3rd octave weight (`w2`),
    /// z crown edge ramp (`edgetop`), w base edge ramp (`edgebot`).
    pub lab7: Vec4,
    /// LAB: x vigour tower exponent (`tower`), y shape-volume vertical stretch (`yshape`),
    /// z phase mode (`phase`: 0 dual HG, 1 Draine + soft g1), w far horizon haze assist (`farhaze`).
    pub lab8: Vec4,
    /// LAB edges ([`EdgeLab`]): x `feather`, y `vapour`, z `toe`; w unused (0).
    pub lab9: Vec4,
    /// LAB variety: xy unused (0), z `carvevar`, w `shapewarp`.
    pub lab10: Vec4,
    /// LAB variety: x `shapemix`, y `shapescale`; zw unused (0).
    pub lab11: Vec4,
    /// LAB per-cloud range ([`EdgeLab`]): x `varsoft`; yzw unused (0).
    pub lab12: Vec4,
    /// LAB x `softshade` ([`EdgeLab::uniform_soft_shade`]), y `fringe`
    /// ([`EdgeLab::uniform_fringe`]), z `overhaze` ([`EdgeLab::uniform_over_haze`], read by
    /// medium_trace.wesl), w `highbreak` ([`EdgeLab::uniform_high_break`]). The slot keeps the
    /// slots after it in their places.
    pub pad13: Vec4,
    /// LAB per-cloud body ([`EdgeLab::uniform_cloud`]): x the depth of the thinning (`vardens`),
    /// y `varcarve`, z `varwarp`, w `varmix`.
    pub lab14: Vec4,
    /// LAB day deal ([`day_deal_terms`]): x the day's deal, y the next day's, z the turn toward it.
    pub lab15: Vec4,
    /// LAB thickness ([`EdgeLab::uniform_thin`]): x `thinfade`, y `thinstart`; zw 0.
    pub lab16: Vec4,
    /// LAB form ([`EdgeLab::uniform_form`]): x `varsize`, y `tufts`, z `varflat`, w `fragments`.
    pub lab17: Vec4,
    /// LAB deck ([`EdgeLab::uniform_deck`]): x `relief`, y `deckshade`, z `storm`, w `lidcap`.
    pub lab18: Vec4,
    /// LAB: x `varheight` ([`EdgeLab::uniform_height`]); the high layer ([`high_layer_terms`]):
    /// y its amount (0 off), z its scale, w its wispiness.
    pub lab19: Vec4,
    /// LAB high layer: xy its own drift in world units ([`high_drift`]), z the shipped cirrus
    /// veil's fade (`high`, less while the layer's amount is small: [`high_layer_terms`]), xyz all
    /// 0 with the layer off; w `deckfog` ([`EdgeLab::uniform_deck_fog`], read by medium_trace.wesl).
    pub lab20: Vec4,
    /// LAB: x the high layer's form centre for the day ([`high_day_terms`]: 0 cirrocumulus cells
    /// .. 0.5 mixed cells dissolving downwind into fibres .. 1 cirrus fibres; 0 with the layer
    /// off); y `underlight` by the storm weight ([`EdgeLab::uniform_under_light`]); z the high
    /// layer's second drift phase's fade and w its side ([`high_drift`]; both 0 away from a wrap
    /// and with the layer off).
    pub lab21: Vec4,
}

/// LAB: look experiments without a rebuild. `NVF_CLOUD_LAB="dens=0.8,stops=2,light=1"`;
/// unset keys keep the shipped values. Read once. `dens`, `detail`, `amb`, `sun`, `bend`,
/// `reach`, `upreach`, `wispamp`, `zen`, `ring`, `ground` and `veil` multiply what is built
/// in; `thr` is added to the map's threshold; the rest replace a value (`edge` and `aofloor`
/// only when set: `edge` under 0 is the height LUT's softness, `light` 0 the slab model).
/// The edge and variety keys of [`EdgeLab`] (`feather`, `vapour`, `toe`, `carvevar`, `shapewarp`,
/// `shapemix`, `shapescale`, and the per-cloud keys `varsoft`, `vardens`, `varcarve`, `varwarp`,
/// `varmix`, the day keys `dayvar`, `daylayout`, `thinfade`, `thinstart`, `varsize`, `tufts`,
/// `varflat`, `fragments`, and the deck's `relief`, `deckshade`, `storm`, `rainstorm` and
/// `lidcap`, `varheight`, the high layer's `high`, `highscale`, `highwisp` and `highbreak`,
/// `softshade`, `deckfog`, `underlight` (the gain on [`under_light_rule`]), `fringe` and
/// `overhaze`) replace a value; at their off values
/// ([`EdgeLab::OFF`]) the clouds are drawn as without them, at the shipped ones
/// ([`EdgeLab::SHIPPED`], the defaults) with the look that ships.
///
/// A developer aid, gated by `crate::dev_aids`: the variable is read only through
/// `dev_aids::var`, which looks at the environment only in tests, debug builds and a build with
/// the `dev-aids` feature. A release build never reads `NVF_CLOUD_LAB`, so [`cloud_lab`] keeps
/// the defaults below and the clouds draw with the shipped values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudLab {
    pub dens: f32,
    pub stops: Option<f32>,
    pub window: Option<f32>,
    pub carve: Option<f32>,
    pub lab0: [f32; 4],
    pub lab1: [f32; 4],
    pub lab2: [f32; 4],
    pub lab3: [f32; 4],
    pub lab4: [f32; 4],
    pub lab5: [f32; 4],
    pub lab6: [f32; 4],
    pub lab7: [f32; 4],
    pub lab8: [f32; 4],
    /// Added to the threshold on the percentile map (negative: more cloud).
    pub thr: f32,
    /// Minimum curl warp inside dense bodies (0..1, default 0.06).
    pub bodywarp: f32,
    /// Detail volume mip bias offset (default -1.0).
    pub detmip: f32,
    /// Low-sun sunset/twilight underside grazing gain (default 1.0).
    pub sunset: f32,
    /// Night moonlit cloud illumination gain (default 1.0).
    pub night: f32,
    /// Overcast/storm deck billow relief & sun-break contrast gain (default 1.0).
    pub overcast: f32,
    /// LAB: synthetic lightning flash strength (`0.0` = disabled; uses live `SkyState::flash` only).
    pub flash: f32,
    /// LAB `fadecurve`, 0..1: how far the cloud terms follow the shaped path through a weather
    /// fade while the volume is drawn ([`cloud_fade_shares`]): 0 the fade's own fraction (linear,
    /// as before), 1 the shaped path (default), values between a blend. CPU side only.
    pub fadecurve: f32,
    /// LAB: the edge and variety experiments (`lab9`..`lab11`).
    pub edges: EdgeLab,
}

/// LAB: the clouds' edge and variety experiments [design, for tuning by eye]. Every value at
/// [`EdgeLab::OFF`] leaves the march, the shadow field and the sky light as they were before
/// these existed (`edge_lab_at_off_values_changes_nothing`). The shader's terms are in
/// `arch_density_cells` (cloud_archetype_march.wesl) and mirrored in cloud_shadow_field.wesl
/// (`carvevar` in cloud_ibl.wesl as well); [`cell_extinction_share`] is their CPU mirror.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLab {
    /// `feather`: under this density (after the detail carve) the edge ramp relaxes toward the
    /// thin pieces' soft ramp (0.85), so firm crowns keep their core and gain a wide faint margin.
    /// 0 off.
    pub feather: f32,
    /// `vapour`: thin vapour reaches past the noise's cut by this share of the ramp, instead of
    /// the cut being where the density starts. 0 off. (The key is not `veil`: that one is the
    /// low-sun veil's gain.)
    pub vapour: f32,
    /// `toe`: the share of the ramp over which the thinnest density eases in. 0.10 off (the
    /// shader's toe before the edge keys).
    pub toe: f32,
    /// `carvevar`: the shape noise's carve is `1 + carvevar (2 regime - 1)` times the shipped
    /// one, so stretches of sky differ in heap size. 0 off.
    pub carvevar: f32,
    /// `shapewarp`: world units the slow bulge field moves the shape lookup. 0 off.
    pub shapewarp: f32,
    /// `shapemix`: the share of a second, coarser shape lookup where the regime is high (one more
    /// read of the shape volume per density sample while on). 0 off.
    pub shapemix: f32,
    /// `shapescale`: that lookup's frequency against the first. 0.43 (only read with `shapemix`).
    pub shapescale: f32,
    /// `varsoft`, 0..1: how far each cloud's edge softness strays from the centre: `feather` times
    /// `1 ± 0.7 varsoft`, `toe` times `1 ± 0.5 varsoft` (per-cloud value x). 0 every cloud alike.
    pub varsoft: f32,
    /// `vardens`, 0..1: each cloud's density is the global `dens` times `1 - vardens (1 - floor) u`,
    /// `u` the cloud's own value in 0..1 (a second lattice value), the floor `0.6 / dens` (at most
    /// 1), so no cloud goes under 0.6 of the shipped density ([design: tuned by eye from stills, 13 Dec
    /// 2026]: under it the body flattens). 0 every cloud at `dens`.
    pub vardens: f32,
    /// `varcarve`, 0..1: the share of `carvevar`'s swing that follows the cloud's own value instead
    /// of the regime: `1 + carvevar mix(2 regime - 1, own, varcarve)`. Only seen with `carvevar`
    /// set. 0 the regime alone.
    pub varcarve: f32,
    /// `varwarp`, 0..1: each cloud's `shapewarp` times `1 ± varwarp`. Only seen with `shapewarp` set.
    pub varwarp: f32,
    /// `varmix`, 0..1: each cloud's `shapemix` times `1 ± varmix` (held to 0..1). Only seen with
    /// `shapemix` set (with it at 0 there is no read to mix).
    pub varmix: f32,
    /// `dayvar`, 0..1: the game day deals the per-cloud values afresh (any value above 0; the deal
    /// turns from one day's to the next's between 21:00 and midnight, the lattice's hash read twice
    /// then), and moves the centres of the look keys that are set (`dens`, `carvevar`, `shapewarp`,
    /// `shapemix`, `shapescale`, `feather`, `vapour`, a `toe` other than 0.10) within their ranges
    /// by a slow, smooth function of the day and hour ([`EdgeLab::on_day`]), scaled by `dayvar`.
    /// The same day and hour always give the same values. 0 off.
    pub dayvar: f32,
    /// `daylayout`, 0..1: the maps' lookup (and the noise with it) moves on with the game day and
    /// hour, `daylayout` times about 78,000 units a day, and the noise alone about 13,500 more, so
    /// each day has its own layout and its heaps change slowly through the day, continuously (no
    /// step at midnight; [`day_layout`]). 0 off.
    pub daylayout: f32,
    /// `thinfade`, 0..1: thin columns let the sky through. A column keeps `1 - thinfade` of its
    /// extinction at a cloud's outline, rising smoothly to all of it where the map's height over
    /// the threshold (`d_cap`, the coarse thickness: 0 at the outline, toward 1 to 1.6 in the
    /// middle of the biggest clouds [hypothesis: from the fair layer's window 0.30 and threshold])
    /// reaches `thinstart`. Small clouds, outlying pieces and the low outer ring of big clouds turn
    /// see-through; big clouds' cores keep their density and shading. Smooth in space (no edge
    /// noise); the shadow field, the cloud IBL and the ground shadows take it too. 0 off.
    pub thinfade: f32,
    /// `thinstart`: where the thin fade ends, in units of the coverage window above the threshold
    /// (`d_cap`). 0.5 (only read with `thinfade`).
    pub thinstart: f32,
    /// `varsize`, 0..1: each cloud's footprint grows or shrinks by its own value: its threshold
    /// moves by up to `0.35 varsize` of the coverage window either way (a bigger cloud also reaches
    /// higher, as the height profile follows the map). 0 every cloud as the map has it.
    pub varsize: f32,
    /// `tufts`, 0..1: about this share of the sky's clouds shrinks to its peaks (its threshold up
    /// `0.55 (1 - tufts)` of the window: small tufts), the rest grow by `0.55 tufts` of the window
    /// (merged banks), the sky's cover about kept over the days. Which clouds are tufts comes from
    /// a slow field over the sky ([`tuft_field`], 70,000-unit cells), so a whole cloud shrinks
    /// together and the shift changes by at most 0.3125 of the window across 5,000 units
    /// ([`tuft_gradient_bound`]): never a cut. Until 2026-12-13 it was each cloud's own value with
    /// a narrow step, which cut clouds with a near-vertical face. The threshold runs off the
    /// field's ends at 0 and 1, so the share grows from none; at 1 every cloud is a tuft and
    /// nothing moves (the useful range is about 0.2 to 0.6). 0 off.
    pub tufts: f32,
    /// `varflat`, 0..1: each cloud's column top times `1 - 0.55 varflat sqrt(u)` (its own `u` in
    /// 0..1, so most clouds are flattened, few not), the base level unchanged: wide, low clouds.
    /// 0 off.
    pub varflat: f32,
    /// `fragments`, 0..1: small detached pieces in a ring just outside clouds' outlines, cut from
    /// a finer octave of the same map (its top `0.45 fragments` share), at most half a window over
    /// the threshold (small, low, thin; with `thinfade` see-through). One more map read in the
    /// ring. 0 off.
    pub fragments: f32,
    /// `relief`, 0..1: the overcast and storm deck's underside rolls, from a smooth field a few
    /// kilometres across that moves with the deck ([`deck_relief`]): where it is high the deck's
    /// profile comes down by up to 2,600 units, reaches up to 40 % higher and holds up to 25 % more
    /// cover (thick, dark parts), where it is low the reverse with its cover down by up to half
    /// (thin, lighter parts). The shadow field, the cloud IBL and the ground shadows take it. With
    /// `deckshade` the thick parts read dark. 0 off.
    pub relief: f32,
    /// `deckshade`, 0..1: the deck's light follows the cloud above the point against its
    /// neighbourhood: the column's optical depth (the shadow field's A) over the mean of four
    /// columns 18,000 units around, `rel = here / around - 1`, and the light times
    /// `clamp(1 - rel, 0.4, 1.6)` at 1, so a column 40 % thicker than around it reads at 0.6 and one
    /// 40 % thinner at 1.4: dark rolls and lighter thin places, the mean light about as before
    /// whatever the deck's own thickness (cloud_archetype_march.wesl `arch_deck_shade`). On the whole
    /// light of the deck's share of the sky. The cloud IBL takes it. 0 off.
    pub deckshade: f32,
    /// `storm`, 0..1: the storm share of the sky (its weight) brings the cloud slab down by up to
    /// [`STORM_DROP`] units (the ground shadows' plane with it), darkens the storm deck's light by up
    /// to 30 % and its floor by up to 40 % more (on the whole light of the deck's share), and hangs
    /// torn low pieces (scud) in the slab's lowest 2,700 units under thick storm deck (one more read
    /// of the shape volume there), lit as the floor with little ambient lift so they read darker
    /// than the underside behind them. 0 off.
    pub storm: f32,
    /// `rainstorm`, 0..1: with the weather's rainy bit, how much sooner the storm archetype takes
    /// over ([`archetype_weights_rain`]): 1 is a storm weight of at least 0.7 at any amount and all
    /// of it from amount 0.6. 0 today's weights.
    pub rainstorm: f32,
    /// `lidcap`, 0..1: above cloud amount 0.85 (fully from 0.95) the deck's thinnest few percent,
    /// by the relief field, keep `1 - 0.4 lidcap` of their cover: brighter patches, not blue
    /// gaps, so the lid never goes to one flat value. 0 off.
    pub lidcap: f32,
    /// `varheight`, 0..1: the fair and broken clouds' base raised by a smooth field over the sky
    /// ([`raise_field`]: value noise on a 70,000-unit lattice, the same in the three shaders and
    /// the ground map), up to [`RAISE_SPAN`] (0.14) of the slab at 1 (3,640 units on the fair slab
    /// of 26,000), so clouds in different parts of the sky sit at different heights while no cloud
    /// is cut: the base changes by at most 551 units across 5,000 units of ground anywhere
    /// ([`raise_gradient_bound`]), a gently tilted base at worst. Less as the overcast and storm
    /// deck takes the sky (times `1 - 0.6` its weight); the whole cloud moves up with its base and
    /// keeps its height unless that would pass the slab's top, where it is squeezed into the slab
    /// above its base, so no tower is clipped ([`cloud_raise`]). Until 2026-12-13 it was one value
    /// per cloud (the per-cloud lattice, a turn in a tenth of a cell) up to 0.40 of the slab, which
    /// cut a cloud lying across a cell's border with a vertical step of up to 10,400 units. 0 every
    /// cloud on the slab's floor.
    pub varheight: f32,
    /// `high`, 0..1: thin high cloud well above the slab, drawn by the march's own pass [design]:
    /// layered non-harmonic noise (no periodic carrier) forming soft cirrocumulus cells of varying
    /// size and density that fray into isolated tufts at the margins, or anisotropic wind-stretched
    /// cirrus fibres with denser generating heads tapering downwind, or both together with cells
    /// dissolving into fibres on the downwind side of each patch; low opacity (capped at 0.35),
    /// lit front-on with a warm low-sun forward lobe, no dark base, never darker than the sky
    /// behind it, no ground shadow (cloud_archetype_march.wesl `arch_eval_high`). Its amount is
    /// `high` times the weather's own number ([`high_layer_terms`]: its upper cloud layer's mean
    /// alpha, or its cloud amount where that is more) times the day's cover ([`high_day_terms`]:
    /// with the day keys none on about 35 % of the days, a patch or two on 45 %, a broad sheet on
    /// 20 %; without them a patch-or-two day); its form (cirrocumulus cells to cirrus fibres) from
    /// the day too. The shipped cirrus veil fades by `high` as the new layer comes in (it takes the
    /// veil's place; on a day with none the veil is as shipped). 0 off (no read).
    pub high: f32,
    /// `highscale`, 0.25..4: the high layer's size (its patches, cells and fibres), 1 as
    /// designed. Read only with `high`.
    pub highscale: f32,
    /// `highwisp`, 0..1: moves the high layer's form from the day's toward cirrocumulus cells (0)
    /// or anisotropic cirrus fibres along the upper wind (1). 0.5 the day's own. Read only with
    /// `high`.
    pub highwisp: f32,
    /// `softshade`, 0..1: how wide a footprint the medium-scale sun-ward light tap (1,400 units)
    /// reads the clouds at: 0 a point at the view's level of detail, as before, whose crossing of a
    /// smooth lobe was taken to draw a crisp lit-to-shaded curve inside a cloud seen from below
    /// [hypothesis]; 1 a footprint as wide as the tap's distance (cloud_archetype_march.wesl
    /// `arch_light_tap_dist`), so the light turns over about that distance [design]. 0 off. Kept
    /// as a lab key; shipped 0: no visible difference in from-below sweeps [observed: stills of
    /// 13 Dec 2026, softshade 0 against 0.45].
    pub softshade: f32,
    /// `deckfog`, 0..1: how much less of the weather's distance fog the clouds take. The weather's
    /// fog stands for the low air: at 1 a cloud takes the fog of only the stretch of its ray that
    /// lies in a layer a twentieth of the fog's range deep (that depth over the ray's rise, read on
    /// the weather's own fog curve), not of its whole distance, as the sky dome takes no distance
    /// fog and meets the fog colour only at its horizon (medium_trace.wesl `medium_apply_aerial`,
    /// `DECK_FOG_DEPTH`). Under a fog of 1,000..55,000 at power 0.55 the deck keeps about 0.7 of its
    /// contrast from 22 to 35 degrees up (it took all of the fog there, or 0.9, at its own
    /// distance), near the horizon it still fades into the fog as far land does; with long fog
    /// little changes. Land, the cloud IBL and the reflections keep their fog. 0 off.
    pub deckfog: f32,
    /// `underlight`, 0..2: the overcast and storm deck's underside gets a light of its own, the
    /// diffuse light that comes through the deck: the sky's colour (the weather's own colour of its
    /// overcast) times the share a thick layer lets through by the cloud above the point (the
    /// shadow field's column, `1 / (1 + 0.11 tau)` against a column of 20, held to 0.3..1.6: dark
    /// grey under the thickest parts, never black, pale where the deck is thin), plus a tenth of the
    /// horizon's colour from the sides. The deck's share of the sky takes the larger of it and its
    /// own light (sunlit breaks keep theirs); `deckshade` and `storm` then darken it as before.
    /// 1 as designed; the cloud IBL and the ground keep their light (cloud_archetype_march.wesl
    /// `arch_under_light`). 0 off.
    pub underlight: f32,
    /// `fringe`, 0..1: in the outer edge band of fair and broken clouds (`raw1` below 0.28, full at
    /// or below 0), replaces the mip-0 wisp channels' thin `|perlin|` zero-crossing sheets with a
    /// coarser-mip (`+1.5`) 50/50 mix of the detail volume's wisp and billow channels centred on
    /// their own means and re-centred on `carve.y` at contrast 1.35 (preserving the far-mip mean
    /// while averaging out both fine sheets and 12-cell Worley beads), and damps curl toward 0.45
    /// so edges read torn, uneven and translucent without hooks or popcorn beads
    /// (cloud_archetype_march.wesl `arch_density_cells`). What it is for: the curled wisps
    /// ("hooked tufts") at cloud edges seen from below. Shipped 1, "full edge fill" (chosen from
    /// stills and in game, 13-14 Dec 2026: no hooked wisps, no beads) [design]. 0 off.
    pub fringe: f32,
    /// `overhaze`, 0..1: overhead aerial-haze relief for high clouds (medium_trace.wesl
    /// `medium_apply_aerial`, `OVER_HAZE_LO`..`OVER_HAZE_HI`). Reuses `deckfog`'s low-air path
    /// length (`DECK_FOG_DEPTH`) scaled by `smoothstep(0.22, 0.55, dir.y)` and combined via `max`
    /// with `deckfog`'s relief, so horizon rays (`dir.y <= 0.22`) are unchanged, and so is a deck
    /// whose own relief (`deckfog` times the deck's share of the sky) is at least `over_w`; a
    /// partial deck's rays above 0.22 take the overhaze's relief where it is the larger. 0 off.
    pub overhaze: f32,
    /// `highbreak`, 0..1: makes the high layer's cell patches airy, where seen from below they
    /// were overlapping round discs of one size on a continuous pale haze (a procedural look)
    /// (cloud_archetype_march.wesl `arch_eval_high`, `arch_high_cell_density_soft`). At a patch's
    /// margin the tufts come in mixed sizes, join and thin out instead of ending at a rim; in its
    /// interior the cells become smaller irregular flakes (where both fine layers are high) with
    /// sky between them (a wider gap, less haze). Cells too far to resolve (the horizon) are
    /// unchanged; no extra read. Shipped 1 (chosen from stills at fixed views, 14 Dec 2026)
    /// [design]. 0 off.
    pub highbreak: f32,
}

impl EdgeLab {
    /// Every key off: the march, the shadow field and the sky light as they were before these keys
    /// existed (the clouds of upstream main before the look below shipped), the base the tests
    /// hold each key's switch to (`edge_lab_at_off_values_changes_nothing`).
    pub const OFF: EdgeLab = EdgeLab {
        feather: 0.0,
        vapour: 0.0,
        toe: 0.10,
        carvevar: 0.0,
        shapewarp: 0.0,
        shapemix: 0.0,
        shapescale: 0.43,
        varsoft: 0.0,
        vardens: 0.0,
        varcarve: 0.0,
        varwarp: 0.0,
        varmix: 0.0,
        dayvar: 0.0,
        daylayout: 0.0,
        thinfade: 0.0,
        thinstart: 0.5,
        varsize: 0.0,
        tufts: 0.0,
        varflat: 0.0,
        fragments: 0.0,
        relief: 0.0,
        deckshade: 0.0,
        storm: 0.0,
        rainstorm: 0.0,
        lidcap: 0.0,
        varheight: 0.0,
        high: 0.0,
        highscale: 1.0,
        highwisp: 0.5,
        softshade: 0.0,
        deckfog: 0.0,
        underlight: 0.0,
        fringe: 0.0,
        overhaze: 0.0,
        highbreak: 0.0,
    };

    /// The look that ships [design: tuned by eye from stills, 13 Dec 2026, with `NVF_CLOUD_LAB`]: the fair and broken skies' edges, per-cloud and
    /// per-day variety, thin fade, forms, raised bases and the high layer; the overcast and storm
    /// deck's relief, shade, storm, rainy storm, lid, fog and underside light (`underlight` the gain
    /// on [`under_light_rule`]). The keys not named here keep their off values.
    pub const SHIPPED: EdgeLab = EdgeLab {
        carvevar: -0.45,
        shapewarp: 6000.0,
        shapemix: 0.6,
        shapescale: 0.45,
        feather: 0.5,
        vapour: 0.3,
        toe: 0.28,
        vardens: 1.0,
        varcarve: 1.0,
        varwarp: 0.8,
        varmix: 0.8,
        varsoft: 0.6,
        dayvar: 1.0,
        daylayout: 1.0,
        thinfade: 0.6,
        thinstart: 0.5,
        varsize: 0.7,
        tufts: 0.35,
        varflat: 0.6,
        fragments: 0.5,
        varheight: 1.0,
        high: 1.0,
        relief: 1.0,
        deckshade: 1.0,
        storm: 1.0,
        rainstorm: 1.0,
        lidcap: 1.0,
        deckfog: 1.0,
        underlight: 1.0,
        fringe: 1.0,
        highbreak: 1.0,
        ..EdgeLab::OFF
    };

    /// `lab9` to `lab12` of the uniform, each value held to the range it was meant for.
    pub fn uniform(&self) -> [Vec4; 4] {
        [
            Vec4::new(self.feather.clamp(0.0, 1.0), self.vapour.clamp(0.0, 1.5), self.toe.clamp(0.02, 0.6), 0.0),
            Vec4::new(0.0, 0.0, self.carvevar.clamp(-0.8, 0.8), self.shapewarp.clamp(0.0, 16_000.0)),
            Vec4::new(self.shapemix.clamp(0.0, 1.0), self.shapescale.clamp(0.2, 0.9), 0.0, 0.0),
            Vec4::new(self.varsoft.clamp(0.0, 1.0), 0.0, 0.0, 0.0),
        ]
    }

    /// `lab14` of the uniform, for the global density `dens` (the lab's, after [`EdgeLab::on_day`]):
    /// x the depth of the per-cloud thinning, `vardens (1 - floor)` with the floor `0.6 / dens` held
    /// to 1 (so `dens` times a cloud's multiplier is never under 0.6), y `varcarve`, z `varwarp`,
    /// w `varmix`. All 0 at the off values: the shaders then skip the second lattice.
    pub fn uniform_cloud(&self, dens: f32) -> Vec4 {
        let floor = if dens > 0.0 { (0.6 / dens).min(1.0) } else { 1.0 };
        Vec4::new(
            self.vardens.clamp(0.0, 1.0) * (1.0 - floor),
            self.varcarve.clamp(0.0, 1.0),
            self.varwarp.clamp(0.0, 1.0),
            self.varmix.clamp(0.0, 1.0),
        )
    }

    /// `lab16` of the uniform: x `thinfade`, y `thinstart`; zw 0. x 0 at the off values (every
    /// column keeps all its extinction).
    pub fn uniform_thin(&self) -> Vec4 {
        Vec4::new(self.thinfade.clamp(0.0, 1.0), self.thinstart.clamp(0.05, 2.0), 0.0, 0.0)
    }

    /// `lab17` of the uniform: x `varsize`, y `tufts`, z `varflat`, w `fragments`, each held to
    /// 0..1. All 0 at the off values (no shift, no flattening, no fragment read).
    pub fn uniform_form(&self) -> Vec4 {
        Vec4::new(
            self.varsize.clamp(0.0, 1.0),
            self.tufts.clamp(0.0, 1.0),
            self.varflat.clamp(0.0, 1.0),
            self.fragments.clamp(0.0, 1.0),
        )
    }

    /// `lab18` of the uniform: x `relief`, y `deckshade`, z `storm`, w `lidcap`, each held to 0..1.
    /// All 0 at the off values (the deck as it was, no relief hash, no scud read).
    pub fn uniform_deck(&self) -> Vec4 {
        Vec4::new(
            self.relief.clamp(0.0, 1.0),
            self.deckshade.clamp(0.0, 1.0),
            self.storm.clamp(0.0, 1.0),
            self.lidcap.clamp(0.0, 1.0),
        )
    }

    /// `lab19` of the uniform: x `varheight` held to 0..1; yzw 0. 0 at the off values (no raise,
    /// no lattice read).
    pub fn uniform_height(&self) -> Vec4 {
        Vec4::new(self.varheight.clamp(0.0, 1.0), 0.0, 0.0, 0.0)
    }

    /// `pad13.x` of the uniform: `softshade` held to 0..1. 0 at the off value (the light tap a point).
    pub fn uniform_soft_shade(&self) -> f32 {
        self.softshade.clamp(0.0, 1.0)
    }

    /// `pad13.y` of the uniform: `fringe` held to 0..1. 0 at the off value (the outer edge band
    /// uses the wisp channels and full curl displacement, bit for bit as before).
    pub fn uniform_fringe(&self) -> f32 {
        self.fringe.clamp(0.0, 1.0)
    }

    /// `pad13.z` of the uniform: `overhaze` held to 0..1. 0 at the off value (the clouds' aerial
    /// perspective is untouched, bit for bit as before).
    pub fn uniform_over_haze(&self) -> f32 {
        self.overhaze.clamp(0.0, 1.0)
    }

    /// `pad13.w` of the uniform: `highbreak` held to 0..1. 0 at the off value (the high layer's
    /// cells use the old function, bit for bit as before).
    pub fn uniform_high_break(&self) -> f32 {
        self.highbreak.clamp(0.0, 1.0)
    }

    /// `lab20.w` of the uniform: `deckfog` held to 0..1. 0 at the off value (the clouds' aerial
    /// perspective read at their own distance, as before).
    pub fn uniform_deck_fog(&self) -> f32 {
        self.deckfog.clamp(0.0, 1.0)
    }

    /// `lab21.y` of the uniform: `underlight` times [`under_light_rule`] of the sky's storm weight
    /// `w_storm`, held to 0..2. 0 at the off value (the deck's light as the light model gives it,
    /// nothing added).
    pub fn uniform_under_light(&self, w_storm: f32) -> f32 {
        (self.underlight * under_light_rule(w_storm)).clamp(0.0, 2.0)
    }

    /// This lab on the game day `t` ([`cloud_day_clock`]) and the global density `dens` moved with
    /// it: with `dayvar` 0, both as they are. Otherwise each key that is set (away from its
    /// off value) moves about its centre by `dayvar` times a slow swing of the day ([`day_swing`],
    /// one phase per key), held to limits [design: tuned by eye from stills, 13 Dec 2026]: `dens` ±0.15 within 0.6..1 (or the centre if
    /// outside), `carvevar` ±0.2, `shapewarp` ±35 %, `shapemix` ±0.2 (0.05..1), `shapescale` ±0.08,
    /// `feather` ±0.15 (0.05..0.6), `vapour` ±0.1 (0..0.4), `toe` ±0.06 (0.10..0.35); a key's own
    /// value above its upper limit raises that limit to it.
    pub fn on_day(&self, dens: f32, t: f64) -> (EdgeLab, f32) {
        let v = self.dayvar.clamp(0.0, 1.0);
        if v <= 0.0 {
            return (*self, dens);
        }
        let sw = |k: u32| v * day_swing(t, k);
        let mut e = *self;
        let dens_out = (dens + 0.15 * sw(0)).clamp(dens.min(0.6), dens.max(1.0));
        if e.carvevar != 0.0 {
            e.carvevar = (e.carvevar + 0.2 * sw(1)).clamp(-0.8, 0.8);
        }
        if e.shapewarp > 0.0 {
            e.shapewarp *= 1.0 + 0.35 * sw(2);
        }
        if e.shapemix > 0.0 {
            e.shapemix = (e.shapemix + 0.2 * sw(3)).clamp(0.05, 1.0);
            e.shapescale = (e.shapescale + 0.08 * sw(4)).clamp(0.2, 0.9);
        }
        if e.feather > 0.0 {
            e.feather = (e.feather + 0.15 * sw(5)).clamp(0.05, self.feather.max(0.6));
        }
        if e.vapour > 0.0 {
            e.vapour = (e.vapour + 0.1 * sw(6)).clamp(0.0, self.vapour.max(0.4));
        }
        if e.toe != EdgeLab::OFF.toe {
            e.toe = (e.toe + 0.06 * sw(7)).clamp(0.10, self.toe.max(0.35));
        }
        (e, dens_out)
    }
}

/// The underside light's strength under the sky's storm weight `w_storm` (the fourth of the
/// archetype weights, which [`archetype_weights_rain`] derives from the weather record's cloud
/// amount and its rainy bit, eased over a weather change as the weights are) [design: tuned by eye
/// from stills, 13 Dec 2026: about 0.4 under a plain overcast and 1.0 under a full storm or rain
/// deck]: [`UNDER_LIGHT_OVERCAST`] at no storm weight, rising in a straight line to
/// [`UNDER_LIGHT_STORM`] at all of it. `underlight` is the gain on it.
pub fn under_light_rule(w_storm: f32) -> f32 {
    UNDER_LIGHT_OVERCAST + (UNDER_LIGHT_STORM - UNDER_LIGHT_OVERCAST) * w_storm.clamp(0.0, 1.0)
}

/// [`under_light_rule`] with no storm weight (a plain overcast deck).
pub const UNDER_LIGHT_OVERCAST: f32 = 0.4;
/// [`under_light_rule`] with all of the sky's weight on the storm (a full storm or rain deck).
pub const UNDER_LIGHT_STORM: f32 = 1.0;

/// The game clock the day keys follow, in days: the whole day count `day` (from the sky's
/// [`crate::sky::SkyState::cloud_day_clock`], which turns exactly when the hour wraps past
/// midnight) plus the hour over 24, so it runs on continuously through midnight and turns its
/// whole number there. A forced day (`NVF_PLAY_DEBUG_CLOUD_DAY`) takes the place of the clock source's first day count
/// `first_day` and counts on from it, so it turns at midnight too. While the clouds' scroll clock
/// is held (`frozen`, `NVF_PLAY_DEBUG_CLOUD_PHASE`, the still sweeps) the hour is held at noon, so
/// a sweep over the hours keeps one sky for its day.
pub fn cloud_day_clock(day: f64, hour: f32, frozen: bool, forced_day: Option<f64>, first_day: f64) -> f64 {
    let day = match forced_day {
        Some(f) => f + (day - first_day),
        None => day,
    }
    .floor();
    let hour = if frozen { 12.0 } else { f64::from(hour).clamp(0.0, 24.0) };
    day + hour / 24.0
}

/// `NVF_PLAY_DEBUG_CLOUD_DAY=<n>`: the day number the cloud day keys use in place of the game's
/// (a developer aid for stills; `None` in a build without the aids, or a value that is not a
/// finite number at or above 0). Read once.
pub fn forced_cloud_day() -> Option<f64> {
    static DAY: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *DAY.get_or_init(|| {
        let day = crate::dev_aids::var("NVF_PLAY_DEBUG_CLOUD_DAY")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|d| d.is_finite() && *d >= 0.0);
        if let Some(d) = day {
            info!("clouds: day keys on day {d} (NVF_PLAY_DEBUG_CLOUD_DAY)");
        }
        day
    })
}

/// [`cloud_day_clock`] for the sky as it stands (the scroll clock's hold and the forced day
/// included): what the cloud uniform and the ground shadows' override both use.
pub(crate) fn sky_cloud_day(sky: &crate::sky::SkyState) -> f64 {
    let (day, hour) = split_cloud_day(sky.cloud_day_clock());
    let forced = forced_cloud_day();
    // The first day of the clock's source, which a forced day takes the place of (the developer
    // aid only).
    static FIRST: std::sync::Mutex<Option<(Option<u64>, f64)>> = std::sync::Mutex::new(None);
    let first = match forced {
        Some(_) => forced_day_first(&mut FIRST.lock().unwrap_or_else(|e| e.into_inner()), sky.clock_source(), day),
        None => day,
    };
    cloud_day_clock(day, hour, crate::cloud_shadows::frozen_phase().is_some(), forced, first)
}

/// The day a forced cloud day (`NVF_PLAY_DEBUG_CLOUD_DAY`) counts on from: the first `day` seen
/// from the clock's source `source` (`SkyState::clock_source`), taken again when the source
/// changes. So the masters' date of a load's first frames, or the sky's own clock before the
/// first calendar note, does not stay the base once the save's calendar (a new world) is noted:
/// the forced day is the given one from the moment the game's own clock arrives.
fn forced_day_first(state: &mut Option<(Option<u64>, f64)>, source: Option<u64>, day: f64) -> f64 {
    match *state {
        Some((s, first)) if s == source => first,
        _ => {
            *state = Some((source, day));
            day
        }
    }
}

/// The sky's day-key clock `t` (days) as its whole day and its hour (0..24): a clock that is no
/// number reads as day 0 at noon.
pub(crate) fn split_cloud_day(t: f64) -> (f64, f32) {
    if !t.is_finite() {
        return (0.0, 12.0);
    }
    let day = t.floor();
    (day, ((t - day) * 24.0) as f32)
}

/// A slow, smooth swing in -1..1 of the day clock `t` for key `k`: two sines of 3.7 and 9.3 days,
/// each key at its own phase (golden-angle steps), so the keys do not move together and the
/// pattern does not repeat within a month [design].
pub fn day_swing(t: f64, k: u32) -> f32 {
    let ph = f64::from(k) * 2.399_963;
    let a = (std::f64::consts::TAU * t / 3.7 + ph).sin();
    let b = (std::f64::consts::TAU * t / 9.3 + 1.7 * ph + 0.9).sin();
    (0.6 * a + 0.4 * b) as f32
}

/// The deal of per-cloud values for day `day` (a whole number): a hash of the day in 1..65535
/// (odd, so never the deal 0 of the lab without the day keys), exact in `f32` for the uniform.
pub fn day_deal(day: f64) -> f32 {
    let d = (day as i64).rem_euclid(1 << 30) as u64;
    let mut z = d.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= z >> 29;
    ((z & 0xFFFF) as u32 | 1) as f32
}

/// `lab15` of the uniform: x the deal of day `t`'s values, y the next day's, z how far the values
/// have turned toward the next day's (0 until 21:00, 1 at midnight, smooth), w unused. All 0 with
/// `dayvar` 0 (the deal 0: the values the per-cloud lattice gave before the day keys existed).
pub fn day_deal_terms(t: f64, dayvar: f32) -> Vec4 {
    if dayvar <= 0.0 {
        return Vec4::ZERO;
    }
    let day = t.floor();
    let turn = smoothstep(21.0 / 24.0, 1.0, (t - day) as f32);
    Vec4::new(day_deal(day), day_deal(day + 1.0), turn, 0.0)
}

/// LAB `daylayout`: how far the day clock `t` moves the maps' lookup (in map units, unwrapped) and
/// the noise's (in world units, unwrapped): `daylayout` times (0.2361, 0.1459) of the maps' span a
/// day (golden-ratio powers, so the days fall at ever new places on the repeating maps), the noise
/// riding along with the maps (no sliding of the heaps through the clouds) plus 13,500 units a day
/// of its own across them (the heaps change slowly through the day). Continuous in `t`. Zero with
/// `daylayout` 0.
pub fn day_layout(t: f64, daylayout: f32) -> ([f64; 2], [f64; 2]) {
    let k = f64::from(daylayout.clamp(0.0, 1.0)) * t;
    if k == 0.0 {
        return ([0.0; 2], [0.0; 2]);
    }
    let uv = [k * 0.236_068, k * 0.145_898];
    let span = f64::from(ARCHETYPE_WORLD_SPAN);
    let world = [uv[0] * span + k * 13_500.0 * 0.38, uv[1] * span - k * 13_500.0 * 0.925];
    (uv, world)
}

/// One cloud's edge terms from the centre values (`lab9`), the range (`lab12.x`, `varsoft`) and
/// the cloud's own values `cv` (about -1..1, `arch_cloud_vars`): feather, vapour, toe. The CPU
/// mirror of the shader's per-cloud block, for the off-values sweep; with the range at 0 each is
/// exactly its centre value.
#[cfg_attr(not(test), allow(dead_code))]
pub fn cloud_edge_terms(l9: Vec4, l12: Vec4, cv: [f32; 3]) -> [f32; 3] {
    let feather = (l9.x * (1.0 + 0.7 * l12.x * cv[0])).clamp(0.0, 1.0);
    let toe = (l9.z * (1.0 + 0.5 * l12.x * cv[0])).max(0.02);
    [feather, l9.y.max(0.0), toe]
}

/// The per-cloud lattice's hash (cloud_archetype_march.wesl `arch_hash3`): three values in -1..1.
pub fn lattice_hash3(x: u32, y: u32) -> [f32; 3] {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ 0x2c1b_3c6d;
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    [h & 1023, (h >> 11) & 1023, (h >> 21) & 1023].map(|v| v as f32 * (2.0 / 1023.0) - 1.0)
}

/// `arch_hash3_deal`: deal 0 with salt 0 is [`lattice_hash3`].
fn lattice_hash3_deal(x: u32, y: u32, deal: u32, salt: u32) -> [f32; 3] {
    lattice_hash3(
        x ^ deal.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x632b_e5ab),
        y.wrapping_add(deal.wrapping_mul(0x85eb_ca6b)).wrapping_add(salt.wrapping_mul(0x27d4_eb2f)),
    )
}

/// The per-cloud lattice's cells across the maps' 280,000-unit repeat (about 21,500 units, a
/// cloud's size): the shaders' `ARCH_CLOUD_CELLS`.
pub const CLOUD_CELLS: f32 = 13.0;

/// A cloud's set `salt` of values at map coordinates `uv` on the lattice of [`CLOUD_CELLS`]
/// cells, on the day of `l15` ([`day_deal_terms`]): `arch_cloud_vars_salted`, the CPU mirror for
/// the ground shadows and the tests. Flat within 0.3 of a cell of each lattice point, turning
/// between.
pub fn cloud_vars(uv: Vec2, l15: Vec4, salt: u32) -> [f32; 3] {
    cloud_vars_ramp(uv, CLOUD_CELLS, l15, salt, [0.3, 0.7])
}

/// LAB `varheight`: the raise field [`cloud_raise`] takes (`arch_raise_field`), -1..1 at map
/// coordinates `uv` (the column's own position, no lean) on the day of `l15`: smooth value noise on
/// a coarse lattice of [`RAISE_CELLS`] cells a side (70,000 units), the turn a smoothstep over the
/// whole cell, so the value never changes faster than 1.5 times its step per cell along an axis
/// ([`raise_gradient_bound`]); salt 4, the day's deal turned toward the next day's as the
/// per-cloud values are. Not the per-cloud lattice: a value per cloud (or any turn narrower than a
/// cloud) cuts a cloud lying across a border with a vertical step [observed in stills with
/// varheight 1, 2026-12-13: straight vertical seams and slab-like faces].
pub fn raise_field(uv: Vec2, l15: Vec4) -> f32 {
    smooth_field(uv, l15, 0)
}

/// LAB `tufts`: the field [`cloud_form`] takes for which clouds are tufts (`arch_raise_field`'s
/// channel y), -1..1: [`raise_field`]'s lattice and turn, the other bits of the same hash, so
/// independent of the raise and changing just as slowly ([`tuft_gradient_bound`]). Not the
/// per-cloud values: their narrow step cut a cloud's extent with a near-vertical face [observed in
/// stills of 2026-12-13: a dark vertical-sided stalk under a wide cap with tufts 0.35,
/// a full rounded cumulus with tufts 0].
pub fn tuft_field(uv: Vec2, l15: Vec4) -> f32 {
    smooth_field(uv, l15, 1)
}

/// `arch_raise_field`'s channels `[x, y]` (0 the raise, 1 the tufts) at `uv` on the day of `l15`,
/// computed in a single lattice evaluation so callers needing both do not re-hash the corners.
fn smooth_field_xy(uv: Vec2, l15: Vec4) -> [f32; 2] {
    let n = RAISE_CELLS;
    let q = (uv - uv.floor()) * n;
    let cell = q.floor().min(Vec2::splat(n - 1.0));
    let f = Vec2::new(smoothstep(0.0, 1.0, q.x - cell.x), smoothstep(0.0, 1.0, q.y - cell.y));
    let ni = n as u32;
    let (x0, y0) = (cell.x as u32, cell.y as u32);
    let (x1, y1) = ((x0 + 1) % ni, (y0 + 1) % ni);
    let lattice = |deal: u32| {
        let h00 = lattice_hash3_deal(x0, y0, deal, 4);
        let h10 = lattice_hash3_deal(x1, y0, deal, 4);
        let h01 = lattice_hash3_deal(x0, y1, deal, 4);
        let h11 = lattice_hash3_deal(x1, y1, deal, 4);
        let lerp_ch = |ch: usize| {
            let v0 = h00[ch] + (h10[ch] - h00[ch]) * f.x;
            let v1 = h01[ch] + (h11[ch] - h01[ch]) * f.x;
            v0 + (v1 - v0) * f.y
        };
        [lerp_ch(0), lerp_ch(1)]
    };
    let v = lattice(l15.x as u32);
    if l15.z > 0.0 {
        let b = lattice(l15.y as u32);
        [v[0] + (b[0] - v[0]) * l15.z, v[1] + (b[1] - v[1]) * l15.z]
    } else {
        v
    }
}

/// `arch_raise_field`'s channel `ch` (0 the raise, 1 the tufts) at `uv` on the day of `l15`.
fn smooth_field(uv: Vec2, l15: Vec4, ch: usize) -> f32 {
    smooth_field_xy(uv, l15)[ch]
}

/// [`raise_field`]'s lattice: cells a side across the maps' repeat (70,000 units each) [design].
pub const RAISE_CELLS: f32 = 4.0;
/// The raise at `varheight` 1 and value 1, as a share of the slab (3,640 units on the fair slab of
/// 26,000) [design]: small enough that the base never tilts steeply ([`raise_gradient_bound`]).
/// It was 0.40 on a per-cloud lattice until 2026-12-13.
pub const RAISE_SPAN: f32 = 0.14;

/// The largest change of the raise, in world units, across `run` units of ground at `varheight`
/// 1 for a slab of `domain_h`, anywhere: the field's value moves by at most 2 (-1..1) per cell
/// along an axis, times the smoothstep's steepest 1.5, times the square root of 2 for a diagonal,
/// so the raise (half the value's range times the span) by at most `1.5 sqrt 2 x span x domain_h`
/// per cell. For the fair slab of 26,000 units: 551 units across 5,000 (390 along an axis of the
/// lattice).
#[cfg_attr(not(test), allow(dead_code))]
pub fn raise_gradient_bound(domain_h: f32, run: f32) -> f32 {
    1.5 * std::f32::consts::SQRT_2 * RAISE_SPAN * domain_h * run * RAISE_CELLS / ARCHETYPE_WORLD_SPAN
}

/// LAB `tufts`: half the width of the step from tuft to full cloud in [`tuft_field`]'s 0..1 value
/// (`ARCH_TUFT_W`) [design]: wide enough that the shift never changes faster than
/// [`tuft_gradient_bound`].
pub const TUFT_W: f32 = 0.2;

/// LAB `tufts`: the field's 0..1 value with about `tufts` of the sky below it (`arch_tuft_mid`): a
/// cubic fitted to the field's spread [design: within 0.07 of `tufts` for 0.1..0.9, counted over
/// 60 days], `-TUFT_W` at 0 and `1 + TUFT_W` at 1 so no cloud moves at either end, rising
/// throughout.
pub fn tuft_mid(tufts: f32) -> f32 {
    let d = tufts - 0.5;
    0.5 + d * (0.5 + 3.6 * d * d)
}

/// The largest change of the tufts' threshold shift, in units of the coverage window, across `run`
/// units of ground at any `tufts`, anywhere: the field's 0..1 value moves by at most `1.5 sqrt 2`
/// per cell (as [`raise_gradient_bound`]), the step by at most `1.5 / (2 TUFT_W)` per unit of it,
/// times the shift's 0.55. 0.3125 of the window across 5,000 units (0.221 along an axis of the
/// lattice); the per-cloud step it replaced moved 0.55 of the window within about 1,400 units.
#[cfg_attr(not(test), allow(dead_code))]
pub fn tuft_gradient_bound(run: f32) -> f32 {
    0.55 * 1.5 / (2.0 * TUFT_W) * 1.5 * std::f32::consts::SQRT_2 * run * RAISE_CELLS / ARCHETYPE_WORLD_SPAN
}

/// `arch_cloud_vars_ramp`: [`cloud_vars`] with the turn between two lattice points at `ramp` (in
/// cells).
fn cloud_vars_ramp(uv: Vec2, cells: f32, l15: Vec4, salt: u32, ramp: [f32; 2]) -> [f32; 3] {
    let n = cells.round().max(2.0);
    let q = (uv - uv.floor()) * n;
    let cell = q.floor().min(Vec2::splat(n - 1.0));
    let f = Vec2::new(smoothstep(ramp[0], ramp[1], q.x - cell.x), smoothstep(ramp[0], ramp[1], q.y - cell.y));
    let ni = n as u32;
    let (x0, y0) = (cell.x as u32, cell.y as u32);
    let (x1, y1) = ((x0 + 1) % ni, (y0 + 1) % ni);
    let mix3 = |a: [f32; 3], b: [f32; 3], s: f32| [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s, a[2] + (b[2] - a[2]) * s];
    let lattice = |deal: u32| {
        let v0 = mix3(lattice_hash3_deal(x0, y0, deal, salt), lattice_hash3_deal(x1, y0, deal, salt), f.x);
        let v1 = mix3(lattice_hash3_deal(x0, y1, deal, salt), lattice_hash3_deal(x1, y1, deal, salt), f.x);
        mix3(v0, v1, f.y)
    };
    let v = lattice(l15.x as u32);
    if l15.z > 0.0 {
        mix3(v, lattice(l15.y as u32), l15.z)
    } else {
        v
    }
}

/// The cloud lab's terms the ground shadow map takes ([`CloudArchetypeCpuMaps::compose_shadow_map_lab`]):
/// `lab14` (the per-cloud density), `lab15` (the day's deal),
/// `lab16` (the thin fade), `lab17` (the clouds' form and the fragments), `lab18` (the deck's
/// relief, storm scud and lid), `lab19` (the clouds' raise) with `raise_shift`, the move in map
/// units of a cloud raised by the whole slab, along the light ([`ground_raise_shift`]). The default
/// is every term off.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroundLab {
    pub l14: Vec4,
    pub l15: Vec4,
    pub l16: Vec4,
    pub l17: Vec4,
    pub l18: Vec4,
    pub l19: Vec4,
    pub raise_shift: Vec2,
}

/// [`GroundLab::key`]: what the ground shadow map is recomposed for.
pub type GroundKey = [i32; 11];

impl GroundLab {
    /// Whether any term changes the fair and broken layers' part of the map.
    pub fn on(&self) -> bool {
        self.l14.x != 0.0 || self.l16.x != 0.0 || self.l17 != Vec4::ZERO || self.l19.x != 0.0
    }

    /// Whether any term changes the overcast and storm layers' part (`relief`, `storm`, `lidcap`;
    /// `deckshade` is light only).
    pub fn deck_on(&self) -> bool {
        self.l18.x != 0.0 || self.l18.z != 0.0 || self.l18.w != 0.0
    }

    /// What the map is recomposed for when it changes: the terms in steps no finer than the map
    /// shows [design]: the per-cloud thinning's depth in 1/64 (it moves with the day's swing; a step
    /// is at most 1/64 of a column's optical depth, about one step of the 8-bit map), the day's turn
    /// in sixteenths, and the raise's move along the light in half texels of the map at the most
    /// raise ([`RAISE_SPAN`] of the slab): a raised cloud's shadow moves less than half a texel
    /// (about 270 world units) between recomposes. With the sun's motion at timescale 30 that is one
    /// recompose in about 4 s at 20 degrees up and 26 s at 60 (`ground_key_follows_the_sun_slowly`).
    pub fn key(&self) -> GroundKey {
        if !self.on() && !self.deck_on() {
            return [0; 11];
        }
        let q = |v: f32| (v * 64.0).round() as i32;
        let r = |v: f32| (v * RAISE_KEY_STEPS).round() as i32;
        [
            q(self.l14.x),
            (self.l16.x * 256.0).round() as i32 + 1024 * q(self.l16.y),
            self.l15.x as i32,
            self.l15.y as i32,
            (self.l15.z * 16.0).round() as i32,
            q(self.l17.x) + 128 * q(self.l17.y),
            q(self.l17.z) + 128 * q(self.l17.w),
            q(self.l18.x) + 128 * q(self.l18.z),
            q(self.l18.w) + 128 * q(self.l19.x),
            if self.l19.x > 0.0 { r(self.raise_shift.x) } else { 0 },
            if self.l19.x > 0.0 { r(self.raise_shift.y) } else { 0 },
        ]
    }
}

/// [`GroundLab::key`]'s steps per unit of `raise_shift`: half a texel of the 512-texel map at the
/// most raise, [`RAISE_SPAN`] of the slab.
const RAISE_KEY_STEPS: f32 = RAISE_SPAN * 2.0 * ARCHETYPE_SIZE as f32;

/// Smooth value noise in -1..1 on the unit torus, on a lattice of `n` cells (whole numbers) a
/// side, the lattice hash's first value (`salt`, deal 0) at the corners: cloud_archetype_march.wesl
/// `arch_value2`.
fn value2(uv: Vec2, n: Vec2, salt: u32) -> f32 {
    let q = (uv - uv.floor()) * n;
    let c = q.floor().min(n - Vec2::ONE);
    let f = q - c;
    let s = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (nx, ny) = (n.x as u32, n.y as u32);
    let (x0, y0) = (c.x as u32, c.y as u32);
    let (x1, y1) = ((x0 + 1) % nx, (y0 + 1) % ny);
    let h = |x: u32, y: u32| lattice_hash3_deal(x, y, 0, salt)[0];
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    lerp(lerp(h(x0, y0), h(x1, y0), s.x), lerp(h(x0, y1), h(x1, y1), s.x), s.y)
}

/// LAB `relief` and `lidcap`: the deck's relief field at map coordinates `uv`, about -1..1
/// (cloud_archetype_march.wesl `arch_deck_relief`); 0 with both off.
pub fn deck_relief(l18: Vec4, uv: Vec2) -> f32 {
    if l18.x <= 0.0 && l18.w <= 0.0 {
        return 0.0;
    }
    let r = Vec2::new(uv.x + uv.y, uv.y);
    let r2 = Vec2::new(uv.x - uv.y, uv.x + 2.0 * uv.y) + Vec2::new(0.31, 0.17);
    0.65 * value2(r, Vec2::new(6.0, 15.0), 5) + 0.35 * value2(r2, Vec2::new(14.0, 33.0), 6)
}

/// The overcast and storm deck's cut and full weights and its layers' cut (the shaders'
/// ARCH_DECK_CUT, ARCH_DECK_FULL and ARCH_DECK_LAYER_CUT): under the cut the deck is not traced,
/// from the full weight up its share is its weight, and a layer is read while its share of the
/// deck's weight is over the layer cut.
const DECK_CUT: f32 = 0.005;
const DECK_FULL: f32 = 0.02;
const DECK_LAYER_CUT: f32 = 0.005;

/// The deck's share of the clouds' extinction at its weight `w_deck` (cloud_archetype_march.wesl,
/// cloud_shadow_field.wesl and cloud_ibl.wesl `arch_deck_gain`): the weight eased to 0 over
/// DECK_CUT..DECK_FULL, the weight itself from DECK_FULL up [design, #5492].
fn deck_gain(w_deck: f32) -> f32 {
    w_deck * smoothstep(DECK_CUT, DECK_FULL, w_deck)
}

/// The most threads the ground map's rows are composed on when it is composed on the main thread
/// ([`CloudArchetypeCpuMaps::compose_ground_envelope`]; with a lab term on).
pub(crate) const ENVELOPE_WORKERS: usize = 8;

/// The deck's share from which the fair and broken cells ease out, and the share at or over which
/// there are none (the shaders' ARCH_CELLS_FULL and ARCH_CELLS_CUT).
pub(crate) const CELLS_FULL: f32 = 0.88;
pub(crate) const CELLS_OFF_AT: f32 = 0.95;

/// The cells' ease under a heavy deck at the deck's share `w_deck`: 1 up to [`CELLS_FULL`], 0 from
/// [`CELLS_OFF_AT`], a smoothstep between (cloud_shadow_field.wesl and cloud_ibl.wesl scale the
/// cells' density by it; cloud_archetype_march.wesl `arch_cells_gain` is `(1 - w_deck)` times it).
/// The one definition the ground map ([`CloudArchetypeCpuMaps::compose_ground_envelope`]) and the
/// carved map (cloud_ground_carve.rs `cells_share`) take, so the two cannot drift.
pub(crate) fn cells_ease(w_deck: f32) -> f32 {
    1.0 - smoothstep(CELLS_FULL, CELLS_OFF_AT, w_deck)
}

/// The overcast and storm layers' weights the CPU ground shadow map takes, by the rule the shaders
/// take the deck with (cloud_shadow_field.wesl `shadow_macro_sigma`): none at or under DECK_CUT,
/// the deck's share [`deck_gain`] of its weight above it, and a layer only while its share of the
/// deck is over DECK_LAYER_CUT. From DECK_FULL up the weights themselves, bit for bit (the scale is
/// `w_deck / w_deck`, exactly 1), so a steady deck's ground shade is as before; under it the ground
/// loses the deck as the sky does instead of keeping it down to a weight of 1e-4.
fn ground_deck_weights(weights: [f32; 4]) -> [f32; 2] {
    let w_deck = (weights[2] + weights[3]).clamp(0.0, 1.0);
    if w_deck <= DECK_CUT {
        return [0.0; 2];
    }
    let scale = deck_gain(w_deck) / w_deck;
    let layer = |w: f32| if w > DECK_LAYER_CUT * w_deck { w * scale } else { 0.0 };
    [layer(weights[2]), layer(weights[3])]
}

/// LAB deck terms at the relief `rel` and the cloud amount `amount` (cloud_archetype_march.wesl
/// `arch_deck_terms`): how far the deck's profile is read higher (world units), its top's factor,
/// its cover's factor. 0, 1 and 1 with `relief` and `lidcap` at 0.
pub fn deck_terms(l18: Vec4, amount: f32, rel: f32) -> [f32; 3] {
    let k = l18.x * rel;
    let mut cov_k = 1.0 + if k > 0.0 { 0.25 } else { 0.50 } * k;
    if l18.w > 0.0 {
        let lid = l18.w * smoothstep(0.85, 0.95, amount) * (1.0 - smoothstep(-0.65, -0.45, rel));
        cov_k *= 1.0 - 0.4 * lid;
    }
    [2600.0 * k, 1.0 + 0.40 * k, cov_k]
}

/// One cloud's threshold shift and top factor from `lab17`, its third set of values `cf` (x for
/// varsize, z for varflat) and the tufts' field `tv` ([`tuft_field`] at the same point):
/// cloud_archetype_march.wesl `arch_cloud_form` (0 and 1 with `lab17.xyz` at 0).
pub fn cloud_form(l17: Vec4, cf: [f32; 3], tv: f32) -> [f32; 2] {
    if l17.truncate() == Vec3::ZERO {
        return [0.0, 1.0];
    }
    let tufts = l17.y.clamp(0.0, 1.0);
    // A wide step at a threshold that runs off the field's ends at 0 and 1, so the share starts
    // from none and the shift is never steep (tuft_gradient_bound).
    let tuft_shift = if tufts > 0.0 {
        let mid = tuft_mid(tufts);
        let tuft_u = 0.5 + 0.5 * tv.clamp(-1.0, 1.0);
        0.55 * (1.0 - smoothstep(mid - TUFT_W, mid + TUFT_W, tuft_u) - tufts)
    } else {
        0.0
    };
    let shift = l17.x.clamp(0.0, 1.0) * 0.35 * cf[0] + tuft_shift;
    let flat_k = 1.0 - 0.55 * l17.z.clamp(0.0, 1.0) * (0.5 + 0.5 * cf[2]).max(0.0).sqrt();
    [shift, flat_k]
}

/// The fragments' height over the threshold at a point whose own is `d_cap`, the finer octave's
/// percentile there `pf`: cloud_archetype_march.wesl `arch_frag_cap` after its read (`d_cap` with
/// `lab17.w` at 0 or outside the ring).
pub fn frag_cap(l17: Vec4, d_cap: f32, pf: f32) -> f32 {
    if l17.w <= 0.0 || d_cap > 0.0 || d_cap <= -0.5 {
        return d_cap;
    }
    let ring = smoothstep(-0.5, -0.32, d_cap) * (1.0 - smoothstep(-0.16, -0.06, d_cap));
    if ring <= 0.0 {
        return d_cap;
    }
    let thr_f = 1.0 - 0.45 * l17.w.clamp(0.0, 1.0);
    let f = (pf - thr_f) / (1.0 - thr_f).max(0.05);
    d_cap.max(0.5 * ring * f)
}

/// [`GroundLab`] from the cloud lab on the game day `t` ([`sky_cloud_day`]), as the cloud uniform
/// sets the same terms.
pub(crate) fn ground_lab(t: f64) -> GroundLab {
    let lab = cloud_lab();
    let (e, dens) = lab.edges.on_day(lab.dens, t);
    GroundLab {
        l14: e.uniform_cloud(dens),
        l15: day_deal_terms(t, e.dayvar),
        l16: e.uniform_thin(),
        l17: e.uniform_form(),
        l18: e.uniform_deck(),
        l19: e.uniform_height(),
        raise_shift: Vec2::ZERO,
    }
}

/// LAB `varheight`: the clouds' raise as a share of the slab from `lab19`, the weights and the raise
/// field's value `v` ([`raise_field`]; cloud_archetype_march.wesl `arch_cloud_raise`): 0 to
/// [`RAISE_SPAN`] at 1, linear in the field (no push toward the ends, which would steepen it), less
/// under the deck; 0 with it off.
pub fn cloud_raise(l19: Vec4, weights: [f32; 4], v: f32) -> f32 {
    if l19.x <= 0.0 {
        return 0.0;
    }
    let deck = (weights[2] + weights[3]).clamp(0.0, 1.0);
    l19.x.clamp(0.0, 1.0) * RAISE_SPAN * (1.0 - 0.6 * deck) * (0.5 + 0.5 * v.clamp(-1.0, 1.0))
}

/// LAB `high`: the weather's upper cloud layer's own mean alpha from the covers composed for the
/// live weathers (`weathers`, in the live order, and their shares of the sky `live`,
/// cloud_shadows.rs `CloudCoverOutput::contributors`). The upper layer is WTHR cloud layer 0 (DNAM),
/// which the renderer puts on the sky's dome overhead; layers 1 to 3 go on the horizon and lower
/// shapes (docs/spec-notes/world.md, sky). A weather's cover gives
/// that layer's visible share `s` among its own layers and its mean cover `m`; the layers in front of
/// it let `1 - m + s` through if they lie independently of it [hypothesis], so its own mean alpha is
/// `s / (1 - m + s)`. Weighted by the live shares of the covers composed; `None` with none composed
/// (the atmosphere state then holds its value, and eases the jump when a cover lands:
/// `CloudAtmosphereState::ease_upper`).
pub fn upper_layer_presence(weathers: &[Option<crate::cloud_shadows::WeatherCover>; 2], live: [(Option<u32>, f32); 2]) -> Option<f32> {
    let (mut sum, mut total) = (0.0f32, 0.0f32);
    for (c, (_, w)) in weathers.iter().zip(live) {
        let Some(c) = c else { continue };
        let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
        let s = if c.shares[0].is_finite() { c.shares[0].clamp(0.0, 1.0) } else { 0.0 };
        let m = if c.mean.is_finite() { c.mean.clamp(0.0, 1.0) } else { 0.0 };
        sum += w * (s / (1.0 - m + s).max(0.05)).clamp(0.0, 1.0);
        total += w;
    }
    (total > 1e-6).then_some(sum / total)
}

/// The high layer's own drift, world units per second of the cloud clock [design: slow, and across
/// the low clouds' fixed drift (180, 110), so the two layers are seen to move apart].
const HIGH_DRIFT_PER_SEC: [f64; 2] = [-70.0, 45.0];

/// LAB `high`: the high layer's drift at cloud clock `cloud_secs`, in world units, and the
/// cross-fade that hides its wraps (#8209): `(drift, fade, side)`. The drift runs at
/// [`HIGH_DRIFT_PER_SEC`] through a cycle of [`HIGH_DRIFT_CYCLE`] seconds, centred on half of
/// [`HIGH_DRIFT_WRAP`] (the cycle's middle at the clock's start, where the drift is half the wrap on
/// each axis, as before), and then starts the cycle again. The layer reads its noise along turned
/// axes (the upper wind's and a few degrees either side) at a scale `highscale` sets, so no length
/// is a whole number of every period it reads and a jump of the drift moves its pattern [design].
/// So the shader draws a second phase too, the same drift half a cycle on, at
/// `drift + side * ARCH_HIGH_PHASE_STEP` (cloud_archetype_march.wesl: half a cycle of the drift,
/// `HIGH_DRIFT_PER_SEC * HIGH_DRIFT_CYCLE / 2`; `side` +1 or -1, 0 with `fade` 0), and mixes it in by
/// `fade`: 0 away from a wrap, rising to 1 at the wrap over [`HIGH_DRIFT_FADE`] seconds of the clock
/// either side of it. At the wrap only the second phase shows, and it does not wrap there (its own
/// wraps come half a cycle away, where `fade` is 0), so the layer moves on without a jump. Both
/// phases keep within 0..2^23 on each axis, which holds the shader's sums to a unit.
pub fn high_drift(cloud_secs: f64) -> (Vec2, f32, f32) {
    let u = (cloud_secs + HIGH_DRIFT_CYCLE * 0.5).rem_euclid(HIGH_DRIFT_CYCLE);
    let at = |u: f64, axis: usize| {
        (HIGH_DRIFT_WRAP * 0.5 + (u - HIGH_DRIFT_CYCLE * 0.5) * HIGH_DRIFT_PER_SEC[axis]) as f32
    };
    let drift = Vec2::new(at(u, 0), at(u, 1));
    let to_wrap = u.min(HIGH_DRIFT_CYCLE - u);
    if to_wrap >= HIGH_DRIFT_FADE {
        return (drift, 0.0, 0.0);
    }
    let k = 1.0 - to_wrap / HIGH_DRIFT_FADE;
    let fade = (k * k * (3.0 - 2.0 * k)) as f32;
    // In the cycle's first half (just after a wrap) the second phase is a step on, in its second
    // half (just before one) a step back: either way half a cycle from this one.
    let side = if u < HIGH_DRIFT_CYCLE * 0.5 { 1.0 } else { -1.0 };
    (drift, fade, side)
}

/// The span the high layer's drift is held within on each axis: 2^23 world units.
pub const HIGH_DRIFT_WRAP: f64 = 8_388_608.0;

/// The high layer's drift cycle in seconds of the cloud clock: 16 hours at real time (480 game
/// hours of waiting at 120 seconds each) [design: as long as 70 units a second keeps within
/// [`HIGH_DRIFT_WRAP`] about its middle, 2^23 / 140 = 59,918 s, rounded down].
pub const HIGH_DRIFT_CYCLE: f64 = 57_600.0;

/// The cross-fade's half width around a wrap, seconds of the cloud clock [design: 5 minutes at real
/// time each side; the layer moves some 21,000 units in that time, a seventh of its patches'
/// 150,000-unit scale, so the two phases are seen to blend rather than to cut]. The march reads
/// the layer twice only within it, 600 s of each 57,600.
pub const HIGH_DRIFT_FADE: f64 = 300.0;

/// LAB `high` with `dayvar`: the day's terms for the high layer from the day's deal (`lab15`,
/// [`day_deal_terms`]), turning to the next day's between 21:00 and midnight as the low clouds'
/// values do: `[cover, form]`. `cover`, the factor on the layer's amount, from the deal's first
/// value `u` (uniform over the deals) [design: the shares a guess at a desert sky's]: 35 % of the
/// days none (`u` under 0.35, factor 0), 45 % a patch or two (0.3 rising to 0.7), 20 % a broad sheet
/// (1.3 rising to 1.6). `form`, 0..1, from a second value: 0 cirrocumulus cells (soft irregular
/// clumps and dapples), 0.5 mixed cells dissolving downwind into fibres, 1 anisotropic cirrus
/// fibres along the wind (the shader shifts it over the sky and downwind across each patch, and
/// maps `highwisp` through `arch_high_form`). Without the day keys (deal 0) a patch-or-two day
/// of mixed cells and fibres: `[0.5, 0.35]`.
pub fn high_day_terms(l15: Vec4) -> [f32; 2] {
    if l15 == Vec4::ZERO {
        return [0.5, 0.35];
    }
    let terms = |deal: f32| {
        let d = f64::from(deal);
        let u = (d * 0.618_034 + 0.137).fract() as f32;
        let cover = if u < 0.35 {
            0.0
        } else if u < 0.80 {
            0.3 + 0.4 * (u - 0.35) / 0.45
        } else {
            1.3 + 0.3 * (u - 0.80) / 0.20
        };
        [cover, (d * 0.754_877_7 + 0.31).fract() as f32]
    };
    let (a, b) = (terms(l15.x), terms(l15.y));
    let k = l15.z.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
}

/// `lab19.yzw` and `lab20` of the uniform for the high layer: its amount `high` times the
/// weather's own number (its upper layer's mean alpha `upper`, [`upper_layer_presence`], or its
/// cloud amount `amount` where that is more: a weather whose layer 0 is empty still gets the layer
/// by its amount [design]) times the
/// day's cover ([`high_day_terms`]; none on about a third of the days with the day keys), its scale
/// and wispiness, its drift and the cirrus veil's fade: `high` times the
/// weather's number with the day's factor over [`HIGH_VEIL_RAMP`] (held to 1), so the veil gives way
/// as the layer comes in and comes back as it goes, with no step when the layer's amount reaches 0.
/// All 0 with `high` 0 or the layer's amount 0 (the shaders then read nothing for it, and the veil
/// is as shipped).
pub fn high_layer_terms(e: &EdgeLab, upper: f32, amount: f32, l15: Vec4, cloud_secs: f64) -> (Vec3, Vec4, Vec2) {
    let high = e.high.clamp(0.0, 1.0);
    let base = upper.clamp(0.0, 1.0).max(amount.clamp(0.0, 1.0));
    let own = (base * high_day_terms(l15)[0]).clamp(0.0, 1.0);
    let a = (high * own).clamp(0.0, 1.0);
    if a <= 0.0 {
        return (Vec3::ZERO, Vec4::ZERO, Vec2::ZERO);
    }
    let (d, fade, side) = high_drift(cloud_secs);
    let veil_fade = high * (own / HIGH_VEIL_RAMP).min(1.0);
    (
        Vec3::new(a, e.highscale.clamp(0.25, 4.0), e.highwisp.clamp(0.0, 1.0)),
        Vec4::new(d.x, d.y, veil_fade, 0.0),
        Vec2::new(fade, side),
    )
}

/// LAB `high`: the weather's number (with the day's factor) at which the high layer has taken the
/// cirrus veil's place by the whole of `high`; below it the veil fades in proportion [design].
const HIGH_VEIL_RAMP: f32 = 0.15;

/// [`GroundLab::raise_shift`]: where a cloud raised by the whole slab (`domain_h` world units)
/// casts its shadow on the ground map, relative to the slab's floor, in map units, for the light
/// toward `light` (Bevy axes, the sun's or the moon's): its horizontal part over its height (held
/// to a sine of 0.2 at least, where the cloud shadows fade out anyway: sun_visibility.wesl) times
/// the slab, over the maps' span. The ground's shader projects the map from the floor along the
/// light (`nvf_cloud_weather`), so the cloud above a point of the map at that height is this far
/// along it.
pub fn ground_raise_shift(light: Vec3, domain_h: f32) -> Vec2 {
    let up = light.y.max(0.2);
    Vec2::new(light.x, light.z) / up * (domain_h / ARCHETYPE_WORLD_SPAN)
}

/// The ground map's [`GroundLab::raise_shift`] for the weights `weights` and the sun's direction
/// `sun_dir`: [`ground_raise_shift`] toward the clouds' light over the slab the weights give, and
/// none without `varheight` (`l19.x` 0) or without fair and broken weight (under a full deck there
/// is nothing to raise, so the map's key does not follow the sun there).
pub fn ground_raise_shift_for(l19: Vec4, weights: [f32; 4], sun_dir: Vec3) -> Vec2 {
    if l19.x > 0.0 && weights[0] + weights[1] > 1e-4 {
        ground_raise_shift(cloud_light_dir(sun_dir), slab_height(weights[0]))
    } else {
        Vec2::ZERO
    }
}

/// The share of a column's extinction the LAB `thinfade` leaves at the map's height over the
/// threshold `d_cap` (`lab16`): cloud_archetype_march.wesl `arch_thin_keep`. 1 with `thinfade` 0.
pub fn thin_keep(l16: Vec4, d_cap: f32) -> f32 {
    1.0 - l16.x * (1.0 - smoothstep(0.0, l16.y.max(0.05), d_cap))
}

/// One cloud's body terms from `lab10`, `lab11`, `lab14` and the cloud's second set of values `cw`
/// (about -1..1, `arch_cloud_vars_salted(uv, 1u)`; `cmix` the third set's x): the density
/// multiplier, the carve's swing value (to mix with the regime's by `lab14.y`), the shape warp's
/// factor and the coarse shape lookup's share. The CPU mirror of the shader's block; with `lab14`
/// at 0 they are 1, the cloud's value (unused), 1 and `shapemix`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn cloud_body_terms(l11: Vec4, l14: Vec4, cw: [f32; 3], cmix: f32) -> [f32; 4] {
    let dens = 1.0 - l14.x * (0.5 + 0.5 * cw[0]);
    let warp = (1.0 + l14.z * cw[2]).max(0.0);
    let mix_share = (l11.x * (1.0 + l14.w * cmix)).clamp(0.0, 1.0);
    [dens, cw[1], warp, mix_share]
}

/// The share of the core's extinction at one point of a fair or broken cell, from the profile on
/// (steps 3 to 5 of `arch_density_cells`, before `core_mod` and the base's fade), for given noise
/// values: `n_s` the shape noise, `detail` the detail's four channels, `regime` the map's B,
/// `z_edge` the ramp before the feather, `gain` the detail gain (`ARCH_DETAIL_GAIN x detail`),
/// `rescale` `lab5.z`, `cv` the cloud's own values, `cw` its second set (density, carve, warp),
/// `dens` the global density the floor of `vardens` is set for. The result includes the cloud's
/// density multiplier (`vardens`). The CPU mirror of the shader's arithmetic, for the tests.
/// `fringe` (`pad13.y`) is left out: the mirror takes `detail` as the one fine read the shader
/// takes with `fringe` at 0, so at the shipped `fringe` 1 it is not the edge band's arithmetic
/// (test `fringe_replaces_outer_wisps_without_moving_body_or_mean` covers that band).
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub fn cell_extinction_share(
    d_prof: f32,
    z_soft: f32,
    n_s: f32,
    carve: f32,
    detail: [f32; 4],
    wisp: f32,
    regime: f32,
    z_edge: f32,
    stops: f32,
    gain: f32,
    rescale: f32,
    e: &EdgeLab,
    dens: f32,
    cv: [f32; 3],
    cw: [f32; 3],
) -> f32 {
    let [l9, l10, l11, l12] = e.uniform();
    let l14 = e.uniform_cloud(dens);
    let [feather, veil, toe] = cloud_edge_terms(l9, l12, cv);
    // The vapour fades out at the profile's contour (`ARCH_VAPOUR_FADE`).
    let veil = veil * smoothstep(0.0, 0.1, d_prof);
    let [dens_k, carve_own, _, _] = cloud_body_terms(l11, l14, cw, 0.0);
    let swing = (2.0 * regime - 1.0) + (carve_own - (2.0 * regime - 1.0)) * l14.y;
    let carve_k = (1.0 + l10.z * swing).max(0.2);
    let c_s = carve * carve_k * n_s;
    let raw1 = (d_prof - c_s) / (z_soft - c_s).max(0.15);
    if raw1 <= -veil {
        return 0.0;
    }
    let s1 = raw1.clamp(0.0, 1.0);
    let f_bil = (0.5 + 0.8 * s1 - 1.2 * wisp).clamp(0.0, 1.0);
    let n_wisp = detail[0] + (detail[1] - detail[0]) * 0.45;
    let n_billow = detail[2] + (detail[3] - detail[2]) * 0.40;
    let n_d = n_wisp + (n_billow - n_wisp) * f_bil;
    let c_d = (0.60 + 0.20 * wisp) * n_d * gain;
    let s2raw = (raw1.min(1.0) - c_d) / (1.0 - rescale * c_d).max(0.25);
    let s2 = s2raw.clamp(0.0, 1.0);
    let mut z = z_edge;
    if feather > 0.0 {
        let soft = z.max(0.85);
        z = soft + (z - soft) * smoothstep(0.0, feather, s2);
    }
    let z_c = z.max(0.05);
    let s3 = ((s2raw + veil * z_c) / (z_c * (1.0 + veil))).clamp(0.0, 1.0);
    (-stops * (1.0 - s3)).exp2() * smoothstep(0.0, toe, s3) * dens_k
}

impl CloudLab {
    /// The values the clouds are drawn with when no lab is set (a release build always).
    ///
    /// Depth from below at half strength [design: chosen from stills and in game, 14 Dec 2026, run
    /// as `att=0.30,w1=0.385,ambk=0.18,ground=1.4,edgebot=0.62` on the shipped look; the values
    /// before in brackets]: less sunlight through a cloud's body (the second octave of direct light
    /// attenuated by 0.30 of the depth toward the sun [0.24] and weighted 0.385 [0.45]); the base
    /// shaded from the sky and ground light (the fair cells' sky and ground light times
    /// `exp(-0.18 tau)` of that depth [0, none], the ground's bounce gain 1.4 [2.0]); a tighter
    /// base (the edge ramp at the base of thick bodies 0.62 of the profile [0.72], so the density
    /// reaches the core over a shorter stretch). The clouds' shapes (outlines, heaps, heights) are
    /// unchanged. `att` and `w1` also light the overcast and storm deck and the cloud image-based
    /// light; `ambk` and `ground` the storm deck's share that takes the cells' light (0.65 of it);
    /// `edgebot` the fair and broken cells only (the march and the shadow field).
    pub fn shipped() -> CloudLab {
        CloudLab {
            dens: 1.0,
            stops: None,
            window: None,
            carve: None,
            lab0: [2.0, 0.0, 1.0, 0.30],
            lab1: [1.0, 0.80, 1.25, 0.30],
            lab2: [0.55, 1.0, 0.45, -1.0],
            lab3: [0.80, 0.22, 0.385, 12.0],
            lab4: [1.0, 0.90, 1.4, 1.0],
            lab5: [0.6, 0.18, 0.70, 1.0],
            lab6: [0.0, 1.0, 1.0, 2.4],
            lab7: [0.08, 0.06, 0.24, 0.62],
            lab8: [1.4, 0.85, 1.0, 0.25],
            thr: 0.0,
            bodywarp: 0.06,
            detmip: -1.0,
            sunset: 1.0,
            night: 1.0,
            overcast: 1.0,
            flash: 0.0,
            fadecurve: 1.0,
            edges: EdgeLab::SHIPPED,
        }
    }

    /// Set the values `text` names (`key=value,...`); unknown keys and values that do not parse
    /// are skipped.
    pub fn apply(&mut self, text: &str) {
        let lab = self;
        for part in text.split(',') {
            let Some((key, value)) = part.split_once('=') else { continue };
            let Ok(v) = value.trim().parse::<f32>() else { continue };
            match key.trim() {
                "dens" => lab.dens = v,
                "stops" => lab.stops = Some(v),
                "window" => lab.window = Some(v),
                "carve" => lab.carve = Some(v),
                "light" => lab.lab0[0] = v,
                "edge" => lab.lab0[1] = v,
                "reach" => lab.lab0[2] = v,
                "att" => lab.lab0[3] = v,
                "detail" => lab.lab1[0] = v,
                "amb" => lab.lab1[1] = v,
                "sun" => lab.lab1[2] = v,
                "bend" => lab.lab1[3] = v,
                "back" => lab.lab2[0] = v,
                "upreach" => lab.lab2[1] = v,
                "wispamp" => lab.lab2[2] = v,
                "aofloor" => lab.lab2[3] = v,
                "thr" => lab.thr = v,
                "g0" => lab.lab3[0] = v,
                "g1" => lab.lab3[1] = v,
                "w1" => lab.lab3[2] = v,
                "cap" => lab.lab3[3] = v,
                "zen" => lab.lab4[0] = v,
                "ring" => lab.lab4[1] = v,
                "ground" => lab.lab4[2] = v,
                "veil" => lab.lab4[3] = v,
                "step" => lab.lab5[0] = v,
                "ambk" => lab.lab5[1] = v,
                "rescale" => lab.lab5[2] = v,
                "cirgain" => lab.lab5[3] = v,
                "cirmip" => lab.lab6[0] = v,
                "cirbend" => lab.lab6[1] = v,
                "shadow" => lab.lab6[2] = v,
                "billow" => lab.lab6[3] = v,
                "att2" => lab.lab7[0] = v,
                "w2" => lab.lab7[1] = v,
                "edgetop" => lab.lab7[2] = v,
                "edgebot" => lab.lab7[3] = v,
                "tower" => lab.lab8[0] = v,
                "yshape" => lab.lab8[1] = v,
                "phase" => lab.lab8[2] = v,
                "farhaze" => lab.lab8[3] = v,
                "bodywarp" => lab.bodywarp = v,
                "detmip" => lab.detmip = v,
                "sunset" => lab.sunset = v,
                "night" => lab.night = v,
                "overcast" => lab.overcast = v,
                "flash" => lab.flash = v.clamp(0.0, 4.0),
                "fadecurve" => lab.fadecurve = v.clamp(0.0, 1.0),
                "feather" => lab.edges.feather = v,
                "vapour" => lab.edges.vapour = v,
                "toe" => lab.edges.toe = v,
                "carvevar" => lab.edges.carvevar = v,
                "shapewarp" => lab.edges.shapewarp = v,
                "shapemix" => lab.edges.shapemix = v,
                "shapescale" => lab.edges.shapescale = v,
                "varsoft" => lab.edges.varsoft = v,
                "vardens" => lab.edges.vardens = v,
                "varcarve" => lab.edges.varcarve = v,
                "varwarp" => lab.edges.varwarp = v,
                "varmix" => lab.edges.varmix = v,
                "dayvar" => lab.edges.dayvar = v,
                "daylayout" => lab.edges.daylayout = v,
                "thinfade" => lab.edges.thinfade = v,
                "thinstart" => lab.edges.thinstart = v,
                "varsize" => lab.edges.varsize = v,
                "tufts" => lab.edges.tufts = v,
                "varflat" => lab.edges.varflat = v,
                "fragments" => lab.edges.fragments = v,
                "relief" => lab.edges.relief = v,
                "deckshade" => lab.edges.deckshade = v,
                "storm" => lab.edges.storm = v,
                "rainstorm" => lab.edges.rainstorm = v,
                "lidcap" => lab.edges.lidcap = v,
                "varheight" => lab.edges.varheight = v,
                "high" => lab.edges.high = v,
                "highscale" => lab.edges.highscale = v,
                "highwisp" => lab.edges.highwisp = v,
                "softshade" => lab.edges.softshade = v,
                "deckfog" => lab.edges.deckfog = v,
                "underlight" => lab.edges.underlight = v,
                "fringe" => lab.edges.fringe = v,
                "overhaze" => lab.edges.overhaze = v,
                "highbreak" => lab.edges.highbreak = v,
                _ => {}
            }
        }
    }
}

pub fn cloud_lab() -> &'static CloudLab {
    static LAB: std::sync::OnceLock<CloudLab> = std::sync::OnceLock::new();
    // Developer aid: `dev_aids::var` is `None` without a look in a release build (see above).
    LAB.get_or_init(|| cloud_lab_from(crate::dev_aids::var("NVF_CLOUD_LAB").as_deref()))
}

/// [`CloudLab::shipped`] with the lab's text `text` applied (`NVF_CLOUD_LAB`, `None` in a build
/// without the developer aids): the shipped values exactly when there is none.
fn cloud_lab_from(text: Option<&str>) -> CloudLab {
    let mut lab = CloudLab::shipped();
    if let Some(text) = text {
        lab.apply(text);
        info!("cloud archetypes: LAB {lab:?}");
    }
    lab
}

/// What turns the fair and broken layers' percentile maps into clouds for one weather: computed
/// here, on the CPU, for the cloud uniform and for the ground shadow map alike, so the two agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeParams {
    /// The threshold on P: cloud where `P > t`, so `1 - t` of the sky's area before the 3D noise
    /// carves it.
    pub t: f32,
    /// The stretch of P above `t` over which the coverage rises from 0 to 1.
    pub window: f32,
    /// The column's top as a share of the layer's thickness, at vigour 0 and 1.
    pub top: [f32; 2],
    /// The cloud type (the height LUT's row, 0 stratus .. 1 anvil), at vigour 0 and 1.
    pub row: [f32; 2],
    /// How far the shape noise carves, in units of the profile (the noise is 0..1).
    pub carve: f32,
    /// The stops (halvings of extinction) between the thinnest density and the core.
    pub stops: f32,
}

impl ShapeParams {
    /// The coverage at percentile `p`: `cloud_archetype_march.wesl` `arch_sample_shape`.
    pub fn cover(&self, p: f32) -> f32 {
        ((p - self.t) / self.window.max(0.01)).clamp(0.0, 1.0)
    }

    /// The column's top at vigour `v`.
    pub fn top_at(&self, v: f32) -> f32 {
        self.top[0] + (self.top[1] - self.top[0]) * v
    }
}

/// What the 3D noise takes away again of the area a threshold leaves on the map, as the factor
/// the weather's cloud amount is multiplied by before the map is cut, for the fair and the
/// broken layer [design, starting values, not yet measured against the game]. Raise a value
/// when that layer shows less cloud than the weather's amount, lower it when it shows more:
/// [`shape_params`] is the only reader, so the clouds and their ground shadows move together.
pub const K_LOSS: [f32; 2] = [1.18, 1.62];

/// The share of the core's extinction at `s` (0 the thinnest density, 1 the core) with `stops`
/// halvings between them [design]: `2^(-stops * (1 - s))`, eased to zero under `s = 0.1`. Each
/// step of `s` multiplies the extinction by the same factor, so a ramp that is even in space is
/// an even gradient of optical depth. The mirror of step 5 of `arch_density_cells`
/// (`cloud_archetype_march.wesl`).
// Read by the tests only until the ground shadow is built from the same function.
#[cfg_attr(not(test), allow(dead_code))]
pub fn mantle_extinction(s: f32, stops: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    (-stops * (1.0 - s)).exp2() * smoothstep(0.0, 0.10, s)
}

/// [`ShapeParams`] for the archetype weights and the weather's cloud amount [design, starting
/// values]. The amount is the share of the sky the weather shows as cloud; the 3D noise carves
/// part of a map's area away again ([`K_LOSS`]), so the map is cut lower: with one layer
/// `t = 1 - min(amount * k_loss, 0.5 + 0.5 * amount)` leaves exactly that share of the map above
/// it. The constants are the fair and the broken layer's, mixed by their weights (the overcast
/// and storm layers do not read them).
pub fn shape_params(weights: [f32; 4], amount: f32) -> ShapeParams {
    let (fair, broken) = (weights[0].max(0.0), weights[1].max(0.0));
    let sum = fair + broken;
    let b = if sum > 1e-4 { broken / sum } else { 0.0 };
    let mix = |at_fair: f32, at_broken: f32| at_fair + (at_broken - at_fair) * b;
    let n_vis = amount.clamp(0.02, 0.98);
    let n_base = (n_vis * mix(K_LOSS[0], K_LOSS[1])).min(0.5 + 0.5 * n_vis);
    // Keep the ramp proportional to the headroom above `t` (n_base = 1 - t) on low-cover clear
    // weathers (e.g. RWL WastelandClear3 at amount = 0.08 -> n_base = 0.094) so cloud cores still
    // reach d_cap >= 1.0 instead of getting erased below the 3D shape-noise carve (~0.45 mean).
    let window = mix(0.30, 0.32).min((n_base * 0.85).max(0.03));
    ShapeParams {
        t: 1.0 - n_base,
        window,
        top: [mix(0.18, 0.24), mix(0.92, 0.96)],
        row: [mix(0.30, 0.45), mix(0.60, 0.70)],
        carve: mix(0.85, 0.75),
        // 4.8 stops give ~28x dynamic range from gossamer outer wisps to solid cores so small
        // detached edge fragments show varying translucency instead of solid chalky cutouts.
        stops: mix(4.8, 4.4),
    }
}

/// Live overlay tuning for Physical Cloud Archetypes, Cloud-Aware IBL & 8 km Cirrus (`#6078`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct CloudArchetypeTuning {
    /// Use the Physical Cloud Archetype march instead of falling back to the classic Refined march.
    pub enabled: bool,
    /// Compose GPU cloud-aware sky IBL cubemaps from the active cloud archetypes.
    pub cloud_ibl: bool,
    /// Multiplier on the 8 km high-altitude cirrus veil (`0.0` hides cirrus, `1.0` shipped default).
    pub cirrus_scale: f32,
}

impl Default for CloudArchetypeTuning {
    fn default() -> Self {
        Self {
            enabled: true,
            cloud_ibl: true,
            cirrus_scale: 1.0,
        }
    }
}

#[derive(Resource, Default, Clone)]
pub(crate) struct MainCloudArchetype {
    active: bool,
    cloud_ibl_enabled: bool,
    uniform: CloudArchetypeUniform,
    archetype_array: Option<Handle<Image>>,
    height_lut: Option<Handle<Image>>,
    curl_map: Option<Handle<Image>>,
    shape: Option<Handle<Image>>,
    detail: Option<Handle<Image>>,
}

impl MainCloudArchetype {
    /// The march's uniform as last set (`PostUpdate`, so the frame before to a system in
    /// `Update`), while the archetype path draws; the carved ground map reads its terms from it
    /// (cloud_ground_carve.rs), so the two cannot differ.
    pub(crate) fn drawn_uniform(&self) -> Option<CloudArchetypeUniform> {
        self.active.then_some(self.uniform)
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedCloudArchetype {
    pub(crate) active: bool,
    pub(crate) cloud_ibl_enabled: bool,
    pub(crate) uniform: CloudArchetypeUniform,
    /// [`CloudMarch::Archetype`] this frame: the light volume is not swept (medium.rs `prepare_medium`).
    pub(crate) march_draws: bool,
    archetype_array: Option<Handle<Image>>,
    height_lut: Option<Handle<Image>>,
    curl_map: Option<Handle<Image>>,
    shape: Option<Handle<Image>>,
    detail: Option<Handle<Image>>,
}

/// The least cloud amount the archetype march draws at: cloud_archetype_march.wesl
/// `nvf_archetype_active` and cloud_ibl.wesl stop at `map_xform.w <= 0.002` [design, #6078].
pub const MIN_DRAWN_AMOUNT: f32 = 0.002;

/// The cloud amount over which the archetype clouds fade in above [`MIN_DRAWN_AMOUNT`]
/// ([`drawn_share`]): the floor [`shape_params`] holds the picture at (and the uniform's threshold
/// clamp of 0.98 about there), so below it the picture no longer thins with the amount.
pub const HANDOVER_AMOUNT: f32 = 0.02;

/// The share of their density the archetype clouds (and their ground shadow) are drawn with at
/// this cloud amount: 0 at [`MIN_DRAWN_AMOUNT`], where the march stops, rising smoothly to 1 at
/// [`HANDOVER_AMOUNT`], 1 above [design, #5492: between the two the picture was frozen at the
/// floor's map share of some 2 % of the sky and then cut off in one frame when the march stopped,
/// a candidate for the play-test snap of a rain-to-clear fade; faded, the cut is invisible. This
/// changes the picture only at amounts under 0.02: a weather whose own cover is that thin draws
/// its clouds fainter than before]. Not a number: 0.
pub fn drawn_share(amount: f32) -> f32 {
    if amount.is_finite() { smoothstep(MIN_DRAWN_AMOUNT, HANDOVER_AMOUNT, amount) } else { 0.0 }
}

/// Whether the archetype march draws anything at this cloud amount (not a number: no).
pub fn drawn_amount(amount: f32) -> bool {
    amount > MIN_DRAWN_AMOUNT
}

/// Which march draws the volumetric clouds under Physical lighting (main world, `PostUpdate`)
/// [design, #6078]. One decision for every cloud shadow consumer: the light volume is swept for
/// the refined march only (medium.rs `prepare_medium`), the cloud shadows take the archetype's
/// ground map only under the archetype march (cloud_shadows.rs
/// `override_archetype_cloud_shadows`, sun_visibility.rs `WeatherWhy::Archetype`), so the ground's
/// shadows come from the clouds that are drawn. Logged when it changes.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudMarch {
    /// No volumetric clouds are traced this frame (the Volumetric clouds row off, indoors, nothing
    /// to trace).
    #[default]
    NotTraced,
    /// The refined march (volumetric_clouds_march.wesl), lit by the light volume.
    Refined,
    /// The archetype march (cloud_archetype_march.wesl).
    Archetype,
}

impl CloudMarch {
    /// From the medium's request (`traced`), the archetype uniform (`active`, `amount`) and the
    /// physical aerial LUT (`aerial`). medium_trace.wesl marches the archetypes only in its
    /// `NVF_AERIAL_LUT` variant, which medium.rs draws only with both the aerial and the
    /// archetype bind groups (`pick_trace_draw`, `lv_encode`), and only above
    /// [`MIN_DRAWN_AMOUNT`]; otherwise the refined march draws.
    pub fn decide(traced: bool, active: bool, amount: f32, aerial: bool) -> Self {
        match (traced, active && aerial && drawn_amount(amount)) {
            (false, _) => Self::NotTraced,
            (true, false) => Self::Refined,
            (true, true) => Self::Archetype,
        }
    }

    pub fn archetype(self) -> bool {
        self == Self::Archetype
    }

    /// The log line's words.
    pub fn line(self) -> &'static str {
        match self {
            Self::NotTraced => "no march (nothing traced: the row off, indoors or no cover)",
            Self::Refined => "the refined march (Physical lighting; the archetype march not ready: its bake, the cover or the aerial LUT); cloud shadows from the light volume and the weather's layers",
            Self::Archetype => "the archetype march (Physical lighting); the light volume not swept, cloud shadows from the archetype ground map",
        }
    }
}

/// Whether the archetype march could draw the clouds whatever their amount (main world,
/// `PostUpdate`, last frame's when the sky reads it): its volumes baked and the physical aerial
/// LUT in force (outdoors, under Physical lighting, the camera's atmospheric fog), the conditions
/// of [`CloudMarch::decide`] without the medium's trace and the amount, which both follow the
/// cover. A stretched weather fade is decided from it once, when the fade starts (sky.rs
/// `fade_cadence`, `sky::Look::stretched`, the drawn fade's): decided from [`CloudMarch`], the stretch and the
/// shaped curve it brings fed back on the amount the march is chosen by, and in a fade from or
/// to a weather of almost no cover the marches and the fade's rate took turns [design, #5492].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloudArchetypeReady(pub bool);

/// [`CloudMarch`] for this frame, named in the log when it changes, and [`CloudArchetypeReady`].
fn follow_cloud_march(
    request: Option<Res<crate::medium::MediumRequest>>,
    arch: Res<MainCloudArchetype>,
    aerial: Option<Res<crate::physical_aerial::MainPhysicalAerial>>,
    assets: Option<Res<CloudArchetypeAssets>>,
    sky: Option<Res<crate::sky::SkyState>>,
    mut march: ResMut<CloudMarch>,
    mut ready: ResMut<CloudArchetypeReady>,
) {
    let traced = request.is_some_and(|r| r.trace.is_some());
    let aerial = aerial.is_some_and(|a| a.active);
    let amount = arch.uniform.map_xform.w;
    let now = CloudMarch::decide(traced, arch.active, amount, aerial);
    if *march != now {
        // With the amount it was chosen at and the weather fade's fraction (1 with none under
        // way), so a handover in a fade can be placed in it (#5492).
        let fade = sky.as_deref().map_or(1.0, |s| if s.look.prev.is_some() { s.look.fade } else { 1.0 });
        info!("volumetric clouds: drawn by {} (cloud amount {amount:.4}, fade {fade:.3})", now.line());
        *march = now;
    }
    let baked = assets.is_some_and(|a| a.shape.is_some() && a.detail.is_some());
    let now_ready = CloudArchetypeReady(baked && aerial);
    if *ready != now_ready {
        *ready = now_ready;
    }
}

type ArchetypeBindKey = (
    bevy::render::render_resource::BufferId,
    AssetId<Image>,
    AssetId<Image>,
    AssetId<Image>,
    AssetId<Image>,
    AssetId<Image>,
);

type ShadowMarchBindKey = (
    bevy::render::render_resource::BufferId,
    bevy::render::render_resource::TextureViewId,
    bevy::render::render_resource::TextureViewId,
);

/// Quantized input key for `cloud_shadow_field.wesl` (`shadow_march` + separable blur).
/// `cloud_shadow_field.wesl` operates in canonical periodic map-UV space `[0, 1)^2` and never
/// reads `map_xform.xy` (drift), camera state, or lighting colours, so steady frames with
/// unchanged weights, cover, sun direction, and shape/lab terms can skip the 3-dispatch compute
/// pass without visual drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShadowFieldKey {
    arr: AssetId<Image>,
    lut: AssetId<Image>,
    quant: [i32; 16],
    bits: [u32; 39],
}

impl ShadowFieldKey {
    pub(crate) fn from_uniform(u: &CloudArchetypeUniform, arr: AssetId<Image>, lut: AssetId<Image>) -> Self {
        let q = |v: f32, scale: f32| -> i32 {
            if v.is_finite() {
                (v * scale).round() as i32
            } else {
                i32::MIN
            }
        };
        let b = |v: f32| -> u32 { if v == 0.0 { 0 } else { v.to_bits() } };
        Self {
            arr,
            lut,
            quant: [
                q(u.weights.x, 1024.0),
                q(u.weights.y, 1024.0),
                q(u.weights.z, 1024.0),
                q(u.weights.w, 1024.0),
                q(u.map_xform.w, 1024.0),
                q(u.light_dir.x, 1024.0),
                q(u.light_dir.y, 1024.0),
                q(u.light_dir.z, 1024.0),
                q(u.domain.y, 1.0),
                q(u.ground_bounce.w, 100_000.0),
                q(u.shape.y, 1024.0),
                q(u.shape.z, 1024.0),
                q(u.carve.x, 1024.0),
                q(u.carve.w, 256.0),
                q(u.lab15.z, 256.0),
                q(u.lab14.x, 512.0),
            ],
            bits: [
                b(u.map_xform.z),
                b(u.flash.w),
                b(u.shape.x),
                b(u.shape2.x),
                b(u.shape2.y),
                b(u.shape2.z),
                b(u.shape2.w),
                b(u.carve.y),
                b(u.carve.z),
                b(u.lab0.y),
                b(u.lab1.x),
                b(u.lab5.z),
                b(u.lab7.z),
                b(u.lab7.w),
                b(u.lab8.x),
                b(u.lab9.x),
                b(u.lab9.y),
                b(u.lab9.z),
                b(u.lab10.z),
                b(u.lab11.x),
                b(u.lab12.x),
                b(u.lab12.y),
                b(u.lab12.z),
                b(u.lab12.w),
                b(u.lab14.y),
                b(u.lab14.z),
                b(u.lab14.w),
                b(u.lab15.x),
                b(u.lab15.y),
                b(u.lab16.x),
                b(u.lab16.y),
                b(u.lab17.x),
                b(u.lab17.y),
                b(u.lab17.z),
                b(u.lab17.w),
                b(u.lab18.x),
                b(u.lab18.z),
                b(u.lab18.w),
                b(u.lab19.x),
            ],
        }
    }
}

/// Persistent GPU resources for the Physical Cloud Archetype pass (`@group(2)`)
/// and its 256×256 blurred Cloud Shadow Field compute pass.
#[derive(Resource)]
pub struct CloudArchetypeGpu {
    uniform: UniformBuffer<CloudArchetypeUniform>,
    layout: BindGroupLayoutDescriptor,
    repeat_sampler: Sampler,
    clamp_sampler: Sampler,
    shadow_a_view: TextureView,
    shadow_b_view: TextureView,
    shadow_march_layout: BindGroupLayoutDescriptor,
    shadow_blur_layout: BindGroupLayoutDescriptor,
    shadow_march_pipeline: CachedComputePipelineId,
    shadow_blur_h_pipeline: CachedComputePipelineId,
    shadow_blur_v_pipeline: CachedComputePipelineId,
    shadow_march_bg: Option<(ShadowMarchBindKey, BindGroup)>,
    shadow_blur_h_bg: Option<BindGroup>,
    shadow_blur_v_bg: Option<BindGroup>,
    last_shadow_key: Option<ShadowFieldKey>,
    bind_group: Option<(ArchetypeBindKey, BindGroup)>,
    ready: bool,
}

impl CloudArchetypeGpu {
    pub fn trace_bind_group(&self) -> Option<&BindGroup> {
        self.ready.then(|| self.bind_group.as_ref().map(|(_, g)| g)).flatten()
    }
}

/// `@group(2)` bind group layout for `cloud_archetype_march.wesl` (and `@group(1)` for `cloud_ibl.wesl`).
pub fn cloud_archetype_layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "nvf_cloud_archetype_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT | ShaderStages::COMPUTE,
            (
                uniform_buffer::<CloudArchetypeUniform>(false),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                sampler(SamplerBindingType::Filtering),
                // 6 and 7: the shape and detail volumes, read with the trace's own repeating
                // sampler (this group's repeats in two axes only).
                texture_3d(TextureSampleType::Float { filterable: true }),
                texture_3d(TextureSampleType::Float { filterable: true }),
                // 8: periodic 256×256 blurred Cloud Shadow Field (Rgba16Float).
                texture_2d(TextureSampleType::Float { filterable: true }),
            ),
        ),
    )
}

pub struct CloudArchetypesPlugin;

impl Plugin for CloudArchetypesPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, MARCH_SHADER_HANDLE, "cloud_archetype_march.wesl", |s, _| {
            Shader::from_wesl(s, "embedded://nvforever/cloud_archetype_march.wesl")
        });
        load_internal_asset!(app, SHADOW_SHADER_HANDLE, "cloud_shadow_field.wesl", |s, _| {
            Shader::from_wgsl(s, "embedded://nvforever/cloud_shadow_field.wesl")
        });
        app.init_resource::<CloudArchetypeTuning>();
        if !nvf_assets::authored::physical_pbr() {
            return;
        }
        app.init_resource::<MainCloudArchetype>()
            .init_resource::<CloudAtmosphereState>()
            .init_resource::<CloudMarch>()
            .init_resource::<CloudArchetypeReady>()
            .init_resource::<crate::cloud_height::CloudHeight>()
            .add_systems(
                Update,
                crate::cloud_height::follow_cloud_height.before(crate::cloud_shadows::override_archetype_cloud_shadows),
            )
            .add_systems(Update, ensure_cloud_archetypes.run_if(not(resource_exists::<CloudArchetypeAssets>)))
            .add_systems(
                Update,
                adopt_cloud_volumes
                    .run_if(resource_exists::<PendingCloudVolumes>)
                    .before(crate::cloud_shadows::override_archetype_cloud_shadows),
            )
            .add_systems(
                Update,
                advance_cloud_atmosphere
                    .after(crate::cloud_shadows::publish_cloud_cover)
                    .before(crate::cloud_shadows::override_archetype_cloud_shadows),
            )
            .add_systems(
                PostUpdate,
                (update_cloud_archetype_uniform, follow_cloud_march.after(crate::physical_aerial::update_physical_aerial)).chain(),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<ExtractedCloudArchetype>()
            .add_systems(RenderStartup, init_cloud_archetype_gpu)
            .add_systems(ExtractSchedule, extract_cloud_archetype)
            .add_systems(Render, prepare_cloud_archetype.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                compute_cloud_shadow_field
                    .after(Core3dSystems::Prepass)
                    .before(crate::medium::medium_trace_pass)
                    .before(Core3dSystems::MainPass),
            );
    }
}

/// Lightweight CPU retention of the archetype maps' mip-0 R and G channels (`512×512×4`, two
/// bytes a texel, 2 MiB) so `cloud_shadows.rs` can compose 1:1 ground shadows registered
/// directly under the overhead archetype clouds without re-baking or duplicating GPU textures.
#[derive(Resource, Clone)]
pub struct CloudArchetypeCpuMaps {
    /// Per layer, `[R, G]` a texel: P and V for the fair and broken layers, coverage and top
    /// height for the overcast and storm layers.
    pub rg: std::sync::Arc<Vec<Vec<[u8; 2]>>>,
    /// What the carved ground map reads besides (cloud_ground_carve.rs): the shape volume, the
    /// regime, the height LUT and the curl map's level; `None` until given ([`Self::with_carve`]).
    pub carve: Option<std::sync::Arc<crate::cloud_ground_carve::CarveInputs>>,
}

impl CloudArchetypeCpuMaps {
    /// Take each layer's mip-0 R and G from `BakedCloudArchetypes`.
    pub fn from_baked(baked: &BakedCloudArchetypes) -> Self {
        let side = ARCHETYPE_SIZE as usize;
        let mut mip_chain_bytes = 0usize;
        let mut cw = ARCHETYPE_SIZE;
        let mut ch = ARCHETYPE_SIZE;
        for _ in 0..ARCHETYPE_MIPS {
            mip_chain_bytes += (cw * ch * 4) as usize;
            cw = (cw / 2).max(1);
            ch = (ch / 2).max(1);
        }
        let mut layers = Vec::with_capacity(ARCHETYPE_COUNT as usize);
        for layer in 0..ARCHETYPE_COUNT as usize {
            let base = layer * mip_chain_bytes;
            let mip0 = &baked.archetype_array_bytes[base..base + side * side * 4];
            layers.push(mip0.as_chunks::<4>().0.iter().map(|px| [px[0], px[1]]).collect());
        }
        Self { rg: std::sync::Arc::new(layers), carve: None }
    }

    /// These maps with the carved ground map's inputs.
    pub fn with_carve(mut self, carve: crate::cloud_ground_carve::CarveInputs) -> Self {
        self.carve = Some(std::sync::Arc::new(carve));
        self
    }

    /// Compose a `512×512` `R8Unorm` ground transmittance map (`255` = clear sun, `0` = opaque)
    /// from WTHR-blended archetype weights and mean cover. Preserves full open-sky sun in clear
    /// weather and carves luminous sky-break corridors in overcast/storm decks. The fair and
    /// broken layers are cut at the threshold the clouds are drawn with ([`shape_params`]), so
    /// the shadows lie under the clouds.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn compose_shadow_map(&self, weights: [f32; 4], mean_cover: f32) -> Vec<u8> {
        self.compose_shadow_map_lab(weights, mean_cover, &GroundLab::default())
    }

    /// [`Self::compose_shadow_map`] with the cloud lab's terms that change a cloud's whole column
    /// ([`GroundLab`]: the per-cloud density, the thin fade), so the ground shadows thin where the
    /// clouds do. With them off ([`GroundLab::default`]) the map is the one without the lab.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn compose_shadow_map_lab(&self, weights: [f32; 4], mean_cover: f32, lab: &GroundLab) -> Vec<u8> {
        self.compose_ground_envelope(weights, mean_cover, lab, ENVELOPE_WORKERS).bytes
    }

    /// [`Self::compose_shadow_map_lab`] with the parts the carved ground map takes from it
    /// ([`GroundEnvelope`]): the deck's optical depth per texel, `tau` and the overcast lift. The
    /// bytes are the map's, unchanged. The rows are composed on up to `max_workers` threads (at
    /// most the machine's, one without a lab term): [`ENVELOPE_WORKERS`] on the main thread, the
    /// carve's own cap on the compute pool (cloud_shadows.rs), beside the game's threads. The bytes
    /// do not depend on the count.
    pub fn compose_ground_envelope(&self, weights: [f32; 4], mean_cover: f32, lab: &GroundLab, max_workers: usize) -> GroundEnvelope {
        let side = ARCHETYPE_SIZE as usize;
        let n = side * side;
        let cover_gain = (0.86 + 0.36 * mean_cover.clamp(0.0, 1.0)).clamp(0.86, 1.24);
        let overcast = (weights[2] + 0.85 * weights[3]).clamp(0.0, 1.0);
        let tau = 3.55 - 0.90 * overcast;
        let shape = shape_params(weights, mean_cover);
        let cells_w: f32 = weights[..2].iter().filter(|w| **w > 1e-4).sum();
        let deck_w = ground_deck_weights(weights);
        let deck_active = deck_w[0] > 0.0 || deck_w[1] > 0.0;
        // The cells' ease under a heavy deck, as the shadow field, the cloud light and the march
        // take it: 1 up to a deck share of 0.88 (the bytes as before), none from 0.95.
        let cells_k = cells_ease((weights[2] + weights[3]).clamp(0.0, 1.0));
        let lab_on = lab.on();
        let deck_lab_on = lab.deck_on() && deck_active;
        let inv_cells = if cells_w > 0.0 { 1.0 / (255.0 * cells_w) } else { 0.0 };
        let inv_side = 1.0 / side as f32;
        let inv_window = 1.0 / shape.window.max(0.01);
        let march_cov_scale = 0.76 + 0.42 * smoothstep(0.08, 0.90, mean_cover);
        let workers = if lab_on || deck_lab_on {
            std::thread::available_parallelism().map(|p| p.get()).unwrap_or(4).clamp(1, 8).min(max_workers.max(1))
        } else {
            1
        };
        // A texel's `[transmittance, the deck's optical depth]`: the deck's part is kept for the
        // carved map (cloud_ground_carve.rs), written in the same row pass.
        let mut texels = vec![[1.0f32, 0.0f32]; n];
        par_rows(&mut texels, side, workers, |ty, row| {
            let row_base = ty * side;
            let uv_y = (ty as f32 + 0.5) * inv_side;
            for (tx, slot) in row.iter_mut().enumerate() {
                let i = row_base + tx;
                let mut opt = 0.0f32;
                // Fair and broken: the blended percentile against the threshold, as the shader does,
                // with its floor under thin coverage; the column's top from the vigour; eased out
                // under a heavy deck ([`cells_ease`]).
                if cells_w > 0.0 && cells_k > 0.0 {
                    let (mut p, mut v) = (0.0f32, 0.0f32);
                    for (k, &w) in weights[..2].iter().enumerate() {
                        if w > 1e-4 {
                            let [r, g] = self.rg[k][i];
                            p += w * f32::from(r);
                            v += w * f32::from(g);
                        }
                    }
                    if !lab_on {
                        let cov = shape.cover(p * inv_cells);
                        let cov = cov * smoothstep(0.10, 0.26, cov);
                        opt += cells_w * cov * (0.35 + 0.65 * shape.top_at(v * inv_cells)) * cells_k;
                    } else {
                        let uv = Vec2::new((tx as f32 + 0.5) * inv_side, uv_y);
                        // LAB varheight: a raised cloud casts from higher up, so the cloud whose shadow
                        // falls on this point of the floor's map lies further along the light (one
                        // step: the raise read here, then the cloud's own read there).
                        let (uv, p, v, raise, tv_cached) = if lab.l19.x > 0.0 {
                            let r0 = cloud_raise(lab.l19, weights, raise_field(uv, lab.l15));
                            let uv_s = uv + lab.raise_shift * r0;
                            let uv_s = uv_s - uv_s.floor();
                            // Read between the texels (bilinear, wrapping), not the nearest one: a key
                            // step of half a texel then moves a raised cloud's shadow by half a texel,
                            // not a whole one on the frames it crosses a texel's middle.
                            let (x, y) = (uv_s.x * side as f32 - 0.5, uv_s.y * side as f32 - 0.5);
                            let (x0, y0) = (x.floor(), y.floor());
                            let (fx, fy) = (x - x0, y - y0);
                            let wrap = |c: f32| (c as i64).rem_euclid(side as i64) as usize;
                            let (xa, xb, ya, yb) = (wrap(x0), wrap(x0 + 1.0), wrap(y0), wrap(y0 + 1.0));
                            let taps = [
                                (ya * side + xa, (1.0 - fx) * (1.0 - fy)),
                                (ya * side + xb, fx * (1.0 - fy)),
                                (yb * side + xa, (1.0 - fx) * fy),
                                (yb * side + xb, fx * fy),
                            ];
                            let (mut ps, mut vs) = (0.0f32, 0.0f32);
                            for (k, &w) in weights[..2].iter().enumerate() {
                                if w > 1e-4 {
                                    for &(j, t) in &taps {
                                        let [r, g] = self.rg[k][j];
                                        ps += w * t * f32::from(r);
                                        vs += w * t * f32::from(g);
                                    }
                                }
                            }
                            let sf = smooth_field_xy(uv_s, lab.l15);
                            (uv_s, ps, vs, cloud_raise(lab.l19, weights, sf[0]), Some(sf[1]))
                        } else {
                            (uv, p, v, 0.0, None)
                        };
                        // The cloud's form (varsize, tufts, varflat) and the fragments, as the march.
                        let [shift, flat_k] = if lab.l17.truncate() != Vec3::ZERO {
                            let tv = if lab.l17.y > 0.0 {
                                tv_cached.unwrap_or_else(|| tuft_field(uv, lab.l15))
                            } else {
                                0.0
                            };
                            cloud_form(lab.l17, cloud_vars(uv, lab.l15, 3), tv)
                        } else {
                            [0.0, 1.0]
                        };
                        let mut d_cap = (p * inv_cells - shape.t) * inv_window - shift;
                        if lab.l17.w > 0.0 && d_cap <= 0.0 && d_cap > -0.5 {
                            let uv2 = Vec2::new(3.0 * uv.x + uv.y, 3.0 * uv.y - uv.x) + Vec2::new(0.373, 0.619);
                            let uv2 = uv2 - uv2.floor();
                            let j = ((uv2.y * side as f32) as usize).min(side - 1) * side + ((uv2.x * side as f32) as usize).min(side - 1);
                            let mut pf = 0.0f32;
                            for (k, &w) in weights[..2].iter().enumerate() {
                                if w > 1e-4 {
                                    pf += w * f32::from(self.rg[k][j][0]);
                                }
                            }
                            d_cap = frag_cap(lab.l17, d_cap, pf * inv_cells);
                        }
                        let cov = d_cap.clamp(0.0, 1.0);
                        let cov = cov * smoothstep(0.10, 0.26, cov);
                        // A raised cloud keeps its height unless it would pass the slab's top (the
                        // shaders' `top_c`).
                        let top = shape.top_at(v * inv_cells) * flat_k;
                        let top = if raise > 0.0 { top.min(1.0 - raise) } else { top };
                        let mut cell_opt = cells_w * cov * (0.35 + 0.65 * top) * cells_k;
                        if cell_opt > 0.0 {
                            cell_opt *= thin_keep(lab.l16, d_cap);
                            if lab.l14.x != 0.0 {
                                let cw = cloud_vars(uv, lab.l15, 1);
                                cell_opt *= 1.0 - lab.l14.x * (0.5 + 0.5 * cw[0]);
                            }
                        }
                        opt += cell_opt;
                    }
                }
                // What the cells gave: the rest of `opt` is the deck's (the carved map keeps it).
                let cells_opt = opt;
                // LAB relief and lidcap: the deck's cover and top factors here (1 and 1 without).
                // Skipped when `deck_w` is zero (`w_deck <= DECK_CUT`) so fair skies after a fade
                // never compute unused relief hashes.
                let deck_k = if deck_lab_on {
                    let uv = Vec2::new((tx as f32 + 0.5) * inv_side, uv_y);
                    let [_, top_k, cov_k] = deck_terms(lab.l18, mean_cover, deck_relief(lab.l18, uv));
                    [top_k, cov_k]
                } else {
                    [1.0, 1.0]
                };
                // Overcast and storm: the baked optical thickness `cov * (0.35 + 0.65 * height)`, each
                // by its weight as the shaders take the deck ([`ground_deck_weights`]).
                for (k, &w) in deck_w.iter().enumerate().map(|(j, w)| (j + 2, w)) {
                    if w > 0.0 {
                        let [r, g] = self.rg[k][i];
                        let mut cov = f32::from(r) * (1.0 / 255.0);
                        let mut h = f32::from(g) * (1.0 / 255.0);
                        if deck_lab_on {
                            cov = (cov * deck_k[1]).clamp(0.0, 1.0);
                            h = (h * deck_k[0]).clamp(0.0, 1.0);
                            // LAB storm: the scud under thick storm deck (its mean share, as the shadow field).
                            if k == 3 && lab.l18.z > 0.0 {
                                let march_cov = (cov * march_cov_scale).min(1.0);
                                opt += w * lab.l18.z * smoothstep(0.5, 0.9, march_cov) * 0.25;
                            }
                        }
                        let thickness = (cov * (0.35 + 0.65 * h)).clamp(0.0, 1.0);
                        opt += w * (((thickness * 255.0 + 0.5) as u8) as f32 * (1.0 / 255.0)) * cover_gain;
                    }
                }
                *slot = [(-tau * opt.clamp(0.0, 1.25)).exp().clamp(0.0, 1.0), opt - cells_opt];
            }
        });
        // The pair split: the transmittance, and the deck's optical depth only when a deck layer
        // is in play (empty otherwise: zero everywhere).
        let raw: Vec<f32> = texels.iter().map(|t| t[0]).collect();
        let deck_opt: Vec<f32> = if deck_active { texels.iter().map(|t| t[1]).collect() } else { Vec::new() };
        drop(texels);
        // Under overcast/storm decks, gently lift the 92nd-percentile sky breaks toward full sun
        // so bright breaks cast unmistakable luminous pools across the Mojave valley without
        // crushing uniform overcast flat.
        let mut ref_t = 1.0f32;
        if overcast > 0.15 {
            let mut hist = [0u32; 256];
            for &t in &raw {
                hist[((t * 255.0 + 0.5) as usize).min(255)] += 1;
            }
            let target = ((n as f32) * 0.92) as u32;
            let mut acc = 0u32;
            for (bin, &cnt) in hist.iter().enumerate() {
                acc += cnt;
                if acc >= target {
                    ref_t = (bin as f32 / 255.0).max(0.32);
                    break;
                }
            }
        }
        let inv_ref = 1.0 / (1.0 + (ref_t - 1.0) * overcast * 0.85).max(0.32);
        let mut out = vec![255u8; n];
        for i in 0..n {
            let t = (raw[i] * inv_ref).clamp(0.0, 1.0);
            out[i] = (t * 255.0 + 0.5) as u8;
        }
        GroundEnvelope { bytes: out, deck_opt, tau, inv_ref }
    }
}

/// The ground map of the 2D maps alone ([`CloudArchetypeCpuMaps::compose_ground_envelope`]) with
/// the parts the carved map (cloud_ground_carve.rs) builds on: the deck's optical depth per texel
/// (empty with no deck layer in play: zero everywhere), `tau` and the overcast lift `inv_ref`, so
/// a texel's transmittance is `clamp(exp(-tau clamp(opt, 0, 1.25)) inv_ref, 0, 1)`.
#[derive(Clone, Debug, Default)]
pub struct GroundEnvelope {
    /// The map ([`ARCHETYPE_SIZE`] a side, R8: 255 clear sun).
    pub bytes: Vec<u8>,
    pub deck_opt: Vec<f32>,
    pub tau: f32,
    pub inv_ref: f32,
}

/// Bakes started in a run at most: a bake whose thread did not start or failed is started again
/// (the next frame the rows want it), so one failure does not cost the archetype march, and with it
/// the clouds' aerial perspective, for the whole run [design, #6078].
const BAKE_ATTEMPTS: u8 = 3;

/// Start baking the 2D archetype maps and 3D shape/detail volumes lazily on a worker thread
/// the first time either Volumetric clouds or Cloud shadows is enabled under Physical lighting
/// (avoids synchronous startup CPU cost and map/volume allocation when both rows are disabled);
/// again after a failure, up to [`BAKE_ATTEMPTS`] in all.
fn ensure_cloud_archetypes(
    mut commands: Commands,
    graphics: Option<Res<crate::graphics::Graphics>>,
    pending: Option<Res<PendingCloudVolumes>>,
    mut attempts: Local<u8>,
) {
    if *attempts >= BAKE_ATTEMPTS || pending.is_some() {
        return;
    }
    let needed = graphics.as_deref().is_some_and(|g| g.volumetric_clouds || g.cloud_shadows);
    if !needed {
        return;
    }
    *attempts += 1;
    if *attempts > 1 {
        info!("cloud archetypes: baking again (attempt {} of {BAKE_ATTEMPTS})", *attempts);
    }
    let task = std::thread::Builder::new().name("nvf-cloud-bake".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        let maps = bake_all();
        let maps_ms = t0.elapsed().as_secs_f32() * 1000.0;
        let v = crate::cloud_noise::bake_volumes();
        BakedCloudBundle {
            maps,
            maps_ms,
            shape: v.shape.image(),
            detail: v.detail.image(),
            shape_mean: v.shape.means[0],
            detail_means: v.detail_means(),
            workers: v.workers,
            millis: v.millis,
            // Last: the CPU copy the carved ground map reads (moved, after every read of `v`).
            shape_cpu: v.shape,
        }
    });
    match task {
        Ok(handle) => commands.insert_resource(PendingCloudVolumes(Some(handle))),
        Err(e) => warn!("cloud archetypes: the bake thread did not start ({e}; attempt {} of {BAKE_ATTEMPTS}); no archetype clouds until a bake finishes", *attempts),
    }
}

/// What the background cloud bake thread hands back: the 2D archetype maps plus the 3D shape
/// and detail volumes and their measured means.
struct BakedCloudBundle {
    maps: BakedCloudArchetypes,
    maps_ms: f32,
    shape: Image,
    detail: Image,
    shape_mean: f32,
    detail_means: [f32; 2],
    workers: usize,
    millis: f32,
    /// The shape volume's CPU copy (cloud_ground_carve.rs reads it).
    shape_cpu: crate::cloud_noise::NoiseVolume,
}

/// The running bake of the archetype maps and 3D noise volumes (removed once adopted).
#[derive(Resource)]
struct PendingCloudVolumes(Option<std::thread::JoinHandle<BakedCloudBundle>>);

/// Take the finished archetype maps and 3D volumes from their thread, without waiting for it.
fn adopt_cloud_volumes(
    mut commands: Commands,
    mut pending: ResMut<PendingCloudVolumes>,
    mut images: ResMut<Assets<Image>>,
) {
    if !pending.0.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
        if pending.0.is_none() {
            commands.remove_resource::<PendingCloudVolumes>();
        }
        return;
    }
    let done = pending.0.take().and_then(|h| h.join().ok());
    commands.remove_resource::<PendingCloudVolumes>();
    let Some(done) = done else {
        warn!("cloud archetypes: the bake thread failed; no archetype clouds until a bake finishes (started again up to {BAKE_ATTEMPTS} times a run)");
        return;
    };
    let cpu_maps = CloudArchetypeCpuMaps::from_baked(&done.maps).with_carve(crate::cloud_ground_carve::CarveInputs::new(&done.maps, done.shape_cpu));
    let mut assets = build_gpu_images(&mut images, &done.maps);
    info!(
        "cloud archetypes: baked {}x{}x{} weather maps ({} mips), {}x{} height LUT, {}x{} curl map in {:.1} ms; shape ({}x{}x{} R8) and detail ({}x{}x{} RGBA8) in {:.0} ms on {} threads (means shape {:.3}, wisp {:.3}, billow {:.3})",
        ARCHETYPE_SIZE,
        ARCHETYPE_SIZE,
        ARCHETYPE_COUNT,
        ARCHETYPE_MIPS,
        HEIGHT_LUT_W,
        HEIGHT_LUT_H,
        CURL_SIZE,
        CURL_SIZE,
        done.maps_ms,
        crate::cloud_noise::SHAPE_SIZE,
        crate::cloud_noise::SHAPE_SIZE,
        crate::cloud_noise::SHAPE_SIZE,
        crate::cloud_noise::DETAIL_SIZE,
        crate::cloud_noise::DETAIL_SIZE,
        crate::cloud_noise::DETAIL_SIZE,
        done.millis,
        done.workers,
        done.shape_mean,
        done.detail_means[0],
        done.detail_means[1]
    );
    assets.shape = Some(images.add(done.shape));
    assets.detail = Some(images.add(done.detail));
    assets.detail_means = done.detail_means;
    commands.insert_resource(cpu_maps);
    commands.insert_resource(assets);
}

/// Fixed extra drift of the archetype maps along their u axis, in world units per second of the
/// cloud clock [design]: a constant direction and speed, independent of the weather's wind
/// direction (the weather's own drift arrives separately, as `drift` in [`archetype_drift_uv`]).
const FIXED_DRIFT_U_PER_SEC: f64 = 180.0;
/// The same fixed drift along the v axis [design] (see [`FIXED_DRIFT_U_PER_SEC`]).
const FIXED_DRIFT_V_PER_SEC: f64 = 110.0;

/// Continuous, deterministic archetype UV drift shared 1:1 between overhead volumetric clouds
/// and their ground shadow map: the only drift both the cloud uniform
/// (`update_cloud_archetype_uniform`) and the shadow override (`cloud_shadows.rs`
/// `override_archetype_cloud_shadows`) use, so the two cannot drift apart. Uses
/// `cloud_shadows::cloud_seconds` so live wind drifts smoothly and `NVF_PLAY_DEBUG_CLOUD_PHASE`
/// shifts both clouds and shadows identically across the valley. Both coordinates are in
/// `[0, 1)` (the maps repeat).
#[cfg_attr(not(test), allow(dead_code))]
pub fn archetype_drift_uv(drift: [f64; 2], cloud_secs: f64) -> Vec2 {
    archetype_drift_uv_at(drift, cloud_secs, [0.0; 2])
}

/// [`archetype_drift_uv`] with the LAB `daylayout` move `day_uv` (map units, [`day_layout`]) added
/// before the wrap; `[0, 0]` is [`archetype_drift_uv`] exactly.
pub fn archetype_drift_uv_at(drift: [f64; 2], cloud_secs: f64, day_uv: [f64; 2]) -> Vec2 {
    let inv_span = f64::from(1.0 / ARCHETYPE_WORLD_SPAN);
    let base_u = drift[0] * 60_000.0 + cloud_secs * FIXED_DRIFT_U_PER_SEC;
    let base_v = drift[1] * 60_000.0 + cloud_secs * FIXED_DRIFT_V_PER_SEC;
    Vec2::new(wrap_unit(base_u * inv_span + day_uv[0]), wrap_unit(base_v * inv_span + day_uv[1]))
}

/// The same drift as [`archetype_drift_uv`] in world units, for the 3D noise and the curl map:
/// their periods do not divide the archetype maps' span, so a drift wrapped to the span would
/// make them jump each time the maps come round (every span / speed seconds). Wrapped at
/// [`WIND_WRAP`] instead, far beyond it, where `f32` still holds half a unit [design].
#[cfg_attr(not(test), allow(dead_code))]
pub fn archetype_wind(drift: [f64; 2], cloud_secs: f64) -> Vec2 {
    archetype_wind_at(drift, cloud_secs, [0.0; 2])
}

/// [`archetype_wind`] with the LAB `daylayout` move `day_world` (world units, [`day_layout`])
/// added before the wrap; `[0, 0]` is [`archetype_wind`] exactly.
pub fn archetype_wind_at(drift: [f64; 2], cloud_secs: f64, day_world: [f64; 2]) -> Vec2 {
    let u = drift[0] * 60_000.0 + cloud_secs * FIXED_DRIFT_U_PER_SEC + day_world[0];
    let v = drift[1] * 60_000.0 + cloud_secs * FIXED_DRIFT_V_PER_SEC + day_world[1];
    Vec2::new(u.rem_euclid(WIND_WRAP) as f32, v.rem_euclid(WIND_WRAP) as f32)
}

/// Where [`archetype_wind`] wraps: 2^22 world units (about six and a half hours of the fixed
/// drift).
pub const WIND_WRAP: f64 = 4_194_304.0;

/// `x` wrapped into `[0, 1)` as `f32`: `rem_euclid` alone can land on `1.0` once narrowed to
/// `f32` (a value just under 1 in `f64`), which is the same place on a repeating map as `0.0`.
fn wrap_unit(x: f64) -> f32 {
    let w = x.rem_euclid(1.0) as f32;
    if w >= 1.0 {
        0.0
    } else {
        w
    }
}

/// The cloud slab's height (world units) for the fair weight: 28,000 less 2,000 at all fair.
pub fn slab_height(fair_share: f32) -> f32 {
    28_000.0 - 2_000.0 * fair_share.clamp(0.0, 1.0)
}

/// Fair-weather altitude lift (Bevy y units) so scattered desert cumulus float crisply above
/// distant mountain silhouettes while overcast/storm decks keep the base plane height.
pub const FAIR_ALTITUDE_LIFT: f32 = 3_500.0;

/// The lift over the base cloud plane for a Fair Desert Cumulus weight (clamped to 0..=1):
/// [`FAIR_ALTITUDE_LIFT`] scaled by it. The cloud uniform's plane height and the shadow
/// override's `plane_height` (`cloud_shadows.rs`) both add this, so the clouds and their
/// shadows sit on the same plane for the same weights.
pub fn fair_altitude_lift(fair_weight: f32) -> f32 {
    FAIR_ALTITUDE_LIFT * fair_weight.clamp(0.0, 1.0)
}

/// LAB `storm`: how far the cloud slab comes down at the full storm weight and `storm` 1 [design:
/// a lower, heavier storm base; the slab's floor is the only base the deck has, so the whole
/// slab moves, the ground shadows' plane with it].
pub const STORM_DROP: f32 = 2_500.0;

/// The lift over the base cloud plane for the weights `w` and the lab's `storm`:
/// [`fair_altitude_lift`] less [`STORM_DROP`] times `storm` times the storm weight. The cloud
/// uniform's plane height and the shadow override's both take it (through
/// [`CloudAtmosphereState::total_lift`] or their fallbacks). [`fair_altitude_lift`] exactly with
/// `storm` at 0.
pub fn cloud_lift(w: [f32; 4], storm: f32) -> f32 {
    let drop = STORM_DROP * storm.clamp(0.0, 1.0) * w[3].clamp(0.0, 1.0);
    if drop > 0.0 {
        fair_altitude_lift(w[0]) - drop
    } else {
        fair_altitude_lift(w[0])
    }
}

/// The distance at which the archetype slab's bent base meets a horizontal ray from the ground
/// reference, game units. Curve the shell to meet the horizon around 420k while tracing out to
/// [`ARCHETYPE_HORIZON`] so overcast and heavy-fog skies tuck smoothly behind distant mountain
/// ridges even from elevated viewpoints (eliminates the bright sky-dome slit at dir.y == 0 on
/// Searchlight, Dead Money, and Zion).
pub const ARCHETYPE_HORIZON_BEND: f32 = 420_000.0;
/// How far the archetype march traces, game units (the uniform's `domain.w`).
pub const ARCHETYPE_HORIZON: f32 = 620_000.0;

/// Where the archetype march's slab stands: its base (Bevy y), its height over the ground
/// reference and the bend's shell radius ([`archetype_plane`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArchetypePlane {
    pub plane_height: f32,
    pub above_ground: f32,
    pub shell_radius: f32,
}

/// The archetype slab over the cloud shadows' plane `cover_plane` (Bevy y; `above` over the ground
/// reference), lifted by the weather's `lift` ([`cloud_lift`]) and the Cloud height row's `raise`
/// (cloud_height.rs `raise_for`; 0 at Default, which gives the values of before the row bit for
/// bit). The bend is worked out from the whole height over the reference (held to 1,000 or more),
/// so the base meets the reference's horizontal at [`ARCHETYPE_HORIZON_BEND`] at every height.
pub fn archetype_plane(cover_plane: f32, above: f32, lift: f32, raise: f32) -> ArchetypePlane {
    let plane_height = cover_plane + lift + raise;
    let above_ground = (above + lift + raise).max(1_000.0);
    let shell_radius = (ARCHETYPE_HORIZON_BEND * ARCHETYPE_HORIZON_BEND) / (2.0 * above_ground);
    ArchetypePlane { plane_height, above_ground, shell_radius }
}

/// Physical solar spectral transmittance evaluated at cloud altitude: matches ground-level
/// transmittance by day (`sun_y >= 0.14`) and smoothly rises to +2.8 km above the Mojave
/// terrain as the sun approaches and dips below the horizon, so clouds catch reddened
/// Rayleigh+Mie+Chappuis sunset/twilight sunlight down to ~-4 deg without a cliff at `sun_y == 0`.
pub(crate) fn cloud_altitude_sun_transmittance(sun_y: f32, clearness: f32) -> Vec3 {
    let cloud_alt_km = 2.8 * smoothstep(0.14, -0.02, sun_y);
    let r_cloud = crate::atmo_luts::ATMO_RE + crate::atmo_luts::ATMO_H0 + cloud_alt_km;
    crate::sky::physical_sun_transmittance(
        r_cloud,
        sun_y,
        crate::atmo_luts::mie_extinction(clearness),
    )
}

/// Real cloud-clock seconds added per skipped in-game hour during Wait, Sleep, or Fast Travel
/// (matches default TimeScale 30: 1 game hour = 120 real seconds of cloud drift).
pub(crate) const GAME_HOUR_TO_CLOUD_SECS: f64 = 120.0;
/// Game-hour jump threshold (3 game minutes in one frame) that triggers a Wait/Fast-Travel skip.
const GAME_TIME_JUMP_HOURS: f64 = 0.05;
/// Smooth rolling atmospheric transition parameters for changes of the targets outside a weather
/// fade (~20-24 s for a full Clear <-> Overcast shift so they build organically instead of
/// snapping); in a fade the fade sets the pace ([`FADE_FOLLOW_TAU_SECS`]).
const WEATHER_SLEW_TAU_SECS: f32 = 9.0;
const WEATHER_SLEW_MAX_RATE: f32 = 0.045;
const LIFT_SLEW_MAX_RATE: f32 = 220.0;
/// The shaped path's amount: the cloudier weather's share of the cloud amount is `c^1.5` of its
/// share `c` of the fade ([`cloud_fade_shares`]) [design, #5492]. The fair and broken layers' map is
/// cut at `1 - min(amount k_loss, 0.5 + 0.5 amount)` ([`shape_params`], `k_loss` 1.18 to 1.62), so
/// their area grows 1.2 to 1.6 times faster than the amount until the cut's cap, and their thin
/// vapour fringe with it: a slow start evens that out.
const FADE_AMOUNT_POWER: f32 = 1.5;
/// The shaped path's weights: the cloudier weather's share of the archetype weights is the
/// exponential ease `(e^(k c) - 1) / (e^k - 1)` of its share `c` of the fade, k this, in place of
/// the linear path's smoothstep [design, #5492]. The overcast and storm deck is a thin medium over
/// the whole sky whose density is its share of the weights times the deck's own
/// (cloud_archetype_march.wesl `arch_sample_density`), and the deck is optically thick: its
/// opacity `1 - e^(-tau share)` saturates by a share of about 0.1 to 0.2, which a smoothstep blend
/// reaches by a fifth of the fade (the milky veil over the whole sky at 16-32 s of a 120 s fade). The
/// ease holds the share under 0.1 to about 60 % of the fade and brings it in over the rest. Larger
/// closes the deck later when gathering and opens it sooner when clearing.
const FADE_DECK_EASE: f32 = 6.0;
/// The cloud amount at which the two weathers' deck shares are compared to tell the cloudier one
/// ([`cloud_fade_shares`]): their classifications alone decide, so the choice never changes in a
/// fade (a cover composed late does not flip it).
const FADE_REFERENCE_AMOUNT: f32 = 0.5;

/// The incoming weather's shares in the cloud terms at the fade's fraction `fade` from the weather
/// of classification `prev_cls` to the one of `cur_cls`: (its share of the cloud amount, its share of
/// the archetype weights, deck and storm included), with `curve` ([`CloudLab::fadecurve`]) of the
/// shaped path [design, #5492: decided from stills of a 120 s fair-to-rain fade, 13 Dec 2026, whose
/// visible change was over by half way]. `curve` 0: `(fade, smoothstep(fade))`, the path as before,
/// exactly. Otherwise the cloudier weather (the larger deck share at [`FADE_REFERENCE_AMOUNT`]) takes
/// `c^`[`FADE_AMOUNT_POWER`] of the amount and the [`FADE_DECK_EASE`] ease of the weights at its own
/// share `c` of the fade (`fade` when it fades in: gathering; `1 - fade` when it fades out:
/// clearing, the same curve mirrored), blended with the linear path by `curve`. A fade turned round
/// (fade' = 1 - fade, the weathers swapped) gives the same shares, so reversing is continuous. Two
/// weathers alike in deck share keep the linear path. Each share is monotone in `fade`, 0 at its
/// start and 1 at its end. The sky's colours, fog and light keep the fade's own fraction.
pub(crate) fn cloud_fade_shares(fade: f32, cur_cls: u8, prev_cls: u8, curve: f32) -> (f32, f32) {
    let u = if fade.is_finite() { fade.clamp(0.0, 1.0) } else { 1.0 };
    let linear = (u, smoothstep(0.0, 1.0, u));
    let k = if curve.is_finite() { curve.clamp(0.0, 1.0) } else { 0.0 };
    if k <= 0.0 {
        return linear;
    }
    let deck = |cls: u8| {
        let w = lab_archetype_weights(FADE_REFERENCE_AMOUNT, cls);
        w[2] + w[3]
    };
    let (d_in, d_out) = (deck(cur_cls), deck(prev_cls));
    let gathering = if d_in > d_out + 1e-3 {
        true
    } else if d_out > d_in + 1e-3 {
        false
    } else {
        return linear;
    };
    let c = if gathering { u } else { 1.0 - u };
    let amount = c + (c.powf(FADE_AMOUNT_POWER) - c) * k;
    let ease = ((FADE_DECK_EASE * c).exp() - 1.0) / (FADE_DECK_EASE.exp() - 1.0);
    let smooth = smoothstep(0.0, 1.0, c);
    let weights = smooth + (ease - smooth) * k;
    if gathering { (amount, weights) } else { (1.0 - amount, 1.0 - weights) }
}

/// The [`CloudLab::fadecurve`] the cloud terms take now: the lab's in a stretched fade of the
/// lengthened length (`SkyState::look_lengthened`, the drawn fade's: the stretch decided when the fade starts and
/// never from the amount this curve moves, and no script's transition time, which keeps its
/// length), 0 (the fade's own fraction, as before) otherwise [design, #5492].
pub(crate) fn fade_curve_for(sky: &crate::sky::SkyState) -> f32 {
    if sky.look_lengthened() { cloud_lab().fadecurve } else { 0.0 }
}

/// While the cloud terms follow the shaped path ([`cloud_fade_shares`] with a curve) in a fade
/// and its tail, the weights, amount and high layer move at most this much a second, and the lift
/// [`FADE_FOLLOW_LIFT_MAX_RATE`] units: the ease's steepest part, at the fade's end, asks up to about
/// 6 times the deck's share over the fade's length (0.056 a second over 91 s, a lift of some 340
/// units a second), above [`WEATHER_SLEW_MAX_RATE`] and [`LIFT_SLEW_MAX_RATE`]; the target is
/// continuous there, so the higher limit shows no step [design, #5492]. Without a curve the limits
/// stay as they were.
const FADE_FOLLOW_MAX_RATE: f32 = 0.15;
const FADE_FOLLOW_LIFT_MAX_RATE: f32 = 900.0;
/// While a weather fade runs (and for [`FADE_FOLLOW_TAIL_SECS`] after it), the eased terms
/// follow the fade's own blend with this time constant instead of [`WEATHER_SLEW_TAU_SECS`]: the
/// fade sets the pace (lengthened, 91 to 120 real seconds, sky.rs
/// `VOLUME_FADE_EXTRA_SECS`), and the easing is only a low-pass so that nothing steps. Behind a
/// target moving at rate r the terms trail by about r times this, a second behind the sky: in a
/// 105 s fade from a fair weather to a rainy one (cover 0.28 to 0.85) the amount by 0.005, the
/// weights (whose target moves with the amount and the fade together, at up to 0.03 a second) by
/// 0.03, the lift by 255 units and the high layer by 0.003; at 9 s they trailed by 0.05, 0.23,
/// 1,950 units and 0.026, the light dimming well before the clouds had gathered
/// (`the_cloud_terms_follow_a_fade_as_long_as_a_stretched_one`) [design, #5492]. The rate limits
/// ([`WEATHER_SLEW_MAX_RATE`], [`LIFT_SLEW_MAX_RATE`]) stay: above the stretched fade's steepest
/// rates, they hold back a step (a cover composed late) and a script's override fade of less than
/// about a minute, which the clouds then trail.
const FADE_FOLLOW_TAU_SECS: f32 = 1.0;
/// Real seconds after a fade ends that the terms still follow at [`FADE_FOLLOW_TAU_SECS`], so the
/// last of their lag closes in a few seconds (e^-3 of it) and not over the nine-second ease.
const FADE_FOLLOW_TAIL_SECS: f32 = 3.0;

#[inline]
fn slew_toward(cur: f32, target: f32, dt: f32, tau: f32, max_rate: f32) -> f32 {
    let diff = target - cur;
    let exp_step = diff * (1.0 - (-dt / tau.max(1e-3)).exp());
    let max_step = max_rate * dt;
    cur + exp_step.clamp(-max_step, max_step)
}

/// The archetype weights [`CloudAtmosphereState::step`] eases toward at the cloud amount
/// `amount`: the shown weather's (classification `cur_cls`), or in a fade (`prev_cls` and `fade`
/// under 1) the two weathers' blended by the incoming one's share ([`cloud_fade_shares`] with
/// `curve`: smoothstep(fade) without one, the shaped path with one, #5492), renormalised.
pub(crate) fn fade_weights_target(amount: f32, cur_cls: u8, prev_cls: Option<u8>, fade: f32, curve: f32) -> [f32; 4] {
    let w_cur = lab_archetype_weights(amount, cur_cls);
    let Some(prev_cls) = prev_cls.filter(|_| fade < 1.0) else { return w_cur };
    let w_prev = lab_archetype_weights(amount, prev_cls);
    let f = cloud_fade_shares(fade, cur_cls, prev_cls, curve).1;
    let mut w = [
        w_prev[0] + (w_cur[0] - w_prev[0]) * f,
        w_prev[1] + (w_cur[1] - w_prev[1]) * f,
        w_prev[2] + (w_cur[2] - w_prev[2]) * f,
        w_prev[3] + (w_cur[3] - w_prev[3]) * f,
    ];
    let sum = w[0] + w[1] + w[2] + w[3];
    if sum > 1e-5 {
        for x in &mut w {
            *x /= sum;
        }
    }
    w
}

/// Shared runtime state for Physical volumetric clouds and their ground shadows (`cloud_shadows.rs`).
///
/// Handles two player-facing continuity guarantees:
/// 1. **Wait / Sleep / Fast Travel progression:** tracks continuous in-game calendar hours
///    (`SkyState::clock_hours`: the calendar's date, which turns at midnight, plus the hour),
///    advancing cloud drift when the
///    player skips game time (while remaining 100% frozen under `NVF_PLAY_DEBUG_CLOUD_PHASE`).
/// 2. **Organic rolling weather transitions:** follows a weather fade's blend closely (the fade,
///    91 to 120 s with the volume drawn, sets the pace: [`FADE_FOLLOW_TAU_SECS`], #5492), eases
///    other changes of its targets over ~20-25 s, reverses cleanly if a player straddles a region
///    boundary, and snaps immediately on startup, interior exits, teleports/forced weather, or
///    Wait/Fast-Travel time jumps.
#[derive(Resource, Clone, Debug)]
pub(crate) struct CloudAtmosphereState {
    pub initialized: bool,
    pub weights: [f32; 4],
    pub amount: f32,
    pub total_lift: f32,
    pub cloud_secs: f64,
    /// LAB `high`: the weathers' upper layer presence ([`upper_layer_presence`]), eased as the
    /// amount is ([`Self::ease_upper`]); `None` until a cover has been composed.
    pub upper: Option<f32>,
    jump_offset_secs: f64,
    last_game_hours: Option<f64>,
    /// [`crate::sky::SkyState::clock_source`] of `last_game_hours` ([`Self::follow_clock_source`]).
    clock_source: Option<u64>,
    last_weather_id: Option<u32>,
    /// `SkyState::instant_changes` at the last step (a change of it snaps).
    last_instant: Option<u64>,
    was_interior: bool,
    /// The last [`Self::step`] snapped to its targets.
    snapped: bool,
    /// The last [`Self::step`] snapped for a change (the first step, an interior exit, a clock
    /// jump, an instant weather change), not only because the scroll clock is frozen
    /// ([`Self::snapped_by_change`]).
    snapped_by_change: bool,
    /// Real seconds the terms go on following a fade at [`FADE_FOLLOW_TAU_SECS`]: refilled to
    /// [`FADE_FOLLOW_TAIL_SECS`] while a fade runs, counted down after it (0: the plain ease).
    follow_secs: f32,
    /// The last [`Self::step`] followed a fade on the shaped path ([`Self::max_rates`]).
    shaped: bool,
    /// The amount's target last taken ([`atmosphere_target`]), and whether it fell back to the
    /// composed mean cover; for the log [design, #5492].
    pub(crate) last_target: Option<(f32, bool)>,
}

impl Default for CloudAtmosphereState {
    fn default() -> Self {
        Self {
            initialized: false,
            weights: [1.0, 0.0, 0.0, 0.0],
            amount: 0.30,
            total_lift: FAIR_ALTITUDE_LIFT,
            cloud_secs: 0.0,
            upper: None,
            jump_offset_secs: 0.0,
            last_game_hours: None,
            clock_source: None,
            last_weather_id: None,
            last_instant: None,
            was_interior: false,
            snapped: false,
            snapped_by_change: false,
            follow_secs: 0.0,
            shaped: false,
            last_target: None,
        }
    }
}

/// Snapshot of live weather/time inputs fed into [`CloudAtmosphereState::step`] each frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AtmosphereInput {
    pub real_secs: f64,
    pub dt_secs: f32,
    pub frozen_phase: Option<f64>,
    pub game_hours: f64,
    pub interior: bool,
    pub weather_id: u32,
    pub prev_id: Option<u32>,
    pub fade: f32,
    pub cur_classification: u8,
    pub prev_classification: Option<u8>,
    pub target_amount: f32,
    /// `SkyState::instant_changes`: a change from the last step's snaps.
    pub instant_changes: u64,
    /// [`fade_curve_for`]: how far the cloud terms take the shaped path through a fade (0: the
    /// fade's own fraction).
    pub curve: f32,
}

impl CloudAtmosphereState {
    /// Compare game clocks only from one source ([`crate::sky::SkyState::clock_source`]): on a
    /// change the next step takes its clock as the first, with no jump. The first calendar note
    /// (a count from year 0 after `days_passed * 24 + hour`) and a restored save's globals, which
    /// arrive in a new simulation world under the loading screen, are no time passing [design,
    /// #7797].
    pub(crate) fn follow_clock_source(&mut self, source: Option<u64>) {
        if self.clock_source != source {
            self.clock_source = source;
            self.last_game_hours = None;
        }
    }

    pub(crate) fn step(&mut self, inp: AtmosphereInput) {
        if inp.interior {
            self.was_interior = true;
            return;
        }
        let amount_target = inp.target_amount.clamp(0.0, 1.0);
        let weights_target = fade_weights_target(amount_target, inp.cur_classification, inp.prev_classification, inp.fade, inp.curve);

        // Detect Wait / Sleep / Fast Travel in-game clock jumps (>= 3 game minutes in one frame).
        let time_jumped = if let Some(prev_gh) = self.last_game_hours {
            let dgh = inp.game_hours - prev_gh;
            if dgh.is_finite() && dgh.abs() >= GAME_TIME_JUMP_HOURS {
                if inp.frozen_phase.is_none() {
                    self.jump_offset_secs += dgh * GAME_HOUR_TO_CLOUD_SECS;
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        self.last_game_hours = Some(inp.game_hours);

        let cloud_secs = inp.frozen_phase.unwrap_or(inp.real_secs + self.jump_offset_secs);
        self.cloud_secs = cloud_secs;

        // Instant forced weather change (ForceWeather / --weather / worldspace switch): the
        // weather changed with no fade now, also one that cut a fade short (ForceWeather to a
        // third weather mid-fade; the sky snapped while the clouds trailed it by 15-20 s), or
        // the sky counted a change made at once (ForceWeather to the weather fading in:
        // `SkyState::instant_changes`) [design, #5492].
        let instant_weather = inp.prev_id.is_none() && self.last_weather_id.is_some_and(|id| id != inp.weather_id);
        let counted = self.last_instant.is_some_and(|n| n != inp.instant_changes);
        let changed = !self.initialized || self.was_interior || time_jumped || instant_weather || counted;
        let snap = changed || inp.frozen_phase.is_some();

        let dt = inp.dt_secs.clamp(0.0, 0.25);
        // In a fade (and its short tail) the fade sets the pace: the terms follow its blend
        // closely ([`FADE_FOLLOW_TAU_SECS`]); otherwise today's ease. A snap ends any tail.
        let fading = inp.prev_id.is_some() && inp.fade < 1.0;
        self.follow_secs = if fading {
            FADE_FOLLOW_TAIL_SECS
        } else if snap {
            0.0
        } else {
            (self.follow_secs - dt).max(0.0)
        };
        self.shaped = inp.curve > 0.0 && self.follow_secs > 0.0;
        let tau = self.ease_tau();
        let (max_rate, lift_max_rate) = self.max_rates();
        if snap {
            self.weights = weights_target;
            self.amount = amount_target;
        } else if dt > 0.0 {
            for (w, &target) in self.weights.iter_mut().zip(&weights_target) {
                *w = slew_toward(
                    *w,
                    target,
                    dt,
                    tau,
                    max_rate,
                )
                .max(0.0);
            }
            let sum = self.weights[0] + self.weights[1] + self.weights[2] + self.weights[3];
            if sum > 1e-5 {
                for x in &mut self.weights {
                    *x /= sum;
                }
            } else {
                self.weights = weights_target;
            }
            self.amount = slew_toward(
                self.amount,
                amount_target,
                dt,
                tau,
                max_rate,
            )
            .clamp(0.0, 1.0);
        }

        let lift_target = cloud_lift(self.weights, cloud_lab().edges.storm);
        if snap {
            self.total_lift = lift_target;
        } else if dt > 0.0 {
            self.total_lift = slew_toward(
                self.total_lift,
                lift_target,
                dt,
                tau,
                lift_max_rate,
            );
        }

        self.initialized = true;
        self.was_interior = false;
        self.snapped = snap;
        self.snapped_by_change = changed;
        self.last_weather_id = Some(inp.weather_id);
        self.last_instant = Some(inp.instant_changes);
    }

    /// The last [`Self::step`] snapped to its targets (ForceWeather, an interior exit, a wait or
    /// a fast travel, a load): the ground shadow map snaps with it (cloud_shadows.rs
    /// `ground_compose_due`, #5492).
    pub(crate) fn snapped(&self) -> bool {
        self.snapped
    }

    /// The last [`Self::step`] snapped for a change of the weather, the clock or the place: as
    /// [`Self::snapped`] with the clock running; under a frozen scroll clock
    /// (`NVF_PLAY_DEBUG_CLOUD_PHASE`), where every step snaps, only on such a change (the carved
    /// ground map follows it: cloud_shadows.rs `override_archetype_cloud_shadows`).
    pub(crate) fn snapped_by_change(&self) -> bool {
        self.snapped_by_change
    }

    /// LAB `high`: ease [`Self::upper`] toward `target` (`None`: no cover composed, it holds) over
    /// `dt_secs` as the amount eases, snapping when the last [`Self::step`] snapped or none is held
    /// yet. An incoming weather's cover is composed some frames into its fade, and the presence of
    /// the covers known jumps by its share then; eased, the high layer does not [design].
    pub(crate) fn ease_upper(&mut self, target: Option<f32>, dt_secs: f32) {
        let Some(target) = target.filter(|t| t.is_finite()).map(|t| t.clamp(0.0, 1.0)) else { return };
        let dt = dt_secs.clamp(0.0, 0.25);
        let tau = self.ease_tau();
        let max_rate = self.max_rates().0;
        self.upper = Some(match self.upper {
            Some(u) if !self.snapped => slew_toward(u, target, dt, tau, max_rate).clamp(0.0, 1.0),
            _ => target,
        });
    }

    /// The eases' time constant now: [`FADE_FOLLOW_TAU_SECS`] in a weather fade and its tail
    /// (the last [`Self::step`]'s), [`WEATHER_SLEW_TAU_SECS`] otherwise [design, #5492].
    fn ease_tau(&self) -> f32 {
        if self.follow_secs > 0.0 { FADE_FOLLOW_TAU_SECS } else { WEATHER_SLEW_TAU_SECS }
    }

    /// The eases' rate limits now (the weights, amount and high layer's; the lift's):
    /// [`FADE_FOLLOW_MAX_RATE`] and [`FADE_FOLLOW_LIFT_MAX_RATE`] while the last [`Self::step`]
    /// followed a fade on the shaped path, [`WEATHER_SLEW_MAX_RATE`] and [`LIFT_SLEW_MAX_RATE`]
    /// otherwise [design, #5492].
    fn max_rates(&self) -> (f32, f32) {
        if self.shaped { (FADE_FOLLOW_MAX_RATE, FADE_FOLLOW_LIFT_MAX_RATE) } else { (WEATHER_SLEW_MAX_RATE, LIFT_SLEW_MAX_RATE) }
    }
}

/// The cloud amount the atmosphere eases toward: the live weathers' own covers blended by the
/// fade's weights this frame (`volumetric_clouds::blend_covers` over
/// `CloudCoverOutput::contributors`, the amount the refined march draws and the weights
/// `upper_layer_presence` takes), so it moves with the fade every frame. The composed
/// `mean_cover` is recomposed only when a weight has moved by 1/64 (about every 1.9 s of a 120 s
/// fade) and held through the first composition's wait, and at the 1 s follow those steps
/// showed as pulses in the amount, the weights and the ground shadows [design, #5492]. Where a
/// live weather's own cover is missing (no blend), the composed mean, as before.
///
/// With a curve (`curve`, [`fade_curve_for`]) the live weathers are weighted by the shaped amount
/// share ([`shaped_contributors`]).
#[cfg(test)]
pub(crate) fn atmosphere_target_amount(sky: &crate::sky::SkyState, cover: &crate::cloud_shadows::CloudCoverOutput, curve: f32) -> f32 {
    atmosphere_target(sky, cover, curve).0
}

/// [`atmosphere_target_amount`], and whether it is the composed mean (a live weather's own cover
/// missing, or the covers not yet in the live weathers' order after a fade's end or turn).
pub(crate) fn atmosphere_target(sky: &crate::sky::SkyState, cover: &crate::cloud_shadows::CloudCoverOutput, curve: f32) -> (f32, bool) {
    let blended = crate::volumetric_clouds::blend_covers(shaped_contributors(sky, cover, curve), &cover.weathers);
    (blended.map_or(cover.mean_cover, |b| b.amount).clamp(0.0, 1.0), blended.is_none())
}

/// `CloudCoverOutput::contributors` with, while a fade runs and no first cover is held, the live
/// weights replaced by the incoming weather's shaped amount share ([`cloud_fade_shares`]) and its
/// remainder: the amount and the high layer's presence take the shaped path [design, #5492]. As
/// `contributors` exactly with `curve` 0.
pub(crate) fn shaped_contributors(sky: &crate::sky::SkyState, cover: &crate::cloud_shadows::CloudCoverOutput, curve: f32) -> [(Option<u32>, f32); 2] {
    let live = cover.contributors(sky);
    if curve <= 0.0 || live != crate::cloud_shadows::live_weathers(sky) {
        return live;
    }
    match sky.look.prev.as_ref().filter(|_| sky.look.fade < 1.0) {
        Some(prev) => {
            let share = cloud_fade_shares(sky.look.fade, sky.weather.classification, prev.classification, curve).0;
            [(live[0].0, share), (live[1].0, 1.0 - share)]
        }
        None => live,
    }
}

fn advance_cloud_atmosphere(
    sky: Option<Res<crate::sky::SkyState>>,
    cover: Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
    time: Res<Time>,
    mut state: ResMut<CloudAtmosphereState>,
) {
    let Some(sky) = sky else { return };
    let curve = fade_curve_for(&sky);
    let composed = cover.as_deref().and_then(|p| p.0.as_ref());
    // Wait for the weather's first real cover reading before marking the atmosphere initialized
    // outdoors; otherwise cold load starts at the 0.30 placeholder and visibly slews down over
    // ~45 seconds once the cloud texture's actual mean cover is published.
    if sky.interior.is_none() && composed.is_none() && !state.initialized {
        return;
    }
    let target = composed.map(|c| atmosphere_target(&sky, c, curve));
    let target_amount = target.map_or(state.amount, |t| t.0);
    // One line each time the target turns to or from the composed mean outdoors (#5492: the
    // play-test snap of a rain-to-clear fade; a frame of the old order after the fade's end).
    // At debug level: it turns at every fade's start and end, stretched or not.
    if let (Some((_, from_mean)), Some(c), None) = (target, composed, sky.interior.as_ref()) {
        if state.last_target.is_none_or(|(_, was)| was != from_mean) {
            let fade = if sky.look.prev.is_some() { sky.look.fade } else { 1.0 };
            let covers = c.weathers.map(|w| w.map(|w| (format!("{:08X}", w.id), w.mean)));
            let live = shaped_contributors(&sky, c, curve).map(|(id, w)| (id.map(|id| format!("{id:08X}")), w));
            if from_mean {
                debug!("cloud archetypes: the amount's target from the composed mean cover {:.3} (a live weather's own cover missing or out of order; fade {fade:.3}, live {live:?}, covers {covers:?})", c.mean_cover);
            } else {
                debug!("cloud archetypes: the amount's target from the live weathers' own covers (fade {fade:.3}, live {live:?}, covers {covers:?})");
            }
        }
    }
    if let Some(t) = target {
        state.last_target = Some(t);
    }
    // Continuous through noon and midnight (`SkyState::clock_hours`): `days_passed * 24 + hour`
    // stepped a day on at the hour the game began (noon in a new game) and a day back at
    // midnight, each taken for a 24-hour wait (#7797). A script that writes the date moves this
    // clock by whole days, and that counts as a jump, as a wait of as many days does [design].
    state.follow_clock_source(sky.clock_source());
    let game_hours = sky.clock_hours();
    state.step(AtmosphereInput {
        real_secs: time.elapsed_secs_f64(),
        dt_secs: time.delta_secs(),
        frozen_phase: crate::cloud_shadows::frozen_phase(),
        game_hours,
        interior: sky.interior.is_some(),
        weather_id: sky.weather.form_id,
        prev_id: sky.look.prev.as_ref().map(|p| p.form_id),
        fade: sky.look.fade,
        cur_classification: sky.weather.classification,
        prev_classification: sky.look.prev.as_ref().map(|p| p.classification),
        target_amount,
        instant_changes: sky.instant_changes,
        curve,
    });
    if sky.interior.is_none() {
        let upper = cover.as_deref().and_then(|p| p.0.as_ref()).and_then(|c| upper_layer_presence(&c.weathers, shaped_contributors(&sky, c, curve)));
        state.ease_upper(upper, time.delta_secs());
    }
}

/// Exponential decay radius (game units) of a localized in-cloud lightning strike
/// (Bauer 2019 slide 40): illuminates a ~30–60 km thunderhead core from within while
/// tapering smoothly across adjacent clouds.
const LIGHTNING_STRIKE_RADIUS: f32 = 34_000.0;

/// Tracks the world-space position of the current storm lightning strike across its main and
/// return strokes so a single flash stays anchored inside one thunderhead even if the camera
/// moves or turns (`SkyState::flash` driven solely by `weather_fx.rs` / `WTHR`).
#[derive(Default, Clone, Copy, Debug)]
struct LightningStrikeState {
    was_flashing: bool,
    strike_id: u64,
    pos: Vec3,
}

impl LightningStrikeState {
    fn update(
        &mut self,
        flash: Vec3,
        cam_xz: Vec2,
        cam_fwd_xz: Vec2,
        domain_y: (f32, f32),
        clock: f64,
        lab_forced: bool,
    ) -> Vec4 {
        let (plane_height, domain_h) = domain_y;
        let is_flashing = flash.max_element() > 1e-4;
        if lab_forced && is_flashing {
            let fwd = cam_fwd_xz.try_normalize().unwrap_or(Vec2::NEG_Y);
            self.pos = Vec3::new(
                cam_xz.x + fwd.x * 38_000.0,
                plane_height + domain_h * 0.48,
                cam_xz.y + fwd.y * 38_000.0,
            );
            self.was_flashing = true;
            return self.pos.extend(1.0 / LIGHTNING_STRIKE_RADIUS);
        }
        if is_flashing && !self.was_flashing {
            self.strike_id = self.strike_id.wrapping_add(1);
            let mut s = self
                .strike_id
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add((clock * 100.0) as u64);
            let mut next01 = || -> f32 {
                s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = s;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^= z >> 31;
                ((z >> 40) as f32) * (1.0 / 16_777_216.0)
            };
            let angle = next01() * std::f32::consts::TAU;
            let dist = 18_000.0 + next01() * 54_000.0;
            let alt_frac = 0.28 + next01() * 0.44;
            self.pos = Vec3::new(
                cam_xz.x + angle.cos() * dist,
                plane_height + domain_h * alt_frac,
                cam_xz.y + angle.sin() * dist,
            );
        }
        self.was_flashing = is_flashing;
        self.pos.extend(1.0 / LIGHTNING_STRIKE_RADIUS)
    }
}

/// The cloud terms the amount line last named ([`update_cloud_archetype_uniform`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LoggedTerms {
    amount: f32,
    weights: [f32; 4],
    /// The fade's twentieth (20 with none under way).
    step: i32,
}

impl LoggedTerms {
    /// A new line is due at `now`: the amount moved by more than 0.05; with `fine` (a stretched
    /// fade, #5492) also the amount or a weight by more than 0.02, or the fade into another 5 %.
    fn due(&self, now: &Self, fine: bool) -> bool {
        let amount = (self.amount - now.amount).abs();
        let weight = self.weights.iter().zip(&now.weights).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        amount > 0.05 || (fine && (amount > 0.02 || weight > 0.02 || self.step != now.step))
    }
}

/// The cloud terms' line is logged finely ([`LoggedTerms::due`] with `fine`) only while a stretched
/// drawn fade runs: `Look::stretched` stays as decided after its fade has ended (the fade's tail takes the
/// shaped rates by it, [`fade_curve_for`]), and the finer lines went on through the steady sky
/// after it [design, #5492].
fn fine_terms_logging(sky: &crate::sky::SkyState) -> bool {
    sky.look.stretched && sky.look.prev.is_some()
}

/// Phase- and MoonlightNVSE-modulated lunar illumination weight of the archetype clouds (full
/// moon 1.0, new moon 0.18; 0.12 without a moon).
fn archetype_moon_weight(sky: &crate::sky::SkyState) -> f32 {
    if sky.climate.has_moon() {
        if let Some(m) = sky.celestial_moon_mul {
            return (0.14 + 0.86 * m).clamp(0.0, 2.0);
        }
        let lit = crate::night_sky::lit_share(sky.moon_phase());
        ((0.18 + 0.82 * lit) * sky.moon_brightness_multiplier()).clamp(0.0, 2.0)
    } else {
        0.12
    }
}

/// Atmospheric Rayleigh scatter of moonlight at night (matching the night sky dome so shadowed
/// cloud cores stay velvety midnight slate-blue instead of crushing to pitch black).
fn archetype_lunar_sky(sun_dir: Vec3, daylight_sun: [f32; 3], moon_phase_w: f32) -> Vec3 {
    let night_moon_w = smoothstep(-0.085, -0.14, sun_dir.y);
    Vec3::from_array(daylight_sun) * (0.15 * moon_phase_w * night_moon_w)
}

/// The archetype clouds' horizon sky colour (`CloudArchetypeUniform::sky_horizon` rgb, before
/// a visual preset's grade, which the march applies): the physical dome across the sun, at a low
/// sun leaning toward the dome toward the sun, plus the moonlit sky's share at night. The cloud
/// uniform's writer and the physical air's description (physical_aerial/medium.rs `CloudAir`,
/// the far clouds' haze) take it from here, so the two are the same value [design, #6469].
pub(crate) fn archetype_sky_horizon(sky: &crate::sky::SkyState) -> Vec3 {
    let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
    archetype_sky_horizon_from(sky, sun_dir, &sky.physical_cloud_light(), sky.sky_scale(), archetype_moon_weight(sky))
}

/// [`archetype_sky_horizon`] from the terms the cloud uniform's writer has already read.
fn archetype_sky_horizon_from(
    sky: &crate::sky::SkyState,
    sun_dir: Vec3,
    daylight: &crate::sky::CloudDaylight,
    sky_scale: f32,
    moon_phase_w: f32,
) -> Vec3 {
    let across_horizon = Vec3::from_array(daylight.horizon) * sky_scale;
    // At low sun / twilight, sample the engine's own physical sky toward the setting sun so
    // cloud undersides naturally pick up the crimson/coral/magenta sunset horizon glow.
    let low_glow = smoothstep(0.28, -0.01, sun_dir.y) * smoothstep(-0.10, -0.04, sun_dir.y);
    let sun_horiz_dir = (Vec3::new(sun_dir.x, 0.0, sun_dir.z).normalize_or(Vec3::X) * 0.995 + Vec3::Y * 0.095).normalize();
    let sunward_horizon = Vec3::from_array(sky.physical_dome(
        sky.color(fnv_world::sky::ColorType::Horizon),
        sun_horiz_dir,
    )) * sky_scale;
    let sky_horizon_raw = across_horizon.lerp(sunward_horizon, 0.70 * low_glow);
    sky_horizon_raw + archetype_lunar_sky(sun_dir, daylight.sun, moon_phase_w) * 1.15
}

/// The sun's height (Bevy y of the unit direction toward it) at which the archetype clouds'
/// light turns from the sun's side to the moon's (`update_cloud_archetype_uniform`) [design].
pub(crate) const CLOUD_TURN_Y: f32 = -0.085;
/// The sun's height range over which the clouds' sunlight fades out toward the turn
/// ([`cloud_turn_fade`], above [`CLOUD_TURN_Y`]) [design].
pub(crate) const CLOUD_TURN_SUN_RANGE: f32 = 0.03;
/// The range over which their moonlight comes in after it (below [`CLOUD_TURN_Y`], to a sun
/// height of -0.145): 20:16.5 to 20:28.1 in the Mojave (at dawn it leaves over 05:31.9 to
/// 05:43.5), the steepest change about 6% of the moonlight per half game minute [design,
/// #8403]. It was [`CLOUD_TURN_SUN_RANGE`] (to -0.115, 20:22.3; 13% per half minute at 20:19,
/// one of the terms steepest at the dusk step #8403 measured); the developer aid sky.rs
/// `SKY_STEPS_AID` at `old` puts that back.
pub(crate) const CLOUD_TURN_MOON_RANGE: f32 = 0.06;

/// How much of the archetype clouds' direct light shows with the sun at height `sun_y`: 0 at
/// the turn from the sun's side to the moon's ([`CLOUD_TURN_Y`]), so the light's direction
/// flips while there is none; rising to 1 over [`CLOUD_TURN_SUN_RANGE`] above it (the sun's
/// light, as before #8403) and over [`CLOUD_TURN_MOON_RANGE`] below it (the moon's) [design, #8403].
pub(crate) fn cloud_turn_fade(sun_y: f32) -> f32 {
    let off = sun_y - CLOUD_TURN_Y;
    match crate::sky::SkySteps::get() {
        crate::sky::SkySteps::Old => smoothstep(0.0, 0.03, (sun_y + 0.085).abs()),
        crate::sky::SkySteps::Smooth if off >= 0.0 => smoothstep(0.0, CLOUD_TURN_SUN_RANGE, off),
        crate::sky::SkySteps::Smooth => smoothstep(0.0, CLOUD_TURN_MOON_RANGE, -off),
    }
}

/// The direction the archetype clouds take their direct light from, with the sun at `sun_dir`
/// (unit, Bevy axes): toward the sun (no lower than a height of -0.06) down to the turn
/// ([`CLOUD_TURN_Y`]), toward the moon (the sun's opposite, no lower than 0.05) below it, so it
/// flips by 180 degrees at the turn [design].
///
/// Known limit (#8403): the direct light is 0 at the turn, but the march shades the clouds' sky
/// light by terms that follow this direction, chiefly the optical depth toward the light
/// (`tau_eff`, from the local taps along it and the shadow field marched along it) that dims
/// the horizon ring of sky light (`ring_cells`); its bearing turns by 180 degrees at once, so in
/// clear weather with volumetric clouds the sky light steps in one sample there. A time-lapse
/// measured 4.5 of display luma before #8403 and 5.7 with its changes, larger because the
/// evening's glow lasts longer [observed, a developer build of this change (16 December 2026)].
/// A swing of the direction round the horizon while the light was 0 was tried and set aside: it
/// turned the direction 46 degrees a step at the game's half-minute cadence, made the clouds' sun end three game minutes earlier in cloudy weather, and replaced
/// the step by a hump over three samples (4.4 there), while overcast and broken skies measured
/// the same with and without it. A later fix belongs in the shader, in what the sky light takes
/// from the direction.
pub fn cloud_light_dir(sun_dir: Vec3) -> Vec3 {
    if sun_dir.y >= CLOUD_TURN_Y {
        Vec3::new(sun_dir.x, sun_dir.y.max(-0.06), sun_dir.z).normalize()
    } else {
        // Point directly at the moon disc (-sun_dir), clamping only right at/below the horizon.
        Vec3::new(-sun_dir.x, (-sun_dir.y).max(0.05), -sun_dir.z).normalize()
    }
}

/// The factor on the march's `sunset_graze` (the uniform's `wind.w`, times the lab's `sunset`):
/// [`cloud_turn_fade`], so the graze, which eases the depth toward the light and with it the
/// clouds' sky light, is 0 at the turn from both sides instead of jumping from 0.38 to 0.54
/// there; 1 away from the turn, and with the developer aid sky.rs `SKY_STEPS_AID` at `old`
/// [design, #8403]. The march also takes the graze into `night_soft` (the softening of the
/// direct light's back-scatter) and `sunup_amb` (the sky light's gain), so those move with the
/// fade near the turn too (cloud_archetype_march.wesl).
pub(crate) fn cloud_graze_fade(sun_y: f32) -> f32 {
    match crate::sky::SkySteps::get() {
        crate::sky::SkySteps::Old => 1.0,
        crate::sky::SkySteps::Smooth => cloud_turn_fade(sun_y),
    }
}

#[allow(clippy::too_many_arguments)]
fn update_cloud_archetype_uniform(
    sky: Option<Res<crate::sky::SkyState>>,
    cover: Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
    (atmo, height): (Option<Res<CloudAtmosphereState>>, Option<Res<crate::cloud_height::CloudHeight>>),
    assets: Option<Res<CloudArchetypeAssets>>,
    tune: Option<Res<crate::volumetric_clouds_tune::CloudTune>>,
    arch_tuning: Option<Res<CloudArchetypeTuning>>,
    cam: Query<&GlobalTransform, With<crate::fly::FlyCam>>,
    time: Res<Time>,
    mut out: ResMut<MainCloudArchetype>,
    mut logged_amount: Local<(Option<LoggedTerms>, Option<LoggedTerms>)>,
    mut lightning: Local<LightningStrikeState>,
    march: Option<Res<CloudMarch>>,
) {
    let arch_cfg = arch_tuning.as_deref().copied().unwrap_or_default();
    if !arch_cfg.enabled {
        out.active = false;
        out.cloud_ibl_enabled = false;
        return;
    }
    let (Some(sky), Some(assets)) = (sky, assets) else {
        out.active = false;
        return;
    };
    // The volumes are still baking: no clouds from this path yet.
    let (Some(shape_volume), Some(detail_volume)) = (assets.shape.clone(), assets.detail.clone()) else {
        out.active = false;
        return;
    };
    if sky.interior.is_some() || crate::lights::display_clip() {
        out.active = false;
        return;
    }
    let Some(c) = cover.as_deref().and_then(|p| p.0.as_ref()) else {
        out.active = false;
        return;
    };

    // Use the shared smoothly slewed atmosphere state (1:1 with `cloud_shadows.rs`).
    let (weights, amount, cloud_secs, lift) = if let Some(s) = atmo.as_deref().filter(|s| s.initialized) {
        (Vec4::from_array(s.weights), s.amount, s.cloud_secs, s.total_lift)
    } else {
        let mc = c.mean_cover.clamp(0.0, 1.0);
        let w_cur = lab_archetype_weights(mc, sky.weather.classification);
        let w = if let Some(prev) = sky.look.prev.as_ref().filter(|_| sky.look.fade < 1.0) {
            let w_prev = lab_archetype_weights(mc, prev.classification);
            let f = smoothstep(0.0, 1.0, sky.look.fade.clamp(0.0, 1.0));
            Vec4::new(
                w_prev[0] + (w_cur[0] - w_prev[0]) * f,
                w_prev[1] + (w_cur[1] - w_prev[1]) * f,
                w_prev[2] + (w_cur[2] - w_prev[2]) * f,
                w_prev[3] + (w_cur[3] - w_prev[3]) * f,
            )
        } else {
            Vec4::from_array(w_cur)
        };
        let cs = crate::cloud_shadows::cloud_seconds(&time);
        (w, mc, cs, cloud_lift(w.to_array(), cloud_lab().edges.storm))
    };

    let clearness = sky.physical_sky_clearness();
    let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
    // High-altitude clouds (3–5 km up) continue catching direct warm sunlight ~3.5° below the
    // ground horizon (geometric horizon dip + atmospheric refraction), giving luminous peach-gold
    // dusk cloud rims instead of dark charcoal silhouettes.
    let twilight_vis = smoothstep(-0.095, 0.14, sun_dir.y);
    let light_dir = cloud_light_dir(sun_dir);

    let daylight = sky.physical_cloud_light();
    let sky_scale = sky.sky_scale();
    let moon_phase_w = archetype_moon_weight(&sky);
    // The light turns from the sun's side to the moon's at sun y -0.085: it fades to nothing
    // there and back, so the turn is never seen as a jump [design].
    let turn_fade = cloud_turn_fade(sun_dir.y);
    // Cloud-altitude solar transmittance: matches ground-level transmittance by day (`sun_y >= 0.14`)
    // and smoothly lifts to cloud height (+2.8 km above Mojave terrain) near/below the horizon so
    // clouds catch physical Rayleigh+Mie+Chappuis crimson sunset light down to ~-4 deg without a
    // cliff at `sun_dir.y == 0` (strictly from engine atmosphere + weather data, zero fixed tints).
    let cloud_sun_rgb = if sun_dir.y >= CLOUD_TURN_Y {
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let w_sun = Vec3::from_array(sky.color(fnv_world::sky::ColorType::Sunlight));
        let w_luma = w_sun.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let weather_atten = (w_luma / 0.75).clamp(0.28, 1.15);
        let t_cloud = cloud_altitude_sun_transmittance(sun_dir.y, clearness);
        let sun_gain = crate::sky::physical_directional_gain(false, true);
        let cloud_phys = t_cloud * weather_atten;
        w_sun.lerp(cloud_phys, phys_weight) * sun_gain * turn_fade
    } else {
        // Moonlit night: directional moonlight from the engine's own night Sunlight colour scaled
        // by moon phase so moon-facing rims and lunar corona glow cleanly against velvety cool
        // midnight-slate shadowed cloud bellies.
        Vec3::from_array(daylight.sun) * (0.56 * moon_phase_w * cloud_lab().night) * turn_fade
    };
    let sky_upper_raw = Vec3::from_array(daylight.upper) * sky_scale;
    let lunar_sky = archetype_lunar_sky(sun_dir, daylight.sun, moon_phase_w);
    // The clouds take the sun's and the sky's own colours at every hour (no fixed tints): the
    // weather and the sky model set them, a visual preset may change them.
    let sun_rgb = cloud_sun_rgb;
    let sky_upper = sky_upper_raw + lunar_sky * 0.85;
    // The physical air's description reads the same colour (physical_aerial/medium.rs `CloudAir`).
    let sky_horizon = archetype_sky_horizon_from(&sky, sun_dir, &daylight, sky_scale, moon_phase_w);
    // Warm Mojave sand/red-rock desert ground bounce under clouds (never cold blue-grey!).
    let mojave_albedo = Vec3::new(0.36, 0.27, 0.19);
    let ground_bounce = mojave_albedo * (sun_rgb * sun_dir.y.max(0.08) * 0.95 + sky_horizon * 0.58);

    // LAB day keys: the game day moves the look keys' centres and the layout (all as they were
    // with `dayvar` and `daylayout` at 0).
    let day_t = sky_cloud_day(&sky);
    let (day_edges, day_dens) = cloud_lab().edges.on_day(cloud_lab().dens, day_t);
    let (day_uv, day_world) = day_layout(day_t, cloud_lab().edges.daylayout);

    // Continuous shared drift (1:1 with `cloud_shadows.rs`).
    let inv_span = 1.0 / ARCHETYPE_WORLD_SPAN;
    let drift_uv = archetype_drift_uv_at(c.drift, cloud_secs, day_uv);

    let fair_share = weights.x.clamp(0.0, 1.0);
    // The Cloud height row's raise (cloud_height.rs; 0 at Default) over the lifted base.
    let raise = height.as_deref().map_or(0.0, crate::cloud_height::CloudHeight::raise);
    let ArchetypePlane { plane_height, shell_radius, .. } =
        archetype_plane(c.plane_height, crate::cloud_shadows::plane_above_ground(), lift, raise);
    let horizon = ARCHETYPE_HORIZON;
    let domain_h = slab_height(fair_share);
    // The core's extinction, per unit. Fair and broken cells [design: tuned by eye, lab t1, b5]:
    // mean free path ~525 units at the peak core, falling smoothly across 4.8 stops to ~14,700 u
    // in gossamer outer wisps for true varying translucency without losing thick dark bellies.
    // Forward live O-menu Atmosphere > Volumetric Clouds tuning relative to its shipped defaults
    // (0.76 density, 1.00 shape, 1.26 erosion, 0.52 wisp, 1.65 backscatter, 1.30 sun, 1.12 level)
    // so defaults stay 1.0x unchanged.
    let (tune_density, tune_shape, tune_erosion, tune_wisp, tune_backscatter, tune_sun, tune_level) = tune
        .as_deref()
        .map(|t| {
            use crate::volumetric_clouds_light::LightWeight;
            let a = t.effective();
            (
                (a.density / 0.76).clamp(0.0, 4.0),
                a.shape.clamp(0.25, 2.5),
                (a.erosion / 1.26).clamp(0.25, 2.5),
                (a.wisp / 0.52).clamp(0.0, 3.0),
                (a.light.weight(LightWeight::Backscatter) / 1.65).clamp(0.25, 2.5),
                (a.light.weight(LightWeight::Sun) / 1.30).clamp(0.25, 3.0),
                (a.light.weight(LightWeight::Level) / 1.12).clamp(0.25, 3.0),
            )
        })
        .unwrap_or((1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0));
    let density_mult = (0.00190 * weights.x + 0.00178 * weights.y + 0.00225 * weights.z + 0.0034 * weights.w)
        .clamp(0.0008, 0.0100)
        * tune_density;
    let cirrus_strength = ((0.52 + 0.42 * (1.0 - clearness))
        .clamp(0.24, 0.98)
        * (0.55 + 0.45 * twilight_vis)
        * arch_cfg.cirrus_scale.clamp(0.0, 2.0))
        .clamp(0.0, 2.0);
    let boil_clock = ((c.drift[0] * 420.0) + cloud_secs * 0.04) as f32;
    // The same function the ground shadow map is cut with (`compose_shadow_map`).
    let shape = shape_params(weights.to_array(), amount);
    // The column tops, cloud-type rows, coverage window and stops the march is given, held to
    // the ranges the march was tuned for [design].
    let top0 = shape.top[0].clamp(0.10, 0.70);
    let top1 = shape.top[1].clamp(top0 + 0.10, 1.0);
    let row0 = shape.row[0].clamp(0.0, 1.0);
    let row1 = shape.row[1].clamp(row0, 1.0);
    let window = shape.window.clamp(0.03, 0.65);
    let stops = shape.stops.clamp(3.2, 6.2);
    let mut lab1 = cloud_lab().lab1;
    lab1[0] *= tune_erosion;
    lab1[1] *= tune_level;
    lab1[2] *= tune_sun * tune_level;
    let mut lab2 = cloud_lab().lab2;
    lab2[0] *= tune_backscatter;
    lab2[2] *= tune_wisp;
    let mut lab7 = cloud_lab().lab7;
    if lab7[2] > 0.0 && lab7[3] > 0.0 {
        lab7[2] = lab7[2].clamp(0.16, 0.85);
        lab7[3] = lab7[3].clamp(lab7[2] + 0.08, 0.98);
    }
    let mut lab8 = cloud_lab().lab8;
    lab8[0] = lab8[0].clamp(0.55, 2.6);
    lab8[1] = lab8[1].clamp(0.45, 1.6);
    let edges = day_edges.uniform();
    // One line when the clouds first draw and whenever the amount has moved by more than 0.05:
    // what the weather asks for and where the map is cut for it, with the weather fade's own
    // fraction (1 with none under way) and the shaped path's curve in force (#5492). After a
    // stretched fade began, finer: whenever the amount or a weight has moved by more than 0.02 and
    // at every 5 % of the fade, with the amount's target, its source and the march drawing, so one
    // run places a snap in the fade (the play-test fault of a rain-to-clear fade, #5492). The info
    // lines keep main's rule (the amount moved by more than 0.05 since the last of them); the finer
    // ones, 30 to 50 a stretched fade, are at debug level, and only while that fade runs
    // ([`fine_terms_logging`]).
    let fade = if sky.look.prev.is_some() { sky.look.fade } else { 1.0 };
    let now_terms = LoggedTerms { amount, weights: weights.to_array(), step: (fade.clamp(0.0, 1.0) * 20.0).floor() as i32 };
    let coarse = logged_amount.0.is_none_or(|last| last.due(&now_terms, false));
    let fine = fine_terms_logging(&sky) && logged_amount.1.is_none_or(|last| last.due(&now_terms, true));
    if coarse || fine {
        logged_amount.1 = Some(now_terms);
        if coarse {
            logged_amount.0 = Some(now_terms);
        }
        let (target, from_mean) = atmo.as_deref().and_then(|s| s.last_target).unwrap_or((amount, false));
        let line = format!(
            "cloud archetypes: cloud amount {:.3} (fade {:.2}, curve {:.2}), weights fair {:.2} broken {:.2} overcast {:.2} storm {:.2}, threshold t {:.3} (map share above it {:.3}), window {:.3}; target {:.3}{}, {:?}, stretched {}",
            amount,
            fade,
            fade_curve_for(&sky),
            weights.x,
            weights.y,
            weights.z,
            weights.w,
            shape.t,
            1.0 - shape.t,
            shape.window,
            target,
            if from_mean { " (the composed mean)" } else { "" },
            march.as_deref().copied().unwrap_or_default(),
            sky.look.stretched
        );
        if coarse {
            info!("{line}");
        } else {
            debug!("{line}");
        }
    }

    let (cam_xz, cam_fwd_xz) = cam
        .single()
        .map(|t| {
            let p = t.translation();
            let f = t.forward().as_vec3();
            (Vec2::new(p.x, p.z), Vec2::new(f.x, f.z))
        })
        .unwrap_or((Vec2::ZERO, Vec2::NEG_Y));
    let lab_flash = cloud_lab().flash;
    let flash_rgb = if lab_flash > 1e-4 {
        let base = if sky.weather.lightning_color.iter().any(|&c| c > 0) {
            Vec3::from_array(sky.weather.lightning_color.map(fnv_world::sky::srgb_to_linear))
        } else {
            Vec3::new(0.84, 0.90, 1.0)
        };
        base * lab_flash
    } else {
        Vec3::from_array(sky.flash)
    };
    let flash_pos = lightning.update(
        flash_rgb,
        cam_xz,
        cam_fwd_xz,
        (plane_height, domain_h),
        time.elapsed_secs_f64(),
        lab_flash > 1e-4,
    );

    // LAB high: the high layer's terms from the weather's own covers (0 with `high` off), eased in
    // the atmosphere state so a cover composed mid-fade does not pop it.
    let upper = atmo
        .as_deref()
        .filter(|s| s.initialized)
        .and_then(|s| s.upper)
        .or_else(|| upper_layer_presence(&c.weathers, c.contributors(&sky)))
        .unwrap_or(0.0);
    let lab15 = day_deal_terms(day_t, day_edges.dayvar);
    let (high_terms, high_l20, high_phase) = high_layer_terms(&day_edges, upper, amount, lab15, cloud_secs);
    // The high layer and the cirrus veil fade out with the clouds over the amounts just above the
    // march's cut ([`drawn_share`], #5492): the march stops there, and the refined march that
    // takes over draws neither, so unfaded they went (or came) in one frame. 1 from 0.02 up.
    let share = drawn_share(amount);
    let lab19 = day_edges.uniform_height() + Vec4::new(0.0, high_terms.x * share, high_terms.y, high_terms.z);
    // LAB deckfog in lab20.w (0 at the off value).
    let lab20 = high_l20 + Vec4::new(0.0, 0.0, 0.0, day_edges.uniform_deck_fog());
    // LAB high: the day's form (0 with the layer off); underlight in y by the storm weight
    // ([`EdgeLab::uniform_under_light`], 0 with the key at 0); zw the drift's second phase
    // ([`high_drift`]: its fade and side, 0 away from a wrap and with the layer off).
    let high_form = if high_terms.x > 0.0 { high_day_terms(lab15)[1] } else { 0.0 };
    let lab21 = Vec4::new(high_form, day_edges.uniform_under_light(weights.w), high_phase.x, high_phase.y);

    out.active = true;
    out.cloud_ibl_enabled = arch_cfg.cloud_ibl;
    out.archetype_array = Some(assets.archetype_array.clone());
    out.height_lut = Some(assets.height_lut.clone());
    out.curl_map = Some(assets.curl_map.clone());
    out.shape = Some(shape_volume);
    out.detail = Some(detail_volume);
    out.uniform = CloudArchetypeUniform {
        weights,
        map_xform: Vec4::new(drift_uv.x, drift_uv.y, inv_span, amount),
        domain: Vec4::new(plane_height, domain_h, shell_radius, horizon),
        light_dir: light_dir.extend(twilight_vis),
        sun_color: sun_rgb.extend(boil_clock),
        sky_upper: sky_upper.extend(1.0),
        sky_horizon: sky_horizon.extend(cirrus_strength * share),
        // Faded in over the amounts just above the march's cut ([`drawn_share`], #5492).
        ground_bounce: ground_bounce.extend(density_mult * day_dens * share),
        flash: flash_rgb.extend(cloud_lab().overcast),
        flash_pos,
        wind: archetype_wind_at(c.drift, cloud_secs, day_world).extend(cloud_lab().detmip).extend(cloud_lab().sunset * cloud_graze_fade(sun_dir.y)),
        shape: Vec4::new(
            1.0,
            (shape.t + cloud_lab().thr).clamp(0.02, 0.98),
            cloud_lab().window.unwrap_or(window),
            cloud_lab().bodywarp,
        ),
        shape2: Vec4::new(top0, top1, row0, row1),
        carve: Vec4::new(
            (cloud_lab().carve.unwrap_or(shape.carve) * tune_shape).clamp(0.15, 1.8),
            assets.detail_means[0],
            assets.detail_means[1],
            cloud_lab().stops.unwrap_or(stops),
        ),
        lab0: Vec4::from_array(cloud_lab().lab0),
        lab1: Vec4::from_array(lab1),
        lab2: Vec4::from_array(lab2),
        lab3: Vec4::from_array(cloud_lab().lab3),
        lab4: Vec4::from_array(cloud_lab().lab4),
        lab5: Vec4::from_array(cloud_lab().lab5),
        lab6: Vec4::from_array(cloud_lab().lab6),
        lab7: Vec4::from_array(lab7),
        lab8: Vec4::from_array(lab8),
        lab9: edges[0],
        lab10: edges[1],
        lab11: edges[2],
        lab12: edges[3],
        pad13: Vec4::new(
            day_edges.uniform_soft_shade(),
            day_edges.uniform_fringe(),
            day_edges.uniform_over_haze(),
            day_edges.uniform_high_break(),
        ),
        lab14: day_edges.uniform_cloud(day_dens),
        lab15,
        lab16: day_edges.uniform_thin(),
        lab17: day_edges.uniform_form(),
        lab18: day_edges.uniform_deck(),
        lab19,
        lab20,
        lab21,
    };
}

fn init_cloud_archetype_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
) {
    let mut uniform = UniformBuffer::from(CloudArchetypeUniform::default());
    uniform.set_label(Some("nvf_cloud_archetype_uniform"));
    uniform.write_buffer(&device, &queue);
    let repeat_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_cloud_archetype_repeat_sampler"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: bevy::render::render_resource::MipmapFilterMode::Linear,
        ..default()
    });
    let clamp_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_cloud_archetype_clamp_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });

    let shadow_desc = TextureDescriptor {
        label: Some("nvf_cloud_shadow_field"),
        size: Extent3d { width: SHADOW_FIELD_SIZE, height: SHADOW_FIELD_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let shadow_a = device.create_texture(&shadow_desc);
    let shadow_b = device.create_texture(&TextureDescriptor {
        label: Some("nvf_cloud_shadow_field_tmp"),
        ..shadow_desc
    });
    let shadow_a_view = shadow_a.create_view(&TextureViewDescriptor::default());
    let shadow_b_view = shadow_b.create_view(&TextureViewDescriptor::default());

    let shadow_march_layout = BindGroupLayoutDescriptor::new(
        "nvf_cloud_shadow_march_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<CloudArchetypeUniform>(false),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                sampler(SamplerBindingType::Filtering),
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let shadow_blur_layout = BindGroupLayoutDescriptor::new(
        "nvf_cloud_shadow_blur_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (6, texture_2d(TextureSampleType::Float { filterable: true })),
                (7, texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly)),
            ),
        ),
    );

    let shadow_march_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_shadow_march_pipeline".into()),
        layout: vec![shadow_march_layout.clone()],
        shader: SHADOW_SHADER_HANDLE,
        entry_point: Some("shadow_march".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });
    let shadow_blur_h_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_shadow_blur_h_pipeline".into()),
        layout: vec![shadow_blur_layout.clone()],
        shader: SHADOW_SHADER_HANDLE,
        entry_point: Some("shadow_blur_h".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });
    let shadow_blur_v_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_shadow_blur_v_pipeline".into()),
        layout: vec![shadow_blur_layout.clone()],
        shader: SHADOW_SHADER_HANDLE,
        entry_point: Some("shadow_blur_v".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });

    commands.insert_resource(CloudArchetypeGpu {
        uniform,
        layout: cloud_archetype_layout(),
        repeat_sampler,
        clamp_sampler,
        shadow_a_view,
        shadow_b_view,
        shadow_march_layout,
        shadow_blur_layout,
        shadow_march_pipeline,
        shadow_blur_h_pipeline,
        shadow_blur_v_pipeline,
        shadow_march_bg: None,
        shadow_blur_h_bg: None,
        shadow_blur_v_bg: None,
        last_shadow_key: None,
        bind_group: None,
        ready: false,
    });
}

fn extract_cloud_archetype(
    main: Extract<Option<Res<MainCloudArchetype>>>,
    march: Extract<Option<Res<CloudMarch>>>,
    mut extracted: ResMut<ExtractedCloudArchetype>,
) {
    extracted.march_draws = march.as_deref().is_some_and(|m| m.archetype());
    let Some(main) = main.as_deref() else {
        extracted.active = false;
        extracted.cloud_ibl_enabled = false;
        return;
    };
    extracted.active = main.active;
    extracted.cloud_ibl_enabled = main.cloud_ibl_enabled;
    extracted.uniform = main.uniform;
    extracted.archetype_array = main.archetype_array.clone();
    extracted.height_lut = main.height_lut.clone();
    extracted.curl_map = main.curl_map.clone();
    extracted.shape = main.shape.clone();
    extracted.detail = main.detail.clone();
}

pub(crate) fn prepare_cloud_archetype(
    extracted: Res<ExtractedCloudArchetype>,
    mut gpu: Option<ResMut<CloudArchetypeGpu>>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };
    if !extracted.active {
        gpu.ready = false;
        return;
    }
    let (Some(arr_h), Some(lut_h), Some(curl_h), Some(shape_h), Some(detail_h)) = (
        extracted.archetype_array.as_ref(),
        extracted.height_lut.as_ref(),
        extracted.curl_map.as_ref(),
        extracted.shape.as_ref(),
        extracted.detail.as_ref(),
    ) else {
        gpu.ready = false;
        return;
    };
    let (Some(arr_gpu), Some(lut_gpu), Some(curl_gpu), Some(shape_gpu), Some(detail_gpu)) = (
        gpu_images.get(arr_h.id()),
        gpu_images.get(lut_h.id()),
        gpu_images.get(curl_h.id()),
        gpu_images.get(shape_h.id()),
        gpu_images.get(detail_h.id()),
    ) else {
        gpu.ready = false;
        return;
    };

    gpu.uniform.set(extracted.uniform);
    gpu.uniform.write_buffer(&device, &queue);
    if let Some(buf) = gpu.uniform.buffer() {
        let key = (buf.id(), arr_h.id(), lut_h.id(), curl_h.id(), shape_h.id(), detail_h.id());
        if gpu.bind_group.as_ref().is_none_or(|(k, _)| *k != key) {
            let layout = cache.get_bind_group_layout(&gpu.layout);
            if let Some(binding) = gpu.uniform.binding() {
                let bg = device.create_bind_group(
                    "nvf_cloud_archetype_bg",
                    &layout,
                    &BindGroupEntries::sequential((
                        binding,
                        &arr_gpu.texture_view,
                        &lut_gpu.texture_view,
                        &curl_gpu.texture_view,
                        &gpu.repeat_sampler,
                        &gpu.clamp_sampler,
                        &shape_gpu.texture_view,
                        &detail_gpu.texture_view,
                        &gpu.shadow_a_view,
                    )),
                );
                gpu.bind_group = Some((key, bg));
            }
        }
        let shadow_key = (buf.id(), arr_gpu.texture_view.id(), lut_gpu.texture_view.id());
        if gpu.shadow_march_bg.as_ref().is_none_or(|(k, _)| *k != shadow_key) {
            let march_layout = cache.get_bind_group_layout(&gpu.shadow_march_layout);
            if let Some(binding) = gpu.uniform.binding() {
                let march_bg = device.create_bind_group(
                    "nvf_cloud_shadow_march_bg",
                    &march_layout,
                    &BindGroupEntries::sequential((
                        binding,
                        &arr_gpu.texture_view,
                        &lut_gpu.texture_view,
                        &gpu.repeat_sampler,
                        &gpu.clamp_sampler,
                        &gpu.shadow_a_view,
                    )),
                );
                gpu.shadow_march_bg = Some((shadow_key, march_bg));
                gpu.last_shadow_key = None;
            }
        }
        if gpu.shadow_blur_h_bg.is_none() || gpu.shadow_blur_v_bg.is_none() {
            let blur_layout = cache.get_bind_group_layout(&gpu.shadow_blur_layout);
            gpu.shadow_blur_h_bg = Some(device.create_bind_group(
                "nvf_cloud_shadow_blur_h_bg",
                &blur_layout,
                &BindGroupEntries::with_indices(((6, &gpu.shadow_a_view), (7, &gpu.shadow_b_view))),
            ));
            gpu.shadow_blur_v_bg = Some(device.create_bind_group(
                "nvf_cloud_shadow_blur_v_bg",
                &blur_layout,
                &BindGroupEntries::with_indices(((6, &gpu.shadow_b_view), (7, &gpu.shadow_a_view))),
            ));
        }
        gpu.ready = gpu.bind_group.is_some();
    }
}

/// The field is world-anchored (it depends on canonical map-UV uniform terms alone, not on the
/// view or cloud drift `map_xform.xy`), so it is computed at most once a frame and skipped when
/// its quantized [`ShadowFieldKey`] is unchanged since the last dispatch. Under [`MIN_DRAWN_AMOUNT`]
/// nothing reads it (the march and cloud_ibl.wesl return before sampling it), so nothing is computed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_cloud_shadow_field(
    extracted: Res<ExtractedCloudArchetype>,
    mut gpu: Option<ResMut<CloudArchetypeGpu>>,
    cache: Res<PipelineCache>,
    frame: Res<bevy::diagnostic::FrameCount>,
    mut computed: Local<Option<u32>>,
    mut ctx: RenderContext,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };
    if !extracted.active || !gpu.ready || *computed == Some(frame.0) || !drawn_amount(extracted.uniform.map_xform.w) {
        return;
    }
    let (Some(arr_h), Some(lut_h)) = (extracted.archetype_array.as_ref(), extracted.height_lut.as_ref()) else {
        return;
    };
    let (Some(p_march), Some(p_bh), Some(p_bv)) = (
        cache.get_compute_pipeline(gpu.shadow_march_pipeline),
        cache.get_compute_pipeline(gpu.shadow_blur_h_pipeline),
        cache.get_compute_pipeline(gpu.shadow_blur_v_pipeline),
    ) else {
        return;
    };
    let (Some((_, march_bg)), Some(blur_h_bg), Some(blur_v_bg)) = (
        gpu.shadow_march_bg.as_ref(),
        gpu.shadow_blur_h_bg.as_ref(),
        gpu.shadow_blur_v_bg.as_ref(),
    ) else {
        return;
    };
    let key = ShadowFieldKey::from_uniform(&extracted.uniform, arr_h.id(), lut_h.id());
    if gpu.last_shadow_key == Some(key) {
        *computed = Some(frame.0);
        return;
    }

    let wg = SHADOW_FIELD_SIZE.div_ceil(8);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
        label: Some("nvf_cloud_shadow_field"),
        timestamp_writes: None,
    });
    let span = diagnostics.time_span(&mut pass, "nvf_cloud_shadow_field");
    pass.set_pipeline(p_march);
    pass.set_bind_group(0, march_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    pass.set_pipeline(p_bh);
    pass.set_bind_group(0, blur_h_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    pass.set_pipeline(p_bv);
    pass.set_bind_group(0, blur_v_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    span.end(&mut pass);
    gpu.last_shadow_key = Some(key);
    *computed = Some(frame.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer_mip0_stride() -> usize {
        (0..ARCHETYPE_MIPS)
            .map(|m| ((ARCHETYPE_SIZE >> m).max(1) * (ARCHETYPE_SIZE >> m).max(1) * 4) as usize)
            .sum()
    }

    /// #4727 part B: the Cloud height row's Default (no raise) gives the slab's base, its height
    /// over the ground reference and the bend's radius exactly as before the row, and the
    /// archetype ground map's plane with them; a raise moves the base and the shadows' plane
    /// together and keeps the bend meeting the reference's horizontal at the same distance.
    #[test]
    fn the_default_cloud_height_keeps_the_plane_of_before_bit_for_bit() {
        let above = crate::cloud_shadows::PLANE_ABOVE_GROUND;
        let default_raise = crate::cloud_height::raise_for(crate::cloud_height::CHOICES[0].1, above);
        for cover_plane in [26_144.0f32, 20_000.0, 0.0, -3_104.0, 41_983.7] {
            for lift in [0.0f32, FAIR_ALTITUDE_LIFT, 1_234.5, -STORM_DROP, FAIR_ALTITUDE_LIFT * 0.37 - STORM_DROP * 0.6] {
                let p = archetype_plane(cover_plane, above, lift, default_raise);
                // The expressions of update_cloud_archetype_uniform before the row.
                let old_plane = cover_plane + lift;
                let old_above = (above + lift).max(1_000.0);
                let horizon_bend = 420_000.0f32;
                let old_radius = (horizon_bend * horizon_bend) / (2.0 * old_above);
                assert_eq!(p.plane_height.to_bits(), old_plane.to_bits(), "base at {cover_plane}, lift {lift}");
                assert_eq!(p.above_ground.to_bits(), old_above.to_bits(), "height at {cover_plane}, lift {lift}");
                assert_eq!(p.shell_radius.to_bits(), old_radius.to_bits(), "radius at {cover_plane}, lift {lift}");
                // The shadow override's `base_plane + total_lift` before the row.
                let shadow = crate::cloud_shadows::archetype_shadow_plane(cover_plane, lift, default_raise);
                assert_eq!(shadow.to_bits(), (cover_plane + lift).to_bits(), "shadow plane at {cover_plane}, lift {lift}");
            }
        }
        for (_, factor) in crate::cloud_height::CHOICES {
            let raise = crate::cloud_height::raise_for(factor, above);
            let p = archetype_plane(26_144.0, above, FAIR_ALTITUDE_LIFT, raise);
            assert_eq!(p.plane_height, crate::cloud_shadows::archetype_shadow_plane(26_144.0, FAIR_ALTITUDE_LIFT, raise), "x{factor}: the shadows under their clouds");
            assert!((p.above_ground - (factor * above + FAIR_ALTITUDE_LIFT)).abs() < 0.5, "x{factor}: the lift stays an offset over the raised base");
            // A horizontal ray from the reference meets the bent base at the bend's distance.
            let meet = (2.0 * p.shell_radius * p.above_ground).sqrt();
            assert!((meet - ARCHETYPE_HORIZON_BEND).abs() < 1.0, "x{factor}: the base meets the horizontal at {meet}");
        }
    }

    #[test]
    fn bake_is_deterministic_and_covers_expected_channel_ranges() {
        let a = bake_all();
        let b = bake_all();
        assert_eq!(a.archetype_array_bytes, b.archetype_array_bytes);
        assert_eq!(a.height_lut_bytes, b.height_lut_bytes);
        assert_eq!(a.curl_bytes, b.curl_bytes);

        let stride = layer_mip0_stride();
        assert_eq!(a.archetype_array_bytes.len(), stride * ARCHETYPE_COUNT as usize);

        // The overcast and storm layers keep a baked coverage.
        let mean_cov = |layer: usize| -> f32 {
            let base = layer * stride;
            let px = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
            let sum: u64 = (0..px).map(|i| a.archetype_array_bytes[base + i * 4] as u64).sum();
            sum as f32 / (px as f32 * 255.0)
        };
        let overcast = mean_cov(2);
        let storm = mean_cov(3);
        assert!(overcast > 0.55 && overcast < 0.96, "overcast coverage {overcast:.3} keeps glowing breaks");
        assert!(storm > 0.55, "storm coverage {storm:.3}");

        // Every layer tiles: the step across the map's edge (u = 0/1 and v = 0/1) is no larger
        // than the largest step between two neighbouring texels inside the map.
        let side = ARCHETYPE_SIZE as usize;
        for layer in 0..ARCHETYPE_COUNT as usize {
            let base = layer * stride;
            let r = |x: usize, y: usize| a.archetype_array_bytes[base + (y * side + x) * 4] as i32;
            let mut inside = 0i32;
            let mut edge = 0i32;
            for i in 0..side {
                for j in 0..side - 1 {
                    inside = inside.max((r(j, i) - r(j + 1, i)).abs()).max((r(i, j) - r(i, j + 1)).abs());
                }
                edge = edge.max((r(0, i) - r(side - 1, i)).abs()).max((r(i, 0) - r(i, side - 1)).abs());
            }
            assert!(edge <= inside + 2, "layer {layer}: step {edge} across the tile edge, {inside} inside");
            if layer >= 2 {
                assert!(edge < 48, "layer {layer} tile edge jump {edge} too large");
            }
        }
    }

    /// The fair and broken layers' P and V are percentiles: the share of a map at or above byte
    /// `b` is `(255.5 - b) / 255` (the dither spreads a value over two neighbouring bytes), so a
    /// threshold `t` leaves `1 - t` of the area above it.
    #[test]
    fn the_area_above_a_threshold_is_one_minus_the_threshold() {
        let baked = bake_all();
        let stride = layer_mip0_stride();
        let px = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
        for layer in 0..2usize {
            for (channel, name) in [(0usize, "P"), (1, "V")] {
                for b in [26u8, 51, 89, 128, 166, 204, 230] {
                    let t = (f32::from(b) - 0.5) / 255.0;
                    let above = (0..px).filter(|i| baked.archetype_array_bytes[layer * stride + i * 4 + channel] >= b).count();
                    let share = above as f32 / px as f32;
                    assert!((share - (1.0 - t)).abs() < 0.004, "layer {layer} {name}: {share:.4} of the map above t = {t:.4}");
                }
            }
        }
    }

    /// The threshold follows the cloud amount, and the ground shadow map is cut with it: the
    /// shaded share of a fair sky's map is the share above the threshold, less the thin rim the
    /// shader's coverage floor leaves open.
    #[test]
    fn the_shadow_map_shades_what_the_threshold_covers() {
        let fair = [1.0, 0.0, 0.0, 0.0];
        // 1 - amount x K_LOSS: 1 - 0.25 x 1.18 and 1 - 0.40 x 1.62.
        assert!((shape_params(fair, 0.25).t - 0.705).abs() < 1e-5, "{:?}", shape_params(fair, 0.25));
        assert!((shape_params([0.0, 1.0, 0.0, 0.0], 0.40).t - 0.352).abs() < 1e-5);
        assert!((shape_params(fair, 0.90).t - 0.05).abs() < 1e-5, "the cut never passes the whole map");
        let mut last = 1.0f32;
        for i in 0..=20 {
            let t = shape_params(fair, i as f32 / 20.0).t;
            assert!((0.0..1.0).contains(&t) && t <= last, "the threshold falls as the amount rises: {t} after {last}");
            last = t;
        }
        // Weights without a fair or broken share still give finite constants.
        assert_eq!(shape_params([0.0, 0.0, 1.0, 0.0], 0.8).window, 0.30);

        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        for amount in [0.15f32, 0.30, 0.50] {
            let shape = shape_params(fair, amount);
            let map = cpu.compose_shadow_map(fair, amount);
            let shaded = map.iter().filter(|&&t| t < 255).count() as f32 / map.len() as f32;
            let above = 1.0 - shape.t;
            // The thinnest coverage casts no shade (the floor under 0.10 of it): about
            // 0.11 x window of the map, 0.033 with the wide ramp.
            assert!(shaded > above - 0.045 && shaded < above, "amount {amount}: {shaded:.4} shaded, {above:.4} above the threshold");
        }
    }

    #[test]
    fn low_cover_clear_weather_preserves_cumulus_core_headroom() {
        let fair = [1.0, 0.0, 0.0, 0.0];
        for amount in [0.05f32, 0.08, 0.12, 0.20, 0.30] {
            let s = shape_params(fair, amount);
            let peak_d_cap = (1.0 - s.t) / s.window;
            assert!(
                peak_d_cap >= 1.15,
                "amount {amount}: peak d_cap {peak_d_cap:.3} (t={:.3}, window={:.3}) must clear the 3D shape carve",
                s.t,
                s.window
            );
        }
        // High cover keeps the original 0.30 window untouched.
        assert_eq!(shape_params(fair, 0.40).window, 0.30);
    }

    /// The exponential remap for the fair layer (4.8 stops, core 0.00190 per unit, a mean free
    /// path of about 530 units): the thinnest density is about a twenty-eighth of the core's
    /// (2^-4.8), the core is whole, and nowhere is the mean free path shorter than a march step
    /// in a cloud.
    #[test]
    fn the_mantle_is_an_even_gradient_of_optical_depth() {
        let fair = shape_params([1.0, 0.0, 0.0, 0.0], 0.25);
        assert_eq!((fair.stops, fair.carve), (4.8, 0.85));
        let core = 0.00190f32;
        let table = [(0.10, 0.000095), (0.30, 0.000185), (0.50, 0.000360), (0.70, 0.000701), (0.85, 0.001153), (1.0, 0.00190)];
        for (s, want) in table {
            let got = core * mantle_extinction(s, fair.stops);
            assert!((got / want - 1.0).abs() < 0.02, "s {s}: {got} against {want}");
        }
        assert_eq!(mantle_extinction(0.0, fair.stops), 0.0);
        // Equal steps of s, equal factors (above the ease at the thin end).
        let step = |s: f32| mantle_extinction(s + 0.2, fair.stops) / mantle_extinction(s, fair.stops);
        assert!((step(0.2) / step(0.6) - 1.0).abs() < 1e-4);
        // 4.8 stops: ~28x dynamic range from thinnest wisp to solid core.
        let ratio = mantle_extinction(1.0, fair.stops) / (-fair.stops).exp2();
        assert!((25.0..30.0).contains(&ratio), "{ratio}");
        // The regime: the core's mean free path is hundreds of units, far over the 110 units
        // at which every cloud drew as a solid.
        assert!((480.0..900.0).contains(&(1.0 / core)));
    }

    /// The fair and broken rows of the height LUT: the raise starts at 0, never falls on the
    /// stratus and cumulus rows and ends at 1 on all four (every column closes); the softness
    /// is larger at the base than at mid-height; the overcast and storm rows are in place.
    #[test]
    fn the_cell_rows_of_the_height_lut_raise_the_threshold_to_the_top() {
        let lut = bake_height_lut();
        assert_eq!(lut.len(), (HEIGHT_LUT_W * HEIGHT_LUT_H * 4) as usize);
        let w = HEIGHT_LUT_W as usize;
        let at = |row: usize, x: usize, c: usize| lut[(row * w + x) * 4 + c];
        for row in 4..8 {
            assert_eq!(at(row, 0, 0), 0, "row {row} is widest at its base");
            assert_eq!(at(row, w - 1, 0), 255, "row {row} closes at its top");
            if row < 7 {
                assert!((1..w).all(|x| at(row, x, 0) >= at(row, x - 1, 0)), "row {row} rises");
                assert!(at(row, 2, 1) > at(row, w / 2, 1), "row {row}: torn base, firm crown");
            }
        }
        // The deck rows still hold a density envelope: empty at the base, full in the body.
        assert!(at(0, 0, 0) < 8 && at(0, w / 4, 0) > 240);
        assert!(at(3, 0, 0) < 8 && at(3, w / 2, 0) > 240);
    }

    #[test]
    fn archetype_weights_are_normalized_and_follow_wthr_metrics() {
        for class in [0u8, 1, 2, 4, 6] {
            for i in 0..=10 {
                let a = i as f32 / 10.0;
                let w = archetype_weights(a, class);
                let sum: f32 = w.iter().sum();
                assert!((sum - 1.0).abs() < 1e-5, "class={class} a={a} sum={sum}");
                assert!(w.iter().all(|&x| (0.0..=1.0).contains(&x)));
            }
        }
        let clear = archetype_weights(0.25, 1);
        assert!(clear[0] > 0.85, "pleasant clear dominates Fair Desert: {clear:?}");
        let overcast = archetype_weights(0.88, 2);
        assert!(overcast[2] > 0.85, "cloudy high cover dominates Stratified Overcast: {overcast:?}");
        let storm = archetype_weights(0.75, 4);
        assert!(storm[3] > 0.40, "rainy weather brings in Storm Anvil: {storm:?}");
    }

    #[test]
    fn march_shader_is_valid_wgsl_and_uniform_is_36_vec4() {
        use bevy::render::render_resource::ShaderSize;
        use wgpu::naga;
        assert_eq!(CloudArchetypeUniform::SHADER_SIZE.get(), 36 * 16);
        for (name, source) in [
            ("cloud_archetype_march.wesl", include_str!("cloud_archetype_march.wesl")),
            ("cloud_shadow_field.wesl", include_str!("cloud_shadow_field.wesl")),
        ] {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    /// #6469 slice 1a: the clouds' own air (the far clouds' haze, the sunbeams below the deck and
    /// the mirror's far haze) is read from the air's description through `ArchAir`, which
    /// medium_trace.wesl builds from the aerial uniform at both of the march's calls; none of
    /// the beams' old literals is left in the march.
    #[test]
    fn the_clouds_air_comes_from_the_air_description() {
        let march = include_str!("cloud_archetype_march.wesl").replace('\r', "");
        for gone in ["1.15e-6", "h_cam / 28000.0", "min(arch_hg(cos_t, 0.72), 9.0)", "arch_sky_horizon * (1.0 - out_trans)", "nvf_archetype_horizon_colour"] {
            assert!(!march.contains(gone), "march: {gone} left");
        }
        for line in [
            "struct ArchAir {\n    haze: vec4<f32>,\n    beam: vec4<f32>,\n    sun: vec4<f32>,\n}",
            "    sky_preset: vec2<f32>,\n    air: ArchAir,\n) -> ArchCloudSample {",
            "let haze_col = nvf_archetype_air_haze(air, sky_preset) * (1.0 - out_trans);",
            "return arch_sky_grade(air.haze.rgb, sky_preset);",
            "let rho = exp(-h_cam / air.beam.y);",
            "let ray_tau = clamp((rho_sum / 8.0) * air_span * air.beam.x * cover_gate * elev_env, 0.0, air.beam.z);",
            "let phase_ray = min(arch_hg(cos_t, air.haze.w), air.beam.w) * smoothstep(0.10, 0.55, cos_t);",
            "let beam_sun = select(vc_arch.sun_color.rgb, air.sun.rgb, air.sun.w > 0.5);",
            "let l_air = beam_sun * (phase_ray * lit_frac * (1.0 - t_air) * 1.15 * beam_scale);",
        ] {
            assert!(march.contains(line), "march: {line}");
        }
        let trace = include_str!("medium_trace.wesl").replace('\r', "");
        assert!(trace.contains("return ArchAir(nvf_aerial.air_haze, nvf_aerial.air_beam, nvf_aerial.air_sun);"));
        assert_eq!(trace.matches("noise_sampler, nvf_aerial.preset.xy, medium_arch_air());").count(), 2, "both of the march's calls");
        assert!(trace.contains("nvf_archetype_air_haze(medium_arch_air(), nvf_aerial.preset.xy)"), "the mirror's far haze");
    }

    /// The defaults are the look tuned by eye from stills on 13 Dec 2026, key for key (every
    /// field named, so a key added later must be placed here too); the keys not in that look keep
    /// their off values; the global density stays 1.
    #[test]
    fn shipped_defaults_are_the_approved_look() {
        let approved = EdgeLab {
            // The fair and broken skies.
            carvevar: -0.45,
            shapewarp: 6000.0,
            shapemix: 0.6,
            shapescale: 0.45,
            feather: 0.5,
            vapour: 0.3,
            toe: 0.28,
            vardens: 1.0,
            varcarve: 1.0,
            varwarp: 0.8,
            varmix: 0.8,
            varsoft: 0.6,
            dayvar: 1.0,
            daylayout: 1.0,
            thinfade: 0.6,
            thinstart: 0.5,
            varsize: 0.7,
            tufts: 0.35,
            varflat: 0.6,
            fragments: 0.5,
            varheight: 1.0,
            high: 1.0,
            highscale: 1.0,
            highwisp: 0.5,
            // A lab key only: no visible difference in from-below sweeps, 13 Dec 2026.
            softshade: 0.0,
            // The rain and overcast deck.
            relief: 1.0,
            deckshade: 1.0,
            storm: 1.0,
            rainstorm: 1.0,
            lidcap: 1.0,
            deckfog: 1.0,
            underlight: 1.0,
            // The fair and broken edge fill against the hooked tufts seen from below ("full edge
            // fill", 14 Dec 2026).
            fringe: 1.0,
            overhaze: 0.0,
            // The high layer's cells as separate flakes seen from below (14 Dec 2026).
            highbreak: 1.0,
        };
        assert_eq!(EdgeLab::SHIPPED, approved);
        let o = EdgeLab::OFF;
        assert_eq!((o.highscale, o.highwisp, o.thinstart), (approved.highscale, approved.highwisp, approved.thinstart));
        assert_eq!(CloudLab::shipped().edges, approved);
        assert_eq!(CloudLab::shipped().dens, 1.0);
    }

    /// The underside light by the sky's storm weight: 0.4 under a plain overcast (no rainy bit, no
    /// storm weight), 1.0 under a full storm or rain deck (the rainy bit at high cover, where
    /// `rainstorm` gives the storm all the weight), a straight line between; nothing with the key off.
    #[test]
    fn underlight_rule_runs_from_overcast_to_storm() {
        assert_eq!(under_light_rule(0.0), UNDER_LIGHT_OVERCAST);
        assert_eq!((UNDER_LIGHT_OVERCAST, UNDER_LIGHT_STORM), (0.4, 1.0));
        assert!((under_light_rule(1.0) - 1.0).abs() < 1e-6);
        assert!((under_light_rule(0.5) - 0.7).abs() < 1e-6);
        assert_eq!(under_light_rule(-1.0), under_light_rule(0.0));
        assert_eq!(under_light_rule(3.0), under_light_rule(1.0));
        let s = EdgeLab::SHIPPED;
        let overcast = archetype_weights_rain(0.95, 2, s.rainstorm);
        assert_eq!(overcast[3], 0.0, "{overcast:?}");
        assert_eq!(s.uniform_under_light(overcast[3]), 0.4);
        let rain = archetype_weights_rain(0.9, 4, s.rainstorm);
        assert!(rain[3] > 1.0 - 1e-5, "{rain:?}");
        assert!((s.uniform_under_light(rain[3]) - 1.0).abs() < 1e-5);
        assert!((0..=20).all(|i| EdgeLab::OFF.uniform_under_light(i as f32 / 20.0) == 0.0));
    }

    /// The ground map's key follows the sun's move of a raised cloud's shadow in half texels at the
    /// most raise: with the sun climbing at timescale 30 (15 degrees a game hour, 120 real seconds)
    /// the key turns about every 4 s at 20 degrees up and every 26 s at 60 (the old 1/512 steps: about
    /// every 1.1 s and 7 s), and not at all under a full deck (no raise shift is given there).
    #[test]
    fn ground_key_follows_the_sun_slowly() {
        let omega = std::f64::consts::TAU / 86_400.0 * 30.0;
        let changes = |elev_deg: f64, secs: f64| {
            let lab = |e: f64| GroundLab {
                l19: Vec4::new(1.0, 0.0, 0.0, 0.0),
                raise_shift: ground_raise_shift(Vec3::new(e.cos() as f32, e.sin() as f32, 0.0), slab_height(1.0)),
                ..GroundLab::default()
            };
            let (mut n, mut last) = (0, lab(elev_deg.to_radians()).key());
            for i in 1..=(secs * 4.0) as usize {
                let k = lab(elev_deg.to_radians() + omega * i as f64 * 0.25).key();
                n += usize::from(k != last);
                last = k;
            }
            n
        };
        // A minute of sun from 20 and from 60 degrees up (7.5 degrees): as many turns as half-texel
        // steps the shadow of the most raised cloud moves, cot(e) times the slab over the span.
        let expect = |e0: f64| {
            let k = f64::from(RAISE_KEY_STEPS) * f64::from(slab_height(1.0) / ARCHETYPE_WORLD_SPAN);
            let (a, b) = (e0.to_radians(), e0.to_radians() + omega * 60.0);
            k * (1.0 / a.tan() - 1.0 / b.tan())
        };
        for e0 in [20.0, 60.0] {
            let n = changes(e0, 60.0) as f64;
            assert!((n - expect(e0)).abs() <= 2.0, "{e0} degrees: {n} recomposes in 60 s, about {} expected", expect(e0));
        }
        // About 11 in that minute at 20 degrees (one per 5 s; 4 s at 20 degrees itself), about 2 at 60.
        assert!((9.0..=13.0).contains(&expect(20.0)) && (1.0..=3.5).contains(&expect(60.0)));
        // One step is at most half a texel of the shadow's move at the most raise.
        assert!((RAISE_SPAN / RAISE_KEY_STEPS - 0.5 / ARCHETYPE_SIZE as f32).abs() < 1e-9);
        // Every azimuth and the low sun (11.5 to 15 degrees up, where the shift is largest and the
        // light's rise is held at a sine of 0.2): a minute of sun turns the key no more often than
        // the shift's path crosses half-texel steps on each axis (plus one a step for rounding), and
        // under a full deck (no fair or broken weight) never, whatever the sun does.
        let on = Vec4::new(1.0, 0.0, 0.0, 0.0);
        let fair = [1.0f32, 0.0, 0.0, 0.0];
        for az in (0..360).step_by(30) {
            let a = (az as f64).to_radians();
            for e0 in [11.5f64, 13.0, 15.0, 20.0, 40.0, 60.0] {
                let sun = |e: f64| Vec3::new((e.cos() * a.cos()) as f32, e.sin() as f32, (e.cos() * a.sin()) as f32);
                let lab = |e: f64, w: [f32; 4]| GroundLab { l19: on, raise_shift: ground_raise_shift_for(on, w, sun(e)), ..GroundLab::default() };
                let (mut n, mut path) = (0usize, 0.0f32);
                let e = |i: usize| e0.to_radians() + omega * i as f64 * 0.25;
                let mut last = lab(e(0), fair);
                for i in 1..=240 {
                    let next = lab(e(i), fair);
                    n += usize::from(next.key() != last.key());
                    let d = (next.raise_shift - last.raise_shift).abs();
                    path += (d.x + d.y) * RAISE_KEY_STEPS;
                    last = next;
                }
                assert!(n as f32 <= path + 2.0, "azimuth {az}, {e0} degrees: {n} turns for {path} half-texel steps");
                let deck = |e: f64| lab(e, [0.0, 0.0, 0.4, 0.6]);
                assert_eq!(deck(e(0)).raise_shift, Vec2::ZERO, "no shift under a full deck");
                assert!((1..=240).all(|i| deck(e(i)).key() == deck(e(0)).key()), "the key holds under a full deck");
            }
        }
        // Without varheight no shift either.
        assert_eq!(ground_raise_shift_for(Vec4::ZERO, fair, Vec3::new(0.5, 0.3, 0.2).normalize()), Vec2::ZERO);
    }

    /// A build without the developer aids draws the shipped look whatever `NVF_CLOUD_LAB` says:
    /// the variable is read through `dev_aids::var` alone (`None` without a look in such a build),
    /// and with no text the lab is the shipped one exactly; with text the keys apply.
    #[test]
    fn shipped_build_ignores_the_cloud_lab_variable() {
        assert_eq!(cloud_lab_from(None), CloudLab::shipped());
        let src = include_str!("cloud_archetypes.rs");
        assert!(src.contains(&["crate::dev_aids::var(\"NVF_CLOUD", "_LAB\")"].concat()));
        // No read of the environment past `dev_aids` (dev_aids.rs `the_volumetric_aids_read_the_environment_here_only`
        // lists this file), and `dev_aids::var` looks only in a build with the aids.
        assert!(!src.contains(&["env", "::var"].concat()));
        assert!(src.contains(&["crate::dev_aids::var(\"NVF_PLAY_DEBUG_CLOUD", "_DAY\")"].concat()), "the forced cloud day too");
        assert!(include_str!("dev_aids.rs").contains(&["if ON { std::env", "::var(name).ok() } else { None }"].concat()));
        assert_eq!(cloud_lab_from(Some("toe=0.1,storm=1")).edges, EdgeLab { toe: 0.1, storm: 1.0, ..EdgeLab::SHIPPED });
    }

    /// The lab's values with no `NVF_CLOUD_LAB`: the shipped look, value for value; and the edge
    /// and variety terms at their off values ([`EdgeLab::OFF`]) give the values that change nothing.
    #[test]
    fn cloud_lab_without_a_lab_is_the_shipped_look() {
        assert_eq!(CloudLab::shipped().edges, EdgeLab::SHIPPED);
        let lab = CloudLab { edges: EdgeLab::OFF, ..CloudLab::shipped() };
        assert_eq!((lab.dens, lab.stops, lab.window, lab.carve, lab.thr), (1.0, None, None, None, 0.0));
        assert_eq!((lab.bodywarp, lab.detmip, lab.sunset, lab.night, lab.overcast, lab.flash), (0.06, -1.0, 1.0, 1.0, 1.0, 0.0));
        assert_eq!(lab.fadecurve, 1.0, "the shaped weather fade (#5492)");
        assert_eq!(lab.lab0, [2.0, 0.0, 1.0, 0.30]);
        assert_eq!(lab.lab1, [1.0, 0.80, 1.25, 0.30]);
        assert_eq!(lab.lab2, [0.55, 1.0, 0.45, -1.0]);
        assert_eq!(lab.lab3, [0.80, 0.22, 0.385, 12.0]);
        assert_eq!(lab.lab4, [1.0, 0.90, 1.4, 1.0]);
        assert_eq!(lab.lab5, [0.6, 0.18, 0.70, 1.0]);
        assert_eq!(lab.lab6, [0.0, 1.0, 1.0, 2.4]);
        assert_eq!(lab.lab7, [0.08, 0.06, 0.24, 0.62]);
        // Depth from below at half strength (14 Dec 2026): the look before it with the lab string
        // it was chosen as is the shipped look now, value for value.
        let mut before = CloudLab::shipped();
        (before.lab0[3], before.lab3[2], before.lab5[1], before.lab4[2], before.lab7[3]) = (0.24, 0.45, 0.0, 2.0, 0.72);
        before.apply("att=0.30,w1=0.385,ambk=0.18,ground=1.4,edgebot=0.62");
        assert_eq!(before, CloudLab::shipped());
        assert_eq!(lab.lab8, [1.4, 0.85, 1.0, 0.25]);
        // The composed uniform slots: every term off, the toe the shader's old 0.10, every
        // per-cloud range 0 (the shaders then skip the hash and read the centre values).
        assert_eq!(
            lab.edges.uniform(),
            [Vec4::new(0.0, 0.0, 0.10, 0.0), Vec4::ZERO, Vec4::new(0.0, 0.43, 0.0, 0.0), Vec4::ZERO]
        );
        assert_eq!(lab.edges.uniform_cloud(lab.dens), Vec4::ZERO);
        assert_eq!(day_deal_terms(12.5, lab.edges.dayvar), Vec4::ZERO);
        assert_eq!(lab.edges.uniform_thin().x, 0.0);
        assert_eq!(lab.edges.uniform_form(), Vec4::ZERO);
        assert_eq!(lab.edges.uniform_deck(), Vec4::ZERO);
    }

    /// `CloudLab::apply` reads every key it names into its own value (each key set alone to a
    /// value no default has), the table lists every arm of `apply`, keys it does not name and
    /// values that do not parse change nothing, and out-of-range values are held to their ranges
    /// in the uniform.
    #[test]
    fn cloud_lab_reads_every_key() {
        type Get = fn(&CloudLab) -> Option<f32>;
        let keys: &[(&str, Get)] = &[
            ("dens", |l| Some(l.dens)),
            ("stops", |l| l.stops),
            ("window", |l| l.window),
            ("carve", |l| l.carve),
            ("light", |l| Some(l.lab0[0])),
            ("edge", |l| Some(l.lab0[1])),
            ("reach", |l| Some(l.lab0[2])),
            ("att", |l| Some(l.lab0[3])),
            ("detail", |l| Some(l.lab1[0])),
            ("amb", |l| Some(l.lab1[1])),
            ("sun", |l| Some(l.lab1[2])),
            ("bend", |l| Some(l.lab1[3])),
            ("back", |l| Some(l.lab2[0])),
            ("upreach", |l| Some(l.lab2[1])),
            ("wispamp", |l| Some(l.lab2[2])),
            ("aofloor", |l| Some(l.lab2[3])),
            ("thr", |l| Some(l.thr)),
            ("g0", |l| Some(l.lab3[0])),
            ("g1", |l| Some(l.lab3[1])),
            ("w1", |l| Some(l.lab3[2])),
            ("cap", |l| Some(l.lab3[3])),
            ("zen", |l| Some(l.lab4[0])),
            ("ring", |l| Some(l.lab4[1])),
            ("ground", |l| Some(l.lab4[2])),
            ("veil", |l| Some(l.lab4[3])),
            ("step", |l| Some(l.lab5[0])),
            ("ambk", |l| Some(l.lab5[1])),
            ("rescale", |l| Some(l.lab5[2])),
            ("cirgain", |l| Some(l.lab5[3])),
            ("cirmip", |l| Some(l.lab6[0])),
            ("cirbend", |l| Some(l.lab6[1])),
            ("shadow", |l| Some(l.lab6[2])),
            ("billow", |l| Some(l.lab6[3])),
            ("att2", |l| Some(l.lab7[0])),
            ("w2", |l| Some(l.lab7[1])),
            ("edgetop", |l| Some(l.lab7[2])),
            ("edgebot", |l| Some(l.lab7[3])),
            ("tower", |l| Some(l.lab8[0])),
            ("yshape", |l| Some(l.lab8[1])),
            ("phase", |l| Some(l.lab8[2])),
            ("farhaze", |l| Some(l.lab8[3])),
            ("bodywarp", |l| Some(l.bodywarp)),
            ("detmip", |l| Some(l.detmip)),
            ("sunset", |l| Some(l.sunset)),
            ("night", |l| Some(l.night)),
            ("overcast", |l| Some(l.overcast)),
            ("flash", |l| Some(l.flash)),
            ("fadecurve", |l| Some(l.fadecurve)),
            ("feather", |l| Some(l.edges.feather)),
            ("vapour", |l| Some(l.edges.vapour)),
            ("toe", |l| Some(l.edges.toe)),
            ("carvevar", |l| Some(l.edges.carvevar)),
            ("shapewarp", |l| Some(l.edges.shapewarp)),
            ("shapemix", |l| Some(l.edges.shapemix)),
            ("shapescale", |l| Some(l.edges.shapescale)),
            ("varsoft", |l| Some(l.edges.varsoft)),
            ("vardens", |l| Some(l.edges.vardens)),
            ("varcarve", |l| Some(l.edges.varcarve)),
            ("varwarp", |l| Some(l.edges.varwarp)),
            ("varmix", |l| Some(l.edges.varmix)),
            ("dayvar", |l| Some(l.edges.dayvar)),
            ("daylayout", |l| Some(l.edges.daylayout)),
            ("thinfade", |l| Some(l.edges.thinfade)),
            ("thinstart", |l| Some(l.edges.thinstart)),
            ("varsize", |l| Some(l.edges.varsize)),
            ("tufts", |l| Some(l.edges.tufts)),
            ("varflat", |l| Some(l.edges.varflat)),
            ("fragments", |l| Some(l.edges.fragments)),
            ("relief", |l| Some(l.edges.relief)),
            ("deckshade", |l| Some(l.edges.deckshade)),
            ("storm", |l| Some(l.edges.storm)),
            ("rainstorm", |l| Some(l.edges.rainstorm)),
            ("lidcap", |l| Some(l.edges.lidcap)),
            ("varheight", |l| Some(l.edges.varheight)),
            ("high", |l| Some(l.edges.high)),
            ("highscale", |l| Some(l.edges.highscale)),
            ("highwisp", |l| Some(l.edges.highwisp)),
            ("softshade", |l| Some(l.edges.softshade)),
            ("deckfog", |l| Some(l.edges.deckfog)),
            ("underlight", |l| Some(l.edges.underlight)),
            ("fringe", |l| Some(l.edges.fringe)),
            ("overhaze", |l| Some(l.edges.overhaze)),
            ("highbreak", |l| Some(l.edges.highbreak)),
        ];
        let arms = include_str!("cloud_archetypes.rs").matches(&["\" => ", "lab."].concat()).count();
        assert_eq!(keys.len(), arms, "every arm of CloudLab::apply is in the table");
        let shipped = CloudLab::shipped();
        for &(key, get) in keys {
            let mut lab = shipped;
            lab.apply(&format!(" {key} = 0.123"));
            assert_eq!(get(&lab), Some(0.123), "{key}");
            assert_ne!(get(&shipped), Some(0.123), "{key}: no default is the test value");
            // Only that value moved.
            let mut back = lab;
            back.apply(&format!("{key}=x"));
            assert_eq!(back, lab, "{key}: a value that does not parse changes nothing");
        }
        let mut lab = shipped;
        lab.apply("bogus=3,edgewisp=0.6,varcell=9,,=");
        assert_eq!(lab, shipped, "keys not named change nothing (the dead edge keys among them)");
        // Out-of-range values are held to their ranges in the uniform.
        let mut wild = CloudLab::shipped();
        wild.apply("toe=0,vapour=9,carvevar=-5,shapescale=3,varsoft=4");
        let [l9, l10, l11, l12] = wild.edges.uniform();
        assert_eq!((l9.z, l9.y, l10.z, l11.y, l12.x), (0.02, 1.5, -0.8, 0.9, 1.0));
        assert_eq!((l9.w, l10.x, l10.y, l12.y, l12.z, l12.w), (0.0, 0.0, 0.0, 0.0, 0.0, 0.0), "the unused components stay 0");
        // deckfog: read, held to 0..1 in the uniform.
        let mut fog = CloudLab::shipped();
        fog.apply("deckfog=0.6");
        assert_eq!(fog.edges.uniform_deck_fog(), 0.6);
        fog.apply("deckfog=3");
        assert_eq!(fog.edges.uniform_deck_fog(), 1.0);
        // deckfog at 1 under a fog of 1,000..55,000 at power 0.55, a deck 26,000 units up
        // (medium_trace.wesl `medium_apply_aerial`, `DECK_FOG_DEPTH` 0.05, the weather's curve as
        // physical_aerial_lut.wesl reads it): the deck takes under 0.35 of the fog from 22 to 35
        // degrees up, land at the deck's distance 0.85 or more, the deck near the horizon most.
        assert!(include_str!("medium_trace.wesl").contains("const DECK_FOG_DEPTH: f32 = 0.05;"));
        let (near, far, power, deck) = (1_000.0f32, 55_000.0f32, 0.55f32, 26_000.0f32);
        let curve = |d: f32| ((d - near) / (far - near)).clamp(0.0, 1.0).powf(power);
        let deck_share = |deg: f32| {
            let y = deg.to_radians().sin();
            curve((0.05 * (far - near) / y.max(0.02)).min(deck / y))
        };
        for deg in [22.0f32, 35.0] {
            let land = curve(deck / deg.to_radians().sin());
            assert!(deck_share(deg) < 0.35 && land >= 0.85, "{deg}: {} {land}", deck_share(deg));
        }
        assert!(deck_share(5.0) > 0.65 && deck_share(1.0) > 0.99);
        // underlight: read as the gain on the storm-weight rule, held to 0..2 in the uniform.
        let mut under = CloudLab::shipped();
        under.apply("underlight=1.5");
        assert!((under.edges.uniform_under_light(1.0) - 1.5).abs() < 1e-6);
        assert!((under.edges.uniform_under_light(0.0) - 0.6).abs() < 1e-6);
        under.apply("underlight=9");
        assert_eq!(under.edges.uniform_under_light(1.0), 2.0);
        under.apply("underlight=0");
        assert_eq!(under.edges.uniform_under_light(1.0), 0.0);
        // fringe: read, held to 0..1 in the uniform, 0 at off, 1 shipped.
        let mut fr = CloudLab::shipped();
        assert_eq!(fr.edges.uniform_fringe(), 1.0);
        assert_eq!(EdgeLab::OFF.uniform_fringe(), 0.0);
        fr.apply("fringe=0.6");
        assert_eq!(fr.edges.uniform_fringe(), 0.6);
        fr.apply("fringe=3");
        assert_eq!(fr.edges.uniform_fringe(), 1.0);
        fr.apply("fringe=-1");
        assert_eq!(fr.edges.uniform_fringe(), 0.0);
        // overhaze: read, held to 0..1 in the uniform, 0 at off and shipped.
        let mut oh = CloudLab::shipped();
        assert_eq!(oh.edges.uniform_over_haze(), EdgeLab::OFF.uniform_over_haze());
        oh.apply("overhaze=0.6");
        assert_eq!(oh.edges.uniform_over_haze(), 0.6);
        oh.apply("overhaze=3");
        assert_eq!(oh.edges.uniform_over_haze(), 1.0);
        oh.apply("overhaze=-1");
        assert_eq!(oh.edges.uniform_over_haze(), 0.0);
        // highbreak: read, held to 0..1 in the uniform, 0 at off, 1 shipped.
        let mut hb = CloudLab::shipped();
        assert_eq!(hb.edges.uniform_high_break(), 1.0);
        assert_eq!(EdgeLab::OFF.uniform_high_break(), 0.0);
        hb.apply("highbreak=0.6");
        assert_eq!(hb.edges.uniform_high_break(), 0.6);
        hb.apply("highbreak=3");
        assert_eq!(hb.edges.uniform_high_break(), 1.0);
        hb.apply("highbreak=-1");
        assert_eq!(hb.edges.uniform_high_break(), 0.0);
    }

    /// The arithmetic of steps 3 to 5 of `arch_density_cells` as it was before the edge lab, for
    /// [`cell_extinction_share`] at [`EdgeLab::OFF`] to be held to.
    #[allow(clippy::too_many_arguments)]
    fn share_before_the_edge_lab(
        d_prof: f32,
        z_soft: f32,
        n_s: f32,
        carve: f32,
        detail: [f32; 4],
        wisp: f32,
        z_edge: f32,
        stops: f32,
        gain: f32,
        rescale: f32,
    ) -> f32 {
        let n_wisp = detail[0] + (detail[1] - detail[0]) * 0.45;
        let n_billow = detail[2] + (detail[3] - detail[2]) * 0.40;
        let c_s = carve * n_s;
        let s1 = ((d_prof - c_s) / (z_soft - c_s).max(0.15)).clamp(0.0, 1.0);
        if s1 <= 0.0 {
            return 0.0;
        }
        let f_bil = (0.5 + 0.8 * s1 - 1.2 * wisp).clamp(0.0, 1.0);
        let n_d = n_wisp + (n_billow - n_wisp) * f_bil;
        let c_d = (0.60 + 0.20 * wisp) * n_d * gain;
        let s2 = ((s1 - c_d) / (1.0 - rescale * c_d).max(0.25)).clamp(0.0, 1.0);
        let s3 = (s2 / z_edge.max(0.05)).clamp(0.0, 1.0);
        (-stops * (1.0 - s3)).exp2() * smoothstep(0.0, 0.10, s3)
    }

    #[test]
    fn edge_lab_at_off_values_changes_nothing() {
        let mut checked = 0u32;
        for d in 0..=12 {
            let d_prof = -0.2 + 0.1 * d as f32;
            for &z_soft in &[1.0f32, 1.4] {
                for n in 0..=6 {
                    let n_s = n as f32 / 6.0;
                    for &carve in &[0.75f32, 0.85] {
                        for detail in [[0.1f32, 0.3, 0.2, 0.6], [0.45, 0.5, 0.55, 0.4], [0.9, 0.7, 0.95, 0.3]] {
                            // Any cloud's own values: with every range at 0 they change nothing.
                            for cv in [[0.0f32; 3], [0.8, -0.6, 0.3], [-1.0, 1.0, -1.0]] {
                                for &wisp in &[0.0f32, 0.4, 1.0] {
                                    for &z_edge in &[0.24f32, 0.45, 0.72, 0.85] {
                                        for &regime in &[0.0f32, 0.5, 1.0] {
                                            // Any global density: `vardens` at 0 makes no floor.
                                            for &dens in &[1.0f32, 0.7] {
                                                let (stops, gain, rescale) = (4.8, 1.6, 0.70);
                                                let now = cell_extinction_share(
                                                    d_prof, z_soft, n_s, carve, detail, wisp, regime, z_edge, stops, gain, rescale,
                                                    &EdgeLab::OFF, dens, cv, [cv[2], cv[0], cv[1]],
                                                );
                                                let before = share_before_the_edge_lab(
                                                    d_prof, z_soft, n_s, carve, detail, wisp, z_edge, stops, gain, rescale,
                                                );
                                                assert!(now == before, "d {d_prof} n_s {n_s} wisp {wisp} z {z_edge}: {now} != {before}");
                                                checked += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 60_000);
        // The per-cloud body terms and the day keys at their off values: nothing moves.
        let s = EdgeLab::OFF;
        assert_eq!(s.uniform_cloud(1.0), Vec4::ZERO);
        assert_eq!(s.uniform_cloud(0.7), Vec4::ZERO);
        assert_eq!(s.uniform_thin(), Vec4::new(0.0, 0.5, 0.0, 0.0));
        assert!((0..=30).all(|i| thin_keep(s.uniform_thin(), -0.5 + 0.1 * i as f32) == 1.0));
        assert_eq!(s.uniform_form(), Vec4::ZERO);
        for cf in [[0.0f32; 3], [1.0, -1.0, 0.5], [-0.7, 0.2, -1.0]] {
            assert_eq!(cloud_form(s.uniform_form(), cf, cf[1]), [0.0, 1.0]);
        }
        assert!((0..=30).all(|i| { let d = -0.6 + 0.04 * i as f32; frag_cap(s.uniform_form(), d, 0.99) == d }));
        assert_eq!(cloud_body_terms(Vec4::new(0.6, 0.45, 0.0, 0.0), Vec4::ZERO, [0.9, -0.4, -1.0], 1.0), [1.0, -0.4, 1.0, 0.6]);
        for t in [0.0f64, 1.5, 7.9, 365.25, 10_000.75] {
            for dens in [1.0f32, 0.6, 0.8] {
                assert_eq!(s.on_day(dens, t), (s, dens), "day {t}");
            }
            assert_eq!(day_deal_terms(t, s.dayvar), Vec4::ZERO);
            assert_eq!(day_layout(t, s.daylayout), ([0.0; 2], [0.0; 2]));
            for (drift, secs) in [([0.0, 0.0], 0.0), ([0.25, -0.7], 123.4), ([3.1, 2.2], 98_765.4)] {
                assert_eq!(archetype_drift_uv_at(drift, secs, [0.0; 2]), archetype_drift_uv(drift, secs));
                assert_eq!(archetype_wind_at(drift, secs, [0.0; 2]), archetype_wind(drift, secs));
            }
        }
        // The deck keys at their off values: no relief, no lid, no scud, today's weights and lift.
        assert_eq!(s.uniform_deck(), Vec4::ZERO);
        for uv in [Vec2::ZERO, Vec2::new(0.3, 0.71), Vec2::new(0.99, 0.5)] {
            assert_eq!(deck_relief(s.uniform_deck(), uv), 0.0);
        }
        for rel in [-1.0f32, 0.0, 0.6] {
            assert_eq!(deck_terms(s.uniform_deck(), 0.95, rel), [0.0, 1.0, 1.0]);
        }
        for class in [0u8, 1, 2, 4, 6] {
            for i in 0..=20 {
                let a = i as f32 / 20.0;
                assert_eq!(archetype_weights_rain(a, class, s.rainstorm), archetype_weights(a, class));
            }
        }
        for w in [[1.0f32, 0.0, 0.0, 0.0], [0.1, 0.2, 0.3, 0.4], [0.0, 0.0, 0.5, 0.5]] {
            assert_eq!(cloud_lift(w, s.storm), fair_altitude_lift(w[0]));
        }
        // varheight at 0: no raise, the slab's own heights.
        assert_eq!(s.uniform_height(), Vec4::ZERO);
        for v in [1.0f32, -1.0, 0.3] {
            assert_eq!(cloud_raise(s.uniform_height(), [0.5, 0.5, 0.0, 0.0], v), 0.0);
        }
        // The high layer at 0: no terms, the cirrus veil as shipped, nothing read.
        for (upper, amount) in [(0.0f32, 0.3f32), (0.8, 0.1), (1.0, 1.0)] {
            assert_eq!(high_layer_terms(&s, upper, amount, Vec4::new(3.0, 5.0, 0.5, 0.0), 123.4), (Vec3::ZERO, Vec4::ZERO, Vec2::ZERO));
        }
        // deckfog at 0: the clouds' aerial perspective at their own distance, behind its switch.
        assert_eq!(s.uniform_deck_fog(), 0.0);
        // underlight at 0: the deck's light as the model gives it, behind its switch, at any
        // storm weight.
        assert!([0.0f32, 0.5, 1.0].iter().all(|&w| s.uniform_under_light(w) == 0.0));
        // fringe at 0: the outer edge band as it was, behind its switch.
        assert_eq!(s.uniform_fringe(), 0.0);
        // overhaze at 0: overhead clouds' aerial perspective as it was, behind its switch.
        assert_eq!(s.uniform_over_haze(), 0.0);
        // softshade at 0: the light tap a point, returned before the cone (`arch_light_tap_dist`).
        assert_eq!(s.uniform_soft_shade(), 0.0);
        // highbreak at 0: the high layer's cells by the old function, behind its switch.
        assert_eq!(s.uniform_high_break(), 0.0);
        // The rain shafts, the horizon band and the in-cloud glow are not shipped: gone from the
        // march, the uniform's lab21.zw the high layer's drift phase (#8209) and no lab22. The six edge keys left out of the look
        // are gone too, and the lattice's cells are a constant.
        let (march, field, ibl) =
            (include_str!("cloud_archetype_march.wesl"), include_str!("cloud_shadow_field.wesl"), include_str!("cloud_ibl.wesl"));
        for gone in ["arch_rain_shafts", "arch_horizon_light", "arch_flash_glow", "lab22", "lab13", "lab9.w", "lab10.x", "lab10.y", "lab12.y", "lab12.z", "lab12.w", "edge.wisp", "edge.ero", "edge.wmix", "edge.mean_w"] {
            for (name, src) in [("march", march), ("field", field), ("ibl", ibl)] {
                assert!(!src.contains(gone), "{name}: {gone}");
            }
        }
        // The march and the shadow field cut the same ramp (what naga cannot tell).
        for form in [
            "let carve_k = max(1.0 + vc_arch.lab10.z * mix(2.0 * regime - 1.0, edge.carve, vc_arch.lab14.y), 0.2);",
            "let s3 = clamp((s2raw + vapour * z_c) / (z_c * (1.0 + vapour)), 0.0, 1.0);",
            "z_edge = mix(max(z_edge, ARCH_EDGE_THIN), z_edge, smoothstep(0.0, edge.feather, s2));",
        ] {
            assert!(march.contains(form) && field.contains(form), "march and shadow field: {form}");
        }
    }

    /// The per-cloud block (hash, lattice, form, fragments, raise, edge terms) is the same text in
    /// the march and the shadow field, so a cloud and its shadow take the same values; the cloud IBL
    /// shares all of it but the edge terms (finer than its table's faces: it reads the body terms
    /// alone, `ibl_body_terms`, by the same expressions), and the march and the shadow field close
    /// an enlarged cloud's top and fade the vapour by the same lines.
    #[test]
    fn per_cloud_terms_are_shared() {
        let clean = |src: &'static str| src.replace('\r', "");
        let (march, field, ibl) =
            (clean(include_str!("cloud_archetype_march.wesl")), clean(include_str!("cloud_shadow_field.wesl")), clean(include_str!("cloud_ibl.wesl")));
        let block = |src: &str| -> String {
            let start = src.find("fn arch_hash3(").expect("arch_hash3");
            let end = start + src[start..].find("    return e;\n}\n").expect("end of arch_edge_terms");
            src[start..end].to_string()
        };
        let shared = |src: &str| -> String {
            let start = src.find("fn arch_hash3(").expect("arch_hash3");
            let raise = src.find("fn arch_cloud_raise(").expect("arch_cloud_raise");
            let end = raise + src[raise..].find("\n}\n").expect("its end");
            src[start..end].to_string()
        };
        assert_eq!(block(&march), block(&field));
        assert_eq!(shared(&march), shared(&ibl));
        assert!(!ibl.contains("fn arch_edge_terms("), "the cloud IBL reads the body terms alone");
        let body = |src: &str, name: &str| -> String {
            let start = src.find(name).expect(name);
            let s = &src[start..];
            s[s.find("    if any(vc_arch.lab14 != vec4<f32>(0.0)) {").expect("the body block")..].lines().take(4).collect::<Vec<_>>().join("\n")
        };
        assert_eq!(body(&march, "fn arch_edge_terms("), body(&ibl, "fn ibl_body_terms("), "the same body expressions");
        assert!(block(&march).contains("if all(vc_arch.lab12 == vec4<f32>(0.0)) {"), "the ranges at 0 skip the hash");
        for line in ["let close_k = select(0.0, max(-form.x, 0.0), d_cap0 > 0.0);", "- close_k * lut.r, 1.0);", "let vapour = edge.vapour * smoothstep(0.0, ARCH_VAPOUR_FADE, d_prof);", "const ARCH_VAPOUR_FADE: f32 = 0.1;"] {
            assert!(march.contains(line) && field.contains(line), "march and shadow field in step: {line}");
        }
    }

    /// The edge keys through the CPU mirror of the march's arithmetic (`cell_extinction_share`,
    /// `cloud_edge_terms`): `varsoft` moves each cloud's feather by up to 70 % and its toe by up to
    /// 50 %; the vapour reaches past the shape noise's cut and fades out at the profile's contour
    /// (`d_prof` 0) instead of stopping there; the feather leaves the core alone and changes the
    /// margin; a longer toe eases the thinnest density in more slowly. And the deck fog reaches both
    /// of the medium's entry points; the high layer's fibres are never moved across their own
    /// strands and its cells keep their round 1.10 / 1.05 stretch under a 600 by 150 warp.
    #[test]
    fn edge_keys_vapour_fade_and_shader_invariants() {
        let e = EdgeLab { feather: 0.5, vapour: 0.3, toe: 0.28, varsoft: 1.0, ..EdgeLab::OFF };
        let [l9, _, _, l12] = e.uniform();
        assert_eq!(cloud_edge_terms(l9, l12, [0.0; 3]), [0.5, 0.3, 0.28]);
        let [f_hi, v_hi, t_hi] = cloud_edge_terms(l9, l12, [1.0, 0.0, 0.0]);
        let [f_lo, v_lo, t_lo] = cloud_edge_terms(l9, l12, [-1.0, 0.0, 0.0]);
        assert!((f_hi - 0.85).abs() < 1e-6 && (f_lo - 0.15).abs() < 1e-6, "{f_hi} {f_lo}");
        assert!((t_hi - 0.42).abs() < 1e-6 && (t_lo - 0.14).abs() < 1e-6, "{t_hi} {t_lo}");
        assert_eq!((v_hi, v_lo), (0.3, 0.3), "the vapour is the same for every cloud");
        let share = |d: f32, n_s: f32, e: &EdgeLab| {
            cell_extinction_share(d, 1.0, n_s, 0.85, [0.3, 0.3, 0.4, 0.4], 0.1, 0.5, 0.45, 4.8, 1.6, 0.70, e, 1.0, [0.0; 3], [0.0; 3])
        };
        // The vapour without the detail's erosion (which would take the thinnest of it).
        let bare = |d: f32, n_s: f32, e: &EdgeLab| {
            cell_extinction_share(d, 1.0, n_s, 0.85, [0.0; 4], 0.1, 0.5, 0.45, 4.8, 1.6, 0.70, e, 1.0, [0.0; 3], [0.0; 3])
        };
        let vap = EdgeLab { vapour: 0.3, ..EdgeLab::OFF };
        // Past the cut (0.85 x 0.5 = 0.425) and more than a tenth of the profile in: vapour where
        // there was none.
        assert_eq!(bare(0.40, 0.5, &EdgeLab::OFF), 0.0);
        assert!(bare(0.40, 0.5, &vap) > 0.0);
        // Near the contour with the cut close to it (0.85 x 0.03): the vapour fades to nothing.
        assert!(bare(0.12, 0.03, &vap) > 0.0);
        assert!(bare(1e-4, 0.03, &vap) == 0.0 && bare(0.0, 0.03, &vap) == 0.0, "no step at d_prof 0");
        let mut last = 0.0;
        for i in 1..=40 {
            let s = bare(i as f32 * 0.0025, 0.03, &vap);
            assert!(s >= last - 1e-6, "rising from the contour: {s} after {last}");
            last = s;
        }
        // The feather: the core as it was, the margin changed.
        let feather = EdgeLab { feather: 0.5, ..EdgeLab::OFF };
        assert!((share(1.0, 0.3, &feather) - share(1.0, 0.3, &EdgeLab::OFF)).abs() < 1e-6);
        assert!((0..60).any(|i| { let d = 0.3 + 0.01 * i as f32; share(d, 0.3, &feather) != share(d, 0.3, &EdgeLab::OFF) }));
        // The toe: a longer one eases the thinnest density in more slowly.
        let toe = EdgeLab { toe: 0.28, ..EdgeLab::OFF };
        assert!((0..60).any(|i| { let d = 0.3 + 0.005 * i as f32; let (a, b) = (share(d, 0.3, &toe), share(d, 0.3, &EdgeLab::OFF)); b > 0.0 && a < b }));
        // The deck fog at both of the medium's entry points, for the archetype clouds only.
        let trace = include_str!("medium_trace.wesl");
        assert_eq!(trace.matches("select(0.0, nvf_archetype_deck_fog(), used_arch)").count(), 2);
        // The high layer: no across-strand displacement of the fibres (their across coordinates are
        // the raw ones, turned), and the cells' round stretch and warp at the cell end.
        let march = include_str!("cloud_archetype_march.wesl");
        for line in [
            "across_raw / s_f1 + 0.41);",
            "let across_f2 = -along_raw * 0.1132 + across_raw * 0.9936;",
            "let across_f3 = along_raw * 0.0958 + across_raw * 0.9954;",
            "const ARCH_HIGH_CELL_ROUND_COARSE: f32 = 1.10;",
            "const ARCH_HIGH_CELL_ROUND_FINE: f32 = 1.05;",
            "const ARCH_HIGH_CELL_SHEAR_ALONG: f32 = 600.0;",
            "const ARCH_HIGH_CELL_SHEAR_ACROSS: f32 = 150.0;",
            "/ (ARCH_HIGH_CELL_ROUND_COARSE * s_c1);",
            "/ (ARCH_HIGH_CELL_ROUND_FINE * s_c2);",
        ] {
            assert!(march.contains(line), "high layer: {line}");
        }
    }

    /// softshade: the medium-scale sun-ward light tap (1,400 units) reads the clouds at a footprint
    /// at least as wide as its own distance at 1, so its density, and the light it gives, cannot
    /// step within a few hundred units (the crisp lit-to-shaded curves inside a cloud seen from
    /// below); at 0, the shipped value (a lab key: no visible difference in from-below sweeps, 13
    /// Dec 2026), it is the point tap it was. The near detailed tap is untouched, and so
    /// is a full overcast or storm deck (the footprint goes by the fair and broken share).
    #[test]
    fn soft_shade_reads_the_light_tap_wide() {
        // Mirrors of cloud_archetype_march.wesl's level of detail: a footprint of `dist` times
        // ARCH_FOOT_PER_UNIT, the shape volume's texel ARCH_SHAPE_TEXEL, the maps' level from 220,000.
        let (foot_per_unit, shape_texel, cone) = (0.0032f32, 256.0f32, 1.0f32);
        let tap_dist = |dist: f32, sd: f32, soft: f32| {
            let c = cone * sd / foot_per_unit;
            (dist + sd) + ((dist + sd).max(c) - (dist + sd)) * soft
        };
        let march = include_str!("cloud_archetype_march.wesl").replace('\r', "");
        for line in [
            "const ARCH_SHAPE_TEXEL: f32 = 256.0;",
            "const ARCH_FOOT_PER_UNIT: f32 = 0.0032;",
            "const ARCH_TAP_CONE: f32 = 1.0;",
            "fn arch_light_tap_dist(dist: f32, sd: f32) -> f32 {",
            "    if vc_arch.pad13.x <= 0.0 {\n        return dist + sd;\n    }\n    let cone = ARCH_TAP_CONE * sd / ARCH_FOOT_PER_UNIT;",
            "return mix(dist + sd, max(dist + sd, cone), clamp(vc_arch.pad13.x, 0.0, 1.0) * (1.0 - arch_deck_share()));",
            "arch_sample_density(pos + ldir * sd1, cam_xz, arch_light_tap_dist(dist, sd1), false,",
            "arch_sample_density(pos + ldir * sd0, cam_xz, dist + sd0, true,",
        ] {
            assert!(march.contains(line), "{line}");
        }
        // Off (0, shipped): the early return above gives the point tap at the view's own level,
        // `dist + sd`, without working out the cone.
        assert_eq!(EdgeLab::SHIPPED.uniform_soft_shade(), 0.0);
        assert_eq!(EdgeLab::OFF.uniform_soft_shade(), 0.0);
        for dist in [0.0f32, 2_000.0, 20_000.0, 80_000.0, 300_000.0, 600_000.0] {
            // At 1: a footprint at least the tap's distance, so the shape volume is read at
            // texels of 1,400 units or more and the maps a level coarser, near or far.
            let foot = tap_dist(dist, 1_400.0, 1.0) * foot_per_unit;
            assert!(foot >= 1_400.0 - 1e-2, "{dist}: {foot}");
            assert!((foot / shape_texel).log2() >= 2.45 - 1e-3, "{dist}");
            assert!((tap_dist(dist, 1_400.0, 1.0) / 220_000.0).log2() >= 0.99, "{dist}");
            // Never finer than the view's own level.
            assert!(tap_dist(dist, 1_400.0, 1.0) >= dist + 1_400.0);
        }
    }

    /// fringe: shipped at 1 (the full edge fill against the hooked tufts seen from below), off at 0
    /// (the old path: `fringe_w` stays 0 and the old line runs, matching OFF's uniform packing),
    /// active in the outer edge band (`raw1` below 0.28, full at or below 0), not in the cloud body
    /// (`raw1 >= 0.28`: `fringe_w` is 0 there). In the band the wisp share of the fine read is
    /// replaced by a read 1.5 levels coarser (wisp and billow 50/50 about their means, contrast
    /// 1.35, curl kept at 0.45), so no mip-0 wisp sheet enters where the band is full; the fine
    /// read's billow still enters at the `f_bil` share (`live = mix(w_use, b_raw, f_bil)`), and
    /// where the band is full and `f_bil` is 0 the fine read is skipped. The far-mip mean is kept
    /// (`e == e_c == at_means`); the key clamps to 0..1 in `pad13.y`. The Rust mirror below is
    /// tied to the shader by the lines that carry its maths.
    #[test]
    fn fringe_replaces_outer_wisps_without_moving_body_or_mean() {
        let mut lab = CloudLab::shipped();
        assert_eq!(lab.edges.fringe, 1.0);
        assert_eq!(lab.edges.uniform_fringe(), 1.0);
        assert_eq!(EdgeLab::OFF.uniform_fringe(), 0.0);
        assert_eq!(EdgeLab::SHIPPED.uniform_fringe(), 1.0);
        let pad13_off = Vec4::new(EdgeLab::OFF.uniform_soft_shade(), EdgeLab::OFF.uniform_fringe(), 0.0, 0.0);
        assert_eq!(pad13_off, Vec4::ZERO);
        lab.apply("fringe=0.5");
        assert_eq!(lab.edges.fringe, 0.5);
        assert_eq!(lab.edges.uniform_fringe(), 0.5);
        lab.apply("fringe=2.5");
        assert_eq!(lab.edges.uniform_fringe(), 1.0);
        lab.apply("fringe=-0.5");
        assert_eq!(lab.edges.uniform_fringe(), 0.0);
        let march = include_str!("cloud_archetype_march.wesl").replace('\r', "");
        for line in [
            "const ARCH_DETAIL_WISP_MIX: f32 = 0.45;",
            "const ARCH_DETAIL_BILLOW_MIX: f32 = 0.40;",
            "const ARCH_FRINGE_LO: f32 = 0.0;",
            "const ARCH_FRINGE_HI: f32 = 0.28;",
            "const ARCH_FRINGE_MIP: f32 = 1.5;",
            "const ARCH_FRINGE_BILLOW: f32 = 0.50;",
            "const ARCH_FRINGE_CONTRAST: f32 = 1.35;",
            "const ARCH_FRINGE_CURL_KEEP: f32 = 0.45;",
            "let fringe: f32 = clamp(vc_arch.pad13.y, 0.0, 1.0);",
            // Off: `fringe_w` stays 0, the curl keeps its weight and the old line runs.
            "var fringe_w: f32 = 0.0;\n            if fringe > 0.0 {\n                fringe_w = fringe * (1.0 - smoothstep(ARCH_FRINGE_LO, ARCH_FRINGE_HI, raw1));\n                if fringe_w > 0.0 {\n                    body_keep = body_keep * mix(1.0, ARCH_FRINGE_CURL_KEEP, fringe_w);\n                }\n            }",
            "} else {\n                let e = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod);\n                live = mix(mix(e.r, e.g, ARCH_DETAIL_WISP_MIX), mix(e.b, e.a, ARCH_DETAIL_BILLOW_MIX), f_bil);\n            }",
            // The band: the mirror's maths, line by line.
            "if fringe_w > 0.0 {\n                let e_c: vec4<f32> = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod + ARCH_FRINGE_MIP);",
            "let w_c: f32 = mix(e_c.r, e_c.g, ARCH_DETAIL_WISP_MIX);",
            "let b_c: f32 = mix(e_c.b, e_c.a, ARCH_DETAIL_BILLOW_MIX);",
            "let delta_c: f32 = mix(w_c - vc_arch.carve.y, b_c - vc_arch.carve.z, ARCH_FRINGE_BILLOW);",
            "let w_fringe: f32 = clamp(vc_arch.carve.y + delta_c * ARCH_FRINGE_CONTRAST, 0.0, 1.0);",
            "if fringe_w >= 1.0 && f_bil <= 0.0 {\n                    live = w_fringe;\n                } else {\n                    let e = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod);",
            "let w_raw: f32 = mix(e.r, e.g, ARCH_DETAIL_WISP_MIX);",
            "let b_raw: f32 = mix(e.b, e.a, ARCH_DETAIL_BILLOW_MIX);",
            "let w_use: f32 = mix(w_raw, w_fringe, fringe_w);",
            "live = mix(w_use, b_raw, f_bil);",
        ] {
            assert!(march.contains(line), "{line}");
        }
        // The fine detail read: twice in the march's cells (the band's and the old path's), never
        // where the band is full and the billow share 0.
        assert_eq!(march.matches("pd * ARCH_INV_DETAIL, detail_lod);").count(), 2);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        // `live` and the curl's weight, as `arch_density_cells` forms them (the lines above), with
        // `means` the carve's wisp and billow means (carve.y, carve.z). The mirror takes the fine
        // read everywhere: where the shader skips it, the formula does not depend on it (below).
        let eval = |fringe: f32, raw1: f32, f_bil: f32, e: [f32; 4], e_c: [f32; 4], means: [f32; 2]| -> (f32, f32) {
            let fr = fringe.clamp(0.0, 1.0);
            let fw = if fr > 0.0 { fr * (1.0 - smoothstep(0.0, 0.28, raw1)) } else { 0.0 };
            let curl_k = if fw > 0.0 { lerp(1.0, 0.45, fw) } else { 1.0 };
            let live = if fw > 0.0 {
                let w_c = lerp(e_c[0], e_c[1], 0.45);
                let b_c = lerp(e_c[2], e_c[3], 0.40);
                let delta_c = lerp(w_c - means[0], b_c - means[1], 0.50);
                let w_fringe = (means[0] + delta_c * 1.35).clamp(0.0, 1.0);
                let w_raw = lerp(e[0], e[1], 0.45);
                let b_raw = lerp(e[2], e[3], 0.40);
                let w_use = lerp(w_raw, w_fringe, fw);
                lerp(w_use, b_raw, f_bil)
            } else {
                lerp(lerp(e[0], e[1], 0.45), lerp(e[2], e[3], 0.40), f_bil)
            };
            (live, curl_k)
        };
        let means = [0.30f32, 0.52];
        let sample_a = [0.02f32, 0.05, 0.14, 0.08];
        let sample_b = [0.85f32, 0.90, 0.84, 0.92];
        let coarse_a = [0.22f32, 0.28, 0.44, 0.48];
        let coarse_w_shift = [0.38f32, 0.34, 0.44, 0.48];
        let coarse_b_shift = [0.22f32, 0.28, 0.62, 0.58];
        // Where the band is full (raw1 <= 0) at fringe 1: no fine wisp enters, the curl damps to
        // 0.45, and both coarse fields move the edge (neither pure billow nor pure wisp). At f_bil 0
        // nothing of the fine read enters (so the shader skips it there); at a billow share its
        // billow does, by that share.
        for raw1 in [-0.25f32, -0.10, 0.0] {
            let (la, ca) = eval(1.0, raw1, 0.0, sample_a, coarse_a, means);
            let (lb, cb) = eval(1.0, raw1, 0.0, sample_b, coarse_a, means);
            assert!((la - lb).abs() < 1e-6, "no fine read at f_bil 0, raw1 {raw1}: {la} vs {lb}");
            assert!((ca - 0.45).abs() < 1e-6 && (cb - 0.45).abs() < 1e-6);
            let (lw, _) = eval(1.0, raw1, 0.0, sample_a, coarse_w_shift, means);
            let (lbi, _) = eval(1.0, raw1, 0.0, sample_a, coarse_b_shift, means);
            assert!(lw > la + 0.01 && lbi > la + 0.01, "both coarse fields move fringe: {la} -> {lw}, {lbi}");
            let (pa, _) = eval(1.0, raw1, 0.4, sample_a, coarse_a, means);
            let (pb, _) = eval(1.0, raw1, 0.4, sample_b, coarse_a, means);
            let billow_moved = 0.4 * (lerp(sample_b[2], sample_b[3], 0.40) - lerp(sample_a[2], sample_a[3], 0.40));
            assert!(((pb - pa) - billow_moved).abs() < 1e-5, "the fine billow by its share, raw1 {raw1}: {}", pb - pa);
        }
        // Far-mip limit (horizon view: detail averages to its means): exact mean preservation.
        let at_means = [means[0], means[0], means[1], means[1]];
        for raw1 in [-0.20f32, 0.0, 0.14, 0.40] {
            for f_bil in [0.0f32, 0.35, 1.0] {
                let (l1, _) = eval(1.0, raw1, f_bil, at_means, at_means, means);
                let (l0, _) = eval(0.0, raw1, f_bil, at_means, at_means, means);
                assert!((l1 - l0).abs() < 1e-6, "mean preserved at raw1 {raw1} f_bil {f_bil}: {l1} vs {l0}");
            }
        }
        // Intermediate fringe=0.5 blends smoothly between 0 and 1.
        let (l0, c0) = eval(0.0, -0.10, 0.0, sample_a, coarse_a, means);
        let (l5, c5) = eval(0.5, -0.10, 0.0, sample_a, coarse_a, means);
        let (l1, c1) = eval(1.0, -0.10, 0.0, sample_a, coarse_a, means);
        assert!((l5 - 0.5 * (l0 + l1)).abs() < 1e-6 && (c5 - 0.5 * (c0 + c1)).abs() < 1e-6);
    }

    /// overhaze: off at 0 (matching OFF's uniform packing in `pad13.z`), skipped for rays at or
    /// below `dir.y == 0.22` at every overhaze value (the gate line), taking the larger of its
    /// relief and `deckfog`'s (`max`, no stacking), so a deck whose own relief is at least
    /// `over_w` is unchanged while a partial deck's (deckfog is weighted by the deck's share)
    /// takes the overhaze's; reusing `DECK_FOG_DEPTH` to shorten overhead fair clouds' aerial
    /// distance from `dir.y` 0.22..0.55. The mirror is tied to medium_trace.wesl by its lines.
    #[test]
    fn overhaze_relieves_high_clouds_without_touching_horizon_or_decks() {
        let mut lab = CloudLab::shipped();
        assert_eq!(lab.edges.overhaze, 0.0);
        assert_eq!(lab.edges.uniform_over_haze(), EdgeLab::OFF.uniform_over_haze());
        assert_eq!(EdgeLab::OFF.uniform_over_haze(), 0.0);
        assert_eq!(EdgeLab::SHIPPED.uniform_over_haze(), 0.0);
        let pad13_off = Vec4::new(
            EdgeLab::OFF.uniform_soft_shade(),
            EdgeLab::OFF.uniform_fringe(),
            EdgeLab::OFF.uniform_over_haze(),
            0.0,
        );
        assert_eq!(pad13_off, Vec4::ZERO);
        lab.apply("overhaze=0.5");
        assert_eq!(lab.edges.overhaze, 0.5);
        assert_eq!(lab.edges.uniform_over_haze(), 0.5);
        lab.apply("overhaze=2.5");
        assert_eq!(lab.edges.uniform_over_haze(), 1.0);
        lab.apply("overhaze=-0.5");
        assert_eq!(lab.edges.uniform_over_haze(), 0.0);

        let march = include_str!("cloud_archetype_march.wesl");
        for line in [
            "fn nvf_archetype_over_haze() -> f32 {",
            "return clamp(vc_arch.pad13.z, 0.0, 1.0);",
        ] {
            assert!(march.contains(line), "march: {line}");
        }
        let trace = include_str!("medium_trace.wesl").replace('\r', "");
        for line in [
            "const DECK_FOG_DEPTH: f32 = 0.05;",
            "const OVER_HAZE_LO: f32 = 0.22;",
            "const OVER_HAZE_HI: f32 = 0.55;",
            // Off, or at or below OVER_HAZE_LO: `over_w` stays 0 and the old path runs.
            "var over_w: f32 = 0.0;\n    if over_haze > 0.0 && dir.y > OVER_HAZE_LO {",
            "over_w = over_haze * smoothstep(OVER_HAZE_LO, OVER_HAZE_HI, dir.y);",
            "let has_deck: bool = deck_fog > 0.0 && dir.y > 0.0;\n    if has_deck || over_w > 0.0 {",
            "let low_air: f32 = max(DECK_FOG_DEPTH * (fog_far - fog_near), 1.0);",
            "let d_low: f32 = min(s.hit_distance, low_air / max(dir.y, 0.02));",
            "relief = deck_fog * smoothstep(0.0, 0.02, dir.y);",
            "if over_w > 0.0 {\n            relief = max(relief, over_w);\n        }",
            "d_air = mix(s.hit_distance, d_low, relief);",
        ] {
            assert!(trace.contains(line), "trace: {line}");
        }
        assert_eq!(trace.matches("select(0.0, nvf_archetype_over_haze(), used_arch)").count(), 2);

        let eval_d_air = |hit_dist: f32, dir_y: f32, deck_fog: f32, over_haze: f32, fog_near: f32, fog_far: f32| -> f32 {
            let mut d_air = hit_dist;
            let mut over_w = 0.0f32;
            if over_haze > 0.0 && dir_y > 0.22 {
                over_w = over_haze * smoothstep(0.22, 0.55, dir_y);
            }
            let has_deck = deck_fog > 0.0 && dir_y > 0.0;
            if has_deck || over_w > 0.0 {
                let near = fog_near.max(0.0);
                let far = fog_far.max(near + 1.0);
                let low_air = (0.05 * (far - near)).max(1.0);
                let d_low = hit_dist.min(low_air / dir_y.max(0.02));
                let mut relief = 0.0f32;
                if has_deck {
                    relief = deck_fog * smoothstep(0.0, 0.02, dir_y);
                }
                if over_w > 0.0 {
                    relief = relief.max(over_w);
                }
                d_air = hit_dist + (d_low - hit_dist) * relief;
            }
            d_air
        };
        let fair_base = crate::cloud_shadows::PLANE_ABOVE_GROUND + FAIR_ALTITUDE_LIFT;
        // A full deck (deck_fog 1.0, its relief 1 from dir.y 0.02 up): unchanged and no stacking.
        for dir_y in [0.05f32, 0.22, 0.35, 0.55, 0.85, 1.0] {
            let hit = fair_base / dir_y;
            let base = eval_d_air(hit, dir_y, 1.0, 0.0, 1_000.0, 55_000.0);
            let with = eval_d_air(hit, dir_y, 1.0, 1.0, 1_000.0, 55_000.0);
            assert_eq!(with.to_bits(), base.to_bits(), "full deck at dir_y {dir_y}");
            assert!(with > 0.0 && with <= hit);
        }
        // A partial deck (deck_fog 0.3: deckfog weighted by a deck share of 0.3) is not unchanged:
        // above OVER_HAZE_LO its relief is the larger, the overhaze's.
        for dir_y in [0.35f32, 0.55, 1.0] {
            let hit = fair_base / dir_y;
            let base = eval_d_air(hit, dir_y, 0.3, 0.0, 1_000.0, 55_000.0);
            let with = eval_d_air(hit, dir_y, 0.3, 1.0, 1_000.0, 55_000.0);
            assert!(with < base, "partial deck at dir_y {dir_y}: {base} -> {with}");
        }
        // Overhead fair clouds (35, 55, 90 deg) under both reference fog curves: relief lowers d_air
        // to d_low at overhaze=1 and blends linearly at overhaze=0.5.
        for (near, far, power) in [(-10.0f32, 200_000.0f32, 0.60f32), (1_000.0f32, 55_000.0f32, 0.55f32)] {
            let curve = |d: f32| ((d - near) / (far - near)).clamp(0.0, 1.0).powf(power);
            for deg in [35.0f32, 55.0, 90.0] {
                let y = deg.to_radians().sin();
                let hit = fair_base / y;
                let d0 = eval_d_air(hit, y, 0.0, 0.0, near, far);
                let d5 = eval_d_air(hit, y, 0.0, 0.5, near, far);
                let d1 = eval_d_air(hit, y, 0.0, 1.0, near, far);
                assert_eq!(d0.to_bits(), hit.to_bits());
                assert!((d5 - 0.5 * (d0 + d1)).abs() < 1e-3, "{deg}: {d5} vs {d0}..{d1}");
                assert!(d1 > 0.0 && d1 < d0 && curve(d1) < curve(d0), "{deg}: {} -> {}", curve(d0), curve(d1));
            }
        }
    }

    /// highbreak: shipped at 1; off at 0 (the old function, matching OFF's uniform packing in
    /// `pad13.w`); at 1
    /// cells too far to resolve are the old function's exactly, at a margin and in the interior;
    /// in a resolved interior a flake stands where both fine layers are high, a disc of one layer
    /// alone fades and the haze between flakes thins; at a resolved margin a lone fine cell is
    /// fainter and the discs' contrast drops. The soft function is the old one but for its
    /// `flake`, `fine_use`, `raw_cell`, `c_soft`, `square`, `c_puff`, `erode_*`, `margin_erode` and
    /// `veil_base` lines (checked on the shader text), and the mirror below carries those lines.
    #[test]
    fn highbreak_makes_the_high_cells_airy_when_resolved_and_nothing_when_not() {
        let mut lab = CloudLab::shipped();
        assert_eq!(lab.edges.highbreak, 1.0);
        assert_eq!(lab.edges.uniform_high_break(), 1.0);
        assert_eq!(EdgeLab::OFF.uniform_high_break(), 0.0);
        assert_eq!(EdgeLab::SHIPPED.uniform_high_break(), 1.0);
        let pad13_off = Vec4::new(
            EdgeLab::OFF.uniform_soft_shade(),
            EdgeLab::OFF.uniform_fringe(),
            EdgeLab::OFF.uniform_over_haze(),
            EdgeLab::OFF.uniform_high_break(),
        );
        assert_eq!(pad13_off, Vec4::ZERO);
        lab.apply("highbreak=0.5");
        assert_eq!(lab.edges.highbreak, 0.5);
        assert_eq!(lab.edges.uniform_high_break(), 0.5);
        lab.apply("highbreak=2.5");
        assert_eq!(lab.edges.uniform_high_break(), 1.0);
        lab.apply("highbreak=-0.5");
        assert_eq!(lab.edges.uniform_high_break(), 0.0);

        let march = include_str!("cloud_archetype_march.wesl").replace('\r', "");
        for line in [
            "const ARCH_HIGH_SOFT_ERODE_COARSE: f32 = 0.6;",
            "const ARCH_HIGH_SOFT_ERODE_LO: f32 = 0.06;",
            "const ARCH_HIGH_SOFT_ERODE_HI: f32 = 0.94;",
            "const ARCH_HIGH_SOFT_SQUARE: f32 = 0.15;",
            "const ARCH_HIGH_SOFT_FLAKE: f32 = 0.8;",
            "const ARCH_HIGH_SOFT_GAP: f32 = 0.08;",
            "const ARCH_HIGH_SOFT_VEIL: f32 = 0.45;",
            "fn arch_high_cell_density_soft(",
            "let high_break: f32 = clamp(vc_arch.pad13.w, 0.0, 1.0);",
            "if high_break > 0.0 {",
            "cell_out = mix(cell_d, soft_d, high_break);",
        ] {
            assert!(march.contains(line), "march: {line}");
        }
        for src in [include_str!("cloud_shadow_field.wesl"), include_str!("cloud_ibl.wesl")] {
            assert!(!src.contains("pad13.w"));
        }
        // The two functions' bodies, line by line with the soft one's type annotations dropped:
        // the same lines in the same order but for the margin's softening and the interior's flakes.
        let body = |name: &str| -> Vec<String> {
            let rest = &march[march.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name}"))..];
            let open = rest.find(") -> f32 {\n").expect("its body") + ") -> f32 {\n".len();
            let end = rest.find("\n}\n").expect("its end");
            rest[open..end].lines().map(|l| l.trim().replace(": f32 =", " =")).filter(|l| !l.is_empty()).collect()
        };
        let (old_fn, soft_fn) = (body("arch_high_cell_density"), body("arch_high_cell_density_soft"));
        let only = |a: &[String], b: &[String]| -> Vec<String> { a.iter().filter(|l| !b.contains(l)).cloned().collect() };
        assert_eq!(
            only(&old_fn, &soft_fn),
            [
                "let raw_cell = mix(coarse_c, fine_c, 0.22 + 0.56 * size_mod);",
                "let c_soft = smoothstep(0.16, 0.84, raw_cell + fill_shift);",
                "let c_puff = mix(c_soft, c_soft * c_soft, 0.30 + 0.55 * margin);",
                "let fine_erode_raw = smoothstep(0.16, 0.80, 0.55 * c_fine + 0.45 * c_mid);",
                "let margin_erode = mix(1.0, fine_erode_raw, margin * 0.82 * keep_fine);",
                "let veil_base = env * env * mix(0.52, 0.12, tex_contrast);",
            ]
        );
        assert_eq!(
            only(&soft_fn, &old_fn),
            [
                "let flake = min(c_mid, c_fine);",
                "let fine_use = mix(fine_c, flake, ARCH_HIGH_SOFT_FLAKE * keep_fine);",
                "let raw_cell = mix(coarse_c, fine_use, 0.22 + 0.56 * size_mod);",
                "let c_soft = smoothstep(0.16 + ARCH_HIGH_SOFT_GAP * keep_fine, 0.84, raw_cell + fill_shift);",
                "let square = 0.30 + margin * mix(0.55, ARCH_HIGH_SOFT_SQUARE, keep_fine);",
                "let c_puff = mix(c_soft, c_soft * c_soft, square);",
                "let erode_fine = 0.55 * c_fine + 0.45 * c_mid;",
                "let erode_src = mix(erode_fine, coarse_c, ARCH_HIGH_SOFT_ERODE_COARSE);",
                "let erode_raw = smoothstep(ARCH_HIGH_SOFT_ERODE_LO, ARCH_HIGH_SOFT_ERODE_HI, erode_src);",
                "let margin_erode = mix(1.0, erode_raw, margin * 0.82 * keep_fine);",
                "let veil_base = env * env * mix(0.52, 0.12, tex_contrast) * mix(1.0, ARCH_HIGH_SOFT_VEIL, keep_fine);",
            ]
        );
        assert_eq!(only(&old_fn, &only(&old_fn, &soft_fn)), only(&soft_fn, &only(&soft_fn, &old_fn)), "the shared lines in order");

        // The two shader functions, in the shader's own order of operations.
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let eval = |soft: bool, env: f32, cells: [f32; 4], size_n: f32, cluster_n: f32, contrast_n: f32, foot_h: f32, scale: f32| -> f32 {
            let keep_fine = 1.0 - smoothstep(320.0 * scale, 1050.0 * scale, foot_h);
            let keep_coarse = 1.0 - smoothstep(900.0 * scale, 2600.0 * scale, foot_h);
            let c_big = lerp(0.5, cells[0], keep_coarse);
            let c_med2 = lerp(0.5, cells[2], keep_coarse);
            let c_mid = lerp(0.5, cells[1], keep_fine);
            let c_fine = lerp(0.5, cells[3], keep_fine);
            let size_mod = smoothstep(0.18, 0.82, size_n);
            let group_mix = 0.35 + 0.35 * smoothstep(0.20, 0.80, cluster_n);
            let coarse_c = lerp(c_med2, c_big, group_mix);
            let fine_c = lerp(c_fine, c_mid, group_mix);
            let fine_use = if soft { lerp(fine_c, c_mid.min(c_fine), 0.8 * keep_fine) } else { fine_c };
            let raw_cell = lerp(coarse_c, fine_use, 0.22 + 0.56 * size_mod);
            let fill_shift = (cluster_n - 0.5) * 0.14;
            let gap_lo = if soft { 0.16 + 0.08 * keep_fine } else { 0.16 };
            let c_soft = smoothstep(gap_lo, 0.84, raw_cell + fill_shift);
            let margin = 1.0 - smoothstep(0.14, 0.72, env);
            let square = if soft { 0.30 + margin * lerp(0.55, 0.15, keep_fine) } else { 0.30 + 0.55 * margin };
            let c_puff = lerp(c_soft, c_soft * c_soft, square);
            let erode_fine = 0.55 * c_fine + 0.45 * c_mid;
            let erode_raw = if soft { smoothstep(0.06, 0.94, lerp(erode_fine, coarse_c, 0.6)) } else { smoothstep(0.16, 0.80, erode_fine) };
            let margin_erode = lerp(1.0, erode_raw, margin * 0.82 * keep_fine);
            let tufts = c_puff * margin_erode;
            let tex_contrast = lerp(0.28, 0.94, smoothstep(0.18, 0.82, contrast_n)) * (0.25 + 0.75 * keep_coarse);
            let veil_keep = if soft { lerp(1.0, 0.45, keep_fine) } else { 1.0 };
            let veil_base = env * env * lerp(0.52, 0.12, tex_contrast) * veil_keep;
            let clump_gain = lerp(0.45, 0.96, tex_contrast) * (0.68 + 0.52 * cluster_n);
            (veil_base + env * clump_gain * tufts).clamp(0.0, 1.0)
        };
        // [big, mid, med2, fine]
        let lone_fine = [0.20f32, 0.90, 0.20, 0.90]; // a fine cell with no coarse cell under it
        let fine_gap = [0.85f32, 0.12, 0.85, 0.12]; // a fine gap inside a coarse clump
        let both_fine = [0.5f32, 0.9, 0.5, 0.9]; // both fine layers high: a flake
        let mid_only = [0.5f32, 0.9, 0.5, 0.15]; // one fine layer high, the other low: a disc of one
        let fine_only = [0.5f32, 0.15, 0.5, 0.9];
        let haze = [0.2f32, 0.15, 0.2, 0.15]; // all four low: between the flakes
        let pair = |env: f32, cells: [f32; 4], foot_h: f32| {
            (eval(false, env, cells, 0.6, 0.5, 0.7, foot_h, 1.0), eval(true, env, cells, 0.6, 0.5, 0.7, foot_h, 1.0))
        };
        // Cells too far to resolve (footprint 1,100: keep_fine 0): the old value, at a margin
        // (env 0.3) and in a patch's interior (env 1).
        for cells in [lone_fine, fine_gap, both_fine, mid_only, fine_only, haze, [0.5; 4]] {
            for env in [0.3f32, 1.0] {
                let (old, new) = pair(env, cells, 1100.0);
                assert!((old - new).abs() < 1e-6, "unresolved, env {env}: {old} {new}");
            }
        }
        // A resolved interior (env 1, footprint 200). Where both fine layers are high the flake
        // stands (within 0.15 of the old value: about 0.96 -> 0.86).
        let (old_both, new_both) = pair(1.0, both_fine, 200.0);
        assert!(new_both > old_both - 0.15, "the flake stays: {old_both} {new_both}");
        // A disc of one fine layer alone no longer stands: under half its old value (about
        // 0.58 -> 0.11 and 0.53 -> 0.11), and far under the flake.
        for cells in [mid_only, fine_only] {
            let (old, new) = pair(1.0, cells, 200.0);
            assert!(new < 0.5 * old, "a disc of one layer fades: {old} {new}");
            assert!(new_both > 4.0 * new, "the flake stands over it: {new_both} {new}");
        }
        // The haze between flakes thins, so sky shows (about 0.17 -> 0.08).
        let (old_haze, new_haze) = pair(1.0, haze, 200.0);
        assert!(new_haze < 0.6 * old_haze, "sky between the flakes: {old_haze} {new_haze}");
        // A resolved margin (env 0.3, footprint 200): the lone fine cell is fainter (about
        // 0.18 -> 0.11). The fine gap inside a coarse clump is no emptier (about 0.0255 ->
        // 0.0260): the margin's erosion still fills it a little more than the wider gap and the
        // thinner haze take away. (With the margin's change alone it rose by over 0.01.)
        let (old_lone, new_lone) = pair(0.3, lone_fine, 200.0);
        assert!(new_lone < old_lone - 0.01, "a lone fine cell fades: {old_lone} {new_lone}");
        let (old_gap, new_gap) = pair(0.3, fine_gap, 200.0);
        assert!(new_gap >= old_gap, "a fine gap in a coarse clump is no emptier: {old_gap} {new_gap}");
        // The contrast between the two cases drops: the discs' rim against their gaps.
        assert!((new_lone - new_gap).abs() < (old_lone - old_gap).abs(), "less disc contrast at the margin");
    }

    /// Per-cloud body terms: `vardens` thins clouds by their own value and never under 0.6 of the
    /// shipped density; `varcarve`, `varwarp` and `varmix` stay in their ranges.
    #[test]
    fn per_cloud_body_terms_hold_the_density_floor() {
        let liked = EdgeLab { carvevar: -0.45, shapewarp: 6000.0, shapemix: 0.6, shapescale: 0.45, ..EdgeLab::OFF };
        let varied = EdgeLab { vardens: 1.0, varcarve: 1.0, varwarp: 1.0, varmix: 1.0, ..liked };
        for dens in [1.0f32, 0.8, 0.6, 0.5] {
            let l14 = varied.uniform_cloud(dens);
            let [_, _, l11, _] = varied.uniform();
            for u in [-1.0f32, -0.3, 0.0, 0.5, 1.0] {
                let [k, carve, warp, mix_share] = cloud_body_terms(l11, l14, [u, u, u], u);
                assert!(dens * k >= dens.min(0.6) - 1e-6, "dens {dens} u {u}: {k}");
                assert!(k <= 1.0 && carve == u && (0.0..=2.0).contains(&warp) && (0.0..=1.0).contains(&mix_share));
            }
            // At dens 1 the thinnest cloud is at the floor, the densest at the centre.
            if dens == 1.0 {
                assert!((cloud_body_terms(l11, l14, [1.0; 3], 0.0)[0] - 0.6).abs() < 1e-6);
                assert_eq!(cloud_body_terms(l11, l14, [-1.0; 3], 0.0)[0], 1.0);
            }
        }
        // Two clouds of the same profile differ by their density alone where every other range is 0.
        let thin = EdgeLab { vardens: 1.0, ..liked };
        let share = |cw: [f32; 3]| {
            cell_extinction_share(0.9, 1.0, 0.3, 0.85, [0.3, 0.3, 0.4, 0.4], 0.1, 0.5, 0.24, 4.8, 1.6, 0.70, &thin, 1.0, [0.0; 3], cw)
        };
        assert!((share([1.0, 0.0, 0.0]) / share([-1.0, 0.0, 0.0]) - 0.6).abs() < 1e-5);
    }

    /// The thin fade: off at the off values; on, thin columns keep less, thick ones all, and the
    /// march, the shadow field and the IBL apply it to the same column (the shared block). The
    /// ground map thins under it and is the old map with the lab off.
    #[test]
    fn thin_fade_thins_thin_columns_and_keeps_the_core() {
        let off = EdgeLab::OFF.uniform_thin();
        for i in -10..=40 {
            assert_eq!(thin_keep(off, i as f32 * 0.05), 1.0);
        }
        let on = EdgeLab { thinfade: 0.7, thinstart: 0.5, ..EdgeLab::OFF }.uniform_thin();
        assert!((thin_keep(on, 0.0) - 0.3).abs() < 1e-6);
        assert_eq!(thin_keep(on, 0.5), 1.0);
        assert_eq!(thin_keep(on, 1.4), 1.0);
        let mut last = 0.0;
        for i in 0..=20 {
            let k = thin_keep(on, i as f32 * 0.025);
            assert!(k >= last && (0.3 - 1e-6..=1.0).contains(&k));
            last = k;
        }
        for (name, src) in [
            ("march", include_str!("cloud_archetype_march.wesl")),
            ("field", include_str!("cloud_shadow_field.wesl")),
            ("ibl", include_str!("cloud_ibl.wesl")),
        ] {
            assert!(src.contains("edge.dens * arch_thin_keep(d_cap);"), "{name}");
            assert!(src.contains("return 1.0 - vc_arch.lab16.x * (1.0 - smoothstep(0.0, max(vc_arch.lab16.y, 0.05), d_cap));"), "{name}");
        }
        // The lattice's CPU mirror: deal 0, salt 0 is the hash at the cell's own corner.
        for (x, y) in [(0u32, 0u32), (3, 7), (12, 12)] {
            let uv = (Vec2::new(x as f32, y as f32) + 0.1) / 13.0;
            assert_eq!(cloud_vars(uv, Vec4::ZERO, 0), lattice_hash3(x, y));
        }
        assert_eq!(GroundLab::default().key(), [0; 11]);
        // The ground map: the same with the lab off, lighter under the thin fade, never darker.
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let w = [1.0, 0.0, 0.0, 0.0];
        let plain = cpu.compose_shadow_map(w, 0.35);
        assert_eq!(cpu.compose_shadow_map_lab(w, 0.35, &GroundLab::default()), plain);
        let thin = GroundLab { l16: on, ..GroundLab::default() };
        let faded = cpu.compose_shadow_map_lab(w, 0.35, &thin);
        assert!(faded.iter().zip(&plain).all(|(f, p)| f >= p));
        assert!(faded.iter().zip(&plain).any(|(f, p)| f > p));
    }

    /// The clouds' form: sizes spread both ways, tufts shrink a share while the rest grow (the cover
    /// about kept), flattening only lowers tops, fragments only outside the outline and apart from it.
    #[test]
    fn cloud_form_spreads_sizes_and_cuts_fragments_outside() {
        let form = EdgeLab { varsize: 1.0, tufts: 0.4, varflat: 1.0, fragments: 0.6, ..EdgeLab::OFF }.uniform_form();
        let (mut sum, mut n, mut small) = (0.0f32, 0, 0);
        for i in 0..=40 {
            for j in 0..=40 {
                let cf = [-1.0 + 0.05 * i as f32, -1.0 + 0.05 * j as f32, -1.0 + 0.05 * ((i + j) % 41) as f32];
                let [shift, flat_k] = cloud_form(form, cf, cf[1]);
                assert!((-0.35 - 0.23 - 1e-5..=0.35 + 0.34 + 1e-5).contains(&shift), "{shift}");
                assert!((0.45 - 1e-6..=1.0).contains(&flat_k), "{flat_k}");
                sum += shift;
                n += 1;
                small += usize::from(shift > 0.25);
            }
        }
        assert!((sum / n as f32).abs() < 0.06, "the cover about kept: {}", sum / n as f32);
        assert!(small > 0 && small < n / 2, "some small tufts: {small} of {n}");
        // Tufts just above 0: the step's threshold sits just under the field's lowest value, so no
        // cloud moves by more than 0.05 at any field value; at 1 nothing moves; the flattening's
        // root never reads under 0.
        let tufts_at = |t: f32| EdgeLab { tufts: t, ..EdgeLab::OFF }.uniform_form();
        let moved = |t: f32| (0..=40).filter(|j| cloud_form(tufts_at(t), [0.0; 3], -1.0 + 0.05 * *j as f32)[0].abs() > 0.05).count();
        assert_eq!(moved(0.001), 0);
        assert_eq!(moved(1.0), 0);
        assert_eq!(moved(0.0), 0);
        let flat = EdgeLab { varflat: 1.0, ..EdgeLab::OFF }.uniform_form();
        assert!(cloud_form(flat, [0.0, 0.0, -1.0 - 1e-6], 0.0)[1].is_finite());
        // Fragments: none inside a cloud, none at its outline, none far away; in the ring where the
        // finer octave is high, a piece at most half a window over the threshold.
        assert_eq!(frag_cap(form, 0.3, 1.0), 0.3);
        assert_eq!(frag_cap(form, -0.03, 1.0), -0.03);
        assert_eq!(frag_cap(form, -0.7, 1.0), -0.7);
        let piece = frag_cap(form, -0.25, 0.95);
        assert!(piece > 0.0 && piece <= 0.5, "{piece}");
        assert!(frag_cap(form, -0.25, 0.5) <= 0.0, "a low octave makes no piece");
        // The ground map takes them too.
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let w = [1.0, 0.0, 0.0, 0.0];
        let plain = cpu.compose_shadow_map(w, 0.35);
        let lab = GroundLab { l17: form, ..GroundLab::default() };
        assert_ne!(cpu.compose_shadow_map_lab(w, 0.35, &lab), plain);
    }

    /// varsize and varflat: how fast a cloud's threshold shift and its top factor change across
    /// ground at the shipped values (0.7, 0.6), swept densely (250-unit steps) over several of the
    /// per-cloud lattice's cells and days. The lattice's value turns over the middle 0.4 of a
    /// 21,500-unit cell by a smoothstep, a value's swing at most 2, so along an axis: over 250 units
    /// the shift moves at most `2 x 0.35 varsize x 1.5 x 250 / (0.4 cell)` (the smoothstep's
    /// steepest slope: no step anywhere), over 5,000 units at most `2 x 0.35 varsize x rise` with
    /// `rise` the smoothstep's largest gain over the run (0.772); the top factor at most `0.55
    /// varflat x sqrt(rise)` (the root is concave). Those bounds are provable; they are 0.77 and
    /// 0.88 of the terms' whole ranges (0.49 and 0.33), because the turn (8,615 units) is not much
    /// longer than the run. Measured: varsize about 0.33 along an axis and 0.35 on the diagonal,
    /// above the 0.3125 that tufts are held to; varflat about 0.20 [hypothesis: a replica of this
    /// lattice, not this test's output]. A known limit, not changed here; the empirical caps below
    /// hold the measured values under 0.8 of the ranges.
    #[test]
    fn varsize_and_varflat_gradients_are_bounded() {
        let form = EdgeLab::SHIPPED.uniform_form();
        let (size, flat) = (form.x, form.z);
        let (size_range, flat_range) = (2.0 * 0.35 * size, 0.55 * flat);
        let cell_units = ARCHETYPE_WORLD_SPAN / CLOUD_CELLS;
        let rise = |cells: f32| smoothstep(0.3, 0.7, 0.5 + 0.5 * cells) - smoothstep(0.3, 0.7, 0.5 - 0.5 * cells);
        let run_cells = 5_000.0 / cell_units;
        let size_axis = size_range * rise(run_cells);
        let flat_axis = flat_range * rise(run_cells).sqrt();
        let size_step = size_range * 1.5 * 250.0 / (0.4 * cell_units);
        assert!(size_axis < 0.8 * size_range && flat_axis < 0.9 * flat_range, "{size_axis} {flat_axis}");
        let step = 250.0 / ARCHETYPE_WORLD_SPAN;
        let (mut axis_s, mut axis_f, mut diag_s, mut diag_f, mut step_s) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for l15 in [Vec4::ZERO, Vec4::new(3.0, 5.0, 0.0, 0.0), Vec4::new(7.0, 9.0, 0.4, 0.0)] {
            let at = |i: i32, j: i32| {
                let cf = cloud_vars(Vec2::new(i as f32 * step, j as f32 * step), l15, 3);
                (cloud_form(Vec4::new(size, 0.0, 0.0, 0.0), cf, 0.0)[0], cloud_form(Vec4::new(0.0, 0.0, flat, 0.0), cf, 0.0)[1])
            };
            // Three cells' worth of rows and columns (about 260 steps each way), every fifth row.
            for j in (0..260).step_by(5) {
                for i in 0..260 {
                    let (s0, f0) = at(i, j);
                    let (s1, _) = at(i + 1, j);
                    step_s = step_s.max((s1 - s0).abs());
                    for (di, dj, diag) in [(20, 0, false), (0, 20, false), (14, 14, true)] {
                        let (s2, f2) = at(i + di, j + dj);
                        let (ds, df) = ((s2 - s0).abs(), (f2 - f0).abs());
                        if diag {
                            (diag_s, diag_f) = (diag_s.max(ds), diag_f.max(df));
                        } else {
                            (axis_s, axis_f) = (axis_s.max(ds), axis_f.max(df));
                        }
                    }
                }
            }
        }
        eprintln!("varsize per 5,000 units: axis {axis_s}, diagonal {diag_s} (bound {size_axis}, range {size_range}); varflat: axis {axis_f}, diagonal {diag_f} (bound {flat_axis}, range {flat_range}); varsize per 250 units {step_s} (bound {size_step})");
        assert!(step_s <= size_step + 1e-5, "varsize steps: {step_s} over {size_step}");
        assert!(axis_s <= size_axis + 1e-4, "varsize {axis_s} over {size_axis}");
        assert!(axis_f <= flat_axis + 1e-4, "varflat {axis_f} over {flat_axis}");
        assert!(diag_s < 0.8 * size_range && diag_f < 0.8 * flat_range, "measured caps: {diag_s} {diag_f}");
        assert!(axis_s > 0.5 * size_axis && axis_f > 0.3 * flat_axis, "the sweep reaches the turns: {axis_s} {axis_f}");
        assert!(size_axis > tuft_gradient_bound(5_000.0), "varsize is allowed more tilt than tufts");
    }

    /// tufts: which clouds shrink comes from the slow field, so the shift (and with it where a
    /// cloud's profile ends) changes by at most `tuft_gradient_bound` across 5,000 units anywhere on
    /// the map: no cloud is cut (the stalk under a cap in stills of 2026-12-13); the sky
    /// still holds tufts and full clouds, about `tufts` of it tufts, the cover about kept over the
    /// days; the three shaders hold the same lines and no longer read a cloud's own value for it.
    #[test]
    fn tufts_never_cut_a_cloud() {
        let bound = tuft_gradient_bound(5_000.0);
        assert!(bound > 0.31 && bound < 0.32, "{bound}");
        assert_eq!(TUFT_W, 0.2);
        assert!((tuft_mid(0.0) + TUFT_W).abs() < 1e-6 && (tuft_mid(1.0) - 1.0 - TUFT_W).abs() < 1e-6);
        assert!((0..100).all(|i| tuft_mid(0.01 * (i + 1) as f32) > tuft_mid(0.01 * i as f32)), "the threshold rises with tufts");
        // Only the tufts: varsize and varflat at 0, so the shift is the tufts' alone.
        let half = EdgeLab { tufts: 0.5, ..EdgeLab::OFF }.uniform_form();
        let step = 1_000.0 / ARCHETYPE_WORLD_SPAN;
        let mut steepest = 0.0f32;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for l15 in [Vec4::ZERO, Vec4::new(3.0, 5.0, 0.0, 0.0), Vec4::new(3.0, 5.0, 0.4, 0.0)] {
            let at = |u: f32, v: f32| cloud_form(half, [0.0; 3], tuft_field(Vec2::new(u, v), l15))[0];
            for i in 0..280 {
                for j in (0..280).step_by(7) {
                    let (u, v) = (i as f32 * step, j as f32 * step);
                    let r = at(u, v);
                    lo = lo.min(r);
                    hi = hi.max(r);
                    for (du, dv) in [(5.0, 0.0), (0.0, 5.0), (3.5355, 3.5355)] {
                        steepest = steepest.max((at(u + du * step, v + dv * step) - r).abs());
                    }
                }
            }
        }
        assert!(steepest <= bound + 1e-4, "steepest {steepest} over the bound {bound}");
        assert!(hi > 0.2 && lo < -0.2, "tufts and full clouds in the sky: {lo}..{hi}");
        // Over 30 days: about `tufts` of the sky tufts, the mean shift (the cover) about 0.
        for t in [0.2f32, 0.35, 0.5, 0.65, 0.8] {
            let form = EdgeLab { tufts: t, ..EdgeLab::OFF }.uniform_form();
            let (mut shift, mut share, mut n) = (0.0f32, 0.0f32, 0.0f32);
            for day in 0..30u32 {
                let l15 = Vec4::new(day as f32, 0.0, 0.0, 0.0);
                for i in 0..64 {
                    for j in 0..64 {
                        let tv = tuft_field(Vec2::new(i as f32, j as f32) / 64.0, l15);
                        let s = cloud_form(form, [0.0; 3], tv)[0];
                        shift += s;
                        share += s / 0.55 + t;
                        n += 1.0;
                    }
                }
            }
            assert!((shift / n).abs() < 0.05, "tufts {t}: the cover about kept, mean shift {}", shift / n);
            assert!((share / n - t).abs() < 0.08, "tufts {t}: share {}", share / n);
        }
        // The field is not the raise's: the same lattice, other bits of the hash.
        assert!((0..16).any(|i| (tuft_field(Vec2::splat(i as f32 / 16.0), Vec4::ZERO) - raise_field(Vec2::splat(i as f32 / 16.0), Vec4::ZERO)).abs() > 0.1));
        for (name, src) in [
            ("march", include_str!("cloud_archetype_march.wesl")),
            ("field", include_str!("cloud_shadow_field.wesl")),
            ("ibl", include_str!("cloud_ibl.wesl")),
        ] {
            assert!(src.contains("const ARCH_TUFT_W: f32 = 0.2;"), "{name}");
            assert!(src.contains("    return 0.5 + d * (0.5 + 3.6 * d * d);"), "{name}");
            assert!(src.contains("let tuft_u = 0.5 + 0.5 * clamp(arch_raise_field(uv).y, -1.0, 1.0);"), "{name}");
            assert!(src.contains("tuft_shift = 0.55 * (1.0 - smoothstep(mid - ARCH_TUFT_W, mid + ARCH_TUFT_W, tuft_u) - tufts);"), "{name}");
            assert!(src.contains("let v = arch_raise_field(uv).x;"), "{name}");
            assert!(!src.contains("tuft_w") && !src.contains("cf.y"), "{name}: not a cloud's own value");
        }
    }

    /// The day keys: deterministic, continuous through the day and over midnight, the keys held to
    /// their limits, and the stills' hold keeps one sky for a day.
    #[test]
    fn day_keys_are_deterministic_continuous_and_bounded() {
        let liked = EdgeLab {
            carvevar: -0.45,
            shapewarp: 6000.0,
            shapemix: 0.6,
            shapescale: 0.45,
            feather: 0.5,
            vapour: 0.3,
            toe: 0.28,
            dayvar: 1.0,
            daylayout: 1.0,
            ..EdgeLab::OFF
        };
        // The clock: the day plus the hour; held at noon under the scroll clock's hold; a forced day.
        assert_eq!(cloud_day_clock(5.0, 6.0, false, None, 5.0), 5.25);
        assert_eq!(cloud_day_clock(5.0, 6.0, true, None, 5.0), 5.5);
        assert_eq!(cloud_day_clock(5.0, 18.0, true, Some(9.0), 5.0), 9.5);
        assert_eq!(cloud_day_clock(7.0, 18.0, true, Some(9.0), 5.0), 11.5, "the forced day counts on");
        let mut days_differ = false;
        let mut prev: Option<(EdgeLab, f32)> = None;
        for i in 0..2000 {
            let t = 1.0 + i as f64 * 0.01;
            let (e, dens) = liked.on_day(1.0, t);
            assert_eq!(liked.on_day(1.0, t), (e, dens), "the same day and hour, the same values");
            assert!((0.6..=1.0).contains(&dens), "{dens}");
            assert!((-0.8..=0.8).contains(&e.carvevar) && (3900.0..=8100.0).contains(&e.shapewarp));
            assert!((0.05..=1.0).contains(&e.shapemix) && (0.2..=0.9).contains(&e.shapescale));
            assert!((0.05..=0.6).contains(&e.feather) && (0.0..=0.4).contains(&e.vapour) && (0.10..=0.35).contains(&e.toe));
            // A quarter of an hour moves the keys by little (no jumps, midnight included).
            if let Some((p, pd)) = prev {
                assert!((dens - pd).abs() < 0.01 && (e.carvevar - p.carvevar).abs() < 0.01, "t {t}");
                assert!((e.feather - p.feather).abs() < 0.01 && (e.shapewarp - p.shapewarp).abs() < 30.0, "t {t}");
                days_differ |= (e.carvevar - liked.carvevar).abs() > 0.1;
            }
            prev = Some((e, dens));
        }
        assert!(days_differ, "the days move the keys");
        // Keys left at their off values stay there.
        let off = EdgeLab { dayvar: 1.0, ..EdgeLab::OFF };
        let (e, _) = off.on_day(1.0, 3.3);
        assert_eq!(e, off);
        // The deal: the day's until 21:00, then turning to the next day's, which is the deal of the
        // next morning (continuous over midnight); each day its own, never deal 0.
        let noon = day_deal_terms(4.5, 1.0);
        assert_eq!(noon.z, 0.0);
        let late = day_deal_terms(4.0 + 23.99 / 24.0, 1.0);
        assert!(late.z > 0.99 && late.x == noon.x && late.y == noon.y);
        let morning = day_deal_terms(5.0, 1.0);
        assert_eq!((morning.x, morning.z), (noon.y, 0.0));
        assert!((1..40).all(|d| day_deal(d as f64) != day_deal(d as f64 + 1.0) && day_deal(d as f64) >= 1.0));
        assert!((1..40).all(|d| day_deal(d as f64) < 65_536.0 && day_deal(d as f64).fract() == 0.0));
        // The layout: continuous over midnight, and day after day somewhere new on the maps.
        let (a, wa) = day_layout(4.0 - 1e-6, 1.0);
        let (b, wb) = day_layout(4.0 + 1e-6, 1.0);
        assert!((a[0] - b[0]).abs() < 1e-5 && (wa[1] - wb[1]).abs() < 1.0);
        let at = |d: f64| {
            let (uv, _) = day_layout(d, 1.0);
            archetype_drift_uv_at([0.0; 2], 0.0, uv)
        };
        for d in 1..8 {
            let gap = (at(d as f64) - at(d as f64 + 1.0)).abs();
            let gap = gap.min(Vec2::ONE - gap);
            assert!(gap.max_element() > 0.1, "day {d}: {gap}");
        }
    }

    /// The day keys' clock in a played game (`SkyState::cloud_day_clock`, read by `sky_cloud_day`):
    /// continuous in time, its whole number turning exactly when the hour wraps past midnight (not
    /// at the hour GameDaysPassed turns, noon in a new game), also over a long wait, after a load,
    /// when a script sets the hour, and with a forced day and the clock running.
    #[test]
    fn cloud_day_clock_turns_at_midnight_in_a_played_game() {
        use crate::sky::SkyState;
        use fnv_sim::clock::{Calendar, FineClock};
        let t_of = |sky: &SkyState, forced: Option<f64>, first: f64| {
            let (day, hour) = split_cloud_day(sky.cloud_day_clock());
            cloud_day_clock(day, hour, false, forced, first)
        };
        // A new game's clock (the masters' globals): GameDaysPassed 5.0 at 12:00 on 18 October.
        let start = Calendar { year: 2281.0, month: 9.0, day: 18.0, hour: 12.0, days_passed: 5.0 };
        let mut sky = SkyState::default();
        (sky.days_passed, sky.hour) = (5.0, 12.0);
        let mut fine = FineClock::default();
        let mut c = start;
        note_played_clock(&mut sky, &c);
        let mut t = t_of(&sky, None, 0.0);
        assert!((t.fract() - 0.5).abs() < 1e-6, "{t}");
        let (mut midnights, mut turns) = (0, 0);
        for _ in 0..2500 {
            let next = fine.advance(c, 0.02);
            note_played_clock(&mut sky, &next);
            let t2 = t_of(&sky, None, 0.0);
            assert!((t2 - t - 0.02 / 24.0).abs() < 1e-5, "continuous at {} h: {t} -> {t2}", next.hour);
            midnights += usize::from(next.hour < c.hour);
            turns += usize::from(t2.floor() != t.floor());
            if t2.floor() != t.floor() {
                assert!(next.hour < c.hour, "the day turns at midnight only, not at {} h", next.hour);
            }
            assert!((t2.fract() * 24.0 - f64::from(next.hour)).abs() < 1e-3, "the hour is the fraction");
            (c, t) = (next, t2);
        }
        assert!(midnights == 2 && turns == 2, "{midnights} {turns}");
        // A wait or a sleep of 50 hours in one step: 50 hours on, two midnights turned.
        let next = fine.advance(c, 50.0);
        note_played_clock(&mut sky, &next);
        let t2 = t_of(&sky, None, 0.0);
        assert!((t2 - t - 50.0 / 24.0).abs() < 1e-5, "{t} -> {t2}");
        (c, t) = (next, t2);
        // A script sets the hour (the date stays): the clock moves by the hours set, the day stays.
        let set = Calendar { hour: (c.hour + 3.0).rem_euclid(24.0).min(23.5), ..c };
        note_played_clock(&mut sky, &set);
        let t2 = t_of(&sky, None, 0.0);
        assert_eq!(t2.floor(), t.floor());
        assert!((t2 - t - f64::from(set.hour - c.hour) / 24.0).abs() < 1e-5);
        // A loaded game (a fresh sky) at 23:30, GameDaysPassed's fraction unrelated to the hour:
        // the fraction is the hour, and the day turns at the next midnight, over the month's end.
        let loaded = Calendar { year: 2281.0, month: 9.0, day: 31.0, hour: 23.5, days_passed: 17.8 };
        let mut sky = SkyState::default();
        (sky.days_passed, sky.hour) = (17.0, 23.5);
        let mut fine = FineClock::default();
        note_played_clock(&mut sky, &loaded);
        let t = t_of(&sky, None, 0.0);
        assert!((t.fract() - 23.5 / 24.0).abs() < 1e-5, "{t}");
        let after = fine.advance(loaded, 1.0);
        assert_eq!((after.month, after.day), (10.0, 1.0), "over the end of the month");
        note_played_clock(&mut sky, &after);
        let t2 = t_of(&sky, None, 0.0);
        assert!((t2 - t - 1.0 / 24.0).abs() < 1e-5 && t2.floor() == t.floor() + 1.0, "{t} -> {t2}");
        // A forced day with the clock running: it counts on from the first day and turns at midnight.
        let mut sky = SkyState::default();
        (sky.days_passed, sky.hour) = (5.0, 23.0);
        let mut fine = FineClock::default();
        let mut c = Calendar { hour: 23.0, ..start };
        note_played_clock(&mut sky, &c);
        let first = split_cloud_day(sky.cloud_day_clock()).0;
        let mut t = t_of(&sky, Some(9.0), first);
        assert!((t - (9.0 + 23.0 / 24.0)).abs() < 1e-5, "{t}");
        for _ in 0..100 {
            c = fine.advance(c, 0.02);
            note_played_clock(&mut sky, &c);
            let t2 = t_of(&sky, Some(9.0), first);
            assert!((t2 - t - 0.02 / 24.0).abs() < 1e-5, "forced day continuous: {t} -> {t2}");
            t = t2;
        }
        assert_eq!(t.floor(), 10.0);
        // A clock that is no number reads as noon of day 0.
        assert_eq!(split_cloud_day(f64::NAN), (0.0, 12.0));
        // The forced day's base follows the clock's source: the sky's own clock before the first
        // note, the masters' date of a load's first frames, then the save's calendar in a new world;
        // within one source it holds while the days run on.
        let mut base = None;
        assert_eq!(forced_day_first(&mut base, None, 5.0), 5.0);
        assert_eq!(forced_day_first(&mut base, Some(1), 832_100.0), 832_100.0);
        assert_eq!(forced_day_first(&mut base, Some(1), 832_101.0), 832_100.0);
        assert_eq!(forced_day_first(&mut base, Some(2), 832_160.0), 832_160.0);
        assert_eq!(cloud_day_clock(832_161.0, 6.0, false, Some(9.0), forced_day_first(&mut base, Some(2), 832_161.0)), 10.25);
    }

    /// The day keys' number for a date does not hang on the hour a run first noted it, nor on a
    /// sky rebuilt in the other half of the day (a script's climate, a worldspace door):
    /// GameDaysPassed turns at noon in a new game, the date at midnight. The day-key clock reads
    /// the calendar's own day count (`SkyState::clock_hours` over 24).
    #[test]
    fn cloud_day_of_a_date_holds_over_sky_rebuilds_and_start_hours() {
        use crate::sky::SkyState;
        use fnv_sim::clock::{Calendar, FineClock};
        let start = Calendar { year: 2281.0, month: 9.0, day: 18.0, hour: 12.0, days_passed: 5.0 };
        let fresh = |c: &Calendar| {
            let mut sky = SkyState::default();
            (sky.days_passed, sky.hour) = (c.days_passed.floor(), c.hour);
            sky
        };
        let day_of = |sky: &SkyState| split_cloud_day(sky.cloud_day_clock()).0;
        // The same game on 20 October at 09:00 and at 15:00 (GameDaysPassed turned at noon between).
        let at_9 = FineClock::default().advance(start, 24.0 + 21.0);
        let at_15 = FineClock::default().advance(start, 2.0 * 24.0 + 3.0);
        assert_eq!((at_9.day, at_9.hour, at_15.day, at_15.hour), (20.0, 9.0, 20.0, 15.0));
        assert_ne!(at_9.days_passed.floor(), at_15.days_passed.floor(), "the two halves of the day");
        let (mut a, mut b) = (fresh(&at_9), fresh(&at_15));
        note_played_clock(&mut a, &at_9);
        note_played_clock(&mut b, &at_15);
        assert_eq!(day_of(&a), day_of(&b), "two runs number the date the same");
        // Anchored after noon, rebuilt before the next noon (and the reverse): no step, carried or not.
        for (first, later) in [(at_15, FineClock::default().advance(at_15, 18.0)), (at_9, FineClock::default().advance(at_9, 6.0))] {
            let mut sky = fresh(&first);
            note_played_clock(&mut sky, &first);
            note_played_clock(&mut sky, &later);
            let t = sky.cloud_day_clock();
            let mut carried = fresh(&later);
            crate::worldspace::carry_climate_sky(&sky, &mut carried, |_| None);
            assert_eq!(carried.cloud_day_clock(), t, "carried as it stood");
            note_played_clock(&mut carried, &later);
            assert_eq!(carried.cloud_day_clock(), t, "the next note moves nothing");
            let mut unrelated = fresh(&later);
            note_played_clock(&mut unrelated, &later);
            assert_eq!(unrelated.cloud_day_clock(), t, "a fresh sky noting the same calendar reads the same day");
        }
    }

    /// The deck keys: the rainy weathers' storm takes over sooner (the weights still sum to one),
    /// the relief field moves the deck about a smooth, repeating field, the lid keeps a few
    /// percent of thinner places at high cover only, the storm brings the slab down, and the
    /// ground shadows follow the relief and the lid.
    #[test]
    fn deck_keys_give_the_lid_an_underside() {
        // rainstorm: at 1, storm at least 0.7 at any amount and all of it from 0.6; the rainy bit only.
        for class in [4u8, 6, 5] {
            for i in 0..=20 {
                let a = i as f32 / 20.0;
                let w = archetype_weights_rain(a, class, 1.0);
                let sum: f32 = w.iter().sum();
                assert!((sum - 1.0).abs() < 1e-5 && w.iter().all(|&x| (0.0..=1.0 + 1e-6).contains(&x)), "{a} {w:?}");
                assert!(w[3] >= 0.7 - 1e-6, "{a}: {w:?}");
                if a >= 0.6 {
                    assert!(w[3] > 1.0 - 1e-5, "{a}: {w:?}");
                }
                let half = archetype_weights_rain(a, class, 0.5)[3];
                let today = archetype_weights(a, class)[3];
                assert!(half >= today - 1e-6 && half <= w[3] + 1e-6);
            }
        }
        assert_eq!(archetype_weights_rain(0.88, 2, 1.0), archetype_weights(0.88, 2), "no rainy bit, no change");
        // The relief field: smooth, about -1..1, repeating with the maps, centred.
        let on = EdgeLab { relief: 1.0, lidcap: 1.0, ..EdgeLab::OFF }.uniform_deck();
        let (mut sum, mut lo, mut hi, n) = (0.0f32, 1.0f32, -1.0f32, 128);
        for y in 0..n {
            for x in 0..n {
                let uv = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / n as f32;
                let r = deck_relief(on, uv);
                assert!((-1.0..=1.0).contains(&r));
                assert!((r - deck_relief(on, uv + Vec2::new(1.0, -2.0))).abs() < 1e-4, "it repeats with the maps");
                let step = (r - deck_relief(on, uv + Vec2::splat(0.5 / 512.0))).abs();
                assert!(step < 0.2, "smooth: {step}");
                sum += r;
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        let mean = sum / (n * n) as f32;
        assert!(mean.abs() < 0.15 && lo < -0.3 && hi > 0.3, "{mean} {lo} {hi}");
        // Thick parts lower, higher topped and denser; thin parts the reverse.
        let [d_hi, top_hi, cov_hi] = deck_terms(on, 0.5, 0.8);
        let [d_lo, top_lo, cov_lo] = deck_terms(on, 0.5, -0.8);
        assert!(d_hi > 1000.0 && top_hi > 1.2 && cov_hi > 1.15 && d_lo < -1000.0 && top_lo < 0.8 && cov_lo < 0.85);
        // At 1 the thin parts thin out further than the thick ones thicken (a thick deck's cover is
        // held at 1): cover 0.6 at -0.8, 1.2 at 0.8.
        assert!((cov_lo - 0.6).abs() < 1e-6 && (cov_hi - 1.2).abs() < 1e-6 && (d_hi - 2080.0).abs() < 1e-3, "{cov_lo} {cov_hi} {d_hi}");
        // The deck's shade: the same function in the march and the cloud IBL, on the whole light of
        // the deck's share in the march.
        let shade_fn = |src: &'static str| -> String {
            let src = src.replace('\r', "");
            let start = src.find("fn arch_deck_shade(").expect("arch_deck_shade");
            src[start..start + src[start..].find("\n}\n").expect("its end")].to_string()
        };
        let march_src = include_str!("cloud_archetype_march.wesl");
        assert_eq!(shade_fn(march_src), shade_fn(include_str!("cloud_ibl.wesl")));
        assert!(march_src.contains("cells_out = cells_out * mix(1.0, shade * floor_k * storm_k, arch_deck_share());"));
        // The lid: at high cover a few percent of the deck keep less cover; none at middling cover.
        let lid = EdgeLab { lidcap: 1.0, ..EdgeLab::OFF }.uniform_deck();
        let share = |amount: f32| {
            let mut thin = 0;
            for y in 0..n {
                for x in 0..n {
                    let uv = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / n as f32;
                    let [shift, top, cov] = deck_terms(lid, amount, deck_relief(lid, uv));
                    assert!(shift == 0.0 && top == 1.0 && (0.6 - 1e-6..=1.0).contains(&cov));
                    thin += usize::from(cov < 0.9);
                }
            }
            thin as f32 / (n * n) as f32
        };
        assert_eq!(share(0.6), 0.0);
        let s95 = share(0.95);
        assert!((0.005..=0.15).contains(&s95), "a few percent: {s95}");
        // The storm brings the slab down by its weight.
        assert_eq!(cloud_lift([0.0, 0.0, 0.0, 1.0], 1.0), -STORM_DROP);
        assert!((cloud_lift([0.0, 0.0, 0.5, 0.5], 0.4) + 0.2 * STORM_DROP).abs() < 1e-2);
        // The ground shadows: the relief and the lid change the deck's map; the deck's shade alone
        // (light only) leaves it as it was.
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let w = [0.0, 0.0, 0.5, 0.5];
        let plain = cpu.compose_shadow_map(w, 0.9);
        let shade = GroundLab { l18: EdgeLab { deckshade: 1.0, ..EdgeLab::OFF }.uniform_deck(), ..GroundLab::default() };
        assert_eq!(cpu.compose_shadow_map_lab(w, 0.9, &shade), plain);
        let relief = GroundLab { l18: on, ..GroundLab::default() };
        assert_ne!(cpu.compose_shadow_map_lab(w, 0.9, &relief), plain);
        assert_ne!(relief.key(), shade.key());
    }

    /// varheight: the clouds raised by a smooth field within RAISE_SPAN of the slab (less under the
    /// deck), never so steep that a cloud is cut (the blocky clouds in stills of 2026-12-13), still
    /// different across the sky; its top never leaving the slab; the ground map moves the raised
    /// clouds' shadows along the light and is the old map with the key off.
    #[test]
    fn varheight_raises_clouds_within_the_slab() {
        let on = EdgeLab { varheight: 1.0, ..EdgeLab::OFF }.uniform_height();
        let fair = [1.0, 0.0, 0.0, 0.0];
        for i in 0..=20 {
            let r = cloud_raise(on, fair, -1.0 + 0.1 * i as f32);
            assert!((0.0..=RAISE_SPAN + 1e-6).contains(&r), "{r}");
            // The cloud's top in the slab: its raise plus its own top, squeezed to the slab, at most 1.
            for top in [0.18f32, 0.6, 1.0] {
                assert!(r + top.min(1.0 - r) <= 1.0 + 1e-6);
            }
        }
        assert_eq!(cloud_raise(on, fair, -1.0), 0.0);
        assert!((cloud_raise(on, fair, 1.0) - RAISE_SPAN).abs() < 1e-6);
        assert!((cloud_raise(on, fair, 0.0) - 0.5 * RAISE_SPAN).abs() < 1e-6, "the middle value halfway");
        let under_deck = cloud_raise(on, [0.0, 0.5, 0.5, 0.0], 1.0);
        assert!((under_deck - RAISE_SPAN * 0.7).abs() < 1e-6, "less under the deck: {under_deck}");
        // No cliff: on the fair slab the raise changes by at most the bound across 5,000 units, the
        // bound a few hundred units, sampled over the whole map (three days, one mid-turn) in 1,000
        // unit steps both ways and on the diagonal; and still different across the sky.
        let slab = slab_height(1.0);
        let bound = raise_gradient_bound(slab, 5_000.0);
        assert!(bound < 600.0 && bound > 500.0, "{bound}");
        let step = 1_000.0 / ARCHETYPE_WORLD_SPAN;
        let mut steepest = 0.0f32;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for l15 in [Vec4::ZERO, Vec4::new(3.0, 5.0, 0.0, 0.0), Vec4::new(3.0, 5.0, 0.4, 0.0)] {
            let at = |u: f32, v: f32| cloud_raise(on, fair, raise_field(Vec2::new(u, v), l15)) * slab;
            for i in 0..280 {
                for j in (0..280).step_by(7) {
                    let (u, v) = (i as f32 * step, j as f32 * step);
                    let r = at(u, v);
                    lo = lo.min(r);
                    hi = hi.max(r);
                    for (du, dv) in [(5.0, 0.0), (0.0, 5.0), (3.5355, 3.5355)] {
                        steepest = steepest.max((at(u + du * step, v + dv * step) - r).abs());
                    }
                }
            }
        }
        assert!(steepest <= bound + 1.0, "steepest {steepest} over the bound {bound}");
        assert!(hi - lo > 0.4 * RAISE_SPAN * slab, "the sky's clouds at different heights: {lo}..{hi}");
        // The field wraps with the maps (no seam where they repeat).
        for v in [0.0f32, 0.37, 0.81] {
            assert!((raise_field(Vec2::new(0.0, v), Vec4::ZERO) - raise_field(Vec2::new(1.0 - 1e-6, v), Vec4::ZERO)).abs() < 1e-3);
        }
        // The shaders read it at the column's own map position (no lean), in the march, the shadow
        // field and the cloud IBL, with the same field and span.
        for (name, src, call) in [
            ("march", include_str!("cloud_archetype_march.wesl"), "arch_cloud_raise(pos.xz * vc_arch.map_xform.z + vc_arch.map_xform.xy)"),
            ("field", include_str!("cloud_shadow_field.wesl"), "raise = arch_cloud_raise(uv);"),
            ("ibl", include_str!("cloud_ibl.wesl"), "raise = arch_cloud_raise(base_uv);"),
        ] {
            assert!(src.contains(call), "{name}");
            assert!(src.contains("const ARCH_RAISE_CELLS: f32 = 4.0;") && src.contains("const ARCH_RAISE_SPAN: f32 = 0.14;"), "{name}");
            assert!(src.contains("let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), q - cell);"), "{name}");
            assert!(src.contains("* ARCH_RAISE_SPAN * (1.0 - 0.6 * deck) * (0.5 + 0.5 * clamp(v, -1.0, 1.0));"), "{name}");
            assert!(!src.contains("arch_cloud_vars_ramp(uv, 4u"), "{name}: not the per-cloud lattice");
        }
        assert_eq!((RAISE_CELLS, RAISE_SPAN), (4.0, 0.14));
        // The light's move: along the light's horizontal part, longer as it gets low.
        let high = ground_raise_shift(Vec3::new(0.3, 0.9, 0.1).normalize(), 26_000.0);
        let low = ground_raise_shift(Vec3::new(0.9, 0.3, 0.1).normalize(), 26_000.0);
        assert!(high.x > 0.0 && low.x > high.x && low.length() < 26_000.0 / 0.2 / ARCHETYPE_WORLD_SPAN + 1e-6);
        // The ground map: the same with the key off, changed with it on.
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let plain = cpu.compose_shadow_map(fair, 0.35);
        let off = GroundLab { raise_shift: high, ..GroundLab::default() };
        assert_eq!(cpu.compose_shadow_map_lab(fair, 0.35, &off), plain);
        let raised = GroundLab { l19: on, raise_shift: high, ..GroundLab::default() };
        assert_ne!(cpu.compose_shadow_map_lab(fair, 0.35, &raised), plain);
        let moved = GroundLab { raise_shift: low, ..raised };
        assert_ne!(raised.key(), moved.key(), "a lower light recomposes the map");
    }

    /// The high layer: its amount from the weather's upper layer (layer 0's own alpha from the
    /// composed covers) or its cloud amount, times the day's factor; its own drift; the cirrus
    /// veil fading by `high`; nothing in the shadow field or on the ground.
    #[test]
    fn high_layer_takes_the_weathers_upper_layer() {
        use crate::cloud_shadows::WeatherCover;
        let cover = |id: u32, mean: f32, s0: f32| Some(WeatherCover { id, mean, shares: [s0, 0.0, 0.0, mean - s0] });
        // Layer 0 alone: its share is its own alpha.
        let presence = |w: &[Option<WeatherCover>; 2], live: [(Option<u32>, f32); 2]| upper_layer_presence(w, live).unwrap();
        assert!((presence(&[cover(1, 0.3, 0.3), None], [(Some(1), 1.0), (None, 0.0)]) - 0.3).abs() < 1e-6);
        // Behind a lower layer: its share over what the lower layer lets through.
        let p = presence(&[cover(1, 0.5, 0.2), None], [(Some(1), 1.0), (None, 0.0)]);
        assert!((p - 0.2 / 0.7).abs() < 1e-6, "{p}");
        // A fade: the two weathers by their shares; none composed, none.
        let p = presence(&[cover(1, 0.4, 0.4), cover(2, 0.2, 0.0)], [(Some(1), 0.25), (Some(2), 0.75)]);
        assert!((p - 0.1).abs() < 1e-6, "{p}");
        assert_eq!(upper_layer_presence(&[None, None], [(Some(1), 1.0), (None, 0.0)]), None);
        // An incoming weather's cover landing mid-fade: the eased presence moves on without a step,
        // and a snap (a time jump) takes the new value at once.
        let mut atmo = CloudAtmosphereState { snapped: false, ..Default::default() };
        let before = upper_layer_presence(&[cover(1, 0.4, 0.4), None], [(Some(1), 0.7), (Some(2), 0.3)]);
        assert!((before.unwrap() - 0.4).abs() < 1e-6);
        atmo.ease_upper(before, 1.0 / 60.0);
        atmo.ease_upper(None, 1.0 / 60.0);
        assert_eq!(atmo.upper, before, "no cover composed: it holds");
        let landed = upper_layer_presence(&[cover(1, 0.4, 0.4), cover(2, 0.2, 0.0)], [(Some(1), 0.7), (Some(2), 0.3)]);
        assert!((landed.unwrap() - 0.28).abs() < 1e-6);
        atmo.ease_upper(landed, 1.0 / 60.0);
        let eased = atmo.upper.unwrap();
        let held = before.unwrap();
        assert!(eased < held && held - eased < 0.01, "a small move toward 0.28, not the step: {eased}");
        atmo.snapped = true;
        atmo.ease_upper(landed, 1.0 / 60.0);
        assert!((atmo.upper.unwrap() - 0.28).abs() < 1e-6);
        // The terms: high times the larger of the upper layer and the amount times the day's cover
        // (0.5 without the day keys); the veil's fade.
        let e = EdgeLab { high: 1.0, highscale: 9.0, highwisp: 0.3, ..EdgeLab::OFF };
        let (t, l20, _) = high_layer_terms(&e, 0.6, 0.29, Vec4::ZERO, 10.0);
        assert!((t.x - 0.3).abs() < 1e-6 && t.y == 4.0 && t.z == 0.3 && l20.z == 1.0, "{t} {l20}");
        let (t, _, _) = high_layer_terms(&e, 0.0, 0.29, Vec4::ZERO, 10.0);
        assert!((t.x - 0.145).abs() < 1e-6, "an empty layer 0: the amount: {t}");
        let half = EdgeLab { high: 0.5, ..e };
        assert!((high_layer_terms(&half, 0.6, 0.29, Vec4::ZERO, 10.0).0.x - 0.15).abs() < 1e-6);
        // The veil's fade is continuous in the layer's amount: the whole of `high` from the ramp up,
        // less below it, and 0 (the veil as shipped) where the layer's amount reaches 0.
        assert_eq!(high_layer_terms(&half, 0.6, 0.29, Vec4::ZERO, 10.0).1.z, 0.5);
        let mut last = 0.0;
        for i in 0..=40 {
            let x = 0.3 * i as f32 / 40.0;
            let fade = high_layer_terms(&half, x, 0.0, Vec4::ZERO, 10.0).1.z;
            assert!(fade >= last && fade - last <= 0.5 * 0.0075 / HIGH_VEIL_RAMP + 1e-6, "{x}: {last} -> {fade}");
            last = fade;
        }
        assert_eq!(high_layer_terms(&half, 0.0, 0.0, Vec4::ZERO, 10.0).1.z, 0.0);
        assert!(high_layer_terms(&half, 1e-6, 0.0, Vec4::ZERO, 10.0).1.z < 1e-4);
        // The day's terms: a patch-or-two day without the day keys; with them about a third of the
        // days none, under half a patch or two, a fifth a broad sheet; the form within 0..1; both
        // continuous over midnight.
        assert_eq!(high_day_terms(Vec4::ZERO), [0.5, 0.35]);
        let (mut none, mut patch, mut sheet) = (0u32, 0u32, 0u32);
        for d in 1..=2000 {
            let day = f64::from(d);
            let [cover, form] = high_day_terms(day_deal_terms(day + 0.5, 1.0));
            assert!((0.0..1.0).contains(&form), "{form}");
            match cover {
                0.0 => none += 1,
                c if (0.3..=0.7).contains(&c) => patch += 1,
                c if (1.3..=1.6).contains(&c) => sheet += 1,
                c => panic!("day {d}: {c}"),
            }
            let before = high_day_terms(day_deal_terms(day + 1.0 - 1e-7, 1.0));
            let after = high_day_terms(day_deal_terms(day + 1.0, 1.0));
            assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3, "day {d}: {before:?} {after:?}");
        }
        let share = |n: u32| n as f32 / 2000.0;
        assert!((share(none) - 0.35).abs() < 0.08 && (share(patch) - 0.45).abs() < 0.08 && (share(sheet) - 0.20).abs() < 0.08, "{none} {patch} {sheet}");
        // Its own drift: slow, across the low clouds'; half the wrap on each axis at the clock's
        // start, as before #8209, and continuous from there to its first wrap half a cycle on
        // (the wraps themselves: `high_drift_wrap_is_hidden_by_its_second_phase`).
        assert_eq!(high_drift(0.0), (Vec2::splat((HIGH_DRIFT_WRAP * 0.5) as f32), 0.0, 0.0));
        let a = high_drift(100.0).0;
        let b = high_drift(101.0).0;
        assert!((b - a).length() < 100.0 && (b - a).dot(Vec2::new(180.0, 110.0)) < 0.0);
        let mut prev = high_drift(0.0).0;
        for i in 1..(HIGH_DRIFT_CYCLE * 0.05) as u32 {
            let d = high_drift(f64::from(i) * 10.0).0;
            assert!((d - prev).length() < 1_000.0, "a wrap at {} s", i * 10);
            prev = d;
        }
        // Nothing of it in the shadow field, the cloud IBL or the ground map.
        for src in [include_str!("cloud_shadow_field.wesl"), include_str!("cloud_ibl.wesl")] {
            assert!(!src.contains("lab19.y") && !src.contains("lab20.") && !src.contains("lab21."));
        }
    }

    /// How far the high layer's second drift phase stands from the first: half a cycle of the
    /// drift, world units (cloud_archetype_march.wesl `ARCH_HIGH_PHASE_STEP`, [`high_drift`]).
    const HIGH_DRIFT_PHASE_STEP: [f32; 2] = [-2_016_000.0, 1_296_000.0];

    /// A made-up stand-in for the high layer's reads (#8209): repeating waves along turned axes at
    /// periods that are no whole number of one another and scale with `highscale`, as the shader's
    /// texture reads are (cloud_archetype_march.wesl `arch_eval_high`); the textures themselves are
    /// not needed to show where a jump of the drift would show.
    fn high_read_stand_in(p: Vec2, scale: f64) -> f64 {
        const READS: [(f64, f64); 6] =
            [(0.0, 56_250.0), (6.5, 134_750.0), (-5.5, 144_500.0), (4.0, 30_800.0), (-6.0, 16_170.0), (90.0, 15_000.0)];
        let wind = f64::atan2(-0.5408, 0.8412);
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        READS
            .iter()
            .enumerate()
            .map(|(i, &(turn, period))| {
                let a = wind + turn.to_radians();
                let along = x * a.cos() + y * a.sin();
                (std::f64::consts::TAU * along / (period * scale) + i as f64).cos()
            })
            .sum()
    }

    /// The layer as the march draws it at cloud clock `t`, for a point `x` of its shell: the
    /// first phase's read mixed with the second phase's by the fade, the second phase's drift
    /// summed in f32 as the shader sums it.
    fn high_layer_seen(t: f64, x: Vec2, scale: f64) -> f64 {
        let (d, fade, side) = high_drift(t);
        let first = high_read_stand_in(x + d, scale);
        if fade <= 0.0 {
            return first;
        }
        let second = high_read_stand_in(x + d + side * Vec2::from(HIGH_DRIFT_PHASE_STEP), scale);
        first + (second - first) * f64::from(fade)
    }

    #[test]
    fn high_drift_wrap_is_hidden_by_its_second_phase() {
        // The step is half a cycle of the drift, and the march's constant is the same.
        for axis in 0..2 {
            assert_eq!(f64::from(HIGH_DRIFT_PHASE_STEP[axis]), HIGH_DRIFT_PER_SEC[axis] * HIGH_DRIFT_CYCLE * 0.5);
        }
        assert!(include_str!("cloud_archetype_march.wesl")
            .contains("const ARCH_HIGH_PHASE_STEP: vec2<f32> = vec2<f32>(-2016000.0, 1296000.0);"));
        let points = [Vec2::ZERO, Vec2::new(12_345.0, -67_890.0), Vec2::new(-150_000.0, 98_000.0), Vec2::new(301_000.0, 4_000.0)];
        let (half, eps) = (HIGH_DRIFT_CYCLE * 0.5, 1.0e-3);
        let mut raw_jumps = 0;
        // The first phase wraps at half a cycle and every cycle after (and before the clock's
        // start: a clock moved back); the second phase at every whole cycle.
        for k in -2..=6 {
            for wrap in [half + f64::from(k) * HIGH_DRIFT_CYCLE, f64::from(k) * HIGH_DRIFT_CYCLE] {
                let (before, after) = (high_drift(wrap - eps), high_drift(wrap + eps));
                for scale in [0.25, 1.0, 2.3, 4.0] {
                    for &x in &points {
                        let (a, b) = (high_layer_seen(wrap - eps, x, scale), high_layer_seen(wrap + eps, x, scale));
                        assert!((a - b).abs() < 0.01, "a jump at {wrap} s (scale {scale}, {x}): {a} -> {b}");
                        let raw = high_read_stand_in(x + before.0, scale) - high_read_stand_in(x + after.0, scale);
                        if raw.abs() > 0.1 {
                            raw_jumps += 1;
                        }
                    }
                }
                // At the first phase's wrap only the second phase shows; at the second's, none of it.
                let whole = (wrap - half).rem_euclid(HIGH_DRIFT_CYCLE) < 1.0 || (wrap - half).rem_euclid(HIGH_DRIFT_CYCLE) > HIGH_DRIFT_CYCLE - 1.0;
                if whole {
                    assert!(before.1 > 0.999 && after.1 > 0.999 && before.2 == -1.0 && after.2 == 1.0, "{wrap}: {before:?} {after:?}");
                } else {
                    assert_eq!((before.1, after.1), (0.0, 0.0), "{wrap}");
                }
            }
        }
        // The test would see a jump: without the second phase the reads move at the wraps.
        assert!(raw_jumps > 50, "{raw_jumps}");
        // The fade: continuous, 0 outside its window and smooth within it; both phases held to
        // 0..2^23 on each axis; the march reads twice only within the window.
        let mut last = high_drift(half - HIGH_DRIFT_FADE - 50.0);
        assert_eq!(last.1, 0.0);
        let mut t = half - HIGH_DRIFT_FADE - 50.0;
        while t < half + HIGH_DRIFT_FADE + 50.0 {
            t += 0.5;
            let now = high_drift(t);
            assert!((now.1 - last.1).abs() < 0.003, "{t}: {} -> {}", last.1, now.1);
            last = now;
        }
        assert_eq!(last.1, 0.0);
        let mut twice = 0;
        for i in 0..200_000 {
            let t = f64::from(i) * 7.31 - 300_000.0;
            let (d, fade, side) = high_drift(t);
            let second = d + side * Vec2::from(HIGH_DRIFT_PHASE_STEP);
            for v in [d, second] {
                assert!(v.min_element() >= 0.0 && f64::from(v.max_element()) <= HIGH_DRIFT_WRAP, "{t}: {v}");
            }
            if fade > 0.0 {
                twice += 1;
            }
        }
        let share = f64::from(twice) / 200_000.0;
        assert!((share - 2.0 * HIGH_DRIFT_FADE / HIGH_DRIFT_CYCLE).abs() < 0.002, "{share}");
        // Through the window the layer seen moves only by its drift and the fade's turn: at 1 s
        // steps no change larger than the stand-in's waves at the drift's speed allow plus the
        // fade's steepest second (smoothstep's 1.5 over the window) times the stand-in's range.
        let speed = Vec2::from([HIGH_DRIFT_PER_SEC[0] as f32, HIGH_DRIFT_PER_SEC[1] as f32]).length() as f64;
        let waves: f64 = [56_250.0, 134_750.0, 144_500.0, 30_800.0, 16_170.0, 15_000.0].iter().map(|p| std::f64::consts::TAU * speed / p).sum();
        let bound = waves + 1.5 / HIGH_DRIFT_FADE * 12.0;
        let mut prev = high_layer_seen(half - 400.0, points[1], 1.0);
        for i in 1..=800 {
            let now = high_layer_seen(half - 400.0 + f64::from(i), points[1], 1.0);
            assert!((now - prev).abs() < bound, "{i}: {prev} -> {now}");
            prev = now;
        }
    }

    #[test]
    fn cpu_shadow_map_composition_preserves_clear_sky_and_overcast_breaks() {
        let baked = bake_all();
        let cpu = CloudArchetypeCpuMaps::from_baked(&baked);
        assert_eq!(cpu.rg.len(), ARCHETYPE_COUNT as usize);
        let fair = cpu.compose_shadow_map([1.0, 0.0, 0.0, 0.0], 0.30);
        assert_eq!(fair.len(), (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize);
        let fair_max = *fair.iter().max().unwrap();
        let fair_min = *fair.iter().min().unwrap();
        assert_eq!(fair_max, 255, "open desert sky stays fully sunlit");
        assert!(fair_min < 170, "cumulus cores cast real ground shadow (min={fair_min})");

        let overcast = cpu.compose_shadow_map([0.0, 0.0, 1.0, 0.0], 0.85);
        let ov_max = *overcast.iter().max().unwrap();
        let ov_min = *overcast.iter().min().unwrap();
        assert!(ov_max >= 230, "overcast sky breaks stay luminous (max={ov_max})");
        assert!(ov_min < 140, "overcast wave bellies carve valley shade (min={ov_min})");
    }

    #[test]
    fn archetype_drift_is_in_the_unit_square_and_wraps() {
        assert_eq!(archetype_drift_uv([0.0, 0.0], 0.0), Vec2::ZERO, "no drift, no time: no offset");
        let in_unit = |v: Vec2| (0.0..1.0).contains(&v.x) && (0.0..1.0).contains(&v.y);
        for drift in [[0.0, 0.0], [1.5, -2.25], [-1e-12, -1e-12], [1e6, -1e6], [-3.0, 7.0]] {
            for secs in [0.0, 0.5, 1_000.0, 123_456.789, 1e9] {
                let uv = archetype_drift_uv(drift, secs);
                assert!(in_unit(uv), "drift={drift:?} secs={secs}: {uv:?}");
            }
        }
        // One whole span of the fixed drift's travel along u lands on the same u.
        let span = f64::from(ARCHETYPE_WORLD_SPAN);
        let a = archetype_drift_uv([0.0, 0.0], 3.0);
        let b = archetype_drift_uv([0.0, 0.0], 3.0 + span / FIXED_DRIFT_U_PER_SEC);
        let du = (a.x - b.x).abs();
        assert!(du.min(1.0 - du) < 1e-4, "u wraps after one span: {a:?} {b:?}");
        // The weather's drift wraps too: a whole span of it is no shift.
        let whole = span / 60_000.0;
        let c = archetype_drift_uv([0.25, 0.75], 10.0);
        let d = archetype_drift_uv([0.25 + whole, 0.75 - whole], 10.0);
        let dd = (c - d).abs();
        assert!(dd.min(Vec2::ONE - dd).max_element() < 1e-4, "{c:?} {d:?}");
        // Just under a whole repeat narrows to 0, not 1.
        assert_eq!(wrap_unit(-1e-12), 0.0);
        assert_eq!(wrap_unit(1.0), 0.0);
        assert_eq!(wrap_unit(0.25), 0.25);
    }

    /// #5492: the cloud terms' finer lines (debug level) only while a stretched fade runs, not after
    /// it, where `Look::stretched` stays as decided; main's coarser rule (info) is the amount alone.
    #[test]
    fn the_fine_cloud_lines_only_in_a_stretched_fade() {
        use fnv_world::sky::Weather;
        let mut sky = crate::sky::SkyState::default();
        (sky.look.stretched, sky.look.prev) = (true, Some(Weather { form_id: 1, ..Default::default() }));
        assert!(fine_terms_logging(&sky), "a stretched fade");
        sky.look.prev = None;
        assert!(sky.look.stretched && !fine_terms_logging(&sky), "its fade over, the stretch kept: no finer lines");
        (sky.look.stretched, sky.look.prev) = (false, Some(Weather { form_id: 1, ..Default::default() }));
        assert!(!fine_terms_logging(&sky), "a fade not stretched");
        let last = LoggedTerms { amount: 0.30, weights: [1.0, 0.0, 0.0, 0.0], step: 4 };
        let now = LoggedTerms { amount: 0.33, weights: [0.97, 0.03, 0.0, 0.0], step: 5 };
        assert!(!last.due(&now, false) && last.due(&now, true), "0.03: a fine line, no coarse one");
        assert!(last.due(&LoggedTerms { amount: 0.36, ..now }, false), "0.06: a coarse line");
    }

    /// #6078: the archetype march draws only when traced, with the archetype uniform active, the
    /// aerial LUT active (the trace's `NVF_AERIAL_LUT` variant) and an amount the shader draws;
    /// every other traced frame is the refined march's. Each consumer follows this one decision:
    /// the light volume is not swept and the cloud shadows take the archetype map only then.
    /// #5492: the archetype clouds fade in over the amounts just above the march's cut, so the
    /// march stopping at [`MIN_DRAWN_AMOUNT`] cuts nothing visible; at and above
    /// [`HANDOVER_AMOUNT`] (the shape's floor) they are drawn whole, as before. The share reaches
    /// what is drawn: the uniform's cloud density (`ground_bounce.w`, which the march, the IBL and
    /// the shadow field scale by), the cirrus veil (`sky_horizon.w`) and the high layer (`lab19.y`)
    /// in `update_cloud_archetype_uniform`, and the published ground shadow's strength in
    /// cloud_shadows.rs `override_archetype_cloud_shadows` (read from the source: the systems need
    /// the baked volumes and the GPU's images to run).
    #[test]
    fn the_archetype_clouds_fade_out_before_the_march_stops() {
        assert_eq!((drawn_share(0.0), drawn_share(MIN_DRAWN_AMOUNT), drawn_share(f32::NAN)), (0.0, 0.0, 0.0));
        assert_eq!((drawn_share(HANDOVER_AMOUNT), drawn_share(0.289), drawn_share(1.0)), (1.0, 1.0, 1.0));
        let mut last = 0.0f32;
        for i in 0..=100 {
            let share = drawn_share(MIN_DRAWN_AMOUNT + (HANDOVER_AMOUNT - MIN_DRAWN_AMOUNT) * i as f32 / 100.0);
            assert!(share >= last && share - last < 0.02, "smooth and rising: {last} -> {share}");
            last = share;
        }
        // Below the floor the shape no longer thins with the amount: the fade is what thins it.
        let fair = [1.0, 0.0, 0.0, 0.0];
        assert_eq!(shape_params(fair, 0.004).t, shape_params(fair, HANDOVER_AMOUNT).t);
        // The wiring, each system's own body (to its closing brace at the line's start).
        let body = |src: &'static str, start: &str| {
            let src = src.replace('\r', "");
            let from = src.find(start).unwrap_or_else(|| panic!("{start}"));
            let len = src[from..].find("\n}\n").expect("its end");
            src[from..from + len].to_string()
        };
        let uniform = body(include_str!("cloud_archetypes.rs"), "fn update_cloud_archetype_uniform(");
        for term in [
            "let share = drawn_share(amount);",
            "Vec4::new(0.0, high_terms.x * share, high_terms.y, high_terms.z)",
            "sky_horizon: sky_horizon.extend(cirrus_strength * share),",
            "ground_bounce: ground_bounce.extend(density_mult * day_dens * share),",
        ] {
            assert!(uniform.contains(term), "the uniform: {term}");
        }
        let shadows = body(include_str!("cloud_shadows.rs"), "pub(crate) fn override_archetype_cloud_shadows(");
        assert!(shadows.contains("* crate::cloud_archetypes::drawn_share(mean_cover),"), "the ground shadow's strength");
    }

    #[test]
    fn the_march_that_draws_decides_the_cloud_shadow_source() {
        use CloudMarch::*;
        assert_eq!(CloudMarch::decide(true, true, 0.289, true), Archetype, "Goodsprings at noon, NVWastelandClear");
        assert_eq!(CloudMarch::decide(false, true, 0.289, true), NotTraced, "nothing traced: no march");
        assert_eq!(CloudMarch::decide(true, false, 0.289, true), Refined, "bake pending or no cover");
        assert_eq!(CloudMarch::decide(true, true, 0.289, false), Refined, "no aerial LUT: no archetype variant");
        assert_eq!(CloudMarch::decide(true, true, MIN_DRAWN_AMOUNT, true), Refined, "at the shader's floor");
        assert_eq!(CloudMarch::decide(true, true, f32::NAN, true), Refined, "an amount that is not a number");
        assert!(Archetype.archetype() && !Refined.archetype() && !NotTraced.archetype());
        assert_eq!(CloudMarch::default(), NotTraced);
        for m in [NotTraced, Refined, Archetype] {
            assert!(!m.line().is_empty());
        }
        // The shader's floor is this constant (cloud_archetype_march.wesl, cloud_ibl.wesl).
        assert!(include_str!("cloud_archetype_march.wesl").contains("vc_arch.map_xform.w > 0.002"));
        assert!(include_str!("cloud_ibl.wesl").contains("vc_arch.map_xform.w <= 0.002"));
    }

    #[test]
    fn the_fair_lift_follows_the_fair_weight_clamped() {
        assert_eq!(fair_altitude_lift(0.0), 0.0);
        assert_eq!(fair_altitude_lift(1.0), FAIR_ALTITUDE_LIFT);
        assert_eq!(fair_altitude_lift(0.5), FAIR_ALTITUDE_LIFT * 0.5);
        assert_eq!(fair_altitude_lift(-0.3), 0.0, "clamped below");
        assert_eq!(fair_altitude_lift(1.7), FAIR_ALTITUDE_LIFT, "clamped above");
        // Bit for bit the expression both call sites used before the helper.
        for w in [0.0f32, 0.1, 0.37, 0.9, 1.0] {
            assert_eq!(fair_altitude_lift(w).to_bits(), (FAIR_ALTITUDE_LIFT * w.clamp(0.0, 1.0)).to_bits());
        }
    }

    /// The curl map: four channels, its whole level chain, each channel about one half and
    /// reaching toward both ends; the shader's constants for the volumes are the bake's.
    #[test]
    fn the_curl_map_has_four_channels_and_its_levels() {
        let bytes = bake_curl_map();
        let chain: usize = (0..CURL_MIPS).map(|m| ((CURL_SIZE >> m).max(1).pow(2) * 4) as usize).sum();
        assert_eq!(bytes.len(), chain);
        assert_eq!(CURL_SIZE >> (CURL_MIPS - 1), 1, "the chain ends at one texel");
        let level0 = &bytes[..(CURL_SIZE * CURL_SIZE * 4) as usize];
        // R and G are one vector and share one scale (the direction is kept), so the longer of
        // the two reaches an end; B and A have a scale each.
        let mut slack = [0u8; 4];
        for (c, slot) in slack.iter_mut().enumerate() {
            let ch: Vec<u8> = level0.iter().skip(c).step_by(4).copied().collect();
            let (lo, hi) = (*ch.iter().min().unwrap(), *ch.iter().max().unwrap());
            let mean = ch.iter().map(|&b| f32::from(b)).sum::<f32>() / ch.len() as f32 / 255.0;
            *slot = lo.min(255 - hi);
            assert!((0.35..0.65).contains(&mean), "channel {c}: mean {mean}");
        }
        assert!(slack[0].min(slack[1]) <= 1, "R or G reaches one end: {slack:?}");
        assert!(slack[2] <= 1 && slack[3] <= 1, "B and A reach one end: {slack:?}");
        let source = include_str!("cloud_archetype_march.wesl");
        assert_eq!((crate::cloud_noise::DETAIL_WISP_MIX, crate::cloud_noise::DETAIL_BILLOW_MIX), (0.45, 0.40));
        assert!(source.contains("const ARCH_DETAIL_WISP_MIX: f32 = 0.45;") && source.contains("const ARCH_DETAIL_BILLOW_MIX: f32 = 0.40;"));
        // The shader's periods are the volumes' repeats.
        assert!(source.contains("const ARCH_INV_SHAPE: f32 = 1.0 / 32768.0;") && source.contains("const ARCH_INV_DETAIL: f32 = 1.0 / 16384.0;"));
        assert_eq!((crate::cloud_noise::SHAPE_REPEAT, crate::cloud_noise::DETAIL_REPEAT), (32_768.0, 16_384.0));
    }

    /// Optional preview exporter (run only when `NVF_EXPORT_ARCHETYPE_PREVIEWS` is set).
    #[test]
    fn export_archetype_previews_when_requested() {
        let Some(dir) = crate::dev_aids::var("NVF_EXPORT_ARCHETYPE_PREVIEWS") else { return };
        let baked = bake_all();
        let stride = layer_mip0_stride();
        let side = ARCHETYPE_SIZE;
        std::fs::create_dir_all(&dir).expect("create preview dir");
        for layer in 0..ARCHETYPE_COUNT as usize {
            let base = layer * stride;
            let mip0 = &baked.archetype_array_bytes[base..base + (side * side * 4) as usize];
            // Write raw RGBA8 buffer for quick Python PIL sheet assembly.
            let path = format!("{dir}/archetype_{layer}.rgba");
            std::fs::write(&path, mip0).expect("write raw rgba");
            if layer >= 2 {
                continue;
            }
            // Grey pictures (binary PGM): the potential, and the coverage at three cloud amounts.
            let pgm = |name: String, bytes: Vec<u8>| {
                let mut file = format!("P5\n{side} {side}\n255\n").into_bytes();
                file.extend_from_slice(&bytes);
                std::fs::write(format!("{dir}/{name}.pgm"), file).expect("write pgm");
            };
            pgm(format!("potential_{layer}"), mip0.as_chunks::<4>().0.iter().map(|px| px[0]).collect());
            let mut weights = [0.0f32; 4];
            weights[layer] = 1.0;
            for amount in [0.15f32, 0.30, 0.50] {
                let shape = shape_params(weights, amount);
                let cover = mip0.as_chunks::<4>().0.iter().map(|px| (shape.cover(f32::from(px[0]) / 255.0) * 255.0 + 0.5) as u8).collect();
                pgm(format!("cover_{layer}_amount_{:02}", (amount * 100.0).round() as u32), cover);
            }
        }
        // Grey pictures of the noise the fair and broken layers read (binary PGM): the curl
        // map's four channels at level 0, and the middle Z slice of the shape volume and of each
        // detail channel (white is what the noise removes).
        let grey = |name: &str, n: u32, bytes: Vec<u8>| {
            let mut file = format!("P5\n{n} {n}\n255\n").into_bytes();
            file.extend_from_slice(&bytes);
            std::fs::write(format!("{dir}/{name}.pgm"), file).expect("write pgm");
        };
        let curl0 = &baked.curl_bytes[..(CURL_SIZE * CURL_SIZE * 4) as usize];
        std::fs::write(format!("{dir}/curl.rgba"), curl0).expect("write curl");
        for (c, name) in ["curl_r", "curl_g", "curl_b", "curl_a"].into_iter().enumerate() {
            grey(name, CURL_SIZE, curl0.iter().skip(c).step_by(4).copied().collect());
        }
        let volumes = crate::cloud_noise::production_volumes();
        let slice = |v: &crate::cloud_noise::NoiseVolume, c: usize| -> Vec<u8> {
            let (n, ch) = (v.size as usize, v.channels as usize);
            let from = (n / 2) * n * n * ch;
            v.bytes[from..from + n * n * ch].iter().skip(c).step_by(ch).copied().collect()
        };
        grey("shape_slice", volumes.shape.size, slice(&volumes.shape, 0));
        for (c, name) in ["detail_r_slice", "detail_g_slice", "detail_b_slice", "detail_a_slice"].into_iter().enumerate() {
            grey(name, volumes.detail.size, slice(&volumes.detail, c));
        }
        std::fs::write(format!("{dir}/height_lut.rgba"), &baked.height_lut_bytes).expect("write lut");
    }

    #[test]
    fn cloud_altitude_sunset_transmittance_is_continuous_and_reddens_below_horizon() {
        let clear = 0.92;
        let ground_day = crate::sky::physical_sun_transmittance(
            crate::atmo_luts::ATMO_RE + crate::atmo_luts::ATMO_H0,
            0.35,
            crate::atmo_luts::mie_extinction(clear),
        );
        let cloud_day = cloud_altitude_sun_transmittance(0.35, clear);
        assert!(
            (cloud_day - ground_day).length() < 1e-6,
            "by day cloud transmittance should match ground transmittance"
        );
        let just_above = cloud_altitude_sun_transmittance(0.002, clear);
        let just_below = cloud_altitude_sun_transmittance(-0.002, clear);
        assert!(
            (just_above - just_below).length() < 0.06,
            "transmittance must stay continuous across sun_y == 0: {just_above:?} vs {just_below:?}"
        );
        let horizon = cloud_altitude_sun_transmittance(0.0, clear);
        assert!(
            horizon.x > 0.20 && horizon.x > horizon.y * 3.0 && horizon.x > horizon.z * 10.0,
            "horizon cloud beam should be strongly reddened by Rayleigh+Mie+Chappuis: {horizon:?}"
        );
        let twilight = cloud_altitude_sun_transmittance(-0.02, clear);
        assert!(
            twilight.x > 0.08 && twilight.x > twilight.y * 5.0,
            "shallow below-horizon clouds should still catch crimson sunset light: {twilight:?}"
        );
        let deep_night = cloud_altitude_sun_transmittance(-0.085, clear);
        assert!(
            deep_night.length() < 1e-4,
            "sun beam must extinguish cleanly by -0.085 before moon handover: {deep_night:?}"
        );
    }

    #[test]
    fn cell_layers_channel_b_spatial_regime_spans_range_and_tiles() {
        let baked = bake_all();
        let stride = layer_mip0_stride();
        let side = ARCHETYPE_SIZE as usize;
        for layer in [0usize, 1usize] {
            let base = layer * stride;
            let b = |x: usize, y: usize| baked.archetype_array_bytes[base + (y * side + x) * 4 + 2] as i32;
            let mut lo = 255;
            let mut hi = 0;
            let mut inside = 0;
            let mut edge = 0;
            for y in 0..side {
                for x in 0..side {
                    let v = b(x, y);
                    lo = lo.min(v);
                    hi = hi.max(v);
                    if x + 1 < side {
                        inside = inside.max((v - b(x + 1, y)).abs());
                    }
                    if y + 1 < side {
                        inside = inside.max((v - b(x, y + 1)).abs());
                    }
                }
                edge = edge.max((b(0, y) - b(side - 1, y)).abs());
                edge = edge.max((b(y, 0) - b(y, side - 1)).abs());
            }
            assert!(lo <= 5 && hi >= 250, "layer {layer} regime B must span [0, 255]: [{lo}, {hi}]");
            assert!(edge <= inside + 2, "layer {layer} regime B must tile without seam: edge={edge} inside={inside}");
        }
    }

    #[test]
    fn wait_and_fast_travel_advance_cloud_drift() {
        let mut s = CloudAtmosphereState::default();
        let base = AtmosphereInput {
            real_secs: 10.0,
            dt_secs: 0.016,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: 1,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.29,
            instant_changes: 0,
            curve: 0.0,
        };
        s.step(base);
        let secs0 = s.cloud_secs;
        let uv0 = archetype_drift_uv([0.0, 0.0], secs0);

        // Simulate Wait / Fast Travel forward by 4 in-game hours (15:00 -> 19:00) in 1 frame.
        s.step(AtmosphereInput {
            real_secs: 10.016,
            game_hours: 19.0,
            ..base
        });
        assert!(
            (s.cloud_secs - secs0 - 4.0 * GAME_HOUR_TO_CLOUD_SECS).abs() < 0.1,
            "4h Wait should advance cloud_secs by ~480 s: {} -> {}",
            secs0,
            s.cloud_secs
        );
        let uv1 = archetype_drift_uv([0.0, 0.0], s.cloud_secs);
        assert!(
            (uv1 - uv0).length() > 0.05,
            "clouds must visibly move across sky after Wait/Fast Travel: {uv0:?} -> {uv1:?}"
        );

        // Frozen debug phase must stay completely immune to game-hour jumps.
        let mut frozen = CloudAtmosphereState::default();
        frozen.step(AtmosphereInput { frozen_phase: Some(100.0), ..base });
        let f_secs = frozen.cloud_secs;
        frozen.step(AtmosphereInput { frozen_phase: Some(100.0), game_hours: 23.0, ..base });
        assert_eq!(frozen.cloud_secs, f_secs);
    }

    /// Under a frozen scroll clock every step snaps, but only a change (the first step, a clock
    /// jump, an instant weather change) is `snapped_by_change`; with the clock running the two
    /// agree.
    #[test]
    fn a_frozen_clock_snaps_every_frame_but_only_a_change_counts() {
        let base = AtmosphereInput {
            real_secs: 10.0,
            dt_secs: 0.016,
            frozen_phase: Some(100.0),
            game_hours: 15.0,
            interior: false,
            weather_id: 1,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.29,
            instant_changes: 0,
            curve: 0.0,
        };
        let mut s = CloudAtmosphereState::default();
        s.step(base);
        assert!(s.snapped() && s.snapped_by_change(), "the first step");
        s.step(AtmosphereInput { real_secs: 10.016, game_hours: 15.001, ..base });
        assert!(s.snapped() && !s.snapped_by_change(), "frozen, nothing changed");
        s.step(AtmosphereInput { real_secs: 10.032, game_hours: 19.0, ..base });
        assert!(s.snapped_by_change(), "a wait");
        s.step(AtmosphereInput { real_secs: 10.048, game_hours: 19.0, weather_id: 2, ..base });
        assert!(s.snapped_by_change(), "an instant weather change");
        s.step(AtmosphereInput { real_secs: 10.064, game_hours: 19.0, weather_id: 2, ..base });
        assert!(s.snapped() && !s.snapped_by_change());
        let mut live = CloudAtmosphereState::default();
        live.step(AtmosphereInput { frozen_phase: None, ..base });
        live.step(AtmosphereInput { frozen_phase: None, real_secs: 10.016, game_hours: 15.001, ..base });
        assert!(!live.snapped() && !live.snapped_by_change(), "the clock running: neither");
    }

    /// The sky as `sky_follows_game` leaves it on a frame it follows the calendar `c` of the
    /// simulation's world numbered 1 (#7797).
    fn note_played_clock(sky: &mut crate::sky::SkyState, c: &fnv_sim::clock::Calendar) {
        sky.note_calendar(c, 1);
        sky.follow_game_clock(c.hour, c.days_passed);
    }

    /// A sky as a rebuild or a load starts it, before its first calendar note.
    fn fresh_played_sky(c: &fnv_sim::clock::Calendar) -> crate::sky::SkyState {
        let mut sky = crate::sky::SkyState::default();
        (sky.days_passed, sky.hour) = (c.days_passed.floor(), c.hour);
        sky
    }

    /// A new game's calendar (the masters' globals): GameDaysPassed 5.0 at 12:00 on 18 October
    /// 2281, so the whole part of GameDaysPassed turns at noon and the date at midnight.
    const NEW_GAME: fnv_sim::clock::Calendar =
        fnv_sim::clock::Calendar { year: 2281.0, month: 9.0, day: 18.0, hour: 12.0, days_passed: 5.0 };

    /// #7797: the time-jump detector's clock in a played game runs on through the noons and
    /// midnights of a new game without a jump (the old `days_passed * 24 + hour` stepped there),
    /// and a wait of 2, 24 or 50 hours, a script setting the hour, a load and the ends of a
    /// month and a year behave as they should.
    #[test]
    fn played_clock_jumps_only_when_time_is_skipped() {
        use fnv_sim::clock::{Calendar, FineClock};
        let base = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: 0.016,
            frozen_phase: None,
            game_hours: 0.0,
            interior: false,
            weather_id: 1,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.3,
            instant_changes: 0,
            curve: 0.0,
        };
        // Walk `fine` from `c` by `hours` in steps of 0.02 h (1.2 game minutes, under the 3 a
        // jump takes); every step must move the clock by the step and the drift by nothing.
        let walk = |sky: &mut crate::sky::SkyState, s: &mut CloudAtmosphereState, fine: &mut FineClock, mut c: Calendar, hours: f64| {
            let (mut old_steps, mut noons, mut midnights) = (0, 0, 0);
            let mut real = s.cloud_secs - s.jump_offset_secs;
            for _ in 0..(hours / 0.02).round() as usize {
                let (before, old_before) = (sky.clock_hours(), f64::from(sky.days_passed) * 24.0 + f64::from(sky.hour));
                let next = fine.advance(c, 0.02);
                note_played_clock(sky, &next);
                let offset = s.jump_offset_secs;
                real += 0.016;
                s.step(AtmosphereInput { real_secs: real, game_hours: sky.clock_hours(), ..base });
                assert!((sky.clock_hours() - before - 0.02).abs() < 1e-3, "{before} -> {} at {} h", sky.clock_hours(), next.hour);
                assert_eq!(s.jump_offset_secs, offset, "no time jump at {} h on day {}", next.hour, next.day);
                let old = f64::from(sky.days_passed) * 24.0 + f64::from(sky.hour);
                old_steps += usize::from((old - old_before).abs() >= GAME_TIME_JUMP_HOURS * 100.0);
                noons += usize::from(next.days_passed.floor() != c.days_passed.floor() && next.hour > c.hour);
                midnights += usize::from(next.hour < c.hour);
                c = next;
            }
            (c, old_steps, noons, midnights)
        };
        let mut sky = crate::sky::SkyState::default();
        let mut s = CloudAtmosphereState::default();
        let mut fine = FineClock::default();
        note_played_clock(&mut sky, &NEW_GAME);
        let oct_18 = crate::sky::calendar_day_count(2281, 9, 18);
        assert_eq!(sky.clock_hours(), oct_18 * 24.0 + 12.0, "the date's day count * 24 plus the hour");
        s.step(AtmosphereInput { game_hours: sky.clock_hours(), ..base });
        // 50 hours: two midnights and two noons, where the old clock stepped by 24 h each time.
        let (c, old_steps, noons, midnights) = walk(&mut sky, &mut s, &mut fine, NEW_GAME, 50.0);
        assert_eq!((noons, midnights), (2, 2), "the walk crosses both");
        assert_eq!(old_steps, 4, "the old clock jumped at every noon and midnight");
        // Waits and sleeps of 2, 24 and 50 hours in one frame: a jump of exactly as many hours.
        let mut c = c;
        for wait in [2.0, 24.0, 50.0] {
            let (before, offset) = (sky.clock_hours(), s.jump_offset_secs);
            c = fine.advance(c, wait);
            note_played_clock(&mut sky, &c);
            s.step(AtmosphereInput { real_secs: s.cloud_secs - offset + 0.016, game_hours: sky.clock_hours(), ..base });
            assert!((sky.clock_hours() - before - wait).abs() < 1e-3, "a {wait} h wait: {before} -> {}", sky.clock_hours());
            assert!((s.jump_offset_secs - offset - wait * GAME_HOUR_TO_CLOUD_SECS).abs() < 0.5, "a {wait} h wait moves the drift");
        }
        // A script sets the hour (the date stays): a jump by the hours set.
        let before = sky.clock_hours();
        let set = Calendar { hour: if c.hour < 12.0 { c.hour + 5.0 } else { c.hour - 5.0 }, ..c };
        note_played_clock(&mut sky, &set);
        assert!((sky.clock_hours() - before - f64::from(set.hour - c.hour)).abs() < 1e-3);
        // A load (a fresh sky) at 23:30 on 31 October, GameDaysPassed's fraction unrelated to the
        // hour, walked over the month's end: the first note reads the date, no jump after.
        let loaded = Calendar { year: 2281.0, month: 9.0, day: 31.0, hour: 23.5, days_passed: 17.8 };
        let mut sky = fresh_played_sky(&loaded);
        let mut s = CloudAtmosphereState::default();
        let mut fine = FineClock::default();
        note_played_clock(&mut sky, &loaded);
        assert_eq!(sky.clock_hours(), (oct_18 + 13.0) * 24.0 + 23.5);
        s.step(AtmosphereInput { game_hours: sky.clock_hours(), ..base });
        let (after, ..) = walk(&mut sky, &mut s, &mut fine, loaded, 1.0);
        assert_eq!((after.month, after.day), (10.0, 1.0), "over the end of the month");
        // The end of a year, walked.
        let eve = Calendar { year: 2281.0, month: 11.0, day: 31.0, hour: 23.0, days_passed: 80.5 };
        let mut sky = fresh_played_sky(&eve);
        let mut s = CloudAtmosphereState::default();
        let mut fine = FineClock::default();
        note_played_clock(&mut sky, &eve);
        s.step(AtmosphereInput { game_hours: sky.clock_hours(), ..base });
        let (after, ..) = walk(&mut sky, &mut s, &mut fine, eve, 2.0);
        assert_eq!((after.year, after.month, after.day), (2282.0, 0.0, 1.0), "over the end of the year");
    }

    /// #7797: a sky rebuilt in the other half of the day (a worldspace door, a script's
    /// climate: worldspace.rs `carry_sky`) keeps the clouds' clock and its source, so it moves
    /// the clock by nothing and a fast travel through a rebuild still counts as a jump; a sky
    /// made afresh that notes the same calendar reads the same clock: it hangs on no session.
    #[test]
    fn played_clock_holds_over_sky_rebuilds() {
        use fnv_sim::clock::FineClock;
        // The same game on 20 October at 09:00 and at 15:00, GameDaysPassed turned at noon between.
        let at_9 = FineClock::default().advance(NEW_GAME, 24.0 + 21.0);
        let at_15 = FineClock::default().advance(NEW_GAME, 2.0 * 24.0 + 3.0);
        assert_eq!((at_9.day, at_9.hour, at_15.day, at_15.hour), (20.0, 9.0, 20.0, 15.0));
        assert_ne!(at_9.days_passed.floor(), at_15.days_passed.floor(), "the two halves of the day");
        // Noted after noon and rebuilt before the next noon (and the reverse): no jump.
        for (first, hours) in [(at_15, 18.0), (at_9, 6.0)] {
            let later = FineClock::default().advance(first, hours);
            let (date_turned, dp_turned) = (first.day != later.day, first.days_passed.floor() != later.days_passed.floor());
            assert!(date_turned != dp_turned, "the date or GameDaysPassed turned between, not both");
            let mut sky = fresh_played_sky(&first);
            note_played_clock(&mut sky, &first);
            note_played_clock(&mut sky, &later);
            let mut s = CloudAtmosphereState::default();
            let base = AtmosphereInput {
                real_secs: 0.0,
                dt_secs: 0.016,
                frozen_phase: None,
                game_hours: sky.clock_hours(),
                interior: false,
                weather_id: 1,
                prev_id: None,
                fade: 1.0,
                cur_classification: 1,
                prev_classification: None,
                target_amount: 0.3,
                instant_changes: 0,
                curve: 0.0,
            };
            s.follow_clock_source(sky.clock_source());
            s.step(base);
            let mut carried = fresh_played_sky(&later);
            crate::worldspace::carry_climate_sky(&sky, &mut carried, |_| None);
            assert_eq!(carried.clock_hours(), sky.clock_hours(), "carried as it stood");
            assert_eq!(carried.clock_source(), sky.clock_source(), "and its source with it");
            note_played_clock(&mut carried, &later);
            assert_eq!(carried.clock_hours(), sky.clock_hours(), "the next note moves nothing");
            s.follow_clock_source(carried.clock_source());
            s.step(AtmosphereInput { real_secs: 0.016, game_hours: carried.clock_hours(), ..base });
            assert_eq!(s.jump_offset_secs, 0.0, "a rebuild is no time jump");
            // A 6-hour fast travel into another worldspace: the sky is rebuilt there and the
            // clouds count the hours as a jump, no re-seed hiding them.
            let arrived = FineClock::default().advance(later, 6.0);
            let mut there = fresh_played_sky(&arrived);
            crate::worldspace::carry_climate_sky(&carried, &mut there, |_| None);
            note_played_clock(&mut there, &arrived);
            assert!((there.clock_hours() - carried.clock_hours() - 6.0).abs() < 1e-3);
            s.follow_clock_source(there.clock_source());
            s.step(AtmosphereInput { real_secs: 0.032, game_hours: there.clock_hours(), ..base });
            assert!((s.jump_offset_secs - 6.0 * GAME_HOUR_TO_CLOUD_SECS).abs() < 0.5, "a fast travel through a rebuild moves the drift: {}", s.jump_offset_secs);
            let mut fresh = fresh_played_sky(&later);
            note_played_clock(&mut fresh, &later);
            assert_eq!(fresh.clock_hours(), carried.clock_hours(), "a fresh sky noting the same calendar reads the same clock");
        }
    }

    /// A simulation world holding only the calendar `c` in the time globals, as the masters or
    /// a restored save leave it.
    fn calendar_world(c: &fnv_sim::clock::Calendar) -> nvf_play::sim::SimState {
        use fnv_sim::clock::{GAME_DAY, GAME_DAYS_PASSED, GAME_HOUR, GAME_MONTH, GAME_YEAR};
        let mut forms = fnv_sim::FormStore::default();
        let values = [(GAME_YEAR, c.year), (GAME_MONTH, c.month), (GAME_DAY, c.day), (GAME_HOUR, c.hour), (GAME_DAYS_PASSED, c.days_passed)];
        for (id, (edid, value)) in (0x200u32..).zip(values) {
            forms.edids.insert(edid.to_ascii_lowercase(), fnv_sim::FormId(id));
            forms.globals.insert(fnv_sim::FormId(id), value);
        }
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) }
    }

    /// #7797: a `--load` in the order the game runs it, through the real systems
    /// (main.rs `sky_follows_game`, then or before `advance_cloud_atmosphere`): the first frames
    /// hold the masters' calendar (18 October, GameDaysPassed 5) with the save's hour set by hand,
    /// the clock stands under the loading screen, and the save's calendar arrives later in a new
    /// world (nvf-play script.rs `restore_save`). The clouds see no time jump for a save in
    /// either half of the day; a 24-hour wait after it still is one.
    #[test]
    fn load_restores_under_the_loading_screen_without_a_time_jump() {
        use clap::Parser;
        use fnv_sim::clock::FineClock;
        let at_9 = FineClock::default().advance(NEW_GAME, 24.0 + 21.0);
        let at_15 = FineClock::default().advance(NEW_GAME, 2.0 * 24.0 + 3.0);
        for save in [at_9, at_15] {
            for clouds_first in [false, true] {
                let mut app = App::new();
                // The sky as startup makes it for a load: the save header's hour and days passed.
                let mut sky = crate::sky::SkyState::default();
                (sky.days_passed, sky.hour) = (save.days_passed.floor(), save.hour);
                app.insert_resource(calendar_world(&NEW_GAME))
                    .insert_resource(sky)
                    .insert_resource(crate::Args::try_parse_from(["nvforever", "--play"]).unwrap())
                    .insert_resource(CloudAtmosphereState::default())
                    .insert_resource(Time::<()>::default());
                // A cold atmosphere waits for the first measured cover before
                // sampling the clock. Exercise both orders with cover available.
                app.insert_resource(crate::cloud_shadows::CloudCoverPublished(Some(crate::cloud_shadows::CloudCoverOutput {
                    settling: None,
                    uv_scale: Vec2::splat(1.0 / crate::cloud_shadows::REPEAT_UNITS),
                    drift: [0.0; 2],
                    plane_height: 20_000.0,
                    mean_cover: 0.28,
                    layer_cover: [[0.0; 4]; 2],
                    layer_weathers: [None; 2],
                    weathers: [None; 2],
                    left_out: Vec::new(),
                })));
                if clouds_first {
                    app.add_systems(Update, (advance_cloud_atmosphere, crate::sky_follows_game).chain());
                } else {
                    app.add_systems(Update, (crate::sky_follows_game, advance_cloud_atmosphere).chain());
                }
                let jumped = |app: &App| app.world().resource::<CloudAtmosphereState>().jump_offset_secs;
                for _ in 0..4 {
                    app.update();
                }
                let held = app.world().resource::<nvf_play::sim::SimState>().world.calendar().unwrap();
                assert_eq!((held.day, held.hour), (18.0, save.hour), "the masters' date with the save's hour");
                // The save lands, then the clock runs.
                app.world_mut().resource_mut::<nvf_play::sim::SimState>().world = calendar_world(&save).world;
                for _ in 0..8 {
                    app.update();
                    app.world_mut().resource_mut::<nvf_play::sim::SimState>().world.advance_hours(0.0005).unwrap();
                }
                assert_eq!(jumped(&app), 0.0, "a load at {} h (clouds first: {clouds_first}) is no time jump", save.hour);
                app.world_mut().resource_mut::<nvf_play::sim::SimState>().world.advance_hours(24.0).unwrap();
                app.update();
                app.update();
                assert!((jumped(&app) - 24.0 * GAME_HOUR_TO_CLOUD_SECS).abs() < 1.0, "a 24-hour wait after the load: {}", jumped(&app));
            }
        }
    }

    #[test]
    fn region_weather_transition_rolls_smoothly_and_reverses_without_pop() {
        let mut s = CloudAtmosphereState::default();
        let clear = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: 0.1,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: 10,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1, // Pleasant clear
            prev_classification: None,
            target_amount: 0.28,
            instant_changes: 0,
            curve: 0.0,
        };
        s.step(clear);
        assert!(s.weights[0] > 0.85, "starts clear: {:?}", s.weights);

        // Walk into an overcast region trigger whose WTHR fade runs quickly over 4 s.
        let mut prev_amount = s.amount;
        for step in 1..=40 {
            let t = step as f32 * 0.1;
            let fade = (t / 4.0).min(1.0);
            s.step(AtmosphereInput {
                real_secs: f64::from(t),
                dt_secs: 0.1,
                weather_id: 20,
                prev_id: if fade < 1.0 { Some(10) } else { None },
                fade,
                cur_classification: 2, // Cloudy overcast
                prev_classification: if fade < 1.0 { Some(1) } else { None },
                target_amount: 0.28 + 0.57 * fade, // 0.28 -> 0.85 in 4 s
                ..clear
            });
            assert!(
                s.amount >= prev_amount - 1e-5,
                "amount should rise monotonically during Clear->Overcast"
            );
            prev_amount = s.amount;
        }
        // After 4 s, transition should still be rolling gradually (not snapped to 0.85!).
        assert!(
            s.amount < 0.55 && s.weights[2] < 0.45,
            "after 4 s, clouds should still be rolling in smoothly: amount={} w={:?}",
            s.amount,
            s.weights
        );

        // Straddle the region border: walk back into Clear mid-transition; must reverse smoothly!
        let before_rev = s.amount;
        s.step(AtmosphereInput {
            real_secs: 4.1,
            dt_secs: 0.1,
            weather_id: 10,
            prev_id: Some(20),
            fade: 0.02,
            cur_classification: 1,
            prev_classification: Some(2),
            target_amount: 0.28,
            ..clear
        });
        assert!(
            (s.amount - before_rev).abs() < 0.02,
            "reversing on a region border must never pop: {before_rev} -> {}",
            s.amount
        );

        // Continue walking into Overcast for 25 s -> settles cleanly to full Overcast.
        for step in 1..=250 {
            s.step(AtmosphereInput {
                real_secs: 4.1 + step as f64 * 0.1,
                dt_secs: 0.1,
                weather_id: 20,
                prev_id: None,
                fade: 1.0,
                cur_classification: 2,
                prev_classification: None,
                target_amount: 0.85,
                ..clear
            });
        }
        assert!(
            s.amount > 0.82 && s.weights[2] > 0.75,
            "after ~25 s clouds reach full overcast target: amount={} w={:?}",
            s.amount,
            s.weights
        );
    }

    /// #5492: through a fade as long as a stretched one (105 s), on the plain path (curve 0, the
    /// fade's own fraction; the shaped path a stretch brings is `a_shaped_fade_ends_at_the_target`'s
    /// and `reversing_a_shaped_fade_is_continuous`'s), the eased terms move with the fade:
    /// the amount, the weights, the lift and the high layer stay within a second or so of the
    /// fade's own blend all the way (never ahead of it), are within that at the fade's end, and
    /// settle on the new weather a few seconds after; not on a clock of their own. The amount's
    /// target is taken as the game takes it ([`atmosphere_target_amount`]) from a cover as the
    /// producer publishes it: the incoming weather's own cover missing for the first 1.5 s (the
    /// outgoing one held, `settling`), the composed mean recomposed only at each 1/64 of the
    /// fade; the target is the per-frame blend all the same, and the amount rises without pulses.
    #[test]
    fn the_cloud_terms_follow_a_fade_as_long_as_a_stretched_one() {
        use crate::cloud_shadows::{CloudCoverOutput, WeatherCover};
        use fnv_world::sky::Weather;
        const FADE_SECS: f32 = 105.0;
        const DT: f32 = 1.0 / 60.0;
        const HOLD_SECS: f32 = 1.5;
        const CLEAR: u32 = 10;
        const RAIN: u32 = 20;
        let (clear_amount, rain_amount) = (0.28f32, 0.85f32);
        let own = |id: u32, mean: f32| WeatherCover { id, mean, shares: [mean, 0.0, 0.0, 0.0] };
        let mut sky = crate::sky::SkyState::default();
        sky.weather = Weather { form_id: RAIN, classification: 4, ..Default::default() };
        sky.look.prev = Some(Weather { form_id: CLEAR, classification: 1, ..Default::default() });
        let mut cover = CloudCoverOutput {
            settling: Some((RAIN, CLEAR)),
            uv_scale: Vec2::splat(1.0 / crate::cloud_shadows::REPEAT_UNITS),
            drift: [0.0; 2],
            plane_height: 20_000.0,
            mean_cover: clear_amount,
            layer_cover: [[0.0; 4], [clear_amount, 0.0, 0.0, 0.0]],
            layer_weathers: [Some(RAIN), Some(CLEAR)],
            weathers: [None, Some(own(CLEAR, clear_amount))],
            left_out: Vec::new(),
        };
        let mut s = CloudAtmosphereState::default();
        let base = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: DT,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: CLEAR,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: clear_amount,
            instant_changes: 0,
            curve: 0.0,
        };
        s.step(base);
        s.ease_upper(Some(0.4), DT);
        // The weights' blend at the fade's own amount, as `step` takes it (no curve here).
        let weights_target = |amount: f32, fade: f32| fade_weights_target(amount, 4, Some(1), fade, 0.0);
        let frames = (FADE_SECS / DT).round() as u32;
        let ramp = (rain_amount - clear_amount) / FADE_SECS * DT;
        let (mut worst_amount, mut worst_weight, mut worst_lift, mut worst_upper) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut composed_at, mut least_rise, mut most_rise) = (0.0f32, f32::MAX, 0.0f32);
        for frame in 1..=frames + (FADE_FOLLOW_TAIL_SECS / DT) as u32 {
            let t = frame as f32 * DT;
            let fade = (frame as f32 / frames as f32).min(1.0);
            sky.look.fade = fade;
            if fade >= 1.0 {
                sky.look.prev = None;
            }
            // The producer: the incoming cover lands after the hold; the composed mean moves only
            // at each 1/64 of weight.
            if t >= HOLD_SECS {
                cover.settling = None;
                cover.weathers = if sky.look.prev.is_some() { [Some(own(RAIN, rain_amount)), Some(own(CLEAR, clear_amount))] } else { [Some(own(RAIN, rain_amount)), None] };
                if (fade - composed_at).abs() >= 1.0 / 64.0 || fade >= 1.0 {
                    composed_at = fade;
                    cover.mean_cover = clear_amount + (rain_amount - clear_amount) * composed_at;
                }
            }
            let target_amount = atmosphere_target_amount(&sky, &cover, 0.0);
            let blend = clear_amount + (rain_amount - clear_amount) * fade;
            if t >= HOLD_SECS {
                assert!((target_amount - blend).abs() < 1e-5, "the per-frame blend, not the composed step: {target_amount} against {blend}");
            } else {
                assert_eq!(target_amount, clear_amount, "the outgoing cover held while the incoming one is composed");
            }
            let before = s.amount;
            s.step(AtmosphereInput {
                real_secs: f64::from(t),
                game_hours: 15.0 + f64::from(t) * 30.0 / 3600.0,
                weather_id: RAIN,
                prev_id: sky.look.prev.as_ref().map(|p| p.form_id),
                fade,
                cur_classification: 4,
                prev_classification: sky.look.prev.as_ref().map(|p| p.classification),
                target_amount,
                ..base
            });
            let upper = 0.4 + (0.1 - 0.4) * fade;
            s.ease_upper(Some(upper), DT);
            if frame > frames {
                continue;
            }
            if frame == frames {
                assert!((s.amount - rain_amount).abs() < 0.01, "at the fade's end: {}", s.amount);
            }
            let w = weights_target(blend, fade);
            let lift = cloud_lift(w, cloud_lab().edges.storm);
            assert!(s.amount <= blend + 1e-5, "the amount never ahead of the fade: {} against {blend}", s.amount);
            worst_amount = worst_amount.max((s.amount - blend).abs());
            worst_weight = s.weights.iter().zip(&w).map(|(a, b)| (a - b).abs()).fold(worst_weight, f32::max);
            worst_lift = worst_lift.max((s.total_lift - lift).abs());
            worst_upper = worst_upper.max((s.upper.unwrap() - upper).abs());
            if frame > frames / 5 && frame < frames * 4 / 5 {
                let rise = (s.amount - before) / ramp;
                (least_rise, most_rise) = (least_rise.min(rise), most_rise.max(rise));
            }
        }
        // A second or so behind (worked out of the same rules: amount 0.008 with the hold, weights
        // 0.029, whose target moves at up to 0.03 a second with the amount and the fade together,
        // lift 255 units, its own second on top of the weights', high layer 0.003; at the old nine
        // seconds 0.05, 0.23, 1,950 and 0.026).
        assert!(worst_amount < 0.012, "amount trailed by {worst_amount}");
        assert!(worst_weight < 0.04, "weights trailed by {worst_weight}");
        assert!(worst_lift < 0.1 * FAIR_ALTITUDE_LIFT, "lift trailed by {worst_lift}");
        assert!(worst_upper < 0.01, "high layer trailed by {worst_upper}");
        // No pulses: in the middle of the fade every frame's rise is the fade's own (the composed
        // mean's 1/64 steps at a 1 s follow would swing it from near nothing to twice that).
        assert!(least_rise > 0.9 && most_rise < 1.1, "the amount's rise per frame over the ramp's: {least_rise}..{most_rise}");
        // Settled after the tail.
        let w_end = lab_archetype_weights(rain_amount, 4);
        assert!((s.amount - rain_amount).abs() < 1e-3, "settled: {}", s.amount);
        assert!(s.weights.iter().zip(&w_end).all(|(a, b)| (a - b).abs() < 2e-3), "{:?} against {w_end:?}", s.weights);
        assert!((s.upper.unwrap() - 0.1).abs() < 1e-3);
        // Then the plain nine-second ease again: a step of the target (a cover composed late) moves
        // the amount by 0.2 (1 - e^(-DT / 9)), 0.00037, where the fade's second would take 0.00075.
        let t = (frames + (FADE_FOLLOW_TAIL_SECS / DT) as u32 + 1) as f32 * DT;
        let before = s.amount;
        s.step(AtmosphereInput {
            real_secs: f64::from(t),
            game_hours: 15.0 + f64::from(t) * 30.0 / 3600.0,
            weather_id: RAIN,
            cur_classification: 4,
            target_amount: rain_amount - 0.2,
            ..base
        });
        assert!(before - s.amount > 0.0 && before - s.amount < 0.0005, "the nine-second ease: {before} -> {}", s.amount);
    }

    /// #5492: an instant change that cuts a fade short snaps the clouds with the sky: ForceWeather
    /// to a third weather (the weather changes with no fade now), and to the weather fading in
    /// (the sky counts it, `SkyState::instant_changes`); a fade that ends by itself does not snap,
    /// and a snap ends the fade's follow at once.
    #[test]
    fn an_instant_change_in_a_fade_snaps_the_clouds() {
        let base = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: 1.0 / 60.0,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: 10,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.28,
            instant_changes: 0,
            curve: 0.0,
        };
        let mid_fade = || {
            let mut s = CloudAtmosphereState::default();
            s.step(base);
            for k in 1..=60 {
                let fade = k as f32 / 600.0;
                s.step(AtmosphereInput { real_secs: f64::from(k as f32 / 60.0), weather_id: 20, prev_id: Some(10), fade, cur_classification: 4, prev_classification: Some(1), target_amount: 0.28 + 0.57 * fade, ..base });
            }
            assert!(s.follow_secs > 0.0 && s.amount < 0.4);
            s
        };
        let at = AtmosphereInput { real_secs: 1.1, weather_id: 30, cur_classification: 2, target_amount: 0.7, ..base };
        let mut s = mid_fade();
        s.step(at);
        assert!(s.snapped && s.amount == 0.7 && s.follow_secs == 0.0, "ForceWeather to a third weather: {} {}", s.amount, s.follow_secs);
        let mut s = mid_fade();
        s.step(AtmosphereInput { weather_id: 20, cur_classification: 4, target_amount: 0.85, instant_changes: 1, ..at });
        assert!(s.snapped && s.amount == 0.85, "ForceWeather to the weather fading in: {}", s.amount);
        let mut s = mid_fade();
        s.step(AtmosphereInput { weather_id: 20, cur_classification: 4, target_amount: 0.85, ..at });
        assert!(!s.snapped && s.amount < 0.4, "a fade's own end eases on: {}", s.amount);
    }

    /// #5492: the shaped path's shares are monotone in the fade, 0 at its start and 1 at its end,
    /// for gathering, clearing and blends of the curve; at curve 0 they are the linear path's
    /// exactly (`(fade, smoothstep(fade))`); two weathers alike in deck share stay linear; the
    /// default is the shaped path, also without a lab.
    #[test]
    fn the_fade_curve_is_monotone_and_ends_at_0_and_1() {
        assert_eq!(CloudLab::shipped().fadecurve, 1.0);
        assert_eq!(cloud_lab_from(None).fadecurve, 1.0);
        let mut lab = CloudLab::shipped();
        lab.apply("fadecurve=3");
        assert_eq!(lab.fadecurve, 1.0, "held to 0..1");
        for (cur, prev) in [(4u8, 1u8), (1, 4), (2, 1), (1, 2), (1, 1)] {
            for k in [0.0f32, 0.25, 0.5, 1.0] {
                assert_eq!(cloud_fade_shares(0.0, cur, prev, k), (0.0, 0.0), "{cur} {prev} {k}");
                let end = cloud_fade_shares(1.0, cur, prev, k);
                assert!((end.0 - 1.0).abs() < 1e-6 && (end.1 - 1.0).abs() < 1e-6, "{cur} {prev} {k}: {end:?}");
                let mut last = (0.0f32, 0.0f32);
                for i in 1..=400 {
                    let u = i as f32 / 400.0;
                    let now = cloud_fade_shares(u, cur, prev, k);
                    assert!(now.0 >= last.0 - 1e-6 && now.1 >= last.1 - 1e-6, "monotone: {cur} {prev} {k} at {u}: {last:?} -> {now:?}");
                    if k == 0.0 || cur == prev {
                        assert_eq!(now, (u, smoothstep(0.0, 1.0, u)), "the linear path exactly");
                    }
                    last = now;
                }
            }
        }
        // Gathering holds the deck back (a fifth in: 0.006 of the weights, against 0.104), clearing
        // gives it up early (the mirror).
        let g = cloud_fade_shares(0.2, 4, 1, 1.0);
        assert!(g.1 < 0.01 && g.0 < 0.2, "{g:?}");
        let c = cloud_fade_shares(0.2, 1, 4, 1.0);
        assert!(c.1 > 0.5 && c.0 > 0.2, "{c:?}");
        assert!(cloud_fade_shares(f32::NAN, 4, 1, 1.0) == (1.0, 1.0) && cloud_fade_shares(0.3, 4, 1, f32::NAN) == (0.3, smoothstep(0.0, 1.0, 0.3)));
    }

    /// #5492: the overcast and storm deck's share of the clouds' extinction (the shaders'
    /// `arch_deck_gain`) fades to 0 at the weight under which the march, the shadow field and the
    /// IBL skip the deck. Before, the share was the weight itself down to that cut, 0.005 of an
    /// optically thick deck: a pale veil over the whole sky that went in one frame late in a fade
    /// from rain to clear (run 5, 13 Dec 2026). From 0.02 up it is the weight, as before, so a
    /// steady deck is unchanged. Driven through this branch's clearing path
    /// ([`CloudAtmosphereState::step`], a 30 s fade from rainy to pleasant at 60 frames a second and
    /// the clear sky after it), the share moves by next to nothing per frame where the weight
    /// passes the cut while the old share stepped by the cut; the three shaders hold the same
    /// function and read each of the deck's layers while its share of the deck is over
    /// ARCH_DECK_LAYER_CUT (an absolute cut per layer let the deck's normalised cover drop to
    /// nothing while the deck's weight was still above the cut; a gate at `> 0.0` read a layer a
    /// weather change left behind for good, the eased weights never reaching 0). After a 30 s
    /// change from storm to overcast the storm layer's gate closes within 70 s of its start. The
    /// CPU ground shadow map, the fourth consumer, takes the deck by the same function and gates
    /// ([`deck_gain`], [`ground_deck_weights`]). The shaped path (#5492: [`fade_weights_target`] on
    /// the curve a stretched fade takes) clears the deck late in the fade, and the share glides
    /// there too, where the old one stepped by the cut.
    #[test]
    fn the_deck_fades_out_at_its_cut() {
        const CUT: f32 = DECK_CUT;
        const FULL: f32 = DECK_FULL;
        let gain = deck_gain;
        let old = |w: f32| if w > CUT { w } else { 0.0 };
        assert_eq!(gain(0.0), 0.0);
        assert_eq!(gain(CUT), 0.0);
        for i in 0..=1000 {
            let w = i as f32 / 1000.0;
            assert!(gain(w) <= w + 1e-7);
            if w >= FULL {
                assert_eq!(gain(w), w, "a steady deck as before: {w}");
            }
        }
        // Continuous and monotone in the weight across the cut (the old share steps by the cut).
        let (mut last, mut last_old, mut old_step) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..=4000 {
            let w = i as f32 * 1e-5;
            let (g, o) = (gain(w), old(w));
            assert!(g >= last && g - last < 1e-4, "at {w}: {last} -> {g}");
            old_step = old_step.max(o - last_old);
            (last, last_old) = (g, o);
        }
        assert!(old_step >= CUT - 1e-4, "the old share stepped: {old_step}");
        // This branch's clearing path: rain (rainy, 0.88) to clear (pleasant, 0.29) over a 30 s fade,
        // the weights eased by `step`, then the clear sky until the deck is gone. Where the deck's
        // weight is in the eased band (under 0.02) the share moves under 0.001 a frame (the old one
        // stepped by the weight itself, more than the cut, where the weight passed it).
        let dt = 1.0f32 / 60.0;
        let rain = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: dt,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: 10,
            prev_id: None,
            fade: 1.0,
            cur_classification: 4,
            prev_classification: None,
            target_amount: 0.88,
            instant_changes: 0,
            // The plain path (no stretch, the fade's own fraction).
            curve: 0.0,
        };
        let mut s = CloudAtmosphereState::default();
        s.step(rain);
        let deck = |s: &CloudAtmosphereState| s.weights[2] + s.weights[3];
        assert!(deck(&s) > 0.5, "starts under the deck: {:?}", s.weights);
        let (mut crossed, mut max_new) = (None, 0.0f32);
        let mut prev = deck(&s);
        for frame in 1..=(240 * 60) {
            let t = frame as f32 * dt;
            let fade = (t / 30.0).min(1.0);
            s.step(AtmosphereInput {
                real_secs: f64::from(t),
                weather_id: 20,
                prev_id: if fade < 1.0 { Some(10) } else { None },
                fade,
                cur_classification: 1,
                prev_classification: if fade < 1.0 { Some(4) } else { None },
                target_amount: 0.88 + (0.29 - 0.88) * fade,
                ..rain
            });
            let now = deck(&s);
            if prev > CUT && now <= CUT {
                crossed = Some(t);
            }
            if prev.min(now) < FULL {
                max_new = max_new.max((gain(prev) - gain(now)).abs());
            }
            prev = now;
        }
        let at = crossed.expect("the deck weight passes the cut as the sky clears");
        assert!(at > 1.0, "not at the start: {at}");
        assert!(max_new < 1e-3, "the share glides: {max_new}");
        // A layer a weather change leaves behind: a storm (rainy, 0.88: the storm layer alone at
        // the shipped rainstorm) turning overcast (cloudy, 0.88) over 30 s. The deck stays whole;
        // the storm's weight, eased, never reaches 0, so a gate at `> 0.0` read its map on every
        // deck sample for good. Gated on its share of the deck it closes near the fade's end
        // (about 30.2 s in an f64 model of `step`, which follows a fade at FADE_FOLLOW_TAU_SECS; 65 s
        // with the 9 s ease alone); dropping it then moves the deck's normalised cover
        // by its share times a map value in 0..1, so by less than the gate.
        const LAYER_CUT: f32 = 0.005;
        let mut s = CloudAtmosphereState::default();
        s.step(rain);
        assert!(s.weights[3] > 0.9, "a storm deck: {:?}", s.weights);
        let (mut closed, mut target_closed) = (None, None);
        for frame in 1..=(240 * 60) {
            let t = frame as f32 * dt;
            let fade = (t / 30.0).min(1.0);
            // The weights `step` eases toward this frame (the plain path, as `rain.curve`).
            let target = fade_weights_target(rain.target_amount, 2, (fade < 1.0).then_some(4), fade, 0.0);
            if target_closed.is_none() && target[3] <= LAYER_CUT * (target[2] + target[3]) {
                target_closed = Some(t);
            }
            s.step(AtmosphereInput {
                real_secs: f64::from(t),
                weather_id: 30,
                prev_id: if fade < 1.0 { Some(10) } else { None },
                fade,
                cur_classification: 2,
                prev_classification: if fade < 1.0 { Some(4) } else { None },
                ..rain
            });
            assert!(deck(&s) > 0.9, "the deck stays at {t}: {:?}", s.weights);
            if closed.is_none() && s.weights[3] <= LAYER_CUT * deck(&s) {
                closed = Some(t);
            }
        }
        let closed = closed.expect("the storm layer's gate closes");
        let target_closed = target_closed.expect("the target's storm share passes the gate in the fade");
        // What the bound means under the follow, whatever FADE_FOLLOW_TAU_SECS is tuned to: the eased
        // storm share trails its target (an ease toward a falling target never passes it), so the
        // gate closes no earlier than the target's own share does (in the fade's last tenth, the
        // smoothstep's tail); and the follow closes the rest within its tail after the fade's end
        // (FADE_FOLLOW_TAIL_SECS, e^-3 of the lag at FADE_FOLLOW_TAU_SECS), not on the 9 s ease; and
        // before 70 s whatever the constants. A bare `closed > 30.0` held by 0.2 s only at a 1 s
        // follow and would fail at 0.85 s, guarding nothing.
        assert!(target_closed > 27.0, "the target closes in the fade's last tenth: {target_closed} s");
        assert!(closed >= target_closed, "the gate closes at {closed} s, not before its target ({target_closed} s)");
        let follow_bound = 30.0 + FADE_FOLLOW_TAIL_SECS;
        // The tail outlasts the follow's time constant.
        const { assert!(FADE_FOLLOW_TAU_SECS < FADE_FOLLOW_TAIL_SECS) };
        assert!(closed <= follow_bound && closed < 70.0, "the storm layer's gate closes at {closed} s, after {follow_bound} s");
        assert!(s.weights[3] > 0.0, "the eased storm weight is not 0 after 240 s: {:?}", s.weights);
        // The real clearing path, rain (rainy) to clear (pleasant), the amount from 0.88 to 0.29 on
        // its shaped share: the deck weight passes the cut late in the fade, and the share glides.
        let (rain_cls, clear_cls) = (4u8, 1u8);
        let deck_at = |u: f32| {
            let amount = 0.88 + (0.29 - 0.88) * cloud_fade_shares(u, clear_cls, rain_cls, 1.0).0;
            let w = fade_weights_target(amount, clear_cls, Some(rain_cls), u, 1.0);
            w[2] + w[3]
        };
        let (mut crossed, mut max_new, mut max_old) = (None, 0.0f32, 0.0f32);
        let mut prev = deck_at(0.5);
        for i in 1..=1000 {
            let u = 0.5 + 0.5 * i as f32 / 1000.0;
            let now = deck_at(u);
            if prev > CUT && now <= CUT {
                crossed = Some(u);
            }
            max_new = max_new.max((gain(prev) - gain(now)).abs());
            max_old = max_old.max((old(prev) - old(now)).abs());
            prev = now;
        }
        let at = crossed.expect("the deck weight passes the cut in the fade's second half");
        assert!((0.6..0.95).contains(&at), "late in the fade: {at}");
        assert!(max_old >= CUT - 1e-3, "the old share stepped there: {max_old}");
        assert!(max_new < 1e-3, "the share glides: {max_new}");
        // The three shaders: the same function and cut, the deck's share through it, and each of the
        // deck's layers read while its share of the deck is over the layer cut.
        let clean = |src: &'static str| src.replace('\r', "");
        // The shaders' constants are the CPU's (`deck_gain`, `ground_deck_weights`): `{:?}` of an
        // f32 is its shortest exact form, 0.005 and 0.02.
        let fn_text = format!(
            "const ARCH_DECK_CUT: f32 = {DECK_CUT:?};\nconst ARCH_DECK_FULL: f32 = {DECK_FULL:?};\n\nfn arch_deck_gain(w_deck: f32) -> f32 {{\n    return w_deck * smoothstep(ARCH_DECK_CUT, ARCH_DECK_FULL, w_deck);\n}}\n"
        );
        let layer_cut = format!("const ARCH_DECK_LAYER_CUT: f32 = {DECK_LAYER_CUT:?};");
        let (march, field, ibl) =
            (clean(include_str!("cloud_archetype_march.wesl")), clean(include_str!("cloud_shadow_field.wesl")), clean(include_str!("cloud_ibl.wesl")));
        for (name, src, share, cut, layers) in [
            ("march", &march, "let part_deck = arch_deck_gain(w_deck) * deck.x;", "if w_deck <= ARCH_DECK_CUT {", "uv, 2, map_mip"),
            ("field", &field, "(1.0 - w_deck) * sigma_cells + arch_deck_gain(w_deck) * sigma_deck;", "if w_deck > ARCH_DECK_CUT {", "d_uv, 2, 1.0"),
            ("ibl", &ibl, "(1.0 - w_deck) * sigma_cells + arch_deck_gain(w_deck) * sigma_deck, h_norm);", "if w_deck > ARCH_DECK_CUT {", "uv_d, 2, 2.0"),
        ] {
            assert!(src.contains(&fn_text) && src.contains(share) && src.contains(cut), "{name}");
            assert!(src.contains(&layer_cut), "{name}: the layer cut");
            let at = src.find(layers).unwrap_or_else(|| panic!("{name}: {layers}"));
            let before = &src[..at];
            assert!(before.trim_end().ends_with("let d = textureSampleLevel(vc_archetypes, vc_repeat_sampler,"), "{name}");
            let gate = &before[before.rfind("if w.z").unwrap_or_else(|| panic!("{name}: the overcast gate"))..];
            assert!(gate.starts_with("if w.z > ARCH_DECK_LAYER_CUT * w_deck {"), "{name}: {gate}");
            let storm = &src[at..];
            let gate = &storm[storm.find("if w.w").unwrap_or_else(|| panic!("{name}: the storm gate"))..];
            assert!(gate.starts_with("if w.w > ARCH_DECK_LAYER_CUT * w_deck {"), "{name}: {gate}");
        }
        // The fourth consumer, the CPU ground shadow map: its deck layers' weights by the same rule.
        // None at or under the cut (before, a layer kept its shade down to a weight of 1e-4).
        for w in [[0.996f32, 0.0, 0.004, 0.0], [0.996, 0.0, 0.002, 0.002], [0.99, 0.006, 0.0, 0.004]] {
            assert_eq!(ground_deck_weights(w), [0.0; 2], "{w:?}");
        }
        for i in 0..=200 {
            let w_deck = 0.005 + 0.995 * i as f32 / 200.0;
            for storm in [0.0f32, 0.3, 1.0] {
                let w = [1.0 - w_deck, 0.0, w_deck * (1.0 - storm), w_deck * storm];
                let g = ground_deck_weights(w);
                // The deck's share as the shaders take it (`arch_deck_gain`), across both layers.
                assert!((g[0] + g[1] - gain(w[2] + w[3])).abs() <= 1e-6, "{w:?}: {g:?}");
                // From the full weight up, the weights themselves bit for bit: a steady deck's
                // ground shade as before.
                if w[2] + w[3] >= FULL {
                    assert_eq!(g, [w[2], w[3]], "{w:?}");
                }
            }
        }
        // A layer under its share of the deck is dropped, the other kept, as the shaders' gates.
        assert_eq!(ground_deck_weights([0.0, 0.0, 0.004, 0.996]), [0.0, 0.996]);
        assert_eq!(ground_deck_weights([0.0, 0.0, 0.996, 0.004]), [0.996, 0.0]);
        assert_eq!(ground_deck_weights([0.0, 0.0, 0.006, 0.994]), [0.006, 0.994]);
        // The ground map's deck loop takes those weights, not the raw ones.
        let rs = clean(include_str!("cloud_archetypes.rs"));
        let body = &rs[rs.find("pub fn compose_ground_envelope(").expect("compose_ground_envelope")..];
        let body = &body[..body.find("\n    }\n").expect("its end")];
        assert!(body.contains("let deck_w = ground_deck_weights(weights);"), "the ground map's deck weights");
        assert!(body.contains("for (k, &w) in deck_w.iter().enumerate().map(|(j, w)| (j + 2, w)) {"), "its deck loop");
        assert!(!body.contains(".skip(2)"), "no raw deck weights");
    }

    /// #5492: the shaped path only while the volume is drawn; otherwise the cloud terms take the
    /// fade's own fraction, as before.
    #[test]
    fn the_fade_curve_needs_the_volume() {
        let mut sky = crate::sky::SkyState::default();
        assert_eq!(fade_curve_for(&sky), 0.0);
        sky.look.stretched = true;
        assert_eq!(fade_curve_for(&sky), cloud_lab().fadecurve);
        // A script's transition time is not stretched: the linear path, with the sky.
        sky.weather_visual_overrides.transition_seconds = Some(10.0);
        assert_eq!(fade_curve_for(&sky), 0.0);
    }

    /// #5492: a shaped fade turned round where it stands (a region border crossed back: the sky's
    /// fade becomes 1 - fade with the weathers swapped) moves neither the amount's target nor the
    /// weights' share.
    #[test]
    fn reversing_a_shaped_fade_is_continuous() {
        use crate::cloud_shadows::{CloudCoverOutput, WeatherCover};
        use fnv_world::sky::Weather;
        let (clear, rain) = (Weather { form_id: 10, classification: 1, ..Default::default() }, Weather { form_id: 20, classification: 4, ..Default::default() });
        let own = |id: u32, mean: f32| Some(WeatherCover { id, mean, shares: [mean, 0.0, 0.0, 0.0] });
        for u in [0.1f32, 0.3, 0.5, 0.77] {
            let mut sky = crate::sky::SkyState::default();
            (sky.weather, sky.look.prev, sky.look.fade) = (rain.clone(), Some(clear.clone()), u);
            let cover = CloudCoverOutput {
                settling: None,
                uv_scale: Vec2::splat(1.0 / crate::cloud_shadows::REPEAT_UNITS),
                drift: [0.0; 2],
                plane_height: 20_000.0,
                mean_cover: 0.5,
                layer_cover: [[0.0; 4]; 2],
                layer_weathers: [Some(20), Some(10)],
                weathers: [own(20, 0.85), own(10, 0.28)],
                left_out: Vec::new(),
            };
            let before = (atmosphere_target_amount(&sky, &cover, 1.0), cloud_fade_shares(u, 4, 1, 1.0).1);
            (sky.weather, sky.look.prev, sky.look.fade) = (clear.clone(), Some(rain.clone()), 1.0 - u);
            let turned = CloudCoverOutput { layer_weathers: [Some(10), Some(20)], weathers: [own(10, 0.28), own(20, 0.85)], ..cover.clone() };
            let after = (atmosphere_target_amount(&sky, &turned, 1.0), 1.0 - cloud_fade_shares(1.0 - u, 1, 4, 1.0).1);
            assert!((before.0 - after.0).abs() < 1e-5 && (before.1 - after.1).abs() < 1e-5, "at {u}: {before:?} -> {after:?}");
        }
    }

    /// #5492: on the shaped path a 105 s fair-to-rain fade holds the deck back (a fifth in, its share
    /// of the weights is near nothing where the linear path had a milky tenth), keeps the amount
    /// within a second of its shaped target, and ends on the new weather.
    #[test]
    fn a_shaped_fade_ends_at_the_target() {
        use crate::cloud_shadows::{CloudCoverOutput, WeatherCover};
        use fnv_world::sky::Weather;
        const DT: f32 = 1.0 / 60.0;
        let own = |id: u32, mean: f32| Some(WeatherCover { id, mean, shares: [mean, 0.0, 0.0, 0.0] });
        let mut sky = crate::sky::SkyState::default();
        sky.look.stretched = true;
        sky.weather = Weather { form_id: 20, classification: 4, ..Default::default() };
        sky.look.prev = Some(Weather { form_id: 10, classification: 1, ..Default::default() });
        let mut cover = CloudCoverOutput {
            settling: None,
            uv_scale: Vec2::splat(1.0 / crate::cloud_shadows::REPEAT_UNITS),
            drift: [0.0; 2],
            plane_height: 20_000.0,
            mean_cover: 0.28,
            layer_cover: [[0.0; 4]; 2],
            layer_weathers: [Some(20), Some(10)],
            weathers: [own(20, 0.85), own(10, 0.28)],
            left_out: Vec::new(),
        };
        let base = AtmosphereInput {
            real_secs: 0.0,
            dt_secs: DT,
            frozen_phase: None,
            game_hours: 15.0,
            interior: false,
            weather_id: 10,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.28,
            instant_changes: 0,
            curve: 1.0,
        };
        let mut s = CloudAtmosphereState::default();
        s.step(base);
        let frames = (105.0 / DT).round() as u32;
        let mut worst_amount = 0.0f32;
        for frame in 1..=frames + (FADE_FOLLOW_TAIL_SECS / DT) as u32 {
            let t = frame as f32 * DT;
            let fade = (frame as f32 / frames as f32).min(1.0);
            sky.look.fade = fade;
            if fade >= 1.0 {
                sky.look.prev = None;
                cover.weathers = [own(20, 0.85), None];
            }
            let target_amount = atmosphere_target_amount(&sky, &cover, fade_curve_for(&sky));
            s.step(AtmosphereInput {
                real_secs: f64::from(t),
                game_hours: 15.0 + f64::from(t) * 30.0 / 3600.0,
                weather_id: 20,
                prev_id: sky.look.prev.as_ref().map(|p| p.form_id),
                fade,
                cur_classification: 4,
                prev_classification: sky.look.prev.as_ref().map(|p| p.classification),
                target_amount,
                ..base
            });
            if frame <= frames {
                let shaped = 0.28 + 0.57 * cloud_fade_shares(fade, 4, 1, 1.0).0;
                assert!((target_amount - shaped).abs() < 1e-5, "the shaped target: {target_amount} against {shaped}");
                worst_amount = worst_amount.max((s.amount - shaped).abs());
            }
            if frame == frames / 5 {
                let deck = s.weights[2] + s.weights[3];
                assert!(deck < 0.02, "a fifth in, the deck held back: {deck}");
            }
            if frame == frames {
                assert!((s.amount - 0.85).abs() < 0.015, "at the fade's end: {}", s.amount);
            }
        }
        assert!(worst_amount < 0.015, "the amount trailed its shaped target by {worst_amount}");
        let w_end = lab_archetype_weights(0.85, 4);
        assert!((s.amount - 0.85).abs() < 1e-3, "settled: {}", s.amount);
        assert!(s.weights.iter().zip(&w_end).all(|(a, b)| (a - b).abs() < 5e-3), "{:?} against {w_end:?}", s.weights);
    }

    /// #5492, at the level the game runs: the real systems in order (`sky::fade_cadence`, which
    /// reads the Volumetric clouds row and the archetype march's readiness, the fade taking the
    /// stretch when SetWeather starts it, then `advance_cloud_atmosphere`, which takes the curve,
    /// the cover and the fade) through 34.8 s of a 120 s fair-to-rain fade at 60 fps, the fade's
    /// fraction 0.29 at the end. With the march ready (the shaped path, the default curve 1) the
    /// deck holds back and the amount follows c^1.5; with it not (curve 0) the linear path: storm
    /// about 0.16, amount about 0.45, as a run's log showed for both settings when the curve did
    /// not take effect. The march drawn turning in the fade (the amount at the cut) moves nothing.
    #[test]
    fn the_running_systems_take_the_shaped_path_in_a_fade_started_stretched() {
        use crate::cloud_shadows::{CloudCoverOutput, CloudCoverPublished, WeatherCover};
        use crate::graphics::{Graphics, Preset};
        use crate::volumetric_clouds::CloudVolumeShown;
        use fnv_world::sky::Weather;
        const DT: f32 = 1.0 / 60.0;
        let own = |id: u32, mean: f32| Some(WeatherCover { id, mean, shares: [mean, 0.0, 0.0, 0.0] });
        let run = |ready: bool| -> (f32, [f32; 4], bool) {
            let mut sky = crate::sky::SkyState::default();
            sky.weather = Weather { form_id: 10, classification: 1, ..Default::default() };
            let mut app = App::new();
            app.insert_resource(Graphics { volumetric_clouds: true, ..Graphics::preset(Preset::Vanilla) })
                .insert_resource(CloudVolumeShown(true))
                .insert_resource(CloudArchetypeReady(ready))
                .insert_resource(sky)
                .insert_resource(Time::<()>::default())
                .insert_resource(CloudAtmosphereState::default())
                .insert_resource(CloudCoverPublished(Some(CloudCoverOutput {
                    settling: None,
                    uv_scale: Vec2::splat(1.0 / crate::cloud_shadows::REPEAT_UNITS),
                    drift: [0.0; 2],
                    plane_height: 20_000.0,
                    mean_cover: 0.28,
                    layer_cover: [[0.0; 4]; 2],
                    layer_weathers: [Some(10), None],
                    weathers: [own(10, 0.28), None],
                    left_out: Vec::new(),
                })))
                .add_systems(Update, (crate::sky::fade_cadence, advance_cloud_atmosphere).chain());
            app.update();
            // SetWeather to the rain weather: the fade starts.
            app.world_mut().resource_mut::<crate::sky::SkyState>().script_weather(Weather { form_id: 20, classification: 4, ..Default::default() }, [None; 6], false, true);
            {
                let mut cover = app.world_mut().resource_mut::<CloudCoverPublished>();
                let c = cover.0.as_mut().unwrap();
                (c.weathers, c.layer_weathers) = ([own(20, 0.85), own(10, 0.28)], [Some(20), Some(10)]);
            }
            let frames = (34.8 / DT).round() as u32;
            for frame in 1..=frames {
                // The archetype march's readiness flickering in the fade does not turn the stretch.
                app.world_mut().resource_mut::<CloudArchetypeReady>().0 = ready && frame % 7 != 0;
                app.world_mut().resource_mut::<crate::sky::SkyState>().look.fade = frame as f32 * DT / 120.0;
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(DT));
                app.update();
            }
            let stretched = app.world().resource::<crate::sky::SkyState>().look.stretched;
            let s = app.world().resource::<CloudAtmosphereState>();
            (s.amount, s.weights, stretched)
        };
        let (shaped_amount, shaped_w, stretched) = run(true);
        assert!(stretched, "the march ready when the fade started: the fade stretched");
        let (linear_amount, linear_w, plain) = run(false);
        assert!(!plain);
        let deck = |w: [f32; 4]| w[2] + w[3];
        // The model at fade 0.29: shaped amount 0.28 + 0.57 * 0.29^1.5 = 0.369 and deck about 0.01;
        // linear amount 0.445 and storm about 0.16 (each a second behind its target).
        assert!(shaped_amount > 0.34 && shaped_amount < 0.385, "shaped amount: {shaped_amount}");
        assert!(deck(shaped_w) < 0.03, "shaped: the deck held back: {shaped_w:?}");
        assert!(linear_amount > 0.42 && linear_amount < 0.46, "linear amount: {linear_amount}");
        assert!(linear_w[3] > 0.12 && linear_w[3] < 0.2, "linear: the storm share as the run logged: {linear_w:?}");
    }

    #[test]
    fn mod_wthr_contract_handles_cloudless_sparse_stylized_and_storm_inputs() {
        // 1. Cloudless / Clarity-style mod weather (amount == 0.0): valid weights.
        let w_clear0 = archetype_weights(0.0, 1);
        assert!((w_clear0.iter().sum::<f32>() - 1.0).abs() < 1e-5);

        // 2. Rainy / Storm / DLC Divide or Zion storm (classification = 4): Storm Anvil active.
        let w_storm = archetype_weights(0.82, 4);
        assert!(w_storm[3] > 0.45 && w_storm[0] < 0.10, "storm weights: {w_storm:?}");

        // 3. Forced instant weather (console fw / teleport) snaps immediately with zero lag.
        let mut s = CloudAtmosphereState::default();
        s.step(AtmosphereInput {
            real_secs: 0.0,
            dt_secs: 0.016,
            frozen_phase: None,
            game_hours: 12.0,
            interior: false,
            weather_id: 1,
            prev_id: None,
            fade: 1.0,
            cur_classification: 1,
            prev_classification: None,
            target_amount: 0.25,
            instant_changes: 0,
            curve: 0.0,
        });
        s.step(AtmosphereInput {
            real_secs: 0.016,
            dt_secs: 0.016,
            frozen_phase: None,
            game_hours: 12.0,
            interior: false,
            weather_id: 99,
            prev_id: None,
            fade: 1.0,
            cur_classification: 4,
            prev_classification: None,
            target_amount: 0.88,
            instant_changes: 0,
            curve: 0.0,
        });
        assert!(
            (s.amount - 0.88).abs() < 1e-4 && s.weights[3] > 0.45,
            "instant ForceWeather / teleport must snap immediately: amount={} w={:?}",
            s.amount,
            s.weights
        );
    }

    #[test]
    fn lightning_strike_anchors_during_flash_and_relocates_on_next_strike() {
        let mut st = LightningStrikeState::default();
        let idle = st.update(Vec3::ZERO, Vec2::new(1000.0, -500.0), Vec2::NEG_Y, (20_000.0, 26_000.0), 1.0, false);
        assert!(idle.w > 0.0);

        let p1 = st.update(Vec3::new(0.8, 0.9, 1.0), Vec2::new(1000.0, -500.0), Vec2::NEG_Y, (20_000.0, 26_000.0), 2.0, false);
        let horiz_dist = Vec2::new(p1.x - 1000.0, p1.z + 500.0).length();
        assert!((18_000.0..=72_000.0).contains(&horiz_dist), "strike distance {horiz_dist}");
        assert!((20_000.0..=46_000.0).contains(&p1.y), "strike altitude {}", p1.y);

        // Return stroke while still flashing keeps the exact same world-space thunderhead position even if the camera moves.
        let p1_return = st.update(Vec3::new(0.4, 0.45, 0.5), Vec2::new(1200.0, -400.0), Vec2::X, (20_000.0, 26_000.0), 2.22, false);
        assert_eq!(p1.truncate(), p1_return.truncate(), "return stroke must stay in the same thunderhead");

        // Flash ends, then a later strike picks a new thunderhead.
        st.update(Vec3::ZERO, Vec2::new(1200.0, -400.0), Vec2::X, (20_000.0, 26_000.0), 2.5, false);
        let p2 = st.update(Vec3::new(0.9, 0.9, 1.0), Vec2::new(1200.0, -400.0), Vec2::X, (20_000.0, 26_000.0), 8.0, false);
        assert!((p2.truncate() - p1.truncate()).length() > 100.0, "new strike should pick a distinct location");
    }

    #[test]
    fn shadow_field_key_ignores_drift_and_tracks_shadow_inputs() {
        let arr = AssetId::<Image>::default();
        let lut = AssetId::<Image>::default();
        let base = CloudArchetypeUniform {
            weights: Vec4::new(0.9, 0.1, 0.0, 0.0),
            map_xform: Vec4::new(0.12, 0.34, 1.0 / ARCHETYPE_WORLD_SPAN, 0.35),
            light_dir: Vec4::new(0.3, 0.9, 0.2, 1.0),
            domain: Vec4::new(22_000.0, 26_000.0, 1e6, 620_000.0),
            ground_bounce: Vec4::new(0.2, 0.15, 0.1, 0.0019),
            lab18: EdgeLab::SHIPPED.uniform_deck(),
            ..Default::default()
        };
        let k0 = ShadowFieldKey::from_uniform(&base, arr, lut);

        // Pure drift, sky/sun colours, flash, and camera-only fields must not invalidate the key.
        let mut drifted = base;
        drifted.map_xform.x = 0.87;
        drifted.map_xform.y = 0.65;
        drifted.sun_color = Vec4::new(5.0, 4.0, 3.0, 99.0);
        drifted.sky_upper = Vec4::new(0.1, 0.2, 0.8, 1.0);
        drifted.sky_horizon = Vec4::new(0.4, 0.5, 0.6, 0.9);
        drifted.wind = Vec4::new(12345.0, 67890.0, -1.0, 1.0);
        drifted.lab20 = Vec4::new(100.0, 200.0, 0.5, 1.0);
        assert_eq!(ShadowFieldKey::from_uniform(&drifted, arr, lut), k0);

        // Sun direction, weights, cover amount, and deck relief must invalidate the key.
        let mut moved_sun = base;
        moved_sun.light_dir.x += 0.005;
        assert_ne!(ShadowFieldKey::from_uniform(&moved_sun, arr, lut), k0);

        let mut moved_w = base;
        moved_w.weights = Vec4::new(0.85, 0.1, 0.05, 0.0);
        assert_ne!(ShadowFieldKey::from_uniform(&moved_w, arr, lut), k0);

        let mut moved_cov = base;
        moved_cov.map_xform.w = 0.40;
        assert_ne!(ShadowFieldKey::from_uniform(&moved_cov, arr, lut), k0);

        let mut moved_rel = base;
        moved_rel.lab18.x = 0.0;
        assert_ne!(ShadowFieldKey::from_uniform(&moved_rel, arr, lut), k0);
    }

    #[test]
    fn deck_lighting_gates_at_cut_and_skips_dead_shipped_work() {
        let march = include_str!("cloud_archetype_march.wesl");
        let ibl = include_str!("cloud_ibl.wesl");
        let field = include_str!("cloud_shadow_field.wesl");
        // Post-transition leak fix: deck underside lighting and 4-tap shade stop at ARCH_DECK_CUT.
        assert!(march.contains("if vc_arch.lab21.y > 0.0 && rl.w_deck > ARCH_DECK_CUT {"));
        assert!(march.contains("if (vc_arch.lab18.y > 0.0 || vc_arch.lab18.z > 0.0) && rl.w_deck > ARCH_DECK_CUT {"));
        assert!(ibl.contains("if (vc_arch.lab18.y > 0.0 || vc_arch.lab18.z > 0.0) && overcast_w > ARCH_DECK_CUT {"));
        // Shadow field has the same d_hi early-out before arch_cloud_form as the march.
        assert!(field.contains("if d_hi > select(0.0, -0.5, vc_arch.lab17.w > 0.0) {"));
        // Dead function removed.
        assert!(!march.contains("fn arch_sample_shape("));
        // Highbreak 1.0 skips the superseded arch_high_cell_density evaluation.
        assert!(march.contains("if high_break >= 1.0 {"));
    }

    #[test]
    fn smooth_field_xy_matches_raise_and_tuft_fields_bit_for_bit() {
        let l15 = day_deal_terms(3.92, 1.0);
        for iy in 0..16 {
            for ix in 0..16 {
                let uv = Vec2::new((ix as f32 + 0.5) / 16.0, (iy as f32 + 0.5) / 16.0);
                let xy = smooth_field_xy(uv, l15);
                assert_eq!(xy[0].to_bits(), raise_field(uv, l15).to_bits());
                assert_eq!(xy[1].to_bits(), tuft_field(uv, l15).to_bits());
            }
        }
    }

    #[test]
    fn heavy_overcast_cell_cutoff_and_thin_veil_gates_are_continuous() {
        // Mirror of arch_cells_gain: matches (1 - w_deck) up to 0.88, eases smoothly to 0 at 0.95
        // using ascending smoothstep edges (SPIR-V GLSL.std.450 requires edge0 < edge1).
        let cells_gain = |w_deck: f32| (1.0 - w_deck) * (1.0 - smoothstep(0.88, 0.95, w_deck));
        assert!((cells_gain(0.0) - 1.0).abs() < 1e-6);
        assert!((cells_gain(0.88) - 0.12).abs() < 1e-6);
        assert_eq!(cells_gain(0.95), 0.0);
        assert_eq!(cells_gain(0.96), 0.0);
        let mut prev = 1.0f32;
        for i in 0..=100 {
            let w = i as f32 / 100.0;
            let g = cells_gain(w);
            assert!(g <= prev + 1e-6 && g >= 0.0, "monotone at {w}: {g} after {prev}");
            prev = g;
        }
        let march = include_str!("cloud_archetype_march.wesl");
        let field = include_str!("cloud_shadow_field.wesl");
        let ibl = include_str!("cloud_ibl.wesl");
        for (name, src) in [("march", march), ("field", field), ("ibl", ibl)] {
            assert!(src.contains("const ARCH_CELLS_FULL: f32 = 0.88;"), "{name}");
            assert!(src.contains("const ARCH_CELLS_CUT: f32 = 0.95;"), "{name}");
            assert!(src.contains("1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck)"), "{name}");
        }
        assert!(march.contains("if cell_w > 1e-4 {"));
        assert!(march.contains("if rl.overcast_w > 1e-4 {"));
        assert!(march.contains("let dense_hit = sigma * base_dt > 0.08;"));
        assert!(march.contains("empty_streak = 0u;\n                in_cloud = dense_hit;")
            || march.contains("empty_streak = 0u;\r\n                in_cloud = dense_hit;"));
        assert!(march.contains("taken >= 0.003"));
    }

    /// The ground map without the lab as it was composed before it took the cells' ease, with the
    /// cell term scaled by `cells_k` (1: the map as it was), one texel after another: the reference
    /// `the_ground_maps_cells_ease_out_under_a_heavy_deck` holds the envelope to.
    fn envelope_reference(cpu: &CloudArchetypeCpuMaps, weights: [f32; 4], mean_cover: f32, cells_k: f32) -> Vec<u8> {
        let n = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
        let cover_gain = (0.86 + 0.36 * mean_cover.clamp(0.0, 1.0)).clamp(0.86, 1.24);
        let overcast = (weights[2] + 0.85 * weights[3]).clamp(0.0, 1.0);
        let tau = 3.55 - 0.90 * overcast;
        let shape = shape_params(weights, mean_cover);
        let cells_w: f32 = weights[..2].iter().filter(|w| **w > 1e-4).sum();
        let deck_w = ground_deck_weights(weights);
        let inv_cells = if cells_w > 0.0 { 1.0 / (255.0 * cells_w) } else { 0.0 };
        let mut raw = vec![1.0f32; n];
        for (i, slot) in raw.iter_mut().enumerate() {
            let mut opt = 0.0f32;
            if cells_w > 0.0 && cells_k > 0.0 {
                let (mut p, mut v) = (0.0f32, 0.0f32);
                for (k, &w) in weights[..2].iter().enumerate() {
                    if w > 1e-4 {
                        let [r, g] = cpu.rg[k][i];
                        p += w * f32::from(r);
                        v += w * f32::from(g);
                    }
                }
                let cov = shape.cover(p * inv_cells);
                let cov = cov * smoothstep(0.10, 0.26, cov);
                opt += cells_w * cov * (0.35 + 0.65 * shape.top_at(v * inv_cells)) * cells_k;
            }
            for (k, &w) in deck_w.iter().enumerate().map(|(j, w)| (j + 2, w)) {
                if w > 0.0 {
                    let [r, g] = cpu.rg[k][i];
                    let cov = f32::from(r) * (1.0 / 255.0);
                    let h = f32::from(g) * (1.0 / 255.0);
                    let thickness = (cov * (0.35 + 0.65 * h)).clamp(0.0, 1.0);
                    opt += w * (((thickness * 255.0 + 0.5) as u8) as f32 * (1.0 / 255.0)) * cover_gain;
                }
            }
            *slot = (-tau * opt.clamp(0.0, 1.25)).exp().clamp(0.0, 1.0);
        }
        let mut ref_t = 1.0f32;
        if overcast > 0.15 {
            let mut hist = [0u32; 256];
            for &t in &raw {
                hist[((t * 255.0 + 0.5) as usize).min(255)] += 1;
            }
            let target = ((n as f32) * 0.92) as u32;
            let mut acc = 0u32;
            for (bin, &cnt) in hist.iter().enumerate() {
                acc += cnt;
                if acc >= target {
                    ref_t = (bin as f32 / 255.0).max(0.32);
                    break;
                }
            }
        }
        let inv_ref = 1.0 / (1.0 + (ref_t - 1.0) * overcast * 0.85).max(0.32);
        raw.iter().map(|t| ((t * inv_ref).clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect()
    }

    /// The ground map's fair and broken cells take the ease the shadow field, the cloud light and
    /// the march take under a heavy deck ([`cells_ease`]): the bytes as they were up to a deck share
    /// of 0.88, the cell term scaled between, none from 0.95.
    #[test]
    fn the_ground_maps_cells_ease_out_under_a_heavy_deck() {
        // One definition, the shaders' constants and form.
        assert_eq!((CELLS_FULL, CELLS_OFF_AT), (0.88, 0.95));
        for (name, src) in [
            ("march", include_str!("cloud_archetype_march.wesl")),
            ("field", include_str!("cloud_shadow_field.wesl")),
            ("ibl", include_str!("cloud_ibl.wesl")),
        ] {
            assert!(src.contains(&format!("const ARCH_CELLS_FULL: f32 = {CELLS_FULL:?};")), "{name}");
            assert!(src.contains(&format!("const ARCH_CELLS_CUT: f32 = {CELLS_OFF_AT:?};")), "{name}");
            assert!(src.contains("1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck)"), "{name}");
        }
        for w in [0.0f32, 0.5, 0.88] {
            assert_eq!(cells_ease(w).to_bits(), 1.0f32.to_bits(), "{w}");
        }
        assert_eq!((cells_ease(0.95), cells_ease(0.97)), (0.0, 0.0));
        assert!((cells_ease(0.9) - 0.801_749).abs() < 1e-5, "{}", cells_ease(0.9));

        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        // Up to 0.88: the bytes as they were.
        for w in [[0.3, 0.2, 0.5, 0.0], [0.07, 0.05, 0.88, 0.0]] {
            assert_eq!(cpu.compose_shadow_map(w, 0.7), envelope_reference(&cpu, w, 0.7, 1.0), "{w:?}");
        }
        // Between: the cell term scaled by the ease; the map differs from what it was.
        let w = [0.05, 0.03, 0.6, 0.32];
        let eased = cpu.compose_shadow_map(w, 0.8);
        assert_eq!(eased, envelope_reference(&cpu, w, 0.8, cells_ease((w[2] + w[3]).clamp(0.0, 1.0))));
        assert_ne!(eased, envelope_reference(&cpu, w, 0.8, 1.0));
        // From 0.95: the deck alone, the cells' term gone.
        for w in [[0.03, 0.02, 0.95, 0.0], [0.02, 0.01, 0.6, 0.37]] {
            let map = cpu.compose_shadow_map(w, 0.85);
            assert_eq!(map, envelope_reference(&cpu, w, 0.85, 0.0), "{w:?}");
            assert_ne!(map, envelope_reference(&cpu, w, 0.85, 1.0), "{w:?}: the cells were there before");
        }
    }

    /// The ground map's bytes and the deck's depth do not depend on how many threads compose its
    /// rows (the main thread's [`ENVELOPE_WORKERS`], the compute pool's carve cap, one), with the lab's
    /// cell and deck terms on so the rows are shared out.
    #[test]
    fn the_ground_map_does_not_depend_on_its_worker_count() {
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let lab = GroundLab { l17: Vec4::new(0.7, 0.4, 0.6, 0.0), l18: Vec4::new(0.8, 0.0, 0.0, 0.0), ..GroundLab::default() };
        assert!(lab.on() && lab.deck_on());
        let w = [0.3, 0.2, 0.3, 0.2];
        let one = cpu.compose_ground_envelope(w, 0.6, &lab, 1);
        assert!(!one.deck_opt.is_empty());
        for workers in [2, 3, ENVELOPE_WORKERS] {
            let many = cpu.compose_ground_envelope(w, 0.6, &lab, workers);
            assert_eq!(many.bytes, one.bytes, "{workers}");
            assert_eq!(many.deck_opt, one.deck_opt, "{workers}");
            assert_eq!((many.tau, many.inv_ref), (one.tau, one.inv_ref), "{workers}");
        }
        assert_eq!(cpu.compose_shadow_map_lab(w, 0.6, &lab), one.bytes, "the main thread's count");
    }

    /// The deck's optical depth the carved map takes ([`GroundEnvelope::deck_opt`]) is the map's
    /// own: with no cells, every byte is `clamp(exp(-tau clamp(deck_opt, 0, 1.25)) inv_ref, 0, 1)`
    /// at the same texel. The relief makes the deck differ along x and y, so a texel taken from the
    /// wrong place (a transposition, a row's offset) shows.
    #[test]
    fn the_decks_depth_gives_the_maps_bytes() {
        let cpu = CloudArchetypeCpuMaps::from_baked(&bake_all());
        let lab = GroundLab { l18: Vec4::new(0.8, 0.0, 0.0, 0.0), ..GroundLab::default() };
        let w = [0.0, 0.0, 0.6, 0.4];
        let env = cpu.compose_ground_envelope(w, 0.9, &lab, 4);
        let side = ARCHETYPE_SIZE as usize;
        assert_eq!((env.bytes.len(), env.deck_opt.len()), (side * side, side * side));
        let mut asymmetric = 0usize;
        for y in 0..side {
            for x in 0..side {
                let i = y * side + x;
                let t = (-env.tau * env.deck_opt[i].clamp(0.0, 1.25)).exp().clamp(0.0, 1.0);
                assert_eq!(env.bytes[i], ((t * env.inv_ref).clamp(0.0, 1.0) * 255.0 + 0.5) as u8, "texel {x}, {y}");
                if env.bytes[i] != env.bytes[x * side + y] {
                    asymmetric += 1;
                }
            }
        }
        assert!(asymmetric > side * side / 10, "the deck differs along x and y: {asymmetric}");
        // Without the relief the deck's depth is the map's too.
        let plain = cpu.compose_ground_envelope(w, 0.9, &GroundLab::default(), 1);
        assert_ne!(plain.deck_opt, env.deck_opt, "the relief moves the deck");
    }
}
