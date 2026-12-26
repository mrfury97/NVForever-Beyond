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
    Post,
    Tools,
}

impl FolderId {
    pub const ALL: [Self; 4] = [Self::Atmosphere, Self::Lighting, Self::Post, Self::Tools];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Atmosphere => "Atmosphere",
            Self::Lighting => "Lighting",
            Self::Post => "Post",
            Self::Tools => "Tools",
        }
    }

    pub fn pages(self) -> &'static [PageId] {
        match self {
            Self::Atmosphere => &[PageId::Sky, PageId::Clouds, PageId::Fog, PageId::Grass],
            Self::Lighting => &[PageId::Shadows, PageId::Indirect, PageId::TimeOfDay, PageId::VolumetricLight],
            Self::Post => &[PageId::Tonemapping, PageId::GlowBloom, PageId::DepthOfField, PageId::WaterMisc],
            Self::Tools => &[PageId::Status, PageId::Profiler, PageId::DebugViews, PageId::Environment],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    Sky,
    Clouds,
    Fog,
    Grass,
    Shadows,
    Indirect,
    TimeOfDay,
    VolumetricLight,
    Tonemapping,
    GlowBloom,
    DepthOfField,
    WaterMisc,
    Status,
    Profiler,
    DebugViews,
    Environment,
}

impl PageId {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sky => "Sky",
            Self::Clouds => "Volumetric Clouds",
            Self::Fog => "Fog & Haze",
            Self::Grass => "Grass",
            Self::Shadows => "Shadows & SSS",
            Self::Indirect => "Indirect & AO",
            Self::TimeOfDay => "Time of Day",
            Self::VolumetricLight => "Volumetric Light",
            Self::Tonemapping => "Tonemapping",
            Self::GlowBloom => "Bloom & Post",
            Self::DepthOfField => "Depth of Field",
            Self::WaterMisc => "Water & Misc",
            Self::Status => "Status / Overview",
            Self::Profiler => "GPU / CPU Profiler",
            Self::DebugViews => "Debug Views",
            Self::Environment => "Environment",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Sky => "Controls outdoor sky brightness, sky saturation, night star detail, and physical PBR lighting mode.",
            Self::Clouds => "Controls procedural volumetric clouds, quality level, and terrain/world cloud shadows.",
            Self::Fog => "Tunes outdoor fog density/power scaling, preset fog density, aerial perspective, desert haze, and heat shimmer.",
            Self::Grass => "Controls live grass density, grid spacing (iMinGrassSize), wind sway, and fade distance.",
            Self::Shadows => "Configures Bend wave-parallel screen-space contact shadows, terrain shadows, and skin SSS.",
            Self::Indirect => "Controls ambient occlusion, SSGI bounce lighting, mesh-terrain blending, and distant lights.",
            Self::TimeOfDay => "Day, sunrise/sunset, night, and interior multipliers for direct light, sky IBL, ambient, and AO.",
            Self::VolumetricLight => "Adjusts atmospheric air scattering strength, volumetric light, and sun shafts.",
            Self::Tonemapping => "Selects visual presets, A/B compare, live tonemapper curve, global grading, and Shadows/Midtones/Highlights.",
            Self::GlowBloom => "Configures HDR bloom, halation, warmth, vignette, film grain, eye adaptation, and CAS sharpening.",
            Self::DepthOfField => "AAA physically based thin-lens Depth of Field: autofocus, polygonal/anamorphic bokeh, HDR scatter, temporal stability, and gameplay masks.",
            Self::WaterMisc => "Controls planar/SSR water reflections, caustics, terrain surface blending, AA/upscaling, and world detail.",
            Self::Status => "Live runtime diagnostics for authored PBR, Bend SSS hook state, weather, and config path.",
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
            "grass" | "foliage" => Some(Self::Grass),
            "shadows" | "bend" | "bend_sss" => Some(Self::Shadows),
            "indirect" | "ao" => Some(Self::Indirect),
            "tod" | "time_of_day" | "lighting" => Some(Self::TimeOfDay),
            "volumetric" | "volumetric_light" | "air" => Some(Self::VolumetricLight),
            "tonemap" | "tonemapping" => Some(Self::Tonemapping),
            "bloom" | "glow" | "glow_bloom" | "post" => Some(Self::GlowBloom),
            "dof" | "depth_of_field" | "pbr_dof" => Some(Self::DepthOfField),
            "water" | "water_misc" => Some(Self::WaterMisc),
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
    pub collapsed_folders: [bool; 4],
    pub search: String,
    pub search_focused: bool,
    pub export_name: String,
    pub export_name_focused: bool,
    pub config: ShaderConfig,
    pub saved_config: ShaderConfig,
    pub session_snapshot: ShaderConfig,
    pub snapshot_taken: bool,
    pub ini_dirty: bool,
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
            collapsed_folders: [false; 4],
            search: String::new(),
            search_focused: false,
            export_name: "Overlay Custom".into(),
            export_name_focused: false,
            config: ShaderConfig::default(),
            saved_config: ShaderConfig::default(),
            session_snapshot: ShaderConfig::default(),
            snapshot_taken: false,
            ini_dirty: false,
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
    pub fn dirty(&self) -> bool {
        self.config != self.saved_config || self.ini_dirty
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
            PageId::Clouds => self.config.clouds != self.saved_config.clouds,
            PageId::Fog => {
                self.config.fog != self.saved_config.fog
                    || (vp.fog_density - svp.fog_density).abs() > 1e-4
                    || (vp.haze_density - svp.haze_density).abs() > 1e-4
                    || self.config.aerial != self.saved_config.aerial
                    || self.config.haze != self.saved_config.haze
                    || self.config.heat_haze != self.saved_config.heat_haze
            }
            PageId::Shadows => {
                self.config.bend_sss != self.saved_config.bend_sss
                    || self.config.light_shadows != self.saved_config.light_shadows
                    || self.config.skin_sss != self.saved_config.skin_sss
            }
            PageId::Indirect => {
                self.config.ao != self.saved_config.ao
                    || self.config.ssgi != self.saved_config.ssgi
                    || self.config.ssr_pbr != self.saved_config.ssr_pbr
                    || self.config.distant_lights != self.saved_config.distant_lights
            }
            PageId::TimeOfDay => vp.lighting != svp.lighting,
            PageId::VolumetricLight => {
                (vp.shafts_strength - svp.shafts_strength).abs() > 1e-4
                    || self.config.shafts != self.saved_config.shafts
                    || self.config.air_local != self.saved_config.air_local
                    || self.config.flashlight_deferred != self.saved_config.flashlight_deferred
            }
            PageId::Tonemapping => vp.is_tonemapping_dirty(svp),
            PageId::GlowBloom => {
                vp.is_stage2_post_dirty(svp)
                    || self.config.post_extra != self.saved_config.post_extra
                    || self.config.taa != self.saved_config.taa
            }
            PageId::DepthOfField => self.config.depth_of_field != self.saved_config.depth_of_field,
            PageId::WaterMisc => {
                self.config.water != self.saved_config.water
                    || self.config.wetness != self.saved_config.wetness
                    || self.config.terrain != self.saved_config.terrain
            }
            PageId::Grass => self.config.grass != self.saved_config.grass,
            _ => false,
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
            PageId::Clouds => self.config.clouds = def.clouds,
            PageId::Fog => {
                self.config.fog = def.fog;
                self.config.visual_preset.fog_density = def.visual_preset.fog_density;
                self.config.visual_preset.haze_density = def.visual_preset.haze_density;
                self.config.aerial = def.aerial;
                self.config.haze = def.haze;
                self.config.heat_haze = def.heat_haze;
            }
            PageId::Shadows => {
                self.config.bend_sss = def.bend_sss;
                self.config.light_shadows = def.light_shadows;
                self.config.skin_sss = def.skin_sss;
            }
            PageId::Indirect => {
                self.config.ao = def.ao;
                self.config.ssgi = def.ssgi;
                self.config.ssr_pbr = def.ssr_pbr;
                self.config.distant_lights = def.distant_lights;
            }
            PageId::TimeOfDay => self.config.visual_preset.lighting = def.visual_preset.lighting,
            PageId::Tonemapping => {
                self.config.tonemapping = def.tonemapping;
                let vp = &mut self.config.visual_preset;
                let dvp = &def.visual_preset;
                vp.enabled = dvp.enabled;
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
                self.config.flashlight_deferred = def.flashlight_deferred;
            }
            PageId::DepthOfField => self.config.depth_of_field = def.depth_of_field,
            PageId::WaterMisc => {
                self.config.water = def.water;
                self.config.wetness = def.wetness;
                self.config.terrain = def.terrain;
            }
            PageId::Grass => self.config.grass = def.grass,
            _ => {}
        }
        self.status_line = format!("Reset {} values to defaults", self.active_page.label());
    }

    pub fn reset_all(&mut self, air_strength: Option<&mut AirStrengthSetting>) {
        let def = ShaderConfig::default();
        self.config.sky = def.sky;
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
        if let Some(air) = air_strength {
            if *air != AirStrengthSetting::default() {
                self.ini_dirty = true;
            }
            *air = AirStrengthSetting::default();
        }
        self.status_line = "Reset all shader overlay values to defaults".into();
    }
}

pub struct ShaderOverlayPlugin;

impl Plugin for ShaderOverlayPlugin {
    fn build(&self, app: &mut App) {
        let (mut cfg, found_file, load_err) = config::load_from_disk();
        // If no ShaderSettings.toml exists yet, preserve any NVF_PLAY_DEBUG_BEND_* env overrides.
        if !found_file {
            let bend = app
                .world()
                .get_resource::<BendTuning>()
                .copied()
                .unwrap_or_else(BendTuning::from_env);
            cfg.bend_sss = bend.into();
        }
        if let Ok(skin_env) = std::env::var("NVF_SHADER_OVERLAY_SKIN") {
            let trimmed = skin_env.trim();
            if !trimmed.is_empty() {
                cfg.style.skin = skin::skin_by_name(trimmed).name.to_string();
            }
        }
        cfg.clamp_all();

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
        if let Some(mut gc) = app.world_mut().get_resource_mut::<crate::grass::GrassConfig>() {
            gc.generate.density_scale = cfg.grass.density_scale;
            gc.generate.min_size = cfg.grass.min_size;
        }
        let mut state = ShaderOverlayState {
            config: cfg.clone(),
            saved_config: cfg.clone(),
            session_snapshot: cfg,
            snapshot_taken: open_at_start,
            open: open_at_start,
            active_page: start_page,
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
        let ssgi_tuning: SsgiTuning = state.config.ssgi.into();
        let ao_tuning: AoTuning = state.config.ao.into();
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
            .add_systems(Startup, load_overlay_font)
            .add_systems(
                PreUpdate,
                handle_hotkeys
                    .after(bevy::input::InputSystems)
                    .before(nvf_play::PlaySet::Input),
            )
            .add_systems(
                Update,
                (update_fps_stats, ui::update_overlay_ui, sync_live_tuning_a, sync_live_tuning_b)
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
    ao.set_if_neq(state.config.ao.into());
    dof.set_if_neq(state.config.depth_of_field.into());
    if let Some(ref mut ct) = cloud_tune {
        ct.set_overlay_overrides(state.config.clouds.to_tune_overrides());
    }
    if let Some(ref mut tp) = presets {
        let want: Option<TonePreset> = if state.config.visual_preset.enabled {
            Some(state.config.visual_preset.to_tone_preset())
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
    AuthoredReflections,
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
            Self::AuthoredReflections => g.authored_reflections,
            Self::WaterMirror => g.water_mirror,
            Self::WaterReflections => g.water_reflections,
            Self::WaterEffects => g.water_effects,
            Self::TerrainHeightBlend => g.terrain_height_blend,
            Self::TerrainAntiTiling => g.terrain_anti_tiling,
            Self::TerrainParallax => g.terrain_parallax,
        }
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
            Self::AuthoredReflections => g.authored_reflections = next,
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
    use super::config::{AoConfig, CloudConfig, DistantLightsConfig, SsgiConfig, WaterConfig};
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
        st.config.grass.density_scale = 1.8;
        st.config.grass.min_size = 40.0;
        st.config.grass.wind_scale = 2.1;

        st.active_page = PageId::Clouds;
        st.reset_page(None);
        assert_eq!(st.config.clouds, CloudConfig::default());
        assert_ne!(st.config.ssgi, SsgiConfig::default());

        st.active_page = PageId::Grass;
        assert!(st.page_dirty(PageId::Grass));
        st.reset_page(None);
        assert_eq!(st.config.grass, config::GrassConfigOverlay::default());
        assert_ne!(st.config.water, WaterConfig::default());

        st.active_page = PageId::Indirect;
        st.reset_page(None);
        assert_eq!(st.config.ssgi, SsgiConfig::default());
        assert_eq!(st.config.ao, AoConfig::default());
        assert_eq!(st.config.distant_lights, DistantLightsConfig::default());
        assert_ne!(st.config.water, WaterConfig::default());

        st.reset_all(None);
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
        assert_eq!(st.config.style.skin, "Pip-Boy");
    }

    #[test]
    fn all_old_gfx_bool_keys_toggle_independently_without_collision() {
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
            GfxBoolKey::AuthoredReflections,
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
}
