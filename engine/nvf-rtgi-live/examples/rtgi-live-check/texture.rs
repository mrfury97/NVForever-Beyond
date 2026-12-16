//! The kernel's texture held against the CPU's packing: an entry that keeps its room, then whole rounds of
//! `solve_texture` over all reached points into a texture of the entry's atlas, read back and held against
//! `SolvedVolume::of_points`. In the entry's light every value is within a half float's step of the entry's own
//! bytes; with a lamp off, within a step of the GPU's moments in that light, packed, and within the entry check's
//! p95 1 % and max 5 % of the CPU's solve. The shell and the texels of no point stay exactly zero, and no point is
//! skipped. The reached texels start as -1, so a point that is not written fails. No value read back may be
//! infinite or no number, and the fixed alphas (1 | 0 | 0) are exact. Then the kernel's guard on its own
//! (`Target::Guard`): injected sums of infinity, a NaN or past 65504 leave a point's four old texels as they were
//! and mark it, sums of 65504 or less are written.

use super::fixtures::{rooms, Fixture};
use super::gpu::Gpu;
use nvf_rtgi::{directions, gathered, prepare, Moments, Place, SceneLimits, Seeds, SolvedVolume};
use nvf_rtgi_live::{enter, probes_of, read_back, scoped, skipped_of, Budget, Config, Entered, EntryConfig, Kept, Kernel, Live, PackedLight, Poll, Relight, Target, WgpuWaves};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

pub const TEXEL: usize = 8;
/// -1 in a half float.
pub const UNWRITTEN: u16 = 0xBC00;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// A half float's value.
pub fn half(h: u16) -> f32 {
    let (e, m) = (i32::from((h >> 10) & 0x1F), f32::from(h & 0x3FF));
    let size = match e {
        0 => m * 2f32.powi(-24),
        31 if m == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    };
    if h & 0x8000 != 0 { -size } else { size }
}

/// Both finite, and the same, a step apart on one side of zero, or a zero read where a value below the least normal
/// half float was asked (a device may flush those).
fn near(got: u16, want: u16) -> bool {
    let (x, y) = (got & 0x7FFF, want & 0x7FFF);
    x < 0x7C00 && y < 0x7C00 && (got == want || (x == 0 && y < 0x0400) || ((got ^ want) & 0x8000 == 0 && x.abs_diff(y) <= 1))
}

/// A half float read back, finite and within its rounding of `want`.
fn close(got: u16, want: f32) -> bool {
    let v = half(got);
    v.is_finite() && (v - want).abs() <= want.abs() / 1024.0
}

pub fn halves(bytes: &[u8], texel: usize) -> [u16; 4] {
    std::array::from_fn(|k| u16::from_le_bytes([bytes[texel * TEXEL + 2 * k], bytes[texel * TEXEL + 2 * k + 1]]))
}

/// The texels of a point's four slabs, of its texel in the first.
pub fn slabs(t: [u32; 3], step: u32, atlas: [u32; 3]) -> [usize; 4] {
    std::array::from_fn(|s| (((t[2] + s as u32 * step) * atlas[1] + t[1]) * atlas[0] + t[0]) as usize)
}

/// The fixed alphas of the slabs; the second is the luminance.
const ALPHAS: [Option<u16>; 4] = [Some(0x3C00), None, Some(0), Some(0)];

/// What the readback has of packed bytes: values of the reached points read back infinite or no number, more than a
/// step off, or fixed alphas not exact; of the 12 channels the worst p95 and max difference, as percentages of the
/// packed mean C0 luminance; texels of no point that are not zero; values that differ from `before`'s.
#[derive(Debug, Default)]
struct Compared {
    unfinite: usize,
    far: usize,
    alphas: usize,
    p95: f64,
    max: f64,
    stray: usize,
    changed: usize,
}

impl Compared {
    fn exact(&self) -> bool {
        self.unfinite == 0 && self.far == 0 && self.alphas == 0 && self.stray == 0
    }
}

fn compare(got: &[u8], want: &[u8], before: &[u8], texels: &[[u32; 3]], step: u32, atlas: [u32; 3]) -> Compared {
    let mut out = Compared::default();
    let mut theirs = vec![false; got.len() / TEXEL];
    let mut errors: Vec<Vec<f64>> = (0..12).map(|_| Vec::with_capacity(texels.len())).collect();
    let mut mean = 0.0;
    for t in texels {
        let at = slabs(*t, step, atlas);
        let c0 = halves(want, at[0]).map(half);
        mean += f64::from(0.2126 * c0[0] + 0.7152 * c0[1] + 0.0722 * c0[2]) / texels.len() as f64;
        for (s, i) in at.into_iter().enumerate() {
            theirs[i] = true;
            let (g, w, b) = (halves(got, i), halves(want, i), halves(before, i));
            out.unfinite += g.iter().filter(|h| **h & 0x7FFF >= 0x7C00).count();
            out.alphas += usize::from(ALPHAS[s].is_some_and(|a| g[3] != a));
            out.far += (0..4).filter(|k| !near(g[*k], w[*k])).count();
            out.changed += (0..4).filter(|k| g[*k] != b[*k]).count();
            for (k, (g, w)) in g.iter().zip(w).take(3).enumerate() {
                errors[3 * s + k].push(f64::from((half(*g) - half(w)).abs()));
            }
        }
    }
    out.stray = theirs.iter().enumerate().filter(|(i, t)| !**t && got[i * TEXEL..(i + 1) * TEXEL] != [0; TEXEL]).count();
    for mut e in errors {
        e.sort_unstable_by(f64::total_cmp);
        let last = e.len() - 1;
        out.p95 = out.p95.max(100.0 * e[last - e.len() / 20] / mean);
        out.max = out.max.max(100.0 * e[last] / mean);
    }
    out
}

/// The packed bytes with the reached points' texels at -1.
fn unwritten(volume: &SolvedVolume, texels: &[[u32; 3]]) -> Vec<u8> {
    let mut bytes = volume.rgba16f_le.clone();
    for i in texels.iter().flat_map(|t| slabs(*t, volume.slab_step(), volume.atlas)) {
        bytes[i * TEXEL..(i + 1) * TEXEL].copy_from_slice(&[UNWRITTEN.to_le_bytes(); 4].concat());
    }
    bytes
}

fn fill(gpu: &Gpu, texture: &wgpu::Texture, bytes: &[u8]) {
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(texture.width() * TEXEL as u32), rows_per_image: Some(texture.height()) };
    gpu.queue.write_texture(texture.as_image_copy(), bytes, layout, texture.size());
}

/// The volume's texture as the game makes it for live updates.
pub fn atlas(gpu: &Gpu, size: [u32; 3], bytes: &[u8]) -> Result<wgpu::Texture> {
    scoped(&gpu.device, "the atlas", || {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
        let size = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor { label: Some("rtgi_check_atlas"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D3, format: wgpu::TextureFormat::Rgba16Float, usage, view_formats: &[] });
        fill(gpu, &texture, bytes);
        texture
    })
}

/// The texture's bytes, without the rows' padding.
pub fn read_texture(gpu: &Gpu, texture: &wgpu::Texture) -> Result<Vec<u8>> {
    let (row, rows) = (texture.width() as usize * TEXEL, (texture.height() * texture.depth_or_array_layers()) as usize);
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let staging = scoped(&gpu.device, "the atlas's readback", || {
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_check_atlas_readback"), size: (padded * rows) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_check_atlas_readback") });
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: Some(texture.height()) };
        encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &staging, layout }, texture.size());
        gpu.queue.submit([encoder.finish()]);
        staging
    })?;
    let done = Arc::new(Mutex::new(None));
    let set = done.clone();
    staging.map_async(wgpu::MapMode::Read, .., move |r| {
        if let Ok(mut d) = set.lock() {
            *d = Some(r.is_ok());
        }
    });
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).map_err(text)?;
    if done.lock().map_or(None, |d| *d) != Some(true) {
        return Err("the atlas's readback was not mapped".into());
    }
    let mapped = staging.get_mapped_range(..).map_err(text)?;
    let bytes = mapped.chunks(padded).flat_map(|r| &r[..row]).copied().collect();
    drop(mapped);
    staging.unmap();
    Ok(bytes)
}

/// A whole round, a batch a submit, each waited for: the batches' milliseconds.
fn round(gpu: &Gpu, live: &Live) -> Result<Vec<f64>> {
    let mut times = Vec::new();
    for batch in 0..live.batches() {
        let start = Instant::now();
        let index = scoped(&gpu.device, "a texture batch", || {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_check_texture") });
            live.encode(&mut encoder, batch, None);
            gpu.queue.submit([encoder.finish()])
        })?;
        gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(30)) }).map_err(text)?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    gpu.sound()?;
    Ok(times)
}

fn timing(times: &[f64]) -> String {
    let mut t = times.to_vec();
    t.sort_unstable_by(f64::total_cmp);
    format!("{} batches, ms a batch min {:.2} median {:.2} max {:.2}, round {:.2}", t.len(), t[0], t[t.len() / 2], t[t.len() - 1], t.iter().sum::<f64>())
}

/// Injected sums, the bits and whether they are written: infinity, a NaN and past 65504 are not.
const PATTERNS: [(u32, bool); 8] = [(0x7F80_0000, false), (0xFF80_0000, false), (0x7FC0_0000, false), (0x477F_F000, false), (0xC77F_F000, false), (0x477F_E000, true), (0xC77F_E000, true), (0x3F00_0000, true)];
/// The old texels of a point's slabs: 1, 2, 3 and 4.
const OLD: [u16; 4] = [0x3C00, 0x4000, 0x4200, 0x4400];

/// The guard alone: point i takes pattern i % 8 in channel i % 12 (`Target::Guard`), its texels the old ones before.
/// The texels of points in the entry's order.
fn guard(gpu: &Gpu, kernel: &Arc<Kernel>, kept: &Kept, texels: &[[u32; 3]], config: &Config, atlas_bytes: usize) -> Result<bool> {
    let (step, size) = kept.points().layout();
    let mut old = vec![0u8; atlas_bytes];
    for t in texels {
        for (s, i) in slabs(*t, step, size).into_iter().enumerate() {
            old[i * TEXEL..(i + 1) * TEXEL].copy_from_slice(&[OLD[s].to_le_bytes(); 4].concat());
        }
    }
    let texture = atlas(gpu, size, &old)?;
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let live = Live::texture(&gpu.device, kernel.clone(), kept.room().clone(), kept.points(), kept.light(), config, &view)?;
    let words: Vec<u8> = (0..texels.len()).flat_map(|i| PATTERNS[i % 8].0.to_le_bytes()).collect();
    gpu.queue.write_buffer(live.out(), 0, &words);
    round(gpu, &live)?;
    let raw = read_back(&gpu.device, &gpu.queue, live.out())?;
    let skipped = skipped_of(&raw);
    // The word itself: exactly 1 where the point was not written, 0 where it was.
    let words: Vec<u32> = raw.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    let exact = words.len() == texels.len() && words.iter().enumerate().all(|(i, w)| *w == u32::from(!PATTERNS[i % 8].1));
    let got = read_texture(gpu, &texture)?;
    let mut wrong = 0;
    for (i, t) in texels.iter().enumerate() {
        let (bits, written) = PATTERNS[i % 8];
        let at = slabs(*t, step, size);
        if !written {
            wrong += at.iter().filter(|&&j| got[j * TEXEL..(j + 1) * TEXEL] != old[j * TEXEL..(j + 1) * TEXEL]).count();
            continue;
        }
        let mut c = [0.25f32; 12];
        c[i % 12] = f32::from_bits(bits);
        let v = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let want = [[c[0], c[1], c[2], 1.0], [c[3], c[4], c[5], v], [c[6], c[7], c[8], 0.0], [c[9], c[10], c[11], 0.0]];
        for (s, j) in at.into_iter().enumerate() {
            let g = halves(&got, j);
            wrong += (0..4).filter(|k| !close(g[*k], want[s][*k])).count() + usize::from(ALPHAS[s].is_some_and(|a| g[3] != a));
        }
    }
    let marked: Vec<u32> = (0..texels.len() as u32).filter(|i| !PATTERNS[*i as usize % 8].1).collect();
    let mut theirs = vec![false; got.len() / TEXEL];
    texels.iter().flat_map(|t| slabs(*t, step, size)).for_each(|j| theirs[j] = true);
    let stray = (0..theirs.len()).filter(|j| !theirs[*j] && got[j * TEXEL..(j + 1) * TEXEL] != old[j * TEXEL..(j + 1) * TEXEL]).count();
    let passed = texels.len() >= PATTERNS.len() && exact && skipped == marked && wrong == 0 && stray == 0;
    println!("{} the guard: {} points, {} not written as injected ({} marked, the words {}), {wrong} values wrong, {stray} stray texels", if passed { "PASS" } else { "FAIL" }, texels.len(), marked.len(), skipped.len(), if exact { "exactly 1 and 0" } else { "not exactly 1 and 0" });
    Ok(passed)
}

fn check(gpu: &Gpu, kernels: [&Arc<Kernel>; 2], f: &Fixture, budget: &Budget, dense: bool) -> Result<bool> {
    let [kernel, guarding] = kernels;
    let scene = prepare(f.scene(&f.parts), &SceneLimits::default(), 1, &|| false).map_err(text)?;
    let mut cfg = EntryConfig::new(Instant::now() + Duration::from_secs(120));
    if dense {
        cfg.gather.spacing = 13.0;
        cfg.gather.threads = 4;
    }
    let solve = cfg.solve();
    let mut waves = WgpuWaves::new(gpu.device.clone(), gpu.queue.clone(), gpu.kernel(Target::Reach)?, gpu.kernel(Target::Moments)?, Poll::Wait).map_err(text)?.keeping();
    let Entered { volume, reached, kept, .. } = enter(&scene, &f.light, &Seeds::at(f.from.clone()), &cfg, &mut waves, budget, &|| false).map_err(text)?;
    let kept = kept?;
    // In the entry's order, as the points are numbered.
    let points: Vec<[u32; 3]> = reached.reached.iter().map(|p| std::array::from_fn(|k| p[k].abs_diff(volume.low[k]) + 1)).collect();
    let (step, size) = kept.points().layout();
    if (step, size) != (volume.slab_step(), volume.atlas) || points.len() != kept.points().positions().len() || points.len() != volume.counts.reached {
        return Err(format!("{}: points laid out for {size:?}, the volume's atlas is {:?}", f.name, volume.atlas));
    }
    let config = Config { emission: solve.gather.emission, ..Config::default() };
    let texture = atlas(gpu, size, &unwritten(&volume, &points))?;
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut live = Live::texture(&gpu.device, kernel.clone(), kept.room().clone(), kept.points(), kept.light(), &config, &view)?;
    // The order a round in play takes (nearest first) is the caller's: here the last point first.
    live.set_order(&gpu.queue, &(0..live.points()).rev().collect::<Vec<_>>())?;
    let times = round(gpu, &live)?;
    let skipped = skipped_of(&read_back(&gpu.device, &gpu.queue, live.out())?).len();
    let first = read_texture(gpu, &texture)?;
    let unset = unwritten(&volume, &points);
    let lit = compare(&first, &volume.rgba16f_le, &unset, &points, step, size);
    // The 13-unit grid has 3,705 points, at least eight batches.
    let exercised = !dense || (points.len() == 3705 && live.batches() >= 8);
    let entry_light = exercised && first.len() == volume.rgba16f_le.len() && lit.exact() && skipped == 0;
    println!("{} {} (spacing {}): {} points in the entry's light, {skipped} skipped, {} values not finite, {} past a step, {} fixed alphas not exact, {} stray texels", if entry_light { "PASS" } else { "FAIL" }, f.name, cfg.gather.spacing, points.len(), lit.unfinite, lit.far, lit.alphas, lit.stray);
    println!("  {}", timing(&times));

    // The first lamp off, in the same texture.
    let mut dark = f.light.clone();
    if dark.lamps.is_empty() {
        return Err(format!("{}: no lamp to put out", f.name));
    }
    dark.lamps.remove(0);
    let packed = PackedLight::of(&dark)?;
    let mut _more = None;
    let relit = live.update_light(&gpu.queue, &packed);
    if let Relight::Rebind { bytes, .. } = relit {
        _more = Some(budget.reserve("check light", bytes).map_err(text)?);
        live.rebind(&gpu.device, &packed)?;
    }
    fill(gpu, &texture, &unset);
    let times = round(gpu, &live)?;
    let skipped = skipped_of(&read_back(&gpu.device, &gpu.queue, live.out())?).len();
    let second = read_texture(gpu, &texture)?;
    let of = |moments: Vec<Moments>| -> Result<SolvedVolume> {
        let lit: BTreeMap<Place, Moments> = reached.reached.iter().copied().zip(moments).collect();
        SolvedVolume::of_points(&lit, reached.coverage, &solve).map_err(text)
    };
    let gpu_moments = probes_of(&gpu.run(Target::Moments, kept.room(), kept.points(), &dark, &config)?).iter().map(|p| p.moments).collect();
    let cpu_moments = gathered(&scene, &dark, kept.points().positions(), &directions(solve.gather.rays), &solve.gather, &|| false).map_err(text)?;
    let (on_gpu, on_cpu) = (of(gpu_moments)?, of(cpu_moments)?);
    if (on_gpu.atlas, on_cpu.atlas) != (volume.atlas, volume.atlas) {
        return Err(format!("{}: the lamp-off volumes' atlases differ from the entry's", f.name));
    }
    let gpu_lit = compare(&second, &on_gpu.rgba16f_le, &first, &points, step, size);
    let cpu_lit = compare(&second, &on_cpu.rgba16f_le, &first, &points, step, size);
    let lamp_off = skipped == 0 && gpu_lit.exact() && gpu_lit.changed > 0 && cpu_lit.p95 <= 1.0 && cpu_lit.max <= 5.0;
    println!("{} {}: a lamp off ({relit:?}), {skipped} skipped, {} values not finite, {} past a step of the GPU's moments, {} alphas, {} stray, {} values changed; CPU p95 {:.4}% max {:.4}%", if lamp_off { "PASS" } else { "FAIL" }, f.name, gpu_lit.unfinite, gpu_lit.far, gpu_lit.alphas, gpu_lit.stray, gpu_lit.changed, cpu_lit.p95, cpu_lit.max);
    println!("  {}", timing(&times));
    let guarded = dense || guard(gpu, guarding, &kept, &points, &config, volume.rgba16f_le.len())?;
    drop(live);
    kept.retire(&gpu.queue, || ());
    Ok(entry_light && lamp_off && guarded)
}

pub fn run(gpu: &Gpu) -> Result<bool> {
    gpu.writes.clone().map_err(|why| format!("live updates: {why}"))?;
    let start = Instant::now();
    let kernel = Arc::new(Kernel::new(&gpu.device, Target::Texture)?);
    println!("the texture kernel made in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    let guarding = Arc::new(Kernel::new(&gpu.device, Target::Guard)?);
    let mut made = Vec::new();
    rooms(&mut made);
    let mut passed = true;
    for (i, fixture) in made.iter().enumerate() {
        for dense in [false, true].into_iter().take(if i == 0 { 2 } else { 1 }) {
            let budget = Budget::default();
            passed &= check(gpu, [&kernel, &guarding], fixture, &budget, dense)?;
            // All that was kept is dropped: nothing is held once the queue is done.
            gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(30)) }).map_err(text)?;
            if budget.usage().held != 0 {
                return Err(format!("{} bytes held after the texture check: {:?}", budget.usage().held, budget.resources()));
            }
        }
    }
    Ok(passed)
}
