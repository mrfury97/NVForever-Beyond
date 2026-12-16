//! The physical source (#3009, [design]; nvf-rtgi `Source::Physical`, the kernel's `physical` word; docs/design/
//! rtgi-solver.md "The physical source"): scenes made here, each first held CPU against the closed form of that section,
//! worked out here in f64 from the formula as written (its constants written out, not taken from nvf-rtgi), then GPU
//! against CPU ray by ray and point by point as fixtures.rs holds the display light (`check`, the same tolerances):
//! - a lamp over a plane: albedo x decode(display) x 1.1 x (1 - u^2)^2 0.22 / (u + 0.09) x N.L, u = d^2 / range^2, out to
//!   the range and none past it, above 1 where it is (no clip);
//! - the same lamp with a sheet between it and the plane: no light, its shadow ray counted;
//! - a spot over the plane: the same times its cone, (saturate(cos x scale + offset))^2;
//! - a directional alone: albedo x display x N.L, unshadowed, under an ambient that adds nothing;
//! - the display fixtures' rooms in the physical light (lamps, spot, directional, unlit sides, cutouts, textures).

use crate::fixtures::{check, coloured, lit, rectangle, rooms, v, Fixture, Parts, Shows};
use crate::gpu::Gpu;
use nvf_rtgi::{bounces, prepare, Cone, Directional, Lamp, LightState, SceneLimits, Source, V3};

/// Of the closed form against the CPU: relative, and absolute below it.
const CLOSE: f64 = 1e-4;
const FLOOR: f64 = 1e-6;
const EMISSION: f32 = 0.25;
const ALBEDO: [f32; 3] = [0.5, 0.6, 0.7];

/// The sRGB decode of IEC 61966-2-1, HDR-preserving as the physical loop's `nvf_srgb_to_linear_hdr`: of the colour
/// over its largest channel (at least 1), times that again.
fn linear(display: V3) -> [f64; 3] {
    let decode = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let x = display.0.map(|c| f64::from(c).max(0.0));
    let m = x[0].max(x[1]).max(x[2]).max(1.0);
    x.map(|c| decode(c / m) * m)
}

/// A lamp's physical light at `p` facing `n`, per unit albedo, nothing in the way: the closed form.
fn lamp_at(l: &Lamp, p: V3, n: V3) -> [f64; 3] {
    let to: [f64; 3] = std::array::from_fn(|k| f64::from(l.position[k]) - f64::from(p[k]));
    let d2 = to.iter().map(|c| c * c).sum::<f64>();
    let u = d2 / (f64::from(l.range) * f64::from(l.range));
    if u >= 1.0 {
        return [0.0; 3];
    }
    let att = (1.0 - u * u).powi(2) * 0.22 / (u + 0.09);
    let d = d2.sqrt();
    let facing = ((0..3).map(|k| f64::from(n[k]) * to[k]).sum::<f64>() / d).max(0.0);
    let cone = l.cone.map_or(1.0, |c| {
        let [x, y, z, scale, offset] = c.numbers().map(f64::from);
        let cos = -(x * to[0] + y * to[1] + z * to[2]) / d;
        (cos * scale + offset).clamp(0.0, 1.0).powi(2)
    });
    linear(l.display).map(|c| c * 1.1 * att * facing * cone)
}

/// A plane at y = 0, its front up, of [`ALBEDO`].
fn plane() -> (nvf_rtgi::Mesh, nvf_rtgi::Material) {
    rectangle(V3::ZERO, v(0.0, 0.0, 200.0), v(200.0, 0.0, 0.0), coloured(ALBEDO[0], ALBEDO[1], ALBEDO[2]))
}

/// Straight down onto the plane from 30 above, over a grid of 9 x 9 places 25 apart.
fn above() -> Vec<V3> {
    (0..81).map(|i| v(-100.0 + 25.0 * (i % 9) as f32 + 0.37, 30.0, -100.0 + 25.0 * (i / 9) as f32 - 0.21)).collect()
}

fn physical(ambient: V3, directionals: Vec<Directional>, lamps: Vec<Lamp>) -> LightState {
    LightState { ambient, directionals, lamps, source: Source::Physical }
}

/// The CPU's rays against the closed form `want` of the place each meets (facing up): each met, its light within
/// [`CLOSE`]. Printed; whether all agree.
fn closed(f: &Fixture, want: &dyn Fn(V3) -> [f64; 3]) -> Result<bool, String> {
    let scene = prepare(f.scene(&f.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
    let rays: Vec<(V3, V3)> = f.from.iter().flat_map(|from| f.along.iter().map(|d| (*from, *d))).collect();
    let cpu = bounces(&scene, &f.light, &rays, EMISSION, 4, &|| false).map_err(|e| e.to_string())?;
    let (mut off, mut worst, mut most) = (Vec::new(), 0.0f64, 0.0f64);
    for (i, b) in cpu.iter().enumerate() {
        let Some(b) = b.filter(|b| !b.hidden) else {
            off.push((i, None));
            continue;
        };
        let w = want(b.p);
        let apart = (0..3).map(|k| (f64::from(b.light[k]) - w[k]).abs() / w[k].abs().max(FLOOR / CLOSE)).fold(0.0, f64::max);
        worst = worst.max(apart);
        most = most.max(w.iter().copied().fold(0.0, f64::max));
        if apart > CLOSE {
            off.push((i, Some((b.light, w))));
        }
    }
    let passed = off.is_empty();
    println!("{} {} against the closed form: {} rays, {} off, worst {worst:.2e} of the light (relative), brightest {most:.3}", if passed { "PASS" } else { "FAIL" }, f.name, cpu.len(), off.len());
    for (i, what) in off.iter().take(4) {
        println!("    ray {i} from {:?}: CPU, closed form {what:?}", rays[*i].0 .0);
    }
    Ok(passed)
}

/// Whether all that has to agree does.
pub fn run(gpu: &Gpu) -> Result<bool, String> {
    let down = vec![v(0.0, -1.0, 0.0)];
    let albedo = ALBEDO.map(f64::from);
    let times = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| a[k] * b[k]) };
    let lamp = Lamp { position: v(10.0, 60.0, -5.0), display: v(2.5, 0.9, 0.4), range: 150.0, cone: None };
    let spot = Lamp { cone: Some(Cone::new(v(0.3, -1.0, 0.1), 0.35, 0.7)), display: v(1.6, 1.2, 0.7), ..lamp };
    let sun = Directional { display: v(0.3, 0.25, 0.2), to_source: v(0.6, 0.8, 0.0) };
    let up = v(0.0, 1.0, 0.0);
    // A lamp: none past its range, more than 1 under it (no clip).
    let shows_lamp: Shows = |b| lit(b) && b.iter().flatten().any(|b| b.light == V3::ZERO) && b.iter().flatten().any(|b| b.light[0] > 1.0);
    let over = Fixture::new("physical: a lamp over a plane", vec![plane()], physical(v(0.2, 0.3, 0.4), Vec::new(), vec![lamp]), above(), down.clone(), shows_lamp);
    let mut passed = closed(&over, &|p| times(albedo, lamp_at(&lamp, p, up)))?;
    // A sheet 40 up under the lamp, across all the rays' shadow rays but none of the rays (from 30 up).
    let sheet = rectangle(v(10.0, 40.0, -5.0), v(400.0, 0.0, 0.0), v(0.0, 0.0, 400.0), coloured(0.9, 0.9, 0.9));
    let shadowed: Shows = |b| b.iter().filter(|b| b.is_some_and(|b| b.lamps > 0 && b.shadow_rays > 0)).count() > 20 && b.iter().all(|b| b.is_some_and(|b| b.light == V3::ZERO));
    let parts: Parts = vec![plane(), sheet];
    let shade = Fixture::new("physical: a lamp in shadow", parts, physical(v(0.2, 0.3, 0.4), Vec::new(), vec![lamp]), above(), down.clone(), shadowed);
    passed &= closed(&shade, &|_| [0.0; 3])?;
    let cone: Shows = |b| lit(b) && b.iter().flatten().any(|b| b.light == V3::ZERO && b.shadow_rays == 0 && b.lamps > 0);
    let spotlit = Fixture::new("physical: a spot over a plane", vec![plane()], physical(V3::ZERO, Vec::new(), vec![spot]), above(), down.clone(), cone);
    passed &= closed(&spotlit, &|p| times(albedo, lamp_at(&spot, p, up)))?;
    let sunlit = Fixture::new("physical: a directional alone", vec![plane()], physical(v(0.2, 0.3, 0.4), vec![sun], Vec::new()), above(), down, lit);
    let facing = 0.8f64;
    passed &= closed(&sunlit, &|_| times(albedo, sun.display.0.map(|c| f64::from(c) * facing)))?;
    let mut all = vec![over, shade, spotlit, sunlit];
    let mut display = Vec::new();
    rooms(&mut display);
    for mut f in display {
        f.name = format!("physical: {}", f.name);
        f.light.source = Source::Physical;
        all.push(f);
    }
    let mut failed = 0;
    for f in &all {
        let (ok, _) = check(gpu, f).map_err(|e| format!("{}: {e}", f.name))?;
        failed += usize::from(!ok);
    }
    println!("physical: {} of {} fixtures pass against the CPU, the closed form {}", all.len() - failed, all.len(), if passed { "agrees" } else { "DIFFERS" });
    Ok(passed && failed == 0)
}
