//! Native `bevy_ui` 1-to-1 recreation of Vegas Shaders' ImGui overlay
//! (`MenuSkin.cpp`, `MenuWidgets.cpp`, `ImGuiManager.cpp`, `ImGuiSidebarAndTools.inl`).

use super::config::{
    self, LightingSlotConfig, SectionGradeConfig, VisualPresetConfig, AERIAL_SCALE_RANGE,
    AO_EXPONENT_RANGE, AO_FADE_END_RANGE, AO_FADE_START_RANGE, AO_LAMPS_RANGE, AO_RADIUS_RANGE,
    AO_STRENGTH_SCALE_RANGE, BEND_BILINEAR_RANGE, BEND_CONTRAST_RANGE, BEND_SAMPLES_RANGE,
    BEND_THICKNESS_RANGE, CLOUD_CIRRUS_SCALE_RANGE, CLOUD_DENSITY_RANGE, CLOUD_NIGHT_PULL_RANGE,
    CLOUD_STEPS_RANGE, CLOUD_SUN_COLOUR_RANGE, CLOUD_WEIGHT_RANGE, DISTANT_LIGHTS_SCALE_RANGE,
    AIR_LOCAL_STRENGTH_RANGE, PCSS_SOFTNESS_RANGE, POM_SHADOW_STRENGTH_RANGE,
    DOF_ADS_APERTURE_RANGE, DOF_ADS_CLEAR_RANGE, DOF_ANAMORPHIC_RANGE, DOF_APERTURE_RANGE,
    DOF_BLUR_SCALE_RANGE, DOF_CROP_FACTOR_RANGE, DOF_DISTANT_END_RANGE, DOF_DISTANT_START_RANGE,
    DOF_DISTANT_STRENGTH_RANGE, DOF_DISTORTION_RANGE, DOF_FOCAL_LENGTH_RANGE,
    DOF_FOCUS_DEADBAND_RANGE, DOF_FOCUS_SPEED_RANGE, DOF_HIGHLIGHT_RANGE, DOF_MANUAL_FOCUS_RANGE,
    DOF_MAX_BLUR_RANGE, DOF_PIPBOY_FOCUS_RANGE, DOF_ROTATION_RANGE, DOF_SCATTER_INTENS_RANGE,
    DOF_SCATTER_THRESH_RANGE, DOF_SENSOR_SIZE_RANGE, DOF_SPHERICAL_RANGE, DOF_SPRITES_RANGE,
    DOF_TEMPORAL_RANGE, FOG_DENSITY_RANGE, FOG_POWER_RANGE,
    GRASS_DENSITY_SCALE_RANGE, GRASS_DIST_SCALE_RANGE, GRASS_LOD_DISTANCE_RANGE,
    GRASS_MIN_SIZE_RANGE, GRASS_THIN_START_RANGE, GRASS_THIN_STRENGTH_RANGE, GRASS_WIND_SCALE_RANGE, HAZE_DENSITY_SCALE_RANGE, HAZE_SUN_MIX_RANGE, HEAT_AMP_SCALE_RANGE,
    HEAT_FAR_FULL_RANGE, HEAT_FAR_START_RANGE, HEAT_HORIZ_SHARE_RANGE, IBL_INTENSITY_SCALE_RANGE,
    LIGHT_SHADOW_DRAWS_RANGE, LIGHT_SHADOW_MAX_RANGE, NIGHT_DETAIL_SCALE_RANGE,
    POST_BRIGHT_PASS_RANGE, POST_KNEE_SCALE_RANGE, SHAFTS_LENGTH_RANGE,
    SHAFTS_SOURCE_RADIUS_RANGE, SIDEBAR_WIDTH_RANGE, SKY_BRIGHTNESS_RANGE,
    SKY_SUN_CONTRAST_RANGE, CLOUD_SHADOW_STRENGTH_RANGE, MICRO_SHADOW_STRENGTH_RANGE,
    SKYLIGHT_STRENGTH_RANGE, SKYLIGHT_MIN_FLOOR_RANGE, RAIN_OCC_STRENGTH_RANGE,
    NORMAL_RELIEF_STRENGTH_RANGE, CAVITY_STRENGTH_RANGE, WORLD_PBR_STRENGTH_RANGE,
    FOLIAGE_SPECULAR_STRENGTH_RANGE,
    SSGI_RADIUS_SCALE_RANGE, SSGI_STRENGTH_SCALE_RANGE, SSR_PBR_EDGE_FADE_RANGE,
    SSR_PBR_MAX_ROUGHNESS_RANGE, SSR_PBR_STRENGTH_RANGE, SSR_PBR_THICKNESS_RANGE,
    TAA_CAMERA_LOCKED_RANGE, TEXT_SCALE_RANGE, WATER_CAUSTICS_RANGE, WATER_SKY_REFLECT_RANGE,
    WETNESS_AMOUNT_RANGE, WETNESS_POROSITY_RANGE, WETNESS_PUDDLE_COVERAGE_RANGE,
    WETNESS_PUDDLE_ROUGHNESS_RANGE, WETNESS_RAIN_RIPPLES_RANGE, WETNESS_WATERLINE_HEIGHT_RANGE,
    SKIN_SSS_ALBEDO_DETAIL_RANGE, SKIN_SSS_DEPTH_FOLLOW_RANGE, SKIN_SSS_NORMAL_FOLLOW_RANGE,
    SKIN_SSS_RADIUS_MM_RANGE, SKIN_SSS_SPEC_PROTECT_RANGE, SKIN_SSS_STRENGTH_RANGE,
    SKIN_SSS_WARMTH_RANGE, FL_CONTACT_SHADOWS_RANGE, FL_COOKIE_STRENGTH_RANGE, FL_FALLOFF_RANGE,
    FL_HOTSPOT_LIMIT_RANGE, FL_INNER_RATIO_RANGE, FL_INTENSITY_RANGE, FL_OUTER_ANGLE_RANGE,
    FL_RANGE_RANGE, FL_VOLUMETRIC_RANGE, SUN_NOON_ELEVATION_RANGE, SUN_AZIMUTH_OFFSET_RANGE,
    PHYS_SUN_STRENGTH_RANGE, PHYS_SUN_AMBIENT_RANGE, PHYS_MOON_STRENGTH_RANGE,
    PHYS_MOON_AMBIENT_RANGE, PHYS_MOON_SKY_GLOW_RANGE, MOON_BRIGHTNESS_RANGE,
    STAR_STRENGTH_RANGE, STAR_TWINKLE_SCALE_RANGE,
};
use super::skin::{Palette, BUILT_IN_SKINS};
use super::{
    DragMode, EnvironmentControl, FolderId, GfxBoolKey, MenuDrop, PageId, ShaderOverlayFont,
    ShaderOverlayState,
};
use crate::bend_shadows::{hook_state, HookState};
use crate::cloud_height::{CloudHeightSetting, CHOICES as CLOUD_HEIGHT_CHOICES};
use crate::distant_objects::DistantObjects;
use crate::full_detail::FullDetail;
use crate::graphics::{
    Graphics, MsaaSetting, Reflections, ScreenAa, AA_CHOICES, SHADOW_FILTERS, SHADOW_RESOLUTIONS,
};
use crate::light_shadows::{LightShadows, CHOICES as LIGHT_SHADOW_CHOICES};
use crate::lights::linear_tonemap_active;
use crate::medium_air_demand::{AirStrengthSetting, STRENGTH_MOST};
use crate::perf_overlay::ProfilerSnapshot;
use crate::rt_settings::Look as RtBounceLook;
use crate::settings::KeptQuality;
use crate::shadow_rate::{PerformanceShadows, SUN_SHADOW_CHOICES};
use crate::sky::SkyState;
use crate::ssao::AoLevel;
use crate::surface_buffer::reflect::{
    ReflectionReach, REACH_DEFAULT, REACH_LEAST, REACH_MOST, REACH_STEP,
};
use crate::surface_buffer::{live_vram_snapshot, SurfaceBufferLiveConsumers};
use crate::terrain::{TerrainParallaxContrast, TerrainParallaxDepth, PARALLAX_DEPTH_MOST};
use bevy::light::ShadowFilteringMethod;
use crate::tone_presets::{
    PresetCurve, TonePresets, ADAPT_EV_BIAS_RANGE, ADAPT_SPEED_RANGE, AO_SCALE_RANGE,
    BLOOM_HALATION_RANGE, BLOOM_INTENSITY_RANGE, BLOOM_THRESHOLD_RANGE, CONTRAST_RANGE,
    EXPOSURE_RANGE, FILM_GRAIN_RANGE, FOG_DENSITY_RANGE as PRESET_FOG_DENSITY_RANGE,
    HAZE_SCALE_RANGE, HIGHLIGHTS_RANGE, LIGHTING_SCALE_RANGE, POST_SATURATION_RANGE,
    SECTION_GAIN_RANGE, SECTION_GAMMA_RANGE, SECTION_LIFT_RANGE, SECTION_SATURATION_RANGE,
    SHAFTS_SCALE_RANGE, SHARPENING_RANGE, SKY_SATURATION_RANGE, TEMPERATURE_RANGE, TINT_RANGE,
    VIGNETTE_RANGE, WARMTH_RANGE,
};
use crate::upscaler::{DlssModel, UpscaleQuality, Upscaler, UpscalerChoice};
use crate::volumetric_clouds::CloudLevel;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::{FocusPolicy, RelativeCursorPosition, ScrollPosition};
use bevy::window::PrimaryWindow;
use nvf_play::ui_pointer::{Button as UiButton, PointerState};

const Z_OVERLAY: i32 = 180;
const Z_POPUP: i32 = 190;
const PROFILER_PASS_SLOTS: usize = 16;

#[derive(Component)]
pub(super) struct OverlayRoot;
#[derive(Component)]
pub(super) struct SidebarHost;
#[derive(Component)]
pub(super) struct ContentHost;
#[derive(Component)]
pub(super) struct DropdownHost;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayNode {
    Root,
    SidebarPanel,
    Dropdown,
    SliderThumb(SliderKey),
    ToggleKnob(ToggleKey),
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayText {
    HeaderFps,
    SearchBox,
    ExportNameBox,
    StatusLeft,
    RowLabelSlider(SliderKey),
    RowLabelToggle(ToggleKey),
    SliderValue(SliderKey),
    ChoiceValue(ChoiceKey),
    ProfilerSummary(u8),
    ProfilerPassName(usize),
    ProfilerPassMs(usize),
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayPaint {
    SaveBtn,
    SearchBox,
    ExportNameBox,
    ToggleTrack(ToggleKey),
    ToggleKnob(ToggleKey),
    SplitterLine,
    ResizeGrip,
    MenuTab(MenuDrop),
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayVis {
    Root,
    Dropdown,
    UnsavedTop,
    UnsavedStatus,
    ClearSearch,
    SliderReset(SliderKey),
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayScroll {
    Sidebar,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TopAction {
    Save,
    Reload,
    ExportPreset,
    ReloadPresetsAndLuts,
    FocusExportName,
    ClearDebugView,
    ResetEnvironment,
    ResetPage,
    ResetAll,
    Close,
    FocusSearch,
    ClearSearch,
    ToggleMenu(MenuDrop),
    ScaleText(i8),
    ResetSidebarWidth,
}

#[derive(Component, Clone, Copy)]
pub(super) struct TopButton(TopAction);

#[derive(Component, Clone, Copy)]
pub(super) struct SkinSelect(usize);

#[derive(Component, Clone, Copy)]
pub(super) struct DragHandle(DragKind);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DragKind {
    TitleBar,
    Splitter,
    ResizeGrip,
}

#[derive(Component, Clone, Copy)]
pub(super) struct FolderToggle(FolderId);

#[derive(Component, Clone, Copy)]
pub(super) struct PageSelect(PageId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ToggleKey {
    Gfx(GfxBoolKey),
    NoInteriorSunShadows,
    PresetBypass,
    TonemapEnable,
    AoMultibounce,
    HeatHazeForce,
    PbrDofEnable,
    PbrDofScatter,
    PbrDofDistantBlur,
    GrassEnabled,
    GrassCastShadows,
    GrassScrubTranslucency,
    GrassLodEnabled,
    GrassDistanceThinning,
    GrassHizCull,
    CloudPhysicalArchetypes,
    CloudIbl,
    AerialPhysicalLut,
    PcssSunShadows,
    AoBentNormals,
    AirLocalLights,
    PostPhysicalHalation,
    TerrainPomSelfShadow,
    SsrPbrEnable,
    WetnessEnable,
    WetnessForce,
    SkinSssEnable,
    FlDeferredEnable,
    FlDeferredPreview,
    FlDeferredReplaceForward,
    PhysSunEnable,
    PhysSunArc,
    PhysSunSeasonalDecl,
    PhysSunWeatherCoupling,
    PhysSunTwilight,
    PhysMoonEnable,
    PhysMoonStarOcclusion,
    SkylightingEnable,
    WorldPbrEnable,
    EnvFreezeClock,
}

#[derive(Component, Clone, Copy)]
pub(super) struct ToggleButton(ToggleKey);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ChoiceKey {
    CloudLevel,
    CloudHeight,
    CloudForcedType,
    AoLevel,
    SunShadows,
    ShadowResolution,
    ShadowFilter,
    LightShadows,
    AuthoredReflections,
    RtBounceLook,
    ScreenAa,
    Upscaler,
    UpscaleQuality,
    DlssModel,
    FullDetail,
    DistantObjects,
    TonemapPreset,
    TonemapCurve,
    LutFile,
    PbrDofQuality,
    PbrDofDebugView,
    DebugViewExclusive,
    EnvWeather,
}

#[derive(Component, Clone, Copy)]
pub(super) struct ChoiceStep {
    key: ChoiceKey,
    dir: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SectionSlot {
    Shadows,
    Midtones,
    Highlights,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SectionField {
    Saturation,
    Gamma,
    Gain,
    Lift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum LightingPeriod {
    Day,
    Sunset,
    Night,
    Interior,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum LightingField {
    Sun,
    Sky,
    Ambient,
    Ao,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SliderKey {
    SkyBrightness,
    SunSkyContrast,
    CloudShadowStrength,
    MicroShadowStrength,
    SkylightStrength,
    SkylightMinFloor,
    SkylightRainOcclusion,
    NormalReliefStrength,
    CavityStrength,
    WorldPbrStrength,
    FoliageSpecularStrength,
    SkySaturation,
    PhysicalIblScale,
    NightSkyDetailScale,
    CloudDensity,
    CloudSteps,
    CloudShape,
    CloudErosion,
    CloudWisp,
    CloudSunColour,
    CloudNightPull,
    CloudForward,
    CloudBackscatter,
    CloudSunGain,
    CloudLevelWeight,
    CloudPowder,
    FogDensity,
    FogPower,
    PresetFogDensity,
    DesertHazeScale,
    AerialStrength,
    AerialDomeMix,
    AerialLobe,
    HazeDensity,
    HazeSunMix,
    HeatAmplitude,
    HeatHorizShare,
    HeatFarStart,
    HeatFarFull,
    BendSamples,
    BendThickness,
    BendBilinear,
    BendContrast,
    LightShadowMaxLights,
    LightShadowDraws,
    AoStrength,
    AoRadius,
    AoLamps,
    AoExponent,
    AoFadeStart,
    AoFadeEnd,
    SsgiStrength,
    SsgiRadius,
    SsrPbrStrength,
    SsrPbrMaxRoughness,
    SsrPbrThickness,
    SsrPbrEdgeFade,
    WetnessAmount,
    WetnessPuddleCoverage,
    WetnessRainRipples,
    WetnessPorosity,
    WetnessPuddleRoughness,
    WetnessWaterlineHeight,
    SkinSssStrength,
    SkinSssRadiusMm,
    SkinSssAlbedoDetail,
    SkinSssDepthFollow,
    SkinSssNormalFollow,
    SkinSssSpecProtect,
    SkinSssWarmth,
    FlIntensity,
    FlRange,
    FlOuterAngle,
    FlInnerRatio,
    FlFalloff,
    FlHotspotLimit,
    FlCookieStrength,
    FlContactShadows,
    FlVolumetric,
    DistantLightsBrightness,
    DistantLightsShimmer,
    DistantLightsHalo,
    AirStrength,
    ShaftsScale,
    ShaftsLength,
    ShaftsSourceRadius,
    FidelityStage,
    DaylightTint,
    TonemapExposure,
    TonemapContrast,
    TonemapHighlights,
    TonemapTemperature,
    TonemapTint,
    TonemapSaturation,
    LutStrength,
    Section(SectionSlot, SectionField),
    BloomIntensity,
    BloomThreshold,
    BloomHalation,
    PostBloomKnee,
    PostBrightPass,
    PostSharpening,
    PostWarmth,
    PostVignette,
    PostFilmGrain,
    TaaCameraLocked,
    AdaptEvBias,
    AdaptSpeed,
    WaterCausticStrength,
    WaterSkyReflect,
    GrassDensityScale,
    GrassMinSize,
    GrassWindScale,
    GrassFadeStartScale,
    GrassFadeRangeScale,
    GrassLodDistance,
    GrassThinStart,
    GrassThinStrength,
    Lighting(LightingPeriod, LightingField),
    DofAperture,
    DofFocalLength,
    DofSensorSize,
    DofCropFactor,
    DofLensBreathing,
    DofMaxBlur,
    DofNearBlur,
    DofFarBlur,
    DofManualFocus,
    DofFocusSpeed,
    DofFocusDeadband,
    DofBokehBlades,
    DofBladeCurvature,
    DofApertureRotation,
    DofAnamorphicSqueeze,
    DofCatEye,
    DofPupilClipping,
    DofOpticalVignetting,
    DofBokehDistortion,
    DofSphericalAberration,
    DofChromaticAberration,
    DofOnionRing,
    DofBokehHighlight,
    DofScatterThreshold,
    DofScatterIntensity,
    DofScatterMaxSprites,
    DofDiffraction,
    DofTemporalStability,
    DofWeaponBlur,
    DofAdsApertureScale,
    DofAdsWeaponBlur,
    DofAdsClearRadius,
    DofPipBoyBlur,
    DofPipBoyFocus,
    DofDialogueAperture,
    DofDistantStart,
    DofDistantEnd,
    DofDistantStrength,
    CloudCirrusScale,
    PcssSunSoftness,
    AirLocalStrength,
    TerrainPomShadowStrength,
    TerrainParallaxDepth,
    TerrainParallaxContrast,
    AuthoredSsrReach,
    SunNoonElevation,
    SunAzimuthOffset,
    PhysSunStrength,
    PhysSunAmbientBalance,
    PhysMoonStrength,
    PhysMoonAmbientBalance,
    PhysMoonSkyGlow,
    MoonBrightness,
    StarStrength,
    StarTwinkleScale,
    EnvGameHour,
}

fn section_ref(cfg: &VisualPresetConfig, slot: SectionSlot) -> &SectionGradeConfig {
    match slot {
        SectionSlot::Shadows => &cfg.shadows,
        SectionSlot::Midtones => &cfg.midtones,
        SectionSlot::Highlights => &cfg.highlights_section,
    }
}

fn section_mut(cfg: &mut VisualPresetConfig, slot: SectionSlot) -> &mut SectionGradeConfig {
    match slot {
        SectionSlot::Shadows => &mut cfg.shadows,
        SectionSlot::Midtones => &mut cfg.midtones,
        SectionSlot::Highlights => &mut cfg.highlights_section,
    }
}

fn lighting_slot_ref(cfg: &VisualPresetConfig, period: LightingPeriod) -> &LightingSlotConfig {
    match period {
        LightingPeriod::Day => &cfg.lighting.day,
        LightingPeriod::Sunset => &cfg.lighting.sunset,
        LightingPeriod::Night => &cfg.lighting.night,
        LightingPeriod::Interior => &cfg.lighting.interior,
    }
}

fn lighting_slot_mut(cfg: &mut VisualPresetConfig, period: LightingPeriod) -> &mut LightingSlotConfig {
    match period {
        LightingPeriod::Day => &mut cfg.lighting.day,
        LightingPeriod::Sunset => &mut cfg.lighting.sunset,
        LightingPeriod::Night => &mut cfg.lighting.night,
        LightingPeriod::Interior => &mut cfg.lighting.interior,
    }
}

impl SliderKey {
    fn bounds(self) -> (f32, f32, f32, bool) {
        match self {
            Self::SkyBrightness => (SKY_BRIGHTNESS_RANGE.0, SKY_BRIGHTNESS_RANGE.1, 0.05, false),
            Self::SunSkyContrast => (SKY_SUN_CONTRAST_RANGE.0, SKY_SUN_CONTRAST_RANGE.1, 0.05, false),
            Self::CloudShadowStrength => (CLOUD_SHADOW_STRENGTH_RANGE.0, CLOUD_SHADOW_STRENGTH_RANGE.1, 0.05, false),
            Self::MicroShadowStrength => (MICRO_SHADOW_STRENGTH_RANGE.0, MICRO_SHADOW_STRENGTH_RANGE.1, 0.05, false),
            Self::SkylightStrength => (SKYLIGHT_STRENGTH_RANGE.0, SKYLIGHT_STRENGTH_RANGE.1, 0.05, false),
            Self::SkylightMinFloor => (SKYLIGHT_MIN_FLOOR_RANGE.0, SKYLIGHT_MIN_FLOOR_RANGE.1, 0.01, false),
            Self::SkylightRainOcclusion => (RAIN_OCC_STRENGTH_RANGE.0, RAIN_OCC_STRENGTH_RANGE.1, 0.05, false),
            Self::NormalReliefStrength => (NORMAL_RELIEF_STRENGTH_RANGE.0, NORMAL_RELIEF_STRENGTH_RANGE.1, 0.05, false),
            Self::CavityStrength => (CAVITY_STRENGTH_RANGE.0, CAVITY_STRENGTH_RANGE.1, 0.05, false),
            Self::WorldPbrStrength => (WORLD_PBR_STRENGTH_RANGE.0, WORLD_PBR_STRENGTH_RANGE.1, 0.05, false),
            Self::FoliageSpecularStrength => (FOLIAGE_SPECULAR_STRENGTH_RANGE.0, FOLIAGE_SPECULAR_STRENGTH_RANGE.1, 0.05, false),
            Self::SkySaturation => (SKY_SATURATION_RANGE.0, SKY_SATURATION_RANGE.1, 0.05, false),
            Self::PhysicalIblScale => (IBL_INTENSITY_SCALE_RANGE.0, IBL_INTENSITY_SCALE_RANGE.1, 0.05, false),
            Self::NightSkyDetailScale => (NIGHT_DETAIL_SCALE_RANGE.0, NIGHT_DETAIL_SCALE_RANGE.1, 0.05, false),
            Self::CloudDensity => (CLOUD_DENSITY_RANGE.0, CLOUD_DENSITY_RANGE.1, 0.05, false),
            Self::CloudSteps => (CLOUD_STEPS_RANGE.0 as f32, CLOUD_STEPS_RANGE.1 as f32, 4.0, true),
            Self::CloudShape
            | Self::CloudErosion
            | Self::CloudWisp
            | Self::CloudForward
            | Self::CloudBackscatter
            | Self::CloudSunGain
            | Self::CloudLevelWeight
            | Self::CloudPowder => (CLOUD_WEIGHT_RANGE.0, CLOUD_WEIGHT_RANGE.1, 0.05, false),
            Self::CloudSunColour => (CLOUD_SUN_COLOUR_RANGE.0, CLOUD_SUN_COLOUR_RANGE.1, 0.05, false),
            Self::CloudNightPull => (CLOUD_NIGHT_PULL_RANGE.0, CLOUD_NIGHT_PULL_RANGE.1, 0.05, false),
            Self::FogDensity => (FOG_DENSITY_RANGE.0, FOG_DENSITY_RANGE.1, 0.05, false),
            Self::FogPower => (FOG_POWER_RANGE.0, FOG_POWER_RANGE.1, 0.05, false),
            Self::PresetFogDensity => (PRESET_FOG_DENSITY_RANGE.0, PRESET_FOG_DENSITY_RANGE.1, 0.05, false),
            Self::DesertHazeScale => (HAZE_SCALE_RANGE.0, HAZE_SCALE_RANGE.1, 0.05, false),
            Self::AerialStrength | Self::AerialDomeMix | Self::AerialLobe => (AERIAL_SCALE_RANGE.0, AERIAL_SCALE_RANGE.1, 0.05, false),
            Self::HazeDensity => (HAZE_DENSITY_SCALE_RANGE.0, HAZE_DENSITY_SCALE_RANGE.1, 0.05, false),
            Self::HazeSunMix => (HAZE_SUN_MIX_RANGE.0, HAZE_SUN_MIX_RANGE.1, 0.05, false),
            Self::HeatAmplitude => (HEAT_AMP_SCALE_RANGE.0, HEAT_AMP_SCALE_RANGE.1, 0.05, false),
            Self::HeatHorizShare => (HEAT_HORIZ_SHARE_RANGE.0, HEAT_HORIZ_SHARE_RANGE.1, 0.05, false),
            Self::HeatFarStart => (HEAT_FAR_START_RANGE.0, HEAT_FAR_START_RANGE.1, 500.0, false),
            Self::HeatFarFull => (HEAT_FAR_FULL_RANGE.0, HEAT_FAR_FULL_RANGE.1, 1000.0, false),
            Self::BendSamples => (BEND_SAMPLES_RANGE.0 as f32, BEND_SAMPLES_RANGE.1 as f32, 1.0, true),
            Self::BendThickness => (BEND_THICKNESS_RANGE.0, BEND_THICKNESS_RANGE.1, 0.002, false),
            Self::BendBilinear => (BEND_BILINEAR_RANGE.0, BEND_BILINEAR_RANGE.1, 0.02, false),
            Self::BendContrast => (BEND_CONTRAST_RANGE.0, BEND_CONTRAST_RANGE.1, 0.05, false),
            Self::LightShadowMaxLights => (LIGHT_SHADOW_MAX_RANGE.0 as f32, LIGHT_SHADOW_MAX_RANGE.1 as f32, 2.0, true),
            Self::LightShadowDraws => (LIGHT_SHADOW_DRAWS_RANGE.0 as f32, LIGHT_SHADOW_DRAWS_RANGE.1 as f32, 1.0, true),
            Self::AoStrength => (AO_STRENGTH_SCALE_RANGE.0, AO_STRENGTH_SCALE_RANGE.1, 0.05, false),
            Self::AoRadius => (AO_RADIUS_RANGE.0, AO_RADIUS_RANGE.1, 4.0, false),
            Self::AoLamps => (AO_LAMPS_RANGE.0, AO_LAMPS_RANGE.1, 0.05, false),
            Self::AoExponent => (AO_EXPONENT_RANGE.0, AO_EXPONENT_RANGE.1, 0.05, false),
            Self::AoFadeStart => (AO_FADE_START_RANGE.0, AO_FADE_START_RANGE.1, 250.0, false),
            Self::AoFadeEnd => (AO_FADE_END_RANGE.0, AO_FADE_END_RANGE.1, 500.0, false),
            Self::SsgiStrength => (SSGI_STRENGTH_SCALE_RANGE.0, SSGI_STRENGTH_SCALE_RANGE.1, 0.05, false),
            Self::SsgiRadius => (SSGI_RADIUS_SCALE_RANGE.0, SSGI_RADIUS_SCALE_RANGE.1, 0.05, false),
            Self::DistantLightsBrightness | Self::DistantLightsShimmer | Self::DistantLightsHalo => (DISTANT_LIGHTS_SCALE_RANGE.0, DISTANT_LIGHTS_SCALE_RANGE.1, 0.05, false),
            Self::AirStrength => (0.0, STRENGTH_MOST, 0.05, false),
            Self::ShaftsScale => (SHAFTS_SCALE_RANGE.0, SHAFTS_SCALE_RANGE.1, 0.05, false),
            Self::ShaftsLength => (SHAFTS_LENGTH_RANGE.0, SHAFTS_LENGTH_RANGE.1, 0.05, false),
            Self::ShaftsSourceRadius => (SHAFTS_SOURCE_RADIUS_RANGE.0, SHAFTS_SOURCE_RADIUS_RANGE.1, 0.02, false),
            Self::FidelityStage => (0.0, 3.0, 1.0, true),
            Self::DaylightTint => (0.0, 1.0, 0.01, false),
            Self::TonemapExposure => (EXPOSURE_RANGE.0, EXPOSURE_RANGE.1, 0.05, false),
            Self::TonemapContrast => (CONTRAST_RANGE.0, CONTRAST_RANGE.1, 0.05, false),
            Self::TonemapHighlights => (HIGHLIGHTS_RANGE.0, HIGHLIGHTS_RANGE.1, 0.05, false),
            Self::TonemapTemperature => (TEMPERATURE_RANGE.0, TEMPERATURE_RANGE.1, 0.01, false),
            Self::TonemapTint => (TINT_RANGE.0, TINT_RANGE.1, 0.01, false),
            Self::TonemapSaturation => (POST_SATURATION_RANGE.0, POST_SATURATION_RANGE.1, 0.05, false),
            Self::LutStrength => (0.0, 1.0, 0.02, false),
            Self::Section(_, SectionField::Saturation) => (SECTION_SATURATION_RANGE.0, SECTION_SATURATION_RANGE.1, 0.05, false),
            Self::Section(_, SectionField::Gamma) => (SECTION_GAMMA_RANGE.0, SECTION_GAMMA_RANGE.1, 0.02, false),
            Self::Section(_, SectionField::Gain) => (SECTION_GAIN_RANGE.0, SECTION_GAIN_RANGE.1, 0.05, false),
            Self::Section(_, SectionField::Lift) => (SECTION_LIFT_RANGE.0, SECTION_LIFT_RANGE.1, 0.005, false),
            Self::BloomIntensity => (BLOOM_INTENSITY_RANGE.0, BLOOM_INTENSITY_RANGE.1, 0.05, false),
            Self::BloomThreshold => (BLOOM_THRESHOLD_RANGE.0, BLOOM_THRESHOLD_RANGE.1, 0.05, false),
            Self::BloomHalation => (BLOOM_HALATION_RANGE.0, BLOOM_HALATION_RANGE.1, 0.02, false),
            Self::PostBloomKnee => (POST_KNEE_SCALE_RANGE.0, POST_KNEE_SCALE_RANGE.1, 0.05, false),
            Self::PostBrightPass => (POST_BRIGHT_PASS_RANGE.0, POST_BRIGHT_PASS_RANGE.1, 0.05, false),
            Self::PostSharpening => (SHARPENING_RANGE.0, SHARPENING_RANGE.1, 0.05, false),
            Self::PostWarmth => (WARMTH_RANGE.0, WARMTH_RANGE.1, 0.05, false),
            Self::PostVignette => (VIGNETTE_RANGE.0, VIGNETTE_RANGE.1, 0.02, false),
            Self::PostFilmGrain => (FILM_GRAIN_RANGE.0, FILM_GRAIN_RANGE.1, 0.02, false),
            Self::TaaCameraLocked => (TAA_CAMERA_LOCKED_RANGE.0, TAA_CAMERA_LOCKED_RANGE.1, 4.0, false),
            Self::AdaptEvBias => (ADAPT_EV_BIAS_RANGE.0, ADAPT_EV_BIAS_RANGE.1, 0.05, false),
            Self::AdaptSpeed => (ADAPT_SPEED_RANGE.0, ADAPT_SPEED_RANGE.1, 0.05, false),
            Self::WaterCausticStrength => (WATER_CAUSTICS_RANGE.0, WATER_CAUSTICS_RANGE.1, 0.05, false),
            Self::WaterSkyReflect => (WATER_SKY_REFLECT_RANGE.0, WATER_SKY_REFLECT_RANGE.1, 0.05, false),
            Self::GrassDensityScale => (GRASS_DENSITY_SCALE_RANGE.0, GRASS_DENSITY_SCALE_RANGE.1, 0.05, false),
            Self::GrassMinSize => (GRASS_MIN_SIZE_RANGE.0, GRASS_MIN_SIZE_RANGE.1, 5.0, true),
            Self::GrassWindScale => (GRASS_WIND_SCALE_RANGE.0, GRASS_WIND_SCALE_RANGE.1, 0.05, false),
            Self::GrassFadeStartScale | Self::GrassFadeRangeScale => (GRASS_DIST_SCALE_RANGE.0, GRASS_DIST_SCALE_RANGE.1, 0.05, false),
            Self::GrassLodDistance => (GRASS_LOD_DISTANCE_RANGE.0, GRASS_LOD_DISTANCE_RANGE.1, 100.0, true),
            Self::GrassThinStart => (GRASS_THIN_START_RANGE.0, GRASS_THIN_START_RANGE.1, 100.0, true),
            Self::GrassThinStrength => (GRASS_THIN_STRENGTH_RANGE.0, GRASS_THIN_STRENGTH_RANGE.1, 0.05, false),
            Self::Lighting(_, LightingField::Ao) => (AO_SCALE_RANGE.0, AO_SCALE_RANGE.1, 0.05, false),
            Self::Lighting(_, _) => (LIGHTING_SCALE_RANGE.0, LIGHTING_SCALE_RANGE.1, 0.05, false),
            Self::DofAperture | Self::DofDialogueAperture => (DOF_APERTURE_RANGE.0, DOF_APERTURE_RANGE.1, 0.1, false),
            Self::DofFocalLength => (DOF_FOCAL_LENGTH_RANGE.0, DOF_FOCAL_LENGTH_RANGE.1, 1.0, false),
            Self::DofSensorSize => (DOF_SENSOR_SIZE_RANGE.0, DOF_SENSOR_SIZE_RANGE.1, 0.5, false),
            Self::DofCropFactor => (DOF_CROP_FACTOR_RANGE.0, DOF_CROP_FACTOR_RANGE.1, 0.05, false),
            Self::DofLensBreathing | Self::DofBladeCurvature | Self::DofCatEye | Self::DofPupilClipping
            | Self::DofOpticalVignetting | Self::DofChromaticAberration | Self::DofOnionRing
            | Self::DofDiffraction | Self::DofWeaponBlur | Self::DofAdsWeaponBlur => (0.0, 1.0, 0.05, false),
            Self::DofMaxBlur => (DOF_MAX_BLUR_RANGE.0, DOF_MAX_BLUR_RANGE.1, 0.5, false),
            Self::DofNearBlur | Self::DofFarBlur | Self::DofPipBoyBlur => (DOF_BLUR_SCALE_RANGE.0, DOF_BLUR_SCALE_RANGE.1, 0.05, false),
            Self::DofManualFocus => (DOF_MANUAL_FOCUS_RANGE.0, DOF_MANUAL_FOCUS_RANGE.1, 0.5, false),
            Self::DofFocusSpeed => (DOF_FOCUS_SPEED_RANGE.0, DOF_FOCUS_SPEED_RANGE.1, 0.02, false),
            Self::DofFocusDeadband => (DOF_FOCUS_DEADBAND_RANGE.0, DOF_FOCUS_DEADBAND_RANGE.1, 0.005, false),
            Self::DofBokehBlades => (0.0, 9.0, 1.0, true),
            Self::DofApertureRotation => (DOF_ROTATION_RANGE.0, DOF_ROTATION_RANGE.1, 5.0, false),
            Self::DofAnamorphicSqueeze => (DOF_ANAMORPHIC_RANGE.0, DOF_ANAMORPHIC_RANGE.1, 0.05, false),
            Self::DofBokehDistortion => (DOF_DISTORTION_RANGE.0, DOF_DISTORTION_RANGE.1, 0.05, false),
            Self::DofSphericalAberration => (DOF_SPHERICAL_RANGE.0, DOF_SPHERICAL_RANGE.1, 0.05, false),
            Self::DofBokehHighlight => (DOF_HIGHLIGHT_RANGE.0, DOF_HIGHLIGHT_RANGE.1, 0.05, false),
            Self::DofScatterThreshold => (DOF_SCATTER_THRESH_RANGE.0, DOF_SCATTER_THRESH_RANGE.1, 0.05, false),
            Self::DofScatterIntensity => (DOF_SCATTER_INTENS_RANGE.0, DOF_SCATTER_INTENS_RANGE.1, 0.05, false),
            Self::DofScatterMaxSprites => (DOF_SPRITES_RANGE.0 as f32, DOF_SPRITES_RANGE.1 as f32, 256.0, true),
            Self::DofTemporalStability => (DOF_TEMPORAL_RANGE.0, DOF_TEMPORAL_RANGE.1, 0.02, false),
            Self::DofAdsApertureScale => (DOF_ADS_APERTURE_RANGE.0, DOF_ADS_APERTURE_RANGE.1, 0.05, false),
            Self::DofAdsClearRadius => (DOF_ADS_CLEAR_RANGE.0, DOF_ADS_CLEAR_RANGE.1, 0.01, false),
            Self::DofPipBoyFocus => (DOF_PIPBOY_FOCUS_RANGE.0, DOF_PIPBOY_FOCUS_RANGE.1, 0.05, false),
            Self::DofDistantStart => (DOF_DISTANT_START_RANGE.0, DOF_DISTANT_START_RANGE.1, 1000.0, false),
            Self::DofDistantEnd => (DOF_DISTANT_END_RANGE.0, DOF_DISTANT_END_RANGE.1, 2000.0, false),
            Self::DofDistantStrength => (DOF_DISTANT_STRENGTH_RANGE.0, DOF_DISTANT_STRENGTH_RANGE.1, 0.05, false),
            Self::CloudCirrusScale => (CLOUD_CIRRUS_SCALE_RANGE.0, CLOUD_CIRRUS_SCALE_RANGE.1, 0.05, false),
            Self::PcssSunSoftness => (PCSS_SOFTNESS_RANGE.0, PCSS_SOFTNESS_RANGE.1, 0.05, false),
            Self::AirLocalStrength => (AIR_LOCAL_STRENGTH_RANGE.0, AIR_LOCAL_STRENGTH_RANGE.1, 0.05, false),
            Self::TerrainPomShadowStrength => (POM_SHADOW_STRENGTH_RANGE.0, POM_SHADOW_STRENGTH_RANGE.1, 0.05, false),
            Self::TerrainParallaxDepth => (0.0, PARALLAX_DEPTH_MOST, 0.1, false),
            Self::TerrainParallaxContrast => (0.0, 1.0, 0.1, false),
            Self::AuthoredSsrReach => (REACH_LEAST, REACH_MOST, REACH_STEP, false),
            Self::SsrPbrStrength => (SSR_PBR_STRENGTH_RANGE.0, SSR_PBR_STRENGTH_RANGE.1, 0.05, false),
            Self::SsrPbrMaxRoughness => (SSR_PBR_MAX_ROUGHNESS_RANGE.0, SSR_PBR_MAX_ROUGHNESS_RANGE.1, 0.05, false),
            Self::SsrPbrThickness => (SSR_PBR_THICKNESS_RANGE.0, SSR_PBR_THICKNESS_RANGE.1, 0.1, false),
            Self::SsrPbrEdgeFade => (SSR_PBR_EDGE_FADE_RANGE.0, SSR_PBR_EDGE_FADE_RANGE.1, 0.02, false),
            Self::WetnessAmount => (WETNESS_AMOUNT_RANGE.0, WETNESS_AMOUNT_RANGE.1, 0.05, false),
            Self::WetnessPuddleCoverage => (WETNESS_PUDDLE_COVERAGE_RANGE.0, WETNESS_PUDDLE_COVERAGE_RANGE.1, 0.05, false),
            Self::WetnessRainRipples => (WETNESS_RAIN_RIPPLES_RANGE.0, WETNESS_RAIN_RIPPLES_RANGE.1, 0.05, false),
            Self::WetnessPorosity => (WETNESS_POROSITY_RANGE.0, WETNESS_POROSITY_RANGE.1, 0.05, false),
            Self::WetnessPuddleRoughness => (WETNESS_PUDDLE_ROUGHNESS_RANGE.0, WETNESS_PUDDLE_ROUGHNESS_RANGE.1, 0.01, false),
            Self::WetnessWaterlineHeight => (WETNESS_WATERLINE_HEIGHT_RANGE.0, WETNESS_WATERLINE_HEIGHT_RANGE.1, 4.0, false),
            Self::SkinSssStrength => (SKIN_SSS_STRENGTH_RANGE.0, SKIN_SSS_STRENGTH_RANGE.1, 0.05, false),
            Self::SkinSssRadiusMm => (SKIN_SSS_RADIUS_MM_RANGE.0, SKIN_SSS_RADIUS_MM_RANGE.1, 0.5, false),
            Self::SkinSssAlbedoDetail => (SKIN_SSS_ALBEDO_DETAIL_RANGE.0, SKIN_SSS_ALBEDO_DETAIL_RANGE.1, 0.02, false),
            Self::SkinSssDepthFollow => (SKIN_SSS_DEPTH_FOLLOW_RANGE.0, SKIN_SSS_DEPTH_FOLLOW_RANGE.1, 0.1, false),
            Self::SkinSssNormalFollow => (SKIN_SSS_NORMAL_FOLLOW_RANGE.0, SKIN_SSS_NORMAL_FOLLOW_RANGE.1, 0.05, false),
            Self::SkinSssSpecProtect => (SKIN_SSS_SPEC_PROTECT_RANGE.0, SKIN_SSS_SPEC_PROTECT_RANGE.1, 0.05, false),
            Self::SkinSssWarmth => (SKIN_SSS_WARMTH_RANGE.0, SKIN_SSS_WARMTH_RANGE.1, 0.05, false),
            Self::FlIntensity => (FL_INTENSITY_RANGE.0, FL_INTENSITY_RANGE.1, 0.2, false),
            Self::FlRange => (FL_RANGE_RANGE.0, FL_RANGE_RANGE.1, 100.0, false),
            Self::FlOuterAngle => (FL_OUTER_ANGLE_RANGE.0, FL_OUTER_ANGLE_RANGE.1, 1.0, false),
            Self::FlInnerRatio => (FL_INNER_RATIO_RANGE.0, FL_INNER_RATIO_RANGE.1, 0.05, false),
            Self::FlFalloff => (FL_FALLOFF_RANGE.0, FL_FALLOFF_RANGE.1, 0.5, false),
            Self::FlHotspotLimit => (FL_HOTSPOT_LIMIT_RANGE.0, FL_HOTSPOT_LIMIT_RANGE.1, 0.1, false),
            Self::FlCookieStrength => (FL_COOKIE_STRENGTH_RANGE.0, FL_COOKIE_STRENGTH_RANGE.1, 0.05, false),
            Self::FlContactShadows => (FL_CONTACT_SHADOWS_RANGE.0, FL_CONTACT_SHADOWS_RANGE.1, 0.05, false),
            Self::FlVolumetric => (FL_VOLUMETRIC_RANGE.0, FL_VOLUMETRIC_RANGE.1, 0.05, false),
            Self::SunNoonElevation => (SUN_NOON_ELEVATION_RANGE.0, SUN_NOON_ELEVATION_RANGE.1, 1.0, false),
            Self::SunAzimuthOffset => (SUN_AZIMUTH_OFFSET_RANGE.0, SUN_AZIMUTH_OFFSET_RANGE.1, 2.0, false),
            Self::PhysSunStrength => (PHYS_SUN_STRENGTH_RANGE.0, PHYS_SUN_STRENGTH_RANGE.1, 0.05, false),
            Self::PhysSunAmbientBalance => (PHYS_SUN_AMBIENT_RANGE.0, PHYS_SUN_AMBIENT_RANGE.1, 0.02, false),
            Self::PhysMoonStrength => (PHYS_MOON_STRENGTH_RANGE.0, PHYS_MOON_STRENGTH_RANGE.1, 0.05, false),
            Self::PhysMoonAmbientBalance => (PHYS_MOON_AMBIENT_RANGE.0, PHYS_MOON_AMBIENT_RANGE.1, 0.02, false),
            Self::PhysMoonSkyGlow => (PHYS_MOON_SKY_GLOW_RANGE.0, PHYS_MOON_SKY_GLOW_RANGE.1, 0.05, false),
            Self::MoonBrightness => (MOON_BRIGHTNESS_RANGE.0, MOON_BRIGHTNESS_RANGE.1, 0.05, false),
            Self::StarStrength => (STAR_STRENGTH_RANGE.0, STAR_STRENGTH_RANGE.1, 0.1, false),
            Self::StarTwinkleScale => (STAR_TWINKLE_SCALE_RANGE.0, STAR_TWINKLE_SCALE_RANGE.1, 0.1, false),
            Self::EnvGameHour => (0.0, 23.95, 0.25, false),
        }
    }

    fn read(self, cfg: &config::ShaderConfig, air: Option<&AirStrengthSetting>) -> f32 {
        let vp = &cfg.visual_preset;
        match self {
            Self::SkyBrightness => cfg.sky.brightness,
            Self::SunSkyContrast => cfg.sky.sun_sky_contrast,
            Self::CloudShadowStrength => cfg.clouds.shadow_strength,
            Self::MicroShadowStrength => cfg.skylighting.micro_shadow_strength,
            Self::SkylightStrength => cfg.skylighting.strength,
            Self::SkylightMinFloor => cfg.skylighting.min_sky_floor,
            Self::SkylightRainOcclusion => cfg.skylighting.rain_occlusion_strength,
            Self::NormalReliefStrength => cfg.materials.normal_relief_strength,
            Self::CavityStrength => cfg.materials.cavity_strength,
            Self::WorldPbrStrength => cfg.materials.world_pbr_strength,
            Self::FoliageSpecularStrength => cfg.materials.foliage_specular_strength,
            Self::SkySaturation => vp.sky_saturation,
            Self::PhysicalIblScale => cfg.physical_ibl.intensity_scale,
            Self::NightSkyDetailScale => cfg.night_sky.detail_scale,
            Self::CloudDensity => cfg.clouds.density,
            Self::CloudSteps => cfg.clouds.steps as f32,
            Self::CloudShape => cfg.clouds.shape,
            Self::CloudErosion => cfg.clouds.erosion,
            Self::CloudWisp => cfg.clouds.wisp,
            Self::CloudSunColour => cfg.clouds.sun_colour,
            Self::CloudNightPull => cfg.clouds.night_pull,
            Self::CloudForward => cfg.clouds.forward,
            Self::CloudBackscatter => cfg.clouds.backscatter,
            Self::CloudSunGain => cfg.clouds.sun_gain,
            Self::CloudLevelWeight => cfg.clouds.level_weight,
            Self::CloudPowder => cfg.clouds.powder,
            Self::FogDensity => cfg.fog.density_scale,
            Self::FogPower => cfg.fog.power_scale,
            Self::PresetFogDensity => vp.fog_density,
            Self::DesertHazeScale => vp.haze_density,
            Self::AerialStrength => cfg.aerial.strength_scale,
            Self::AerialDomeMix => cfg.aerial.dome_mix_scale,
            Self::AerialLobe => cfg.aerial.lobe_scale,
            Self::HazeDensity => cfg.haze.density_scale,
            Self::HazeSunMix => cfg.haze.sun_mix,
            Self::HeatAmplitude => cfg.heat_haze.amplitude_scale,
            Self::HeatHorizShare => cfg.heat_haze.horizontal_share,
            Self::HeatFarStart => cfg.heat_haze.far_start,
            Self::HeatFarFull => cfg.heat_haze.far_full,
            Self::BendSamples => cfg.bend_sss.sample_multiplier as f32,
            Self::BendThickness => cfg.bend_sss.surface_thickness,
            Self::BendBilinear => cfg.bend_sss.bilinear_threshold,
            Self::BendContrast => cfg.bend_sss.shadow_contrast,
            Self::LightShadowMaxLights => cfg.light_shadows.max_lights as f32,
            Self::LightShadowDraws => cfg.light_shadows.draws_per_frame as f32,
            Self::AoStrength => cfg.ao.strength_scale,
            Self::AoRadius => cfg.ao.radius,
            Self::AoLamps => cfg.ao.lamps,
            Self::AoExponent => cfg.ao.exponent,
            Self::AoFadeStart => cfg.ao.fade_start,
            Self::AoFadeEnd => cfg.ao.fade_end,
            Self::SsgiStrength => cfg.ssgi.strength_scale,
            Self::SsgiRadius => cfg.ssgi.radius_scale,
            Self::SsrPbrStrength => cfg.ssr_pbr.strength,
            Self::SsrPbrMaxRoughness => cfg.ssr_pbr.max_roughness,
            Self::SsrPbrThickness => cfg.ssr_pbr.thickness,
            Self::SsrPbrEdgeFade => cfg.ssr_pbr.edge_fade,
            Self::WetnessAmount => cfg.wetness.wetness_amount,
            Self::WetnessPuddleCoverage => cfg.wetness.puddle_coverage,
            Self::WetnessRainRipples => cfg.wetness.rain_ripples,
            Self::WetnessPorosity => cfg.wetness.porosity_darkening,
            Self::WetnessPuddleRoughness => cfg.wetness.puddle_roughness,
            Self::WetnessWaterlineHeight => cfg.wetness.waterline_height,
            Self::SkinSssStrength => cfg.skin_sss.strength,
            Self::SkinSssRadiusMm => cfg.skin_sss.radius_mm,
            Self::SkinSssAlbedoDetail => cfg.skin_sss.albedo_detail,
            Self::SkinSssDepthFollow => cfg.skin_sss.depth_follow,
            Self::SkinSssNormalFollow => cfg.skin_sss.normal_follow,
            Self::SkinSssSpecProtect => cfg.skin_sss.spec_protect,
            Self::SkinSssWarmth => cfg.skin_sss.warmth,
            Self::FlIntensity => cfg.flashlight_deferred.intensity,
            Self::FlRange => cfg.flashlight_deferred.range,
            Self::FlOuterAngle => cfg.flashlight_deferred.outer_angle_deg,
            Self::FlInnerRatio => cfg.flashlight_deferred.inner_ratio,
            Self::FlFalloff => cfg.flashlight_deferred.falloff,
            Self::FlHotspotLimit => cfg.flashlight_deferred.hotspot_limit,
            Self::FlCookieStrength => cfg.flashlight_deferred.cookie_strength,
            Self::FlContactShadows => cfg.flashlight_deferred.contact_shadows,
            Self::FlVolumetric => cfg.flashlight_deferred.volumetric_intensity,
            Self::DistantLightsBrightness => cfg.distant_lights.brightness_scale,
            Self::DistantLightsShimmer => cfg.distant_lights.shimmer_scale,
            Self::DistantLightsHalo => cfg.distant_lights.halo_scale,
            Self::AirStrength => air.map_or(1.0, |a| a.0),
            Self::ShaftsScale => vp.shafts_strength,
            Self::ShaftsLength => cfg.shafts.length,
            Self::ShaftsSourceRadius => cfg.shafts.source_radius,
            Self::FidelityStage => vp.fidelity_stage as f32,
            Self::DaylightTint => vp.daylight_tint,
            Self::TonemapExposure => vp.exposure,
            Self::TonemapContrast => vp.contrast,
            Self::TonemapHighlights => vp.highlights,
            Self::TonemapTemperature => vp.temperature,
            Self::TonemapTint => vp.tint,
            Self::TonemapSaturation => vp.post_saturation,
            Self::LutStrength => vp.lut_strength,
            Self::Section(slot, field) => {
                let s = section_ref(vp, slot);
                match field {
                    SectionField::Saturation => s.saturation,
                    SectionField::Gamma => s.gamma,
                    SectionField::Gain => s.gain,
                    SectionField::Lift => s.lift,
                }
            }
            Self::BloomIntensity => vp.bloom_intensity,
            Self::BloomThreshold => vp.bloom_threshold,
            Self::BloomHalation => vp.bloom_halation,
            Self::PostBloomKnee => cfg.post_extra.bloom_knee_scale,
            Self::PostBrightPass => cfg.post_extra.bright_pass_scale,
            Self::PostSharpening => vp.sharpening,
            Self::PostWarmth => vp.warmth,
            Self::PostVignette => vp.vignette,
            Self::PostFilmGrain => vp.film_grain,
            Self::TaaCameraLocked => cfg.taa.camera_locked,
            Self::AdaptEvBias => vp.adapt_ev_bias,
            Self::AdaptSpeed => vp.adapt_speed,
            Self::WaterCausticStrength => cfg.water.caustic_strength,
            Self::WaterSkyReflect => cfg.water.sky_reflect_scale,
            Self::GrassDensityScale => cfg.grass.density_scale,
            Self::GrassMinSize => cfg.grass.min_size,
            Self::GrassWindScale => cfg.grass.wind_scale,
            Self::GrassFadeStartScale => cfg.grass.fade_start_scale,
            Self::GrassFadeRangeScale => cfg.grass.fade_range_scale,
            Self::GrassLodDistance => cfg.grass.lod_distance,
            Self::GrassThinStart => cfg.grass.thin_start,
            Self::GrassThinStrength => cfg.grass.thin_strength,
            Self::Lighting(period, field) => {
                let l = lighting_slot_ref(vp, period);
                match field {
                    LightingField::Sun => l.sun,
                    LightingField::Sky => l.sky,
                    LightingField::Ambient => l.ambient,
                    LightingField::Ao => l.ao,
                }
            }
            Self::DofAperture => cfg.depth_of_field.aperture,
            Self::DofFocalLength => cfg.depth_of_field.focal_length,
            Self::DofSensorSize => cfg.depth_of_field.sensor_size,
            Self::DofCropFactor => cfg.depth_of_field.crop_factor,
            Self::DofLensBreathing => cfg.depth_of_field.lens_breathing,
            Self::DofMaxBlur => cfg.depth_of_field.max_blur,
            Self::DofNearBlur => cfg.depth_of_field.near_blur,
            Self::DofFarBlur => cfg.depth_of_field.far_blur,
            Self::DofManualFocus => cfg.depth_of_field.manual_focus,
            Self::DofFocusSpeed => cfg.depth_of_field.focus_speed,
            Self::DofFocusDeadband => cfg.depth_of_field.focus_deadband,
            Self::DofBokehBlades => cfg.depth_of_field.bokeh_blades as f32,
            Self::DofBladeCurvature => cfg.depth_of_field.blade_curvature,
            Self::DofApertureRotation => cfg.depth_of_field.aperture_rotation,
            Self::DofAnamorphicSqueeze => cfg.depth_of_field.anamorphic_squeeze,
            Self::DofCatEye => cfg.depth_of_field.cat_eye,
            Self::DofPupilClipping => cfg.depth_of_field.pupil_clipping,
            Self::DofOpticalVignetting => cfg.depth_of_field.optical_vignetting,
            Self::DofBokehDistortion => cfg.depth_of_field.bokeh_distortion,
            Self::DofSphericalAberration => cfg.depth_of_field.spherical_aberration,
            Self::DofChromaticAberration => cfg.depth_of_field.chromatic_aberration,
            Self::DofOnionRing => cfg.depth_of_field.onion_ring,
            Self::DofBokehHighlight => cfg.depth_of_field.bokeh_highlight,
            Self::DofScatterThreshold => cfg.depth_of_field.scatter_threshold,
            Self::DofScatterIntensity => cfg.depth_of_field.scatter_intensity,
            Self::DofScatterMaxSprites => cfg.depth_of_field.scatter_max_sprites as f32,
            Self::DofDiffraction => cfg.depth_of_field.diffraction,
            Self::DofTemporalStability => cfg.depth_of_field.temporal_stability,
            Self::DofWeaponBlur => cfg.depth_of_field.weapon_blur,
            Self::DofAdsApertureScale => cfg.depth_of_field.ads_aperture_scale,
            Self::DofAdsWeaponBlur => cfg.depth_of_field.ads_weapon_blur,
            Self::DofAdsClearRadius => cfg.depth_of_field.ads_clear_radius,
            Self::DofPipBoyBlur => cfg.depth_of_field.pipboy_blur,
            Self::DofPipBoyFocus => cfg.depth_of_field.pipboy_focus,
            Self::DofDialogueAperture => cfg.depth_of_field.dialogue_aperture,
            Self::DofDistantStart => cfg.depth_of_field.distant_blur_start,
            Self::DofDistantEnd => cfg.depth_of_field.distant_blur_end,
            Self::DofDistantStrength => cfg.depth_of_field.distant_blur_strength,
            Self::CloudCirrusScale => cfg.clouds.cirrus_scale,
            Self::PcssSunSoftness => cfg.light_shadows.pcss_softness,
            Self::AirLocalStrength => cfg.air_local.strength_scale,
            Self::TerrainPomShadowStrength => cfg.terrain.pom_shadow_strength,
            Self::TerrainParallaxDepth => 1.0,
            Self::TerrainParallaxContrast => 0.0,
            Self::AuthoredSsrReach => REACH_DEFAULT,
            Self::SunNoonElevation => cfg.physical_celestial.sun_noon_elevation_deg,
            Self::SunAzimuthOffset => cfg.physical_celestial.sun_azimuth_offset_deg,
            Self::PhysSunStrength => cfg.physical_celestial.physical_sun_strength,
            Self::PhysSunAmbientBalance => cfg.physical_celestial.physical_sun_ambient_balance,
            Self::PhysMoonStrength => cfg.physical_celestial.physical_moon_strength,
            Self::PhysMoonAmbientBalance => cfg.physical_celestial.physical_moon_ambient_balance,
            Self::PhysMoonSkyGlow => cfg.physical_celestial.physical_moon_sky_glow,
            Self::MoonBrightness => cfg.physical_celestial.moon_brightness,
            Self::StarStrength => cfg.physical_celestial.star_strength,
            Self::StarTwinkleScale => cfg.physical_celestial.star_twinkle_scale,
            Self::EnvGameHour => 12.0,
        }
    }

    fn write(self, cfg: &mut config::ShaderConfig, air: Option<&mut AirStrengthSetting>, val: f32) {
        let (lo, hi, _, int_only) = self.bounds();
        let clamped = if int_only { val.round().clamp(lo, hi) } else { val.clamp(lo, hi) };
        let vp = &mut cfg.visual_preset;
        match self {
            Self::SkyBrightness => cfg.sky.brightness = clamped,
            Self::SunSkyContrast => cfg.sky.sun_sky_contrast = clamped,
            Self::CloudShadowStrength => cfg.clouds.shadow_strength = clamped,
            Self::MicroShadowStrength => cfg.skylighting.micro_shadow_strength = clamped,
            Self::SkylightStrength => cfg.skylighting.strength = clamped,
            Self::SkylightMinFloor => cfg.skylighting.min_sky_floor = clamped,
            Self::SkylightRainOcclusion => cfg.skylighting.rain_occlusion_strength = clamped,
            Self::NormalReliefStrength => cfg.materials.normal_relief_strength = clamped,
            Self::CavityStrength => cfg.materials.cavity_strength = clamped,
            Self::WorldPbrStrength => cfg.materials.world_pbr_strength = clamped,
            Self::FoliageSpecularStrength => cfg.materials.foliage_specular_strength = clamped,
            Self::PhysicalIblScale => cfg.physical_ibl.intensity_scale = clamped,
            Self::NightSkyDetailScale => cfg.night_sky.detail_scale = clamped,
            Self::CloudDensity => cfg.clouds.density = clamped,
            Self::CloudSteps => cfg.clouds.steps = clamped as u32,
            Self::CloudShape => cfg.clouds.shape = clamped,
            Self::CloudErosion => cfg.clouds.erosion = clamped,
            Self::CloudWisp => cfg.clouds.wisp = clamped,
            Self::CloudSunColour => cfg.clouds.sun_colour = clamped,
            Self::CloudNightPull => cfg.clouds.night_pull = clamped,
            Self::CloudForward => cfg.clouds.forward = clamped,
            Self::CloudBackscatter => cfg.clouds.backscatter = clamped,
            Self::CloudSunGain => cfg.clouds.sun_gain = clamped,
            Self::CloudLevelWeight => cfg.clouds.level_weight = clamped,
            Self::CloudPowder => cfg.clouds.powder = clamped,
            Self::FogDensity => cfg.fog.density_scale = clamped,
            Self::FogPower => cfg.fog.power_scale = clamped,
            Self::AerialStrength => cfg.aerial.strength_scale = clamped,
            Self::AerialDomeMix => cfg.aerial.dome_mix_scale = clamped,
            Self::AerialLobe => cfg.aerial.lobe_scale = clamped,
            Self::HazeDensity => cfg.haze.density_scale = clamped,
            Self::HazeSunMix => cfg.haze.sun_mix = clamped,
            Self::HeatAmplitude => cfg.heat_haze.amplitude_scale = clamped,
            Self::HeatHorizShare => cfg.heat_haze.horizontal_share = clamped,
            Self::HeatFarStart => {
                cfg.heat_haze.far_start = clamped;
                cfg.heat_haze.far_full = cfg.heat_haze.far_full.max(clamped + 1000.0).min(HEAT_FAR_FULL_RANGE.1);
            }
            Self::HeatFarFull => {
                cfg.heat_haze.far_full = clamped;
                if cfg.heat_haze.far_start > clamped - 1000.0 {
                    cfg.heat_haze.far_start = (clamped - 1000.0).max(HEAT_FAR_START_RANGE.0);
                }
            }
            Self::BendSamples => cfg.bend_sss.sample_multiplier = clamped as u32,
            Self::BendThickness => cfg.bend_sss.surface_thickness = clamped,
            Self::BendBilinear => cfg.bend_sss.bilinear_threshold = clamped,
            Self::BendContrast => cfg.bend_sss.shadow_contrast = clamped,
            Self::LightShadowMaxLights => cfg.light_shadows.max_lights = clamped as u32,
            Self::LightShadowDraws => cfg.light_shadows.draws_per_frame = clamped as u32,
            Self::AoStrength => cfg.ao.strength_scale = clamped,
            Self::AoRadius => cfg.ao.radius = clamped,
            Self::AoLamps => cfg.ao.lamps = clamped,
            Self::AoExponent => cfg.ao.exponent = clamped,
            Self::AoFadeStart => {
                cfg.ao.fade_start = clamped;
                cfg.ao.fade_end = cfg.ao.fade_end.max(clamped + 500.0).min(AO_FADE_END_RANGE.1);
            }
            Self::AoFadeEnd => {
                cfg.ao.fade_end = clamped;
                if cfg.ao.fade_start > clamped - 500.0 {
                    cfg.ao.fade_start = (clamped - 500.0).max(AO_FADE_START_RANGE.0);
                }
            }
            Self::SsgiStrength => cfg.ssgi.strength_scale = clamped,
            Self::SsgiRadius => cfg.ssgi.radius_scale = clamped,
            Self::SsrPbrStrength => cfg.ssr_pbr.strength = clamped,
            Self::SsrPbrMaxRoughness => cfg.ssr_pbr.max_roughness = clamped,
            Self::SsrPbrThickness => cfg.ssr_pbr.thickness = clamped,
            Self::SsrPbrEdgeFade => cfg.ssr_pbr.edge_fade = clamped,
            Self::WetnessAmount => cfg.wetness.wetness_amount = clamped,
            Self::WetnessPuddleCoverage => cfg.wetness.puddle_coverage = clamped,
            Self::WetnessRainRipples => cfg.wetness.rain_ripples = clamped,
            Self::WetnessPorosity => cfg.wetness.porosity_darkening = clamped,
            Self::WetnessPuddleRoughness => cfg.wetness.puddle_roughness = clamped,
            Self::WetnessWaterlineHeight => cfg.wetness.waterline_height = clamped,
            Self::SkinSssStrength => cfg.skin_sss.strength = clamped,
            Self::SkinSssRadiusMm => cfg.skin_sss.radius_mm = clamped,
            Self::SkinSssAlbedoDetail => cfg.skin_sss.albedo_detail = clamped,
            Self::SkinSssDepthFollow => cfg.skin_sss.depth_follow = clamped,
            Self::SkinSssNormalFollow => cfg.skin_sss.normal_follow = clamped,
            Self::SkinSssSpecProtect => cfg.skin_sss.spec_protect = clamped,
            Self::SkinSssWarmth => cfg.skin_sss.warmth = clamped,
            Self::FlIntensity => cfg.flashlight_deferred.intensity = clamped,
            Self::FlRange => cfg.flashlight_deferred.range = clamped,
            Self::FlOuterAngle => cfg.flashlight_deferred.outer_angle_deg = clamped,
            Self::FlInnerRatio => cfg.flashlight_deferred.inner_ratio = clamped,
            Self::FlFalloff => cfg.flashlight_deferred.falloff = clamped,
            Self::FlHotspotLimit => cfg.flashlight_deferred.hotspot_limit = clamped,
            Self::FlCookieStrength => cfg.flashlight_deferred.cookie_strength = clamped,
            Self::FlContactShadows => cfg.flashlight_deferred.contact_shadows = clamped,
            Self::FlVolumetric => cfg.flashlight_deferred.volumetric_intensity = clamped,
            Self::DistantLightsBrightness => cfg.distant_lights.brightness_scale = clamped,
            Self::DistantLightsShimmer => cfg.distant_lights.shimmer_scale = clamped,
            Self::DistantLightsHalo => cfg.distant_lights.halo_scale = clamped,
            Self::AirStrength => {
                if let Some(a) = air {
                    a.0 = clamped;
                }
            }
            Self::ShaftsLength => cfg.shafts.length = clamped,
            Self::ShaftsSourceRadius => cfg.shafts.source_radius = clamped,
            Self::SkySaturation => {
                vp.enabled = true;
                vp.sky_saturation = clamped;
            }
            Self::PresetFogDensity => {
                vp.enabled = true;
                vp.fog_density = clamped;
            }
            Self::DesertHazeScale => {
                vp.enabled = true;
                vp.haze_density = clamped;
            }
            Self::ShaftsScale => {
                vp.enabled = true;
                vp.shafts_strength = clamped;
            }
            Self::FidelityStage => {
                vp.enabled = true;
                vp.fidelity_stage = clamped.round() as u32;
            }
            Self::DaylightTint => {
                vp.enabled = true;
                vp.daylight_tint = clamped;
            }
            Self::TonemapExposure => {
                vp.enabled = true;
                vp.exposure = clamped;
            }
            Self::TonemapContrast => {
                vp.enabled = true;
                vp.contrast = clamped;
            }
            Self::TonemapHighlights => {
                vp.enabled = true;
                vp.highlights = clamped;
            }
            Self::TonemapTemperature => {
                vp.enabled = true;
                vp.temperature = clamped;
            }
            Self::TonemapTint => {
                vp.enabled = true;
                vp.tint = clamped;
            }
            Self::TonemapSaturation => {
                vp.enabled = true;
                vp.post_saturation = clamped;
            }
            Self::LutStrength => {
                vp.enabled = true;
                vp.lut_strength = clamped;
            }
            Self::Section(slot, field) => {
                vp.enabled = true;
                let s = section_mut(vp, slot);
                match field {
                    SectionField::Saturation => s.saturation = clamped,
                    SectionField::Gamma => s.gamma = clamped,
                    SectionField::Gain => s.gain = clamped,
                    SectionField::Lift => s.lift = clamped,
                }
            }
            Self::BloomIntensity => {
                vp.enabled = true;
                vp.bloom_intensity = clamped;
            }
            Self::BloomThreshold => {
                vp.enabled = true;
                vp.bloom_threshold = clamped;
            }
            Self::BloomHalation => {
                vp.enabled = true;
                vp.bloom_halation = clamped;
            }
            Self::PostBloomKnee => cfg.post_extra.bloom_knee_scale = clamped,
            Self::PostBrightPass => cfg.post_extra.bright_pass_scale = clamped,
            Self::PostSharpening => {
                vp.enabled = true;
                vp.sharpening = clamped;
            }
            Self::PostWarmth => {
                vp.enabled = true;
                vp.warmth = clamped;
            }
            Self::PostVignette => {
                vp.enabled = true;
                vp.vignette = clamped;
            }
            Self::PostFilmGrain => {
                vp.enabled = true;
                vp.film_grain = clamped;
            }
            Self::TaaCameraLocked => cfg.taa.camera_locked = clamped,
            Self::AdaptEvBias => {
                vp.enabled = true;
                vp.adapt_ev_bias = clamped;
            }
            Self::AdaptSpeed => {
                vp.enabled = true;
                vp.adapt_speed = clamped;
            }
            Self::WaterCausticStrength => cfg.water.caustic_strength = clamped,
            Self::WaterSkyReflect => cfg.water.sky_reflect_scale = clamped,
            Self::GrassDensityScale => cfg.grass.density_scale = clamped,
            Self::GrassMinSize => cfg.grass.min_size = clamped,
            Self::GrassWindScale => cfg.grass.wind_scale = clamped,
            Self::GrassFadeStartScale => cfg.grass.fade_start_scale = clamped,
            Self::GrassFadeRangeScale => cfg.grass.fade_range_scale = clamped,
            Self::GrassLodDistance => cfg.grass.lod_distance = clamped,
            Self::GrassThinStart => cfg.grass.thin_start = clamped,
            Self::GrassThinStrength => cfg.grass.thin_strength = clamped,
            Self::Lighting(period, field) => {
                vp.enabled = true;
                let l = lighting_slot_mut(vp, period);
                match field {
                    LightingField::Sun => l.sun = clamped,
                    LightingField::Sky => l.sky = clamped,
                    LightingField::Ambient => l.ambient = clamped,
                    LightingField::Ao => l.ao = clamped,
                }
            }
            Self::DofAperture => cfg.depth_of_field.aperture = clamped,
            Self::DofFocalLength => cfg.depth_of_field.focal_length = clamped,
            Self::DofSensorSize => cfg.depth_of_field.sensor_size = clamped,
            Self::DofCropFactor => cfg.depth_of_field.crop_factor = clamped,
            Self::DofLensBreathing => cfg.depth_of_field.lens_breathing = clamped,
            Self::DofMaxBlur => cfg.depth_of_field.max_blur = clamped,
            Self::DofNearBlur => cfg.depth_of_field.near_blur = clamped,
            Self::DofFarBlur => cfg.depth_of_field.far_blur = clamped,
            Self::DofManualFocus => cfg.depth_of_field.manual_focus = clamped,
            Self::DofFocusSpeed => cfg.depth_of_field.focus_speed = clamped,
            Self::DofFocusDeadband => cfg.depth_of_field.focus_deadband = clamped,
            Self::DofBokehBlades => {
                let b = clamped as u32;
                cfg.depth_of_field.bokeh_blades = if b < 5 { 0 } else { b.min(9) };
            }
            Self::DofBladeCurvature => cfg.depth_of_field.blade_curvature = clamped,
            Self::DofApertureRotation => cfg.depth_of_field.aperture_rotation = clamped,
            Self::DofAnamorphicSqueeze => cfg.depth_of_field.anamorphic_squeeze = clamped,
            Self::DofCatEye => cfg.depth_of_field.cat_eye = clamped,
            Self::DofPupilClipping => cfg.depth_of_field.pupil_clipping = clamped,
            Self::DofOpticalVignetting => cfg.depth_of_field.optical_vignetting = clamped,
            Self::DofBokehDistortion => cfg.depth_of_field.bokeh_distortion = clamped,
            Self::DofSphericalAberration => cfg.depth_of_field.spherical_aberration = clamped,
            Self::DofChromaticAberration => cfg.depth_of_field.chromatic_aberration = clamped,
            Self::DofOnionRing => cfg.depth_of_field.onion_ring = clamped,
            Self::DofBokehHighlight => cfg.depth_of_field.bokeh_highlight = clamped,
            Self::DofScatterThreshold => cfg.depth_of_field.scatter_threshold = clamped,
            Self::DofScatterIntensity => cfg.depth_of_field.scatter_intensity = clamped,
            Self::DofScatterMaxSprites => cfg.depth_of_field.scatter_max_sprites = clamped as u32,
            Self::DofDiffraction => cfg.depth_of_field.diffraction = clamped,
            Self::DofTemporalStability => cfg.depth_of_field.temporal_stability = clamped,
            Self::DofWeaponBlur => cfg.depth_of_field.weapon_blur = clamped,
            Self::DofAdsApertureScale => cfg.depth_of_field.ads_aperture_scale = clamped,
            Self::DofAdsWeaponBlur => cfg.depth_of_field.ads_weapon_blur = clamped,
            Self::DofAdsClearRadius => cfg.depth_of_field.ads_clear_radius = clamped,
            Self::DofPipBoyBlur => cfg.depth_of_field.pipboy_blur = clamped,
            Self::DofPipBoyFocus => cfg.depth_of_field.pipboy_focus = clamped,
            Self::DofDialogueAperture => cfg.depth_of_field.dialogue_aperture = clamped,
            Self::DofDistantStart => {
                cfg.depth_of_field.distant_blur_start = clamped;
                cfg.depth_of_field.distant_blur_end = cfg
                    .depth_of_field
                    .distant_blur_end
                    .max(clamped + 1000.0)
                    .min(DOF_DISTANT_END_RANGE.1);
            }
            Self::DofDistantEnd => {
                cfg.depth_of_field.distant_blur_end = clamped;
                if cfg.depth_of_field.distant_blur_start > clamped - 1000.0 {
                    cfg.depth_of_field.distant_blur_start =
                        (clamped - 1000.0).max(DOF_DISTANT_START_RANGE.0);
                }
            }
            Self::DofDistantStrength => cfg.depth_of_field.distant_blur_strength = clamped,
            Self::CloudCirrusScale => cfg.clouds.cirrus_scale = clamped,
            Self::PcssSunSoftness => cfg.light_shadows.pcss_softness = clamped,
            Self::AirLocalStrength => cfg.air_local.strength_scale = clamped,
            Self::TerrainPomShadowStrength => cfg.terrain.pom_shadow_strength = clamped,
            Self::TerrainParallaxDepth | Self::TerrainParallaxContrast | Self::AuthoredSsrReach => {}
            Self::SunNoonElevation => cfg.physical_celestial.sun_noon_elevation_deg = clamped,
            Self::SunAzimuthOffset => cfg.physical_celestial.sun_azimuth_offset_deg = clamped,
            Self::PhysSunStrength => cfg.physical_celestial.physical_sun_strength = clamped,
            Self::PhysSunAmbientBalance => cfg.physical_celestial.physical_sun_ambient_balance = clamped,
            Self::PhysMoonStrength => cfg.physical_celestial.physical_moon_strength = clamped,
            Self::PhysMoonAmbientBalance => cfg.physical_celestial.physical_moon_ambient_balance = clamped,
            Self::PhysMoonSkyGlow => cfg.physical_celestial.physical_moon_sky_glow = clamped,
            Self::MoonBrightness => cfg.physical_celestial.moon_brightness = clamped,
            Self::StarStrength => cfg.physical_celestial.star_strength = clamped,
            Self::StarTwinkleScale => cfg.physical_celestial.star_twinkle_scale = clamped,
            Self::EnvGameHour => {}
        }
    }

    fn step_value(self, cur: f32, dir: i8) -> f32 {
        match self {
            Self::DofBokehBlades => {
                if dir > 0 && cur < 4.5 {
                    5.0
                } else if dir < 0 && cur <= 5.5 {
                    0.0
                } else {
                    (cur + dir as f32).clamp(0.0, 9.0)
                }
            }
            _ => {
                let (_, _, step, _) = self.bounds();
                cur + (dir as f32) * step
            }
        }
    }

    fn is_visual_preset(self) -> bool {
        matches!(
            self,
            Self::SkySaturation
                | Self::PresetFogDensity
                | Self::DesertHazeScale
                | Self::ShaftsScale
                | Self::FidelityStage
                | Self::DaylightTint
                | Self::TonemapExposure
                | Self::TonemapContrast
                | Self::TonemapHighlights
                | Self::TonemapTemperature
                | Self::TonemapTint
                | Self::TonemapSaturation
                | Self::LutStrength
                | Self::Section(_, _)
                | Self::BloomIntensity
                | Self::BloomThreshold
                | Self::BloomHalation
                | Self::PostSharpening
                | Self::PostWarmth
                | Self::PostVignette
                | Self::PostFilmGrain
                | Self::AdaptEvBias
                | Self::AdaptSpeed
                | Self::Lighting(_, _)
        )
    }

    fn is_dirty(self, cfg: &config::ShaderConfig, snap: &config::ShaderConfig) -> bool {
        if matches!(
            self,
            Self::AirStrength
                | Self::EnvGameHour
                | Self::TerrainParallaxDepth
                | Self::TerrainParallaxContrast
                | Self::AuthoredSsrReach
        ) {
            return false;
        }
        (self.read(cfg, None) - self.read(snap, None)).abs() > 1e-4
    }

    fn revert_from(self, cfg: &mut config::ShaderConfig, snap: &config::ShaderConfig) {
        if matches!(
            self,
            Self::AirStrength
                | Self::EnvGameHour
                | Self::TerrainParallaxDepth
                | Self::TerrainParallaxContrast
                | Self::AuthoredSsrReach
        ) {
            return;
        }
        let prev = self.read(snap, None);
        let was_enabled = cfg.visual_preset.enabled;
        self.write(cfg, None, prev);
        cfg.visual_preset.enabled = was_enabled;
    }

    fn format(self, v: f32) -> String {
        match self {
            Self::EnvGameHour => {
                let total_min = (v.clamp(0.0, 23.999) * 60.0).round() as u32;
                format!("{:02}:{:02}", (total_min / 60) % 24, total_min % 60)
            }
            Self::FidelityStage => ["Off", "Light", "+ Bounce", "+ Surfaces"][v.round().clamp(0.0, 3.0) as usize].into(),
            Self::CloudSteps => format!("{:.0}", v.round()),
            Self::LightShadowMaxLights | Self::LightShadowDraws => {
                let n = v.round() as u32;
                if n == 0 { "Preset".into() } else { format!("{n}") }
            }
            Self::AoRadius | Self::AoFadeStart | Self::AoFadeEnd | Self::HeatFarStart | Self::HeatFarFull | Self::TaaCameraLocked => format!("{v:.0}"),
            Self::BendSamples => format!("{:.0}x", v.round()),
            Self::BendThickness
            | Self::TonemapTemperature
            | Self::TonemapTint
            | Self::Section(_, SectionField::Lift) => format!("{v:+.3}"),
            Self::AirStrength | Self::TerrainParallaxDepth | Self::TerrainParallaxContrast => {
                format!("{:.0}%", v * 100.0)
            }
            Self::AuthoredSsrReach => format!("{v:.2}"),
            Self::TonemapExposure | Self::AdaptEvBias => format!("{v:+.2} EV"),
            Self::LutStrength => format!("{:.0}%", v * 100.0),
            Self::BloomThreshold | Self::PostWarmth => format!("{v:+.2}"),
            Self::DofAperture | Self::DofDialogueAperture => format!("f/{v:.1}"),
            Self::DofFocalLength | Self::DofSensorSize => format!("{v:.0} mm"),
            Self::DofMaxBlur => format!("{v:.0} px"),
            Self::DofBokehBlades => {
                let b = v.round() as u32;
                if b < 5 { "Circle".into() } else { format!("{b} blades") }
            }
            Self::DofApertureRotation => format!("{v:+.0} deg"),
            Self::DofManualFocus => if v < 0.05 { "Auto".into() } else { format!("{v:.1} m") },
            Self::DofPipBoyFocus => format!("{v:.2} m"),
            Self::DofFocusDeadband => format!("{v:.3}"),
            Self::DofScatterMaxSprites => format!("{:.0}", v.round()),
            Self::DofDistantStart | Self::DofDistantEnd => format!("{v:.0}"),
            Self::GrassDensityScale | Self::GrassThinStrength => format!("{:.0}%", v * 100.0),
            Self::GrassMinSize | Self::GrassLodDistance | Self::GrassThinStart | Self::WetnessWaterlineHeight | Self::FlRange => format!("{:.0}", v.round()),
            Self::SkinSssRadiusMm => format!("{v:.1} mm"),
            Self::FlOuterAngle | Self::SunNoonElevation => format!("{v:.0} deg"),
            Self::SunAzimuthOffset => format!("{v:+.0} deg"),
            _ => format!("{v:.2}"),
        }
    }
}

#[derive(Component, Clone, Copy)]
pub(super) struct SliderTrack(SliderKey);
#[derive(Component, Clone, Copy)]
pub(super) struct SliderStep {
    key: SliderKey,
    dir: i8,
}
#[derive(Component, Clone, Copy)]
pub(super) struct SliderRevert(SliderKey);

#[derive(Clone, Copy, PartialEq, Eq)]
struct GbufferStatusSnapshot {
    vram: (u64, u32, u32, u32),
    live: Option<SurfaceBufferLiveConsumers>,
    reflect_running: bool,
}

#[derive(Default)]
pub(super) struct UiStructure {
    spawned: bool,
    last_page: Option<PageId>,
    last_search: String,
    last_collapsed: [bool; 5],
    last_open: bool,
    last_skin: String,
    last_scale: f32,
    last_dropdown: Option<MenuDrop>,
    last_dirty_mask: u32,
    last_debug_view_active: bool,
    last_grass_status: Option<(bool, usize, usize, usize, usize)>,
    last_gbuffer_status: Option<GbufferStatusSnapshot>,
}

#[derive(Clone, Copy)]
struct Metrics {
    scale: f32,
    font_px: f32,
    track_h: f32,
    track_w: f32,
    knob_d: f32,
}

impl Metrics {
    fn from_scale(scale: f32) -> Self {
        let s = scale.clamp(TEXT_SCALE_RANGE.0, TEXT_SCALE_RANGE.1);
        let font_px = 13.0 * s;
        let line_h = font_px + 8.0;
        let track_h = (line_h * 0.72).round().max(13.0);
        let track_w = (track_h * 1.85).round();
        let knob_d = (track_h - 4.0).max(8.0);
        Self { scale: s, font_px, track_h, track_w, knob_d }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update_overlay_ui(
    mut commands: Commands,
    mut state: ResMut<ShaderOverlayState>,
    mut cache: Local<UiStructure>,
    env: (
        Option<Res<ShaderOverlayFont>>,
        Option<Res<Time<Real>>>,
        Option<Res<ButtonInput<MouseButton>>>,
        Query<&Window, With<PrimaryWindow>>,
    ),
    mut game_res: (
        Option<ResMut<Graphics>>,
        Option<ResMut<AirStrengthSetting>>,
        Option<ResMut<TonePresets>>,
        Option<ResMut<SkyState>>,
        Option<ResMut<MsaaSetting>>,
        Option<ResMut<KeptQuality>>,
        Option<ResMut<LightShadows>>,
        Option<ResMut<EnvironmentControl>>,
        Option<Res<ProfilerSnapshot>>,
        Option<ResMut<crate::grass::GrassConfig>>,
        Option<Res<PerformanceShadows>>,
        Option<Res<crate::grass_gpu::GrassGpuState>>,
        Option<Res<bevy::light::DirectionalLightShadowMap>>,
    ),
    mut extra_res: (
        Option<ResMut<CloudHeightSetting>>,
        Option<ResMut<ReflectionReach>>,
        Option<ResMut<TerrainParallaxDepth>>,
        Option<ResMut<TerrainParallaxContrast>>,
        Option<Res<SurfaceBufferLiveConsumers>>,
    ),
    mut wheel: MessageReader<MouseWheel>,
    hosts: (
        Query<Entity, With<OverlayRoot>>,
        Query<Entity, With<SidebarHost>>,
        Query<Entity, With<ContentHost>>,
        Query<(Entity, Option<&RelativeCursorPosition>), With<DropdownHost>>,
        Query<&Children>,
    ),
    interactions: (
        Query<(&PointerState, &TopButton), Changed<PointerState>>,
        Query<(&PointerState, &SkinSelect), Changed<PointerState>>,
        Query<(&PointerState, &FolderToggle), Changed<PointerState>>,
        Query<(&PointerState, &PageSelect), Changed<PointerState>>,
        Query<(&PointerState, &ToggleButton), Changed<PointerState>>,
        Query<(&PointerState, &ChoiceStep), Changed<PointerState>>,
        Query<(&PointerState, &SliderStep), Changed<PointerState>>,
        Query<(&PointerState, &SliderRevert), Changed<PointerState>>,
        Query<(&PointerState, &RelativeCursorPosition, &SliderTrack)>,
        Query<(&PointerState, &DragHandle)>,
    ),
    mut visual: (
        Query<(&OverlayNode, &mut Node)>,
        Query<(&OverlayText, &mut Text, &mut TextFont, &mut TextColor)>,
        Query<(&OverlayPaint, &mut BackgroundColor, &mut BorderColor)>,
        Query<(&OverlayVis, &mut Visibility)>,
        Query<(&OverlayScroll, &mut ScrollPosition, Option<&PointerState>)>,
    ),
) {
    if !state.open {
        wheel.clear();
        for (kind, mut vis) in &mut visual.3 {
            if *kind == OverlayVis::Root && *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        cache.last_open = false;
        return;
    }

    let font_handle = env.0.as_ref().and_then(|f| f.0.clone());
    let dt = env.1.as_ref().map_or(1.0 / 60.0, |t| t.delta_secs()).clamp(0.0, 0.1);
    let skin_or_scale_changed = cache.spawned
        && (cache.last_skin != state.config.style.skin
            || (cache.last_scale - state.config.style.text_scale).abs() > 1e-4);

    if skin_or_scale_changed {
        for e in &hosts.0 {
            commands.entity(e).despawn();
        }
        cache.spawned = false;
        cache.last_open = false;
        cache.last_dropdown = None;
    }

    let pal = state.palette();
    let metrics = Metrics::from_scale(state.config.style.text_scale);

    if !cache.spawned {
        spawn_overlay_shell(&mut commands, &state, &pal, &metrics, font_handle.clone());
        cache.spawned = true;
        cache.last_skin = state.config.style.skin.clone();
        cache.last_scale = state.config.style.text_scale;
        cache.last_page = None;
        cache.last_search.clear();
        cache.last_open = false;
        cache.last_dropdown = None;
        // Deferred commands flush at frame end: wait one frame before populating child hosts.
        return;
    }

    // Show overlay root (dropdown visibility handled below).
    for (kind, mut vis) in &mut visual.3 {
        match *kind {
            OverlayVis::Root => {
                if *vis != Visibility::Inherited {
                    *vis = Visibility::Inherited;
                }
            }
            OverlayVis::Dropdown => {
                let want = if state.open_dropdown.is_some() { Visibility::Inherited } else { Visibility::Hidden };
                if *vis != want {
                    *vis = want;
                }
            }
            OverlayVis::UnsavedTop | OverlayVis::UnsavedStatus => {
                let want = if state.dirty() { Visibility::Inherited } else { Visibility::Hidden };
                if *vis != want {
                    *vis = want;
                }
            }
            OverlayVis::ClearSearch => {
                let want = if state.search.is_empty() { Visibility::Hidden } else { Visibility::Inherited };
                if *vis != want {
                    *vis = want;
                }
            }
            OverlayVis::SliderReset(skey) => {
                let want = if skey.is_dirty(&state.config, &state.session_snapshot) {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                if *vis != want {
                    *vis = want;
                }
            }
        }
    }

    // 1. Handle window/splitter drag gestures (titlebar move, splitter width, corner resize).
    let (viewport_w, viewport_h, cursor_pos) = env
        .3
        .iter()
        .next()
        .map(|w| (w.width().max(640.0), w.height().max(400.0), w.cursor_position()))
        .unwrap_or((1920.0, 1080.0, None));
    let left_held = env.2.as_ref().is_some_and(|m| m.pressed(MouseButton::Left));
    let left_just_pressed = env.2.as_ref().is_some_and(|m| m.just_pressed(MouseButton::Left));

    let mut hovered_splitter = false;
    let mut hovered_grip = false;
    for (p, DragHandle(kind)) in &interactions.9 {
        if *p == PointerState::Hovered || *p == PointerState::Pressed {
            match kind {
                DragKind::Splitter => hovered_splitter = true,
                DragKind::ResizeGrip => hovered_grip = true,
                DragKind::TitleBar => {}
            }
        }
        if *p == PointerState::Pressed && state.drag == DragMode::None {
            if let Some(cp) = cursor_pos {
                state.open_dropdown = None;
                state.search_focused = false;
                state.export_name_focused = false;
                state.drag = match kind {
                    DragKind::TitleBar => DragMode::MoveWindow {
                        grab_dx: cp.x - state.win_x,
                        grab_dy: cp.y - state.win_y,
                    },
                    DragKind::Splitter => DragMode::SplitSidebar {
                        start_w: state.config.style.sidebar_width,
                        start_cursor_x: cp.x,
                    },
                    DragKind::ResizeGrip => DragMode::ResizeWindow {
                        start_w: state.win_w,
                        start_h: state.win_h,
                        start_cursor: cp,
                    },
                };
            }
        }
    }

    if !left_held {
        state.drag = DragMode::None;
    } else if let Some(cp) = cursor_pos {
        match state.drag {
            DragMode::MoveWindow { grab_dx, grab_dy } => {
                state.win_x = (cp.x - grab_dx).clamp(0.0, (viewport_w - 240.0).max(0.0));
                state.win_y = (cp.y - grab_dy).clamp(0.0, (viewport_h - 120.0).max(0.0));
            }
            DragMode::SplitSidebar { start_w, start_cursor_x } => {
                let max_w = (state.win_w - 240.0).min(SIDEBAR_WIDTH_RANGE.1).max(SIDEBAR_WIDTH_RANGE.0);
                state.config.style.sidebar_width =
                    (start_w + (cp.x - start_cursor_x)).clamp(SIDEBAR_WIDTH_RANGE.0, max_w);
            }
            DragMode::ResizeWindow { start_w, start_h, start_cursor } => {
                state.win_w = (start_w + (cp.x - start_cursor.x)).clamp(500.0, (viewport_w - 24.0).max(500.0));
                state.win_h = (start_h + (cp.y - start_cursor.y)).clamp(300.0, (viewport_h - 24.0).max(300.0));
            }
            DragMode::None => {}
        }
    }

    // Clamp window & sidebar dimensions against the current viewport every frame so
    // shrinking the game window never pushes the overlay or resize grip off-screen.
    let max_win_w = (viewport_w - 24.0).max(500.0);
    let max_win_h = (viewport_h - 24.0).max(300.0);
    state.win_w = state.win_w.clamp(500.0, max_win_w);
    state.win_h = state.win_h.clamp(300.0, max_win_h);
    state.win_x = state.win_x.clamp(0.0, (viewport_w - state.win_w).max(0.0));
    state.win_y = state.win_y.clamp(0.0, (viewport_h - state.win_h).max(0.0));
    let max_sb_w = (state.win_w - 240.0).min(SIDEBAR_WIDTH_RANGE.1).max(SIDEBAR_WIDTH_RANGE.0);
    state.config.style.sidebar_width = state.config.style.sidebar_width.clamp(SIDEBAR_WIDTH_RANGE.0, max_sb_w);

    // 2. Menu / top bar / dropdown actions.
    let mut clicked_menu_tab = false;
    for (p, TopButton(act)) in &interactions.0 {
        if *p != PointerState::Pressed {
            continue;
        }
        match act {
            TopAction::Save => {
                let save_cfg = state.config_for_save();
                match config::save_to_disk(&save_cfg) {
                    Ok(_) => {
                        state.saved_config = save_cfg;
                        if state.ini_dirty {
                            commands.queue(|w: &mut World| nvf_play::settings::save_if_present(w));
                            state.ini_dirty = false;
                            state.status_line = "Saved ShaderSettings.toml & NVForever.ini".into();
                        } else {
                            state.status_line = "Saved ShaderSettings.toml".into();
                        }
                        state.open_dropdown = None;
                    }
                    Err(e) => state.status_line = format!("Save failed: {e}"),
                }
            }
            TopAction::Reload => {
                let (cfg, found, err) = config::load_from_disk();
                if let Some(e) = err {
                    state.status_line = e;
                } else {
                    state.config = cfg.clone();
                    state.saved_config = cfg.clone();
                    state.session_snapshot = cfg;
                    state.snapshot_taken = state.open;
                    state.synced_initial_preset = false;
                    state.env_bend_debug_override = false;
                    state.status_line = if found {
                        "Reloaded ShaderSettings.toml".into()
                    } else {
                        "No ShaderSettings.toml yet; loaded defaults".into()
                    };
                }
                state.open_dropdown = None;
            }
            TopAction::ExportPreset => {
                state.search_focused = false;
                state.export_name_focused = false;
                if let Some(ref mut tp) = game_res.2 {
                    let mut preset = state.config.visual_preset.to_tone_preset();
                    let trimmed = state.export_name.trim();
                    if !trimmed.is_empty() {
                        preset.name = trimmed.to_string();
                    }
                    match tp.save_preset_file(&preset) {
                        Ok(path) => {
                            state.config.visual_preset.enabled = false;
                            state.config.tonemapping.enabled = false;
                            commands.queue(|w: &mut World| nvf_play::settings::save_if_present(w));
                            state.ini_dirty = false;
                            let save_cfg = state.config_for_save();
                            match config::save_to_disk(&save_cfg) {
                                Ok(_) => {
                                    state.saved_config = save_cfg;
                                    state.status_line = format!(
                                        "Exported {} (saved ShaderSettings.toml & NVForever.ini)",
                                        path.display()
                                    );
                                }
                                Err(e) => {
                                    state.status_line = format!(
                                        "Exported {}, but ShaderSettings.toml save failed: {e}",
                                        path.display()
                                    );
                                }
                            }
                        }
                        Err(e) => state.status_line = format!("Export failed: {e}"),
                    }
                } else {
                    state.status_line = "Export unavailable in headless test".into();
                }
                state.open_dropdown = None;
            }
            TopAction::ReloadPresetsAndLuts => {
                state.search_focused = false;
                state.export_name_focused = false;
                if let Some(ref mut tp) = game_res.2 {
                    match tp.reload_all_from_disk() {
                        Ok((count, errs)) => {
                            if !state.config.visual_preset.enabled {
                                state.config.visual_preset = VisualPresetConfig::from_tone_preset(tp.selected_preset_ref());
                            }
                            let luts = available_lut_files(&state.config.visual_preset.lut_file).len().saturating_sub(1);
                            state.status_line = if errs.is_empty() {
                                format!("Reloaded {count} preset(s) and {luts} LUT(s) from disk")
                            } else {
                                format!(
                                    "Reloaded {count} preset(s), {luts} LUT(s) ({} error(s))",
                                    errs.len()
                                )
                            };
                        }
                        Err(e) => state.status_line = format!("Preset reload failed: {e}"),
                    }
                } else {
                    state.status_line = "Preset reload unavailable in headless test".into();
                }
                state.open_dropdown = None;
            }
            TopAction::FocusExportName => {
                state.export_name_focused = true;
                state.search_focused = false;
                state.open_dropdown = None;
            }
            TopAction::ClearDebugView => {
                state.search_focused = false;
                state.export_name_focused = false;
                apply_debug_view_index(&mut state.config, 0);
                state.env_bend_debug_override = false;
                state.status_line = "Cleared active shader debug view".into();
                state.open_dropdown = None;
            }
            TopAction::ResetEnvironment => {
                state.search_focused = false;
                state.export_name_focused = false;
                if let Some(ref mut ec) = game_res.7 {
                    ec.freeze_clock = false;
                    ec.selected_weather = None;
                    if let Some(ref mut sky) = game_res.3 {
                        ec.frozen_hour = sky.hour;
                        sky.select_overlay_weather(None);
                    }
                } else if let Some(ref mut sky) = game_res.3 {
                    sky.select_overlay_weather(None);
                }
                state.status_line = "Restored game clock & weather control".into();
                state.open_dropdown = None;
            }
            TopAction::ResetPage => {
                state.reset_page(game_res.1.as_deref_mut());
                state.open_dropdown = None;
            }
            TopAction::ResetAll => {
                state.reset_all(game_res.1.as_deref_mut());
                state.open_dropdown = None;
            }
            TopAction::Close => {
                state.set_open(false);
                return;
            }
            TopAction::FocusSearch => {
                state.search_focused = true;
                state.export_name_focused = false;
                state.open_dropdown = None;
            }
            TopAction::ClearSearch => {
                state.search.clear();
                state.search_focused = false;
                state.open_dropdown = None;
            }
            TopAction::ToggleMenu(drop) => {
                clicked_menu_tab = true;
                state.open_dropdown = if state.open_dropdown == Some(*drop) { None } else { Some(*drop) };
            }
            TopAction::ScaleText(dir) => {
                clicked_menu_tab = true;
                let next = (state.config.style.text_scale + (*dir as f32) * 0.1)
                    .clamp(TEXT_SCALE_RANGE.0, TEXT_SCALE_RANGE.1);
                state.config.style.text_scale = (next * 10.0).round() / 10.0;
                state.status_line = format!("Text size {:.0}%", state.config.style.text_scale * 100.0);
            }
            TopAction::ResetSidebarWidth => {
                state.config.style.sidebar_width = 260.0;
                state.open_dropdown = None;
                state.status_line = "Sidebar width reset to 260 px".into();
            }
        }
    }

    for (p, SkinSelect(idx)) in &interactions.1 {
        if *p == PointerState::Pressed {
            if let Some(sk) = BUILT_IN_SKINS.get(*idx) {
                state.config.style.skin = sk.name.to_string();
                state.status_line = format!("Skin: {}", sk.name);
                state.open_dropdown = None;
            }
        }
    }

    for (p, FolderToggle(fid)) in &interactions.2 {
        if *p == PointerState::Pressed {
            let idx = fid.index();
            state.collapsed_folders[idx] = !state.collapsed_folders[idx];
            state.open_dropdown = None;
        }
    }

    for (p, PageSelect(pid)) in &interactions.3 {
        if *p == PointerState::Pressed {
            state.active_page = *pid;
            state.search.clear();
            state.search_focused = false;
            state.export_name_focused = false;
            state.open_dropdown = None;
        }
    }

    if left_just_pressed && !clicked_menu_tab && state.open_dropdown.is_some() {
        let inside_dropdown = hosts
            .3
            .single()
            .ok()
            .and_then(|(_, rel)| rel)
            .is_some_and(|rel| {
                rel.cursor_over()
                    || rel
                        .normalized
                        .is_some_and(|n| (-0.5..=0.5).contains(&n.x) && (-0.5..=0.5).contains(&n.y))
            });
        if inside_dropdown {
            state.search_focused = false;
            state.export_name_focused = false;
        } else {
            state.open_dropdown = None;
        }
    }

    // 3. Toggles & choices.
    for (p, ToggleButton(tk)) in &interactions.4 {
        if *p != PointerState::Pressed {
            continue;
        }
        state.open_dropdown = None;
        state.search_focused = false;
        state.export_name_focused = false;
        match tk {
            ToggleKey::Gfx(gk) => {
                if let Some(ref mut g) = game_res.0 {
                    let next = gk.toggle(g);
                    if *gk == GfxBoolKey::Anisotropic {
                        nvf_assets::texture::set_anisotropy(if next { 16 } else { 8 });
                    }
                    state.ini_dirty = true;
                    state.status_line = if matches!(
                        gk,
                        GfxBoolKey::PhysicalPbr
                            | GfxBoolKey::SubsurfaceScattering
                            | GfxBoolKey::AuthoredMaterials
                            | GfxBoolKey::ScreenSpaceReflections
                            | GfxBoolKey::RtBounceLight
                            | GfxBoolKey::RtBounceOutdoors
                            | GfxBoolKey::RtLampShadows
                    ) {
                        format!("Toggled {:?} -> {} (click Save & restart to apply)", gk, if next { "ON" } else { "OFF" })
                    } else {
                        format!("Toggled {:?} -> {}", gk, if next { "ON" } else { "OFF" })
                    };
                }
            }
            ToggleKey::NoInteriorSunShadows => {
                if let Some(ref mut sky) = game_res.3 {
                    let next = !sky.no_interior_sun_shadows;
                    sky.no_interior_sun_shadows = next;
                    let shadows = sky.shadows;
                    commands.queue(move |w: &mut World| crate::sky::set_shadows(w, shadows));
                    state.ini_dirty = true;
                    state.status_line = format!(
                        "No sun shadows indoors {} (applies on cell exit/reload)",
                        if next { "ON" } else { "OFF" }
                    );
                }
            }
            ToggleKey::PresetBypass => {
                if let Some(ref mut tp) = game_res.2 {
                    if tp.can_toggle_bypass() {
                        let next = !tp.is_bypassed();
                        tp.set_bypass(next);
                        state.status_line = if next {
                            "A/B bypass: showing Default".into()
                        } else {
                            "A/B bypass: restored preset".into()
                        };
                    } else {
                        state.status_line = "Nothing to bypass (Default is active)".into();
                    }
                }
            }
            ToggleKey::TonemapEnable => {
                let next = !state.config.visual_preset.enabled;
                state.config.visual_preset.enabled = next;
                state.config.tonemapping.enabled = false;
                if next {
                    if let Some(ref mut tp) = game_res.2 {
                        tp.set_bypass(false);
                    }
                }
            }
            ToggleKey::AoMultibounce => {
                state.config.ao.multibounce = !state.config.ao.multibounce;
            }
            ToggleKey::HeatHazeForce => {
                state.config.heat_haze.force_strength = !state.config.heat_haze.force_strength;
            }
            ToggleKey::PbrDofEnable => {
                let next = !state.config.depth_of_field.enabled;
                state.config.depth_of_field.enabled = next;
                state.status_line = format!("Modern PBR DoF {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PbrDofScatter => {
                state.config.depth_of_field.scatter_enabled = !state.config.depth_of_field.scatter_enabled;
            }
            ToggleKey::PbrDofDistantBlur => {
                state.config.depth_of_field.distant_blur = !state.config.depth_of_field.distant_blur;
            }
            ToggleKey::GrassEnabled => {
                if let Some(ref mut gc) = game_res.9 {
                    let next = !gc.enabled;
                    gc.enabled = next;
                    state.ini_dirty = true;
                    state.status_line = format!("Grass {}", if next { "ON" } else { "OFF" });
                }
            }
            ToggleKey::GrassCastShadows => {
                let next = !state.config.grass.cast_shadows;
                state.config.grass.cast_shadows = next;
                state.status_line = format!("Grass Cascade-0 shadows {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::GrassScrubTranslucency => {
                let next = !state.config.grass.scrub_translucency;
                state.config.grass.scrub_translucency = next;
                state.status_line = format!("Grass scrub translucency {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::GrassLodEnabled => {
                let next = !state.config.grass.lod_enabled;
                state.config.grass.lod_enabled = next;
                state.status_line = format!("Grass distance LOD cards {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::GrassDistanceThinning => {
                let next = !state.config.grass.distance_thinning;
                state.config.grass.distance_thinning = next;
                state.status_line = format!("Grass distance thinning {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::GrassHizCull => {
                let next = !state.config.grass.hiz_cull;
                state.config.grass.hiz_cull = next;
                state.status_line = format!("Grass Hi-Z occlusion culling {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::CloudPhysicalArchetypes => {
                let next = !state.config.clouds.physical_archetypes;
                state.config.clouds.physical_archetypes = next;
                state.status_line = format!(
                    "Physical cloud archetypes {} ({})",
                    if next { "ON" } else { "OFF" },
                    if next { "archetype march" } else { "classic refined march" }
                );
            }
            ToggleKey::CloudIbl => {
                let next = !state.config.clouds.cloud_ibl;
                state.config.clouds.cloud_ibl = next;
                state.status_line = format!("Cloud-aware sky IBL {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::AerialPhysicalLut => {
                let next = !state.config.aerial.physical_lut;
                state.config.aerial.physical_lut = next;
                state.status_line = format!("Physical 3D Aerial LUT {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PcssSunShadows => {
                let next = !state.config.light_shadows.pcss_sun_shadows;
                state.config.light_shadows.pcss_sun_shadows = next;
                state.status_line = format!("PCSS contact-hardening sun {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::AoBentNormals => {
                let next = !state.config.ao.bent_normals;
                state.config.ao.bent_normals = next;
                state.status_line = format!("GTAO bent normals (IBL) {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::AirLocalLights => {
                let next = !state.config.air_local.enabled;
                state.config.air_local.enabled = next;
                state.status_line = format!("Volumetric local lights {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PostPhysicalHalation => {
                let next = !state.config.post_extra.physical_halation;
                state.config.post_extra.physical_halation = next;
                state.status_line = format!("Physical solar halation {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::TerrainPomSelfShadow => {
                let next = !state.config.terrain.pom_self_shadow;
                state.config.terrain.pom_self_shadow = next;
                state.status_line = format!("Terrain POM self-shadow {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::SsrPbrEnable => {
                let next = !state.config.ssr_pbr.enabled;
                state.config.ssr_pbr.enabled = next;
                state.status_line = format!("Universal PBR SSR {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::WetnessEnable => {
                let next = !state.config.wetness.enabled;
                state.config.wetness.enabled = next;
                state.status_line = format!("Screen-space wetness & puddles {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::WetnessForce => {
                let next = !state.config.wetness.force_wetness;
                state.config.wetness.force_wetness = next;
                if next {
                    state.config.wetness.enabled = true;
                }
                state.status_line = format!("Force wet streets preview {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::SkinSssEnable => {
                let next = !state.config.skin_sss.enabled;
                state.config.skin_sss.enabled = next;
                state.status_line = format!("G-Buffer Burley Skin SSS {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::FlDeferredEnable => {
                let next = !state.config.flashlight_deferred.enabled;
                state.config.flashlight_deferred.enabled = next;
                state.status_line = format!("Deferred PBR Flashlight {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::FlDeferredPreview => {
                let next = !state.config.flashlight_deferred.always_on_preview;
                state.config.flashlight_deferred.always_on_preview = next;
                if next {
                    state.config.flashlight_deferred.enabled = true;
                }
                state.status_line = format!("Flashlight always-on preview {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::FlDeferredReplaceForward => {
                let next = !state.config.flashlight_deferred.replace_forward_spot;
                state.config.flashlight_deferred.replace_forward_spot = next;
                state.status_line = format!("Replace legacy forward spot {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysSunEnable => {
                let next = !state.config.physical_celestial.physical_sun;
                state.config.physical_celestial.physical_sun = next;
                state.status_line = format!("Physical Sun {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysSunArc => {
                let next = !state.config.physical_celestial.physical_sun_arc;
                state.config.physical_celestial.physical_sun_arc = next;
                state.status_line = format!("Physical Sun Arc {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysSunSeasonalDecl => {
                let next = !state.config.physical_celestial.seasonal_declination;
                state.config.physical_celestial.seasonal_declination = next;
                state.status_line = format!("Seasonal solar declination {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysSunWeatherCoupling => {
                let next = !state.config.physical_celestial.weather_coupling;
                state.config.physical_celestial.weather_coupling = next;
                state.status_line = format!("Weather coupling {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysSunTwilight => {
                let next = !state.config.physical_celestial.physical_twilight;
                state.config.physical_celestial.physical_twilight = next;
                state.status_line = format!("Physical Twilight {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysMoonEnable => {
                let next = !state.config.physical_celestial.physical_moon;
                state.config.physical_celestial.physical_moon = next;
                state.status_line = format!("Physical Moon {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::PhysMoonStarOcclusion => {
                let next = !state.config.physical_celestial.star_moon_occlusion;
                state.config.physical_celestial.star_moon_occlusion = next;
                state.status_line = format!("Moon star occlusion {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::SkylightingEnable => {
                let next = !state.config.skylighting.enabled;
                state.config.skylighting.enabled = next;
                state.status_line = format!("World skylighting {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::WorldPbrEnable => {
                let next = !state.config.materials.world_pbr_enabled;
                state.config.materials.world_pbr_enabled = next;
                state.status_line = format!("World PBR synthesis {}", if next { "ON" } else { "OFF" });
            }
            ToggleKey::EnvFreezeClock => {
                if let Some(ref mut ec) = game_res.7 {
                    let next = !ec.freeze_clock;
                    ec.freeze_clock = next;
                    if next {
                        if let Some(ref sky) = game_res.3 {
                            ec.frozen_hour = sky.hour;
                        }
                    }
                    state.status_line = format!(
                        "Session time-of-day clock {}",
                        if next { "frozen" } else { "resumed" }
                    );
                }
            }
        }
    }

    for (p, ChoiceStep { key, dir }) in &interactions.5 {
        if *p != PointerState::Pressed {
            continue;
        }
        state.open_dropdown = None;
        state.search_focused = false;
        state.export_name_focused = false;
        match key {
            ChoiceKey::CloudLevel => {
                if let Some(ref mut g) = game_res.0 {
                    g.volumetric_clouds_level = cycle_cloud_level(g.volumetric_clouds_level, *dir);
                    state.ini_dirty = true;
                }
            }
            ChoiceKey::CloudHeight => {
                if let Some(ref mut ch) = extra_res.0 {
                    let len = CLOUD_HEIGHT_CHOICES.len() as isize;
                    let cur = ch.0.min(CLOUD_HEIGHT_CHOICES.len() - 1) as isize;
                    let next = (cur + (*dir as isize)).rem_euclid(len) as usize;
                    ch.0 = next;
                    state.ini_dirty = true;
                    state.status_line = format!("Cloud height: {} ({}x)", ch.name(), ch.factor());
                }
            }
            ChoiceKey::CloudForcedType => {
                let next = (state.config.clouds.forced_type.min(3) as isize + (*dir as isize)).rem_euclid(4) as u32;
                state.config.clouds.forced_type = next;
                state.status_line = format!("Cloud type: {}", cloud_forced_type_name(next));
            }
            ChoiceKey::AoLevel => {
                if let Some(ref mut g) = game_res.0 {
                    g.ambient_occlusion_level = cycle_ao_level(g.ambient_occlusion_level, *dir);
                    state.ini_dirty = true;
                }
            }
            ChoiceKey::SunShadows => {
                let cur = sun_shadows_index(game_res.3.as_deref(), game_res.10.as_deref());
                let next = (cur as isize + (*dir as isize)).rem_euclid(SUN_SHADOW_CHOICES.len() as isize) as usize;
                commands.queue(move |w: &mut World| crate::shadow_rate::set_sun_shadow_choice(w, next));
                state.ini_dirty = true;
                state.status_line = format!("Sun shadows: {}", SUN_SHADOW_CHOICES[next]);
            }
            ChoiceKey::ShadowResolution => {
                let cur = shadow_resolution_index(game_res.12.as_deref());
                let next = (cur as isize + (*dir as isize)).rem_euclid(SHADOW_RESOLUTIONS.len() as isize) as usize;
                commands.queue(move |w: &mut World| crate::graphics::set_shadow_resolution_choice(w, next));
                state.ini_dirty = true;
                state.status_line = format!("Shadow resolution: {}", SHADOW_RESOLUTIONS[next].0);
            }
            ChoiceKey::ShadowFilter => {
                if let Some(ref mut g) = game_res.0 {
                    g.shadow_filter = cycle_shadow_filter(g.shadow_filter, *dir);
                    state.ini_dirty = true;
                }
            }
            ChoiceKey::LightShadows => {
                if let Some(ref mut ls) = game_res.6 {
                    let next = (ls.choice.min(2) as isize + (*dir as isize)).rem_euclid(3) as usize;
                    ls.choice = next;
                    state.ini_dirty = true;
                    state.status_line = format!("Lamp shadows: {}", LIGHT_SHADOW_CHOICES[next]);
                }
            }
            ChoiceKey::AuthoredReflections => {
                if let Some(ref mut g) = game_res.0 {
                    let cur = Reflections::ALL
                        .iter()
                        .position(|&r| r == g.reflections())
                        .unwrap_or(1);
                    let next = (cur as isize + (*dir as isize)).rem_euclid(Reflections::ALL.len() as isize) as usize;
                    let picked = Reflections::ALL[next];
                    g.set_reflections(picked);
                    state.ini_dirty = true;
                    state.status_line = format!(
                        "Authored reflections: {} (click Save & restart to apply)",
                        picked.name()
                    );
                }
            }
            ChoiceKey::RtBounceLook => {
                if let Some(ref mut g) = game_res.0 {
                    let cur = RtBounceLook::ALL
                        .iter()
                        .position(|&l| l == g.rt_bounce_look)
                        .unwrap_or(0);
                    let next = (cur as isize + (*dir as isize)).rem_euclid(RtBounceLook::ALL.len() as isize) as usize;
                    let picked = RtBounceLook::ALL[next];
                    g.rt_bounce_look = picked;
                    state.ini_dirty = true;
                    state.status_line = format!(
                        "RT bounce look: {} (click Save & restart to apply)",
                        picked.name()
                    );
                }
            }
            ChoiceKey::ScreenAa => {
                if let Some(ref mut g) = game_res.0 {
                    if g.upscaler.is_temporal() {
                        state.status_line =
                            "Anti-aliasing disabled while temporal upscaler is active (set Upscaler -> Off or Bilinear first)".into();
                    } else if g.upscaler.upscaler() == Upscaler::Bilinear {
                        const BILINEAR_AA: [(&str, ScreenAa); 3] = [
                            ("Off", ScreenAa::Off),
                            ("FXAA", ScreenAa::Fxaa),
                            ("SMAA", ScreenAa::Smaa),
                        ];
                        let cur = BILINEAR_AA
                            .iter()
                            .position(|&(_, a)| a == g.screen_aa)
                            .unwrap_or(0);
                        let next = (cur as isize + (*dir as isize)).rem_euclid(BILINEAR_AA.len() as isize) as usize;
                        let (label, aa) = BILINEAR_AA[next];
                        g.screen_aa = aa;
                        if aa == ScreenAa::Off {
                            if let Some(ref mut msaa) = game_res.4 {
                                msaa.0 = Msaa::Off;
                            }
                        }
                        state.ini_dirty = true;
                        state.status_line = format!("Anti-aliasing (Bilinear): {label}");
                    } else {
                        let cur = aa_choice_index(Some(g), game_res.4.as_deref());
                        let next = (cur as isize + (*dir as isize)).rem_euclid(AA_CHOICES.len() as isize) as usize;
                        let (label, aa, msaa_val) = AA_CHOICES[next];
                        g.screen_aa = aa;
                        if let Some(ref mut msaa) = game_res.4 {
                            msaa.0 = msaa_val;
                        }
                        state.ini_dirty = true;
                        state.status_line = format!("Anti-aliasing: {label}");
                    }
                }
            }
            ChoiceKey::Upscaler => {
                if let Some(ref mut g) = game_res.0 {
                    let kept = game_res.5.as_deref().map_or(UpscaleQuality::default(), |k| k.0);
                    let cur_q = g.upscaler.quality().unwrap_or(kept);
                    if let Some(ref mut kq) = game_res.5 {
                        kq.0 = cur_q;
                    }
                    let next_u = cycle_upscaler(g.upscaler.upscaler(), *dir);
                    g.upscaler = UpscalerChoice::new(next_u, cur_q);
                    state.ini_dirty = true;
                    state.status_line = if next_u == Upscaler::Dlss {
                        "Upscaler: DLSS (Save & restart if DLSS wasn't initialized)".into()
                    } else {
                        format!("Upscaler: {}", g.upscaler.describe())
                    };
                }
            }
            ChoiceKey::UpscaleQuality => {
                if let Some(ref mut g) = game_res.0 {
                    let kept = game_res.5.as_deref().map_or(UpscaleQuality::default(), |k| k.0);
                    let cur_q = g.upscaler.quality().unwrap_or(kept);
                    let next_q = cycle_upscale_quality(cur_q, *dir);
                    if let Some(ref mut kq) = game_res.5 {
                        kq.0 = next_q;
                    }
                    g.upscaler = UpscalerChoice::new(g.upscaler.upscaler(), next_q);
                    state.ini_dirty = true;
                    state.status_line = format!("Upscaling mode: {}", next_q.name());
                }
            }
            ChoiceKey::DlssModel => {
                if let Some(ref mut g) = game_res.0 {
                    g.dlss_model = cycle_dlss_model(g.dlss_model, *dir);
                    state.ini_dirty = true;
                    state.status_line = format!("DLSS model: {}", g.dlss_model.name());
                }
            }
            ChoiceKey::FullDetail => {
                if let Some(ref mut g) = game_res.0 {
                    g.full_detail = cycle_full_detail(g.full_detail, *dir);
                    state.ini_dirty = true;
                    state.status_line = format!("Full-detail scenery: {}", g.full_detail.name());
                }
            }
            ChoiceKey::DistantObjects => {
                if let Some(ref mut g) = game_res.0 {
                    g.distant_objects = cycle_distant_objects(g.distant_objects, *dir);
                    state.ini_dirty = true;
                    state.status_line = format!("Distant objects: {}", g.distant_objects.name());
                }
            }
            ChoiceKey::TonemapPreset => {
                if let Some(ref mut tp) = game_res.2 {
                    let names = tp.names();
                    if !names.is_empty() {
                        let cur = names
                            .iter()
                            .position(|n| n.eq_ignore_ascii_case(&tp.selected_preset_ref().name))
                            .unwrap_or(0);
                        let next = (cur as isize + (*dir as isize)).rem_euclid(names.len() as isize) as usize;
                        let pick_name = names[next].clone();
                        tp.pick(&pick_name);
                        let picked = tp.selected_preset_ref().clone();
                        state.config.visual_preset = VisualPresetConfig::from_tone_preset(&picked);
                        state.config.tonemapping.enabled = false;
                        state.ini_dirty = true;
                        state.status_line = format!("Preset: {}", picked.name);
                    }
                }
            }
            ChoiceKey::TonemapCurve => {
                let next_curve = cycle_preset_curve(state.config.visual_preset.parsed_curve(), *dir);
                state.config.visual_preset.curve = next_curve.as_str().to_string();
                state.config.visual_preset.enabled = true;
                if let Some(ref mut tp) = game_res.2 {
                    tp.set_bypass(false);
                }
                state.status_line = format!("Curve: {}", curve_display_name(next_curve));
            }
            ChoiceKey::LutFile => {
                let choices = available_lut_files(&state.config.visual_preset.lut_file);
                let cur = choices
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(&state.config.visual_preset.lut_file))
                    .unwrap_or(0);
                let next = (cur as isize + (*dir as isize)).rem_euclid(choices.len() as isize) as usize;
                let picked = choices[next].clone();
                state.config.visual_preset.lut_file = picked.clone();
                state.config.visual_preset.enabled = true;
                if let Some(ref mut tp) = game_res.2 {
                    tp.set_bypass(false);
                }
                state.status_line = format!("LUT: {}", lut_display_name(&picked));
            }
            ChoiceKey::PbrDofQuality => {
                let cur = state.config.depth_of_field.quality.min(2) as isize;
                let next = (cur + (*dir as isize)).rem_euclid(3) as u32;
                state.config.depth_of_field.quality = next;
                state.status_line = format!("DoF quality: {}", crate::pbr_dof::PbrDofQuality::from_u32(next).label());
            }
            ChoiceKey::PbrDofDebugView => {
                let cur = state.config.depth_of_field.debug_view.min(12) as isize;
                let next = (cur + (*dir as isize)).rem_euclid(13) as u32;
                let idx = if next == 0 { 0 } else { (next + 4) as usize };
                apply_debug_view_index(&mut state.config, idx);
                state.env_bend_debug_override = false;
                state.status_line = format!("DoF debug: {}", dof_debug_name(next));
            }
            ChoiceKey::DebugViewExclusive => {
                let cur = debug_view_index(&state.config) as isize;
                let next = (cur + (*dir as isize)).rem_euclid(DEBUG_VIEW_COUNT as isize) as usize;
                apply_debug_view_index(&mut state.config, next);
                state.env_bend_debug_override = false;
                state.status_line = format!("Debug view: {}", debug_view_name(next));
            }
            ChoiceKey::EnvWeather => {
                if let Some(ref mut sky) = game_res.3 {
                    let list = sky.available_weathers();
                    let cur_idx = game_res
                        .7
                        .as_deref()
                        .and_then(|e| e.selected_weather)
                        .and_then(|id| list.iter().position(|(wid, _)| *wid == id).map(|i| i + 1))
                        .unwrap_or(0);
                    let total = list.len() + 1;
                    let next_idx = (cur_idx as isize + (*dir as isize)).rem_euclid(total as isize) as usize;
                    let next_id = if next_idx == 0 { None } else { Some(list[next_idx - 1].0) };
                    sky.select_overlay_weather(next_id);
                    if let Some(ref mut ec) = game_res.7 {
                        ec.selected_weather = next_id;
                    }
                    state.status_line = if let Some(id) = next_id {
                        format!("Session weather: {} ({id:08X})", list[next_idx - 1].1)
                    } else {
                        "Session weather: Auto (Game)".into()
                    };
                } else {
                    state.status_line = "Weather override unavailable without world sky".into();
                }
            }
        }
    }

    // 4. Sliders (step buttons, revert ~, drag on track).
    for (p, SliderStep { key, dir }) in &interactions.6 {
        if *p != PointerState::Pressed {
            continue;
        }
        state.search_focused = false;
        state.export_name_focused = false;
        let cur = read_slider_val(
            *key,
            &state.config,
            SliderReadRes {
                air: game_res.1.as_deref(),
                env_ctrl: game_res.7.as_deref(),
                sky: game_res.3.as_deref(),
                ssr_reach: extra_res.1.as_deref(),
                parallax_depth: extra_res.2.as_deref(),
                parallax_contrast: extra_res.3.as_deref(),
            },
        );
        let next = key.step_value(cur, *dir);
        write_slider_val(
            *key,
            &mut state.config,
            SliderWriteRes {
                air: game_res.1.as_deref_mut(),
                env_ctrl: game_res.7.as_deref_mut(),
                sky: game_res.3.as_deref_mut(),
                ssr_reach: extra_res.1.as_deref_mut(),
                parallax_depth: extra_res.2.as_deref_mut(),
                parallax_contrast: extra_res.3.as_deref_mut(),
            },
            next,
        );
        if matches!(
            *key,
            SliderKey::AirStrength
                | SliderKey::AuthoredSsrReach
                | SliderKey::TerrainParallaxDepth
                | SliderKey::TerrainParallaxContrast
        ) {
            state.ini_dirty = true;
        }
        if key.is_visual_preset() {
            if let Some(ref mut tp) = game_res.2 {
                tp.set_bypass(false);
            }
        }
    }

    for (p, SliderRevert(key)) in &interactions.7 {
        if *p == PointerState::Pressed {
            let snap = state.session_snapshot.clone();
            key.revert_from(&mut state.config, &snap);
            state.status_line = "Reverted parameter to session start".into();
        }
    }

    for (p, rel, SliderTrack(key)) in &interactions.8 {
        if *p != PointerState::Pressed {
            continue;
        }
        state.search_focused = false;
        state.export_name_focused = false;
        if let Some(norm) = rel.normalized {
            let t = (norm.x + 0.5).clamp(0.0, 1.0);
            let (lo, hi, _, _) = key.bounds();
            let v = lo + t * (hi - lo);
            write_slider_val(
                *key,
                &mut state.config,
                SliderWriteRes {
                    air: game_res.1.as_deref_mut(),
                    env_ctrl: game_res.7.as_deref_mut(),
                    sky: game_res.3.as_deref_mut(),
                    ssr_reach: extra_res.1.as_deref_mut(),
                    parallax_depth: extra_res.2.as_deref_mut(),
                    parallax_contrast: extra_res.3.as_deref_mut(),
                },
                v,
            );
            if matches!(
                *key,
                SliderKey::AirStrength
                    | SliderKey::AuthoredSsrReach
                    | SliderKey::TerrainParallaxDepth
                    | SliderKey::TerrainParallaxContrast
            ) {
                state.ini_dirty = true;
            }
            if key.is_visual_preset() {
                if let Some(ref mut tp) = game_res.2 {
                    tp.set_bypass(false);
                }
            }
        }
    }

    // 5. Mouse wheel scrolling (sidebar when hovered, otherwise content).
    let mut scroll_delta = 0.0f32;
    for ev in wheel.read() {
        scroll_delta -= match ev.unit {
            MouseScrollUnit::Line => ev.y * 28.0,
            MouseScrollUnit::Pixel => ev.y,
        };
    }
    if scroll_delta.abs() > 0.01 {
        let mut sb_hovered = false;
        for (kind, _, ptr) in &visual.4 {
            if *kind == OverlayScroll::Sidebar
                && ptr.is_some_and(|p| *p == PointerState::Hovered || *p == PointerState::Pressed)
            {
                sb_hovered = true;
            }
        }
        let want_kind = if sb_hovered { OverlayScroll::Sidebar } else { OverlayScroll::Content };
        for (kind, mut sp, _) in &mut visual.4 {
            if *kind == want_kind {
                sp.y = (sp.y + scroll_delta).max(0.0);
            }
        }
    }

    // 6. Advance smooth toggle knob slides (MenuWidgets.cpp: DeltaTime * 10.0).
    let is_on = |tk: ToggleKey, cfg: &config::ShaderConfig| match tk {
        ToggleKey::Gfx(gk) => game_res.0.as_deref().is_some_and(|g| gk.get(g)),
        ToggleKey::NoInteriorSunShadows => game_res.3.as_deref().is_some_and(|s| s.no_interior_sun_shadows),
        ToggleKey::PresetBypass => game_res.2.as_deref().is_some_and(TonePresets::is_bypassed),
        ToggleKey::TonemapEnable => cfg.visual_preset.enabled,
        ToggleKey::AoMultibounce => cfg.ao.multibounce,
        ToggleKey::HeatHazeForce => cfg.heat_haze.force_strength,
        ToggleKey::PbrDofEnable => cfg.depth_of_field.enabled,
        ToggleKey::PbrDofScatter => cfg.depth_of_field.scatter_enabled,
        ToggleKey::PbrDofDistantBlur => cfg.depth_of_field.distant_blur,
        ToggleKey::GrassEnabled => game_res.9.as_deref().is_some_and(|g| g.enabled),
        ToggleKey::GrassCastShadows => cfg.grass.cast_shadows,
        ToggleKey::GrassScrubTranslucency => cfg.grass.scrub_translucency,
        ToggleKey::GrassLodEnabled => cfg.grass.lod_enabled,
        ToggleKey::GrassDistanceThinning => cfg.grass.distance_thinning,
        ToggleKey::GrassHizCull => cfg.grass.hiz_cull,
        ToggleKey::CloudPhysicalArchetypes => cfg.clouds.physical_archetypes,
        ToggleKey::CloudIbl => cfg.clouds.cloud_ibl,
        ToggleKey::AerialPhysicalLut => cfg.aerial.physical_lut,
        ToggleKey::PcssSunShadows => cfg.light_shadows.pcss_sun_shadows,
        ToggleKey::AoBentNormals => cfg.ao.bent_normals,
        ToggleKey::AirLocalLights => cfg.air_local.enabled,
        ToggleKey::PostPhysicalHalation => cfg.post_extra.physical_halation,
        ToggleKey::TerrainPomSelfShadow => cfg.terrain.pom_self_shadow,
        ToggleKey::SsrPbrEnable => cfg.ssr_pbr.enabled,
        ToggleKey::WetnessEnable => cfg.wetness.enabled,
        ToggleKey::WetnessForce => cfg.wetness.force_wetness,
        ToggleKey::SkinSssEnable => cfg.skin_sss.enabled,
        ToggleKey::FlDeferredEnable => cfg.flashlight_deferred.enabled,
        ToggleKey::FlDeferredPreview => cfg.flashlight_deferred.always_on_preview,
        ToggleKey::FlDeferredReplaceForward => cfg.flashlight_deferred.replace_forward_spot,
        ToggleKey::PhysSunEnable => cfg.physical_celestial.physical_sun,
        ToggleKey::PhysSunArc => cfg.physical_celestial.physical_sun_arc,
        ToggleKey::PhysSunSeasonalDecl => cfg.physical_celestial.seasonal_declination,
        ToggleKey::PhysSunWeatherCoupling => cfg.physical_celestial.weather_coupling,
        ToggleKey::PhysSunTwilight => cfg.physical_celestial.physical_twilight,
        ToggleKey::PhysMoonEnable => cfg.physical_celestial.physical_moon,
        ToggleKey::PhysMoonStarOcclusion => cfg.physical_celestial.star_moon_occlusion,
        ToggleKey::SkylightingEnable => cfg.skylighting.enabled,
        ToggleKey::WorldPbrEnable => cfg.materials.world_pbr_enabled,
        ToggleKey::EnvFreezeClock => game_res.7.as_deref().is_some_and(|e| e.freeze_clock),
    };
    let all_toggle_keys = [
        ToggleKey::Gfx(GfxBoolKey::NightSkyDetail),
        ToggleKey::Gfx(GfxBoolKey::PhysicalPbr),
        ToggleKey::Gfx(GfxBoolKey::VolumetricClouds),
        ToggleKey::Gfx(GfxBoolKey::CloudShadows),
        ToggleKey::Gfx(GfxBoolKey::AerialPerspective),
        ToggleKey::Gfx(GfxBoolKey::DesertHaze),
        ToggleKey::Gfx(GfxBoolKey::HeatHaze),
        ToggleKey::Gfx(GfxBoolKey::ScreenSpaceShadows),
        ToggleKey::Gfx(GfxBoolKey::TerrainShadows),
        ToggleKey::Gfx(GfxBoolKey::FineShadows),
        ToggleKey::Gfx(GfxBoolKey::SubsurfaceScattering),
        ToggleKey::Gfx(GfxBoolKey::AmbientOcclusion),
        ToggleKey::Gfx(GfxBoolKey::Ssgi),
        ToggleKey::Gfx(GfxBoolKey::MeshTerrainBlend),
        ToggleKey::Gfx(GfxBoolKey::DistantLights),
        ToggleKey::Gfx(GfxBoolKey::VolumetricLight),
        ToggleKey::Gfx(GfxBoolKey::LightShafts),
        ToggleKey::Gfx(GfxBoolKey::Bloom),
        ToggleKey::Gfx(GfxBoolKey::Glow),
        ToggleKey::Gfx(GfxBoolKey::EyeAdaptation),
        ToggleKey::Gfx(GfxBoolKey::NeonGlow),
        ToggleKey::Gfx(GfxBoolKey::Sharpen),
        ToggleKey::Gfx(GfxBoolKey::Anisotropic),
        ToggleKey::Gfx(GfxBoolKey::AuthoredMaterials),
        ToggleKey::Gfx(GfxBoolKey::ScreenSpaceReflections),
        ToggleKey::Gfx(GfxBoolKey::RtBounceLight),
        ToggleKey::Gfx(GfxBoolKey::RtBounceOutdoors),
        ToggleKey::Gfx(GfxBoolKey::RtLampShadows),
        ToggleKey::Gfx(GfxBoolKey::WaterMirror),
        ToggleKey::Gfx(GfxBoolKey::WaterReflections),
        ToggleKey::Gfx(GfxBoolKey::WaterEffects),
        ToggleKey::Gfx(GfxBoolKey::TerrainHeightBlend),
        ToggleKey::Gfx(GfxBoolKey::TerrainAntiTiling),
        ToggleKey::Gfx(GfxBoolKey::TerrainParallax),
        ToggleKey::NoInteriorSunShadows,
        ToggleKey::PresetBypass,
        ToggleKey::TonemapEnable,
        ToggleKey::AoMultibounce,
        ToggleKey::HeatHazeForce,
        ToggleKey::PbrDofEnable,
        ToggleKey::PbrDofScatter,
        ToggleKey::PbrDofDistantBlur,
        ToggleKey::GrassEnabled,
        ToggleKey::GrassCastShadows,
        ToggleKey::GrassScrubTranslucency,
        ToggleKey::GrassLodEnabled,
        ToggleKey::GrassDistanceThinning,
        ToggleKey::GrassHizCull,
        ToggleKey::CloudPhysicalArchetypes,
        ToggleKey::CloudIbl,
        ToggleKey::AerialPhysicalLut,
        ToggleKey::PcssSunShadows,
        ToggleKey::AoBentNormals,
        ToggleKey::AirLocalLights,
        ToggleKey::PostPhysicalHalation,
        ToggleKey::TerrainPomSelfShadow,
        ToggleKey::SsrPbrEnable,
        ToggleKey::WetnessEnable,
        ToggleKey::WetnessForce,
        ToggleKey::SkinSssEnable,
        ToggleKey::FlDeferredEnable,
        ToggleKey::FlDeferredPreview,
        ToggleKey::FlDeferredReplaceForward,
        ToggleKey::PhysSunEnable,
        ToggleKey::PhysSunArc,
        ToggleKey::PhysSunSeasonalDecl,
        ToggleKey::PhysSunWeatherCoupling,
        ToggleKey::PhysSunTwilight,
        ToggleKey::PhysMoonEnable,
        ToggleKey::PhysMoonStarOcclusion,
        ToggleKey::SkylightingEnable,
        ToggleKey::WorldPbrEnable,
        ToggleKey::EnvFreezeClock,
    ];
    for tk in all_toggle_keys {
        let on = is_on(tk, &state.config);
        let goal = if on { 1.0 } else { 0.0 };
        let slide = state.toggle_slides.entry(tk).or_insert(goal);
        let step = dt * 10.0;
        *slide = if goal > *slide { (*slide + step).min(goal) } else { (*slide - step).max(goal) };
    }

    // Compute coarse dirty bitmask for sidebar folder/page ` *` marks (bits 0..=15).
    let dirty_mask = (state.page_dirty(PageId::Sky) as u32)
        | ((state.page_dirty(PageId::Clouds) as u32) << 1)
        | ((state.page_dirty(PageId::Fog) as u32) << 2)
        | ((state.page_dirty(PageId::VolumetricLight) as u32) << 3)
        | ((state.page_dirty(PageId::Shadows) as u32) << 4)
        | ((state.page_dirty(PageId::Indirect) as u32) << 5)
        | ((state.page_dirty(PageId::FlashlightSkin) as u32) << 6)
        | ((state.page_dirty(PageId::TimeOfDay) as u32) << 7)
        | ((state.page_dirty(PageId::WaterMisc) as u32) << 8)
        | ((state.page_dirty(PageId::Terrain) as u32) << 9)
        | ((state.page_dirty(PageId::Grass) as u32) << 10)
        | ((state.page_dirty(PageId::Tonemapping) as u32) << 11)
        | ((state.page_dirty(PageId::GlowBloom) as u32) << 12)
        | ((state.page_dirty(PageId::DepthOfField) as u32) << 13)
        | ((state.page_dirty(PageId::Display) as u32) << 14)
        | ((state.page_dirty(PageId::DebugViews) as u32) << 15);

    // 7. Structural rebuild ONLY when hosts exist and page/search/folders/dirty/open changed.
    let grass_status_key = game_res.11.as_deref().map(|g| {
        (
            g.enabled,
            g.active_cell_count(),
            g.slot_meshes.len(),
            sun_shadows_index(game_res.3.as_deref(), game_res.10.as_deref()),
            shadow_resolution_index(game_res.12.as_deref()),
        )
    });
    let gbuffer_status_key = GbufferStatusSnapshot {
        vram: live_vram_snapshot(),
        live: extra_res.4.as_deref().copied(),
        reflect_running: crate::surface_buffer::reflect::running(),
    };
    let debug_view_active = debug_view_index(&state.config) > 0;
    let page_or_search_changed =
        cache.last_page != Some(state.active_page) || cache.last_search != state.search;
    if page_or_search_changed {
        for (kind, mut sp, _) in &mut visual.4 {
            if *kind == OverlayScroll::Content {
                sp.x = 0.0;
                sp.y = 0.0;
            }
        }
    }
    let structure_dirty = !cache.last_open
        || page_or_search_changed
        || cache.last_collapsed != state.collapsed_folders
        || cache.last_dirty_mask != dirty_mask
        || (state.active_page == PageId::DebugViews && cache.last_debug_view_active != debug_view_active)
        || (state.active_page == PageId::Status
            && (cache.last_grass_status != grass_status_key
                || cache.last_gbuffer_status.as_ref() != Some(&gbuffer_status_key)));

    if structure_dirty {
        if let (Ok(sb), Ok(ct)) = (hosts.1.single(), hosts.2.single()) {
            clear_children(&mut commands, sb, &hosts.4);
            build_sidebar(
                &mut commands,
                sb,
                &state,
                &pal,
                &metrics,
                font_handle.as_ref(),
                game_res.0.as_deref(),
                game_res.9.as_deref(),
            );
            clear_children(&mut commands, ct, &hosts.4);
            build_content(
                &mut commands,
                ct,
                &state,
                &pal,
                &metrics,
                font_handle.as_ref(),
                game_res.0.as_deref(),
                game_res.1.as_deref(),
                game_res.2.as_deref(),
                game_res.3.as_deref(),
                game_res.4.as_deref(),
                game_res.5.as_deref(),
                game_res.6.as_deref(),
                game_res.7.as_deref(),
                game_res.8.as_deref(),
                game_res.9.as_deref(),
                game_res.10.as_deref(),
                game_res.11.as_deref(),
                game_res.12.as_deref(),
                extra_res.0.as_deref(),
                extra_res.1.as_deref(),
                extra_res.2.as_deref(),
                extra_res.3.as_deref(),
                extra_res.4.as_deref(),
            );
            cache.last_open = true;
            cache.last_page = Some(state.active_page);
            cache.last_search = state.search.clone();
            cache.last_collapsed = state.collapsed_folders;
            cache.last_dirty_mask = dirty_mask;
            cache.last_debug_view_active = debug_view_active;
            cache.last_grass_status = grass_status_key;
            cache.last_gbuffer_status = Some(gbuffer_status_key);
        }
    }

    // Rebuild dropdown contents when open_dropdown changes.
    if cache.last_dropdown != state.open_dropdown {
        if let Ok((dd, _)) = hosts.3.single() {
            clear_children(&mut commands, dd, &hosts.4);
            if let Some(menu) = state.open_dropdown {
                build_dropdown(&mut commands, dd, menu, &state, &pal, &metrics, font_handle.as_ref());
            }
            cache.last_dropdown = state.open_dropdown;
        }
    }

    // 8. In-place visual sync (positions, sizes, animated toggles, grab sliders, text, colors).
    for (kind, mut node) in &mut visual.0 {
        match *kind {
            OverlayNode::Root => {
                node.left = Val::Px(state.win_x);
                node.top = Val::Px(state.win_y);
                node.width = Val::Px(state.win_w);
                node.height = Val::Px(state.win_h);
            }
            OverlayNode::SidebarPanel => {
                node.width = Val::Px(state.config.style.sidebar_width);
            }
            OverlayNode::Dropdown => {
                node.left = Val::Px(match state.open_dropdown {
                    Some(MenuDrop::View) => 46.0 * metrics.scale,
                    Some(MenuDrop::Help) => 88.0 * metrics.scale,
                    _ => 8.0,
                });
                node.max_height = Val::Px((state.win_h - 80.0).max(160.0));
            }
            OverlayNode::SliderThumb(skey) => {
                let (lo, hi, _, _) = skey.bounds();
                let v = read_slider_val(
                    skey,
                    &state.config,
                    SliderReadRes {
                        air: game_res.1.as_deref(),
                        env_ctrl: game_res.7.as_deref(),
                        sky: game_res.3.as_deref(),
                        ssr_reach: extra_res.1.as_deref(),
                        parallax_depth: extra_res.2.as_deref(),
                        parallax_contrast: extra_res.3.as_deref(),
                    },
                );
                let frac = ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
                // Keep 10 px grab thumb inside the track from edge to edge (~93% span).
                node.left = Val::Percent(frac * 93.0);
            }
            OverlayNode::ToggleKnob(tk) => {
                let slide = state.toggle_slides.get(&tk).copied().unwrap_or_else(|| if is_on(tk, &state.config) { 1.0 } else { 0.0 });
                node.left = Val::Px(2.0 + slide * (metrics.track_w - metrics.track_h));
            }
        }
    }

    let fps_str = if state.fps > 0.0 {
        format!("{:.0} FPS | {:.1} ms", state.fps, state.frame_ms)
    } else {
        "-- FPS | -- ms".into()
    };
    let search_label = if state.search.is_empty() {
        if state.search_focused { "Type to filter...".into() } else { "Search...".into() }
    } else {
        state.search.clone()
    };

    for (kind, mut t, _, mut tc) in &mut visual.1 {
        let (desired_str, desired_col) = match *kind {
            OverlayText::HeaderFps => (fps_str.clone(), pal.text_disabled),
            OverlayText::SearchBox => (
                search_label.clone(),
                if state.search.is_empty() { pal.text_disabled } else { pal.text },
            ),
            OverlayText::ExportNameBox => {
                if state.export_name.is_empty() {
                    (
                        if state.export_name_focused {
                            "Type preset name...".into()
                        } else {
                            "Preset name...".into()
                        },
                        pal.text_disabled,
                    )
                } else {
                    (state.export_name.clone(), pal.text)
                }
            }
            OverlayText::StatusLeft => {
                let dbg_idx = debug_view_index(&state.config);
                if dbg_idx > 0 {
                    (
                        format!(
                            "Vegas Shaders // NVForever | [DEBUG VIEW: {}] | {}",
                            debug_view_name(dbg_idx),
                            state.status_line
                        ),
                        pal.restart_orange,
                    )
                } else {
                    (
                        format!("Vegas Shaders // NVForever | {}", state.status_line),
                        pal.text_disabled,
                    )
                }
            }
            OverlayText::RowLabelSlider(skey) => {
                let base = slider_label(skey);
                let dirty = skey.is_dirty(&state.config, &state.saved_config);
                (if dirty { format!("{base} *") } else { base.to_string() }, pal.text)
            }
            OverlayText::RowLabelToggle(tk) => {
                let base = toggle_label(tk);
                let dirty = match tk {
                    ToggleKey::TonemapEnable => {
                        state.config.visual_preset.enabled != state.saved_config.visual_preset.enabled
                    }
                    ToggleKey::AoMultibounce => {
                        state.config.ao.multibounce != state.saved_config.ao.multibounce
                    }
                    ToggleKey::HeatHazeForce => {
                        state.config.heat_haze.force_strength != state.saved_config.heat_haze.force_strength
                    }
                    ToggleKey::PbrDofEnable => {
                        state.config.depth_of_field.enabled != state.saved_config.depth_of_field.enabled
                    }
                    ToggleKey::PbrDofScatter => {
                        state.config.depth_of_field.scatter_enabled != state.saved_config.depth_of_field.scatter_enabled
                    }
                    ToggleKey::PbrDofDistantBlur => {
                        state.config.depth_of_field.distant_blur != state.saved_config.depth_of_field.distant_blur
                    }
                    ToggleKey::GrassCastShadows => {
                        state.config.grass.cast_shadows != state.saved_config.grass.cast_shadows
                    }
                    ToggleKey::GrassScrubTranslucency => {
                        state.config.grass.scrub_translucency != state.saved_config.grass.scrub_translucency
                    }
                    ToggleKey::GrassLodEnabled => {
                        state.config.grass.lod_enabled != state.saved_config.grass.lod_enabled
                    }
                    ToggleKey::GrassDistanceThinning => {
                        state.config.grass.distance_thinning != state.saved_config.grass.distance_thinning
                    }
                    ToggleKey::GrassHizCull => {
                        state.config.grass.hiz_cull != state.saved_config.grass.hiz_cull
                    }
                    ToggleKey::CloudPhysicalArchetypes => {
                        state.config.clouds.physical_archetypes != state.saved_config.clouds.physical_archetypes
                    }
                    ToggleKey::CloudIbl => {
                        state.config.clouds.cloud_ibl != state.saved_config.clouds.cloud_ibl
                    }
                    ToggleKey::AerialPhysicalLut => {
                        state.config.aerial.physical_lut != state.saved_config.aerial.physical_lut
                    }
                    ToggleKey::PcssSunShadows => {
                        state.config.light_shadows.pcss_sun_shadows != state.saved_config.light_shadows.pcss_sun_shadows
                    }
                    ToggleKey::AoBentNormals => {
                        state.config.ao.bent_normals != state.saved_config.ao.bent_normals
                    }
                    ToggleKey::AirLocalLights => {
                        state.config.air_local.enabled != state.saved_config.air_local.enabled
                    }
                    ToggleKey::PostPhysicalHalation => {
                        state.config.post_extra.physical_halation != state.saved_config.post_extra.physical_halation
                    }
                    ToggleKey::TerrainPomSelfShadow => {
                        state.config.terrain.pom_self_shadow != state.saved_config.terrain.pom_self_shadow
                    }
                    ToggleKey::SsrPbrEnable => {
                        state.config.ssr_pbr.enabled != state.saved_config.ssr_pbr.enabled
                    }
                    ToggleKey::WetnessEnable => {
                        state.config.wetness.enabled != state.saved_config.wetness.enabled
                    }
                    ToggleKey::WetnessForce => {
                        state.config.wetness.force_wetness != state.saved_config.wetness.force_wetness
                    }
                    ToggleKey::SkinSssEnable => {
                        state.config.skin_sss.enabled != state.saved_config.skin_sss.enabled
                    }
                    ToggleKey::FlDeferredEnable => {
                        state.config.flashlight_deferred.enabled != state.saved_config.flashlight_deferred.enabled
                    }
                    ToggleKey::FlDeferredPreview => {
                        state.config.flashlight_deferred.always_on_preview != state.saved_config.flashlight_deferred.always_on_preview
                    }
                    ToggleKey::FlDeferredReplaceForward => {
                        state.config.flashlight_deferred.replace_forward_spot != state.saved_config.flashlight_deferred.replace_forward_spot
                    }
                    ToggleKey::PhysSunEnable => {
                        state.config.physical_celestial.physical_sun != state.saved_config.physical_celestial.physical_sun
                    }
                    ToggleKey::PhysSunArc => {
                        state.config.physical_celestial.physical_sun_arc != state.saved_config.physical_celestial.physical_sun_arc
                    }
                    ToggleKey::PhysSunSeasonalDecl => {
                        state.config.physical_celestial.seasonal_declination != state.saved_config.physical_celestial.seasonal_declination
                    }
                    ToggleKey::PhysSunWeatherCoupling => {
                        state.config.physical_celestial.weather_coupling != state.saved_config.physical_celestial.weather_coupling
                    }
                    ToggleKey::PhysSunTwilight => {
                        state.config.physical_celestial.physical_twilight != state.saved_config.physical_celestial.physical_twilight
                    }
                    ToggleKey::PhysMoonEnable => {
                        state.config.physical_celestial.physical_moon != state.saved_config.physical_celestial.physical_moon
                    }
                    ToggleKey::PhysMoonStarOcclusion => {
                        state.config.physical_celestial.star_moon_occlusion != state.saved_config.physical_celestial.star_moon_occlusion
                    }
                    ToggleKey::SkylightingEnable => {
                        state.config.skylighting.enabled != state.saved_config.skylighting.enabled
                    }
                    ToggleKey::WorldPbrEnable => {
                        state.config.materials.world_pbr_enabled != state.saved_config.materials.world_pbr_enabled
                    }
                    ToggleKey::PresetBypass
                    | ToggleKey::Gfx(_)
                    | ToggleKey::NoInteriorSunShadows
                    | ToggleKey::GrassEnabled
                    | ToggleKey::EnvFreezeClock => false,
                };
                (if dirty { format!("{base} *") } else { base.to_string() }, pal.text)
            }
            OverlayText::SliderValue(skey) => (
                skey.format(read_slider_val(
                    skey,
                    &state.config,
                    SliderReadRes {
                        air: game_res.1.as_deref(),
                        env_ctrl: game_res.7.as_deref(),
                        sky: game_res.3.as_deref(),
                        ssr_reach: extra_res.1.as_deref(),
                        parallax_depth: extra_res.2.as_deref(),
                        parallax_contrast: extra_res.3.as_deref(),
                    },
                )),
                pal.text,
            ),
            OverlayText::ChoiceValue(ck) => (
                choice_display_value(
                    ck,
                    &state.config,
                    game_res.0.as_deref(),
                    game_res.2.as_deref(),
                    game_res.3.as_deref(),
                    game_res.4.as_deref(),
                    game_res.5.as_deref(),
                    game_res.6.as_deref(),
                    game_res.7.as_deref(),
                    game_res.10.as_deref(),
                    game_res.12.as_deref(),
                    extra_res.0.as_deref(),
                ),
                pal.text,
            ),
            OverlayText::ProfilerSummary(idx) => {
                let snap = game_res.8.as_deref();
                let fmt_ms = |v: Option<f32>| match v {
                    Some(ms) => (
                        format!("{ms:.2} ms"),
                        if ms > 16.0 { pal.restart_orange } else { pal.text },
                    ),
                    None => ("--".to_string(), pal.text_disabled),
                };
                match idx {
                    0 => fmt_ms(snap.and_then(|s| s.gpu_ms)),
                    1 => fmt_ms(snap.and_then(|s| s.main_ms)),
                    2 => fmt_ms(snap.and_then(|s| s.render_ms)),
                    3 => fmt_ms(snap.and_then(|s| s.wait_ms)),
                    4 => (fps_str.clone(), pal.text),
                    _ => ("--".into(), pal.text_disabled),
                }
            }
            OverlayText::ProfilerPassName(i) => {
                if let Some((name, _)) = game_res.8.as_deref().and_then(|s| s.passes.get(i)) {
                    (name.clone(), pal.text)
                } else if i == 0 {
                    ("Waiting for GPU pass timestamps...".into(), pal.text_disabled)
                } else {
                    (String::new(), pal.text_disabled)
                }
            }
            OverlayText::ProfilerPassMs(i) => {
                if let Some((_, ms)) = game_res.8.as_deref().and_then(|s| s.passes.get(i)) {
                    (
                        format!("{ms:.3} ms"),
                        if *ms > 4.0 { pal.restart_orange } else { pal.text },
                    )
                } else {
                    (String::new(), pal.text_disabled)
                }
            }
        };
        if t.0 != desired_str {
            t.0 = desired_str;
        }
        if tc.0 != desired_col {
            tc.0 = desired_col;
        }
    }

    for (kind, mut bg, mut bc) in &mut visual.2 {
        match *kind {
            OverlayPaint::SaveBtn => {
                bg.0 = if state.dirty() { pal.warn_btn } else { pal.button };
            }
            OverlayPaint::SearchBox => {
                *bc = BorderColor::all(if state.search_focused { pal.accent } else { pal.border });
                bg.0 = if state.search_focused { pal.frame_bg_hovered } else { pal.field };
            }
            OverlayPaint::ExportNameBox => {
                *bc = BorderColor::all(if state.export_name_focused { pal.accent } else { pal.border });
                bg.0 = if state.export_name_focused { pal.frame_bg_hovered } else { pal.field };
            }
            OverlayPaint::ToggleTrack(tk) => {
                let slide = state.toggle_slides.get(&tk).copied().unwrap_or_else(|| if is_on(tk, &state.config) { 1.0 } else { 0.0 });
                bg.0 = Palette::lerp_color(pal.frame_bg_raw, pal.accent_raw, slide);
            }
            OverlayPaint::ToggleKnob(tk) => {
                let slide = state.toggle_slides.get(&tk).copied().unwrap_or_else(|| if is_on(tk, &state.config) { 1.0 } else { 0.0 });
                bg.0 = Palette::lerp_color(pal.text_disabled_raw, pal.text_raw, slide);
            }
            OverlayPaint::SplitterLine => {
                let active = matches!(state.drag, DragMode::SplitSidebar { .. });
                bg.0 = if active {
                    pal.separator_active
                } else if hovered_splitter {
                    pal.separator_hovered
                } else {
                    Color::NONE
                };
            }
            OverlayPaint::ResizeGrip => {
                let active = matches!(state.drag, DragMode::ResizeWindow { .. });
                bg.0 = if active {
                    pal.accent
                } else if hovered_grip {
                    pal.resize_grip_hovered
                } else {
                    pal.resize_grip
                };
            }
            OverlayPaint::MenuTab(drop) => {
                bg.0 = if state.open_dropdown == Some(drop) { pal.header } else { Color::NONE };
            }
        }
    }
}

fn clear_children(commands: &mut Commands, parent: Entity, children_q: &Query<&Children>) {
    if let Ok(children) = children_q.get(parent) {
        for child in children.iter() {
            commands.entity(child).despawn();
        }
    }
}

fn txt(s: impl Into<String>, px: f32, col: Color, font: Option<&Handle<Font>>) -> (Text, TextFont, TextColor) {
    let mut tf = TextFont { font_size: FontSize::Px(px), ..default() };
    if let Some(h) = font {
        tf = tf.with_font(h.clone());
    }
    (Text::new(s), tf, TextColor(col))
}

#[allow(clippy::too_many_arguments)]
fn spawn_btn(
    p: &mut ChildSpawnerCommands,
    label: &str,
    marker: impl Component,
    width: Option<f32>,
    height: f32,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
) {
    p.spawn((
        UiButton,
        marker,
        Node {
            width: width.map_or(Val::Auto, Val::Px),
            height: Val::Px(height),
            padding: UiRect::horizontal(Val::Px(if width.is_some() { 0.0 } else { 8.0 })),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
            ..default()
        },
        BackgroundColor(pal.button),
        children![txt(label, metrics.font_px, pal.text, font)],
    ));
}

fn spawn_pill_toggle(
    p: &mut ChildSpawnerCommands,
    tk: ToggleKey,
    on: bool,
    pal: &Palette,
    metrics: &Metrics,
) {
    let slide = if on { 1.0 } else { 0.0 };
    p.spawn((
        UiButton,
        ToggleButton(tk),
        OverlayPaint::ToggleTrack(tk),
        Node {
            width: Val::Px(metrics.track_w),
            height: Val::Px(metrics.track_h),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(Palette::lerp_color(pal.frame_bg_raw, pal.accent_raw, slide)),
        BorderColor::all(pal.border),
    ))
    .with_children(|track| {
        track.spawn((
            OverlayNode::ToggleKnob(tk),
            OverlayPaint::ToggleKnob(tk),
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(2.0 + slide * (metrics.track_w - metrics.track_h)),
                top: Val::Px(2.0),
                width: Val::Px(metrics.knob_d),
                height: Val::Px(metrics.knob_d),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(Palette::lerp_color(pal.text_disabled_raw, pal.text_raw, slide)),
            BorderColor::all(Color::NONE),
        ));
    });
}

fn spawn_overlay_shell(
    commands: &mut Commands,
    state: &ShaderOverlayState,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<Handle<Font>>,
) {
    let fref = font.as_ref();
    let r = pal.rounding;
    let frame_r = pal.frame_rounding;
    let top_radius = BorderRadius {
        top_left: Val::Px(r).into(),
        top_right: Val::Px(r).into(),
        bottom_left: Val::ZERO.into(),
        bottom_right: Val::ZERO.into(),
    };

    commands
        .spawn((
            OverlayRoot,
            OverlayNode::Root,
            OverlayVis::Root,
            GlobalZIndex(Z_OVERLAY),
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(state.win_x),
                top: Val::Px(state.win_y),
                width: Val::Px(state.win_w),
                height: Val::Px(state.win_h),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(r)),
                ..default()
            },
            BackgroundColor(pal.window_bg),
            BorderColor::all(pal.border),
        ))
        .with_children(|root| {
            // 1. Centered draggable ImGui Title Bar ("Vegas Shaders")
            root.spawn((
                UiButton,
                DragHandle(DragKind::TitleBar),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0 * metrics.scale),
                    padding: UiRect::horizontal(Val::Px(10.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    border: UiRect::bottom(Val::Px(1.0)),
                    border_radius: top_radius,
                    ..default()
                },
                BackgroundColor(pal.title_bg_active),
                BorderColor::all(pal.border),
            ))
            .with_children(|tb| {
                tb.spawn(Node { width: Val::Px(20.0), ..default() });
                tb.spawn(txt("Vegas Shaders", metrics.font_px, pal.text, fref));
                spawn_btn(tb, "X", TopButton(TopAction::Close), Some(20.0), 18.0, pal, metrics, fref);
            });

            // 2. Menu Bar (File | View | Help  ...  o Unsaved  [Save]  FPS)
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0 * metrics.scale),
                    padding: UiRect::horizontal(Val::Px(8.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(pal.menu_bar_bg),
                BorderColor::all(pal.border),
            ))
            .with_children(|mb| {
                mb.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(2.0),
                    ..default()
                })
                .with_children(|left| {
                    for (drop, lbl) in [(MenuDrop::File, "File"), (MenuDrop::View, "View"), (MenuDrop::Help, "Help")] {
                        left.spawn((
                            UiButton,
                            TopButton(TopAction::ToggleMenu(drop)),
                            OverlayPaint::MenuTab(drop),
                            Node {
                                height: Val::Px(20.0 * metrics.scale),
                                padding: UiRect::horizontal(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(frame_r)),
                                ..default()
                            },
                            BackgroundColor(Color::NONE),
                            BorderColor::all(Color::NONE),
                            children![txt(lbl, metrics.font_px, pal.text, fref)],
                        ));
                    }
                });

                mb.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|right| {
                    right.spawn((
                        OverlayVis::UnsavedTop,
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(5.0),
                            ..default()
                        },
                        if state.dirty() { Visibility::Inherited } else { Visibility::Hidden },
                    ))
                    .with_children(|u| {
                        u.spawn((
                            Node {
                                width: Val::Px(7.0),
                                height: Val::Px(7.0),
                                border_radius: BorderRadius::MAX,
                                ..default()
                            },
                            BackgroundColor(pal.warn_amber),
                        ));
                        u.spawn(txt("Unsaved", metrics.font_px, pal.warn_amber, fref));
                    });

                    right.spawn((
                        UiButton,
                        TopButton(TopAction::Save),
                        OverlayPaint::SaveBtn,
                        Node {
                            height: Val::Px(20.0 * metrics.scale),
                            padding: UiRect::horizontal(Val::Px(10.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(frame_r)),
                            ..default()
                        },
                        BackgroundColor(if state.dirty() { pal.warn_btn } else { pal.button }),
                        BorderColor::all(Color::NONE),
                        children![txt("Save", metrics.font_px, pal.text, fref)],
                    ));

                    right.spawn((OverlayText::HeaderFps, txt("-- FPS | -- ms", metrics.font_px * 0.92, pal.text_disabled, fref)));
                });
            });

            // 3. Two-Panel Split Body (Sidebar Child + 8px Splitter + Content Child)
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                ..default()
            })
            .with_children(|body| {
                // Left child window: pinned Search box + scrollable SidebarHost
                body.spawn((
                    OverlayNode::SidebarPanel,
                    Node {
                        width: Val::Px(state.config.style.sidebar_width),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(Val::Px(8.0)),
                        row_gap: Val::Px(6.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(r)),
                        ..default()
                    },
                    BackgroundColor(pal.child_bg),
                    BorderColor::all(pal.border),
                ))
                .with_children(|sb_panel| {
                    // Search box at top of sidebar
                    sb_panel.spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        ..default()
                    })
                    .with_children(|sr| {
                        sr.spawn((
                            UiButton,
                            TopButton(TopAction::FocusSearch),
                            OverlayPaint::SearchBox,
                            Node {
                                flex_grow: 1.0,
                                height: Val::Px(22.0 * metrics.scale),
                                padding: UiRect::horizontal(Val::Px(8.0)),
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(frame_r)),
                                ..default()
                            },
                            BackgroundColor(pal.field),
                            BorderColor::all(pal.border),
                            children![(OverlayText::SearchBox, txt("Search...", metrics.font_px, pal.text_disabled, fref))],
                        ));
                        sr.spawn((
                            UiButton,
                            TopButton(TopAction::ClearSearch),
                            OverlayVis::ClearSearch,
                            Node {
                                width: Val::Px(22.0 * metrics.scale),
                                height: Val::Px(22.0 * metrics.scale),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(frame_r)),
                                ..default()
                            },
                            BackgroundColor(pal.button),
                            if state.search.is_empty() { Visibility::Hidden } else { Visibility::Inherited },
                            children![txt("x", metrics.font_px, pal.text, fref)],
                        ));
                    });

                    sb_panel.spawn((
                        SidebarHost,
                        OverlayScroll::Sidebar,
                        UiButton,
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            min_height: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(2.0),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                        ScrollPosition::default(),
                    ));
                });

                // Draggable 8 px splitter
                body.spawn((
                    UiButton,
                    DragHandle(DragKind::Splitter),
                    Node {
                        width: Val::Px(8.0),
                        height: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                ))
                .with_children(|sp| {
                    sp.spawn((
                        OverlayPaint::SplitterLine,
                        Pickable::IGNORE,
                        Node {
                            width: Val::Px(2.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                        BorderColor::all(Color::NONE),
                    ));
                });

                // Right child window: ContentHost
                body.spawn((
                    ContentHost,
                    OverlayScroll::Content,
                    Node {
                        flex_grow: 1.0,
                        min_width: Val::Px(200.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                        row_gap: Val::Px(6.0),
                        overflow: Overflow::scroll_y(),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(r)),
                        ..default()
                    },
                    ScrollPosition::default(),
                    BackgroundColor(pal.child_bg),
                    BorderColor::all(pal.border),
                ));
            });

            // 4. Status Bar (separator line + version/status + Unsaved changes + Resize grip)
            root.spawn(Node {
                width: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px(14.0)),
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|sb_wrap| {
                sb_wrap.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(1.0),
                        ..default()
                    },
                    BackgroundColor(pal.separator),
                ));
                sb_wrap.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0 * metrics.scale),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|bar| {
                    bar.spawn((
                        OverlayText::StatusLeft,
                        txt("Vegas Shaders // NVForever | Ready", metrics.font_px * 0.92, pal.text_disabled, fref),
                    ));
                    bar.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(10.0),
                        ..default()
                    })
                    .with_children(|right| {
                        right.spawn((
                            OverlayVis::UnsavedStatus,
                            if state.dirty() { Visibility::Inherited } else { Visibility::Hidden },
                            txt("/!\\ Unsaved changes", metrics.font_px * 0.92, pal.warn_amber, fref),
                        ));
                        right.spawn((
                            UiButton,
                            DragHandle(DragKind::ResizeGrip),
                            OverlayPaint::ResizeGrip,
                            Node {
                                width: Val::Px(12.0),
                                height: Val::Px(12.0),
                                border_radius: BorderRadius::all(Val::Px(2.0)),
                                ..default()
                            },
                            BackgroundColor(pal.resize_grip),
                            BorderColor::all(Color::NONE),
                        ));
                    });
                });
            });

            // 5. Floating Dropdown Popup Anchor
            root.spawn((
                DropdownHost,
                OverlayNode::Dropdown,
                OverlayVis::Dropdown,
                RelativeCursorPosition::default(),
                GlobalZIndex(Z_POPUP),
                FocusPolicy::Block,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(10.0),
                    top: Val::Px(52.0 * metrics.scale),
                    min_width: Val::Px(210.0),
                    max_height: Val::Px((state.win_h - 80.0).max(160.0)),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(6.0)),
                    row_gap: Val::Px(2.0),
                    overflow: Overflow::scroll_y(),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(r)),
                    ..default()
                },
                ScrollPosition::default(),
                BackgroundColor(pal.popup_bg),
                BorderColor::all(pal.border),
                Visibility::Hidden,
            ));
        });
}

fn dropdown_item(
    dd: &mut ChildSpawnerCommands,
    label: &str,
    act: TopAction,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
) {
    dd.spawn((
        UiButton,
        TopButton(act),
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(22.0 * metrics.scale),
            padding: UiRect::horizontal(Val::Px(8.0)),
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        children![txt(label, metrics.font_px, pal.text, font)],
    ));
}

fn dropdown_sep(dd: &mut ChildSpawnerCommands, pal: &Palette) {
    dd.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            margin: UiRect::vertical(Val::Px(3.0)),
            ..default()
        },
        BackgroundColor(pal.separator),
    ));
}

fn build_dropdown(
    commands: &mut Commands,
    host: Entity,
    menu: MenuDrop,
    state: &ShaderOverlayState,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
) {
    commands.entity(host).with_children(|dd| {
        match menu {
            MenuDrop::File => {
                dropdown_item(dd, "Save (ShaderSettings.toml)", TopAction::Save, pal, metrics, font);
                dropdown_item(dd, "Reload from disk", TopAction::Reload, pal, metrics, font);
                dropdown_item(dd, "Export preset (.toml)", TopAction::ExportPreset, pal, metrics, font);
                dropdown_item(dd, "Reset current page", TopAction::ResetPage, pal, metrics, font);
                dropdown_sep(dd, pal);
                dropdown_item(dd, "Close [Esc]", TopAction::Close, pal, metrics, font);
            }
            MenuDrop::View => {
                dd.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(24.0 * metrics.scale),
                    padding: UiRect::horizontal(Val::Px(8.0)),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|sz| {
                    sz.spawn(txt("Text size", metrics.font_px, pal.text, font));
                    sz.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        ..default()
                    })
                    .with_children(|btns| {
                        spawn_btn(btns, "A-", TopButton(TopAction::ScaleText(-1)), Some(26.0), 20.0 * metrics.scale, pal, metrics, font);
                        btns.spawn(txt(format!("{:.0}%", state.config.style.text_scale * 100.0), metrics.font_px, pal.text_disabled, font));
                        spawn_btn(btns, "A+", TopButton(TopAction::ScaleText(1)), Some(26.0), 20.0 * metrics.scale, pal, metrics, font);
                    });
                });
                dropdown_item(dd, "Reset sidebar width (260 px)", TopAction::ResetSidebarWidth, pal, metrics, font);
                dropdown_sep(dd, pal);
                dd.spawn(Node {
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                    ..default()
                })
                .with_children(|h| {
                    h.spawn(txt("SKIN", metrics.font_px * 0.85, pal.text_disabled, font));
                });
                for (i, sk) in BUILT_IN_SKINS.iter().enumerate() {
                    let active = sk.name.eq_ignore_ascii_case(&state.config.style.skin);
                    let lbl = if active { format!("* {}", sk.name) } else { format!("  {}", sk.name) };
                    dd.spawn((
                        UiButton,
                        SkinSelect(i),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(21.0 * metrics.scale),
                            padding: UiRect::horizontal(Val::Px(8.0)),
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                            ..default()
                        },
                        BackgroundColor(if active { pal.header } else { Color::NONE }),
                        children![txt(lbl, metrics.font_px, if active { pal.accent } else { pal.text }, font)],
                    ));
                }
            }
            MenuDrop::Help => {
                dd.spawn((
                    UiButton,
                    PageSelect(PageId::Status),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(22.0 * metrics.scale),
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        align_items: AlignItems::Center,
                        border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    children![txt("Status / Overview", metrics.font_px, pal.text, font)],
                ));
                dropdown_sep(dd, pal);
                dropdown_item(dd, "Reset all settings to defaults", TopAction::ResetAll, pal, metrics, font);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn build_sidebar(
    commands: &mut Commands,
    host: Entity,
    state: &ShaderOverlayState,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
    graphics: Option<&Graphics>,
    grass_cfg: Option<&crate::grass::GrassConfig>,
) {
    commands.entity(host).with_children(|sb| {
        for folder in FolderId::ALL {
            let collapsed = state.collapsed_folders[folder.index()];
            let arrow = if collapsed { ">" } else { "v" };
            let dirty = state.folder_dirty(folder);
            let upper = folder.label().to_ascii_uppercase();
            let title = if dirty { format!("{upper} *") } else { upper };
            sb.spawn((
                UiButton,
                FolderToggle(folder),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(20.0 * metrics.scale),
                    padding: UiRect::horizontal(Val::Px(4.0)),
                    margin: UiRect::top(Val::Px(6.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::NONE),
                children![
                    txt(title, metrics.font_px * 0.85, pal.text_disabled, font),
                    txt(arrow, metrics.font_px * 0.85, pal.text_disabled, font),
                ],
            ));
            if collapsed {
                continue;
            }
            for &pid in folder.pages() {
                let active = state.search.is_empty() && state.active_page == pid;
                let p_dirty = state.page_dirty(pid);
                let label = if p_dirty { format!("{} *", pid.label()) } else { pid.label().to_string() };
                sb.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(23.0 * metrics.scale),
                    padding: UiRect::horizontal(Val::Px(8.0)),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                    ..default()
                })
                .insert(BackgroundColor(if active { pal.header } else { Color::NONE }))
                .with_children(|row| {
                    if let Some(gk) = pid.primary_switch() {
                        spawn_pill_toggle(row, ToggleKey::Gfx(gk), graphics.is_some_and(|g| gk.get(g)), pal, metrics);
                    } else if pid == PageId::DepthOfField {
                        spawn_pill_toggle(row, ToggleKey::PbrDofEnable, state.config.depth_of_field.enabled, pal, metrics);
                    } else if pid == PageId::Grass {
                        spawn_pill_toggle(row, ToggleKey::GrassEnabled, grass_cfg.is_some_and(|g| g.enabled), pal, metrics);
                    }
                    row.spawn((
                        UiButton,
                        PageSelect(pid),
                        Node {
                            flex_grow: 1.0,
                            height: Val::Percent(100.0),
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        children![txt(label, metrics.font_px, if active { pal.text } else { pal.muted(0.35) }, font)],
                    ));
                });
            }
        }
    });
}

enum RowSpec {
    Toggle { label: &'static str, key: ToggleKey, restart: bool },
    Slider { label: &'static str, key: SliderKey, revertable: bool },
    Choice { label: &'static str, key: ChoiceKey, restart: bool },
    Action { label: &'static str, button: &'static str, action: TopAction },
    TextInput { label: &'static str, action: TopAction, text: OverlayText, paint: OverlayPaint },
    SubHeader(&'static str),
    Note(&'static str),
}

fn slider_label(skey: SliderKey) -> &'static str {
    match skey {
        SliderKey::SkyBrightness => "Sky brightness",
        SliderKey::SunSkyContrast => "Sun / sky contrast (Physical)",
        SliderKey::CloudShadowStrength => "Cloud shadow strength",
        SliderKey::MicroShadowStrength => "Micro-shadowing (AO/normal)",
        SliderKey::SkylightStrength => "Skylight occlusion strength",
        SliderKey::SkylightMinFloor => "Min sky floor under roofs",
        SliderKey::SkylightRainOcclusion => "Roof rain occlusion (wetness)",
        SliderKey::NormalReliefStrength => "Normal-map relief strength",
        SliderKey::CavityStrength => "Texture cavity AO strength",
        SliderKey::WorldPbrStrength => "Procedural material PBR strength",
        SliderKey::FoliageSpecularStrength => "Foliage waxy specular strength",
        SliderKey::SkySaturation => "Sky saturation",
        SliderKey::PhysicalIblScale => "Physical sky IBL intensity",
        SliderKey::NightSkyDetailScale => "Night star/moon detail",
        SliderKey::CloudDensity => "Cloud density scale",
        SliderKey::CloudSteps => "March steps budget",
        SliderKey::CloudShape => "Base shape relief",
        SliderKey::CloudErosion => "Edge erosion",
        SliderKey::CloudWisp => "High wisp strength",
        SliderKey::CloudSunColour => "Sunlight colour share",
        SliderKey::CloudNightPull => "Moonlight night pull",
        SliderKey::CloudForward => "Forward scatter lobe",
        SliderKey::CloudBackscatter => "Backscatter floor",
        SliderKey::CloudSunGain => "Direct sun gain",
        SliderKey::CloudLevelWeight => "Horizon level weight",
        SliderKey::CloudPowder => "Powder sugar contrast",
        SliderKey::FogDensity => "Fog density scale",
        SliderKey::FogPower => "Fog power scale",
        SliderKey::PresetFogDensity => "Preset fog density",
        SliderKey::DesertHazeScale => "Desert haze scale",
        SliderKey::AerialStrength => "Aerial scattering strength",
        SliderKey::AerialDomeMix => "Aerial sky-colour mix",
        SliderKey::AerialLobe => "Aerial sun forward lobe",
        SliderKey::HazeDensity => "Desert haze thickness",
        SliderKey::HazeSunMix => "Desert haze sun tint mix",
        SliderKey::HeatAmplitude => "Heat shimmer amplitude",
        SliderKey::HeatHorizShare => "Heat horizontal share",
        SliderKey::HeatFarStart => "Heat fade start distance",
        SliderKey::HeatFarFull => "Heat fade full distance",
        SliderKey::BendSamples => "Sample multiplier",
        SliderKey::BendThickness => "Surface thickness",
        SliderKey::BendBilinear => "Bilinear threshold",
        SliderKey::BendContrast => "Shadow contrast",
        SliderKey::LightShadowMaxLights => "Max shadow-casting lamps",
        SliderKey::LightShadowDraws => "Lamp updates per frame",
        SliderKey::AoStrength => "AO strength scale",
        SliderKey::AoRadius => "AO world radius",
        SliderKey::AoLamps => "AO unshadowed lamps weight",
        SliderKey::AoExponent => "AO falloff exponent",
        SliderKey::AoFadeStart => "AO fade start",
        SliderKey::AoFadeEnd => "AO fade end",
        SliderKey::SsgiStrength => "SSGI bounce strength",
        SliderKey::SsgiRadius => "SSGI trace radius scale",
        SliderKey::DistantLightsBrightness => "Distant glow brightness",
        SliderKey::DistantLightsShimmer => "Distant glow shimmer",
        SliderKey::DistantLightsHalo => "Distant glow halo share",
        SliderKey::AirStrength => "Volumetric light strength",
        SliderKey::ShaftsScale => "Light shafts / air scale",
        SliderKey::ShaftsLength => "Sun shafts ray length",
        SliderKey::ShaftsSourceRadius => "Sun shafts disc radius",
        SliderKey::FidelityStage => "Physical fidelity",
        SliderKey::DaylightTint => "Daylight weather tint",
        SliderKey::TonemapExposure => "Exposure (EV)",
        SliderKey::TonemapContrast => "Contrast",
        SliderKey::TonemapHighlights => "Highlight roll-off",
        SliderKey::TonemapTemperature => "Temperature (white balance)",
        SliderKey::TonemapTint => "Tint (green / magenta)",
        SliderKey::TonemapSaturation => "Post saturation",
        SliderKey::LutStrength => "LUT strength",
        SliderKey::Section(SectionSlot::Shadows, SectionField::Saturation) => "Shadows saturation",
        SliderKey::Section(SectionSlot::Shadows, SectionField::Gamma) => "Shadows gamma",
        SliderKey::Section(SectionSlot::Shadows, SectionField::Gain) => "Shadows gain",
        SliderKey::Section(SectionSlot::Shadows, SectionField::Lift) => "Shadows lift",
        SliderKey::Section(SectionSlot::Midtones, SectionField::Saturation) => "Midtones saturation",
        SliderKey::Section(SectionSlot::Midtones, SectionField::Gamma) => "Midtones gamma",
        SliderKey::Section(SectionSlot::Midtones, SectionField::Gain) => "Midtones gain",
        SliderKey::Section(SectionSlot::Midtones, SectionField::Lift) => "Midtones lift",
        SliderKey::Section(SectionSlot::Highlights, SectionField::Saturation) => "Highlights saturation",
        SliderKey::Section(SectionSlot::Highlights, SectionField::Gamma) => "Highlights gamma",
        SliderKey::Section(SectionSlot::Highlights, SectionField::Gain) => "Highlights gain",
        SliderKey::Section(SectionSlot::Highlights, SectionField::Lift) => "Highlights lift",
        SliderKey::BloomIntensity => "Bloom intensity",
        SliderKey::BloomThreshold => "Bloom threshold offset",
        SliderKey::BloomHalation => "Halation (low-freq)",
        SliderKey::PostBloomKnee => "Bloom knee softness",
        SliderKey::PostBrightPass => "HDR neon bright-pass",
        SliderKey::PostSharpening => "Sharpening scale",
        SliderKey::PostWarmth => "Warmth",
        SliderKey::PostVignette => "Vignette",
        SliderKey::PostFilmGrain => "Film grain",
        SliderKey::TaaCameraLocked => "TAA camera lock reach",
        SliderKey::AdaptEvBias => "Adaptation EV bias",
        SliderKey::AdaptSpeed => "Adaptation speed",
        SliderKey::WaterCausticStrength => "Water caustics strength",
        SliderKey::WaterSkyReflect => "Water sky reflection scale",
        SliderKey::GrassDensityScale => "Grass density",
        SliderKey::GrassMinSize => "Grass spacing (lower = denser)",
        SliderKey::GrassWindScale => "Grass wind sway scale",
        SliderKey::GrassFadeStartScale => "Grass fade start scale",
        SliderKey::GrassFadeRangeScale => "Grass fade range scale",
        SliderKey::GrassLodDistance => "LOD card switch distance",
        SliderKey::GrassThinStart => "Distance thinning start",
        SliderKey::GrassThinStrength => "Distance thinning strength",
        SliderKey::Lighting(LightingPeriod::Day, LightingField::Sun) => "Day direct light",
        SliderKey::Lighting(LightingPeriod::Day, LightingField::Sky) => "Day sky / IBL",
        SliderKey::Lighting(LightingPeriod::Day, LightingField::Ambient) => "Day ambient",
        SliderKey::Lighting(LightingPeriod::Day, LightingField::Ao) => "Day AO strength",
        SliderKey::Lighting(LightingPeriod::Sunset, LightingField::Sun) => "Sunset direct light",
        SliderKey::Lighting(LightingPeriod::Sunset, LightingField::Sky) => "Sunset sky / IBL",
        SliderKey::Lighting(LightingPeriod::Sunset, LightingField::Ambient) => "Sunset ambient",
        SliderKey::Lighting(LightingPeriod::Sunset, LightingField::Ao) => "Sunset AO strength",
        SliderKey::Lighting(LightingPeriod::Night, LightingField::Sun) => "Night direct light",
        SliderKey::Lighting(LightingPeriod::Night, LightingField::Sky) => "Night sky / IBL",
        SliderKey::Lighting(LightingPeriod::Night, LightingField::Ambient) => "Night ambient",
        SliderKey::Lighting(LightingPeriod::Night, LightingField::Ao) => "Night AO strength",
        SliderKey::Lighting(LightingPeriod::Interior, LightingField::Sun) => "Interior direct light",
        SliderKey::Lighting(LightingPeriod::Interior, LightingField::Sky) => "Interior sky / IBL",
        SliderKey::Lighting(LightingPeriod::Interior, LightingField::Ambient) => "Interior ambient",
        SliderKey::Lighting(LightingPeriod::Interior, LightingField::Ao) => "Interior AO strength",
        SliderKey::DofAperture => "Aperture (f-stop)",
        SliderKey::DofFocalLength => "Focal length",
        SliderKey::DofSensorSize => "Sensor width",
        SliderKey::DofCropFactor => "Crop factor",
        SliderKey::DofLensBreathing => "Lens breathing",
        SliderKey::DofMaxBlur => "Max CoC radius",
        SliderKey::DofNearBlur => "Near blur scale",
        SliderKey::DofFarBlur => "Far blur scale",
        SliderKey::DofManualFocus => "Manual focus (0=Auto)",
        SliderKey::DofFocusSpeed => "Focus rack time",
        SliderKey::DofFocusDeadband => "Focus deadband",
        SliderKey::DofBokehBlades => "Aperture blades",
        SliderKey::DofBladeCurvature => "Blade curvature",
        SliderKey::DofApertureRotation => "Aperture rotation",
        SliderKey::DofAnamorphicSqueeze => "Anamorphic squeeze",
        SliderKey::DofCatEye => "Cat's-eye compression",
        SliderKey::DofPupilClipping => "Exit-pupil clipping",
        SliderKey::DofOpticalVignetting => "Optical vignetting",
        SliderKey::DofBokehDistortion => "Bokeh distortion",
        SliderKey::DofSphericalAberration => "Spherical aberration",
        SliderKey::DofChromaticAberration => "Longitudinal CA (LoCA)",
        SliderKey::DofOnionRing => "Aspheric onion rings",
        SliderKey::DofBokehHighlight => "HDR highlight knee",
        SliderKey::DofScatterThreshold => "Scatter threshold",
        SliderKey::DofScatterIntensity => "Scatter intensity",
        SliderKey::DofScatterMaxSprites => "Max bokeh sprites",
        SliderKey::DofDiffraction => "Diffraction starburst",
        SliderKey::DofTemporalStability => "Temporal stability",
        SliderKey::DofWeaponBlur => "Hip weapon near blur",
        SliderKey::DofAdsApertureScale => "ADS aperture scale",
        SliderKey::DofAdsWeaponBlur => "ADS weapon near blur",
        SliderKey::DofAdsClearRadius => "ADS sight clear zone",
        SliderKey::DofPipBoyBlur => "Pip-Boy world blur",
        SliderKey::DofPipBoyFocus => "Pip-Boy focus distance",
        SliderKey::DofDialogueAperture => "Dialogue f-stop",
        SliderKey::DofDistantStart => "Distant blur start",
        SliderKey::DofDistantEnd => "Distant blur end",
        SliderKey::DofDistantStrength => "Distant blur strength",
        SliderKey::CloudCirrusScale => "High-altitude cirrus (8 km)",
        SliderKey::PcssSunSoftness => "PCSS sun softness",
        SliderKey::AirLocalStrength => "Local light haze strength",
        SliderKey::TerrainPomShadowStrength => "POM self-shadow strength",
        SliderKey::SsrPbrStrength => "SSR reflection strength",
        SliderKey::SsrPbrMaxRoughness => "SSR max roughness",
        SliderKey::SsrPbrThickness => "SSR ray thickness",
        SliderKey::SsrPbrEdgeFade => "SSR edge fade",
        SliderKey::WetnessAmount => "Wetness intensity",
        SliderKey::WetnessPuddleCoverage => "Puddle coverage",
        SliderKey::WetnessRainRipples => "Raindrop ripples",
        SliderKey::WetnessPorosity => "Porosity darkening",
        SliderKey::WetnessPuddleRoughness => "Puddle gloss (roughness)",
        SliderKey::WetnessWaterlineHeight => "Shoreline wet height",
        SliderKey::SkinSssStrength => "Skin scatter strength",
        SliderKey::SkinSssRadiusMm => "Skin scatter radius",
        SliderKey::SkinSssAlbedoDetail => "Skin pore/albedo detail",
        SliderKey::SkinSssDepthFollow => "Skin depth tightness",
        SliderKey::SkinSssNormalFollow => "Skin normal follow",
        SliderKey::SkinSssSpecProtect => "Skin specular protect",
        SliderKey::SkinSssWarmth => "Skin subsurface warmth",
        SliderKey::FlIntensity => "Flashlight intensity",
        SliderKey::FlRange => "Flashlight range",
        SliderKey::FlOuterAngle => "Flashlight cone angle",
        SliderKey::FlInnerRatio => "Flashlight hotspot ratio",
        SliderKey::FlFalloff => "Flashlight falloff",
        SliderKey::FlHotspotLimit => "Flashlight hotspot cap",
        SliderKey::FlCookieStrength => "Flashlight lens cookie",
        SliderKey::FlContactShadows => "Flashlight contact shadows",
        SliderKey::FlVolumetric => "Flashlight volumetric shaft",
        SliderKey::TerrainParallaxDepth => "Terrain parallax depth",
        SliderKey::TerrainParallaxContrast => "Terrain parallax contrast",
        SliderKey::AuthoredSsrReach => "Authored SSR roughness reach",
        SliderKey::SunNoonElevation => "Sun noon elevation",
        SliderKey::SunAzimuthOffset => "Sun azimuth offset",
        SliderKey::PhysSunStrength => "Physical sun strength",
        SliderKey::PhysSunAmbientBalance => "Sun ambient balance",
        SliderKey::PhysMoonStrength => "Physical moon strength",
        SliderKey::PhysMoonAmbientBalance => "Moon ambient balance",
        SliderKey::PhysMoonSkyGlow => "Lunar sky aureole",
        SliderKey::MoonBrightness => "Moon disc brightness",
        SliderKey::StarStrength => "Starfield brightness",
        SliderKey::StarTwinkleScale => "Star twinkle intensity",
        SliderKey::EnvGameHour => "Game hour (00:00-23:57)",
    }
}

fn toggle_label(tk: ToggleKey) -> &'static str {
    match tk {
        ToggleKey::Gfx(GfxBoolKey::NightSkyDetail) => "Night sky detail",
        ToggleKey::Gfx(GfxBoolKey::PhysicalPbr) => "Physical PBR lighting",
        ToggleKey::Gfx(GfxBoolKey::VolumetricClouds) => "Volumetric clouds",
        ToggleKey::Gfx(GfxBoolKey::CloudShadows) => "Cloud shadows",
        ToggleKey::Gfx(GfxBoolKey::AerialPerspective) => "Aerial perspective",
        ToggleKey::Gfx(GfxBoolKey::DesertHaze) => "Desert haze",
        ToggleKey::Gfx(GfxBoolKey::HeatHaze) => "Heat haze",
        ToggleKey::Gfx(GfxBoolKey::ScreenSpaceShadows) => "Screen-space shadows (Bend)",
        ToggleKey::Gfx(GfxBoolKey::TerrainShadows) => "Terrain shadows",
        ToggleKey::Gfx(GfxBoolKey::FineShadows) => "Longer shadows (Fine)",
        ToggleKey::NoInteriorSunShadows => "No sun shadows indoors",
        ToggleKey::Gfx(GfxBoolKey::SubsurfaceScattering) => "Legacy forward SSS",
        ToggleKey::Gfx(GfxBoolKey::AmbientOcclusion) => "Ambient occlusion",
        ToggleKey::Gfx(GfxBoolKey::Ssgi) => "SSGI bounce light",
        ToggleKey::Gfx(GfxBoolKey::MeshTerrainBlend) => "Mesh-terrain blend",
        ToggleKey::Gfx(GfxBoolKey::DistantLights) => "Distant lights",
        ToggleKey::Gfx(GfxBoolKey::VolumetricLight) => "Volumetric light",
        ToggleKey::Gfx(GfxBoolKey::LightShafts) => "Sun shafts",
        ToggleKey::Gfx(GfxBoolKey::Bloom) => "Bloom",
        ToggleKey::Gfx(GfxBoolKey::Glow) => "Light glow (HDR)",
        ToggleKey::Gfx(GfxBoolKey::EyeAdaptation) => "Eye adaptation",
        ToggleKey::Gfx(GfxBoolKey::NeonGlow) => "Neon glow",
        ToggleKey::Gfx(GfxBoolKey::Sharpen) => "Sharpening (CAS)",
        ToggleKey::Gfx(GfxBoolKey::Anisotropic) => "Anisotropic filtering 16x",
        ToggleKey::Gfx(GfxBoolKey::AuthoredMaterials) => "Authored PBR materials",
        ToggleKey::Gfx(GfxBoolKey::ScreenSpaceReflections) => "Screen-space reflections (authored)",
        ToggleKey::Gfx(GfxBoolKey::RtBounceLight) => "Ray-traced bounce light",
        ToggleKey::Gfx(GfxBoolKey::RtBounceOutdoors) => "Bounce light outdoors",
        ToggleKey::Gfx(GfxBoolKey::RtLampShadows) => "Ray-traced lamp shadows",
        ToggleKey::Gfx(GfxBoolKey::WaterMirror) => "Water mirror reflections",
        ToggleKey::Gfx(GfxBoolKey::WaterReflections) => "SSR water reflections",
        ToggleKey::Gfx(GfxBoolKey::WaterEffects) => "Water effects / caustics",
        ToggleKey::Gfx(GfxBoolKey::TerrainHeightBlend) => "Terrain height blend",
        ToggleKey::Gfx(GfxBoolKey::TerrainAntiTiling) => "Terrain anti-tiling",
        ToggleKey::Gfx(GfxBoolKey::TerrainParallax) => "Terrain parallax",
        ToggleKey::PresetBypass => "A/B bypass (compare Default)",
        ToggleKey::TonemapEnable => "Live preset override",
        ToggleKey::AoMultibounce => "AO colored multibounce",
        ToggleKey::HeatHazeForce => "Force full heat haze strength",
        ToggleKey::PbrDofEnable => "Enable Modern PBR DoF",
        ToggleKey::PbrDofScatter => "GPU HDR bokeh scatter",
        ToggleKey::PbrDofDistantBlur => "Distant terrain blur",
        ToggleKey::GrassEnabled => "Enable grass",
        ToggleKey::GrassCastShadows => "Grass Cascade-0 shadows",
        ToggleKey::GrassScrubTranslucency => "Grass scrub translucency",
        ToggleKey::GrassLodEnabled => "Distance LOD cards (GPU)",
        ToggleKey::GrassDistanceThinning => "Distance thinning (GPU)",
        ToggleKey::GrassHizCull => "Hi-Z occlusion culling (GPU)",
        ToggleKey::CloudPhysicalArchetypes => "Physical cloud archetypes",
        ToggleKey::CloudIbl => "Cloud-aware sky IBL",
        ToggleKey::AerialPhysicalLut => "Physical 3D Aerial LUT",
        ToggleKey::PcssSunShadows => "PCSS contact-hardening sun",
        ToggleKey::AoBentNormals => "GTAO bent normals (IBL)",
        ToggleKey::AirLocalLights => "Volumetric local lights",
        ToggleKey::PostPhysicalHalation => "Physical solar halation",
        ToggleKey::TerrainPomSelfShadow => "Terrain POM self-shadow",
        ToggleKey::SsrPbrEnable => "Universal PBR SSR (G-Buffer)",
        ToggleKey::WetnessEnable => "Screen-space wetness & puddles",
        ToggleKey::WetnessForce => "Force wet preview (dry weather)",
        ToggleKey::SkinSssEnable => "Burley Skin SSS (G-Buffer, MSAA-safe)",
        ToggleKey::FlDeferredEnable => "Deferred PBR tactical flashlight",
        ToggleKey::FlDeferredPreview => "Flashlight always-on preview",
        ToggleKey::FlDeferredReplaceForward => "Replace legacy forward spot light",
        ToggleKey::PhysSunEnable => "Physical Sun optics (live)",
        ToggleKey::PhysSunArc => "Physical east-south-west sun arc",
        ToggleKey::PhysSunSeasonalDecl => "Seasonal Mojave declination",
        ToggleKey::PhysSunWeatherCoupling => "Weather clearness coupling",
        ToggleKey::PhysSunTwilight => "Physical twilight & shadow clamp",
        ToggleKey::PhysMoonEnable => "Physical Moon optics (phase & harvest)",
        ToggleKey::PhysMoonStarOcclusion => "Occlude stars behind moon disc",
        ToggleKey::SkylightingEnable => "World-space skylighting & roof occlusion",
        ToggleKey::WorldPbrEnable => "Procedural world/weapon PBR synthesis",
        ToggleKey::EnvFreezeClock => "Freeze time-of-day clock",
    }
}

fn slider_row(key: SliderKey) -> RowSpec {
    RowSpec::Slider { label: slider_label(key), key, revertable: true }
}

fn section_rows(heading: &'static str, slot: SectionSlot, out: &mut Vec<RowSpec>) {
    out.push(RowSpec::SubHeader(heading));
    for field in [SectionField::Saturation, SectionField::Gamma, SectionField::Gain, SectionField::Lift] {
        out.push(slider_row(SliderKey::Section(slot, field)));
    }
}

fn lighting_period_rows(heading: &'static str, period: LightingPeriod, out: &mut Vec<RowSpec>) {
    out.push(RowSpec::SubHeader(heading));
    for field in [LightingField::Sun, LightingField::Sky, LightingField::Ambient, LightingField::Ao] {
        out.push(slider_row(SliderKey::Lighting(period, field)));
    }
}

fn page_rows(page: PageId) -> Vec<RowSpec> {
    match page {
        PageId::Sky => vec![
            RowSpec::SubHeader("Sky & Atmosphere"),
            slider_row(SliderKey::SkyBrightness),
            slider_row(SliderKey::SunSkyContrast),
            slider_row(SliderKey::SkySaturation),
            slider_row(SliderKey::PhysicalIblScale),
            slider_row(SliderKey::NightSkyDetailScale),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::NightSkyDetail)), key: ToggleKey::Gfx(GfxBoolKey::NightSkyDetail), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::PhysicalPbr)), key: ToggleKey::Gfx(GfxBoolKey::PhysicalPbr), restart: true },
            RowSpec::SubHeader("Physical Sun"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysSunEnable), key: ToggleKey::PhysSunEnable, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysSunArc), key: ToggleKey::PhysSunArc, restart: false },
            slider_row(SliderKey::SunNoonElevation),
            slider_row(SliderKey::SunAzimuthOffset),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysSunSeasonalDecl), key: ToggleKey::PhysSunSeasonalDecl, restart: false },
            slider_row(SliderKey::PhysSunStrength),
            slider_row(SliderKey::PhysSunAmbientBalance),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysSunWeatherCoupling), key: ToggleKey::PhysSunWeatherCoupling, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysSunTwilight), key: ToggleKey::PhysSunTwilight, restart: false },
            RowSpec::SubHeader("Physical Moon & Stars"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysMoonEnable), key: ToggleKey::PhysMoonEnable, restart: false },
            slider_row(SliderKey::PhysMoonStrength),
            slider_row(SliderKey::PhysMoonAmbientBalance),
            slider_row(SliderKey::PhysMoonSkyGlow),
            slider_row(SliderKey::MoonBrightness),
            slider_row(SliderKey::StarStrength),
            slider_row(SliderKey::StarTwinkleScale),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PhysMoonStarOcclusion), key: ToggleKey::PhysMoonStarOcclusion, restart: false },
        ],
        PageId::Clouds => vec![
            RowSpec::SubHeader("Clouds"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::VolumetricClouds)), key: ToggleKey::Gfx(GfxBoolKey::VolumetricClouds), restart: false },
            RowSpec::Choice { label: "Cloud quality level", key: ChoiceKey::CloudLevel, restart: false },
            RowSpec::Choice { label: "Cloud height", key: ChoiceKey::CloudHeight, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::CloudShadows)), key: ToggleKey::Gfx(GfxBoolKey::CloudShadows), restart: false },
            RowSpec::SubHeader("Physical Cloud Suite"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::CloudPhysicalArchetypes), key: ToggleKey::CloudPhysicalArchetypes, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::CloudIbl), key: ToggleKey::CloudIbl, restart: false },
            slider_row(SliderKey::CloudCirrusScale),
            RowSpec::Note("Turning Physical cloud archetypes OFF falls back live to the classic refined cloud march."),
            RowSpec::SubHeader("Cloud Shape & Coverage"),
            RowSpec::Choice { label: "Force cloud type", key: ChoiceKey::CloudForcedType, restart: false },
            slider_row(SliderKey::CloudDensity),
            slider_row(SliderKey::CloudSteps),
            slider_row(SliderKey::CloudShape),
            slider_row(SliderKey::CloudErosion),
            slider_row(SliderKey::CloudWisp),
            RowSpec::SubHeader("Cloud Lighting & Phase"),
            slider_row(SliderKey::CloudSunColour),
            slider_row(SliderKey::CloudNightPull),
            slider_row(SliderKey::CloudForward),
            slider_row(SliderKey::CloudBackscatter),
            slider_row(SliderKey::CloudSunGain),
            slider_row(SliderKey::CloudLevelWeight),
            slider_row(SliderKey::CloudPowder),
        ],
        PageId::Fog => vec![
            RowSpec::SubHeader("Outdoor Fog & Haze"),
            slider_row(SliderKey::FogDensity),
            slider_row(SliderKey::FogPower),
            slider_row(SliderKey::PresetFogDensity),
            slider_row(SliderKey::DesertHazeScale),
            RowSpec::Note("Fog density scale thins fade alpha (<1); Preset fog density pulls/pushes fog distance."),
            RowSpec::SubHeader("Aerial Perspective"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::AerialPerspective)), key: ToggleKey::Gfx(GfxBoolKey::AerialPerspective), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::AerialPhysicalLut), key: ToggleKey::AerialPhysicalLut, restart: false },
            slider_row(SliderKey::AerialStrength),
            slider_row(SliderKey::AerialDomeMix),
            slider_row(SliderKey::AerialLobe),
            RowSpec::SubHeader("Desert Haze"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::DesertHaze)), key: ToggleKey::Gfx(GfxBoolKey::DesertHaze), restart: false },
            slider_row(SliderKey::HazeDensity),
            slider_row(SliderKey::HazeSunMix),
            RowSpec::SubHeader("Heat Shimmer"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::HeatHaze)), key: ToggleKey::Gfx(GfxBoolKey::HeatHaze), restart: false },
            slider_row(SliderKey::HeatAmplitude),
            slider_row(SliderKey::HeatHorizShare),
            slider_row(SliderKey::HeatFarStart),
            slider_row(SliderKey::HeatFarFull),
            RowSpec::Toggle { label: toggle_label(ToggleKey::HeatHazeForce), key: ToggleKey::HeatHazeForce, restart: false },
        ],
        PageId::VolumetricLight => vec![
            RowSpec::SubHeader("Volumetric Air & Dust"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::VolumetricLight)), key: ToggleKey::Gfx(GfxBoolKey::VolumetricLight), restart: false },
            RowSpec::Slider { label: slider_label(SliderKey::AirStrength), key: SliderKey::AirStrength, revertable: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::AirLocalLights), key: ToggleKey::AirLocalLights, restart: false },
            slider_row(SliderKey::AirLocalStrength),
            RowSpec::SubHeader("Sun Shafts"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::LightShafts)), key: ToggleKey::Gfx(GfxBoolKey::LightShafts), restart: false },
            slider_row(SliderKey::ShaftsScale),
            slider_row(SliderKey::ShaftsLength),
            slider_row(SliderKey::ShaftsSourceRadius),
        ],
        PageId::Shadows => vec![
            RowSpec::SubHeader("Bend Contact Shadows"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::ScreenSpaceShadows)), key: ToggleKey::Gfx(GfxBoolKey::ScreenSpaceShadows), restart: false },
            slider_row(SliderKey::BendSamples),
            slider_row(SliderKey::BendThickness),
            slider_row(SliderKey::BendBilinear),
            slider_row(SliderKey::BendContrast),
            RowSpec::SubHeader("Sun Cascades & PCSS"),
            RowSpec::Choice { label: "Sun shadows", key: ChoiceKey::SunShadows, restart: false },
            RowSpec::Choice { label: "Shadow resolution", key: ChoiceKey::ShadowResolution, restart: false },
            RowSpec::Choice { label: "Shadow filtering", key: ChoiceKey::ShadowFilter, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::PcssSunShadows), key: ToggleKey::PcssSunShadows, restart: false },
            slider_row(SliderKey::PcssSunSoftness),
            slider_row(SliderKey::CloudShadowStrength),
            slider_row(SliderKey::MicroShadowStrength),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::TerrainShadows)), key: ToggleKey::Gfx(GfxBoolKey::TerrainShadows), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::FineShadows)), key: ToggleKey::Gfx(GfxBoolKey::FineShadows), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::NoInteriorSunShadows), key: ToggleKey::NoInteriorSunShadows, restart: false },
            RowSpec::SubHeader("ALCS Lamp Shadows"),
            RowSpec::Choice { label: "Lamp shadows mode", key: ChoiceKey::LightShadows, restart: false },
            slider_row(SliderKey::LightShadowMaxLights),
            slider_row(SliderKey::LightShadowDraws),
        ],
        PageId::Indirect => vec![
            RowSpec::SubHeader("World Skylighting & Roof Occlusion"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::SkylightingEnable), key: ToggleKey::SkylightingEnable, restart: false },
            slider_row(SliderKey::SkylightStrength),
            slider_row(SliderKey::SkylightMinFloor),
            slider_row(SliderKey::SkylightRainOcclusion),
            RowSpec::SubHeader("Ambient Occlusion (GTAO)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::AmbientOcclusion)), key: ToggleKey::Gfx(GfxBoolKey::AmbientOcclusion), restart: false },
            RowSpec::Choice { label: "AO quality", key: ChoiceKey::AoLevel, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::AoBentNormals), key: ToggleKey::AoBentNormals, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::AoMultibounce), key: ToggleKey::AoMultibounce, restart: false },
            RowSpec::SubHeader("AO Parameters"),
            slider_row(SliderKey::AoStrength),
            slider_row(SliderKey::AoRadius),
            slider_row(SliderKey::AoLamps),
            slider_row(SliderKey::AoExponent),
            slider_row(SliderKey::AoFadeStart),
            slider_row(SliderKey::AoFadeEnd),
            RowSpec::SubHeader("Screen-Space GI (SSGI)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::Ssgi)), key: ToggleKey::Gfx(GfxBoolKey::Ssgi), restart: false },
            slider_row(SliderKey::SsgiStrength),
            slider_row(SliderKey::SsgiRadius),
            RowSpec::SubHeader("Ray-Traced Lighting (RTGI)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::RtBounceLight)), key: ToggleKey::Gfx(GfxBoolKey::RtBounceLight), restart: true },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::RtBounceOutdoors)), key: ToggleKey::Gfx(GfxBoolKey::RtBounceOutdoors), restart: true },
            RowSpec::Choice { label: "Bounce light look", key: ChoiceKey::RtBounceLook, restart: true },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::RtLampShadows)), key: ToggleKey::Gfx(GfxBoolKey::RtLampShadows), restart: true },
        ],
        PageId::FlashlightSkin => vec![
            RowSpec::SubHeader("Deferred Tactical Flashlight"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::FlDeferredEnable), key: ToggleKey::FlDeferredEnable, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::FlDeferredPreview), key: ToggleKey::FlDeferredPreview, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::FlDeferredReplaceForward), key: ToggleKey::FlDeferredReplaceForward, restart: false },
            slider_row(SliderKey::FlIntensity),
            slider_row(SliderKey::FlRange),
            slider_row(SliderKey::FlOuterAngle),
            slider_row(SliderKey::FlInnerRatio),
            slider_row(SliderKey::FlFalloff),
            slider_row(SliderKey::FlHotspotLimit),
            slider_row(SliderKey::FlCookieStrength),
            slider_row(SliderKey::FlContactShadows),
            slider_row(SliderKey::FlVolumetric),
            RowSpec::SubHeader("G-Buffer Burley Skin SSS"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::SkinSssEnable), key: ToggleKey::SkinSssEnable, restart: false },
            slider_row(SliderKey::SkinSssStrength),
            slider_row(SliderKey::SkinSssRadiusMm),
            slider_row(SliderKey::SkinSssAlbedoDetail),
            slider_row(SliderKey::SkinSssDepthFollow),
            slider_row(SliderKey::SkinSssNormalFollow),
            slider_row(SliderKey::SkinSssSpecProtect),
            slider_row(SliderKey::SkinSssWarmth),
            RowSpec::Note("Live G-Buffer Burley Skin SSS is MSAA-safe and overrides the legacy forward single-sample SubsurfaceScattering blur below when active."),
            RowSpec::SubHeader("Legacy Forward SSS"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::SubsurfaceScattering)), key: ToggleKey::Gfx(GfxBoolKey::SubsurfaceScattering), restart: true },
        ],
        PageId::TimeOfDay => {
            let mut rows = Vec::new();
            lighting_period_rows("Day", LightingPeriod::Day, &mut rows);
            lighting_period_rows("Sunrise / Sunset", LightingPeriod::Sunset, &mut rows);
            lighting_period_rows("Night", LightingPeriod::Night, &mut rows);
            lighting_period_rows("Interiors", LightingPeriod::Interior, &mut rows);
            rows
        }
        PageId::Tonemapping => {
            let mut rows = vec![
                RowSpec::SubHeader("Preset & Curve"),
                RowSpec::Choice { label: "Visual preset", key: ChoiceKey::TonemapPreset, restart: false },
                RowSpec::Toggle { label: toggle_label(ToggleKey::PresetBypass), key: ToggleKey::PresetBypass, restart: false },
                RowSpec::Toggle { label: toggle_label(ToggleKey::TonemapEnable), key: ToggleKey::TonemapEnable, restart: false },
                RowSpec::Choice { label: "Tonemapper curve", key: ChoiceKey::TonemapCurve, restart: false },
                RowSpec::TextInput {
                    label: "Export preset name",
                    action: TopAction::FocusExportName,
                    text: OverlayText::ExportNameBox,
                    paint: OverlayPaint::ExportNameBox,
                },
                RowSpec::Action { label: "Share preset file", button: "Export Preset (.toml)", action: TopAction::ExportPreset },
                RowSpec::Action { label: "Reload disk files", button: "Reload Presets & LUTs", action: TopAction::ReloadPresetsAndLuts },
                RowSpec::Note("Adjusting any preset slider or curve enables Live preset override."),
                RowSpec::SubHeader("3D LUT (.cube)"),
                RowSpec::Choice { label: "LUT file", key: ChoiceKey::LutFile, restart: false },
                slider_row(SliderKey::LutStrength),
                RowSpec::Note("Place .cube files under <NVForever home>\\Tonemapping\\."),
                RowSpec::SubHeader("Physical fidelity"),
                slider_row(SliderKey::FidelityStage),
                slider_row(SliderKey::DaylightTint),
                RowSpec::Note("Requires Physical PBR. Each step includes the previous one."),
                RowSpec::SubHeader("Global Color Grading"),
                slider_row(SliderKey::TonemapExposure),
                slider_row(SliderKey::TonemapContrast),
                slider_row(SliderKey::TonemapHighlights),
                slider_row(SliderKey::TonemapTemperature),
                slider_row(SliderKey::TonemapTint),
                slider_row(SliderKey::TonemapSaturation),
            ];
            section_rows("Shadows", SectionSlot::Shadows, &mut rows);
            section_rows("Midtones", SectionSlot::Midtones, &mut rows);
            section_rows("Highlights", SectionSlot::Highlights, &mut rows);
            rows
        }
        PageId::GlowBloom => vec![
            RowSpec::SubHeader("Graphics Switches"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::Bloom)), key: ToggleKey::Gfx(GfxBoolKey::Bloom), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::Glow)), key: ToggleKey::Gfx(GfxBoolKey::Glow), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::EyeAdaptation)), key: ToggleKey::Gfx(GfxBoolKey::EyeAdaptation), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::NeonGlow)), key: ToggleKey::Gfx(GfxBoolKey::NeonGlow), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::Sharpen)), key: ToggleKey::Gfx(GfxBoolKey::Sharpen), restart: false },
            RowSpec::SubHeader("Bloom & Halation"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PostPhysicalHalation), key: ToggleKey::PostPhysicalHalation, restart: false },
            slider_row(SliderKey::BloomIntensity),
            slider_row(SliderKey::BloomThreshold),
            slider_row(SliderKey::BloomHalation),
            slider_row(SliderKey::PostBloomKnee),
            slider_row(SliderKey::PostBrightPass),
            RowSpec::SubHeader("Lens & Post"),
            slider_row(SliderKey::PostSharpening),
            slider_row(SliderKey::PostWarmth),
            slider_row(SliderKey::PostVignette),
            slider_row(SliderKey::PostFilmGrain),
            slider_row(SliderKey::TaaCameraLocked),
            RowSpec::SubHeader("Eye Adaptation"),
            slider_row(SliderKey::AdaptEvBias),
            slider_row(SliderKey::AdaptSpeed),
        ],
        PageId::DepthOfField => vec![
            RowSpec::SubHeader("Modern PBR Depth of Field"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PbrDofEnable), key: ToggleKey::PbrDofEnable, restart: false },
            RowSpec::Choice { label: "Quality preset", key: ChoiceKey::PbrDofQuality, restart: false },
            RowSpec::Choice { label: "Diagnostic view", key: ChoiceKey::PbrDofDebugView, restart: false },
            slider_row(SliderKey::DofTemporalStability),
            RowSpec::SubHeader("Lens & Focus"),
            slider_row(SliderKey::DofAperture),
            slider_row(SliderKey::DofFocalLength),
            slider_row(SliderKey::DofSensorSize),
            slider_row(SliderKey::DofCropFactor),
            slider_row(SliderKey::DofLensBreathing),
            slider_row(SliderKey::DofMaxBlur),
            slider_row(SliderKey::DofNearBlur),
            slider_row(SliderKey::DofFarBlur),
            slider_row(SliderKey::DofManualFocus),
            slider_row(SliderKey::DofFocusSpeed),
            slider_row(SliderKey::DofFocusDeadband),
            RowSpec::SubHeader("Aperture & Optics"),
            slider_row(SliderKey::DofBokehBlades),
            slider_row(SliderKey::DofBladeCurvature),
            slider_row(SliderKey::DofApertureRotation),
            slider_row(SliderKey::DofAnamorphicSqueeze),
            slider_row(SliderKey::DofCatEye),
            slider_row(SliderKey::DofPupilClipping),
            slider_row(SliderKey::DofOpticalVignetting),
            slider_row(SliderKey::DofBokehDistortion),
            slider_row(SliderKey::DofSphericalAberration),
            slider_row(SliderKey::DofChromaticAberration),
            slider_row(SliderKey::DofOnionRing),
            RowSpec::SubHeader("HDR Bokeh & Diffraction"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PbrDofScatter), key: ToggleKey::PbrDofScatter, restart: false },
            slider_row(SliderKey::DofBokehHighlight),
            slider_row(SliderKey::DofScatterThreshold),
            slider_row(SliderKey::DofScatterIntensity),
            slider_row(SliderKey::DofScatterMaxSprites),
            slider_row(SliderKey::DofDiffraction),
            RowSpec::SubHeader("Gameplay & Distant Blur"),
            slider_row(SliderKey::DofWeaponBlur),
            slider_row(SliderKey::DofAdsApertureScale),
            slider_row(SliderKey::DofAdsWeaponBlur),
            slider_row(SliderKey::DofAdsClearRadius),
            slider_row(SliderKey::DofPipBoyBlur),
            slider_row(SliderKey::DofPipBoyFocus),
            slider_row(SliderKey::DofDialogueAperture),
            RowSpec::Toggle { label: toggle_label(ToggleKey::PbrDofDistantBlur), key: ToggleKey::PbrDofDistantBlur, restart: false },
            slider_row(SliderKey::DofDistantStart),
            slider_row(SliderKey::DofDistantEnd),
            slider_row(SliderKey::DofDistantStrength),
        ],
        PageId::Grass => vec![
            RowSpec::SubHeader("Grass Generation (Live Regrow)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassEnabled), key: ToggleKey::GrassEnabled, restart: false },
            slider_row(SliderKey::GrassDensityScale),
            slider_row(SliderKey::GrassMinSize),
            RowSpec::Note("Density scales spawn chance (0.0-2.0). Lowering spacing (default 80) packs more tufts per cell; loaded cells regrow live."),
            RowSpec::SubHeader("Grass Lighting & Shadows (Physical PBR)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassCastShadows), key: ToggleKey::GrassCastShadows, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassScrubTranslucency), key: ToggleKey::GrassScrubTranslucency, restart: false },
            RowSpec::SubHeader("Wind & Fade Distance"),
            slider_row(SliderKey::GrassWindScale),
            slider_row(SliderKey::GrassFadeStartScale),
            slider_row(SliderKey::GrassFadeRangeScale),
            RowSpec::SubHeader("GPU Scatter, Distance LOD & Culling"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassLodEnabled), key: ToggleKey::GrassLodEnabled, restart: false },
            slider_row(SliderKey::GrassLodDistance),
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassDistanceThinning), key: ToggleKey::GrassDistanceThinning, restart: false },
            slider_row(SliderKey::GrassThinStart),
            slider_row(SliderKey::GrassThinStrength),
            RowSpec::Toggle { label: toggle_label(ToggleKey::GrassHizCull), key: ToggleKey::GrassHizCull, restart: false },
        ],
        PageId::WaterMisc => vec![
            RowSpec::SubHeader("Universal PBR SSR"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::SsrPbrEnable), key: ToggleKey::SsrPbrEnable, restart: false },
            slider_row(SliderKey::SsrPbrStrength),
            slider_row(SliderKey::SsrPbrMaxRoughness),
            slider_row(SliderKey::SsrPbrThickness),
            slider_row(SliderKey::SsrPbrEdgeFade),
            RowSpec::SubHeader("Authored Reflections & SSR"),
            RowSpec::Choice { label: "Reflections on authored mats", key: ChoiceKey::AuthoredReflections, restart: true },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::ScreenSpaceReflections)), key: ToggleKey::Gfx(GfxBoolKey::ScreenSpaceReflections), restart: true },
            RowSpec::Slider { label: slider_label(SliderKey::AuthoredSsrReach), key: SliderKey::AuthoredSsrReach, revertable: false },
            RowSpec::SubHeader("Water Surfaces"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::WaterMirror)), key: ToggleKey::Gfx(GfxBoolKey::WaterMirror), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::WaterReflections)), key: ToggleKey::Gfx(GfxBoolKey::WaterReflections), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::WaterEffects)), key: ToggleKey::Gfx(GfxBoolKey::WaterEffects), restart: false },
            slider_row(SliderKey::WaterCausticStrength),
            slider_row(SliderKey::WaterSkyReflect),
            RowSpec::SubHeader("Wetness & Puddles"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::WetnessEnable), key: ToggleKey::WetnessEnable, restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::WetnessForce), key: ToggleKey::WetnessForce, restart: false },
            slider_row(SliderKey::WetnessAmount),
            slider_row(SliderKey::WetnessPuddleCoverage),
            slider_row(SliderKey::WetnessRainRipples),
            slider_row(SliderKey::WetnessPorosity),
            slider_row(SliderKey::WetnessPuddleRoughness),
            slider_row(SliderKey::WetnessWaterlineHeight),
        ],
        PageId::Terrain => vec![
            RowSpec::SubHeader("Terrain Blending & Detail"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::TerrainHeightBlend)), key: ToggleKey::Gfx(GfxBoolKey::TerrainHeightBlend), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::TerrainAntiTiling)), key: ToggleKey::Gfx(GfxBoolKey::TerrainAntiTiling), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::MeshTerrainBlend)), key: ToggleKey::Gfx(GfxBoolKey::MeshTerrainBlend), restart: false },
            RowSpec::SubHeader("Terrain Parallax & POM"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::TerrainParallax)), key: ToggleKey::Gfx(GfxBoolKey::TerrainParallax), restart: false },
            RowSpec::Slider { label: slider_label(SliderKey::TerrainParallaxDepth), key: SliderKey::TerrainParallaxDepth, revertable: false },
            RowSpec::Slider { label: slider_label(SliderKey::TerrainParallaxContrast), key: SliderKey::TerrainParallaxContrast, revertable: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::TerrainPomSelfShadow), key: ToggleKey::TerrainPomSelfShadow, restart: false },
            slider_row(SliderKey::TerrainPomShadowStrength),
            RowSpec::SubHeader("World Materials & Relief (Physical PBR)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::WorldPbrEnable), key: ToggleKey::WorldPbrEnable, restart: false },
            slider_row(SliderKey::NormalReliefStrength),
            slider_row(SliderKey::CavityStrength),
            slider_row(SliderKey::WorldPbrStrength),
            slider_row(SliderKey::FoliageSpecularStrength),
        ],
        PageId::Display => vec![
            RowSpec::SubHeader("Anti-Aliasing & Upscaling"),
            RowSpec::Choice { label: "Anti-aliasing", key: ChoiceKey::ScreenAa, restart: false },
            RowSpec::Choice { label: "Upscaler", key: ChoiceKey::Upscaler, restart: false },
            RowSpec::Choice { label: "Upscaling mode", key: ChoiceKey::UpscaleQuality, restart: false },
            RowSpec::Choice { label: "DLSS model", key: ChoiceKey::DlssModel, restart: false },
            RowSpec::SubHeader("Textures & World Detail"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::Anisotropic)), key: ToggleKey::Gfx(GfxBoolKey::Anisotropic), restart: false },
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::AuthoredMaterials)), key: ToggleKey::Gfx(GfxBoolKey::AuthoredMaterials), restart: true },
            RowSpec::Choice { label: "Full-detail scenery", key: ChoiceKey::FullDetail, restart: false },
            RowSpec::Choice { label: "Distant objects", key: ChoiceKey::DistantObjects, restart: false },
            RowSpec::SubHeader("Distant Night Glows"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::Gfx(GfxBoolKey::DistantLights)), key: ToggleKey::Gfx(GfxBoolKey::DistantLights), restart: false },
            slider_row(SliderKey::DistantLightsBrightness),
            slider_row(SliderKey::DistantLightsShimmer),
            slider_row(SliderKey::DistantLightsHalo),
        ],
        PageId::DebugViews => vec![
            RowSpec::SubHeader("Unified Render Debug Switcher"),
            RowSpec::Choice { label: "Active debug view", key: ChoiceKey::DebugViewExclusive, restart: false },
            RowSpec::Action { label: "Restore normal image", button: "Clear Debug View", action: TopAction::ClearDebugView },
            RowSpec::Note("Selecting a mode automatically turns off all other shader debug flags."),
        ],
        PageId::Environment => vec![
            RowSpec::SubHeader("Time of Day (Session Only)"),
            RowSpec::Toggle { label: toggle_label(ToggleKey::EnvFreezeClock), key: ToggleKey::EnvFreezeClock, restart: false },
            RowSpec::Slider { label: slider_label(SliderKey::EnvGameHour), key: SliderKey::EnvGameHour, revertable: false },
            RowSpec::SubHeader("Weather Override (Session Only)"),
            RowSpec::Choice { label: "Active weather", key: ChoiceKey::EnvWeather, restart: false },
            RowSpec::Action { label: "Restore live world", button: "Reset Environment", action: TopAction::ResetEnvironment },
            RowSpec::Note("Session-only controls: never written to ShaderSettings.toml or NVForever.ini."),
        ],
        PageId::Profiler | PageId::Status => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_row(
    p: &mut ChildSpawnerCommands,
    row: &RowSpec,
    state: &ShaderOverlayState,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
    graphics: Option<&Graphics>,
    air: Option<&AirStrengthSetting>,
    presets: Option<&TonePresets>,
    sky: Option<&SkyState>,
    msaa: Option<&MsaaSetting>,
    kept_q: Option<&KeptQuality>,
    light_shadows: Option<&LightShadows>,
    env_ctrl: Option<&EnvironmentControl>,
    grass_cfg: Option<&crate::grass::GrassConfig>,
    perf_shadows: Option<&PerformanceShadows>,
    shadow_map: Option<&bevy::light::DirectionalLightShadowMap>,
    cloud_height: Option<&CloudHeightSetting>,
    ssr_reach: Option<&ReflectionReach>,
    parallax_depth: Option<&TerrainParallaxDepth>,
    parallax_contrast: Option<&TerrainParallaxContrast>,
) {
    let label_col_w = Val::Px((185.0 * metrics.scale).min(230.0));
    let row_h = Val::Px(24.0 * metrics.scale);

    match row {
        RowSpec::SubHeader(heading) => {
            p.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                margin: UiRect::top(Val::Px(6.0)),
                ..default()
            })
            .with_children(|sh| {
                sh.spawn(txt(format!("v {heading}"), metrics.font_px, pal.text, font));
                sh.spawn((
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(1.0),
                        ..default()
                    },
                    BackgroundColor(pal.separator),
                ));
            });
        }
        RowSpec::Note(msg) => {
            p.spawn(Node {
                width: Val::Percent(100.0),
                padding: UiRect::vertical(Val::Px(4.0)),
                ..default()
            })
            .with_children(|n| {
                n.spawn(txt(*msg, metrics.font_px * 0.92, pal.text_disabled, font));
            });
        }
        RowSpec::Action { label, button, action } => {
            p.spawn(Node {
                width: Val::Percent(100.0),
                min_height: row_h,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn(Node { width: label_col_w, ..default() })
                    .with_children(|l| { l.spawn(txt(*label, metrics.font_px, pal.text, font)); });
                r.spawn(Node {
                    flex_grow: 1.0,
                    align_items: AlignItems::FlexStart,
                    ..default()
                })
                .with_children(|ctrl| {
                    spawn_btn(ctrl, button, TopButton(*action), None, 21.0 * metrics.scale, pal, metrics, font);
                });
                r.spawn(Node { width: Val::Px(22.0), ..default() });
            });
        }
        RowSpec::TextInput { label, action, text, paint } => {
            let initial = if *text == OverlayText::ExportNameBox {
                if state.export_name.is_empty() { "Preset name...".to_string() } else { state.export_name.clone() }
            } else {
                String::new()
            };
            let focused = *text == OverlayText::ExportNameBox && state.export_name_focused;
            let text_col = if initial.is_empty() || (*text == OverlayText::ExportNameBox && state.export_name.is_empty()) {
                pal.text_disabled
            } else {
                pal.text
            };
            p.spawn(Node {
                width: Val::Percent(100.0),
                min_height: row_h,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn(Node { width: label_col_w, ..default() })
                    .with_children(|l| { l.spawn(txt(*label, metrics.font_px, pal.text, font)); });
                r.spawn((
                    UiButton,
                    TopButton(*action),
                    *paint,
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(21.0 * metrics.scale),
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                        ..default()
                    },
                    BackgroundColor(if focused { pal.frame_bg_hovered } else { pal.field }),
                    BorderColor::all(if focused { pal.accent } else { pal.border }),
                    children![(*text, txt(initial, metrics.font_px, text_col, font))],
                ));
                r.spawn(Node { width: Val::Px(22.0), ..default() });
            });
        }
        RowSpec::Toggle { label, key, restart } => {
            let on = match key {
                ToggleKey::Gfx(gk) => graphics.is_some_and(|g| gk.get(g)),
                ToggleKey::NoInteriorSunShadows => sky.is_some_and(|s| s.no_interior_sun_shadows),
                ToggleKey::PresetBypass => presets.is_some_and(TonePresets::is_bypassed),
                ToggleKey::TonemapEnable => state.config.visual_preset.enabled,
                ToggleKey::AoMultibounce => state.config.ao.multibounce,
                ToggleKey::HeatHazeForce => state.config.heat_haze.force_strength,
                ToggleKey::PbrDofEnable => state.config.depth_of_field.enabled,
                ToggleKey::PbrDofScatter => state.config.depth_of_field.scatter_enabled,
                ToggleKey::PbrDofDistantBlur => state.config.depth_of_field.distant_blur,
                ToggleKey::GrassEnabled => grass_cfg.is_some_and(|g| g.enabled),
                ToggleKey::GrassCastShadows => state.config.grass.cast_shadows,
                ToggleKey::GrassScrubTranslucency => state.config.grass.scrub_translucency,
                ToggleKey::GrassLodEnabled => state.config.grass.lod_enabled,
                ToggleKey::GrassDistanceThinning => state.config.grass.distance_thinning,
                ToggleKey::GrassHizCull => state.config.grass.hiz_cull,
                ToggleKey::CloudPhysicalArchetypes => state.config.clouds.physical_archetypes,
                ToggleKey::CloudIbl => state.config.clouds.cloud_ibl,
                ToggleKey::AerialPhysicalLut => state.config.aerial.physical_lut,
                ToggleKey::PcssSunShadows => state.config.light_shadows.pcss_sun_shadows,
                ToggleKey::AoBentNormals => state.config.ao.bent_normals,
                ToggleKey::AirLocalLights => state.config.air_local.enabled,
                ToggleKey::PostPhysicalHalation => state.config.post_extra.physical_halation,
                ToggleKey::TerrainPomSelfShadow => state.config.terrain.pom_self_shadow,
                ToggleKey::SsrPbrEnable => state.config.ssr_pbr.enabled,
                ToggleKey::WetnessEnable => state.config.wetness.enabled,
                ToggleKey::WetnessForce => state.config.wetness.force_wetness,
                ToggleKey::SkinSssEnable => state.config.skin_sss.enabled,
                ToggleKey::FlDeferredEnable => state.config.flashlight_deferred.enabled,
                ToggleKey::FlDeferredPreview => state.config.flashlight_deferred.always_on_preview,
                ToggleKey::FlDeferredReplaceForward => state.config.flashlight_deferred.replace_forward_spot,
                ToggleKey::PhysSunEnable => state.config.physical_celestial.physical_sun,
                ToggleKey::PhysSunArc => state.config.physical_celestial.physical_sun_arc,
                ToggleKey::PhysSunSeasonalDecl => state.config.physical_celestial.seasonal_declination,
                ToggleKey::PhysSunWeatherCoupling => state.config.physical_celestial.weather_coupling,
                ToggleKey::PhysSunTwilight => state.config.physical_celestial.physical_twilight,
                ToggleKey::PhysMoonEnable => state.config.physical_celestial.physical_moon,
                ToggleKey::PhysMoonStarOcclusion => state.config.physical_celestial.star_moon_occlusion,
                ToggleKey::SkylightingEnable => state.config.skylighting.enabled,
                ToggleKey::WorldPbrEnable => state.config.materials.world_pbr_enabled,
                ToggleKey::EnvFreezeClock => env_ctrl.is_some_and(|e| e.freeze_clock),
            };
            p.spawn(Node {
                width: Val::Percent(100.0),
                min_height: row_h,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn(Node {
                    width: label_col_w,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|left| {
                    left.spawn((OverlayText::RowLabelToggle(*key), txt(*label, metrics.font_px, pal.text, font)));
                    if *restart {
                        left.spawn(txt("[Restart]", metrics.font_px * 0.85, pal.restart_orange, font));
                    }
                });
                r.spawn(Node {
                    flex_grow: 1.0,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|ctrl| {
                    spawn_pill_toggle(ctrl, *key, on, pal, metrics);
                });
                r.spawn(Node { width: Val::Px(22.0), ..default() });
            });
        }
        RowSpec::Choice { label, key, restart } => {
            let val = choice_display_value(
                *key,
                &state.config,
                graphics,
                presets,
                sky,
                msaa,
                kept_q,
                light_shadows,
                env_ctrl,
                perf_shadows,
                shadow_map,
                cloud_height,
            );
            p.spawn(Node {
                width: Val::Percent(100.0),
                min_height: row_h,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn(Node {
                    width: label_col_w,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|left| {
                    left.spawn(txt(*label, metrics.font_px, pal.text, font));
                    if *restart {
                        left.spawn(txt("[Restart]", metrics.font_px * 0.85, pal.restart_orange, font));
                    }
                });
                r.spawn(Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(4.0),
                    ..default()
                })
                .with_children(|ctrl| {
                    spawn_btn(ctrl, "<", ChoiceStep { key: *key, dir: -1 }, Some(22.0), 21.0 * metrics.scale, pal, metrics, font);
                    ctrl.spawn((
                        Node {
                            flex_grow: 1.0,
                            height: Val::Px(21.0 * metrics.scale),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                            ..default()
                        },
                        BackgroundColor(pal.field),
                        children![(OverlayText::ChoiceValue(*key), txt(val, metrics.font_px, pal.text, font))],
                    ));
                    spawn_btn(ctrl, ">", ChoiceStep { key: *key, dir: 1 }, Some(22.0), 21.0 * metrics.scale, pal, metrics, font);
                });
                r.spawn(Node { width: Val::Px(22.0), ..default() });
            });
        }
        RowSpec::Slider { label, key, revertable } => {
            let (lo, hi, _, _) = key.bounds();
            let v = read_slider_val(
                *key,
                &state.config,
                SliderReadRes {
                    air,
                    env_ctrl,
                    sky,
                    ssr_reach,
                    parallax_depth,
                    parallax_contrast,
                },
            );
            let frac = ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
            let dirty_snap = *revertable && key.is_dirty(&state.config, &state.session_snapshot);
            p.spawn(Node {
                width: Val::Percent(100.0),
                min_height: row_h,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn(Node { width: label_col_w, ..default() })
                    .with_children(|l| {
                        l.spawn((OverlayText::RowLabelSlider(*key), txt(*label, metrics.font_px, pal.text, font)));
                    });

                r.spawn(Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(4.0),
                    ..default()
                })
                .with_children(|ctrl| {
                    ctrl.spawn((
                        UiButton,
                        RelativeCursorPosition::default(),
                        SliderTrack(*key),
                        Node {
                            flex_grow: 1.0,
                            height: Val::Px(21.0 * metrics.scale),
                            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                            ..default()
                        },
                        BackgroundColor(pal.field),
                    ))
                    .with_children(|track| {
                        // VS ImGui grab handle inside the track (semi-translucent so centered text stays sharp)
                        track.spawn((
                            OverlayNode::SliderThumb(*key),
                            Pickable::IGNORE,
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent(frac * 93.0),
                                top: Val::Px(2.0),
                                bottom: Val::Px(2.0),
                                width: Val::Px(10.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                                ..default()
                            },
                            BackgroundColor(pal.slider_grab),
                            BorderColor::all(pal.accent),
                        ));
                        // Centered value inside the track (ImGui SliderFloat style)
                        track.spawn((
                            Pickable::IGNORE,
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                right: Val::Px(0.0),
                                top: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            children![(OverlayText::SliderValue(*key), txt(key.format(v), metrics.font_px, pal.text, font))],
                        ));
                    });
                    spawn_btn(ctrl, "-", SliderStep { key: *key, dir: -1 }, Some(21.0), 21.0 * metrics.scale, pal, metrics, font);
                    spawn_btn(ctrl, "+", SliderStep { key: *key, dir: 1 }, Some(21.0), 21.0 * metrics.scale, pal, metrics, font);
                });

                // Aligned trailing reset slot (`~`)
                if *revertable {
                    r.spawn((
                        UiButton,
                        SliderRevert(*key),
                        OverlayVis::SliderReset(*key),
                        Node {
                            width: Val::Px(22.0),
                            height: Val::Px(21.0 * metrics.scale),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(pal.frame_rounding)),
                            ..default()
                        },
                        BackgroundColor(pal.button),
                        if dirty_snap { Visibility::Inherited } else { Visibility::Hidden },
                        children![txt("~", metrics.font_px, pal.text, font)],
                    ));
                } else {
                    r.spawn(Node { width: Val::Px(22.0), ..default() });
                }
            });
        }
    }
}

fn matching_search_rows(pid: PageId, q_lower: &str) -> Vec<RowSpec> {
    if matches!(pid, PageId::Status | PageId::Profiler) {
        return Vec::new();
    }
    let mut section_matches = false;
    let mut out = Vec::new();
    for r in page_rows(pid) {
        match &r {
            RowSpec::SubHeader(heading) => {
                section_matches = heading.to_ascii_lowercase().contains(q_lower);
            }
            RowSpec::Note(_) => {}
            RowSpec::Toggle { label, .. }
            | RowSpec::Slider { label, .. }
            | RowSpec::Choice { label, .. }
            | RowSpec::Action { label, .. }
            | RowSpec::TextInput { label, .. } => {
                if section_matches || label.to_ascii_lowercase().contains(q_lower) {
                    out.push(r);
                }
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_content(
    commands: &mut Commands,
    host: Entity,
    state: &ShaderOverlayState,
    pal: &Palette,
    metrics: &Metrics,
    font: Option<&Handle<Font>>,
    graphics: Option<&Graphics>,
    air: Option<&AirStrengthSetting>,
    presets: Option<&TonePresets>,
    sky: Option<&SkyState>,
    msaa: Option<&MsaaSetting>,
    kept_q: Option<&KeptQuality>,
    light_shadows: Option<&LightShadows>,
    env_ctrl: Option<&EnvironmentControl>,
    profiler: Option<&ProfilerSnapshot>,
    grass_cfg: Option<&crate::grass::GrassConfig>,
    perf_shadows: Option<&PerformanceShadows>,
    grass_gpu: Option<&crate::grass_gpu::GrassGpuState>,
    shadow_map: Option<&bevy::light::DirectionalLightShadowMap>,
    cloud_height: Option<&CloudHeightSetting>,
    ssr_reach: Option<&ReflectionReach>,
    parallax_depth: Option<&TerrainParallaxDepth>,
    parallax_contrast: Option<&TerrainParallaxContrast>,
    gbuffer_live: Option<&SurfaceBufferLiveConsumers>,
) {
    let q = state.search.trim().to_ascii_lowercase();
    commands.entity(host).with_children(|ct| {
        if !q.is_empty() {
            ct.spawn(txt(format!("Search: \"{}\"", state.search.trim()), metrics.font_px * 1.3, pal.heading, font));
            let mut hits = 0usize;
            for folder in FolderId::ALL {
                for &pid in folder.pages() {
                    let rows = matching_search_rows(pid, &q);
                    if rows.is_empty() {
                        continue;
                    }
                    ct.spawn(txt(format!("{} > {}", folder.label(), pid.label()), metrics.font_px * 0.92, pal.text_disabled, font));
                    for r in &rows {
                        spawn_row(ct, r, state, pal, metrics, font, graphics, air, presets, sky, msaa, kept_q, light_shadows, env_ctrl, grass_cfg, perf_shadows, shadow_map, cloud_height, ssr_reach, parallax_depth, parallax_contrast);
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                ct.spawn(txt("No matching shader settings found.", metrics.font_px, pal.text_disabled, font));
            }
            return;
        }

        let title = if state.page_dirty(state.active_page) {
            format!("{} *", state.active_page.label())
        } else {
            state.active_page.label().to_string()
        };
        ct.spawn(txt(title, metrics.font_px * 1.3, pal.heading, font));
        ct.spawn(Node {
            margin: UiRect::bottom(Val::Px(4.0)),
            ..default()
        })
        .with_children(|h| {
            h.spawn(txt(state.active_page.help(), metrics.font_px * 0.92, pal.text_disabled, font));
        });

        if state.active_page == PageId::Status {
            let pbr = if nvf_assets::authored::physical_pbr() { "ON" } else { "OFF" };
            let sss = if nvf_assets::authored::sss_enabled() { "ON" } else { "OFF" };
            let bend_hook = match hook_state() {
                HookState::Installed => "Installed",
                HookState::Pending => "Pending",
                HookState::Failed => "Failed",
            };
            let weather = sky.map_or("Unknown".to_string(), |s| {
                format!(
                    "{} ({:02}:{:02})",
                    s.weather.edid.as_deref().unwrap_or("Weather"),
                    s.hour.floor() as u32 % 24,
                    ((s.hour.fract() * 60.0) as u32) % 60
                )
            });
            let tp_name = presets.map_or("Default".into(), |p| p.active_preset().name);
            let dof_status = if state.config.depth_of_field.enabled {
                let q = match state.config.depth_of_field.quality {
                    0 => "Performance",
                    2 => "Cinematic",
                    _ => "High",
                };
                let focus_desc = if state.config.depth_of_field.manual_focus < 0.05 {
                    "Auto".to_string()
                } else {
                    format!("{:.1} m", state.config.depth_of_field.manual_focus)
                };
                format!("ON ({q}, f/{:.1}, {focus_desc})", state.config.depth_of_field.aperture)
            } else {
                "OFF".to_string()
            };
            let sun_sh_diag = format!(
                "{} ({}px)",
                SUN_SHADOW_CHOICES[sun_shadows_index(sky, perf_shadows)],
                SHADOW_RESOLUTIONS[shadow_resolution_index(shadow_map)].0
            );
            let grass_gpu_diag = match grass_gpu {
                Some(g) => format!(
                    "{} ({}/{} cells, {}/{} slots, pool {})",
                    if g.enabled { "Active" } else { "OFF" },
                    g.active_cell_count(),
                    crate::grass_gpu::MAX_GRASS_CELLS,
                    g.slot_meshes.len(),
                    crate::grass_gpu::MAX_DRAW_SLOTS,
                    crate::grass_gpu::MAX_VISIBLE_PLANTS,
                ),
                None => "Unavailable".to_string(),
            };
            let gbuffer_diag = format_gbuffer_status(
                live_vram_snapshot(),
                gbuffer_live.copied(),
                crate::surface_buffer::reflect::running(),
            );
            let cfg_loc = config::config_path()
                .map_or_else(|| "Unavailable".into(), |p| p.display().to_string());
            for (k, v) in [
                ("Active Skin", state.active_skin().name.to_string()),
                ("Physical PBR", pbr.to_string()),
                ("Subsurface Scattering", sss.to_string()),
                ("G-Buffer (Live)", gbuffer_diag),
                ("Sun Shadows", sun_sh_diag),
                ("Bend SSS Shader Hook", bend_hook.to_string()),
                ("GPU Grass Scatter", grass_gpu_diag),
                ("Modern PBR DoF", dof_status),
                ("Active Weather & Time", weather),
                ("Tonemapping Preset", tp_name),
                ("Shader Config File", cfg_loc),
            ] {
                ct.spawn(Node {
                    width: Val::Percent(100.0),
                    min_height: Val::Px(22.0 * metrics.scale),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|r| {
                    r.spawn(txt(k, metrics.font_px, pal.text_disabled, font));
                    r.spawn(txt(v, metrics.font_px, pal.text, font));
                });
            }
            return;
        }

        if state.active_page == PageId::Profiler {
            let fmt_ms = |v: Option<f32>| match v {
                Some(ms) => format!("{ms:.2} ms"),
                None => "--".to_string(),
            };
            let fps_init = if state.fps > 0.0 {
                format!("{:.0} FPS | {:.1} ms", state.fps, state.frame_ms)
            } else {
                "-- FPS | -- ms".to_string()
            };
            let summary_rows = [
                (0u8, "Total GPU Frame Time", fmt_ms(profiler.and_then(|s| s.gpu_ms))),
                (1u8, "Main Thread (CPU)", fmt_ms(profiler.and_then(|s| s.main_ms))),
                (2u8, "Render Thread (CPU)", fmt_ms(profiler.and_then(|s| s.render_ms))),
                (3u8, "Main Wait for Render", fmt_ms(profiler.and_then(|s| s.wait_ms))),
                (4u8, "Overlay Instant FPS", fps_init),
            ];
            for (idx, label, init_v) in summary_rows {
                ct.spawn(Node {
                    width: Val::Percent(100.0),
                    min_height: Val::Px(22.0 * metrics.scale),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|r| {
                    r.spawn(txt(label, metrics.font_px, pal.text_disabled, font));
                    r.spawn((OverlayText::ProfilerSummary(idx), txt(init_v, metrics.font_px, pal.text, font)));
                });
            }
            spawn_row(
                ct,
                &RowSpec::SubHeader("Top GPU Render Passes (Slowest First)"),
                state,
                pal,
                metrics,
                font,
                graphics,
                air,
                presets,
                sky,
                msaa,
                kept_q,
                light_shadows,
                env_ctrl,
                grass_cfg,
                perf_shadows,
                shadow_map,
                cloud_height,
                ssr_reach,
                parallax_depth,
                parallax_contrast,
            );
            for i in 0..PROFILER_PASS_SLOTS {
                let (pname, pms) = if let Some((n, ms)) = profiler.and_then(|s| s.passes.get(i)) {
                    (n.clone(), format!("{ms:.3} ms"))
                } else if i == 0 {
                    ("Waiting for GPU pass timestamps...".into(), String::new())
                } else {
                    (String::new(), String::new())
                };
                ct.spawn(Node {
                    width: Val::Percent(100.0),
                    min_height: Val::Px(20.0 * metrics.scale),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|r| {
                    r.spawn((OverlayText::ProfilerPassName(i), txt(pname, metrics.font_px * 0.94, pal.text, font)));
                    r.spawn((OverlayText::ProfilerPassMs(i), txt(pms, metrics.font_px * 0.94, pal.text, font)));
                });
            }
            spawn_row(
                ct,
                &RowSpec::Note("GPU pass timestamps activate automatically while this Profiler page is open."),
                state,
                pal,
                metrics,
                font,
                graphics,
                air,
                presets,
                sky,
                msaa,
                kept_q,
                light_shadows,
                env_ctrl,
                grass_cfg,
                perf_shadows,
                shadow_map,
                cloud_height,
                ssr_reach,
                parallax_depth,
                parallax_contrast,
            );
            return;
        }

        if state.active_page == PageId::Tonemapping && !linear_tonemap_active() {
            ct.spawn(Node {
                width: Val::Percent(100.0),
                padding: UiRect::vertical(Val::Px(2.0)),
                ..default()
            })
            .with_children(|n| {
                n.spawn(txt(
                    "Note: Curve switch needs Physical lighting (display clip keeps active here).",
                    metrics.font_px * 0.92,
                    pal.restart_orange,
                    font,
                ));
            });
        }

        if state.active_page == PageId::DebugViews {
            let dbg_idx = debug_view_index(&state.config);
            if dbg_idx > 0 {
                ct.spawn(Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::vertical(Val::Px(2.0)),
                    ..default()
                })
                .with_children(|n| {
                    n.spawn(txt(
                        format!(
                            "Warning: Debug view active ({}) — click Clear Debug View to restore normal rendering.",
                            debug_view_name(dbg_idx)
                        ),
                        metrics.font_px * 0.92,
                        pal.restart_orange,
                        font,
                    ));
                });
            }
        }

        for r in page_rows(state.active_page) {
            spawn_row(ct, &r, state, pal, metrics, font, graphics, air, presets, sky, msaa, kept_q, light_shadows, env_ctrl, grass_cfg, perf_shadows, shadow_map, cloud_height, ssr_reach, parallax_depth, parallax_contrast);
        }
    });
}

fn format_gbuffer_status(
    (bytes, w, h, samples): (u64, u32, u32, u32),
    live: Option<SurfaceBufferLiveConsumers>,
    reflect_running: bool,
) -> String {
    let mut consumers: Vec<&'static str> = Vec::new();
    if reflect_running {
        consumers.push("Authored SSR");
    }
    if let Some(l) = live {
        if l.ssr_universal {
            consumers.push("Universal SSR");
        }
        if l.ssgi {
            consumers.push("SSGI");
        }
        if l.wetness {
            consumers.push("Wetness");
        }
        if l.sss {
            consumers.push("Skin SSS");
        }
        if l.flashlight {
            consumers.push("Flashlight");
        }
        if l.debug_view.is_some() {
            consumers.push("Debug View");
        }
    }
    let who = if consumers.is_empty() {
        "none".to_string()
    } else {
        consumers.join(", ")
    };
    if bytes > 0 {
        format!(
            "{:.1} MB ({w}x{h}, {}x; {who})",
            bytes as f64 / 1e6,
            samples.max(1)
        )
    } else if !consumers.is_empty() {
        format!("Pending ({who})")
    } else {
        "Off (0.0 MB, no active consumer)".to_string()
    }
}

struct SliderReadRes<'a> {
    air: Option<&'a AirStrengthSetting>,
    env_ctrl: Option<&'a EnvironmentControl>,
    sky: Option<&'a SkyState>,
    ssr_reach: Option<&'a ReflectionReach>,
    parallax_depth: Option<&'a TerrainParallaxDepth>,
    parallax_contrast: Option<&'a TerrainParallaxContrast>,
}

struct SliderWriteRes<'a> {
    air: Option<&'a mut AirStrengthSetting>,
    env_ctrl: Option<&'a mut EnvironmentControl>,
    sky: Option<&'a mut SkyState>,
    ssr_reach: Option<&'a mut ReflectionReach>,
    parallax_depth: Option<&'a mut TerrainParallaxDepth>,
    parallax_contrast: Option<&'a mut TerrainParallaxContrast>,
}

fn read_slider_val(key: SliderKey, cfg: &config::ShaderConfig, res: SliderReadRes<'_>) -> f32 {
    match key {
        SliderKey::EnvGameHour => {
            if let Some(ec) = res.env_ctrl.filter(|e| e.freeze_clock) {
                return ec.frozen_hour;
            }
            res.sky.map_or(12.0, |s| s.hour)
        }
        SliderKey::AuthoredSsrReach => res.ssr_reach.map_or(REACH_DEFAULT, |r| r.0),
        SliderKey::TerrainParallaxDepth => res.parallax_depth.map_or(1.0, |d| d.factor()),
        SliderKey::TerrainParallaxContrast => res.parallax_contrast.map_or(0.0, |c| c.strength()),
        _ => key.read(cfg, res.air),
    }
}

fn write_slider_val(
    key: SliderKey,
    cfg: &mut config::ShaderConfig,
    res: SliderWriteRes<'_>,
    val: f32,
) {
    match key {
        SliderKey::EnvGameHour => {
            let clamped = val.clamp(0.0, 23.95);
            if let Some(ec) = res.env_ctrl {
                ec.freeze_clock = true;
                ec.frozen_hour = clamped;
            }
            if let Some(s) = res.sky {
                s.set_hour(clamped, false);
            }
        }
        SliderKey::AuthoredSsrReach => {
            if let Some(r) = res.ssr_reach {
                let part = ((val.clamp(REACH_LEAST, REACH_MOST) - REACH_LEAST)
                    / (REACH_MOST - REACH_LEAST))
                    .clamp(0.0, 1.0);
                *r = ReflectionReach::from_part(part);
            }
        }
        SliderKey::TerrainParallaxDepth => {
            if let Some(d) = res.parallax_depth {
                d.0 = val.clamp(0.0, PARALLAX_DEPTH_MOST);
            }
        }
        SliderKey::TerrainParallaxContrast => {
            if let Some(c) = res.parallax_contrast {
                *c = TerrainParallaxContrast::from_part(val.clamp(0.0, 1.0));
            }
        }
        _ => key.write(cfg, res.air, val),
    }
}

pub(super) const DEBUG_VIEW_COUNT: usize = 31;

pub(super) fn debug_view_index(cfg: &config::ShaderConfig) -> usize {
    if cfg.bend_sss.debug_view {
        1
    } else if cfg.ao.debug_view {
        2
    } else if cfg.ssgi.debug_view {
        3
    } else if cfg.heat_haze.mask_view {
        4
    } else if cfg.depth_of_field.debug_view > 0 {
        (cfg.depth_of_field.debug_view.min(12) + 4) as usize
    } else if cfg.ssr_pbr.debug_view {
        17
    } else if cfg.wetness.debug_view {
        18
    } else if cfg.surface_debug.channel > 0 {
        (cfg.surface_debug.channel.min(8) + 18) as usize
    } else if cfg.skin_sss.debug_view {
        27
    } else if cfg.flashlight_deferred.debug_view {
        28
    } else if cfg.skylighting.debug_mode == 1 {
        29
    } else if cfg.skylighting.debug_mode == 2 {
        30
    } else {
        0
    }
}

pub(super) fn apply_debug_view_index(cfg: &mut config::ShaderConfig, idx: usize) {
    cfg.bend_sss.debug_view = false;
    cfg.ao.debug_view = false;
    cfg.ssgi.debug_view = false;
    cfg.heat_haze.mask_view = false;
    cfg.depth_of_field.debug_view = 0;
    cfg.ssr_pbr.debug_view = false;
    cfg.wetness.debug_view = false;
    cfg.surface_debug.channel = 0;
    cfg.skin_sss.debug_view = false;
    cfg.flashlight_deferred.debug_view = false;
    cfg.skylighting.debug_mode = 0;
    match idx % DEBUG_VIEW_COUNT {
        0 => {}
        1 => cfg.bend_sss.debug_view = true,
        2 => cfg.ao.debug_view = true,
        3 => cfg.ssgi.debug_view = true,
        4 => cfg.heat_haze.mask_view = true,
        5..=16 => cfg.depth_of_field.debug_view = ((idx % DEBUG_VIEW_COUNT) - 4) as u32,
        17 => cfg.ssr_pbr.debug_view = true,
        18 => cfg.wetness.debug_view = true,
        19..=26 => cfg.surface_debug.channel = ((idx % DEBUG_VIEW_COUNT) - 18) as u32,
        27 => cfg.skin_sss.debug_view = true,
        28 => cfg.flashlight_deferred.debug_view = true,
        29 => cfg.skylighting.debug_mode = 1,
        _ => cfg.skylighting.debug_mode = 2,
    }
}

pub(super) fn debug_view_name(idx: usize) -> String {
    match idx % DEBUG_VIEW_COUNT {
        0 => "Off (Normal Render)".to_string(),
        1 => "Shadows: Bend SSS Sun Mask".to_string(),
        2 => "Indirect: AO Greyscale".to_string(),
        3 => "Indirect: SSGI Isolate".to_string(),
        4 => "Fog: Heat Haze Mask".to_string(),
        5..=16 => format!("DoF: {}", dof_debug_name(((idx % DEBUG_VIEW_COUNT) - 4) as u32)),
        17 => "SSR: Universal PBR Hits".to_string(),
        18 => "Wetness: Puddles & Ripples".to_string(),
        19 => "G-Buffer: World Normals".to_string(),
        20 => "G-Buffer: Roughness".to_string(),
        21 => "G-Buffer: Base Albedo".to_string(),
        22 => "G-Buffer: Metallic".to_string(),
        23 => "G-Buffer: Material Flags".to_string(),
        24 => "G-Buffer: Bounce Kind".to_string(),
        25 => "G-Buffer: Reflection Mark".to_string(),
        26 => "G-Buffer: Reflection Weight".to_string(),
        27 => "Skin SSS: Burley Mask & Radius".to_string(),
        28 => "Flashlight: Deferred PBR & Shadows".to_string(),
        29 => "Skylighting: World Sky Visibility".to_string(),
        _ => "Skylighting: Roof / Rain Occlusion".to_string(),
    }
}

fn dof_debug_name(mode: u32) -> &'static str {
    match mode {
        0 => "Off",
        1 => "1: Signed CoC",
        2 => "2: Near CoC",
        3 => "3: Far CoC",
        4 => "4: Focus Plane",
        5 => "5: Depth Reconstruction",
        6 => "6: Tile Classification",
        7 => "7: Blur Radius Heatmap",
        8 => "8: Aperture Shape Preview",
        9 => "9: Temporal History Weight",
        10 => "10: Disocclusion Mask",
        11 => "11: HDR Highlight Mask",
        12 => "12: 4-Way Composite Split",
        _ => "Off",
    }
}

fn cycle_preset_curve(cur: PresetCurve, dir: i8) -> PresetCurve {
    const ALL: [PresetCurve; 4] = [
        PresetCurve::Default,
        PresetCurve::TonyMcMapface,
        PresetCurve::AgX,
        PresetCurve::BlenderFilmic,
    ];
    let idx = ALL.iter().position(|&x| x == cur).unwrap_or(0);
    let next = (idx as isize + (dir as isize)).rem_euclid(ALL.len() as isize) as usize;
    ALL[next]
}

fn curve_display_name(curve: PresetCurve) -> &'static str {
    match curve {
        PresetCurve::Default => "Default (Mode)",
        PresetCurve::TonyMcMapface => "Tony McMapface",
        PresetCurve::AgX => "AgX",
        PresetCurve::BlenderFilmic => "Blender Filmic",
    }
}

fn lut_display_name(rel: &str) -> &str {
    if rel.trim().is_empty() { "None" } else { rel }
}

fn collect_cube_files(root: &std::path::Path, dir: &std::path::Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(canon) = std::fs::canonicalize(&path) else { continue };
        if !canon.starts_with(root) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if canon.is_dir() {
            collect_cube_files(root, &canon, &rel, depth + 1, out);
        } else if canon.is_file() {
            if let Ok(valid) = crate::lut::validate_lut_rel_path(&rel) {
                out.push(valid);
            }
        }
    }
}

fn available_lut_files(current: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(home) = fnv_install::EngineHome::default_root() {
        let dir = crate::tone_presets::presets_dir(&home);
        if let Ok(canon_root) = std::fs::canonicalize(&dir) {
            collect_cube_files(&canon_root, &canon_root, "", 0, &mut found);
        }
    }
    if !current.trim().is_empty() {
        if let Ok(valid) = crate::lut::validate_lut_rel_path(current) {
            if !found.iter().any(|p| p.eq_ignore_ascii_case(&valid)) {
                found.push(valid);
            }
        }
    }
    found.sort_by_key(|a| a.to_ascii_lowercase());
    let mut out = Vec::with_capacity(found.len() + 1);
    out.push(String::new());
    out.extend(found);
    out
}

#[allow(clippy::too_many_arguments)]
fn choice_display_value(
    ck: ChoiceKey,
    cfg: &config::ShaderConfig,
    graphics: Option<&Graphics>,
    presets: Option<&TonePresets>,
    sky: Option<&SkyState>,
    msaa: Option<&MsaaSetting>,
    kept_q: Option<&KeptQuality>,
    light_shadows: Option<&LightShadows>,
    env_ctrl: Option<&EnvironmentControl>,
    perf_shadows: Option<&PerformanceShadows>,
    shadow_map: Option<&bevy::light::DirectionalLightShadowMap>,
    cloud_height: Option<&CloudHeightSetting>,
) -> String {
    match ck {
        ChoiceKey::CloudLevel => graphics.map_or("Normal", |g| g.volumetric_clouds_level.name()).to_string(),
        ChoiceKey::CloudHeight => {
            let ch = cloud_height.copied().unwrap_or_default();
            format!("{} ({}x)", ch.name(), ch.factor())
        }
        ChoiceKey::CloudForcedType => cloud_forced_type_name(cfg.clouds.forced_type).to_string(),
        ChoiceKey::AoLevel => graphics.map_or("Quality", |g| g.ambient_occlusion_level.name()).to_string(),
        ChoiceKey::SunShadows => SUN_SHADOW_CHOICES[sun_shadows_index(sky, perf_shadows)].to_string(),
        ChoiceKey::ShadowResolution => SHADOW_RESOLUTIONS[shadow_resolution_index(shadow_map)].0.to_string(),
        ChoiceKey::ShadowFilter => {
            let cur = graphics.map_or(ShadowFilteringMethod::Gaussian, |g| g.shadow_filter);
            SHADOW_FILTERS
                .iter()
                .find(|&&(_, m)| m == cur)
                .map_or("Smooth", |(n, _)| *n)
                .to_string()
        }
        ChoiceKey::LightShadows => {
            let c = light_shadows.map_or(0, |l| l.choice.min(2));
            LIGHT_SHADOW_CHOICES[c].to_string()
        }
        ChoiceKey::AuthoredReflections => graphics
            .map_or(Reflections::SkyAndRoom, |g| g.reflections())
            .name()
            .to_string(),
        ChoiceKey::RtBounceLook => graphics
            .map_or(RtBounceLook::Faithful, |g| g.rt_bounce_look)
            .name()
            .to_string(),
        ChoiceKey::ScreenAa => {
            if graphics.is_some_and(|g| g.upscaler.is_temporal()) {
                "Off (upscaler active)".to_string()
            } else if graphics.is_some_and(|g| g.upscaler.upscaler() == Upscaler::Bilinear) {
                let g = graphics.unwrap();
                match g.screen_aa {
                    ScreenAa::Fxaa => "FXAA".to_string(),
                    ScreenAa::Smaa => "SMAA".to_string(),
                    ScreenAa::Taa => "Off (MSAA/TAA off under Bilinear)".to_string(),
                    ScreenAa::Off => {
                        if msaa.is_some_and(|m| m.0 != Msaa::Off) {
                            "Off (MSAA/TAA off under Bilinear)".to_string()
                        } else {
                            "Off".to_string()
                        }
                    }
                }
            } else {
                AA_CHOICES[aa_choice_index(graphics, msaa)].0.to_string()
            }
        }
        ChoiceKey::Upscaler => graphics.map_or("Off", |g| g.upscaler.upscaler().name()).to_string(),
        ChoiceKey::UpscaleQuality => {
            let kept = kept_q.map_or(UpscaleQuality::default(), |k| k.0);
            let q = graphics.and_then(|g| g.upscaler.quality()).unwrap_or(kept);
            q.name().to_string()
        }
        ChoiceKey::DlssModel => graphics.map_or("Default", |g| g.dlss_model.name()).to_string(),
        ChoiceKey::FullDetail => graphics.map_or("Off", |g| g.full_detail.name()).to_string(),
        ChoiceKey::DistantObjects => graphics.map_or("Off", |g| g.distant_objects.name()).to_string(),
        ChoiceKey::TonemapPreset => {
            let base = presets.map_or_else(|| "Default".to_string(), |tp| tp.selected_preset_ref().name.clone());
            if cfg.visual_preset.enabled {
                format!("{base} (Live)")
            } else {
                base
            }
        }
        ChoiceKey::TonemapCurve => curve_display_name(cfg.visual_preset.parsed_curve()).to_string(),
        ChoiceKey::LutFile => lut_display_name(&cfg.visual_preset.lut_file).to_string(),
        ChoiceKey::PbrDofQuality => crate::pbr_dof::PbrDofQuality::from_u32(cfg.depth_of_field.quality)
            .label()
            .to_string(),
        ChoiceKey::PbrDofDebugView => dof_debug_name(cfg.depth_of_field.debug_view).to_string(),
        ChoiceKey::DebugViewExclusive => debug_view_name(debug_view_index(cfg)),
        ChoiceKey::EnvWeather => {
            if let Some(id) = env_ctrl.and_then(|e| e.selected_weather) {
                sky.and_then(|s| s.available_weathers().into_iter().find(|(wid, _)| *wid == id).map(|(_, n)| n))
                    .unwrap_or_else(|| format!("{id:08X}"))
            } else {
                let cur = sky.and_then(|s| s.weather.edid.as_deref()).unwrap_or("Game");
                format!("Auto ({cur})")
            }
        }
    }
}

fn cloud_forced_type_name(v: u32) -> &'static str {
    match v {
        1 => "Sheet",
        2 => "Cumulus",
        3 => "Tower",
        _ => "Weather Mix (Auto)",
    }
}

fn sun_shadows_index(sky: Option<&SkyState>, perf: Option<&PerformanceShadows>) -> usize {
    if sky.is_some_and(|s| !s.shadows) {
        0
    } else if perf.is_some_and(|p| p.0) {
        1
    } else {
        2
    }
}

fn shadow_resolution_index(shadow_map: Option<&bevy::light::DirectionalLightShadowMap>) -> usize {
    let size = shadow_map.map_or(2048, |m| m.size);
    SHADOW_RESOLUTIONS
        .iter()
        .position(|&(_, s)| s == size)
        .unwrap_or(0)
}

fn aa_choice_index(graphics: Option<&Graphics>, msaa: Option<&MsaaSetting>) -> usize {
    let aa = graphics.map_or(ScreenAa::Off, |g| g.screen_aa);
    let m = msaa.map_or(Msaa::Off, |ms| ms.0);
    AA_CHOICES
        .iter()
        .position(|&(_, a, ms)| a == aa && (aa != ScreenAa::Off || ms == m))
        .unwrap_or(0)
}

fn cycle_shadow_filter(cur: ShadowFilteringMethod, dir: i8) -> ShadowFilteringMethod {
    let idx = SHADOW_FILTERS.iter().position(|&(_, m)| m == cur).unwrap_or(1);
    let next = (idx as isize + (dir as isize)).rem_euclid(SHADOW_FILTERS.len() as isize) as usize;
    SHADOW_FILTERS[next].1
}

fn cycle_upscaler(cur: Upscaler, dir: i8) -> Upscaler {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    const ALL: [Upscaler; 6] = [
        Upscaler::Off,
        Upscaler::Fsr,
        Upscaler::Dlss,
        Upscaler::Sgsr2,
        Upscaler::Bilinear,
        Upscaler::MetalFx,
    ];
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    const ALL: [Upscaler; 5] = [
        Upscaler::Off,
        Upscaler::Fsr,
        Upscaler::Dlss,
        Upscaler::Sgsr2,
        Upscaler::Bilinear,
    ];
    let idx = ALL.iter().position(|&x| x == cur).unwrap_or(0);
    let next = (idx as isize + (dir as isize)).rem_euclid(ALL.len() as isize) as usize;
    ALL[next]
}

fn cycle_upscale_quality(cur: UpscaleQuality, dir: i8) -> UpscaleQuality {
    let idx = UpscaleQuality::ALL.iter().position(|&x| x == cur).unwrap_or(1);
    let next = (idx as isize + (dir as isize)).rem_euclid(UpscaleQuality::ALL.len() as isize) as usize;
    UpscaleQuality::ALL[next]
}

fn cycle_dlss_model(cur: DlssModel, dir: i8) -> DlssModel {
    let idx = DlssModel::ALL.iter().position(|&x| x == cur).unwrap_or(0);
    let next = (idx as isize + (dir as isize)).rem_euclid(DlssModel::ALL.len() as isize) as usize;
    DlssModel::ALL[next]
}

fn cycle_full_detail(cur: FullDetail, dir: i8) -> FullDetail {
    let idx = FullDetail::CHOICES.iter().position(|&(_, x)| x == cur).unwrap_or(0);
    let next = (idx as isize + (dir as isize)).rem_euclid(FullDetail::CHOICES.len() as isize) as usize;
    FullDetail::CHOICES[next].1
}

fn cycle_distant_objects(cur: DistantObjects, dir: i8) -> DistantObjects {
    let idx = DistantObjects::CHOICES.iter().position(|&(_, x)| x == cur).unwrap_or(0);
    let next = (idx as isize + (dir as isize)).rem_euclid(DistantObjects::CHOICES.len() as isize) as usize;
    DistantObjects::CHOICES[next].1
}

fn cycle_cloud_level(cur: CloudLevel, dir: i8) -> CloudLevel {
    const ALL: [CloudLevel; 3] = [CloudLevel::Performance, CloudLevel::Normal, CloudLevel::High];
    let idx = ALL.iter().position(|&x| x == cur).unwrap_or(1);
    let next = (idx as isize + (dir as isize)).rem_euclid(ALL.len() as isize) as usize;
    ALL[next]
}

fn cycle_ao_level(cur: AoLevel, dir: i8) -> AoLevel {
    const ALL: [AoLevel; 2] = [AoLevel::Performance, AoLevel::Quality];
    let idx = ALL.iter().position(|&x| x == cur).unwrap_or(1);
    let next = (idx as isize + (dir as isize)).rem_euclid(ALL.len() as isize) as usize;
    ALL[next]
}

/// Programmatic Live Studio UI driver for the Vegas Shader (`O`) overlay (Phase L3).
/// Idle when `bridge.request` is `None` (single branch, zero allocations).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn process_studio_ui(
    mut bridge: ResMut<super::StudioUiBridge>,
    mut state: ResMut<ShaderOverlayState>,
    mut game_res: (
        Option<ResMut<Graphics>>,
        Option<ResMut<AirStrengthSetting>>,
        Option<ResMut<TonePresets>>,
        Option<ResMut<SkyState>>,
        Option<ResMut<EnvironmentControl>>,
        Option<ResMut<ReflectionReach>>,
        Option<ResMut<TerrainParallaxDepth>>,
        Option<ResMut<TerrainParallaxContrast>>,
        Option<ResMut<crate::grass::GrassConfig>>,
        Option<Res<CloudHeightSetting>>,
    ),
    ui_nodes: (
        Query<(&PageSelect, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
        Query<(&ToggleButton, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
        Query<(&SliderTrack, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
        Query<(&ChoiceStep, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
        Query<(&TopButton, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
        Query<(&FolderToggle, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
    ),
) {
    let Some(action) = bridge.request.take() else {
        return;
    };
    let result = match action {
        super::StudioUiAction::Open { page } => {
            if let Some(ref p) = page {
                match PageId::from_env(p) {
                    Some(pid) => {
                        state.active_page = pid;
                        state.search.clear();
                    }
                    None => {
                        bridge.response = Some(Err(format!("unknown overlay page: {p:?}")));
                        return;
                    }
                }
            }
            state.set_open(true);
            Ok(serde_json::json!({
                "open": state.open,
                "page": state.active_page.label(),
                "folder": FolderId::ALL.iter().find(|f| f.pages().contains(&state.active_page)).map(|f| f.label()),
            }))
        }
        super::StudioUiAction::Close => {
            state.set_open(false);
            Ok(serde_json::json!({ "open": state.open }))
        }
        super::StudioUiAction::Search { text } => {
            state.search = text;
            Ok(serde_json::json!({ "search": state.search, "open": state.open }))
        }
        super::StudioUiAction::Tree => {
            let rect_json = |cn: &ComputedNode, gt: &UiGlobalTransform| -> serde_json::Value {
                let sz = cn.size();
                let center = gt.translation;
                serde_json::json!({
                    "x": center.x - sz.x * 0.5,
                    "y": center.y - sz.y * 0.5,
                    "w": sz.x,
                    "h": sz.y,
                })
            };
            let mut page_rects: std::collections::HashMap<String, serde_json::Value> = std::collections::HashMap::new();
            for (PageSelect(pid), cn, gt, vis) in &ui_nodes.0 {
                if vis.get() {
                    page_rects.insert(pid.label().to_string(), rect_json(cn, gt));
                }
            }
            let mut toggle_rects: std::collections::HashMap<ToggleKey, serde_json::Value> = std::collections::HashMap::new();
            for (ToggleButton(tk), cn, gt, vis) in &ui_nodes.1 {
                if vis.get() {
                    toggle_rects.insert(*tk, rect_json(cn, gt));
                }
            }
            let mut slider_rects: std::collections::HashMap<SliderKey, serde_json::Value> = std::collections::HashMap::new();
            for (SliderTrack(sk), cn, gt, vis) in &ui_nodes.2 {
                if vis.get() {
                    slider_rects.insert(*sk, rect_json(cn, gt));
                }
            }
            let mut choice_rects: std::collections::HashMap<ChoiceKey, serde_json::Value> = std::collections::HashMap::new();
            for (ChoiceStep { key, dir }, cn, gt, vis) in &ui_nodes.3 {
                if vis.get() && *dir >= 0 {
                    choice_rects.insert(*key, rect_json(cn, gt));
                }
            }
            let mut top_rects: std::collections::HashMap<String, serde_json::Value> = std::collections::HashMap::new();
            for (TopButton(act), cn, gt, vis) in &ui_nodes.4 {
                if vis.get() {
                    top_rects.insert(format!("{act:?}"), rect_json(cn, gt));
                }
            }

            let mut pages: Vec<serde_json::Value> = Vec::new();
            for f in FolderId::ALL {
                for &p in f.pages() {
                    pages.push(serde_json::json!({
                        "folder": f.label(),
                        "page": p.label(),
                        "active": p == state.active_page,
                        "dirty": state.page_dirty(p),
                        "rect": page_rects.get(p.label()),
                    }));
                }
            }

            let search_lc = state.search.trim().to_ascii_lowercase();
            let mut widgets: Vec<serde_json::Value> = Vec::new();
            for row in page_rows(state.active_page) {
                if !search_lc.is_empty() {
                    let row_lbl = match &row {
                        RowSpec::Toggle { label, .. }
                        | RowSpec::Slider { label, .. }
                        | RowSpec::Choice { label, .. }
                        | RowSpec::Action { label, .. }
                        | RowSpec::TextInput { label, .. }
                        | RowSpec::SubHeader(label)
                        | RowSpec::Note(label) => *label,
                    };
                    if !row_lbl.to_ascii_lowercase().contains(&search_lc) {
                        continue;
                    }
                }
                match row {
                    RowSpec::Toggle { label, key, restart } => {
                        let on = match key {
                            ToggleKey::Gfx(gk) => game_res.0.as_deref().is_some_and(|g| gk.get(g)),
                            ToggleKey::EnvFreezeClock => game_res.4.as_deref().is_some_and(|e| e.freeze_clock),
                            ToggleKey::NoInteriorSunShadows => game_res.3.as_deref().is_some_and(|s| s.no_interior_sun_shadows),
                            ToggleKey::PresetBypass => game_res.2.as_deref().is_some_and(|t| t.is_bypassed()),
                            ToggleKey::GrassEnabled => game_res.8.as_deref().is_some_and(|g| g.enabled),
                            other => other.read_config(&state.config),
                        };
                        widgets.push(serde_json::json!({
                            "kind": "toggle",
                            "label": label,
                            "value": on,
                            "restart": restart,
                            "rect": toggle_rects.get(&key),
                        }));
                    }
                    RowSpec::Slider { label, key, .. } => {
                        let val = read_slider_val(
                            key,
                            &state.config,
                            SliderReadRes {
                                air: game_res.1.as_deref(),
                                env_ctrl: game_res.4.as_deref(),
                                sky: game_res.3.as_deref(),
                                ssr_reach: game_res.5.as_deref(),
                                parallax_depth: game_res.6.as_deref(),
                                parallax_contrast: game_res.7.as_deref(),
                            },
                        );
                        let (min_v, max_v, step_v, _) = key.bounds();
                        widgets.push(serde_json::json!({
                            "kind": "slider",
                            "label": label,
                            "value": val,
                            "min": min_v,
                            "max": max_v,
                            "step": step_v,
                            "rect": slider_rects.get(&key),
                        }));
                    }
                    RowSpec::Choice { label, key, restart } => {
                        let disp = choice_display_value(
                            key,
                            &state.config,
                            game_res.0.as_deref(),
                            game_res.2.as_deref(),
                            game_res.3.as_deref(),
                            None,
                            None,
                            None,
                            game_res.4.as_deref(),
                            None,
                            None,
                            game_res.9.as_deref(),
                        );
                        widgets.push(serde_json::json!({
                            "kind": "choice",
                            "label": label,
                            "value": disp,
                            "restart": restart,
                            "rect": choice_rects.get(&key),
                        }));
                    }
                    RowSpec::Action { label, button, action } => {
                        let k = format!("{action:?}");
                        widgets.push(serde_json::json!({
                            "kind": "action",
                            "label": label,
                            "button": button,
                            "action": k,
                            "rect": top_rects.get(&k),
                        }));
                    }
                    RowSpec::SubHeader(text) => {
                        widgets.push(serde_json::json!({ "kind": "subheader", "label": text }));
                    }
                    RowSpec::Note(text) => {
                        widgets.push(serde_json::json!({ "kind": "note", "label": text }));
                    }
                    RowSpec::TextInput { label, .. } => {
                        widgets.push(serde_json::json!({ "kind": "text_input", "label": label }));
                    }
                }
            }

            Ok(serde_json::json!({
                "open": state.open,
                "active_page": state.active_page.label(),
                "search": state.search,
                "dirty": state.dirty(),
                "debug_view_index": debug_view_index(&state.config),
                "debug_view_name": debug_view_name(debug_view_index(&state.config)),
                "status_line": state.status_line,
                "pages": pages,
                "widgets": widgets,
            }))
        }
        super::StudioUiAction::Click { label, x, y, dir } => {
            // 1. Optional coordinate hit-test against live UI nodes when label is absent.
            if label.is_none() {
                if let (Some(px), Some(py)) = (x, y) {
                    let hit = |cn: &ComputedNode, gt: &UiGlobalTransform| -> bool {
                        let sz = cn.size();
                        let c = gt.translation;
                        px >= c.x - sz.x * 0.5 && px <= c.x + sz.x * 0.5 && py >= c.y - sz.y * 0.5 && py <= c.y + sz.y * 0.5
                    };
                    for (PageSelect(pid), cn, gt, vis) in &ui_nodes.0 {
                        if vis.get() && hit(cn, gt) {
                            state.active_page = *pid;
                            state.search.clear();
                            bridge.response = Some(Ok(serde_json::json!({ "clicked": "page", "page": pid.label() })));
                            return;
                        }
                    }
                    for (ToggleButton(tk), cn, gt, vis) in &ui_nodes.1 {
                        if vis.get() && hit(cn, gt) {
                            let new_val = studio_toggle_key(*tk, &mut state, game_res.0.as_deref_mut(), game_res.2.as_deref_mut(), game_res.4.as_deref_mut(), game_res.3.as_deref_mut(), game_res.8.as_deref_mut());
                            bridge.response = Some(Ok(serde_json::json!({ "clicked": "toggle", "value": new_val })));
                            return;
                        }
                    }
                    for (FolderToggle(fid), cn, gt, vis) in &ui_nodes.5 {
                        if vis.get() && hit(cn, gt) {
                            let idx = fid.index();
                            state.collapsed_folders[idx] = !state.collapsed_folders[idx];
                            bridge.response = Some(Ok(serde_json::json!({ "clicked": "folder", "folder": fid.label(), "collapsed": state.collapsed_folders[idx] })));
                            return;
                        }
                    }
                    for (ChoiceStep { key, dir: step_dir }, cn, gt, vis) in &ui_nodes.3 {
                        if vis.get() && hit(cn, gt) && *key == ChoiceKey::DebugViewExclusive {
                            let cur = debug_view_index(&state.config);
                            let next = (cur as isize + (*step_dir as isize)).rem_euclid(DEBUG_VIEW_COUNT as isize) as usize;
                            apply_debug_view_index(&mut state.config, next);
                            state.env_bend_debug_override = false;
                            bridge.response = Some(Ok(serde_json::json!({ "clicked": "choice", "index": next, "value": debug_view_name(next) })));
                            return;
                        }
                    }
                    for (TopButton(act), cn, gt, vis) in &ui_nodes.4 {
                        if vis.get() && hit(cn, gt) {
                            studio_apply_top_action(*act, &mut state, game_res.1.as_deref_mut(), game_res.3.as_deref_mut(), game_res.4.as_deref_mut());
                            bridge.response = Some(Ok(serde_json::json!({ "clicked": "action", "action": format!("{act:?}") })));
                            return;
                        }
                    }
                    bridge.response = Some(Err(format!("no clickable overlay widget at ({px:.1}, {py:.1})")));
                    return;
                }
                bridge.response = Some(Err("click requires either `label` or (`x`, `y`)".to_string()));
                return;
            }
            let needle = label.unwrap_or_default().trim().to_ascii_lowercase();
            // Check page names first.
            if let Some(pid) = PageId::from_env(&needle).or_else(|| {
                FolderId::ALL
                    .iter()
                    .flat_map(|f| f.pages().iter().copied())
                    .find(|p| p.label().to_ascii_lowercase() == needle)
            }) {
                state.active_page = pid;
                state.search.clear();
                bridge.response = Some(Ok(serde_json::json!({ "clicked": "page", "page": pid.label() })));
                return;
            }
            // Check active page widgets by exact or substring match.
            let rows = page_rows(state.active_page);
            let matched = rows.iter().find(|r| match r {
                RowSpec::Toggle { label, .. }
                | RowSpec::Slider { label, .. }
                | RowSpec::Choice { label, .. }
                | RowSpec::Action { label, .. } => label.to_ascii_lowercase() == needle,
                _ => false,
            }).or_else(|| {
                rows.iter().find(|r| match r {
                    RowSpec::Toggle { label, .. }
                    | RowSpec::Slider { label, .. }
                    | RowSpec::Choice { label, .. }
                    | RowSpec::Action { label, .. } => label.to_ascii_lowercase().contains(&needle),
                    _ => false,
                })
            });
            match matched {
                Some(RowSpec::Toggle { label, key, .. }) => {
                    let new_val = studio_toggle_key(*key, &mut state, game_res.0.as_deref_mut(), game_res.2.as_deref_mut(), game_res.4.as_deref_mut(), game_res.3.as_deref_mut(), game_res.8.as_deref_mut());
                    Ok(serde_json::json!({ "clicked": "toggle", "label": label, "value": new_val }))
                }
                Some(RowSpec::Slider { label, key, .. }) => {
                    let cur = read_slider_val(
                        *key,
                        &state.config,
                        SliderReadRes {
                            air: game_res.1.as_deref(),
                            env_ctrl: game_res.4.as_deref(),
                            sky: game_res.3.as_deref(),
                            ssr_reach: game_res.5.as_deref(),
                            parallax_depth: game_res.6.as_deref(),
                            parallax_contrast: game_res.7.as_deref(),
                        },
                    );
                    let (lo, hi, step_v, _) = key.bounds();
                    let next = (cur + (dir.signum() as f32) * step_v).clamp(lo, hi);
                    write_slider_val(
                        *key,
                        &mut state.config,
                        SliderWriteRes {
                            air: game_res.1.as_deref_mut(),
                            env_ctrl: game_res.4.as_deref_mut(),
                            sky: game_res.3.as_deref_mut(),
                            ssr_reach: game_res.5.as_deref_mut(),
                            parallax_depth: game_res.6.as_deref_mut(),
                            parallax_contrast: game_res.7.as_deref_mut(),
                        },
                        next,
                    );
                    Ok(serde_json::json!({ "clicked": "slider", "label": label, "value": next }))
                }
                Some(RowSpec::Action { label, action, .. }) => {
                    studio_apply_top_action(*action, &mut state, game_res.1.as_deref_mut(), game_res.3.as_deref_mut(), game_res.4.as_deref_mut());
                    Ok(serde_json::json!({ "clicked": "action", "label": label, "action": format!("{action:?}") }))
                }
                Some(RowSpec::Choice { label, key, .. }) => {
                    if *key == ChoiceKey::DebugViewExclusive {
                        let cur = debug_view_index(&state.config);
                        let next = (cur as isize + (dir.signum() as isize)).rem_euclid(DEBUG_VIEW_COUNT as isize) as usize;
                        apply_debug_view_index(&mut state.config, next);
                        state.env_bend_debug_override = false;
                        Ok(serde_json::json!({ "clicked": "choice", "label": label, "index": next, "value": debug_view_name(next) }))
                    } else {
                        Err(format!("choice `{label}` should be updated via `studio_shader(action='set')`"))
                    }
                }
                _ => Err(format!("no widget matching `{needle}` on page `{}`", state.active_page.label())),
            }
        }
        super::StudioUiAction::Set { label, value } => {
            let needle = label.trim().to_ascii_lowercase();
            let rows = page_rows(state.active_page);
            let matched = rows.iter().find(|r| match r {
                RowSpec::Toggle { label, .. } | RowSpec::Slider { label, .. } | RowSpec::Choice { label, .. } => {
                    label.to_ascii_lowercase() == needle
                }
                _ => false,
            }).or_else(|| {
                rows.iter().find(|r| match r {
                    RowSpec::Toggle { label, .. } | RowSpec::Slider { label, .. } | RowSpec::Choice { label, .. } => {
                        label.to_ascii_lowercase().contains(&needle)
                    }
                    _ => false,
                })
            });
            match matched {
                Some(RowSpec::Slider { label, key, .. }) => {
                    let Some(v) = value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse::<f64>().ok())) else {
                        bridge.response = Some(Err(format!("slider `{label}` expects a numeric value")));
                        return;
                    };
                    let (lo, hi, _, _) = key.bounds();
                    let clamped = (v as f32).clamp(lo, hi);
                    write_slider_val(
                        *key,
                        &mut state.config,
                        SliderWriteRes {
                            air: game_res.1.as_deref_mut(),
                            env_ctrl: game_res.4.as_deref_mut(),
                            sky: game_res.3.as_deref_mut(),
                            ssr_reach: game_res.5.as_deref_mut(),
                            parallax_depth: game_res.6.as_deref_mut(),
                            parallax_contrast: game_res.7.as_deref_mut(),
                        },
                        clamped,
                    );
                    Ok(serde_json::json!({ "set": "slider", "label": label, "value": clamped }))
                }
                Some(RowSpec::Toggle { label, key, .. }) => {
                    let Some(want) = value.as_bool().or_else(|| {
                        value.as_str().and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                            "true" | "1" | "on" => Some(true),
                            "false" | "0" | "off" => Some(false),
                            _ => None,
                        })
                    }) else {
                        bridge.response = Some(Err(format!("toggle `{label}` expects a boolean value")));
                        return;
                    };
                    let cur = match *key {
                        ToggleKey::Gfx(gk) => game_res.0.as_deref().is_some_and(|g| gk.get(g)),
                        ToggleKey::EnvFreezeClock => game_res.4.as_deref().is_some_and(|e| e.freeze_clock),
                        ToggleKey::NoInteriorSunShadows => game_res.3.as_deref().is_some_and(|s| s.no_interior_sun_shadows),
                        ToggleKey::PresetBypass => game_res.2.as_deref().is_some_and(|t| t.is_bypassed()),
                        ToggleKey::GrassEnabled => game_res.8.as_deref().is_some_and(|g| g.enabled),
                        other => other.read_config(&state.config),
                    };
                    let final_val = if cur != want {
                        studio_toggle_key(*key, &mut state, game_res.0.as_deref_mut(), game_res.2.as_deref_mut(), game_res.4.as_deref_mut(), game_res.3.as_deref_mut(), game_res.8.as_deref_mut())
                    } else {
                        cur
                    };
                    Ok(serde_json::json!({ "set": "toggle", "label": label, "value": final_val }))
                }
                Some(RowSpec::Choice { label, key, .. }) if *key == ChoiceKey::DebugViewExclusive => {
                    let idx = value
                        .as_u64()
                        .map(|u| u as usize)
                        .or_else(|| value.as_str().and_then(super::debug_view_by_name));
                    match idx {
                        Some(i) if i < DEBUG_VIEW_COUNT => {
                            apply_debug_view_index(&mut state.config, i);
                            state.env_bend_debug_override = false;
                            Ok(serde_json::json!({ "set": "choice", "label": label, "index": i, "value": debug_view_name(i) }))
                        }
                        _ => Err(format!("invalid debug view value: {value}")),
                    }
                }
                _ => Err(format!("no settable widget matching `{needle}` on page `{}`", state.active_page.label())),
            }
        }
    };
    bridge.response = Some(result);
}

impl ToggleKey {
    fn read_config(self, cfg: &config::ShaderConfig) -> bool {
        match self {
            Self::TonemapEnable => cfg.visual_preset.enabled,
            Self::AoMultibounce => cfg.ao.multibounce,
            Self::HeatHazeForce => cfg.heat_haze.force_strength,
            Self::PbrDofEnable => cfg.depth_of_field.enabled,
            Self::PbrDofScatter => cfg.depth_of_field.scatter_enabled,
            Self::PbrDofDistantBlur => cfg.depth_of_field.distant_blur,
            Self::GrassCastShadows => cfg.grass.cast_shadows,
            Self::GrassScrubTranslucency => cfg.grass.scrub_translucency,
            Self::GrassLodEnabled => cfg.grass.lod_enabled,
            Self::GrassDistanceThinning => cfg.grass.distance_thinning,
            Self::GrassHizCull => cfg.grass.hiz_cull,
            Self::CloudPhysicalArchetypes => cfg.clouds.physical_archetypes,
            Self::CloudIbl => cfg.clouds.cloud_ibl,
            Self::AerialPhysicalLut => cfg.aerial.physical_lut,
            Self::PcssSunShadows => cfg.light_shadows.pcss_sun_shadows,
            Self::AoBentNormals => cfg.ao.bent_normals,
            Self::AirLocalLights => cfg.air_local.enabled,
            Self::PostPhysicalHalation => cfg.post_extra.physical_halation,
            Self::TerrainPomSelfShadow => cfg.terrain.pom_self_shadow,
            Self::SsrPbrEnable => cfg.ssr_pbr.enabled,
            Self::WetnessEnable => cfg.wetness.enabled,
            Self::WetnessForce => cfg.wetness.force_wetness,
            Self::SkinSssEnable => cfg.skin_sss.enabled,
            Self::FlDeferredEnable => cfg.flashlight_deferred.enabled,
            Self::FlDeferredPreview => cfg.flashlight_deferred.always_on_preview,
            Self::FlDeferredReplaceForward => cfg.flashlight_deferred.replace_forward_spot,
            Self::PhysSunEnable => cfg.physical_celestial.physical_sun,
            Self::PhysSunArc => cfg.physical_celestial.physical_sun_arc,
            Self::PhysSunSeasonalDecl => cfg.physical_celestial.seasonal_declination,
            Self::PhysSunWeatherCoupling => cfg.physical_celestial.weather_coupling,
            Self::PhysSunTwilight => cfg.physical_celestial.physical_twilight,
            Self::PhysMoonEnable => cfg.physical_celestial.physical_moon,
            Self::PhysMoonStarOcclusion => cfg.physical_celestial.star_moon_occlusion,
            Self::SkylightingEnable => cfg.skylighting.enabled,
            Self::WorldPbrEnable => cfg.materials.world_pbr_enabled,
            Self::Gfx(_)
            | Self::NoInteriorSunShadows
            | Self::PresetBypass
            | Self::GrassEnabled
            | Self::EnvFreezeClock => false,
        }
    }

    fn toggle_config(self, cfg: &mut config::ShaderConfig) -> bool {
        match self {
            Self::TonemapEnable => {
                cfg.visual_preset.enabled = !cfg.visual_preset.enabled;
                cfg.tonemapping.enabled = false;
                cfg.visual_preset.enabled
            }
            Self::AoMultibounce => { cfg.ao.multibounce = !cfg.ao.multibounce; cfg.ao.multibounce }
            Self::HeatHazeForce => { cfg.heat_haze.force_strength = !cfg.heat_haze.force_strength; cfg.heat_haze.force_strength }
            Self::PbrDofEnable => { cfg.depth_of_field.enabled = !cfg.depth_of_field.enabled; cfg.depth_of_field.enabled }
            Self::PbrDofScatter => { cfg.depth_of_field.scatter_enabled = !cfg.depth_of_field.scatter_enabled; cfg.depth_of_field.scatter_enabled }
            Self::PbrDofDistantBlur => { cfg.depth_of_field.distant_blur = !cfg.depth_of_field.distant_blur; cfg.depth_of_field.distant_blur }
            Self::GrassCastShadows => { cfg.grass.cast_shadows = !cfg.grass.cast_shadows; cfg.grass.cast_shadows }
            Self::GrassScrubTranslucency => { cfg.grass.scrub_translucency = !cfg.grass.scrub_translucency; cfg.grass.scrub_translucency }
            Self::GrassLodEnabled => { cfg.grass.lod_enabled = !cfg.grass.lod_enabled; cfg.grass.lod_enabled }
            Self::GrassDistanceThinning => { cfg.grass.distance_thinning = !cfg.grass.distance_thinning; cfg.grass.distance_thinning }
            Self::GrassHizCull => { cfg.grass.hiz_cull = !cfg.grass.hiz_cull; cfg.grass.hiz_cull }
            Self::CloudPhysicalArchetypes => { cfg.clouds.physical_archetypes = !cfg.clouds.physical_archetypes; cfg.clouds.physical_archetypes }
            Self::CloudIbl => { cfg.clouds.cloud_ibl = !cfg.clouds.cloud_ibl; cfg.clouds.cloud_ibl }
            Self::AerialPhysicalLut => { cfg.aerial.physical_lut = !cfg.aerial.physical_lut; cfg.aerial.physical_lut }
            Self::PcssSunShadows => { cfg.light_shadows.pcss_sun_shadows = !cfg.light_shadows.pcss_sun_shadows; cfg.light_shadows.pcss_sun_shadows }
            Self::AoBentNormals => { cfg.ao.bent_normals = !cfg.ao.bent_normals; cfg.ao.bent_normals }
            Self::AirLocalLights => { cfg.air_local.enabled = !cfg.air_local.enabled; cfg.air_local.enabled }
            Self::PostPhysicalHalation => { cfg.post_extra.physical_halation = !cfg.post_extra.physical_halation; cfg.post_extra.physical_halation }
            Self::TerrainPomSelfShadow => { cfg.terrain.pom_self_shadow = !cfg.terrain.pom_self_shadow; cfg.terrain.pom_self_shadow }
            Self::SsrPbrEnable => { cfg.ssr_pbr.enabled = !cfg.ssr_pbr.enabled; cfg.ssr_pbr.enabled }
            Self::WetnessEnable => { cfg.wetness.enabled = !cfg.wetness.enabled; cfg.wetness.enabled }
            Self::WetnessForce => {
                cfg.wetness.force_wetness = !cfg.wetness.force_wetness;
                if cfg.wetness.force_wetness {
                    cfg.wetness.enabled = true;
                }
                cfg.wetness.force_wetness
            }
            Self::SkinSssEnable => { cfg.skin_sss.enabled = !cfg.skin_sss.enabled; cfg.skin_sss.enabled }
            Self::FlDeferredEnable => { cfg.flashlight_deferred.enabled = !cfg.flashlight_deferred.enabled; cfg.flashlight_deferred.enabled }
            Self::FlDeferredPreview => {
                cfg.flashlight_deferred.always_on_preview = !cfg.flashlight_deferred.always_on_preview;
                if cfg.flashlight_deferred.always_on_preview {
                    cfg.flashlight_deferred.enabled = true;
                }
                cfg.flashlight_deferred.always_on_preview
            }
            Self::FlDeferredReplaceForward => { cfg.flashlight_deferred.replace_forward_spot = !cfg.flashlight_deferred.replace_forward_spot; cfg.flashlight_deferred.replace_forward_spot }
            Self::PhysSunEnable => { cfg.physical_celestial.physical_sun = !cfg.physical_celestial.physical_sun; cfg.physical_celestial.physical_sun }
            Self::PhysSunArc => { cfg.physical_celestial.physical_sun_arc = !cfg.physical_celestial.physical_sun_arc; cfg.physical_celestial.physical_sun_arc }
            Self::PhysSunSeasonalDecl => { cfg.physical_celestial.seasonal_declination = !cfg.physical_celestial.seasonal_declination; cfg.physical_celestial.seasonal_declination }
            Self::PhysSunWeatherCoupling => { cfg.physical_celestial.weather_coupling = !cfg.physical_celestial.weather_coupling; cfg.physical_celestial.weather_coupling }
            Self::PhysSunTwilight => { cfg.physical_celestial.physical_twilight = !cfg.physical_celestial.physical_twilight; cfg.physical_celestial.physical_twilight }
            Self::PhysMoonEnable => { cfg.physical_celestial.physical_moon = !cfg.physical_celestial.physical_moon; cfg.physical_celestial.physical_moon }
            Self::PhysMoonStarOcclusion => { cfg.physical_celestial.star_moon_occlusion = !cfg.physical_celestial.star_moon_occlusion; cfg.physical_celestial.star_moon_occlusion }
            Self::SkylightingEnable => { cfg.skylighting.enabled = !cfg.skylighting.enabled; cfg.skylighting.enabled }
            Self::WorldPbrEnable => { cfg.materials.world_pbr_enabled = !cfg.materials.world_pbr_enabled; cfg.materials.world_pbr_enabled }
            Self::Gfx(_)
            | Self::NoInteriorSunShadows
            | Self::PresetBypass
            | Self::GrassEnabled
            | Self::EnvFreezeClock => false,
        }
    }
}

fn studio_apply_top_action(
    action: TopAction,
    state: &mut ShaderOverlayState,
    air: Option<&mut AirStrengthSetting>,
    sky: Option<&mut SkyState>,
    env_ctrl: Option<&mut EnvironmentControl>,
) {
    match action {
        TopAction::ClearDebugView => {
            apply_debug_view_index(&mut state.config, 0);
            state.env_bend_debug_override = false;
        }
        TopAction::ResetEnvironment => {
            if let Some(ec) = env_ctrl {
                ec.freeze_clock = false;
                ec.selected_weather = None;
                if let Some(s) = sky {
                    ec.frozen_hour = s.hour;
                    s.select_overlay_weather(None);
                }
            } else if let Some(s) = sky {
                s.select_overlay_weather(None);
            }
        }
        TopAction::ResetPage => state.reset_page(air),
        TopAction::ResetAll => state.reset_all(air),
        TopAction::Close => state.set_open(false),
        TopAction::ClearSearch => state.search.clear(),
        TopAction::Save => {
            let cfg = state.config_for_save();
            if config::save_to_disk(&cfg).is_ok() {
                state.saved_config = cfg;
            }
        }
        TopAction::Reload => {
            let (cfg, _, _) = config::load_from_disk();
            state.config = cfg.clone();
            state.saved_config = cfg.clone();
            state.session_snapshot = cfg;
        }
        TopAction::ToggleMenu(drop) => {
            state.open_dropdown = if state.open_dropdown == Some(drop) { None } else { Some(drop) };
        }
        TopAction::ScaleText(dir) => {
            let next = (state.config.style.text_scale + (dir as f32) * 0.1)
                .clamp(TEXT_SCALE_RANGE.0, TEXT_SCALE_RANGE.1);
            state.config.style.text_scale = (next * 10.0).round() / 10.0;
        }
        TopAction::ResetSidebarWidth => {
            state.config.style.sidebar_width = 260.0;
            state.open_dropdown = None;
        }
        _ => {}
    }
}

fn studio_toggle_key(
    tk: ToggleKey,
    state: &mut ShaderOverlayState,
    graphics: Option<&mut Graphics>,
    presets: Option<&mut TonePresets>,
    env_ctrl: Option<&mut EnvironmentControl>,
    sky: Option<&mut SkyState>,
    grass_cfg: Option<&mut crate::grass::GrassConfig>,
) -> bool {
    match tk {
        ToggleKey::Gfx(gk) => {
            if let Some(g) = graphics {
                let next = gk.toggle(g);
                if gk == GfxBoolKey::Anisotropic {
                    nvf_assets::texture::set_anisotropy(if next { 16 } else { 8 });
                }
                state.ini_dirty = true;
                next
            } else {
                false
            }
        }
        ToggleKey::NoInteriorSunShadows => {
            if let Some(s) = sky {
                s.no_interior_sun_shadows = !s.no_interior_sun_shadows;
                state.ini_dirty = true;
                s.no_interior_sun_shadows
            } else {
                false
            }
        }
        ToggleKey::PresetBypass => {
            if let Some(tp) = presets {
                if tp.can_toggle_bypass() {
                    let next = !tp.is_bypassed();
                    tp.set_bypass(next);
                    next
                } else {
                    false
                }
            } else {
                false
            }
        }
        ToggleKey::GrassEnabled => {
            if let Some(gc) = grass_cfg {
                gc.enabled = !gc.enabled;
                state.ini_dirty = true;
                gc.enabled
            } else {
                false
            }
        }
        ToggleKey::EnvFreezeClock => {
            if let Some(ec) = env_ctrl {
                ec.freeze_clock = !ec.freeze_clock;
                if ec.freeze_clock {
                    if let Some(s) = sky {
                        ec.frozen_hour = s.hour;
                    }
                }
                ec.freeze_clock
            } else {
                false
            }
        }
        other => other.toggle_config(&mut state.config),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_ui_system_updates_without_ecs_conflicts() {
        let mut app = App::new();
        app.init_resource::<ShaderOverlayState>()
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.update();
        app.world_mut().resource_mut::<ShaderOverlayState>().set_open(true);
        app.update();
        app.update();
        app.update();
        assert_eq!(app.world_mut().query::<&OverlayRoot>().iter(app.world()).count(), 1);
        let sb_children = app
            .world_mut()
            .query_filtered::<&Children, With<SidebarHost>>()
            .single(app.world())
            .expect("sidebar host populated");
        assert!(!sb_children.is_empty());
        let ct_children = app
            .world_mut()
            .query_filtered::<&Children, With<ContentHost>>()
            .single(app.world())
            .expect("content host populated");
        assert!(!ct_children.is_empty());

        // Switching skin at runtime respawns the shell and repopulates both hosts cleanly.
        app.world_mut().resource_mut::<ShaderOverlayState>().config.style.skin = "Pip-Boy".into();
        app.update();
        app.update();
        assert_eq!(app.world_mut().query::<&OverlayRoot>().iter(app.world()).count(), 1);
        let sb_children = app
            .world_mut()
            .query_filtered::<&Children, With<SidebarHost>>()
            .single(app.world())
            .expect("sidebar host populated after skin switch");
        assert!(!sb_children.is_empty());
        let ct_children = app
            .world_mut()
            .query_filtered::<&Children, With<ContentHost>>()
            .single(app.world())
            .expect("content host populated after skin switch");
        assert!(!ct_children.is_empty());

        // Scaling text while a dropdown is open also repopulates sidebar, content, and dropdown cleanly.
        {
            let mut st = app.world_mut().resource_mut::<ShaderOverlayState>();
            st.config.style.text_scale = 1.2;
            st.open_dropdown = Some(MenuDrop::View);
        }
        app.update();
        app.update();
        assert_eq!(app.world_mut().query::<&OverlayRoot>().iter(app.world()).count(), 1);
        let dd_children = app
            .world_mut()
            .query_filtered::<&Children, With<DropdownHost>>()
            .single(app.world())
            .expect("dropdown host populated after scale change");
        assert!(!dd_children.is_empty());
        let ct_children = app
            .world_mut()
            .query_filtered::<&Children, With<ContentHost>>()
            .single(app.world())
            .expect("content host populated after scale change");
        assert!(!ct_children.is_empty());

        // Switching across new Stage 1+2 pages (Tonemapping, TimeOfDay, GlowBloom, DepthOfField) renders cleanly.
        app.world_mut().insert_resource(TonePresets::default());
        for pid in [PageId::Tonemapping, PageId::TimeOfDay, PageId::GlowBloom, PageId::DepthOfField, PageId::Grass] {
            app.world_mut().resource_mut::<ShaderOverlayState>().active_page = pid;
            app.update();
            let children = app
                .world_mut()
                .query_filtered::<&Children, With<ContentHost>>()
                .single(app.world())
                .expect("content host populated after page switch");
            assert!(!children.is_empty(), "{pid:?} page should render rows");
        }
    }

    #[test]
    fn slider_audit_invariants_hold() {
        let mut cfg = config::ShaderConfig::default();
        // 1. Bokeh blades steps 0 (Circle) -> 5 -> 6 and back down 5 -> 0 cleanly.
        let s1 = SliderKey::DofBokehBlades.step_value(0.0, 1);
        assert_eq!(s1, 5.0);
        SliderKey::DofBokehBlades.write(&mut cfg, None, s1);
        assert_eq!(cfg.depth_of_field.bokeh_blades, 5);
        let s2 = SliderKey::DofBokehBlades.step_value(5.0, 1);
        SliderKey::DofBokehBlades.write(&mut cfg, None, s2);
        assert_eq!(cfg.depth_of_field.bokeh_blades, 6);
        let back = SliderKey::DofBokehBlades.step_value(5.0, -1);
        SliderKey::DofBokehBlades.write(&mut cfg, None, back);
        assert_eq!(cfg.depth_of_field.bokeh_blades, 0);

        // 2. Distant blur start/end preserve the >= 1000 unit separation in both directions.
        SliderKey::DofDistantStart.write(&mut cfg, None, 75_000.0);
        assert!(cfg.depth_of_field.distant_blur_end >= 76_000.0);
        SliderKey::DofDistantEnd.write(&mut cfg, None, 12_000.0);
        assert!(cfg.depth_of_field.distant_blur_start <= 11_000.0);

        // 3. Visual preset slider classification covers all preset sliders and excludes independent ones.
        assert!(SliderKey::TonemapExposure.is_visual_preset());
        assert!(SliderKey::LutStrength.is_visual_preset());
        assert!(SliderKey::BloomIntensity.is_visual_preset());
        assert!(SliderKey::PostVignette.is_visual_preset());
        assert!(SliderKey::AdaptEvBias.is_visual_preset());
        assert!(SliderKey::Lighting(LightingPeriod::Day, LightingField::Sun).is_visual_preset());
        assert!(SliderKey::SkySaturation.is_visual_preset());
        assert!(!SliderKey::SkyBrightness.is_visual_preset());
        assert!(!SliderKey::FogDensity.is_visual_preset());
        assert!(!SliderKey::BendSamples.is_visual_preset());
        assert!(!SliderKey::AirStrength.is_visual_preset());
        assert!(!SliderKey::DofAperture.is_visual_preset());

        // 4. INI-backed sliders are non-revertable and never mark ShaderSettings.toml dirty.
        let snap = config::ShaderConfig::default();
        for sk in [
            SliderKey::AuthoredSsrReach,
            SliderKey::TerrainParallaxDepth,
            SliderKey::TerrainParallaxContrast,
        ] {
            assert!(!sk.is_dirty(&cfg, &snap));
        }
        assert_eq!(SliderKey::AuthoredSsrReach.format(0.60), "0.60");
        assert_eq!(SliderKey::TerrainParallaxDepth.format(1.5), "150%");
        assert_eq!(SliderKey::TerrainParallaxContrast.format(0.4), "40%");
    }

    #[test]
    fn all_19_pages_render_without_ecs_conflicts() {
        let mut app = App::new();
        app.init_resource::<ShaderOverlayState>()
            .init_resource::<EnvironmentControl>()
            .init_resource::<ProfilerSnapshot>()
            .insert_resource(Graphics::preset(crate::graphics::Preset::Enhanced))
            .init_resource::<AirStrengthSetting>()
            .init_resource::<TonePresets>()
            .insert_resource(MsaaSetting(Msaa::Sample4))
            .init_resource::<KeptQuality>()
            .insert_resource(LightShadows { choice: 0 })
            .init_resource::<CloudHeightSetting>()
            .init_resource::<ReflectionReach>()
            .init_resource::<TerrainParallaxDepth>()
            .init_resource::<TerrainParallaxContrast>()
            .init_resource::<SurfaceBufferLiveConsumers>()
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);

        app.world_mut().resource_mut::<ShaderOverlayState>().set_open(true);
        app.update();
        app.update();

        assert_eq!(FolderId::ALL.len(), 5);
        let all_pages: Vec<PageId> = FolderId::ALL
            .iter()
            .flat_map(|f| f.pages().iter().copied())
            .collect();
        assert_eq!(all_pages.len(), 19);
        for pid in all_pages {
            app.world_mut().resource_mut::<ShaderOverlayState>().active_page = pid;
            app.update();
            assert_eq!(app.world_mut().query::<&OverlayRoot>().iter(app.world()).count(), 1);
            let children = app
                .world_mut()
                .query_filtered::<&Children, With<ContentHost>>()
                .single(app.world())
                .expect("content host populated");
            assert!(!children.is_empty(), "{pid:?} should render non-empty content");
        }

        // Verify Reflections Choice row carries the [Restart] badge and G-Buffer status renders.
        assert!(page_rows(PageId::WaterMisc).iter().any(|r| matches!(
            r,
            RowSpec::Choice { key: ChoiceKey::AuthoredReflections, restart: true, .. }
        )));
        assert!(page_rows(PageId::Indirect).iter().any(|r| matches!(
            r,
            RowSpec::Choice { key: ChoiceKey::RtBounceLook, restart: true, .. }
        )));
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::Status;
        app.update();
        let has_gbuffer_row = app
            .world_mut()
            .query::<&Text>()
            .iter(app.world())
            .any(|t| t.0 == "G-Buffer (Live)");
        assert!(has_gbuffer_row, "PageId::Status must render G-Buffer (Live) diagnostic");
    }

    #[test]
    fn debug_view_exclusive_clears_conflicting_flags_incl_pbr_dof() {
        let mut cfg = config::ShaderConfig::default();
        for idx in 0..DEBUG_VIEW_COUNT {
            // Dirty multiple flags first so mutual exclusion is truly tested.
            cfg.bend_sss.debug_view = true;
            cfg.ao.debug_view = true;
            cfg.ssgi.debug_view = true;
            cfg.heat_haze.mask_view = true;
            cfg.depth_of_field.debug_view = 9;
            cfg.ssr_pbr.debug_view = true;
            cfg.wetness.debug_view = true;
            cfg.surface_debug.channel = 3;
            cfg.skin_sss.debug_view = true;
            cfg.flashlight_deferred.debug_view = true;
            cfg.skylighting.debug_mode = 2;

            apply_debug_view_index(&mut cfg, idx);
            assert_eq!(debug_view_index(&cfg), idx);

            let active_count = usize::from(cfg.bend_sss.debug_view)
                + usize::from(cfg.ao.debug_view)
                + usize::from(cfg.ssgi.debug_view)
                + usize::from(cfg.heat_haze.mask_view)
                + usize::from(cfg.depth_of_field.debug_view > 0)
                + usize::from(cfg.ssr_pbr.debug_view)
                + usize::from(cfg.wetness.debug_view)
                + usize::from(cfg.surface_debug.channel > 0)
                + usize::from(cfg.skin_sss.debug_view)
                + usize::from(cfg.flashlight_deferred.debug_view)
                + usize::from(cfg.skylighting.debug_mode > 0);
            if idx == 0 {
                assert_eq!(active_count, 0);
            } else {
                assert_eq!(active_count, 1, "mode {idx} left conflicting flags active");
            }
        }

        // Verify PbrDofDebugView ChoiceStep routes through apply_debug_view_index and clears conflicts.
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.active_page = PageId::DepthOfField;
        st.config.ao.debug_view = true;
        st.env_bend_debug_override = true;
        app.insert_resource(st)
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.update();
        app.update();

        let dof_step = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::PbrDofDebugView && cs.dir == 1)
            .map(|(e, _)| e)
            .expect("PbrDofDebugView > button");
        *app.world_mut().get_mut::<PointerState>(dof_step).unwrap() = PointerState::Pressed;
        app.update();

        let st = app.world().resource::<ShaderOverlayState>();
        assert_eq!(st.config.depth_of_field.debug_view, 1);
        assert!(!st.config.ao.debug_view, "PbrDofDebugView must clear conflicting debug flags");
        assert!(!st.env_bend_debug_override);
        assert_eq!(debug_view_index(&st.config), 5);
    }

    #[test]
    fn screen_aa_shows_locked_under_upscaler_and_shadow_choices_format() {
        let cfg = config::ShaderConfig::default();
        let mut g = Graphics::preset(crate::graphics::Preset::Enhanced);
        let msaa = MsaaSetting(Msaa::Sample4);

        g.upscaler = UpscalerChoice::new(Upscaler::Off, UpscaleQuality::default());
        g.screen_aa = ScreenAa::Off;
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&msaa), None, None, None, None, None, None),
            "4x"
        );

        g.upscaler = UpscalerChoice::new(Upscaler::Dlss, UpscaleQuality::NativeAa);
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&msaa), None, None, None, None, None, None),
            "Off (upscaler active)"
        );

        // Bilinear is not temporal: allows Off/FXAA/SMAA and clarifies MSAA/TAA off when loaded from INI.
        g.upscaler = UpscalerChoice::new(Upscaler::Bilinear, UpscaleQuality::Quality);
        g.screen_aa = ScreenAa::Off;
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&msaa), None, None, None, None, None, None),
            "Off (MSAA/TAA off under Bilinear)"
        );
        g.screen_aa = ScreenAa::Taa;
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&MsaaSetting(Msaa::Off)), None, None, None, None, None, None),
            "Off (MSAA/TAA off under Bilinear)"
        );
        g.screen_aa = ScreenAa::Fxaa;
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&msaa), None, None, None, None, None, None),
            "FXAA"
        );
        g.screen_aa = ScreenAa::Smaa;
        assert_eq!(
            choice_display_value(ChoiceKey::ScreenAa, &cfg, Some(&g), None, None, Some(&msaa), None, None, None, None, None, None),
            "SMAA"
        );

        // cycle_upscaler includes Bilinear and gates MetalFx to macOS/iOS.
        let mut seen = Vec::new();
        let mut u = Upscaler::Off;
        for _ in 0..8 {
            u = cycle_upscaler(u, 1);
            if !seen.contains(&u) {
                seen.push(u);
            }
        }
        assert!(seen.contains(&Upscaler::Bilinear));
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        assert!(!seen.contains(&Upscaler::MetalFx));

        let perf_on = PerformanceShadows(true);
        let perf_off = PerformanceShadows(false);
        let map_4k = bevy::light::DirectionalLightShadowMap { size: 4096 };
        assert_eq!(
            choice_display_value(ChoiceKey::SunShadows, &cfg, Some(&g), None, None, None, None, None, None, Some(&perf_on), None, None),
            "Performance"
        );
        assert_eq!(
            choice_display_value(ChoiceKey::SunShadows, &cfg, Some(&g), None, None, None, None, None, None, Some(&perf_off), None, None),
            "Quality"
        );
        assert_eq!(
            choice_display_value(ChoiceKey::ShadowResolution, &cfg, Some(&g), None, None, None, None, None, None, None, Some(&map_4k), None),
            "4096"
        );
        let ch = CloudHeightSetting(2);
        assert_eq!(
            choice_display_value(ChoiceKey::CloudHeight, &cfg, Some(&g), None, None, None, None, None, None, None, None, Some(&ch)),
            "Higher (2.5x)"
        );
    }

    #[test]
    fn scroll_resets_on_page_switch_and_search_change() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.active_page = PageId::DepthOfField;
        app.insert_resource(st)
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.update();
        app.update();

        // Simulate scrolled down on a long page.
        for (kind, mut sp) in app.world_mut().query::<(&OverlayScroll, &mut ScrollPosition)>().iter_mut(app.world_mut()) {
            if *kind == OverlayScroll::Content {
                sp.y = 320.0;
            }
        }
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::Status;
        app.update();

        let sp_y = app
            .world_mut()
            .query::<(&OverlayScroll, &ScrollPosition)>()
            .iter(app.world())
            .find(|(k, _)| **k == OverlayScroll::Content)
            .map(|(_, sp)| sp.y)
            .unwrap();
        assert_eq!(sp_y, 0.0, "switching page must reset content scroll to top");

        // Scroll again and trigger search filter change.
        for (kind, mut sp) in app.world_mut().query::<(&OverlayScroll, &mut ScrollPosition)>().iter_mut(app.world_mut()) {
            if *kind == OverlayScroll::Content {
                sp.y = 180.0;
            }
        }
        app.world_mut().resource_mut::<ShaderOverlayState>().search = "flashlight".into();
        app.update();

        let sp_y = app
            .world_mut()
            .query::<(&OverlayScroll, &ScrollPosition)>()
            .iter(app.world())
            .find(|(k, _)| **k == OverlayScroll::Content)
            .map(|(_, sp)| sp.y)
            .unwrap();
        assert_eq!(sp_y, 0.0, "changing search query must reset content scroll to top");
    }

    #[test]
    fn reload_syncs_session_snapshot_and_viewport_clamps_window() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.win_x = 700.0;
        st.win_y = 400.0;
        st.win_w = 960.0;
        st.win_h = 620.0;
        st.env_bend_debug_override = true;
        st.synced_initial_preset = true;
        st.session_snapshot.fog.density_scale = 0.25;
        app.insert_resource(st)
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.world_mut().spawn((
            Window {
                resolution: (800u32, 480u32).into(),
                ..default()
            },
            PrimaryWindow,
        ));
        app.update();
        app.update();

        let st = app.world().resource::<ShaderOverlayState>();
        assert!(st.win_w <= 776.0, "win_w {} should clamp to viewport", st.win_w);
        assert!(st.win_h <= 456.0, "win_h {} should clamp to viewport", st.win_h);
        assert!(st.win_x + st.win_w <= 800.0, "overlay right edge must stay inside viewport");
        assert!(st.win_y + st.win_h <= 480.0, "overlay bottom edge must stay inside viewport");

        // Open File dropdown so TopAction::Reload button exists and press it.
        app.world_mut().resource_mut::<ShaderOverlayState>().open_dropdown = Some(MenuDrop::File);
        app.update();
        let reload_btn = app
            .world_mut()
            .query::<(Entity, &TopButton)>()
            .iter(app.world())
            .find(|(_, tb)| tb.0 == TopAction::Reload)
            .map(|(e, _)| e)
            .expect("Reload dropdown button");
        *app.world_mut().get_mut::<PointerState>(reload_btn).unwrap() = PointerState::Pressed;
        app.update();

        let st = app.world().resource::<ShaderOverlayState>();
        assert_eq!(st.session_snapshot, st.config);
        assert!(st.snapshot_taken);
        assert!(!st.synced_initial_preset);
        assert!(!st.env_bend_debug_override);
    }

    #[test]
    fn subheader_search_matches_sections_and_skips_status_profiler() {
        assert!(matching_search_rows(PageId::Status, "skin").is_empty());
        assert!(matching_search_rows(PageId::Profiler, "gpu").is_empty());

        for (pid, query) in [
            (PageId::FlashlightSkin, "flashlight"),
            (PageId::FlashlightSkin, "skin"),
            (PageId::WaterMisc, "puddle"),
            (PageId::WaterMisc, "wetness"),
            (PageId::Shadows, "bend"),
            (PageId::Sky, "physical sun"),
            (PageId::Sky, "moon"),
            (PageId::DepthOfField, "bokeh"),
            (PageId::Indirect, "rtgi"),
        ] {
            let rows = matching_search_rows(pid, query);
            assert!(!rows.is_empty(), "SubHeader search {query:?} should match rows on {pid:?}");
        }
    }

    #[test]
    fn r1_live_resources_update_via_ui_interactions() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.active_page = PageId::Clouds;
        app.insert_resource(st)
            .insert_resource(Graphics::preset(crate::graphics::Preset::Enhanced))
            .insert_resource(MsaaSetting(Msaa::Sample4))
            .insert_resource(SkyState::default())
            .init_resource::<CloudHeightSetting>()
            .init_resource::<ReflectionReach>()
            .init_resource::<TerrainParallaxDepth>()
            .init_resource::<TerrainParallaxContrast>()
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.update();
        app.update();

        // 1. CloudHeight ChoiceStep
        let ch_btn = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::CloudHeight && cs.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(ch_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<CloudHeightSetting>().0, 1);
        assert!(app.world().resource::<ShaderOverlayState>().ini_dirty);

        // 2. WaterMisc: AuthoredReflections 3-way cycling + AuthoredSsrReach slider
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::WaterMisc;
        app.update();
        let refl_btn = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::AuthoredReflections && cs.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(refl_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<Graphics>().reflections(), Reflections::Scene);

        let reach_btn = app
            .world_mut()
            .query::<(Entity, &SliderStep)>()
            .iter(app.world())
            .find(|(_, ss)| ss.key == SliderKey::AuthoredSsrReach && ss.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(reach_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert!((app.world().resource::<ReflectionReach>().0 - 0.65).abs() < 1e-4);

        // 3. Terrain: TerrainParallaxDepth & TerrainParallaxContrast sliders
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::Terrain;
        app.update();
        let depth_btn = app
            .world_mut()
            .query::<(Entity, &SliderStep)>()
            .iter(app.world())
            .find(|(_, ss)| ss.key == SliderKey::TerrainParallaxDepth && ss.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(depth_btn).unwrap() = PointerState::Pressed;
        let contrast_btn = app
            .world_mut()
            .query::<(Entity, &SliderStep)>()
            .iter(app.world())
            .find(|(_, ss)| ss.key == SliderKey::TerrainParallaxContrast && ss.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(contrast_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert!((app.world().resource::<TerrainParallaxDepth>().0 - 1.1).abs() < 1e-4);
        assert!((app.world().resource::<TerrainParallaxContrast>().0 - 0.1).abs() < 1e-4);

        // 4. Shadows: NoInteriorSunShadows toggle
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::Shadows;
        app.update();
        let no_int_btn = app
            .world_mut()
            .query::<(Entity, &ToggleButton)>()
            .iter(app.world())
            .find(|(_, tb)| tb.0 == ToggleKey::NoInteriorSunShadows)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(no_int_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert!(app.world().resource::<SkyState>().no_interior_sun_shadows);

        // 5. Display: Bilinear ScreenAa cycling only visits Off, FXAA, SMAA
        app.world_mut().resource_mut::<Graphics>().upscaler =
            UpscalerChoice::new(Upscaler::Bilinear, UpscaleQuality::Quality);
        app.world_mut().resource_mut::<Graphics>().screen_aa = ScreenAa::Off;
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::Display;
        app.update();
        let aa_btn = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::ScreenAa && cs.dir == 1)
            .map(|(e, _)| e)
            .unwrap();
        *app.world_mut().get_mut::<PointerState>(aa_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<Graphics>().screen_aa, ScreenAa::Fxaa);
        *app.world_mut().get_mut::<PointerState>(aa_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<Graphics>().screen_aa, ScreenAa::Smaa);
        *app.world_mut().get_mut::<PointerState>(aa_btn).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<Graphics>().screen_aa, ScreenAa::Off);
        assert_eq!(app.world().resource::<MsaaSetting>().0, Msaa::Off);
    }

    fn count_active_debug_flags(cfg: &config::ShaderConfig) -> usize {
        usize::from(cfg.bend_sss.debug_view)
            + usize::from(cfg.ao.debug_view)
            + usize::from(cfg.ssgi.debug_view)
            + usize::from(cfg.heat_haze.mask_view)
            + usize::from(cfg.depth_of_field.debug_view > 0)
            + usize::from(cfg.ssr_pbr.debug_view)
            + usize::from(cfg.wetness.debug_view)
            + usize::from(cfg.surface_debug.channel > 0)
            + usize::from(cfg.skin_sss.debug_view)
            + usize::from(cfg.flashlight_deferred.debug_view)
            + usize::from(cfg.skylighting.debug_mode > 0)
    }

    #[test]
    fn debug_view_ui_cycle_dof_clear_reset_reload_mutual_exclusion() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.active_page = PageId::DebugViews;
        st.config.bend_sss.debug_view = true;
        st.env_bend_debug_override = true;
        app.insert_resource(st)
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.update();
        app.update();

        // Under NVF_PLAY_DEBUG_BEND_SHADOWS=1, Shadows and DebugViews stay clean and config_for_save omits debug_view.
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert!(!st.page_dirty(PageId::Shadows));
            assert!(!st.page_dirty(PageId::DebugViews));
            assert!(!st.config_for_save().bend_sss.debug_view);
            assert_eq!(count_active_debug_flags(&st.config), 1);
        }

        // Cycle DebugViewExclusive (1 -> 2 = AO Greyscale).
        let dbg_next = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::DebugViewExclusive && cs.dir == 1)
            .map(|(e, _)| e)
            .expect("DebugViewExclusive >");
        *app.world_mut().get_mut::<PointerState>(dbg_next).unwrap() = PointerState::Pressed;
        app.update();
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert_eq!(debug_view_index(&st.config), 2);
            assert_eq!(count_active_debug_flags(&st.config), 1);
            assert!(!st.env_bend_debug_override);
            assert!(!st.page_dirty(PageId::Shadows));
            assert!(st.page_dirty(PageId::DebugViews));
        }

        // Switch to DepthOfField and step PbrDofDebugView (0 -> 1, index 5) -> clears AO flag.
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::DepthOfField;
        app.update();
        let dof_next = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::PbrDofDebugView && cs.dir == 1)
            .map(|(e, _)| e)
            .expect("PbrDofDebugView >");
        *app.world_mut().get_mut::<PointerState>(dof_next).unwrap() = PointerState::Pressed;
        app.update();
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert_eq!(debug_view_index(&st.config), 5);
            assert_eq!(count_active_debug_flags(&st.config), 1);
            assert!(!st.config.ao.debug_view);
        }

        // Switch back to DebugViews and click ClearDebugView -> clears all debug flags.
        app.world_mut().resource_mut::<ShaderOverlayState>().active_page = PageId::DebugViews;
        app.update();
        let clear_btn = app
            .world_mut()
            .query::<(Entity, &TopButton)>()
            .iter(app.world())
            .find(|(_, tb)| tb.0 == TopAction::ClearDebugView)
            .map(|(e, _)| e)
            .expect("ClearDebugView");
        *app.world_mut().get_mut::<PointerState>(clear_btn).unwrap() = PointerState::Pressed;
        app.update();
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert_eq!(debug_view_index(&st.config), 0);
            assert_eq!(count_active_debug_flags(&st.config), 0);
        }

        // Step backward on DebugViewExclusive (0 -> 28 = Flashlight) then ResetPage(DebugViews) clears to 0.
        let dbg_prev = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::DebugViewExclusive && cs.dir == -1)
            .map(|(e, _)| e)
            .expect("DebugViewExclusive <");
        *app.world_mut().get_mut::<PointerState>(dbg_prev).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(debug_view_index(&app.world().resource::<ShaderOverlayState>().config), 30);
        assert_eq!(count_active_debug_flags(&app.world().resource::<ShaderOverlayState>().config), 1);

        app.world_mut().resource_mut::<ShaderOverlayState>().open_dropdown = Some(MenuDrop::File);
        app.update();
        let reset_page_btn = app
            .world_mut()
            .query::<(Entity, &TopButton)>()
            .iter(app.world())
            .find(|(_, tb)| tb.0 == TopAction::ResetPage)
            .map(|(e, _)| e)
            .expect("ResetPage");
        *app.world_mut().get_mut::<PointerState>(reset_page_btn).unwrap() = PointerState::Pressed;
        app.update();
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert_eq!(debug_view_index(&st.config), 0);
            assert_eq!(count_active_debug_flags(&st.config), 0);
        }
    }

    #[test]
    fn upscaler_bilinear_temporal_lock_and_tiny_viewport_clamping() {
        let mut app = App::new();
        let mut st = ShaderOverlayState::default();
        st.set_open(true);
        st.active_page = PageId::Display;
        st.win_x = 900.0;
        st.win_y = 700.0;
        st.win_w = 1200.0;
        st.win_h = 800.0;
        st.config.style.sidebar_width = 400.0;

        let mut g = Graphics::preset(crate::graphics::Preset::Enhanced);
        g.upscaler = UpscalerChoice::new(Upscaler::Bilinear, UpscaleQuality::Quality);
        g.screen_aa = ScreenAa::Taa;

        app.insert_resource(st)
            .insert_resource(g)
            .insert_resource(MsaaSetting(Msaa::Sample4))
            .init_resource::<Messages<MouseWheel>>()
            .add_systems(Update, update_overlay_ui);
        app.world_mut().spawn((
            Window {
                resolution: (320u32, 240u32).into(),
                ..default()
            },
            PrimaryWindow,
        ));
        app.update();
        app.update();

        // Tiny viewport 320x240 clamping keeps all window geometry finite, non-negative, and bounded.
        {
            let st = app.world().resource::<ShaderOverlayState>();
            assert!(st.win_w.is_finite() && st.win_w >= 500.0 && st.win_w <= 616.0);
            assert!(st.win_h.is_finite() && st.win_h >= 300.0 && st.win_h <= 376.0);
            assert!(st.win_x.is_finite() && st.win_x >= 0.0);
            assert!(st.win_y.is_finite() && st.win_y >= 0.0);
            assert!(
                st.config.style.sidebar_width.is_finite()
                    && st.config.style.sidebar_width >= SIDEBAR_WIDTH_RANGE.0
                    && st.config.style.sidebar_width <= (st.win_w - 240.0).max(SIDEBAR_WIDTH_RANGE.0)
            );
        }

        // Initial ScreenAa::Taa + Msaa::Sample4 under Bilinear displays clarification and cycles Fxaa -> Smaa -> Off.
        let disp = choice_display_value(
            ChoiceKey::ScreenAa,
            &app.world().resource::<ShaderOverlayState>().config,
            Some(app.world().resource::<Graphics>()),
            None,
            None,
            Some(app.world().resource::<MsaaSetting>()),
            None,
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(disp, "Off (MSAA/TAA off under Bilinear)");

        let aa_next = app
            .world_mut()
            .query::<(Entity, &ChoiceStep)>()
            .iter(app.world())
            .find(|(_, cs)| cs.key == ChoiceKey::ScreenAa && cs.dir == 1)
            .map(|(e, _)| e)
            .expect("ScreenAa >");
        *app.world_mut().get_mut::<PointerState>(aa_next).unwrap() = PointerState::Pressed;
        app.update();
        assert_eq!(app.world().resource::<Graphics>().screen_aa, ScreenAa::Fxaa);

        // Temporal upscalers (FSR, DLSS, SGSR2) lock ScreenAa against cycling.
        for temporal in [Upscaler::Fsr, Upscaler::Dlss, Upscaler::Sgsr2] {
            app.world_mut().resource_mut::<Graphics>().upscaler =
                UpscalerChoice::new(temporal, UpscaleQuality::Quality);
            let before_aa = app.world().resource::<Graphics>().screen_aa;
            let before_msaa = app.world().resource::<MsaaSetting>().0;
            let disp_t = choice_display_value(
                ChoiceKey::ScreenAa,
                &app.world().resource::<ShaderOverlayState>().config,
                Some(app.world().resource::<Graphics>()),
                None,
                None,
                Some(app.world().resource::<MsaaSetting>()),
                None,
                None,
                None,
                None,
                None,
                None,
            );
            assert_eq!(disp_t, "Off (upscaler active)");
            *app.world_mut().get_mut::<PointerState>(aa_next).unwrap() = PointerState::Pressed;
            app.update();
            assert_eq!(app.world().resource::<Graphics>().screen_aa, before_aa);
            assert_eq!(app.world().resource::<MsaaSetting>().0, before_msaa);
        }
    }

    #[test]
    fn live_vram_snapshot_and_gbuffer_status_formatting() {
        let (bytes, w, h, samples) = live_vram_snapshot();
        assert!((bytes as f64 / 1e6).is_finite());
        let _ = (w, h, samples);

        assert_eq!(
            format_gbuffer_status((0, 0, 0, 0), None, false),
            "Off (0.0 MB, no active consumer)"
        );
        assert_eq!(
            format_gbuffer_status(
                (0, 0, 0, 0),
                Some(SurfaceBufferLiveConsumers { ssgi: true, ..default() }),
                true,
            ),
            "Pending (Authored SSR, SSGI)"
        );
        assert_eq!(
            format_gbuffer_status(
                (62_208_000, 1920, 1080, 4),
                Some(SurfaceBufferLiveConsumers {
                    ssr_universal: true,
                    wetness: true,
                    ..default()
                }),
                false,
            ),
            "62.2 MB (1920x1080, 4x; Universal SSR, Wetness)"
        );
    }
}
