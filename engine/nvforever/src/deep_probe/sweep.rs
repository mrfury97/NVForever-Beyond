//! Automated Effect Impact Sweep for the standalone `F9` Performance Probe.
//!
//! Keeps the camera still, measures a baseline, then toggles each currently active live
//! rendering/shader feature OFF one-by-one in memory (without ever touching `ShaderSettings.toml`
//! or `NVForever.ini`), measures exact `Δp50`, `ΔAvg`, `ΔGPU`, `ΔMainCPU`, and `ΔRenderCPU`,
//! restores every setting cleanly, sorts by `Δp50`, and writes `DeepProbe_Sweep_<ts>.txt`.

use bevy::prelude::*;

use super::stats::{format_sweep_report, FrameHistogram, SweepRow, SweepSummary};
use super::writer;
use crate::graphics::Graphics;
use crate::light_shadows::LightShadows;
use crate::shader_overlay::ShaderOverlayState;

/// Default settle frames after each toggle before measuring (lets temporal buffers & GPU settle).
pub const DEFAULT_SETTLE_FRAMES: u32 = 18;
/// Minimum real seconds to settle after each toggle so Bevy's 0.5 s `DiagnosticsStore` GPU
/// window flushes all samples from the previous phase before measuring.
pub const DEFAULT_SETTLE_SECS: f64 = 0.55;
/// Default measured frames per baseline / effect phase.
pub const DEFAULT_MEASURE_FRAMES: u32 = 45;

/// Every live-toggleable graphics or shader feature supported by the automated sweep.
/// Restart-only settings (e.g. Subsurface scattering, Occlusion culling) are intentionally excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepTarget {
    // Atmosphere
    VolumetricClouds,
    CloudPhysicalArchetypes,
    CloudShadows,
    AerialPerspective,
    PhysicalAerialLut,
    DesertHaze,
    HeatHaze,
    VolumetricLight,
    AirLocalFog,
    LightShafts,
    // Shadows & Indirect Lighting
    ScreenSpaceShadows,
    TerrainShadows,
    FineShadows,
    PcssSunShadows,
    AlcsPointShadows,
    AmbientOcclusion,
    AoBentNormals,
    Ssgi,
    // Grass & Terrain
    GrassEnabled,
    GrassCastShadows,
    GrassScrubTranslucency,
    GrassLodCards,
    MeshTerrainBlend,
    TerrainHeightBlend,
    TerrainAntiTiling,
    TerrainParallax,
    TerrainPomSelfShadow,
    // Water & Post
    WaterMirror,
    WaterReflections,
    WaterEffects,
    DistantLights,
    Bloom,
    PhysicalHalation,
    Glow,
    NeonGlow,
    Sharpen,
    PbrDepthOfField,
}

impl SweepTarget {
    pub const ALL: &'static [Self] = &[
        Self::VolumetricClouds,
        Self::CloudPhysicalArchetypes,
        Self::CloudShadows,
        Self::AerialPerspective,
        Self::PhysicalAerialLut,
        Self::DesertHaze,
        Self::HeatHaze,
        Self::VolumetricLight,
        Self::AirLocalFog,
        Self::LightShafts,
        Self::ScreenSpaceShadows,
        Self::TerrainShadows,
        Self::FineShadows,
        Self::PcssSunShadows,
        Self::AlcsPointShadows,
        Self::AmbientOcclusion,
        Self::AoBentNormals,
        Self::Ssgi,
        Self::GrassEnabled,
        Self::GrassCastShadows,
        Self::GrassScrubTranslucency,
        Self::GrassLodCards,
        Self::MeshTerrainBlend,
        Self::TerrainHeightBlend,
        Self::TerrainAntiTiling,
        Self::TerrainParallax,
        Self::TerrainPomSelfShadow,
        Self::WaterMirror,
        Self::WaterReflections,
        Self::WaterEffects,
        Self::DistantLights,
        Self::Bloom,
        Self::PhysicalHalation,
        Self::Glow,
        Self::NeonGlow,
        Self::Sharpen,
        Self::PbrDepthOfField,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VolumetricClouds => "Volumetric Clouds",
            Self::CloudPhysicalArchetypes => "Cloud Archetypes (PBR)",
            Self::CloudShadows => "Cloud Shadows",
            Self::AerialPerspective => "Aerial Perspective",
            Self::PhysicalAerialLut => "Physical Aerial 3D LUT",
            Self::DesertHaze => "Desert Haze",
            Self::HeatHaze => "Heat Haze",
            Self::VolumetricLight => "Volumetric Light",
            Self::AirLocalFog => "Local Light Air Fog",
            Self::LightShafts => "Light Shafts",
            Self::ScreenSpaceShadows => "Bend Screen-Space Shadows",
            Self::TerrainShadows => "Terrain Shadows",
            Self::FineShadows => "Fine Shadows (Longer)",
            Self::PcssSunShadows => "PCSS Sun Softness",
            Self::AlcsPointShadows => "ALCS Point/Spot Shadows",
            Self::AmbientOcclusion => "Ambient Occlusion (GTAO)",
            Self::AoBentNormals => "AO Bent Normals",
            Self::Ssgi => "Screen-Space GI (SSGI)",
            Self::GrassEnabled => "GPU Grass Rendering",
            Self::GrassCastShadows => "Grass Cascade-0 Shadows",
            Self::GrassScrubTranslucency => "Grass Scrub Translucency",
            Self::GrassLodCards => "Grass Distance LOD Cards",
            Self::MeshTerrainBlend => "Mesh-Terrain Blend",
            Self::TerrainHeightBlend => "Terrain Height Blend",
            Self::TerrainAntiTiling => "Terrain Anti-Tiling",
            Self::TerrainParallax => "Terrain Parallax (POM)",
            Self::TerrainPomSelfShadow => "Terrain POM Self-Shadow",
            Self::WaterMirror => "Water Planar Mirror",
            Self::WaterReflections => "Water SSR Reflections",
            Self::WaterEffects => "Water Effects / Ripples",
            Self::DistantLights => "Distant Lights",
            Self::Bloom => "Bloom",
            Self::PhysicalHalation => "Physical Solar Halation",
            Self::Glow => "HDR Glow",
            Self::NeonGlow => "Neon Bright Pass",
            Self::Sharpen => "Post Sharpening",
            Self::PbrDepthOfField => "Modern PBR Depth of Field",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            Self::VolumetricClouds
            | Self::CloudPhysicalArchetypes
            | Self::CloudShadows
            | Self::AerialPerspective
            | Self::PhysicalAerialLut
            | Self::DesertHaze
            | Self::HeatHaze
            | Self::VolumetricLight
            | Self::AirLocalFog
            | Self::LightShafts => "Atmosphere",
            Self::ScreenSpaceShadows
            | Self::TerrainShadows
            | Self::FineShadows
            | Self::PcssSunShadows
            | Self::AlcsPointShadows
            | Self::AmbientOcclusion
            | Self::AoBentNormals
            | Self::Ssgi => "Lighting",
            Self::GrassEnabled
            | Self::GrassCastShadows
            | Self::GrassScrubTranslucency
            | Self::GrassLodCards
            | Self::MeshTerrainBlend
            | Self::TerrainHeightBlend
            | Self::TerrainAntiTiling
            | Self::TerrainParallax
            | Self::TerrainPomSelfShadow => "World",
            Self::WaterMirror
            | Self::WaterReflections
            | Self::WaterEffects
            | Self::DistantLights
            | Self::Bloom
            | Self::PhysicalHalation
            | Self::Glow
            | Self::NeonGlow
            | Self::Sharpen
            | Self::PbrDepthOfField => "Water/Post",
        }
    }
}

/// Exact saved value for restoring a single toggled target without touching disk configs.
#[derive(Clone, Copy, Debug)]
enum SavedValue {
    Bool(bool),
    Usize(usize),
}

#[derive(Clone, Debug, Default)]
struct PhaseAccum {
    hist: FrameHistogram,
    gpu_sum: f64,
    gpu_n: u32,
    main_sum: f64,
    main_n: u32,
    render_sum: f64,
    render_n: u32,
}

impl PhaseAccum {
    fn clear(&mut self) {
        self.hist.clear();
        self.gpu_sum = 0.0;
        self.gpu_n = 0;
        self.main_sum = 0.0;
        self.main_n = 0;
        self.render_sum = 0.0;
        self.render_n = 0;
    }

    fn push(&mut self, frame_ms: f64, gpu_ms: Option<f32>, main_ms: Option<f32>, render_ms: Option<f32>) {
        self.hist.push(frame_ms);
        if let Some(g) = gpu_ms.filter(|v| v.is_finite() && *v > 0.0) {
            self.gpu_sum += g as f64;
            self.gpu_n += 1;
        }
        if let Some(m) = main_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            self.main_sum += m as f64;
            self.main_n += 1;
        }
        if let Some(r) = render_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            self.render_sum += r as f64;
            self.render_n += 1;
        }
    }

    fn finish(&self) -> PhaseResult {
        PhaseResult {
            avg_ms: self.hist.avg_ms(),
            p50_ms: self.hist.percentile(0.50),
            gpu_ms: if self.gpu_n > 0 { self.gpu_sum / self.gpu_n as f64 } else { 0.0 },
            main_ms: if self.main_n > 0 { self.main_sum / self.main_n as f64 } else { 0.0 },
            render_ms: if self.render_n > 0 { self.render_sum / self.render_n as f64 } else { 0.0 },
            frames: self.hist.count().min(u32::MAX as u64) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct PhaseResult {
    avg_ms: f64,
    p50_ms: f64,
    gpu_ms: f64,
    main_ms: f64,
    render_ms: f64,
    frames: u32,
}

/// Live state machine driving an automated Effect Impact Sweep.
#[derive(Default)]
pub struct SweepRunner {
    pub active: bool,
    pub reopen_menu: bool,
    items: Vec<SweepTarget>,
    skipped_restart_only: Vec<String>,
    /// `0` = baseline, `1..=items.len()` = item `phase - 1` toggled OFF.
    phase: usize,
    settle_left: u32,
    settle_elapsed_ms: f64,
    min_settle_ms: f64,
    measure_left: u32,
    settle_frames: u32,
    measure_frames: u32,
    active_restore: Option<(SweepTarget, SavedValue)>,
    accum: PhaseAccum,
    baseline: PhaseResult,
    results: Vec<PhaseResult>,
}

/// Borrowed world handles needed to inspect, disable, and restore sweep targets.
pub struct SweepWorld<'a> {
    pub graphics: Option<&'a mut Graphics>,
    pub overlay: Option<&'a mut ShaderOverlayState>,
    pub light_shadows: Option<&'a mut LightShadows>,
    pub grass_config: Option<&'a mut crate::grass::GrassConfig>,
}

impl SweepRunner {
    pub fn progress_text(&self) -> String {
        if !self.active {
            return String::new();
        }
        let total = self.items.len();
        if self.phase == 0 {
            format!("Sweep: Baseline (0/{total})")
        } else {
            let idx = self.phase - 1;
            let name = self.items.get(idx).map_or("?", |t| t.label());
            format!("Sweep: {name} ({}/{total})", self.phase)
        }
    }

    /// Starts a new sweep across all currently enabled live features.
    pub fn start(&mut self, world: &mut SweepWorld<'_>, reopen_menu: bool) -> Result<usize, String> {
        self.active = false;
        self.reopen_menu = reopen_menu;
        self.items.clear();
        self.skipped_restart_only.clear();
        self.results.clear();
        self.active_restore = None;
        self.accum.clear();

        if let Some(ref g) = world.graphics {
            if g.subsurface_scattering {
                self.skipped_restart_only.push("Subsurface scattering".into());
            }
            if g.authored_materials {
                self.skipped_restart_only.push("Authored materials".into());
            }
            if g.authored_reflections {
                self.skipped_restart_only.push("Authored reflections".into());
            }
        }
        if crate::gpu_occlusion::wanted(true) {
            self.skipped_restart_only.push("Occlusion culling".into());
        }

        for &target in SweepTarget::ALL {
            if is_target_active(target, world) {
                self.items.push(target);
            }
        }
        if self.items.is_empty() {
            return Err("Sweep skipped: no active live-toggleable effects found.".into());
        }

        let env_frames = std::env::var("NVF_DEEP_PROBE_SWEEP_FRAMES")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|n| (5..=240).contains(n));
        self.measure_frames = env_frames.unwrap_or(DEFAULT_MEASURE_FRAMES);
        self.settle_frames = if env_frames.is_some() { 6 } else { DEFAULT_SETTLE_FRAMES };
        self.min_settle_ms = if env_frames.is_some() { 0.0 } else { DEFAULT_SETTLE_SECS * 1000.0 };

        self.active = true;
        self.phase = 0;
        self.settle_left = self.settle_frames;
        self.settle_elapsed_ms = 0.0;
        self.measure_left = self.measure_frames;
        Ok(self.items.len())
    }

    /// Cancels an active sweep and immediately restores any disabled effect.
    pub fn cancel(&mut self, world: &mut SweepWorld<'_>) {
        self.restore_current(world);
        self.active = false;
        self.items.clear();
        self.results.clear();
    }

    /// Advances the sweep by one frame. Returns `Some(SweepSummary)` when finished.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        world: &mut SweepWorld<'_>,
        frame_ms: f64,
        gpu_ms: Option<f32>,
        main_ms: Option<f32>,
        render_ms: Option<f32>,
        location: &str,
        runtime_desc: &str,
    ) -> Option<SweepSummary> {
        if !self.active {
            return None;
        }
        if self.settle_left > 0 || self.settle_elapsed_ms < self.min_settle_ms {
            self.settle_left = self.settle_left.saturating_sub(1);
            self.settle_elapsed_ms += frame_ms.max(0.0);
            return None;
        }
        self.accum.push(frame_ms, gpu_ms, main_ms, render_ms);
        if self.measure_left > 1 {
            self.measure_left -= 1;
            return None;
        }

        // Phase finished.
        let res = self.accum.finish();
        self.accum.clear();
        if self.phase == 0 {
            self.baseline = res;
        } else {
            self.results.push(res);
            self.restore_current(world);
        }

        self.phase += 1;
        if self.phase > self.items.len() {
            return Some(self.finalize(location, runtime_desc));
        }

        // Disable next target in memory.
        let next = self.items[self.phase - 1];
        if let Some(saved) = disable_target(next, world) {
            self.active_restore = Some((next, saved));
        }
        self.settle_left = self.settle_frames;
        self.settle_elapsed_ms = 0.0;
        self.measure_left = self.measure_frames;
        None
    }

    fn restore_current(&mut self, world: &mut SweepWorld<'_>) {
        if let Some((target, saved)) = self.active_restore.take() {
            restore_target(target, saved, world);
        }
    }

    fn finalize(&mut self, location: &str, runtime_desc: &str) -> SweepSummary {
        self.active = false;
        let base = self.baseline;
        let mut rows = Vec::with_capacity(self.results.len());
        for (item, r) in self.items.iter().zip(self.results.iter()) {
            rows.push(SweepRow {
                name: item.label().to_string(),
                category: item.category().to_string(),
                off_avg_ms: r.avg_ms,
                off_p50_ms: r.p50_ms,
                off_gpu_ms: r.gpu_ms,
                off_main_ms: r.main_ms,
                off_render_ms: r.render_ms,
                delta_p50_ms: base.p50_ms - r.p50_ms,
                delta_avg_ms: base.avg_ms - r.avg_ms,
                delta_gpu_ms: if base.gpu_ms > 0.0 && r.gpu_ms > 0.0 {
                    base.gpu_ms - r.gpu_ms
                } else {
                    0.0
                },
                delta_main_ms: base.main_ms - r.main_ms,
                delta_render_ms: base.render_ms - r.render_ms,
                frames: r.frames,
            });
        }
        rows.sort_by(|a, b| b.delta_p50_ms.total_cmp(&a.delta_p50_ms));

        let path = writer::logs_dir().join(format!("DeepProbe_Sweep_{}.txt", writer::timestamp_slug()));
        let mut sum = SweepSummary {
            valid: true,
            location: location.to_string(),
            runtime_desc: runtime_desc.to_string(),
            base_avg_ms: base.avg_ms,
            base_p50_ms: base.p50_ms,
            base_gpu_ms: base.gpu_ms,
            base_main_ms: base.main_ms,
            base_render_ms: base.render_ms,
            base_frames: base.frames,
            skipped_restart_only: self.skipped_restart_only.clone(),
            rows,
            report_path: path.display().to_string(),
            report_text: String::new(),
        };
        sum.report_text = format_sweep_report(&sum);
        writer::write_atomic_async(path, sum.report_text.clone());
        sum
    }
}

fn is_target_active(target: SweepTarget, w: &SweepWorld<'_>) -> bool {
    let pbr = w.graphics.as_deref().is_some_and(|g| g.physical_pbr);
    match target {
        SweepTarget::VolumetricClouds => w.graphics.as_deref().is_some_and(|g| g.volumetric_clouds),
        SweepTarget::CloudPhysicalArchetypes => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.volumetric_clouds)
                && w.overlay.as_deref().is_some_and(|o| o.config.clouds.physical_archetypes)
        }
        SweepTarget::CloudShadows => w.graphics.as_deref().is_some_and(|g| g.cloud_shadows),
        SweepTarget::AerialPerspective => w.graphics.as_deref().is_some_and(|g| g.aerial_perspective),
        SweepTarget::PhysicalAerialLut => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.aerial_perspective)
                && w.overlay.as_deref().is_some_and(|o| o.config.aerial.physical_lut)
        }
        SweepTarget::DesertHaze => w.graphics.as_deref().is_some_and(|g| g.desert_haze),
        SweepTarget::HeatHaze => w.graphics.as_deref().is_some_and(|g| g.heat_haze),
        SweepTarget::VolumetricLight => w.graphics.as_deref().is_some_and(|g| g.volumetric_light),
        SweepTarget::AirLocalFog => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.volumetric_light)
                && w.overlay.as_deref().is_some_and(|o| o.config.air_local.enabled)
        }
        SweepTarget::LightShafts => w.graphics.as_deref().is_some_and(|g| g.light_shafts),
        SweepTarget::ScreenSpaceShadows => w.graphics.as_deref().is_some_and(|g| g.screen_space_shadows),
        SweepTarget::TerrainShadows => w.graphics.as_deref().is_some_and(|g| g.terrain_shadows),
        SweepTarget::FineShadows => w.graphics.as_deref().is_some_and(|g| g.fine_shadows),
        SweepTarget::PcssSunShadows => pbr && w.overlay.as_deref().is_some_and(|o| o.config.light_shadows.pcss_sun_shadows),
        SweepTarget::AlcsPointShadows => w.light_shadows.as_deref().is_some_and(|ls| ls.choice != 0),
        SweepTarget::AmbientOcclusion => w.graphics.as_deref().is_some_and(|g| g.ambient_occlusion),
        SweepTarget::AoBentNormals => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.ambient_occlusion)
                && w.overlay.as_deref().is_some_and(|o| o.config.ao.bent_normals)
        }
        SweepTarget::Ssgi => w.graphics.as_deref().is_some_and(|g| g.ssgi),
        SweepTarget::GrassEnabled => w.grass_config.as_deref().is_some_and(|ge| ge.enabled),
        SweepTarget::GrassCastShadows => {
            w.grass_config.as_deref().is_some_and(|ge| ge.enabled)
                && w.overlay.as_deref().is_some_and(|o| o.config.grass.cast_shadows)
        }
        SweepTarget::GrassScrubTranslucency => {
            pbr && w.grass_config.as_deref().is_some_and(|ge| ge.enabled)
                && w.overlay.as_deref().is_some_and(|o| o.config.grass.scrub_translucency)
        }
        SweepTarget::GrassLodCards => {
            w.grass_config.as_deref().is_some_and(|ge| ge.enabled)
                && w.overlay.as_deref().is_some_and(|o| o.config.grass.lod_enabled)
        }
        SweepTarget::MeshTerrainBlend => w.graphics.as_deref().is_some_and(|g| g.mesh_terrain_blend),
        SweepTarget::TerrainHeightBlend => w.graphics.as_deref().is_some_and(|g| g.terrain_height_blend),
        SweepTarget::TerrainAntiTiling => w.graphics.as_deref().is_some_and(|g| g.terrain_anti_tiling),
        SweepTarget::TerrainParallax => w.graphics.as_deref().is_some_and(|g| g.terrain_parallax),
        SweepTarget::TerrainPomSelfShadow => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.terrain_parallax)
                && w.overlay.as_deref().is_some_and(|o| o.config.terrain.pom_self_shadow)
        }
        SweepTarget::WaterMirror => w.graphics.as_deref().is_some_and(|g| g.water_mirror),
        SweepTarget::WaterReflections => w.graphics.as_deref().is_some_and(|g| g.water_reflections),
        SweepTarget::WaterEffects => w.graphics.as_deref().is_some_and(|g| g.water_effects),
        SweepTarget::DistantLights => w.graphics.as_deref().is_some_and(|g| g.distant_lights),
        SweepTarget::Bloom => w.graphics.as_deref().is_some_and(|g| g.bloom),
        SweepTarget::PhysicalHalation => {
            pbr && w.graphics.as_deref().is_some_and(|g| g.bloom)
                && w.overlay.as_deref().is_some_and(|o| o.config.post_extra.physical_halation)
        }
        SweepTarget::Glow => w.graphics.as_deref().is_some_and(|g| g.glow),
        SweepTarget::NeonGlow => w.graphics.as_deref().is_some_and(|g| g.neon_glow),
        SweepTarget::Sharpen => w.graphics.as_deref().is_some_and(|g| g.sharpen),
        SweepTarget::PbrDepthOfField => w.overlay.as_deref().is_some_and(|o| o.config.depth_of_field.enabled),
    }
}

fn disable_target(target: SweepTarget, w: &mut SweepWorld<'_>) -> Option<SavedValue> {
    macro_rules! off_gfx {
        ($field:ident) => {{
            let g = w.graphics.as_deref_mut()?;
            let prev = g.$field;
            g.$field = false;
            Some(SavedValue::Bool(prev))
        }};
    }
    macro_rules! off_ov {
        ($($path:ident).+) => {{
            let o = w.overlay.as_deref_mut()?;
            let prev = o.config.$($path).+;
            o.config.$($path).+ = false;
            Some(SavedValue::Bool(prev))
        }};
    }
    match target {
        SweepTarget::VolumetricClouds => off_gfx!(volumetric_clouds),
        SweepTarget::CloudPhysicalArchetypes => off_ov!(clouds.physical_archetypes),
        SweepTarget::CloudShadows => off_gfx!(cloud_shadows),
        SweepTarget::AerialPerspective => off_gfx!(aerial_perspective),
        SweepTarget::PhysicalAerialLut => off_ov!(aerial.physical_lut),
        SweepTarget::DesertHaze => off_gfx!(desert_haze),
        SweepTarget::HeatHaze => off_gfx!(heat_haze),
        SweepTarget::VolumetricLight => off_gfx!(volumetric_light),
        SweepTarget::AirLocalFog => off_ov!(air_local.enabled),
        SweepTarget::LightShafts => off_gfx!(light_shafts),
        SweepTarget::ScreenSpaceShadows => off_gfx!(screen_space_shadows),
        SweepTarget::TerrainShadows => off_gfx!(terrain_shadows),
        SweepTarget::FineShadows => off_gfx!(fine_shadows),
        SweepTarget::PcssSunShadows => off_ov!(light_shadows.pcss_sun_shadows),
        SweepTarget::AlcsPointShadows => {
            let ls = w.light_shadows.as_deref_mut()?;
            let prev = ls.choice;
            ls.choice = 0;
            Some(SavedValue::Usize(prev))
        }
        SweepTarget::AmbientOcclusion => off_gfx!(ambient_occlusion),
        SweepTarget::AoBentNormals => off_ov!(ao.bent_normals),
        SweepTarget::Ssgi => off_gfx!(ssgi),
        SweepTarget::GrassEnabled => {
            let ge = w.grass_config.as_deref_mut()?;
            let prev = ge.enabled;
            ge.enabled = false;
            Some(SavedValue::Bool(prev))
        }
        SweepTarget::GrassCastShadows => off_ov!(grass.cast_shadows),
        SweepTarget::GrassScrubTranslucency => off_ov!(grass.scrub_translucency),
        SweepTarget::GrassLodCards => off_ov!(grass.lod_enabled),
        SweepTarget::MeshTerrainBlend => off_gfx!(mesh_terrain_blend),
        SweepTarget::TerrainHeightBlend => off_gfx!(terrain_height_blend),
        SweepTarget::TerrainAntiTiling => off_gfx!(terrain_anti_tiling),
        SweepTarget::TerrainParallax => off_gfx!(terrain_parallax),
        SweepTarget::TerrainPomSelfShadow => off_ov!(terrain.pom_self_shadow),
        SweepTarget::WaterMirror => off_gfx!(water_mirror),
        SweepTarget::WaterReflections => off_gfx!(water_reflections),
        SweepTarget::WaterEffects => off_gfx!(water_effects),
        SweepTarget::DistantLights => off_gfx!(distant_lights),
        SweepTarget::Bloom => off_gfx!(bloom),
        SweepTarget::PhysicalHalation => off_ov!(post_extra.physical_halation),
        SweepTarget::Glow => off_gfx!(glow),
        SweepTarget::NeonGlow => off_gfx!(neon_glow),
        SweepTarget::Sharpen => off_gfx!(sharpen),
        SweepTarget::PbrDepthOfField => off_ov!(depth_of_field.enabled),
    }
}

fn restore_target(target: SweepTarget, saved: SavedValue, w: &mut SweepWorld<'_>) {
    macro_rules! set_gfx {
        ($field:ident) => {
            if let (Some(g), SavedValue::Bool(v)) = (w.graphics.as_deref_mut(), saved) {
                g.$field = v;
            }
        };
    }
    macro_rules! set_ov {
        ($($path:ident).+) => {
            if let (Some(o), SavedValue::Bool(v)) = (w.overlay.as_deref_mut(), saved) {
                o.config.$($path).+ = v;
            }
        };
    }
    match target {
        SweepTarget::VolumetricClouds => set_gfx!(volumetric_clouds),
        SweepTarget::CloudPhysicalArchetypes => set_ov!(clouds.physical_archetypes),
        SweepTarget::CloudShadows => set_gfx!(cloud_shadows),
        SweepTarget::AerialPerspective => set_gfx!(aerial_perspective),
        SweepTarget::PhysicalAerialLut => set_ov!(aerial.physical_lut),
        SweepTarget::DesertHaze => set_gfx!(desert_haze),
        SweepTarget::HeatHaze => set_gfx!(heat_haze),
        SweepTarget::VolumetricLight => set_gfx!(volumetric_light),
        SweepTarget::AirLocalFog => set_ov!(air_local.enabled),
        SweepTarget::LightShafts => set_gfx!(light_shafts),
        SweepTarget::ScreenSpaceShadows => set_gfx!(screen_space_shadows),
        SweepTarget::TerrainShadows => set_gfx!(terrain_shadows),
        SweepTarget::FineShadows => set_gfx!(fine_shadows),
        SweepTarget::PcssSunShadows => set_ov!(light_shadows.pcss_sun_shadows),
        SweepTarget::AlcsPointShadows => {
            if let (Some(ls), SavedValue::Usize(v)) = (w.light_shadows.as_deref_mut(), saved) {
                ls.choice = v;
            }
        }
        SweepTarget::AmbientOcclusion => set_gfx!(ambient_occlusion),
        SweepTarget::AoBentNormals => set_ov!(ao.bent_normals),
        SweepTarget::Ssgi => set_gfx!(ssgi),
        SweepTarget::GrassEnabled => {
            if let (Some(ge), SavedValue::Bool(v)) = (w.grass_config.as_deref_mut(), saved) {
                ge.enabled = v;
            }
        }
        SweepTarget::GrassCastShadows => set_ov!(grass.cast_shadows),
        SweepTarget::GrassScrubTranslucency => set_ov!(grass.scrub_translucency),
        SweepTarget::GrassLodCards => set_ov!(grass.lod_enabled),
        SweepTarget::MeshTerrainBlend => set_gfx!(mesh_terrain_blend),
        SweepTarget::TerrainHeightBlend => set_gfx!(terrain_height_blend),
        SweepTarget::TerrainAntiTiling => set_gfx!(terrain_anti_tiling),
        SweepTarget::TerrainParallax => set_gfx!(terrain_parallax),
        SweepTarget::TerrainPomSelfShadow => set_ov!(terrain.pom_self_shadow),
        SweepTarget::WaterMirror => set_gfx!(water_mirror),
        SweepTarget::WaterReflections => set_gfx!(water_reflections),
        SweepTarget::WaterEffects => set_gfx!(water_effects),
        SweepTarget::DistantLights => set_gfx!(distant_lights),
        SweepTarget::Bloom => set_gfx!(bloom),
        SweepTarget::PhysicalHalation => set_ov!(post_extra.physical_halation),
        SweepTarget::Glow => set_gfx!(glow),
        SweepTarget::NeonGlow => set_gfx!(neon_glow),
        SweepTarget::Sharpen => set_gfx!(sharpen),
        SweepTarget::PbrDepthOfField => set_ov!(depth_of_field.enabled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_disables_measures_and_restores_every_setting() {
        let mut g = Graphics::preset(crate::graphics::Preset::Enhanced);
        g.volumetric_clouds = true;
        g.bloom = true;
        g.ssgi = false;
        let mut ls = LightShadows { choice: 2 };
        let mut runner = SweepRunner::default();
        {
            let mut w = SweepWorld {
                graphics: Some(&mut g),
                overlay: None,
                light_shadows: Some(&mut ls),
                grass_config: None,
            };
            let n = runner.start(&mut w, false).expect("at least 2 active targets");
            assert!(n >= 3);
            runner.settle_frames = 1;
            runner.min_settle_ms = 0.0;
            runner.measure_frames = 2;
            runner.settle_left = 1;
            runner.settle_elapsed_ms = 0.0;
            runner.measure_left = 2;
        }
        let mut done = None;
        for step in 0..200 {
            let mut w = SweepWorld {
                graphics: Some(&mut g),
                overlay: None,
                light_shadows: Some(&mut ls),
                grass_config: None,
            };
            let ms = if step < 4 { 12.0 } else { 10.0 };
            if let Some(s) = runner.tick(&mut w, ms, Some(6.0), Some(5.0), Some(3.0), "TestCell", "Vulkan") {
                done = Some(s);
                break;
            }
        }
        let summary = done.expect("sweep completes");
        assert!(summary.valid);
        assert!(!summary.rows.is_empty());
        // Original values must be 100% restored.
        assert!(g.volumetric_clouds);
        assert!(g.bloom);
        assert!(!g.ssgi);
        assert_eq!(ls.choice, 2);
    }

    #[test]
    fn sweep_waits_for_settle_duration_before_measuring() {
        let mut g = Graphics::preset(crate::graphics::Preset::Enhanced);
        g.bloom = true;
        let mut runner = SweepRunner::default();
        {
            let mut w = SweepWorld {
                graphics: Some(&mut g),
                overlay: None,
                light_shadows: None,
                grass_config: None,
            };
            runner.start(&mut w, false).unwrap();
            runner.settle_frames = 2;
            runner.settle_left = 2;
            runner.min_settle_ms = 550.0;
            runner.measure_frames = 2;
            runner.measure_left = 2;
        }
        // 50 frames at 10 ms = 500 ms < 550 ms: must still be settling (zero measured frames).
        for _ in 0..50 {
            let mut w = SweepWorld {
                graphics: Some(&mut g),
                overlay: None,
                light_shadows: None,
                grass_config: None,
            };
            assert!(runner.tick(&mut w, 10.0, Some(3.0), Some(4.0), Some(2.0), "C", "V").is_none());
        }
        assert_eq!(runner.accum.hist.count(), 0, "still settling until min_settle_ms elapsed");
    }
}
