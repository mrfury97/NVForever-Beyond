//! The state `nvse_traits` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use std::sync::atomic::{AtomicU64, Ordering};
use fnv_sim::FormId;
use std::collections::HashMap;

/// The session's trait changes: (form, function family, trait or colour slot) -> value.
#[derive(Debug)]
pub struct TraitState {
    pub values: HashMap<(FormId, u8, i64), f64>,
    pub sources: HashMap<FormId, String>,
    pub ism: HashMap<(FormId, i64), u32>,
    /// Unique per-`Game` instance identity so renderer caches never reuse session trait
    /// state across a restored or recreated `Game`.
    pub instance_id: u64,
    /// Monotonic revision bumped whenever `SetImageSpaceTrait` (`0..=32`) or
    /// `SetWorldspaceImagespace` changes an active image-space override
    /// (`SetCellImageSpace` applies on next cell load and does not bump this revision).
    pub image_space_revision: u64,
    /// Monotonic revision bumped whenever `SetWeatherTraitNumeric` changes a weather fog
    /// trait (`15..=20`: day/night near/far/power).
    pub weather_fog_revision: u64,
    /// Monotonic revision bumped whenever `SetWeatherRGBColor`,
    /// `SetWeatherImageSpaceMod`, or `SetWeatherTransitionTimeOverride` changes a live
    /// weather visual override.
    pub weather_visual_revision: u64,
    /// Monotonic revision bumped whenever a sound's source file (`sources`) or one of its
    /// numeric traits (`SOUND` values) is set: the sound sync rebuilds only when it moved
    /// (#9315).
    pub sound_revision: u64,
}

impl Default for TraitState {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            sources: HashMap::new(),
            ism: HashMap::new(),
            instance_id: NEXT_TRAIT_STATE_ID.fetch_add(1, Ordering::Relaxed),
            image_space_revision: 0,
            weather_fog_revision: 0,
            weather_visual_revision: 0,
            sound_revision: 0,
        }
    }
}

impl TraitState {
    /// A session override for an active image-space modifier's renderer consumer.
    pub fn image_modifier_override(&self, form: FormId, trait_id: i64) -> Option<f64> {
        self.values.get(&(form, IMAD, trait_id)).copied()
    }

    /// Record a live change to an `IMGS` trait (`SetImageSpaceTrait`) or worldspace
    /// image-space assignment (`SetWorldspaceImagespace`).
    pub fn note_image_space_change(&mut self) {
        self.image_space_revision = self.image_space_revision.wrapping_add(1);
    }

    /// Record a live change to a weather fog trait (`15..=20`).
    pub fn note_weather_fog_change(&mut self) {
        self.weather_fog_revision = self.weather_fog_revision.wrapping_add(1);
    }

    /// Record a live change to a weather RGB colour (`SetWeatherRGBColor`), weather
    /// image-space adapter (`SetWeatherImageSpaceMod`), or weather transition override
    /// (`SetWeatherTransitionTimeOverride`).
    pub fn note_weather_visual_change(&mut self) {
        self.weather_visual_revision = self.weather_visual_revision.wrapping_add(1);
    }
}

pub const IMAD: u8 = 4;

pub static NEXT_TRAIT_STATE_ID: AtomicU64 = AtomicU64::new(1);
