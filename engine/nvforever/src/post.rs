//! Bloom and sharpening of the enhanced graphics (`graphics.rs`,
//! docs/design/graphics-enhanced.md §3.4-§3.5), as passes of their own on the tonemapped
//! picture, after the ambient occlusion (`ssao.rs`) and before the image-space grade and
//! its blur (imagespace.rs).
//!
//! Bevy's bloom needs the main view to be HDR (Rgba16Float targets and the tonemapper as
//! a pass of its own): twice the memory traffic of the multisampled view on the owner's
//! GTX 1050, and a change under every pass that reads the picture (water, sky, grade).
//! Bevy's contrast-adaptive sharpening garbled the non-HDR view (yellow and white noise
//! over the whole picture) [observed, 2026-10-12]. So both are done here on
//! the picture as the vanilla pipeline leaves it: what is brighter than a threshold is
//! taken at a quarter of the size, blurred wide and added back (the way games of the
//! original's time did bloom); the sharpening is contrast-adaptive against the four
//! neighbours.
//!
//! On the main camera only, while it carries [`PostEffects`] with either part on.
//!
//! The light glow (`graphics.rs`, on in vanilla) is not drawn here: it is Bevy's bloom on
//! an HDR main view ([`glow_bloom`]), its strength set from the image space on cameras
//! with [`ImageSpaceGlow`].

use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode,
    FragmentState, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, ShaderType, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    AddressMode, BindGroupLayout,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

/// Bloom threshold on the tonemapped picture's linear values (the brightest channel), and
/// the soft knee around it [engineering choice, by eye: the sun and its glare, lamp bulbs
/// and lit windows glow; sunlit sand and walls do not].
pub const BLOOM_THRESHOLD: f32 = 0.82;
pub const BLOOM_KNEE: f32 = 0.12;
/// How much of the blurred light is added back [engineering choice, by eye].
pub const BLOOM_INTENSITY: f32 = 0.9;
/// Sharpening strength (0..1) [engineering choice: brings back some of the detail the
/// game's textures lose under multisampling and trilinear filtering, without rims].
pub const SHARPENING: f32 = 0.5;

/// Bloom and sharpening on a camera: x threshold, y knee, z bloom intensity (0 none),
/// w sharpening (0 none).
#[derive(Component, ExtractComponent, Clone, Copy, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct PostEffects {
    pub params: Vec4,
}

/// Unscaled base [`PostEffects`] parameters from Graphics settings (`graphics.rs`), kept
/// beside [`PostEffects`] so visual presets (`tone_presets.rs`) can rescale bloom and
/// sharpening live without re-running `apply_graphics`.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct PostEffectsBase(pub Vec4);

impl PostEffects {
    #[allow(dead_code)]
    pub fn new(bloom: bool, sharpen: bool) -> Self {
        Self::new_with_hdr_glow(bloom, sharpen, false)
    }

    pub fn new_with_hdr_glow(bloom: bool, sharpen: bool, physical_hdr_glow: bool) -> Self {
        let (threshold, knee, intensity) = if physical_hdr_glow {
            (0.94, 0.08, 0.25)
        } else {
            (BLOOM_THRESHOLD, BLOOM_KNEE, BLOOM_INTENSITY)
        };
        PostEffects { params: Vec4::new(threshold, knee, if bloom { intensity } else { 0.0 }, if sharpen { SHARPENING } else { 0.0 }) }
    }

    /// Apply a visual preset's resolved `[bloom]` slot and `[post]` sharpening controls onto
    /// `base` parameters. Neutral defaults (`BloomSlot::default()`, `sharpening = 1.0`) return
    /// `base` bit-identically; off switches (`z == 0` or `w == 0`) stay off.
    pub fn with_preset(base: Vec4, bloom: crate::tone_presets::BloomSlot, post: crate::tone_presets::PostPreset) -> Self {
        if bloom.is_default() && post.sharpening == 1.0 {
            return PostEffects { params: base };
        }
        let threshold = if base.z > 0.0 { (base.x + bloom.threshold).clamp(0.1, 2.0) } else { base.x };
        let intensity = if base.z > 0.0 { (base.z * bloom.intensity).clamp(0.0, 3.0) } else { 0.0 };
        let sharpen = if base.w > 0.0 { (base.w * post.sharpening).clamp(0.0, 1.0) } else { 0.0 };
        PostEffects { params: Vec4::new(threshold, base.y, intensity, sharpen) }
    }
}

fn effective_glow_intensity(base: f32, physical: bool, interior: bool) -> f32 {
    if physical && interior { base * 0.60 } else { base }
}

/// Apply a visual preset's resolved `[bloom]` slot onto the HDR light glow's intensity and
/// low-frequency halation boost. Default returns `(base_intensity, GLOW_LOW_FREQUENCY_BOOST)`
/// bit-identically.
fn glow_with_preset(base_intensity: f32, bloom: crate::tone_presets::BloomSlot) -> (f32, f32) {
    if bloom.is_default() {
        return (base_intensity, GLOW_LOW_FREQUENCY_BOOST);
    }
    let intensity = (base_intensity * bloom.intensity).clamp(0.0, GLOW_MODIFIED_MAX.max(base_intensity));
    let low_freq = (GLOW_LOW_FREQUENCY_BOOST + bloom.halation).clamp(0.0, crate::tone_presets::BLOOM_HALATION_RANGE.1);
    (intensity, low_freq)
}

/// A camera whose bloom is the light glow ([`glow_bloom`], strength from the image space).
#[derive(Component, Clone, Copy)]
pub struct ImageSpaceGlow;

/// Bevy's bloom for the light glow: under display-value lighting its NATURAL preset
/// (energy-conserving, no low-frequency boost so the Strip's night sky stays dark,
/// docs/spec-notes/world.md §6 "HDR and bloom"); under Physical lighting (`physical_pbr`) an
/// additive HDR-prefiltered pyramid with low-frequency boost so true super-bright HDR sources
/// (the sun disc/glare, lamps, Vegas neon) wrap widely without lifting dark night skies or
/// normal sunlit surfaces [design].
pub fn glow_bloom() -> bevy::post_process::bloom::Bloom {
    let base = glow_intensity(&fnv_world::imagespace::Hdr::default());
    bloom_for_mode(base, nvf_assets::authored::physical_pbr(), false)
}

/// HDR prefilter threshold (post-Karis-average linear HDR brightness) for Physical lighting's
/// bloom pyramid: normal sunlit sand/walls and dark night skies stay below the soft knee while
/// the sun disc/glare and bright lamps/neon feed the wide bloom mips [design].
pub const PHYSICAL_BLOOM_THRESHOLD: f32 = 1.25;
pub const PHYSICAL_BLOOM_SOFTNESS: f32 = 0.35;
/// Wide-mip boost under Physical lighting: outdoors creates solar halation wrap around the sun;
/// indoors stays restrained so lamps do not wash out tight rooms [design].
pub const PHYSICAL_BLOOM_LOW_FREQ_BOOST: f32 = 0.58;
pub const PHYSICAL_BLOOM_LOW_FREQ_CURVATURE: f32 = 0.85;
pub const PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_BOOST: f32 = 0.25;
pub const PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_CURVATURE: f32 = 0.70;
/// Intensity scale for Additive composite mode under Physical lighting (Additive adds on top
/// of the full image rather than energy-conserving blending) [design].
pub const PHYSICAL_BLOOM_ADDITIVE_SCALE: f32 = 0.55;

/// Configure Bevy's [`Bloom`](bevy::post_process::bloom::Bloom) for the active lighting mode.
/// Display-value lighting (`!physical`) stays bit-identical to `Bloom::NATURAL` with
/// [`GLOW_LOW_FREQUENCY_BOOST`].
pub fn bloom_for_mode(intensity: f32, physical: bool, interior: bool) -> bevy::post_process::bloom::Bloom {
    use bevy::post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter};
    if !physical {
        return Bloom { intensity, low_frequency_boost: GLOW_LOW_FREQUENCY_BOOST, ..Bloom::NATURAL };
    }
    let (low_freq, curvature) = if interior {
        (PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_BOOST, PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_CURVATURE)
    } else {
        (PHYSICAL_BLOOM_LOW_FREQ_BOOST, PHYSICAL_BLOOM_LOW_FREQ_CURVATURE)
    };
    Bloom {
        intensity: intensity * PHYSICAL_BLOOM_ADDITIVE_SCALE,
        low_frequency_boost: low_freq,
        low_frequency_boost_curvature: curvature,
        prefilter: BloomPrefilter { threshold: PHYSICAL_BLOOM_THRESHOLD, threshold_softness: PHYSICAL_BLOOM_SOFTNESS },
        composite_mode: BloomCompositeMode::Additive,
        ..Bloom::NATURAL
    }
}

/// A visual preset's halation (#5558) on top of the lighting mode's own low-frequency boost
/// (`mode_boost`, from [`bloom_for_mode`]) [design]: the sum, held between 0 and the larger of
/// the halation range's top (`BLOOM_HALATION_RANGE.1`, 0.7) and the mode's boost, so a
/// preset never lowers the mode's own wrap. Display values start from
/// [`GLOW_LOW_FREQUENCY_BOOST`], as the preset alone did; Physical lighting starts from its
/// halation (#6073). No halation (the default preset) returns `mode_boost` unchanged.
fn halation_boost(mode_boost: f32, halation: f32) -> f32 {
    if halation == 0.0 {
        return mode_boost;
    }
    let most = crate::tone_presets::BLOOM_HALATION_RANGE.1.max(mode_boost);
    (mode_boost + halation).clamp(0.0, most)
}

/// The light glow's Bevy bloom for the lighting mode with a visual preset's `[bloom]` on it:
/// [`glow_with_preset`]'s strength through [`bloom_for_mode`], then the preset's halation
/// ([`halation_boost`]). The default preset gives [`bloom_for_mode`] exactly.
fn glow_bloom_with_preset(
    base_intensity: f32,
    preset: crate::tone_presets::BloomSlot,
    physical: bool,
    interior: bool,
) -> bevy::post_process::bloom::Bloom {
    let (intensity, low_freq) = glow_with_preset(base_intensity, preset);
    let mut bloom = bloom_for_mode(intensity, physical, interior);
    bloom.low_frequency_boost = halation_boost(bloom.low_frequency_boost, low_freq - GLOW_LOW_FREQUENCY_BOOST);
    bloom
}

/// Light glow strength at the image space's "Bright Scale" 2 (the Mojave's
/// NVDefaultExterior) [engineering choice, by eye against the original's frames; 0.15 until
/// 2026-11-07, when the Lucky 38's and the Tops' letters ran together at it, #1540].
pub const GLOW_INTENSITY: f32 = 0.09;
/// The light glow's boost of its widest blur levels: none, where Bevy's preset has 0.7 and
/// the Strip's night sky turned from near black to a grey-brown haze [observed 2026-11-07:
/// the sky with the glow off, and the original's frames, are dark; world.md section 6].
pub const GLOW_LOW_FREQUENCY_BOOST: f32 = 0.0;

/// The bloom strength for an image space's HDR values: [`GLOW_INTENSITY`] scaled by its
/// "Bright Scale" over 2, held to half and twice [engineering choice: the name says how
/// strongly bright parts are scaled for the original's glow, xEdit IMGS DNAM]. An image
/// space without HDR values (bright scale 0 or less) keeps the base strength.
pub fn glow_intensity(hdr: &fnv_world::imagespace::Hdr) -> f32 {
    let scale = hdr.v[fnv_world::imagespace::HDR_BRIGHT_SCALE];
    if scale <= 0.0 {
        return GLOW_INTENSITY;
    }
    GLOW_INTENSITY * (scale / 2.0).clamp(0.5, 2.0)
}

/// The "Bright Scale" up to which the light glow alone stands for the original's glow
/// (NVDefaultExterior's, the Mojave's) [observed: IMGS 0x0008809D].
pub const BRIGHT_SCALE_BASE: f32 = 2.0;
/// Bright pass strength per unit of "Bright Scale" above [`BRIGHT_SCALE_BASE`], and the
/// most it reaches [engineering choice, fitted to the original's frames 2026-11-07, #1540:
/// 2 on the Strip at night, on what the threshold below lets through].
pub const BRIGHT_PASS_PER_SCALE: f32 = 0.4;
pub const BRIGHT_PASS_MAX: f32 = 2.0;
/// The HDR value (brightest channel, linear, before the tonemapper) over which a pixel
/// feeds the bright pass, and the soft knee around it [engineering choice, 2026-11-07,
/// #1540: neon tubes such as Gomorrah's are far over it, held to 16 at the pass's input;
/// cut-out signs stay under it (the Lucky 38's letters at 6), so their letters stay apart].
pub const BRIGHT_PASS_THRESHOLD: f32 = 7.0;
pub const BRIGHT_PASS_KNEE: f32 = 0.25;
/// The bright pass's blur step: a Gaussian about 17 x this quarter-size texels wide
/// [engineering choice, 2026-11-07: with only tubes feeding it, 1 gives them the width they
/// had; 0.5 from the owner's 2026-10-25 choice stays for a modifier's lower clamp below].
pub const BRIGHT_PASS_STEP: f32 = 1.0;
/// The bright pass while a modifier lowers Bright Clamp ([`modified_bright_pass`]): lamps
/// bloom over a sharp picture, as in the birth scene, so it takes all that is over white
/// [engineering choice, the owner's frames 2026-10-25 and 2026-11-02].
pub const CLAMPED_PASS_PER_SCALE: f32 = 0.08;
pub const CLAMPED_PASS_MAX: f32 = 1.0;
pub const CLAMPED_PASS_THRESHOLD: f32 = 1.0;
pub const CLAMPED_PASS_STEP: f32 = 0.5;

/// The strength of the bright pass ([`BrightPass`]) added to the light glow for a "Bright
/// Scale" above the Mojave's: none up to [`BRIGHT_SCALE_BASE`], then
/// [`BRIGHT_PASS_PER_SCALE`] per unit, up to [`BRIGHT_PASS_MAX`] (docs/spec-notes/world.md
/// §6 "HDR and bloom"). The Strip's night adapter (NVTheStripNightIS) sets Bright Scale 7,
/// and the original's neon there throws halos far wider than the light glow's
/// [observed: fx_audit fx_strip_b, owner's frame 2026-10-25]; only what is brighter than
/// [`BRIGHT_PASS_THRESHOLD`] feeds the pass, so the rest of the picture keeps its look
/// [hypothesis].
pub fn bright_pass(scale: f32) -> f32 {
    (BRIGHT_PASS_PER_SCALE * (scale - BRIGHT_SCALE_BASE)).clamp(0.0, BRIGHT_PASS_MAX)
}

/// The bright pass of the light glow's HDR view: what is brighter than a threshold, blurred
/// wide and added back before the tonemapper (`bright_pass_hdr`), so a thin neon tube far
/// over white still throws a halo. Same layout as [`PostEffects`]: x threshold, y knee,
/// z strength (0 none), w minus the blur's step in quarter-size texels ([`BRIGHT_PASS_STEP`]):
/// negative because the composite this shares with [`PostEffects`] sharpens by a positive w.
#[derive(Component, ExtractComponent, Clone, Copy, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct BrightPass {
    pub params: Vec4,
}

impl Default for BrightPass {
    fn default() -> Self {
        BrightPass { params: Vec4::new(BRIGHT_PASS_THRESHOLD, BRIGHT_PASS_KNEE, 0.0, -BRIGHT_PASS_STEP) }
    }
}

/// The most the image space modifiers raise the light glow to (Bevy's bloom intensity)
/// [engineering choice: CGCameraFlashISFX multiplies Bright Scale by 5 and Bright Clamp by
/// 0.1, which this reading turns into a factor of 50; a full-strength glow is the flash].
pub const GLOW_MODIFIED_MAX: f32 = 1.0;

/// The light glow's strength with the image space modifiers on the screen: the image
/// space's ([`glow_intensity`]) times the modifiers' change to Bright Scale, up to
/// [`GLOW_MODIFIED_MAX`]; never below the image space's own when the modifiers raise it
/// [hypothesis: image-modifiers.md §11]. Their change to Bright Clamp goes to the bright
/// pass ([`modified_bright_pass`]): the light glow scatters every pixel, so at full
/// strength it blurs the whole picture, while a lower clamp lets more of what is bright
/// glow [observed: the birth scene (CG00BirthBaseISFX, Bright Scale ×2, Bright Clamp ×0.2)
/// blurred out entirely through the light glow, where the original keeps the people and
/// the frame sharp under blooming lamps; owner's TTW run and Fallout 3 frame, 2026-11-02].
pub fn modified_glow(base: f32, scale_ratio: f32) -> f32 {
    if (scale_ratio - 1.0).abs() < 1e-4 {
        return base;
    }
    (base * scale_ratio).clamp(0.0, GLOW_MODIFIED_MAX.max(base))
}

/// What the bright pass does this frame: its strength, threshold and blur step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassShape {
    pub strength: f32,
    pub threshold: f32,
    pub step: f32,
}

/// The bright pass ([`bright_pass`]) with the modifiers on the screen: the image space's
/// Bright Scale times the modifiers' change to it, divided by their change to Bright Clamp
/// ("the clamp for which lum levels bloom": a lower clamp lets more glow [documented: GECK
/// wiki ImageSpace]; the division is ours [hypothesis]). A lowered clamp also takes the
/// lower threshold ([`CLAMPED_PASS_THRESHOLD`]); the rest of the picture stays sharp.
pub fn modified_bright_pass(scale: f32, scale_ratio: f32, clamp_ratio: f32) -> PassShape {
    let s = scale * scale_ratio / clamp_ratio.max(0.01);
    if clamp_ratio < 1.0 - 1e-4 {
        return PassShape { strength: (CLAMPED_PASS_PER_SCALE * (s - BRIGHT_SCALE_BASE)).clamp(0.0, CLAMPED_PASS_MAX), threshold: CLAMPED_PASS_THRESHOLD, step: CLAMPED_PASS_STEP };
    }
    PassShape { strength: bright_pass(s), threshold: BRIGHT_PASS_THRESHOLD, step: BRIGHT_PASS_STEP }
}

/// Set the light glow's strength on [`ImageSpaceGlow`] cameras from the image space now,
/// and the bright pass ([`bright_pass`]) that goes with a high "Bright Scale".
/// Live overlay tuning multipliers for Bloom knee, HDR BrightPass & Physical halation (`post.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PostTuning {
    pub bloom_knee_scale: f32,
    pub bright_pass_scale: f32,
    /// Enable Physical lighting wide low-frequency solar halation base boost (`#6073`).
    pub physical_halation: bool,
}

impl Default for PostTuning {
    fn default() -> Self {
        Self {
            bloom_knee_scale: 1.0,
            bright_pass_scale: 1.0,
            physical_halation: true,
        }
    }
}

fn image_space_glow(
    sky: Option<Res<crate::sky::SkyState>>,
    screen: Option<Res<crate::imagespace::ScreenModifiers>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    tuning: Option<Res<PostTuning>>,
    mut cams: Query<(&mut bevy::post_process::bloom::Bloom, Option<&mut BrightPass>), With<ImageSpaceGlow>>,
    mut told: Local<f32>,
) {
    let Some(sky) = sky else { return };
    let ratio = |i: usize| screen.as_deref().map_or(1.0, |s| s.hdr_ratio(i));
    let hdr = &sky.cinematic().hdr;
    let physical = nvf_assets::authored::physical_pbr();
    let interior = sky.interior.is_some();
    let base_intensity = effective_glow_intensity(
        modified_glow(glow_intensity(hdr), ratio(fnv_world::imagespace::HDR_BRIGHT_SCALE)),
        physical,
        interior,
    );
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let bloom_preset = presets.as_deref().map_or(
        crate::tone_presets::BloomSlot::default(),
        |t| t.effective_bloom(in_studio, interior, sky.sun_elevation()),
    );
    let mut pass = modified_bright_pass(hdr.v[fnv_world::imagespace::HDR_BRIGHT_SCALE], ratio(fnv_world::imagespace::HDR_BRIGHT_SCALE), ratio(fnv_world::imagespace::HDR_BRIGHT_CLAMP));
    if let Some(t) = tuning.as_deref() {
        pass.strength = (pass.strength * t.bright_pass_scale).clamp(0.0, 4.0);
    }
    if (pass.strength - *told).abs() > 0.05 {
        info!("light glow: bright pass {:.2} (Bright Scale {:.1})", pass.strength, hdr.v[fnv_world::imagespace::HDR_BRIGHT_SCALE]);
        *told = pass.strength;
    }
    let mut want_bloom = glow_bloom_with_preset(base_intensity, bloom_preset, physical, interior);
    if physical && !tuning.as_deref().map_or(true, |t| t.physical_halation) {
        let (_, low_freq) = glow_with_preset(base_intensity, bloom_preset);
        want_bloom.low_frequency_boost = halation_boost(GLOW_LOW_FREQUENCY_BOOST, low_freq - GLOW_LOW_FREQUENCY_BOOST);
        want_bloom.low_frequency_boost_curvature = bevy::post_process::bloom::Bloom::NATURAL.low_frequency_boost_curvature;
    }
    for (mut b, effects) in &mut cams {
        let changed = b.intensity != want_bloom.intensity
            || b.low_frequency_boost != want_bloom.low_frequency_boost
            || b.low_frequency_boost_curvature != want_bloom.low_frequency_boost_curvature
            || b.prefilter.threshold != want_bloom.prefilter.threshold
            || b.prefilter.threshold_softness != want_bloom.prefilter.threshold_softness
            || b.composite_mode != want_bloom.composite_mode;
        if changed {
            b.intensity = want_bloom.intensity;
            b.low_frequency_boost = want_bloom.low_frequency_boost;
            b.low_frequency_boost_curvature = want_bloom.low_frequency_boost_curvature;
            b.prefilter = want_bloom.prefilter.clone();
            b.composite_mode = want_bloom.composite_mode;
        }
        if let Some(mut e) = effects {
            let params = Vec4::new(pass.threshold, e.params.y, pass.strength, -pass.step);
            if e.params != params {
                e.params = params;
            }
        }
    }
}

/// Rescale [`PostEffects`] from [`PostEffectsBase`] whenever the active visual preset,
/// character creator studio state, per-period bloom override, or base graphics switches change.
fn sync_post_effects_preset(
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    tuning: Option<Res<PostTuning>>,
    sky: Option<Res<crate::sky::SkyState>>,
    mut was_studio: Local<bool>,
    mut last_bloom: Local<Option<crate::tone_presets::BloomSlot>>,
    mut cams: Query<(Ref<PostEffectsBase>, &mut PostEffects)>,
) {
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let studio_changed = in_studio != *was_studio;
    *was_studio = in_studio;
    let (interior, sun_elev) = sky.as_deref().map_or((false, 0.0), |s| (s.interior.is_some(), s.sun_elevation()));
    let (bloom, post) = presets.as_deref().map_or(
        (crate::tone_presets::BloomSlot::default(), crate::tone_presets::PostPreset::default()),
        |t| {
            let p = t.effective_values(in_studio);
            (p.bloom.resolve(interior, sun_elev), p.post)
        },
    );
    let knee_scale = tuning.as_deref().map_or(1.0, |t| t.bloom_knee_scale);
    let bloom_changed = last_bloom.is_none_or(|prev| prev != bloom);
    *last_bloom = Some(bloom);
    let preset_changed = studio_changed
        || bloom_changed
        || presets.as_ref().is_some_and(|p| p.is_changed())
        || tuning.as_ref().is_some_and(|t| t.is_changed());
    for (base, mut fx) in &mut cams {
        if !preset_changed && !base.is_changed() {
            continue;
        }
        let mut want = PostEffects::with_preset(base.0, bloom, post);
        if (knee_scale - 1.0).abs() > 1e-4 {
            want.params.y = (want.params.y * knee_scale).clamp(0.01, 1.0);
        }
        if fx.params != want.params {
            fx.params = want.params;
        }
    }
}

pub struct PostPlugin;

impl Plugin for PostPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "post.wesl");
        app.init_resource::<PostTuning>()
            .add_plugins((
            ExtractComponentPlugin::<PostEffects>::default(),
            UniformComponentPlugin::<PostEffects>::default(),
            ExtractComponentPlugin::<BrightPass>::default(),
            UniformComponentPlugin::<BrightPass>::default(),
        ))
        .add_systems(PostUpdate, (image_space_glow, sync_post_effects_preset));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(Render, (prepare::<PostEffects>, prepare::<BrightPass>).chain().in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, bright_pass_hdr.in_set(Core3dSystems::PostProcess).after(bevy::post_process::bloom::bloom).before(tonemapping))
            .add_systems(
                Core3d,
                post_pass
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .after(crate::ssao::ao_pass)
                    .after(crate::taa::taa_pass)
                    .after(bevy::anti_alias::fxaa::fxaa)
                    .after(bevy::anti_alias::smaa::smaa)
                    .after(crate::shafts::shafts_pass)
                    .before(crate::imagespace::blur_pass),
            );
    }
}

#[derive(Resource)]
pub(crate) struct PostPipelines {
    /// One texture, sampler, uniform (bright, blurs); and with the glow (composite).
    single: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    base: RenderPipelineDescriptor,
    /// bright, blur_across, blur_down (all into GLOW_FORMAT).
    glow: [CachedRenderPipelineId; 3],
    /// The same for the HDR bright pass: bright_hdr, blur_across_fine, blur_down_fine.
    glow_hdr: [CachedRenderPipelineId; 3],
    composite: HashMap<TextureFormat, CachedRenderPipelineId>,
}

/// A view's textures and composite pipeline for one pass: `C` is [`PostEffects`] (on the
/// tonemapped picture) or [`BrightPass`] (on the HDR picture).
#[derive(Component)]
pub(crate) struct PostView<C> {
    composite: CachedRenderPipelineId,
    /// The picture's format the composite pipeline was built for.
    format: TextureFormat,
    /// Quarter-size textures: the bright part and its blur go back and forth.
    a: CachedTexture,
    b: CachedTexture,
    pass: std::marker::PhantomData<C>,
}

const GLOW_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

fn init_pipelines(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>, cache: Res<PipelineCache>) {
    let tex = || texture_2d(TextureSampleType::Float { filterable: true });
    let single = BindGroupLayoutDescriptor::new(
        "post_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), uniform_buffer::<PostEffects>(true))),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "post_composite_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), uniform_buffer::<PostEffects>(true), tex())),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });
    let base = RenderPipelineDescriptor {
        label: Some("post_pipeline".into()),
        layout: vec![single.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://nvforever/post.wesl"), ..default() }),
        ..default()
    };
    let queue = |entries: [&str; 3]| {
        entries.map(|entry| {
            let mut d = base.clone();
            if let Some(f) = d.fragment.as_mut() {
                f.entry_point = Some(entry.to_string().into());
                f.targets = vec![Some(ColorTargetState { format: GLOW_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
            }
            cache.queue_render_pipeline(d)
        })
    };
    let glow = queue(["bright", "blur_across", "blur_down"]);
    let glow_hdr = queue(["bright_hdr", "blur_across_fine", "blur_down_fine"]);
    commands.insert_resource(PostPipelines { single, composite_layout, sampler, base, glow, glow_hdr, composite: HashMap::default() });
}

fn prepare<C: Component>(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<PostPipelines>,
    mut textures: ResMut<TextureCache>,
    mut transient: Option<ResMut<crate::vram_transient::TransientAliasCache>>,
    device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedView), With<C>>,
) {
    for (entity, view) in &views {
        let format = view.target_format;
        let composite = match pipelines.composite.get(&format) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                d.layout = vec![pipelines.composite_layout.clone()];
                if let Some(f) = d.fragment.as_mut() {
                    f.entry_point = Some("composite".into());
                    f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.composite.insert(format, id);
                id
            }
        };
        let size = (view.viewport.zw() / 4).max(UVec2::ONE);
        let mut quarter = |label: &'static str| {
            let desc = TextureDescriptor {
                label: Some(label),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: GLOW_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            };
            match transient.as_deref_mut() {
                Some(alias) => alias.get(&device, &mut textures, crate::vram_transient::TransientPassGroup::PostGlow, desc),
                None => textures.get(&device, desc),
            }
        };
        let a = quarter("post_glow_a");
        let b = quarter("post_glow_b");
        commands.entity(entity).insert(PostView::<C> { composite, format, a, b, pass: std::marker::PhantomData });
    }
}

fn draw(ctx: &mut RenderContext, label: &'static str, target: &TextureView, pipeline: &bevy::render::render_resource::RenderPipeline, bind_group: &bevy::render::render_resource::BindGroup, offset: u32) {
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[offset]);
    pass.draw(0..3, 0..1);
}

#[derive(Default)]
pub(crate) struct PostBindGroupCache {
    single: Vec<((bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup)>,
    composite: Vec<((bevy::render::render_resource::TextureViewId, bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup)>,
}

impl PostBindGroupCache {
    fn get_or_insert<K: PartialEq>(
        cache: &mut Vec<(K, bevy::render::render_resource::BindGroup)>,
        key: K,
        create: impl FnOnce() -> bevy::render::render_resource::BindGroup,
    ) -> bevy::render::render_resource::BindGroup {
        if let Some((_, bg)) = cache.iter().find(|(k, _)| *k == key) {
            return bg.clone();
        }
        if cache.len() >= 12 {
            cache.clear();
        }
        let bg = create();
        cache.push((key, bg.clone()));
        bg
    }
}

/// The bright part of the picture, blurred (when `bloom`), then the picture written back
/// with it added (and sharpened, by the uniform's w).
#[allow(clippy::too_many_arguments)]
fn glow_and_composite<C>(
    ctx: &mut RenderContext,
    target: &ViewTarget,
    pv: &PostView<C>,
    pipelines: &PostPipelines,
    cache: &PipelineCache,
    device: &RenderDevice,
    binding: bevy::render::render_resource::BindingResource,
    buf_id: bevy::render::render_resource::BufferId,
    offset: u32,
    bloom: bool,
    hdr: bool,
    label: &'static str,
    bg_cache: &mut PostBindGroupCache,
) {
    let Some(composite) = cache.get_render_pipeline(pv.composite) else { return };
    let ids = if hdr { &pipelines.glow_hdr } else { &pipelines.glow };
    let glow: Option<Vec<_>> = ids.iter().map(|id| cache.get_render_pipeline(*id)).collect();
    let Some(glow) = glow else { return };
    let single: BindGroupLayout = cache.get_bind_group_layout(&pipelines.single);
    // GPU time of the pass (recorded with --log-frame-times, graphics.rs).
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), label);
    let post = target.post_process_write();
    if bloom {
        let bright = PostBindGroupCache::get_or_insert(&mut bg_cache.single, (post.source.id(), buf_id), || {
            device.create_bind_group("post_bright", &single, &BindGroupEntries::sequential((post.source, &pipelines.sampler, binding.clone())))
        });
        draw(ctx, "post_bright_pass", &pv.a.default_view, glow[0], &bright, offset);
        let across = PostBindGroupCache::get_or_insert(&mut bg_cache.single, (pv.a.default_view.id(), buf_id), || {
            device.create_bind_group("post_across", &single, &BindGroupEntries::sequential((&pv.a.default_view, &pipelines.sampler, binding.clone())))
        });
        draw(ctx, "post_blur_across_pass", &pv.b.default_view, glow[1], &across, offset);
        let down = PostBindGroupCache::get_or_insert(&mut bg_cache.single, (pv.b.default_view.id(), buf_id), || {
            device.create_bind_group("post_down", &single, &BindGroupEntries::sequential((&pv.b.default_view, &pipelines.sampler, binding.clone())))
        });
        draw(ctx, "post_blur_down_pass", &pv.a.default_view, glow[2], &down, offset);
    }
    let layout = cache.get_bind_group_layout(&pipelines.composite_layout);
    let bind_group = PostBindGroupCache::get_or_insert(&mut bg_cache.composite, (post.source.id(), pv.a.default_view.id(), buf_id), || {
        device.create_bind_group("post_composite", &layout, &BindGroupEntries::sequential((post.source, &pipelines.sampler, binding, &pv.a.default_view)))
    });
    draw(ctx, "post_composite_pass", post.destination, composite, &bind_group, offset);
    span.end(ctx.command_encoder());
}

pub(crate) fn post_pass(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<PostEffects>, &PostEffects, &PostView<PostEffects>)>,
    pipelines: Res<PostPipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<PostEffects>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
    mut bg_cache: Local<PostBindGroupCache>,
) {
    let (target, index, effects, pv) = view.into_inner();
    let (bloom, sharpen) = (effects.params.z > 0.0, effects.params.w > 0.0);
    if (!bloom && !sharpen) || !crate::ssao::format_matches(target, pv.format) {
        return;
    }
    let (Some(binding), Some(buf)) = (uniforms.uniforms().binding(), uniforms.uniforms().buffer()) else { return };
    glow_and_composite(&mut ctx, target, pv, &pipelines, &cache, &device, binding, buf.id(), index.index(), bloom, false, "nvf_bloom_sharpen", &mut bg_cache);
}

/// The light glow's bright pass ([`BrightPass`]) on the HDR picture, before the tonemapper.
pub(crate) fn bright_pass_hdr(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<BrightPass>, &BrightPass, &PostView<BrightPass>)>,
    pipelines: Res<PostPipelines>,
    cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<BrightPass>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
    mut bg_cache: Local<PostBindGroupCache>,
) {
    let (target, index, pass, pv) = view.into_inner();
    if pass.params.z <= 0.0 || !crate::ssao::format_matches(target, pv.format) {
        return;
    }
    let (Some(binding), Some(buf)) = (uniforms.uniforms().binding(), uniforms.uniforms().buffer()) else { return };
    glow_and_composite(&mut ctx, target, pv, &pipelines, &cache, &device, binding, buf.id(), index.index(), true, true, "nvf_bright_pass", &mut bg_cache);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_world::imagespace::{Hdr, HDR_BRIGHT_SCALE};

    #[test]
    fn glow_follows_bright_scale() {
        let at = |scale: f32| {
            let mut h = Hdr::default();
            h.v[HDR_BRIGHT_SCALE] = scale;
            glow_intensity(&h)
        };
        assert_eq!(at(2.0), GLOW_INTENSITY);
        assert!((at(2.4) - GLOW_INTENSITY * 1.2).abs() < 1e-6);
        assert_eq!(at(10.0), GLOW_INTENSITY * 2.0);
        assert_eq!(at(0.1), GLOW_INTENSITY * 0.5);
        assert_eq!(at(0.0), GLOW_INTENSITY);
    }

    #[test]
    fn bright_pass_only_above_the_mojaves_bright_scale() {
        assert_eq!(bright_pass(2.0), 0.0);
        assert_eq!(bright_pass(1.0), 0.0);
        // The Strip's night adapter, Bright Scale 7.
        assert!((bright_pass(7.0) - 2.0).abs() < 1e-6);
        assert_eq!(bright_pass(1000.0), BRIGHT_PASS_MAX);
    }

    #[test]
    fn a_lower_bright_clamp_feeds_the_bright_pass_not_the_whole_picture() {
        // The birth scene: the room's Bright Scale 1.6, CG00BirthBaseISFX ×2 and clamp ×0.2.
        let base = GLOW_INTENSITY * 0.8;
        assert!((modified_glow(base, 2.0) - base * 2.0).abs() < 1e-6);
        assert_eq!(modified_bright_pass(1.6, 2.0, 0.2), PassShape { strength: CLAMPED_PASS_MAX, threshold: CLAMPED_PASS_THRESHOLD, step: CLAMPED_PASS_STEP });
        // No modifier: as the image space has it.
        assert_eq!(modified_glow(base, 1.0), base);
        assert_eq!(modified_bright_pass(7.0, 1.0, 1.0), PassShape { strength: bright_pass(7.0), threshold: BRIGHT_PASS_THRESHOLD, step: BRIGHT_PASS_STEP });
    }

    #[test]
    fn physical_interiors_restrain_double_bloom_and_glow() {
        let std_fx = PostEffects::new_with_hdr_glow(true, true, false);
        let phys_fx = PostEffects::new_with_hdr_glow(true, true, true);
        assert!(phys_fx.params.x > std_fx.params.x && phys_fx.params.z < std_fx.params.z);
        assert!((effective_glow_intensity(0.10, true, true) - 0.06).abs() < 1e-6);
        assert_eq!(effective_glow_intensity(0.10, true, false), 0.10);
        assert_eq!(effective_glow_intensity(0.10, false, true), 0.10);
    }
    #[test]
    fn physical_bloom_uses_hdr_prefilter_and_keeps_vanilla_bit_identical() {
        use bevy::post_process::bloom::{Bloom, BloomCompositeMode};
        let vanilla = bloom_for_mode(GLOW_INTENSITY, false, false);
        assert_eq!(vanilla.intensity, GLOW_INTENSITY);
        assert_eq!(vanilla.low_frequency_boost, GLOW_LOW_FREQUENCY_BOOST);
        assert_eq!(vanilla.prefilter.threshold, 0.0);
        assert_eq!(vanilla.prefilter.threshold_softness, 0.0);
        assert_eq!(vanilla.composite_mode, BloomCompositeMode::EnergyConserving);
        assert_eq!(vanilla.low_frequency_boost_curvature, Bloom::NATURAL.low_frequency_boost_curvature);

        let phys_out = bloom_for_mode(GLOW_INTENSITY, true, false);
        assert_eq!(phys_out.composite_mode, BloomCompositeMode::Additive);
        assert!(phys_out.prefilter.threshold > 1.0, "only super-bright HDR light feeds wide bloom");
        assert!(phys_out.prefilter.threshold_softness > 0.0);
        assert!(phys_out.low_frequency_boost >= 0.45);
        assert!(phys_out.intensity > 0.0 && phys_out.intensity < GLOW_INTENSITY);

        let phys_in = bloom_for_mode(GLOW_INTENSITY * 0.6, true, true);
        assert_eq!(phys_in.composite_mode, BloomCompositeMode::Additive);
        assert!(phys_in.low_frequency_boost < phys_out.low_frequency_boost);
        assert!(phys_in.intensity < phys_out.intensity);
    }

    #[test]
    fn visual_preset_bloom_and_sharpening_respect_switches_and_default_noop() {
        let base = PostEffects::new_with_hdr_glow(true, true, false).params;
        assert_eq!(
            PostEffects::with_preset(base, crate::tone_presets::BloomSlot::default(), crate::tone_presets::PostPreset::default()).params,
            base,
            "default preset is bit-identical"
        );
        let bloom = crate::tone_presets::BloomSlot { intensity: 1.5, threshold: -0.1, halation: 0.25 };
        let post = crate::tone_presets::PostPreset { sharpening: 0.5, ..Default::default() };
        let scaled = PostEffects::with_preset(base, bloom, post).params;
        assert!((scaled.x - (base.x - 0.1)).abs() < 1e-6);
        assert!((scaled.z - base.z * 1.5).abs() < 1e-6);
        assert!((scaled.w - base.w * 0.5).abs() < 1e-6);

        // Off graphics switches remain off regardless of preset multipliers.
        let bloom_off = PostEffects::new_with_hdr_glow(false, false, false).params;
        let still_off = PostEffects::with_preset(bloom_off, bloom, post).params;
        assert_eq!(still_off.z, 0.0);
        assert_eq!(still_off.w, 0.0);

        // HDR glow scaling + halation boost.
        assert_eq!(glow_with_preset(0.09, crate::tone_presets::BloomSlot::default()), (0.09, GLOW_LOW_FREQUENCY_BOOST));
        let (gi, lf) = glow_with_preset(0.09, bloom);
        assert!((gi - 0.135).abs() < 1e-6 && (lf - 0.25).abs() < 1e-6);
    }

    /// The fields `image_space_glow` copies onto the camera's bloom, bit for bit.
    fn same_glow_bloom(a: &bevy::post_process::bloom::Bloom, b: &bevy::post_process::bloom::Bloom) -> bool {
        a.intensity.to_bits() == b.intensity.to_bits()
            && a.low_frequency_boost.to_bits() == b.low_frequency_boost.to_bits()
            && a.low_frequency_boost_curvature.to_bits() == b.low_frequency_boost_curvature.to_bits()
            && a.prefilter.threshold.to_bits() == b.prefilter.threshold.to_bits()
            && a.prefilter.threshold_softness.to_bits() == b.prefilter.threshold_softness.to_bits()
            && a.composite_mode == b.composite_mode
    }

    #[test]
    fn default_preset_halation_gives_bloom_for_mode_exactly() {
        let default = crate::tone_presets::BloomSlot::default();
        for physical in [false, true] {
            for interior in [false, true] {
                let want = bloom_for_mode(GLOW_INTENSITY, physical, interior);
                let got = glow_bloom_with_preset(GLOW_INTENSITY, default, physical, interior);
                assert!(same_glow_bloom(&got, &want), "physical {physical}, interior {interior}");
            }
        }
        // A preset that changes only the strength leaves the mode's boost alone too.
        let stronger = crate::tone_presets::BloomSlot { intensity: 1.5, ..Default::default() };
        for physical in [false, true] {
            let want = bloom_for_mode(GLOW_INTENSITY, physical, false).low_frequency_boost;
            assert_eq!(glow_bloom_with_preset(GLOW_INTENSITY, stronger, physical, false).low_frequency_boost.to_bits(), want.to_bits());
        }
    }

    #[test]
    fn physical_halation_adds_to_the_modes_boost_clamped_to_the_larger_of_range_top_and_mode() {
        let top = crate::tone_presets::BLOOM_HALATION_RANGE.1;
        assert_eq!(top, 0.7);
        let preset = |halation: f32| crate::tone_presets::BloomSlot { halation, ..Default::default() };
        let boost = |halation: f32, interior: bool| glow_bloom_with_preset(GLOW_INTENSITY, preset(halation), true, interior).low_frequency_boost;

        // Under the cap: the sum.
        assert!((boost(0.1, false) - (PHYSICAL_BLOOM_LOW_FREQ_BOOST + 0.1)).abs() < 1e-6);
        assert!((boost(0.25, true) - (PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_BOOST + 0.25)).abs() < 1e-6);
        // Over it: held to the larger of 0.7 and the mode's boost (0.58 outdoors, so 0.7).
        assert_eq!(boost(0.25, false), top.max(PHYSICAL_BLOOM_LOW_FREQ_BOOST));
        assert_eq!(boost(0.7, true), top.max(PHYSICAL_BLOOM_INTERIOR_LOW_FREQ_BOOST));
        // A mode boost above 0.7 is the cap itself: a preset never lowers the mode's wrap.
        assert_eq!(halation_boost(0.9, 0.25), 0.9);
        assert_eq!(halation_boost(0.9, 0.0), 0.9);
        // Display values start from GLOW_LOW_FREQUENCY_BOOST, as the preset alone did.
        let display = glow_bloom_with_preset(GLOW_INTENSITY, preset(0.25), false, false).low_frequency_boost;
        assert!((display - (GLOW_LOW_FREQUENCY_BOOST + 0.25)).abs() < 1e-6);
    }
}
