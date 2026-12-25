//! Engine-independent API 0.2 Phase 2A types, validation, and host bridge:
//! `weather-sky`, `vfx-render`, and `audio-3d`.
//!
//! All guest inputs are validated before any registry mutation or engine
//! command is staged. Committed commands are delivered to [`Phase2aHost`] on
//! transaction commit, and rolled back on trap or error.

use crate::modifiers::{BlendMode, LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::runtime::ScopeEvent;
use std::sync::{Arc, Mutex, PoisonError};

/// Target key in [`crate::modifiers::LayeredModifierRegistry`] for weather layers.
pub const TARGET_WEATHER_LAYER: &str = "weather.layer";
/// Target key in [`crate::modifiers::LayeredModifierRegistry`] for post-process layers.
pub const TARGET_POST_PROCESS_LAYER: &str = "post.layer";
/// Target key in [`crate::modifiers::LayeredModifierRegistry`] for music layers.
pub const TARGET_MUSIC_LAYER: &str = "music.layer";

pub const MAX_RGB_CHANNEL: f32 = 100.0;
pub const MAX_BEAM_SEGMENTS: u16 = 64;
pub const MAX_BURST_COUNT: u32 = 256;
pub const MAX_EMIT_RADIUS: f32 = 1e4;
pub const MAX_BONE_NAME_BYTES: usize = 128;
pub const MAX_ASSET_PATH_BYTES: usize = 256;
/// Maximum new `audio-3d` sounds a single mod may start in one frame.
pub const MAX_NEW_SOUNDS_PER_MOD_PER_FRAME: usize = 32;
/// Maximum stop-sound-fade duration in ms.
pub const MAX_STOP_FADE_MS: u32 = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    pub const fn to_array(self) -> [f32; 3] {
        [self.r, self.g, self.b]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PrecipitationKind {
    #[default]
    None,
    Rain,
    Snow,
    Ash,
    Sandstorm,
    RadStorm,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrecipitationSpec {
    pub kind: PrecipitationKind,
    pub density: f32,
    pub speed: f32,
    pub tint: Rgb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerMeta {
    pub name: LayerName,
    pub priority: i32,
    pub weight: f32,
    pub mode: BlendMode,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeatherLayerPatch {
    pub sky_zenith: Option<Rgb>,
    pub sky_horizon: Option<Rgb>,
    pub sky_lower: Option<Rgb>,
    pub sun_color: Option<Rgb>,
    pub sun_direction: Option<[f32; 3]>,
    pub ambient_color: Option<Rgb>,
    pub ambient_intensity: Option<f32>,
    pub directional_color: Option<Rgb>,
    pub directional_intensity: Option<f32>,
    pub rtgi_tint: Option<Rgb>,
    pub rtgi_bounce_multiplier: Option<f32>,
    pub fog_start: Option<f32>,
    pub fog_end: Option<f32>,
    pub fog_density: Option<f32>,
    pub fog_color: Option<Rgb>,
    pub cloud_speed: Option<f32>,
    pub cloud_coverage: Option<f32>,
    pub cloud_opacity: Option<f32>,
    pub cloud_tint: Option<Rgb>,
    pub wind_vector: Option<[f32; 3]>,
    pub wind_turbulence: Option<f32>,
    pub precipitation: Option<PrecipitationSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherStateSnapshot {
    pub current_weather_id: Option<u32>,
    pub outgoing_weather_id: Option<u32>,
    pub transition: f32,
    pub effective_wind: [f32; 3],
    pub effective_fog_start: f32,
    pub effective_fog_end: f32,
    pub effective_fog_density: f32,
    pub effective_cloud_coverage: f32,
    pub effective_precipitation: PrecipitationKind,
    pub is_interior: bool,
    pub is_underwater: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BeamAnchor {
    World([f32; 3]),
    Bone { actor: u32, bone: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum VfxAnchor {
    World([f32; 3]),
    Bone {
        actor: u32,
        bone: String,
        local_offset: [f32; 3],
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct BeamSpec {
    pub start: BeamAnchor,
    pub end: BeamAnchor,
    pub width: f32,
    pub color: Rgb,
    pub alpha: f32,
    pub sag: f32,
    pub segments: u16,
    pub emissive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LightKind {
    Point,
    Spot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightSpec {
    pub kind: LightKind,
    pub anchor: VfxAnchor,
    pub direction: Option<[f32; 3]>,
    pub color: Rgb,
    pub intensity: f32,
    pub radius: f32,
    pub inner_angle: f32,
    pub outer_angle: f32,
    pub casts_shadows: bool,
    pub flicker_amplitude: f32,
    pub flicker_hz: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParticleEmitterSpec {
    pub anchor: VfxAnchor,
    pub velocity: [f32; 3],
    pub spread_angle: f32,
    pub rate: f32,
    pub lifetime: f32,
    pub size_start: f32,
    pub size_end: f32,
    pub color_start: Rgb,
    pub color_end: Rgb,
    pub alpha: f32,
    pub gravity: f32,
    pub texture: Option<String>,
    pub burst_count: u32,
    pub additive: bool,
    pub emit_radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecalSpec {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub size: f32,
    pub rotation: f32,
    pub color: Rgb,
    pub alpha: f32,
    pub texture: String,
    pub lifetime_secs: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostProcessPatch {
    pub vignette_intensity: Option<f32>,
    pub chromatic_aberration: Option<f32>,
    pub radial_blur_intensity: Option<f32>,
    pub grade_tint: Option<Rgb>,
    pub saturation: Option<f32>,
    pub contrast: Option<f32>,
    pub night_vision_intensity: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshTransform {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshInstanceSpec {
    pub asset: String,
    pub transform: MeshTransform,
    pub tint: Option<Rgb>,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundSource {
    Asset(String),
    Form(u32),
    /// Normalized read-only game Data/BSA VFS audio path (never host filesystem).
    VfsPath(String),
}

/// Optional initial acoustic overrides passed to `audio-3d` extended play calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InitialAudioDecision {
    pub send: Option<f32>,
    pub no_reverb: bool,
    pub level_db: Option<f32>,
    pub muffle: Option<f32>,
    pub lowpass_hz: Option<f32>,
}

/// Optional metadata passed to `audio-3d` extended play calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaySoundOptions {
    pub category: Option<String>,
    pub initial_decision: Option<InitialAudioDecision>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicLayerSpec {
    pub name: LayerName,
    pub source: SoundSource,
    pub priority: i32,
    pub fade_secs: f32,
    pub loop_audio: bool,
    pub volume: f32,
}

/// Committed Phase 2A mutations delivered to [`Phase2aHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum Phase2aCommand {
    SetWeatherLayer {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        patch: Box<WeatherLayerPatch>,
    },
    ClearWeatherLayer {
        owner: OwnerScope,
        name: LayerName,
    },
    TriggerLightning {
        owner: OwnerScope,
        pos: [f32; 3],
        intensity: f32,
        color: Rgb,
    },
    DrawBeam {
        owner: OwnerScope,
        spec: BeamSpec,
    },
    SetRope {
        owner: OwnerScope,
        token: HandleToken,
        spec: BeamSpec,
    },
    SpawnLight {
        owner: OwnerScope,
        token: HandleToken,
        spec: LightSpec,
    },
    UpdateLight {
        owner: OwnerScope,
        token: HandleToken,
        spec: LightSpec,
    },
    SpawnParticleEmitter {
        owner: OwnerScope,
        token: HandleToken,
        spec: ParticleEmitterSpec,
    },
    UpdateParticleEmitter {
        owner: OwnerScope,
        token: HandleToken,
        spec: ParticleEmitterSpec,
    },
    BurstParticles {
        owner: OwnerScope,
        spec: ParticleEmitterSpec,
    },
    UpdateDecal {
        owner: OwnerScope,
        token: HandleToken,
        alpha: Option<f32>,
        scale: Option<f32>,
        position: Option<[f32; 3]>,
        rotation: Option<f32>,
    },
    SpawnDecal {
        owner: OwnerScope,
        token: HandleToken,
        spec: DecalSpec,
    },
    SetPostProcessLayer {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        patch: PostProcessPatch,
    },
    ClearPostProcessLayer {
        owner: OwnerScope,
        name: LayerName,
    },
    SpawnMeshInstance {
        owner: OwnerScope,
        token: HandleToken,
        spec: MeshInstanceSpec,
    },
    UpdateMeshInstance {
        owner: OwnerScope,
        token: HandleToken,
        transform: MeshTransform,
        visible: bool,
    },
    PlaySound2d {
        owner: OwnerScope,
        token: HandleToken,
        source: SoundSource,
        volume: f32,
        pitch: f32,
        category: Option<String>,
        initial_decision: Option<InitialAudioDecision>,
    },
    PlaySound3d {
        owner: OwnerScope,
        token: HandleToken,
        source: SoundSource,
        pos: [f32; 3],
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        category: Option<String>,
        initial_decision: Option<InitialAudioDecision>,
    },
    AttachSoundToRef {
        owner: OwnerScope,
        token: HandleToken,
        source: SoundSource,
        target: u32,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        loop_audio: bool,
        category: Option<String>,
        initial_decision: Option<InitialAudioDecision>,
    },
    UpdateSound {
        owner: OwnerScope,
        token: HandleToken,
        volume: f32,
        pitch: f32,
        pos: Option<[f32; 3]>,
    },
    SetMusicLayer {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: MusicLayerSpec,
    },
    ClearMusicLayer {
        owner: OwnerScope,
        name: LayerName,
    },
    StopSound {
        owner: OwnerScope,
        token: HandleToken,
    },
    StopSoundFade {
        owner: OwnerScope,
        token: HandleToken,
        fade_ms: u32,
    },
}

/// Single chronologically ordered Phase 2A action delivered to [`Phase2aHost`].
/// Keeping commands and scope clear/retire events in one ordered stream ensures
/// `mod_scope.clear_layer("x")` followed by `set_*_layer("x")` in the same
/// callback applies in exact call order instead of wiping the new layer.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase2aAction {
    Command(Phase2aCommand),
    Scope(ScopeEvent),
}

/// Engine bridge for Phase 2A (`weather-sky`, `vfx-render`, `audio-3d`).
pub trait Phase2aHost: Send + Sync {
    /// Current effective weather state snapshot.
    fn weather_state(&self) -> WeatherStateSnapshot {
        WeatherStateSnapshot::default()
    }

    /// Apply a committed Phase 2A command or scope event in chronological order.
    fn apply_action(&self, action: Phase2aAction);

    /// Whether an owned `audio-3d` sound handle is currently live/playing.
    fn is_sound_playing(&self, _owner: &OwnerScope, _token: HandleToken) -> bool {
        false
    }

    /// Drain transient handles (e.g. finished one-shot sounds or expired decals)
    /// that the engine has finished playing/despawning so the host can release
    /// them from [`OwnedHandleRegistry`] and recycle the per-mod handle quota.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

#[derive(Debug, Default)]
pub struct NullPhase2aHost;

impl Phase2aHost for NullPhase2aHost {
    fn apply_action(&self, _: Phase2aAction) {}
}

/// Recording adapter for unit and 2-way (Rust == Luau) parity tests.
#[derive(Clone, Debug, Default)]
pub struct RecordingPhase2aHost {
    state: Arc<Mutex<RecordingState>>,
}

#[derive(Debug, Default)]
struct RecordingState {
    weather: WeatherStateSnapshot,
    actions: Vec<Phase2aAction>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    live_sounds: std::collections::BTreeSet<(OwnerScope, HandleToken)>,
}

impl RecordingPhase2aHost {
    pub fn set_weather_state(&self, snapshot: WeatherStateSnapshot) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .weather = snapshot;
    }

    pub fn push_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn actions(&self) -> Vec<Phase2aAction> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn take_actions(&self) -> Vec<Phase2aAction> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .actions,
        )
    }

    pub fn commands(&self) -> Vec<Phase2aCommand> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .iter()
            .filter_map(|a| match a {
                Phase2aAction::Command(cmd) => Some(cmd.clone()),
                Phase2aAction::Scope(_) => None,
            })
            .collect()
    }

    pub fn take_commands(&self) -> Vec<Phase2aCommand> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        let mut rest = Vec::new();
        for action in std::mem::take(&mut guard.actions) {
            match action {
                Phase2aAction::Command(cmd) => out.push(cmd),
                other => rest.push(other),
            }
        }
        guard.actions = rest;
        out
    }

    pub fn take_scope_events(&self) -> Vec<ScopeEvent> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        let mut rest = Vec::new();
        for action in std::mem::take(&mut guard.actions) {
            match action {
                Phase2aAction::Scope(ev) => out.push(ev),
                other => rest.push(other),
            }
        }
        guard.actions = rest;
        out
    }
}

impl Phase2aHost for RecordingPhase2aHost {
    fn weather_state(&self) -> WeatherStateSnapshot {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .weather
    }

    fn apply_action(&self, action: Phase2aAction) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &action {
            Phase2aAction::Command(cmd) => match cmd {
                Phase2aCommand::PlaySound2d { owner, token, .. }
                | Phase2aCommand::PlaySound3d { owner, token, .. }
                | Phase2aCommand::AttachSoundToRef { owner, token, .. } => {
                    guard.live_sounds.insert((owner.clone(), *token));
                }
                Phase2aCommand::StopSound { owner, token }
                | Phase2aCommand::StopSoundFade { owner, token, .. } => {
                    guard.live_sounds.remove(&(owner.clone(), *token));
                }
                _ => {}
            },
            Phase2aAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                guard.live_sounds.retain(|(o, _)| o != owner);
            }
            Phase2aAction::Scope(ScopeEvent::HandlesReleased { owner, released }) => {
                for (token, _) in released {
                    guard.live_sounds.remove(&(owner.clone(), *token));
                }
            }
            Phase2aAction::Scope(_) => {}
        }
        guard.actions.push(action);
    }

    fn is_sound_playing(&self, owner: &OwnerScope, token: HandleToken) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .live_sounds
            .contains(&(owner.clone(), token))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }
}

// ---------------------------------------------------------------------------
// Strict validation (called before any registry mutation or engine command)
// ---------------------------------------------------------------------------

pub fn validate_finite(value: f32, field: &str) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{field} must be finite"));
    }
    Ok(())
}

pub fn validate_vec3(v: [f32; 3], field: &str) -> Result<(), String> {
    if !v.iter().all(|c| c.is_finite()) {
        return Err(format!("{field} must have finite components"));
    }
    Ok(())
}

pub fn validate_nonzero_vec3(v: [f32; 3], field: &str) -> Result<(), String> {
    validate_vec3(v, field)?;
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return Err(format!("{field} must be non-zero"));
    }
    Ok(())
}

pub fn validate_rgb(rgb: Rgb, field: &str) -> Result<(), String> {
    for (axis, v) in [("r", rgb.r), ("g", rgb.g), ("b", rgb.b)] {
        if !v.is_finite() || !(0.0..=MAX_RGB_CHANNEL).contains(&v) {
            return Err(format!(
                "{field}.{axis} must be finite and within [0.0, {MAX_RGB_CHANNEL}]"
            ));
        }
    }
    Ok(())
}

pub fn validate_unit(v: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(format!("{field} must be finite and within [0.0, 1.0]"));
    }
    Ok(())
}

pub fn validate_non_negative(v: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || v < 0.0 {
        return Err(format!("{field} must be finite and >= 0"));
    }
    Ok(())
}

pub fn validate_positive(v: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || v <= 0.0 {
        return Err(format!("{field} must be finite and > 0"));
    }
    Ok(())
}

pub fn validate_range(v: f32, min: f32, max: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || v < min || v > max {
        return Err(format!("{field} must be finite and within [{min}, {max}]"));
    }
    Ok(())
}

pub fn validate_positive_max(v: f32, max: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || v <= 0.0 || v > max {
        return Err(format!("{field} must be finite and within (0, {max}]"));
    }
    Ok(())
}

pub fn validate_vec3_max_mag(v: [f32; 3], max_mag: f32, field: &str) -> Result<(), String> {
    validate_vec3(v, field)?;
    let mag_sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let max_f64 = f64::from(max_mag);
    if !mag_sq.is_finite() || mag_sq > max_f64 * max_f64 {
        return Err(format!("{field} magnitude must be <= {max_mag}"));
    }
    Ok(())
}

pub fn validate_transform(t: MeshTransform) -> Result<(), String> {
    validate_vec3(t.translation, "transform.translation")?;
    if !t.rotation.iter().all(|c| c.is_finite()) {
        return Err("transform.rotation must be finite".into());
    }
    let norm_sq = t.rotation.iter().map(|c| c * c).sum::<f32>();
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return Err("transform.rotation must be non-zero".into());
    }
    validate_positive_max(t.scale, 100.0, "transform.scale")
}

/// Validates a package-confined relative asset path (`assets/...`) with strict
/// extension checking. Optionally permits `procedural:box|sphere|cylinder|plane`.
pub fn validate_asset_path(
    path: &str,
    allowed_extensions: &[&str],
    allow_procedural: bool,
    field: &str,
) -> Result<(), String> {
    if allow_procedural
        && matches!(
            path,
            "procedural:box" | "procedural:sphere" | "procedural:cylinder" | "procedural:plane"
        )
    {
        return Ok(());
    }
    if path.is_empty() || path.len() > MAX_ASSET_PATH_BYTES {
        return Err(format!(
            "{field} path must be 1..={MAX_ASSET_PATH_BYTES} bytes"
        ));
    }
    if path.contains([':', '\\']) {
        return Err(format!("{field} path must use forward slashes with no drive/scheme"));
    }
    let Some(rest) = path.strip_prefix("assets/") else {
        return Err(format!("{field} path must stay under assets/"));
    };
    if rest.is_empty() {
        return Err(format!("{field} path must name a file under assets/"));
    }
    for segment in rest.split('/') {
        if segment.is_empty()
            || matches!(segment, "." | "..")
            || segment.ends_with([' ', '.'])
            || segment
                .chars()
                .any(|c| c.is_control() || "<>\"|?*".contains(c))
        {
            return Err(format!("{field} path contains an invalid segment"));
        }
    }
    let lower = path.to_ascii_lowercase();
    if !allowed_extensions.iter().any(|ext| lower.ends_with(ext)) {
        return Err(format!(
            "{field} path must end with one of: {}",
            allowed_extensions.join(", ")
        ));
    }
    Ok(())
}

pub fn validate_weather_patch(patch: &WeatherLayerPatch) -> Result<(), String> {
    if let Some(c) = patch.sky_zenith {
        validate_rgb(c, "sky-zenith")?;
    }
    if let Some(c) = patch.sky_horizon {
        validate_rgb(c, "sky-horizon")?;
    }
    if let Some(c) = patch.sky_lower {
        validate_rgb(c, "sky-lower")?;
    }
    if let Some(c) = patch.sun_color {
        validate_rgb(c, "sun-color")?;
    }
    if let Some(d) = patch.sun_direction {
        validate_nonzero_vec3(d, "sun-direction")?;
    }
    if let Some(c) = patch.ambient_color {
        validate_rgb(c, "ambient-color")?;
    }
    if let Some(v) = patch.ambient_intensity {
        validate_non_negative(v, "ambient-intensity")?;
    }
    if let Some(c) = patch.directional_color {
        validate_rgb(c, "directional-color")?;
    }
    if let Some(v) = patch.directional_intensity {
        validate_non_negative(v, "directional-intensity")?;
    }
    if let Some(c) = patch.rtgi_tint {
        validate_rgb(c, "rtgi-tint")?;
    }
    if let Some(v) = patch.rtgi_bounce_multiplier {
        validate_non_negative(v, "rtgi-bounce-multiplier")?;
    }
    if let Some(v) = patch.fog_start {
        validate_non_negative(v, "fog-start")?;
    }
    if let Some(v) = patch.fog_end {
        validate_non_negative(v, "fog-end")?;
    }
    if let (Some(start), Some(end)) = (patch.fog_start, patch.fog_end) {
        if end < start {
            return Err("fog-end must be >= fog-start".into());
        }
    }
    if let Some(v) = patch.fog_density {
        validate_non_negative(v, "fog-density")?;
    }
    if let Some(c) = patch.fog_color {
        validate_rgb(c, "fog-color")?;
    }
    if let Some(v) = patch.cloud_speed {
        validate_non_negative(v, "cloud-speed")?;
    }
    if let Some(v) = patch.cloud_coverage {
        validate_unit(v, "cloud-coverage")?;
    }
    if let Some(v) = patch.cloud_opacity {
        validate_unit(v, "cloud-opacity")?;
    }
    if let Some(c) = patch.cloud_tint {
        validate_rgb(c, "cloud-tint")?;
    }
    if let Some(w) = patch.wind_vector {
        validate_vec3_max_mag(w, 5000.0, "wind-vector")?;
    }
    if let Some(v) = patch.wind_turbulence {
        validate_range(v, 0.0, 10.0, "wind-turbulence")?;
    }
    if let Some(p) = patch.precipitation {
        validate_range(p.density, 0.0, 10.0, "precipitation.density")?;
        validate_range(p.speed, 0.0, 10.0, "precipitation.speed")?;
        validate_rgb(p.tint, "precipitation.tint")?;
    }
    Ok(())
}

pub fn validate_beam_anchor(anchor: &BeamAnchor, field: &str) -> Result<(), String> {
    match anchor {
        BeamAnchor::World(p) => validate_vec3(*p, field),
        BeamAnchor::Bone { actor, bone } => {
            if *actor == 0 {
                return Err(format!("{field} bone actor ref-id must be non-zero"));
            }
            if bone.is_empty() || bone.len() > MAX_BONE_NAME_BYTES {
                return Err(format!(
                    "{field} bone name must be 1..={MAX_BONE_NAME_BYTES} bytes"
                ));
            }
            Ok(())
        }
    }
}

pub fn validate_vfx_anchor(anchor: &VfxAnchor, field: &str) -> Result<(), String> {
    match anchor {
        VfxAnchor::World(p) => validate_vec3(*p, field),
        VfxAnchor::Bone {
            actor,
            bone,
            local_offset,
        } => {
            if *actor == 0 {
                return Err(format!("{field} bone actor ref-id must be non-zero"));
            }
            if bone.is_empty() || bone.len() > MAX_BONE_NAME_BYTES {
                return Err(format!(
                    "{field} bone name must be 1..={MAX_BONE_NAME_BYTES} bytes"
                ));
            }
            validate_vec3_max_mag(*local_offset, 1e4, &format!("{field}.local-offset"))
        }
    }
}

pub fn validate_beam_spec(spec: &BeamSpec) -> Result<(), String> {
    validate_beam_anchor(&spec.start, "start")?;
    validate_beam_anchor(&spec.end, "end")?;
    validate_positive_max(spec.width, 1e5, "width")?;
    validate_rgb(spec.color, "color")?;
    validate_unit(spec.alpha, "alpha")?;
    validate_range(spec.sag, -1e5, 1e5, "sag")?;
    if !(1..=MAX_BEAM_SEGMENTS).contains(&spec.segments) {
        return Err(format!("segments must be in 1..={MAX_BEAM_SEGMENTS}"));
    }
    Ok(())
}

pub fn validate_light_spec(spec: &LightSpec) -> Result<(), String> {
    validate_vfx_anchor(&spec.anchor, "anchor")?;
    if let Some(dir) = spec.direction {
        validate_nonzero_vec3(dir, "direction")?;
    }
    validate_rgb(spec.color, "color")?;
    validate_range(spec.intensity, 0.0, 1e6, "intensity")?;
    validate_positive_max(spec.radius, 1e5, "radius")?;
    validate_range(spec.inner_angle, 0.0, std::f32::consts::FRAC_PI_2, "inner-angle")?;
    validate_range(spec.outer_angle, 0.0, std::f32::consts::FRAC_PI_2, "outer-angle")?;
    if spec.outer_angle < spec.inner_angle {
        return Err("outer-angle must be >= inner-angle".into());
    }
    validate_range(spec.flicker_amplitude, 0.0, 10.0, "flicker-amplitude")?;
    validate_range(spec.flicker_hz, 0.0, 120.0, "flicker-hz")?;
    Ok(())
}

pub fn validate_particle_spec(spec: &ParticleEmitterSpec, burst: bool) -> Result<(), String> {
    validate_vfx_anchor(&spec.anchor, "anchor")?;
    validate_vec3_max_mag(spec.velocity, 1e5, "velocity")?;
    if !spec.spread_angle.is_finite() || !(0.0..=std::f32::consts::PI).contains(&spec.spread_angle) {
        return Err("spread-angle must be finite and within [0.0, PI]".into());
    }
    validate_range(spec.rate, 0.0, 1000.0, "rate")?;
    validate_positive_max(spec.lifetime, 600.0, "lifetime")?;
    validate_positive_max(spec.size_start, 1e5, "size-start")?;
    validate_range(spec.size_end, 0.0, 1e5, "size-end")?;
    validate_rgb(spec.color_start, "color-start")?;
    validate_rgb(spec.color_end, "color-end")?;
    validate_unit(spec.alpha, "alpha")?;
    validate_range(spec.gravity, -1e4, 1e4, "gravity")?;
    validate_range(spec.emit_radius, 0.0, MAX_EMIT_RADIUS, "emit-radius")?;
    if let Some(tex) = &spec.texture {
        validate_asset_path(tex, &[".dds", ".png"], false, "texture")?;
    }
    if burst {
        if !(1..=MAX_BURST_COUNT).contains(&spec.burst_count) {
            return Err(format!("burst-count must be in 1..={MAX_BURST_COUNT}"));
        }
    } else if spec.burst_count > MAX_BURST_COUNT {
        return Err(format!("burst-count must be <= {MAX_BURST_COUNT}"));
    }
    Ok(())
}

pub fn validate_decal_spec(spec: &DecalSpec) -> Result<(), String> {
    validate_vec3(spec.position, "position")?;
    validate_nonzero_vec3(spec.normal, "normal")?;
    validate_positive_max(spec.size, 1e5, "size")?;
    validate_finite(spec.rotation, "rotation")?;
    validate_rgb(spec.color, "color")?;
    validate_unit(spec.alpha, "alpha")?;
    validate_asset_path(&spec.texture, &[".dds", ".png"], false, "texture")?;
    validate_range(spec.lifetime_secs, 0.0, 600.0, "lifetime-secs")?;
    Ok(())
}

pub fn validate_post_process_patch(patch: &PostProcessPatch) -> Result<(), String> {
    if let Some(v) = patch.vignette_intensity {
        validate_unit(v, "vignette-intensity")?;
    }
    if let Some(v) = patch.chromatic_aberration {
        validate_unit(v, "chromatic-aberration")?;
    }
    if let Some(v) = patch.radial_blur_intensity {
        validate_unit(v, "radial-blur-intensity")?;
    }
    if let Some(c) = patch.grade_tint {
        validate_rgb(c, "grade-tint")?;
    }
    if let Some(v) = patch.saturation {
        if !v.is_finite() || !(0.0..=4.0).contains(&v) {
            return Err("saturation must be finite and within [0.0, 4.0]".into());
        }
    }
    if let Some(v) = patch.contrast {
        if !v.is_finite() || !(0.0..=4.0).contains(&v) {
            return Err("contrast must be finite and within [0.0, 4.0]".into());
        }
    }
    if let Some(v) = patch.night_vision_intensity {
        validate_unit(v, "night-vision-intensity")?;
    }
    Ok(())
}

pub fn validate_mesh_instance_spec(spec: &MeshInstanceSpec) -> Result<(), String> {
    validate_asset_path(&spec.asset, &[".glb", ".gltf"], true, "asset")?;
    validate_transform(spec.transform)?;
    if let Some(tint) = spec.tint {
        validate_rgb(tint, "tint")?;
    }
    Ok(())
}

/// Validate a read-only game VFS audio path (`sound/...` or relative `.wav`/`.ogg`,
/// never host filesystem: rejects drive prefixes, leading slashes, `..`, NUL/control chars).
pub fn validate_vfs_sound_path(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.len() > MAX_ASSET_PATH_BYTES {
        return Err(format!(
            "vfs-path length must be 1..={MAX_ASSET_PATH_BYTES} bytes"
        ));
    }
    if raw.bytes().any(|b| b == 0 || b < 0x20 || b == b':') {
        return Err("vfs-path must not contain control characters or drive letters".into());
    }
    let normalized = raw.replace('/', "\\");
    if normalized.starts_with('\\') {
        return Err("vfs-path must be a relative game VFS path".into());
    }
    for segment in normalized.split('\\') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err("vfs-path must not contain empty, '.', or '..' segments".into());
        }
    }
    let lower = normalized.to_ascii_lowercase();
    if !(lower.ends_with(".wav") || lower.ends_with(".ogg")) {
        return Err("vfs-path must end with .wav or .ogg".into());
    }
    Ok(lower)
}

pub fn validate_sound_source(source: &SoundSource) -> Result<(), String> {
    match source {
        SoundSource::Asset(path) => validate_asset_path(path, &[".ogg", ".wav"], false, "source"),
        SoundSource::Form(id) => {
            if *id == 0 {
                return Err("sound form-id must be non-zero".into());
            }
            Ok(())
        }
        SoundSource::VfsPath(path) => validate_vfs_sound_path(path).map(|_| ()),
    }
}

pub fn validate_play_sound_options(opts: &PlaySoundOptions) -> Result<PlaySoundOptions, String> {
    let category = match &opts.category {
        Some(cat) => Some(crate::phase3_1_audio::validate_category(cat)?),
        None => None,
    };
    let initial_decision = match &opts.initial_decision {
        None => None,
        Some(dec) => {
            let check = |v: Option<f32>, min: f32, max: f32, name: &str| -> Result<Option<f32>, String> {
                match v {
                    None => Ok(None),
                    Some(x) if !x.is_finite() => Err(format!("{name} must be finite")),
                    Some(x) => Ok(Some(x.clamp(min, max))),
                }
            };
            Some(InitialAudioDecision {
                send: check(dec.send, 0.0, 1.0, "send")?,
                no_reverb: dec.no_reverb,
                level_db: check(
                    dec.level_db,
                    crate::phase3_1_audio::MIN_GAIN_DB,
                    crate::phase3_1_audio::MAX_GAIN_DB,
                    "level-db",
                )?,
                muffle: check(dec.muffle, 0.0, 1.0, "muffle")?,
                lowpass_hz: check(
                    dec.lowpass_hz,
                    crate::phase3_1_audio::MIN_LOWPASS_HZ,
                    crate::phase3_1_audio::MAX_LOWPASS_HZ,
                    "lowpass-hz",
                )?,
            })
        }
    };
    Ok(PlaySoundOptions {
        category,
        initial_decision,
    })
}

pub fn validate_volume_pitch(volume: f32, pitch: f32) -> Result<(), String> {
    if !volume.is_finite() || !(0.0..=4.0).contains(&volume) {
        return Err("volume must be finite and within [0.0, 4.0]".into());
    }
    if !pitch.is_finite() || !(0.1..=4.0).contains(&pitch) {
        return Err("pitch must be finite and within [0.1, 4.0]".into());
    }
    Ok(())
}

pub fn validate_distances(min_dist: f32, max_dist: f32) -> Result<(), String> {
    validate_range(min_dist, 0.0, 1e5, "min-dist")?;
    validate_range(max_dist, 0.0, 1e5, "max-dist")?;
    if max_dist < min_dist {
        return Err("max-dist must be >= min-dist".into());
    }
    Ok(())
}

pub fn validate_music_layer_spec(spec: &MusicLayerSpec) -> Result<(), String> {
    validate_sound_source(&spec.source)?;
    validate_range(spec.fade_secs, 0.0, 600.0, "fade-secs")?;
    if !spec.volume.is_finite() || !(0.0..=4.0).contains(&spec.volume) {
        return Err("volume must be finite and within [0.0, 4.0]".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_path_validation_confines_to_assets_and_extensions() {
        assert!(validate_asset_path("assets/audio/thunder.wav", &[".ogg", ".wav"], false, "source").is_ok());
        assert!(validate_asset_path("assets/audio/wind.OGG", &[".ogg", ".wav"], false, "source").is_ok());
        assert!(validate_asset_path("procedural:sphere", &[".nif"], true, "asset").is_ok());
        assert!(validate_asset_path("assets/meshes/prop.nif", &[".nif"], true, "asset").is_ok());
        assert!(validate_asset_path("assets/textures/mark.dds", &[".dds", ".png"], false, "tex").is_ok());

        for bad in [
            "",
            "../secret.wav",
            "assets/../secret.wav",
            "assets/audio\\bad.wav",
            "drive:/sound.wav",
            "audio/no_prefix.wav",
            "assets/audio/bad.mp3",
            "assets/audio/.wav.",
            "procedural:unknown",
        ] {
            assert!(
                validate_asset_path(bad, &[".ogg", ".wav"], true, "path").is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn numeric_bounds_reject_nan_and_out_of_range() {
        assert!(validate_rgb(Rgb::new(1.0, 0.5, 0.0), "c").is_ok());
        assert!(validate_rgb(Rgb::new(-0.1, 0.0, 0.0), "c").is_err());
        assert!(validate_rgb(Rgb::new(100.1, 0.0, 0.0), "c").is_err());
        assert!(validate_rgb(Rgb::new(f32::NAN, 0.0, 0.0), "c").is_err());
        assert!(validate_volume_pitch(1.0, 1.0).is_ok());
        assert!(validate_volume_pitch(4.5, 1.0).is_err());
        assert!(validate_volume_pitch(1.0, 0.05).is_err());
        assert!(validate_distances(10.0, 500.0).is_ok());
        assert!(validate_distances(500.0, 10.0).is_err());
        assert!(validate_distances(0.0, 1.1e5).is_err());

        // Explicit Phase 2A upper bounds
        assert!(validate_weather_patch(&WeatherLayerPatch {
            wind_vector: Some([6000.0, 0.0, 0.0]),
            ..Default::default()
        })
        .is_err());
        assert!(validate_weather_patch(&WeatherLayerPatch {
            wind_turbulence: Some(11.0),
            ..Default::default()
        })
        .is_err());
        assert!(validate_weather_patch(&WeatherLayerPatch {
            precipitation: Some(PrecipitationSpec {
                kind: PrecipitationKind::Rain,
                density: 11.0,
                speed: 1.0,
                tint: Rgb::new(1.0, 1.0, 1.0),
            }),
            ..Default::default()
        })
        .is_err());
        assert!(validate_weather_patch(&WeatherLayerPatch {
            precipitation: Some(PrecipitationSpec {
                kind: PrecipitationKind::Rain,
                density: 1.0,
                speed: 11.0,
                tint: Rgb::new(1.0, 1.0, 1.0),
            }),
            ..Default::default()
        })
        .is_err());
        assert!(validate_beam_spec(&BeamSpec {
            start: BeamAnchor::World([0.0; 3]),
            end: BeamAnchor::World([1.0, 0.0, 0.0]),
            width: 2e5,
            color: Rgb::new(1.0, 1.0, 1.0),
            alpha: 1.0,
            sag: 0.0,
            segments: 2,
            emissive: true,
        })
        .is_err());
        assert!(validate_light_spec(&LightSpec {
            kind: LightKind::Spot,
            anchor: VfxAnchor::World([0.0; 3]),
            direction: Some([0.0, 1.0, 0.0]),
            color: Rgb::new(1.0, 1.0, 1.0),
            intensity: 2e6,
            radius: 100.0,
            inner_angle: 0.2,
            outer_angle: 0.5,
            casts_shadows: false,
            flicker_amplitude: 0.0,
            flicker_hz: 0.0,
        })
        .is_err());
        assert!(validate_light_spec(&LightSpec {
            kind: LightKind::Spot,
            anchor: VfxAnchor::World([0.0; 3]),
            direction: Some([0.0, 1.0, 0.0]),
            color: Rgb::new(1.0, 1.0, 1.0),
            intensity: 100.0,
            radius: 100.0,
            inner_angle: 0.2,
            outer_angle: 2.0, // > FRAC_PI_2
            casts_shadows: false,
            flicker_amplitude: 0.0,
            flicker_hz: 0.0,
        })
        .is_err());
        assert!(validate_light_spec(&LightSpec {
            kind: LightKind::Point,
            anchor: VfxAnchor::World([0.0; 3]),
            direction: None,
            color: Rgb::new(1.0, 1.0, 1.0),
            intensity: 100.0,
            radius: 100.0,
            inner_angle: 0.0,
            outer_angle: 0.0,
            casts_shadows: false,
            flicker_amplitude: 0.5,
            flicker_hz: 150.0,
        })
        .is_err());
        assert!(validate_particle_spec(
            &ParticleEmitterSpec {
                anchor: VfxAnchor::World([0.0; 3]),
                velocity: [2e5, 0.0, 0.0],
                spread_angle: 0.5,
                rate: 10.0,
                lifetime: 1.0,
                size_start: 1.0,
                size_end: 2.0,
                color_start: Rgb::new(1.0, 1.0, 1.0),
                color_end: Rgb::new(1.0, 1.0, 1.0),
                alpha: 1.0,
                gravity: 0.0,
                texture: None,
                burst_count: 1,
                additive: false,
                emit_radius: 0.0,
            },
            true,
        )
        .is_err());
        // Negative or oversized emit-radius rejected cleanly.
        assert!(validate_particle_spec(
            &ParticleEmitterSpec {
                anchor: VfxAnchor::Bone {
                    actor: 0x14,
                    bone: "Weapon".into(),
                    local_offset: [0.0, 0.0, 10.0],
                },
                velocity: [0.0, 0.0, 20.0],
                spread_angle: 0.5,
                rate: 10.0,
                lifetime: 1.0,
                size_start: 1.0,
                size_end: 2.0,
                color_start: Rgb::new(1.0, 1.0, 1.0),
                color_end: Rgb::new(1.0, 1.0, 1.0),
                alpha: 1.0,
                gravity: 0.0,
                texture: None,
                burst_count: 0,
                additive: true,
                emit_radius: -1.0,
            },
            false,
        )
        .is_err());
        assert!(validate_vfx_anchor(
            &VfxAnchor::Bone {
                actor: 0,
                bone: "Weapon".into(),
                local_offset: [0.0; 3],
            },
            "anchor"
        )
        .is_err());
        assert!(validate_vfx_anchor(
            &VfxAnchor::Bone {
                actor: 0x14,
                bone: "Weapon".into(),
                local_offset: [0.0, 0.0, 5.0],
            },
            "anchor"
        )
        .is_ok());
        assert!(validate_transform(MeshTransform {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 150.0,
        })
        .is_err());
        assert!(validate_decal_spec(&DecalSpec {
            position: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            size: 10.0,
            rotation: 0.0,
            color: Rgb::new(1.0, 1.0, 1.0),
            alpha: 1.0,
            texture: "assets/textures/mark.png".into(),
            lifetime_secs: 700.0,
        })
        .is_err());
        assert!(validate_music_layer_spec(&MusicLayerSpec {
            name: LayerName::new("m").unwrap(),
            source: SoundSource::Asset("assets/audio/m.wav".into()),
            priority: 1,
            fade_secs: 700.0,
            loop_audio: true,
            volume: 1.0,
        })
        .is_err());

        // Package-local .glb and .gltf accepted; traversal & .fbx rejected cleanly.
        assert!(validate_mesh_instance_spec(&MeshInstanceSpec {
            asset: "assets/meshes/beacon.glb".into(),
            transform: MeshTransform {
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            tint: None,
            visible: true,
        })
        .is_ok());
        assert!(validate_mesh_instance_spec(&MeshInstanceSpec {
            asset: "assets/meshes/prop.gltf".into(),
            transform: MeshTransform {
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            tint: None,
            visible: true,
        })
        .is_ok());
        for bad_mesh in [
            "assets/../escape.glb",
            "assets/meshes/model.fbx",
            "drive:/meshes/model.glb",
            "meshes/outside_assets.glb",
        ] {
            assert!(
                validate_mesh_instance_spec(&MeshInstanceSpec {
                    asset: bad_mesh.into(),
                    transform: MeshTransform {
                        translation: [0.0; 3],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                    },
                    tint: None,
                    visible: true,
                })
                .is_err(),
                "expected rejection for {bad_mesh:?}"
            );
        }
    }
}
