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
/// vector, B and A two unrelated scalars (B the vertical part of the detail's displacement, A
/// spare) [design].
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
fn par_rows<T: Send>(buf: &mut [T], row_len: usize, workers: usize, fill: impl Fn(usize, &mut [T]) + Sync) {
    let rows = buf.len() / row_len;
    let rows_per_chunk = rows.div_ceil(workers.max(1)).max(1);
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

    // Level 0 first, then the rest of the chain in place of it (one layer: mip-major order).
    let level0 = (CURL_SIZE * CURL_SIZE * 4) as usize;
    let mut curl_img = Image::new(
        Extent3d { width: CURL_SIZE, height: CURL_SIZE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        baked.curl_bytes[..level0].to_vec(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    curl_img.texture_descriptor.mip_level_count = CURL_MIPS;
    curl_img.data_order = bevy::render::render_resource::TextureDataOrder::MipMajor;
    curl_img.data = Some(baked.curl_bytes.clone());
    curl_img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    let curl_map = images.add(curl_img);

    CloudArchetypeAssets { archetype_array, height_lut, curl_map, shape: None, detail: None, detail_means: [0.5; 2] }
}

const MARCH_SHADER_HANDLE: Handle<Shader> = uuid_handle!("e4a7c812-3f91-4b6e-9d2a-5c18f0e23a64");
const SHADOW_SHADER_HANDLE: Handle<Shader> = uuid_handle!("b7c3e904-2d18-4f5a-8e31-9a40d6f2c1b8");

/// Uniform uploaded to `@group(2) @binding(0)` of `medium_trace.wesl` (via
/// `cloud_archetype_march.wesl`) under Physical lighting. Layout: 368 bytes (23 × vec4: 14
/// the look's, 9 the lab's).
#[derive(Clone, Copy, Debug, Default, ShaderType)]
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
}

/// LAB: look experiments without a rebuild. `NVF_CLOUD_LAB="dens=0.8,stops=2,light=1"`;
/// unset keys keep the shipped values. Read once. `dens`, `detail`, `amb`, `sun`, `bend`,
/// `reach`, `upreach`, `wispamp`, `zen`, `ring`, `ground` and `veil` multiply what is built
/// in; `thr` is added to the map's threshold; the rest replace a value (`edge` and `aofloor`
/// only when set: `edge` under 0 is the height LUT's softness, `light` 0 the slab model).
///
/// A developer aid, gated by `crate::dev_aids`: the variable is read only through
/// `dev_aids::var`, which looks at the environment only in tests, debug builds and a build with
/// the `dev-aids` feature. A release build never reads `NVF_CLOUD_LAB`, so [`cloud_lab`] keeps
/// the defaults below and the clouds draw with the shipped values.
#[derive(Clone, Copy, Debug)]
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
}

pub fn cloud_lab() -> &'static CloudLab {
    static LAB: std::sync::OnceLock<CloudLab> = std::sync::OnceLock::new();
    LAB.get_or_init(|| {
        let mut lab = CloudLab {
            dens: 1.0,
            stops: None,
            window: None,
            carve: None,
            lab0: [2.0, 0.0, 1.0, 0.24],
            lab1: [1.0, 0.80, 1.25, 0.30],
            lab2: [0.55, 1.0, 0.45, -1.0],
            lab3: [0.80, 0.22, 0.45, 12.0],
            lab4: [1.0, 0.90, 2.0, 1.0],
            lab5: [0.6, 0.0, 0.70, 1.0],
            lab6: [0.0, 1.0, 1.0, 2.4],
            lab7: [0.08, 0.06, 0.24, 0.72],
            lab8: [1.4, 0.85, 1.0, 0.25],
            thr: 0.0,
            bodywarp: 0.06,
            detmip: -1.0,
            sunset: 1.0,
            night: 1.0,
            overcast: 1.0,
            flash: 0.0,
        };
        // Developer aid: `dev_aids::var` is `None` without a look in a release build (see above).
        if let Some(text) = crate::dev_aids::var("NVF_CLOUD_LAB") {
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
                    _ => {}
                }
            }
            info!("cloud archetypes: LAB {lab:?}");
        }
        lab
    })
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
struct MainCloudArchetype {
    active: bool,
    cloud_ibl_enabled: bool,
    uniform: CloudArchetypeUniform,
    archetype_array: Option<Handle<Image>>,
    height_lut: Option<Handle<Image>>,
    curl_map: Option<Handle<Image>>,
    shape: Option<Handle<Image>>,
    detail: Option<Handle<Image>>,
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

/// [`CloudMarch`] for this frame, named in the log when it changes.
fn follow_cloud_march(
    request: Option<Res<crate::medium::MediumRequest>>,
    arch: Res<MainCloudArchetype>,
    aerial: Option<Res<crate::physical_aerial::MainPhysicalAerial>>,
    mut march: ResMut<CloudMarch>,
) {
    let traced = request.is_some_and(|r| r.trace.is_some());
    let now = CloudMarch::decide(traced, arch.active, arch.uniform.map_xform.w, aerial.is_some_and(|a| a.active));
    if *march != now {
        info!("volumetric clouds: drawn by {}", now.line());
        *march = now;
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
        Self { rg: std::sync::Arc::new(layers) }
    }

    /// Compose a `512×512` `R8Unorm` ground transmittance map (`255` = clear sun, `0` = opaque)
    /// from WTHR-blended archetype weights and mean cover. Preserves full open-sky sun in clear
    /// weather and carves luminous sky-break corridors in overcast/storm decks. The fair and
    /// broken layers are cut at the threshold the clouds are drawn with ([`shape_params`]), so
    /// the shadows lie under the clouds.
    pub fn compose_shadow_map(&self, weights: [f32; 4], mean_cover: f32) -> Vec<u8> {
        let n = (ARCHETYPE_SIZE * ARCHETYPE_SIZE) as usize;
        let cover_gain = (0.86 + 0.36 * mean_cover.clamp(0.0, 1.0)).clamp(0.86, 1.24);
        let overcast = (weights[2] + 0.85 * weights[3]).clamp(0.0, 1.0);
        let tau = 3.55 - 0.90 * overcast;
        let shape = shape_params(weights, mean_cover);
        let cells_w: f32 = weights[..2].iter().filter(|w| **w > 1e-4).sum();
        let mut raw = vec![1.0f32; n];
        let mut hist = [0u32; 256];
        for (i, slot) in raw.iter_mut().enumerate() {
            let mut opt = 0.0f32;
            // Fair and broken: the blended percentile against the threshold, as the shader does,
            // with its floor under thin coverage; the column's top from the vigour.
            if cells_w > 0.0 {
                let (mut p, mut v) = (0.0f32, 0.0f32);
                for (k, &w) in weights[..2].iter().enumerate() {
                    if w > 1e-4 {
                        let [r, g] = self.rg[k][i];
                        p += w * f32::from(r);
                        v += w * f32::from(g);
                    }
                }
                let inv = 1.0 / (255.0 * cells_w);
                let cov = shape.cover(p * inv);
                let cov = cov * smoothstep(0.10, 0.26, cov);
                opt += cells_w * cov * (0.35 + 0.65 * shape.top_at(v * inv));
            }
            // Overcast and storm: the baked optical thickness `cov * (0.35 + 0.65 * height)`.
            for (k, &w) in weights.iter().enumerate().skip(2) {
                if w > 1e-4 {
                    let [r, g] = self.rg[k][i];
                    let cov = f32::from(r) * (1.0 / 255.0);
                    let h = f32::from(g) * (1.0 / 255.0);
                    let thickness = (cov * (0.35 + 0.65 * h)).clamp(0.0, 1.0);
                    opt += w * (((thickness * 255.0 + 0.5) as u8) as f32 * (1.0 / 255.0)) * cover_gain;
                }
            }
            let t = (-tau * opt.clamp(0.0, 1.25)).exp().clamp(0.0, 1.0);
            *slot = t;
            hist[((t * 255.0 + 0.5) as usize).min(255)] += 1;
        }
        // Under overcast/storm decks, gently lift the 92nd-percentile sky breaks toward full sun
        // so bright breaks cast unmistakable luminous pools across the Mojave valley without
        // crushing uniform overcast flat.
        let mut ref_t = 1.0f32;
        if overcast > 0.15 {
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
        out
    }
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
    let cpu_maps = CloudArchetypeCpuMaps::from_baked(&done.maps);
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
pub fn archetype_drift_uv(drift: [f64; 2], cloud_secs: f64) -> Vec2 {
    let inv_span = f64::from(1.0 / ARCHETYPE_WORLD_SPAN);
    let base_u = drift[0] * 60_000.0 + cloud_secs * FIXED_DRIFT_U_PER_SEC;
    let base_v = drift[1] * 60_000.0 + cloud_secs * FIXED_DRIFT_V_PER_SEC;
    Vec2::new(wrap_unit(base_u * inv_span), wrap_unit(base_v * inv_span))
}

/// The same drift as [`archetype_drift_uv`] in world units, for the 3D noise and the curl map:
/// their periods do not divide the archetype maps' span, so a drift wrapped to the span would
/// make them jump each time the maps come round (every span / speed seconds). Wrapped at
/// [`WIND_WRAP`] instead, far beyond it, where `f32` still holds half a unit [design].
pub fn archetype_wind(drift: [f64; 2], cloud_secs: f64) -> Vec2 {
    let u = drift[0] * 60_000.0 + cloud_secs * FIXED_DRIFT_U_PER_SEC;
    let v = drift[1] * 60_000.0 + cloud_secs * FIXED_DRIFT_V_PER_SEC;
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
/// Smooth rolling atmospheric transition parameters for live region/weather triggers (~20-24 s
/// for a full Clear <-> Overcast shift so weather fronts build organically instead of snapping).
const WEATHER_SLEW_TAU_SECS: f32 = 9.0;
const WEATHER_SLEW_MAX_RATE: f32 = 0.045;
const LIFT_SLEW_MAX_RATE: f32 = 220.0;

#[inline]
fn slew_toward(cur: f32, target: f32, dt: f32, tau: f32, max_rate: f32) -> f32 {
    let diff = target - cur;
    let exp_step = diff * (1.0 - (-dt / tau.max(1e-3)).exp());
    let max_step = max_rate * dt;
    cur + exp_step.clamp(-max_step, max_step)
}

/// Shared runtime state for Physical volumetric clouds and their ground shadows (`cloud_shadows.rs`).
///
/// Handles two player-facing continuity guarantees:
/// 1. **Wait / Sleep / Fast Travel progression:** tracks continuous in-game calendar hours
///    (`SkyState::clock_hours`: the calendar's date, which turns at midnight, plus the hour),
///    advancing cloud drift when the
///    player skips game time (while remaining 100% frozen under `NVF_PLAY_DEBUG_CLOUD_PHASE`).
/// 2. **Organic rolling weather transitions:** rate-limits region/weather changes (e.g. walking
///    into Black Mountain or Searchlight) over ~20-25 s and reverses cleanly if a player straddles
///    a region boundary, while snapping immediately on startup, interior exits, teleports/forced
///    weather, or Wait/Fast-Travel time jumps.
#[derive(Resource, Clone, Debug)]
pub(crate) struct CloudAtmosphereState {
    pub initialized: bool,
    pub weights: [f32; 4],
    pub amount: f32,
    pub total_lift: f32,
    pub cloud_secs: f64,
    jump_offset_secs: f64,
    last_game_hours: Option<f64>,
    /// [`crate::sky::SkyState::clock_source`] of `last_game_hours` ([`Self::follow_clock_source`]).
    clock_source: Option<u64>,
    last_weather_id: Option<u32>,
    last_prev_id: Option<u32>,
    was_interior: bool,
}

impl Default for CloudAtmosphereState {
    fn default() -> Self {
        Self {
            initialized: false,
            weights: [1.0, 0.0, 0.0, 0.0],
            amount: 0.30,
            total_lift: FAIR_ALTITUDE_LIFT,
            cloud_secs: 0.0,
            jump_offset_secs: 0.0,
            last_game_hours: None,
            clock_source: None,
            last_weather_id: None,
            last_prev_id: None,
            was_interior: false,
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
        let w_cur = archetype_weights(amount_target, inp.cur_classification);
        let weights_target = if let Some(prev_cls) = inp.prev_classification.filter(|_| inp.fade < 1.0) {
            let w_prev = archetype_weights(amount_target, prev_cls);
            let f = smoothstep(0.0, 1.0, inp.fade.clamp(0.0, 1.0));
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
        } else {
            w_cur
        };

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

        // Instant forced weather change (ForceWeather / --weather / worldspace switch):
        // weather_id changed directly with no active fade (both before and now).
        let instant_weather = inp.prev_id.is_none()
            && self.last_prev_id.is_none()
            && self.last_weather_id.is_some_and(|id| id != inp.weather_id);
        let snap = !self.initialized
            || self.was_interior
            || inp.frozen_phase.is_some()
            || time_jumped
            || instant_weather;

        let dt = inp.dt_secs.clamp(0.0, 0.25);
        if snap {
            self.weights = weights_target;
            self.amount = amount_target;
        } else if dt > 0.0 {
            for (w, &target) in self.weights.iter_mut().zip(&weights_target) {
                *w = slew_toward(
                    *w,
                    target,
                    dt,
                    WEATHER_SLEW_TAU_SECS,
                    WEATHER_SLEW_MAX_RATE,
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
                WEATHER_SLEW_TAU_SECS,
                WEATHER_SLEW_MAX_RATE,
            )
            .clamp(0.0, 1.0);
        }

        let lift_target = fair_altitude_lift(self.weights[0]);
        if snap {
            self.total_lift = lift_target;
        } else if dt > 0.0 {
            self.total_lift = slew_toward(
                self.total_lift,
                lift_target,
                dt,
                WEATHER_SLEW_TAU_SECS,
                LIFT_SLEW_MAX_RATE,
            );
        }

        self.initialized = true;
        self.was_interior = false;
        self.last_weather_id = Some(inp.weather_id);
        self.last_prev_id = inp.prev_id;
    }
}

fn advance_cloud_atmosphere(
    sky: Option<Res<crate::sky::SkyState>>,
    cover: Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
    time: Res<Time>,
    mut state: ResMut<CloudAtmosphereState>,
) {
    let Some(sky) = sky else { return };
    let published = cover.as_deref().and_then(|p| p.0.as_ref());
    // Wait for the weather's first real cover reading before marking the atmosphere initialized
    // outdoors; otherwise cold load starts at the 0.30 placeholder and visibly slews down over
    // ~45 seconds once the cloud texture's actual mean cover is published.
    if sky.interior.is_none() && published.is_none() && !state.initialized {
        return;
    }
    let target_amount = published.map_or(state.amount, |c| c.mean_cover.clamp(0.0, 1.0));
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
        prev_id: sky.prev.as_ref().map(|p| p.form_id),
        fade: sky.fade,
        cur_classification: sky.weather.classification,
        prev_classification: sky.prev.as_ref().map(|p| p.classification),
        target_amount,
    });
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

#[allow(clippy::too_many_arguments)]
fn update_cloud_archetype_uniform(
    sky: Option<Res<crate::sky::SkyState>>,
    cover: Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
    atmo: Option<Res<CloudAtmosphereState>>,
    assets: Option<Res<CloudArchetypeAssets>>,
    tune: Option<Res<crate::volumetric_clouds_tune::CloudTune>>,
    arch_tuning: Option<Res<CloudArchetypeTuning>>,
    cam: Query<&GlobalTransform, With<crate::fly::FlyCam>>,
    time: Res<Time>,
    mut out: ResMut<MainCloudArchetype>,
    mut logged_amount: Local<Option<f32>>,
    mut lightning: Local<LightningStrikeState>,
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
        let w_cur = archetype_weights(mc, sky.weather.classification);
        let w = if let Some(prev) = sky.prev.as_ref().filter(|_| sky.fade < 1.0) {
            let w_prev = archetype_weights(mc, prev.classification);
            let f = smoothstep(0.0, 1.0, sky.fade.clamp(0.0, 1.0));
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
        (w, mc, cs, fair_altitude_lift(w.x))
    };

    let clearness = sky.physical_sky_clearness();
    let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
    // High-altitude clouds (3–5 km up) continue catching direct warm sunlight ~3.5° below the
    // ground horizon (geometric horizon dip + atmospheric refraction), giving luminous peach-gold
    // dusk cloud rims instead of dark charcoal silhouettes.
    let twilight_vis = smoothstep(-0.095, 0.14, sun_dir.y);
    let light_dir = if sun_dir.y >= -0.085 {
        Vec3::new(sun_dir.x, sun_dir.y.max(-0.06), sun_dir.z).normalize()
    } else {
        // Point directly at the moon disc (-sun_dir), clamping only right at/below the horizon.
        Vec3::new(-sun_dir.x, (-sun_dir.y).max(0.05), -sun_dir.z).normalize()
    };

    let daylight = sky.physical_cloud_light();
    let sky_scale = sky.sky_scale();
    // Phase- and MoonlightNVSE-modulated lunar illumination weight (full moon 1.0, new moon 0.18).
    let moon_phase_w = if sky.climate.has_moon() {
        let lit = crate::night_sky::lit_share(sky.moon_phase());
        ((0.18 + 0.82 * lit) * sky.moon_brightness_multiplier()).clamp(0.0, 2.0)
    } else {
        0.12
    };
    // The light turns from the sun's side to the moon's at sun y -0.085: it fades to nothing
    // there and back, so the turn is never seen as a jump [design].
    let turn_fade = smoothstep(0.0, 0.03, (sun_dir.y + 0.085).abs());
    // Cloud-altitude solar transmittance: matches ground-level transmittance by day (`sun_y >= 0.14`)
    // and smoothly lifts to cloud height (+2.8 km above Mojave terrain) near/below the horizon so
    // clouds catch physical Rayleigh+Mie+Chappuis crimson sunset light down to ~-4 deg without a
    // cliff at `sun_dir.y == 0` (strictly from engine atmosphere + weather data, zero fixed tints).
    let cloud_sun_rgb = if sun_dir.y >= -0.085 {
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
    // Atmospheric Rayleigh scatter of moonlight at night (matching the night sky dome so shadowed
    // cloud cores stay velvety midnight slate-blue instead of crushing to pitch black).
    let night_moon_w = smoothstep(-0.085, -0.14, sun_dir.y);
    let lunar_sky = Vec3::from_array(daylight.sun) * (0.15 * moon_phase_w * night_moon_w);
    // The clouds take the sun's and the sky's own colours at every hour (no fixed tints): the
    // weather and the sky model set them, a visual preset may change them.
    let sun_rgb = cloud_sun_rgb;
    let sky_upper = sky_upper_raw + lunar_sky * 0.85;
    let sky_horizon = sky_horizon_raw + lunar_sky * 1.15;
    // Warm Mojave sand/red-rock desert ground bounce under clouds (never cold blue-grey!).
    let mojave_albedo = Vec3::new(0.36, 0.27, 0.19);
    let ground_bounce = mojave_albedo * (sun_rgb * sun_dir.y.max(0.08) * 0.95 + sky_horizon * 0.58);

    // Continuous shared drift (1:1 with `cloud_shadows.rs`).
    let inv_span = 1.0 / ARCHETYPE_WORLD_SPAN;
    let drift_uv = archetype_drift_uv(c.drift, cloud_secs);

    let fair_share = weights.x.clamp(0.0, 1.0);
    let plane_height = c.plane_height + lift;
    let above_ground = (crate::cloud_shadows::plane_above_ground() + lift).max(1_000.0);
    // Curve the shell to meet the horizon around 420k while tracing out to 620k so overcast and
    // heavy-fog skies tuck smoothly behind distant mountain ridges even from elevated viewpoints
    // (eliminates the bright sky-dome slit at dir.y == 0 on Searchlight, Dead Money, and Zion).
    let horizon_bend = 420_000.0f32;
    let horizon = 620_000.0f32;
    let shell_radius = (horizon_bend * horizon_bend) / (2.0 * above_ground);
    let domain_h = 28_000.0 - 2_000.0 * fair_share;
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
    // One line when the clouds first draw and whenever the amount has moved by more than 0.05:
    // what the weather asks for and where the map is cut for it.
    if logged_amount.is_none_or(|last| (last - amount).abs() > 0.05) {
        *logged_amount = Some(amount);
        info!(
            "cloud archetypes: cloud amount {:.3}, weights fair {:.2} broken {:.2} overcast {:.2} storm {:.2}, threshold t {:.3} (map share above it {:.3}), window {:.3}",
            amount,
            weights.x,
            weights.y,
            weights.z,
            weights.w,
            shape.t,
            1.0 - shape.t,
            shape.window
        );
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
        sky_horizon: sky_horizon.extend(cirrus_strength),
        ground_bounce: ground_bounce.extend(density_mult * cloud_lab().dens),
        flash: flash_rgb.extend(cloud_lab().overcast),
        flash_pos,
        wind: archetype_wind(c.drift, cloud_secs).extend(cloud_lab().detmip).extend(cloud_lab().sunset),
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
        gpu.ready = gpu.bind_group.is_some();
    }
}

/// The field is world-anchored (it depends on the uniform alone, not on the view), so it is
/// computed once a frame, by the first 3D camera's graph; the views after it read that one. Under
/// [`MIN_DRAWN_AMOUNT`] nothing reads it (the march and cloud_ibl.wesl return before sampling
/// it), so nothing is computed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_cloud_shadow_field(
    extracted: Res<ExtractedCloudArchetype>,
    gpu: Option<Res<CloudArchetypeGpu>>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    frame: Res<bevy::diagnostic::FrameCount>,
    mut computed: Local<Option<u32>>,
    mut ctx: RenderContext,
) {
    let Some(gpu) = gpu.as_deref() else { return };
    if !extracted.active || !gpu.ready || *computed == Some(frame.0) || !drawn_amount(extracted.uniform.map_xform.w) {
        return;
    }
    let (Some(arr_h), Some(lut_h)) = (extracted.archetype_array.as_ref(), extracted.height_lut.as_ref()) else {
        return;
    };
    let (Some(arr_gpu), Some(lut_gpu)) = (gpu_images.get(arr_h.id()), gpu_images.get(lut_h.id())) else {
        return;
    };
    let (Some(p_march), Some(p_bh), Some(p_bv)) = (
        cache.get_compute_pipeline(gpu.shadow_march_pipeline),
        cache.get_compute_pipeline(gpu.shadow_blur_h_pipeline),
        cache.get_compute_pipeline(gpu.shadow_blur_v_pipeline),
    ) else {
        return;
    };
    let Some(uniform_binding) = gpu.uniform.binding() else { return };

    let march_layout = cache.get_bind_group_layout(&gpu.shadow_march_layout);
    let march_bg = device.create_bind_group(
        "nvf_cloud_shadow_march_bg",
        &march_layout,
        &BindGroupEntries::sequential((
            uniform_binding,
            &arr_gpu.texture_view,
            &lut_gpu.texture_view,
            &gpu.repeat_sampler,
            &gpu.clamp_sampler,
            &gpu.shadow_a_view,
        )),
    );
    let blur_layout = cache.get_bind_group_layout(&gpu.shadow_blur_layout);
    let blur_h_bg = device.create_bind_group(
        "nvf_cloud_shadow_blur_h_bg",
        &blur_layout,
        &BindGroupEntries::with_indices(((6, &gpu.shadow_a_view), (7, &gpu.shadow_b_view))),
    );
    let blur_v_bg = device.create_bind_group(
        "nvf_cloud_shadow_blur_v_bg",
        &blur_layout,
        &BindGroupEntries::with_indices(((6, &gpu.shadow_b_view), (7, &gpu.shadow_a_view))),
    );

    let wg = SHADOW_FIELD_SIZE.div_ceil(8);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
        label: Some("nvf_cloud_shadow_field"),
        timestamp_writes: None,
    });
    let span = diagnostics.time_span(&mut pass, "nvf_cloud_shadow_field");
    pass.set_pipeline(p_march);
    pass.set_bind_group(0, &march_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    pass.set_pipeline(p_bh);
    pass.set_bind_group(0, &blur_h_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    pass.set_pipeline(p_bv);
    pass.set_bind_group(0, &blur_v_bg, &[]);
    pass.dispatch_workgroups(wg, wg, 1);
    span.end(&mut pass);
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
    fn march_shader_is_valid_wgsl_and_uniform_is_23_vec4() {
        use bevy::render::render_resource::ShaderSize;
        use wgpu::naga;
        assert_eq!(CloudArchetypeUniform::SHADER_SIZE.get(), 23 * 16);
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

    /// #6078: the archetype march draws only when traced, with the archetype uniform active, the
    /// aerial LUT active (the trace's `NVF_AERIAL_LUT` variant) and an amount the shader draws;
    /// every other traced frame is the refined march's. Each consumer follows this one decision:
    /// the light volume is not swept and the cloud shadows take the archetype map only then.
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
        let Ok(dir) = std::env::var("NVF_EXPORT_ARCHETYPE_PREVIEWS") else { return };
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
}
