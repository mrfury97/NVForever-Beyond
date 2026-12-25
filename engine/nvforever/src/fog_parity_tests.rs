//! #6469, slice D1: one fog curve on the CPU with no change to any result. Each body that now
//! goes through fog.rs's steps is compared, bit for bit (`to_bits`), with a test-only copy of
//! itself as it was on main 16a0b0159b, over a grid that holds the edge cases (NaN and ±inf for
//! every input, powers at and below 0, negative and signed-zero strengths). The grid is also
//! checked to reach each reader's own guard, so that a test passing here means the guards were
//! kept, not that the grid missed them. The weather's fog decode (`weather_curve`) is compared
//! with the text its four readers had, on skies with no fog, a plain weather, fades, `--fog`, a
//! script's fog and a code mod's.

use super::*;
use crate::medium_air::AirFog;
use fnv_world::sky::Weather;

/// The bodies as they were before the one curve (main 16a0b0159b), copied unchanged.
mod before {
    use super::*;

    /// fog.rs `share`.
    pub fn share(near: f32, far: f32, power: f32, distance: f32) -> f32 {
        let t = ((distance - near) / (far - near).max(1.0)).clamp(0.0, 1.0);
        let power = if power > 0.0 { power } else { 1.0 };
        if t > 0.0 { t.powf(power) } else { 0.0 }
    }

    /// medium_air.rs `fog_share`.
    pub fn medium_air_fog_share(distance: f32, fog: AirFog) -> f32 {
        let x = ((distance - fog.near) / (fog.far - fog.near).max(1.0)).clamp(0.0, 1.0);
        let share = if x > 0.0 { x.powf(fog.power) * fog.strength } else { 0.0 };
        if share.is_finite() { share } else { 0.0 }
    }

    /// heat_haze.rs `fog_share`.
    pub fn heat_haze_fog_share(fog: Option<(f32, f32, f32)>, d: f32) -> f32 {
        let Some((near, far, power)) = fog else { return 0.0 };
        let p = if power.is_finite() && power > 0.0 { power } else { 1.0 };
        let t = ((d - near) / (far - near).max(1.0)).clamp(0.0, 1.0);
        if t.is_nan() {
            return 1.0;
        }
        if t <= 0.0 { 0.0 } else { t.powf(p) }
    }

    /// night_sky.rs `unit`.
    fn unit(x: f32) -> f32 {
        if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// night_sky.rs `haze_share`, over the old [`share`].
    pub fn night_sky_haze_share(range: Option<(f32, f32, f32)>, power: f32) -> f32 {
        let Some((near, far, strength)) = range else { return 0.0 };
        if !(near.is_finite() && far.is_finite() && strength.is_finite()) {
            return 0.0;
        }
        let near = near.max(0.0);
        let far = far.max(near + 1.0);
        let power = if power.is_finite() { power } else { 1.0 };
        unit(share(near, far, power, crate::night_sky::HAZE_REF_DISTANCE) * strength.clamp(0.0, 1.0))
    }

    /// medium_air_grid.rs `camera_air_fog`.
    pub fn camera_air_fog(fog: Option<&DistanceFog>) -> (AirFog, Vec3, bool) {
        let none = AirFog { near: 0.0, far: 0.0, power: 1.0, strength: 0.0 };
        let Some(fog) = fog else { return (none, Vec3::ZERO, false) };
        let colour = fog.color.to_linear();
        let rgb = Vec3::new(colour.red, colour.green, colour.blue);
        let strength = colour.alpha;
        match fog.falloff {
            FogFalloff::Atmospheric { extinction, inscattering } => (AirFog { near: extinction.x, far: extinction.y, power: extinction.z, strength }, rgb, inscattering.x > 0.5),
            FogFalloff::Linear { start, end } => (AirFog { near: start, far: end, power: 1.0, strength }, rgb, false),
            _ => (none, rgb, false),
        }
    }
}

/// A grid point: near, far, power, distance.
type Point = (f32, f32, f32, f32);
/// A body read at a grid point.
type Body<'a> = &'a dyn Fn(&Point) -> f32;

const NAN: f32 = f32::NAN;
const INF: f32 = f32::INFINITY;

/// The plan's grid with the review's additions (NaN and ±inf for near, far and the distance;
/// signed zeros), distances half a unit past a near of 0 and of 340 (inside a span the floor of
/// 1 holds: far at near ± 1, 0 or NaN), and a finite strength above 1.
const NEARS: [f32; 8] = [-1e3, -0.0, 0.0, 340.0, 5e3, NAN, INF, -INF];
const POWERS: [f32; 10] = [-1.0, -0.0, 0.0, 0.01, 0.37, 1.0, 2.2, NAN, INF, -INF];
const DISTANCES: [f32; 11] = [0.0, -0.0, 0.5, 340.5, 1e3, 2.1e4, 5e4, 1e6, NAN, INF, -INF];
const STRENGTHS: [f32; 9] = [-1.0, -0.0, 0.0, 0.5, 1.0, 1.5, INF, -INF, NAN];

fn fars(near: f32) -> [f32; 8] {
    [0.0, near - 1.0, near + 1.0, 2.1e4, 1.9e5, NAN, INF, -INF]
}

/// Every (near, far, power, distance) of the grid.
fn grid() -> Vec<Point> {
    let mut out = Vec::new();
    for near in NEARS {
        for far in fars(near) {
            for power in POWERS {
                for d in DISTANCES {
                    out.push((near, far, power, d));
                }
            }
        }
    }
    out
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

fn same_curve(a: FogCurve, b: FogCurve) -> bool {
    same(a.near, b.near) && same(a.far, b.far) && same(a.power, b.power) && same(a.strength, b.strength)
}

#[test]
fn share_gives_the_same_bits_as_before() {
    let g = grid();
    assert_eq!(g.len(), 8 * 8 * 10 * 11);
    for &(near, far, power, d) in &g {
        let (old, new) = (before::share(near, far, power, d), share(near, far, power, d));
        assert!(same(old, new), "share({near}, {far}, {power}, {d}): {old} before, {new} now");
    }
    // The grid reaches the edge cases: a NaN t, an infinite power, a power not above 0.
    assert!(g.iter().any(|&(n, f, _, d)| span_t(n, f, d).is_nan()));
    assert!(g.iter().any(|&(n, f, p, d)| p == INF && span_t(n, f, d) > 0.0 && span_t(n, f, d) < 1.0));
}

/// Review W1: medium_air.rs keeps its own shape. The literal 0 for x <= 0 comes before the
/// strength, so a negative strength gives +0 where fog.rs's share times the strength gives -0,
/// and its power is not held above 0.
#[test]
fn medium_air_fog_share_keeps_its_own_shape_bit_for_bit() {
    let mut differs_from_share_times_strength = 0;
    for (near, far, power, d) in grid() {
        for strength in STRENGTHS {
            let fog = AirFog { near, far, power, strength };
            let (old, new) = (before::medium_air_fog_share(d, fog), crate::medium_air::fog_share(d, fog));
            assert!(same(old, new), "{fog:?} at {d}: {old} before, {new} now");
            let naive = before::share(near, far, power, d) * strength;
            if !same(naive, old) && naive.is_finite() {
                differs_from_share_times_strength += 1;
            }
        }
    }
    // The grid would have caught a reader folded into fog.rs's share times the strength.
    assert!(differs_from_share_times_strength > 0);
    let negative = AirFog { near: 340.0, far: 2.1e4, power: 0.37, strength: -1.0 };
    assert_eq!(crate::medium_air::fog_share(0.0, negative).to_bits(), 0.0f32.to_bits(), "+0, not -0");
    let strength = -1.0f32;
    assert_eq!((before::share(340.0, 2.1e4, 0.37, 0.0) * strength).to_bits(), (-0.0f32).to_bits());
    // The strength axis of review U3, with no fog at all and with fog.
    for strength in [-1.0, -0.0, 0.0, 0.5, INF, NAN] {
        for d in DISTANCES {
            let fog = AirFog { near: 0.0, far: 2.1e4, power: 1.0, strength };
            assert!(same(before::medium_air_fog_share(d, fog), crate::medium_air::fog_share(d, fog)), "{fog:?} at {d}");
        }
    }
}

/// Review U1: heat_haze.rs reads a NaN t as thick fog (1) and turns a power that is not finite
/// into 1; both guards stay.
#[test]
fn heat_haze_fog_share_keeps_its_own_guards_bit_for_bit() {
    use crate::heat_haze::fog_share;
    assert!(same(before::heat_haze_fog_share(None, 1e3), fog_share(None, 1e3)));
    let mut nan_t = 0;
    for (near, far, power, d) in grid() {
        let fog = Some((near, far, power));
        let (old, new) = (before::heat_haze_fog_share(fog, d), fog_share(fog, d));
        assert!(same(old, new), "{fog:?} at {d}: {old} before, {new} now");
        if span_t(near, far, d).is_nan() {
            nan_t += 1;
            assert_eq!(new, 1.0, "{fog:?} at {d}: a NaN t is thick fog");
        }
    }
    assert!(nan_t > 0);
    // inf / inf gives the NaN t too; fog.rs's share reads it as no fog.
    assert!(span_t(0.0, INF, INF).is_nan());
    assert_eq!(fog_share(Some((0.0, INF, 1.0)), INF), 1.0);
    assert_eq!(share(0.0, INF, 1.0, INF), 0.0);
    // An infinite power: heat haze takes 1, fog.rs's share keeps it.
    assert!(same(fog_share(Some((0.0, 2.4e4, INF)), 1.2e4), 0.5));
    assert_eq!(share(0.0, 2.4e4, INF, 1.2e4), 0.0);
}

/// night_sky.rs's `haze_share` holds near and far, then calls fog.rs's share: same bits.
#[test]
fn night_sky_haze_share_gives_the_same_bits_as_before() {
    use crate::night_sky::haze_share;
    for power in POWERS {
        assert!(same(before::night_sky_haze_share(None, power), haze_share(None, power)));
    }
    for near in NEARS {
        for far in fars(near) {
            for strength in STRENGTHS {
                for power in POWERS {
                    let range = Some((near, far, strength));
                    let (old, new) = (before::night_sky_haze_share(range, power), haze_share(range, power));
                    assert!(same(old, new), "{range:?} {power}: {old} before, {new} now");
                }
            }
        }
    }
}

/// medium_air_grid.rs's `camera_air_fog` through `FogCurve::from_distance_fog`: same curve,
/// colour and blend for every falloff kind.
#[test]
fn the_camera_fog_decode_gives_the_same_bits_as_before() {
    let check = |fog: Option<&DistanceFog>| {
        let (old, new) = (before::camera_air_fog(fog), crate::medium_air_grid::camera_air_fog(fog));
        assert!(same_curve(old.0, new.0), "{fog:?}: {:?} before, {:?} now", old.0, new.0);
        assert!(old.1.to_array().iter().zip(new.1.to_array()).all(|(a, b)| same(*a, b)), "{fog:?}: colour");
        assert_eq!(old.2, new.2, "{fog:?}: blend");
    };
    check(None);
    let colours = [Color::linear_rgba(0.2, 0.3, 0.4, 0.5), Color::srgba(0.8, 0.7, 0.6, 1.0), Color::linear_rgba(NAN, -1.0, INF, NAN), Color::linear_rgba(0.1, 0.1, 0.1, -0.0)];
    let mut falloffs = vec![FogFalloff::Linear { start: 7_500.0, end: 19_000.0 }, FogFalloff::Linear { start: NAN, end: -INF }, FogFalloff::Exponential { density: 0.1 }, FogFalloff::ExponentialSquared { density: 0.1 }];
    for near in NEARS {
        for far in fars(near) {
            for power in POWERS {
                for blend in [0.0, 0.5, 0.6, 1.0, NAN] {
                    falloffs.push(FogFalloff::Atmospheric { extinction: Vec3::new(near, far, power), inscattering: Vec3::new(blend, 1.0, 0.0) });
                }
            }
        }
    }
    for color in colours {
        for falloff in &falloffs {
            check(Some(&DistanceFog { color, falloff: falloff.clone(), ..default() }));
        }
    }
}

/// The old bodies with one guard changed each, for [`the_grid_pins_every_guard`].
mod changed {
    use super::*;

    pub fn gt(p: f32) -> f32 {
        if p > 0.0 { p } else { 1.0 }
    }
    pub fn ge(p: f32) -> f32 {
        if p >= 0.0 { p } else { 1.0 }
    }
    pub fn none(p: f32) -> f32 {
        p
    }
    pub fn finite_gt(p: f32) -> f32 {
        if p.is_finite() && p > 0.0 { p } else { 1.0 }
    }
    pub fn finite(p: f32) -> f32 {
        if p.is_finite() { p } else { 1.0 }
    }

    /// fog.rs `share` with the span's floor `floor` and the power guard `guard` (1.0 and [`gt`]
    /// before).
    pub fn share(near: f32, far: f32, power: f32, distance: f32, floor: f32, guard: fn(f32) -> f32) -> f32 {
        let t = ((distance - near) / (far - near).max(floor)).clamp(0.0, 1.0);
        let power = guard(power);
        if t > 0.0 { t.powf(power) } else { 0.0 }
    }

    /// heat_haze.rs `fog_share` with `nan_t` for a NaN t and the power guard `guard` (1 and
    /// [`finite_gt`] before).
    pub fn heat_haze(near: f32, far: f32, power: f32, d: f32, nan_t: f32, guard: fn(f32) -> f32) -> f32 {
        let p = guard(power);
        let t = ((d - near) / (far - near).max(1.0)).clamp(0.0, 1.0);
        if t.is_nan() {
            return nan_t;
        }
        if t <= 0.0 { 0.0 } else { t.powf(p) }
    }

    /// medium_air.rs `fog_share`: `zero_first` its 0 before the strength, `guard` on the power
    /// ([`none`] before), `finite_only` its 0 for a result that is not finite.
    pub fn medium_air(distance: f32, fog: AirFog, zero_first: bool, guard: fn(f32) -> f32, finite_only: bool) -> f32 {
        let x = ((distance - fog.near) / (fog.far - fog.near).max(1.0)).clamp(0.0, 1.0);
        let step = if x > 0.0 { x.powf(guard(fog.power)) } else { 0.0 };
        let share = if zero_first { if x > 0.0 { step * fog.strength } else { 0.0 } } else { step * fog.strength };
        if !finite_only || share.is_finite() { share } else { 0.0 }
    }

    /// night_sky.rs `haze_share`: `finite_check` its 0 for a near, far or strength that is not
    /// finite, `hold_near` its near at 0 or above, `clamp_strength` its strength to 0..1, `guard`
    /// on the power ([`finite`] before). Its far held at near + 1 is left out: fog.rs's floor of
    /// the span gives the same span, so no input tells it apart.
    pub fn night_sky(range: Option<(f32, f32, f32)>, power: f32, finite_check: bool, hold_near: bool, clamp_strength: bool, guard: fn(f32) -> f32) -> f32 {
        let Some((near, far, strength)) = range else { return 0.0 };
        if finite_check && !(near.is_finite() && far.is_finite() && strength.is_finite()) {
            return 0.0;
        }
        let near = if hold_near { near.max(0.0) } else { near };
        let far = far.max(near + 1.0);
        let strength = if clamp_strength { strength.clamp(0.0, 1.0) } else { strength };
        let share = before::share(near, far, guard(power), crate::night_sky::HAZE_REF_DISTANCE) * strength;
        if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// Each guard of the old bodies, changed, gives other bits somewhere on the grid, so the parity
/// tests above would fail over a body whose guard was changed that way: the span's floor (as
/// `.max(0.5)` or `.max(2.0)`), the power guards (fog.rs's at or below 0; heat haze's for a
/// power not finite and one not above 0; medium_air's none), heat haze's NaN t, medium_air's 0
/// before the strength and for a result not finite, night_sky's checks, held near and clamped
/// strength. The unchanged settings give the old bodies back, which is checked first.
#[test]
fn the_grid_pins_every_guard() {
    use changed::{finite, finite_gt, ge, gt, none};
    let g = grid();
    let tells = |old: Body<'_>, new: Body<'_>| g.iter().any(|c| !same(old(c), new(c)));
    let share = |floor: f32, guard: fn(f32) -> f32| move |&(n, f, p, d): &Point| changed::share(n, f, p, d, floor, guard);
    let old_share = |&(n, f, p, d): &Point| before::share(n, f, p, d);
    assert!(!tells(&old_share, &share(1.0, gt)), "the unchanged copy");
    for (name, floor, guard) in [("floor 0.5", 0.5, gt as fn(f32) -> f32), ("floor 2", 2.0, gt), ("power >= 0", 1.0, ge), ("no power guard", 1.0, none), ("power finite", 1.0, finite_gt)] {
        assert!(tells(&old_share, &share(floor, guard)), "fog.rs share, {name}: no grid point tells it apart");
    }
    let heat = |nan_t: f32, guard: fn(f32) -> f32| move |&(n, f, p, d): &Point| changed::heat_haze(n, f, p, d, nan_t, guard);
    let old_heat = |&(n, f, p, d): &Point| before::heat_haze_fog_share(Some((n, f, p)), d);
    assert!(!tells(&old_heat, &heat(1.0, finite_gt)), "the unchanged copy");
    for (name, nan_t, guard) in [("a NaN t as none", 0.0, finite_gt as fn(f32) -> f32), ("an infinite power kept", 1.0, gt), ("a power not above 0 kept", 1.0, finite)] {
        assert!(tells(&old_heat, &heat(nan_t, guard)), "heat haze, {name}: no grid point tells it apart");
    }
    let medium_tells = |zero_first: bool, guard: fn(f32) -> f32, finite_only: bool| {
        g.iter().any(|&(near, far, power, d)| {
            STRENGTHS.iter().any(|&strength| {
                let fog = AirFog { near, far, power, strength };
                !same(before::medium_air_fog_share(d, fog), changed::medium_air(d, fog, zero_first, guard, finite_only))
            })
        })
    };
    assert!(!medium_tells(true, none, true), "the unchanged copy");
    assert!(medium_tells(false, none, true), "medium_air, the 0 before the strength: no grid point tells it apart");
    assert!(medium_tells(true, gt, true), "medium_air, a power guard added: no grid point tells it apart");
    assert!(medium_tells(true, none, false), "medium_air, a result not finite kept: no grid point tells it apart");
    let night_tells = |finite_check: bool, hold_near: bool, clamp_strength: bool, guard: fn(f32) -> f32| {
        NEARS.iter().any(|&near| {
            fars(near).iter().any(|&far| {
                STRENGTHS.iter().any(|&strength| {
                    POWERS.iter().any(|&power| {
                        let range = Some((near, far, strength));
                        !same(before::night_sky_haze_share(range, power), changed::night_sky(range, power, finite_check, hold_near, clamp_strength, guard))
                    })
                })
            })
        })
    };
    assert!(!night_tells(true, true, true, finite), "the unchanged copy");
    assert!(night_tells(false, true, true, finite), "night_sky, the finite check: no grid point tells it apart");
    assert!(night_tells(true, false, true, finite), "night_sky, the held near: no grid point tells it apart");
    assert!(night_tells(true, true, false, finite), "night_sky, the clamped strength: no grid point tells it apart");
    assert!(night_tells(true, true, true, none), "night_sky, the power guard: no grid point tells it apart");
    // The span's floor, at the grid points named: half a unit past the near, with the far at
    // near - 1 (a span below the floor, which a floor of 0.5 or 2 changes) or at near + 1 (a
    // span of 1, which a floor of 2 widens).
    for (near, far, half_floor_tells) in [(0.0, -1.0, true), (340.0, 339.0, true), (0.0, 1.0, false), (340.0, 341.0, false)] {
        let d = near + 0.5;
        assert_eq!(before::share(near, far, 1.0, d), 0.5, "{near}..{far} at {d}");
        assert_eq!(changed::share(near, far, 1.0, d, 0.5, gt) != 0.5, half_floor_tells, "{near}..{far}: floor 0.5");
        assert_ne!(changed::share(near, far, 1.0, d, 2.0, gt), 0.5, "{near}..{far}: floor 2");
    }
}

// ---- The weather's fog decode (fog.rs `weather_curve`) ----

/// The decode aerial.rs, haze.rs, night_sky.rs and shafts.rs each had before (main 16a0b0159b;
/// sky.rs keeps two more copies until slice D2): near, far and strength, then the power.
fn decode_before(sky: &SkyState) -> (Option<(f32, f32, f32)>, f32) {
    let range = sky.fog_override.map(|(n, f)| (n, f, 1.0)).or_else(|| sky.fog());
    (range, sky.fog_power())
}

/// What haze.rs and aerial.rs take: near, far and strength (0 without fog) and the power.
fn haze_reads((range, power): (Option<(f32, f32, f32)>, f32)) -> [f32; 4] {
    let (near, far, strength) = range.unwrap_or((0.0, 0.0, 0.0));
    [near, far, strength, power]
}

/// What shafts.rs takes: the far and the strength, without fog none.
fn shafts_reads(range: Option<(f32, f32, f32)>) -> Option<[f32; 2]> {
    range.map(|(_, far, s)| [far, s])
}

fn same_all(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(*x, *y))
}

fn weather(form_id: u32, fog: [f32; 6]) -> Weather {
    Weather { form_id, fog, ..Weather::default() }
}

/// Made-up fogs (day near, far, night near, far, day power, night power) whose day and night
/// values differ in every field, a second one with others, and none.
const FOG_A: [f32; 6] = [420.0, 26_000.0, 60.0, 170_000.0, 0.7, 0.45];
const FOG_B: [f32; 6] = [1_500.0, 23_000.0, 650.0, 12_500.0, 1.3, 0.9];
const NO_FOG: [f32; 6] = [0.0; 6];
/// Made-up: both ranges unset (no fog), powers other than 1 by day and by night.
const NO_FOG_POWERED: [f32; 6] = [0.0, 0.0, 0.0, 0.0, 0.75, 1.6];

/// A made-up sky showing `fog` at `hour`, its sunrise 5:30-7:15 and sunset 17:45-19:30.
fn sky_with(fog: [f32; 6], hour: f32) -> SkyState {
    let mut sky = SkyState::default();
    sky.climate.sunrise = (5.5, 7.25);
    sky.climate.sunset = (17.75, 19.5);
    sky.hour = hour;
    sky.weather = weather(1, fog);
    sky
}

/// `from` fading to `to`, halfway. The fade is started as a script starts one
/// (`SkyState::script_weather`); the caller checks that the halfway curve is neither end's. The
/// drawn fade (`SkyState::look`, #5492), which `SkyState::fog` and `fog_power` read, starts with
/// the game's, not stretched, and both are put at halfway together, as the two stand with the
/// row off.
fn fading(from: [f32; 6], to: [f32; 6], hour: f32) -> SkyState {
    let mut sky = sky_with(from, hour);
    sky.script_weather(weather(2, to), Default::default(), false, false);
    assert!(sky.prev.is_some() && sky.fade == 0.0, "the fade has started");
    assert!(sky.look.prev == sky.prev && sky.look.fade == 0.0 && !sky.look.stretched, "the drawn fade started with the game's");
    sky.set_fade_both(sky.prev.clone(), 0.5);
    sky
}

/// The four readers' needs from the new decode and the old give the same bits.
fn assert_same_decode(name: &str, sky: &SkyState) {
    let old = decode_before(sky);
    let new = weather_parts(sky);
    assert!(same_all(&haze_reads(old), &haze_reads(new)), "{name}: haze.rs and aerial.rs read {:?} before, {:?} now", old, new);
    // night_sky.rs's `Inputs` take the range and the power as they are.
    assert_eq!(old.0.is_some(), new.0.is_some(), "{name}: fog or none");
    if let (Some(a), Some(b)) = (old.0, new.0) {
        assert!(same_all(&[a.0, a.1, a.2], &[b.0, b.1, b.2]), "{name}: night_sky.rs's range");
    }
    assert!(same(old.1, new.1), "{name}: the power");
    let curve = weather_curve(sky);
    assert_eq!(shafts_reads(old.0).map(|v| v.map(f32::to_bits)), curve.map(|c| [c.far.to_bits(), c.strength.to_bits()]), "{name}: shafts.rs");
    if let Some(c) = curve {
        assert!(same(c.power, old.1), "{name}: the curve's power");
    }
}

#[test]
fn the_weather_decode_gives_the_same_bits_as_before() {
    let hours = [3.0, 6.5, 12.0, 18.5];
    let mut no_fog_powers = Vec::new();
    for hour in hours {
        // No fog: none, and the power the sky gives anyway.
        let none = sky_with(NO_FOG, hour);
        assert_eq!(weather_curve(&none), None);
        assert_same_decode("no fog", &none);
        // No fog, but powers: the power without fog is the weather's, not 1.
        let powered = sky_with(NO_FOG_POWERED, hour);
        assert_eq!(weather_curve(&powered), None);
        assert_ne!(weather_parts(&powered).1, 1.0, "at {hour}: the weather's power without fog");
        assert_same_decode("no fog, with powers", &powered);
        no_fog_powers.push(weather_parts(&powered).1);

        let plain = sky_with(FOG_A, hour);
        assert!(weather_curve(&plain).is_some());
        assert_same_decode("a plain weather", &plain);

        // Fades: the halfway curve differs from both ends, so the fade is being read.
        for (name, from, to) in [("a to b", FOG_A, FOG_B), ("a to none", FOG_A, NO_FOG), ("none to b", NO_FOG, FOG_B)] {
            let sky = fading(from, to, hour);
            let mid = weather_curve(&sky);
            assert!(mid.is_some(), "{name}");
            assert_ne!(mid, weather_curve(&sky_with(from, hour)), "{name}: not the weather fading out");
            assert_ne!(mid, weather_curve(&sky_with(to, hour)), "{name}: not the weather fading in");
            assert_same_decode(name, &sky);
        }

        // `--fog`: its near and far at full strength, linear, over the weather's, with or without fog.
        for fog in [FOG_A, NO_FOG] {
            let mut sky = sky_with(fog, hour);
            sky.fog_override = Some((310.0, 8_800.0));
            assert_eq!(weather_curve(&sky), Some(FogCurve { near: 310.0, far: 8_800.0, power: 1.0, strength: 1.0 }));
            assert_same_decode("--fog", &sky);
        }

        // A script's fog (SetWeatherTraitNumeric 15..=20), also during a fade.
        let overrides = [Some(1_150.0), Some(17_500.0), Some(450.0), Some(8_500.0), Some(2.3), Some(0.32)];
        let mut scripted = sky_with(FOG_A, hour);
        scripted.weather_fog_overrides.insert(1, overrides);
        assert_ne!(weather_curve(&scripted), weather_curve(&plain), "the script's fog is read");
        assert_same_decode("a script's fog", &scripted);
        let mut scripted_fade = fading(FOG_A, FOG_B, hour);
        scripted_fade.weather_fog_overrides.insert(2, overrides);
        assert_ne!(weather_curve(&scripted_fade), weather_curve(&fading(FOG_A, FOG_B, hour)), "the script's fog is read in a fade");
        assert_same_decode("a script's fog in a fade", &scripted_fade);

        // A code mod's fog, over a weather with fog and one without; `--fog` still wins.
        let codemod = crate::codemod_weather::CodemodSkyOverride { fog_start: Some(230.0), fog_end: Some(2_400.0), fog_density: Some(0.65), ..Default::default() };
        for fog in [FOG_A, NO_FOG] {
            let mut modded = sky_with(fog, hour);
            modded.codemod_override = Some(Box::new(codemod.clone()));
            let curve = weather_curve(&modded).expect("a code mod's fog");
            assert_eq!((curve.near, curve.far, curve.strength), (230.0, 2_400.0, 0.65));
            assert_same_decode("a code mod's fog", &modded);
            modded.fog_override = Some((310.0, 8_800.0));
            assert_eq!(weather_curve(&modded).map(|c| (c.near, c.far, c.strength)), Some((310.0, 8_800.0, 1.0)));
            assert_same_decode("--fog over a code mod's fog", &modded);
        }
        let only_density = crate::codemod_weather::CodemodSkyOverride { fog_density: Some(0.3), ..Default::default() };
        let mut modded_fade = fading(FOG_A, FOG_B, hour);
        modded_fade.codemod_override = Some(Box::new(only_density));
        assert_eq!(weather_curve(&modded_fade).map(|c| c.strength), Some(0.3));
        assert_same_decode("a code mod's density in a fade", &modded_fade);
    }
    // Hours 3 and 12: the night's power and the day's, not one value for all.
    assert_ne!(no_fog_powers[0], no_fog_powers[2], "{no_fog_powers:?}");
}

// ---- No other copy of the decode or the curve (review W3, M1, M2, M5) ----

/// The braces a line opens (less those it closes) outside string and char literals, and whether
/// it opens any; `in_string` carries a string left open to the next line.
fn braces(line: &str, in_string: &mut bool) -> (i32, bool) {
    let line = line.replace("'{'", "").replace("'}'", "").replace("'\"'", "").replace("'\\\"'", "");
    let (mut depth, mut opens) = (0, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (c, *in_string) {
            ('\\', true) => {
                chars.next();
            }
            ('"', _) => *in_string = !*in_string,
            ('{', false) => {
                depth += 1;
                opens = true;
            }
            ('}', false) => depth -= 1,
            _ => {}
        }
    }
    (depth, opens)
}

/// `text` without the items under a `#[cfg(test)]` attribute: each runs from the attribute
/// over any further attributes and comment lines to the end of its first line ending in `;`
/// (outside braces) or to its closing brace. `str::lines` reads CRLF and LF checkouts alike.
fn live_code(text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim_start().strip_prefix("#[cfg(test)]") else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let (mut depth, mut opened, mut in_string) = (0i32, false, false);
        let mut current = rest.to_string();
        loop {
            let t = current.trim();
            let before_item = !opened && (t.is_empty() || t.starts_with("#[") || t.starts_with("//"));
            if !before_item {
                let (d, opens) = braces(t, &mut in_string);
                depth += d;
                opened |= opens;
                if (opened && depth <= 0 && !in_string) || (!opened && t.ends_with(';')) {
                    break;
                }
            }
            match lines.next() {
                Some(l) => current = l.to_string(),
                None => break,
            }
        }
    }
    out
}

/// Every `.rs` file under `dir` with its path from `dir` (`/`-separated), leaving out the files
/// that hold only tests (named `tests.rs`, `*_tests.rs` or `*_test.rs`).
fn live_sources(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(d).expect("a source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if path.extension().is_none_or(|e| e != "rs") || stem == "tests" || stem.ends_with("_tests") || stem.ends_with("_test") {
                continue;
            }
            let name = path.strip_prefix(dir).expect("under the folder").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            let text = std::fs::read_to_string(path).expect("a source file");
            out.push((name, live_code(&text)));
        }
    }
    out
}

/// Text without whitespace, so a reformatted line still matches.
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The weather's fog decode lives in fog.rs (`weather_curve`) and, until slice D2, sky.rs; the
/// curve's span (`(far - near).max(1.0)`) in fog.rs (`span_t`). Outside tests nothing else
/// writes either, but for the readers the design note names: medium_air_local.rs's near-fog
/// weight (a curve of its own, review M1), water.rs's opacity ramp (the water's, not the fog's)
/// and nvf-assets reflection_room.rs's copy of `share` (that crate cannot depend on this one,
/// review M5). docs/design/graphics-enhanced.md, "One fog curve on the CPU".
///
/// A guardrail, not a proof: it catches a copy of the decode or the span written the usual way
/// (whitespace aside). A differently written expression passes it; a comment in live code that
/// quotes the old expression fails it, and the fix then is to reword the comment, or to add the
/// file to the allowed list with its reason.
#[test]
fn no_live_code_decodes_the_weather_fog_or_spans_the_curve_elsewhere() {
    const DECODE: [&str; 2] = ["fog_override.map(", ".or_else(||sky.fog())"];
    const SPAN: &str = "near).max(1.0)";
    let decode_homes = ["fog.rs", "sky.rs"];
    let span_homes = ["fog.rs", "medium_air_local.rs", "water.rs", "nvf-assets/reflection_room.rs"];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<(String, String)> = live_sources(&root.join("src"));
    files.extend(live_sources(&root.join("../nvf-assets/src")).into_iter().map(|(n, t)| (format!("nvf-assets/{n}"), t)));
    assert!(files.len() > 100, "the sources were found: {}", files.len());
    let mut found = Vec::new();
    for (name, text) in &files {
        let text = squash(text);
        for needle in DECODE {
            if text.contains(needle) && !decode_homes.contains(&name.as_str()) {
                found.push(format!("{name}: the weather's fog decode ({needle}); use fog::weather_curve"));
            }
        }
        if text.contains(SPAN) && !span_homes.contains(&name.as_str()) {
            found.push(format!("{name}: the fog curve's span; use fog::span_t or FogCurve"));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
    // The needles are the text of fog.rs's own live code, and night_sky.rs's test that holds the
    // decode is left out.
    let fog = files.iter().find(|(n, _)| n == "fog.rs").map(|(_, t)| squash(t)).expect("fog.rs");
    assert!(DECODE.iter().all(|n| fog.contains(n)) && fog.contains(SPAN));
    assert!(!fog.contains("modparity_tests;"), "fog.rs's test module is left out");
    let night = files.iter().find(|(n, _)| n == "night_sky.rs").map(|(_, t)| squash(t)).expect("night_sky.rs");
    assert!(!night.contains(".or_else(||sky.fog())") && night.contains("pubfnhaze_share("));
}
