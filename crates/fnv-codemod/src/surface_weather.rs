//! [design] Session-local surface inputs and engine-published XY sample grid.
use crate::modifiers::OwnerScope;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SurfaceWeatherLayer {
    #[serde(skip)]
    pub owner: String,
    pub name: String,
    pub wetness: Option<f32>,
    pub rain: Option<f32>,
    pub height_influence: Option<f32>,
    pub diffuse_influence: Option<f32>,
    pub pooling: Option<f32>,
    pub accumulation: Option<f32>,
    pub evaporation: Option<f32>,
    pub absorption: Option<f32>,
    pub drainage: Option<f32>,
    pub snow: Option<f32>,
    pub dust: Option<f32>,
    pub mask_influence: Option<f32>,
    /// [design] Eight rows of eight hexadecimal attenuation values, south to north.
    pub mask: Option<String>,
    pub flood: Option<bool>,
    pub wind: Option<[f32; 2]>,
    pub center: Option<[f32; 2]>,
    pub radius: Option<f32>,
    pub velocity: Option<[f32; 2]>,
    pub material: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WaterImpulse {
    pub position: [f32; 3],
    pub radius: f32,
    pub strength: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceWeatherSample {
    pub wetness: f32,
    pub pool: f32,
    pub rain: f32,
    pub exposure: f32,
    pub mud: f32,
    pub snow: f32,
    pub dust: f32,
    pub runoff: f32,
    pub flood: f32,
    pub track: f32,
    pub wind: [f32; 2],
}

impl SurfaceWeatherSample {
    fn values(self) -> [f32; 12] {
        [
            self.wetness,
            self.pool,
            self.rain,
            self.exposure,
            self.mud,
            self.snow,
            self.dust,
            self.runoff,
            self.flood,
            self.track,
            self.wind[0],
            self.wind[1],
        ]
    }
}

fn key(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn position<const N: usize>(p: [f32; N]) -> bool {
    p.into_iter().all(|v| v.abs() <= 1e7)
}
fn radius(v: f32) -> bool {
    v > 0. && v <= 1e6
}
impl SurfaceWeatherLayer {
    fn valid(&self) -> bool {
        key(&self.name)
            && self.mask.as_deref().is_none_or(|m| {
                self.center.is_some() && m.len() == 64 && m.bytes().all(|n| n.is_ascii_hexdigit())
            })
            && self.material.as_deref().is_none_or(key)
            && [
                self.wetness,
                self.rain,
                self.height_influence,
                self.diffuse_influence,
                self.pooling,
                self.accumulation,
                self.evaporation,
                self.absorption,
                self.drainage,
                self.snow,
                self.dust,
                self.mask_influence,
            ]
            .into_iter()
            .flatten()
            .all(|v| (0.0..=1.0).contains(&v))
            && self.center.is_some() == self.radius.is_some()
            && (self.velocity.is_none() || self.center.is_some())
            && self.center.is_none_or(position)
            && self.radius.is_none_or(radius)
            && [self.wind, self.velocity]
                .into_iter()
                .flatten()
                .flatten()
                .all(|v| v.abs() <= 10000.)
    }
}

#[derive(Default)]
struct Grid {
    origin: [f32; 2],
    spacing: f32,
    width: usize,
    samples: Vec<SurfaceWeatherSample>,
}
impl Grid {
    fn sample(&self, p: [f32; 2]) -> Option<SurfaceWeatherSample> {
        if self.samples.is_empty() {
            return None;
        }
        let [x, y] = std::array::from_fn(|i| ((p[i] - self.origin[i]) / self.spacing).round());
        if x < 0.
            || y < 0.
            || x >= self.width as f32
            || y >= (self.samples.len() / self.width) as f32
        {
            return None;
        }
        self.samples
            .get(y as usize * self.width + x as usize)
            .copied()
    }
}

type Layers = BTreeMap<String, SurfaceWeatherLayer>;
#[derive(Default)]
struct State {
    layers: BTreeMap<OwnerScope, Layers>,
    impulses: Vec<(OwnerScope, WaterImpulse)>,
    grid: Grid,
}
#[derive(Default)]
pub(crate) struct Pending {
    layers: Option<Layers>,
    impulses: Vec<WaterImpulse>,
}

#[derive(Clone, Default)]
pub struct SurfaceWeather(Arc<Mutex<State>>);
impl SurfaceWeather {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn layers(&self) -> Vec<SurfaceWeatherLayer> {
        self.state()
            .layers
            .values()
            .flat_map(|m| m.values().cloned())
            .collect()
    }
    pub fn advance(&self, dt: f32) {
        if !dt.is_finite() || dt <= 0. {
            return;
        }
        for layer in self
            .state()
            .layers
            .values_mut()
            .flat_map(|m| m.values_mut())
        {
            if let (Some(center), Some(v)) = (&mut layer.center, layer.velocity) {
                for i in 0..2 {
                    center[i] = (center[i] + v[i] * dt).clamp(-1e7, 1e7);
                }
            }
        }
    }
    pub fn drain_impulses(&self) -> Vec<WaterImpulse> {
        self.state().impulses.drain(..).map(|(_, v)| v).collect()
    }
    pub fn set_samples(
        &self,
        origin: [f32; 2],
        spacing: f32,
        width: usize,
        samples: Vec<SurfaceWeatherSample>,
    ) -> bool {
        if samples.is_empty() {
            self.state().grid = Grid::default();
            return true;
        }
        if width == 0
            || !samples.len().is_multiple_of(width)
            || samples.len() > 65536
            || !position(origin)
            || !spacing.is_finite()
            || spacing <= 0.
            || !samples
                .iter()
                .all(|s| s.values().into_iter().all(f32::is_finite))
        {
            return false;
        }
        self.state().grid = Grid {
            origin,
            spacing,
            width,
            samples,
        };
        true
    }
    pub(crate) fn retire(&self, owner: &OwnerScope) {
        let mut state = self.state();
        state.layers.remove(owner);
        state.impulses.retain(|(o, _)| o != owner);
    }
    pub(crate) fn commit(&self, owner: &OwnerScope, pending: Pending) {
        if pending.layers.is_none() && pending.impulses.is_empty() {
            return;
        }
        let mut state = self.state();
        if let Some(layers) = pending.layers {
            if layers.is_empty() {
                state.layers.remove(owner);
            } else {
                state.layers.insert(owner.clone(), layers);
            }
        }
        state
            .impulses
            .extend(pending.impulses.into_iter().map(|i| (owner.clone(), i)));
    }
    pub(crate) fn request(
        &self,
        owner: &OwnerScope,
        pending: &mut Pending,
        op: &str,
        bytes: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        let invalid = "invalid surface weather request";
        match op {
            "available" if bytes.is_empty() => {}
            "sample" => {
                let p = serde_json::from_slice::<[f32; 2]>(bytes).map_err(|_| invalid)?;
                if !position(p) {
                    return Err(invalid);
                }
                let Some(s) = self.state().grid.sample(p) else {
                    return Ok(Vec::new());
                };
                return Ok(s.values().map(|v| v.to_string()).join(",").into_bytes());
            }
            "impulse" => {
                let i = serde_json::from_slice::<WaterImpulse>(bytes).map_err(|_| invalid)?;
                if !position(i.position) || !radius(i.radius) || !(0.0..=1.0).contains(&i.strength)
                {
                    return Err(invalid);
                }
                if pending.impulses.len()
                    + self
                        .state()
                        .impulses
                        .iter()
                        .filter(|(o, _)| o == owner)
                        .count()
                    >= 64
                {
                    return Err("water impulse limit");
                }
                pending.impulses.push(i);
            }
            "set" | "clear" => {
                let layers = pending.layers.get_or_insert_with(|| {
                    self.state().layers.get(owner).cloned().unwrap_or_default()
                });
                if op == "clear" {
                    let name = std::str::from_utf8(bytes).map_err(|_| invalid)?;
                    if !key(name) {
                        return Err(invalid);
                    }
                    layers.remove(name);
                } else {
                    let mut layer = serde_json::from_slice::<SurfaceWeatherLayer>(bytes)
                        .map_err(|_| invalid)?;
                    if !layer.valid() {
                        return Err(invalid);
                    }
                    if layers.len() >= 16 && !layers.contains_key(&layer.name) {
                        return Err("surface layer limit");
                    }
                    layer.owner = owner.mod_id.to_string();
                    layers.insert(layer.name.clone(), layer);
                }
            }
            _ => return Err(invalid),
        }
        Ok(b"ok".to_vec())
    }
}
