//! Synthetic sampled emitters with one ordinary hit above the probe and a directional behind it.

use super::fixtures::{any, rectangle, v, Fixture, Parts};
use super::gpu::Gpu;
use super::texture::{half, halves, slabs, TEXEL};
use nvf_rtgi::{gathered, prepare, window_gathered, Directional, EmissionSample, GatherConfig, LightState, Material, Moments, PreparedScene, Probe, SceneLimits, Source, V3};
use nvf_rtgi_live::{probes_of, Config, Kernel, PackedLight, Points, Room, Tables, Target};
use std::f32::consts::PI;
use std::sync::Arc;

const AT: V3 = V3([0.25, 0.5, 2.0]);
const DIRECTIONS: [V3; 4] = [V3([0.0, 0.0, 1.0]), V3([0.0, 0.0, -1.0]), V3([1.0, 0.0, 0.0]), V3([-1.0, 0.0, 0.0])];
const RADIANCE: V3 = V3([0.8, 0.3, 0.1]);
const GAIN: f32 = 0.25;
const TOLERANCE: f32 = 5e-5;

fn sample(x: f32, z_normal: f32, two_sided: bool) -> EmissionSample {
    EmissionSample { position: AT + v(x, 0.0, 2.0), normal: v(0.0, 0.0, z_normal), area: 4.0, radiance: RADIANCE, two_sided }
}

fn light(source: Source) -> LightState {
    let green = Directional { display: v(0.0, 0.45, 0.0), to_source: v(0.0, 0.0, -1.0) };
    LightState { directionals: vec![green], source, ..LightState::default() }
}

fn parts(blocker: Option<[f32; 2]>) -> Parts {
    // The front faces down. The +Z primary and the -Z directional ray both pass through the
    // centered emitter without hitting anything there.
    let ceiling = rectangle(v(0.0, 0.0, 8.0), v(16.0, 0.0, 0.0), v(0.0, -16.0, 0.0), Material::default());
    let mut parts = vec![ceiling];
    if let Some([x, z]) = blocker {
        // The quad crosses only the oblique probe-to-emitter ray, and is small enough to leave
        // all the fixture's primary rays and its original directional ray alone.
        parts.push(rectangle(AT + v(x, 0.0, z), v(0.35, 0.0, 0.0), v(0.0, -0.35, 0.0), Material::default()));
    }
    parts
}

struct Case {
    name: &'static str,
    sample: EmissionSample,
    blocker: Option<[f32; 2]>,
    added: Moments,
}

fn cases() -> [Case; 5] {
    let at_front = RADIANCE * (GAIN / (4.0 * PI));
    let oblique = RADIANCE * (GAIN * std::f32::consts::FRAC_1_SQRT_2 / (8.0 * PI));
    let along_z = Moments { c: [at_front, V3::ZERO, V3::ZERO, at_front * 2.0] };
    let across = oblique * std::f32::consts::SQRT_2;
    [
        Case { name: "front-facing emitter and unchanged directional", sample: sample(0.0, -1.0, false), blocker: None, added: along_z },
        Case { name: "one-sided back emits nothing", sample: sample(0.0, 1.0, false), blocker: None, added: Moments::default() },
        Case { name: "two-sided back emits", sample: sample(0.0, 1.0, true), blocker: None, added: along_z },
        Case { name: "opaque blocker stops the emitter segment", sample: sample(2.0, -1.0, false), blocker: Some([1.0, 1.0]), added: Moments::default() },
        Case { name: "a blocker beyond the emitter does not stop the segment", sample: sample(2.0, -1.0, false), blocker: Some([3.0, 3.0]), added: Moments { c: [oblique, across, V3::ZERO, across] } },
    ]
}

fn cpu(scene: &PreparedScene, light: &LightState, window: bool, gain: f32) -> Result<Moments, String> {
    let config = GatherConfig { rays: DIRECTIONS.len(), emission_gain: gain, ..GatherConfig::default() };
    if window {
        window_gathered(scene, light, &[AT], &DIRECTIONS, &config, &|| false).map(|p| p[0].moments).map_err(|e| e.to_string())
    } else {
        gathered(scene, light, &[AT], &DIRECTIONS, &config, &|| false).map(|p| p[0]).map_err(|e| e.to_string())
    }
}

fn room(gpu: &Gpu, scene: &PreparedScene) -> Result<Arc<Room>, String> {
    gpu.room(&Tables::new(scene, &DIRECTIONS)?)
}

fn probe(bytes: &[u8]) -> Result<Probe, String> {
    let probes = probes_of(bytes);
    let [probe] = probes.as_slice() else { return Err(format!("expected one probe, got {}", probes.len())) };
    Ok(*probe)
}

fn agrees(actual: Moments, baseline: Moments, added: Moments) -> bool {
    actual.c.iter().zip(baseline.c).zip(added.c).all(|((&a, base), gain)| {
        let error = a - (base + gain);
        error.finite() && error.max_abs() <= TOLERANCE
    })
}

/// Spacing of the half format at this finite value. Use the larger (away from zero) step when
/// the value is at an exponent boundary, except at the largest finite half.
fn half_step(bits: u16) -> f32 {
    let magnitude = bits & 0x7fff;
    let neighbor = if magnitude == 0x7bff { magnitude - 1 } else { magnitude + 1 };
    (half(neighbor) - half(magnitude)).abs()
}

fn check_texture(gpu: &Gpu, kernel: &Arc<Kernel>, rooms: [&Arc<Room>; 2], points: &Points, added: Moments) -> Result<bool, String> {
    let light = PackedLight::of(&light(Source::Display))?;
    let config = Config { window: true, emission_gain: GAIN, ..Config::default() };
    let zero = Config { emission_gain: 0.0, ..config };
    let (before, before_status) = super::sky::solve(gpu, kernel, rooms[0], points, &light, &config)?;
    let (after, status) = super::sky::solve(gpu, kernel, rooms[1], points, &light, &config)?;
    let (gain_off, off_status) = super::sky::solve(gpu, kernel, rooms[1], points, &light, &zero)?;
    let (step, atlas) = points.layout();
    let texels = slabs([2; 3], step, atlas);
    let wrote = before_status == [0; 4] && before_status == status && before_status == off_status;
    let sky = [0, 2, 3].into_iter().all(|i| halves(&before, texels[i])[3] == halves(&after, texels[i])[3]);
    let (before_texels, before_tail) = before.as_chunks::<TEXEL>();
    let (after_texels, after_tail) = after.as_chunks::<TEXEL>();
    let ordinary = before_tail.is_empty() && after_tail.is_empty() && before_texels.len() == after_texels.len()
        && before_texels.iter().zip(after_texels).enumerate().all(|(i, (a, b))| texels.contains(&i) || a == b);
    let mut response = true;
    for (slab, (i, term)) in texels.into_iter().zip(added.c).enumerate() {
        let (a, b) = (halves(&before, i), halves(&after, i));
        for k in 0..3 {
            let (old, new) = (half(a[k]), half(b[k]));
            // The texture quantizes the two absolute values independently before subtraction.
            // Allow a format step at each endpoint and a few f32 roundings of the expected sum.
            let rounding = half_step(a[k]) + half_step(b[k]);
            let arithmetic = 8.0 * f32::EPSILON * old.abs().max(new.abs()).max(1.0);
            let allowed = rounding + arithmetic;
            let observed = new - old;
            let matches = if term[k] == 0.0 {
                a[k] == b[k]
            } else {
                observed.is_finite() && (observed - term[k]).abs() <= allowed
            };
            if !matches {
                println!("    atlas slab {slab} channel {k}: {old} to {new}, delta {observed} (expected {}, allowance {allowed})", term[k]);
            }
            response &= matches;
        }
    }
    let gain_off = gain_off == before;
    let passed = wrote && sky && ordinary && response && gain_off;
    if !passed {
        println!("    atlas validity {wrote}, sky and coverage {sky}, other texels {ordinary}, emission response {response}, gain off {gain_off}");
    }
    Ok(passed)
}

fn run_case(gpu: &Gpu, kernel: &Arc<Kernel>, case: Case, clear: bool) -> Result<bool, String> {
    let fixture = Fixture::new(case.name, parts(case.blocker), light(Source::Display), vec![AT], DIRECTIONS.to_vec(), any);
    let mut scene = prepare(fixture.scene(&fixture.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
    let points = Points::bare(vec![AT]);
    let tables = Tables::new(&scene, &DIRECTIONS)?;
    let before = gpu.room(&tables)?;
    let window_points = Points::window(0.25, [0, 1, 7], [3; 3], &[[1, 2, 8]], &scene, &tables, &|| false)?;
    let mut baseline = Vec::new();
    for (source, window) in [(Source::Display, true), (Source::Display, false), (Source::Physical, true), (Source::Physical, false)] {
        let light = light(source);
        let config = Config { emission_gain: GAIN, window, ..Config::default() };
        let words = gpu.run(Target::Moments, &before, &points, &light, &config)?;
        let reference = cpu(&scene, &light, window, GAIN)?;
        baseline.push((source, config, light, words, reference));
    }
    scene.set_emission_samples(vec![case.sample])?;
    let after = room(gpu, &scene)?;
    let texture_ok = check_texture(gpu, kernel, [&before, &after], &window_points, case.added)?;
    println!("{} sampled emission, {}, exterior texture and unchanged sky", if texture_ok { "PASS" } else { "FAIL" }, case.name);
    let mut passed = texture_ok;
    for (source, config, light, baseline, reference) in &baseline {
        let before_p = probe(baseline)?;
        let gpu_words = gpu.run(Target::Moments, &after, &points, light, config)?;
        let after_p = probe(&gpu_words)?;
        let after_cpu = cpu(&scene, light, config.window, GAIN)?;
        let counts = |p: Probe| (p.hits, p.backs, p.lamps, p.shadow_rays);
        let same_counts = counts(before_p) == counts(after_p) && before_p.hits == 1 && before_p.backs == 0;
        let same_reach = gpu.run(Target::Reach, &before, &points, light, config)? == gpu.run(Target::Reach, &after, &points, light, config)?;
        let no_sun_shadow = !config.window || before_p.moments.c[0][1] > 0.01;
        let zero = Config { emission_gain: 0.0, ..*config };
        let gain_off = gpu.run(Target::Moments, &after, &points, light, &zero)? == *baseline && cpu(&scene, light, config.window, 0.0)? == *reference;
        let zero_contribution = case.added != Moments::default() || (after_p.moments == before_p.moments && after_cpu == *reference);
        let ok = same_counts && same_reach && no_sun_shadow && gain_off && zero_contribution
            && agrees(before_p.moments, *reference, Moments::default())
            && agrees(after_p.moments, before_p.moments, case.added)
            && agrees(after_cpu, *reference, case.added)
            && agrees(after_p.moments, after_cpu, Moments::default());
        println!("{} sampled emission, {}, {source:?}, window {}", if ok { "PASS" } else { "FAIL" }, case.name, config.window);
        if !ok {
            println!("    GPU before {:?}, after {:?}; CPU before {reference:?}, after {after_cpu:?}; additional {:?}", before_p.moments, after_p.moments, case.added);
            println!("    hits {same_counts}, reach {same_reach}, sun {no_sun_shadow}, gain off {gain_off}, no leak {zero_contribution}");
        }
        passed &= ok;
    }
    if clear {
        scene.set_emission_samples(Vec::new())?;
        let cleared = room(gpu, &scene)?;
        let mut exact = true;
        for (_, config, light, baseline, reference) in baseline {
            exact &= gpu.run(Target::Moments, &cleared, &points, &light, &config)? == baseline && cpu(&scene, &light, config.window, GAIN)? == reference;
        }
        println!("{} sampled emission, cleared sources match the empty scene bit for bit", if exact { "PASS" } else { "FAIL" });
        passed &= exact;
    }
    Ok(passed)
}

/// Four primary rays and a full 64-lane emitter table. Blue belongs to lane 63 alone.
fn full_table(gpu: &Gpu) -> Result<bool, String> {
    let light = light(Source::Display);
    let fixture = Fixture::new("64 emission samples", parts(None), light.clone(), vec![AT], DIRECTIONS.to_vec(), any);
    let mut scene = prepare(fixture.scene(&fixture.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
    let points = Points::bare(vec![AT]);
    let config = Config { window: true, emission_gain: GAIN, ..Config::default() };
    let before = probe(&gpu.run(Target::Moments, &room(gpu, &scene)?, &points, &light, &config)?)?;
    let cpu_before = cpu(&scene, &light, true, GAIN)?;
    let samples = (0..64).map(|i| {
        let radiance = match i {
            0..21 => v(1.0, 0.0, 0.0),
            21..63 => v(0.0, 1.0, 0.0),
            _ => v(0.0, 0.0, 1.0),
        };
        EmissionSample { radiance, area: 4.0 / 64.0, ..sample(0.0, -1.0, false) }
    }).collect();
    scene.set_emission_samples(samples)?;
    let after = probe(&gpu.run(Target::Moments, &room(gpu, &scene)?, &points, &light, &config)?)?;
    let cpu_after = cpu(&scene, &light, true, GAIN)?;
    // Each piece has area 4/64, distance 2, and unit cosine. Losing even the single
    // blue lane changes C0 by 0.000311, over six times the comparison tolerance.
    let c0 = v(21.0, 42.0, 1.0) * (GAIN / (256.0 * PI));
    let added = Moments { c: [c0, V3::ZERO, V3::ZERO, c0 * 2.0] };
    let counts = |p: Probe| (p.hits, p.backs, p.lamps, p.shadow_rays);
    let passed = before.hits == 1 && before.backs == 0 && counts(before) == counts(after)
        && agrees(after.moments, before.moments, added) && agrees(cpu_after, cpu_before, added)
        && agrees(after.moments, cpu_after, Moments::default());
    println!("{} 64 sampled emitters, four primary rays: C0 delta {:?}, expected {c0:?}; ordinary hits {} to {}",
        if passed { "PASS" } else { "FAIL" }, after.moments.c[0] - before.moments.c[0], before.hits, after.hits);
    Ok(passed)
}

pub fn run(gpu: &Gpu, kernel: &Arc<Kernel>) -> Result<bool, String> {
    let mut passed = true;
    for (i, case) in cases().into_iter().enumerate() {
        passed &= run_case(gpu, kernel, case, i == 0)?;
    }
    Ok(passed & full_table(gpu)?)
}
