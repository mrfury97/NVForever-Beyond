//! Screen-space ambient occlusion of the enhanced graphics (`graphics.rs`,
//! docs/design/graphics-enhanced.md §3.1): creases, corners and the ground under things
//! are darkened by how much of the space around them the depth prepass shows filled.
//!
//! Since #2897 the estimate is ground-truth ambient occlusion (Jimenez, Wu, Pesce, Jarabo,
//! "Practical Real-Time Strategies for Accurate Indirect Occlusion", SIGGRAPH 2016 course;
//! ssao.wesl `gtao_visibility`): per pixel a few slices through the view vector, the depth
//! marched on both sides of each for the highest horizon (since #5170 the outer steps read a
//! 3-mip half/quarter/eighth-resolution depth pyramid, the inner ones the full-resolution
//! depth), the cosine-weighted visible arc integrated, then a denoise that keeps to the
//! pixel's own plane. The older estimate described below (a spiral of samples) stayed as the
//! fallback until the new one was measured; #5170 removed it.
//!
//! Bevy's own SSAO needs a normal prepass and a view without multisampling; the game's
//! views are multisampled (alpha-tested plants are smoothed with it) and the NIF, grass,
//! tree and water prepasses write depth only. So this pass works from the depth alone:
//! normals from the neighbouring depths, a 12-sample spiral turned by a 4 x 4 pattern (the
//! old estimate; the slices take the same pattern now), worked out at half resolution (one
//! pixel of each 2 x 2 block, a quarter of the work: about 1.0-1.25 ms a frame at 1920x1080
//! at full resolution, #1370), the result blurred over those 4 x 4 texels at about the same
//! distance and multiplied into the picture after tonemapping, before the image-space grade
//! and its blur (imagespace.rs). It darkens all light, not only the ambient light as the
//! lighting itself could [engineering choice: the strength is kept low for that]. While a
//! temporal upscaler (FSR, DLSS) upscales it runs at the render size on the HDR picture
//! before the upscaler instead ([`ao_before_fsr`]; the names say FSR, the first to use it).
//! That is the picture placement, since #2897 stage two the fallback
//! (`NVF_PLAY_DEBUG_AO=post`, and what runs while the lighting hook is not in place).
//!
//! On the main camera only, while it carries [`AmbientOcclusion`], at the Ambient occlusion
//! row's level ([`AoLevel`]: Performance marches one slice direction a pixel instead of
//! Quality's two). Under multisampling the passes read the depth resolved once to one sample
//! ([`resolve_depth`]), not the multisampled prepass.
//!
//! In the lighting (#2897 stage two, ssao_lighting.rs, docs/design/graphics-enhanced.md
//! §3.1.2; the default placement, [`AoDebug`]): the factor is not multiplied into the picture
//! but scales the ambient light and the lamps that cast no shadow, inside the lighting, with
//! its own strength and plant remedies ([`LIGHTING_STRENGTH`], [`LIGHTING_VARIANT`]). The
//! extraction ([`extract_lighting`]) gives the main camera's view bevy_pbr's
//! `NvfAmbientOcclusionBindings` (the view's depth-writing pipelines then read it under the
//! shader def `NVF_AMBIENT_OCCLUSION`); [`ao_lighting_pass`], between the depth prepass and
//! the main pass, works the occlusion out and writes the denoised factor per half-resolution
//! texel with its distance (ssao.wesl `denoise`) into a texture of its own, which [`prepare`]
//! binds; the post passes then do nothing for that view. Under a temporal upscaler the
//! passes run at its render size (upscaler/prep.rs), as before it. Whenever the pass cannot
//! run, the texture is cleared to "open" (factor 1); without the lighting hook (lights.rs,
//! ssao_lighting.rs `HookState`) the occlusion stays on the picture.

use crate::fly::FlyCam;
use crate::ssao_lighting::{hook_state, AmbientOcclusionLightingUniform, HookState};
use bevy::pbr::NvfAmbientOcclusionBindings;
use bevy::render::render_resource::UniformBuffer;
use bevy::render::renderer::RenderQueue;
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::FallbackImageZero;
use bevy::render::{Extract, ExtractSchedule};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindingResource, BlendComponent, BlendFactor, BlendOperation,
    BlendState, CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction, DepthStencilState, Extent3d, FilterMode, FragmentState, LoadOp,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, StoreOp, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::camera::ExtractedCamera;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

/// Radius of the occlusion around a point, in game units (about 0.9 m) [engineering
/// choice: the size of a doorstep or a crate's foot; larger darkened whole walls].
const RADIUS: f32 = 64.0;
/// How much of the ground-truth estimate's darkening reaches the picture: factor
/// = 1 - strength x (1 - visibility). Open flat ground has visibility 1 (ssao.wesl
/// `gtao_visibility` divides by the slices' open integral), so it stays as bright as with the
/// switch off; a floor point at the foot of a wall has 0.5 (the wall hides half the
/// cosine-weighted hemisphere), which this darkens to 0.77 (0.8 until 2026-11-25), about what the old estimate gave
/// in such a crease [engineering choice, from that estimate, not yet from pictures: the
/// factor still multiplies all light, so it is kept low as the old one was]. The picture
/// placement's (`NVF_PLAY_DEBUG_AO=post`, and the fallback while the lighting hook is not in
/// place): stage one's 0.4, raised with the lighting placement's ([`LIGHTING_STRENGTH`]).
const GTAO_STRENGTH: f32 = 0.46;
/// The ground-truth estimate's strength in the lighting placement (the default): there the
/// factor reaches only the ambient light and the lamps that cast no shadow, never the sun,
/// the moon or highlights, so the reason for keeping the picture placement's low is gone
/// [engineering choice, the player's: at exponent 1 and lamps 1, indoors 0.4 and 0.8 looked
/// about the same and neither too dark, and outdoors 0.8 with `thin+soft` "feels about right"
/// (observed 2026-11-18, the player's play test)]. 0.92 since 2026-11-25, 0.8 until then
/// [design, set by eye: the factor darkens the ambient light, and once the display sum
/// showed its dark values as they are (lights/display_shader.rs `nvf_display_to_linear`)
/// the creases at 0.8 read as too light; both placements' strengths went up by 15%].
const LIGHTING_STRENGTH: f32 = 0.92;
/// The remedies for the shimmer on plants in the lighting placement: `thin` and `soft`
/// ([`AoVariant`]). Measured on the occlusion alone at the Goodsprings street, two bush crops
/// (median change per pixel between frames 0.12 s apart, levels of 255): the plain estimate
/// 1.96 / 2.87, `thin+soft` 0.87 / 1.11, against the old estimate's 0.67 / 0.92 [observed
/// 2026-11-18, the main session's pictures; docs/design/graphics-enhanced.md §3.1.2]; with it
/// at strength 0.8 the player saw no shimmer and no halos [observed 2026-11-18, the player's
/// play test]. `thin+wide+soft` measured a little steadier (0.74 / 0.86) but was not the one
/// played [engineering choice: the player's]. With #5168's denoise and upsample, `thin` alone
/// shimmers more in the lighting's factor (1.07 / 2.60 against `thin+soft`'s 0.93 / 2.05)
/// [observed 2026-12-01, graphics-enhanced.md §3.1.2], so `soft` stays. The picture placement
/// keeps none.
const LIGHTING_VARIANT: AoVariant = AoVariant { slices: None, steps: None, soft: true, thin: true };
/// Slice directions per pixel and depth samples on each side of a slice: the shader's
/// `SLICES` and `STEPS` (ssao.wesl; a test keeps them the same), for the log line. Two by
/// four at half resolution, about the old pass's twelve samples in cost [engineering choice:
/// to be traded once measured].
const GTAO_SLICES: u32 = 2;
const GTAO_STEPS: u32 = 4;
/// Slice directions per pixel at Performance ([`AoLevel`]): one, its sixteen turns over the
/// half circle across the denoise's 4 x 4 texels instead of Quality's thirty-two. Halves the
/// horizon march, the pass's scattered depth reads (16 to 8 a half-resolution texel) and most
/// of its arithmetic; the steps a side, the denoise and the remedies stay Quality's, so the
/// look stays close: the same contact shadows, a little more grain where the 4 x 4 texels
/// lie on different surfaces [engineering choice, from the shader's reads: ssao.wesl].
const PERFORMANCE_SLICES: u32 = 1;
/// Largest radius on the screen, as a share of the picture's height (near things, e.g. the
/// player's arms): 80 pixels of 1080. Until 2026-11-24 it was 80 pixels at any size, so at
/// 4K half as far as at 1080p: the radius was held to about 5% of a point's distance there,
/// 12 units (17 cm) at 3 m against the 64 meant, and a room's creases were barely shaded
/// [observed 2026-11-24, an audit of the pass against the lamp shadows' rewrite]. Under an
/// upscaler the share is of the render size's height, which the pass runs at.
const MAX_SCREEN_RADIUS: f32 = 80.0 / 1080.0;

/// [`MAX_SCREEN_RADIUS`], or `NVF_PLAY_DEBUG_AO_SCREEN=<share of the height>` (a test aid,
/// for comparing: 0.037 is what 4K had; since #5170 read only in builds with dev-aids).
fn max_screen_radius() -> f32 {
    static SHARE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SHARE.get_or_init(|| match crate::dev_aids::var("NVF_PLAY_DEBUG_AO_SCREEN").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0) {
        Some(v) => {
            info!("ambient occlusion: NVF_PLAY_DEBUG_AO_SCREEN={v}");
            v
        }
        None => MAX_SCREEN_RADIUS,
    })
}
/// The effect fades out between these distances (game units) [engineering choice: beyond
/// them the radius is a pixel or two and the fog takes over].
const FADE_START: f32 = 4000.0;
const FADE_END: f32 = 7000.0;

/// The Ambient occlusion row's choices, in the order the page and the INI keep them: an INI
/// written while the row was an on/off switch (`1`/`0`, also true/false, on/off, yes/no)
/// reads back as Quality or Off (settings.rs).
pub const AO_CHOICES: [&str; 3] = ["Off", "Performance", "Quality"];

/// How much the ambient occlusion costs while it is on: the Ambient occlusion row's
/// Performance and Quality ([`AO_CHOICES`]; `--ambient-occlusion[=performance|quality]`).
/// Quality is the estimate as it was before the row had levels; Performance the same pass
/// with one slice direction a pixel ([`PERFORMANCE_SLICES`]). An Ultra level, Quality's at
/// full resolution (a texel a pixel, four times the pass's pixels: 0.41 ms against 0.13 at 4K
/// with DLSS Quality), was built and dropped on 2026-11-24: "basically not noticeable even at
/// 4k native" [observed: a play test].
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AoLevel {
    Performance,
    #[default]
    Quality,
}

impl AoLevel {
    /// The name the row shows and the INI keeps.
    pub fn name(self) -> &'static str {
        match self {
            AoLevel::Performance => "Performance",
            AoLevel::Quality => "Quality",
        }
    }
}

/// Ambient occlusion on a camera; the projection part is kept up to date by
/// [`follow_projection`].
#[derive(Component, ExtractComponent, Clone, Copy, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct AmbientOcclusion {
    /// Radius, strength, near plane, fade end.
    pub params: Vec4,
    /// Projection x and y scale, largest screen radius, fade start.
    pub proj: Vec4,
    /// The size the depth prepass was drawn at (x, y) and the picture's size (z, w): all 1
    /// here; set in the render world while a temporal upscaler upscales (`upscaler/prep.rs`
    /// `prepare`), whose common passes expand that depth to the picture's size, so the normals
    /// are taken from the texels as drawn (ssao.wesl `normal_at`). The extraction puts 1 back
    /// every frame.
    pub render_scale: Vec4,
    /// While the occlusion is applied before the upscaler ([`ao_before_fsr`]): the render
    /// size (x, y), the part of the depth prepass drawn, and z 1. Set in the render world by
    /// `upscaler/prep.rs` `prepare`; 0 otherwise (the extraction puts 0 back every frame).
    pub area: Vec4,
    /// x 0 (1 for the old estimate until #5170), y 1 for the factor shown alone as grey, z 1
    /// for the occlusion asked for in the lighting ([`AoDebug`]), w 1 at Performance
    /// ([`AoLevel`]; not read by the shaders: the level reaches them through `variant`).
    pub mode: Vec4,
    /// The candidate remedy for the shimmer on plants ([`AoVariant::uniform`]); all 0 for
    /// the estimate as shipped.
    pub variant: Vec4,
    /// View-space world-up direction (xyz) and macro architectural sky-visibility strength
    /// (w: 0 off, 1 outdoors, 0.25 indoors) under Physical lighting.
    pub up_view: Vec4,
    /// View-space direction toward the primary shadow-casting directional light (xyz) and
    /// sun contact shadow strength (w: 0..1) under Physical lighting.
    pub sun_view: Vec4,
    /// Camera world-space right basis (xyz); w = 1 when Physical GTAO bent normals are active.
    pub cam_right_world: Vec4,
    /// Camera world-space up basis (xyz); w unused.
    pub cam_up_world: Vec4,
}

impl Default for AmbientOcclusion {
    fn default() -> Self {
        AmbientOcclusion::at(AoLevel::Quality)
    }
}

impl AmbientOcclusion {
    /// The occlusion at `level` (the row's Performance or Quality), with the debug aids.
    pub fn at(level: AoLevel) -> Self {
        AmbientOcclusion::with_debug_at(*AO_DEBUG, AO_DEBUG.in_lighting_now(), level)
    }

    /// The settings for the debug aids `debug`, in the lighting placement or on the picture
    /// (`lighting`: where the occlusion goes this frame, [`AoDebug::in_lighting_now`]), at
    /// Quality.
    #[cfg(test)]
    fn with_debug(debug: AoDebug, lighting: bool) -> Self {
        AmbientOcclusion::with_debug_at(debug, lighting, AoLevel::Quality)
    }

    /// The same at `level`.
    fn with_debug_at(debug: AoDebug, lighting: bool, level: AoLevel) -> Self {
        let mut mode = debug.mode();
        mode.w = if level == AoLevel::Performance { 1.0 } else { 0.0 };
        AmbientOcclusion {
            params: Vec4::new(RADIUS, debug.strength(lighting), 5.0, FADE_END),
            proj: Vec4::new(1.0, 1.0, MAX_SCREEN_RADIUS, FADE_START),
            render_scale: Vec4::ONE,
            area: Vec4::ZERO,
            mode,
            variant: debug.variant_at(lighting, level).uniform(),
            up_view: Vec4::ZERO,
            sun_view: Vec4::ZERO,
            cam_right_world: Vec4::X,
            cam_up_world: Vec4::Y,
        }
    }

    /// The level this occlusion runs at.
    pub(crate) fn level(&self) -> AoLevel {
        if self.mode.w > 0.5 {
            AoLevel::Performance
        } else {
            AoLevel::Quality
        }
    }

    /// Under FSR: the occlusion at the render size, on the HDR picture before FSR
    /// ([`ao_before_fsr`]). The largest radius on the screen is a share of the height the
    /// pass runs at ([`MAX_SCREEN_RADIUS`]), so it covers what it does at the display size.
    pub(crate) fn before_fsr(&mut self, render_size: UVec2, _output_size: UVec2) {
        self.area = Vec4::new(render_size.x as f32, render_size.y as f32, 1.0, 0.0);
    }

    fn runs_before_fsr(&self) -> bool {
        self.area.z > 0.5
    }

    /// Whether the occlusion pass reads the depth pyramid with these settings: ssao.wesl
    /// `gtao_visibility`'s `use_pyramid` (and `macro_sky_visibility`'s, Physical lighting's
    /// macro horizon, #4287), the same test. Not while the depth it reads is an
    /// upscaler's, expanded to the picture's size by nearest texels (`render_scale`, which
    /// upscaler/prep.rs `prepare` sets only with `NVF_AO_BEFORE_FSR=0`): every step then reads
    /// the depth as drawn (`drawn_texel`). Before the upscaler and in the lighting the passes
    /// run at the render size (`area`, `render_scale` 1) and read it, as without an upscaler.
    /// [`build_depth_pyramid`] skips its passes when this is false [engineering choice, #5170
    /// review: no passes nothing reads].
    pub(crate) fn reads_pyramid(&self) -> bool {
        self.render_scale.x == self.render_scale.z
    }

    /// The occlusion is asked for in the lighting (the default; not `post` or `view`; `old`
    /// and `view-old` went in #5170); whether it goes there also takes the lighting hook
    /// ([`extract_lighting`]).
    pub(crate) fn wants_lighting(&self) -> bool {
        self.mode.z > 0.5
    }
}

/// Whether the occlusion is applied before FSR while FSR upscales ([`ao_before_fsr`]);
/// `NVF_AO_BEFORE_FSR=0` applies it after tonemapping, at the display size, as without FSR
/// (the way of builds before 2026-11-08), for comparisons. The picture placement only: in the
/// lighting it always runs at the render size (upscaler/prep.rs). A developer aid since #5170:
/// read only in builds with the aids (`crate::dev_aids::var`).
pub(crate) static AO_BEFORE_FSR: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| !crate::dev_aids::var("NVF_AO_BEFORE_FSR").is_some_and(|v| v.trim() == "0"));

/// Whether a multisampled depth prepass is resolved once to one sample for the occlusion
/// ([`resolve_depth`]); `NVF_AO_RESOLVE_DEPTH=0` reads the multisampled depth in every pass
/// instead (the way of builds before 2026-11-19), for cost comparisons. The picture is the same
/// either way. A developer aid since #5170: read only in builds with the aids
/// (`crate::dev_aids::var`).
pub(crate) static AO_RESOLVE_DEPTH: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| !crate::dev_aids::var("NVF_AO_RESOLVE_DEPTH").is_some_and(|v| v.trim() == "0"));

/// Debug switch `NVF_PLAY_DEBUG_AO` (read once at the start; a development aid for
/// before/after pictures and cost runs, not a setting). Unset, empty, `0`, `off` or `false`:
/// the ground-truth estimate on the ambient light and the lamps inside the lighting
/// (ssao_lighting.rs; #2897 stage two), the placement the switch has by default.
/// `view-lighting`: the same, the factor each surface took drawn in place of its colour. On
/// the picture (stage one's placement, also what runs while the lighting hook is not in
/// place): `post` the ground-truth estimate multiplied into the picture, `view` the
/// ground-truth estimate's factor alone as a grey picture. Anything else (the stage's earlier
/// `lighting` among them, and the old estimate's `old` and `view-old`, removed with it in
/// #5170) is unknown: a warning, and the default runs. Since #5170 `post` is read in every
/// build (the smoke's fallback scenarios run it), `view-lighting` and `view` only in builds
/// with the developer aids (`crate::dev_aids`).
///
/// The remaining aids (each read once too, and since #5170 only in builds with the developer
/// aids, `crate::dev_aids::var`) replace one default of the placement that runs:
///
/// - `NVF_PLAY_DEBUG_AO_STRENGTH=<number>`, held to 0..1: the ground-truth estimate's strength
///   ([`LIGHTING_STRENGTH`] in the lighting, [`GTAO_STRENGTH`] on the picture).
/// - `NVF_PLAY_DEBUG_AO_VARIANT=<names>`: the candidate remedies for the shimmer on plants
///   ([`AoVariant`]); unset or empty, [`LIGHTING_VARIANT`] in the lighting and none on the
///   picture; `none` (or `0`, `off`) the plain estimate in either.
/// - `NVF_PLAY_DEBUG_AO_LAMPS=<number>`, held to 0..1, the lighting only: how much of the
///   factor reaches the light of lamps that cast no shadow at the surface
///   (ssao_lighting.rs `LAMPS`; 0 puts the occlusion on the ambient light alone).
/// - `NVF_PLAY_DEBUG_AO_EXPONENT=<number>`, held to 0.1..2, the lighting only: the exponent
///   the factor is raised to before it scales the display-value sum (ssao_lighting.rs
///   `EXPONENT`).
/// - `NVF_PLAY_DEBUG_AO_MULTIBOUNCE=0` (or `1`), the lighting only: the ambient's factor
///   without (with) the multi-bounce fit by the surface's colour (ssao_lighting.rs
///   `MULTIBOUNCE`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct AoDebug {
    /// The factor alone instead of the lit picture: as grey on the picture (`view`), or drawn
    /// by the lighting (`view-lighting`).
    view: bool,
    /// On the picture (stage one's placement) instead of in the lighting.
    post: bool,
    /// The ground-truth estimate's strength from `NVF_PLAY_DEBUG_AO_STRENGTH`.
    gtao_strength: Option<f32>,
    /// The lamps' weight from `NVF_PLAY_DEBUG_AO_LAMPS` (the lighting only).
    lamps: Option<f32>,
    /// The exponent from `NVF_PLAY_DEBUG_AO_EXPONENT` (the lighting only).
    exponent: Option<f32>,
    /// The multi-bounce fit from `NVF_PLAY_DEBUG_AO_MULTIBOUNCE` (the lighting only).
    multibounce: Option<bool>,
    /// The candidate remedies from `NVF_PLAY_DEBUG_AO_VARIANT`; `None` when unset or empty
    /// (the placement's default).
    variant: Option<AoVariant>,
}

/// Debug aid `NVF_PLAY_DEBUG_AO_VARIANT` (#2897): candidate remedies for the ground-truth
/// estimate's shimmer on swaying alpha-tested plants, measured against each other in one
/// build (docs/design/graphics-enhanced.md §3.1.2); `thin+soft` is the lighting placement's
/// default ([`LIGHTING_VARIANT`]), the others stay for comparisons [engineering choice].
/// Names joined by `+`, any order, case ignored: `slices3` / `slices4` (3 or 4 slice
/// directions a texel instead of 2), `steps8` (8 depth samples a side instead of 4), `soft`
/// (where few texels lie on the pixel's plane, the result pulled towards the plain mean of
/// the nearby texels), `thin` (a lower sample lets the horizon sink: thin occluders). `0`,
/// `off` or `none`: the plain estimate, bit for bit. `wide`, `wide6` (a wider denoise) and
/// `nearest` (the nearest of a multisampled pixel's samples), measured and not taken, went
/// in #5170 (graphics-enhanced.md §3.1.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AoVariant {
    /// Slice directions per texel (3 or 4) instead of [`GTAO_SLICES`].
    slices: Option<u32>,
    /// Depth samples on each side of a slice (8) instead of [`GTAO_STEPS`].
    steps: Option<u32>,
    /// The pull towards the plain local mean where the plane is sparse.
    soft: bool,
    /// The thin-occluder horizon.
    thin: bool,
}

/// ssao.wesl's `VARIANT_*` flags (`Ao.variant.z`; a test keeps them the same).
const VARIANT_SOFT: u32 = 4;
const VARIANT_THIN: u32 = 8;

impl AoVariant {
    /// The names the aid takes, in the order [`AoVariant::name`] writes them.
    const NAMES: [&'static str; 5] = ["slices3", "slices4", "steps8", "soft", "thin"];

    /// The aid's value: `Err` with the value for a name it does not know, a name given twice
    /// or two that exclude each other (`slices3` and `slices4`).
    fn parse(value: Option<&str>) -> Result<AoVariant, String> {
        let v = value.map(str::trim).unwrap_or("");
        let lower = v.to_ascii_lowercase();
        if matches!(lower.as_str(), "" | "0" | "off" | "none") {
            return Ok(AoVariant::default());
        }
        let mut out = AoVariant::default();
        for name in lower.split('+').map(str::trim) {
            let taken = match name {
                "slices3" | "slices4" => out.slices.replace(if name == "slices3" { 3 } else { 4 }).is_some(),
                "steps8" => out.steps.replace(8).is_some(),
                "soft" => std::mem::replace(&mut out.soft, true),
                "thin" => std::mem::replace(&mut out.thin, true),
                _ => return Err(v.to_string()),
            };
            if taken {
                return Err(v.to_string());
            }
        }
        Ok(out)
    }

    /// The aid as set: `None` unset or empty (the placement's default), else as
    /// [`AoVariant::parse`] takes it.
    fn parse_aid(value: Option<&str>) -> Result<Option<AoVariant>, String> {
        match value.map(str::trim) {
            None | Some("") => Ok(None),
            Some(v) => AoVariant::parse(Some(v)).map(Some),
        }
    }

    fn is_set(self) -> bool {
        self != AoVariant::default()
    }

    /// The uniform's `variant` (ssao.wesl `Ao.variant`): slices, steps (0 for the shader's
    /// own), the flags.
    fn uniform(self) -> Vec4 {
        let flags = if self.soft { VARIANT_SOFT } else { 0 } | if self.thin { VARIANT_THIN } else { 0 };
        Vec4::new(self.slices.unwrap_or(0) as f32, self.steps.unwrap_or(0) as f32, flags as f32, 0.0)
    }

    /// The names set, joined by `+` in the order of [`AoVariant::NAMES`].
    fn name(self) -> String {
        let set = [self.slices == Some(3), self.slices == Some(4), self.steps.is_some(), self.soft, self.thin];
        AoVariant::NAMES.iter().zip(set).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<Vec<_>>().join("+")
    }
}

impl AoDebug {
    /// The switch's value: `Err` with the value for one it does not know.
    fn parse(value: Option<&str>) -> Result<AoDebug, String> {
        let v = value.map(str::trim).unwrap_or("");
        match v.to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "false" => Ok(AoDebug::default()),
            "view-lighting" => Ok(AoDebug { view: true, ..AoDebug::default() }),
            "post" => Ok(AoDebug { post: true, ..AoDebug::default() }),
            "view" => Ok(AoDebug { view: true, post: true, ..AoDebug::default() }),
            _ => Err(v.to_string()),
        }
    }

    /// `NVF_PLAY_DEBUG_AO_STRENGTH`'s (and `NVF_PLAY_DEBUG_AO_LAMPS`') value: none when unset
    /// or empty, a finite number held to 0..1, `Err` with the value for anything else.
    fn parse_strength(value: Option<&str>) -> Result<Option<f32>, String> {
        AoDebug::parse_number(value, 0.0, 1.0)
    }

    /// `NVF_PLAY_DEBUG_AO_EXPONENT`'s value: none when unset or empty, a finite number held to
    /// 0.1..2, `Err` with the value for anything else.
    fn parse_exponent(value: Option<&str>) -> Result<Option<f32>, String> {
        AoDebug::parse_number(value, 0.1, 2.0)
    }

    fn parse_number(value: Option<&str>, low: f32, high: f32) -> Result<Option<f32>, String> {
        let v = value.map(str::trim).unwrap_or("");
        if v.is_empty() {
            return Ok(None);
        }
        match v.parse::<f32>() {
            Ok(s) if s.is_finite() => Ok(Some(s.clamp(low, high))),
            _ => Err(v.to_string()),
        }
    }

    /// The occlusion is asked for in the lighting (every value but the picture's).
    fn lighting(self) -> bool {
        !self.post
    }

    /// Whether the occlusion goes into the lighting now: asked for, and the lighting hook in
    /// place (lights.rs; until then, or if it failed, the picture placement runs).
    fn in_lighting_now(self) -> bool {
        self.lighting() && hook_state() == HookState::Installed
    }

    /// The strength in the placement that runs (`lighting`).
    fn strength(self, lighting: bool) -> f32 {
        match self.gtao_strength {
            Some(s) => s,
            None if lighting => LIGHTING_STRENGTH,
            None => GTAO_STRENGTH,
        }
    }

    /// The remedies in the placement that runs (`lighting`): the aid's, or the placement's
    /// default.
    fn variant_for(self, lighting: bool) -> AoVariant {
        match self.variant {
            Some(v) => v,
            None if lighting => LIGHTING_VARIANT,
            None => AoVariant::default(),
        }
    }

    /// The remedies and slice count at `level`: Performance takes [`PERFORMANCE_SLICES`]
    /// unless the aid set a slice count.
    fn variant_at(self, lighting: bool, level: AoLevel) -> AoVariant {
        let variant = self.variant_for(lighting);
        match level {
            AoLevel::Performance if variant.slices.is_none() => AoVariant { slices: Some(PERFORMANCE_SLICES), ..variant },
            _ => variant,
        }
    }

    /// The lamps' weight in the lighting.
    fn lamps(self) -> f32 {
        self.lamps.unwrap_or(crate::ssao_lighting::LAMPS)
    }

    /// The exponent in the lighting.
    fn exponent(self) -> f32 {
        self.exponent.unwrap_or(crate::ssao_lighting::EXPONENT)
    }

    /// The multi-bounce fit in the lighting.
    fn multibounce(self) -> bool {
        self.multibounce.unwrap_or(crate::ssao_lighting::MULTIBOUNCE)
    }

    /// `NVF_PLAY_DEBUG_AO_MULTIBOUNCE`'s value: none when unset or empty, `0`/`off`/`false`
    /// or `1`/`on`/`true`, `Err` with the value for anything else.
    fn parse_switch(value: Option<&str>) -> Result<Option<bool>, String> {
        let v = value.map(str::trim).unwrap_or("");
        match v.to_ascii_lowercase().as_str() {
            "" => Ok(None),
            "0" | "off" | "false" => Ok(Some(false)),
            "1" | "on" | "true" => Ok(Some(true)),
            _ => Err(v.to_string()),
        }
    }

    /// The uniform's `mode` (ssao.wesl `Ao.mode`).
    fn mode(self) -> Vec4 {
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        Vec4::new(0.0, on(self.view), on(self.lighting()), 0.0)
    }

    /// The lighting's uniform for an occlusion of `settings` (ssao_lighting.rs): the
    /// exponent, its fade end and strength, the lamps' weight, the debug view with
    /// `view-lighting`.
    fn lighting_uniform_with(self, settings: &AmbientOcclusion, tuning: Option<&AoTuning>) -> AmbientOcclusionLightingUniform {
        let exponent = self.exponent.unwrap_or_else(|| tuning.map_or(crate::ssao_lighting::EXPONENT, |t| t.exponent));
        let lamps = self.lamps.unwrap_or_else(|| tuning.map_or(crate::ssao_lighting::LAMPS, |t| t.lamps));
        let multibounce = self.multibounce.unwrap_or_else(|| tuning.map_or(crate::ssao_lighting::MULTIBOUNCE, |t| t.multibounce));
        let debug = (self.view || tuning.is_some_and(|t| t.debug_view)) && self.lighting();
        let bent_on = nvf_assets::authored::physical_pbr() && tuning.map_or(true, |t| t.bent_normals);
        AmbientOcclusionLightingUniform::new(exponent, settings.params.w, settings.params.y, lamps, multibounce, debug)
            .with_physical(bent_on)
    }

    #[cfg(test)]
    fn lighting_uniform(self, settings: &AmbientOcclusion) -> AmbientOcclusionLightingUniform {
        self.lighting_uniform_with(settings, None)
    }

    /// The log line for the placement that runs (`lighting`) at Quality, without the level.
    #[cfg(test)]
    fn describe(self, lighting: bool) -> String {
        self.describe_with(lighting, None)
    }

    /// The log line for the placement that runs (`lighting`) at `level`: the estimate, the
    /// remedies and the strength actually used, where it goes, then the level (`level
    /// Performance`); an aid's value is named after it. `None`: Quality's line without the
    /// level.
    fn describe_with(self, lighting: bool, level: Option<AoLevel>) -> String {
        let aid = |set: bool, name: &str| if set { format!(" ({name})") } else { String::new() };
        let variant = self.variant_for(lighting);
        let slices = self.variant_at(lighting, level.unwrap_or_default()).slices.unwrap_or(GTAO_SLICES);
        let steps = variant.steps.unwrap_or(GTAO_STEPS);
        let slice_word = if slices == 1 { "slice" } else { "slices" };
        let remedies = match (variant.is_set(), lighting) {
            (true, _) => format!(", variant {}{}", variant.name(), aid(self.variant.is_some(), "NVF_PLAY_DEBUG_AO_VARIANT")),
            // The plain estimate in the lighting only by the aid's `none`.
            (false, true) => format!(", variant none{}", aid(self.variant.is_some(), "NVF_PLAY_DEBUG_AO_VARIANT")),
            // On the picture the plain estimate is the default: stage one's line.
            (false, false) if self.variant.is_some() => ", variant none (NVF_PLAY_DEBUG_AO_VARIANT)".to_string(),
            (false, false) => String::new(),
        };
        let strength = match (self.gtao_strength, lighting) {
            (Some(s), _) => format!(", strength {s} (NVF_PLAY_DEBUG_AO_STRENGTH)"),
            (None, true) => format!(", strength {LIGHTING_STRENGTH}"),
            (None, false) => String::new(),
        };
        let estimate = format!("ground-truth estimate (GTAO), {slices} {slice_word} x {steps} steps a side at half resolution, depth-aware denoise{remedies}{strength}");
        let placement = if lighting {
            let lamps = self.lamps();
            let reach = if lamps > 0.0 { format!("on the ambient light and on lamps without a shadow by {lamps}") } else { "on the ambient light alone".to_string() };
            let view = if self.view { ", the factor each surface took shown alone (NVF_PLAY_DEBUG_AO=view-lighting)" } else { "" };
            let bounce = if self.multibounce() { ", multi-bounce by surface colour" } else { ", no multi-bounce" };
            format!(
                ", in the lighting: {reach}{}, exponent {}{}{bounce}{}{view}",
                aid(self.lamps.is_some(), "NVF_PLAY_DEBUG_AO_LAMPS"),
                self.exponent(),
                aid(self.exponent.is_some(), "NVF_PLAY_DEBUG_AO_EXPONENT"),
                aid(self.multibounce.is_some(), "NVF_PLAY_DEBUG_AO_MULTIBOUNCE")
            )
        } else {
            let view = if self.view { ", factor shown alone as grey (NVF_PLAY_DEBUG_AO)" } else { "" };
            let post = if self.post && !self.view { ", on the picture (NVF_PLAY_DEBUG_AO=post)" } else { "" };
            let ignored = match (self.lamps.is_some() || self.exponent.is_some(), self.lighting()) {
                (true, false) => ", lamps and exponent ignored on the picture (NVF_PLAY_DEBUG_AO_LAMPS, NVF_PLAY_DEBUG_AO_EXPONENT)",
                _ => "",
            };
            format!("{view}{post}{ignored}")
        };
        let level = match level {
            Some(level) => format!(", level {}", level.name()),
            None => String::new(),
        };
        format!("ambient occlusion: {estimate}{placement}{level}")
    }
}

static AO_DEBUG: std::sync::LazyLock<AoDebug> = std::sync::LazyLock::new(|| {
    // `NVF_PLAY_DEBUG_AO=post` stays readable in release builds for fallback smoke scenarios;
    // visual debug views and all tuning overrides are gated behind `dev_aids`.
    let raw_mode = if crate::dev_aids::ON {
        std::env::var("NVF_PLAY_DEBUG_AO").ok()
    } else {
        let raw = std::env::var("NVF_PLAY_DEBUG_AO").ok();
        if let Some(v) = raw.as_deref().filter(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("post")) {
            warn!("debug switch NVF_PLAY_DEBUG_AO={v}: the views need a build with the developer aids (--features dev-aids); the default (in the lighting) runs");
        }
        raw.filter(|v| v.trim().eq_ignore_ascii_case("post"))
    };
    let mut debug = match AoDebug::parse(raw_mode.as_deref()) {
        Ok(debug) => debug,
        Err(v) => {
            warn!("debug switch NVF_PLAY_DEBUG_AO={v}: expected post, view-lighting or view; the default (in the lighting) runs");
            AoDebug::default()
        }
    };
    debug.gtao_strength = match AoDebug::parse_strength(crate::dev_aids::var("NVF_PLAY_DEBUG_AO_STRENGTH").as_deref()) {
        Ok(s) => s,
        Err(v) => {
            warn!("debug switch NVF_PLAY_DEBUG_AO_STRENGTH={v}: expected a number from 0 to 1; the placement's own strength");
            None
        }
    };
    debug.lamps = match AoDebug::parse_strength(crate::dev_aids::var("NVF_PLAY_DEBUG_AO_LAMPS").as_deref()) {
        Ok(w) => w,
        Err(v) => {
            warn!("debug switch NVF_PLAY_DEBUG_AO_LAMPS={v}: expected a number from 0 to 1; lamps {}", crate::ssao_lighting::LAMPS);
            None
        }
    };
    debug.exponent = match AoDebug::parse_exponent(crate::dev_aids::var("NVF_PLAY_DEBUG_AO_EXPONENT").as_deref()) {
        Ok(e) => e,
        Err(v) => {
            warn!("debug switch NVF_PLAY_DEBUG_AO_EXPONENT={v}: expected a number from 0.1 to 2; exponent {}", crate::ssao_lighting::EXPONENT);
            None
        }
    };
    debug.multibounce = match AoDebug::parse_switch(crate::dev_aids::var("NVF_PLAY_DEBUG_AO_MULTIBOUNCE").as_deref()) {
        Ok(m) => m,
        Err(v) => {
            warn!("debug switch NVF_PLAY_DEBUG_AO_MULTIBOUNCE={v}: expected 0 or 1; multi-bounce {}", crate::ssao_lighting::MULTIBOUNCE);
            None
        }
    };
    debug.variant = match AoVariant::parse_aid(crate::dev_aids::var("NVF_PLAY_DEBUG_AO_VARIANT").as_deref()) {
        Ok(variant) => variant,
        Err(v) => {
            warn!(
                "debug aid NVF_PLAY_DEBUG_AO_VARIANT={v}: expected names from {} joined by + (each once; not slices3 with slices4), or none; the placement's default runs",
                AoVariant::NAMES.join(", ")
            );
            None
        }
    };
    debug
});

/// Live overlay tuning parameters for Ambient Occlusion.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct AoTuning {
    pub radius: f32,
    pub strength_scale: f32,
    pub fade_start: f32,
    pub fade_end: f32,
    pub lamps: f32,
    pub exponent: f32,
    pub multibounce: bool,
    pub debug_view: bool,
    /// Enable Physical lighting GTAO world-space bent normals for diffuse IBL (`#6076`).
    pub bent_normals: bool,
}

impl Default for AoTuning {
    fn default() -> Self {
        Self {
            radius: RADIUS,
            strength_scale: 1.0,
            fade_start: FADE_START,
            fade_end: FADE_END,
            lamps: crate::ssao_lighting::LAMPS,
            exponent: crate::ssao_lighting::EXPONENT,
            multibounce: crate::ssao_lighting::MULTIBOUNCE,
            debug_view: false,
            bent_normals: true,
        }
    }
}

pub struct SsaoPlugin;

impl Plugin for SsaoPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "ssao.wesl");
        app.init_resource::<AoTuning>()
            .add_plugins((
                ExtractComponentPlugin::<AmbientOcclusion>::default(),
                UniformComponentPlugin::<AmbientOcclusion>::default(),
                ExtractResourcePlugin::<AoTuning>::default(),
            ))
            .add_systems(PostUpdate, (follow_projection.after(bevy::camera::CameraUpdateSystems).after(bevy::transform::TransformSystems::Propagate), log_estimate));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<AoLightingGpu>()
            .init_resource::<AoBindGroupCache>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(ExtractSchedule, extract_lighting)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
            // In the lighting: after the depth prepass is complete, before the main pass reads
            // it (Bevy's own SSAO takes the same place).
            .add_systems(Core3d, ao_lighting_pass.after(Core3dSystems::Prepass).before(Core3dSystems::MainPass))
            .add_systems(Core3d, ao_pass.in_set(Core3dSystems::PostProcess).after(tonemapping).before(bevy::anti_alias::fxaa::fxaa).before(bevy::anti_alias::smaa::smaa).before(crate::imagespace::blur_pass))
            .add_systems(Core3d, ao_before_fsr.in_set(Core3dSystems::EarlyPostProcess).before(crate::fsr::fsr_pass).before(crate::dlss::dlss_pass).before(crate::upscaler::sgsr2::sgsr2_pass).before(crate::upscaler::scale::scale_pass));
    }
}

fn smoothstep_unit(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// View-space world-up + macro sky-visibility strength and primary directional light vector
/// + contact shadow strength for Physical lighting.
fn physical_occlusion_vectors(
    cam_rotation: Quat,
    sky_interior: bool,
    sun_world_dir_and_active: Option<(Vec3, bool)>,
    physical: bool,
) -> (Vec4, Vec4) {
    if !physical {
        return (Vec4::ZERO, Vec4::ZERO);
    }
    let inv = cam_rotation.inverse();
    let up_dir = (inv * Vec3::Y).normalize_or(Vec3::Y);
    let macro_strength = if sky_interior { 0.25 } else { 1.0 };
    let up_view = up_dir.extend(macro_strength);
    let sun_view = match sun_world_dir_and_active {
        Some((to_sun, true)) if !sky_interior => {
            let elev_fade = smoothstep_unit(0.03, 0.14, to_sun.y);
            let sun_dir_v = (inv * to_sun).normalize_or(Vec3::Y);
            sun_dir_v.extend(elev_fade)
        }
        _ => Vec4::ZERO,
    };
    (up_view, sun_view)
}

/// `NVF_PLAY_DEBUG_AO_STILL=1` (a test aid; since #5170 read only in builds with the
/// developer aids): the sample pattern stays where it lies under a temporal method too, as
/// before 2026-11-24, for comparing.
fn moving_pattern() -> bool {
    static MOVING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MOVING.get_or_init(|| {
        let still = crate::dev_aids::var("NVF_PLAY_DEBUG_AO_STILL").is_some_and(|v| v.trim() == "1");
        if still {
            info!("ambient occlusion: NVF_PLAY_DEBUG_AO_STILL=1, the sample pattern does not move with the frame");
        }
        !still
    })
}

/// The uniform's `variant.w` for frame `frame`: 0 for the pattern as it lies, else 1 + the
/// frame's number in 0..15 (ssao.wesl `frame_shift`).
pub fn frame_code(frame: u32, moving: bool) -> f32 {
    if moving { (frame % 16 + 1) as f32 } else { 0.0 }
}

/// The camera's projection into the uniform (the aspect follows the window), and the
/// strength and remedies of the placement that runs this frame: on the picture until the
/// lighting hook is in place (or for good if it failed), then the lighting's.
#[allow(clippy::type_complexity)]
pub(crate) fn follow_projection(
    mut cams: Query<(&Projection, &GlobalTransform, &mut AmbientOcclusion, Has<bevy::render::camera::TemporalJitter>), With<FlyCam>>,
    frame: Res<bevy::diagnostic::FrameCount>,
    sky: Option<Res<crate::sky::SkyState>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    ao_tuning: Option<Res<AoTuning>>,
    suns: Query<(&DirectionalLight, &GlobalTransform), With<crate::sky::Sun>>,
) {
    let lighting = AO_DEBUG.in_lighting_now();
    let physical = nvf_assets::authored::physical_pbr();
    let sky_interior = sky.as_ref().is_some_and(|s| s.interior.is_some());
    let sun_elev = sky.as_deref().map_or(45.0, crate::sky::SkyState::sun_elevation);
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let ao_scale = presets.as_deref().map_or(1.0, |t| t.effective_lighting(in_studio, sky_interior, sun_elev).ao);
    let tuning = ao_tuning.as_deref().copied().unwrap_or_default();
    let base_strength = AO_DEBUG.strength(lighting);
    let scaled_strength = if ao_scale == 1.0 { base_strength } else { (base_strength * ao_scale).clamp(0.0, 2.0) };
    let strength = (scaled_strength * tuning.strength_scale).clamp(0.0, 4.0);
    let radius = tuning.radius.clamp(8.0, 256.0);
    let fade_start = tuning.fade_start.clamp(500.0, 20_000.0);
    let fade_end = tuning.fade_end.clamp(fade_start + 500.0, 30_000.0);
    let debug_view_flag = if AO_DEBUG.view || tuning.debug_view { 1.0 } else { 0.0 };
    let sun_info = suns.iter().next().map(|(light, gt)| {
        (gt.back().as_vec3().normalize_or(Vec3::Y), light.shadow_maps_enabled && light.illuminance > 0.0)
    });
    for (proj, cam_gt, mut ao, jitters) in &mut cams {
        let Projection::Perspective(p) = proj else { continue };
        let y = 1.0 / (p.fov * 0.5).tan();
        let x = y / p.aspect_ratio.max(1e-3);
        let params = Vec4::new(radius, strength, p.near, fade_end);
        let projv = Vec4::new(x, y, max_screen_radius(), fade_start);
        let mut mode = ao.mode;
        mode.y = debug_view_flag;
        let mut variant = AO_DEBUG.variant_at(lighting, ao.level()).uniform();
        // The sample pattern moves each frame while the camera jitters (ssao.wesl
        // `frame_shift`): a temporal method then averages what the 4 x 4 denoise cannot.
        variant.w = frame_code(frame.0, jitters && moving_pattern());
        let (up_view, sun_view) = physical_occlusion_vectors(cam_gt.rotation(), sky_interior, sun_info, physical);
        let (cam_right_world, cam_up_world) = if physical && tuning.bent_normals {
            (cam_gt.right().as_vec3().extend(1.0), cam_gt.up().as_vec3().extend(0.0))
        } else {
            (Vec4::X, Vec4::Y)
        };
        if ao.params != params
            || ao.proj != projv
            || ao.mode != mode
            || ao.variant != variant
            || ao.up_view != up_view
            || ao.sun_view != sun_view
            || ao.cam_right_world != cam_right_world
            || ao.cam_up_world != cam_up_world
        {
            ao.params = params;
            ao.proj = projv;
            ao.mode = mode;
            ao.variant = variant;
            ao.up_view = up_view;
            ao.sun_view = sun_view;
            ao.cam_right_world = cam_right_world;
            ao.cam_up_world = cam_up_world;
        }
    }
}

/// Which estimate runs, where and at which level, said once each time the occlusion turns
/// on on the main camera or changes level (for the placement asked for; the extraction says
/// when it goes into the lighting, or that it stays on the picture).
fn log_estimate(cams: Query<&AmbientOcclusion, With<FlyCam>>, mut was: Local<Option<AoLevel>>) {
    let now = cams.iter().next().map(AmbientOcclusion::level);
    if let Some(level) = now.filter(|l| *was != Some(*l)) {
        info!("{}", AO_DEBUG.describe_with(AO_DEBUG.lighting(), Some(level)));
    }
    *was = now;
}

#[derive(Resource)]
pub(crate) struct AoPipelines {
    /// The occlusion pass's layouts with a single-sampled and a multisampled depth (plus the
    /// depth pyramid at binding 5).
    occlusion_layouts: [BindGroupLayoutDescriptor; 2],
    /// The apply pass's.
    apply_layouts: [BindGroupLayoutDescriptor; 2],
    /// The multiply pass's before FSR (FSR runs without multisampling).
    multiply_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    occlusion_base: RenderPipelineDescriptor,
    apply_base: RenderPipelineDescriptor,
    /// Occlusion pipeline by multisampling; apply pipeline by target format and it.
    occlusion: HashMap<bool, CachedRenderPipelineId>,
    apply: HashMap<(TextureFormat, bool), CachedRenderPipelineId>,
    multiply_base: RenderPipelineDescriptor,
    /// Before FSR: the factor multiplied into FSR's HDR input and its opaque copy (queued
    /// the first time a view needs it).
    multiply: Option<CachedRenderPipelineId>,
    /// In the lighting: the denoise pass's layouts (single-sampled and multisampled depth),
    /// its base descriptor and its pipelines by multisampling (queued the first time a view
    /// needs one).
    denoise_layouts: [BindGroupLayoutDescriptor; 2],
    denoise_base: RenderPipelineDescriptor,
    denoise: HashMap<bool, CachedRenderPipelineId>,
    denoise_wide_base: RenderPipelineDescriptor,
    denoise_wide: HashMap<bool, CachedRenderPipelineId>,
    /// Physical lighting MRT bent-normal pipelines (outputting AO to location 0 and
    /// `Rgba8Snorm` world-space bent normal to location 1); queued only when Physical PBR is on.
    occlusion_bent_base: RenderPipelineDescriptor,
    occlusion_bent: HashMap<bool, CachedRenderPipelineId>,
    denoise_bent_layouts: [BindGroupLayoutDescriptor; 2],
    denoise_bent_base: RenderPipelineDescriptor,
    denoise_bent: HashMap<bool, CachedRenderPipelineId>,
    denoise_wide_bent_base: RenderPipelineDescriptor,
    denoise_wide_bent: HashMap<bool, CachedRenderPipelineId>,
    /// Under multisampling: the resolve of the depth to one sample ([`resolve_depth`]), its
    /// layout (the multisampled depth alone) and pipeline (queued the first time a view needs
    /// it).
    resolve_layout: BindGroupLayoutDescriptor,
    resolve_base: RenderPipelineDescriptor,
    resolve: Option<CachedRenderPipelineId>,
    /// Depth pyramid mip 0 (`downsample_depth_0`): single-sampled or multisampled full-res
    /// depth + AO uniform -> half-res `R32Float`.
    downsample0_layouts: [BindGroupLayoutDescriptor; 2],
    downsample0_base: RenderPipelineDescriptor,
    downsample0: HashMap<bool, CachedRenderPipelineId>,
    /// Depth pyramid coarser mips (`downsample_depth_mip`): previous mip view at binding 5 ->
    /// next mip `R32Float`.
    downsample_mip_layout: BindGroupLayoutDescriptor,
    downsample_mip_base: RenderPipelineDescriptor,
    downsample_mip: Option<CachedRenderPipelineId>,
}

/// A view's pipelines, whether its depth is multisampled, its depth pyramid, and its
/// occlusion texture.
#[derive(Component)]
pub(crate) struct AoView {
    /// The occlusion, apply, denoise and depth-downsample pipelines read the depth the passes
    /// are given: the single-sampled resolve while [`AoView::resolve`] is set, else the
    /// prepass's own.
    occlusion: CachedRenderPipelineId,
    apply: CachedRenderPipelineId,
    downsample0: CachedRenderPipelineId,
    downsample_mip: CachedRenderPipelineId,
    /// The view's depth prepass is multisampled.
    multi: bool,
    /// Under multisampling, the depth resolved once to one sample for the passes
    /// ([`resolve_depth`]); `None` without multisampling or with `NVF_AO_RESOLVE_DEPTH=0`.
    resolve: Option<AoResolve>,
    /// The picture's format the apply pipeline was built for.
    format: TextureFormat,
    texture: CachedTexture,
    /// Half/quarter/eighth-resolution reverse-Z depth pyramid (`PYRAMID_FORMAT`), sampled by
    /// `occlusion` for outer horizon steps; `pyramid_views` holds one single-mip view per mip.
    pyramid: CachedTexture,
    pyramid_views: Vec<TextureView>,
    /// The occlusion pass reads the pyramid this frame ([`AmbientOcclusion::reads_pyramid`],
    /// from the settings after upscaler/prep.rs `prepare` set them, as the uniform is): else
    /// [`build_depth_pyramid`] draws nothing and the pyramid stays bound, unread.
    reads_pyramid: bool,
    /// Applied before FSR this frame ([`ao_before_fsr`]), not after tonemapping.
    before_fsr: bool,
    /// In the lighting this frame (the view has `NvfAmbientOcclusionBindings`): the denoise
    /// pipeline and the texture it writes, which the bindings point at; the post passes do
    /// nothing then.
    lighting: Option<AoLighting>,
}

/// A view's resolved depth ([`AoView::resolve`]): the pipeline and the single-sampled texture
/// at the depth prepass's size.
pub(crate) struct AoResolve {
    pipeline: CachedRenderPipelineId,
    texture: CachedTexture,
}

impl AoView {
    /// The passes' pipelines read a multisampled depth: the prepass's, not resolved.
    fn reads_multi(&self) -> bool {
        self.multi && self.resolve.is_none()
    }
}

/// A view's part of the occlusion in the lighting ([`AoView::lighting`]).
pub(crate) struct AoLighting {
    denoise: CachedRenderPipelineId,
    /// The second, wide stage under Physical lighting only: its pipeline and the texture
    /// between the stages (Stage 1 `denoise` writes it, Stage 2 `denoise_wide` reads it).
    /// `None` without the row, so vanilla compiles and holds neither (#5207).
    wide: Option<(CachedRenderPipelineId, CachedTexture)>,
    /// Physical lighting MRT GTAO bent-normal pipelines and half-res `Rgba8Snorm` textures
    /// (`None` outside Physical lighting so Default/Enhanced allocate and compile nothing).
    physical_bent: Option<AoPhysicalBent>,
    /// Per half-resolution texel the denoised factor and the distance (ssao.wesl `denoise_wide`).
    denoised: CachedTexture,
}

/// Physical lighting MRT bent-normal state attached to [`AoLighting`].
pub(crate) struct AoPhysicalBent {
    occlusion: CachedRenderPipelineId,
    denoise: CachedRenderPipelineId,
    denoise_wide: CachedRenderPipelineId,
    raw: CachedTexture,
    mid: CachedTexture,
    denoised: CachedTexture,
}

/// World-space bent normal (xyz in [-1, 1], w confidence in [0, 1]) texture format, at the
/// occlusion texture's half resolution [design: cost].
const BENT_NORMAL_FORMAT: TextureFormat = TextureFormat::Rgba8Snorm;
/// Fallback bent normal clear color (confidence 0: keep shading normal).
const ZERO_BENT: wgpu::Color = wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

/// What [`ao_lighting_pass`] clears the denoised texture to when it cannot run: open (factor
/// 1) at the farthest distance (ssao.wesl `SKY`), with sky-vis 1 and sun-contact 1.
const OPEN_TEXEL: wgpu::Color = wgpu::Color { r: 1.0, g: 60000.0, b: 1.0, a: 1.0 };

/// Render-pass operations for fullscreen passes that unconditionally overwrite every texel of
/// their attachment [engineering choice, #5170: skips redundant tile/attachment clears].
/// wgpu rejects the `DontCare` load under `WGPU_STRICT_WEBGPU_COMPLIANCE` [documented:
/// wgpu-core 30.0.2 `command/render.rs`]; the game leaves that flag to the environment.
pub(crate) fn overwrite_ops<V>() -> Operations<V> {
    // SAFETY: Every pass using `overwrite_ops` draws a fullscreen triangle covering 100% of
    // the render target with blend disabled and no fragment discard, overwriting every texel.
    Operations { load: LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }), store: StoreOp::Store }
}

/// Render world: the lighting's uniform buffer (made the first time a view goes into the
/// lighting, then kept) and the value last written to it.
#[derive(Resource, Default)]
pub(crate) struct AoLightingGpu {
    buffer: Option<UniformBuffer<AmbientOcclusionLightingUniform>>,
    written: Option<AmbientOcclusionLightingUniform>,
}

/// Whether the main camera's view takes the occlusion in the lighting this frame: asked for
/// in its settings, and the lighting hook in place. A failed hook keeps the post placement.
pub(crate) fn in_lighting(settings: &AmbientOcclusion, hook: HookState) -> bool {
    settings.wants_lighting() && hook == HookState::Installed
}

/// What [`extract_lighting`] says, once per change: on, off, or the hook's failure.
#[derive(Default)]
pub(crate) struct LightingLog {
    on: bool,
    failure_said: bool,
}

/// Give the main camera's view bevy_pbr's `NvfAmbientOcclusionBindings` while its occlusion
/// goes into the lighting ([`in_lighting`]), and take them away otherwise (the row switched
/// off, the mode not asked for). Inserted and removed only here, as bevy_pbr requires
/// (mesh_view_bindings.rs): the pipelines' layout key and the view's bind group are read from
/// it in the same frame. The texture starts as the zero fallback (distance 0: open, see
/// ssao_lighting.wesl) until [`prepare`] points it at this frame's denoised texture.
#[allow(clippy::too_many_arguments)]
fn extract_lighting(
    mut commands: Commands,
    cams: Extract<Query<(RenderEntity, &AmbientOcclusion), With<FlyCam>>>,
    bound: Query<Entity, With<NvfAmbientOcclusionBindings>>,
    mut gpu: ResMut<AoLightingGpu>,
    (device, queue, zero): (Res<RenderDevice>, Res<RenderQueue>, Res<FallbackImageZero>),
    tuning: Option<Res<AoTuning>>,
    mut log: Local<LightingLog>,
) {
    let hook = hook_state();
    let cams: Vec<(Entity, AmbientOcclusion)> = cams.iter().map(|(e, s)| (e, *s)).collect();
    let bound: Vec<Entity> = bound.iter().collect();
    let plan = lighting_plan_with(&cams, &bound, hook, tuning.as_deref(), &mut log);
    for line in &plan.lines {
        match line {
            LightingLine::On | LightingLine::Off => info!("{}", line.text()),
            LightingLine::HookFailed => {
                let level = cams.first().map_or(AoLevel::Quality, |(_, s)| s.level());
                warn!("{}: {}", line.text(), AO_DEBUG.describe_with(false, Some(level)).trim_start_matches("ambient occlusion: "))
            }
        }
    }
    for e in &plan.remove {
        commands.entity(*e).try_remove::<NvfAmbientOcclusionBindings>();
    }
    let Some(&(_, uniform)) = plan.wanted.first() else { return };
    let gpu = &mut *gpu;
    let buffer = gpu.buffer.get_or_insert_with(|| {
        let mut buffer = UniformBuffer::from(uniform);
        buffer.set_label(Some("nvf_ambient_occlusion_lighting"));
        buffer.write_buffer(&device, &queue);
        buffer
    });
    if gpu.written.is_none() {
        gpu.written = Some(uniform);
    }
    let Some(buffer) = buffer.buffer() else { return };
    for e in &plan.insert {
        commands.entity(*e).try_insert(NvfAmbientOcclusionBindings {
            uniform: buffer.clone(),
            texture: zero.texture_view.clone(),
            bent_normal: zero.texture_view.clone(),
        });
    }
}

/// A line [`extract_lighting`] logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LightingLine {
    On,
    Off,
    HookFailed,
}

impl LightingLine {
    fn text(self) -> &'static str {
        match self {
            LightingLine::On => "ambient occlusion: on the ambient light in the lighting (main camera)",
            LightingLine::Off => "ambient occlusion: off the lighting",
            LightingLine::HookFailed => "ambient occlusion: asked for in the lighting, but the lighting hook is not installed (lights.rs); it stays on the picture",
        }
    }
}

/// What [`extract_lighting`] does this frame.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct LightingPlan {
    /// The views in the lighting, with their uniform.
    wanted: Vec<(Entity, AmbientOcclusionLightingUniform)>,
    /// Views to give the bindings (in the lighting, not bound yet).
    insert: Vec<Entity>,
    /// Views to take them from (bound, no longer in the lighting: the row switched off, the
    /// mode not asked for, the camera gone).
    remove: Vec<Entity>,
    lines: Vec<LightingLine>,
}

/// From the main cameras' render entities and settings, the views bound now and the hook's
/// state: which views go into the lighting and what changes, each log line once per change.
fn lighting_plan_with(cams: &[(Entity, AmbientOcclusion)], bound: &[Entity], hook: HookState, tuning: Option<&AoTuning>, log: &mut LightingLog) -> LightingPlan {
    let mut plan = LightingPlan {
        wanted: cams.iter().filter(|(_, s)| in_lighting(s, hook)).map(|(e, s)| (*e, AO_DEBUG.lighting_uniform_with(s, tuning))).collect(),
        ..LightingPlan::default()
    };
    if hook == HookState::Failed && !log.failure_said && cams.iter().any(|(_, s)| s.wants_lighting()) {
        plan.lines.push(LightingLine::HookFailed);
        log.failure_said = true;
    }
    plan.remove = bound.iter().copied().filter(|b| !plan.wanted.iter().any(|(w, _)| w == b)).collect();
    plan.insert = plan.wanted.iter().map(|(w, _)| *w).filter(|w| !bound.contains(w)).collect();
    let on = !plan.wanted.is_empty();
    if on != log.on {
        plan.lines.push(if on { LightingLine::On } else { LightingLine::Off });
        log.on = on;
    }
    plan
}

#[cfg(test)]
fn lighting_plan(cams: &[(Entity, AmbientOcclusion)], bound: &[Entity], hook: HookState, log: &mut LightingLog) -> LightingPlan {
    lighting_plan_with(cams, bound, hook, None, log)
}

/// FSR's input and its opaque copy: the HDR format FSR requires (fsr.rs `prepare`).
const BEFORE_FSR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// How open a texel is, and its distance (the apply pass weighs texels by it).
const OCCLUSION_FORMAT: TextureFormat = TextureFormat::Rg16Float;

/// Half-res AO texture format: `Rgba16Float` under Physical lighting (adds `.b` macro
/// sky-visibility and `.a` screen-space sun contact shadow); `Rg16Float` otherwise.
fn occlusion_format() -> TextureFormat {
    if nvf_assets::authored::physical_pbr() {
        TextureFormat::Rgba16Float
    } else {
        OCCLUSION_FORMAT
    }
}

/// The resolved depth's format: the prepass's (Bevy's `CORE_3D_DEPTH_FORMAT`), so a sample
/// is kept bit for bit and the single-sampled pipelines read it as they read an unsampled
/// prepass.
const RESOLVED_DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;

/// Depth pyramid format [engineering choice, #5170: 32-bit float keeps full reverse-Z depth
/// precision across pyramid mips without 16-bit quantisation bands].
const PYRAMID_FORMAT: TextureFormat = TextureFormat::R32Float;

/// Maximum mip levels in the depth pyramid: half (mip 0), quarter (mip 1), eighth (mip 2)
/// [engineering choice, #5170].
const PYRAMID_MAX_MIPS: u32 = 3;

fn init_pipelines(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>) {
    let occlusion_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "ssao_occlusion_layout",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::FRAGMENT,
                (
                    (0, depth),
                    (1, uniform_buffer::<AmbientOcclusion>(true)),
                    (5, texture_2d(TextureSampleType::Float { filterable: false })),
                ),
            ),
        )
    };
    let downsample0_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "ssao_downsample0_layout",
            &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (depth, uniform_buffer::<AmbientOcclusion>(true))),
        )
    };
    let downsample_mip_layout = BindGroupLayoutDescriptor::new(
        "ssao_downsample_mip_layout",
        &BindGroupLayoutEntries::with_indices(ShaderStages::FRAGMENT, ((5, texture_2d(TextureSampleType::Float { filterable: false })),)),
    );
    let apply_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "ssao_apply_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    depth,
                    uniform_buffer::<AmbientOcclusion>(true),
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                ),
            ),
        )
    };
    // The same bindings as `apply`'s, without the picture and its sampler (ssao.wesl).
    let multiply_layout = BindGroupLayoutDescriptor::new(
        "ssao_multiply_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            ((0, texture_depth_2d()), (1, uniform_buffer::<AmbientOcclusion>(true)), (4, texture_2d(TextureSampleType::Float { filterable: false }))),
        ),
    );
    // In the lighting: the same bindings as `multiply`'s, with either depth (ssao.wesl).
    let denoise_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "ssao_denoise_layout",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::FRAGMENT,
                ((0, depth), (1, uniform_buffer::<AmbientOcclusion>(true)), (4, texture_2d(TextureSampleType::Float { filterable: false }))),
            ),
        )
    };
    let denoise_bent_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "ssao_denoise_bent_layout",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::FRAGMENT,
                (
                    (0, depth),
                    (1, uniform_buffer::<AmbientOcclusion>(true)),
                    (4, texture_2d(TextureSampleType::Float { filterable: false })),
                    (6, texture_2d(TextureSampleType::Float { filterable: false })),
                ),
            ),
        )
    };
    // Under multisampling: the resolve's (the multisampled depth alone, ssao.wesl; the uniform
    // it also took went with variant `nearest` in #5170).
    let resolve_layout = BindGroupLayoutDescriptor::new(
        "ssao_resolve_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_depth_2d_multisampled(),)),
    );
    let shader = assets.load("embedded://nvforever/ssao.wesl");
    let base = |label: &'static str, entry: &'static str| RenderPipelineDescriptor {
        label: Some(label.into()),
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: shader.clone(), entry_point: Some(entry.into()), ..default() }),
        ..default()
    };
    let mut multiply_base = base("ssao_multiply_pipeline", "multiply");
    multiply_base.layout = vec![multiply_layout.clone()];
    if let Some(f) = multiply_base.fragment.as_mut() {
        // The picture times the factor; its alpha (the marks the post passes read) kept. With
        // the grey view (NVF_PLAY_DEBUG_AO) the factor replaces the colour.
        let color = if AO_DEBUG.view {
            BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::Zero, operation: BlendOperation::Add }
        } else {
            BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::Src, operation: BlendOperation::Add }
        };
        let blend = BlendState {
            color,
            alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
        };
        f.targets = vec![Some(ColorTargetState { format: BEFORE_FSR_FORMAT, blend: Some(blend), write_mask: ColorWrites::ALL })];
    }
    // The resolve writes the depth itself: no colour, every pixel written (compare Always).
    let mut resolve_base = base("ssao_resolve_depth_pipeline", "resolve_depth");
    resolve_base.layout = vec![resolve_layout.clone()];
    resolve_base.depth_stencil = Some(DepthStencilState {
        format: RESOLVED_DEPTH_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(CompareFunction::Always),
        stencil: default(),
        bias: default(),
    });
    if let Some(f) = resolve_base.fragment.as_mut() {
        f.shader_defs.push("MULTISAMPLED".into());
    }
    let mut downsample_mip_base = base("ssao_downsample_mip_pipeline", "downsample_depth_mip");
    downsample_mip_base.layout = vec![downsample_mip_layout.clone()];
    if let Some(f) = downsample_mip_base.fragment.as_mut() {
        f.targets = vec![Some(ColorTargetState { format: PYRAMID_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
    }
    let sampler = device.create_sampler(&SamplerDescriptor { mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..default() });
    commands.insert_resource(AoPipelines {
        occlusion_layouts: [occlusion_layout(false), occlusion_layout(true)],
        apply_layouts: [apply_layout(false), apply_layout(true)],
        multiply_layout,
        sampler,
        occlusion_base: base("ssao_occlusion_pipeline", "occlusion"),
        apply_base: base("ssao_apply_pipeline", "apply"),
        occlusion: HashMap::default(),
        apply: HashMap::default(),
        multiply_base,
        multiply: None,
        denoise_layouts: [denoise_layout(false), denoise_layout(true)],
        denoise_base: base("ssao_denoise_pipeline", "denoise"),
        denoise: HashMap::default(),
        denoise_wide_base: base("ssao_denoise_wide_pipeline", "denoise_wide"),
        denoise_wide: HashMap::default(),
        occlusion_bent_base: base("ssao_occlusion_bent_pipeline", "occlusion_bent"),
        occlusion_bent: HashMap::default(),
        denoise_bent_layouts: [denoise_bent_layout(false), denoise_bent_layout(true)],
        denoise_bent_base: base("ssao_denoise_bent_pipeline", "denoise_bent"),
        denoise_bent: HashMap::default(),
        denoise_wide_bent_base: base("ssao_denoise_wide_bent_pipeline", "denoise_wide_bent"),
        denoise_wide_bent: HashMap::default(),
        resolve_layout,
        resolve_base,
        resolve: None,
        downsample0_layouts: [downsample0_layout(false), downsample0_layout(true)],
        downsample0_base: base("ssao_downsample0_pipeline", "downsample_depth_0"),
        downsample0: HashMap::default(),
        downsample_mip_layout,
        downsample_mip_base,
        downsample_mip: None,
    });
}

/// A pipeline of `base` drawing into `format`, with `layout` and the `MULTISAMPLED` def for
/// a multisampled depth.
fn depth_pass_pipeline(base: &RenderPipelineDescriptor, layout: &BindGroupLayoutDescriptor, format: TextureFormat, multi: bool) -> RenderPipelineDescriptor {
    let mut d = base.clone();
    d.layout = vec![layout.clone()];
    if let Some(f) = d.fragment.as_mut() {
        f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
        if multi {
            f.shader_defs.push("MULTISAMPLED".into());
        }
    }
    d
}

/// Physical lighting MRT pipeline drawing AO (`format0`) and world-space bent normal (`format1`).
fn depth_pass_mrt_pipeline(
    base: &RenderPipelineDescriptor,
    layout: &BindGroupLayoutDescriptor,
    format0: TextureFormat,
    format1: TextureFormat,
    multi: bool,
) -> RenderPipelineDescriptor {
    let mut d = base.clone();
    d.layout = vec![layout.clone()];
    if let Some(f) = d.fragment.as_mut() {
        f.targets = vec![
            Some(ColorTargetState { format: format0, blend: None, write_mask: ColorWrites::ALL }),
            Some(ColorTargetState { format: format1, blend: None, write_mask: ColorWrites::ALL }),
        ];
        if multi {
            f.shader_defs.push("MULTISAMPLED".into());
        }
    }
    d
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<AoPipelines>,
    mut textures: ResMut<TextureCache>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut views: Query<(Entity, &ExtractedView, &Msaa, &AmbientOcclusion, Option<&mut NvfAmbientOcclusionBindings>, Option<&ExtractedCamera>)>,
    stale: Query<Entity, (With<AoView>, Without<AmbientOcclusion>)>,
    mut orphans: Query<&mut NvfAmbientOcclusionBindings, Without<AmbientOcclusion>>,
    mut gpu: ResMut<AoLightingGpu>,
    mut bg_cache: ResMut<AoBindGroupCache>,
    zero: Res<FallbackImageZero>,
    tuning: Option<Res<AoTuning>>,
    mut resolving: Local<Option<bool>>,
) {
    // The row switched off while the game runs: the view's extracted settings go, but what
    // this system and the uniform plugin put on the view stays, and the passes would go on
    // drawing with an offset into a uniform buffer nothing writes any more. The lighting's
    // part (`AoView::lighting`, its texture) goes with it; its bindings go in the extraction.
    for entity in &stale {
        commands.entity(entity).remove::<(AoView, DynamicUniformIndex<AmbientOcclusion>)>();
    }
    if !stale.is_empty() || views.is_empty() {
        bg_cache.clear();
    }
    // Bindings without settings (not met: the extraction takes both away in the same frame)
    // read the zero fallback, which is open, never a texture nothing writes.
    for mut b in &mut orphans {
        if b.texture.id() != zero.texture_view.id() {
            b.texture = zero.texture_view.clone();
        }
        if b.bent_normal.id() != zero.texture_view.id() {
            b.bent_normal = zero.texture_view.clone();
        }
    }
    for (entity, view, msaa, settings, bindings, camera) in &mut views {
        let before_fsr = settings.runs_before_fsr();
        if before_fsr && pipelines.multiply.is_none() {
            pipelines.multiply = Some(cache.queue_render_pipeline(pipelines.multiply_base.clone()));
        }
        let multi = msaa.samples() > 1;
        // Under multisampling the depth resolved once, at the prepass's size (Bevy's
        // `prepare_prepass_textures`: the camera's physical target size), and the passes read
        // that with their single-sampled pipelines.
        let resolve = match camera.and_then(|c| c.physical_target_size) {
            Some(target) if multi && *AO_RESOLVE_DEPTH => {
                let pipeline = match pipelines.resolve {
                    Some(id) => id,
                    None => {
                        let id = cache.queue_render_pipeline(pipelines.resolve_base.clone());
                        pipelines.resolve = Some(id);
                        id
                    }
                };
                let texture = textures.get(
                    &device,
                    TextureDescriptor {
                        label: Some("ssao_resolved_depth"),
                        size: Extent3d { width: target.x, height: target.y, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: TextureDimension::D2,
                        format: RESOLVED_DEPTH_FORMAT,
                        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                );
                Some(AoResolve { pipeline, texture })
            }
            _ => None,
        };
        let reads_multi = multi && resolve.is_none();
        let format = view.target_format;
        let occlusion = match pipelines.occlusion.get(&reads_multi) {
            Some(id) => *id,
            None => {
                let id = cache.queue_render_pipeline(depth_pass_pipeline(
                    &pipelines.occlusion_base,
                    &pipelines.occlusion_layouts[reads_multi as usize],
                    occlusion_format(),
                    reads_multi,
                ));
                pipelines.occlusion.insert(reads_multi, id);
                id
            }
        };
        let downsample0 = match pipelines.downsample0.get(&reads_multi) {
            Some(id) => *id,
            None => {
                let id = cache.queue_render_pipeline(depth_pass_pipeline(
                    &pipelines.downsample0_base,
                    &pipelines.downsample0_layouts[reads_multi as usize],
                    PYRAMID_FORMAT,
                    reads_multi,
                ));
                pipelines.downsample0.insert(reads_multi, id);
                id
            }
        };
        let downsample_mip = match pipelines.downsample_mip {
            Some(id) => id,
            None => {
                let id = cache.queue_render_pipeline(pipelines.downsample_mip_base.clone());
                pipelines.downsample_mip = Some(id);
                id
            }
        };
        let apply = match pipelines.apply.get(&(format, reads_multi)) {
            Some(id) => *id,
            None => {
                let id = cache.queue_render_pipeline(depth_pass_pipeline(
                    &pipelines.apply_base,
                    &pipelines.apply_layouts[reads_multi as usize],
                    format,
                    reads_multi,
                ));
                pipelines.apply.insert((format, reads_multi), id);
                id
            }
        };
        // Half resolution, rounded up (texel q stands for the picture's pixel 2q); before FSR
        // (and in the lighting under an upscaler), half its render size.
        let picture = if before_fsr { settings.area.truncate().truncate().as_uvec2() } else { view.viewport.zw() };
        let size = ((picture + UVec2::ONE) / 2).max(UVec2::ONE);
        let half = |label: &'static str| TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: occlusion_format(),
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let texture = textures.get(&device, half("ssao_openness"));
        let pyramid_mips = (size.x.max(size.y).ilog2() + 1).min(PYRAMID_MAX_MIPS);
        let pyramid = textures.get(
            &device,
            TextureDescriptor {
                label: Some("ssao_depth_pyramid"),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: pyramid_mips,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: PYRAMID_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let pyramid_views: Vec<TextureView> = AoBindGroupCache::get_or_replace(&mut bg_cache.pyramid_views, pyramid.texture.id(), || {
            (0..pyramid_mips)
                .map(|mip| {
                    pyramid.texture.create_view(&TextureViewDescriptor {
                        label: Some("ssao_depth_pyramid_mip"),
                        base_mip_level: mip,
                        mip_level_count: Some(1),
                        ..default()
                    })
                })
                .collect()
        });
        // In the lighting: the denoised texture, bound for this frame's main pass (before
        // RenderSystems::PrepareBindGroups, as bevy_pbr allows), and the uniform.
        let lighting = bindings.map(|mut b| {
            let denoise = match pipelines.denoise.get(&reads_multi) {
                Some(id) => *id,
                None => {
                    let id = cache.queue_render_pipeline(depth_pass_pipeline(
                        &pipelines.denoise_base,
                        &pipelines.denoise_layouts[reads_multi as usize],
                        occlusion_format(),
                        reads_multi,
                    ));
                    pipelines.denoise.insert(reads_multi, id);
                    id
                }
            };
            let wide = nvf_assets::authored::physical_pbr().then(|| {
                let p = &mut *pipelines;
                let id = *p.denoise_wide.entry(reads_multi).or_insert_with(|| {
                    cache.queue_render_pipeline(depth_pass_pipeline(&p.denoise_wide_base, &p.denoise_layouts[reads_multi as usize], occlusion_format(), reads_multi))
                });
                (id, textures.get(&device, half("ssao_mid")))
            });
            let bent_on = nvf_assets::authored::physical_pbr() && tuning.as_deref().map_or(true, |t| t.bent_normals);
            let physical_bent = bent_on.then(|| {
                let p = &mut *pipelines;
                let occ_id = *p.occlusion_bent.entry(reads_multi).or_insert_with(|| {
                    cache.queue_render_pipeline(depth_pass_mrt_pipeline(
                        &p.occlusion_bent_base,
                        &p.occlusion_layouts[reads_multi as usize],
                        occlusion_format(),
                        BENT_NORMAL_FORMAT,
                        reads_multi,
                    ))
                });
                let denoise_id = *p.denoise_bent.entry(reads_multi).or_insert_with(|| {
                    cache.queue_render_pipeline(depth_pass_mrt_pipeline(
                        &p.denoise_bent_base,
                        &p.denoise_bent_layouts[reads_multi as usize],
                        occlusion_format(),
                        BENT_NORMAL_FORMAT,
                        reads_multi,
                    ))
                });
                let wide_id = *p.denoise_wide_bent.entry(reads_multi).or_insert_with(|| {
                    cache.queue_render_pipeline(depth_pass_mrt_pipeline(
                        &p.denoise_wide_bent_base,
                        &p.denoise_bent_layouts[reads_multi as usize],
                        occlusion_format(),
                        BENT_NORMAL_FORMAT,
                        reads_multi,
                    ))
                });
                let bent_desc = |label: &'static str| TextureDescriptor {
                    label: Some(label),
                    size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: BENT_NORMAL_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                };
                AoPhysicalBent {
                    occlusion: occ_id,
                    denoise: denoise_id,
                    denoise_wide: wide_id,
                    raw: textures.get(&device, bent_desc("ssao_bent_raw")),
                    mid: textures.get(&device, bent_desc("ssao_bent_mid")),
                    denoised: textures.get(&device, bent_desc("ssao_bent_denoised")),
                }
            });
            let denoised = textures.get(&device, half("ssao_denoised"));
            if b.texture.id() != denoised.default_view.id() {
                b.texture = denoised.default_view.clone();
            }
            let bent_view = physical_bent.as_ref().map_or(&zero.texture_view, |pb| &pb.denoised.default_view);
            if b.bent_normal.id() != bent_view.id() {
                b.bent_normal = bent_view.clone();
            }
            let uniform = AO_DEBUG.lighting_uniform_with(settings, tuning.as_deref());
            let gpu = &mut *gpu;
            let stale_uniform = gpu.written != Some(uniform);
            match gpu.buffer.as_mut() {
                Some(buffer) if stale_uniform => {
                    buffer.set(uniform);
                    buffer.write_buffer(&device, &queue);
                    gpu.written = Some(uniform);
                }
                _ => {}
            }
            AoLighting { denoise, wide, physical_bent, denoised }
        });
        // Said once per change: whether the passes read the depth resolved to one sample.
        if multi && *resolving != Some(resolve.is_some()) {
            if resolve.is_some() {
                info!("ambient occlusion: the multisampled depth resolved once to one sample for the passes");
            } else {
                let why = if *AO_RESOLVE_DEPTH { " (the view has no target size yet)" } else { " (NVF_AO_RESOLVE_DEPTH=0)" };
                info!("ambient occlusion: the passes read the multisampled depth{why}");
            }
            *resolving = Some(resolve.is_some());
        }
        commands.entity(entity).insert(AoView {
            occlusion,
            apply,
            downsample0,
            downsample_mip,
            multi,
            resolve,
            format,
            texture,
            pyramid,
            pyramid_views,
            reads_pyramid: settings.reads_pyramid(),
            before_fsr,
            lighting,
        });
    }
}

/// Whether a pipeline built for `format` may draw into the view's picture now. In the
/// frame the view turns HDR or back (the light glow switched, `graphics.rs`) the view's
/// format and its main texture can disagree for a frame; a pipeline set on a pass of
/// the other format is a validation error that ends the run, so the pass is skipped.
pub(crate) fn format_matches(target: &ViewTarget, format: TextureFormat) -> bool {
    target.main_texture_format() == format
}

/// Whether the view's depth prepass texture is multisampled this frame. Read from the
/// texture itself: in the frame the multisampling changes (temporal anti-aliasing switched
/// on or off, `graphics.rs`) the view's `Msaa` and its prepass texture may disagree, and a
/// pass bound to the other kind of texture is a validation error that ends the run.
pub(crate) fn depth_multisampled(prepass: &ViewPrepassTextures) -> Option<bool> {
    prepass.depth.as_ref().map(|d| d.texture.texture.sample_count() > 1)
}

/// The depth the passes read this frame, `None` when they cannot run: the prepass's own, or,
/// while the view resolves it ([`AoView::resolve`]), the prepass's multisampled depth
/// resolved here to one sample, sample 0 as every pass read it (ssao.wesl `resolve_depth`).
/// The passes then read single-sampled texels close together in memory instead of sample 0
/// of the multisampled texture at each of their 26 reads a half-resolution texel (counted
/// before #5170's depth pyramid took the outer steps; docs/design/frame-rate-audit.md §9: 0.3
/// of AO's 0.6 ms at 1440p 4x) [engineering choice]. Checked against the prepass texture
/// itself: in the frame the multisampling or the window's size changes the view's settings
/// and its textures can disagree.
fn resolve_depth<'a>(
    ctx: &mut RenderContext,
    device: &RenderDevice,
    pipelines: &AoPipelines,
    cache: &PipelineCache,
    ao: &'a AoView,
    prepass: &'a ViewPrepassTextures,
) -> Option<&'a TextureView> {
    let Some(resolve) = ao.resolve.as_ref() else {
        return prepass.depth_only_view().filter(|_| depth_multisampled(prepass) == Some(ao.multi));
    };
    let source = prepass.depth.as_ref()?;
    if source.texture.texture.sample_count() <= 1 || source.texture.texture.size() != resolve.texture.texture.size() {
        return None;
    }
    let depth = prepass.depth_only_view()?;
    let pipeline = cache.get_render_pipeline(resolve.pipeline)?;
    let layout = cache.get_bind_group_layout(&pipelines.resolve_layout);
    let bind_group = device.create_bind_group("ssao_resolve_bind_group", &layout, &BindGroupEntries::sequential((depth,)));
    let ops = overwrite_ops();
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_resolve_depth_pass"),
        color_attachments: &[],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment { view: &resolve.texture.default_view, depth_ops: Some(ops), stencil_ops: None }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    Some(&resolve.texture.default_view)
}

/// The depth pyramid's two pipelines ([`build_depth_pyramid`]) when the occlusion reads the
/// pyramid this frame: `Some(None)` when it does not (an upscaler's expanded depth), so the
/// passes do not wait for pipelines they will not use; `None` while they still compile.
fn pyramid_pipelines<'a>(cache: &'a PipelineCache, ao: &AoView) -> Option<Option<(&'a RenderPipeline, &'a RenderPipeline)>> {
    if !ao.reads_pyramid {
        return Some(None);
    }
    Some(Some((cache.get_render_pipeline(ao.downsample0)?, cache.get_render_pipeline(ao.downsample_mip)?)))
}

/// Build the half/quarter/eighth-resolution `R32Float` reverse-Z depth pyramid
/// (`downsample_depth_0` + `downsample_depth_mip`) so outer GTAO horizon steps stay
/// cache-friendly without dilating thin foliage. Nothing is drawn while the occlusion pass
/// does not read the pyramid ([`AoView::reads_pyramid`]: an upscaler's expanded depth,
/// `NVF_AO_BEFORE_FSR=0`); the pyramid's texture stays bound at binding 5 of the occlusion's
/// bind group, so its layout is met, but no texel of it is read.
#[allow(clippy::too_many_arguments)]
fn build_depth_pyramid(
    ctx: &mut RenderContext,
    device: &RenderDevice,
    pipelines: &AoPipelines,
    cache: &PipelineCache,
    downsample: Option<(&RenderPipeline, &RenderPipeline)>,
    depth: &TextureView,
    binding: BindingResource<'_>,
    index: u32,
    ao: &AoView,
    reads_multi: bool,
    mut cached_ds0: Option<(&mut AoBindGroupCache, bevy::render::render_resource::BufferId)>,
) {
    let Some((downsample0, downsample_mip)) = downsample.filter(|_| ao.reads_pyramid) else { return };
    let Some(mip0_view) = ao.pyramid_views.first() else { return };
    let ds0_layout = cache.get_bind_group_layout(&pipelines.downsample0_layouts[reads_multi as usize]);
    let ds0_bg = match cached_ds0.as_mut() {
        Some((bg_cache, buf_id)) => AoBindGroupCache::get_or_replace(&mut bg_cache.downsample0, (depth.id(), *buf_id, reads_multi), || {
            device.create_bind_group("ssao_downsample0_bind_group", &ds0_layout, &BindGroupEntries::sequential((depth, binding.clone())))
        }),
        None => device.create_bind_group("ssao_downsample0_bind_group", &ds0_layout, &BindGroupEntries::sequential((depth, binding))),
    };
    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssao_downsample_depth_0_pass"),
            color_attachments: &[Some(RenderPassColorAttachment { view: mip0_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(downsample0);
        pass.set_bind_group(0, &ds0_bg, &[index]);
        pass.draw(0..3, 0..1);
    }
    if ao.pyramid_views.len() <= 1 {
        return;
    }
    let mip_layout = cache.get_bind_group_layout(&pipelines.downsample_mip_layout);
    let cached_mip_bgs = cached_ds0.map(|(bg_cache, _)| {
        AoBindGroupCache::get_or_replace(&mut bg_cache.downsample_mip, ao.pyramid.texture.id(), || {
            (1..ao.pyramid_views.len())
                .map(|mip| {
                    device.create_bind_group(
                        "ssao_downsample_mip_bind_group",
                        &mip_layout,
                        &BindGroupEntries::with_indices(((5, &ao.pyramid_views[mip - 1]),)),
                    )
                })
                .collect()
        })
    });
    for mip in 1..ao.pyramid_views.len() {
        let dst_view = &ao.pyramid_views[mip];
        let bg = match cached_mip_bgs.as_ref() {
            Some(bgs) => bgs[mip - 1].clone(),
            None => device.create_bind_group(
                "ssao_downsample_mip_bind_group",
                &mip_layout,
                &BindGroupEntries::with_indices(((5, &ao.pyramid_views[mip - 1]),)),
            ),
        };
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssao_downsample_depth_mip_pass"),
            color_attachments: &[Some(RenderPassColorAttachment { view: dst_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(downsample_mip);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The occlusion into the view's texture.
#[allow(clippy::too_many_arguments)]
fn occlusion_pass(
    ctx: &mut RenderContext,
    device: &RenderDevice,
    layout: &BindGroupLayout,
    pipeline: &RenderPipeline,
    depth: &TextureView,
    binding: BindingResource<'_>,
    index: u32,
    ao: &AoView,
) {
    let bind_group = device.create_bind_group(
        "ssao_occlusion_bind_group",
        layout,
        &BindGroupEntries::with_indices(((0, depth), (1, binding), (5, &ao.pyramid.default_view))),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_occlusion_pass"),
        color_attachments: &[Some(RenderPassColorAttachment { view: &ao.texture.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[index]);
    pass.draw(0..3, 0..1);
}

/// While a temporal upscaler upscales: the occlusion worked out at its render size from the
/// depth as drawn (before the common passes expand it) and multiplied into the render-size
/// rectangle of the HDR picture the upscaler reads, and, under FSR, of FSR's opaque copy, so
/// its masks compare the two as before. The upscaler then accumulates it with everything
/// else: the occlusion is jittered with the scene and smoothed by it, at about half the cost
/// of the pass at the display size (FSR Quality: the render size has 0.44 of the pixels). It
/// darkens the HDR light before tonemapping, so bright surfaces lose less than when it is
/// multiplied into the tonemapped picture. Runs before every upscaler's pass
/// (`fsr::fsr_pass`, `dlss::dlss_pass`).
#[allow(clippy::type_complexity)]
pub(crate) fn ao_before_fsr(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<AmbientOcclusion>, &AoView, &ViewPrepassTextures, &crate::upscaler::prep::PreparedUpscale, Option<&crate::fsr::PreparedFsr>)>,
    pipelines: Res<AoPipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<AmbientOcclusion>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, index, ao, prepass, prepared, fsr) = view.into_inner();
    // In the lighting the factor is on the ambient light already ([`ao_lighting_pass`]).
    if ao.lighting.is_some() || !ao.before_fsr || depth_multisampled(prepass) != Some(false) || !format_matches(target, BEFORE_FSR_FORMAT) {
        return;
    }
    let Some(depth) = prepass.depth_only_view() else { return };
    let Some(multiply) = pipelines.multiply.and_then(|id| cache.get_render_pipeline(id)) else { return };
    let Some(occlusion) = cache.get_render_pipeline(ao.occlusion) else { return };
    let Some(downsample) = pyramid_pipelines(&cache, ao) else { return };
    let Some(binding) = uniforms.uniforms().binding() else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_ambient_occlusion");
    build_depth_pyramid(&mut ctx, &device, &pipelines, &cache, downsample, depth, binding.clone(), index.index(), ao, false, None);
    let layout = cache.get_bind_group_layout(&pipelines.occlusion_layouts[0]);
    occlusion_pass(&mut ctx, &device, &layout, occlusion, depth, binding.clone(), index.index(), ao);
    let layout = cache.get_bind_group_layout(&pipelines.multiply_layout);
    let bind_group = device.create_bind_group("ssao_multiply_bind_group", &layout, &BindGroupEntries::with_indices(((0, depth), (1, binding), (4, &ao.texture.default_view))));
    // FSR's opaque copy, only where FSR draws: DLSS has none.
    let opaque = fsr.map(|fsr| fsr.opaque().create_view(&default()));
    let picture: &wgpu::TextureView = target.main_texture_view();
    let size = prepared.render_size.as_vec2();
    // Loaded, not cleared (wgpu's default operations clear): the blend multiplies what is there.
    let ops = Operations { load: LoadOp::Load, store: StoreOp::Store };
    let targets = std::iter::once(("ssao_multiply_picture", picture)).chain(opaque.as_ref().map(|opaque| ("ssao_multiply_fsr_opaque", opaque)));
    for (label, view) in targets {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(0.0, 0.0, size.x, size.y, 0.0, 1.0);
        pass.set_pipeline(multiply);
        pass.set_bind_group(0, &bind_group, &[index.index()]);
        pass.draw(0..3, 0..1);
    }
    span.end(ctx.command_encoder());
}

/// The occlusion into the view's texture, then the picture multiplied by it.
#[allow(clippy::type_complexity)]
pub(crate) fn ao_pass(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<AmbientOcclusion>, &AoView, &ViewPrepassTextures, Has<crate::upscaler::prep::PreparedUpscale>)>,
    pipelines: Res<AoPipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<AmbientOcclusion>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, index, ao, prepass, upscaled) = view.into_inner();
    // Applied before the upscaler already ([`ao_before_fsr`]), or in the lighting
    // ([`ao_lighting_pass`]).
    if (ao.before_fsr && upscaled) || ao.lighting.is_some() {
        return;
    }
    if !format_matches(target, ao.format) {
        return;
    }
    let (Some(occlusion), Some(apply), Some(downsample)) = (
        cache.get_render_pipeline(ao.occlusion),
        cache.get_render_pipeline(ao.apply),
        pyramid_pipelines(&cache, ao),
    ) else {
        return;
    };
    let Some(binding) = uniforms.uniforms().binding() else { return };
    // GPU time of the pass (recorded with --log-frame-times, graphics.rs).
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_ambient_occlusion");
    let Some(depth) = resolve_depth(&mut ctx, &device, &pipelines, &cache, ao, prepass) else {
        span.end(ctx.command_encoder());
        return;
    };
    let reads_multi = ao.reads_multi();
    build_depth_pyramid(&mut ctx, &device, &pipelines, &cache, downsample, depth, binding.clone(), index.index(), ao, reads_multi, None);
    let layout = cache.get_bind_group_layout(&pipelines.occlusion_layouts[reads_multi as usize]);
    occlusion_pass(&mut ctx, &device, &layout, occlusion, depth, binding.clone(), index.index(), ao);
    let post = target.post_process_write();
    let layout = cache.get_bind_group_layout(&pipelines.apply_layouts[reads_multi as usize]);
    let bind_group = device.create_bind_group(
        "ssao_apply_bind_group",
        &layout,
        &BindGroupEntries::sequential((depth, binding, post.source, &pipelines.sampler, &ao.texture.default_view)),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_apply_pass"),
        color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(apply);
    pass.set_bind_group(0, &bind_group, &[index.index()]);
    pass.draw(0..3, 0..1);
    drop(pass);
    span.end(ctx.command_encoder());
}

/// Single-slot per-pass bind group cache for [`ao_lighting_pass`]: replaces the previous
/// entry immediately when a texture view or uniform buffer changes (resize, MSAA/upscaler
/// toggle), and clears inactive slots (`resolve` when MSAA turns off, all slots when lighting
/// AO disables or is not ready) so dead full-resolution MSAA depth textures are never pinned
/// in VRAM.
type DenoiseBgKey = (
    bevy::render::render_resource::TextureViewId,
    bevy::render::render_resource::BufferId,
    bevy::render::render_resource::TextureViewId,
    Option<bevy::render::render_resource::TextureViewId>,
    bool,
);

#[derive(Resource, Default)]
pub(crate) struct AoBindGroupCache {
    resolve: Option<(bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BindGroup)>,
    downsample0: Option<((bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BufferId, bool), bevy::render::render_resource::BindGroup)>,
    downsample_mip: Option<(bevy::render::render_resource::TextureId, Vec<bevy::render::render_resource::BindGroup>)>,
    pyramid_views: Option<(bevy::render::render_resource::TextureId, Vec<TextureView>)>,
    occlusion: Option<(
        (bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BufferId, bevy::render::render_resource::TextureViewId, bool),
        bevy::render::render_resource::BindGroup,
    )>,
    denoise: Option<(DenoiseBgKey, bevy::render::render_resource::BindGroup)>,
    /// The wide stage's (#4287, under Physical lighting): the first stage's output in place of the occlusion.
    denoise_wide: Option<(DenoiseBgKey, bevy::render::render_resource::BindGroup)>,
}

impl AoBindGroupCache {
    fn get_or_replace<K: PartialEq, V: Clone>(slot: &mut Option<(K, V)>, key: K, create: impl FnOnce() -> V) -> V {
        if let Some((cached_key, val)) = slot.as_ref() {
            if *cached_key == key {
                return val.clone();
            }
        }
        let val = create();
        *slot = Some((key, val.clone()));
        val
    }

    fn clear(&mut self) {
        self.clear_lighting();
        self.pyramid_views = None;
    }

    /// The lighting passes' slots only. The pyramid's mip views stay: `prepare` makes them
    /// for the picture placement's passes too, so clearing them while those run would
    /// rebuild them every frame.
    fn clear_lighting(&mut self) {
        self.resolve = None;
        self.downsample0 = None;
        self.downsample_mip = None;
        self.occlusion = None;
        self.denoise = None;
        self.denoise_wide = None;
    }
}

/// In the lighting: between the depth prepass and the main pass, the depth pyramid (#5170),
/// the occlusion into the view's texture, then the denoised factor per half-resolution texel
/// with its distance (ssao.wesl `denoise`) into the texture the view's mesh bind group holds
/// at binding 44. Every frame the view is in the lighting that texture is written whole: by
/// the passes, or, when they cannot run (a pipeline still compiling, the depth's sample count
/// changing for a frame, no uniform), cleared to open, so the main pass never reads a stale
/// or undefined texture. The settings' uniform offset and the prepass textures are optional
/// here for that reason: the view is never left out of this system while its bindings point
/// at the texture.
#[allow(clippy::type_complexity)]
pub(crate) fn ao_lighting_pass(
    view: ViewQuery<(&AoView, Option<&DynamicUniformIndex<AmbientOcclusion>>, Option<&ViewPrepassTextures>)>,
    pipelines: Res<AoPipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<AmbientOcclusion>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
    mut bg_cache: ResMut<AoBindGroupCache>,
) {
    let (ao, index, prepass) = view.into_inner();
    let Some(lighting) = ao.lighting.as_ref() else {
        bg_cache.clear_lighting();
        return;
    };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_ambient_occlusion");
    // The second, wide stage only under Physical lighting, whose sky visibility and contact
    // shadow it smooths; otherwise the first stage writes the denoised texture itself and the
    // occlusion costs what it did before the two stages (#4287).
    let ready = prepass.and_then(|p| {
        let bent_ready = match &lighting.physical_bent {
            Some(pb) => Some((
                cache.get_render_pipeline(pb.occlusion)?,
                cache.get_render_pipeline(pb.denoise)?,
                cache.get_render_pipeline(pb.denoise_wide)?,
                pb,
            )),
            None => None,
        };
        Some((
            p,
            cache.get_render_pipeline(ao.occlusion)?,
            cache.get_render_pipeline(lighting.denoise)?,
            match &lighting.wide {
                Some((id, mid)) => Some((cache.get_render_pipeline(*id)?, mid)),
                None => None,
            },
            bent_ready,
            pyramid_pipelines(&cache, ao)?,
            uniforms.uniforms().binding()?,
            uniforms.uniforms().buffer()?.id(),
            index?.index(),
        ))
    });
    let ready = ready.and_then(|(p, occlusion, denoise, denoise_wide, bent_ready, downsample, binding, buf_id, index)| {
        let depth = if let Some(resolve) = ao.resolve.as_ref() {
            let source = p.depth.as_ref()?;
            if source.texture.texture.sample_count() <= 1 || source.texture.texture.size() != resolve.texture.texture.size() {
                return None;
            }
            let src_depth = p.depth_only_view()?;
            let pipeline = cache.get_render_pipeline(resolve.pipeline)?;
            let layout = cache.get_bind_group_layout(&pipelines.resolve_layout);
            let bind_group = AoBindGroupCache::get_or_replace(&mut bg_cache.resolve, src_depth.id(), || {
                device.create_bind_group("ssao_resolve_bind_group", &layout, &BindGroupEntries::sequential((src_depth,)))
            });
            let ops = overwrite_ops();
            let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("ssao_resolve_depth_pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment { view: &resolve.texture.default_view, depth_ops: Some(ops), stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            &resolve.texture.default_view
        } else {
            bg_cache.resolve = None;
            p.depth_only_view().filter(|_| depth_multisampled(p) == Some(ao.multi))?
        };
        Some((depth, occlusion, denoise, denoise_wide, bent_ready, downsample, binding, buf_id, index))
    });
    let Some((depth, occlusion, denoise, denoise_wide, bent_ready, downsample, binding, buf_id, index)) = ready else {
        bg_cache.clear();
        clear_open(&mut ctx, &lighting.denoised, lighting.physical_bent.as_ref().map(|pb| &pb.denoised));
        span.end(ctx.command_encoder());
        return;
    };
    let reads_multi = ao.reads_multi();
    build_depth_pyramid(
        &mut ctx,
        &device,
        &pipelines,
        &cache,
        downsample,
        depth,
        binding.clone(),
        index,
        ao,
        reads_multi,
        Some((&mut bg_cache, buf_id)),
    );
    let occ_layout = cache.get_bind_group_layout(&pipelines.occlusion_layouts[reads_multi as usize]);
    let occ_bg = AoBindGroupCache::get_or_replace(
        &mut bg_cache.occlusion,
        (depth.id(), buf_id, ao.pyramid.default_view.id(), reads_multi),
        || {
            device.create_bind_group(
                "ssao_occlusion_bind_group",
                &occ_layout,
                &BindGroupEntries::with_indices(((0, depth), (1, binding.clone()), (5, &ao.pyramid.default_view))),
            )
        },
    );
    if let (Some((occ_bent, denoise_bent, wide_bent, pb)), Some((_, mid))) = (bent_ready, denoise_wide) {
        {
            let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("ssao_occlusion_bent_pass"),
                color_attachments: &[
                    Some(RenderPassColorAttachment { view: &ao.texture.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                    Some(RenderPassColorAttachment { view: &pb.raw.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(occ_bent);
            pass.set_bind_group(0, &occ_bg, &[index]);
            pass.draw(0..3, 0..1);
        }
        let bent_layout = cache.get_bind_group_layout(&pipelines.denoise_bent_layouts[reads_multi as usize]);
        let bind_group = AoBindGroupCache::get_or_replace(
            &mut bg_cache.denoise,
            (depth.id(), buf_id, ao.texture.default_view.id(), Some(pb.raw.default_view.id()), reads_multi),
            || {
                device.create_bind_group(
                    "ssao_denoise_bent_bind_group",
                    &bent_layout,
                    &BindGroupEntries::with_indices(((0, depth), (1, binding.clone()), (4, &ao.texture.default_view), (6, &pb.raw.default_view))),
                )
            },
        );
        {
            let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("ssao_denoise_bent_pass"),
                color_attachments: &[
                    Some(RenderPassColorAttachment { view: &mid.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                    Some(RenderPassColorAttachment { view: &pb.mid.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(denoise_bent);
            pass.set_bind_group(0, &bind_group, &[index]);
            pass.draw(0..3, 0..1);
        }
        let wide_group = AoBindGroupCache::get_or_replace(
            &mut bg_cache.denoise_wide,
            (depth.id(), buf_id, mid.default_view.id(), Some(pb.mid.default_view.id()), reads_multi),
            || {
                device.create_bind_group(
                    "ssao_denoise_wide_bent_bind_group",
                    &bent_layout,
                    &BindGroupEntries::with_indices(((0, depth), (1, binding), (4, &mid.default_view), (6, &pb.mid.default_view))),
                )
            },
        );
        {
            let mut wide_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("ssao_denoise_wide_bent_pass"),
                color_attachments: &[
                    Some(RenderPassColorAttachment { view: &lighting.denoised.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                    Some(RenderPassColorAttachment { view: &pb.denoised.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() }),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            wide_pass.set_pipeline(wide_bent);
            wide_pass.set_bind_group(0, &wide_group, &[index]);
            wide_pass.draw(0..3, 0..1);
        }
        span.end(ctx.command_encoder());
        return;
    }
    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssao_occlusion_pass"),
            color_attachments: &[Some(RenderPassColorAttachment { view: &ao.texture.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(occlusion);
        pass.set_bind_group(0, &occ_bg, &[index]);
        pass.draw(0..3, 0..1);
    }
    let layout = cache.get_bind_group_layout(&pipelines.denoise_layouts[reads_multi as usize]);
    let bind_group = AoBindGroupCache::get_or_replace(
        &mut bg_cache.denoise,
        (depth.id(), buf_id, ao.texture.default_view.id(), None, reads_multi),
        || device.create_bind_group("ssao_denoise_bind_group", &layout, &BindGroupEntries::with_indices(((0, depth), (1, binding.clone()), (4, &ao.texture.default_view)))),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_denoise_pass"),
        color_attachments: &[Some(RenderPassColorAttachment { view: denoise_wide.map_or(&lighting.denoised.default_view, |(_, mid)| &mid.default_view), depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(denoise);
    pass.set_bind_group(0, &bind_group, &[index]);
    pass.draw(0..3, 0..1);
    drop(pass);

    let Some((denoise_wide, mid)) = denoise_wide else {
        bg_cache.denoise_wide = None;
        span.end(ctx.command_encoder());
        return;
    };
    let wide_group = AoBindGroupCache::get_or_replace(
        &mut bg_cache.denoise_wide,
        (depth.id(), buf_id, mid.default_view.id(), None, reads_multi),
        || device.create_bind_group("ssao_denoise_wide_bind_group", &layout, &BindGroupEntries::with_indices(((0, depth), (1, binding), (4, &mid.default_view)))),
    );
    let mut wide_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_denoise_wide_pass"),
        // Every texel written (ssao.wesl `denoise_wide` returns a value on every path, no
        // discard, no blend): nothing to load (#5170).
        color_attachments: &[Some(RenderPassColorAttachment { view: &lighting.denoised.default_view, depth_slice: None, resolve_target: None, ops: overwrite_ops() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    wide_pass.set_pipeline(denoise_wide);
    wide_pass.set_bind_group(0, &wide_group, &[index]);
    wide_pass.draw(0..3, 0..1);
    drop(wide_pass);
    span.end(ctx.command_encoder());
}

/// The denoised texture cleared to open ([`OPEN_TEXEL`]), plus the bent-normal target when present.
fn clear_open(ctx: &mut RenderContext, texture: &CachedTexture, bent: Option<&CachedTexture>) {
    let ops = Operations { load: LoadOp::Clear(OPEN_TEXEL), store: StoreOp::Store };
    let pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssao_denoised_clear"),
        color_attachments: &[Some(RenderPassColorAttachment { view: &texture.default_view, depth_slice: None, resolve_target: None, ops })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    drop(pass);
    if let Some(bent) = bent {
        let bent_ops = Operations { load: LoadOp::Clear(ZERO_BENT), store: StoreOp::Store };
        let pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssao_bent_denoised_clear"),
            color_attachments: &[Some(RenderPassColorAttachment { view: &bent.default_view, depth_slice: None, resolve_target: None, ops: bent_ops })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        drop(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ssao.wesl as the game's WESL loader would hand it to naga for one value of the
    /// `MULTISAMPLED` condition: the import replaced by a stand-in of the same signature
    /// (Bevy's fullscreen vertex output) and nvf_assets' `FIRST_PERSON_DEPTH_SHARE` given its
    /// value, the conditional bindings resolved.
    fn resolved_shader(multisampled: bool) -> String {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        let mut out = format!(
            "struct FullscreenVertexOutput {{ @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>, }};\nconst FIRST_PERSON_DEPTH_SHARE: f32 = {:?};\n",
            nvf_assets::nif_material::FIRST_PERSON_DEPTH_SHARE
        );
        for line in source.lines() {
            if line.starts_with("import ") {
                continue;
            }
            let line = if let Some(rest) = line.strip_prefix("@if(MULTISAMPLED) ") {
                if !multisampled {
                    continue;
                }
                rest
            } else if let Some(rest) = line.strip_prefix("@if(!MULTISAMPLED) ") {
                if multisampled {
                    continue;
                }
                rest
            } else {
                line
            };
            assert!(line.trim_start().starts_with("//") || !line.contains("@if"), "a condition the test does not resolve: {line}");
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    #[test]
    fn the_shader_is_valid_wgsl_with_either_depth() {
        use wgpu::naga;
        for multisampled in [false, true] {
            let source = resolved_shader(multisampled);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("multisampled {multisampled}: {}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
                .validate(&module)
                .unwrap_or_else(|e| panic!("multisampled {multisampled}: {e:?}"));
            for entry in [
                "downsample_depth_0",
                "downsample_depth_mip",
                "occlusion",
                "occlusion_bent",
                "apply",
                "multiply",
                "denoise",
                "denoise_bent",
                "denoise_wide",
                "denoise_wide_bent",
                "resolve_depth",
            ] {
                assert!(module.entry_points.iter().any(|e| e.name == entry), "entry point {entry}");
            }
        }
    }

    #[test]
    fn the_shader_declares_what_the_rust_side_mirrors() {
        let source = include_str!("ssao.wesl");
        for line in [format!("const SLICES: i32 = {GTAO_SLICES};"), format!("const STEPS: i32 = {GTAO_STEPS};")] {
            assert!(source.contains(&line), "ssao.wesl must declare `{line}` (ssao.rs mirrors it)");
        }
        // The uniform's ten fields in the order of the Rust struct.
        let fields = [
            "params: vec4<f32>,",
            "proj: vec4<f32>,",
            "render_scale: vec4<f32>,",
            "area: vec4<f32>,",
            "mode: vec4<f32>,",
            "variant: vec4<f32>,",
            "up_view: vec4<f32>,",
            "sun_view: vec4<f32>,",
            "cam_right_world: vec4<f32>,",
            "cam_up_world: vec4<f32>,",
        ];
        let at: Vec<usize> = fields.iter().map(|f| source.find(f).unwrap_or_else(|| panic!("{f}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "the uniform's fields in the Rust order");
        assert_eq!(<AmbientOcclusion as ShaderType>::min_size().get(), 10 * 16, "ten vec4 fields, nothing else");
        // The variant flags.
        for line in [format!("const VARIANT_SOFT: u32 = {VARIANT_SOFT}u;"), format!("const VARIANT_THIN: u32 = {VARIANT_THIN}u;")] {
            assert!(source.contains(&line), "ssao.wesl must declare `{line}` (ssao.rs mirrors it)");
        }
    }

    #[test]
    fn the_variant_aid_takes_names_joined_by_plus() {
        for off in [None, Some(""), Some("0"), Some("off"), Some(" None ")] {
            assert_eq!(AoVariant::parse(off), Ok(AoVariant::default()), "{off:?}");
        }
        let one = |name: &str| AoVariant::parse(Some(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(one("slices3"), AoVariant { slices: Some(3), ..AoVariant::default() });
        assert_eq!(one("slices4"), AoVariant { slices: Some(4), ..AoVariant::default() });
        assert_eq!(one("steps8"), AoVariant { steps: Some(8), ..AoVariant::default() });
        assert_eq!(one("soft"), AoVariant { soft: true, ..AoVariant::default() });
        assert_eq!(one("thin"), AoVariant { thin: true, ..AoVariant::default() });
        let all = AoVariant { slices: Some(4), steps: Some(8), soft: true, thin: true };
        assert_eq!(one(" Thin + SOFT+steps8+slices4 "), all);
        // Each name written back as it is taken, in one order.
        for name in AoVariant::NAMES {
            assert_eq!(one(name).name(), name);
        }
        assert_eq!(all.name(), "slices4+steps8+soft+thin");
        assert_eq!(one("thin+slices3").name(), "slices3+thin");
        for bad in ["slices5", "slices3+slices4", "wide", "wide6", "soft+soft", "nearest", "thin+", "+thin", "thin slices3", "old"] {
            assert_eq!(AoVariant::parse(Some(bad)), Err(bad.to_string()), "{bad}");
        }
    }

    #[test]
    fn the_variant_aid_tells_unset_from_none() {
        // Unset or empty: the placement's default; `none` (`0`, `off`): the plain estimate.
        for unset in [None, Some(""), Some("  ")] {
            assert_eq!(AoVariant::parse_aid(unset), Ok(None), "{unset:?}");
        }
        for none in ["none", "0", "off", " None "] {
            assert_eq!(AoVariant::parse_aid(Some(none)), Ok(Some(AoVariant::default())), "{none}");
        }
        assert_eq!(AoVariant::parse_aid(Some("thin+soft")), Ok(Some(LIGHTING_VARIANT)));
        assert_eq!(AoVariant::parse_aid(Some("thick")), Err("thick".to_string()));
        assert_eq!(LIGHTING_VARIANT.name(), "soft+thin");
    }

    #[test]
    fn the_variant_reaches_the_uniform_and_the_log_line() {
        // On the picture with none set: the uniform's variant all 0 (the shader's own SLICES,
        // STEPS, no flags) and stage one's log line.
        let post = AoDebug { post: true, ..AoDebug::default() };
        let shipped = AmbientOcclusion::with_debug(post, false);
        assert_eq!(shipped.variant, Vec4::ZERO);
        // In the lighting with none set: thin and soft.
        let lighting = AmbientOcclusion::with_debug(AoDebug::default(), true);
        assert_eq!(lighting.variant, Vec4::new(0.0, 0.0, (VARIANT_THIN | VARIANT_SOFT) as f32, 0.0));
        let with = |variant: &str| AoDebug { variant: AoVariant::parse_aid(Some(variant)).unwrap(), ..post };
        let picture = |d: AoDebug| AmbientOcclusion::with_debug(d, false);
        assert_eq!(picture(with("slices3")).variant, Vec4::new(3.0, 0.0, 0.0, 0.0));
        assert_eq!(picture(with("slices4+steps8")).variant, Vec4::new(4.0, 8.0, 0.0, 0.0));
        assert_eq!(picture(with("thin")).variant, Vec4::new(0.0, 0.0, VARIANT_THIN as f32, 0.0));
        // `none` in the lighting: the plain estimate there too; a name: that one, not thin+soft.
        let none = AoDebug { variant: Some(AoVariant::default()), ..AoDebug::default() };
        assert_eq!(AmbientOcclusion::with_debug(none, true).variant, Vec4::ZERO);
        assert_eq!(
            AmbientOcclusion::with_debug(AoDebug { variant: Some(AoVariant::parse(Some("slices3")).unwrap()), ..AoDebug::default() }, true).variant,
            Vec4::new(3.0, 0.0, 0.0, 0.0)
        );
        // Nothing else moves with it.
        let thin = picture(with("thin"));
        assert_eq!((thin.params, thin.proj, thin.mode), (shipped.params, shipped.proj, shipped.mode));
        assert_eq!(
            with("slices4+thin").describe(false),
            "ambient occlusion: ground-truth estimate (GTAO), 4 slices x 4 steps a side at half resolution, depth-aware denoise, variant slices4+thin (NVF_PLAY_DEBUG_AO_VARIANT), on the picture (NVF_PLAY_DEBUG_AO=post)"
        );
        assert!(with("steps8").describe(false).contains("2 slices x 8 steps a side"));
        let strong = AoDebug { gtao_strength: Some(0.6), ..with("thin") };
        assert!(strong.describe(false).ends_with("denoise, variant thin (NVF_PLAY_DEBUG_AO_VARIANT), strength 0.6 (NVF_PLAY_DEBUG_AO_STRENGTH), on the picture (NVF_PLAY_DEBUG_AO=post)"));
        // The lighting's line names the remedies that run: the default without the aid's
        // name, `none` and a chosen one with it.
        assert!(AoDebug::default().describe(true).contains("depth-aware denoise, variant soft+thin, strength 0.92, in the lighting"));
        assert!(none.describe(true).contains("depth-aware denoise, variant none (NVF_PLAY_DEBUG_AO_VARIANT), strength 0.92"));
        assert!(AoDebug { variant: Some(AoVariant::default()), ..post }.describe(false).contains("denoise, variant none (NVF_PLAY_DEBUG_AO_VARIANT), on the picture"));
    }

    /// ssao.wesl `pattern`: the 4 x 4 ordered turns (0..1).
    fn pattern_turns() -> [f32; 16] {
        let b = [0.0f32, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
        b.map(|v| (v + 0.5) / 16.0)
    }

    /// ssao.wesl's slice angle: slice k of n at (k + turn) pi / n.
    fn slice_angle(k: u32, turn: f32, slices: u32) -> f32 {
        (k as f32 + turn) * std::f32::consts::PI / slices as f32
    }

    #[test]
    fn the_slices_stay_evenly_spread_for_every_count() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("var b = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);"));
        assert!(source.contains("let phi = (f32(k) + turn) * PI / f32(slices);"));
        use std::f32::consts::PI;
        for slices in [2u32, 3, 4] {
            // Over the 4 x 4 texels the denoise reads: 16 x n directions, evenly spread over
            // the half turn (a slice is a line, both sides marched), one step apart.
            let mut angles: Vec<f32> = pattern_turns().iter().flat_map(|&t| (0..slices).map(move |k| slice_angle(k, t, slices))).collect();
            angles.sort_by(f32::total_cmp);
            let step = PI / (16 * slices) as f32;
            assert!((angles[0] - step * 0.5).abs() < 1e-5, "{slices} slices: first {}", angles[0]);
            for w in angles.windows(2) {
                assert!((w[1] - w[0] - step).abs() < 1e-5, "{slices} slices: gap {}", w[1] - w[0]);
            }
            assert!(*angles.last().unwrap() < PI);
            // Within one texel the slices are a half turn / n apart.
            for t in pattern_turns() {
                for k in 1..slices {
                    assert!((slice_angle(k, t, slices) - slice_angle(k - 1, t, slices) - PI / slices as f32).abs() < 1e-5);
                }
            }
        }
    }

    /// ssao.wesl `gtao_visibility` for a pixel on an endless plane with normal `n`, seen
    /// along `v` (from the pixel to the camera), with nothing else in the way: each slice's
    /// horizons raised (or, `thin`, decayed) by samples of the plane itself on both sides at
    /// the shader's step distances with the view-ray `DEPTH_BIAS`, then the ratio of the
    /// visible arcs to the open ones. `wall` instead puts a horizon at the view vector on the
    /// side towards each slice's direction, the depth closing half of every slice there.
    #[allow(clippy::too_many_arguments)]
    fn gtao_on_plane(n: Vec3, v: Vec3, dist: f32, slices: u32, turn: f32, offset: f32, thin: bool, wall: bool) -> f32 {
        use std::f32::consts::FRAC_PI_2;
        const DEPTH_BIAS: f32 = 0.0015;
        const DEPTH_BIAS_MAX_RATIO: f32 = 0.05;
        const FALLOFF_START: f32 = 0.25;
        const THIN_DECAY: f32 = 0.25;
        let steps = 4;
        let bias = (dist * DEPTH_BIAS).min(RADIUS * DEPTH_BIAS_MAX_RATIO);
        let (mut visible, mut unblocked) = (0.0f32, 0.0f32);
        for k in 0..slices {
            let phi = slice_angle(k, turn, slices);
            let along = Vec3::new(phi.cos(), -phi.sin(), 0.0);
            let tangent = (along - v * along.dot(v)).normalize();
            let (nt, nv) = (n.dot(tangent), n.dot(v));
            let np_len = Vec2::new(nt, nv).length();
            let gamma = if np_len > 1e-6 { nt.atan2(nv) } else { 0.0 };
            let (sin_g, cos_g) = gamma.sin_cos();
            // The plane's own points in the slice: the line where the slice's plane (through
            // the pixel, spanned by v and the tangent) meets the surface.
            // (None when the surface stands across the slice: np_len is 0, the slice counts nothing.)
            let line = n.cross(v.cross(tangent)).normalize_or_zero();
            let line = if line.dot(tangent) >= 0.0 { line } else { -line };
            let (mut c_pos, mut c_neg) = (-sin_g, sin_g);
            for j in 0..steps {
                let f = (j as f32 + offset) / steps as f32;
                // A share of the radius out along the plane, as the screen's step reaches.
                let share = 0.05 + f * f * 0.9;
                let step_r = share * RADIUS;
                let weight = 1.0 - smooth(FALLOFF_START, 1.0, share * share);
                let sample = |dir_vec: Vec3, lowest: f32| -> (f32, f32) {
                    let raw_delta = dir_vec * step_r;
                    let delta = raw_delta - v * bias;
                    let cosine = delta.dot(v) / delta.length_squared().max(1e-4).sqrt();
                    let s = lowest + weight * (cosine - lowest);
                    let decay = if raw_delta.dot(v) < 0.0 { THIN_DECAY } else { THIN_DECAY * weight };
                    (s, decay)
                };
                let s_pos = sample(line, -sin_g);
                let s_neg = sample(-line, sin_g);
                let rise = |h: f32, sample: (f32, f32), lowest: f32| {
                    if !thin {
                        h.max(sample.0)
                    } else if sample.0 > h {
                        sample.0
                    } else {
                        h + (sample.0.max(lowest) - h) * sample.1
                    }
                };
                c_pos = rise(c_pos, s_pos, -sin_g);
                c_neg = rise(c_neg, s_neg, sin_g);
            }
            if wall {
                c_pos = 1.0;
            }
            let h_neg = (-c_neg.clamp(-1.0, 1.0).acos()).max(gamma - FRAC_PI_2);
            let h_pos = c_pos.clamp(-1.0, 1.0).acos().min(gamma + FRAC_PI_2);
            visible += np_len * (visible_arc(h_neg, gamma) + visible_arc(h_pos, gamma));
            unblocked += np_len * (cos_g + gamma * sin_g);
        }
        if unblocked <= 1e-5 { 1.0 } else { (visible / unblocked).clamp(0.0, 1.0) }
    }

    /// WGSL's smoothstep.
    fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    #[test]
    fn flat_ground_stays_unshaded_for_every_slice_count() {
        let source = include_str!("ssao.wesl");
        for line in ["const DEPTH_BIAS: f32 = 0.0015;", "const DEPTH_BIAS_MAX_RATIO: f32 = 0.05;", "const FALLOFF_START: f32 = 0.25;", "const THIN_DECAY: f32 = 0.25;"] {
            assert!(source.contains(line), "the mirror's constant: {line}");
        }
        // Views from straight on to grazing, from the screen's centre and its corners
        // (view space, y up, the camera looking down -z: v points back at the camera).
        let views = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.4, 0.3, 1.0).normalize(), Vec3::new(-0.6, 0.35, 1.0).normalize()];
        let normals = [Vec3::new(0.0, 1.0, 0.1), Vec3::new(0.0, 0.9, 0.3), Vec3::new(0.7, 0.2, 0.6), Vec3::new(-0.3, -0.5, 0.8), Vec3::new(0.0, 0.0, 1.0)];
        for dist in [20.0f32, 500.0, 3000.0, 6000.0] {
            for slices in [2u32, 3, 4] {
                for thin in [false, true] {
                    for v in views {
                        for n in normals {
                            let n = n.normalize();
                            // The normal faces the camera (ssao.wesl `normal_at` turns it so).
                            let n = if n.dot(v) < 0.0 { -n } else { n };
                            for (i, turn) in pattern_turns().into_iter().enumerate() {
                                let offset = pattern_turns()[(i * 7 + 5) % 16];
                                let open = gtao_on_plane(n, v, dist, slices, turn, offset, thin, false);
                                assert!((open - 1.0).abs() < 1e-4, "dist {dist}, {slices} slices, thin {thin}, v {v}, n {n}, turn {turn}: {open}");
                            }
                        }
                    }
                }
                // Not open by construction: a surface facing the camera with half of every
                // slice closed keeps half, for every slice count.
                let half = gtao_on_plane(Vec3::Z, Vec3::Z, dist, slices, 0.25, 0.5, false, true);
                assert!((half - 0.5).abs() < 1e-4, "dist {dist}, {slices} slices: {half}");
            }
        }
    }

    #[test]
    fn the_debug_switch_picks_the_placement_the_estimate_and_the_view() {
        // Unset or off: the default, in the lighting.
        for off in [None, Some(""), Some("0"), Some("off"), Some("false"), Some(" OFF ")] {
            assert_eq!(AoDebug::parse(off), Ok(AoDebug::default()), "{off:?}");
        }
        assert!(AoDebug::default().lighting());
        assert_eq!(AoDebug::parse(Some("view-lighting")), Ok(AoDebug { view: true, ..AoDebug::default() }));
        // On the picture: post, and the grey view as before.
        assert_eq!(AoDebug::parse(Some("post")), Ok(AoDebug { post: true, ..AoDebug::default() }));
        assert_eq!(AoDebug::parse(Some("view")), Ok(AoDebug { view: true, post: true, ..AoDebug::default() }));
        for picture in ["post", "view"] {
            assert!(!AoDebug::parse(Some(picture)).unwrap().lighting(), "{picture}");
        }
        // The stage's temporary `lighting` is gone: unknown, as anything else; so are the old
        // estimate's `old` and `view-old` since #5170.
        for bad in ["gtao", "lighting", "old", "view-old", "old-lighting"] {
            assert_eq!(AoDebug::parse(Some(bad)), Err(bad.to_string()), "{bad}");
        }
    }

    #[test]
    fn the_lighting_mode_reaches_the_settings_and_the_uniform() {
        let post = AoDebug { post: true, ..AoDebug::default() };
        let picture = AmbientOcclusion::with_debug(post, false);
        assert!(!picture.wants_lighting());
        let lighting = AoDebug::default();
        let settings = AmbientOcclusion::with_debug(lighting, true);
        assert!(settings.wants_lighting());
        assert_eq!(settings.mode, Vec4::new(0.0, 0.0, 1.0, 0.0));
        // The lighting's own strength and remedies; the rest of the estimate as on the picture.
        assert_eq!((settings.params.y, picture.params.y), (LIGHTING_STRENGTH, GTAO_STRENGTH));
        assert_eq!((settings.params.x, settings.params.w, settings.proj), (picture.params.x, picture.params.w, picture.proj));
        // Asked for but not in the lighting yet (the hook pending or failed): stage one's.
        let waiting = AmbientOcclusion::with_debug(lighting, false);
        assert!(waiting.wants_lighting());
        assert_eq!((waiting.params, waiting.variant), (picture.params, picture.variant));
        // The lighting's uniform: the exponent, the fade end, the strength of the settings,
        // the lamps' weight; the debug view only with view-lighting (the post `view` draws its
        // own grey).
        let u = lighting.lighting_uniform(&settings);
        assert_eq!(u.params, Vec4::new(crate::ssao_lighting::EXPONENT, 0.0, FADE_END, crate::ssao_lighting::DISTANCE_TOLERANCE));
        assert_eq!((u.extra.x, u.extra.y), (LIGHTING_STRENGTH, crate::ssao_lighting::LAMPS));
        let view = AoDebug { view: true, ..AoDebug::default() };
        assert_eq!(view.lighting_uniform(&AmbientOcclusion::with_debug(view, true)).params.y, 1.0);
        let grey = AoDebug { view: true, post: true, ..AoDebug::default() };
        assert_eq!(grey.lighting_uniform(&AmbientOcclusion::with_debug(grey, false)).params.y, 0.0);
        let strong = AoDebug { gtao_strength: Some(0.6), ..lighting };
        assert_eq!(strong.lighting_uniform(&AmbientOcclusion::with_debug(strong, true)).extra.x, 0.6);
        // The lamps: 1 unless NVF_PLAY_DEBUG_AO_LAMPS says otherwise; 0 is the ambient alone.
        let ambient_only = AoDebug { lamps: Some(0.0), ..lighting };
        assert_eq!(ambient_only.lighting_uniform(&settings).extra.y, 0.0);
        let half = AoDebug { lamps: Some(0.5), ..lighting };
        assert_eq!(half.lighting_uniform(&settings).extra.y, 0.5);
        // The exponent: 1 unless NVF_PLAY_DEBUG_AO_EXPONENT says otherwise.
        let gamma = AoDebug { exponent: Some(1.0 / 2.2), ..lighting };
        assert_eq!(gamma.lighting_uniform(&settings).params.x, 1.0 / 2.2);
        // The texel the pass clears to when it cannot run is open at the farthest distance.
        assert!(include_str!("ssao.wesl").contains(&format!("const SKY: f32 = {:.1};", OPEN_TEXEL.g)));
        assert_eq!(OPEN_TEXEL.r, 1.0);
    }

    /// The bindings follow the mode, the row and the hook, in both directions, with each
    /// log line once per change: on with the mode asked for and the hook in place; off (and
    /// taken away) when the row goes off or the mode is not asked for; on again with the row;
    /// never while the hook is pending; a failed hook said once and the bindings kept away.
    #[test]
    fn the_bindings_follow_the_row_the_mode_and_the_hook() {
        let cam = Entity::from_raw_u32(7).unwrap();
        let lighting = AmbientOcclusion::with_debug(AoDebug::default(), true);
        let post = AmbientOcclusion::with_debug(AoDebug { post: true, ..AoDebug::default() }, false);
        let mut log = LightingLog::default();
        let ids = |p: &LightingPlan| p.wanted.iter().map(|(e, _)| *e).collect::<Vec<_>>();

        // The hook not installed yet: nothing, silently.
        let p = lighting_plan(&[(cam, lighting)], &[], HookState::Pending, &mut log);
        assert!(p.wanted.is_empty() && p.insert.is_empty() && p.remove.is_empty() && p.lines.is_empty());
        // Installed: bound, said once.
        let p = lighting_plan(&[(cam, lighting)], &[], HookState::Installed, &mut log);
        assert_eq!((ids(&p), p.insert.clone(), p.remove.clone(), p.lines.clone()), (vec![cam], vec![cam], vec![], vec![LightingLine::On]));
        let p = lighting_plan(&[(cam, lighting)], &[cam], HookState::Installed, &mut log);
        assert!(p.insert.is_empty() && p.remove.is_empty() && p.lines.is_empty(), "kept, nothing said again");
        // The row switched off (the camera loses its settings): taken away, said once.
        let p = lighting_plan(&[], &[cam], HookState::Installed, &mut log);
        assert_eq!((p.remove.clone(), p.lines.clone()), (vec![cam], vec![LightingLine::Off]));
        let p = lighting_plan(&[], &[], HookState::Installed, &mut log);
        assert!(p.lines.is_empty() && p.remove.is_empty());
        // On again with the row.
        let p = lighting_plan(&[(cam, lighting)], &[], HookState::Installed, &mut log);
        assert_eq!((p.insert.clone(), p.lines.clone()), (vec![cam], vec![LightingLine::On]));
        // The post placement with the row on: taken away.
        let p = lighting_plan(&[(cam, post)], &[cam], HookState::Installed, &mut log);
        assert_eq!((p.remove.clone(), p.lines.clone(), p.wanted.len()), (vec![cam], vec![LightingLine::Off], 0));
        // A failed hook: the post placement, the failure said once, never bound.
        let mut log = LightingLog::default();
        let p = lighting_plan(&[(cam, lighting)], &[], HookState::Failed, &mut log);
        assert_eq!((p.insert.clone(), p.lines.clone()), (vec![], vec![LightingLine::HookFailed]));
        let p = lighting_plan(&[(cam, lighting)], &[], HookState::Failed, &mut log);
        assert!(p.lines.is_empty() && p.insert.is_empty());
        // Not asked for: no failure to report.
        let mut log = LightingLog::default();
        assert!(lighting_plan(&[(cam, post)], &[], HookState::Failed, &mut log).lines.is_empty());
        assert_eq!(LightingLine::On.text(), "ambient occlusion: on the ambient light in the lighting (main camera)");
        assert_eq!(LightingLine::Off.text(), "ambient occlusion: off the lighting");
    }

    /// ssao.wesl `denoise` writes the factor of full pixel 2q through the apply pass's own
    /// filter, with the occlusion pass's distance, and skips pixels past `FADE_END`.
    #[test]
    fn the_denoise_entry_uses_the_apply_filter() {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        let at = source.find("fn denoise(in: FullscreenVertexOutput)").expect("denoise entry");
        let body = &source[at..at + source[at..].find("\n}\n").expect("its end")];
        for line in [
            "let px = vec2<i32>(floor(in.position.xy)) * 2;",
            "let d = depth_at(px);",
            "return texel(1.0, SKY);",
            "let dist = ao.params.z / d;",
            "if dist >= ao.params.w {",
            "return texel(1.0, dist);",
            "let open = openness_at(px, d);",
            "return texel(safe, dist);",
        ] {
            assert!(body.contains(line), "{line}");
        }
        // The occlusion pass writes the same distance (near / depth value) for the same pixel.
        assert!(source.contains("let z = ao.params.z / max(d, 1e-7);"));
    }

    #[test]
    fn the_number_aids_are_held_to_their_ranges() {
        for none in [None, Some(""), Some("  ")] {
            assert_eq!(AoDebug::parse_strength(none), Ok(None), "{none:?}");
            assert_eq!(AoDebug::parse_exponent(none), Ok(None), "{none:?}");
        }
        assert_eq!(AoDebug::parse_strength(Some("0.6")), Ok(Some(0.6)));
        assert_eq!(AoDebug::parse_strength(Some(" 0.8 ")), Ok(Some(0.8)));
        assert_eq!(AoDebug::parse_strength(Some("2")), Ok(Some(1.0)));
        assert_eq!(AoDebug::parse_strength(Some("-1")), Ok(Some(0.0)));
        // The exponent's: 0.1..2.
        assert_eq!(AoDebug::parse_exponent(Some("1")), Ok(Some(1.0)));
        assert_eq!(AoDebug::parse_exponent(Some("0.4545")), Ok(Some(0.4545)));
        assert_eq!(AoDebug::parse_exponent(Some("0")), Ok(Some(0.1)));
        assert_eq!(AoDebug::parse_exponent(Some("5")), Ok(Some(2.0)));
        for bad in ["strong", "NaN", "inf"] {
            assert_eq!(AoDebug::parse_strength(Some(bad)), Err(bad.to_string()));
            assert_eq!(AoDebug::parse_exponent(Some(bad)), Err(bad.to_string()));
        }
        // The ground-truth estimate takes the strength in either placement.
        let set = AoDebug { gtao_strength: Some(0.6), ..AoDebug::default() };
        assert_eq!(AmbientOcclusion::with_debug(set, true).params.y, 0.6);
        assert_eq!(AmbientOcclusion::with_debug(set, false).params.y, 0.6);
        let post = AoDebug { post: true, ..set };
        assert!(post.describe(false).ends_with("depth-aware denoise, strength 0.6 (NVF_PLAY_DEBUG_AO_STRENGTH), on the picture (NVF_PLAY_DEBUG_AO=post)"));
    }

    #[test]
    fn the_uniform_carries_the_estimates_strength_and_mode() {
        let new = AmbientOcclusion::with_debug(AoDebug { post: true, ..AoDebug::default() }, false);
        assert_eq!(new.params.y, GTAO_STRENGTH);
        assert_eq!(new.mode, Vec4::ZERO);
        let view = AmbientOcclusion::with_debug(AoDebug { view: true, post: true, ..AoDebug::default() }, false);
        assert_eq!(view.mode, Vec4::new(0.0, 1.0, 0.0, 0.0));
        let lighting = AmbientOcclusion::with_debug(AoDebug::default(), true);
        assert_eq!((lighting.params.y, lighting.mode), (LIGHTING_STRENGTH, Vec4::new(0.0, 0.0, 1.0, 0.0)));
        // Everything else as before the change.
        for ao in [new, view, lighting] {
            assert_eq!((ao.params.x, ao.params.w, ao.proj.z, ao.proj.w), (RADIUS, FADE_END, MAX_SCREEN_RADIUS, FADE_START));
            assert_eq!((ao.render_scale, ao.area), (Vec4::ONE, Vec4::ZERO));
        }
    }

    /// The log line says what runs. The default, in the lighting: the remedies, the strength,
    /// the lamps and the exponent built in. On the picture the line is stage one's with the
    /// placement named; the grey view's as before. The smoke scenarios match the common start,
    /// "ambient occlusion: ground-truth estimate (GTAO), 2 slices x 4 steps a side at half
    /// resolution, depth-aware denoise".
    #[test]
    fn the_log_line_names_the_estimate_and_the_placement() {
        let start = "ambient occlusion: ground-truth estimate (GTAO), 2 slices x 4 steps a side at half resolution, depth-aware denoise";
        assert_eq!(AoDebug::default().describe(true), format!("{start}, variant soft+thin, strength 0.92, in the lighting: on the ambient light and on lamps without a shadow by 1, exponent 1, multi-bounce by surface colour"));
        let post = AoDebug { post: true, ..AoDebug::default() };
        assert_eq!(post.describe(false), format!("{start}, on the picture (NVF_PLAY_DEBUG_AO=post)"));
        // The default asked for, on the picture while the hook is not in place: stage one's.
        assert_eq!(AoDebug::default().describe(false), start);
        assert!(AoDebug { view: true, post: true, ..AoDebug::default() }.describe(false).ends_with("depth-aware denoise, factor shown alone as grey (NVF_PLAY_DEBUG_AO)"));
        assert!(AoDebug { view: true, ..AoDebug::default() }
            .describe(true)
            .ends_with(", exponent 1, multi-bounce by surface colour, the factor each surface took shown alone (NVF_PLAY_DEBUG_AO=view-lighting)"));
        // The aids that were set are named.
        let aids = AoDebug { lamps: Some(0.5), exponent: Some(0.5), gtao_strength: Some(0.4), multibounce: Some(false), ..AoDebug::default() };
        assert_eq!(
            aids.describe(true),
            format!("{start}, variant soft+thin, strength 0.4 (NVF_PLAY_DEBUG_AO_STRENGTH), in the lighting: on the ambient light and on lamps without a shadow by 0.5 (NVF_PLAY_DEBUG_AO_LAMPS), exponent 0.5 (NVF_PLAY_DEBUG_AO_EXPONENT), no multi-bounce (NVF_PLAY_DEBUG_AO_MULTIBOUNCE)")
        );
        assert!(!post.describe(false).contains("bounce"), "the picture placement has no multi-bounce");
        assert!(AoDebug { lamps: Some(0.0), ..AoDebug::default() }.describe(true).contains("in the lighting: on the ambient light alone (NVF_PLAY_DEBUG_AO_LAMPS), exponent 1"));
        assert!(AoDebug { lamps: Some(1.0), ..post }.describe(false).ends_with(", lamps and exponent ignored on the picture (NVF_PLAY_DEBUG_AO_LAMPS, NVF_PLAY_DEBUG_AO_EXPONENT)"));
    }

    #[test]
    fn the_multibounce_aid_reads_on_and_off_and_feeds_the_uniform() {
        assert_eq!(AoDebug::parse_switch(None), Ok(None));
        assert_eq!(AoDebug::parse_switch(Some(" ")), Ok(None));
        assert_eq!(AoDebug::parse_switch(Some("0")), Ok(Some(false)));
        assert_eq!(AoDebug::parse_switch(Some("OFF")), Ok(Some(false)));
        assert_eq!(AoDebug::parse_switch(Some("1")), Ok(Some(true)));
        assert_eq!(AoDebug::parse_switch(Some("maybe")), Err("maybe".to_string()));
        assert!(AoDebug::default().multibounce(), "on by default");
        let settings = AmbientOcclusion::default();
        assert_eq!(AoDebug::default().lighting_uniform(&settings).extra.z, 1.0);
        assert_eq!(AoDebug { multibounce: Some(false), ..AoDebug::default() }.lighting_uniform(&settings).extra.z, 0.0);
    }

    /// ssao.wesl `visible_arc`, the same formula: the integral of cos(t - g) |sin t| from 0 to h.
    fn visible_arc(h: f32, g: f32) -> f32 {
        0.25 * (g.cos() - (2.0 * h - g).cos() + 2.0 * h * g.sin())
    }

    /// The same integral by the midpoint rule.
    fn arc_numeric(h: f32, g: f32) -> f32 {
        let n = 20_000;
        let step = h / n as f32;
        // From 0 towards h, whichever side: the integral over the arc between them.
        let width = step.abs();
        (0..n).map(|i| (i as f32 + 0.5) * step).map(|t| (t - g).cos() * t.sin().abs() * width).sum()
    }

    #[test]
    fn the_visible_arc_is_the_integral_it_stands_for() {
        assert!(include_str!("ssao.wesl").contains("return 0.25 * (cos_g - cos(2.0 * h - gamma) + 2.0 * h * sin_g);"));
        use std::f32::consts::FRAC_PI_2;
        for g in [-1.3f32, -0.6, 0.0, 0.4, 1.2] {
            for h in [-(FRAC_PI_2 - g), -0.7, -0.1, 0.0, 0.3, 0.9, FRAC_PI_2 + g] {
                assert!((visible_arc(h, g) - arc_numeric(h, g)).abs() < 1e-3, "g {g} h {h}");
            }
            // Nothing in the way: the whole arc, cos g + g sin g (the shader's `unblocked`), at
            // least 1 and never 0, so the ratio never divides by zero.
            let open = visible_arc(g - FRAC_PI_2, g) + visible_arc(g + FRAC_PI_2, g);
            assert!((open - (g.cos() + g * g.sin())).abs() < 1e-5, "g {g}");
            assert!(open >= 1.0 - 1e-6);
            // A horizon raised on either side only takes away (monotone, never negative).
            let mut last = open;
            for i in 1..=20 {
                let h = g + FRAC_PI_2 - (g + FRAC_PI_2) * i as f32 / 20.0;
                let v = visible_arc(g - FRAC_PI_2, g) + visible_arc(h, g);
                assert!(v <= last + 1e-6 && v >= -1e-6, "g {g} h {h}");
                last = v;
            }
        }
        // A surface facing the camera with one side hidden up to the view vector keeps half.
        let half = visible_arc(-FRAC_PI_2, 0.0) + visible_arc(0.0, 0.0);
        assert!((half - 0.5).abs() < 1e-6);
        assert!((1.0 - GTAO_STRENGTH * (1.0 - half) - 0.77).abs() < 1e-6, "the crease's factor GTAO_STRENGTH's comment gives");
    }

    /// Quality is the estimate as it was before the row had levels, uniform for uniform;
    /// Performance differs only in its slice count (one), which the aid's own count still
    /// overrides; the level rides in `mode.w` and the log line ends with it.
    #[test]
    fn the_level_sets_only_the_slice_count() {
        for (debug, lighting) in [(AoDebug::default(), true), (AoDebug { post: true, ..AoDebug::default() }, false)] {
            let quality = AmbientOcclusion::with_debug_at(debug, lighting, AoLevel::Quality);
            let before = AmbientOcclusion::with_debug(debug, lighting);
            assert_eq!((quality.params, quality.proj, quality.mode, quality.variant), (before.params, before.proj, before.mode, before.variant));
            assert_eq!(quality.level(), AoLevel::Quality);
            let performance = AmbientOcclusion::with_debug_at(debug, lighting, AoLevel::Performance);
            assert_eq!(performance.level(), AoLevel::Performance);
            assert_eq!(performance.variant, Vec4::new(PERFORMANCE_SLICES as f32, 0.0, quality.variant.z, 0.0), "only the slices differ");
            assert_eq!((performance.params, performance.mode.truncate()), (quality.params, quality.mode.truncate()));
        }
        let slices4 = AoDebug { variant: Some(AoVariant::parse(Some("slices4")).unwrap()), ..AoDebug::default() };
        assert_eq!(AmbientOcclusion::with_debug_at(slices4, true, AoLevel::Performance).variant.x, 4.0, "the aid's count wins");
        let line = AoDebug::default().describe_with(true, Some(AoLevel::Performance));
        assert_eq!(
            line,
            "ambient occlusion: ground-truth estimate (GTAO), 1 slice x 4 steps a side at half resolution, depth-aware denoise, variant soft+thin, strength 0.92, in the lighting: on the ambient light and on lamps without a shadow by 1, exponent 1, multi-bounce by surface colour, level Performance"
        );
        assert_eq!(AoDebug::default().describe_with(true, Some(AoLevel::Quality)), format!("{}, level Quality", AoDebug::default().describe(true)));
        // The aid's `none` at Performance: one slice, no remedies named.
        let none = AoDebug { variant: Some(AoVariant::default()), ..AoDebug::default() };
        assert!(none.describe_with(true, Some(AoLevel::Performance)).contains("1 slice x 4 steps a side at half resolution, depth-aware denoise, variant none (NVF_PLAY_DEBUG_AO_VARIANT), strength 0.92"));
        assert_eq!(AO_CHOICES, ["Off", AoLevel::Performance.name(), AoLevel::Quality.name()]);
    }

    /// The resolve returns sample 0 as it is (no unsqueeze) and writes the depth itself.
    #[test]
    fn the_resolve_keeps_sample_zero_as_it_is() {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        let at = source.find("fn resolve_depth(in: FullscreenVertexOutput) -> @builtin(frag_depth) f32 {").expect("resolve entry");
        let body = &source[at..at + source[at..].find("\n}\n").expect("its end")];
        assert!(body.contains("return textureLoad(depth, p, 0);"));
        assert_eq!(RESOLVED_DEPTH_FORMAT, bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT, "the prepass's format, bit for bit");
    }

    /// With view-ray `DEPTH_BIAS` (instead of cosine-space `-0.03`), a floor viewed at a
    /// grazing angle (< 14 deg, gamma > 76 deg) stays unshaded when open and still sees a
    /// near-side obstacle rising above `sin(gamma)`.
    #[test]
    fn grazing_floor_keeps_near_side_occlusion() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("let delta = raw_delta - v * bias;"));
        assert!(!source.contains("HORIZON_BIAS"), "cosine-space bias must stay removed");
        let dist = 500.0f32;
        let bias = (dist * 0.0015f32).min(RADIUS * 0.05);
        // Floor tilted 84 deg from the view vector (6 deg grazing angle: sin(84 deg) = 0.9945 > 0.97).
        let gamma = 84.0f32.to_radians();
        let sin_g = gamma.sin();
        assert!(sin_g > 0.97, "past the old cosine-bias ceiling");
        let v = Vec3::Z;
        // Normal tilted toward `+tangent` (`along.y = -sin(phi) < 0`), so `gamma > 0` and
        // `c_pos` is the broad uphill side where a wall occludes the majority of the hemisphere.
        let n = Vec3::new(0.0, -gamma.sin(), gamma.cos()).normalize();
        let open = gtao_on_plane(n, v, dist, 2, 0.25, 0.5, true, false);
        assert!((open - 1.0).abs() < 1e-4, "open grazing floor stays unshaded: {open}");
        let occluded = gtao_on_plane(n, v, dist, 2, 0.25, 0.5, true, true);
        assert!(occluded < 0.5, "grazing floor with wall loses visibility: {occluded}");
        // A nearer obstacle directly along +v rises above sin(84 deg).
        let wall_along_v = Vec3::new(0.0, 1.0, 25.0) - v * bias;
        let cos_wall = wall_along_v.dot(v) / wall_along_v.length();
        assert!(cos_wall > sin_g, "near-side wall raises horizon above sin(84 deg): {cos_wall} vs {sin_g}");
    }

    /// `thin_horizon` keeps an established horizon intact when an outer step hits an
    /// out-of-radius foreground object (e.g. a bush > 64 units in front of a wall) or goes
    /// off-screen (`decay = 0`), while decaying continuously when a sample lies behind `p`.
    #[test]
    fn thin_horizon_ignores_out_of_radius_foreground_and_offscreen() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("let decay = select(THIN_DECAY * weight, THIN_DECAY, dot(raw_delta, v) < 0.0);"));
        assert!(source.contains("return select(mix(h, max(sample.x, lowest), sample.y), sample.x, sample.x > h);"));
        let lowest = 0.0f32;
        let wall_h = 0.85f32;
        let thin = |h: f32, s: f32, decay: f32| if s > h { s } else { h + (s.max(lowest) - h) * decay };
        // Off-screen or out-of-radius foreground plant: sample = (lowest, 0.0).
        assert_eq!(thin(wall_h, lowest, 0.0), wall_h, "foreground plant or off-screen must not decay real wall AO");
        // Strictly behind `p` (open air behind a thin leaf): sample = (lowest, 0.25).
        let decayed = thin(wall_h, lowest, 0.25);
        assert!((decayed - wall_h * 0.75).abs() < 1e-6, "gap behind thin leaf still decays: {decayed}");
    }

    /// `ssao.wesl`'s first-person exclusion threshold is taken from nvf_assets'
    /// `FIRST_PERSON_DEPTH_SHARE` (first_person_depth.wesl), not a copy of its value.
    #[test]
    fn first_person_squeezed_depth_is_excluded() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("import nvf_assets::first_person_depth::FIRST_PERSON_DEPTH_SHARE;"));
        assert!(source.contains("const FIRST_PERSON_THRESHOLD: f32 = 1.0 - FIRST_PERSON_DEPTH_SHARE;"));
        assert!(source.contains("if raw <= 0.0 || is_first_person_depth(raw) {"));
    }

    /// The symmetric denoise kernel in `openness_at` has centroid 0 and exact unit weight on
    /// every 4 x 4 Bayer phase for both even (`denoise`) and odd full-res pixels.
    #[test]
    fn symmetric_denoise_preserves_bayer_phases_and_zero_centroid() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("let sy = select(select(1.0, 0.5, dy == -2 || dy == 2), select(1.0, 0.0, dy == -2), odd.y == 1);"));
        assert!(source.contains("let sx = select(select(1.0, 0.5, dx == -2 || dx == 2), select(1.0, 0.0, dx == -2), odd.x == 1);"));
        for odd in [0i32, 1] {
            let mut phase_sum = [0.0f32; 4];
            let mut centroid = 0.0f32;
            let mut total = 0.0f32;
            for dx in -2..=2i32 {
                let w = if odd == 1 {
                    if dx == -2 { 0.0 } else { 1.0 }
                } else if dx == -2 || dx == 2 {
                    0.5
                } else {
                    1.0
                };
                // Pixel offset from px = 2 * half + odd to half-res texel (half + dx) at 2*(half + dx):
                let px_offset = 2 * dx - odd;
                centroid += px_offset as f32 * w;
                total += w;
                phase_sum[(dx.rem_euclid(4)) as usize] += w;
            }
            assert!((total - 4.0).abs() < 1e-6, "odd {odd}: total {total}");
            assert!(centroid.abs() < 1e-6, "odd {odd}: centroid {centroid}");
            for (p, s) in phase_sum.iter().enumerate() {
                assert!((s - 1.0).abs() < 1e-6, "odd {odd} phase {p}: {s}");
            }
        }
    }

    /// Single-slot cache replaces stale entries immediately on key change and drops all
    /// entries on `clear()` so old MSAA depth textures are never pinned across toggles.
    #[test]
    fn bind_group_cache_replaces_stale_entry_immediately() {
        let mut slot: Option<(u32, String)> = None;
        let mut created = 0u32;
        let a = AoBindGroupCache::get_or_replace(&mut slot, 1, || {
            created += 1;
            "bg1".to_string()
        });
        let a2 = AoBindGroupCache::get_or_replace(&mut slot, 1, || {
            created += 1;
            "unexpected".to_string()
        });
        assert_eq!((a.as_str(), a2.as_str(), created), ("bg1", "bg1", 1));
        let b = AoBindGroupCache::get_or_replace(&mut slot, 2, || {
            created += 1;
            "bg2".to_string()
        });
        assert_eq!((b.as_str(), created), ("bg2", 2));
        assert_eq!(slot.as_ref().map(|(k, v)| (*k, v.as_str())), Some((2, "bg2")));
        let mut cache = AoBindGroupCache::default();
        cache.clear();
        assert!(cache.resolve.is_none() && cache.occlusion.is_none() && cache.denoise.is_none() && cache.denoise_wide.is_none());
    }

    /// #4287's code under Physical lighting takes this branch's fixes too: its first denoise
    /// stage the symmetric kernel of `openness_at` (not the window a pixel up and left), its
    /// depth reads `depth_at` (first-person shapes read as the sky), its macro horizon the
    /// view-ray bias and the decay weight of `horizon_sample`.
    #[test]
    fn physical_channels_take_the_same_fixes() {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        let body = |name: &str| {
            let at = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name}"));
            source[at..at + source[at..].find("\n}\n").expect("its end")].to_string()
        };
        let stage1 = body("denoise_physical_channels");
        assert!(!stage1.contains("let first ="), "the shifted 4 x 4 window is gone");
        for line in [
            "let sy = select(select(1.0, 0.5, dy == -2 || dy == 2), select(1.0, 0.0, dy == -2), odd.y == 1);",
            "let sx = select(select(1.0, 0.5, dx == -2 || dx == 2), select(1.0, 0.0, dx == -2), odd.x == 1);",
            "soft_count += spatial;",
        ] {
            assert!(stage1.contains(line), "{line}");
        }
        assert!(!source.contains("raw_depth_at") && !source.contains("fn is_first_person("), "every depth read goes through depth_at");
        let macro_sample = body("macro_horizon_sample");
        assert!(macro_sample.contains("let delta = raw_delta - v * bias;"));
        assert!(macro_sample.contains("let decay = select(MACRO_THIN_DECAY * weight, MACRO_THIN_DECAY, dot(raw_delta, v) < 0.0);"));
        assert!(body("thin_horizon").contains("sample.y * (0.45 / THIN_DECAY)"), "Physical lighting's decay keeps the decay weight");
    }

    #[test]
    fn physical_occlusion_vectors_gate_macro_and_contact() {
        assert_eq!(physical_occlusion_vectors(Quat::IDENTITY, false, Some((Vec3::Y, true)), false), (Vec4::ZERO, Vec4::ZERO));
        let (up, sun) = physical_occlusion_vectors(Quat::IDENTITY, false, Some((Vec3::Y, true)), true);
        assert_eq!(up, Vec4::new(0.0, 1.0, 0.0, 1.0));
        assert_eq!(sun, Vec4::new(0.0, 1.0, 0.0, 1.0));
        let (_, horizon_sun) = physical_occlusion_vectors(Quat::IDENTITY, false, Some((Vec3::X, true)), true);
        assert_eq!(horizon_sun.w, 0.0);
        let (in_up, in_sun) = physical_occlusion_vectors(Quat::IDENTITY, true, Some((Vec3::Y, true)), true);
        assert_eq!(in_up.w, 0.25);
        assert_eq!(in_sun, Vec4::ZERO);
    }

    #[test]
    fn composes_via_bevy_wesl_for_both_depth_modes() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        use bevy::shader::ShaderDefVal;
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/ssao", include_str!("ssao.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../nvf-assets/src/first_person_depth.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        for multi in [false, true] {
            let defs = vec![ShaderDefVal::Bool("MULTISAMPLED".into(), multi)];
            let source = compose(&modules, "embedded://nvforever/ssao.wesl", &defs);
            assert!(source.contains("macro_sky_visibility") && source.contains("sun_contact_shadow"), "multi {multi}");
        }
    }

    /// Mirror of `ssao.wesl` `second_smallest`: returns the exact 2nd-smallest of 4 values
    /// across every permutation, never blending across depth edges, and in reverse-Z dropping
    /// a nearer surface that covers at most two of the four texels (kept from three).
    #[test]
    fn second_smallest_drops_single_nearest_outlier_and_picks_real_depth() {
        let second_smallest = |a: f32, b: f32, c: f32, d: f32| {
            let (lo0, hi0) = (a.min(b), a.max(b));
            let (lo1, hi1) = (c.min(d), c.max(d));
            lo0.max(lo1).min(hi0.min(hi1))
        };
        let vals = [0.01f32, 0.05, 0.25, 0.8];
        // Check all 24 permutations of 4 distinct depths.
        for i in 0..4 {
            for j in 0..4 {
                if j == i {
                    continue;
                }
                for k in 0..4 {
                    if k == i || k == j {
                        continue;
                    }
                    let l = 6 - i - j - k;
                    let got = second_smallest(vals[i], vals[j], vals[k], vals[l]);
                    assert_eq!(got, 0.05, "perm [{i},{j},{k},{l}] -> {got}");
                }
            }
        }
        // In reverse-Z: 1 foreground leaf (0.5) + 3 background wall pixels (0.02) -> wall (0.02),
        // never dilating the leaf or averaging to a phantom mid-air depth.
        assert_eq!(second_smallest(0.5, 0.02, 0.02, 0.02), 0.02);
        // 3 foreground wall pixels (0.5) + 1 background sky pixel (0.0) -> foreground wall (0.5).
        assert_eq!(second_smallest(0.0, 0.5, 0.5, 0.5), 0.5);
        // A 1-pixel-wide twig across the block (two texels at 0.5) is dropped too, in every
        // arrangement; three are kept.
        for (a, b, c, d) in [(0.5, 0.5, 0.02, 0.02), (0.5, 0.02, 0.5, 0.02), (0.5, 0.02, 0.02, 0.5), (0.02, 0.5, 0.5, 0.02)] {
            assert_eq!(second_smallest(a, b, c, d), 0.02);
        }
        assert_eq!(second_smallest(0.5, 0.5, 0.5, 0.02), 0.5);
    }

    /// Depth-pyramid mip selection in `ssao.wesl`: inner contact steps (< 8 px) always sample
    /// full-resolution depth (`mip == 0`); outer steps march half (`mip 1`), quarter (`mip 2`)
    /// and eighth (`mip 3`) resolution, clamped to `pyramid_mips`. #4287's macro horizon
    /// (`macro_sky_visibility`) takes the same rule and the same `use_pyramid` condition, and
    /// both horizon samplers read the pyramid's level `mip - 1`.
    #[test]
    fn depth_pyramid_mip_selection_keeps_inner_steps_full_res_and_clamps() {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        let body = |name: &str| {
            let at = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name}"));
            source[at..at + source[at..].find("\n}\n").expect("its end")].to_string()
        };
        for march in ["gtao_visibility_and_bent", "macro_sky_visibility"] {
            let body = body(march);
            assert!(body.contains("let use_pyramid = ao.render_scale.x == ao.render_scale.z;"), "{march}");
            assert!(body.contains("let mip = select(0, clamp(i32(floor(log2(max(reach * 0.25, 1.0)))), 0, pyramid_mips), use_pyramid);"), "{march}");
        }
        for sampler in ["horizon_sample", "macro_horizon_sample"] {
            let body = body(sampler);
            assert!(body.contains("mip: i32) -> vec2<f32> {"), "{sampler} takes the level");
            assert!(body.contains("qd = textureLoad(depth_pyramid, mp, level).r;"), "{sampler} reads the pyramid");
            assert!(body.contains("d_p = pyramid_depth_checked(mp + vec2(1, 1), level);"), "{sampler}: the erosion's taps at the pyramid's level");
            // Taps only at the first level (2 pixels); the coarser levels (4, 8) take none.
            let taps_at_first_level = ["        ", "    "].iter().any(|i| body.contains(&format!("{i}if mip == 1 {{\n{i}    d_p = pyramid_depth_checked(mp + vec2(1, 1), level);")));
            assert!(taps_at_first_level && body.contains("} else if mip == 0 {") && body.matches("pyramid_depth_checked(").count() == 2, "{sampler}: no erosion taps at the coarser levels");
        }
        let select_mip = |reach: f32, pyramid_mips: i32| ((reach * 0.25).max(1.0).log2().floor() as i32).clamp(0, pyramid_mips);
        assert_eq!(select_mip(1.0, 3), 0);
        assert_eq!(select_mip(7.9, 3), 0);
        assert_eq!(select_mip(8.0, 3), 1);
        assert_eq!(select_mip(15.9, 3), 1);
        assert_eq!(select_mip(16.0, 3), 2);
        assert_eq!(select_mip(32.0, 3), 3);
        assert_eq!(select_mip(128.0, 3), 3);
        assert_eq!(select_mip(128.0, 1), 1);
    }

    /// The pyramid's passes run exactly when the occlusion pass reads the pyramid: ssao.wesl's
    /// `use_pyramid` is [`AmbientOcclusion::reads_pyramid`]'s test. Without an upscaler, before
    /// it and in the lighting (the render size, `area`) it is read; from an upscaler's expanded
    /// depth (`render_scale`, `NVF_AO_BEFORE_FSR=0`) it is not, and its passes are skipped.
    #[test]
    fn the_pyramid_is_built_only_while_the_occlusion_reads_it() {
        let source = include_str!("ssao.wesl");
        assert!(source.contains("let use_pyramid = ao.render_scale.x == ao.render_scale.z;"));
        let native = AmbientOcclusion::with_debug(AoDebug::default(), true);
        assert!(native.reads_pyramid(), "without an upscaler");
        let mut render_size = native;
        render_size.before_fsr(UVec2::new(1280, 720), UVec2::new(1920, 1080));
        assert!(render_size.reads_pyramid(), "at the render size: before the upscaler, or in the lighting");
        let mut expanded = AmbientOcclusion::with_debug(AoDebug { post: true, ..AoDebug::default() }, false);
        expanded.render_scale = Vec4::new(1280.0, 720.0, 1920.0, 1080.0);
        assert!(!expanded.reads_pyramid(), "an upscaler's expanded depth (NVF_AO_BEFORE_FSR=0)");
    }

    /// The passes that skip their load (`overwrite_ops`, `LoadOp::DontCare`) write every texel
    /// of their target: a fullscreen triangle with no blend, so no entry of ssao.wesl may
    /// discard. That covers #4287's `denoise_wide` too, which returns its texel unchanged when
    /// it does not filter.
    #[test]
    fn the_passes_that_skip_their_load_write_every_texel() {
        let source = include_str!("ssao.wesl").replace("\r\n", "\n");
        assert!(!source.lines().any(|l| !l.trim_start().starts_with("//") && l.contains("discard")), "a discard would leave texels undefined");
        let at = source.find("fn denoise_wide(").expect("denoise_wide");
        let wide = &source[at..at + source[at..].find("\n}\n").expect("its end")];
        assert!(wide.contains("return c;"), "unfiltered texels are written back");
    }
}
