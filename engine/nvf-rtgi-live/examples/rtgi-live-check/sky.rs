//! The exterior window's sky moments (#3009, [design]; nvf-rtgi-live `Config::window`): scenes made here, a point
//! each on the window's grid (`Points::window`, spacing 64), solved by `solve_texture` in window mode into a texture
//! and read back, held against nvf-rtgi's `sky` (the CPU's rays) and against what the scene is for:
//! - an open plane 16 below: S0 = 1/2 exactly and S_up about 1/2 (exactly 1/2 in exact sums of 256 rays);
//! - under a large roof 16 above that plane: S0 and S_up about 0;
//! - beside a tall wall 16 off, on that plane: both about 1/4, so (S0 + S_up) / 1 about half of open ground's;
//! - below a plane's back 16 up: inside (m = 0), its four texels written as 0 and marked;
//! - in open air, a small quad far off: S0 about 1, S_up about 0, valid though it may meet nothing;
//! - inside a closed shell of one-sided walls facing out (a building's outside, no floor) on that plane: inside.
//!
//! Each point's hits and backs (`Target::Reach`) are the CPU's exactly; its S0 the CPU's to a half float's step, S_up
//! within 2e-3 (the sums' orders differ); slab 0's alpha exactly 1 where valid; no other texel changed. The same
//! points with the window off: the alphas of slabs 2 and 3 exactly 0 and every other value the same bits as in window
//! mode (a valid point), so the flag changes nothing but those two alphas (their light has no directional).
//!
//! The window's sun (the kernel's window mode bounces the directionals a shadow ray finds free; nvf-rtgi's
//! `window_gathered` is the reference), a point each as above, its probe solved (`Target::Moments`, window mode) and
//! held against the CPU's: hits, backs and lamps exactly, shadow rays within one, each moment within 5e-4. Under a sun
//! from the side of -x, high (to the source (-0.6, 0.8, 0)), an ambient of 0.2 and no lamp:
//! - an open plane: lit from below (Cy < 0), nothing across;
//! - the plane with a sunlit wall 16 off at +x: the wall's bounce comes from +x (Cx > 0.01), more than the plane's;
//! - the same under a large roof: every shadow ray stopped, no light at all, the rays counted;
//! - the same at night (no directional): no light and no shadow ray;
//! - the sunlit wall in the physical light: its bounce from +x too;
//! - the sunlit wall with the window off (a room's solve): no light, no shadow ray: the sun is bounced in the window
//!   alone.

use super::fixtures::{any, coloured, one_lamp, rectangle, v, Fixture, Parts};
use super::gpu::Gpu;
use super::texture::{atlas, half, halves, read_texture, slabs, TEXEL, UNWRITTEN};
use nvf_rtgi::{directions, prepare, sky, window_gathered, Directional, GatherConfig, LightState, Place, Probe, SceneLimits, Sky, Source, V3};
use nvf_rtgi_live::{inside_of, probes_of, read_back, reach_of, skipped_of, Config, Kernel, Live, PackedLight, Points, Tables, Target};
use std::sync::Arc;

type Result<T> = std::result::Result<T, String>;

const SPACING: f32 = 64.0;
const RAYS: usize = 256;
/// Half a side of the planes: the flattest ray, 1/256 off level, meets one 16 off within 4,096.
const BIG: f32 = 5e4;
/// The window's box and the fixtures' point in it: (64, 64, 0).
const LOW: Place = [0, 0, -1];
const DIMENSIONS: [u32; 3] = [3, 3, 3];
const PLACE: Place = [1, 1, 0];

/// What a fixture's point shows: valid, S0 and S_up within these bounds; or inside.
enum Want {
    Valid { s0: [f32; 2], s_up: [f32; 2] },
    Inside,
}

struct Case {
    name: &'static str,
    parts: Parts,
    want: Want,
}

fn ground(y: f32) -> (nvf_rtgi::Mesh, nvf_rtgi::Material) {
    // Its front up (z x x = y).
    rectangle(v(64.0, y, 0.0), v(0.0, 0.0, BIG), v(BIG, 0.0, 0.0), coloured(0.6, 0.5, 0.4))
}

/// A building's outer shell about the point: five one-sided rectangles of half side 48, fronts out (u x v along
/// the outward axis), the bottom open, standing on the plane at 16.
fn shell() -> Parts {
    let (c, h) = (v(64.0, 64.0, 0.0), 48.0);
    let e = |k: usize| V3(std::array::from_fn(|i| if i == k { h } else { 0.0 }));
    let paint = coloured(0.6, 0.6, 0.55);
    let mut out = Vec::new();
    for k in 0..3 {
        let (a, b) = (e((k + 1) % 3), e((k + 2) % 3));
        // e(k+1) x e(k+2) is along +e(k).
        out.push(rectangle(c + e(k), a, b, paint));
        if k != 1 {
            out.push(rectangle(c - e(k), b, a, paint));
        }
    }
    out
}

fn cases() -> Vec<Case> {
    // Its front down (x x z = -y).
    let roof = rectangle(v(64.0, 80.0, 0.0), v(BIG, 0.0, 0.0), v(0.0, 0.0, BIG), coloured(0.3, 0.3, 0.35));
    // Its front towards -x (z x y = -x), from the ground up.
    let wall = rectangle(v(80.0, 48.0 + 0.5 * BIG, 0.0), v(0.0, 0.0, BIG), v(0.0, 0.5 * BIG, 0.0), coloured(0.7, 0.4, 0.3));
    // A quad of side 2, 4,000 off, its front towards the point (y x x = -z).
    let speck = rectangle(v(64.0, 64.0, 4000.0), v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0), coloured(0.5, 0.5, 0.5));
    vec![
        Case { name: "an open plane", parts: vec![ground(48.0)], want: Want::Valid { s0: [0.5, 0.5], s_up: [0.49, 0.51] } },
        Case { name: "under a large roof", parts: vec![ground(48.0), roof], want: Want::Valid { s0: [0.0, 0.02], s_up: [-0.02, 0.02] } },
        Case { name: "beside a tall wall", parts: vec![ground(48.0), wall], want: Want::Valid { s0: [0.22, 0.28], s_up: [0.22, 0.28] } },
        Case { name: "below the ground plane", parts: vec![ground(80.0)], want: Want::Inside },
        Case { name: "in open air", parts: vec![speck], want: Want::Valid { s0: [0.99, 1.0], s_up: [-0.02, 0.02] } },
        Case { name: "inside a closed shell", parts: [vec![ground(16.0)], shell()].concat(), want: Want::Inside },
    ]
}

fn within(x: f32, [low, high]: [f32; 2]) -> bool {
    (low..=high).contains(&x)
}

/// One solve of the point into a texture of the window's atlas, every texel -1 before: what was written, and the
/// point's word.
pub(super) fn solve(gpu: &Gpu, kernel: &Arc<Kernel>, room: &Arc<nvf_rtgi_live::Room>, points: &Points, light: &PackedLight, config: &Config) -> Result<(Vec<u8>, Vec<u8>)> {
    let (_, size) = points.layout();
    let texels = size.iter().map(|s| *s as usize).product::<usize>();
    let before: Vec<u8> = std::iter::repeat_n(UNWRITTEN.to_le_bytes(), 4 * texels).flatten().collect();
    let texture = atlas(gpu, size, &before)?;
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let live = Live::texture(&gpu.device, kernel.clone(), room.clone(), points, light, config, &view)?;
    gpu.submit(&live)?;
    let words = read_back(&gpu.device, &gpu.queue, live.out())?;
    let got = read_texture(gpu, &texture)?;
    gpu.sound()?;
    Ok((got, words))
}

fn check(gpu: &Gpu, kernel: &Arc<Kernel>, case: &Case) -> Result<bool> {
    let at = V3(PLACE.map(|c| c as f32 * SPACING));
    let light = one_lamp(at + v(10.0, 10.0, 5.0));
    let fixture = Fixture::new(case.name, case.parts.clone(), light.clone(), vec![at], directions(RAYS), any);
    let scene = prepare(fixture.scene(&fixture.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
    let tables = Tables::new(&scene, &fixture.along)?;
    let points = Points::window(SPACING, LOW, DIMENSIONS, &[PLACE], &scene, &tables, &|| false)?;
    if points.positions() != [at] {
        return Err(format!("{}: the window's point at {:?}", case.name, points.positions()));
    }
    let cpu: Sky = sky(&scene, at, &fixture.along);
    let room = gpu.room(&tables)?;
    let window = Config { emission: 0.25, window: true, ..Config::default() };
    let reach = reach_of(&gpu.run(Target::Reach, &room, &points, &light, &window)?);
    let counted = reach.first().copied() == Some([cpu.hits, cpu.backs]);
    let packed = PackedLight::of(&light)?;
    let (on, words) = solve(gpu, kernel, &room, &points, &packed, &window)?;
    let off = Config { window: false, ..window };
    let (off, off_words) = solve(gpu, kernel, &room, &points, &packed, &off)?;
    let (step, size) = points.layout();
    let texel: [u32; 3] = std::array::from_fn(|k| PLACE[k].abs_diff(LOW[k]) + 1);
    let at4 = slabs(texel, step, size);
    // No texel but the point's four changed, in either mode.
    let unwritten = UNWRITTEN.to_le_bytes().repeat(4);
    let stray = |bytes: &[u8]| (0..bytes.len() / TEXEL).filter(|i| !at4.contains(i) && bytes[i * TEXEL..(i + 1) * TEXEL] != unwritten[..]).count();
    let strays = stray(&on) + stray(&off);
    let (s0, s_up) = (half(halves(&on, at4[2])[3]), half(halves(&on, at4[3])[3]));
    let shown = format!("hits {} (CPU {}), backs {} (CPU {}), S0 {s0:.4} (CPU {:.4}), S_up {s_up:.4} (CPU {:.4}), {strays} stray texels", reach.first().map_or(0, |r| r[0]), cpu.hits, reach.first().map_or(0, |r| r[1]), cpu.backs, cpu.s0, cpu.s_up);
    let passed = match case.want {
        Want::Inside => {
            let zeros = at4.iter().all(|i| on[i * TEXEL..(i + 1) * TEXEL] == [0; TEXEL]);
            let marked = inside_of(&words) == [0] && skipped_of(&words) == [0];
            counted && cpu.inside() && zeros && marked && strays == 0
        }
        Want::Valid { s0: s0_range, s_up: up_range } => {
            let written = halves(&on, at4[0])[3] == 0x3C00 && inside_of(&words).is_empty() && skipped_of(&words).is_empty();
            let agrees = (s0 - cpu.s0).abs() <= cpu.s0.abs() / 1024.0 + 1e-6 && (s_up - cpu.s_up).abs() <= 2e-3;
            let shows = within(cpu.s0, s0_range) && within(cpu.s_up, up_range) && within(s0, s0_range) && within(s_up, up_range) && !cpu.inside();
            // Off: the two alphas 0, all else the same bits.
            let same = (0..4).all(|s| {
                let (a, b) = (halves(&on, at4[s]), halves(&off, at4[s]));
                (0..4).all(|k| if s >= 2 && k == 3 { b[k] == 0 } else { a[k] == b[k] })
            });
            let off_written = skipped_of(&off_words).is_empty();
            counted && written && agrees && shows && same && off_written && strays == 0
        }
    };
    println!("{} sky, {}: {shown}", if passed { "PASS" } else { "FAIL" }, case.name);
    Ok(passed)
}

// ---------------------------------------------------------------------------------------
// The window's sun.

/// Of a moment, GPU against CPU.
const SUN_TOLERANCE: f32 = 5e-4;

/// What a sun fixture's point shows, of the CPU's probe (and the first case's, the open plane's, for the wall's).
type SunShows = fn(&Probe, &Probe) -> bool;

struct SunCase {
    name: &'static str,
    parts: Parts,
    light: LightState,
    window: bool,
    shows: SunShows,
}

fn sun_light(directionals: bool, source: Source) -> LightState {
    let sun = Directional { display: v(0.6, 0.55, 0.45), to_source: v(-0.6, 0.8, 0.0) };
    LightState { ambient: V3([0.2; 3]), directionals: if directionals { vec![sun] } else { Vec::new() }, lamps: Vec::new(), source }
}

/// No light at all, something met.
fn dark(p: &Probe) -> bool {
    p.moments == nvf_rtgi::Moments::default() && p.hits > 0
}

fn sun_cases() -> Vec<SunCase> {
    // As the sky's: its front down; its front towards -x, from the ground up.
    let roof = rectangle(v(64.0, 80.0, 0.0), v(BIG, 0.0, 0.0), v(0.0, 0.0, BIG), coloured(0.3, 0.3, 0.35));
    let wall = rectangle(v(80.0, 48.0 + 0.5 * BIG, 0.0), v(0.0, 0.0, BIG), v(0.0, 0.5 * BIG, 0.0), coloured(0.7, 0.6, 0.5));
    let (day, physical, night) = (sun_light(true, Source::Display), sun_light(true, Source::Physical), sun_light(false, Source::Display));
    vec![
        SunCase { name: "an open plane in the sun", parts: vec![ground(48.0)], light: day.clone(), window: true, shows: |p, _| p.moments.c[0][0] > 0.05 && p.moments.c[2][0] < -0.05 && p.moments.c[1][0].abs() < 0.01 && p.shadow_rays == p.hits },
        SunCase { name: "beside a sunlit wall", parts: vec![ground(48.0), wall.clone()], light: day.clone(), window: true, shows: |p, open| p.moments.c[1][0] > 0.01 && p.moments.c[0][0] > open.moments.c[0][0] && p.shadow_rays > 0 },
        SunCase { name: "beside the wall under a large roof", parts: vec![ground(48.0), wall.clone(), roof], light: day.clone(), window: true, shows: |p, _| dark(p) && p.shadow_rays > 0 },
        SunCase { name: "beside the wall at night", parts: vec![ground(48.0), wall.clone()], light: night, window: true, shows: |p, _| dark(p) && p.shadow_rays == 0 },
        SunCase { name: "beside a sunlit wall, the physical source", parts: vec![ground(48.0), wall.clone()], light: physical, window: true, shows: |p, _| p.moments.c[1][0] > 0.01 && p.shadow_rays > 0 },
        SunCase { name: "beside a sunlit wall, a room's solve", parts: vec![ground(48.0), wall], light: day, window: false, shows: |p, _| dark(p) && p.shadow_rays == 0 },
    ]
}

/// One sun fixture: the GPU's probe against the CPU's, and what the CPU's shows. The CPU's probe comes back.
fn sun_check(gpu: &Gpu, case: &SunCase, open: Option<&Probe>) -> Result<(bool, Probe)> {
    let at = V3(PLACE.map(|c| c as f32 * SPACING));
    let fixture = Fixture::new(case.name, case.parts.clone(), case.light.clone(), vec![at], directions(RAYS), any);
    let scene = prepare(fixture.scene(&fixture.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
    let tables = Tables::new(&scene, &fixture.along)?;
    let points = Points::window(SPACING, LOW, DIMENSIONS, &[PLACE], &scene, &tables, &|| false)?;
    let config = GatherConfig { rays: RAYS, emission: 0.25, threads: 1, ..GatherConfig::default() };
    let gathered = |light: &LightState| window_gathered(&scene, light, &[at], &fixture.along, &config, &|| false).map_err(|e| e.to_string());
    let cpu = if case.window {
        gathered(&case.light)?[0]
    } else {
        // A room's: nvf-rtgi's own probe's light; its counts, with no directional to trace, the window's.
        let m = nvf_rtgi::gathered(&scene, &case.light, &[at], &fixture.along, &config, &|| false).map_err(|e| e.to_string())?[0];
        Probe { moments: m, ..gathered(&LightState { directionals: Vec::new(), ..case.light.clone() })?[0] }
    };
    let room = gpu.room(&tables)?;
    let solve = Config { emission: 0.25, window: case.window, ..Config::default() };
    let got = probes_of(&gpu.run(Target::Moments, &room, &points, &case.light, &solve)?);
    let g = got.first().copied().ok_or("no probe written")?;
    let apart = (0..4).flat_map(|j| (0..3).map(move |k| (j, k))).map(|(j, k)| (g.moments.c[j][k] - cpu.moments.c[j][k]).abs()).fold(0.0, f32::max);
    let counts = g.hits == cpu.hits && g.backs == cpu.backs && g.lamps == cpu.lamps && g.shadow_rays.abs_diff(cpu.shadow_rays) <= 1;
    let shows = (case.shows)(&cpu, open.unwrap_or(&cpu));
    let passed = counts && apart <= SUN_TOLERANCE && shows;
    println!(
        "{} sky, {}: hits {} (CPU {}), backs {} (CPU {}), shadow rays {} (CPU {}), C0 {:.4?} (CPU {:.4?}), Cx {:.4?} (CPU {:.4?}), Cy {:.4?} (CPU), largest difference {apart:.2e}{}",
        if passed { "PASS" } else { "FAIL" },
        case.name,
        g.hits,
        cpu.hits,
        g.backs,
        cpu.backs,
        g.shadow_rays,
        cpu.shadow_rays,
        g.moments.c[0].0,
        cpu.moments.c[0].0,
        g.moments.c[1].0,
        cpu.moments.c[1].0,
        cpu.moments.c[2].0,
        if shows { "" } else { "; the CPU's does not show what the fixture is for" }
    );
    Ok((passed, cpu))
}

pub fn run(gpu: &Gpu) -> Result<bool> {
    gpu.writes.clone().map_err(|why| format!("live updates: {why}"))?;
    let kernel = Arc::new(Kernel::new(&gpu.device, Target::Texture)?);
    let mut passed = true;
    for case in cases() {
        passed &= check(gpu, &kernel, &case).map_err(|e| format!("{}: {e}", case.name))?;
    }
    // The first sun case is the open plane, which the wall's is held against.
    let mut open = None;
    for case in sun_cases() {
        let (ok, cpu) = sun_check(gpu, &case, open.as_ref()).map_err(|e| format!("{}: {e}", case.name))?;
        open.get_or_insert(cpu);
        passed &= ok;
    }
    passed &= super::sampled_emission::run(gpu, &kernel)?;
    println!("sky: {}", if passed { "all pass" } else { "FAILS" });
    Ok(passed)
}
