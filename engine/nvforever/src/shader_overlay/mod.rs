//! Vegas-Shaders-style floating in-game shader overlay (`O` key).
//!
//! Keeps the 3D world running live while freeing the cursor and capturing gameplay input
//! via [`nvf_play::bindings::OverlayCapture`]. Persists custom tuning in `<EngineHome>\ShaderSettings.toml`
//! without touching `NVForever.ini`.

pub mod config;
pub mod skin;
mod ui;

use crate::aerial::AerialTuning;
use crate::bend_shadows::BendTuning;
use crate::cloud_archetypes::CloudArchetypeTuning;
use crate::distant_lights::DistantLightsTuning;
use crate::fog::FogTuning;
use crate::graphics::Graphics;
use crate::grass::GrassTuning;
use crate::haze::HazeTuning;
use crate::heat_haze::HeatHazeTuning;
use crate::light_shadows::LightShadowTuning;
use crate::medium_air_demand::AirStrengthSetting;
use crate::medium_air_local::AirLocalTuning;
use crate::night_sky::NightSkyTuning;
use crate::pbr_dof::PbrDofTuning;
use crate::physical_celestial::PhysicalCelestialTuning;
use crate::physical_ibl::PhysicalIblTuning;
use crate::post::PostTuning;
use crate::shafts::ShaftsTuning;
use crate::sky::SkyTuning;
use crate::ssao::AoTuning;
use crate::ssgi::SsgiTuning;
use crate::taa::TaaTuning;
use crate::terrain::TerrainTuning;
use crate::tone_presets::{TonePreset, TonePresets};
use crate::volumetric_clouds_tune::CloudTune;
use crate::water::WaterTuning;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;
use config::{ShaderConfig, VisualPresetConfig};
use nvf_play::bindings::{KeyboardCapture, OverlayCapture};
use nvf_play::console::Console;
use nvf_play::main_menu::MainMenu;
use nvf_play::menu::ActiveMenu;
use nvf_play::pause::Paused;
use std::collections::HashMap;
use ui::ToggleKey;

pub(super) const FONT_BYTES: &[u8] = include_bytes!("ProggyClean.ttf");

#[derive(Resource, Default, Clone)]
pub struct ShaderOverlayFont(pub Option<Handle<Font>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderId {
    Atmosphere,
    Lighting,
    Surfaces,
    Post,
    Tools,
}

impl FolderId {
    pub const ALL: [Self; 5] = [Self::Atmosphere, Self::Lighting, Self::Surfaces, Self::Post, Self::Tools];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Atmosphere => "Atmosphere",
            Self::Lighting => "Lighting",
            Self::Surfaces => "Surfaces",
            Self::Post => "Post",
            Self::Tools => "Tools",
        }
    }

    pub fn pages(self) -> &'static [PageId] {
        match self {
            Self::Atmosphere => &[PageId::Sky, PageId::Clouds, PageId::Fog, PageId::VolumetricLight],
            Self::Lighting => &[PageId::Shadows, PageId::Indirect, PageId::FlashlightSkin, PageId::TimeOfDay],
            Self::Surfaces => &[PageId::WaterMisc, PageId::Terrain, PageId::Grass],
            Self::Post => &[PageId::Tonemapping, PageId::GlowBloom, PageId::DepthOfField, PageId::Display],
            Self::Tools => &[PageId::Status, PageId::Profiler, PageId::DebugViews, PageId::Environment],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    Sky,
    Clouds,
    Fog,
    VolumetricLight,
    Shadows,
    Indirect,
    FlashlightSkin,
    TimeOfDay,
    WaterMisc,
    Terrain,
    Grass,
    Tonemapping,
    GlowBloom,
    DepthOfField,
    Display,
    Status,
    Profiler,
    DebugViews,
    Environment,
}

impl PageId {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sky => "Sky & Celestial",
            Self::Clouds => "Volumetric Clouds",
            Self::Fog => "Fog & Haze",
            Self::VolumetricLight => "Volumetric Light",
            Self::Shadows => "Shadows",
            Self::Indirect => "Indirect & RTGI",
            Self::FlashlightSkin => "Flashlight & Skin",
            Self::TimeOfDay => "Time of Day",
            Self::WaterMisc => "Reflections & Water",
            Self::Terrain => "Terrain",
            Self::Grass => "Grass",
            Self::Tonemapping => "Tonemapping",
            Self::GlowBloom => "Bloom & Post",
            Self::DepthOfField => "Depth of Field",
            Self::Display => "Display & Detail",
            Self::Status => "Status / Overview",
            Self::Profiler => "GPU / CPU Profiler",
            Self::DebugViews => "Debug Views",
            Self::Environment => "Environment",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Sky => "Controls sky brightness/saturation, physical IBL, Physical Sun & Moon optics, night stars, and physical PBR mode.",
            Self::Clouds => "Controls procedural volumetric clouds, quality level, cloud height, and terrain/world cloud shadows.",
            Self::Fog => "Tunes outdoor fog density/power scaling, preset fog density, aerial perspective, desert haze, and heat shimmer.",
            Self::VolumetricLight => "Adjusts atmospheric air scattering strength, volumetric local lights, and sun shafts.",
            Self::Shadows => "Configures Bend wave-parallel screen-space contact shadows, sun cascades, PCSS, interior sun suppression, and ALCS lamp shadows.",
            Self::Indirect => "Controls GTAO ambient occlusion, SSGI bounce lighting, and upstream ray-traced bounce light & lamp shadows.",
            Self::FlashlightSkin => "Configures deferred PBR tactical flashlight, live G-Buffer Burley Skin SSS, and legacy forward SSS.",
            Self::TimeOfDay => "Day, sunrise/sunset, night, and interior multipliers for direct light, sky IBL, ambient, and AO.",
            Self::WaterMisc => "Controls universal PBR SSR, authored reflections & SSR reach, planar/SSR water, caustics, and screen-space wetness/puddles.",
            Self::Terrain => "Configures terrain height blending, anti-tiling, mesh-terrain blend, and parallax occlusion mapping depth/contrast/shadows.",
            Self::Grass => "Controls live grass density, grid spacing (iMinGrassSize), wind sway, and fade distance.",
            Self::Tonemapping => "Selects visual presets, A/B compare, live tonemapper curve, global grading, and Shadows/Midtones/Highlights.",
            Self::GlowBloom => "Configures HDR bloom, halation, warmth, vignette, film grain, eye adaptation, and CAS sharpening.",
            Self::DepthOfField => "AAA physically based thin-lens Depth of Field: autofocus, polygonal/anamorphic bokeh, HDR scatter, temporal stability, and gameplay masks.",
            Self::Display => "Configures anti-aliasing, upscalers (FSR, DLSS, SGSR 2, Bilinear), textures, world detail, and distant night glows.",
            Self::Status => "Live runtime diagnostics for Physical PBR, G-Buffer VRAM & consumers, Bend SSS hook, GPU Grass, weather, and config path.",
            Self::Profiler => "Live CPU Main/Render/Wait frame split and GPU pass timestamps (zero overhead while closed).",
            Self::DebugViews => "Exclusive switcher for all shader diagnostic visualizers; picking one clears all others.",
            Self::Environment => "Session-only game clock scrubber, freeze-clock toggle, and live weather selector (never saved).",
        }
    }

    pub fn primary_switch(self) -> Option<GfxBoolKey> {
        match self {
            Self::Clouds => Some(GfxBoolKey::VolumetricClouds),
            Self::Shadows => Some(GfxBoolKey::ScreenSpaceShadows),
            Self::VolumetricLight => Some(GfxBoolKey::VolumetricLight),
            _ => None,
        }
    }

    pub fn from_env(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sky" => Some(Self::Sky),
            "clouds" | "volumetric_clouds" => Some(Self::Clouds),
            "fog" => Some(Self::Fog),
            "volumetric" | "volumetric_light" | "air" => Some(Self::VolumetricLight),
            "shadows" | "bend" | "bend_sss" | "bend_shadows" => Some(Self::Shadows),
            "indirect" | "ao" | "rtgi" => Some(Self::Indirect),
            "flashlight" | "skin" | "skin_sss" | "sss" | "flashlight_skin" => Some(Self::FlashlightSkin),
            "tod" | "time_of_day" | "lighting" => Some(Self::TimeOfDay),
            "water" | "water_misc" | "reflections" | "wetness" | "ssr" => Some(Self::WaterMisc),
            "terrain" => Some(Self::Terrain),
            "grass" | "foliage" => Some(Self::Grass),
            "tonemap" | "tonemapping" => Some(Self::Tonemapping),
            "bloom" | "glow" | "glow_bloom" | "post" => Some(Self::GlowBloom),
            "dof" | "depth_of_field" | "pbr_dof" => Some(Self::DepthOfField),
            "display" | "upscaling" | "aa" | "detail" => Some(Self::Display),
            "status" | "overview" => Some(Self::Status),
            "profiler" | "perf" => Some(Self::Profiler),
            "debug" | "debug_views" | "debugviews" => Some(Self::DebugViews),
            "env" | "environment" | "weather" => Some(Self::Environment),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuDrop {
    File,
    View,
    Help,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DragMode {
    #[default]
    None,
    MoveWindow { grab_dx: f32, grab_dy: f32 },
    ResizeWindow { start_w: f32, start_h: f32, start_cursor: Vec2 },
    SplitSidebar { start_w: f32, start_cursor_x: f32 },
}

/// Programmatic UI command queue used by `live_studio` (Phase L3) to inspect and drive the
/// Vegas Shader (`O`) overlay without fragile hardware mouse/keyboard injection.
#[derive(Debug, Clone)]
pub(crate) enum StudioUiAction {
    Open { page: Option<String> },
    Close,
    Tree,
    Search { text: String },
    Click { label: Option<String>, x: Option<f32>, y: Option<f32>, dir: i8 },
    Set { label: String, value: serde_json::Value },
}

#[derive(Resource, Default)]
pub(crate) struct StudioUiBridge {
    pub request: Option<StudioUiAction>,
    pub response: Option<Result<serde_json::Value, String>>,
}

pub(crate) fn debug_view_index(cfg: &ShaderConfig) -> usize {
    ui::debug_view_index(cfg)
}

pub(crate) fn apply_debug_view_index(cfg: &mut ShaderConfig, idx: usize) {
    ui::apply_debug_view_index(cfg, idx);
}

pub(crate) fn debug_view_name(idx: usize) -> String {
    ui::debug_view_name(idx)
}

pub(crate) fn debug_view_by_name(name: &str) -> Option<usize> {
    let raw = name.trim();
    if let Ok(idx) = raw.parse::<usize>() {
        return (idx < ui::DEBUG_VIEW_COUNT).then_some(idx);
    }
    let norm = raw.to_ascii_lowercase().replace(['-', ' '], "_");
    if let Some(rest) = norm.strip_prefix("debug:") {
        if let Ok(idx) = rest.parse::<usize>() {
            return (idx < ui::DEBUG_VIEW_COUNT).then_some(idx);
        }
    }
    match norm.as_str() {
        "final" | "off" | "none" | "default" => Some(0),
        "bend" | "bend_sss" | "bend_shadows" | "sss_sun" => Some(1),
        "ao" | "gtao" | "ssao" => Some(2),
        "ssgi" => Some(3),
        "heat_haze" | "heat" => Some(4),
        "dof_signed_coc" | "dof_coc" | "dof_1" => Some(5),
        "dof_near_coc" | "dof_2" => Some(6),
        "dof_far_coc" | "dof_3" => Some(7),
        "dof_focus" | "dof_4" => Some(8),
        "dof_depth" | "dof_5" => Some(9),
        "dof_tile" | "dof_6" => Some(10),
        "dof_blur" | "dof_7" => Some(11),
        "dof_aperture" | "dof_8" => Some(12),
        "dof_temporal" | "dof_9" => Some(13),
        "dof_disocclusion" | "dof_10" => Some(14),
        "dof_hdr" | "dof_11" => Some(15),
        "dof_split" | "dof_12" => Some(16),
        "ssr" | "ssr_pbr" | "reflections" => Some(17),
        "wetness" | "puddles" => Some(18),
        "normal" | "normals" | "gbuf_normal" => Some(19),
        "roughness" | "gbuf_roughness" => Some(20),
        "albedo" | "base_color" | "gbuf_albedo" => Some(21),
        "metallic" | "metal" | "gbuf_metallic" => Some(22),
        "flags" | "material_flags" | "gbuf_flags" => Some(23),
        "bounce" | "bounce_kind" | "gbuf_bounce" => Some(24),
        "mark" | "reflection_mark" | "gbuf_mark" => Some(25),
        "weight" | "reflection_weight" | "gbuf_weight" => Some(26),
        "skin_sss" | "skin" => Some(27),
        "flashlight" | "flashlight_deferred" => Some(28),
        "skylighting" | "sky_vis" | "world_sky_vis" => Some(29),
        "rain_occ" | "roof_occ" | "rain_occlusion" => Some(30),
        _ => None,
    }
}

/// Update any `[section] key = value` (including dotted nested sections like
/// `visual_preset.lighting.day`) inside `ShaderConfig` via its canonical TOML round-trip,
/// ensuring identical clamping, schema validation, and legacy key migration as disk loads.
/// Rejects unknown section/key typos that neither exist in canonical TOML nor match a legacy alias.
pub(crate) fn set_setting_toml(
    cfg: &mut ShaderConfig,
    section: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let sec = section.trim();
    let k = key.trim();
    if sec.is_empty() || k.is_empty() {
        return Err("section and key must be non-empty".to_string());
    }
    let sec_parts: Vec<&str> = sec.split('.').map(str::trim).filter(|s| !s.is_empty()).collect();
    if sec_parts.is_empty() {
        return Err("section must contain at least one path segment".to_string());
    }
    let mut doc: toml::Value = toml::Value::Table(
        toml::from_str::<toml::Table>(&cfg.to_toml())
            .map_err(|e| format!("serialize ShaderConfig TOML failed: {e}"))?,
    );
    let toml_val = json_to_toml_value(value)?;

    // Check whether (sec_parts, k) exists in the canonical serialized TOML before mutating.
    let mut cursor: Option<&toml::Value> = Some(&doc);
    for seg in &sec_parts {
        cursor = cursor.and_then(|v| v.get(*seg));
    }
    let exists_in_canonical = cursor.and_then(|v| v.get(k)).is_some();

    // Navigate / create nested tables for mutation (allows legacy aliases to migrate too).
    let mut mut_tbl = doc
        .as_table_mut()
        .ok_or_else(|| "ShaderConfig root is not a TOML table".to_string())?;
    for seg in &sec_parts {
        mut_tbl = mut_tbl
            .entry((*seg).to_string())
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
            .as_table_mut()
            .ok_or_else(|| format!("section [{sec}] segment `{seg}` is not a TOML table"))?;
    }
    mut_tbl.insert(k.to_string(), toml_val);

    let updated_toml = toml::to_string(&doc)
        .map_err(|e| format!("encode updated TOML failed: {e}"))?;
    let parsed = ShaderConfig::from_toml(&updated_toml)?;
    if !exists_in_canonical && parsed == *cfg {
        return Err(format!("unknown setting [{sec}].{k}"));
    }
    *cfg = parsed;
    // Re-read normalized value after clamping.
    let norm_doc = toml::Value::Table(
        toml::from_str::<toml::Table>(&cfg.to_toml())
            .map_err(|e| format!("re-serialize normalized TOML failed: {e}"))?,
    );
    let mut norm_cur: Option<&toml::Value> = Some(&norm_doc);
    for seg in &sec_parts {
        norm_cur = norm_cur.and_then(|v| v.get(*seg));
    }
    let norm = norm_cur
        .and_then(|s| s.get(k))
        .map(toml_to_json_value)
        .unwrap_or_else(|| value.clone());
    Ok(norm)
}

fn json_to_toml_value(v: &serde_json::Value) -> Result<toml::Value, String> {
    match v {
        serde_json::Value::Bool(b) => Ok(toml::Value::Boolean(*b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(toml::Value::Integer(i))
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err("non-finite float value".to_string());
                }
                Ok(toml::Value::Float(f))
            } else {
                Err(format!("unsupported numeric value: {n}"))
            }
        }
        serde_json::Value::String(s) => {
            // Allow stringified bools/numbers for convenient CLI/tool callers.
            let t = s.trim();
            if t.eq_ignore_ascii_case("true") {
                return Ok(toml::Value::Boolean(true));
            }
            if t.eq_ignore_ascii_case("false") {
                return Ok(toml::Value::Boolean(false));
            }
            if let Ok(i) = t.parse::<i64>() {
                return Ok(toml::Value::Integer(i));
            }
            if let Ok(f) = t.parse::<f64>() {
                if f.is_finite() {
                    return Ok(toml::Value::Float(f));
                }
            }
            Ok(toml::Value::String(s.clone()))
        }
        _ => Err(format!("unsupported setting value type: {v}")),
    }
}

pub(crate) fn toml_to_json_value(v: &toml::Value) -> serde_json::Value {
    match v {
        toml::Value::String(s) => serde_json::Value::String(s.clone()),
        toml::Value::Integer(i) => serde_json::json!(i),
        toml::Value::Float(f) => serde_json::json!(f),
        toml::Value::Boolean(b) => serde_json::Value::Bool(*b),
        toml::Value::Datetime(d) => serde_json::Value::String(d.to_string()),
        toml::Value::Array(arr) => serde_json::Value::Array(arr.iter().map(toml_to_json_value).collect()),
        toml::Value::Table(tbl) => {
            let mut m = serde_json::Map::new();
            for (k, val) in tbl {
                m.insert(k.clone(), toml_to_json_value(val));
            }
            serde_json::Value::Object(m)
        }
    }
}

/// Session-only environment overrides (never written to `ShaderSettings.toml` or `NVForever.ini`).
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct EnvironmentControl {
    pub freeze_clock: bool,
    pub frozen_hour: f32,
    pub selected_weather: Option<u32>,
}

#[derive(Resource)]
pub struct ShaderOverlayState {
    pub open: bool,
    /// Keeps `OverlayCapture(true)` through the closing frame so `Escape` closes the overlay
    /// without opening the pause menu on the same frame.
    pub closed_this_frame: bool,
    pub active_page: PageId,
    pub collapsed_folders: [bool; 5],
    pub search: String,
    pub search_focused: bool,
    pub export_name: String,
    pub export_name_focused: bool,
    pub config: ShaderConfig,
    pub saved_config: ShaderConfig,
    pub session_snapshot: ShaderConfig,
    pub snapshot_taken: bool,
    pub ini_dirty: bool,
    pub env_bend_debug_override: bool,
    pub synced_initial_preset: bool,
    pub status_line: String,
    pub fps: f32,
    pub frame_ms: f32,
    pub fps_accum_secs: f32,
    pub fps_accum_frames: u32,
    pub win_x: f32,
    pub win_y: f32,
    pub win_w: f32,
    pub win_h: f32,
    pub open_dropdown: Option<MenuDrop>,
    pub drag: DragMode,
    toggle_slides: HashMap<ToggleKey, f32>,
}

impl Default for ShaderOverlayState {
    fn default() -> Self {
        Self {
            open: false,
            closed_this_frame: false,
            active_page: PageId::Shadows,
            collapsed_folders: [false; 5],
            search: String::new(),
            search_focused: false,
            export_name: "Overlay Custom".into(),
            export_name_focused: false,
            config: ShaderConfig::default(),
            saved_config: ShaderConfig::default(),
            session_snapshot: ShaderConfig::default(),
            snapshot_taken: false,
            ini_dirty: false,
            env_bend_debug_override: false,
            synced_initial_preset: false,
            status_line: "Ready - O toggle | Esc close | ShaderSettings.toml".into(),
            fps: 0.0,
            frame_ms: 0.0,
            fps_accum_secs: 0.0,
            fps_accum_frames: 0,
            win_x: 32.0,
            win_y: 28.0,
            win_w: 960.0,
            win_h: 620.0,
            open_dropdown: None,
            drag: DragMode::None,
            toggle_slides: HashMap::new(),
        }
    }
}

impl ShaderOverlayState {
    pub(crate) fn config_for_save(&self) -> ShaderConfig {
        let mut cfg = self.config.clone();
        if self.env_bend_debug_override {
            cfg.bend_sss.debug_view = self.saved_config.bend_sss.debug_view;
        }
        cfg
    }

    pub fn dirty(&self) -> bool {
        if self.ini_dirty {
            return true;
        }
        if !self.env_bend_debug_override {
            self.config != self.saved_config
        } else {
            self.config_for_save() != self.saved_config
        }
    }

    pub fn active_skin(&self) -> &'static skin::SkinDef {
        skin::skin_by_name(&self.config.style.skin)
    }

    pub fn palette(&self) -> skin::Palette {
        skin::Palette::from_skin(self.active_skin())
    }

    pub fn page_dirty(&self, page: PageId) -> bool {
        let vp = &self.config.visual_preset;
        let svp = &self.saved_config.visual_preset;
        match page {
            PageId::Sky => {
                self.config.sky != self.saved_config.sky
                    || (vp.sky_saturation - svp.sky_saturation).abs() > 1e-4
                    || self.config.physical_ibl != self.saved_config.physical_ibl
                    || self.config.night_sky != self.saved_config.night_sky
                    || self.config.physical_celestial != self.saved_config.physical_celestial
            }
            PageId::Clouds => {
                let mut clouds = self.config.clouds;
                clouds.shadow_strength = self.saved_config.clouds.shadow_strength;
                clouds != self.saved_config.clouds
            }
            PageId::Fog => {
                self.config.fog != self.saved_config.fog
                    || (vp.fog_density - svp.fog_density).abs() > 1e-4
                    || (vp.haze_density - svp.haze_density).abs() > 1e-4
                    || self.config.aerial != self.saved_config.aerial
                    || self.config.haze != self.saved_config.haze
                    || self.config.heat_haze != self.saved_config.heat_haze
            }
            PageId::VolumetricLight => {
                (vp.shafts_strength - svp.shafts_strength).abs() > 1e-4
                    || self.config.shafts != self.saved_config.shafts
                    || self.config.air_local != self.saved_config.air_local
            }
            PageId::Shadows => {
                let mut bend = self.config.bend_sss;
                bend.debug_view = self.saved_config.bend_sss.debug_view;
                bend != self.saved_config.bend_sss
                    || self.config.light_shadows != self.saved_config.light_shadows
                    || (self.config.clouds.shadow_strength - self.saved_config.clouds.shadow_strength).abs() > 1e-4
                    || (self.config.skylighting.micro_shadow_strength - self.saved_config.skylighting.micro_shadow_strength).abs() > 1e-4
            }
            PageId::Indirect => {
                let mut sky_l = self.config.skylighting;
                sky_l.debug_mode = self.saved_config.skylighting.debug_mode;
                sky_l.micro_shadow_strength = self.saved_config.skylighting.micro_shadow_strength;
                self.config.ao != self.saved_config.ao
                    || self.config.ssgi != self.saved_config.ssgi
                    || sky_l != self.saved_config.skylighting
            }
            PageId::FlashlightSkin => {
                self.config.flashlight_deferred != self.saved_config.flashlight_deferred
                    || self.config.skin_sss != self.saved_config.skin_sss
            }
            PageId::TimeOfDay => vp.lighting != svp.lighting,
            PageId::WaterMisc => {
                self.config.ssr_pbr != self.saved_config.ssr_pbr
                    || self.config.water != self.saved_config.water
                    || self.config.wetness != self.saved_config.wetness
            }
            PageId::Terrain => {
                self.config.terrain != self.saved_config.terrain
                    || self.config.materials != self.saved_config.materials
            }
            PageId::Grass => self.config.grass != self.saved_config.grass,
            PageId::Tonemapping => vp.is_tonemapping_dirty(svp),
            PageId::GlowBloom => {
                vp.is_stage2_post_dirty(svp)
                    || self.config.post_extra != self.saved_config.post_extra
                    || self.config.taa != self.saved_config.taa
            }
            PageId::DepthOfField => self.config.depth_of_field != self.saved_config.depth_of_field,
            PageId::Display => self.config.distant_lights != self.saved_config.distant_lights,
            PageId::DebugViews => {
                !self.env_bend_debug_override
                    && ui::debug_view_index(&self.config) != ui::debug_view_index(&self.saved_config)
            }
            PageId::Status | PageId::Profiler | PageId::Environment => false,
        }
    }

    pub fn folder_dirty(&self, folder: FolderId) -> bool {
        folder.pages().iter().any(|&p| self.page_dirty(p))
    }

    pub fn set_open(&mut self, open: bool) {
        if open && !self.snapshot_taken {
            self.session_snapshot = self.config.clone();
            self.snapshot_taken = true;
        }
        if !open && self.open {
            self.closed_this_frame = true;
            self.search_focused = false;
            self.export_name_focused = false;
            self.open_dropdown = None;
            self.drag = DragMode::None;
        }
        self.open = open;
    }

    pub fn reset_page(&mut self, air_strength: Option<&mut AirStrengthSetting>) {
        let def = ShaderConfig::default();
        match self.active_page {
            PageId::Sky => {
                self.config.sky = def.sky;
                self.config.visual_preset.sky_saturation = def.visual_preset.sky_saturation;
                self.config.physical_ibl = def.physical_ibl;
                self.config.night_sky = def.night_sky;
                self.config.physical_celestial = def.physical_celestial;
            }
            PageId::Clouds => {
                let keep_shadow = self.config.clouds.shadow_strength;
                self.config.clouds = def.clouds;
                self.config.clouds.shadow_strength = keep_shadow;
            }
            PageId::Fog => {
                self.config.fog = def.fog;
                self.config.visual_preset.fog_density = def.visual_preset.fog_density;
                self.config.visual_preset.haze_density = def.visual_preset.haze_density;
                self.config.aerial = def.aerial;
                self.config.haze = def.haze;
                self.config.heat_haze = def.heat_haze;
            }
            PageId::VolumetricLight => {
                if let Some(air) = air_strength {
                    if *air != AirStrengthSetting::default() {
                        self.ini_dirty = true;
                    }
                    *air = AirStrengthSetting::default();
                }
                self.config.visual_preset.shafts_strength = def.visual_preset.shafts_strength;
                self.config.shafts = def.shafts;
                self.config.air_local = def.air_local;
            }
            PageId::Shadows => {
                let keep_debug = self.config.bend_sss.debug_view;
                self.config.bend_sss = def.bend_sss;
                self.config.bend_sss.debug_view = keep_debug;
                self.config.light_shadows = def.light_shadows;
                self.config.clouds.shadow_strength = def.clouds.shadow_strength;
                self.config.skylighting.micro_shadow_strength = def.skylighting.micro_shadow_strength;
            }
            PageId::Indirect => {
                let keep_debug = self.config.skylighting.debug_mode;
                let keep_micro = self.config.skylighting.micro_shadow_strength;
                self.config.ao = def.ao;
                self.config.ssgi = def.ssgi;
                self.config.skylighting = def.skylighting;
                self.config.skylighting.debug_mode = keep_debug;
                self.config.skylighting.micro_shadow_strength = keep_micro;
            }
            PageId::FlashlightSkin => {
                self.config.flashlight_deferred = def.flashlight_deferred;
                self.config.skin_sss = def.skin_sss;
            }
            PageId::TimeOfDay => self.config.visual_preset.lighting = def.visual_preset.lighting,
            PageId::WaterMisc => {
                self.config.ssr_pbr = def.ssr_pbr;
                self.config.water = def.water;
                self.config.wetness = def.wetness;
            }
            PageId::Terrain => {
                self.config.terrain = def.terrain;
                self.config.materials = def.materials;
            }
            PageId::Grass => self.config.grass = def.grass,
            PageId::Tonemapping => {
                self.config.tonemapping = def.tonemapping;
                let vp = &mut self.config.visual_preset;
                let dvp = &def.visual_preset;
                vp.enabled = dvp.enabled;
                vp.fidelity_stage = dvp.fidelity_stage;
                vp.daylight_tint = dvp.daylight_tint;
                vp.curve = dvp.curve.clone();
                vp.exposure = dvp.exposure;
                vp.contrast = dvp.contrast;
                vp.highlights = dvp.highlights;
                vp.temperature = dvp.temperature;
                vp.tint = dvp.tint;
                vp.post_saturation = dvp.post_saturation;
                vp.shadows = dvp.shadows;
                vp.midtones = dvp.midtones;
                vp.highlights_section = dvp.highlights_section;
                vp.lut_file = dvp.lut_file.clone();
                vp.lut_strength = dvp.lut_strength;
            }
            PageId::GlowBloom => {
                let vp = &mut self.config.visual_preset;
                let dvp = &def.visual_preset;
                vp.bloom_intensity = dvp.bloom_intensity;
                vp.bloom_threshold = dvp.bloom_threshold;
                vp.bloom_halation = dvp.bloom_halation;
                vp.sharpening = dvp.sharpening;
                vp.warmth = dvp.warmth;
                vp.vignette = dvp.vignette;
                vp.film_grain = dvp.film_grain;
                vp.adapt_ev_bias = dvp.adapt_ev_bias;
                vp.adapt_speed = dvp.adapt_speed;
                self.config.post_extra = def.post_extra;
                self.config.taa = def.taa;
            }
            PageId::DepthOfField => self.config.depth_of_field = def.depth_of_field,
            PageId::Display => self.config.distant_lights = def.distant_lights,
            PageId::DebugViews => {
                ui::apply_debug_view_index(&mut self.config, 0);
                self.env_bend_debug_override = false;
            }
            PageId::Status | PageId::Profiler | PageId::Environment => return,
        }
        self.status_line = format!("Reset {} values to defaults", self.active_page.label());
    }

    pub fn reset_all(&mut self, air_strength: Option<&mut AirStrengthSetting>) {
        let def = ShaderConfig::default();
        self.config.sky = def.sky;
        self.config.skylighting = def.skylighting;
        self.config.materials = def.materials;
        self.config.physical_celestial = def.physical_celestial;
        self.config.clouds = def.clouds;
        self.config.fog = def.fog;
        self.config.bend_sss = def.bend_sss;
        self.config.ao = def.ao;
        self.config.ssgi = def.ssgi;
        self.config.ssr_pbr = def.ssr_pbr;
        self.config.wetness = def.wetness;
        self.config.skin_sss = def.skin_sss;
        self.config.flashlight_deferred = def.flashlight_deferred;
        self.config.surface_debug = def.surface_debug;
        self.config.aerial = def.aerial;
        self.config.haze = def.haze;
        self.config.heat_haze = def.heat_haze;
        self.config.shafts = def.shafts;
        self.config.physical_ibl = def.physical_ibl;
        self.config.night_sky = def.night_sky;
        self.config.light_shadows = def.light_shadows;
        self.config.distant_lights = def.distant_lights;
        self.config.post_extra = def.post_extra;
        self.config.taa = def.taa;
        self.config.water = def.water;
        self.config.grass = def.grass;
        self.config.air_local = def.air_local;
        self.config.terrain = def.terrain;
        self.config.tonemapping = def.tonemapping;
        self.config.visual_preset = def.visual_preset;
        self.config.depth_of_field = def.depth_of_field;
        self.env_bend_debug_override = false;
        if let Some(air) = air_strength {
            if *air != AirStrengthSetting::default() {
                self.ini_dirty = true;
            }
            *air = AirStrengthSetting::default();
        }
        self.status_line = "Reset all shader overlay values to defaults".into();
    }
}

pub(crate) fn apply_bend_env_overrides_with(
    cfg: &mut ShaderConfig,
    saved_cfg: &mut ShaderConfig,
    found_file: bool,
    world_bend: Option<BendTuning>,
    var: impl Fn(&str) -> Option<String>,
) -> bool {
    if !found_file {
        if let Some(bend) = world_bend {
            let b: config::BendSssConfig = bend.into();
            cfg.bend_sss = b;
            saved_cfg.bend_sss = b;
            saved_cfg.bend_sss.debug_view = false;
        }
    }
    if let Some(v) = var("NVF_PLAY_DEBUG_BEND_SAMPLES").and_then(|s| s.trim().parse::<u32>().ok()) {
        cfg.bend_sss.sample_multiplier = v;
        saved_cfg.bend_sss.sample_multiplier = v;
    }
    if let Some(v) = var("NVF_PLAY_DEBUG_BEND_THICKNESS").and_then(|s| s.trim().parse::<f32>().ok()) {
        cfg.bend_sss.surface_thickness = v;
        saved_cfg.bend_sss.surface_thickness = v;
    }
    if let Some(v) = var("NVF_PLAY_DEBUG_BEND_BILINEAR").and_then(|s| s.trim().parse::<f32>().ok()) {
        cfg.bend_sss.bilinear_threshold = v;
        saved_cfg.bend_sss.bilinear_threshold = v;
    }
    if let Some(v) = var("NVF_PLAY_DEBUG_BEND_CONTRAST").and_then(|s| s.trim().parse::<f32>().ok()) {
        cfg.bend_sss.shadow_contrast = v;
        saved_cfg.bend_sss.shadow_contrast = v;
    }
    let env_debug = var("NVF_PLAY_DEBUG_BEND_SHADOWS")
        .is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"));
    if env_debug {
        cfg.bend_sss.debug_view = true;
    } else if !found_file && world_bend.is_some_and(|b| b.debug_view) {
        saved_cfg.bend_sss.debug_view = cfg.bend_sss.debug_view;
    }
    cfg.clamp_all();
    saved_cfg.clamp_all();
    env_debug
}

pub struct ShaderOverlayPlugin;

impl Plugin for ShaderOverlayPlugin {
    fn build(&self, app: &mut App) {
        let (mut cfg, found_file, load_err) = config::load_from_disk();
        let mut saved_cfg = cfg.clone();
        // Preserve any NVF_PLAY_DEBUG_BEND_* env overrides even when ShaderSettings.toml exists.
        let world_bend = if !found_file {
            Some(
                app.world()
                    .get_resource::<BendTuning>()
                    .copied()
                    .unwrap_or_else(BendTuning::from_env),
            )
        } else {
            None
        };
        let env_bend_debug_override = apply_bend_env_overrides_with(
            &mut cfg,
            &mut saved_cfg,
            found_file,
            world_bend,
            |k| std::env::var(k).ok(),
        );
        if let Ok(skin_env) = std::env::var("NVF_SHADER_OVERLAY_SKIN") {
            let trimmed = skin_env.trim();
            if !trimmed.is_empty() {
                let norm = skin::skin_by_name(trimmed).name.to_string();
                cfg.style.skin = norm.clone();
                saved_cfg.style.skin = norm;
            }
        }
        cfg.clamp_all();
        saved_cfg.clamp_all();

        let open_at_start = std::env::var("NVF_SHADER_OVERLAY_OPEN")
            .ok()
            .is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"));
        let start_page = std::env::var("NVF_SHADER_OVERLAY_PAGE")
            .ok()
            .and_then(|v| PageId::from_env(&v))
            .unwrap_or(PageId::Shadows);

        // Preserve CLI --grass-density / --grass-min-size when ShaderSettings.toml leaves them default.
        let def_grass = config::GrassConfigOverlay::default();
        if let Some(gc) = app.world().get_resource::<crate::grass::GrassConfig>() {
            if (cfg.grass.density_scale - def_grass.density_scale).abs() < 1e-4
                && (gc.generate.density_scale - def_grass.density_scale).abs() >= 1e-4
            {
                cfg.grass.density_scale = gc.generate.density_scale;
            }
            if (cfg.grass.min_size - def_grass.min_size).abs() < 1e-4
                && (gc.generate.min_size - def_grass.min_size).abs() >= 1e-4
            {
                cfg.grass.min_size = gc.generate.min_size;
            }
        }
        if let Some(v) = std::env::var("NVF_GRASS_DENSITY")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            cfg.grass.density_scale = v;
        }
        if let Some(v) = std::env::var("NVF_GRASS_MIN_SIZE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            cfg.grass.min_size = v;
        }
        if let Ok(v) = std::env::var("NVF_GRASS_THIN") {
            let s = v.trim();
            if s == "0" || s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("off") {
                cfg.grass.distance_thinning = false;
            } else if s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on") {
                cfg.grass.distance_thinning = true;
            }
        }
        if let Some(v) = std::env::var("NVF_GRASS_THIN_STRENGTH")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            cfg.grass.thin_strength = v;
        }
        if let Ok(v) = std::env::var("NVF_GRASS_HIZ") {
            let s = v.trim();
            if s == "0" || s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("off") {
                cfg.grass.hiz_cull = false;
            } else if s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on") {
                cfg.grass.hiz_cull = true;
            }
        }
        if let Ok(v) = std::env::var("NVF_GRASS_SHADOWS") {
            let s = v.trim();
            if s == "0" || s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("off") {
                cfg.grass.cast_shadows = false;
            } else if s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on") {
                cfg.grass.cast_shadows = true;
            }
        }
        cfg.grass.clamp_all();
        saved_cfg.grass = cfg.grass;
        if let Some(mut gc) = app.world_mut().get_resource_mut::<crate::grass::GrassConfig>() {
            gc.generate.density_scale = cfg.grass.density_scale;
            gc.generate.min_size = cfg.grass.min_size;
        }
        let mut state = ShaderOverlayState {
            config: cfg.clone(),
            saved_config: saved_cfg,
            session_snapshot: cfg,
            snapshot_taken: open_at_start,
            open: open_at_start,
            active_page: start_page,
            env_bend_debug_override,
            ..default()
        };
        if let Some(err) = load_err {
            warn!("shader overlay: {err}");
            state.status_line = err;
        } else if found_file {
            info!("shader overlay: loaded ShaderSettings.toml");
            state.status_line = "Loaded ShaderSettings.toml".into();
        }

        let bend_tuning: BendTuning = state.config.bend_sss.into();
        let fog_tuning: FogTuning = state.config.fog.into();
        let sky_tuning: SkyTuning = state.config.sky.into();
        let skylighting_tuning: crate::skylighting::SkylightingTuning =
            state.config.live_skylight(false);
        let cloud_shadow_tuning: crate::cloud_shadows::CloudShadowTuning = state.config.clouds.to_shadow_tuning();
        let ssgi_tuning: SsgiTuning = state.config.ssgi.into();
        let ao_tuning: AoTuning = state.config.live_ao(false);
        let aerial_tuning: AerialTuning = state.config.aerial.into();
        let haze_tuning: HazeTuning = state.config.haze.into();
        let heat_haze_tuning: HeatHazeTuning = state.config.heat_haze.into();
        let shafts_tuning: ShaftsTuning = state.config.shafts.into();
        let physical_ibl_tuning: PhysicalIblTuning = state.config.physical_ibl.into();
        let night_sky_tuning: NightSkyTuning = state.config.night_sky.into();
        let physical_celestial_tuning: PhysicalCelestialTuning = state.config.physical_celestial.into();
        let light_shadow_tuning: LightShadowTuning = state.config.light_shadows.into();
        let distant_lights_tuning: DistantLightsTuning = state.config.distant_lights.into();
        let post_tuning: PostTuning = state.config.post_extra.into();
        let taa_tuning: TaaTuning = state.config.taa.into();
        let water_tuning: WaterTuning = state.config.water.into();
        let grass_tuning: GrassTuning = state.config.grass.into();
        let cloud_arch_tuning: CloudArchetypeTuning = state.config.clouds.to_archetype_tuning();
        let air_local_tuning: AirLocalTuning = state.config.air_local.into();
        let terrain_tuning: TerrainTuning = state.config.terrain.into();
        let dof_tuning: PbrDofTuning = state.config.depth_of_field.into();

        app.init_resource::<OverlayCapture>()
            .init_resource::<ShaderOverlayFont>()
            .init_resource::<EnvironmentControl>()
            .insert_resource(state)
            .insert_resource(bend_tuning)
            .insert_resource(fog_tuning)
            .insert_resource(sky_tuning)
            .insert_resource(skylighting_tuning)
            .insert_resource(cloud_shadow_tuning)
            .insert_resource(ssgi_tuning)
            .insert_resource(ao_tuning)
            .insert_resource(aerial_tuning)
            .insert_resource(haze_tuning)
            .insert_resource(heat_haze_tuning)
            .insert_resource(shafts_tuning)
            .insert_resource(physical_ibl_tuning)
            .insert_resource(night_sky_tuning)
            .insert_resource(physical_celestial_tuning)
            .insert_resource(light_shadow_tuning)
            .insert_resource(distant_lights_tuning)
            .insert_resource(post_tuning)
            .insert_resource(taa_tuning)
            .insert_resource(water_tuning)
            .insert_resource(grass_tuning)
            .insert_resource(cloud_arch_tuning)
            .insert_resource(air_local_tuning)
            .insert_resource(terrain_tuning)
            .insert_resource(dof_tuning)
            .init_resource::<StudioUiBridge>()
            .add_systems(Startup, load_overlay_font)
            .add_systems(
                PreUpdate,
                handle_hotkeys
                    .after(bevy::input::InputSystems)
                    .before(nvf_play::PlaySet::Input),
            )
            .add_systems(
                Update,
                (update_fps_stats, ui::update_overlay_ui, ui::process_studio_ui, sync_live_tuning_a, sync_live_tuning_b)
                    .chain()
                    .before(crate::imagespace::update_grade)
                    .before(crate::sky::update_sky),
            );
    }
}

fn load_overlay_font(
    fonts: Option<ResMut<Assets<Font>>>,
    mut font_res: ResMut<ShaderOverlayFont>,
) {
    if font_res.0.is_none() {
        if let Some(mut assets) = fonts {
            font_res.0 = Some(assets.add(bevy::text::Font::from_bytes(FONT_BYTES.to_vec())));
        }
    }
}

type OverlayMenuFlags<'w> = (
    Option<Res<'w, MainMenu>>,
    Option<Res<'w, Console>>,
    Option<Res<'w, Paused>>,
    Option<Res<'w, ActiveMenu>>,
    Option<Res<'w, KeyboardCapture>>,
);

#[allow(clippy::too_many_arguments)]
fn handle_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: MessageReader<KeyboardInput>,
    mut state: ResMut<ShaderOverlayState>,
    probe_open: Option<Res<crate::deep_probe::DeepProbeOpen>>,
    mut capture: ResMut<OverlayCapture>,
    menu_flags: OverlayMenuFlags<'_>,
) {
    state.closed_this_frame = false;
    let probe_holds = probe_open.as_deref().is_some_and(|p| p.0);
    let (main_menu, console, paused, active_menu, external_kb) = menu_flags;
    let blocked_by_game_ui = main_menu.is_some_and(|m| m.open)
        || console.is_some_and(|c| c.open)
        || paused.is_some_and(|p| p.0)
        || active_menu.is_some_and(|a| a.0.is_some())
        || external_kb.is_some_and(|k| k.0);

    if blocked_by_game_ui {
        if state.open {
            state.set_open(false);
        }
        capture.set_if_neq(OverlayCapture(probe_holds));
        typed.clear();
        return;
    }

    if state.open && (state.search_focused || state.export_name_focused) {
        let editing_export = state.export_name_focused && !state.search_focused;
        for ev in typed.read() {
            if ev.state != ButtonState::Pressed {
                continue;
            }
            match &ev.logical_key {
                Key::Escape => {
                    if editing_export {
                        state.export_name_focused = false;
                    } else {
                        if !state.search.is_empty() {
                            state.search.clear();
                        }
                        state.search_focused = false;
                    }
                }
                Key::Enter => {
                    state.search_focused = false;
                    state.export_name_focused = false;
                }
                Key::Backspace => {
                    if editing_export {
                        state.export_name.pop();
                    } else {
                        state.search.pop();
                    }
                }
                Key::Space => {
                    let target = if editing_export { &mut state.export_name } else { &mut state.search };
                    if target.len() < 48 {
                        target.push(' ');
                    }
                }
                _ => {
                    if let Some(txt) = &ev.text {
                        let target = if editing_export { &mut state.export_name } else { &mut state.search };
                        for ch in txt.chars() {
                            if !ch.is_control() && target.len() < 48 {
                                target.push(ch);
                            }
                        }
                    }
                }
            }
        }
    } else {
        typed.clear();
        let mods = keys.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ]);
        if !mods && keys.just_pressed(KeyCode::KeyO) {
            let next = !state.open;
            state.set_open(next);
        } else if state.open && keys.just_pressed(KeyCode::Escape) {
            if state.open_dropdown.is_some() {
                state.open_dropdown = None;
            } else {
                state.set_open(false);
            }
        }
    }

    capture.set_if_neq(OverlayCapture(state.open || state.closed_this_frame || probe_holds));
}

fn update_fps_stats(time: Res<Time<Real>>, mut state: ResMut<ShaderOverlayState>) {
    if !state.open {
        state.fps_accum_secs = 0.0;
        state.fps_accum_frames = 0;
        return;
    }
    state.fps_accum_secs += time.delta_secs();
    state.fps_accum_frames += 1;
    if state.fps_accum_secs >= 0.25 {
        let frames = state.fps_accum_frames.max(1) as f32;
        state.frame_ms = (state.fps_accum_secs / frames) * 1000.0;
        state.fps = frames / state.fps_accum_secs.max(1e-5);
        state.fps_accum_secs = 0.0;
        state.fps_accum_frames = 0;
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_live_tuning_a(
    mut state: ResMut<ShaderOverlayState>,
    mut bend: ResMut<BendTuning>,
    mut fog: ResMut<FogTuning>,
    mut sky: ResMut<SkyTuning>,
    mut ssgi: ResMut<SsgiTuning>,
    mut ao: ResMut<AoTuning>,
    mut dof: ResMut<PbrDofTuning>,
    mut cloud_tune: Option<ResMut<CloudTune>>,
    mut presets: Option<ResMut<TonePresets>>,
    mut profiler_demand: Option<ResMut<crate::perf_overlay::ProfilerDemand>>,
) {
    if let Some(ref mut demand) = profiler_demand {
        demand.set_if_neq(crate::perf_overlay::ProfilerDemand(
            state.open && state.active_page == PageId::Profiler,
        ));
    }
    if !state.synced_initial_preset {
        if let Some(ref tp) = presets {
            state.synced_initial_preset = true;
            if !state.config.visual_preset.enabled
                && state.config.visual_preset == VisualPresetConfig::default()
            {
                let base = VisualPresetConfig::from_tone_preset(tp.selected_preset_ref());
                state.config.visual_preset = base.clone();
                state.saved_config.visual_preset = base.clone();
                state.session_snapshot.visual_preset = base;
            }
        }
    }
    bend.set_if_neq(state.config.bend_sss.into());
    fog.set_if_neq(state.config.fog.into());
    sky.set_if_neq(state.config.sky.into());
    ssgi.set_if_neq(state.config.ssgi.into());
    ao.set_if_neq(state.config.live_ao(presets.as_deref().is_some_and(TonePresets::is_bypassed)));
    dof.set_if_neq(state.config.depth_of_field.into());
    if let Some(ref mut ct) = cloud_tune {
        ct.set_overlay_overrides(state.config.clouds.to_tune_overrides());
    }
    if let Some(ref mut tp) = presets {
        let want: Option<TonePreset> = if state.config.visual_preset.enabled {
            Some(state.config.live_tone(state.config.physical_stage()))
        } else {
            None
        };
        if tp.as_ref().live_override != want {
            tp.set_live_override(want);
        }
    }
}

#[allow(clippy::type_complexity)]
fn sync_live_tuning_b(
    state: Res<ShaderOverlayState>,
    presets: Option<Res<TonePresets>>,
    mut atmo: (
        Option<ResMut<AerialTuning>>,
        Option<ResMut<HazeTuning>>,
        Option<ResMut<HeatHazeTuning>>,
        Option<ResMut<ShaftsTuning>>,
        Option<ResMut<PhysicalIblTuning>>,
        Option<ResMut<NightSkyTuning>>,
        Option<ResMut<PhysicalCelestialTuning>>,
    ),
    mut world_fx: (
        Option<ResMut<LightShadowTuning>>,
        Option<ResMut<DistantLightsTuning>>,
        Option<ResMut<PostTuning>>,
        Option<ResMut<TaaTuning>>,
        Option<ResMut<WaterTuning>>,
        Option<ResMut<GrassTuning>>,
        Option<ResMut<CloudArchetypeTuning>>,
        Option<ResMut<AirLocalTuning>>,
        Option<ResMut<TerrainTuning>>,
    ),
    mut gbuffer_fx: (
        Option<ResMut<crate::surface_buffer::ssr_pbr::SsrPbrTuning>>,
        Option<ResMut<crate::surface_buffer::wetness::WetnessTuning>>,
        Option<ResMut<crate::surface_buffer::skin_sss::SkinSssTuning>>,
        Option<ResMut<crate::surface_buffer::flashlight_deferred::FlashlightDeferredTuning>>,
        Option<ResMut<crate::surface_buffer::SurfaceBufferLiveConsumers>>,
        Option<ResMut<crate::skylighting::SkylightingTuning>>,
        Option<ResMut<crate::cloud_shadows::CloudShadowTuning>>,
    ),
) {
    if let Some(ref mut r) = atmo.0 {
        r.set_if_neq(state.config.aerial.into());
    }
    if let Some(ref mut r) = atmo.1 {
        r.set_if_neq(state.config.haze.into());
    }
    if let Some(ref mut r) = atmo.2 {
        r.set_if_neq(state.config.heat_haze.into());
    }
    if let Some(ref mut r) = atmo.3 {
        r.set_if_neq(state.config.shafts.into());
    }
    if let Some(ref mut r) = atmo.4 {
        r.set_if_neq(state.config.physical_ibl.into());
    }
    if let Some(ref mut r) = atmo.5 {
        r.set_if_neq(state.config.night_sky.into());
    }
    if let Some(ref mut r) = atmo.6 {
        r.set_if_neq(state.config.physical_celestial.into());
    }
    if let Some(ref mut r) = world_fx.0 {
        r.set_if_neq(state.config.light_shadows.into());
    }
    if let Some(ref mut r) = world_fx.1 {
        r.set_if_neq(state.config.distant_lights.into());
    }
    if let Some(ref mut r) = world_fx.2 {
        r.set_if_neq(state.config.post_extra.into());
    }
    if let Some(ref mut r) = world_fx.3 {
        r.set_if_neq(state.config.taa.into());
    }
    if let Some(ref mut r) = world_fx.4 {
        r.set_if_neq(state.config.water.into());
    }
    if let Some(ref mut r) = world_fx.5 {
        r.set_if_neq(state.config.grass.into());
    }
    if let Some(ref mut r) = world_fx.6 {
        r.set_if_neq(state.config.clouds.to_archetype_tuning());
    }
    if let Some(ref mut r) = world_fx.7 {
        r.set_if_neq(state.config.air_local.into());
    }
    if let Some(ref mut r) = world_fx.8 {
        r.set_if_neq(state.config.terrain.into());
    }
    if let Some(ref mut r) = gbuffer_fx.0 {
        r.set_if_neq(state.config.ssr_pbr.into());
    }
    if let Some(ref mut r) = gbuffer_fx.1 {
        r.set_if_neq(state.config.wetness.into());
    }
    if let Some(ref mut r) = gbuffer_fx.2 {
        r.set_if_neq(state.config.skin_sss.into());
    }
    if let Some(ref mut r) = gbuffer_fx.3 {
        r.set_if_neq(state.config.flashlight_deferred.into());
    }
    if let Some(ref mut live) = gbuffer_fx.4 {
        let want_dbg = state.config.surface_debug.to_channel();
        if live.debug_view != want_dbg {
            live.debug_view = want_dbg;
        }
    }
    if let Some(ref mut r) = gbuffer_fx.5 {
        r.set_if_neq(state.config.live_skylight(presets.as_deref().is_some_and(TonePresets::is_bypassed)));
    }
    if let Some(ref mut r) = gbuffer_fx.6 {
        r.set_if_neq(state.config.clouds.to_shadow_tuning());
    }
}

/// Graphics switches accessible through the overlay UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GfxBoolKey {
    NightSkyDetail,
    PhysicalPbr,
    VolumetricClouds,
    CloudShadows,
    AerialPerspective,
    DesertHaze,
    HeatHaze,
    ScreenSpaceShadows,
    TerrainShadows,
    FineShadows,
    SubsurfaceScattering,
    AmbientOcclusion,
    Ssgi,
    MeshTerrainBlend,
    DistantLights,
    VolumetricLight,
    LightShafts,
    Bloom,
    Glow,
    EyeAdaptation,
    NeonGlow,
    Sharpen,
    Anisotropic,
    AuthoredMaterials,
    ScreenSpaceReflections,
    RtBounceLight,
    RtBounceOutdoors,
    RtLampShadows,
    WaterMirror,
    WaterReflections,
    WaterEffects,
    TerrainHeightBlend,
    TerrainAntiTiling,
    TerrainParallax,
}

impl GfxBoolKey {
    pub fn get(self, g: &Graphics) -> bool {
        match self {
            Self::NightSkyDetail => g.night_sky_detail,
            Self::PhysicalPbr => g.physical_pbr,
            Self::VolumetricClouds => g.volumetric_clouds,
            Self::CloudShadows => g.cloud_shadows,
            Self::AerialPerspective => g.aerial_perspective,
            Self::DesertHaze => g.desert_haze,
            Self::HeatHaze => g.heat_haze,
            Self::ScreenSpaceShadows => g.screen_space_shadows,
            Self::TerrainShadows => g.terrain_shadows,
            Self::FineShadows => g.fine_shadows,
            Self::SubsurfaceScattering => g.subsurface_scattering,
            Self::AmbientOcclusion => g.ambient_occlusion,
            Self::Ssgi => g.ssgi,
            Self::MeshTerrainBlend => g.mesh_terrain_blend,
            Self::DistantLights => g.distant_lights,
            Self::VolumetricLight => g.volumetric_light,
            Self::LightShafts => g.light_shafts,
            Self::Bloom => g.bloom,
            Self::Glow => g.glow,
            Self::EyeAdaptation => g.eye_adaptation,
            Self::NeonGlow => g.neon_glow,
            Self::Sharpen => g.sharpen,
            Self::Anisotropic => g.anisotropic,
            Self::AuthoredMaterials => g.authored_materials,
            Self::ScreenSpaceReflections => g.screen_space_reflections,
            Self::RtBounceLight => g.rt_bounce_light,
            Self::RtBounceOutdoors => g.rt_bounce_outdoors,
            Self::RtLampShadows => g.rt_lamp_shadows,
            Self::WaterMirror => g.water_mirror,
            Self::WaterReflections => g.water_reflections,
            Self::WaterEffects => g.water_effects,
            Self::TerrainHeightBlend => g.terrain_height_blend,
            Self::TerrainAntiTiling => g.terrain_anti_tiling,
            Self::TerrainParallax => g.terrain_parallax,
        }
    }

    pub fn set(self, g: &mut Graphics, val: bool) {
        if self.get(g) != val {
            let _ = self.toggle(g);
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let norm = name.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "night_sky_detail" => Some(Self::NightSkyDetail),
            "physical_pbr" => Some(Self::PhysicalPbr),
            "volumetric_clouds" => Some(Self::VolumetricClouds),
            "cloud_shadows" => Some(Self::CloudShadows),
            "aerial_perspective" => Some(Self::AerialPerspective),
            "desert_haze" => Some(Self::DesertHaze),
            "heat_haze" => Some(Self::HeatHaze),
            "screen_space_shadows" | "bend_shadows" => Some(Self::ScreenSpaceShadows),
            "terrain_shadows" => Some(Self::TerrainShadows),
            "fine_shadows" => Some(Self::FineShadows),
            "subsurface_scattering" | "sss" => Some(Self::SubsurfaceScattering),
            "ambient_occlusion" | "ao" | "gtao" => Some(Self::AmbientOcclusion),
            "ssgi" => Some(Self::Ssgi),
            "mesh_terrain_blend" => Some(Self::MeshTerrainBlend),
            "distant_lights" => Some(Self::DistantLights),
            "volumetric_light" => Some(Self::VolumetricLight),
            "light_shafts" => Some(Self::LightShafts),
            "bloom" => Some(Self::Bloom),
            "glow" => Some(Self::Glow),
            "eye_adaptation" => Some(Self::EyeAdaptation),
            "neon_glow" => Some(Self::NeonGlow),
            "sharpen" => Some(Self::Sharpen),
            "anisotropic" => Some(Self::Anisotropic),
            "authored_materials" => Some(Self::AuthoredMaterials),
            "screen_space_reflections" | "ssr" => Some(Self::ScreenSpaceReflections),
            "rt_bounce_light" => Some(Self::RtBounceLight),
            "rt_bounce_outdoors" => Some(Self::RtBounceOutdoors),
            "rt_lamp_shadows" => Some(Self::RtLampShadows),
            "water_mirror" => Some(Self::WaterMirror),
            "water_reflections" => Some(Self::WaterReflections),
            "water_effects" => Some(Self::WaterEffects),
            "terrain_height_blend" => Some(Self::TerrainHeightBlend),
            "terrain_anti_tiling" => Some(Self::TerrainAntiTiling),
            "terrain_parallax" => Some(Self::TerrainParallax),
            _ => None,
        }
    }

    pub fn all_map(g: &Graphics) -> serde_json::Map<String, serde_json::Value> {
        let pairs: [(&str, Self); 34] = [
            ("night_sky_detail", Self::NightSkyDetail),
            ("physical_pbr", Self::PhysicalPbr),
            ("volumetric_clouds", Self::VolumetricClouds),
            ("cloud_shadows", Self::CloudShadows),
            ("aerial_perspective", Self::AerialPerspective),
            ("desert_haze", Self::DesertHaze),
            ("heat_haze", Self::HeatHaze),
            ("screen_space_shadows", Self::ScreenSpaceShadows),
            ("terrain_shadows", Self::TerrainShadows),
            ("fine_shadows", Self::FineShadows),
            ("subsurface_scattering", Self::SubsurfaceScattering),
            ("ambient_occlusion", Self::AmbientOcclusion),
            ("ssgi", Self::Ssgi),
            ("mesh_terrain_blend", Self::MeshTerrainBlend),
            ("distant_lights", Self::DistantLights),
            ("volumetric_light", Self::VolumetricLight),
            ("light_shafts", Self::LightShafts),
            ("bloom", Self::Bloom),
            ("glow", Self::Glow),
            ("eye_adaptation", Self::EyeAdaptation),
            ("neon_glow", Self::NeonGlow),
            ("sharpen", Self::Sharpen),
            ("anisotropic", Self::Anisotropic),
            ("authored_materials", Self::AuthoredMaterials),
            ("screen_space_reflections", Self::ScreenSpaceReflections),
            ("rt_bounce_light", Self::RtBounceLight),
            ("rt_bounce_outdoors", Self::RtBounceOutdoors),
            ("rt_lamp_shadows", Self::RtLampShadows),
            ("water_mirror", Self::WaterMirror),
            ("water_reflections", Self::WaterReflections),
            ("water_effects", Self::WaterEffects),
            ("terrain_height_blend", Self::TerrainHeightBlend),
            ("terrain_anti_tiling", Self::TerrainAntiTiling),
            ("terrain_parallax", Self::TerrainParallax),
        ];
        let mut out = serde_json::Map::new();
        for (name, key) in pairs {
            out.insert(name.to_string(), serde_json::Value::Bool(key.get(g)));
        }
        out
    }

    pub fn toggle(self, g: &mut Graphics) -> bool {
        let next = !self.get(g);
        match self {
            Self::NightSkyDetail => g.night_sky_detail = next,
            Self::PhysicalPbr => g.physical_pbr = next,
            Self::VolumetricClouds => g.volumetric_clouds = next,
            Self::CloudShadows => g.cloud_shadows = next,
            Self::AerialPerspective => g.aerial_perspective = next,
            Self::DesertHaze => g.desert_haze = next,
            Self::HeatHaze => g.heat_haze = next,
            Self::ScreenSpaceShadows => g.screen_space_shadows = next,
            Self::TerrainShadows => g.terrain_shadows = next,
            Self::FineShadows => g.fine_shadows = next,
            Self::SubsurfaceScattering => g.subsurface_scattering = next,
            Self::AmbientOcclusion => g.ambient_occlusion = next,
            Self::Ssgi => g.ssgi = next,
            Self::MeshTerrainBlend => g.mesh_terrain_blend = next,
            Self::DistantLights => g.distant_lights = next,
            Self::VolumetricLight => g.volumetric_light = next,
            Self::LightShafts => g.light_shafts = next,
            Self::Bloom => g.bloom = next,
            Self::Glow => g.glow = next,
            Self::EyeAdaptation => g.eye_adaptation = next,
            Self::NeonGlow => g.neon_glow = next,
            Self::Sharpen => g.sharpen = next,
            Self::Anisotropic => g.anisotropic = next,
            Self::AuthoredMaterials => g.authored_materials = next,
            Self::ScreenSpaceReflections => g.screen_space_reflections = next,
            Self::RtBounceLight => g.rt_bounce_light = next,
            Self::RtBounceOutdoors => g.rt_bounce_outdoors = next,
            Self::RtLampShadows => g.rt_lamp_shadows = next,
            Self::WaterMirror => g.water_mirror = next,
            Self::WaterReflections => g.water_reflections = next,
            Self::WaterEffects => g.water_effects = next,
            Self::TerrainHeightBlend => g.terrain_height_blend = next,
            Self::TerrainAntiTiling => g.terrain_anti_tiling = next,
            Self::TerrainParallax => g.terrain_parallax = next,
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::config::{
        AoConfig, CloudConfig, DistantLightsConfig, FlashlightDeferredConfig, SkinSssConfig,
        SsgiConfig, SsrPbrConfig, TerrainConfig, WaterConfig, WetnessConfig,
    };
    use super::*;

    #[test]
    fn reset_page_and_reset_all_scope_session_configs() {
        let mut st = ShaderOverlayState::default();
        st.config.style.skin = "Pip-Boy".into();
        st.config.clouds.density = 1.9;
        st.config.ssgi.strength_scale = 2.0;
        st.config.ao.radius = 80.0;
        st.config.aerial.strength_scale = 1.8;
        st.config.haze.density_scale = 1.7;
        st.config.heat_haze.amplitude_scale = 1.5;
        st.config.shafts.length = 0.8;
        st.config.physical_ibl.intensity_scale = 1.4;
        st.config.night_sky.detail_scale = 2.0;
        st.config.light_shadows.max_lights = 10;
        st.config.distant_lights.halo_scale = 1.6;
        st.config.post_extra.bloom_knee_scale = 1.5;
        st.config.taa.camera_locked = 12.0;
        st.config.water.caustic_strength = 1.7;
        st.config.wetness.wetness_amount = 0.8;
        st.config.ssr_pbr.strength = 1.4;
        st.config.terrain.pom_shadow_strength = 1.3;
        st.config.skin_sss.strength = 1.1;
        st.config.flashlight_deferred.intensity = 3.5;
        st.config.grass.density_scale = 1.8;
        st.config.grass.min_size = 40.0;
        st.config.grass.wind_scale = 2.1;
        st.config.bend_sss.shadow_contrast = 2.1;
        st.config.bend_sss.debug_view = true;
        st.env_bend_debug_override = true;

        let mut air = AirStrengthSetting(1.5);

        st.active_page = PageId::Clouds;
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.clouds, CloudConfig::default());
        assert_ne!(st.config.ssgi, SsgiConfig::default());
        assert_eq!(air, AirStrengthSetting(1.5));

        st.active_page = PageId::Grass;
        assert!(st.page_dirty(PageId::Grass));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.grass, config::GrassConfigOverlay::default());
        assert_ne!(st.config.water, WaterConfig::default());

        st.active_page = PageId::Indirect;
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.ssgi, SsgiConfig::default());
        assert_eq!(st.config.ao, AoConfig::default());
        // DistantLights belongs to Display, not Indirect.
        assert_ne!(st.config.distant_lights, DistantLightsConfig::default());

        st.active_page = PageId::Display;
        assert!(st.page_dirty(PageId::Display));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.distant_lights, DistantLightsConfig::default());

        st.active_page = PageId::Terrain;
        assert!(st.page_dirty(PageId::Terrain));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.terrain, TerrainConfig::default());
        assert_ne!(st.config.water, WaterConfig::default());

        st.active_page = PageId::WaterMisc;
        assert!(st.page_dirty(PageId::WaterMisc));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.water, WaterConfig::default());
        assert_eq!(st.config.wetness, WetnessConfig::default());
        assert_eq!(st.config.ssr_pbr, SsrPbrConfig::default());

        st.active_page = PageId::FlashlightSkin;
        assert!(st.page_dirty(PageId::FlashlightSkin));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.flashlight_deferred, FlashlightDeferredConfig::default());
        assert_eq!(st.config.skin_sss, SkinSssConfig::default());

        // Resetting Shadows resets Bend tuning + light_shadows while preserving DebugViews state.
        st.active_page = PageId::Shadows;
        assert!(st.page_dirty(PageId::Shadows));
        st.reset_page(Some(&mut air));
        assert_eq!(st.config.light_shadows, config::LightShadowConfig::default());
        assert_eq!(st.config.bend_sss.shadow_contrast, config::BendSssConfig::default().shadow_contrast);
        assert!(st.config.bend_sss.debug_view);
        assert!(st.env_bend_debug_override);

        // Resetting VolumetricLight resets air_strength and marks ini_dirty.
        st.active_page = PageId::VolumetricLight;
        assert!(st.page_dirty(PageId::VolumetricLight));
        st.reset_page(Some(&mut air));
        assert_eq!(air, AirStrengthSetting::default());
        assert!(st.ini_dirty);

        // Resetting DebugViews clears active debug views and env_bend_debug_override.
        st.active_page = PageId::DebugViews;
        st.reset_page(Some(&mut air));
        assert!(!st.config.bend_sss.debug_view);
        assert!(!st.env_bend_debug_override);

        st.config.bend_sss.debug_view = true;
        st.env_bend_debug_override = true;
        air = AirStrengthSetting(1.75);
        st.ini_dirty = false;
        st.reset_all(Some(&mut air));
        let def = ShaderConfig::default();
        assert_eq!(st.config.sky, def.sky);
        assert_eq!(st.config.aerial, def.aerial);
        assert_eq!(st.config.haze, def.haze);
        assert_eq!(st.config.heat_haze, def.heat_haze);
        assert_eq!(st.config.shafts, def.shafts);
        assert_eq!(st.config.physical_ibl, def.physical_ibl);
        assert_eq!(st.config.night_sky, def.night_sky);
        assert_eq!(st.config.light_shadows, def.light_shadows);
        assert_eq!(st.config.post_extra, def.post_extra);
        assert_eq!(st.config.taa, def.taa);
        assert_eq!(st.config.water, def.water);
        assert_eq!(st.config.grass, def.grass);
        assert_eq!(st.config.air_local, def.air_local);
        assert_eq!(st.config.terrain, def.terrain);
        assert_eq!(st.config.bend_sss, def.bend_sss);
        assert!(!st.env_bend_debug_override);
        assert_eq!(air, AirStrengthSetting::default());
        assert!(st.ini_dirty);
        assert_eq!(st.config.style.skin, "Pip-Boy");
    }

    #[test]
    fn all_gfx_bool_keys_and_reflections_toggle_independently_without_collision() {
        let all = [
            GfxBoolKey::NightSkyDetail,
            GfxBoolKey::PhysicalPbr,
            GfxBoolKey::VolumetricClouds,
            GfxBoolKey::CloudShadows,
            GfxBoolKey::AerialPerspective,
            GfxBoolKey::DesertHaze,
            GfxBoolKey::HeatHaze,
            GfxBoolKey::ScreenSpaceShadows,
            GfxBoolKey::TerrainShadows,
            GfxBoolKey::FineShadows,
            GfxBoolKey::SubsurfaceScattering,
            GfxBoolKey::AmbientOcclusion,
            GfxBoolKey::Ssgi,
            GfxBoolKey::MeshTerrainBlend,
            GfxBoolKey::DistantLights,
            GfxBoolKey::VolumetricLight,
            GfxBoolKey::LightShafts,
            GfxBoolKey::Bloom,
            GfxBoolKey::Glow,
            GfxBoolKey::EyeAdaptation,
            GfxBoolKey::NeonGlow,
            GfxBoolKey::Sharpen,
            GfxBoolKey::Anisotropic,
            GfxBoolKey::AuthoredMaterials,
            GfxBoolKey::ScreenSpaceReflections,
            GfxBoolKey::RtBounceLight,
            GfxBoolKey::RtBounceOutdoors,
            GfxBoolKey::RtLampShadows,
            GfxBoolKey::WaterMirror,
            GfxBoolKey::WaterReflections,
            GfxBoolKey::WaterEffects,
            GfxBoolKey::TerrainHeightBlend,
            GfxBoolKey::TerrainAntiTiling,
            GfxBoolKey::TerrainParallax,
        ];
        let mut g = Graphics::preset(crate::graphics::Preset::Enhanced);
        let initial: Vec<bool> = all.iter().map(|k| k.get(&g)).collect();
        for (i, &key) in all.iter().enumerate() {
            let next = key.toggle(&mut g);
            assert_eq!(next, !initial[i], "{key:?} toggle return value");
            assert_eq!(key.get(&g), !initial[i], "{key:?} get after toggle");
            for (j, &other) in all.iter().enumerate() {
                if j != i {
                    assert_eq!(other.get(&g), initial[j], "toggling {key:?} unexpectedly mutated {other:?}");
                }
            }
            let back = key.toggle(&mut g);
            assert_eq!(back, initial[i], "{key:?} restore");
        }

        // Verify 3-state Reflections::ALL cycling via Graphics::reflections/set_reflections.
        for r in crate::graphics::Reflections::ALL {
            g.set_reflections(r);
            assert_eq!(g.reflections(), r);
            assert_eq!(g.authored_reflections, r != crate::graphics::Reflections::Off);
            assert_eq!(g.scene_reflections, r == crate::graphics::Reflections::Scene);
            for (j, &other) in all.iter().enumerate() {
                assert_eq!(other.get(&g), initial[j], "set_reflections({r:?}) mutated {other:?}");
            }
        }
    }

    #[test]
    fn page_id_from_env_preserves_legacy_and_new_aliases() {
        let cases = [
            ("sky", PageId::Sky),
            ("clouds", PageId::Clouds),
            ("volumetric_clouds", PageId::Clouds),
            ("fog", PageId::Fog),
            ("volumetric", PageId::VolumetricLight),
            ("volumetric_light", PageId::VolumetricLight),
            ("air", PageId::VolumetricLight),
            ("shadows", PageId::Shadows),
            ("bend", PageId::Shadows),
            ("bend_sss", PageId::Shadows),
            ("bend_shadows", PageId::Shadows),
            ("indirect", PageId::Indirect),
            ("ao", PageId::Indirect),
            ("rtgi", PageId::Indirect),
            ("flashlight", PageId::FlashlightSkin),
            ("skin", PageId::FlashlightSkin),
            ("skin_sss", PageId::FlashlightSkin),
            ("sss", PageId::FlashlightSkin),
            ("flashlight_skin", PageId::FlashlightSkin),
            ("tod", PageId::TimeOfDay),
            ("time_of_day", PageId::TimeOfDay),
            ("lighting", PageId::TimeOfDay),
            ("water", PageId::WaterMisc),
            ("water_misc", PageId::WaterMisc),
            ("reflections", PageId::WaterMisc),
            ("wetness", PageId::WaterMisc),
            ("ssr", PageId::WaterMisc),
            ("terrain", PageId::Terrain),
            ("grass", PageId::Grass),
            ("foliage", PageId::Grass),
            ("tonemap", PageId::Tonemapping),
            ("tonemapping", PageId::Tonemapping),
            ("bloom", PageId::GlowBloom),
            ("glow", PageId::GlowBloom),
            ("glow_bloom", PageId::GlowBloom),
            ("post", PageId::GlowBloom),
            ("dof", PageId::DepthOfField),
            ("depth_of_field", PageId::DepthOfField),
            ("pbr_dof", PageId::DepthOfField),
            ("display", PageId::Display),
            ("upscaling", PageId::Display),
            ("aa", PageId::Display),
            ("detail", PageId::Display),
            ("status", PageId::Status),
            ("overview", PageId::Status),
            ("profiler", PageId::Profiler),
            ("perf", PageId::Profiler),
            ("debug", PageId::DebugViews),
            ("debug_views", PageId::DebugViews),
            ("debugviews", PageId::DebugViews),
            ("env", PageId::Environment),
            ("environment", PageId::Environment),
            ("weather", PageId::Environment),
        ];
        for (alias, expected) in cases {
            assert_eq!(PageId::from_env(alias), Some(expected), "alias {alias:?}");
        }
        assert_eq!(PageId::from_env("nonexistent_page"), None);
    }

    #[test]
    fn nvf_play_debug_bend_env_overrides_and_save_isolation() {
        let mut cfg = ShaderConfig::default();
        cfg.bend_sss.sample_multiplier = 1;
        cfg.bend_sss.shadow_contrast = 3.0;
        cfg.bend_sss.debug_view = false;
        let mut saved_cfg = cfg.clone();

        let env_map: HashMap<&str, &str> = [
            ("NVF_PLAY_DEBUG_BEND_SAMPLES", "3"),
            ("NVF_PLAY_DEBUG_BEND_THICKNESS", "0.035"),
            ("NVF_PLAY_DEBUG_BEND_BILINEAR", "0.25"),
            ("NVF_PLAY_DEBUG_BEND_CONTRAST", "2.4"),
            ("NVF_PLAY_DEBUG_BEND_SHADOWS", "1"),
        ]
        .into_iter()
        .collect();

        let env_override = apply_bend_env_overrides_with(
            &mut cfg,
            &mut saved_cfg,
            true,
            None,
            |k| env_map.get(k).map(|s| (*s).to_string()),
        );
        assert!(env_override);
        let st = ShaderOverlayState {
            config: cfg.clone(),
            saved_config: saved_cfg,
            session_snapshot: cfg,
            env_bend_debug_override: env_override,
            ..default()
        };

        // Launch state must stay clean despite active debug view and tuning overrides.
        assert!(!st.dirty());
        assert!(!st.page_dirty(PageId::DebugViews));
        assert!(!st.page_dirty(PageId::Shadows));
        assert_eq!(st.config.bend_sss.sample_multiplier, 3);
        assert!((st.config.bend_sss.surface_thickness - 0.035).abs() < 1e-5);
        assert!((st.config.bend_sss.bilinear_threshold - 0.25).abs() < 1e-5);
        assert!((st.config.bend_sss.shadow_contrast - 2.4).abs() < 1e-5);
        assert!(st.config.bend_sss.debug_view);
        assert!(!st.saved_config.bend_sss.debug_view);

        // Live BendTuning sync gets both the tuning overrides and debug_view = true.
        let live: BendTuning = st.config.bend_sss.into();
        assert_eq!(live.sample_multiplier, 3);
        assert!(live.debug_view);

        // Saving unrelated edits preserves saved_config.bend_sss.debug_view = false on disk.
        let mut st_edit = st;
        st_edit.config.fog.density_scale = 0.75;
        assert!(st_edit.dirty());
        assert!(st_edit.page_dirty(PageId::Fog));
        assert!(!st_edit.page_dirty(PageId::DebugViews));
        let for_save = st_edit.config_for_save();
        assert!(!for_save.bend_sss.debug_view);
        assert_eq!(for_save.bend_sss.sample_multiplier, 3);
        assert!((for_save.fog.density_scale - 0.75).abs() < 1e-5);
    }

    #[test]
    fn page_dirty_tracks_all_16_config_pages_independently() {
        let mut st = ShaderOverlayState::default();
        for folder in FolderId::ALL {
            for &pid in folder.pages() {
                assert!(!st.page_dirty(pid), "clean default {pid:?} should not be dirty");
            }
        }
        st.config.sky.brightness = 1.5;
        assert!(st.page_dirty(PageId::Sky));
        st.config.clouds.density = 1.5;
        assert!(st.page_dirty(PageId::Clouds));
        st.config.fog.density_scale = 0.5;
        assert!(st.page_dirty(PageId::Fog));
        st.config.shafts.length = 0.4;
        assert!(st.page_dirty(PageId::VolumetricLight));
        st.config.bend_sss.shadow_contrast = 2.0;
        assert!(st.page_dirty(PageId::Shadows));
        st.config.ao.radius = 96.0;
        assert!(st.page_dirty(PageId::Indirect));
        st.config.flashlight_deferred.intensity = 2.0;
        assert!(st.page_dirty(PageId::FlashlightSkin));
        st.config.visual_preset.lighting.day.sun = 1.4;
        assert!(st.page_dirty(PageId::TimeOfDay));
        st.config.water.caustic_strength = 1.4;
        assert!(st.page_dirty(PageId::WaterMisc));
        st.config.terrain.pom_shadow_strength = 1.4;
        assert!(st.page_dirty(PageId::Terrain));
        st.config.grass.wind_scale = 1.4;
        assert!(st.page_dirty(PageId::Grass));
        st.config.visual_preset.enabled = true;
        assert!(st.page_dirty(PageId::Tonemapping));
        st.config.post_extra.bloom_knee_scale = 1.4;
        assert!(st.page_dirty(PageId::GlowBloom));
        st.config.depth_of_field.enabled = true;
        assert!(st.page_dirty(PageId::DepthOfField));
        st.config.distant_lights.halo_scale = 1.4;
        assert!(st.page_dirty(PageId::Display));
        st.config.ao.debug_view = true;
        assert!(st.page_dirty(PageId::DebugViews));
        assert!(!st.page_dirty(PageId::Status));
        assert!(!st.page_dirty(PageId::Profiler));
        assert!(!st.page_dirty(PageId::Environment));
    }

    #[test]
    fn sync_live_tuning_propagates_all_old_and_unwound_pbr_controls() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.config.grass.cast_shadows = false;
        st.config.grass.scrub_translucency = false;
        st.config.clouds.physical_archetypes = false;
        st.config.clouds.cloud_ibl = false;
        st.config.clouds.cirrus_scale = 0.0;
        st.config.aerial.physical_lut = false;
        st.config.aerial.strength_scale = 1.75;
        st.config.light_shadows.pcss_sun_shadows = false;
        st.config.light_shadows.pcss_softness = 1.6;
        st.config.ao.bent_normals = false;
        st.config.ao.multibounce = false;
        st.config.air_local.enabled = false;
        st.config.air_local.strength_scale = 2.0;
        st.config.post_extra.physical_halation = false;
        st.config.terrain.pom_self_shadow = false;
        st.config.terrain.pom_shadow_strength = 0.5;
        st.config.depth_of_field.enabled = true;
        st.config.physical_celestial.physical_sun = true;
        st.config.physical_celestial.physical_moon = true;
        st.config.physical_celestial.sun_noon_elevation_deg = 46.0;
        st.config.physical_celestial.moon_brightness = 1.6;

        app.insert_resource(st)
            .init_resource::<BendTuning>()
            .init_resource::<FogTuning>()
            .init_resource::<SkyTuning>()
            .init_resource::<SsgiTuning>()
            .init_resource::<AoTuning>()
            .init_resource::<PbrDofTuning>()
            .init_resource::<AerialTuning>()
            .init_resource::<HazeTuning>()
            .init_resource::<HeatHazeTuning>()
            .init_resource::<ShaftsTuning>()
            .init_resource::<PhysicalIblTuning>()
            .init_resource::<NightSkyTuning>()
            .init_resource::<PhysicalCelestialTuning>()
            .init_resource::<LightShadowTuning>()
            .init_resource::<DistantLightsTuning>()
            .init_resource::<PostTuning>()
            .init_resource::<TaaTuning>()
            .init_resource::<WaterTuning>()
            .init_resource::<GrassTuning>()
            .init_resource::<CloudArchetypeTuning>()
            .init_resource::<AirLocalTuning>()
            .init_resource::<TerrainTuning>()
            .add_systems(Update, (sync_live_tuning_a, sync_live_tuning_b).chain());

        app.update();

        let w = app.world();
        assert!(!w.resource::<GrassTuning>().cast_shadows);
        assert!(!w.resource::<GrassTuning>().scrub_translucency);
        assert!(!w.resource::<CloudArchetypeTuning>().enabled);
        assert!(!w.resource::<CloudArchetypeTuning>().cloud_ibl);
        assert_eq!(w.resource::<CloudArchetypeTuning>().cirrus_scale, 0.0);
        assert!(!w.resource::<AerialTuning>().physical_lut);
        assert_eq!(w.resource::<AerialTuning>().strength_scale, 1.75);
        assert!(!w.resource::<LightShadowTuning>().pcss_sun_shadows);
        assert_eq!(w.resource::<LightShadowTuning>().pcss_softness, 1.6);
        assert!(!w.resource::<AoTuning>().bent_normals);
        assert!(!w.resource::<AoTuning>().multibounce);
        assert!(!w.resource::<AirLocalTuning>().enabled);
        assert_eq!(w.resource::<AirLocalTuning>().strength_scale, 2.0);
        assert!(!w.resource::<PostTuning>().physical_halation);
        assert!(!w.resource::<TerrainTuning>().pom_self_shadow);
        assert_eq!(w.resource::<TerrainTuning>().shadow_delta(), -1.0);
        assert!(w.resource::<PbrDofTuning>().enabled);
        assert!(w.resource::<PhysicalCelestialTuning>().physical_sun);
        assert!(w.resource::<PhysicalCelestialTuning>().physical_moon);
        assert_eq!(w.resource::<PhysicalCelestialTuning>().sun_noon_elevation_deg, 46.0);
        assert_eq!(w.resource::<PhysicalCelestialTuning>().moon_brightness, 1.6);
    }

    #[test]
    fn page_id_from_env_handles_case_whitespace_and_unknowns() {
        assert_eq!(PageId::from_env("  SKY  "), Some(PageId::Sky));
        assert_eq!(PageId::from_env("\tFlashlight_Skin\n"), Some(PageId::FlashlightSkin));
        assert_eq!(PageId::from_env("DebugViews"), Some(PageId::DebugViews));
        assert_eq!(PageId::from_env("WATER_MISC"), Some(PageId::WaterMisc));
        assert_eq!(PageId::from_env(""), None);
        assert_eq!(PageId::from_env("   "), None);
        assert_eq!(PageId::from_env("unknown_page_xyz"), None);
    }

    #[test]
    fn env_bend_debug_override_save_reload_and_reset_page_isolation() {
        let mut cfg = ShaderConfig::default();
        let mut saved_cfg = cfg.clone();
        let env_map: HashMap<&str, &str> = [("NVF_PLAY_DEBUG_BEND_SHADOWS", "1")].into_iter().collect();
        let env_override = apply_bend_env_overrides_with(
            &mut cfg,
            &mut saved_cfg,
            true,
            None,
            |k| env_map.get(k).map(|s| (*s).to_string()),
        );
        assert!(env_override);
        let mut st = ShaderOverlayState {
            config: cfg.clone(),
            saved_config: saved_cfg,
            session_snapshot: cfg,
            env_bend_debug_override: env_override,
            ..default()
        };
        assert!(st.config.bend_sss.debug_view);
        assert!(!st.page_dirty(PageId::Shadows));
        assert!(!st.page_dirty(PageId::DebugViews));
        assert!(!st.dirty());

        // Saving while env override is active never writes debug_view=true.
        assert!(!st.config_for_save().bend_sss.debug_view);

        // Resetting DebugViews clears debug_view and env_bend_debug_override.
        st.active_page = PageId::DebugViews;
        st.reset_page(None);
        assert!(!st.config.bend_sss.debug_view);
        assert!(!st.env_bend_debug_override);
    }

    #[test]
    fn reset_indirect_page_does_not_clobber_terrain_materials_config() {
        let mut st = ShaderOverlayState::default();
        st.config.materials.normal_relief_strength = 1.5;
        st.config.materials.cavity_strength = 1.25;
        st.config.materials.world_pbr_enabled = false;
        st.config.materials.foliage_specular_strength = 1.4;
        assert!(st.page_dirty(PageId::Terrain));
        assert!(!st.page_dirty(PageId::Indirect));

        // Resetting PageId::Indirect must leave [materials] intact.
        st.active_page = PageId::Indirect;
        st.reset_page(None);
        assert_eq!(st.config.materials.normal_relief_strength, 1.5);
        assert_eq!(st.config.materials.cavity_strength, 1.25);
        assert!(!st.config.materials.world_pbr_enabled);
        assert_eq!(st.config.materials.foliage_specular_strength, 1.4);

        // Resetting PageId::Terrain resets [materials] back to defaults.
        st.active_page = PageId::Terrain;
        st.reset_page(None);
        assert_eq!(st.config.materials, ShaderConfig::default().materials);
    }
}
