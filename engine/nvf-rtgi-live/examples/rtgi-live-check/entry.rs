//! Exercise the worker with the check's warmed kernels and closed rooms, including a late map.

use super::fixtures::{room, rooms, Fixture};
use super::gpu::Gpu;
use nvf_rtgi::{fit, prepare, reach, solve, Failed, FitConfig, FitOutcome, Moments, Place, PreparedScene, Reason, SceneLimits, Seeds, V3};
use nvf_rtgi_live::{enter, enter_and_fit, Budget, Cause, EntryConfig, EntryRoom, Poll, Refusal, Target, Waves, WgpuWaves};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn waves(gpu: &Gpu, poll: Poll) -> Result<WgpuWaves> {
    Ok(WgpuWaves::new(gpu.device.clone(), gpu.queue.clone(), gpu.kernel(Target::Reach)?, gpu.kernel(Target::Moments)?, poll)?)
}

/// Keep the original coefficients for comparison before the packer rounds them to half floats.
struct Recorded<'a> {
    device: &'a wgpu::Device,
    gpu: WgpuWaves,
    lit: Vec<Moments>,
    classified: usize,
}

impl<'a> Recorded<'a> {
    fn new(gpu: &'a Gpu, poll: Poll) -> Result<Self> {
        Ok(Self { device: &gpu.device, gpu: waves(gpu, poll)?, lit: Vec::new(), classified: 0 })
    }
}

impl Waves for Recorded<'_> {
    fn prepare(&mut self, room: &EntryRoom<'_>) -> std::result::Result<(), Refusal> {
        self.gpu.prepare(room)?;
        let parts = room.budget.resources();
        let allocator = self.device.generate_allocator_report().map_or_else(|| "unavailable".into(), |report| format!("{report:.6?}"));
        println!("  after build submit: [hypothesis] {} structure bytes, {} build scratch bytes, device allocator {allocator}", parts["BLAS and TLAS"].peak, parts["build scratch"].peak);
        Ok(())
    }

    fn reach(&mut self, room: &mut EntryRoom<'_>, places: &[Place], points: &[V3]) -> std::result::Result<Vec<[u32; 2]>, Failed> {
        let counts = self.gpu.reach(room, places, points)?;
        self.classified += counts.len();
        Ok(counts)
    }

    fn moments(&mut self, room: &mut EntryRoom<'_>, points: &[V3]) -> std::result::Result<Vec<Moments>, Failed> {
        let moments = self.gpu.moments(room, points)?;
        self.lit.clone_from(&moments);
        Ok(moments)
    }

    fn release(&mut self) { self.gpu.release(); }
}

/// Gate D measures each channel separately against mean CPU C0 luminance. Return the worst
/// nearest-rank p95 and maximum, as percentages of that mean.
fn differences(cpu: &[Moments], gpu: &[Moments]) -> Result<(f64, f64)> {
    if cpu.len() != gpu.len() || cpu.is_empty() {
        return Err(format!("{} CPU moments and {} GPU moments", cpu.len(), gpu.len()).into());
    }
    let mean = cpu.iter().map(|m| {
        let [r, g, b] = m.c[0].0.map(f64::from);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }).sum::<f64>() / cpu.len() as f64;
    let (mut p95, mut max) = (0.0f64, 0.0f64);
    for k in 0..12 {
        let mut errors = Vec::with_capacity(cpu.len());
        for (a, b) in cpu.iter().zip(gpu) {
            let (a, b) = (a.c[k / 3][k % 3], b.c[k / 3][k % 3]);
            if !a.is_finite() || !b.is_finite() || !mean.is_finite() || mean < 0.0 {
                return Err("invalid moment or mean C0 luminance".into());
            }
            errors.push(if a == b { 0.0 } else { 100.0 * (f64::from(a) - f64::from(b)).abs() / mean });
        }
        errors.sort_unstable_by(f64::total_cmp);
        let last = errors.len() - 1;
        p95 = p95.max(errors[last - errors.len() / 20]);
        max = max.max(errors[last]);
    }
    Ok((p95, max))
}

fn same_fit(cpu: FitOutcome, gpu: FitOutcome) -> bool {
    let close = |a: f32, b: f32| a.is_finite() && b.is_finite() && (f64::from(a) - f64::from(b)).abs() <= 0.005 * f64::from(a).abs();
    match (cpu, gpu) {
        (FitOutcome::Fitted(a), FitOutcome::Fitted(b)) => a.capped == b.capped && close(a.b, b.b) && close(a.g, b.g) && close(a.pay, b.pay),
        (FitOutcome::Stock(a), FitOutcome::Stock(b)) => std::mem::discriminant(&a) == std::mem::discriminant(&b),
        _ => false,
    }
}

// Validation and diagnostic runs have their own time allowance.
fn config() -> EntryConfig {
    EntryConfig::new(Instant::now() + Duration::from_secs(120))
}

fn check(gpu: &Gpu, f: &Fixture, scene: &PreparedScene, seeds: &Seeds, poll: Poll, dense: bool) -> Result<bool> {
    let mut cfg = config();
    if dense {
        cfg.gather.spacing = 13.0;
        cfg.gather.threads = 4;
    }
    let budget = Budget::default();
    let batches = Arc::new(AtomicU32::new(0));
    let mut recorded = Recorded::new(gpu, poll)?;
    let count = batches.clone();
    recorded.gpu.on_readback_submitted(move |target, n| {
        if target == Target::Moments {
            count.store(n, Ordering::Relaxed);
        }
    });
    let mut visit = || enter_and_fit(scene, &f.light, seeds, &cfg, &mut recorded, &budget, &|| false);
    let (entry, gpu_fit) = match poll {
        Poll::Wait => visit()?,
        Poll::External => std::thread::scope(|s| -> Result<_> {
            let worker = s.spawn(visit);
            while !worker.is_finished() {
                gpu.device.poll(wgpu::PollType::Poll)?;
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(worker.join().map_err(|_| "entry worker panicked")??)
        })?,
    };
    let cpu = solve(scene, &f.light, seeds, &cfg.solve(), &|| false)?;
    let fit_cfg = FitConfig { emission: cpu.emission, offset: cpu.offset, threads: cfg.gather.threads, ..Default::default() };
    let cpu_fit = fit(scene, &f.light, &cpu, seeds, &fit_cfg, &|| false)?;
    let cpu_lit = reach(scene, &f.light, &seeds.points, &cfg.solve().gather, &|| false)?;
    let reference: BTreeSet<_> = cpu.points()?.iter().map(|p| p.place).collect();
    let support: BTreeSet<_> = entry.volume.points()?.iter().map(|p| p.place).collect();
    let same_places = entry.reached.reached == reference && cpu_lit.points.keys().eq(reference.iter());
    let same_support = support == reference;
    let layout = |v: &nvf_rtgi::SolvedVolume| (v.low, v.dimensions, v.atlas);
    let same_box = layout(&cpu) == layout(&entry.volume);
    let (p95, max) = if same_places {
        differences(&cpu_lit.points.values().map(|p| p.moments).collect::<Vec<_>>(), &recorded.lit)?
    } else {
        (f64::INFINITY, f64::INFINITY)
    };
    let fits = same_fit(cpu_fit, gpu_fit);
    let t = entry.timings;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let batches = batches.load(Ordering::Relaxed);
    // The 13-unit grid fits 15 x 13 x 19 interior points. At 512 rays these need at least eight batches.
    let exercised = !dense || (support.len() == 3705 && cfg.gather.rays == 512 && batches >= 8 && entry.reached.calls >= 3);
    let passed = exercised && same_places && same_support && same_box && entry.reached.coverage == cpu.coverage && fits && p95 <= 1.0 && max <= 5.0;
    println!("{} {} ({poll:?}, spacing {}): {} reach waves, {} classified, {} reached, {batches} moments batches, {} invalid moments rows, {} peak bytes", if passed { "PASS" } else { "FAIL" }, f.name, cfg.gather.spacing, entry.reached.calls, entry.reached.classified, support.len(), entry.invalid_moment_points, entry.peak_bytes);
    println!("  ms: prepare {:.2}, reach {:.2}, moments {:.2}, pack {:.2}, fit {:.2}", ms(t.prepare), ms(t.reach), ms(t.moments), ms(t.pack), ms(t.fit));
    println!("  reached {same_places}, support {same_support}, box {same_box}, moments p95 {p95:.4}% max {max:.4}%, fit {fits}");
    if !fits {
        println!("  CPU {cpu_fit:?}, GPU {gpu_fit:?}");
    }
    drop(entry);
    retire(gpu, &budget)?;
    if dense {
        check_budgets(gpu, f, scene, seeds, &cfg, &budget)?;
    }
    Ok(passed)
}

fn empty(budget: &Budget) -> Result<()> {
    if budget.usage().held != 0 || budget.stages().values().chain(budget.resources().values()).any(|s| s.held != 0) {
        return Err(format!("after retirement: {:?}, {:?}", budget.stages(), budget.resources()).into());
    }
    Ok(())
}

fn retire(gpu: &Gpu, budget: &Budget) -> Result<()> {
    gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(30)) })?;
    empty(budget)?;
    Ok(gpu.sound()?)
}

fn check_budgets(gpu: &Gpu, f: &Fixture, scene: &PreparedScene, seeds: &Seeds, cfg: &EntryConfig, measured: &Budget) -> Result<()> {
    // In this Wait visit each wave retires before the next one. The dense moments round is the peak.
    // Prepare reserves the structures (K) and the tables (T), then checks the scratch (S) beside them, before anything
    // is made (#3009 S6; it used to hold K and S before asking for T, so K + S refused the tables): K + T - 1 refuses
    // the tables, K + T + S - 1 the scratch.
    // When the moments wave asks for its near lists, K + T and the atlas (reserved in pack) are held, the reach waves
    // retired: K + T + atlas + near - 1 is the largest ceiling that refuses them (the near lists alone, as before,
    // refused them too, with K + T + atlas of slack). The wave's last reservations are its staging, then its
    // timestamps (2 x 16 bytes a pass, refused quietly: the wave goes untimed), so the measured peak is the staging's
    // moment plus the timestamps: peak - timestamps - 1 refuses the staging (peak - 1 only refused the timestamps,
    // since those came, 7f0baf388).
    let parts = measured.resources();
    let (k, t, s) = (parts["BLAS and TLAS"].peak, parts["tables"].peak, parts["build scratch"].peak);
    let peak = |what: &str| parts.get(what).map_or(0, |u| u.peak);
    let ceilings = [
        ("prepare", "tables", k + t - 1),
        ("prepare", "build scratch", k + t + s - 1),
        ("moments", "near lists", k + t + peak("atlas") + parts["near lists"].peak - 1),
        ("moments", "staging", measured.usage().peak - peak("entry timestamps") - 1),
    ];
    let mut waves = waves(gpu, Poll::Wait)?;
    for (stage, allocation, ceiling) in ceilings {
        let budget = Budget::new(ceiling);
        let cfg = EntryConfig { deadline: config().deadline, ..*cfg };
        let refusal = enter(scene, &f.light, seeds, &cfg, &mut waves, &budget, &|| false).err();
        retire(gpu, &budget)?;
        let why = refusal.ok_or_else(|| format!("expected {allocation} refusal at {ceiling} bytes"))?;
        if why.stage != stage || !matches!(why.reason, Cause::Budget { what, ceiling: c, .. } if what == allocation && c == ceiling) {
            return Err(format!("expected {stage} to refuse {allocation} at {ceiling} bytes, got {why}").into());
        }
        println!("PASS {stage} refused {allocation} at {ceiling} bytes, 0 held after polling");
    }
    // At K + T + S the preparation is admitted: the scratch does not fit beside the tables' upload (K + 2T + S), so
    // the build waits for the upload to be done (`settle` under Poll::Wait, this thread polling) and then reserves
    // it. What refuses after it (a wave past prepare, below the visit's peak) is no refusal of the preparation.
    let ceiling = k + t + s;
    let budget = Budget::new(ceiling);
    let cfg = EntryConfig { deadline: config().deadline, ..*cfg };
    let refusal = enter(scene, &f.light, seeds, &cfg, &mut waves, &budget, &|| false).err();
    retire(gpu, &budget)?;
    if let Some(why) = refusal.as_ref().filter(|why| why.stage == "prepare") {
        return Err(format!("expected prepare admitted at K + T + S = {ceiling} bytes, got {why}").into());
    }
    let after = refusal.map_or_else(|| "the visit admitted".to_string(), |why| format!("then {why}"));
    println!("PASS prepare admitted at K + T + S = {ceiling} bytes (the scratch after the upload), {after}, 0 held after polling");
    Ok(())
}

fn check_point_limit(gpu: &Gpu, f: &Fixture) -> Result<()> {
    // 41 x 41 x 39 interior points, 23 over the limit. No grid plane coincides with a wall.
    let parts = room(V3::ZERO, V3::new(102.5, 102.5, 97.5));
    let scene = prepare(f.scene(&parts), &SceneLimits::default(), 1, &|| false)?;
    let seeds = Seeds::at(vec![V3::ZERO]);
    let budget = Budget::default();
    let mut cfg = config();
    cfg.gather.spacing = 5.0;
    cfg.gather.rays = 8;
    let mut recorded = Recorded::new(gpu, Poll::Wait)?;
    let refusal = enter(&scene, &f.light, &seeds, &cfg, &mut recorded, &budget, &|| false).err();
    retire(gpu, &budget)?;
    let why = refusal.ok_or("over-limit room was admitted")?;
    if why.stage != "reach" || why.reason != Cause::Solver(Failed::Unavailable(Reason::TooManyPoints { limit: 65_536 }))
        || !(65_000..=65_536).contains(&recorded.classified) || !recorded.lit.is_empty() {
        return Err(format!("{why} after {} classifications and {} moments", recorded.classified, recorded.lit.len()).into());
    }
    println!("PASS 65,559-point room refused at the 65,536 limit after {} GPU classifications, 0 moments", recorded.classified);
    Ok(())
}

fn cancel_mid_wave(gpu: &Gpu, f: &Fixture, scene: &PreparedScene, seeds: &Seeds) -> Result<()> {
    let budget = Budget::default();
    let gate = Mutex::new(());
    let mut waves = waves(gpu, Poll::External)?.with_gate(|| gate.lock().unwrap());
    // No poller until the worker returns. Signal only after the copy and map request exist.
    let copied = Arc::new(AtomicBool::new(false));
    let flag = copied.clone();
    waves.on_readback_submitted(move |_, _| flag.store(true, Ordering::Release));
    let cancel = || copied.load(Ordering::Acquire);
    let refusal = enter(scene, &f.light, seeds, &config(), &mut waves, &budget, &cancel).err();
    let pending = budget.usage().held;
    retire(gpu, &budget)?;
    let why = refusal.ok_or("visit completed after cancellation")?;
    if why.stage != "readback" || why.reason != Cause::Solver(Failed::Cancelled) {
        return Err(format!("expected cancellation at readback, got {why}").into());
    }
    println!("PASS cancellation during wave readback: {pending} bytes awaiting retirement, 0 after polling");
    Ok(())
}

fn soak(gpu: &Gpu, f: &Fixture, scene: &PreparedScene, seeds: &Seeds, visits: usize) -> Result<()> {
    let budget = Budget::default();
    // Entry and the renderer can both call the driver while holding the read side.
    let gate = RwLock::new(());
    let mut waves = waves(gpu, Poll::External)?.with_gate(|| gate.read().unwrap());
    let scratch = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rtgi_soak_clear"), size: 4, usage: wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
    });
    let submits = std::thread::scope(|s| -> Result<usize> {
        let worker = s.spawn(|| -> std::result::Result<(), String> {
            for i in 1..=visits {
                let cfg = config();
                let entry = enter_and_fit(scene, &f.light, seeds, &cfg, &mut waves, &budget, &|| false).map_err(|e| format!("visit {i}: {e}"))?;
                drop(entry);
                while budget.usage().held != 0 && Instant::now() < cfg.deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                empty(&budget).map_err(|e| format!("visit {i}: {e}"))?;
                gpu.sound()?;
            }
            Ok(())
        });
        let mut submits = 0;
        while !worker.is_finished() {
            {
                let _guard = gate.read().unwrap();
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                encoder.clear_buffer(&scratch, 0, None);
                gpu.queue.submit([encoder.finish()]);
                gpu.device.poll(wgpu::PollType::Poll)?;
            }
            submits += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        worker.join().map_err(|_| "soak worker panicked")??;
        Ok(submits)
    })?;
    retire(gpu, &budget)?;
    if submits == 0 { return Err("no competing submission during soak".into()); }
    println!("PASS {visits} External visits, {submits} competing submits and polls, 0 held after each visit");
    Ok(())
}

pub fn run(gpu: &Gpu, soak_visits: Option<usize>) -> std::result::Result<bool, String> {
    let mut made = Vec::new();
    rooms(&mut made);
    let mut passed = true;
    for (i, fixture) in made.iter().enumerate() {
        let scene = prepare(fixture.scene(&fixture.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
        let seeds = Seeds::at(fixture.from.clone());
        let poll = if i == 0 { Poll::Wait } else { Poll::External };
        passed &= check(gpu, fixture, &scene, &seeds, poll, false).map_err(|e| e.to_string())?;
        if i == 0 {
            cancel_mid_wave(gpu, fixture, &scene, &seeds).map_err(|e| e.to_string())?;
            passed &= check(gpu, fixture, &scene, &seeds, poll, true).map_err(|e| e.to_string())?;
            check_point_limit(gpu, fixture).map_err(|e| e.to_string())?;
            if let Some(visits) = soak_visits {
                soak(gpu, fixture, &scene, &seeds, visits).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(passed)
}
