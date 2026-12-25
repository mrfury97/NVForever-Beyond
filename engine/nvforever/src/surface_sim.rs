//! [design] Cosmetic surface weather. Distances and heights are world units,
//! positions are XZ, time is seconds. All cell channels except height are
//! fractions in 0..=1. Reservoirs saturate, excess leaves the simulation.
//! Offscreen history freezes until revisited. No engine or clock dependencies.

use serde::{Deserialize, Serialize};

pub(crate) const GRID: usize = 16;
pub(crate) const SPACING: f32 = 96.0;
const COUNT: usize = GRID * GRID;

fn finite(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}
fn unit(x: f32) -> f32 {
    finite(x).clamp(0.0, 1.0)
}
fn rate(x: f32) -> f32 {
    finite(x).clamp(0.0, 100.0)
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct SurfaceCell {
    pub(crate) wetness: f32,
    pub(crate) pool: f32,
    pub(crate) rain: f32,
    pub(crate) exposure: f32,
    pub(crate) mud: f32,
    pub(crate) snow: f32,
    pub(crate) dust: f32,
    pub(crate) track: f32,
    pub(crate) absorption: f32,
    pub(crate) mask: f32,
    /// Incoming water in the latest substep, before absorption.
    pub(crate) runoff: f32,
    pub(crate) flood: f32,
    pub(crate) ground_height: f32,
}

/// Weather intensities and material properties are fractions. Roof is the
/// fraction of blocked rain collected by a roof. Melt is snow units/s.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceInput {
    pub(crate) ground_height: f32,
    pub(crate) exposure: f32,
    pub(crate) mask: f32,
    pub(crate) rain: f32,
    pub(crate) snow: f32,
    pub(crate) dust: f32,
    pub(crate) absorption: f32,
    pub(crate) pooling: f32,
    pub(crate) roof: f32,
    pub(crate) melt: f32,
    /// Minimum film before rain, scaled by exposure and mask.
    pub(crate) wetness: f32,
    /// Per-second overrides. None inherits the regional control.
    pub(crate) accumulation: Option<f32>,
    pub(crate) evaporation: Option<f32>,
    pub(crate) drainage: Option<f32>,
    pub(crate) flood: Option<f32>,
}
impl Default for SurfaceInput {
    fn default() -> Self {
        Self {
            ground_height: 0.,
            exposure: 1.,
            mask: 1.,
            rain: 0.,
            snow: 0.,
            dust: 0.,
            absorption: 0.25,
            pooling: 1.,
            roof: 0.,
            melt: 0.01,
            wetness: 0.,
            accumulation: None,
            evaporation: None,
            drainage: None,
            flood: None,
        }
    }
}

/// Rain multiplier, rates per second, wind velocity in world units/s and
/// fractional gust amplitude. Zero flood disables flash flooding immediately.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceControls {
    pub(crate) rain_rate: f32,
    pub(crate) accumulation: f32,
    pub(crate) evaporation: f32,
    pub(crate) drainage: f32,
    pub(crate) flood: f32,
    pub(crate) wind: [f32; 2],
    pub(crate) gusts: f32,
}
impl Default for SurfaceControls {
    fn default() -> Self {
        Self {
            rain_rate: 1.,
            accumulation: 0.1,
            evaporation: 0.01,
            drainage: 0.2,
            flood: 0.,
            wind: [0.; 2],
            gusts: 0.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Storm {
    pub(crate) center: [f32; 2],
    pub(crate) radius: f32,
    pub(crate) rain: f32,
    pub(crate) remaining: f32,
}

type Tile = [i32; 2];
/// One displaced tile per modulo slot preserves a return trip across a
/// region boundary. Fixed sizes also bound the serialized history.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct SurfaceSim {
    base: Tile,
    active: [[SurfaceCell; GRID]; GRID],
    history: [[Option<(Tile, SurfaceCell)>; GRID]; GRID],
    storms: [Option<Storm>; 16],
    phase: f32,
}

fn tile(base: Tile, i: usize) -> Tile {
    [
        base[0].saturating_add((i % GRID) as i32),
        base[1].saturating_add((i / GRID) as i32),
    ]
}
fn index(base: Tile, key: Tile) -> Option<usize> {
    let x = key[0].checked_sub(base[0])? as usize;
    let z = key[1].checked_sub(base[1])? as usize;
    (x < GRID && z < GRID).then(|| z * GRID + x)
}
fn center(key: Tile) -> [f32; 2] {
    key.map(|n| (n as f32 + 0.5) * SPACING)
}

impl SurfaceSim {
    pub(crate) fn cells(&self) -> &[SurfaceCell] {
        self.active.as_flattened()
    }
    pub(crate) fn origin(&self) -> [f32; 2] {
        center(self.base)
    }
    fn locate(&self, xz: [f32; 2]) -> Option<usize> {
        if !xz.into_iter().all(f32::is_finite) {
            return None;
        }
        index(self.base, xz.map(|v| (v / SPACING).floor() as i32))
    }
    pub(crate) fn sample(&self, xz: [f32; 2]) -> Option<SurfaceCell> {
        Some(self.cells()[self.locate(xz)?])
    }
    pub(crate) fn footprint(&mut self, xz: [f32; 2], strength: f32) {
        if let Some(i) = self.locate(xz) {
            let c = &mut self.active.as_flattened_mut()[i];
            c.track = c.track.max(unit(strength) * c.mask);
        }
    }
    /// Optional internal storms for callers without external weather layers.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn add_storm(&mut self, storm: Storm) -> bool {
        if !storm
            .center
            .into_iter()
            .chain([storm.radius, storm.remaining, storm.rain])
            .all(f32::is_finite)
            || storm.radius <= 0.
            || storm.remaining <= 0.
            || storm.rain <= 0.
        {
            return false;
        }
        let Some(slot) = self.storms.iter_mut().find(|s| s.is_none()) else {
            return false;
        };
        *slot = Some(storm);
        true
    }
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn clear_storms(&mut self) {
        self.storms.fill(None)
    }

    fn recenter(&mut self, camera: [f32; 2]) {
        let base = camera.map(|v| {
            (finite(v) / SPACING).round().clamp(-4_000_000., 4_000_000.) as i32 - GRID as i32 / 2
        });
        if base == self.base {
            return;
        }
        let old = self.active;
        for (i, c) in self.active.as_flattened_mut().iter_mut().enumerate() {
            let key = tile(base, i);
            if let Some(j) = index(self.base, key) {
                *c = old.as_flattened()[j];
                continue;
            }
            // Each incoming key displaces exactly one old key with the same residue.
            let [x, z] = key.map(|n| n.rem_euclid(GRID as i32) as usize);
            let [dx, dz] = std::array::from_fn::<_, 2, _>(|a| {
                key[a].wrapping_sub(self.base[a]).rem_euclid(GRID as i32) as usize
            });
            let slot = &mut self.history[z][x];
            *c = slot
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v)
                .unwrap_or_default();
            *slot = Some((tile(self.base, dz * GRID + dx), old[dz][dx]));
        }
        self.base = base;
    }

    /// Refresh inputs once, then advance at most ten seconds in bounded substeps.
    /// A zero-time step updates placement and instantaneous weather.
    pub(crate) fn step(
        &mut self,
        camera: [f32; 2],
        dt: f32,
        controls: SurfaceControls,
        mut input: impl FnMut([f32; 2]) -> SurfaceInput,
    ) {
        self.recenter(camera);
        let inputs: [_; COUNT] = std::array::from_fn(|i| input(center(tile(self.base, i))));
        let dt = finite(dt).clamp(0., 10.);
        let steps = (dt * 4.).ceil().max(1.) as usize;
        for _ in 0..steps {
            self.advance(dt / steps as f32, controls, &inputs)
        }
    }

    fn advance(&mut self, dt: f32, k: SurfaceControls, inputs: &[SurfaceInput; COUNT]) {
        self.phase = (finite(self.phase) + dt).rem_euclid(std::f32::consts::TAU);
        let drift = dt * (1. + unit(k.gusts) * self.phase.sin());
        for s in self.storms.iter_mut().flatten() {
            for (p, w) in s.center.iter_mut().zip(k.wind) {
                *p = finite(*p + finite(w) * drift)
            }
        }
        let cells = self.active.as_flattened_mut();
        let mut drainage = [0.; COUNT];
        let mut roofs = [0.; COUNT];
        for (i, (c, v)) in cells.iter_mut().zip(inputs).enumerate() {
            c.ground_height = finite(v.ground_height);
            c.mask = unit(v.mask);
            c.exposure = unit(v.exposure);
            c.absorption = unit(v.absorption);
            let [x, z] = center(tile(self.base, i));
            let mut rain = unit(v.rain);
            for s in self.storms.iter().flatten() {
                let distance = (x - s.center[0]).hypot(z - s.center[1]);
                rain += unit(s.rain)
                    * unit(1. - distance / s.radius)
                    * if dt > 0. { unit(s.remaining / dt) } else { 1. };
            }
            rain = unit(rain * rate(k.rain_rate)) * c.mask;
            c.rain = rain * c.exposure;
            let gain = rate(v.accumulation.unwrap_or(k.accumulation)) * dt;
            let dry = rate(v.evaporation.unwrap_or(k.evaporation)) * dt;
            drainage[i] = rate(v.drainage.unwrap_or(k.drainage)) * dt;
            roofs[i] = rain * (1. - c.exposure) * unit(v.roof) * gain;
            let open = c.mask * c.exposure;
            let melt = unit(c.snow).min(rate(v.melt) * dt);
            c.snow = unit(c.snow - melt + unit(v.snow) * open * gain);
            let water = c.rain * gain + melt;
            let film = unit(c.wetness).max(unit(v.wetness) * open) + water - dry;
            c.wetness = unit(film);
            c.pool = unit(c.pool + (film - 1.).max(0.) * unit(v.pooling) - dry * 0.25);
            // [design] Wind disperses deposited dust once the source fades.
            c.dust = unit(c.dust + unit(v.dust) * open * gain - water - dry * 0.25);
            c.track = unit(c.track - dt * 0.005 - water * 0.5);
        }
        for slot in &mut self.storms {
            if let Some(s) = slot {
                s.remaining -= dt;
                if s.remaining <= 0. {
                    *slot = None
                }
            }
        }
        route(cells, &roofs, &drainage);
        for (i, (c, v)) in cells.iter_mut().zip(inputs).enumerate() {
            let water = c.wetness + c.runoff;
            c.wetness = unit(water);
            c.pool = unit(c.pool + (water - 1.).max(0.) * unit(v.pooling));
            let soak = c.absorption * dt * 0.05;
            c.wetness = unit(c.wetness - (soak - c.pool).max(0.));
            c.wetness = c.wetness.max(unit(v.wetness) * c.mask * c.exposure);
            c.pool = unit(c.pool - soak);
            c.mud = unit(c.mud + (c.wetness * c.absorption - c.mud) * unit(dt * 0.5));
            let flood = rate(v.flood.unwrap_or(k.flood));
            let dry = rate(v.evaporation.unwrap_or(k.evaporation)) * dt;
            c.flood = if flood > 0. {
                unit(
                    c.flood + flood * dt * unit((c.pool - 0.75) * 4.)
                        - (dry + drainage[i]) * (1. - c.pool),
                )
            } else {
                0.
            };
        }
    }
}

/// Route to the lowest eligible cardinal neighbor. Buffer transfers so
/// traversal order cannot propagate a wave multiple cells in one substep.
fn route(cells: &mut [SurfaceCell], roofs: &[f32; COUNT], fraction: &[f32; COUNT]) {
    let mut incoming = [0.; COUNT];
    for i in 0..COUNT {
        let c = cells[i];
        if roofs[i] == 0. && c.pool == 0. {
            continue;
        }
        let mut low = None;
        let mut edge = None;
        for j in [i.wrapping_sub(GRID), i + GRID, i.wrapping_sub(1), i + 1] {
            if j >= COUNT || (i % GRID).abs_diff(j % GRID) > 1 || cells[j].mask == 0. {
                continue;
            }
            let h = cells[j].ground_height;
            if h < c.ground_height && low.is_none_or(|n: usize| h < cells[n].ground_height) {
                low = Some(j)
            }
            if cells[j].exposure > 0. && edge.is_none_or(|n: usize| h < cells[n].ground_height) {
                edge = Some(j)
            }
        }
        if let Some(j) = low {
            let slope = unit((c.ground_height - cells[j].ground_height) / SPACING);
            let flow = c.pool * unit(fraction[i] * slope) * cells[j].mask;
            cells[i].pool -= flow;
            incoming[j] += flow;
        }
        if let Some(j) = edge {
            incoming[j] += roofs[i] * cells[j].mask
        }
    }
    for (c, amount) in cells.iter_mut().zip(incoming) {
        c.runoff = unit(amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOME: [f32; 2] = [0., 0.];
    const A: [f32; 2] = [48., 48.];
    const B: [f32; 2] = [144., 48.];
    fn bare(_: [f32; 2]) -> SurfaceInput {
        SurfaceInput {
            absorption: 0.,
            ..Default::default()
        }
    }
    fn controls() -> SurfaceControls {
        SurfaceControls {
            accumulation: 1.,
            evaporation: 0.,
            ..Default::default()
        }
    }

    #[test]
    fn anchored_grid_and_saved_return_trip() {
        let mut s = SurfaceSim::default();
        let mut positions = Vec::new();
        s.step(HOME, 0., controls(), |p| {
            positions.push(p);
            bare(p)
        });
        assert_eq!(positions.len(), 256);
        assert_eq!(positions[0], s.origin());
        assert_eq!(positions[1], [-624., -720.]);
        assert_eq!(positions[16], [-720., -624.]);
        assert_eq!(s.sample([768., 0.]), None);
        assert_eq!(s.sample([-769., 0.]), None);
        let edge = s.origin();
        s.footprint(edge, 1.);
        s.footprint(A, 0.5);
        s.step([96., 0.], 0., controls(), bare);
        assert!(s.sample(edge).is_none());
        assert_eq!(s.sample(A).unwrap().track, 0.5);
        assert_eq!(s.sample([816., -720.]).unwrap().track, 0.);
        let mut loaded: SurfaceSim =
            serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        loaded.step(HOME, 0., controls(), bare);
        assert_eq!(loaded.sample(edge).unwrap().track, 1.);
    }

    #[test]
    fn moving_storm_replays_with_gusts_then_expires() {
        let mut s = SurfaceSim::default();
        let storm = Storm {
            center: A,
            radius: 96.,
            rain: 1.,
            remaining: 1.5,
        };
        assert!(s.add_storm(storm));
        let k = SurfaceControls {
            wind: [96., 0.],
            gusts: 0.2,
            ..controls()
        };
        s.step(HOME, 0., k, bare);
        assert_eq!(s.sample(A).unwrap().rain, 1.);
        assert_eq!(s.sample(B).unwrap().rain, 0.);
        s.step(HOME, 0.5, k, bare);
        let mut loaded: SurfaceSim =
            serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        for sim in [&mut s, &mut loaded] {
            sim.step(HOME, 0.5, k, bare);
            assert_eq!(sim.sample(A).unwrap().rain, 0.);
            assert!(sim.sample(B).unwrap().rain > 0.7);
            assert!(sim.storms[0].unwrap().center[0] > B[0]);
            sim.step(HOME, 1., k, bare);
            assert!(sim.cells().iter().all(|c| c.rain == 0.));
        }
        assert_eq!(s.cells(), loaded.cells());
        for _ in 0..16 {
            assert!(s.add_storm(storm))
        }
        assert!(!s.add_storm(storm));
        s.clear_storms();
        assert!(s.add_storm(storm));
    }

    #[test]
    fn local_rates_and_film_respect_cover() {
        let mut s = SurfaceSim::default();
        s.step(HOME, 2., controls(), |p| SurfaceInput {
            wetness: 1.,
            rain: 1.,
            exposure: if p == B { 0. } else { 1. },
            flood: (p == A).then_some(1.),
            accumulation: (p[0] < 0.).then_some(0.),
            ..bare(p)
        });
        assert_eq!(s.sample(A).unwrap().flood, 1.);
        assert_eq!(s.sample(B).unwrap().wetness, 0.);
        assert_eq!(s.sample([-48., 48.]).unwrap().pool, 0.);
        assert_eq!(s.sample([240., 48.]).unwrap().pool, 1.);
        assert_eq!(s.sample([240., 48.]).unwrap().flood, 0.);
        s.step(HOME, 1., controls(), |p| SurfaceInput {
            evaporation: (p == A).then_some(1.),
            ..bare(p)
        });
        assert_eq!(s.sample(A).unwrap().flood, 0.);
        assert_eq!(s.sample(A).unwrap().wetness, 0.);
        assert_eq!(s.sample([240., 48.]).unwrap().wetness, 1.);
    }

    #[test]
    fn roof_and_downhill_flow_reach_low_neighbor_once() {
        let mut s = SurfaceSim::default();
        let terrain = |p| SurfaceInput {
            ground_height: if p == B { -96. } else { 0. },
            ..bare(p)
        };
        s.step(HOME, 0.25, controls(), |p| {
            if p == A {
                SurfaceInput {
                    rain: 1.,
                    roof: 1.,
                    exposure: 0.,
                    ..terrain(p)
                }
            } else {
                terrain(p)
            }
        });
        assert_eq!(s.sample(A).unwrap().wetness, 0.);
        assert_eq!(s.sample(B).unwrap().runoff, 0.25);
        s.step(HOME, 1., controls(), |p| {
            if p == A {
                SurfaceInput {
                    wetness: 1.,
                    rain: 1.,
                    drainage: Some(0.),
                    ..terrain(p)
                }
            } else {
                terrain(p)
            }
        });
        assert_eq!(s.sample(A).unwrap().pool, 1.);
        s.step(HOME, 0.25, controls(), |p| SurfaceInput {
            drainage: Some(2.),
            ..terrain(p)
        });
        assert_eq!(s.sample(A).unwrap().pool, 0.5);
        assert_eq!(s.sample(B).unwrap().wetness, 0.75);
        assert_eq!(s.cells().iter().map(|c| c.runoff).sum::<f32>(), 0.5);
    }

    #[test]
    fn snow_melts_washes_dust_and_soaks_into_mud() {
        let mut s = SurfaceSim::default();
        s.step(HOME, 1., controls(), |p| SurfaceInput {
            snow: 1.,
            dust: 1.,
            melt: 0.,
            ..bare(p)
        });
        assert_eq!(s.sample(A).unwrap().snow, 1.);
        assert_eq!(s.sample(A).unwrap().dust, 1.);
        s.step(HOME, 1., controls(), |p| SurfaceInput {
            melt: 1.,
            absorption: 1.,
            ..bare(p)
        });
        let c = s.sample(A).unwrap();
        assert_eq!(c.snow, 0.);
        assert_eq!(c.dust, 0.);
        assert!(c.wetness > 0.8 && c.wetness < 1. && c.mud > 0.);
    }

    #[test]
    fn hostile_inputs_stay_bounded() {
        let mut s = SurfaceSim::default();
        s.step(
            [f32::MAX, f32::NAN],
            f32::MAX,
            SurfaceControls {
                flood: f32::MAX,
                ..controls()
            },
            |_| SurfaceInput {
                rain: 100.,
                dust: -1.,
                snow: f32::MAX,
                absorption: f32::NAN,
                ground_height: f32::INFINITY,
                ..Default::default()
            },
        );
        assert!(s.sample([f32::NAN, 0.]).is_none());
        for c in s.cells() {
            assert!(c.ground_height.is_finite());
            for v in [
                c.wetness,
                c.pool,
                c.rain,
                c.exposure,
                c.mud,
                c.snow,
                c.dust,
                c.track,
                c.absorption,
                c.mask,
                c.runoff,
                c.flood,
            ] {
                assert!((0.0..=1.0).contains(&v))
            }
        }
    }
}
