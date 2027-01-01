//! Persistent shader overlay tuning (`ShaderSettings.toml` under `<EngineHome>`).
//! Kept completely separate from `NVForever.ini` and user tonemapping presets.

use crate::aerial::AerialTuning;
use crate::bend_shadows::{
    BendTuning, DEFAULT_BILINEAR_THRESHOLD, DEFAULT_SAMPLE_MULTIPLIER, DEFAULT_SHADOW_CONTRAST,
    DEFAULT_SURFACE_THICKNESS,
};
use crate::cloud_archetypes::CloudArchetypeTuning;
use crate::cloud_shadows::CloudShadowTuning;
use crate::distant_lights::DistantLightsTuning;
use crate::fog::FogTuning;
use crate::grass::GrassTuning;
use crate::haze::HazeTuning;
use crate::heat_haze::HeatHazeTuning;
use crate::light_shadows::LightShadowTuning;
use crate::medium_air_local::AirLocalTuning;
use crate::night_sky::NightSkyTuning;
use crate::pbr_dof::PbrDofTuning;
use crate::physical_celestial::PhysicalCelestialTuning;
use crate::physical_ibl::PhysicalIblTuning;
use crate::post::PostTuning;
use crate::shafts::ShaftsTuning;
use crate::sky::SkyTuning;
use crate::skylighting::{
    SkylightingTuning, DEFAULT_CAVITY_STRENGTH, DEFAULT_FOLIAGE_SPECULAR_STRENGTH,
    DEFAULT_MICRO_SHADOW_STRENGTH, DEFAULT_MIN_SKY_FLOOR, DEFAULT_NORMAL_RELIEF_STRENGTH,
    DEFAULT_RAIN_OCC_STRENGTH, DEFAULT_SKYLIGHT_STRENGTH, DEFAULT_WORLD_PBR_STRENGTH,
};
use crate::ssao::AoTuning;
use crate::ssgi::SsgiTuning;
use crate::surface_buffer::flashlight_deferred::FlashlightDeferredTuning;
use crate::surface_buffer::skin_sss::SkinSssTuning;
use crate::surface_buffer::ssr_pbr::SsrPbrTuning;
use crate::surface_buffer::wetness::WetnessTuning;
use crate::taa::TaaTuning;
use crate::terrain::TerrainTuning;
use crate::water::WaterTuning;
use crate::volumetric_clouds::{CloudType, CloudView, MAX_STEPS, MIN_STEPS, START_VALUES, VIEW_STEPS};
use crate::volumetric_clouds_light::{LightWeight, LIGHT_WEIGHTS, START_LIGHT};
use crate::volumetric_clouds_tune::TuneOverrides;
use crate::volumetric_clouds_wisp::START_WISP;
use crate::tone_presets::{
    AdaptationPreset, AtmospherePreset, BloomPreset, LightingPreset, LightingSlot, LutPreset,
    PostPreset, PresetCurve, SectionGrading, TonePreset, ADAPT_EV_BIAS_RANGE, ADAPT_SPEED_RANGE,
    AO_SCALE_RANGE, BLOOM_HALATION_RANGE, BLOOM_INTENSITY_RANGE, BLOOM_THRESHOLD_RANGE,
    CONTRAST_RANGE, EXPOSURE_RANGE, FILM_GRAIN_RANGE, FOG_DENSITY_RANGE as PRESET_FOG_DENSITY_RANGE,
    HAZE_SCALE_RANGE, HIGHLIGHTS_RANGE, LIGHTING_SCALE_RANGE, POST_SATURATION_RANGE,
    SECTION_GAIN_RANGE, SECTION_GAMMA_RANGE, SECTION_LIFT_RANGE, SECTION_SATURATION_RANGE,
    SHAFTS_SCALE_RANGE, SHARPENING_RANGE, SKY_SATURATION_RANGE, TEMPERATURE_RANGE, TINT_RANGE,
    VIGNETTE_RANGE, WARMTH_RANGE,
};
use serde::Deserialize;
use std::path::PathBuf;

pub const SATURATION_RANGE: (f32, f32) = (0.0, 2.0);
pub const GAMMA_RANGE: (f32, f32) = (0.5, 1.5);
pub const BEND_SAMPLES_RANGE: (u32, u32) = (1, 4);
pub const BEND_THICKNESS_RANGE: (f32, f32) = (0.005, 0.05);
pub const BEND_BILINEAR_RANGE: (f32, f32) = (0.02, 1.0);
pub const BEND_CONTRAST_RANGE: (f32, f32) = (0.0, 4.0);
pub const FOG_DENSITY_RANGE: (f32, f32) = (0.0, 2.0);
pub const FOG_POWER_RANGE: (f32, f32) = (0.25, 2.5);
pub const SKY_BRIGHTNESS_RANGE: (f32, f32) = (0.2, 2.5);
pub const SKY_SUN_CONTRAST_RANGE: (f32, f32) = (0.4, 2.5);
pub const CLOUD_SHADOW_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const SKYLIGHT_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const SKYLIGHT_MIN_FLOOR_RANGE: (f32, f32) = (0.0, 0.45);
pub const MICRO_SHADOW_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const RAIN_OCC_STRENGTH_RANGE: (f32, f32) = (0.0, 1.0);
pub const NORMAL_RELIEF_STRENGTH_RANGE: (f32, f32) = (1.0, 1.6);
pub const CAVITY_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const WORLD_PBR_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const FOLIAGE_SPECULAR_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const DOF_APERTURE_RANGE: (f32, f32) = (1.0, 16.0);
pub const DOF_FOCAL_LENGTH_RANGE: (f32, f32) = (18.0, 200.0);
pub const DOF_SENSOR_SIZE_RANGE: (f32, f32) = (8.0, 70.0);
pub const DOF_CROP_FACTOR_RANGE: (f32, f32) = (0.5, 3.0);
pub const DOF_MAX_BLUR_RANGE: (f32, f32) = (4.0, 40.0);
pub const DOF_BLUR_SCALE_RANGE: (f32, f32) = (0.0, 2.0);
pub const DOF_MANUAL_FOCUS_RANGE: (f32, f32) = (0.0, 200.0);
pub const DOF_FOCUS_SPEED_RANGE: (f32, f32) = (0.02, 2.0);
pub const DOF_FOCUS_DEADBAND_RANGE: (f32, f32) = (0.0, 0.15);
pub const DOF_ROTATION_RANGE: (f32, f32) = (-180.0, 180.0);
pub const DOF_ANAMORPHIC_RANGE: (f32, f32) = (1.0, 2.0);
pub const DOF_DISTORTION_RANGE: (f32, f32) = (-0.5, 0.5);
pub const DOF_SPHERICAL_RANGE: (f32, f32) = (-1.0, 1.0);
pub const DOF_HIGHLIGHT_RANGE: (f32, f32) = (0.0, 2.0);
pub const DOF_SCATTER_THRESH_RANGE: (f32, f32) = (0.4, 4.0);
pub const DOF_SCATTER_INTENS_RANGE: (f32, f32) = (0.0, 3.0);
pub const DOF_SPRITES_RANGE: (u32, u32) = (256, 16_384);
pub const DOF_TEMPORAL_RANGE: (f32, f32) = (0.0, 0.95);
pub const DOF_ADS_APERTURE_RANGE: (f32, f32) = (0.35, 2.0);
pub const DOF_ADS_CLEAR_RANGE: (f32, f32) = (0.05, 0.35);
pub const DOF_PIPBOY_FOCUS_RANGE: (f32, f32) = (0.25, 2.0);
pub const DOF_DISTANT_START_RANGE: (f32, f32) = (2000.0, 80_000.0);
pub const DOF_DISTANT_END_RANGE: (f32, f32) = (10_000.0, 250_000.0);
pub const DOF_DISTANT_STRENGTH_RANGE: (f32, f32) = (0.0, 4.0);
pub const TEXT_SCALE_RANGE: (f32, f32) = (0.75, 1.5);
pub const SIDEBAR_WIDTH_RANGE: (f32, f32) = (160.0, 420.0);

pub const CLOUD_DENSITY_RANGE: (f32, f32) = (0.0, 4.0);
pub const CLOUD_STEPS_RANGE: (u32, u32) = (MIN_STEPS, MAX_STEPS);
pub const CLOUD_STRENGTH_RANGE: (f32, f32) = (0.0, 4.0);
pub const CLOUD_SUN_COLOUR_RANGE: (f32, f32) = (0.0, 1.0);
pub const CLOUD_NIGHT_PULL_RANGE: (f32, f32) = (0.0, 2.0);
pub const CLOUD_WEIGHT_RANGE: (f32, f32) = (0.0, 4.0);
pub const CLOUD_CIRRUS_SCALE_RANGE: (f32, f32) = (0.0, 2.0);
pub const PCSS_SOFTNESS_RANGE: (f32, f32) = (0.25, 2.5);
pub const AIR_LOCAL_STRENGTH_RANGE: (f32, f32) = (0.0, 3.0);
pub const POM_SHADOW_STRENGTH_RANGE: (f32, f32) = (0.0, 2.0);

pub const SSGI_STRENGTH_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const SSGI_RADIUS_SCALE_RANGE: (f32, f32) = (0.25, 2.5);

pub const SSR_PBR_STRENGTH_RANGE: (f32, f32) = (0.0, 2.0);
pub const SSR_PBR_MAX_ROUGHNESS_RANGE: (f32, f32) = (0.15, 0.85);
pub const SSR_PBR_THICKNESS_RANGE: (f32, f32) = (0.5, 4.0);
pub const SSR_PBR_EDGE_FADE_RANGE: (f32, f32) = (0.02, 0.30);

pub const WETNESS_AMOUNT_RANGE: (f32, f32) = (0.0, 1.0);
pub const WETNESS_PUDDLE_COVERAGE_RANGE: (f32, f32) = (0.0, 1.0);
pub const WETNESS_RAIN_RIPPLES_RANGE: (f32, f32) = (0.0, 1.5);
pub const WETNESS_POROSITY_RANGE: (f32, f32) = (0.0, 1.0);
pub const WETNESS_PUDDLE_ROUGHNESS_RANGE: (f32, f32) = (0.02, 0.25);
pub const WETNESS_WATERLINE_HEIGHT_RANGE: (f32, f32) = (0.0, 160.0);

pub const AO_RADIUS_RANGE: (f32, f32) = (8.0, 256.0);
pub const AO_STRENGTH_SCALE_RANGE: (f32, f32) = (0.0, 2.5);
pub const AO_FADE_START_RANGE: (f32, f32) = (500.0, 20_000.0);
pub const AO_FADE_END_RANGE: (f32, f32) = (1000.0, 30_000.0);
pub const AO_LAMPS_RANGE: (f32, f32) = (0.0, 1.0);
pub const AO_EXPONENT_RANGE: (f32, f32) = (0.1, 2.0);

pub const AERIAL_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const HAZE_DENSITY_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const HAZE_SUN_MIX_RANGE: (f32, f32) = (0.0, 1.0);
pub const HEAT_AMP_SCALE_RANGE: (f32, f32) = (0.0, 4.0);
pub const HEAT_HORIZ_SHARE_RANGE: (f32, f32) = (0.0, 1.0);
pub const HEAT_FAR_START_RANGE: (f32, f32) = (1000.0, 20_000.0);
pub const HEAT_FAR_FULL_RANGE: (f32, f32) = (4000.0, 60_000.0);
pub const SHAFTS_LENGTH_RANGE: (f32, f32) = (0.1, 1.5);
pub const SHAFTS_SOURCE_RADIUS_RANGE: (f32, f32) = (0.05, 1.0);
pub const IBL_INTENSITY_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const NIGHT_DETAIL_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const LIGHT_SHADOW_MAX_RANGE: (u32, u32) = (0, 64);
pub const LIGHT_SHADOW_DRAWS_RANGE: (u32, u32) = (0, 16);
pub const DISTANT_LIGHTS_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const POST_KNEE_SCALE_RANGE: (f32, f32) = (0.1, 3.0);
pub const POST_BRIGHT_PASS_RANGE: (f32, f32) = (0.0, 3.0);
pub const TAA_CAMERA_LOCKED_RANGE: (f32, f32) = (0.0, 256.0);
pub const WATER_CAUSTICS_RANGE: (f32, f32) = (0.0, 2.0);
pub const WATER_SKY_REFLECT_RANGE: (f32, f32) = (0.0, 2.5);
pub const GRASS_DENSITY_SCALE_RANGE: (f32, f32) = (0.0, 2.0);
pub const GRASS_MIN_SIZE_RANGE: (f32, f32) = (25.0, 160.0);
pub const GRASS_WIND_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const GRASS_DIST_SCALE_RANGE: (f32, f32) = (0.25, 2.5);
pub const GRASS_LOD_DISTANCE_RANGE: (f32, f32) = (500.0, 10_000.0);
pub const GRASS_THIN_START_RANGE: (f32, f32) = (400.0, 12_000.0);
pub const GRASS_THIN_STRENGTH_RANGE: (f32, f32) = (0.0, 0.85);
pub const SKIN_SSS_STRENGTH_RANGE: (f32, f32) = (0.0, 1.5);
pub const SKIN_SSS_RADIUS_MM_RANGE: (f32, f32) = (1.0, 20.0);
pub const SKIN_SSS_ALBEDO_DETAIL_RANGE: (f32, f32) = (0.50, 1.0);
pub const SKIN_SSS_DEPTH_FOLLOW_RANGE: (f32, f32) = (0.2, 4.0);
pub const SKIN_SSS_NORMAL_FOLLOW_RANGE: (f32, f32) = (0.0, 1.0);
pub const SKIN_SSS_SPEC_PROTECT_RANGE: (f32, f32) = (0.0, 1.0);
pub const SKIN_SSS_WARMTH_RANGE: (f32, f32) = (0.5, 2.0);
pub const FL_INTENSITY_RANGE: (f32, f32) = (0.1, 10.0);
pub const FL_RANGE_RANGE: (f32, f32) = (200.0, 6000.0);
pub const FL_OUTER_ANGLE_RANGE: (f32, f32) = (10.0, 60.0);
pub const FL_INNER_RATIO_RANGE: (f32, f32) = (0.10, 0.95);
pub const FL_FALLOFF_RANGE: (f32, f32) = (0.0, 12.0);
pub const FL_HOTSPOT_LIMIT_RANGE: (f32, f32) = (0.0, 5.0);
pub const FL_COOKIE_STRENGTH_RANGE: (f32, f32) = (0.0, 1.0);
pub const FL_CONTACT_SHADOWS_RANGE: (f32, f32) = (0.0, 1.0);
pub const FL_VOLUMETRIC_RANGE: (f32, f32) = (0.0, 2.0);
pub const SUN_NOON_ELEVATION_RANGE: (f32, f32) = (20.0, 75.0);
pub const SUN_AZIMUTH_OFFSET_RANGE: (f32, f32) = (-180.0, 180.0);
pub const PHYS_SUN_STRENGTH_RANGE: (f32, f32) = (0.0, 2.5);
pub const PHYS_SUN_AMBIENT_RANGE: (f32, f32) = (0.25, 1.0);
pub const PHYS_MOON_STRENGTH_RANGE: (f32, f32) = (0.0, 2.5);
pub const PHYS_MOON_AMBIENT_RANGE: (f32, f32) = (0.25, 1.0);
pub const PHYS_MOON_SKY_GLOW_RANGE: (f32, f32) = (0.0, 2.0);
pub const MOON_BRIGHTNESS_RANGE: (f32, f32) = (0.0, 4.0);
pub const STAR_STRENGTH_RANGE: (f32, f32) = (0.0, 5.0);
pub const STAR_TWINKLE_SCALE_RANGE: (f32, f32) = (0.0, 5.0);

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct StyleConfig {
    pub skin: String,
    pub text_scale: f32,
    pub sidebar_width: f32,
}

impl Default for StyleConfig {
    fn default() -> Self {
        Self {
            skin: "Default".to_string(),
            text_scale: 1.0,
            sidebar_width: 260.0,
        }
    }
}

fn sanitize_skin_name(s: &str) -> String {
    let clean: String = s
        .chars()
        .filter(|&c| c >= ' ' && c != '"' && c != '\\' && c != '\n' && c != '\r')
        .take(48)
        .collect();
    if clean.trim().is_empty() {
        "Default".to_string()
    } else {
        clean.trim().to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct TonemappingConfig {
    pub enabled: bool,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub saturation: f32,
    pub gamma: f32,
}

impl Default for TonemappingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            exposure: 0.0,
            contrast: 1.0,
            highlights: 0.0,
            saturation: 1.0,
            gamma: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct BendSssConfig {
    pub sample_multiplier: u32,
    pub surface_thickness: f32,
    pub bilinear_threshold: f32,
    pub shadow_contrast: f32,
    pub debug_view: bool,
}

impl Default for BendSssConfig {
    fn default() -> Self {
        Self {
            sample_multiplier: DEFAULT_SAMPLE_MULTIPLIER,
            surface_thickness: DEFAULT_SURFACE_THICKNESS,
            bilinear_threshold: DEFAULT_BILINEAR_THRESHOLD,
            shadow_contrast: DEFAULT_SHADOW_CONTRAST,
            debug_view: false,
        }
    }
}

impl From<BendTuning> for BendSssConfig {
    fn from(t: BendTuning) -> Self {
        Self {
            sample_multiplier: t.sample_multiplier,
            surface_thickness: t.surface_thickness,
            bilinear_threshold: t.bilinear_threshold,
            shadow_contrast: t.shadow_contrast,
            debug_view: t.debug_view,
        }
    }
}

impl From<BendSssConfig> for BendTuning {
    fn from(c: BendSssConfig) -> Self {
        Self {
            sample_multiplier: c.sample_multiplier,
            surface_thickness: c.surface_thickness,
            bilinear_threshold: c.bilinear_threshold,
            shadow_contrast: c.shadow_contrast,
            debug_view: c.debug_view,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct FogConfig {
    pub density_scale: f32,
    pub power_scale: f32,
}

impl Default for FogConfig {
    fn default() -> Self {
        Self { density_scale: 1.0, power_scale: 1.0 }
    }
}

impl From<FogConfig> for FogTuning {
    fn from(c: FogConfig) -> Self {
        Self { density_scale: c.density_scale, power_scale: c.power_scale }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SkyConfig {
    pub brightness: f32,
    pub sun_sky_contrast: f32,
}

impl Default for SkyConfig {
    fn default() -> Self {
        Self { brightness: 1.0, sun_sky_contrast: 1.0 }
    }
}

impl From<SkyConfig> for SkyTuning {
    fn from(c: SkyConfig) -> Self {
        Self { brightness: c.brightness, sun_sky_contrast: c.sun_sky_contrast }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SkylightingConfig {
    pub enabled: bool,
    pub strength: f32,
    pub min_sky_floor: f32,
    pub micro_shadow_strength: f32,
    pub rain_occlusion_strength: f32,
    pub debug_mode: u32,
}

impl Default for SkylightingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: DEFAULT_SKYLIGHT_STRENGTH,
            min_sky_floor: DEFAULT_MIN_SKY_FLOOR,
            micro_shadow_strength: DEFAULT_MICRO_SHADOW_STRENGTH,
            rain_occlusion_strength: DEFAULT_RAIN_OCC_STRENGTH,
            debug_mode: 0,
        }
    }
}

impl From<SkylightingConfig> for SkylightingTuning {
    fn from(c: SkylightingConfig) -> Self {
        Self {
            enabled: c.enabled,
            strength: c.strength,
            min_sky_floor: c.min_sky_floor,
            micro_shadow_strength: c.micro_shadow_strength,
            rain_occlusion_strength: c.rain_occlusion_strength,
            debug_mode: c.debug_mode,
            ..Self::default()
        }
    }
}

impl SkylightingConfig {
    pub fn to_tuning(self, materials: MaterialsConfig) -> SkylightingTuning {
        SkylightingTuning {
            enabled: self.enabled,
            strength: self.strength,
            min_sky_floor: self.min_sky_floor,
            micro_shadow_strength: self.micro_shadow_strength,
            rain_occlusion_strength: self.rain_occlusion_strength,
            debug_mode: self.debug_mode,
            fidelity_stage: 0,
            normal_relief_strength: materials.normal_relief_strength,
            cavity_strength: materials.cavity_strength,
            world_pbr_enabled: materials.world_pbr_enabled,
            world_pbr_strength: materials.world_pbr_strength,
            foliage_specular_strength: materials.foliage_specular_strength,
        }
    }

    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength = sanitize_f32(self.strength, d.strength, SKYLIGHT_STRENGTH_RANGE);
        self.min_sky_floor = sanitize_f32(self.min_sky_floor, d.min_sky_floor, SKYLIGHT_MIN_FLOOR_RANGE);
        self.micro_shadow_strength =
            sanitize_f32(self.micro_shadow_strength, d.micro_shadow_strength, MICRO_SHADOW_STRENGTH_RANGE);
        self.rain_occlusion_strength =
            sanitize_f32(self.rain_occlusion_strength, d.rain_occlusion_strength, RAIN_OCC_STRENGTH_RANGE);
        self.debug_mode = self.debug_mode.min(2);
    }
}

/// Phase M1 + M2 live world material relief, cavity AO, procedural PBR synthesis,
/// and foliage waxy specular controls (packed into `@group(0) @binding(62)`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct MaterialsConfig {
    pub normal_relief_strength: f32,
    pub cavity_strength: f32,
    pub world_pbr_enabled: bool,
    pub world_pbr_strength: f32,
    pub foliage_specular_strength: f32,
}

impl Default for MaterialsConfig {
    fn default() -> Self {
        Self {
            normal_relief_strength: DEFAULT_NORMAL_RELIEF_STRENGTH,
            cavity_strength: DEFAULT_CAVITY_STRENGTH,
            world_pbr_enabled: true,
            world_pbr_strength: DEFAULT_WORLD_PBR_STRENGTH,
            foliage_specular_strength: DEFAULT_FOLIAGE_SPECULAR_STRENGTH,
        }
    }
}

impl MaterialsConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.normal_relief_strength =
            sanitize_f32(self.normal_relief_strength, d.normal_relief_strength, NORMAL_RELIEF_STRENGTH_RANGE);
        self.cavity_strength =
            sanitize_f32(self.cavity_strength, d.cavity_strength, CAVITY_STRENGTH_RANGE);
        self.world_pbr_strength =
            sanitize_f32(self.world_pbr_strength, d.world_pbr_strength, WORLD_PBR_STRENGTH_RANGE);
        self.foliage_specular_strength =
            sanitize_f32(self.foliage_specular_strength, d.foliage_specular_strength, FOLIAGE_SPECULAR_STRENGTH_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SectionGradeConfig {
    pub saturation: f32,
    pub gamma: f32,
    pub gain: f32,
    pub lift: f32,
}

impl Default for SectionGradeConfig {
    fn default() -> Self {
        let d = SectionGrading::default();
        Self { saturation: d.saturation, gamma: d.gamma, gain: d.gain, lift: d.lift }
    }
}

impl SectionGradeConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.saturation = sanitize_f32(self.saturation, d.saturation, SECTION_SATURATION_RANGE);
        self.gamma = sanitize_f32(self.gamma, d.gamma, SECTION_GAMMA_RANGE);
        self.gain = sanitize_f32(self.gain, d.gain, SECTION_GAIN_RANGE);
        self.lift = sanitize_f32(self.lift, d.lift, SECTION_LIFT_RANGE);
    }

    pub fn from_preset(s: SectionGrading) -> Self {
        Self { saturation: s.saturation, gamma: s.gamma, gain: s.gain, lift: s.lift }
    }

    pub fn to_preset(self) -> SectionGrading {
        SectionGrading {
            saturation: self.saturation,
            gamma: self.gamma,
            gain: self.gain,
            lift: self.lift,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct LightingSlotConfig {
    pub sun: f32,
    pub sky: f32,
    pub ambient: f32,
    pub ao: f32,
}

impl Default for LightingSlotConfig {
    fn default() -> Self {
        let d = LightingSlot::default();
        Self { sun: d.sun, sky: d.sky, ambient: d.ambient, ao: d.ao }
    }
}

impl LightingSlotConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.sun = sanitize_f32(self.sun, d.sun, LIGHTING_SCALE_RANGE);
        self.sky = sanitize_f32(self.sky, d.sky, LIGHTING_SCALE_RANGE);
        self.ambient = sanitize_f32(self.ambient, d.ambient, LIGHTING_SCALE_RANGE);
        self.ao = sanitize_f32(self.ao, d.ao, AO_SCALE_RANGE);
    }

    pub fn from_slot(s: LightingSlot) -> Self {
        Self { sun: s.sun, sky: s.sky, ambient: s.ambient, ao: s.ao }
    }

    pub fn to_slot(self) -> LightingSlot {
        LightingSlot { sun: self.sun, sky: self.sky, ambient: self.ambient, ao: self.ao, ..LightingSlot::default() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LightingPresetConfig {
    pub day: LightingSlotConfig,
    pub sunset: LightingSlotConfig,
    pub night: LightingSlotConfig,
    pub interior: LightingSlotConfig,
}

impl LightingPresetConfig {
    pub fn clamp_all(&mut self) {
        self.day.clamp_all();
        self.sunset.clamp_all();
        self.night.clamp_all();
        self.interior.clamp_all();
    }

    pub fn from_preset(l: LightingPreset) -> Self {
        Self {
            day: LightingSlotConfig::from_slot(l.day),
            sunset: LightingSlotConfig::from_slot(l.sunset),
            night: LightingSlotConfig::from_slot(l.night),
            interior: LightingSlotConfig::from_slot(l.interior),
        }
    }

    pub fn to_preset(self) -> LightingPreset {
        LightingPreset {
            day: self.day.to_slot(),
            sunset: self.sunset.to_slot(),
            night: self.night.to_slot(),
            interior: self.interior.to_slot(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct VisualPresetConfig {
    /// Cumulative physical renderer overrides. Zero leaves the selected preset alone.
    pub fidelity_stage: u32,
    pub daylight_tint: f32,
    pub enabled: bool,
    pub curve: String,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub temperature: f32,
    pub tint: f32,
    pub post_saturation: f32,
    pub shadows: SectionGradeConfig,
    pub midtones: SectionGradeConfig,
    pub highlights_section: SectionGradeConfig,
    pub bloom_intensity: f32,
    pub bloom_threshold: f32,
    pub bloom_halation: f32,
    pub sharpening: f32,
    pub warmth: f32,
    pub vignette: f32,
    pub film_grain: f32,
    pub adapt_ev_bias: f32,
    pub adapt_speed: f32,
    pub lighting: LightingPresetConfig,
    pub fog_density: f32,
    pub haze_density: f32,
    pub sky_saturation: f32,
    pub shafts_strength: f32,
    pub lut_file: String,
    pub lut_strength: f32,
}

impl Default for VisualPresetConfig {
    fn default() -> Self {
        Self::from_tone_preset(&TonePreset::default_preset())
    }
}

impl VisualPresetConfig {
    pub fn from_tone_preset(p: &TonePreset) -> Self {
        Self {
            fidelity_stage: 0,
            daylight_tint: 0.25,
            enabled: false,
            curve: p.curve.as_str().to_string(),
            exposure: p.exposure,
            contrast: p.contrast,
            highlights: p.highlights,
            temperature: p.temperature,
            tint: p.tint,
            post_saturation: p.post_saturation,
            shadows: SectionGradeConfig::from_preset(p.shadows),
            midtones: SectionGradeConfig::from_preset(p.midtones),
            highlights_section: SectionGradeConfig::from_preset(p.highlights_grade),
            bloom_intensity: p.bloom.intensity,
            bloom_threshold: p.bloom.threshold,
            bloom_halation: p.bloom.halation,
            sharpening: p.post.sharpening,
            warmth: p.post.warmth,
            vignette: p.post.vignette,
            film_grain: p.post.film_grain,
            adapt_ev_bias: p.adaptation.ev_bias,
            adapt_speed: p.adaptation.speed,
            lighting: LightingPresetConfig::from_preset(p.lighting),
            fog_density: p.atmosphere.fog_density,
            haze_density: p.atmosphere.haze,
            sky_saturation: p.atmosphere.sky_saturation,
            shafts_strength: p.atmosphere.shafts,
            lut_file: p.lut.file.clone().unwrap_or_default(),
            lut_strength: p.lut.strength,
        }
    }

    pub fn parsed_curve(&self) -> PresetCurve {
        PresetCurve::parse(&self.curve).unwrap_or(PresetCurve::Default)
    }

    pub fn to_tone_preset(&self) -> TonePreset {
        let mut c = self.clone();
        c.clamp_all();
        TonePreset {
            name: "Overlay Custom".into(),
            author: None,
            description: None,
            curve: c.parsed_curve(),
            exposure: c.exposure,
            exposure_periods: crate::tone_presets::ExposurePeriods::default(),
            contrast: c.contrast,
            highlights: c.highlights,
            temperature: c.temperature,
            tint: c.tint,
            post_saturation: c.post_saturation,
            shadows: c.shadows.to_preset(),
            midtones: c.midtones.to_preset(),
            highlights_grade: c.highlights_section.to_preset(),
            bloom: BloomPreset {
                intensity: c.bloom_intensity,
                threshold: c.bloom_threshold,
                halation: c.bloom_halation,
                ..BloomPreset::default()
            },
            post: PostPreset {
                sharpening: c.sharpening,
                warmth: c.warmth,
                vignette: c.vignette,
                film_grain: c.film_grain,
                ..PostPreset::default()
            },
            split_tone: crate::tone_presets::SplitTonePreset::default(),
            lighting: c.lighting.to_preset(),
            adaptation: AdaptationPreset {
                ev_bias: c.adapt_ev_bias,
                speed: c.adapt_speed,
                ..AdaptationPreset::default()
            },
            atmosphere: AtmospherePreset {
                fog_density: c.fog_density,
                haze: c.haze_density,
                sky_saturation: c.sky_saturation,
                shafts: c.shafts_strength,
                ..AtmospherePreset::default()
            },
            lut: LutPreset {
                file: if c.lut_file.trim().is_empty() {
                    None
                } else {
                    crate::lut::validate_lut_rel_path(&c.lut_file).ok()
                },
                strength: c.lut_strength,
            },
        }
    }

    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.fidelity_stage = self.fidelity_stage.min(3);
        self.daylight_tint = sanitize_f32(self.daylight_tint, d.daylight_tint, (0.0, 1.0));
        self.curve = self.parsed_curve().as_str().to_string();
        self.exposure = sanitize_f32(self.exposure, d.exposure, EXPOSURE_RANGE);
        self.contrast = sanitize_f32(self.contrast, d.contrast, CONTRAST_RANGE);
        self.highlights = sanitize_f32(self.highlights, d.highlights, HIGHLIGHTS_RANGE);
        self.temperature = sanitize_f32(self.temperature, d.temperature, TEMPERATURE_RANGE);
        self.tint = sanitize_f32(self.tint, d.tint, TINT_RANGE);
        self.post_saturation = sanitize_f32(self.post_saturation, d.post_saturation, POST_SATURATION_RANGE);
        self.shadows.clamp_all();
        self.midtones.clamp_all();
        self.highlights_section.clamp_all();
        self.bloom_intensity = sanitize_f32(self.bloom_intensity, d.bloom_intensity, BLOOM_INTENSITY_RANGE);
        self.bloom_threshold = sanitize_f32(self.bloom_threshold, d.bloom_threshold, BLOOM_THRESHOLD_RANGE);
        self.bloom_halation = sanitize_f32(self.bloom_halation, d.bloom_halation, BLOOM_HALATION_RANGE);
        self.sharpening = sanitize_f32(self.sharpening, d.sharpening, SHARPENING_RANGE);
        self.warmth = sanitize_f32(self.warmth, d.warmth, WARMTH_RANGE);
        self.vignette = sanitize_f32(self.vignette, d.vignette, VIGNETTE_RANGE);
        self.film_grain = sanitize_f32(self.film_grain, d.film_grain, FILM_GRAIN_RANGE);
        self.adapt_ev_bias = sanitize_f32(self.adapt_ev_bias, d.adapt_ev_bias, ADAPT_EV_BIAS_RANGE);
        self.adapt_speed = sanitize_f32(self.adapt_speed, d.adapt_speed, ADAPT_SPEED_RANGE);
        self.lighting.clamp_all();
        self.fog_density = sanitize_f32(self.fog_density, d.fog_density, PRESET_FOG_DENSITY_RANGE);
        self.haze_density = sanitize_f32(self.haze_density, d.haze_density, HAZE_SCALE_RANGE);
        self.sky_saturation = sanitize_f32(self.sky_saturation, d.sky_saturation, SKY_SATURATION_RANGE);
        self.shafts_strength = sanitize_f32(self.shafts_strength, d.shafts_strength, SHAFTS_SCALE_RANGE);
        let trimmed_lut = self.lut_file.trim();
        self.lut_file = if trimmed_lut.is_empty() {
            String::new()
        } else {
            crate::lut::validate_lut_rel_path(trimmed_lut).unwrap_or_default()
        };
        self.lut_strength = sanitize_f32(self.lut_strength, 1.0, (0.0, 1.0));
    }

    pub fn is_tonemapping_dirty(&self, other: &Self) -> bool {
        self.enabled != other.enabled
            || self.fidelity_stage != other.fidelity_stage
            || (self.daylight_tint - other.daylight_tint).abs() > 1e-4
            || self.curve != other.curve
            || (self.exposure - other.exposure).abs() > 1e-4
            || (self.contrast - other.contrast).abs() > 1e-4
            || (self.highlights - other.highlights).abs() > 1e-4
            || (self.temperature - other.temperature).abs() > 1e-4
            || (self.tint - other.tint).abs() > 1e-4
            || (self.post_saturation - other.post_saturation).abs() > 1e-4
            || self.lut_file != other.lut_file
            || (self.lut_strength - other.lut_strength).abs() > 1e-4
            || self.shadows != other.shadows
            || self.midtones != other.midtones
            || self.highlights_section != other.highlights_section
    }

    pub fn is_stage2_post_dirty(&self, other: &Self) -> bool {
        (self.bloom_intensity - other.bloom_intensity).abs() > 1e-4
            || (self.bloom_threshold - other.bloom_threshold).abs() > 1e-4
            || (self.bloom_halation - other.bloom_halation).abs() > 1e-4
            || (self.sharpening - other.sharpening).abs() > 1e-4
            || (self.warmth - other.warmth).abs() > 1e-4
            || (self.vignette - other.vignette).abs() > 1e-4
            || (self.film_grain - other.film_grain).abs() > 1e-4
            || (self.adapt_ev_bias - other.adapt_ev_bias).abs() > 1e-4
            || (self.adapt_speed - other.adapt_speed).abs() > 1e-4
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct PbrDofConfig {
    pub enabled: bool,
    pub quality: u32,
    pub aperture: f32,
    pub focal_length: f32,
    pub sensor_size: f32,
    pub crop_factor: f32,
    pub lens_breathing: f32,
    pub max_blur: f32,
    pub near_blur: f32,
    pub far_blur: f32,
    pub manual_focus: f32,
    pub focus_speed: f32,
    pub focus_deadband: f32,
    pub bokeh_blades: u32,
    pub blade_curvature: f32,
    pub aperture_rotation: f32,
    pub anamorphic_squeeze: f32,
    pub cat_eye: f32,
    pub pupil_clipping: f32,
    pub optical_vignetting: f32,
    pub bokeh_distortion: f32,
    pub spherical_aberration: f32,
    pub chromatic_aberration: f32,
    pub onion_ring: f32,
    pub bokeh_highlight: f32,
    pub scatter_enabled: bool,
    pub scatter_threshold: f32,
    pub scatter_intensity: f32,
    pub scatter_max_sprites: u32,
    pub diffraction: f32,
    pub temporal_stability: f32,
    pub weapon_blur: f32,
    pub ads_aperture_scale: f32,
    pub ads_weapon_blur: f32,
    pub ads_clear_radius: f32,
    pub pipboy_blur: f32,
    pub pipboy_focus: f32,
    pub dialogue_aperture: f32,
    pub distant_blur: bool,
    pub distant_blur_start: f32,
    pub distant_blur_end: f32,
    pub distant_blur_strength: f32,
    pub debug_view: u32,
}

impl Default for PbrDofConfig {
    fn default() -> Self {
        let d = PbrDofTuning::default();
        Self {
            enabled: d.enabled,
            quality: d.quality,
            aperture: d.aperture,
            focal_length: d.focal_length,
            sensor_size: d.sensor_size,
            crop_factor: d.crop_factor,
            lens_breathing: d.lens_breathing,
            max_blur: d.max_blur,
            near_blur: d.near_blur,
            far_blur: d.far_blur,
            manual_focus: d.manual_focus,
            focus_speed: d.focus_speed,
            focus_deadband: d.focus_deadband,
            bokeh_blades: d.bokeh_blades,
            blade_curvature: d.blade_curvature,
            aperture_rotation: d.aperture_rotation,
            anamorphic_squeeze: d.anamorphic_squeeze,
            cat_eye: d.cat_eye,
            pupil_clipping: d.pupil_clipping,
            optical_vignetting: d.optical_vignetting,
            bokeh_distortion: d.bokeh_distortion,
            spherical_aberration: d.spherical_aberration,
            chromatic_aberration: d.chromatic_aberration,
            onion_ring: d.onion_ring,
            bokeh_highlight: d.bokeh_highlight,
            scatter_enabled: d.scatter_enabled,
            scatter_threshold: d.scatter_threshold,
            scatter_intensity: d.scatter_intensity,
            scatter_max_sprites: d.scatter_max_sprites,
            diffraction: d.diffraction,
            temporal_stability: d.temporal_stability,
            weapon_blur: d.weapon_blur,
            ads_aperture_scale: d.ads_aperture_scale,
            ads_weapon_blur: d.ads_weapon_blur,
            ads_clear_radius: d.ads_clear_radius,
            pipboy_blur: d.pipboy_blur,
            pipboy_focus: d.pipboy_focus,
            dialogue_aperture: d.dialogue_aperture,
            distant_blur: d.distant_blur,
            distant_blur_start: d.distant_blur_start,
            distant_blur_end: d.distant_blur_end,
            distant_blur_strength: d.distant_blur_strength,
            debug_view: d.debug_view,
        }
    }
}

impl From<PbrDofConfig> for PbrDofTuning {
    fn from(c: PbrDofConfig) -> Self {
        Self {
            enabled: c.enabled,
            quality: c.quality,
            aperture: c.aperture,
            focal_length: c.focal_length,
            sensor_size: c.sensor_size,
            crop_factor: c.crop_factor,
            lens_breathing: c.lens_breathing,
            max_blur: c.max_blur,
            near_blur: c.near_blur,
            far_blur: c.far_blur,
            manual_focus: c.manual_focus,
            focus_speed: c.focus_speed,
            focus_deadband: c.focus_deadband,
            bokeh_blades: c.bokeh_blades,
            blade_curvature: c.blade_curvature,
            aperture_rotation: c.aperture_rotation,
            anamorphic_squeeze: c.anamorphic_squeeze,
            cat_eye: c.cat_eye,
            pupil_clipping: c.pupil_clipping,
            optical_vignetting: c.optical_vignetting,
            bokeh_distortion: c.bokeh_distortion,
            spherical_aberration: c.spherical_aberration,
            chromatic_aberration: c.chromatic_aberration,
            onion_ring: c.onion_ring,
            bokeh_highlight: c.bokeh_highlight,
            scatter_enabled: c.scatter_enabled,
            scatter_threshold: c.scatter_threshold,
            scatter_intensity: c.scatter_intensity,
            scatter_max_sprites: c.scatter_max_sprites,
            diffraction: c.diffraction,
            temporal_stability: c.temporal_stability,
            weapon_blur: c.weapon_blur,
            ads_aperture_scale: c.ads_aperture_scale,
            ads_weapon_blur: c.ads_weapon_blur,
            ads_clear_radius: c.ads_clear_radius,
            pipboy_blur: c.pipboy_blur,
            pipboy_focus: c.pipboy_focus,
            dialogue_aperture: c.dialogue_aperture,
            distant_blur: c.distant_blur,
            distant_blur_start: c.distant_blur_start,
            distant_blur_end: c.distant_blur_end,
            distant_blur_strength: c.distant_blur_strength,
            debug_view: c.debug_view,
        }
    }
}

impl PbrDofConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.quality = self.quality.min(2);
        self.aperture = sanitize_f32(self.aperture, d.aperture, DOF_APERTURE_RANGE);
        self.focal_length = sanitize_f32(self.focal_length, d.focal_length, DOF_FOCAL_LENGTH_RANGE);
        self.sensor_size = sanitize_f32(self.sensor_size, d.sensor_size, DOF_SENSOR_SIZE_RANGE);
        self.crop_factor = sanitize_f32(self.crop_factor, d.crop_factor, DOF_CROP_FACTOR_RANGE);
        self.lens_breathing = sanitize_f32(self.lens_breathing, d.lens_breathing, (0.0, 1.0));
        self.max_blur = sanitize_f32(self.max_blur, d.max_blur, DOF_MAX_BLUR_RANGE);
        self.near_blur = sanitize_f32(self.near_blur, d.near_blur, DOF_BLUR_SCALE_RANGE);
        self.far_blur = sanitize_f32(self.far_blur, d.far_blur, DOF_BLUR_SCALE_RANGE);
        self.manual_focus = sanitize_f32(self.manual_focus, d.manual_focus, DOF_MANUAL_FOCUS_RANGE);
        self.focus_speed = sanitize_f32(self.focus_speed, d.focus_speed, DOF_FOCUS_SPEED_RANGE);
        self.focus_deadband = sanitize_f32(self.focus_deadband, d.focus_deadband, DOF_FOCUS_DEADBAND_RANGE);
        self.bokeh_blades = if self.bokeh_blades < 5 { 0 } else { self.bokeh_blades.min(9) };
        self.blade_curvature = sanitize_f32(self.blade_curvature, d.blade_curvature, (0.0, 1.0));
        self.aperture_rotation = sanitize_f32(self.aperture_rotation, d.aperture_rotation, DOF_ROTATION_RANGE);
        self.anamorphic_squeeze = sanitize_f32(self.anamorphic_squeeze, d.anamorphic_squeeze, DOF_ANAMORPHIC_RANGE);
        self.cat_eye = sanitize_f32(self.cat_eye, d.cat_eye, (0.0, 1.0));
        self.pupil_clipping = sanitize_f32(self.pupil_clipping, d.pupil_clipping, (0.0, 1.0));
        self.optical_vignetting = sanitize_f32(self.optical_vignetting, d.optical_vignetting, (0.0, 1.0));
        self.bokeh_distortion = sanitize_f32(self.bokeh_distortion, d.bokeh_distortion, DOF_DISTORTION_RANGE);
        self.spherical_aberration = sanitize_f32(self.spherical_aberration, d.spherical_aberration, DOF_SPHERICAL_RANGE);
        self.chromatic_aberration = sanitize_f32(self.chromatic_aberration, d.chromatic_aberration, (0.0, 1.0));
        self.onion_ring = sanitize_f32(self.onion_ring, d.onion_ring, (0.0, 1.0));
        self.bokeh_highlight = sanitize_f32(self.bokeh_highlight, d.bokeh_highlight, DOF_HIGHLIGHT_RANGE);
        self.scatter_threshold = sanitize_f32(self.scatter_threshold, d.scatter_threshold, DOF_SCATTER_THRESH_RANGE);
        self.scatter_intensity = sanitize_f32(self.scatter_intensity, d.scatter_intensity, DOF_SCATTER_INTENS_RANGE);
        self.scatter_max_sprites = self.scatter_max_sprites.clamp(DOF_SPRITES_RANGE.0, DOF_SPRITES_RANGE.1);
        self.diffraction = sanitize_f32(self.diffraction, d.diffraction, (0.0, 1.0));
        self.temporal_stability = sanitize_f32(self.temporal_stability, d.temporal_stability, DOF_TEMPORAL_RANGE);
        self.weapon_blur = sanitize_f32(self.weapon_blur, d.weapon_blur, (0.0, 1.0));
        self.ads_aperture_scale = sanitize_f32(self.ads_aperture_scale, d.ads_aperture_scale, DOF_ADS_APERTURE_RANGE);
        self.ads_weapon_blur = sanitize_f32(self.ads_weapon_blur, d.ads_weapon_blur, (0.0, 1.0));
        self.ads_clear_radius = sanitize_f32(self.ads_clear_radius, d.ads_clear_radius, DOF_ADS_CLEAR_RANGE);
        self.pipboy_blur = sanitize_f32(self.pipboy_blur, d.pipboy_blur, DOF_BLUR_SCALE_RANGE);
        self.pipboy_focus = sanitize_f32(self.pipboy_focus, d.pipboy_focus, DOF_PIPBOY_FOCUS_RANGE);
        self.dialogue_aperture = sanitize_f32(self.dialogue_aperture, d.dialogue_aperture, DOF_APERTURE_RANGE);
        self.distant_blur_start = sanitize_f32(self.distant_blur_start, d.distant_blur_start, DOF_DISTANT_START_RANGE);
        self.distant_blur_end = sanitize_f32(self.distant_blur_end, d.distant_blur_end, DOF_DISTANT_END_RANGE).max(self.distant_blur_start + 1000.0);
        self.distant_blur_strength = sanitize_f32(self.distant_blur_strength, d.distant_blur_strength, DOF_DISTANT_STRENGTH_RANGE);
        self.debug_view = self.debug_view.min(12);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct CloudConfig {
    pub density: f32,
    pub steps: u32,
    pub shape: f32,
    pub erosion: f32,
    pub wisp: f32,
    pub sun_colour: f32,
    pub night_pull: f32,
    pub forward: f32,
    pub backscatter: f32,
    pub sun_gain: f32,
    pub level_weight: f32,
    pub powder: f32,
    /// 0 = Weather Mix (Auto), 1 = Sheet, 2 = Cumulus, 3 = Tower
    pub forced_type: u32,
    /// 0 = Off, 1..=9 = CloudView variants
    pub debug_view: u32,
    /// Use Physical Cloud Archetype march instead of Classic Refined march (`#6078`).
    pub physical_archetypes: bool,
    /// Compose GPU cloud-aware sky IBL cubemaps (`#6078`).
    pub cloud_ibl: bool,
    /// 8 km high-altitude cirrus veil strength multiplier (`0.0` = off, `1.0` = default).
    pub cirrus_scale: f32,
    /// Live cloud shadow strength multiplier (`0.0`..=`1.5`, default `1.0`).
    pub shadow_strength: f32,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            density: START_VALUES.density,
            steps: VIEW_STEPS,
            shape: START_VALUES.shape,
            erosion: START_VALUES.erosion,
            wisp: START_WISP,
            sun_colour: START_LIGHT.sun_colour,
            night_pull: START_LIGHT.night_pull,
            forward: START_LIGHT.weights[LightWeight::Forward.index()],
            backscatter: START_LIGHT.weights[LightWeight::Backscatter.index()],
            sun_gain: START_LIGHT.weights[LightWeight::Sun.index()],
            level_weight: START_LIGHT.weights[LightWeight::Level.index()],
            powder: START_LIGHT.weights[LightWeight::Powder.index()],
            forced_type: 0,
            debug_view: 0,
            physical_archetypes: true,
            cloud_ibl: true,
            cirrus_scale: 1.0,
            shadow_strength: 1.0,
        }
    }
}

pub fn cloud_view_from_u32(v: u32) -> CloudView {
    match v {
        1 => CloudView::Cover,
        2 => CloudView::Vigour,
        3 => CloudView::Count,
        4 => CloudView::Noise,
        5 => CloudView::Sun,
        6 => CloudView::Ambient,
        7 => CloudView::Depth,
        8 => CloudView::Opacity,
        9 => CloudView::BodyHeight,
        _ => CloudView::None,
    }
}

impl CloudConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.density = sanitize_f32(self.density, d.density, CLOUD_DENSITY_RANGE);
        self.steps = self.steps.clamp(CLOUD_STEPS_RANGE.0, CLOUD_STEPS_RANGE.1);
        self.shape = sanitize_f32(self.shape, d.shape, CLOUD_STRENGTH_RANGE);
        self.erosion = sanitize_f32(self.erosion, d.erosion, CLOUD_STRENGTH_RANGE);
        self.wisp = sanitize_f32(self.wisp, d.wisp, CLOUD_STRENGTH_RANGE);
        self.sun_colour = sanitize_f32(self.sun_colour, d.sun_colour, CLOUD_SUN_COLOUR_RANGE);
        self.night_pull = sanitize_f32(self.night_pull, d.night_pull, CLOUD_NIGHT_PULL_RANGE);
        self.forward = sanitize_f32(self.forward, d.forward, CLOUD_WEIGHT_RANGE);
        self.backscatter = sanitize_f32(self.backscatter, d.backscatter, CLOUD_WEIGHT_RANGE);
        self.sun_gain = sanitize_f32(self.sun_gain, d.sun_gain, CLOUD_WEIGHT_RANGE);
        self.level_weight = sanitize_f32(self.level_weight, d.level_weight, CLOUD_WEIGHT_RANGE);
        self.powder = sanitize_f32(self.powder, d.powder, CLOUD_WEIGHT_RANGE);
        self.forced_type = self.forced_type.min(3);
        self.debug_view = self.debug_view.min(9);
        self.cirrus_scale = sanitize_f32(self.cirrus_scale, d.cirrus_scale, CLOUD_CIRRUS_SCALE_RANGE);
        self.shadow_strength = sanitize_f32(self.shadow_strength, d.shadow_strength, CLOUD_SHADOW_STRENGTH_RANGE);
    }

    pub fn to_shadow_tuning(self) -> CloudShadowTuning {
        CloudShadowTuning { strength_scale: self.shadow_strength }
    }

    pub fn to_archetype_tuning(self) -> CloudArchetypeTuning {
        CloudArchetypeTuning {
            enabled: self.physical_archetypes,
            cloud_ibl: self.cloud_ibl,
            cirrus_scale: self.cirrus_scale,
        }
    }

    pub fn to_tune_overrides(self) -> TuneOverrides {
        let d = Self::default();
        let diff = |a: f32, b: f32| (a - b).abs() > 1e-4;
        let mut weights = [None; LIGHT_WEIGHTS];
        if diff(self.forward, d.forward) {
            weights[LightWeight::Forward.index()] = Some(self.forward);
        }
        if diff(self.backscatter, d.backscatter) {
            weights[LightWeight::Backscatter.index()] = Some(self.backscatter);
        }
        if diff(self.sun_gain, d.sun_gain) {
            weights[LightWeight::Sun.index()] = Some(self.sun_gain);
        }
        if diff(self.level_weight, d.level_weight) {
            weights[LightWeight::Level.index()] = Some(self.level_weight);
        }
        if diff(self.powder, d.powder) {
            weights[LightWeight::Powder.index()] = Some(self.powder);
        }
        TuneOverrides {
            density: diff(self.density, d.density).then_some(self.density),
            steps: (self.steps != d.steps).then_some(self.steps),
            view: (self.debug_view != 0).then_some(cloud_view_from_u32(self.debug_view)),
            forced: match self.forced_type {
                1 => Some(Some(CloudType::Sheet)),
                2 => Some(Some(CloudType::Cumulus)),
                3 => Some(Some(CloudType::Tower)),
                _ => None,
            },
            shape: diff(self.shape, d.shape).then_some(self.shape),
            erosion: diff(self.erosion, d.erosion).then_some(self.erosion),
            weights,
            sun_colour: diff(self.sun_colour, d.sun_colour).then_some(self.sun_colour),
            night_pull: diff(self.night_pull, d.night_pull).then_some(self.night_pull),
            wisp: diff(self.wisp, d.wisp).then_some(self.wisp),
            ..TuneOverrides::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SsgiConfig {
    pub strength_scale: f32,
    pub radius_scale: f32,
    pub debug_view: bool,
}

impl Default for SsgiConfig {
    fn default() -> Self {
        Self {
            strength_scale: 1.0,
            radius_scale: 1.0,
            debug_view: false,
        }
    }
}

impl From<SsgiTuning> for SsgiConfig {
    fn from(t: SsgiTuning) -> Self {
        Self {
            strength_scale: t.strength_scale,
            radius_scale: t.radius_scale,
            debug_view: t.debug_view,
        }
    }
}

impl From<SsgiConfig> for SsgiTuning {
    fn from(c: SsgiConfig) -> Self {
        Self {
            strength_scale: c.strength_scale,
            radius_scale: c.radius_scale,
            debug_view: c.debug_view,
        }
    }
}

impl SsgiConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength_scale = sanitize_f32(self.strength_scale, d.strength_scale, SSGI_STRENGTH_SCALE_RANGE);
        self.radius_scale = sanitize_f32(self.radius_scale, d.radius_scale, SSGI_RADIUS_SCALE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct AoConfig {
    pub radius: f32,
    pub strength_scale: f32,
    pub fade_start: f32,
    pub fade_end: f32,
    pub lamps: f32,
    pub exponent: f32,
    pub multibounce: bool,
    pub debug_view: bool,
    pub bent_normals: bool,
}

impl Default for AoConfig {
    fn default() -> Self {
        Self::from(AoTuning::default())
    }
}

impl From<AoTuning> for AoConfig {
    fn from(t: AoTuning) -> Self {
        Self {
            radius: t.radius,
            strength_scale: t.strength_scale,
            fade_start: t.fade_start,
            fade_end: t.fade_end,
            lamps: t.lamps,
            exponent: t.exponent,
            multibounce: t.multibounce,
            debug_view: t.debug_view,
            bent_normals: t.bent_normals,
        }
    }
}

impl From<AoConfig> for AoTuning {
    fn from(c: AoConfig) -> Self {
        Self {
            radius: c.radius,
            strength_scale: c.strength_scale,
            fade_start: c.fade_start,
            fade_end: c.fade_end,
            lamps: c.lamps,
            exponent: c.exponent,
            multibounce: c.multibounce,
            debug_view: c.debug_view,
            bent_normals: c.bent_normals,
        }
    }
}

impl AoConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.radius = sanitize_f32(self.radius, d.radius, AO_RADIUS_RANGE);
        self.strength_scale = sanitize_f32(self.strength_scale, d.strength_scale, AO_STRENGTH_SCALE_RANGE);
        self.fade_start = sanitize_f32(self.fade_start, d.fade_start, AO_FADE_START_RANGE);
        self.fade_end = sanitize_f32(self.fade_end, d.fade_end, AO_FADE_END_RANGE).max(self.fade_start + 500.0);
        self.lamps = sanitize_f32(self.lamps, d.lamps, AO_LAMPS_RANGE);
        self.exponent = sanitize_f32(self.exponent, d.exponent, AO_EXPONENT_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct AerialConfig {
    pub strength_scale: f32,
    pub dome_mix_scale: f32,
    pub lobe_scale: f32,
    pub physical_lut: bool,
}

impl Default for AerialConfig {
    fn default() -> Self {
        Self::from(AerialTuning::default())
    }
}

impl From<AerialTuning> for AerialConfig {
    fn from(t: AerialTuning) -> Self {
        Self {
            strength_scale: t.strength_scale,
            dome_mix_scale: t.dome_mix_scale,
            lobe_scale: t.lobe_scale,
            physical_lut: t.physical_lut,
        }
    }
}

impl From<AerialConfig> for AerialTuning {
    fn from(c: AerialConfig) -> Self {
        Self {
            strength_scale: c.strength_scale,
            dome_mix_scale: c.dome_mix_scale,
            lobe_scale: c.lobe_scale,
            physical_lut: c.physical_lut,
        }
    }
}

impl AerialConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength_scale = sanitize_f32(self.strength_scale, d.strength_scale, AERIAL_SCALE_RANGE);
        self.dome_mix_scale = sanitize_f32(self.dome_mix_scale, d.dome_mix_scale, AERIAL_SCALE_RANGE);
        self.lobe_scale = sanitize_f32(self.lobe_scale, d.lobe_scale, AERIAL_SCALE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct HazeConfig {
    pub density_scale: f32,
    pub sun_mix: f32,
}

impl Default for HazeConfig {
    fn default() -> Self {
        Self::from(HazeTuning::default())
    }
}

impl From<HazeTuning> for HazeConfig {
    fn from(t: HazeTuning) -> Self {
        Self {
            density_scale: t.density_scale,
            sun_mix: t.sun_mix,
        }
    }
}

impl From<HazeConfig> for HazeTuning {
    fn from(c: HazeConfig) -> Self {
        Self {
            density_scale: c.density_scale,
            sun_mix: c.sun_mix,
        }
    }
}

impl HazeConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.density_scale = sanitize_f32(self.density_scale, d.density_scale, HAZE_DENSITY_SCALE_RANGE);
        self.sun_mix = sanitize_f32(self.sun_mix, d.sun_mix, HAZE_SUN_MIX_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct HeatHazeConfig {
    pub amplitude_scale: f32,
    pub horizontal_share: f32,
    pub far_start: f32,
    pub far_full: f32,
    pub force_strength: bool,
    pub mask_view: bool,
}

impl Default for HeatHazeConfig {
    fn default() -> Self {
        Self::from(HeatHazeTuning::default())
    }
}

impl From<HeatHazeTuning> for HeatHazeConfig {
    fn from(t: HeatHazeTuning) -> Self {
        Self {
            amplitude_scale: t.amplitude_scale,
            horizontal_share: t.horizontal_share,
            far_start: t.far_start,
            far_full: t.far_full,
            force_strength: t.force_strength,
            mask_view: t.mask_view,
        }
    }
}

impl From<HeatHazeConfig> for HeatHazeTuning {
    fn from(c: HeatHazeConfig) -> Self {
        Self {
            amplitude_scale: c.amplitude_scale,
            horizontal_share: c.horizontal_share,
            far_start: c.far_start,
            far_full: c.far_full,
            force_strength: c.force_strength,
            mask_view: c.mask_view,
        }
    }
}

impl HeatHazeConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.amplitude_scale = sanitize_f32(self.amplitude_scale, d.amplitude_scale, HEAT_AMP_SCALE_RANGE);
        self.horizontal_share = sanitize_f32(self.horizontal_share, d.horizontal_share, HEAT_HORIZ_SHARE_RANGE);
        self.far_start = sanitize_f32(self.far_start, d.far_start, HEAT_FAR_START_RANGE);
        self.far_full = sanitize_f32(self.far_full, d.far_full, HEAT_FAR_FULL_RANGE).max(self.far_start + 1000.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShaftsConfig {
    pub strength_scale: f32,
    pub length: f32,
    pub source_radius: f32,
}

impl Default for ShaftsConfig {
    fn default() -> Self {
        Self::from(ShaftsTuning::default())
    }
}

impl From<ShaftsTuning> for ShaftsConfig {
    fn from(t: ShaftsTuning) -> Self {
        Self {
            strength_scale: t.strength_scale,
            length: t.length,
            source_radius: t.source_radius,
        }
    }
}

impl From<ShaftsConfig> for ShaftsTuning {
    fn from(c: ShaftsConfig) -> Self {
        Self {
            strength_scale: c.strength_scale,
            length: c.length,
            source_radius: c.source_radius,
        }
    }
}

impl ShaftsConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength_scale = sanitize_f32(self.strength_scale, d.strength_scale, SHAFTS_SCALE_RANGE);
        self.length = sanitize_f32(self.length, d.length, SHAFTS_LENGTH_RANGE);
        self.source_radius = sanitize_f32(self.source_radius, d.source_radius, SHAFTS_SOURCE_RADIUS_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct PhysicalIblConfig {
    pub intensity_scale: f32,
}

impl Default for PhysicalIblConfig {
    fn default() -> Self {
        Self::from(PhysicalIblTuning::default())
    }
}

impl From<PhysicalIblTuning> for PhysicalIblConfig {
    fn from(t: PhysicalIblTuning) -> Self {
        Self { intensity_scale: t.intensity_scale }
    }
}

impl From<PhysicalIblConfig> for PhysicalIblTuning {
    fn from(c: PhysicalIblConfig) -> Self {
        Self { intensity_scale: c.intensity_scale }
    }
}

impl PhysicalIblConfig {
    pub fn clamp_all(&mut self) {
        self.intensity_scale = sanitize_f32(self.intensity_scale, 1.0, IBL_INTENSITY_SCALE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct NightSkyConfig {
    pub detail_scale: f32,
}

impl Default for NightSkyConfig {
    fn default() -> Self {
        Self::from(NightSkyTuning::default())
    }
}

impl From<NightSkyTuning> for NightSkyConfig {
    fn from(t: NightSkyTuning) -> Self {
        Self { detail_scale: t.detail_scale }
    }
}

impl From<NightSkyConfig> for NightSkyTuning {
    fn from(c: NightSkyConfig) -> Self {
        Self { detail_scale: c.detail_scale }
    }
}

impl NightSkyConfig {
    pub fn clamp_all(&mut self) {
        self.detail_scale = sanitize_f32(self.detail_scale, 1.0, NIGHT_DETAIL_SCALE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct LightShadowConfig {
    pub max_lights: u32,
    pub draws_per_frame: u32,
    pub pcss_sun_shadows: bool,
    pub pcss_softness: f32,
}

impl Default for LightShadowConfig {
    fn default() -> Self {
        Self::from(LightShadowTuning::default())
    }
}

impl From<LightShadowTuning> for LightShadowConfig {
    fn from(t: LightShadowTuning) -> Self {
        Self {
            max_lights: t.max_lights,
            draws_per_frame: t.draws_per_frame,
            pcss_sun_shadows: t.pcss_sun_shadows,
            pcss_softness: t.pcss_softness,
        }
    }
}

impl From<LightShadowConfig> for LightShadowTuning {
    fn from(c: LightShadowConfig) -> Self {
        Self {
            max_lights: c.max_lights,
            draws_per_frame: c.draws_per_frame,
            pcss_sun_shadows: c.pcss_sun_shadows,
            pcss_softness: c.pcss_softness,
        }
    }
}

impl LightShadowConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.max_lights = self.max_lights.clamp(LIGHT_SHADOW_MAX_RANGE.0, LIGHT_SHADOW_MAX_RANGE.1);
        self.draws_per_frame = self.draws_per_frame.clamp(LIGHT_SHADOW_DRAWS_RANGE.0, LIGHT_SHADOW_DRAWS_RANGE.1);
        self.pcss_softness = sanitize_f32(self.pcss_softness, d.pcss_softness, PCSS_SOFTNESS_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct DistantLightsConfig {
    pub brightness_scale: f32,
    pub shimmer_scale: f32,
    pub halo_scale: f32,
}

impl Default for DistantLightsConfig {
    fn default() -> Self {
        Self::from(DistantLightsTuning::default())
    }
}

impl From<DistantLightsTuning> for DistantLightsConfig {
    fn from(t: DistantLightsTuning) -> Self {
        Self {
            brightness_scale: t.brightness_scale,
            shimmer_scale: t.shimmer_scale,
            halo_scale: t.halo_scale,
        }
    }
}

impl From<DistantLightsConfig> for DistantLightsTuning {
    fn from(c: DistantLightsConfig) -> Self {
        Self {
            brightness_scale: c.brightness_scale,
            shimmer_scale: c.shimmer_scale,
            halo_scale: c.halo_scale,
        }
    }
}

impl DistantLightsConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.brightness_scale = sanitize_f32(self.brightness_scale, d.brightness_scale, DISTANT_LIGHTS_SCALE_RANGE);
        self.shimmer_scale = sanitize_f32(self.shimmer_scale, d.shimmer_scale, DISTANT_LIGHTS_SCALE_RANGE);
        self.halo_scale = sanitize_f32(self.halo_scale, d.halo_scale, DISTANT_LIGHTS_SCALE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct PostExtraConfig {
    pub bloom_knee_scale: f32,
    pub bright_pass_scale: f32,
    pub physical_halation: bool,
}

impl Default for PostExtraConfig {
    fn default() -> Self {
        Self::from(PostTuning::default())
    }
}

impl From<PostTuning> for PostExtraConfig {
    fn from(t: PostTuning) -> Self {
        Self {
            bloom_knee_scale: t.bloom_knee_scale,
            bright_pass_scale: t.bright_pass_scale,
            physical_halation: t.physical_halation,
        }
    }
}

impl From<PostExtraConfig> for PostTuning {
    fn from(c: PostExtraConfig) -> Self {
        Self {
            bloom_knee_scale: c.bloom_knee_scale,
            bright_pass_scale: c.bright_pass_scale,
            physical_halation: c.physical_halation,
        }
    }
}

impl PostExtraConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.bloom_knee_scale = sanitize_f32(self.bloom_knee_scale, d.bloom_knee_scale, POST_KNEE_SCALE_RANGE);
        self.bright_pass_scale = sanitize_f32(self.bright_pass_scale, d.bright_pass_scale, POST_BRIGHT_PASS_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct TaaConfig {
    pub camera_locked: f32,
}

impl Default for TaaConfig {
    fn default() -> Self {
        Self::from(TaaTuning::default())
    }
}

impl From<TaaTuning> for TaaConfig {
    fn from(t: TaaTuning) -> Self {
        Self { camera_locked: t.camera_locked }
    }
}

impl From<TaaConfig> for TaaTuning {
    fn from(c: TaaConfig) -> Self {
        Self { camera_locked: c.camera_locked }
    }
}

impl TaaConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.camera_locked = sanitize_f32(self.camera_locked, d.camera_locked, TAA_CAMERA_LOCKED_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct WaterConfig {
    pub caustic_strength: f32,
    pub sky_reflect_scale: f32,
}

impl Default for WaterConfig {
    fn default() -> Self {
        Self::from(WaterTuning::default())
    }
}

impl From<WaterTuning> for WaterConfig {
    fn from(t: WaterTuning) -> Self {
        Self {
            caustic_strength: t.caustic_strength,
            sky_reflect_scale: t.sky_reflect_scale,
        }
    }
}

impl From<WaterConfig> for WaterTuning {
    fn from(c: WaterConfig) -> Self {
        Self {
            caustic_strength: c.caustic_strength,
            sky_reflect_scale: c.sky_reflect_scale,
        }
    }
}

impl WaterConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.caustic_strength = sanitize_f32(self.caustic_strength, d.caustic_strength, WATER_CAUSTICS_RANGE);
        self.sky_reflect_scale = sanitize_f32(self.sky_reflect_scale, d.sky_reflect_scale, WATER_SKY_REFLECT_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct GrassConfigOverlay {
    pub density_scale: f32,
    pub min_size: f32,
    pub wind_scale: f32,
    pub fade_start_scale: f32,
    pub fade_range_scale: f32,
    pub cast_shadows: bool,
    pub scrub_translucency: bool,
    pub lod_enabled: bool,
    pub lod_distance: f32,
    pub distance_thinning: bool,
    pub thin_start: f32,
    pub thin_strength: f32,
    pub hiz_cull: bool,
}

impl Default for GrassConfigOverlay {
    fn default() -> Self {
        Self::from(GrassTuning::default())
    }
}

impl From<GrassTuning> for GrassConfigOverlay {
    fn from(t: GrassTuning) -> Self {
        Self {
            density_scale: t.density_scale,
            min_size: t.min_size,
            wind_scale: t.wind_scale,
            fade_start_scale: t.fade_start_scale,
            fade_range_scale: t.fade_range_scale,
            cast_shadows: t.cast_shadows,
            scrub_translucency: t.scrub_translucency,
            lod_enabled: t.lod_enabled,
            lod_distance: t.lod_distance,
            distance_thinning: t.distance_thinning,
            thin_start: t.thin_start,
            thin_strength: t.thin_strength,
            hiz_cull: t.hiz_cull,
        }
    }
}

impl From<GrassConfigOverlay> for GrassTuning {
    fn from(c: GrassConfigOverlay) -> Self {
        Self {
            density_scale: c.density_scale,
            min_size: c.min_size,
            wind_scale: c.wind_scale,
            fade_start_scale: c.fade_start_scale,
            fade_range_scale: c.fade_range_scale,
            cast_shadows: c.cast_shadows,
            scrub_translucency: c.scrub_translucency,
            lod_enabled: c.lod_enabled,
            lod_distance: c.lod_distance,
            distance_thinning: c.distance_thinning,
            thin_start: c.thin_start,
            thin_strength: c.thin_strength,
            hiz_cull: c.hiz_cull,
        }
    }
}

impl GrassConfigOverlay {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.density_scale = sanitize_f32(self.density_scale, d.density_scale, GRASS_DENSITY_SCALE_RANGE);
        self.min_size = sanitize_f32(self.min_size, d.min_size, GRASS_MIN_SIZE_RANGE);
        self.wind_scale = sanitize_f32(self.wind_scale, d.wind_scale, GRASS_WIND_SCALE_RANGE);
        self.fade_start_scale = sanitize_f32(self.fade_start_scale, d.fade_start_scale, GRASS_DIST_SCALE_RANGE);
        self.fade_range_scale = sanitize_f32(self.fade_range_scale, d.fade_range_scale, GRASS_DIST_SCALE_RANGE);
        self.lod_distance = sanitize_f32(self.lod_distance, d.lod_distance, GRASS_LOD_DISTANCE_RANGE);
        self.thin_start = sanitize_f32(self.thin_start, d.thin_start, GRASS_THIN_START_RANGE);
        self.thin_strength = sanitize_f32(self.thin_strength, d.thin_strength, GRASS_THIN_STRENGTH_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct AirLocalConfig {
    pub enabled: bool,
    pub strength_scale: f32,
}

impl Default for AirLocalConfig {
    fn default() -> Self {
        Self::from(AirLocalTuning::default())
    }
}

impl From<AirLocalTuning> for AirLocalConfig {
    fn from(t: AirLocalTuning) -> Self {
        Self {
            enabled: t.enabled,
            strength_scale: t.strength_scale,
        }
    }
}

impl From<AirLocalConfig> for AirLocalTuning {
    fn from(c: AirLocalConfig) -> Self {
        Self {
            enabled: c.enabled,
            strength_scale: c.strength_scale,
        }
    }
}

impl AirLocalConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength_scale = sanitize_f32(self.strength_scale, d.strength_scale, AIR_LOCAL_STRENGTH_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct TerrainConfig {
    pub pom_self_shadow: bool,
    pub pom_shadow_strength: f32,
}

impl Default for TerrainConfig {
    fn default() -> Self {
        Self::from(TerrainTuning::default())
    }
}

impl From<TerrainTuning> for TerrainConfig {
    fn from(t: TerrainTuning) -> Self {
        Self {
            pom_self_shadow: t.pom_self_shadow,
            pom_shadow_strength: t.pom_shadow_strength,
        }
    }
}

impl From<TerrainConfig> for TerrainTuning {
    fn from(c: TerrainConfig) -> Self {
        Self {
            pom_self_shadow: c.pom_self_shadow,
            pom_shadow_strength: c.pom_shadow_strength,
        }
    }
}

impl TerrainConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.pom_shadow_strength = sanitize_f32(self.pom_shadow_strength, d.pom_shadow_strength, POM_SHADOW_STRENGTH_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SsrPbrConfig {
    pub enabled: bool,
    pub strength: f32,
    pub max_roughness: f32,
    pub thickness: f32,
    pub edge_fade: f32,
    pub debug_view: bool,
}

impl Default for SsrPbrConfig {
    fn default() -> Self {
        Self::from(SsrPbrTuning::default())
    }
}

impl From<SsrPbrTuning> for SsrPbrConfig {
    fn from(t: SsrPbrTuning) -> Self {
        Self {
            enabled: t.enabled,
            strength: t.strength,
            max_roughness: t.max_roughness,
            thickness: t.thickness,
            edge_fade: t.edge_fade,
            debug_view: t.debug_view,
        }
    }
}

impl From<SsrPbrConfig> for SsrPbrTuning {
    fn from(c: SsrPbrConfig) -> Self {
        Self {
            enabled: c.enabled,
            strength: c.strength,
            max_roughness: c.max_roughness,
            thickness: c.thickness,
            edge_fade: c.edge_fade,
            debug_view: c.debug_view,
        }
    }
}

impl SsrPbrConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength = sanitize_f32(self.strength, d.strength, SSR_PBR_STRENGTH_RANGE);
        self.max_roughness = sanitize_f32(self.max_roughness, d.max_roughness, SSR_PBR_MAX_ROUGHNESS_RANGE);
        self.thickness = sanitize_f32(self.thickness, d.thickness, SSR_PBR_THICKNESS_RANGE);
        self.edge_fade = sanitize_f32(self.edge_fade, d.edge_fade, SSR_PBR_EDGE_FADE_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct WetnessConfig {
    pub enabled: bool,
    pub force_wetness: bool,
    pub wetness_amount: f32,
    pub puddle_coverage: f32,
    pub rain_ripples: f32,
    pub porosity_darkening: f32,
    pub puddle_roughness: f32,
    pub waterline_height: f32,
    pub debug_view: bool,
}

impl Default for WetnessConfig {
    fn default() -> Self {
        Self::from(WetnessTuning::default())
    }
}

impl From<WetnessTuning> for WetnessConfig {
    fn from(t: WetnessTuning) -> Self {
        Self {
            enabled: t.enabled,
            force_wetness: t.force_wetness,
            wetness_amount: t.wetness_amount,
            puddle_coverage: t.puddle_coverage,
            rain_ripples: t.rain_ripples,
            porosity_darkening: t.porosity_darkening,
            puddle_roughness: t.puddle_roughness,
            waterline_height: t.waterline_height,
            debug_view: t.debug_view,
        }
    }
}

impl From<WetnessConfig> for WetnessTuning {
    fn from(c: WetnessConfig) -> Self {
        Self {
            enabled: c.enabled,
            force_wetness: c.force_wetness,
            wetness_amount: c.wetness_amount,
            puddle_coverage: c.puddle_coverage,
            rain_ripples: c.rain_ripples,
            porosity_darkening: c.porosity_darkening,
            puddle_roughness: c.puddle_roughness,
            waterline_height: c.waterline_height,
            debug_view: c.debug_view,
        }
    }
}

impl WetnessConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.wetness_amount = sanitize_f32(self.wetness_amount, d.wetness_amount, WETNESS_AMOUNT_RANGE);
        self.puddle_coverage = sanitize_f32(self.puddle_coverage, d.puddle_coverage, WETNESS_PUDDLE_COVERAGE_RANGE);
        self.rain_ripples = sanitize_f32(self.rain_ripples, d.rain_ripples, WETNESS_RAIN_RIPPLES_RANGE);
        self.porosity_darkening = sanitize_f32(self.porosity_darkening, d.porosity_darkening, WETNESS_POROSITY_RANGE);
        self.puddle_roughness = sanitize_f32(self.puddle_roughness, d.puddle_roughness, WETNESS_PUDDLE_ROUGHNESS_RANGE);
        self.waterline_height = sanitize_f32(self.waterline_height, d.waterline_height, WETNESS_WATERLINE_HEIGHT_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SkinSssConfig {
    pub enabled: bool,
    pub strength: f32,
    pub radius_mm: f32,
    pub albedo_detail: f32,
    pub depth_follow: f32,
    pub normal_follow: f32,
    pub spec_protect: f32,
    pub warmth: f32,
    pub debug_view: bool,
}

impl Default for SkinSssConfig {
    fn default() -> Self {
        Self::from(SkinSssTuning::default())
    }
}

impl From<SkinSssTuning> for SkinSssConfig {
    fn from(t: SkinSssTuning) -> Self {
        Self {
            enabled: t.enabled,
            strength: t.strength,
            radius_mm: t.radius_mm,
            albedo_detail: t.albedo_detail,
            depth_follow: t.depth_follow,
            normal_follow: t.normal_follow,
            spec_protect: t.spec_protect,
            warmth: t.warmth,
            debug_view: t.debug_view,
        }
    }
}

impl From<SkinSssConfig> for SkinSssTuning {
    fn from(c: SkinSssConfig) -> Self {
        Self {
            enabled: c.enabled,
            strength: c.strength,
            radius_mm: c.radius_mm,
            albedo_detail: c.albedo_detail,
            depth_follow: c.depth_follow,
            normal_follow: c.normal_follow,
            spec_protect: c.spec_protect,
            warmth: c.warmth,
            debug_view: c.debug_view,
        }
    }
}

impl SkinSssConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.strength = sanitize_f32(self.strength, d.strength, SKIN_SSS_STRENGTH_RANGE);
        self.radius_mm = sanitize_f32(self.radius_mm, d.radius_mm, SKIN_SSS_RADIUS_MM_RANGE);
        self.albedo_detail = sanitize_f32(self.albedo_detail, d.albedo_detail, SKIN_SSS_ALBEDO_DETAIL_RANGE);
        self.depth_follow = sanitize_f32(self.depth_follow, d.depth_follow, SKIN_SSS_DEPTH_FOLLOW_RANGE);
        self.normal_follow = sanitize_f32(self.normal_follow, d.normal_follow, SKIN_SSS_NORMAL_FOLLOW_RANGE);
        self.spec_protect = sanitize_f32(self.spec_protect, d.spec_protect, SKIN_SSS_SPEC_PROTECT_RANGE);
        self.warmth = sanitize_f32(self.warmth, d.warmth, SKIN_SSS_WARMTH_RANGE);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct FlashlightDeferredConfig {
    pub enabled: bool,
    pub always_on_preview: bool,
    pub replace_forward_spot: bool,
    pub intensity: f32,
    pub range: f32,
    pub outer_angle_deg: f32,
    pub inner_ratio: f32,
    pub falloff: f32,
    pub hotspot_limit: f32,
    pub cookie_strength: f32,
    pub contact_shadows: f32,
    pub volumetric_intensity: f32,
    pub debug_view: bool,
}

impl Default for FlashlightDeferredConfig {
    fn default() -> Self {
        Self::from(FlashlightDeferredTuning::default())
    }
}

impl From<FlashlightDeferredTuning> for FlashlightDeferredConfig {
    fn from(t: FlashlightDeferredTuning) -> Self {
        Self {
            enabled: t.enabled,
            always_on_preview: t.always_on_preview,
            replace_forward_spot: t.replace_forward_spot,
            intensity: t.intensity,
            range: t.range,
            outer_angle_deg: t.outer_angle_deg,
            inner_ratio: t.inner_ratio,
            falloff: t.falloff,
            hotspot_limit: t.hotspot_limit,
            cookie_strength: t.cookie_strength,
            contact_shadows: t.contact_shadows,
            volumetric_intensity: t.volumetric_intensity,
            debug_view: t.debug_view,
        }
    }
}

impl From<FlashlightDeferredConfig> for FlashlightDeferredTuning {
    fn from(c: FlashlightDeferredConfig) -> Self {
        Self {
            enabled: c.enabled,
            always_on_preview: c.always_on_preview,
            replace_forward_spot: c.replace_forward_spot,
            intensity: c.intensity,
            range: c.range,
            outer_angle_deg: c.outer_angle_deg,
            inner_ratio: c.inner_ratio,
            falloff: c.falloff,
            hotspot_limit: c.hotspot_limit,
            cookie_strength: c.cookie_strength,
            contact_shadows: c.contact_shadows,
            volumetric_intensity: c.volumetric_intensity,
            debug_view: c.debug_view,
        }
    }
}

impl FlashlightDeferredConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.intensity = sanitize_f32(self.intensity, d.intensity, FL_INTENSITY_RANGE);
        self.range = sanitize_f32(self.range, d.range, FL_RANGE_RANGE);
        self.outer_angle_deg = sanitize_f32(self.outer_angle_deg, d.outer_angle_deg, FL_OUTER_ANGLE_RANGE);
        self.inner_ratio = sanitize_f32(self.inner_ratio, d.inner_ratio, FL_INNER_RATIO_RANGE);
        self.falloff = sanitize_f32(self.falloff, d.falloff, FL_FALLOFF_RANGE);
        self.hotspot_limit = sanitize_f32(self.hotspot_limit, d.hotspot_limit, FL_HOTSPOT_LIMIT_RANGE);
        self.cookie_strength = sanitize_f32(self.cookie_strength, d.cookie_strength, FL_COOKIE_STRENGTH_RANGE);
        self.contact_shadows = sanitize_f32(self.contact_shadows, d.contact_shadows, FL_CONTACT_SHADOWS_RANGE);
        self.volumetric_intensity = sanitize_f32(self.volumetric_intensity, d.volumetric_intensity, FL_VOLUMETRIC_RANGE);
    }
}

/// Live G-buffer channel debug selector (`0` = Off, `1..=8` = Normal, Roughness, Albedo,
/// Metallic, Flags, Bounce, Mark, Weight).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SurfaceDebugConfig {
    pub channel: u32,
}

impl SurfaceDebugConfig {
    pub fn clamp_all(&mut self) {
        self.channel = self.channel.min(8);
    }

    pub fn to_channel(self) -> Option<crate::surface_buffer::view::Channel> {
        use crate::surface_buffer::view::Channel;
        match self.channel {
            1 => Some(Channel::Normal),
            2 => Some(Channel::Roughness),
            3 => Some(Channel::Albedo),
            4 => Some(Channel::Metallic),
            5 => Some(Channel::Flags),
            6 => Some(Channel::Bounce),
            7 => Some(Channel::Mark),
            8 => Some(Channel::Weight),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct PhysicalCelestialConfig {
    pub physical_sun: bool,
    pub physical_sun_arc: bool,
    pub sun_noon_elevation_deg: f32,
    pub sun_azimuth_offset_deg: f32,
    pub seasonal_declination: bool,
    pub physical_sun_strength: f32,
    pub physical_sun_ambient_balance: f32,
    pub weather_coupling: bool,
    pub physical_twilight: bool,
    pub physical_moon: bool,
    pub physical_moon_strength: f32,
    pub physical_moon_ambient_balance: f32,
    pub physical_moon_sky_glow: f32,
    pub moon_brightness: f32,
    pub star_strength: f32,
    pub star_twinkle_scale: f32,
    pub star_moon_occlusion: bool,
}

impl Default for PhysicalCelestialConfig {
    fn default() -> Self {
        Self::from(PhysicalCelestialTuning::default())
    }
}

impl From<PhysicalCelestialTuning> for PhysicalCelestialConfig {
    fn from(t: PhysicalCelestialTuning) -> Self {
        Self {
            physical_sun: t.physical_sun,
            physical_sun_arc: t.physical_sun_arc,
            sun_noon_elevation_deg: t.sun_noon_elevation_deg,
            sun_azimuth_offset_deg: t.sun_azimuth_offset_deg,
            seasonal_declination: t.seasonal_declination,
            physical_sun_strength: t.physical_sun_strength,
            physical_sun_ambient_balance: t.physical_sun_ambient_balance,
            weather_coupling: t.weather_coupling,
            physical_twilight: t.physical_twilight,
            physical_moon: t.physical_moon,
            physical_moon_strength: t.physical_moon_strength,
            physical_moon_ambient_balance: t.physical_moon_ambient_balance,
            physical_moon_sky_glow: t.physical_moon_sky_glow,
            moon_brightness: t.moon_brightness,
            star_strength: t.star_strength,
            star_twinkle_scale: t.star_twinkle_scale,
            star_moon_occlusion: t.star_moon_occlusion,
        }
    }
}

impl From<PhysicalCelestialConfig> for PhysicalCelestialTuning {
    fn from(c: PhysicalCelestialConfig) -> Self {
        Self {
            physical_sun: c.physical_sun,
            physical_sun_arc: c.physical_sun_arc,
            sun_noon_elevation_deg: c.sun_noon_elevation_deg,
            sun_azimuth_offset_deg: c.sun_azimuth_offset_deg,
            seasonal_declination: c.seasonal_declination,
            physical_sun_strength: c.physical_sun_strength,
            physical_sun_ambient_balance: c.physical_sun_ambient_balance,
            weather_coupling: c.weather_coupling,
            physical_twilight: c.physical_twilight,
            physical_moon: c.physical_moon,
            physical_moon_strength: c.physical_moon_strength,
            physical_moon_ambient_balance: c.physical_moon_ambient_balance,
            physical_moon_sky_glow: c.physical_moon_sky_glow,
            moon_brightness: c.moon_brightness,
            star_strength: c.star_strength,
            star_twinkle_scale: c.star_twinkle_scale,
            star_moon_occlusion: c.star_moon_occlusion,
        }
    }
}

impl PhysicalCelestialConfig {
    pub fn clamp_all(&mut self) {
        let d = Self::default();
        self.sun_noon_elevation_deg = sanitize_f32(self.sun_noon_elevation_deg, d.sun_noon_elevation_deg, SUN_NOON_ELEVATION_RANGE);
        self.sun_azimuth_offset_deg = sanitize_f32(self.sun_azimuth_offset_deg, d.sun_azimuth_offset_deg, SUN_AZIMUTH_OFFSET_RANGE);
        self.physical_sun_strength = sanitize_f32(self.physical_sun_strength, d.physical_sun_strength, PHYS_SUN_STRENGTH_RANGE);
        self.physical_sun_ambient_balance = sanitize_f32(self.physical_sun_ambient_balance, d.physical_sun_ambient_balance, PHYS_SUN_AMBIENT_RANGE);
        self.physical_moon_strength = sanitize_f32(self.physical_moon_strength, d.physical_moon_strength, PHYS_MOON_STRENGTH_RANGE);
        self.physical_moon_ambient_balance = sanitize_f32(self.physical_moon_ambient_balance, d.physical_moon_ambient_balance, PHYS_MOON_AMBIENT_RANGE);
        self.physical_moon_sky_glow = sanitize_f32(self.physical_moon_sky_glow, d.physical_moon_sky_glow, PHYS_MOON_SKY_GLOW_RANGE);
        self.moon_brightness = sanitize_f32(self.moon_brightness, d.moon_brightness, MOON_BRIGHTNESS_RANGE);
        self.star_strength = sanitize_f32(self.star_strength, d.star_strength, STAR_STRENGTH_RANGE);
        self.star_twinkle_scale = sanitize_f32(self.star_twinkle_scale, d.star_twinkle_scale, STAR_TWINKLE_SCALE_RANGE);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShaderConfig {
    pub style: StyleConfig,
    pub tonemapping: TonemappingConfig,
    pub visual_preset: VisualPresetConfig,
    pub bend_sss: BendSssConfig,
    pub fog: FogConfig,
    pub sky: SkyConfig,
    pub skylighting: SkylightingConfig,
    pub materials: MaterialsConfig,
    pub physical_celestial: PhysicalCelestialConfig,
    pub clouds: CloudConfig,
    pub ssgi: SsgiConfig,
    pub ssr_pbr: SsrPbrConfig,
    pub wetness: WetnessConfig,
    pub skin_sss: SkinSssConfig,
    pub flashlight_deferred: FlashlightDeferredConfig,
    pub surface_debug: SurfaceDebugConfig,
    pub ao: AoConfig,
    pub aerial: AerialConfig,
    pub haze: HazeConfig,
    pub heat_haze: HeatHazeConfig,
    pub shafts: ShaftsConfig,
    pub physical_ibl: PhysicalIblConfig,
    pub night_sky: NightSkyConfig,
    pub light_shadows: LightShadowConfig,
    pub distant_lights: DistantLightsConfig,
    pub post_extra: PostExtraConfig,
    pub taa: TaaConfig,
    pub water: WaterConfig,
    pub grass: GrassConfigOverlay,
    pub air_local: AirLocalConfig,
    pub terrain: TerrainConfig,
    pub depth_of_field: PbrDofConfig,
}

fn sanitize_f32(v: f32, default: f32, (lo, hi): (f32, f32)) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StyleToml {
    skin: Option<String>,
    text_scale: Option<f32>,
    sidebar_width: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TonemappingToml {
    enabled: Option<bool>,
    exposure: Option<f32>,
    contrast: Option<f32>,
    highlights: Option<f32>,
    saturation: Option<f32>,
    gamma: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SectionGradeToml {
    saturation: Option<f32>,
    gamma: Option<f32>,
    gain: Option<f32>,
    lift: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LightingSlotToml {
    sun: Option<f32>,
    sky: Option<f32>,
    ambient: Option<f32>,
    ao: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LightingPresetToml {
    day: Option<LightingSlotToml>,
    sunset: Option<LightingSlotToml>,
    night: Option<LightingSlotToml>,
    interior: Option<LightingSlotToml>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct VisualPresetToml {
    fidelity_stage: Option<u32>,
    daylight_tint: Option<f32>,
    enabled: Option<bool>,
    curve: Option<String>,
    exposure: Option<f32>,
    contrast: Option<f32>,
    highlights: Option<f32>,
    temperature: Option<f32>,
    tint: Option<f32>,
    post_saturation: Option<f32>,
    shadows: Option<SectionGradeToml>,
    midtones: Option<SectionGradeToml>,
    highlights_section: Option<SectionGradeToml>,
    bloom_intensity: Option<f32>,
    bloom_threshold: Option<f32>,
    bloom_halation: Option<f32>,
    sharpening: Option<f32>,
    warmth: Option<f32>,
    vignette: Option<f32>,
    film_grain: Option<f32>,
    adapt_ev_bias: Option<f32>,
    adapt_speed: Option<f32>,
    lighting: Option<LightingPresetToml>,
    fog_density: Option<f32>,
    haze_density: Option<f32>,
    sky_saturation: Option<f32>,
    shafts_strength: Option<f32>,
    lut_file: Option<String>,
    lut_strength: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BendShadowsToml {
    sample_multiplier: Option<u32>,
    surface_thickness: Option<f32>,
    bilinear_threshold: Option<f32>,
    shadow_contrast: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FogToml {
    density_scale: Option<f32>,
    power_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SkyToml {
    brightness: Option<f32>,
    sun_sky_contrast: Option<f32>,
    ibl_scale: Option<f32>,
    night_detail_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SkylightingToml {
    enabled: Option<bool>,
    strength: Option<f32>,
    min_sky_floor: Option<f32>,
    micro_shadow_strength: Option<f32>,
    rain_occlusion_strength: Option<f32>,
    debug_mode: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct MaterialsToml {
    normal_relief_strength: Option<f32>,
    cavity_strength: Option<f32>,
    world_pbr_enabled: Option<bool>,
    world_pbr_strength: Option<f32>,
    foliage_specular_strength: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PhysicalIblToml {
    intensity_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct NightSkyToml {
    detail_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PhysicalCelestialToml {
    physical_sun: Option<bool>,
    physical_sun_arc: Option<bool>,
    sun_noon_elevation_deg: Option<f32>,
    sun_azimuth_offset_deg: Option<f32>,
    seasonal_declination: Option<bool>,
    physical_sun_strength: Option<f32>,
    physical_sun_ambient_balance: Option<f32>,
    weather_coupling: Option<bool>,
    physical_twilight: Option<bool>,
    physical_moon: Option<bool>,
    physical_moon_strength: Option<f32>,
    physical_moon_ambient_balance: Option<f32>,
    physical_moon_sky_glow: Option<f32>,
    moon_brightness: Option<f32>,
    star_strength: Option<f32>,
    star_twinkle_scale: Option<f32>,
    star_moon_occlusion: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CloudToml {
    density: Option<f32>,
    steps: Option<u32>,
    shape: Option<f32>,
    erosion: Option<f32>,
    wisp: Option<f32>,
    sun_colour: Option<f32>,
    night_pull: Option<f32>,
    forward: Option<f32>,
    backscatter: Option<f32>,
    sun_gain: Option<f32>,
    level_weight: Option<f32>,
    powder: Option<f32>,
    forced_type: Option<u32>,
    debug_view: Option<u32>,
    physical_archetypes: Option<bool>,
    cloud_ibl: Option<bool>,
    cirrus_scale: Option<f32>,
    shadow_strength: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AerialToml {
    strength_scale: Option<f32>,
    dome_mix_scale: Option<f32>,
    lobe_scale: Option<f32>,
    physical_lut: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HazeToml {
    density_scale: Option<f32>,
    sun_mix: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HeatHazeToml {
    amplitude_scale: Option<f32>,
    horizontal_share: Option<f32>,
    far_start: Option<f32>,
    far_full: Option<f32>,
    force_strength: Option<bool>,
    mask_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct VolumetricLightToml {
    air_local_enabled: Option<bool>,
    air_local_strength: Option<f32>,
    shafts_strength_scale: Option<f32>,
    shafts_length: Option<f32>,
    shafts_source_radius: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AirLocalToml {
    enabled: Option<bool>,
    strength_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ShaftsToml {
    strength_scale: Option<f32>,
    length: Option<f32>,
    source_radius: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LightShadowToml {
    max_lights: Option<u32>,
    draws_per_frame: Option<u32>,
    pcss_sun_shadows: Option<bool>,
    pcss_softness: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AoToml {
    radius: Option<f32>,
    strength_scale: Option<f32>,
    fade_start: Option<f32>,
    fade_end: Option<f32>,
    lamps: Option<f32>,
    exponent: Option<f32>,
    multibounce: Option<bool>,
    debug_view: Option<bool>,
    bent_normals: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SsgiToml {
    strength_scale: Option<f32>,
    radius_scale: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SsrPbrToml {
    enabled: Option<bool>,
    strength: Option<f32>,
    max_roughness: Option<f32>,
    thickness: Option<f32>,
    edge_fade: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WetnessToml {
    enabled: Option<bool>,
    force_wetness: Option<bool>,
    wetness_amount: Option<f32>,
    puddle_coverage: Option<f32>,
    rain_ripples: Option<f32>,
    porosity_darkening: Option<f32>,
    puddle_roughness: Option<f32>,
    waterline_height: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WaterToml {
    caustic_strength: Option<f32>,
    sky_reflect_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GrassToml {
    density_scale: Option<f32>,
    min_size: Option<f32>,
    wind_scale: Option<f32>,
    fade_start_scale: Option<f32>,
    fade_range_scale: Option<f32>,
    cast_shadows: Option<bool>,
    scrub_translucency: Option<bool>,
    lod_enabled: Option<bool>,
    lod_distance: Option<f32>,
    distance_thinning: Option<bool>,
    thin_start: Option<f32>,
    thin_strength: Option<f32>,
    hiz_cull: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TerrainToml {
    pom_self_shadow: Option<bool>,
    pom_shadow_strength: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SkinSssToml {
    enabled: Option<bool>,
    strength: Option<f32>,
    radius_mm: Option<f32>,
    albedo_detail: Option<f32>,
    depth_follow: Option<f32>,
    normal_follow: Option<f32>,
    spec_protect: Option<f32>,
    warmth: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FlashlightToml {
    enabled: Option<bool>,
    always_on_preview: Option<bool>,
    replace_forward_spot: Option<bool>,
    intensity: Option<f32>,
    range: Option<f32>,
    outer_angle_deg: Option<f32>,
    inner_ratio: Option<f32>,
    falloff: Option<f32>,
    hotspot_limit: Option<f32>,
    cookie_strength: Option<f32>,
    contact_shadows: Option<f32>,
    volumetric_intensity: Option<f32>,
    debug_view: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DistantLightsToml {
    brightness_scale: Option<f32>,
    shimmer_scale: Option<f32>,
    halo_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PostToml {
    bloom_knee_scale: Option<f32>,
    bright_pass_scale: Option<f32>,
    physical_halation: Option<bool>,
    taa_camera_locked: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PostExtraToml {
    bloom_knee_scale: Option<f32>,
    bright_pass_scale: Option<f32>,
    physical_halation: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TaaToml {
    camera_locked: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PbrDofToml {
    enabled: Option<bool>,
    quality: Option<u32>,
    aperture: Option<f32>,
    focal_length: Option<f32>,
    sensor_size: Option<f32>,
    crop_factor: Option<f32>,
    lens_breathing: Option<f32>,
    max_blur: Option<f32>,
    near_blur: Option<f32>,
    far_blur: Option<f32>,
    manual_focus: Option<f32>,
    focus_speed: Option<f32>,
    focus_deadband: Option<f32>,
    bokeh_blades: Option<u32>,
    blade_curvature: Option<f32>,
    aperture_rotation: Option<f32>,
    anamorphic_squeeze: Option<f32>,
    cat_eye: Option<f32>,
    pupil_clipping: Option<f32>,
    optical_vignetting: Option<f32>,
    bokeh_distortion: Option<f32>,
    spherical_aberration: Option<f32>,
    chromatic_aberration: Option<f32>,
    onion_ring: Option<f32>,
    bokeh_highlight: Option<f32>,
    scatter_enabled: Option<bool>,
    scatter_threshold: Option<f32>,
    scatter_intensity: Option<f32>,
    scatter_max_sprites: Option<u32>,
    diffraction: Option<f32>,
    temporal_stability: Option<f32>,
    weapon_blur: Option<f32>,
    ads_aperture_scale: Option<f32>,
    ads_weapon_blur: Option<f32>,
    ads_clear_radius: Option<f32>,
    pipboy_blur: Option<f32>,
    pipboy_focus: Option<f32>,
    dialogue_aperture: Option<f32>,
    distant_blur: Option<bool>,
    distant_blur_start: Option<f32>,
    distant_blur_end: Option<f32>,
    distant_blur_strength: Option<f32>,
    debug_view: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DebugToml {
    surface_channel: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SurfaceDebugToml {
    channel: Option<u32>,
}

/// Raw intermediate TOML schema where every section and every sub-struct field is `Option<T>`
/// (with no concrete scalar defaults), ensuring partial streamlined tables never clobber
/// fallback to legacy sections.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ShaderConfigToml {
    style: Option<StyleToml>,
    tonemapping: Option<TonemappingToml>,
    visual_preset: Option<VisualPresetToml>,
    sky: Option<SkyToml>,
    physical_celestial: Option<PhysicalCelestialToml>,
    clouds: Option<CloudToml>,
    fog: Option<FogToml>,
    aerial: Option<AerialToml>,
    haze: Option<HazeToml>,
    heat_haze: Option<HeatHazeToml>,
    volumetric_light: Option<VolumetricLightToml>,
    bend_shadows: Option<BendShadowsToml>,
    skylighting: Option<SkylightingToml>,
    materials: Option<MaterialsToml>,
    light_shadows: Option<LightShadowToml>,
    ao: Option<AoToml>,
    ssgi: Option<SsgiToml>,
    ssr_pbr: Option<SsrPbrToml>,
    wetness: Option<WetnessToml>,
    water: Option<WaterToml>,
    grass: Option<GrassToml>,
    terrain: Option<TerrainToml>,
    skin_sss: Option<SkinSssToml>,
    flashlight: Option<FlashlightToml>,
    distant_lights: Option<DistantLightsToml>,
    post: Option<PostToml>,
    depth_of_field: Option<PbrDofToml>,
    debug: Option<DebugToml>,

    // Legacy sections retained for lossless migration.
    bend_sss: Option<BendShadowsToml>,
    physical_ibl: Option<PhysicalIblToml>,
    night_sky: Option<NightSkyToml>,
    air_local: Option<AirLocalToml>,
    shafts: Option<ShaftsToml>,
    post_extra: Option<PostExtraToml>,
    taa: Option<TaaToml>,
    flashlight_deferred: Option<FlashlightToml>,
    surface_debug: Option<SurfaceDebugToml>,
}

macro_rules! apply_opt {
    ($src:expr => $dst:expr, $($field:ident),+ $(,)?) => {
        if let Some(s) = $src {
            $(if let Some(v) = s.$field { $dst.$field = v; })+
        }
    };
}

fn pick_opt<T>(new_val: Option<T>, legacy_val: Option<T>, dst: &mut T) {
    if let Some(v) = new_val.or(legacy_val) {
        *dst = v;
    }
}

impl ShaderConfig {
    pub(crate) fn physical_stage(&self) -> u32 {
        if self.visual_preset.enabled && nvf_assets::authored::physical_pbr() {
            self.visual_preset.fidelity_stage.min(3)
        } else {
            0
        }
    }

    pub(super) fn live_skylight(&self, bypass: bool) -> SkylightingTuning {
        let mut sky = self.skylighting.to_tuning(self.materials);
        sky.fidelity_stage = if bypass { 0 } else { self.physical_stage() };
        if sky.fidelity_stage >= 2 {
            // Keep some bounced light in roofed exterior pixels only.
            sky.min_sky_floor = sky.min_sky_floor.max(0.14);
        }
        sky
    }

    pub(super) fn live_ao(&self, bypass: bool) -> AoTuning {
        let mut ao: AoTuning = self.ao.into();
        if !bypass && self.physical_stage() >= 2 {
            ao.multibounce = true;
            // Keep short-range contacts. Leave open-sky attenuation to the world map.
            ao.strength_scale = ao.strength_scale.min(1.45);
            ao.exponent = ao.exponent.min(1.2);
        }
        ao
    }

    pub(super) fn live_tone(&self, stage: u32) -> TonePreset {
        let mut tone = self.visual_preset.to_tone_preset();
        if stage >= 1 {
            // Compress the direct gain before time-of-day interpolation. A soft
            // shoulder preserves zero and the ordering of custom preset sliders.
            let day = &mut tone.lighting.day;
            day.sun /= 1.0 + 1.27 * day.sun;
            day.sky /= 1.0 + 0.33 * day.sky;
            let dusk = &mut tone.lighting.sunset;
            dusk.sun /= 1.0 + 0.24 * dusk.sun;
            tone.atmosphere.sky_saturation = (tone.atmosphere.sky_saturation * 1.3).min(2.0);
        }
        tone
    }

    pub fn clamp_all(&mut self) {
        let dt = TonemappingConfig::default();
        self.tonemapping.exposure = sanitize_f32(self.tonemapping.exposure, dt.exposure, EXPOSURE_RANGE);
        self.tonemapping.contrast = sanitize_f32(self.tonemapping.contrast, dt.contrast, CONTRAST_RANGE);
        self.tonemapping.highlights = sanitize_f32(self.tonemapping.highlights, dt.highlights, HIGHLIGHTS_RANGE);
        self.tonemapping.saturation = sanitize_f32(self.tonemapping.saturation, dt.saturation, SATURATION_RANGE);
        self.tonemapping.gamma = sanitize_f32(self.tonemapping.gamma, dt.gamma, GAMMA_RANGE);

        let db = BendSssConfig::default();
        self.bend_sss.sample_multiplier = self.bend_sss.sample_multiplier.clamp(BEND_SAMPLES_RANGE.0, BEND_SAMPLES_RANGE.1);
        self.bend_sss.surface_thickness = sanitize_f32(self.bend_sss.surface_thickness, db.surface_thickness, BEND_THICKNESS_RANGE);
        self.bend_sss.bilinear_threshold = sanitize_f32(self.bend_sss.bilinear_threshold, db.bilinear_threshold, BEND_BILINEAR_RANGE);
        self.bend_sss.shadow_contrast = sanitize_f32(self.bend_sss.shadow_contrast, db.shadow_contrast, BEND_CONTRAST_RANGE);

        let df = FogConfig::default();
        self.fog.density_scale = sanitize_f32(self.fog.density_scale, df.density_scale, FOG_DENSITY_RANGE);
        self.fog.power_scale = sanitize_f32(self.fog.power_scale, df.power_scale, FOG_POWER_RANGE);

        let ds = SkyConfig::default();
        self.sky.brightness = sanitize_f32(self.sky.brightness, ds.brightness, SKY_BRIGHTNESS_RANGE);
        self.sky.sun_sky_contrast = sanitize_f32(self.sky.sun_sky_contrast, ds.sun_sky_contrast, SKY_SUN_CONTRAST_RANGE);
        self.skylighting.clamp_all();
        self.materials.clamp_all();
        self.physical_celestial.clamp_all();

        self.visual_preset.clamp_all();
        self.clouds.clamp_all();
        self.ssgi.clamp_all();
        self.ssr_pbr.clamp_all();
        self.wetness.clamp_all();
        self.skin_sss.clamp_all();
        self.flashlight_deferred.clamp_all();
        self.surface_debug.clamp_all();
        self.ao.clamp_all();
        self.aerial.clamp_all();
        self.haze.clamp_all();
        self.heat_haze.clamp_all();
        self.shafts.clamp_all();
        self.physical_ibl.clamp_all();
        self.night_sky.clamp_all();
        self.light_shadows.clamp_all();
        self.distant_lights.clamp_all();
        self.post_extra.clamp_all();
        self.taa.clamp_all();
        self.water.clamp_all();
        self.grass.clamp_all();
        self.air_local.clamp_all();
        self.terrain.clamp_all();
        self.depth_of_field.clamp_all();

        let st = StyleConfig::default();
        self.style.skin = sanitize_skin_name(&self.style.skin);
        self.style.text_scale = sanitize_f32(self.style.text_scale, st.text_scale, TEXT_SCALE_RANGE);
        self.style.sidebar_width = sanitize_f32(self.style.sidebar_width, st.sidebar_width, SIDEBAR_WIDTH_RANGE);
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        let raw: ShaderConfigToml = toml::from_str(text).map_err(|e| e.message().to_string())?;
        let mut cfg = Self::default();

        apply_opt!(raw.style => cfg.style, skin, text_scale, sidebar_width);
        apply_opt!(
            raw.tonemapping => cfg.tonemapping,
            enabled, exposure, contrast, highlights, saturation, gamma
        );

        if let Some(vp) = raw.visual_preset {
            let shadows = vp.shadows;
            let midtones = vp.midtones;
            let highlights_section = vp.highlights_section;
            let lighting = vp.lighting;
            apply_opt!(
                Some(VisualPresetToml {
                    shadows: None,
                    midtones: None,
                    highlights_section: None,
                    lighting: None,
                    ..vp
                }) => cfg.visual_preset,
                enabled, fidelity_stage, daylight_tint, curve, exposure, contrast, highlights, temperature, tint, post_saturation,
                bloom_intensity, bloom_threshold, bloom_halation, sharpening, warmth, vignette,
                film_grain, adapt_ev_bias, adapt_speed, fog_density, haze_density,
                sky_saturation, shafts_strength, lut_file, lut_strength
            );
            apply_opt!(shadows => cfg.visual_preset.shadows, saturation, gamma, gain, lift);
            apply_opt!(midtones => cfg.visual_preset.midtones, saturation, gamma, gain, lift);
            apply_opt!(highlights_section => cfg.visual_preset.highlights_section, saturation, gamma, gain, lift);
            if let Some(l) = lighting {
                apply_opt!(l.day => cfg.visual_preset.lighting.day, sun, sky, ambient, ao);
                apply_opt!(l.sunset => cfg.visual_preset.lighting.sunset, sun, sky, ambient, ao);
                apply_opt!(l.night => cfg.visual_preset.lighting.night, sun, sky, ambient, ao);
                apply_opt!(l.interior => cfg.visual_preset.lighting.interior, sun, sky, ambient, ao);
            }
        }

        // [sky] consolidated with legacy [physical_ibl] and [night_sky]
        let sky_new = raw.sky;
        let ibl_leg = raw.physical_ibl;
        let night_leg = raw.night_sky;
        if let Some(v) = sky_new.as_ref().and_then(|s| s.brightness) {
            cfg.sky.brightness = v;
        }
        if let Some(v) = sky_new.as_ref().and_then(|s| s.sun_sky_contrast) {
            cfg.sky.sun_sky_contrast = v;
        }
        apply_opt!(
            raw.skylighting => cfg.skylighting,
            enabled, strength, min_sky_floor, micro_shadow_strength, rain_occlusion_strength, debug_mode
        );
        apply_opt!(
            raw.materials => cfg.materials,
            normal_relief_strength, cavity_strength, world_pbr_enabled, world_pbr_strength, foliage_specular_strength
        );
        pick_opt(
            sky_new.as_ref().and_then(|s| s.ibl_scale),
            ibl_leg.as_ref().and_then(|l| l.intensity_scale),
            &mut cfg.physical_ibl.intensity_scale,
        );
        pick_opt(
            sky_new.as_ref().and_then(|s| s.night_detail_scale),
            night_leg.as_ref().and_then(|l| l.detail_scale),
            &mut cfg.night_sky.detail_scale,
        );

        apply_opt!(
            raw.physical_celestial => cfg.physical_celestial,
            physical_sun, physical_sun_arc, sun_noon_elevation_deg, sun_azimuth_offset_deg,
            seasonal_declination, physical_sun_strength, physical_sun_ambient_balance,
            weather_coupling, physical_twilight, physical_moon, physical_moon_strength,
            physical_moon_ambient_balance, physical_moon_sky_glow, moon_brightness,
            star_strength, star_twinkle_scale, star_moon_occlusion
        );

        apply_opt!(
            raw.clouds => cfg.clouds,
            density, steps, shape, erosion, wisp, sun_colour, night_pull,
            forward, backscatter, sun_gain, level_weight, powder,
            forced_type, debug_view, physical_archetypes, cloud_ibl, cirrus_scale, shadow_strength
        );

        apply_opt!(raw.fog => cfg.fog, density_scale, power_scale);
        apply_opt!(
            raw.aerial => cfg.aerial,
            strength_scale, dome_mix_scale, lobe_scale, physical_lut
        );
        apply_opt!(raw.haze => cfg.haze, density_scale, sun_mix);
        apply_opt!(
            raw.heat_haze => cfg.heat_haze,
            amplitude_scale, horizontal_share, far_start, far_full, force_strength, mask_view
        );

        // [volumetric_light] consolidated with legacy [air_local] and [shafts]
        let vl_new = raw.volumetric_light;
        let air_leg = raw.air_local;
        let shafts_leg = raw.shafts;
        pick_opt(
            vl_new.as_ref().and_then(|v| v.air_local_enabled),
            air_leg.as_ref().and_then(|l| l.enabled),
            &mut cfg.air_local.enabled,
        );
        pick_opt(
            vl_new.as_ref().and_then(|v| v.air_local_strength),
            air_leg.as_ref().and_then(|l| l.strength_scale),
            &mut cfg.air_local.strength_scale,
        );
        pick_opt(
            vl_new.as_ref().and_then(|v| v.shafts_strength_scale),
            shafts_leg.as_ref().and_then(|l| l.strength_scale),
            &mut cfg.shafts.strength_scale,
        );
        pick_opt(
            vl_new.as_ref().and_then(|v| v.shafts_length),
            shafts_leg.as_ref().and_then(|l| l.length),
            &mut cfg.shafts.length,
        );
        pick_opt(
            vl_new.as_ref().and_then(|v| v.shafts_source_radius),
            shafts_leg.as_ref().and_then(|l| l.source_radius),
            &mut cfg.shafts.source_radius,
        );

        // [bend_shadows] renamed from legacy [bend_sss]
        let bs_new = raw.bend_shadows;
        let bs_leg = raw.bend_sss;
        pick_opt(
            bs_new.as_ref().and_then(|b| b.sample_multiplier),
            bs_leg.as_ref().and_then(|l| l.sample_multiplier),
            &mut cfg.bend_sss.sample_multiplier,
        );
        pick_opt(
            bs_new.as_ref().and_then(|b| b.surface_thickness),
            bs_leg.as_ref().and_then(|l| l.surface_thickness),
            &mut cfg.bend_sss.surface_thickness,
        );
        pick_opt(
            bs_new.as_ref().and_then(|b| b.bilinear_threshold),
            bs_leg.as_ref().and_then(|l| l.bilinear_threshold),
            &mut cfg.bend_sss.bilinear_threshold,
        );
        pick_opt(
            bs_new.as_ref().and_then(|b| b.shadow_contrast),
            bs_leg.as_ref().and_then(|l| l.shadow_contrast),
            &mut cfg.bend_sss.shadow_contrast,
        );
        pick_opt(
            bs_new.as_ref().and_then(|b| b.debug_view),
            bs_leg.as_ref().and_then(|l| l.debug_view),
            &mut cfg.bend_sss.debug_view,
        );

        apply_opt!(
            raw.light_shadows => cfg.light_shadows,
            max_lights, draws_per_frame, pcss_sun_shadows, pcss_softness
        );
        apply_opt!(
            raw.ao => cfg.ao,
            radius, strength_scale, fade_start, fade_end, lamps, exponent,
            multibounce, debug_view, bent_normals
        );
        apply_opt!(raw.ssgi => cfg.ssgi, strength_scale, radius_scale, debug_view);
        apply_opt!(
            raw.ssr_pbr => cfg.ssr_pbr,
            enabled, strength, max_roughness, thickness, edge_fade, debug_view
        );
        apply_opt!(
            raw.wetness => cfg.wetness,
            enabled, force_wetness, wetness_amount, puddle_coverage, rain_ripples,
            porosity_darkening, puddle_roughness, waterline_height, debug_view
        );
        apply_opt!(raw.water => cfg.water, caustic_strength, sky_reflect_scale);
        apply_opt!(
            raw.grass => cfg.grass,
            density_scale, min_size, wind_scale, fade_start_scale, fade_range_scale,
            cast_shadows, scrub_translucency, lod_enabled, lod_distance,
            distance_thinning, thin_start, thin_strength, hiz_cull
        );
        apply_opt!(raw.terrain => cfg.terrain, pom_self_shadow, pom_shadow_strength);
        apply_opt!(
            raw.skin_sss => cfg.skin_sss,
            enabled, strength, radius_mm, albedo_detail, depth_follow,
            normal_follow, spec_protect, warmth, debug_view
        );

        // [flashlight] renamed from legacy [flashlight_deferred]
        let fl_new = raw.flashlight;
        let fl_leg = raw.flashlight_deferred;
        pick_opt(fl_new.as_ref().and_then(|f| f.enabled), fl_leg.as_ref().and_then(|l| l.enabled), &mut cfg.flashlight_deferred.enabled);
        pick_opt(fl_new.as_ref().and_then(|f| f.always_on_preview), fl_leg.as_ref().and_then(|l| l.always_on_preview), &mut cfg.flashlight_deferred.always_on_preview);
        pick_opt(fl_new.as_ref().and_then(|f| f.replace_forward_spot), fl_leg.as_ref().and_then(|l| l.replace_forward_spot), &mut cfg.flashlight_deferred.replace_forward_spot);
        pick_opt(fl_new.as_ref().and_then(|f| f.intensity), fl_leg.as_ref().and_then(|l| l.intensity), &mut cfg.flashlight_deferred.intensity);
        pick_opt(fl_new.as_ref().and_then(|f| f.range), fl_leg.as_ref().and_then(|l| l.range), &mut cfg.flashlight_deferred.range);
        pick_opt(fl_new.as_ref().and_then(|f| f.outer_angle_deg), fl_leg.as_ref().and_then(|l| l.outer_angle_deg), &mut cfg.flashlight_deferred.outer_angle_deg);
        pick_opt(fl_new.as_ref().and_then(|f| f.inner_ratio), fl_leg.as_ref().and_then(|l| l.inner_ratio), &mut cfg.flashlight_deferred.inner_ratio);
        pick_opt(fl_new.as_ref().and_then(|f| f.falloff), fl_leg.as_ref().and_then(|l| l.falloff), &mut cfg.flashlight_deferred.falloff);
        pick_opt(fl_new.as_ref().and_then(|f| f.hotspot_limit), fl_leg.as_ref().and_then(|l| l.hotspot_limit), &mut cfg.flashlight_deferred.hotspot_limit);
        pick_opt(fl_new.as_ref().and_then(|f| f.cookie_strength), fl_leg.as_ref().and_then(|l| l.cookie_strength), &mut cfg.flashlight_deferred.cookie_strength);
        pick_opt(fl_new.as_ref().and_then(|f| f.contact_shadows), fl_leg.as_ref().and_then(|l| l.contact_shadows), &mut cfg.flashlight_deferred.contact_shadows);
        pick_opt(fl_new.as_ref().and_then(|f| f.volumetric_intensity), fl_leg.as_ref().and_then(|l| l.volumetric_intensity), &mut cfg.flashlight_deferred.volumetric_intensity);
        pick_opt(fl_new.as_ref().and_then(|f| f.debug_view), fl_leg.as_ref().and_then(|l| l.debug_view), &mut cfg.flashlight_deferred.debug_view);

        apply_opt!(
            raw.distant_lights => cfg.distant_lights,
            brightness_scale, shimmer_scale, halo_scale
        );

        // [post] consolidated with legacy [post_extra] and [taa]
        let post_new = raw.post;
        let post_leg = raw.post_extra;
        let taa_leg = raw.taa;
        pick_opt(
            post_new.as_ref().and_then(|p| p.bloom_knee_scale),
            post_leg.as_ref().and_then(|l| l.bloom_knee_scale),
            &mut cfg.post_extra.bloom_knee_scale,
        );
        pick_opt(
            post_new.as_ref().and_then(|p| p.bright_pass_scale),
            post_leg.as_ref().and_then(|l| l.bright_pass_scale),
            &mut cfg.post_extra.bright_pass_scale,
        );
        pick_opt(
            post_new.as_ref().and_then(|p| p.physical_halation),
            post_leg.as_ref().and_then(|l| l.physical_halation),
            &mut cfg.post_extra.physical_halation,
        );
        pick_opt(
            post_new.as_ref().and_then(|p| p.taa_camera_locked),
            taa_leg.as_ref().and_then(|l| l.camera_locked),
            &mut cfg.taa.camera_locked,
        );

        apply_opt!(
            raw.depth_of_field => cfg.depth_of_field,
            enabled, quality, aperture, focal_length, sensor_size, crop_factor, lens_breathing,
            max_blur, near_blur, far_blur, manual_focus, focus_speed, focus_deadband,
            bokeh_blades, blade_curvature, aperture_rotation, anamorphic_squeeze, cat_eye,
            pupil_clipping, optical_vignetting, bokeh_distortion, spherical_aberration,
            chromatic_aberration, onion_ring, bokeh_highlight, scatter_enabled, scatter_threshold,
            scatter_intensity, scatter_max_sprites, diffraction, temporal_stability, weapon_blur,
            ads_aperture_scale, ads_weapon_blur, ads_clear_radius, pipboy_blur, pipboy_focus,
            dialogue_aperture, distant_blur, distant_blur_start, distant_blur_end,
            distant_blur_strength, debug_view
        );

        // [debug].surface_channel renamed from legacy [surface_debug].channel
        pick_opt(
            raw.debug.as_ref().and_then(|d| d.surface_channel),
            raw.surface_debug.as_ref().and_then(|l| l.channel),
            &mut cfg.surface_debug.channel,
        );

        // Migrate legacy [tonemapping] overrides from pre-stage2 ShaderSettings.toml files
        // when [visual_preset] was not explicitly enabled yet, then clear the legacy block
        // so disabling `visual_preset.enabled` and saving later stays disabled on reload.
        if !cfg.visual_preset.enabled && cfg.tonemapping.enabled && cfg.visual_preset == VisualPresetConfig::default() {
            cfg.visual_preset.enabled = true;
            cfg.visual_preset.exposure = cfg.tonemapping.exposure;
            cfg.visual_preset.contrast = cfg.tonemapping.contrast;
            cfg.visual_preset.highlights = cfg.tonemapping.highlights;
            cfg.visual_preset.post_saturation = cfg.tonemapping.saturation;
            cfg.visual_preset.shadows.gamma = cfg.tonemapping.gamma;
            cfg.visual_preset.midtones.gamma = cfg.tonemapping.gamma;
            cfg.visual_preset.highlights_section.gamma = cfg.tonemapping.gamma;
            cfg.tonemapping = TonemappingConfig::default();
        }
        cfg.clamp_all();
        Ok(cfg)
    }

    pub fn to_toml(&self) -> String {
        let mut c = self.clone();
        c.clamp_all();
        let vp = &c.visual_preset;
        let slot_toml = |name: &str, s: &LightingSlotConfig| -> String {
            format!(
                "[visual_preset.lighting.{name}]\n\
                 sun = {:.4}\n\
                 sky = {:.4}\n\
                 ambient = {:.4}\n\
                 ao = {:.4}\n\n",
                s.sun, s.sky, s.ambient, s.ao
            )
        };
        let sec_toml = |name: &str, s: &SectionGradeConfig| -> String {
            format!(
                "[visual_preset.{name}]\n\
                 saturation = {:.4}\n\
                 gamma = {:.4}\n\
                 gain = {:.4}\n\
                 lift = {:.4}\n\n",
                s.saturation, s.gamma, s.gain, s.lift
            )
        };
        let skin_toml = toml::Value::String(c.style.skin.clone());
        let curve_toml = toml::Value::String(vp.curve.clone());
        let lut_file_toml = toml::Value::String(vp.lut_file.clone());

        let header_and_preset = format!(
            "# NVForever live shader overlay settings (toggle overlay with O in game)\n\
             # Safe to edit or delete; missing keys fall back to defaults.\n\n\
             # === Overlay UI ===\n\
             [style]\n\
             skin = {skin_toml}\n\
             text_scale = {:.2}\n\
             sidebar_width = {:.1}\n\n\
             # === Tonemapping & Visual Preset ===\n\
             [visual_preset]\n\
             enabled = {}\n\
             fidelity_stage = {}\n\
             daylight_tint = {:.4}\n\
             curve = {curve_toml}\n\
             exposure = {:.4}\n\
             contrast = {:.4}\n\
             highlights = {:.4}\n\
             temperature = {:.4}\n\
             tint = {:.4}\n\
             post_saturation = {:.4}\n\
             bloom_intensity = {:.4}\n\
             bloom_threshold = {:.4}\n\
             bloom_halation = {:.4}\n\
             sharpening = {:.4}\n\
             warmth = {:.4}\n\
             vignette = {:.4}\n\
             film_grain = {:.4}\n\
             adapt_ev_bias = {:.4}\n\
             adapt_speed = {:.4}\n\
             fog_density = {:.4}\n\
             haze_density = {:.4}\n\
             sky_saturation = {:.4}\n\
             shafts_strength = {:.4}\n\
             lut_file = {lut_file_toml}\n\
             lut_strength = {:.4}\n\n\
             {}{}{}{}{}{}{}",
            c.style.text_scale,
            c.style.sidebar_width,
            vp.enabled,
            vp.fidelity_stage,
            vp.daylight_tint,
            vp.exposure,
            vp.contrast,
            vp.highlights,
            vp.temperature,
            vp.tint,
            vp.post_saturation,
            vp.bloom_intensity,
            vp.bloom_threshold,
            vp.bloom_halation,
            vp.sharpening,
            vp.warmth,
            vp.vignette,
            vp.film_grain,
            vp.adapt_ev_bias,
            vp.adapt_speed,
            vp.fog_density,
            vp.haze_density,
            vp.sky_saturation,
            vp.shafts_strength,
            vp.lut_strength,
            sec_toml("shadows", &vp.shadows),
            sec_toml("midtones", &vp.midtones),
            sec_toml("highlights_section", &vp.highlights_section),
            slot_toml("day", &vp.lighting.day),
            slot_toml("sunset", &vp.lighting.sunset),
            slot_toml("night", &vp.lighting.night),
            slot_toml("interior", &vp.lighting.interior),
        );

        let atmosphere_toml = format!(
            "# === Atmosphere ===\n\
             [sky]\n\
             brightness = {:.4}\n\
             sun_sky_contrast = {:.4}\n\
             ibl_scale = {:.4}\n\
             night_detail_scale = {:.4}\n\n\
             [physical_celestial]\n\
             physical_sun = {}\n\
             physical_sun_arc = {}\n\
             sun_noon_elevation_deg = {:.2}\n\
             sun_azimuth_offset_deg = {:.2}\n\
             seasonal_declination = {}\n\
             physical_sun_strength = {:.4}\n\
             physical_sun_ambient_balance = {:.4}\n\
             weather_coupling = {}\n\
             physical_twilight = {}\n\
             physical_moon = {}\n\
             physical_moon_strength = {:.4}\n\
             physical_moon_ambient_balance = {:.4}\n\
             physical_moon_sky_glow = {:.4}\n\
             moon_brightness = {:.4}\n\
             star_strength = {:.4}\n\
             star_twinkle_scale = {:.4}\n\
             star_moon_occlusion = {}\n\n\
             [clouds]\n\
             density = {:.4}\n\
             steps = {}\n\
             shape = {:.4}\n\
             erosion = {:.4}\n\
             wisp = {:.4}\n\
             sun_colour = {:.4}\n\
             night_pull = {:.4}\n\
             forward = {:.4}\n\
             backscatter = {:.4}\n\
             sun_gain = {:.4}\n\
             level_weight = {:.4}\n\
             powder = {:.4}\n\
             forced_type = {}\n\
             debug_view = {}\n\
             physical_archetypes = {}\n\
             cloud_ibl = {}\n\
             cirrus_scale = {:.4}\n\
             shadow_strength = {:.4}\n\n\
             [fog]\n\
             density_scale = {:.4}\n\
             power_scale = {:.4}\n\n\
             [aerial]\n\
             strength_scale = {:.4}\n\
             dome_mix_scale = {:.4}\n\
             lobe_scale = {:.4}\n\
             physical_lut = {}\n\n\
             [haze]\n\
             density_scale = {:.4}\n\
             sun_mix = {:.4}\n\n\
             [heat_haze]\n\
             amplitude_scale = {:.4}\n\
             horizontal_share = {:.4}\n\
             far_start = {:.1}\n\
             far_full = {:.1}\n\
             force_strength = {}\n\
             mask_view = {}\n\n\
             [volumetric_light]\n\
             air_local_enabled = {}\n\
             air_local_strength = {:.4}\n\
             shafts_strength_scale = {:.4}\n\
             shafts_length = {:.4}\n\
             shafts_source_radius = {:.4}\n\n",
            c.sky.brightness,
            c.sky.sun_sky_contrast,
            c.physical_ibl.intensity_scale,
            c.night_sky.detail_scale,
            c.physical_celestial.physical_sun,
            c.physical_celestial.physical_sun_arc,
            c.physical_celestial.sun_noon_elevation_deg,
            c.physical_celestial.sun_azimuth_offset_deg,
            c.physical_celestial.seasonal_declination,
            c.physical_celestial.physical_sun_strength,
            c.physical_celestial.physical_sun_ambient_balance,
            c.physical_celestial.weather_coupling,
            c.physical_celestial.physical_twilight,
            c.physical_celestial.physical_moon,
            c.physical_celestial.physical_moon_strength,
            c.physical_celestial.physical_moon_ambient_balance,
            c.physical_celestial.physical_moon_sky_glow,
            c.physical_celestial.moon_brightness,
            c.physical_celestial.star_strength,
            c.physical_celestial.star_twinkle_scale,
            c.physical_celestial.star_moon_occlusion,
            c.clouds.density,
            c.clouds.steps,
            c.clouds.shape,
            c.clouds.erosion,
            c.clouds.wisp,
            c.clouds.sun_colour,
            c.clouds.night_pull,
            c.clouds.forward,
            c.clouds.backscatter,
            c.clouds.sun_gain,
            c.clouds.level_weight,
            c.clouds.powder,
            c.clouds.forced_type,
            c.clouds.debug_view,
            c.clouds.physical_archetypes,
            c.clouds.cloud_ibl,
            c.clouds.cirrus_scale,
            c.clouds.shadow_strength,
            c.fog.density_scale,
            c.fog.power_scale,
            c.aerial.strength_scale,
            c.aerial.dome_mix_scale,
            c.aerial.lobe_scale,
            c.aerial.physical_lut,
            c.haze.density_scale,
            c.haze.sun_mix,
            c.heat_haze.amplitude_scale,
            c.heat_haze.horizontal_share,
            c.heat_haze.far_start,
            c.heat_haze.far_full,
            c.heat_haze.force_strength,
            c.heat_haze.mask_view,
            c.air_local.enabled,
            c.air_local.strength_scale,
            c.shafts.strength_scale,
            c.shafts.length,
            c.shafts.source_radius,
        );

        let lighting_surfaces_toml = format!(
            "# === Lighting & Shadows ===\n\
             [bend_shadows]\n\
             sample_multiplier = {}\n\
             surface_thickness = {:.4}\n\
             bilinear_threshold = {:.4}\n\
             shadow_contrast = {:.4}\n\
             debug_view = {}\n\n\
             [skylighting]\n\
             enabled = {}\n\
             strength = {:.4}\n\
             min_sky_floor = {:.4}\n\
             micro_shadow_strength = {:.4}\n\
             rain_occlusion_strength = {:.4}\n\
             debug_mode = {}\n\n\
             [light_shadows]\n\
             max_lights = {}\n\
             draws_per_frame = {}\n\
             pcss_sun_shadows = {}\n\
             pcss_softness = {:.4}\n\n\
             [ao]\n\
             radius = {:.2}\n\
             strength_scale = {:.4}\n\
             fade_start = {:.1}\n\
             fade_end = {:.1}\n\
             lamps = {:.4}\n\
             exponent = {:.4}\n\
             multibounce = {}\n\
             debug_view = {}\n\
             bent_normals = {}\n\n\
             [ssgi]\n\
             strength_scale = {:.4}\n\
             radius_scale = {:.4}\n\
             debug_view = {}\n\n\
             # === Surfaces & Foliage ===\n\
             [ssr_pbr]\n\
             enabled = {}\n\
             strength = {:.4}\n\
             max_roughness = {:.4}\n\
             thickness = {:.4}\n\
             edge_fade = {:.4}\n\
             debug_view = {}\n\n\
             [wetness]\n\
             enabled = {}\n\
             force_wetness = {}\n\
             wetness_amount = {:.4}\n\
             puddle_coverage = {:.4}\n\
             rain_ripples = {:.4}\n\
             porosity_darkening = {:.4}\n\
             puddle_roughness = {:.4}\n\
             waterline_height = {:.1}\n\
             debug_view = {}\n\n\
             [water]\n\
             caustic_strength = {:.4}\n\
             sky_reflect_scale = {:.4}\n\n\
             [grass]\n\
             density_scale = {:.4}\n\
             min_size = {:.2}\n\
             wind_scale = {:.4}\n\
             fade_start_scale = {:.4}\n\
             fade_range_scale = {:.4}\n\
             cast_shadows = {}\n\
             scrub_translucency = {}\n\
             lod_enabled = {}\n\
             lod_distance = {:.1}\n\
             distance_thinning = {}\n\
             thin_start = {:.1}\n\
             thin_strength = {:.4}\n\
             hiz_cull = {}\n\n\
             [terrain]\n\
             pom_self_shadow = {}\n\
             pom_shadow_strength = {:.4}\n\n\
             [materials]\n\
             normal_relief_strength = {:.4}\n\
             cavity_strength = {:.4}\n\
             world_pbr_enabled = {}\n\
             world_pbr_strength = {:.4}\n\
             foliage_specular_strength = {:.4}\n\n",
            c.bend_sss.sample_multiplier,
            c.bend_sss.surface_thickness,
            c.bend_sss.bilinear_threshold,
            c.bend_sss.shadow_contrast,
            c.bend_sss.debug_view,
            c.skylighting.enabled,
            c.skylighting.strength,
            c.skylighting.min_sky_floor,
            c.skylighting.micro_shadow_strength,
            c.skylighting.rain_occlusion_strength,
            c.skylighting.debug_mode,
            c.light_shadows.max_lights,
            c.light_shadows.draws_per_frame,
            c.light_shadows.pcss_sun_shadows,
            c.light_shadows.pcss_softness,
            c.ao.radius,
            c.ao.strength_scale,
            c.ao.fade_start,
            c.ao.fade_end,
            c.ao.lamps,
            c.ao.exponent,
            c.ao.multibounce,
            c.ao.debug_view,
            c.ao.bent_normals,
            c.ssgi.strength_scale,
            c.ssgi.radius_scale,
            c.ssgi.debug_view,
            c.ssr_pbr.enabled,
            c.ssr_pbr.strength,
            c.ssr_pbr.max_roughness,
            c.ssr_pbr.thickness,
            c.ssr_pbr.edge_fade,
            c.ssr_pbr.debug_view,
            c.wetness.enabled,
            c.wetness.force_wetness,
            c.wetness.wetness_amount,
            c.wetness.puddle_coverage,
            c.wetness.rain_ripples,
            c.wetness.porosity_darkening,
            c.wetness.puddle_roughness,
            c.wetness.waterline_height,
            c.wetness.debug_view,
            c.water.caustic_strength,
            c.water.sky_reflect_scale,
            c.grass.density_scale,
            c.grass.min_size,
            c.grass.wind_scale,
            c.grass.fade_start_scale,
            c.grass.fade_range_scale,
            c.grass.cast_shadows,
            c.grass.scrub_translucency,
            c.grass.lod_enabled,
            c.grass.lod_distance,
            c.grass.distance_thinning,
            c.grass.thin_start,
            c.grass.thin_strength,
            c.grass.hiz_cull,
            c.terrain.pom_self_shadow,
            c.terrain.pom_shadow_strength,
            c.materials.normal_relief_strength,
            c.materials.cavity_strength,
            c.materials.world_pbr_enabled,
            c.materials.world_pbr_strength,
            c.materials.foliage_specular_strength,
        );

        let d = &c.depth_of_field;
        let tail_toml = format!(
            "# === Skin, Flashlight & Distant Lights ===\n\
             [skin_sss]\n\
             enabled = {}\n\
             strength = {:.4}\n\
             radius_mm = {:.2}\n\
             albedo_detail = {:.4}\n\
             depth_follow = {:.4}\n\
             normal_follow = {:.4}\n\
             spec_protect = {:.4}\n\
             warmth = {:.4}\n\
             debug_view = {}\n\n\
             [flashlight]\n\
             enabled = {}\n\
             always_on_preview = {}\n\
             replace_forward_spot = {}\n\
             intensity = {:.4}\n\
             range = {:.1}\n\
             outer_angle_deg = {:.2}\n\
             inner_ratio = {:.4}\n\
             falloff = {:.4}\n\
             hotspot_limit = {:.4}\n\
             cookie_strength = {:.4}\n\
             contact_shadows = {:.4}\n\
             volumetric_intensity = {:.4}\n\
             debug_view = {}\n\n\
             [distant_lights]\n\
             brightness_scale = {:.4}\n\
             shimmer_scale = {:.4}\n\
             halo_scale = {:.4}\n\n\
             # === Post-Processing & Depth of Field ===\n\
             [post]\n\
             bloom_knee_scale = {:.4}\n\
             bright_pass_scale = {:.4}\n\
             physical_halation = {}\n\
             taa_camera_locked = {:.2}\n\n\
             [depth_of_field]\n\
             enabled = {}\n\
             quality = {}\n\
             aperture = {:.4}\n\
             focal_length = {:.2}\n\
             sensor_size = {:.2}\n\
             crop_factor = {:.4}\n\
             lens_breathing = {:.4}\n\
             max_blur = {:.2}\n\
             near_blur = {:.4}\n\
             far_blur = {:.4}\n\
             manual_focus = {:.2}\n\
             focus_speed = {:.4}\n\
             focus_deadband = {:.4}\n\
             bokeh_blades = {}\n\
             blade_curvature = {:.4}\n\
             aperture_rotation = {:.2}\n\
             anamorphic_squeeze = {:.4}\n\
             cat_eye = {:.4}\n\
             pupil_clipping = {:.4}\n\
             optical_vignetting = {:.4}\n\
             bokeh_distortion = {:.4}\n\
             spherical_aberration = {:.4}\n\
             chromatic_aberration = {:.4}\n\
             onion_ring = {:.4}\n\
             bokeh_highlight = {:.4}\n\
             scatter_enabled = {}\n\
             scatter_threshold = {:.4}\n\
             scatter_intensity = {:.4}\n\
             scatter_max_sprites = {}\n\
             diffraction = {:.4}\n\
             temporal_stability = {:.4}\n\
             weapon_blur = {:.4}\n\
             ads_aperture_scale = {:.4}\n\
             ads_weapon_blur = {:.4}\n\
             ads_clear_radius = {:.4}\n\
             pipboy_blur = {:.4}\n\
             pipboy_focus = {:.4}\n\
             dialogue_aperture = {:.4}\n\
             distant_blur = {}\n\
             distant_blur_start = {:.1}\n\
             distant_blur_end = {:.1}\n\
             distant_blur_strength = {:.4}\n\
             debug_view = {}\n\n\
             # === Diagnostics ===\n\
             [debug]\n\
             surface_channel = {}\n",
            c.skin_sss.enabled,
            c.skin_sss.strength,
            c.skin_sss.radius_mm,
            c.skin_sss.albedo_detail,
            c.skin_sss.depth_follow,
            c.skin_sss.normal_follow,
            c.skin_sss.spec_protect,
            c.skin_sss.warmth,
            c.skin_sss.debug_view,
            c.flashlight_deferred.enabled,
            c.flashlight_deferred.always_on_preview,
            c.flashlight_deferred.replace_forward_spot,
            c.flashlight_deferred.intensity,
            c.flashlight_deferred.range,
            c.flashlight_deferred.outer_angle_deg,
            c.flashlight_deferred.inner_ratio,
            c.flashlight_deferred.falloff,
            c.flashlight_deferred.hotspot_limit,
            c.flashlight_deferred.cookie_strength,
            c.flashlight_deferred.contact_shadows,
            c.flashlight_deferred.volumetric_intensity,
            c.flashlight_deferred.debug_view,
            c.distant_lights.brightness_scale,
            c.distant_lights.shimmer_scale,
            c.distant_lights.halo_scale,
            c.post_extra.bloom_knee_scale,
            c.post_extra.bright_pass_scale,
            c.post_extra.physical_halation,
            c.taa.camera_locked,
            d.enabled, d.quality, d.aperture, d.focal_length, d.sensor_size, d.crop_factor,
            d.lens_breathing, d.max_blur, d.near_blur, d.far_blur, d.manual_focus, d.focus_speed,
            d.focus_deadband, d.bokeh_blades, d.blade_curvature, d.aperture_rotation,
            d.anamorphic_squeeze, d.cat_eye, d.pupil_clipping, d.optical_vignetting,
            d.bokeh_distortion, d.spherical_aberration, d.chromatic_aberration, d.onion_ring,
            d.bokeh_highlight, d.scatter_enabled, d.scatter_threshold, d.scatter_intensity,
            d.scatter_max_sprites, d.diffraction, d.temporal_stability, d.weapon_blur,
            d.ads_aperture_scale, d.ads_weapon_blur, d.ads_clear_radius, d.pipboy_blur,
            d.pipboy_focus, d.dialogue_aperture, d.distant_blur, d.distant_blur_start,
            d.distant_blur_end, d.distant_blur_strength, d.debug_view,
            c.surface_debug.channel,
        );

        format!("{header_and_preset}{atmosphere_toml}{lighting_surfaces_toml}{tail_toml}")
    }
}

pub fn config_path() -> Option<PathBuf> {
    fnv_install::EngineHome::default_root().map(|h| h.join("ShaderSettings.toml"))
}

pub fn load_from_disk() -> (ShaderConfig, bool, Option<String>) {
    let Some(path) = config_path() else {
        return (ShaderConfig::default(), false, None);
    };
    if !path.exists() {
        return (ShaderConfig::default(), false, None);
    }
    match std::fs::read_to_string(&path) {
        Ok(text) => match ShaderConfig::from_toml(&text) {
            Ok(cfg) => (cfg, true, None),
            Err(e) => (ShaderConfig::default(), true, Some(format!("ShaderSettings.toml parse error: {e}"))),
        },
        Err(e) => (ShaderConfig::default(), true, Some(format!("ShaderSettings.toml read error: {e}"))),
    }
}

pub fn save_to_disk(cfg: &ShaderConfig) -> Result<PathBuf, String> {
    let path = config_path().ok_or_else(|| "no NVForever home folder found".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&path, cfg.to_toml()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_values_within_bounds() {
        let mut cfg = ShaderConfig::default();
        cfg.style.skin = "Pip-Boy".to_string();
        cfg.style.text_scale = 1.1;
        cfg.style.sidebar_width = 280.0;
        cfg.bend_sss.sample_multiplier = 2;
        cfg.bend_sss.surface_thickness = 0.035;
        cfg.bend_sss.bilinear_threshold = 0.12;
        cfg.bend_sss.shadow_contrast = 1.6;
        cfg.bend_sss.debug_view = true;
        cfg.fog.density_scale = 0.85;
        cfg.fog.power_scale = 1.25;
        cfg.sky.brightness = 1.35;

        let toml_out = cfg.to_toml();
        assert!(!toml_out.contains("[tonemapping]"));
        assert!(toml_out.contains("[bend_shadows]"));
        assert!(!toml_out.contains("[bend_sss]"));

        let reparsed = ShaderConfig::from_toml(&toml_out).expect("valid toml");
        assert_eq!(reparsed.style.skin, "Pip-Boy");
        assert!((reparsed.style.text_scale - 1.1).abs() < 1e-3);
        assert!((reparsed.style.sidebar_width - 280.0).abs() < 1e-2);
        assert_eq!(reparsed.bend_sss.sample_multiplier, 2);
        assert!(reparsed.bend_sss.debug_view);
        assert!((reparsed.fog.density_scale - 0.85).abs() < 1e-4);
        assert!((reparsed.sky.brightness - 1.35).abs() < 1e-4);

        // Legacy enabled [tonemapping] migrates into [visual_preset] directly via from_toml()
        // and clears the legacy flag.
        let legacy_str = "
[tonemapping]
enabled = true
exposure = 0.75
contrast = 1.15
highlights = 0.4
saturation = 1.25
gamma = 0.9
";
        let migrated = ShaderConfig::from_toml(legacy_str).expect("legacy tonemapping");
        assert!((migrated.visual_preset.exposure - 0.75).abs() < 1e-4);
        assert!((migrated.visual_preset.contrast - 1.15).abs() < 1e-4);
        assert!((migrated.visual_preset.highlights - 0.4).abs() < 1e-4);
        assert!((migrated.visual_preset.post_saturation - 1.25).abs() < 1e-4);
        assert!((migrated.visual_preset.midtones.gamma - 0.9).abs() < 1e-4);
        assert!(migrated.visual_preset.enabled);
        assert!(!migrated.tonemapping.enabled);
    }

    #[test]
    fn partial_toml_uses_defaults_and_clamps_outliers() {
        let text = "
[tonemapping]
exposure = 42.0
contrast = -5.0

[sky]
brightness = 0.01
";
        let cfg = ShaderConfig::from_toml(text).expect("partial toml");
        assert_eq!(cfg.tonemapping.exposure, EXPOSURE_RANGE.1);
        assert_eq!(cfg.tonemapping.contrast, CONTRAST_RANGE.0);
        assert_eq!(cfg.tonemapping.saturation, 1.0);
        assert_eq!(cfg.sky.brightness, SKY_BRIGHTNESS_RANGE.0);
        assert_eq!(cfg.fog, FogConfig::default());
        assert_eq!(cfg.bend_sss, BendSssConfig::default());
    }

    #[test]
    fn malformed_toml_returns_error() {
        let err = ShaderConfig::from_toml("[tonemapping\nbroken =").expect_err("must reject invalid syntax");
        assert!(!err.is_empty());
    }

    #[test]
    fn visual_preset_config_round_trips_and_migrates_legacy_tonemapping() {
        let mut cfg = ShaderConfig::default();
        cfg.visual_preset.enabled = true;
        cfg.visual_preset.curve = "agx".into();
        cfg.visual_preset.exposure = 0.35;
        cfg.visual_preset.temperature = 0.08;
        cfg.visual_preset.shadows = SectionGradeConfig { saturation: 0.9, gamma: 1.05, gain: 1.1, lift: 0.01 };
        cfg.visual_preset.bloom_halation = 0.3;
        cfg.visual_preset.vignette = 0.2;
        cfg.visual_preset.adapt_ev_bias = -0.25;
        cfg.visual_preset.lighting.day.sun = 1.25;
        cfg.visual_preset.lighting.night.ambient = 0.65;
        cfg.visual_preset.fog_density = 1.4;
        cfg.visual_preset.shafts_strength = 1.5;
        cfg.visual_preset.lut_file = "luts/mojave.cube".into();
        cfg.visual_preset.lut_strength = 0.65;

        let reparsed = ShaderConfig::from_toml(&cfg.to_toml()).expect("valid toml");
        assert!(reparsed.visual_preset.enabled);
        assert_eq!(reparsed.visual_preset.curve, "agx");
        assert_eq!(reparsed.visual_preset.lut_file, "luts/mojave.cube");
        assert!((reparsed.visual_preset.lut_strength - 0.65).abs() < 1e-4);
        assert!((reparsed.visual_preset.exposure - 0.35).abs() < 1e-4);
        assert!((reparsed.visual_preset.temperature - 0.08).abs() < 1e-4);
        assert!((reparsed.visual_preset.shadows.gamma - 1.05).abs() < 1e-4);
        assert!((reparsed.visual_preset.bloom_halation - 0.3).abs() < 1e-4);
        assert!((reparsed.visual_preset.vignette - 0.2).abs() < 1e-4);
        assert!((reparsed.visual_preset.adapt_ev_bias + 0.25).abs() < 1e-4);

        let mut dof_cfg = ShaderConfig::default();
        dof_cfg.depth_of_field.enabled = true;
        dof_cfg.depth_of_field.quality = 2;
        dof_cfg.depth_of_field.aperture = 1.8;
        dof_cfg.depth_of_field.bokeh_blades = 8;
        dof_cfg.depth_of_field.anamorphic_squeeze = 1.33;
        dof_cfg.depth_of_field.debug_view = 8;
        let reparsed_dof = ShaderConfig::from_toml(&dof_cfg.to_toml()).expect("valid dof toml");
        assert!(reparsed_dof.depth_of_field.enabled);
        assert_eq!(reparsed_dof.depth_of_field.quality, 2);
        assert!((reparsed_dof.depth_of_field.aperture - 1.8).abs() < 1e-4);
        assert_eq!(reparsed_dof.depth_of_field.bokeh_blades, 8);
        assert!((reparsed_dof.depth_of_field.anamorphic_squeeze - 1.33).abs() < 1e-4);
        assert_eq!(reparsed_dof.depth_of_field.debug_view, 8);
        assert!((reparsed.visual_preset.lighting.day.sun - 1.25).abs() < 1e-4);
        assert!((reparsed.visual_preset.lighting.night.ambient - 0.65).abs() < 1e-4);
        assert!((reparsed.visual_preset.fog_density - 1.4).abs() < 1e-4);
        assert!((reparsed.visual_preset.shafts_strength - 1.5).abs() < 1e-4);
        let tp = reparsed.visual_preset.to_tone_preset();
        assert_eq!(tp.curve, PresetCurve::AgX);
        assert!((tp.lighting.day.sun - 1.25).abs() < 1e-4);
        assert_eq!(tp.lut.file.as_deref(), Some("luts/mojave.cube"));
        assert!((tp.lut.strength - 0.65).abs() < 1e-4);

        // Invalid LUT paths sanitize to empty during clamping.
        let mut bad_lut = VisualPresetConfig {
            lut_file: "../escape.cube".into(),
            lut_strength: 4.0,
            ..Default::default()
        };
        bad_lut.clamp_all();
        assert!(bad_lut.lut_file.is_empty());
        assert_eq!(bad_lut.lut_strength, 1.0);

        let legacy = "
[tonemapping]
enabled = true
exposure = 0.6
contrast = 1.1
highlights = 0.25
saturation = 1.2
gamma = 0.92
";
        let mut migrated = ShaderConfig::from_toml(legacy).expect("legacy toml");
        assert!(migrated.visual_preset.enabled);
        assert!(!migrated.tonemapping.enabled);
        assert!((migrated.visual_preset.exposure - 0.6).abs() < 1e-4);
        assert!((migrated.visual_preset.contrast - 1.1).abs() < 1e-4);
        assert!((migrated.visual_preset.highlights - 0.25).abs() < 1e-4);
        assert!((migrated.visual_preset.post_saturation - 1.2).abs() < 1e-4);
        assert!((migrated.visual_preset.midtones.gamma - 0.92).abs() < 1e-4);

        // Disabling visual_preset and round-tripping must NOT re-trigger legacy migration.
        migrated.visual_preset.enabled = false;
        let disabled_roundtrip = ShaderConfig::from_toml(&migrated.to_toml()).expect("disabled roundtrip");
        assert!(!disabled_roundtrip.visual_preset.enabled);

        // Tonemapping dirty check ignores Stage 2 TimeOfDay/GlowBloom/Atmosphere fields.
        let base_vp = VisualPresetConfig::default();
        let mut tod_only = base_vp.clone();
        tod_only.lighting.day.sun = 1.5;
        tod_only.bloom_intensity = 1.6;
        tod_only.fog_density = 1.4;
        assert!(!tod_only.is_tonemapping_dirty(&base_vp));
        tod_only.lut_file = "luts/film.cube".into();
        assert!(tod_only.is_tonemapping_dirty(&base_vp));
        tod_only.lut_file.clear();
        tod_only.lut_strength = 0.5;
        assert!(tod_only.is_tonemapping_dirty(&base_vp));
        tod_only.lut_strength = 1.0;
        tod_only.exposure = 0.2;
        assert!(tod_only.is_tonemapping_dirty(&base_vp));
    }

    #[test]
    fn session1_and_2_configs_roundtrip_and_clamp() {
        let mut cfg = ShaderConfig::default();
        cfg.clouds.density = 1.6;
        cfg.clouds.steps = 96;
        cfg.clouds.shape = 1.25;
        cfg.clouds.erosion = 0.85;
        cfg.clouds.wisp = 2.4;
        cfg.clouds.sun_colour = 0.55;
        cfg.clouds.night_pull = 0.9;
        cfg.clouds.forward = 1.4;
        cfg.clouds.backscatter = 0.7;
        cfg.clouds.sun_gain = 1.3;
        cfg.clouds.level_weight = 1.15;
        cfg.clouds.powder = 1.2;
        cfg.clouds.forced_type = 2;

        cfg.ssgi.strength_scale = 1.75;
        cfg.ssgi.radius_scale = 1.3;
        cfg.ssgi.debug_view = true;

        cfg.ao.radius = 64.0;
        cfg.ao.strength_scale = 1.5;
        cfg.ao.fade_start = 4000.0;
        cfg.ao.fade_end = 9000.0;
        cfg.ao.lamps = 0.4;
        cfg.ao.exponent = 1.8;
        cfg.ao.multibounce = false;
        cfg.ao.debug_view = true;

        cfg.aerial.strength_scale = 1.4;
        cfg.aerial.dome_mix_scale = 0.75;
        cfg.aerial.lobe_scale = 1.6;

        cfg.haze.density_scale = 1.8;
        cfg.haze.sun_mix = 0.65;

        cfg.heat_haze.amplitude_scale = 1.9;
        cfg.heat_haze.horizontal_share = 0.45;
        cfg.heat_haze.far_start = 5000.0;
        cfg.heat_haze.far_full = 22000.0;
        cfg.heat_haze.force_strength = true;

        cfg.ssr_pbr.enabled = true;
        cfg.ssr_pbr.strength = 1.45;
        cfg.ssr_pbr.max_roughness = 0.65;
        cfg.ssr_pbr.thickness = 2.2;
        cfg.ssr_pbr.edge_fade = 0.14;
        cfg.ssr_pbr.debug_view = true;

        cfg.wetness.enabled = true;
        cfg.wetness.force_wetness = true;
        cfg.wetness.wetness_amount = 0.85;
        cfg.wetness.puddle_coverage = 0.70;
        cfg.wetness.rain_ripples = 1.10;
        cfg.wetness.porosity_darkening = 0.60;
        cfg.wetness.puddle_roughness = 0.05;
        cfg.wetness.waterline_height = 64.0;
        cfg.wetness.debug_view = true;

        cfg.surface_debug.channel = 5;
        cfg.skin_sss.enabled = true;
        cfg.skin_sss.strength = 1.25;
        cfg.skin_sss.radius_mm = 11.0;
        cfg.skin_sss.albedo_detail = 0.80;
        cfg.skin_sss.depth_follow = 1.6;
        cfg.skin_sss.normal_follow = 0.70;
        cfg.skin_sss.spec_protect = 0.90;
        cfg.skin_sss.warmth = 1.15;
        cfg.skin_sss.debug_view = true;

        cfg.flashlight_deferred.enabled = true;
        cfg.flashlight_deferred.always_on_preview = true;
        cfg.flashlight_deferred.replace_forward_spot = false;
        cfg.flashlight_deferred.intensity = 3.5;
        cfg.flashlight_deferred.range = 3200.0;
        cfg.flashlight_deferred.outer_angle_deg = 34.0;
        cfg.flashlight_deferred.inner_ratio = 0.55;
        cfg.flashlight_deferred.falloff = 5.0;
        cfg.flashlight_deferred.hotspot_limit = 2.0;
        cfg.flashlight_deferred.cookie_strength = 0.80;
        cfg.flashlight_deferred.contact_shadows = 0.90;
        cfg.flashlight_deferred.volumetric_intensity = 0.60;
        cfg.flashlight_deferred.debug_view = true;

        cfg.heat_haze.mask_view = true;

        cfg.shafts.strength_scale = 1.5;
        cfg.shafts.length = 0.75;
        cfg.shafts.source_radius = 0.4;

        cfg.physical_ibl.intensity_scale = 1.35;
        cfg.night_sky.detail_scale = 2.1;
        cfg.light_shadows.max_lights = 12;
        cfg.light_shadows.draws_per_frame = 4;

        cfg.distant_lights.brightness_scale = 1.6;
        cfg.distant_lights.shimmer_scale = 0.5;
        cfg.distant_lights.halo_scale = 1.8;

        cfg.post_extra.bloom_knee_scale = 1.35;
        cfg.post_extra.bright_pass_scale = 0.85;
        cfg.taa.camera_locked = 16.0;
        cfg.water.caustic_strength = 1.4;
        cfg.water.sky_reflect_scale = 1.25;
        cfg.grass.density_scale = 1.5;
        cfg.grass.min_size = 45.0;
        cfg.grass.wind_scale = 1.6;
        cfg.grass.fade_start_scale = 1.3;
        cfg.grass.fade_range_scale = 0.8;

        let reparsed = ShaderConfig::from_toml(&cfg.to_toml()).expect("valid session 1+2 toml");
        assert_eq!(reparsed, cfg);

        // NaN & extreme out-of-range inputs sanitize cleanly and preserve start/end invariants.
        let mut dirty = ShaderConfig::default();
        dirty.clouds.density = f32::NAN;
        dirty.clouds.steps = 999;
        dirty.ao.fade_start = 6000.0;
        dirty.ao.fade_end = 2000.0;
        dirty.heat_haze.far_start = 20000.0;
        dirty.heat_haze.far_full = 5000.0;
        dirty.taa.camera_locked = -10.0;
        dirty.grass.density_scale = -5.0;
        dirty.grass.min_size = 5.0;
        dirty.grass.wind_scale = f32::INFINITY;
        dirty.clamp_all();
        assert_eq!(dirty.clouds.density, CloudConfig::default().density);
        assert_eq!(dirty.clouds.steps, CLOUD_STEPS_RANGE.1);
        assert!(dirty.ao.fade_end >= dirty.ao.fade_start + 500.0);
        assert!(dirty.heat_haze.far_full >= dirty.heat_haze.far_start + 1000.0);
        assert!(dirty.taa.camera_locked >= TAA_CAMERA_LOCKED_RANGE.0);
        assert_eq!(dirty.grass.density_scale, GRASS_DENSITY_SCALE_RANGE.0);
        assert_eq!(dirty.grass.min_size, GRASS_MIN_SIZE_RANGE.0);
        assert_eq!(dirty.grass.wind_scale, GrassConfigOverlay::default().wind_scale);
    }

    #[test]
    fn unwound_physical_pbr_controls_roundtrip_and_default_on_legacy_toml() {
        // Legacy TOML lacking the newly unwound Physical PBR keys must load with defaults preserving
        // current Physical PBR behavior (all toggles true, all multipliers 1.0).
        let legacy = "[grass]\ndensity_scale = 1.5\n[clouds]\ndensity = 0.9\n";
        let loaded = ShaderConfig::from_toml(legacy).expect("legacy toml loads");
        assert!(loaded.grass.cast_shadows);
        assert!(loaded.grass.scrub_translucency);
        assert!(loaded.grass.lod_enabled);
        assert_eq!(loaded.grass.lod_distance, crate::grass::DEFAULT_GRASS_LOD_DISTANCE);
        assert!(loaded.grass.distance_thinning);
        assert!(loaded.grass.hiz_cull);
        assert!(loaded.clouds.physical_archetypes);
        assert!(loaded.clouds.cloud_ibl);
        assert_eq!(loaded.clouds.cirrus_scale, 1.0);
        assert!(loaded.aerial.physical_lut);
        assert!(loaded.light_shadows.pcss_sun_shadows);
        assert_eq!(loaded.light_shadows.pcss_softness, 1.0);
        assert!(loaded.ao.bent_normals);
        assert!(loaded.air_local.enabled);
        assert_eq!(loaded.air_local.strength_scale, 1.0);
        assert!(loaded.post_extra.physical_halation);
        assert!(loaded.terrain.pom_self_shadow);
        assert_eq!(loaded.terrain.pom_shadow_strength, 1.0);

        // Flip every single unwound Physical PBR toggle OFF and adjust every new slider, then round-trip.
        let mut cfg = ShaderConfig::default();
        cfg.grass.cast_shadows = false;
        cfg.grass.scrub_translucency = false;
        cfg.grass.lod_enabled = false;
        cfg.grass.lod_distance = 1650.0;
        cfg.clouds.physical_archetypes = false;
        cfg.clouds.cloud_ibl = false;
        cfg.clouds.cirrus_scale = 0.35;
        cfg.aerial.physical_lut = false;
        cfg.light_shadows.pcss_sun_shadows = false;
        cfg.light_shadows.pcss_softness = 1.85;
        cfg.ao.bent_normals = false;
        cfg.air_local.enabled = false;
        cfg.air_local.strength_scale = 2.25;
        cfg.post_extra.physical_halation = false;
        cfg.terrain.pom_self_shadow = false;
        cfg.terrain.pom_shadow_strength = 1.45;
        cfg.physical_celestial.physical_sun = true;
        cfg.physical_celestial.physical_sun_arc = true;
        cfg.physical_celestial.sun_noon_elevation_deg = 48.0;
        cfg.physical_celestial.sun_azimuth_offset_deg = -22.5;
        cfg.physical_celestial.seasonal_declination = true;
        cfg.physical_celestial.physical_sun_strength = 1.65;
        cfg.physical_celestial.physical_sun_ambient_balance = 0.52;
        cfg.physical_celestial.weather_coupling = false;
        cfg.physical_celestial.physical_twilight = false;
        cfg.physical_celestial.physical_moon = true;
        cfg.physical_celestial.physical_moon_strength = 1.40;
        cfg.physical_celestial.physical_moon_ambient_balance = 0.65;
        cfg.physical_celestial.physical_moon_sky_glow = 1.15;
        cfg.physical_celestial.moon_brightness = 1.85;
        cfg.physical_celestial.star_strength = 2.10;
        cfg.physical_celestial.star_twinkle_scale = 1.75;
        cfg.physical_celestial.star_moon_occlusion = false;

        let reparsed = ShaderConfig::from_toml(&cfg.to_toml()).expect("unwound pbr toml roundtrips");
        assert_eq!(reparsed, cfg);

        // Verify clamping on new sliders.
        let mut bad = ShaderConfig::default();
        bad.clouds.cirrus_scale = 99.0;
        bad.light_shadows.pcss_softness = -2.0;
        bad.air_local.strength_scale = f32::NAN;
        bad.terrain.pom_shadow_strength = 10.0;
        bad.ssr_pbr.strength = 10.0;
        bad.ssr_pbr.max_roughness = 0.01;
        bad.wetness.wetness_amount = 5.0;
        bad.wetness.puddle_roughness = 0.0;
        bad.skin_sss.radius_mm = 99.0;
        bad.skin_sss.strength = -1.0;
        bad.flashlight_deferred.range = 50.0;
        bad.flashlight_deferred.intensity = 99.0;
        bad.surface_debug.channel = 99;
        bad.physical_celestial.sun_noon_elevation_deg = 120.0;
        bad.physical_celestial.sun_azimuth_offset_deg = -400.0;
        bad.physical_celestial.physical_sun_strength = f32::NAN;
        bad.physical_celestial.physical_moon_ambient_balance = 0.05;
        bad.physical_celestial.moon_brightness = 12.0;
        bad.physical_celestial.star_strength = -3.0;
        bad.clamp_all();
        assert_eq!(bad.clouds.cirrus_scale, CLOUD_CIRRUS_SCALE_RANGE.1);
        assert_eq!(bad.light_shadows.pcss_softness, PCSS_SOFTNESS_RANGE.0);
        assert_eq!(bad.air_local.strength_scale, 1.0);
        assert_eq!(bad.terrain.pom_shadow_strength, POM_SHADOW_STRENGTH_RANGE.1);
        assert_eq!(bad.ssr_pbr.strength, SSR_PBR_STRENGTH_RANGE.1);
        assert_eq!(bad.ssr_pbr.max_roughness, SSR_PBR_MAX_ROUGHNESS_RANGE.0);
        assert_eq!(bad.wetness.wetness_amount, WETNESS_AMOUNT_RANGE.1);
        assert_eq!(bad.wetness.puddle_roughness, WETNESS_PUDDLE_ROUGHNESS_RANGE.0);
        assert_eq!(bad.skin_sss.radius_mm, SKIN_SSS_RADIUS_MM_RANGE.1);
        assert_eq!(bad.skin_sss.strength, SKIN_SSS_STRENGTH_RANGE.0);
        assert_eq!(bad.flashlight_deferred.range, FL_RANGE_RANGE.0);
        assert_eq!(bad.flashlight_deferred.intensity, FL_INTENSITY_RANGE.1);
        assert_eq!(bad.surface_debug.channel, 8);
        assert_eq!(bad.physical_celestial.sun_noon_elevation_deg, SUN_NOON_ELEVATION_RANGE.1);
        assert_eq!(bad.physical_celestial.sun_azimuth_offset_deg, SUN_AZIMUTH_OFFSET_RANGE.0);
        assert_eq!(bad.physical_celestial.physical_sun_strength, 1.0);
        assert_eq!(bad.physical_celestial.physical_moon_ambient_balance, PHYS_MOON_AMBIENT_RANGE.0);
        assert_eq!(bad.physical_celestial.moon_brightness, MOON_BRIGHTNESS_RANGE.1);
        assert_eq!(bad.physical_celestial.star_strength, STAR_STRENGTH_RANGE.0);
    }

    #[test]
    fn default_config_roundtrips_exactly_and_emits_streamlined_sections() {
        let def = ShaderConfig::default();
        let toml_text = def.to_toml();

        // Streamlined sections present.
        for expected in [
            "[style]",
            "[visual_preset]",
            "[sky]",
            "[physical_celestial]",
            "[clouds]",
            "[fog]",
            "[aerial]",
            "[haze]",
            "[heat_haze]",
            "[volumetric_light]",
            "[bend_shadows]",
            "[light_shadows]",
            "[ao]",
            "[ssgi]",
            "[ssr_pbr]",
            "[wetness]",
            "[water]",
            "[grass]",
            "[terrain]",
            "[skin_sss]",
            "[flashlight]",
            "[distant_lights]",
            "[post]",
            "[depth_of_field]",
            "[debug]",
        ] {
            assert!(toml_text.contains(expected), "missing streamlined section {expected}");
        }

        // Legacy/dead sections omitted.
        for forbidden in [
            "[tonemapping]",
            "[bend_sss]",
            "[physical_ibl]",
            "[night_sky]",
            "[air_local]",
            "[shafts]",
            "[post_extra]",
            "[taa]",
            "[flashlight_deferred]",
            "[surface_debug]",
        ] {
            assert!(!toml_text.contains(forbidden), "unexpected legacy section {forbidden}");
        }

        let reparsed = ShaderConfig::from_toml(&toml_text).expect("default roundtrip");
        assert_eq!(reparsed, def);
    }

    #[test]
    fn full_legacy_shader_settings_migrates_losslessly_and_resaves_cleanly() {
        let legacy_toml = r#"
[style]
skin = "Amber Terminal"
text_scale = 1.25
sidebar_width = 300.0

[tonemapping]
enabled = true
exposure = 0.45
contrast = 1.12
highlights = 0.30
saturation = 1.18
gamma = 0.94

[bend_sss]
sample_multiplier = 3
surface_thickness = 0.0300
bilinear_threshold = 0.2500
shadow_contrast = 2.2500
debug_view = true

[sky]
brightness = 1.1500

[physical_ibl]
intensity_scale = 1.4500

[night_sky]
detail_scale = 1.8500

[air_local]
enabled = false
strength_scale = 1.7500

[shafts]
strength_scale = 1.3500
length = 0.8500
source_radius = 0.4500

[post_extra]
bloom_knee_scale = 1.4000
bright_pass_scale = 0.7500
physical_halation = false

[taa]
camera_locked = 24.50

[flashlight_deferred]
enabled = true
always_on_preview = true
replace_forward_spot = false
intensity = 4.2500
range = 2800.0
outer_angle_deg = 38.50
inner_ratio = 0.6200
falloff = 3.5000
hotspot_limit = 2.4000
cookie_strength = 0.8500
contact_shadows = 0.7500
volumetric_intensity = 0.9500
debug_view = true

[surface_debug]
channel = 6
"#;

        let mut migrated = ShaderConfig::from_toml(legacy_toml).expect("legacy settings parse");
        assert_eq!(migrated.style.skin, "Amber Terminal");
        assert!((migrated.style.text_scale - 1.25).abs() < 1e-4);
        assert!((migrated.style.sidebar_width - 300.0).abs() < 1e-3);

        assert!(migrated.visual_preset.enabled);
        assert!(!migrated.tonemapping.enabled);
        assert!((migrated.visual_preset.exposure - 0.45).abs() < 1e-4);
        assert!((migrated.visual_preset.contrast - 1.12).abs() < 1e-4);
        assert!((migrated.visual_preset.highlights - 0.30).abs() < 1e-4);
        assert!((migrated.visual_preset.post_saturation - 1.18).abs() < 1e-4);
        assert!((migrated.visual_preset.shadows.gamma - 0.94).abs() < 1e-4);
        assert!((migrated.visual_preset.midtones.gamma - 0.94).abs() < 1e-4);
        assert!((migrated.visual_preset.highlights_section.gamma - 0.94).abs() < 1e-4);

        assert_eq!(migrated.bend_sss.sample_multiplier, 3);
        assert!((migrated.bend_sss.surface_thickness - 0.03).abs() < 1e-4);
        assert!((migrated.bend_sss.bilinear_threshold - 0.25).abs() < 1e-4);
        assert!((migrated.bend_sss.shadow_contrast - 2.25).abs() < 1e-4);
        assert!(migrated.bend_sss.debug_view);

        assert!((migrated.sky.brightness - 1.15).abs() < 1e-4);
        assert!((migrated.physical_ibl.intensity_scale - 1.45).abs() < 1e-4);
        assert!((migrated.night_sky.detail_scale - 1.85).abs() < 1e-4);

        assert!(!migrated.air_local.enabled);
        assert!((migrated.air_local.strength_scale - 1.75).abs() < 1e-4);
        assert!((migrated.shafts.strength_scale - 1.35).abs() < 1e-4);
        assert!((migrated.shafts.length - 0.85).abs() < 1e-4);
        assert!((migrated.shafts.source_radius - 0.45).abs() < 1e-4);

        assert!((migrated.post_extra.bloom_knee_scale - 1.40).abs() < 1e-4);
        assert!((migrated.post_extra.bright_pass_scale - 0.75).abs() < 1e-4);
        assert!(!migrated.post_extra.physical_halation);
        assert!((migrated.taa.camera_locked - 24.50).abs() < 1e-4);

        assert!(migrated.flashlight_deferred.enabled);
        assert!(migrated.flashlight_deferred.always_on_preview);
        assert!(!migrated.flashlight_deferred.replace_forward_spot);
        assert!((migrated.flashlight_deferred.intensity - 4.25).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.range - 2800.0).abs() < 1e-2);
        assert!((migrated.flashlight_deferred.outer_angle_deg - 38.50).abs() < 1e-3);
        assert!((migrated.flashlight_deferred.inner_ratio - 0.62).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.falloff - 3.5).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.hotspot_limit - 2.4).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.cookie_strength - 0.85).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.contact_shadows - 0.75).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.volumetric_intensity - 0.95).abs() < 1e-4);
        assert!(migrated.flashlight_deferred.debug_view);

        assert_eq!(migrated.surface_debug.channel, 6);

        // Re-saving omits [tonemapping] and all legacy section names, and preserves all values.
        let resaved = migrated.to_toml();
        for legacy_hdr in [
            "[tonemapping]",
            "[bend_sss]",
            "[physical_ibl]",
            "[night_sky]",
            "[air_local]",
            "[shafts]",
            "[post_extra]",
            "[taa]",
            "[flashlight_deferred]",
            "[surface_debug]",
        ] {
            assert!(!resaved.contains(legacy_hdr), "resaved TOML must omit {legacy_hdr}");
        }
        let reloaded = ShaderConfig::from_toml(&resaved).expect("resaved reloads");
        assert_eq!(reloaded, migrated);

        // Disabling visual_preset and re-saving stays disabled (does not re-trigger legacy [tonemapping]).
        migrated.visual_preset.enabled = false;
        let disabled_resaved = migrated.to_toml();
        let disabled_reloaded = ShaderConfig::from_toml(&disabled_resaved).expect("disabled resaved reloads");
        assert!(!disabled_reloaded.visual_preset.enabled);
        assert!(!disabled_reloaded.tonemapping.enabled);
    }

    #[test]
    fn partial_new_table_falls_back_to_legacy_per_field_and_new_wins() {
        let mixed_toml = r#"
[sky]
brightness = 1.1
ibl_scale = 0.8

[physical_ibl]
intensity_scale = 1.7

[night_sky]
detail_scale = 2.2

[volumetric_light]
air_local_enabled = false
shafts_length = 0.9

[air_local]
enabled = true
strength_scale = 1.8

[shafts]
strength_scale = 1.4
length = 0.3
source_radius = 0.55

[post]
bloom_knee_scale = 1.25

[post_extra]
bloom_knee_scale = 0.5
bright_pass_scale = 1.65
physical_halation = false

[taa]
camera_locked = 32.0

[bend_shadows]
shadow_contrast = 1.5

[bend_sss]
sample_multiplier = 4
surface_thickness = 0.04
bilinear_threshold = 0.5
shadow_contrast = 0.8
debug_view = true

[flashlight]
intensity = 5.0

[flashlight_deferred]
intensity = 1.0
range = 1500.0
debug_view = true

[debug]
surface_channel = 3

[surface_debug]
channel = 7
"#;

        let cfg = ShaderConfig::from_toml(mixed_toml).expect("mixed new+legacy toml");
        // [sky] new keys win; omitted night_detail_scale falls back to [night_sky].detail_scale.
        assert!((cfg.sky.brightness - 1.1).abs() < 1e-4);
        assert!((cfg.physical_ibl.intensity_scale - 0.8).abs() < 1e-4);
        assert!((cfg.night_sky.detail_scale - 2.2).abs() < 1e-4);

        // [volumetric_light] new keys win; omitted fields fall back to [air_local] & [shafts].
        assert!(!cfg.air_local.enabled);
        assert!((cfg.air_local.strength_scale - 1.8).abs() < 1e-4);
        assert!((cfg.shafts.strength_scale - 1.4).abs() < 1e-4);
        assert!((cfg.shafts.length - 0.9).abs() < 1e-4);
        assert!((cfg.shafts.source_radius - 0.55).abs() < 1e-4);

        // [post] new key wins; omitted fields fall back to [post_extra] & [taa].
        assert!((cfg.post_extra.bloom_knee_scale - 1.25).abs() < 1e-4);
        assert!((cfg.post_extra.bright_pass_scale - 1.65).abs() < 1e-4);
        assert!(!cfg.post_extra.physical_halation);
        assert!((cfg.taa.camera_locked - 32.0).abs() < 1e-4);

        // [bend_shadows] new key wins; omitted fields fall back to [bend_sss].
        assert_eq!(cfg.bend_sss.sample_multiplier, 4);
        assert!((cfg.bend_sss.surface_thickness - 0.04).abs() < 1e-4);
        assert!((cfg.bend_sss.bilinear_threshold - 0.5).abs() < 1e-4);
        assert!((cfg.bend_sss.shadow_contrast - 1.5).abs() < 1e-4);
        assert!(cfg.bend_sss.debug_view);

        // [flashlight] new key wins; omitted fields fall back to [flashlight_deferred].
        assert!((cfg.flashlight_deferred.intensity - 5.0).abs() < 1e-4);
        assert!((cfg.flashlight_deferred.range - 1500.0).abs() < 1e-2);
        assert!(cfg.flashlight_deferred.debug_view);

        // [debug] new key wins over [surface_debug].
        assert_eq!(cfg.surface_debug.channel, 3);
    }

    #[test]
    fn unknown_keys_nan_inf_clamping_and_paired_invariants() {
        let dirty_toml = r#"
future_top_level_key = 123

[unknown_future_section]
foo = "bar"

[sky]
brightness = nan
ibl_scale = inf
night_detail_scale = -inf
unknown_sky_key = true

[ao]
fade_start = 18000.0
fade_end = 1000.0

[heat_haze]
far_start = 19500.0
far_full = 4000.0

[depth_of_field]
bokeh_blades = 3
distant_blur_start = 75000.0
distant_blur_end = 10000.0

[visual_preset]
lut_file = "../outside.cube"
lut_strength = 5.0
"#;
        let cfg = ShaderConfig::from_toml(dirty_toml).expect("unknown keys & nan/inf must load");
        assert_eq!(cfg.sky.brightness, SkyConfig::default().brightness);
        assert_eq!(cfg.physical_ibl.intensity_scale, PhysicalIblConfig::default().intensity_scale);
        assert_eq!(cfg.night_sky.detail_scale, NightSkyConfig::default().detail_scale);
        assert!(cfg.ao.fade_end >= cfg.ao.fade_start + 500.0);
        assert!(cfg.heat_haze.far_full >= cfg.heat_haze.far_start + 1000.0);
        assert_eq!(cfg.depth_of_field.bokeh_blades, 0);
        assert!(cfg.depth_of_field.distant_blur_end >= cfg.depth_of_field.distant_blur_start + 1000.0);
        assert!(cfg.visual_preset.lut_file.is_empty());
        assert_eq!(cfg.visual_preset.lut_strength, 1.0);

        let mut blades_hi = ShaderConfig::default();
        blades_hi.depth_of_field.bokeh_blades = 15;
        blades_hi.clamp_all();
        assert_eq!(blades_hi.depth_of_field.bokeh_blades, 9);
    }

    #[test]
    fn real_world_shader_settings_schema_migrates_losslessly_and_roundtrips() {
        let live_schema_toml = r#"
[style]
skin = "Amber Terminal"
text_scale = 1.00
sidebar_width = 260.0

[tonemapping]
enabled = false
exposure = 0.0000
contrast = 1.0000
highlights = 0.0000
saturation = 1.0000
gamma = 1.0000

[visual_preset]
enabled = true
curve = "agx"
exposure = 0.0000
contrast = 1.0000
highlights = 0.0000
temperature = 0.0000
tint = 0.0000
post_saturation = 1.0000
bloom_intensity = 0.9777
bloom_threshold = 0.0000
bloom_halation = 0.0000
sharpening = 1.0000
warmth = 0.0000
vignette = 0.0000
film_grain = 0.0000
adapt_ev_bias = 0.0000
adapt_speed = 1.0000
fog_density = 1.0000
haze_density = 1.0000
sky_saturation = 1.0000
shafts_strength = 0.9944
lut_file = ""
lut_strength = 1.0000

[visual_preset.shadows]
saturation = 1.0084
gamma = 1.0000
gain = 1.0000
lift = 0.0000

[visual_preset.midtones]
saturation = 1.0000
gamma = 1.0000
gain = 1.0000
lift = 0.0000

[visual_preset.highlights_section]
saturation = 1.0000
gamma = 1.0000
gain = 1.0000
lift = 0.0000

[visual_preset.lighting.day]
sun = 1.7632
sky = 1.4708
ambient = 0.4930
ao = 1.0028

[visual_preset.lighting.sunset]
sun = 2.1894
sky = 0.9276
ambient = 1.2117
ao = 1.0000

[visual_preset.lighting.night]
sun = 1.0000
sky = 1.0000
ambient = 1.0000
ao = 1.0000

[visual_preset.lighting.interior]
sun = 0.9359
sky = 1.0195
ambient = 1.2702
ao = 1.0000

[bend_sss]
sample_multiplier = 2
surface_thickness = 0.0061
bilinear_threshold = 0.2084
shadow_contrast = 4.0000
debug_view = false

[fog]
density_scale = 0.9861
power_scale = 2.0362

[sky]
brightness = 1.3404

[depth_of_field]
enabled = true
quality = 1
aperture = 6.9293
focal_length = 64.69
sensor_size = 24.88
crop_factor = 1.2592
lens_breathing = 0.1728
max_blur = 12.01
near_blur = 0.0000
far_blur = 1.1309
manual_focus = 0.00
focus_speed = 0.3500
focus_deadband = 0.0200
bokeh_blades = 6
blade_curvature = 0.1859
aperture_rotation = 0.94
anamorphic_squeeze = 1.0000
cat_eye = 0.3953
pupil_clipping = 0.4791
optical_vignetting = 0.1545
bokeh_distortion = 0.0288
spherical_aberration = 0.2000
chromatic_aberration = 0.4241
onion_ring = 0.2801
bokeh_highlight = 1.0942
scatter_enabled = true
scatter_threshold = 0.7958
scatter_intensity = 1.2958
scatter_max_sprites = 7602
diffraction = 0.2592
temporal_stability = 0.8200
weapon_blur = 0.8717
ads_aperture_scale = 0.7992
ads_weapon_blur = 0.5500
ads_clear_radius = 0.1400
pipboy_blur = 1.0000
pipboy_focus = 0.5500
dialogue_aperture = 2.0000
distant_blur = false
distant_blur_start = 24664.9
distant_blur_end = 129371.7
distant_blur_strength = 1.2013
debug_view = 0

[clouds]
density = 0.2451
steps = 26
shape = 1.1588
erosion = 0.6908
wisp = 0.4234
sun_colour = 0.6017
night_pull = 0.3955
forward = 1.0251
backscatter = 1.6379
sun_gain = 1.7827
level_weight = 1.7716
powder = 0.7354
forced_type = 0
debug_view = 0
physical_archetypes = true
cloud_ibl = true
cirrus_scale = 0.8969

[ssgi]
strength_scale = 1.4123
radius_scale = 1.1274
debug_view = false

[ao]
radius = 186.23
strength_scale = 2.5000
fade_start = 16903.9
fade_end = 27334.3
lamps = 0.6462
exponent = 1.5131
multibounce = false
debug_view = false
bent_normals = true

[aerial]
strength_scale = 1.4540
dome_mix_scale = 1.4123
lobe_scale = 1.2368
physical_lut = true

[haze]
density_scale = 1.2201
sun_mix = 0.4150

[heat_haze]
amplitude_scale = 1.2591
horizontal_share = 0.2730
far_start = 7721.4
far_full = 23186.6
force_strength = true
mask_view = false

[shafts]
strength_scale = 1.0000
length = 0.8500
source_radius = 0.3000

[physical_ibl]
intensity_scale = 1.3370

[night_sky]
detail_scale = 1.0000

[light_shadows]
max_lights = 64
draws_per_frame = 0
pcss_sun_shadows = true
pcss_softness = 0.9958

[distant_lights]
brightness_scale = 1.0000
shimmer_scale = 1.0000
halo_scale = 1.0000

[post_extra]
bloom_knee_scale = 1.0000
bright_pass_scale = 1.0000
physical_halation = true

[taa]
camera_locked = 48.00

[water]
caustic_strength = 1.0000
sky_reflect_scale = 1.0000

[grass]
density_scale = 1.0000
min_size = 60.00
wind_scale = 2.0083
fade_start_scale = 2.5000
fade_range_scale = 2.0625
cast_shadows = false
scrub_translucency = true
lod_enabled = true
lod_distance = 1001.0
distance_thinning = true
thin_start = 1270.0
thin_strength = 0.4581
hiz_cull = true

[air_local]
enabled = true
strength_scale = 1.0000

[terrain]
pom_self_shadow = true
pom_shadow_strength = 1.0000

[ssr_pbr]
enabled = true
strength = 0.9582
max_roughness = 0.8344
thickness = 1.5000
edge_fade = 0.1000
debug_view = false

[wetness]
enabled = false
force_wetness = false
wetness_amount = 0.7500
puddle_coverage = 0.5500
rain_ripples = 0.8500
porosity_darkening = 0.5500
puddle_roughness = 0.0600
waterline_height = 48.0
debug_view = false

[surface_debug]
channel = 0

[skin_sss]
enabled = true
strength = 0.8440
radius_mm = 8.50
albedo_detail = 0.8500
depth_follow = 1.2000
normal_follow = 0.5500
spec_protect = 0.8500
warmth = 1.0000
debug_view = false

[flashlight_deferred]
enabled = false
always_on_preview = false
replace_forward_spot = true
intensity = 2.2000
range = 2400.0
outer_angle_deg = 28.00
inner_ratio = 0.4800
falloff = 4.0000
hotspot_limit = 1.6000
cookie_strength = 0.7000
contact_shadows = 0.8500
volumetric_intensity = 0.3500
debug_view = false

[physical_celestial]
physical_sun = true
physical_sun_arc = true
sun_noon_elevation_deg = 48.96
sun_azimuth_offset_deg = 0.00
seasonal_declination = true
physical_sun_strength = 1.8802
physical_sun_ambient_balance = 0.5884
weather_coupling = true
physical_twilight = true
physical_moon = true
physical_moon_strength = 1.0000
physical_moon_ambient_balance = 0.7500
physical_moon_sky_glow = 0.6500
moon_brightness = 1.0000
star_strength = 1.0000
star_twinkle_scale = 1.0000
star_moon_occlusion = true
"#;

        let migrated = ShaderConfig::from_toml(live_schema_toml).expect("live schema parses");
        assert_eq!(migrated.style.skin, "Amber Terminal");
        assert!(migrated.visual_preset.enabled);
        assert_eq!(migrated.visual_preset.curve, "agx");
        assert!((migrated.visual_preset.bloom_intensity - 0.9777).abs() < 1e-4);
        assert!((migrated.visual_preset.lighting.day.sun - 1.7632).abs() < 1e-4);
        assert_eq!(migrated.bend_sss.sample_multiplier, 2);
        assert!((migrated.bend_sss.surface_thickness - 0.0061).abs() < 1e-4);
        assert!((migrated.sky.brightness - 1.3404).abs() < 1e-4);
        assert!((migrated.physical_ibl.intensity_scale - 1.3370).abs() < 1e-4);
        assert!((migrated.shafts.length - 0.85).abs() < 1e-4);
        assert!((migrated.taa.camera_locked - 48.0).abs() < 1e-4);
        assert!((migrated.depth_of_field.aperture - 6.9293).abs() < 1e-4);
        assert_eq!(migrated.depth_of_field.bokeh_blades, 6);
        assert_eq!(migrated.depth_of_field.scatter_max_sprites, 7602);
        assert!((migrated.physical_celestial.sun_noon_elevation_deg - 48.96).abs() < 1e-2);
        assert!((migrated.physical_celestial.physical_sun_strength - 1.8802).abs() < 1e-4);
        assert!(!migrated.grass.cast_shadows);
        assert!((migrated.ssr_pbr.strength - 0.9582).abs() < 1e-4);
        assert!((migrated.skin_sss.strength - 0.8440).abs() < 1e-4);
        assert!((migrated.flashlight_deferred.intensity - 2.2).abs() < 1e-4);

        let resaved = migrated.to_toml();
        for omitted in [
            "[tonemapping]",
            "[bend_sss]",
            "[physical_ibl]",
            "[night_sky]",
            "[air_local]",
            "[shafts]",
            "[post_extra]",
            "[taa]",
            "[flashlight_deferred]",
            "[surface_debug]",
        ] {
            assert!(!resaved.contains(omitted), "re-saved TOML must omit {omitted}");
        }
        let reloaded = ShaderConfig::from_toml(&resaved).expect("resaved parses");
        assert_eq!(reloaded, migrated);
        assert_eq!(reloaded.to_toml(), resaved);
    }

    #[test]
    fn adversarial_inputs_nan_inf_traversal_bokeh_inverted_bounds_and_explicit_default_override() {
        let adversarial = r#"
[style]
skin = "  \"Bad\\Skin\nName  "
text_scale = nan
sidebar_width = inf

[tonemapping]
exposure = -inf
contrast = nan
highlights = inf
saturation = -inf
gamma = nan

[visual_preset]
exposure = nan
contrast = inf
highlights = -inf
temperature = nan
tint = inf
post_saturation = -inf
bloom_intensity = nan
bloom_threshold = inf
bloom_halation = -inf
sharpening = nan
warmth = inf
vignette = -inf
film_grain = nan
adapt_ev_bias = inf
adapt_speed = -inf
fog_density = nan
haze_density = inf
sky_saturation = -inf
shafts_strength = nan
lut_file = "../../secret.cube"
lut_strength = nan

[visual_preset.shadows]
saturation = nan
gamma = inf
gain = -inf
lift = nan

[visual_preset.lighting.day]
sun = nan
sky = inf
ambient = -inf
ao = nan

[sky]
brightness = nan
ibl_scale = inf
night_detail_scale = -inf

[physical_celestial]
sun_noon_elevation_deg = nan
sun_azimuth_offset_deg = inf
physical_sun_strength = -inf
physical_sun_ambient_balance = nan
physical_moon_strength = inf
physical_moon_ambient_balance = -inf
physical_moon_sky_glow = nan
moon_brightness = inf
star_strength = -inf
star_twinkle_scale = nan

[clouds]
density = nan
shape = inf
erosion = -inf
wisp = nan
sun_colour = inf
night_pull = -inf
forward = nan
backscatter = inf
sun_gain = -inf
level_weight = nan
powder = inf
cirrus_scale = -inf

[fog]
density_scale = nan
power_scale = inf

[aerial]
strength_scale = nan
dome_mix_scale = inf
lobe_scale = -inf

[haze]
density_scale = nan
sun_mix = inf

[heat_haze]
amplitude_scale = nan
horizontal_share = -inf
far_start = 19800.0
far_full = 4000.0

[volumetric_light]
air_local_strength = nan
shafts_strength_scale = inf
shafts_length = -inf
shafts_source_radius = nan

[bend_shadows]
surface_thickness = nan
bilinear_threshold = inf
shadow_contrast = -inf

[light_shadows]
pcss_softness = nan

[ao]
radius = nan
strength_scale = inf
fade_start = 19500.0
fade_end = 1000.0
lamps = -inf
exponent = nan

[ssgi]
strength_scale = nan
radius_scale = inf

[ssr_pbr]
strength = nan
max_roughness = inf
thickness = -inf
edge_fade = nan

[wetness]
wetness_amount = nan
puddle_coverage = inf
rain_ripples = -inf
porosity_darkening = nan
puddle_roughness = inf
waterline_height = -inf

[water]
caustic_strength = nan
sky_reflect_scale = inf

[grass]
density_scale = nan
min_size = inf
wind_scale = -inf
fade_start_scale = nan
fade_range_scale = inf
lod_distance = -inf
thin_start = nan
thin_strength = inf

[terrain]
pom_shadow_strength = nan

[skin_sss]
strength = nan
radius_mm = inf
albedo_detail = -inf
depth_follow = nan
normal_follow = inf
spec_protect = -inf
warmth = nan

[flashlight]
intensity = nan
range = inf
outer_angle_deg = -inf
inner_ratio = nan
falloff = inf
hotspot_limit = -inf
cookie_strength = nan
contact_shadows = inf
volumetric_intensity = -inf

[distant_lights]
brightness_scale = nan
shimmer_scale = inf
halo_scale = -inf

[post]
bloom_knee_scale = nan
bright_pass_scale = inf
taa_camera_locked = -inf

[depth_of_field]
aperture = nan
focal_length = inf
sensor_size = -inf
crop_factor = nan
lens_breathing = inf
max_blur = -inf
near_blur = nan
far_blur = inf
manual_focus = -inf
focus_speed = nan
focus_deadband = inf
bokeh_blades = 4
blade_curvature = nan
aperture_rotation = inf
anamorphic_squeeze = -inf
cat_eye = nan
pupil_clipping = inf
optical_vignetting = -inf
bokeh_distortion = nan
spherical_aberration = inf
chromatic_aberration = -inf
onion_ring = nan
bokeh_highlight = inf
scatter_threshold = -inf
scatter_intensity = nan
diffraction = inf
temporal_stability = -inf
weapon_blur = nan
ads_aperture_scale = inf
ads_weapon_blur = -inf
ads_clear_radius = nan
pipboy_blur = inf
pipboy_focus = -inf
dialogue_aperture = nan
distant_blur_start = 79000.0
distant_blur_end = 10000.0
distant_blur_strength = inf
"#;

        let cfg = ShaderConfig::from_toml(adversarial).expect("adversarial TOML must sanitize cleanly");
        let serialized = cfg.to_toml();
        assert!(!serialized.to_ascii_lowercase().contains("nan"));
        assert!(!serialized.to_ascii_lowercase().contains("inf"));
        assert!(cfg.visual_preset.lut_file.is_empty());
        assert!(cfg.ao.fade_end >= cfg.ao.fade_start + 500.0);
        assert!(cfg.heat_haze.far_full >= cfg.heat_haze.far_start + 1000.0);
        assert!(cfg.depth_of_field.distant_blur_end >= cfg.depth_of_field.distant_blur_start + 1000.0);
        assert_eq!(cfg.depth_of_field.bokeh_blades, 0);

        for (raw_blades, expected) in [(0, 0), (1, 0), (4, 0), (5, 5), (9, 9), (99, 9)] {
            let mut bcfg = ShaderConfig::default();
            bcfg.depth_of_field.bokeh_blades = raw_blades;
            bcfg.clamp_all();
            assert_eq!(bcfg.depth_of_field.bokeh_blades, expected);
        }

        for bad_lut in ["../../secret.cube", "..\\..\\secret.cube", "/etc/passwd.cube"] {
            let mut lcfg = ShaderConfig::default();
            lcfg.visual_preset.lut_file = bad_lut.into();
            lcfg.clamp_all();
            assert!(lcfg.visual_preset.lut_file.is_empty(), "must reject {bad_lut}");
        }

        // Explicit default in new section wins over non-default in legacy section, while omitted keys fall back.
        let explicit_default_vs_legacy = r#"
[sky]
ibl_scale = 1.0

[physical_ibl]
intensity_scale = 2.5

[night_sky]
detail_scale = 2.1

[volumetric_light]
air_local_enabled = true

[air_local]
enabled = false
strength_scale = 2.2

[post]
physical_halation = true

[post_extra]
physical_halation = false
bright_pass_scale = 1.9

[bend_shadows]
debug_view = false

[bend_sss]
debug_view = true
shadow_contrast = 1.75

[debug]
surface_channel = 0

[surface_debug]
channel = 5
"#;
        let mixed = ShaderConfig::from_toml(explicit_default_vs_legacy).expect("mixed explicit default");
        assert!((mixed.physical_ibl.intensity_scale - 1.0).abs() < 1e-4);
        assert!((mixed.night_sky.detail_scale - 2.1).abs() < 1e-4);
        assert!(mixed.air_local.enabled);
        assert!((mixed.air_local.strength_scale - 2.2).abs() < 1e-4);
        assert!(mixed.post_extra.physical_halation);
        assert!((mixed.post_extra.bright_pass_scale - 1.9).abs() < 1e-4);
        assert!(!mixed.bend_sss.debug_view);
        assert!((mixed.bend_sss.shadow_contrast - 1.75).abs() < 1e-4);
        assert_eq!(mixed.surface_debug.channel, 0);
    }

    #[test]
    fn fidelity_stage_is_reversible() {
        let mut c = ShaderConfig::default();
        assert_eq!(c.visual_preset.fidelity_stage, 0);
        c.visual_preset.enabled = true;
        let old = c.visual_preset.clone();
        c.visual_preset.fidelity_stage = 3;
        assert!(c.visual_preset.is_tonemapping_dirty(&old));
        assert_eq!(c.live_skylight(true).fidelity_stage, 0);
        assert_eq!(c.live_ao(true).multibounce, c.ao.multibounce);
        c.visual_preset.daylight_tint = 0.45;
        c.visual_preset.lighting.day.sun = 1.53;
        c.visual_preset.lighting.sunset.sun = 1.95;
        let back = ShaderConfig::from_toml(&c.to_toml()).unwrap();
        assert_eq!(back.visual_preset, c.visual_preset);
        let before = c.live_tone(0);
        let after = c.live_tone(1);
        assert!((0.51..0.53).contains(&after.lighting.day.sun));
        assert!((1.32..1.34).contains(&after.lighting.sunset.sun));
        assert_eq!(after.lighting.night, before.lighting.night);
        assert_eq!(after.lighting.interior, before.lighting.interior);
        assert_eq!(c.live_tone(0).lighting.day.sun, 1.53);
        c.visual_preset.enabled = false;
        assert_eq!(c.physical_stage(), 0);
    }

    #[test]
    fn materials_config_round_trip_and_clamping() {
        let mut cfg = ShaderConfig::default();
        cfg.materials.normal_relief_strength = 1.42;
        cfg.materials.cavity_strength = 1.25;
        cfg.materials.world_pbr_enabled = false;
        cfg.materials.world_pbr_strength = 0.85;
        cfg.materials.foliage_specular_strength = 1.3;
        let toml = cfg.to_toml();
        let back = ShaderConfig::from_toml(&toml).expect("materials round-trip");
        assert!((back.materials.normal_relief_strength - 1.42).abs() < 1e-3);
        assert!((back.materials.cavity_strength - 1.25).abs() < 1e-3);
        assert!(!back.materials.world_pbr_enabled);
        assert!((back.materials.world_pbr_strength - 0.85).abs() < 1e-3);
        assert!((back.materials.foliage_specular_strength - 1.3).abs() < 1e-3);

        // Adversarial NaN / Inf / out-of-range clamping
        let bad = r#"
[materials]
normal_relief_strength = 9.0
cavity_strength = -5.0
world_pbr_strength = nan
foliage_specular_strength = inf
"#;
        let clamped = ShaderConfig::from_toml(bad).expect("clamped materials");
        assert_eq!(clamped.materials.normal_relief_strength, NORMAL_RELIEF_STRENGTH_RANGE.1);
        assert_eq!(clamped.materials.cavity_strength, CAVITY_STRENGTH_RANGE.0);
        assert_eq!(clamped.materials.world_pbr_strength, DEFAULT_WORLD_PBR_STRENGTH);
        assert_eq!(clamped.materials.foliage_specular_strength, DEFAULT_FOLIAGE_SPECULAR_STRENGTH);
        let tuning = clamped.skylighting.to_tuning(clamped.materials);
        assert_eq!(tuning.normal_relief_strength, NORMAL_RELIEF_STRENGTH_RANGE.1);
        assert_eq!(tuning.cavity_strength, CAVITY_STRENGTH_RANGE.0);
    }
}
