use super::{SurfaceWeatherLayer, SurfaceWeatherSample, WaterImpulse};
use bevy::prelude::Resource;

#[derive(Resource, Clone, Default)]
pub struct SurfaceWeatherBridge(pub(super) fnv_codemod::surface_weather::SurfaceWeather);

impl SurfaceWeatherBridge {
    /// Reset spatial history on a successful restore, including older saves
    /// which have no weather hook. A rejected load leaves the epoch unchanged.
    pub fn session_epoch(script: Option<&crate::script::ScriptState>) -> Option<u64> {
        script?.rt.as_ref().map(|rt| rt.session_epoch)
    }
    pub fn layers(&self) -> Vec<SurfaceWeatherLayer> {
        self.0.layers()
    }
    pub fn advance(&self, dt: f32) {
        self.0.advance(dt);
    }
    pub fn drain_impulses(&self) -> Vec<WaterImpulse> {
        self.0.drain_impulses()
    }
    pub fn set_samples(
        &self,
        origin: [f32; 2],
        spacing: f32,
        width: usize,
        samples: Vec<SurfaceWeatherSample>,
    ) -> bool {
        self.0.set_samples(origin, spacing, width, samples)
    }
}
