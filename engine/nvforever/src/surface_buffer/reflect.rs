//! Screen-space reflections on authored materials (#6151, slice S3, the surface buffer's first
//! reader; docs/design/graphics-enhanced.md §3.28 "The reader") [design]. NVForever's own, not a
//! fact about the original, whose look has no ambient specular (docs/design/layer3.md).
//!
//! - **The row**, Screen-space reflections (experimental) ([`KEY`]), Graphics > Detail and
//!   Distance after Reflections on authored materials: off in every preset (the fork owner's
//!   decision, 2026-12-12), read at the start ([`set_run`], main.rs), greyed while Authored
//!   materials or Reflections on authored materials is off (nvf_settings_layout `NEEDS`), and,
//!   while off, greyed where the adapter cannot draw the buffer's formats with the view's
//!   samples ([`status`]); its note gives the memory it takes at the view's size and samples
//!   ([`note_now`]). On with a cube to reflect ([`running`]), it is what puts the surface buffer
//!   on (surface_buffer.rs `decide`) and it keeps the world view HDR (graphics.rs `apply`).
//! - **The reach** ([`REACH_KEY`], a slider right after the row, greyed unless it is on): the
//!   perceptual roughness from which the reflections add nothing ([`ReflectionReach`]); they fade
//!   in over [`FADE_WIDTH`] below it. Applies at once (the pass's uniform), from 0.30 to 0.90 in
//!   steps of 0.05, 0.60 by default [design: to be tuned by eye; the fork owner's decision of
//!   2026-12-12 to reach the rough surfaces today's packs have].
//! - **The pass** ([`surface_reflections`]; surface_reflections.wesl), on the world camera's view
//!   with the buffer, after the opaque pass, the buffer's first-sample resolve and the skin pass,
//!   before the transmissive pass and FSR's capture of the opaque picture: the main texture is
//!   copied ([`ReflectView::copy`]; on a multisampled view its samples are resolved into the copy
//!   by a pass that draws nothing, as the transmission texture is), a pyramid of 2x2 averages is
//!   built over it (up to [`MAX_LEVELS`] levels; surface_reflections_downsample.wesl), then one
//!   full-screen triangle adds `trust x W x (hit - cube term)` to the main colour attachment
//!   (additive blending; on a multisampled view to the samples on sample 0's surface,
//!   [`same_surface_mask`]), the hit read at the level the
//!   reflection's cone covers. The march's numbers, the trust's fades and their CPU mirror are
//!   below ([`trust`], [`amount`], [`cone_level`], [`cone_trust`]).
//! - **The self-test** ([`SELF_TEST_AID`], builds with `dev-aids`): the hit is replaced by the cube
//!   term, every pixel of the main pass is drawn (adding zero), and a compute pass compares the
//!   picture before and after (surface_reflections_check.wesl); every [`CHECK_EVERY`] seconds one
//!   line says how many pixels changed, which must be 0, and how many were traced.
//! - **The test panel** ([`PANEL_AID`], builds with `dev-aids`): a smooth generated metal panel
//!   (nvf_assets `mount_pack_panel`, the mount pack's `metal20`) laid flat in front of the world
//!   camera, so a run with the generated sets has a surface to trace.

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::NvfSurfaceBuffer;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::light::EnvironmentMapLight;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_sized, texture_2d, texture_2d_multisampled, texture_cube, texture_depth_2d, texture_depth_2d_multisampled,
    uniform_buffer,
    uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState,
    Buffer, BufferInitDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, FilterMode, FragmentState, LoadOp, MipmapFilterMode, MultisampleState,
    Operations, Origin3d, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderAdapter, RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, GpuImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;
use nvf_play::settings::Slider;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::fly::FlyCam;

/// The row's key, label and note (the note within the page's budget,
/// `nvf_play::settings::NOTE_BUDGET`; our words).
pub(crate) const KEY: &str = "screen-space-reflections";
pub(crate) const LABEL: &str = "Screen-space reflections (experimental)";
pub(crate) const NOTE: &str =
    "On: pack materials also reflect the screen, not only the sky and lamps. Costs frame rate and memory. Takes effect at the next start. Not in the original.";
/// The command-line switch the row weighs against the INI at the start.
pub(crate) const SWITCHES: &str = "--graphics-only";

/// The reach slider's key, label and note (our words).
pub(crate) const REACH_KEY: &str = "screen-space-reflections-reach";
pub(crate) const REACH_LABEL: &str = "Reflection reach";
pub(crate) const REACH_NOTE: &str =
    "How rough a surface may be and still show screen reflections. Higher reaches duller surfaces, at more cost and with softer reflections.";
/// The reach's range and step (perceptual roughness), its default, and how far below it the
/// reflections start to fade [design: to be tuned by eye].
pub(crate) const REACH_LEAST: f32 = 0.30;
pub(crate) const REACH_MOST: f32 = 0.90;
pub(crate) const REACH_STEP: f32 = 0.05;
pub(crate) const REACH_DEFAULT: f32 = 0.60;
pub(crate) const FADE_WIDTH: f32 = 0.15;

/// The self-test aid: `1` replaces each hit by the cube's own term and counts the pixels that
/// changed ([`CHECK_EVERY`]); unset, empty or `0` leaves it off. Read once at the start.
pub(crate) const SELF_TEST_AID: &str = "NVF_PLAY_DEBUG_SSR_SELF_TEST";
/// The roughness aid: `full,none` (for example `0.3,0.45`), the roughness under which the pass
/// is at full strength and the one from which it adds nothing, both in 0..1, full below none. It
/// overrides the reach slider.
pub(crate) const ROUGHNESS_AID: &str = "NVF_PLAY_DEBUG_SSR_ROUGHNESS";
/// The test panel aid: `1` lays the generated smooth metal panel in front of the world camera
/// (module notes); needs the mount pack (`NVF_PLAY_TEST_PBR_MOUNT_PACK=1`).
pub(crate) const PANEL_AID: &str = "NVF_PLAY_DEBUG_SSR_PANEL";
/// The developer view: `1` draws what the pass found per pixel over the whole screen after the
/// post-processing (surface_reflections.wesl `trace_view`: red the hit's trust, green the level
/// read, blue where the guard holds the change, dim blue a miss, dark purple a pixel not traced)
/// and says every [`CHECK_EVERY`] seconds how many pixels were traced, hit and held by the guard
/// ([`view_line`]). Needs the pass running (the row on, a cube to reflect).
pub(crate) const VIEW_AID: &str = "NVF_PLAY_DEBUG_SSR_VIEW";

/// [design] The trust kept where the light-probe array has room probes in the view (mark 2): a
/// room probe may have taken the view cube's place there, so the cube term this pass takes away
/// (the view's cube) may not be what was added; half the change is a hedge, not a measure.
pub(crate) const PROBE_TRUST: f32 = 0.5;

/// The march (surface_reflections.wesl, the same names; modelled on water.wesl's `ssr`, with
/// smaller first steps for surfaces near the eye) [design: tuned by eye, not yet against a pack]:
/// steps along the ray in view space, the first [`FIRST`] units, each [`GROWTH`] times the last.
pub(crate) const STEPS: u32 = 28;
pub(crate) const FIRST: f32 = 8.0;
pub(crate) const GROWTH: f32 = 1.2;
/// Halvings of the step that went behind the depth.
pub(crate) const REFINE: u32 = 4;
/// A sample is a hit while the ray is behind the depth by less than this many steps ...
pub(crate) const THICKNESS_STEP: f32 = 1.5;
/// ... plus this many units (else the ray passed behind something it does not touch).
pub(crate) const THICKNESS_UNITS: f32 = 16.0;
/// The trust's fades ([`trust`]): the hit's distance from the picture's edge in UV ...
pub(crate) const EDGE_FADE: f32 = 0.08;
/// ... the ray's view-space z toward the camera (unit direction; from start to end) ...
pub(crate) const FACING_START: f32 = 0.2;
pub(crate) const FACING_END: f32 = 0.6;
/// ... the share of the march spent (from here to its end) ...
pub(crate) const MARCH_FADE_START: f32 = 0.6;
/// ... and the depth gap at the hit over the thickness of the last halving's interval ([`hit_gap`];
/// from here to 1).
pub(crate) const GAP_FADE_START: f32 = 0.5;
/// The blur [design: tuned by eye, not yet against a pack]: the cone's half-angle has the tangent
/// `CONE_SCALE x roughness` (Bevy's, perceptual squared); its width at the hit in pixels picks
/// the pyramid's level (log2), held to the highest level whose footprint's corners lie on the
/// hit's surface (depth within `LEAK_TOLERANCE` of the hit's, relative; [`guarded_level`]); a
/// cone wider than the top level
/// by `CONE_FADE` levels is not trusted at all.
pub(crate) const CONE_SCALE: f32 = 1.0;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const LEAK_TOLERANCE: f32 = 0.05;
pub(crate) const CONE_FADE: f32 = 2.0;
/// The leak guard's corners lie `PROBE_SCALE x 2^level` pixels from the hit on each axis
/// at a whole level ([`level_reach`]).
pub(crate) const PROBE_SCALE: f32 = 1.5;
/// A multisampled view: a sample of a pixel takes the pixel's change only where the buffer's target
/// 0 has a mark there and a normal whose cosine with sample 0's is at least this (about 26
/// degrees) [design: samples of one triangle share their values exactly; this only needs to part
/// an object standing on the traced surface from it].
pub(crate) const SAME_SURFACE_COS: f32 = 0.9;
/// The pyramid's levels at most (the copy itself the first): the top level's texel covers 128 x
/// 128 pixels; also the leak guard's most steps (`GUARD_STEPS`).
pub(crate) const MAX_LEVELS: u32 = 8;

/// The main texture's format of an HDR view (the buffer is on HDR views alone), which the pass
/// draws into and copies.
const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
/// The copy's bytes a pixel (`Rgba16Float`).
pub(crate) const COPY_BYTES: u64 = 8;
/// Seconds between two self-test counts said.
pub(crate) const CHECK_EVERY: f32 = 3.0;
/// The count's words: the self-test's three and a spare (surface_reflections_check.wesl), then the
/// developer view's four (surface_reflections_view.wesl `count`).
pub(crate) const COUNT_WORDS: usize = 8;
/// Seconds of real time before the test panel is laid (the world camera placed).
const PANEL_AFTER: f32 = 4.0;

// ---------------------------------------------------------------------------------------------
// The run's state.

static ROW: AtomicBool = AtomicBool::new(false);
static CUBE: AtomicBool = AtomicBool::new(false);

/// The run's row (read at the start, main.rs) and whether the world camera gets a reflection cube
/// this run (Reflections on authored materials running, nvf_assets `reflection_cube::enabled`).
pub(crate) fn set_run(row: bool, cube: bool) {
    ROW.store(row, Ordering::Relaxed);
    CUBE.store(cube, Ordering::Relaxed);
}

/// The pass runs this run: the row on and a cube to reflect (without one the NIF main pass marks
/// nothing, S2's writer).
pub(crate) fn running() -> bool {
    ROW.load(Ordering::Relaxed) && CUBE.load(Ordering::Relaxed)
}

/// The start line.
pub(crate) fn start_line(row: bool, cube: bool) -> String {
    match (row, cube) {
        (false, _) => "screen-space reflections: off (setting)".to_string(),
        (true, false) => "screen-space reflections: off (the row is on, but no reflection cube this run: Reflections on authored materials off, or no pack set with an _orm)".to_string(),
        (true, true) => format!(
            "screen-space reflections: on ({STEPS} steps from {FIRST} units growing {GROWTH}x, {REFINE} halvings, thickness {THICKNESS_STEP} steps + {THICKNESS_UNITS} units, about {:.0} units; hits blurred by the cone from a pyramid of up to {MAX_LEVELS} levels)",
            march_reach()
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// The reach.

/// The reach: the perceptual roughness from which the reflections add nothing (module notes).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ReflectionReach(pub f32);

impl Default for ReflectionReach {
    fn default() -> Self {
        ReflectionReach(REACH_DEFAULT)
    }
}

impl ExtractResource<RenderApp> for ReflectionReach {
    type Source = ReflectionReach;

    fn extract_resource(source: &Self::Source) -> Self {
        *source
    }
}

impl ReflectionReach {
    /// The steps from the least to the most.
    const STEPS: usize = 12;

    /// The slider's part (0 to 1) for the reach.
    pub(crate) fn part(self) -> f32 {
        ((self.0 - REACH_LEAST) / (REACH_MOST - REACH_LEAST)).clamp(0.0, 1.0)
    }

    /// The reach of a part, at its nearest step.
    pub(crate) fn from_part(part: f32) -> ReflectionReach {
        let step = (part.clamp(0.0, 1.0) * Self::STEPS as f32).round();
        ReflectionReach(REACH_LEAST + step * REACH_STEP)
    }

    /// A part as the page and the log show it: the roughness, two decimals.
    pub(crate) fn shown(part: f32) -> String {
        format!("{:.2}", ReflectionReach::from_part(part).0)
    }

    /// Full strength under the first, nothing from the second.
    pub(crate) fn cut(self) -> (f32, f32) {
        ((self.0 - FADE_WIDTH).max(0.0), self.0)
    }
}

/// The reach slider (13 steps; [`ReflectionReach`], made when it is not there yet: the INI is
/// read before every plugin's resource may exist).
pub(crate) fn reach_slider() -> Slider {
    Slider::choice(
        ReflectionReach::STEPS + 1,
        |w| w.get_resource::<ReflectionReach>().copied().unwrap_or_default().part(),
        |w, v| {
            let next = ReflectionReach::from_part(v);
            match w.get_resource_mut::<ReflectionReach>() {
                Some(mut r) => {
                    r.set_if_neq(next);
                }
                None => w.insert_resource(next),
            }
        },
        ReflectionReach::shown,
    )
}

/// The cut the pass uses: the aid's, else the reach's, else the default reach's.
pub(crate) fn cut_now(settings: Option<&PassSettings>, reach: Option<&ReflectionReach>) -> (f32, f32) {
    settings.and_then(|s| s.aid_cut).unwrap_or_else(|| reach.copied().unwrap_or_default().cut())
}

/// The reach's line.
pub(crate) fn reach_line(cut: (f32, f32), aid: bool) -> String {
    let from = if aid { format!(", from the developer aid {ROUGHNESS_AID}; the slider is not used") } else { String::new() };
    format!("screen-space reflections: reach {:.2} (full strength under {:.2}{from})", cut.1, cut.0)
}

// ---------------------------------------------------------------------------------------------
// The march, the blur and the trust, the CPU mirror of surface_reflections.wesl.

/// How far the march reaches: the sum of its steps.
pub(crate) fn march_reach() -> f32 {
    (0..STEPS).map(|i| FIRST * GROWTH.powi(i as i32)).sum()
}

/// The share of the march spent at its step `i` (0 the first; surface_reflections.wesl `march`):
/// the steps before it, so the last step's trust is small but not 0 and a hit there still counts.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn march_spent(i: u32) -> f32 {
    i as f32 / STEPS as f32
}

/// One sample of the march (surface_reflections.wesl `march`): the ray at view distance `ray_z`
/// over the depth there, `scene_z` (`None` for the sky or a first-person shape, which are never
/// hit and say nothing of the ray), with the thickness `thickness`, `seen_front` whether the ray
/// has been seen in front of a world surface since it last went behind one by the thickness or
/// more. Returns that flag after the sample and whether the sample is a hit. The CPU mirror, for
/// the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn march_sample(seen_front: bool, ray_z: f32, scene_z: Option<f32>, thickness: f32) -> (bool, bool) {
    let Some(scene_z) = scene_z else { return (seen_front, false) };
    let behind = ray_z - scene_z;
    if behind <= 0.0 {
        (true, false)
    } else if behind >= thickness {
        (false, false)
    } else {
        (seen_front, seen_front)
    }
}

/// The march's sample positions along the ray for stratum `j` (surface_reflections.wesl `march`):
/// at T(i + 1 - j) of the sum T(x) = FIRST (GROWTH^x - 1) / (GROWTH - 1), i from 0; `j` 0 (a view
/// with temporal anti-aliasing) gives FIRST, FIRST + FIRST x GROWTH, ..., a `j` in 0..1 puts each
/// sample within its step. The CPU mirror, for the tests (the shader adds the steps one by one).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn march_positions(j: f32) -> Vec<f32> {
    let sum = |x: f32| FIRST * (GROWTH.powf(x) - 1.0) / (GROWTH - 1.0);
    (0..STEPS).map(|i| sum(i as f32 + 1.0 - j)).collect()
}

/// The march's stratum of pixel (`x`, `y`) on a view without temporal anti-aliasing
/// (surface_reflections.wesl `stratum`) [design]: one of nine, laid as a 3 x 3 tile, so every 3 x 3
/// window of pixels (the filter's) holds each stratum once; fixed from frame to frame, so a still
/// view without a temporal filter does not shimmer. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn stratum(x: u32, y: u32) -> f32 {
    const ORDER: [u32; 9] = [0, 7, 3, 6, 5, 2, 4, 1, 8];
    (ORDER[(x % 3 + 3 * (y % 3)) as usize] as f32 + 0.5) / 9.0
}

/// The filter on a view without temporal anti-aliasing (surface_reflections.wesl
/// `filter_reflections`) [design: tuned on paper, not yet by eye]: a neighbour's weight falls to
/// nothing as its view depth leaves the pixel's by this share of it (from half of it) ...
pub(crate) const FILTER_DEPTH: f32 = 0.03;
/// ... and as its perceptual roughness leaves the pixel's by this much (from half of it; S3's
/// fifth fix round): its change holds the cube's term at its own roughness's level and the hit at
/// its own cone's, so a smooth trim's change is not mixed into the duller paint beside it.
pub(crate) const FILTER_ROUGHNESS: f32 = 0.1;

/// The weight of a neighbour in the filter (surface_reflections.wesl `filter_weight`): `z` and `zq`
/// the pixel's and the neighbour's view depths, `cos` the cosine between their buffer normals
/// (from 1 down to [`SAME_SURFACE_COS`]), `r` and `rq` their perceptual roughnesses; the 3 x 3
/// binomial kernel (1 2 1) multiplies it. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn filter_weight(z: f32, zq: f32, cos: f32, r: f32, rq: f32) -> f32 {
    (1.0 - smoothstep(0.5 * FILTER_DEPTH, FILTER_DEPTH, (zq - z).abs() / z))
        * smoothstep(SAME_SURFACE_COS, 1.0, cos)
        * (1.0 - smoothstep(0.5 * FILTER_ROUGHNESS, FILTER_ROUGHNESS, (rq - r).abs()))
}

/// One traced pixel of the filter's 3 x 3 (surface_reflections.wesl `filter_mean`), the pixel
/// itself at (0, 0). The CPU mirror's, for the tests.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct FilterTap {
    pub dx: i32,
    pub dy: i32,
    /// Its change before its share and weight, trust x cone x (hit - cube term).
    pub delta: Vec3,
    /// Its view depth.
    pub z: f32,
    /// The cosine between its buffer normal and the pixel's.
    pub cos: f32,
    /// Its perceptual roughness.
    pub roughness: f32,
    /// Its point lies on the pixel's plane (the geometric normal; [`on_own_plane`]'s tolerance).
    pub on_plane: bool,
}

/// The filter's result at a pixel (view depth `z`, perceptual roughness `roughness`) from the
/// traced pixels of its 3 x 3: the weighted mean of their `delta`, the pixel's own where nothing
/// weighs. A neighbour off the pixel's plane is left out (a face parallel to the pixel's a step
/// above it, which the depth weight and the normal let through: a vise's base plate 2 units above
/// a bench top at 150 units is 1.3 % nearer, inside the depth weight's full 1.5 %), and one that
/// weighs nothing is skipped, not added times 0 (0 x a change that overflowed the half floats is
/// not 0). Both since S3's fifth fix round. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn filtered(z: f32, roughness: f32, own: Vec3, taps: &[FilterTap]) -> Vec3 {
    let (sum, weight) = taps.iter().fold((Vec3::ZERO, 0.0f32), |(sum, weight), t| {
        let w = ((2 - t.dx.abs()) * (2 - t.dy.abs())) as f32 * filter_weight(z, t.z, t.cos, roughness, t.roughness);
        if w <= 0.0 || !t.on_plane { (sum, weight) } else { (sum + w * t.delta, weight + w) }
    });
    if weight > 0.0 { sum / weight } else { own }
}

/// The standard sample locations of a multisampled pixel, from its top left corner in pixels (y
/// down), sample 0 first, for 2, 4 and 8 samples (surface_reflections.wesl `standard_location`)
/// [documented: the Vulkan specification, Multisampling, "Standard Sample Locations",
/// Vulkan-Docs chapters/primsrast.adoc (read 2026-12-12); Direct3D's standard pattern is the same;
/// hypothesis: wgpu's other back ends place their samples so too, not checked].
pub(crate) const STANDARD_LOCATIONS: [&[(f32, f32)]; 3] = [
    &[(0.75, 0.75), (0.25, 0.25)],
    &[(0.375, 0.125), (0.875, 0.375), (0.125, 0.625), (0.625, 0.875)],
    &[(0.5625, 0.3125), (0.4375, 0.6875), (0.8125, 0.5625), (0.3125, 0.1875), (0.1875, 0.8125), (0.0625, 0.4375), (0.6875, 0.9375), (0.9375, 0.0625)],
];

/// Where sample `s` of `count` lies in its pixel ([`STANDARD_LOCATIONS`]); the centre for a count
/// they do not list. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn standard_location(count: u32, s: u32) -> Vec2 {
    let table = match count {
        2 => STANDARD_LOCATIONS[0],
        4 => STANDARD_LOCATIONS[1],
        8 => STANDARD_LOCATIONS[2],
        _ => return Vec2::splat(0.5),
    };
    let (x, y) = table[(s as usize).min(table.len() - 1)];
    Vec2::new(x, y)
}

/// The march's start (surface_reflections.wesl `march`): the origin counts as in front of a world
/// surface, so a surface the ray meets within its first step (a rail standing on the traced top, a
/// vise's base) can be hit. Until S3's fourth fix round it did not, and next to such a contact the
/// boundary between hit and miss was dotted. A ray a normal map tips under its own surface is kept
/// from hitting it by the geometric normal instead ([`above_trust`], [`on_own_plane`]).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FRONT_AT_ORIGIN: bool = true;

/// One sample of the march as the shader takes it: [`march_sample`], except that a sample whose
/// surface is the origin's own (`own_plane`, [`on_own_plane`]) is never a hit and leaves what the
/// ray was seen as. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn march_sample_own(seen_front: bool, ray_z: f32, scene_z: Option<f32>, thickness: f32, own_plane: bool) -> (bool, bool) {
    match march_sample(seen_front, ray_z, scene_z, thickness) {
        (_, true) if own_plane => (seen_front, false),
        other => other,
    }
}

/// The march's halvings of the step that hit (surface_reflections.wesl `march`): from the interval
/// `lo..hi` along the ray, [`REFINE`] times the midpoint `m` is asked `at(m)`, which gives whether
/// the ray there is behind a world surface and whether that surface is the origin's own
/// ([`on_own_plane`]); behind a surface not its own pulls `hi` back to `m`, anything else moves
/// `lo` up. Until S3's fifth fix round the origin's own surface pulled `hi` back too, so a hit
/// within the first step on a concave surface could land on the origin's own surface with a gap
/// of about 0 and be trusted. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn refine(mut lo: f32, mut hi: f32, at: impl Fn(f32) -> (bool, bool)) -> (f32, f32) {
    for _ in 0..REFINE {
        let m = 0.5 * (lo + hi);
        match at(m) {
            (true, false) => hi = m,
            _ => lo = m,
        }
    }
    (lo, hi)
}

/// The ray against the surface it leaves [design: tuned on paper, not yet by eye]: the trust fades
/// in over a cosine of [`ABOVE_FADE`] above the geometric plane (about 3 degrees) ...
pub(crate) const ABOVE_FADE: f32 = 0.05;
/// ... and a sample's surface within `PLANE_UNITS + PLANE_SHARE x the origin's distance +
/// PLANE_SLOPE x its distance from the origin` of the origin's plane is the origin's own.
pub(crate) const PLANE_UNITS: f32 = 0.5;
pub(crate) const PLANE_SHARE: f32 = 0.002;
pub(crate) const PLANE_SLOPE: f32 = 0.02;

/// The trust a ray keeps by its cosine with the surface's geometric normal (surface_reflections.wesl
/// `trace_reflections`): none under the plane or along it (not marched), full from
/// [`ABOVE_FADE`]. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn above_trust(cos: f32) -> f32 {
    if cos <= 0.0 { 0.0 } else { smoothstep(0.0, ABOVE_FADE, cos) }
}

/// [design: tuned on paper, S3's fifth fix round, a slope since its review] An axis of the
/// geometric normal whose two neighbours both lie behind the pixel in depth (or both before it),
/// the nearer's depth jump more than this times the sideways step to it, is a ridge or a feature
/// one pixel wide (a rail before a wall): neither neighbour is on its surface, so the buffer's
/// normal is taken ([`depth_normal`]). The step is measured at the pixel's depth (the neighbour
/// taken along its own view ray to it: one pixel's width there, about 0.1-0.2 % of the distance at
/// 720p), so a rail one pixel wide standing more than about a pixel's width proud of the wall
/// behind it is a ridge. One nearer the wall keeps the geometric normal, tilted from the wall's
/// normal by at most about 45 degrees at the screen's centre (under the first rule, a jump of 1 %
/// of the distance, about 5-8 pixels' width, up to about 80). Off the axis that bound loosens
/// [design: reasoning on paper, not measured]: the neighbour whose sideways step perspective
/// shortens (toward the centre for a pixel before both its neighbours, away from it for one
/// behind both) lies a step of about `w (1 - t s)` sideways (`w` one pixel's width, `t` the
/// tangent off the axis, `s` the jump over `w`), so where it is the nearer one just under the
/// limit the normal tilts by about 87 degrees from the wall's normal at a tangent of 1 (`s` 0.95;
/// 42 from the view ray) and past 90 farther out (about 116 at 1.5, `s` 0.99; 60 from the view
/// ray), still turned to the eye. Measured
/// between the two points instead, the step off the screen's centre grows with the jump (by the
/// jump times the tangent of the pixel's angle off the axis), and from about 45 degrees off it no
/// jump would be steep enough. A plane's two neighbours lie on opposite sides; a gently curved
/// surface's at its nearest pixel on the same side at a slope of about the step over twice the
/// radius (a pipe of radius 5 at 300 units, a step of about 0.5: about 0.05), so only a curve under
/// half a pixel in radius trips, where the depth says nothing of its normal anyway.
pub(crate) const RIDGE_SLOPE: f32 = 1.0;

/// The geometric normal at a pixel (surface_reflections.wesl `depth_normal`): `o` the pixel's
/// view-space point, the neighbours' points to the right, left, below and above on the screen
/// (`None` off the rectangle, the sky or a first-person shape); on each axis the neighbour nearer
/// `o` in depth, the normal facing the eye; `fallback` (the buffer's normal) where an axis has no
/// neighbour, is a ridge (both neighbours on one side in depth, the nearer's jump steeper than
/// [`RIDGE_SLOPE`] against the sideways step to it at `o`'s depth) or the differences are parallel. Until S3's fifth fix
/// round a pixel one pixel wide in front of a wall took the wall across the jump on that axis, and
/// its normal came out nearly at right angles to the view ray. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn depth_normal(o: Vec3, right: Option<Vec3>, left: Option<Vec3>, down: Option<Vec3>, up: Option<Vec3>, fallback: Vec3) -> Vec3 {
    let side = |q: Option<Vec3>| q.map(|q| (q - o, (q - o).z.abs()));
    let ridge = |a: (Vec3, f32), b: (Vec3, f32)| {
        let near = if a.1 <= b.1 { a } else { b };
        let q = o + near.0;
        a.0.z * b.0.z > 0.0 && near.1 > RIDGE_SLOPE * (q.truncate() * (o.z / q.z) - o.truncate()).length()
    };
    let pick = |ahead: Option<(Vec3, f32)>, behind: Option<(Vec3, f32)>| match (ahead, behind) {
        (Some(a), Some(b)) if ridge(a, b) => None,
        (Some(a), Some(b)) => Some(if a.1 <= b.1 { a.0 } else { -b.0 }),
        (Some(a), None) => Some(a.0),
        (None, Some(b)) => Some(-b.0),
        (None, None) => None,
    };
    let (Some(dx), Some(dy)) = (pick(side(right), side(left)), pick(side(down), side(up))) else { return fallback };
    let c = dx.cross(dy);
    if c.length_squared() <= 1.0e-12 * dx.length_squared() * dy.length_squared() {
        return fallback;
    }
    let n = c.normalize();
    if n.dot(o) > 0.0 { -n } else { n }
}

/// Whether the surface point `q` is the origin's own: within the tolerance of the plane through
/// `o` with normal `n` (surface_reflections.wesl `on_own_plane`). The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn on_own_plane(q: Vec3, o: Vec3, n: Vec3) -> bool {
    (q - o).dot(n).abs() <= PLANE_UNITS + PLANE_SHARE * -o.z + PLANE_SLOPE * q.distance(o)
}

/// The depth gap at a hit over the thickness of the march's last halving's interval
/// (surface_reflections.wesl `march`'s `gap`): `behind` how far the ray is behind the depth at the
/// refined hit, `lo` and `hi` the interval's ends along the ray. A ray that crossed the surface
/// within the interval is behind it by about the interval at most; one that was already behind
/// it before is not. Until S3's fourth fix round the gap was measured against the coarse step's
/// thickness (1.5 steps + 16 units, about 90 units by the tenth step), so a ray passing 45 units
/// behind the near face of an edge was fully trusted (isolated dark dots on a shelf under a bench
/// top). The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn hit_gap(behind: f32, lo: f32, hi: f32) -> f32 {
    behind.max(0.0) / ((hi - lo) * THICKNESS_STEP + THICKNESS_UNITS)
}

/// WGSL's `smoothstep`.
#[cfg_attr(not(test), allow(dead_code))]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The trust in a hit (surface_reflections.wesl `trust`): `uv` the hit in the main pass's
/// rectangle, `dz` the ray's view-space z (toward the camera above 0), `spent` the share of the
/// march's steps taken, `gap` the depth gap at the hit over the thickness there. The CPU mirror,
/// for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn trust(uv: Vec2, dz: f32, spent: f32, gap: f32) -> f32 {
    let edge = uv.x.min(1.0 - uv.x).min(uv.y.min(1.0 - uv.y));
    smoothstep(0.0, EDGE_FADE, edge)
        * (1.0 - smoothstep(FACING_START, FACING_END, dz))
        * (1.0 - smoothstep(MARCH_FADE_START, 1.0, spent))
        * (1.0 - smoothstep(GAP_FADE_START, 1.0, gap))
}

/// The share of a hit's change a pixel takes by its roughness and mark (as surface_reflections.wesl
/// computes its `amount`): none without data (mark 0) or from the reach (`cut.1`) up, full under
/// `cut.0`, [`PROBE_TRUST`] of it with the room probes (mark 2). The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn amount(perceptual_roughness: f32, mark: u32, cut: (f32, f32)) -> f32 {
    if mark == 0 || perceptual_roughness >= cut.1 {
        return 0.0;
    }
    (1.0 - smoothstep(cut.0, cut.1, perceptual_roughness)) * if mark == 2 { PROBE_TRUST } else { 1.0 }
}

/// Bevy's floor on the perceptual roughness (vendored bevy_pbr pbr_lighting.wesl
/// `perceptualRoughnessToRoughness`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const BEVY_ROUGHNESS_FLOOR: f32 = 0.089;
/// The floor under Physical lighting (lights/display_shader.rs `ROUGHNESS_FLOOR_EDIT`;
/// surface_reflections.wesl `PHYSICAL_ROUGHNESS_FLOOR`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const PHYSICAL_ROUGHNESS_FLOOR: f32 = 0.045;

/// The floor the forward shading puts on the perceptual roughness, which the pass takes too
/// (surface_reflections.wesl `perceptual_roughness_to_roughness`; until #8336 Bevy's under
/// Physical lighting as well, a cone up to (0.089 / 0.045)^2, about 3.9 times, wider on a mirror).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn roughness_floor(physical: bool) -> f32 {
    if physical { PHYSICAL_ROUGHNESS_FLOOR } else { BEVY_ROUGHNESS_FLOOR }
}

/// The cone's level at a hit before the pyramid's top and the leak guard (surface_reflections.wesl
/// `hit_level`'s `wanted`): `floor` the roughness floor ([`roughness_floor`]), `t` the distance
/// along the ray, `z` the hit's view-space depth, `focal_px` the projection's focal length in
/// pixels. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn cone_level(floor: f32, perceptual_roughness: f32, t: f32, z: f32, focal_px: f32) -> f32 {
    let clamped = perceptual_roughness.clamp(floor, 1.0);
    let width = 2.0 * t * CONE_SCALE * clamped * clamped * focal_px / z.max(1.0e-3);
    width.max(1.0).log2()
}

/// How far a trilinear read at `level` reaches from the hit, in pixels on each axis
/// (surface_reflections.wesl `level_reach`): at n + f it takes 1 - f of level n, whose texels
/// reach [`PROBE_SCALE`] x 2^n, and f of level n + 1, reaching twice that; the share-weighted sum,
/// continuous and rising with the level. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn level_reach(level: f32) -> f32 {
    let n = level.floor();
    PROBE_SCALE * n.exp2() * (1.0 + level - n)
}

/// The leak guard's halvings between the last clear level and the first that is not
/// (surface_reflections.wesl `GUARD_HALVINGS`): the level follows the distance to the nearest
/// depth edge in steps of 1/8 of a level.
pub(crate) const GUARD_HALVINGS: u32 = 3;

/// The level the leak guard leaves (surface_reflections.wesl `guarded_level`): `level` (the
/// cone's, at most the top) where `clear(reach)` says the corners at its [`level_reach`] lie on the
/// hit's surface; else the highest level whose reach is clear, found out from the hit level by
/// level (1, 2, ..., up to the first not clear, below `ceil(level)`) and then by
/// [`GUARD_HALVINGS`] halvings between the last clear level and that one; never below 0. Before
/// S3's fourth fix round the level dropped by whole levels, so a hit a few pixels nearer a depth
/// edge than its neighbour read a level sharper. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn guarded_level(level: f32, clear: impl Fn(f32) -> bool) -> f32 {
    if level <= 0.0 || clear(level_reach(level)) {
        return level.max(0.0);
    }
    let (mut lo, mut hi) = (0.0f32, level.ceil());
    for k in 1..=MAX_LEVELS {
        let k = k as f32;
        if k >= hi {
            break;
        }
        if !clear(level_reach(k)) {
            hi = k;
            break;
        }
        lo = k;
    }
    for _ in 0..GUARD_HALVINGS {
        let mid = 0.5 * (lo + hi);
        if clear(level_reach(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    level.min(lo)
}

/// How much a cone of `level` is trusted with a pyramid whose top level is `top`
/// (surface_reflections.wesl `cone`). The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn cone_trust(level: f32, top: f32) -> f32 {
    1.0 - smoothstep(top, top + CONE_FADE, level)
}

/// The fog's share of W the writer stores (nvf_assets surface_buffer.wesl
/// `nvf_surface_fog_share`): the post-lighting step `step` on white less on black, per channel,
/// held to [0, 1], its secant from black to white [design: approximate outdoors, §3.28]. The CPU
/// mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fog_share(step: impl Fn(Vec3) -> Vec3) -> Vec3 {
    (step(Vec3::ONE) - step(Vec3::ZERO)).clamp(Vec3::ZERO, Vec3::ONE)
}

/// The samples a multisampled pixel's change goes to (surface_reflections.wesl `same_surface`, its
/// sample mask): sample 0, whose surface was traced, and each other sample of `samples` (its mark
/// and its decoded normal, in sample order from sample 0) with a mark and a normal within
/// [`SAME_SURFACE_COS`] of sample 0's `n0`. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn same_surface_mask(n0: Vec3, samples: &[(u32, Vec3)]) -> u32 {
    samples.iter().enumerate().take(32).skip(1).fold(1u32, |mask, (s, &(mark, n))| {
        if mark != 0 && n.dot(n0) >= SAME_SURFACE_COS { mask | (1 << s) } else { mask }
    })
}

/// The samples a multisampled pixel's change goes to with the parallel-face guard
/// (surface_reflections.wesl `same_surface`): [`same_surface_mask`]'s rule, and each sample's
/// point (its view-space point at its own place in the pixel with its own depth; `None` for the
/// sky or a first-person shape) on sample 0's plane, through `o` with the geometric normal `n`
/// ([`on_own_plane`]'s tolerance). Until S3's fourth fix round the normal alone decided, so a face
/// parallel to the traced one (a vise's base plate, a rail's top) took sample 0's change. The CPU
/// mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn same_surface_mask_planar(n0: Vec3, o: Vec3, n: Vec3, samples: &[(u32, Vec3, Option<Vec3>)]) -> u32 {
    samples.iter().enumerate().take(32).skip(1).fold(1u32, |mask, (s, &(mark, normal, point))| {
        let on = point.is_some_and(|q| on_own_plane(q, o, n));
        if mark != 0 && normal.dot(n0) >= SAME_SURFACE_COS && on { mask | (1 << s) } else { mask }
    })
}

/// What the pass adds to one channel of a picture value `picture` (surface_reflections.wesl, its
/// output): `change = trust x W x (hit - cube)`, held to `-picture` at the least, a guard so the
/// picture never goes below zero. The guard is not what keeps the result at or above the picture
/// without the cube's light: W holding every factor the forward shading put on the cube's light
/// (the ambient occlusion's too, nvf_assets nif_material.wesl `nvf_surface_cube_ao`) does. The CPU
/// mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn added(picture: f32, trust: f32, w: f32, hit: f32, cube: f32) -> f32 {
    (trust * w * (hit - cube)).max(-picture)
}

/// One axis of the odd-aware mip pyramid box filter (surface_reflections_downsample.wesl
/// `axis_weights`): weights `(w0, w1, w2)` for source texels `2*i`, `2*i + 1`, `2*i + 2`
/// (clamped to `src - 1`) producing destination texel `i` in `0..max(src / 2, 1)`. The CPU mirror,
/// for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn downsample_axis_weights(src: u32, i: u32) -> [f32; 3] {
    if src <= 1 {
        return [1.0, 0.0, 0.0];
    }
    if (src & 1) == 0 {
        return [0.5, 0.5, 0.0];
    }
    let n = src / 2;
    let denom = src as f32;
    [(n - i) as f32 / denom, n as f32 / denom, (i + 1) as f32 / denom]
}

/// One level of the odd-aware mip pyramid (surface_reflections_downsample.wesl `downsample`) from
/// a `width` x `height` row-major source image. The CPU mirror, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn downsample_level(width: u32, height: u32, src: &[Vec4]) -> (u32, u32, Vec<Vec4>) {
    let dst_w = (width / 2).max(1);
    let dst_h = (height / 2).max(1);
    let mut dst = Vec::with_capacity((dst_w * dst_h) as usize);
    let last_x = width.saturating_sub(1);
    let last_y = height.saturating_sub(1);
    for y in 0..dst_h {
        let wy = downsample_axis_weights(height, y);
        for x in 0..dst_w {
            let wx = downsample_axis_weights(width, x);
            let mut sum = Vec4::ZERO;
            for (dy, &weight_y) in wy.iter().enumerate() {
                if weight_y == 0.0 {
                    continue;
                }
                let sy = (y * 2 + dy as u32).min(last_y);
                let mut row = Vec4::ZERO;
                for (dx, &weight_x) in wx.iter().enumerate() {
                    if weight_x == 0.0 {
                        continue;
                    }
                    let sx = (x * 2 + dx as u32).min(last_x);
                    row += weight_x * src[(sy * width + sx) as usize];
                }
                sum += weight_y * row;
            }
            dst.push(sum);
        }
    }
    (dst_w, dst_h, dst)
}

// ---------------------------------------------------------------------------------------------
// The developer aids.

/// Whether a switch aid asks (`1`); `Err` with the warning for an unknown value (which leaves it
/// off).
pub(crate) fn switch_asked(name: &str, value: Option<&str>) -> Result<bool, String> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(false),
        Some("1") => Ok(true),
        Some(other) => Err(format!("{name}={other:?} is not 1 or 0; it stays off")),
    }
}

/// The roughness cut the aid asks for, if any; `Err` with the warning for a value it cannot take
/// (which leaves the reach to the slider).
pub(crate) fn roughness_cut(value: Option<&str>) -> Result<Option<(f32, f32)>, String> {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(None) };
    let parsed: Option<(f32, f32)> = text.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
    match parsed {
        Some((full, none)) if (0.0..=1.0).contains(&full) && (0.0..=1.0).contains(&none) && full < none => Ok(Some((full, none))),
        _ => Err(format!("{ROUGHNESS_AID}={text:?} is not two roughnesses 0..1, the first below the second; the reach slider is used")),
    }
}

// ---------------------------------------------------------------------------------------------
// Memory, the lines and the row's facts.

/// The pyramid's levels at a main texture of `width` x `height`: down to one texel, at most
/// [`MAX_LEVELS`].
pub(crate) fn pyramid_levels(width: u32, height: u32) -> u32 {
    (u32::BITS - width.max(height).max(1).leading_zeros()).min(MAX_LEVELS)
}

/// The bytes of the colour copy with its pyramid at a main texture of `width` x `height`, and
/// under the self-test its second copy (one level).
pub(crate) fn copy_bytes(width: u32, height: u32, self_test: bool) -> u64 {
    let pyramid: u64 = (0..pyramid_levels(width, height)).map(|k| COPY_BYTES * u64::from((width >> k).max(1)) * u64::from((height >> k).max(1))).sum();
    pyramid + if self_test { COPY_BYTES * u64::from(width) * u64::from(height) } else { 0 }
}

/// The bytes of the filter's texture at a main texture of `width` x `height` on a view without
/// temporal anti-aliasing (`filtered`; [`ReflectView::changes`], `Rgba16Float`), else none.
pub(crate) fn filter_bytes(width: u32, height: u32, filtered: bool) -> u64 {
    if filtered { COPY_BYTES * u64::from(width) * u64::from(height) } else { 0 }
}

/// The bytes the row takes in all at a main texture of `width` x `height` drawn with `samples`
/// samples: the surface buffer's textures, the colour pyramid and, on a view without temporal
/// anti-aliasing (`filtered`), the filter's texture.
pub(crate) fn total_bytes(width: u32, height: u32, samples: u32, filtered: bool) -> u64 {
    super::bytes_at(width, height, samples) + copy_bytes(width, height, false) + filter_bytes(width, height, filtered)
}

/// The active main-pass rectangle `(origin, size)` inside a main texture of `main_size`, matching
/// `ExtractedView::main_pass_viewport` and clamped inside `main_size`.
pub(crate) fn main_pass_rect(viewport: UVec4, over: Option<UVec2>, main_size: UVec2) -> (UVec2, UVec2) {
    let main_size = main_size.max(UVec2::ONE);
    let origin = viewport.xy().min(main_size - UVec2::ONE);
    let rect = over.unwrap_or(viewport.zw()).min(main_size - origin).max(UVec2::ONE);
    (origin, rect)
}

/// The colour copy's source origin in the main texture and its own size: on a single-sample view,
/// the active main-pass rectangle alone (so upscalers and render scale build the mip pyramid over
/// the rendered pixels with no black padding); on a multisampled view, `take_picture` resolves the
/// whole multisampled attachment into level 0, so the copy stays at `main_size` from the origin.
pub(crate) fn copy_rect(viewport: UVec4, over: Option<UVec2>, main_size: UVec2, samples: u32) -> (UVec2, UVec2) {
    if samples > 1 {
        (UVec2::ZERO, main_size.max(UVec2::ONE))
    } else {
        main_pass_rect(viewport, over, main_size)
    }
}

/// Whether a view has a temporal filter of its own (temporal anti-aliasing, or an active temporal
/// upscaler: FSR / MetalFX, DLSS, SGSR 2 — not Bilinear, plain render scale, or an upscaler that
/// fell back to native): the reflections' change then goes straight into the picture; without one
/// it is stratified and filtered ([`filter_line`]).
pub(crate) fn temporal_of(taa: bool, upscale: Option<crate::upscaler::prep::UpscaleSettings>) -> bool {
    taa || matches!(
        upscale,
        Some(
            crate::upscaler::prep::UpscaleSettings::Fsr(_)
                | crate::upscaler::prep::UpscaleSettings::Dlss(_)
                | crate::upscaler::prep::UpscaleSettings::Sgsr2(_)
        )
    )
}

/// The line said the first frame the pass draws on a view and again when its case changes: the
/// spatial filter, or the view's own temporal filter.
pub(crate) fn filter_line(filtered: bool, size: UVec2) -> String {
    if filtered {
        format!(
            "screen-space reflections: filtered (no temporal anti-aliasing on this view: the march's start stratified over 3 x 3 pixels, the change smoothed by an edge-aware 3 x 3 filter; its texture {} at {}x{})",
            megabytes(filter_bytes(size.x, size.y, true)),
            size.x,
            size.y
        )
    } else {
        "screen-space reflections: not filtered (the view's temporal anti-aliasing or upscaler smooths it)".to_string()
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// The line said the first frame the pass draws (and again when the case changes).
pub(crate) fn active_line(samples: u32, size: UVec2, self_test: bool) -> String {
    let case = if samples > 1 { format!("MSAA {samples}x, the samples resolved into the copy") } else { "single-sample".to_string() };
    let test = if self_test { format!("; self-test ({SELF_TEST_AID}): hits replaced by the cube's term") } else { String::new() };
    format!(
        "screen-space reflections: active ({case}; the buffer {} and the colour pyramid ({} levels) {} at {}x{}{test})",
        megabytes(super::bytes_at(size.x, size.y, samples)),
        pyramid_levels(size.x, size.y),
        megabytes(copy_bytes(size.x, size.y, self_test)),
        size.x,
        size.y
    )
}

/// The world camera's size and samples, and whether the adapter can draw the buffer with them,
/// for the row's note and its grey ([`note_now`], [`status`]); kept by [`follow_facts`].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowFacts {
    pub size: Option<UVec2>,
    pub samples: u32,
    /// `None` before the adapter is there.
    pub supported: Option<bool>,
    /// The view has a temporal filter of its own ([`temporal_of`]): no filter's texture.
    pub temporal: bool,
}

/// What the row says in place of its value, greying it: only while it is off (`on` false) and the
/// adapter refused the buffer's formats at the view's samples (so it cannot be turned on with this
/// anti-aliasing); while on it stays live, so it can always be turned off (as rt_settings.rs
/// `refused_status`).
pub(crate) fn refused_status(facts: RowFacts, on: bool) -> Option<&'static str> {
    (!on && facts.supported == Some(false)).then_some(REFUSED)
}

/// The reason a refused row shows (our words).
pub(crate) const REFUSED: &str = "Not with this anti-aliasing on this GPU";
/// The note of a refused row that is on.
pub(crate) const REFUSED_NOTE: &str = "{why}, so this does nothing. It can be turned off, not on again.";
/// The note with the memory at the view's size (the buffer and the colour pyramid), single-sample
/// and multisampled: whole sentences, so a translation never splices a phrase into another.
pub(crate) const MEMORY_NOTE: &str =
    "On: pack materials also reflect the screen. Uses about {mb} at {size}. Takes effect at the next start. Not in the original.";
pub(crate) const MEMORY_NOTE_MSAA: &str = "On: pack materials also reflect the screen. Uses about {mb} at {size} with {samples}x multisampling. Takes effect at the next start. Not in the original.";

/// The row's note now: the refusal while on and refused, else the memory once the view's size is
/// known; `None` (its own note) before.
pub(crate) fn note_of(facts: RowFacts, on: bool) -> Option<String> {
    if on && facts.supported == Some(false) {
        return Some(fnv_util::words::trf(REFUSED_NOTE, &[("why", &fnv_util::words::tr(REFUSED))]));
    }
    // A zero size (the window minimised) is no size to tell (#8336).
    let size = facts.size.filter(|s| s.x > 0 && s.y > 0)?;
    let samples = facts.samples.max(1);
    let (mb, shown_size, count) = (megabytes(total_bytes(size.x, size.y, samples, !facts.temporal)), format!("{}x{}", size.x, size.y), samples.to_string());
    let note = if samples > 1 { MEMORY_NOTE_MSAA } else { MEMORY_NOTE };
    Some(fnv_util::words::trf(note, &[("mb", &mb), ("size", &shown_size), ("samples", &count)]))
}

fn row_on(w: &World) -> bool {
    w.get_resource::<crate::graphics::Graphics>().is_some_and(|g| g.screen_space_reflections)
}

fn status(w: &World) -> Option<&'static str> {
    refused_status(w.get_resource::<RowFacts>().copied().unwrap_or_default(), row_on(w))
}

fn note_now(w: &World) -> Option<String> {
    note_of(w.get_resource::<RowFacts>().copied().unwrap_or_default(), row_on(w))
}

/// The rows' rules on the settings page (settings.rs adds the switch row itself): the row read at
/// the start, its grey and its note now and the facts they read; and the reach slider, which
/// applies at once.
pub(crate) fn add_row_rules(app: &mut App, group: &'static str) {
    nvf_play::settings::set_applies_at_start(app, KEY);
    nvf_play::settings::set_disabled_status(app, KEY, status);
    nvf_play::settings::set_note_now(app, KEY, note_now);
    app.init_resource::<RowFacts>().init_resource::<ReflectionReach>().add_systems(Update, follow_facts);
    nvf_play::settings::add_setting(app, nvf_play::settings::Setting::slider(REACH_KEY, group, REACH_LABEL, REACH_NOTE, reach_slider()));
}

/// The world camera's size and samples and the adapter's answer for them ([`RowFacts`]). It runs
/// every frame with the row off too, so the adapter is asked once a sample count: the buffer's
/// formats are fixed (`NVF_SURFACE_BUFFER_TARGETS`) and so is the adapter, so the answer for a
/// sample count is kept in `answers` and nothing is queried while nothing changed.
#[allow(clippy::type_complexity)]
fn follow_facts(
    cameras: Query<
        (
            &Camera,
            &Msaa,
            Has<crate::taa::TemporalAa>,
            Option<&crate::fsr::FsrUpscaling>,
            Option<&crate::upscaler::DlssUpscaling>,
            Option<&crate::upscaler::sgsr2::Sgsr2Upscaling>,
        ),
        With<FlyCam>,
    >,
    fsr_support: Option<Res<crate::fsr::FsrSupport>>,
    adapter: Option<Res<RenderAdapter>>,
    mut facts: ResMut<RowFacts>,
    mut answers: Local<HashMap<u32, bool>>,
) {
    let Some((camera, msaa, taa, fsr, dlss, sgsr2)) = cameras.iter().next() else { return };
    let samples = msaa.samples();
    let supported =
        adapter.map(|a| *answers.entry(samples).or_insert_with(|| super::samples_supported(samples, |format| a.get_texture_format_features(format))));
    let upscale = (samples == 1).then(|| crate::upscaler::prep::camera_settings(fsr, dlss, sgsr2, fsr_support.is_some_and(|s| s.0))).flatten();
    // A minimised window's zero size keeps the last size told (#8336).
    let size = camera.physical_target_size().filter(|s| s.x > 0 && s.y > 0).or(facts.size);
    let now = RowFacts { size, samples, supported, temporal: temporal_of(taa, upscale) };
    if *facts != now {
        *facts = now;
    }
}

// ---------------------------------------------------------------------------------------------
// The pass.

/// The pass's settings, fixed at the start.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct PassSettings {
    /// The roughness aid's cut, which overrides the reach.
    pub aid_cut: Option<(f32, f32)>,
    pub self_test: bool,
    pub panel: bool,
    /// The developer view ([`VIEW_AID`]).
    pub view: bool,
}

impl PassSettings {
    /// From the aids (warning for a value they cannot take).
    pub(crate) fn from_aids() -> Self {
        let warned = |r: Result<bool, String>| {
            r.unwrap_or_else(|warning| {
                warn!("{warning}");
                false
            })
        };
        let aid_cut = roughness_cut(crate::dev_aids::var(ROUGHNESS_AID).as_deref()).unwrap_or_else(|warning| {
            warn!("{warning}");
            None
        });
        PassSettings {
            aid_cut,
            self_test: warned(switch_asked(SELF_TEST_AID, crate::dev_aids::var(SELF_TEST_AID).as_deref())),
            panel: warned(switch_asked(PANEL_AID, crate::dev_aids::var(PANEL_AID).as_deref())),
            view: warned(switch_asked(VIEW_AID, crate::dev_aids::var(VIEW_AID).as_deref())),
        }
    }
}

/// The uniform's size (surface_reflections.wesl `Ssr`: three `vec4`s).
pub(crate) const UNIFORM_BYTES: usize = 48;

/// The uniform's bytes (surface_reflections.wesl `Ssr`): params, rotation, flags (the self-test,
/// the cube's smallest mip, `stratified` on a view without temporal anti-aliasing, `physical`
/// under Physical lighting, [`roughness_floor`]); 48 bytes.
pub(crate) fn uniform_bytes(cut: (f32, f32), self_test: bool, intensity: f32, rotation: Quat, smallest_mip: u32, stratified: bool, physical: bool) -> [u8; UNIFORM_BYTES] {
    let rotation = rotation.inverse();
    let floats = [cut.0, cut.1, intensity, PROBE_TRUST, rotation.x, rotation.y, rotation.z, rotation.w];
    let words = [u32::from(self_test), smallest_mip, u32::from(stratified), u32::from(physical)];
    let mut bytes = [0u8; UNIFORM_BYTES];
    for (slot, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats.iter().map(|v| v.to_le_bytes()).chain(words.iter().map(|v| v.to_le_bytes()))) {
        *slot = value;
    }
    bytes
}

/// The view's cube, as Bevy hands it to the forward shading (bevy_pbr light_probe
/// `create_render_view_light_probes`): the camera's `EnvironmentMapLight`, used only once both its
/// images are on the GPU.
#[derive(Component, Clone, Copy)]
struct ReflectCube {
    specular: AssetId<Image>,
    diffuse: AssetId<Image>,
    intensity: f32,
    rotation: Quat,
    /// The camera has temporal anti-aliasing (`TemporalAa`); combined with `PreparedUpscale` in
    /// [`prepare`] via [`temporal_of`].
    taa: bool,
}

/// The view's textures for this frame and its uniform, kept from frame to frame ([`prepare`]).
#[derive(Component)]
struct ReflectView {
    /// The main texture before the pass with its pyramid, read for the hits (and level 0 is the
    /// self-test's "before").
    copy: CachedTexture,
    /// The self-test's "after".
    after: Option<CachedTexture>,
    /// On a view without temporal anti-aliasing, each traced pixel's change before its weight,
    /// which the filter reads (surface_reflections.wesl `changes`); `None` with one.
    changes: Option<CachedTexture>,
    /// The developer view's texture ([`VIEW_AID`]).
    shown: Option<CachedTexture>,
    /// Whether the pass wrote `shown` this frame (cleared by [`prepare`], set by
    /// [`surface_reflections`]): [`draw_view`] draws it only then, never a texture the cache
    /// handed over unwritten (the pipelines still compiling, a frame the pass skipped).
    shown_drawn: AtomicBool,
    uniform: Buffer,
    /// The roughness cut in the uniform.
    cut: (f32, f32),
}

/// The layouts, pipelines and the pyramid's sampler.
#[derive(Resource)]
struct ReflectPipelines {
    single: BindGroupLayoutDescriptor,
    multi: BindGroupLayoutDescriptor,
    /// The filter's: the trace's and the changes after them.
    single_filter: BindGroupLayoutDescriptor,
    multi_filter: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    /// One a sample count and kind.
    trace: HashMap<(u32, TraceKind), CachedRenderPipelineId>,
    downsample_layout: BindGroupLayoutDescriptor,
    downsample: CachedRenderPipelineId,
    /// Linear within and between levels, clamped at the edges: the pyramid's reads.
    linear: Sampler,
    check_layout: BindGroupLayoutDescriptor,
    check: Option<CachedComputePipelineId>,
    /// The developer view's picture and count (surface_reflections_view.wesl), with its aid.
    view_layout: BindGroupLayoutDescriptor,
    view_count_layout: BindGroupLayoutDescriptor,
    view: Option<(CachedRenderPipelineId, CachedComputePipelineId)>,
}

/// The self-test's count: made in the main world (where Bevy's readback takes it from), filled in
/// the render world.
#[derive(Resource, Clone)]
struct CheckCounts(Handle<ShaderBuffer>);

impl ExtractResource<RenderApp> for CheckCounts {
    type Source = CheckCounts;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

/// The main world's part: the reach (extracted each frame, said when it changes), the test panel,
/// and the self-test's count and its readback.
pub(super) fn build_main(app: &mut App, settings: PassSettings) {
    app.init_resource::<ReflectionReach>()
        .insert_resource(settings)
        .add_plugins(ExtractResourcePlugin::<ReflectionReach>::default())
        .add_systems(Update, say_reach);
    if settings.panel {
        app.add_systems(Update, place_panel);
    }
    if !settings.self_test && !settings.view {
        return;
    }
    app.add_plugins(ExtractResourcePlugin::<CheckCounts>::default())
        .add_systems(Startup, move |mut commands: Commands, mut buffers: ResMut<Assets<ShaderBuffer>>| {
            let mut buffer = ShaderBuffer::from(vec![0u32; COUNT_WORDS]);
            buffer.buffer_usage |= BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
            commands.insert_resource(CheckCounts(buffers.add(buffer)));
            if settings.self_test {
                info!("screen-space reflections: self-test on (developer aid {SELF_TEST_AID}); the count every {CHECK_EVERY} s");
            }
            if settings.view {
                info!("screen-space reflections: developer view on (developer aid {VIEW_AID}); the count every {CHECK_EVERY} s");
            }
        })
        .add_systems(Update, ask_counts);
}

/// The render world's part.
pub(super) fn build_render(render_app: &mut bevy::app::SubApp, settings: PassSettings) {
    render_app
        .insert_resource(settings)
        .add_systems(RenderStartup, init)
        .add_systems(ExtractSchedule, extract_cube)
        .add_systems(Render, (prepare, reset_counts).in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            surface_reflections
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .after(crate::sss::screen::ScreenSssPass)
                .after(super::skin_sss::SkinSssPassSet)
                .before(bevy::pbr::main_transmissive_pass_3d)
                .before(crate::fsr::capture_opaque),
        );
    // The developer view's picture after the save thumbnail's capture and before the HDR output's
    // expansion, as the surface buffer's view (view.rs `draw`).
    if settings.view {
        render_app.add_systems(
            Core3d,
            draw_view
                .after(Core3dSystems::PostProcess)
                .after(nvf_play::save::SaveShotSystems)
                .before(crate::hdr::hdr_expand)
                .before(bevy::ui_render::ui_pass),
        );
    }
}

/// The reach's line at the start and when it changes.
fn say_reach(reach: Res<ReflectionReach>, settings: Res<PassSettings>, mut said: Local<Option<(f32, f32)>>) {
    let cut = cut_now(Some(&*settings), Some(&*reach));
    if *said != Some(cut) {
        info!("{}", reach_line(cut, settings.aid_cut.is_some()));
        *said = Some(cut);
    }
}

/// The test panel ([`PANEL_AID`]): once, [`PANEL_AFTER`] seconds in, 160 x 160 units of the
/// generated smooth metal laid flat 150 units ahead of the world camera and 50 below its eye
/// (about 18 degrees below the view's middle, inside the frame at 16:9; nearer than the 300
/// units first tried, which put it behind the wall when the camera faced one indoors, the
/// saloon, 2026-12-12). A wall nearer than about 70 units still hides it.
fn place_panel(world: &mut World, mut done: Local<bool>) {
    if *done || world.resource::<Time<Real>>().elapsed_secs() < PANEL_AFTER {
        return;
    }
    let Some(eye) = world.query_filtered::<&GlobalTransform, With<FlyCam>>().iter(world).next().copied() else { return };
    *done = true;
    match nvf_assets::mount_pack_panel(world) {
        Ok((mesh, material)) => {
            let ahead = (eye.forward().as_vec3() * Vec3::new(1.0, 0.0, 1.0)).normalize_or(Vec3::NEG_Z);
            let at = eye.translation() + ahead * 150.0 - Vec3::Y * 50.0;
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let material = world.resource_mut::<Assets<nvf_assets::NifMaterial>>().add(material);
            let transform = Transform::from_translation(at).with_rotation(Quat::from_rotation_arc(Vec3::Z, Vec3::Y)).with_scale(Vec3::new(80.0, 80.0, 1.0));
            world.spawn((Name::new("Screen-space reflections test panel"), Mesh3d(mesh), MeshMaterial3d(material), transform));
            info!("screen-space reflections: test panel (developer aid {PANEL_AID}; the generated metal, roughness 0.2) at ({:.0}, {:.0}, {:.0})", at.x, at.y, at.z);
        }
        Err(why) => warn!("screen-space reflections: no test panel: {why}"),
    }
}

/// Every [`CHECK_EVERY`] seconds of real time, one readback of this frame's count.
fn ask_counts(mut commands: Commands, counts: Option<Res<CheckCounts>>, settings: Res<PassSettings>, time: Res<Time<Real>>, mut next: Local<f32>) {
    let Some(counts) = counts else { return };
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + CHECK_EVERY;
    let (self_test, view) = (settings.self_test, settings.view);
    commands.spawn((Name::new("Screen-space reflections self-test readback"), ReadbackOnce::buffer(counts.0.clone()))).observe(
        move |ev: On<ReadbackComplete>, mut commands: Commands| {
            if self_test {
                match check_line(&ev.data) {
                    Some(line) => info!("{line}"),
                    None => warn!("screen-space reflections self-test: a readback of {} bytes, not {}", ev.data.len(), COUNT_WORDS * 4),
                }
            }
            if view {
                match view_line(&ev.data) {
                    Some(line) => info!("{line}"),
                    None => warn!("screen-space reflections view: a readback of {} bytes, not {}", ev.data.len(), COUNT_WORDS * 4),
                }
            }
            commands.entity(ev.entity).despawn();
        },
    );
}

/// The developer view's line from the read-back counts (surface_reflections_view.wesl `count`,
/// words 4 to 7: traced, hits, clamped, pixels): how often the march hits and how often the guard
/// that keeps the picture at or above zero holds a change.
pub(crate) fn view_line(bytes: &[u8]) -> Option<String> {
    let word = |i: usize| bytes.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (traced, hits, clamped, pixels) = (word(4)?, word(5)?, word(6)?, word(7)?);
    Some(format!("screen-space reflections view: {traced} of {pixels} pixels traced, {hits} hit; the guard held {clamped}"))
}

/// The self-test's line from the read-back counts (surface_reflections_check.wesl `counts`:
/// changed, traced, pixels).
pub(crate) fn check_line(bytes: &[u8]) -> Option<String> {
    let word = |i: usize| bytes.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (changed, traced, pixels) = (word(0)?, word(1)?, word(2)?);
    Some(format!("screen-space reflections self-test: {changed} of {pixels} pixels changed ({traced} traced)"))
}

fn init(mut commands: Commands, settings: Res<PassSettings>, cache: Res<PipelineCache>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>, device: Res<RenderDevice>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let filtered = TextureSampleType::Float { filterable: true };
    // The multisampled layout reads the prepass depth with its samples and also binds the
    // buffer's target 0 with its samples (binding 9: which samples of a pixel lie on sample 0's
    // surface, surface_reflections.wesl `same_surface`).
    let single = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                texture_cube(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, NonZeroU64::new(UNIFORM_BYTES as u64)),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let multi = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_layout_msaa",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                texture_cube(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, NonZeroU64::new(UNIFORM_BYTES as u64)),
                sampler(SamplerBindingType::Filtering),
                texture_2d_multisampled(unfiltered),
            ),
        ),
    );
    // The filter's: the same and the changes (binding 9 single-sample, 10 multisampled).
    let single_filter = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_filter_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                texture_cube(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, NonZeroU64::new(UNIFORM_BYTES as u64)),
                sampler(SamplerBindingType::Filtering),
                texture_2d(unfiltered),
            ),
        ),
    );
    let multi_filter = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_filter_layout_msaa",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                texture_cube(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, NonZeroU64::new(UNIFORM_BYTES as u64)),
                sampler(SamplerBindingType::Filtering),
                texture_2d_multisampled(unfiltered),
                texture_2d(unfiltered),
            ),
        ),
    );
    let downsample_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_downsample_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(filtered), sampler(SamplerBindingType::Filtering))),
    );
    let downsample = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("nvf_surface_reflections_downsample".into()),
        layout: vec![downsample_layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: assets.load("embedded://nvforever/surface_reflections_downsample.wesl"),
            entry_point: Some("downsample".into()),
            targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    let linear = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_surface_reflections_linear"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    });
    let check_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_check_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer_sized(false, NonZeroU64::new(32)),
                storage_buffer_sized(false, NonZeroU64::new(16)),
            ),
        ),
    );
    let check = settings.self_test.then(|| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("nvf_surface_reflections_check".into()),
            layout: vec![check_layout.clone()],
            shader: assets.load("embedded://nvforever/surface_reflections_check.wesl"),
            entry_point: Some("check".into()),
            zero_initialize_workgroup_memory: true,
            ..default()
        })
    });
    let view_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_view_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(unfiltered), uniform_buffer_sized(false, NonZeroU64::new(16)))),
    );
    let view_count_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_reflections_view_count_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (texture_2d(unfiltered), uniform_buffer_sized(false, NonZeroU64::new(16)), storage_buffer_sized(false, NonZeroU64::new(COUNT_WORDS as u64 * 4))),
        ),
    );
    let view = settings.view.then(|| {
        let shader: Handle<Shader> = assets.load("embedded://nvforever/surface_reflections_view.wesl");
        let draw = cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_surface_reflections_view".into()),
            layout: vec![view_layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                entry_point: Some("view".into()),
                targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        });
        let count = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("nvf_surface_reflections_view_count".into()),
            layout: vec![view_count_layout.clone()],
            shader,
            entry_point: Some("count".into()),
            zero_initialize_workgroup_memory: true,
            ..default()
        });
        (draw, count)
    });
    commands.insert_resource(ReflectPipelines {
        view_layout,
        view_count_layout,
        view,
        single,
        multi,
        single_filter,
        multi_filter,
        shader: assets.load("embedded://nvforever/surface_reflections.wesl"),
        trace: HashMap::default(),
        downsample_layout,
        downsample,
        linear,
        check_layout,
        check,
    });
}

/// The additive blend: the colour gains the shader's output, the alpha is kept. A zero output
/// leaves the pixel's bits as they were.
pub(crate) const ADD: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
    alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
};

/// The pass's pipelines (surface_reflections.wesl's entry points).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TraceKind {
    /// A view with temporal anti-aliasing: the change straight into the picture (`trace_reflections`).
    Direct,
    /// A view without: each traced pixel's change before its weight into the filter's texture
    /// (`trace_deferred`, single-sample) ...
    Deferred,
    /// ... then the filter into the picture (`filter_reflections`).
    Filter,
    /// The developer view's trace ([`VIEW_AID`], `trace_view`) on a view with temporal
    /// anti-aliasing ...
    View,
    /// ... and on one without (the filter's mean, read from its texture).
    ViewFiltered,
}

/// A pipeline of `kind` for `samples` samples a pixel (the depth read multisampled past one).
fn trace_descriptor(pipelines: &ReflectPipelines, fullscreen: &FullscreenShader, samples: u32, kind: TraceKind) -> RenderPipelineDescriptor {
    let multisampled = samples > 1;
    let mut shader_defs = if multisampled { vec![ShaderDefVal::from("MULTISAMPLED")] } else { Vec::new() };
    let (layout, entry, blend, count) = match kind {
        TraceKind::Direct => (if multisampled { &pipelines.multi } else { &pipelines.single }, "trace_reflections", Some(ADD), samples),
        TraceKind::Deferred => (if multisampled { &pipelines.multi } else { &pipelines.single }, "trace_deferred", None, 1),
        TraceKind::Filter => {
            shader_defs.push(ShaderDefVal::from("FILTER"));
            (if multisampled { &pipelines.multi_filter } else { &pipelines.single_filter }, "filter_reflections", Some(ADD), samples)
        }
        TraceKind::View => (if multisampled { &pipelines.multi } else { &pipelines.single }, "trace_view", None, 1),
        TraceKind::ViewFiltered => {
            shader_defs.push(ShaderDefVal::from("FILTER"));
            (if multisampled { &pipelines.multi_filter } else { &pipelines.single_filter }, "trace_view", None, 1)
        }
    };
    RenderPipelineDescriptor {
        label: Some(format!("nvf_surface_reflections_{kind:?}_{samples}x").to_lowercase().into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: pipelines.shader.clone(),
            entry_point: Some(entry.into()),
            shader_defs,
            targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        multisample: MultisampleState { count, mask: !0, alpha_to_coverage_enabled: false },
        ..default()
    }
}

/// The kinds a view draws with: [`TraceKind::Direct`] with a temporal filter of its own, else the
/// deferred trace and the filter.
fn kinds(filtered: bool) -> &'static [TraceKind] {
    if filtered { &[TraceKind::Deferred, TraceKind::Filter] } else { &[TraceKind::Direct] }
}

/// Give the world camera's view its cube, as the forward shading takes it, or take it away: from
/// a view whose camera has no light this frame, and from one that is no longer the world camera's
/// (it lost [`FlyCam`]; until #8336 such a view kept its cube, and so its pass).
#[allow(clippy::type_complexity)]
fn extract_cube(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, Option<&EnvironmentMapLight>, Has<crate::taa::TemporalAa>), With<FlyCam>>>,
    with: Query<Entity, With<ReflectCube>>,
) {
    let mut lit = Vec::new();
    for (entity, light, taa) in &cameras {
        if let Some(light) = light {
            commands.entity(entity).try_insert(ReflectCube {
                specular: light.specular_map.id(),
                diffuse: light.diffuse_map.id(),
                intensity: light.intensity,
                rotation: light.rotation,
                taa,
            });
            lit.push(entity);
        }
    }
    for entity in cubes_to_take(&with.iter().collect::<Vec<_>>(), &lit) {
        commands.entity(entity).try_remove::<ReflectCube>();
    }
}

/// The views of `with` (those holding a [`ReflectCube`]) that lose it: every one that is not among
/// `lit` (the world cameras' views with a light this frame).
fn cubes_to_take(with: &[Entity], lit: &[Entity]) -> Vec<Entity> {
    with.iter().copied().filter(|e| !lit.contains(e)).collect()
}

/// The copy with its pyramid (the active main-pass rectangle on single-sample views, or the main
/// texture's size on multisampled views, a render attachment to resolve and downsample into and a
/// copy destination), the self-test's second one, the uniform, and the pipeline of the view's
/// samples. A view without an extracted camera this frame (the world camera off, the window
/// minimised; Bevy keeps its `ViewTarget`) loses its [`ReflectView`], so the texture cache frees
/// the copy; the pipelines stay. So does a view whose cube went (no [`ReflectCube`]) while the
/// buffer stays (until S3's fifth fix round it kept its textures), and one that lost its
/// `ViewTarget` while the buffer and the cube stay (vendored bevy_render `prepare_view_targets`
/// takes it away from a camera still extracted whose output has no attachment this frame, a
/// window's swap-chain texture not acquired, when the camera clears; until the review of S3's
/// fifth fix round it kept its textures until the `ViewTarget` came back). That one is let go
/// without a line (the lines speak of the camera, which is still on) and made again without one
/// when the `ViewTarget` is back. Nothing is carried from one frame to the next (the copy and its
/// pyramid are taken afresh each frame from the picture of that frame, and no history is kept), so
/// the first frame after the camera is back is as any other.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn prepare(
    mut commands: Commands,
    mut views: Query<
        (
            Entity,
            &ViewTarget,
            Option<&ExtractedView>,
            Option<&MainPassResolutionOverride>,
            Option<&crate::upscaler::prep::PreparedUpscale>,
            &ReflectCube,
            Has<ExtractedCamera>,
            Option<&mut ReflectView>,
        ),
        With<NvfSurfaceBuffer>,
    >,
    stale: Query<Entity, (With<ReflectView>, Or<(Without<NvfSurfaceBuffer>, Without<ReflectCube>, Without<ViewTarget>)>)>,
    (settings, reach): (Res<PassSettings>, Option<Res<ReflectionReach>>),
    mut pipelines: ResMut<ReflectPipelines>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    mut textures: ResMut<TextureCache>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut released: Local<bool>,
) {
    for entity in &stale {
        commands.entity(entity).remove::<ReflectView>();
    }
    let cut = cut_now(Some(&*settings), reach.as_deref());
    for (entity, target, extracted_view, over, prepared, cube, camera, held) in &mut views {
        let holds = held.is_some();
        let active = camera && extracted_view.is_some();
        if let Some(change) = super::held_change(holds, *released, active) {
            info!("{}", change.line("screen-space reflections"));
            *released = change == super::Held::Released;
        }
        let Some(extracted_view) = extracted_view.filter(|_| camera) else {
            if holds {
                commands.entity(entity).remove::<ReflectView>();
            }
            continue;
        };
        let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
        let filtered = !temporal_of(cube.taa, prepared.map(|p| p.camera.settings));
        for &kind in kinds(filtered).iter().chain(settings.view.then_some(if filtered { &TraceKind::ViewFiltered } else { &TraceKind::View })) {
            if !pipelines.trace.contains_key(&(samples, kind)) {
                let id = cache.queue_render_pipeline(trace_descriptor(&pipelines, &fullscreen, samples, kind));
                pipelines.trace.insert((samples, kind), id);
            }
        }
        let (Some(specular), Some(_)) = (images.get(cube.specular), images.get(cube.diffuse)) else {
            commands.entity(entity).remove::<ReflectView>();
            continue;
        };
        let main_size = target.main_texture().size();
        let (_, copy_size_2d) = copy_rect(extracted_view.viewport, over.map(|o| o.0), UVec2::new(main_size.width, main_size.height), samples);
        let copy_size = Extent3d { width: copy_size_2d.x, height: copy_size_2d.y, depth_or_array_layers: 1 };
        let descriptor = |label: &'static str, size: Extent3d, mip_level_count: u32| TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: HDR_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        };
        let copy = textures.get(&device, descriptor("nvf_surface_reflections_copy", copy_size, pyramid_levels(copy_size.width, copy_size.height)));
        let after = settings.self_test.then(|| textures.get(&device, descriptor("nvf_surface_reflections_after", copy_size, 1)));
        let changes = filtered.then(|| textures.get(&device, descriptor("nvf_surface_reflections_changes", main_size, 1)));
        let shown = settings.view.then(|| textures.get(&device, descriptor("nvf_surface_reflections_view", main_size, 1)));
        let smallest_mip = specular.texture_descriptor.mip_level_count.saturating_sub(1);
        let bytes = uniform_bytes(cut, settings.self_test, cube.intensity, cube.rotation, smallest_mip, filtered, nvf_assets::authored::physical_pbr());
        // The uniform is the view's own from frame to frame, written where it is there already
        // (the write lands before the frame's commands); made where the view is new or back.
        match held {
            Some(mut held) => {
                queue.write_buffer(&held.uniform, 0, &bytes);
                held.copy = copy;
                held.after = after;
                held.changes = changes;
                held.shown = shown;
                *held.shown_drawn.get_mut() = false;
                held.cut = cut;
            }
            None => {
                let uniform = device.create_buffer_with_data(&BufferInitDescriptor {
                    label: Some("nvf_surface_reflections_uniform"),
                    contents: &bytes,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                });
                commands.entity(entity).insert(ReflectView { copy, after, changes, shown, shown_drawn: AtomicBool::new(false), uniform, cut });
            }
        }
    }
}

/// Each frame's self-test count starts from zero: the write lands before the frame's commands.
fn reset_counts(counts: Option<Res<CheckCounts>>, buffers: Res<RenderAssets<GpuShaderBuffer>>, queue: Res<RenderQueue>) {
    if let Some(gpu) = counts.and_then(|c| buffers.get(c.0.id())) {
        queue.write_buffer(&gpu.buffer, 0, &[0u8; COUNT_WORDS * 4]);
    }
}

/// One level of `texture` alone in its view (a render attachment, a resolve target or a source
/// must be one level).
fn level_view(texture: &CachedTexture, level: u32) -> TextureView {
    texture.texture.create_view(&TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..default() })
}

/// The main texture as it stands into level 0 of `into` (`level0`, its view): copied on a
/// single-sample view (the main pass's active rectangle at `origin` of size `rect` into the
/// destination's origin), on a multisampled one its samples resolved by a pass that draws nothing
/// (the samples kept, as bevy_pbr's transmission node resolves them into its texture).
fn take_picture(ctx: &mut RenderContext, target: &ViewTarget, into: &CachedTexture, level0: &TextureView, origin: UVec2, rect: UVec2) {
    match target.sampled_main_texture_view() {
        Some(samples) => {
            drop(ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("nvf_surface_reflections_resolve"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: samples,
                    depth_slice: None,
                    resolve_target: Some(level0),
                    ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }));
        }
        None => {
            let mut src = target.main_texture().as_image_copy();
            src.origin = Origin3d { x: origin.x, y: origin.y, z: 0 };
            ctx.command_encoder().copy_texture_to_texture(
                src,
                into.texture.as_image_copy(),
                Extent3d { width: rect.x, height: rect.y, depth_or_array_layers: 1 },
            );
        }
    }
}

/// The pyramid over level 0 of `copy`: each level from the one below.
fn build_pyramid(ctx: &mut RenderContext, device: &RenderDevice, pipelines: &ReflectPipelines, cache: &PipelineCache, downsample: &bevy::render::render_resource::RenderPipeline, copy: &CachedTexture) {
    let layout = cache.get_bind_group_layout(&pipelines.downsample_layout);
    for level in 1..copy.texture.mip_level_count() {
        let source = level_view(copy, level - 1);
        let destination = level_view(copy, level);
        let group = device.create_bind_group("nvf_surface_reflections_downsample_group", &layout, &BindGroupEntries::sequential((&source, &pipelines.linear)));
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_surface_reflections_downsample"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(downsample);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The pass (module notes): the copy and its pyramid, the reflections added, and under the
/// self-test the second copy and the count.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn surface_reflections(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &ViewPrepassTextures,
        &NvfSurfaceBuffer,
        &ReflectView,
        &ReflectCube,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
    )>,
    pipelines: Res<ReflectPipelines>,
    settings: Res<PassSettings>,
    view_uniforms: Res<ViewUniforms>,
    images: Res<RenderAssets<GpuImage>>,
    counts: Option<Res<CheckCounts>>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
    (mut said, mut said_filter): (Local<Option<(u32, UVec2)>>, Local<Option<(bool, UVec2)>>),
) {
    let (target, extracted_view, prepass, buffer, reflect, cube, offset, over) = view.into_inner();
    // Checked against this frame's textures: in the frame the anti-aliasing or the size changes,
    // the view's settings and its textures may disagree (ssao.rs `depth_multisampled`).
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    let main_size = target.main_texture().size();
    let size = UVec2::new(main_size.width, main_size.height);
    let (mp_origin, mp_rect) = main_pass_rect(extracted_view.viewport, over.map(|o| o.0), size);
    let (copy_origin, copy_size_2d) = copy_rect(extracted_view.viewport, over.map(|o| o.0), size, samples);
    let copy_size = Extent3d { width: copy_size_2d.x, height: copy_size_2d.y, depth_or_array_layers: 1 };
    let Some(depth) = prepass.depth.as_ref() else { return };
    if depth.texture.texture.sample_count() != samples || depth.texture.texture.size() != main_size || reflect.copy.texture.size() != copy_size {
        return;
    }
    // The buffer drawn this frame with the view's size and samples: the same test as the opaque
    // pass's and the first-sample resolve's (`NvfSurfaceBuffer::attachments`, resolve.rs).
    if buffer.attachments(main_size, samples).is_err() {
        return;
    }
    let (Some(surface_0), Some(surface_1), Some(depth_view), Some(view_binding)) =
        (buffer.reader_view(0), buffer.reader_view(1), prepass.depth_only_view(), view_uniforms.uniforms.binding())
    else {
        return;
    };
    // On a multisampled view, target 0 with its samples (`same_surface`), drawn this frame with
    // the view's samples at its size.
    let surface_0_samples = buffer.textures.first().and_then(|t| t.multisampled.as_ref());
    if samples > 1 && !surface_0_samples.is_some_and(|t| t.texture.sample_count() == samples && t.texture.size() == main_size) {
        return;
    }
    // The sampler Bevy binds for the view's cube is its diffuse image's (bevy_pbr
    // environment_map.rs `get_bind_group_entries`: the single cube's `diffuse_image.sampler`; with
    // binding arrays the first cube's diffuse, the view's, inserted first): the same here, so a
    // cube whose two images were given different samplers (the captured scene's) reads alike.
    let (Some(specular), Some(diffuse)) = (images.get(cube.specular), images.get(cube.diffuse)) else { return };
    // Every pipeline or none: the trace reads every level of the pyramid; on a view without
    // temporal anti-aliasing the deferred trace and the filter go together, with the filter's
    // texture at the view's size.
    let pipeline_of = |kind: TraceKind| pipelines.trace.get(&(samples, kind)).and_then(|id| cache.get_render_pipeline(*id));
    let changes = reflect.changes.as_ref();
    let filtered = changes.is_some();
    let (Some(downsample), Some(first)) = (cache.get_render_pipeline(pipelines.downsample), pipeline_of(if filtered { TraceKind::Deferred } else { TraceKind::Direct }))
    else {
        return;
    };
    let filter = match changes {
        Some(changes) if changes.texture.size() != main_size => return,
        Some(changes) => match pipeline_of(TraceKind::Filter) {
            Some(filter) => Some((filter, changes)),
            None => return,
        },
        None => None,
    };
    if *said != Some((samples, size)) {
        info!("{}", active_line(samples, size, settings.self_test));
        *said = Some((samples, size));
    }
    if *said_filter != Some((filtered, size)) {
        info!("{}", filter_line(filtered, size));
        *said_filter = Some((filtered, size));
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_surface_reflections");
    let level0 = level_view(&reflect.copy, 0);
    take_picture(&mut ctx, target, &reflect.copy, &level0, copy_origin, copy_size_2d);
    build_pyramid(&mut ctx, &device, &pipelines, &cache, downsample, &reflect.copy);
    let multisampled = surface_0_samples.filter(|_| samples > 1);
    let group = match multisampled {
        Some(surface_0_samples) => device.create_bind_group(
            "nvf_surface_reflections_group_msaa",
            &cache.get_bind_group_layout(&pipelines.multi),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                depth_view,
                surface_0,
                surface_1,
                &reflect.copy.default_view,
                &specular.texture_view,
                &diffuse.sampler,
                reflect.uniform.as_entire_binding(),
                &pipelines.linear,
                &surface_0_samples.default_view,
            )),
        ),
        None => device.create_bind_group(
            "nvf_surface_reflections_group",
            &cache.get_bind_group_layout(&pipelines.single),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                depth_view,
                surface_0,
                surface_1,
                &reflect.copy.default_view,
                &specular.texture_view,
                &diffuse.sampler,
                reflect.uniform.as_entire_binding(),
                &pipelines.linear,
            )),
        ),
    };
    // The filter's group: the trace's and the filter's texture after them (also the developer
    // view's on such a view: it reads the filter's mean).
    let filter_group = filter.map(|(_, changes)| match multisampled {
        Some(surface_0_samples) => device.create_bind_group(
            "nvf_surface_reflections_filter_group_msaa",
            &cache.get_bind_group_layout(&pipelines.multi_filter),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                depth_view,
                surface_0,
                surface_1,
                &reflect.copy.default_view,
                &specular.texture_view,
                &diffuse.sampler,
                reflect.uniform.as_entire_binding(),
                &pipelines.linear,
                &surface_0_samples.default_view,
                &changes.default_view,
            )),
        ),
        None => device.create_bind_group(
            "nvf_surface_reflections_filter_group",
            &cache.get_bind_group_layout(&pipelines.single_filter),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                depth_view,
                surface_0,
                surface_1,
                &reflect.copy.default_view,
                &specular.texture_view,
                &diffuse.sampler,
                reflect.uniform.as_entire_binding(),
                &pipelines.linear,
                &changes.default_view,
            )),
        ),
    });
    // Into a single-sample texture of the pass's own, cleared to 0 (a pixel left out reads 0).
    let into_texture = |ctx: &mut RenderContext, label: &'static str, texture: &CachedTexture, pipeline: &bevy::render::render_resource::RenderPipeline, group: &bevy::render::render_resource::BindGroup| {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &texture.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[offset.offset]);
        pass.draw(0..3, 0..1);
    };
    // Into the picture.
    let into_picture = |ctx: &mut RenderContext, label: &'static str, pipeline: &bevy::render::render_resource::RenderPipeline, group: &bevy::render::render_resource::BindGroup| {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[offset.offset]);
        pass.draw(0..3, 0..1);
    };
    match (filter, filter_group.as_ref()) {
        // Without temporal anti-aliasing: each traced pixel's change before its weight into the
        // filter's texture, then the filter into the picture.
        (Some((filter, changes)), Some(filter_group)) => {
            into_texture(&mut ctx, "nvf_surface_reflections_trace", changes, first, &group);
            into_picture(&mut ctx, "nvf_surface_reflections_filter", filter, filter_group);
        }
        // With it: the change straight into the picture.
        _ => into_picture(&mut ctx, "nvf_surface_reflections", first, &group),
    }
    // The developer view: the trace again into its own texture (what each pixel found, the guard
    // with the filter's mean on a view without temporal anti-aliasing), and its count.
    let view_kind = if filtered { TraceKind::ViewFiltered } else { TraceKind::View };
    if let (Some(shown), Some(trace_view), Some(count), Some(gpu)) = (
        reflect.shown.as_ref().filter(|t| t.texture.size() == main_size),
        pipeline_of(view_kind),
        pipelines.view.and_then(|(_, id)| cache.get_compute_pipeline(id)),
        counts.as_ref().and_then(|c| buffers.get(c.0.id())),
    ) {
        into_texture(&mut ctx, "nvf_surface_reflections_view", shown, trace_view, filter_group.as_ref().unwrap_or(&group));
        reflect.shown_drawn.store(true, Ordering::Relaxed);
        let bytes: Vec<u8> = [mp_rect.x, mp_rect.y, mp_origin.x, mp_origin.y].iter().flat_map(|v| v.to_le_bytes()).collect();
        let uniform = device.create_buffer_with_data(&BufferInitDescriptor { label: Some("nvf_surface_reflections_view_rect"), contents: &bytes, usage: BufferUsages::UNIFORM });
        let group = device.create_bind_group(
            "nvf_surface_reflections_view_count_group",
            &cache.get_bind_group_layout(&pipelines.view_count_layout),
            &BindGroupEntries::sequential((&shown.default_view, uniform.as_entire_binding(), gpu.buffer.as_entire_binding())),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("nvf_surface_reflections_view_count"), timestamp_writes: None });
        pass.set_pipeline(count);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(mp_rect.x.div_ceil(8), mp_rect.y.div_ceil(8), 1);
    }
    // The self-test: the picture after, against level 0 of the copy before.
    if let (Some(after), Some(check), Some(gpu)) = (
        reflect.after.as_ref().filter(|t| t.texture.size() == copy_size),
        pipelines.check.and_then(|id| cache.get_compute_pipeline(id)),
        counts.and_then(|c| buffers.get(c.0.id())),
    ) {
        let after_view = level_view(after, 0);
        take_picture(&mut ctx, target, after, &after_view, copy_origin, copy_size_2d);
        let copy_check_origin = if samples > 1 { mp_origin } else { UVec2::ZERO };
        let bytes: Vec<u8> = [mp_rect.x as f32, mp_rect.y as f32, reflect.cut.1, 0.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .chain([copy_check_origin.x, copy_check_origin.y, mp_origin.x, mp_origin.y].iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        let uniform = device.create_buffer_with_data(&BufferInitDescriptor { label: Some("nvf_surface_reflections_check_rect"), contents: &bytes, usage: BufferUsages::UNIFORM });
        let layout = cache.get_bind_group_layout(&pipelines.check_layout);
        let group = device.create_bind_group(
            "nvf_surface_reflections_check_group",
            &layout,
            &BindGroupEntries::sequential((&level0, &after_view, surface_0, uniform.as_entire_binding(), gpu.buffer.as_entire_binding())),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("nvf_surface_reflections_check"), timestamp_writes: None });
        pass.set_pipeline(check);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(mp_rect.x.div_ceil(8), mp_rect.y.div_ceil(8), 1);
    }
    span.end(ctx.command_encoder());
}

/// The developer view's picture ([`VIEW_AID`]): its texture over the whole screen after the
/// post-processing, the main pass's rectangle stretched over it (as the surface buffer's view,
/// view.rs `draw`). Every pixel is drawn, so the main texture is cleared rather than loaded.
fn draw_view(
    view: ViewQuery<(&ViewTarget, &ExtractedView, &ReflectView, Option<&MainPassResolutionOverride>)>,
    pipelines: Res<ReflectPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, extracted_view, reflect, over) = view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    // Only what the pass wrote this frame: else the screen is left as it is.
    let Some(shown) = reflect.shown.as_ref().filter(|_| reflect.shown_drawn.load(Ordering::Relaxed)) else { return };
    let Some(pipeline) = pipelines.view.and_then(|(id, _)| cache.get_render_pipeline(id)) else { return };
    let size = UVec2::new(shown.texture.width(), shown.texture.height());
    let (mp_origin, mp_rect) = main_pass_rect(extracted_view.viewport, over.map(|o| o.0), size);
    let bytes: Vec<u8> = [mp_rect.x, mp_rect.y, mp_origin.x, mp_origin.y].iter().flat_map(|v| v.to_le_bytes()).collect();
    let uniform = device.create_buffer_with_data(&BufferInitDescriptor { label: Some("nvf_surface_reflections_view_draw_rect"), contents: &bytes, usage: BufferUsages::UNIFORM });
    let group = device.create_bind_group(
        "nvf_surface_reflections_view_group",
        &cache.get_bind_group_layout(&pipelines.view_layout),
        &BindGroupEntries::sequential((&shown.default_view, uniform.as_entire_binding())),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_surface_reflections_view"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target.main_texture_view(),
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fog's share (the writer's secant, made-up steps): 1 with no fog, 1 - f for a linear
    /// mix of amount f (indoors: exact), within [0, 1] for a mix in display values (outdoors: an
    /// approximation), and held to [0, 1] for a step steeper than 1 or falling. A developer view
    /// that draws a value independent of the colour gives 0.
    #[test]
    fn the_fog_share_is_the_secant_held_to_0_1() {
        assert_eq!(fog_share(|c| c), Vec3::ONE);
        let fog = Vec3::new(0.6, 0.5, 0.4);
        for f in [0.0f32, 0.25, 0.5, 0.9] {
            let share = fog_share(|c| c * (1.0 - f) + fog * f);
            assert!((share - Vec3::splat(1.0 - f)).abs().max_element() < 1e-6, "f={f}: {share}");
        }
        let display = |c: Vec3, f: f32| (c.powf(1.0 / 2.2) * (1.0 - f) + fog.powf(1.0 / 2.2) * f).powf(2.2);
        for f in [0.1f32, 0.5, 0.9] {
            let share = fog_share(|c| display(c, f));
            assert!(share.cmpge(Vec3::ZERO).all() && share.cmple(Vec3::ONE).all(), "f={f}: {share}");
        }
        assert_eq!(fog_share(|c| c * 2.0), Vec3::ONE, "steeper than 1");
        assert_eq!(fog_share(|c| Vec3::ONE - c), Vec3::ZERO, "falling");
        assert_eq!(fog_share(|_| Vec3::new(0.3, 0.7, 0.1)), Vec3::ZERO, "a developer view");
    }

    /// The forward shading writes `rest + ao x W x cube` (rest: everything but the cube's light;
    /// ao: the ambient occlusion's factor on the cube's light, 1 with the row off), the writer
    /// stores `ao x W`, and the pass adds `trust x stored x (hit - cube)`: for any hit at or above
    /// zero the result is never below `rest`, without the guard already, and at full trust it is
    /// `rest + ao x W x hit`. The weight without the factor (S3 before this fix) took away cube light
    /// the occlusion had removed: below `rest` with a dark hit. The guard keeps even that at or
    /// above zero.
    #[test]
    fn the_result_never_falls_below_the_picture_without_the_cube() {
        let mut cases = 0;
        for rest in [0.0f32, 0.01, 0.3, 2.0] {
            for cube in [0.0f32, 0.05, 0.2, 1.0, 6.0] {
                for hit in [0.0f32, 0.02, 0.5, 1.0, 9.0] {
                    for w in [0.0f32, 0.04, 0.3, 1.0] {
                        for ao in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
                            for trust in [0.0f32, 0.25, 0.5, 1.0] {
                                let picture = rest + ao * w * cube;
                                let stored = ao * w;
                                let unguarded = picture + trust * stored * (hit - cube);
                                let guarded = picture + added(picture, trust, stored, hit, cube);
                                let tolerance = 1e-5 * (1.0 + picture + hit);
                                assert!(unguarded >= rest - tolerance, "rest {rest} cube {cube} hit {hit} w {w} ao {ao} trust {trust}: {unguarded}");
                                assert!((guarded - unguarded).abs() <= tolerance, "the guard changes nothing here");
                                if trust == 1.0 {
                                    assert!((unguarded - (rest + ao * w * hit)).abs() <= tolerance, "full trust: rest + ao W hit");
                                }
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 4 * 5 * 5 * 4 * 5 * 4);
        // The weight without the factor: a dark hit in an occluded corner goes below `rest`.
        let (rest, cube, w, ao) = (0.01f32, 1.0f32, 0.3f32, 0.2f32);
        let picture = rest + ao * w * cube;
        assert!(picture + (w * (0.0 - cube)) < rest, "the old weight darkened below the picture without the cube");
        // The guard alone keeps that at zero, not below.
        assert_eq!(picture + added(picture, 1.0, w, 0.0, cube), 0.0);
        // Under the self-test (hit = cube) the guard adds exactly nothing.
        assert_eq!(added(0.0, 1.0, 0.5, 0.7, 0.7), 0.0);
        assert_eq!(added(0.4, 1.0, 0.5, 0.7, 0.7), 0.0);
    }

    #[test]
    fn the_rows_read_as_their_kinds() {
        assert!(LABEL.ends_with("(experimental)"));
        assert!(nvf_play::settings::note_over_budget(NOTE).is_none(), "{NOTE}");
        assert!(nvf_play::settings::note_says_next_start(NOTE));
        assert!(NOTE.ends_with("Not in the original."));
        assert!(nvf_play::settings::note_over_budget(REACH_NOTE).is_none(), "{REACH_NOTE}");
        assert!(!nvf_play::settings::note_says_next_start(REACH_NOTE), "the reach applies at once");
    }

    /// The reach: 0.30 to 0.90 in 13 steps of 0.05, 0.60 by default (the part 0.5), shown as the
    /// roughness; the fade starts 0.15 below it.
    #[test]
    fn the_reach_slider() {
        assert_eq!(ReflectionReach::default(), ReflectionReach(0.60));
        assert!((ReflectionReach::default().part() - 0.5).abs() < 1e-6, "the default is the slider's middle");
        assert_eq!(ReflectionReach::shown(0.0), "0.30");
        assert_eq!(ReflectionReach::shown(1.0), "0.90");
        assert_eq!(ReflectionReach::shown(0.5), "0.60");
        assert_eq!(ReflectionReach::shown(0.26), "0.45", "the nearest step");
        for i in 0..=12 {
            let part = i as f32 / 12.0;
            let reach = ReflectionReach::from_part(part);
            assert!((reach.part() - part).abs() < 1e-5, "{i}: {reach:?}");
            assert!((reach.0 - (0.30 + 0.05 * i as f32)).abs() < 1e-5, "{i}: {reach:?}");
        }
        let slider = reach_slider();
        assert!((slider.step - 1.0 / 12.0).abs() < 1e-6);
        let (full, none) = ReflectionReach(0.60).cut();
        assert!((full - 0.45).abs() < 1e-6 && (none - 0.60).abs() < 1e-6);
        assert_eq!(ReflectionReach(0.30).cut().1, 0.30);
    }

    /// The aid's cut wins over the reach; without the pass's settings (no aid) the reach's, else
    /// the default's.
    #[test]
    fn the_cut_now() {
        let aid = PassSettings { aid_cut: Some((0.2, 0.4)), self_test: false, panel: false, view: false };
        let plain = PassSettings { aid_cut: None, self_test: false, panel: false, view: false };
        assert_eq!(cut_now(Some(&aid), Some(&ReflectionReach(0.9))), (0.2, 0.4));
        assert_eq!(cut_now(Some(&plain), Some(&ReflectionReach(0.9))), ReflectionReach(0.9).cut());
        assert_eq!(cut_now(None, None), ReflectionReach::default().cut());
        assert_eq!(reach_line((0.45, 0.6), false), "screen-space reflections: reach 0.60 (full strength under 0.45)");
        assert_eq!(
            reach_line((0.3, 0.45), true),
            "screen-space reflections: reach 0.45 (full strength under 0.30, from the developer aid NVF_PLAY_DEBUG_SSR_ROUGHNESS; the slider is not used)"
        );
    }

    #[test]
    fn the_run_needs_the_row_and_a_cube() {
        assert_eq!(start_line(false, true), "screen-space reflections: off (setting)");
        assert!(start_line(true, false).starts_with("screen-space reflections: off (the row is on, but no reflection cube"));
        assert_eq!(
            start_line(true, true),
            "screen-space reflections: on (28 steps from 8 units growing 1.2x, 4 halvings, thickness 1.5 steps + 16 units, about 6554 units; hits blurred by the cone from a pyramid of up to 8 levels)"
        );
    }

    #[test]
    fn the_aids() {
        assert_eq!(switch_asked(SELF_TEST_AID, None), Ok(false));
        assert_eq!(switch_asked(SELF_TEST_AID, Some("0")), Ok(false));
        assert_eq!(switch_asked(PANEL_AID, Some(" 1 ")), Ok(true));
        assert!(switch_asked(PANEL_AID, Some("yes")).is_err());
        assert_eq!(roughness_cut(None), Ok(None));
        assert_eq!(roughness_cut(Some("")), Ok(None));
        assert_eq!(roughness_cut(Some("0.2, 0.5")), Ok(Some((0.2, 0.5))));
        assert!(roughness_cut(Some("0.5,0.2")).is_err(), "full below none");
        assert!(roughness_cut(Some("0.2,1.5")).is_err());
        assert!(roughness_cut(Some("0.3")).is_err());
    }

    /// The march's samples: a hit needs the ray seen in front of a world surface first, the sky
    /// and the first-person shapes do not count as that, and a ray that went behind something by
    /// the thickness or more must be seen in front again.
    #[test]
    fn the_march_needs_the_ray_in_front_first() {
        let thickness = 20.0;
        let first_hit = |samples: &[(f32, Option<f32>)]| {
            let mut seen = false;
            samples.iter().position(|&(ray, scene)| {
                let (next, hit) = march_sample(seen, ray, scene, thickness);
                seen = next;
                hit
            })
        };
        assert_eq!(first_hit(&[(100.0, Some(150.0)), (160.0, Some(150.0))]), Some(1), "in front, then just behind: a hit");
        assert_eq!(first_hit(&[(160.0, Some(150.0)), (170.0, Some(150.0))]), None, "never in front (a normal map tips the ray under its own surface)");
        assert_eq!(first_hit(&[(100.0, None), (160.0, Some(150.0))]), None, "the sky does not set it");
        assert_eq!(first_hit(&[(100.0, Some(150.0)), (200.0, Some(150.0)), (310.0, Some(300.0))]), None, "behind a thin object by the thickness: not in front of the next");
        assert_eq!(first_hit(&[(100.0, Some(150.0)), (200.0, Some(150.0)), (250.0, Some(300.0)), (310.0, Some(300.0))]), Some(3), "in front again, then a hit");
        assert_eq!(first_hit(&[(100.0, Some(150.0)), (160.0, None), (165.0, Some(150.0))]), Some(2), "the gun between says nothing");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("trust(uh, d.z, f32(i) / f32(STEPS), gap)"), "the spent share as `march_spent`");
        assert!(shader.contains("        if world && behind <= 0.0 {\n            seen_front = true;\n        } else if world && behind >= thickness {\n            seen_front = false;\n        } else if world && seen_front && !on_own_plane(pixel, scene, o, n) {\n"));
        assert!(!shader.contains("1.0e9"), "no stand-in depth for the sky");
    }

    /// The march from the origin: it counts as in front, so a surface met within the first step
    /// (a rail standing on the traced top) is hit; the origin's own surface never is and leaves the
    /// ray as it was seen; a ray under the geometric plane is not marched and one just above it is
    /// trusted less.
    #[test]
    fn the_march_starts_in_front_and_leaves_its_own_plane() {
        let thickness = 20.0;
        let first_hit = |samples: &[(f32, Option<f32>, bool)]| {
            let mut seen = FRONT_AT_ORIGIN;
            samples.iter().position(|&(ray, scene, own)| {
                let (next, hit) = march_sample_own(seen, ray, scene, thickness, own);
                seen = next;
                hit
            })
        };
        assert_eq!(first_hit(&[(160.0, Some(150.0), false)]), Some(0), "a contact within the first step");
        assert_eq!(first_hit(&[(160.0, Some(150.0), true), (170.0, Some(150.0), true)]), None, "the origin's own surface");
        assert_eq!(first_hit(&[(160.0, Some(150.0), true), (210.0, Some(200.0), false)]), Some(1), "its own surface says nothing of the ray");
        assert_eq!(first_hit(&[(200.0, Some(150.0), false), (210.0, Some(200.0), false)]), None, "behind by the thickness: in front again first");
        assert_eq!(above_trust(-0.1), 0.0);
        assert_eq!(above_trust(0.0), 0.0, "along the plane: not marched");
        assert!(above_trust(0.5 * ABOVE_FADE) > 0.0 && above_trust(0.5 * ABOVE_FADE) < 1.0);
        assert_eq!(above_trust(ABOVE_FADE), 1.0);
        // A plane z = -200 + 0.3 x + 0.1 y in view space; the screen's down is view -y.
        let o = Vec3::new(0.0, 0.0, -200.0);
        let on = |x: f32, y: f32| Some(Vec3::new(x, y, -200.0 + 0.3 * x + 0.1 * y));
        let want = Vec3::new(-0.3, -0.1, 1.0).normalize();
        let fallback = Vec3::Y;
        let n = depth_normal(o, on(1.0, 0.0), on(-1.0, 0.0), on(0.0, -1.0), on(0.0, 1.0), fallback);
        assert!((n - want).length() < 1e-4, "the plane's normal, facing the eye: {n}");
        let edge = depth_normal(o, Some(Vec3::new(1.0, 0.0, -260.0)), on(-1.0, 0.0), on(0.0, -1.0), None, fallback);
        assert!((edge - want).length() < 1e-4, "at an edge the nearer side, and one side alone: {edge}");
        assert_eq!(depth_normal(o, None, None, on(0.0, -1.0), on(0.0, 1.0), fallback), fallback, "no neighbour on an axis");
        assert!(on_own_plane(on(20.0, 5.0).unwrap(), o, want), "further along its own plane");
        assert!(!on_own_plane(on(20.0, 5.0).unwrap() + 3.0 * want, o, want), "3 units off it, 20 away: another surface");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("    var seen_front = true;\n"), "the origin in front, as FRONT_AT_ORIGIN");
        assert!(shader.contains("    if d_view.z < FACING_END && above > 0.0 {\n        hit = march(o, d_view, n_geometric, j);\n        hit.trust *= smoothstep(0.0, ABOVE_FADE, above);\n"));
        assert!(shader.contains("return abs(dot(q - o, n)) <= PLANE_UNITS + PLANE_SHARE * (-o.z) + PLANE_SLOPE * distance(q, o);"));
        assert!(shader.contains("let dx = select(-left.xyz, right.xyz, right.w <= left.w);"));
    }

    /// The halvings within the first step: a concave origin surface the ray runs just under for
    /// its first 5 units (its own, within the tolerance) and a rail from 7.5 units: the hit is
    /// refined onto the rail, not pulled back onto the origin's own surface (as it was when the
    /// halvings did not ask whose surface it was).
    #[test]
    fn the_halvings_leave_the_origins_own_surface() {
        let behind = |m: f32| !(5.0..7.5).contains(&m);
        let own = |m: f32| m < 5.0;
        let (lo, hi) = refine(0.0, FIRST, |m| (behind(m), own(m)));
        assert_eq!((lo, hi), (7.0, 7.5), "onto the rail");
        let (_, old) = refine(0.0, FIRST, |m| (behind(m), false));
        assert_eq!(old, 0.5, "without the own-plane test: onto the origin's own surface");
        assert_eq!(refine(0.0, FIRST, |m| (m >= 3.0, false)), (2.5, 3.0), "a plain contact");
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("if is_world_depth(sm) && -pm.z > near / sm && !on_own_plane(qm, sm, o, n) {"));
    }

    /// A pixel one pixel wide in front of a wall (a strut at 100 units, the wall at 300 on both
    /// sides): on that axis neither neighbour is on its surface, so the buffer's normal; a steep
    /// plane (its neighbours on opposite sides in depth, however far) and a gently curved surface
    /// at its nearest pixel (both neighbours a hair behind) keep the geometric normal.
    #[test]
    fn a_ridge_takes_the_buffers_normal() {
        let fallback = Vec3::new(0.0, 0.6, 0.8);
        let o = Vec3::new(0.0, 0.0, -100.0);
        let strut = |y: f32| Some(Vec3::new(0.0, y, -100.0));
        let wall = |x: f32| Some(Vec3::new(x, 0.0, -300.0));
        assert_eq!(depth_normal(o, wall(3.5), wall(-3.5), strut(-0.12), strut(0.12), fallback), fallback, "both sides across the jump");
        assert!(depth_normal(o, wall(3.5), None, strut(-0.12), strut(0.12), fallback).dot(Vec3::X).abs() > 0.9, "one side alone cannot tell (as before)");
        // A plane z = -200 + 5 x: each neighbour 5 units off in depth, on opposite sides.
        let o = Vec3::new(0.0, 0.0, -200.0);
        let steep = |x: f32, y: f32| Some(Vec3::new(x, y, -200.0 + 5.0 * x));
        let want = Vec3::new(-5.0, 0.0, 1.0).normalize();
        let n = depth_normal(o, steep(1.0, 0.0), steep(-1.0, 0.0), steep(0.0, -1.0), steep(0.0, 1.0), fallback);
        assert!((n - want).length() < 1e-4, "a steep plane: {n}");
        // A sphere of radius 50 around (0, 0, -250), at its nearest pixel.
        let sphere = |x: f32, y: f32| Some(Vec3::new(x, y, -250.0 + (2500.0 - x * x - y * y).sqrt()));
        let n = depth_normal(o, sphere(1.0, 0.0), sphere(-1.0, 0.0), sphere(0.0, -1.0), sphere(0.0, 1.0), fallback);
        assert!((n - Vec3::Z).length() < 0.02, "a curved surface at its nearest pixel (one-sided differences): {n}");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("    if max(a.w, b.w) >= NO_SIDE || a.z * b.z <= 0.0 {\n        return false;\n    }\n    let near = select(b, a, a.w <= b.w);\n    let q = o + near.xyz;\n    return near.w > RIDGE_SLOPE * length(q.xy * (o.z / q.z) - o.xy);\n"));
        assert!(shader.contains("if ridge(o, right, left) || ridge(o, down, up) {"));
    }

    /// The ridge is a slope against one pixel's step at the pixel's depth (a pixel 0.0016 of the
    /// distance wide): a wire one pixel wide standing 1.5 units proud of a wall at 300 units (3
    /// pixels' width, half the first rule's 1 %: its normal tilted about 72 degrees) takes the
    /// buffer's normal, on the screen's axis and 56 degrees off it (where the step between the two
    /// points is wider than the jump); a pixel 0.2 units before the wall keeps a geometric normal
    /// under 45 degrees from the wall's (both neighbours at one depth: the outward one is taken);
    /// off the axis, just under the limit, with the inward neighbour the nearer, the normal tilts
    /// past 45 degrees and still faces the eye; a floor seen grazing from 100 units up at 5000
    /// units and a pipe of radius 5 at its nearest pixel at 300 units keep the geometric normal.
    #[test]
    fn a_ridge_is_a_slope_against_one_pixels_step() {
        const PIXEL: f32 = 0.0016;
        let fallback = Vec3::new(0.0, 0.6, 0.8);
        // Along view ray (u, v) (tangents off the axis) at view depth z.
        let at = |u: f32, v: f32, z: f32| Some(Vec3::new(u * z, v * z, -z));
        for u in [0.0, 1.5] {
            let o = at(u, 0.0, 300.0).unwrap();
            let (right, left) = (at(u + PIXEL, 0.0, 301.5), at(u - PIXEL, 0.0, 301.5));
            let (down, up) = (at(u, -PIXEL, 300.0), at(u, PIXEL, 300.0));
            assert_eq!(depth_normal(o, right, left, down, up, fallback), fallback, "a wire 1.5 units before the wall, {u} off the axis");
            // The first rule's limit, 1 % of the distance (3 units here), would not take this 1.5-unit jump.
            if u > 0.0 {
                assert!((right.unwrap() - o).truncate().length() > 1.5 && (left.unwrap() - o).truncate().length() > 1.5, "between the points the step outgrows the jump");
            }
            let close = |x: f32| at(u + x, 0.0, 300.2);
            let n = depth_normal(o, close(PIXEL), close(-PIXEL), down, up, fallback);
            assert!(n != fallback && n.dot(Vec3::Z) > 0.7, "0.2 units before the wall, under a pixel: tilted from the wall's normal by under 45 degrees: {n}");
        }
        // Off the axis, just under the limit, the inward neighbour (toward the screen's centre) a
        // little nearer than the outward one: it is taken, its sideways step shortened by
        // perspective, and the normal tilts far past 45 degrees from the wall's; all the rule
        // promises is a normal, finite and turned to the eye.
        for (u, s) in [(1.0, 0.95), (1.5, 0.99)] {
            let (z, w) = (300.0, PIXEL * 300.0);
            let o = at(u, 0.0, z).unwrap();
            let (right, left) = (at(u + PIXEL, 0.0, z + (s + 0.005) * w), at(u - PIXEL, 0.0, z + s * w));
            let n = depth_normal(o, right, left, at(u, -PIXEL, z), at(u, PIXEL, z), fallback);
            assert!(n != fallback && n.is_finite() && (n.length() - 1.0).abs() < 1e-4, "{u} off the axis, {s} of the limit: the geometric normal: {n}");
            assert!(n.dot(o) < 0.0, "{u} off the axis, {s} of the limit: turned to the eye: {n}");
            assert!(n.dot(Vec3::Z) < 0.7, "{u} off the axis, {s} of the limit: the 45-degree bound of the screen's centre does not hold here: {n}");
        }
        // A floor 100 units under the eye, the view level; the pixel 0.02 below the horizon.
        let floor = |v: f32| at(0.0, v, 100.0 / -v);
        let o = floor(-0.02).unwrap();
        let side = |x: f32| Some(o + Vec3::new(x * 5000.0, 0.0, 0.0));
        let n = depth_normal(o, side(PIXEL), side(-PIXEL), floor(-0.02 - PIXEL), floor(-0.02 + PIXEL), fallback);
        assert!((n - Vec3::Y).length() < 1e-3, "a grazing floor: {n}");
        // A pipe of radius 5 standing upright, its axis 305 units away: its nearest pixel.
        let o = Vec3::new(0.0, 0.0, -300.0);
        let x = PIXEL * 300.0;
        let pipe = |x: f32| Some(Vec3::new(x, 0.0, -305.0 + (25.0 - x * x).sqrt()));
        let along = |y: f32| Some(Vec3::new(0.0, y, -300.0));
        let n = depth_normal(o, pipe(x), pipe(-x), along(-x), along(x), fallback);
        assert!(n != fallback && (n - Vec3::Z).length() < 0.06, "a curved prop at its nearest pixel: {n}");
    }

    /// The gap at a hit is measured against the last halving's interval: a ray that crossed the
    /// surface within it is trusted, one that was already 45 units behind an edge's near face at
    /// the tenth step is not (it was, against the coarse step's thickness).
    #[test]
    fn the_gap_is_measured_against_the_last_halving() {
        let stride = FIRST * GROWTH.powi(10);
        let (lo, hi) = (1000.0, 1000.0 + stride / (1u32 << REFINE) as f32);
        let centre = Vec2::splat(0.5);
        let crossed = hit_gap(hi - lo, lo, hi);
        assert_eq!(trust(centre, -1.0, 0.1, crossed), 1.0, "crossed within the interval: {crossed}");
        let behind_edge = hit_gap(45.0, lo, hi);
        assert_eq!(trust(centre, -1.0, 0.1, behind_edge), 0.0, "already behind the edge: {behind_edge}");
        let coarse = 45.0 / (stride * THICKNESS_STEP + THICKNESS_UNITS);
        assert!(trust(centre, -1.0, 0.1, coarse) > 0.99, "the coarse thickness trusted it: {coarse}");
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("let fine = (hi - lo) * THICKNESS_STEP + THICKNESS_UNITS;"));
        assert!(shader.contains("let gap = select(1.0, max(-ph.z - zh, 0.0) / fine, is_world_depth(sh));"));
        assert!(shader.contains("let zh = near / select(1.0, sh, is_world_depth(sh));"), "the surface's depth at the hit");
    }

    /// The stratified march: stratum 0 (a view with temporal anti-aliasing) is the march as it was,
    /// a stratum in 0..1 puts each sample within its step, never past the march's reach; the
    /// strata are fixed and every 3 x 3 window holds each once.
    #[test]
    fn the_march_is_stratified_over_3_by_3_pixels() {
        let plain = march_positions(0.0);
        let mut t = 0.0;
        let mut stride = FIRST;
        for (i, &p) in plain.iter().enumerate() {
            t += stride;
            assert!((p - t).abs() <= 1e-3 * t, "{i}: {p} against {t}");
            stride *= GROWTH;
        }
        assert!((plain[STEPS as usize - 1] - march_reach()).abs() < 0.1);
        for j in [0.05f32, 0.5, 0.95] {
            let shifted = march_positions(j);
            for i in 0..STEPS as usize {
                let before = if i == 0 { 0.0 } else { plain[i - 1] };
                assert!(shifted[i] > before && shifted[i] < plain[i], "j {j}, step {i}: {} not within ({before}, {}]", shifted[i], plain[i]);
            }
        }
        for (x0, y0) in [(0u32, 0u32), (1, 0), (5, 7), (1000, 333)] {
            let mut seen: Vec<f32> = (0..3).flat_map(|dy| (0..3).map(move |dx| stratum(x0 + dx, y0 + dy))).collect();
            seen.sort_by(f32::total_cmp);
            seen.dedup();
            assert_eq!(seen.len(), 9, "every stratum once in the window at ({x0}, {y0})");
            assert!(seen.iter().all(|&j| j > 0.0 && j < 1.0));
        }
        assert_eq!(stratum(4, 7), stratum(1, 1), "a fixed tile");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("var order = array<u32, 9>(0u, 7u, 3u, 6u, 5u, 2u, 4u, 1u, 8u);"));
        assert!(shader.contains("    var t = select(FIRST * (GROWTH * shrink - 1.0) / (GROWTH - 1.0), FIRST, j == 0.0);\n"));
        assert!(shader.contains("    let found = trace(position.xy, 0.0);\n"), "a view with temporal anti-aliasing: not stratified");
        assert!(shader.contains("let found = trace(position.xy, select(0.0, stratum(vec2<i32>(position.xy)), ssr.flags.z != 0u));"));
    }

    /// The filter on a view without temporal anti-aliasing: a flat surface's neighbours weigh by the
    /// binomial kernel, one across a depth edge or a crease does not, so a dotted hit and miss
    /// average out without bleeding over an edge; a parallel face a step away (off the plane), a
    /// neighbour of another roughness and one whose change overflowed but weighs nothing are left
    /// out; and under the self-test (every delta 0) the result is exactly 0.
    #[test]
    fn the_filter_averages_on_the_surface_only() {
        assert_eq!(filter_weight(300.0, 300.0, 1.0, 0.2, 0.2), 1.0);
        assert_eq!(filter_weight(300.0, 300.0 * (1.0 + FILTER_DEPTH), 1.0, 0.2, 0.2), 0.0, "across a depth edge");
        assert_eq!(filter_weight(300.0, 300.0, SAME_SURFACE_COS, 0.2, 0.2), 0.0, "across a crease");
        assert!(filter_weight(300.0, 301.0, 0.99, 0.2, 0.2) > 0.8, "a neighbour on a gently sloped, normal-mapped surface");
        assert_eq!(filter_weight(300.0, 300.0, 1.0, 0.2, 0.45), 0.0, "smooth trim beside duller paint");
        assert!(filter_weight(300.0, 300.0, 1.0, 0.2, 0.22) > 0.9, "a roughness map's small variation");
        let hit = Vec3::splat(0.4);
        let tap = |dx: i32, dy: i32, delta: Vec3| FilterTap { dx, dy, delta, z: 300.0, cos: 1.0, roughness: 0.2, on_plane: true };
        // A checker of hits and misses on one surface: the mean, by the kernel.
        let mut checker = Vec::new();
        for dy in -1..=1 {
            for dx in -1i32..=1 {
                checker.push(tap(dx, dy, if (dx + dy) % 2 == 0 { hit } else { Vec3::ZERO }));
            }
        }
        let mean = filtered(300.0, 0.2, hit, &checker);
        assert!((mean - hit * (8.0 / 16.0)).abs().max_element() < 1e-6, "{mean}");
        // The same with the right column across a depth edge: it is left out.
        let edged: Vec<_> = checker.iter().map(|&t| FilterTap { z: if t.dx == 1 { 400.0 } else { t.z }, ..t }).collect();
        let kept = filtered(300.0, 0.2, hit, &edged);
        assert!((kept - hit * (6.0 / 12.0)).abs().max_element() < 1e-6, "{kept}");
        // A base plate 2 units above a bench top at 150 units, parallel, in the right column: the
        // depth (1.3 %) and the normal let it through at full weight, the plane does not.
        let near = 150.0 - 2.0;
        assert_eq!(filter_weight(150.0, near, 1.0, 0.2, 0.2), 1.0, "the depth weight alone takes the plate");
        let plate: Vec<_> = checker.iter().map(|&t| if t.dx == 1 { FilterTap { z: near, on_plane: false, delta: Vec3::splat(-5.0), ..t } } else { FilterTap { z: 150.0, ..t } }).collect();
        let kept = filtered(150.0, 0.2, hit, &plate);
        assert!((kept - hit * (6.0 / 12.0)).abs().max_element() < 1e-6, "the plate left out: {kept}");
        // The same column at another roughness: left out too.
        let trim: Vec<_> = checker.iter().map(|&t| FilterTap { roughness: if t.dx == 1 { 0.45 } else { t.roughness }, ..t }).collect();
        assert!((filtered(300.0, 0.2, hit, &trim) - hit * (6.0 / 12.0)).abs().max_element() < 1e-6);
        // A neighbour across the edge whose change overflowed: skipped, not 0 x infinity.
        let overflowed: Vec<_> = edged.iter().map(|&t| if t.dx == 1 { FilterTap { delta: Vec3::INFINITY, ..t } } else { t }).collect();
        let kept = filtered(300.0, 0.2, hit, &overflowed);
        assert!(kept.is_finite() && (kept - hit * (6.0 / 12.0)).abs().max_element() < 1e-6, "{kept}");
        let zeros: Vec<_> = checker.iter().map(|&t| FilterTap { delta: Vec3::ZERO, ..t }).collect();
        assert_eq!(filtered(300.0, 0.2, Vec3::ZERO, &zeros), Vec3::ZERO, "the self-test's zero stays zero");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("    return (1.0 - smoothstep(0.5 * FILTER_DEPTH, FILTER_DEPTH, abs(zq - z) / z)) * smoothstep(SAME_SURFACE_COS, 1.0, cos)\n        * (1.0 - smoothstep(0.5 * FILTER_ROUGHNESS, FILTER_ROUGHNESS, abs(rq - r)));\n"));
        assert!(shader.contains("let w = f32((2 - abs(x)) * (2 - abs(y))) * filter_weight(z, near / dq, dot(N, nq), r, tq.b);"));
        assert!(shader.contains("            if w <= 0.0 || !on_plane(position_at(q, dq), o, plane) {\n                continue;\n            }\n            sum += w * c.rgb;\n"));
        assert!(shader.contains("    let plane = depth_normal(pixel, o, normalize((view.view_from_world * vec4(N, 0.0)).xyz));\n    let start = vec2<i32>(view.main_pass_viewport.xy);\n"));
        assert!(shader.contains("    let filtered = filter_mean(pixel, own.rgb, N, t0.b);\n"), "the roughness from the caller's target 0, not read again");
        assert!(!shader.contains("let r = textureLoad(surface_0, pixel, 0).b;"));
    }

    /// The ray's origin on a multisampled view is where sample 0 lies, whose depth it takes: in the
    /// standard 4x pattern an eighth of a pixel left of the centre and three eighths up; each
    /// pattern centred on the pixel; the shader holds the same tables.
    #[test]
    fn the_origin_is_at_sample_0() {
        assert_eq!(standard_location(4, 0) - Vec2::splat(0.5), Vec2::new(-0.125, -0.375));
        assert_eq!(standard_location(2, 0) - Vec2::splat(0.5), Vec2::new(0.25, 0.25));
        assert_eq!(standard_location(8, 0) - Vec2::splat(0.5), Vec2::new(0.0625, -0.1875));
        assert_eq!(standard_location(1, 0), Vec2::splat(0.5), "single-sample: the centre");
        for (count, table) in [2u32, 4, 8].into_iter().zip(STANDARD_LOCATIONS) {
            assert_eq!(table.len(), count as usize);
            let mean = (0..count).map(|s| standard_location(count, s)).sum::<Vec2>() / count as f32;
            assert_eq!(mean, Vec2::splat(0.5), "{count}: centred");
            let listed = table.iter().map(|(x, y)| format!("vec2({x:?}, {y:?})")).collect::<Vec<_>>().join(", ");
            assert!(include_str!("../surface_reflections.wesl").contains(&format!("array<vec2<f32>, {count}>({listed});")), "{count}: {listed}");
        }
        let shader = include_str!("../surface_reflections.wesl");
        // `position_at` places the point at sample 0's place and `point_at` takes it into UV.
        assert!(shader.contains("    return point_at(vec2<f32>(p) + 0.5 + sample_0_offset(), d);"));
        assert!(shader.contains("    let uv = (xy - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;"));
        assert!(shader.contains("    let o = position_at(pixel, d);"));
    }

    /// The march reaches about 6,550 units (water's about 9,000), its first step a hand's width.
    #[test]
    fn the_march_reaches() {
        let reach = march_reach();
        assert!((6500.0..6600.0).contains(&reach), "{reach}");
    }

    #[test]
    fn the_amount_by_roughness_and_mark() {
        let cut = ReflectionReach(0.60).cut();
        assert_eq!(amount(0.1, 0, cut), 0.0, "no data: nothing");
        assert_eq!(amount(0.1, 1, cut), 1.0);
        assert_eq!(amount(0.45, 1, cut), 1.0);
        assert_eq!(amount(0.60, 1, cut), 0.0);
        assert_eq!(amount(0.9, 1, cut), 0.0);
        let mid = amount(0.525, 1, cut);
        assert!((mid - 0.5).abs() < 1e-5, "{mid}");
        assert_eq!(amount(0.1, 2, cut), PROBE_TRUST, "room probes: held back");
        assert_eq!(amount(0.1, 3, cut), 1.0);
        assert_eq!(amount(0.85, 1, ReflectionReach(0.90).cut()), 1.0 - smoothstep(0.75, 0.90, 0.85), "the highest reach takes duller surfaces");
    }

    #[test]
    fn the_trust_fades() {
        let centre = Vec2::splat(0.5);
        assert_eq!(trust(centre, -1.0, 0.1, 0.0), 1.0, "a clean hit mid-screen, away from the camera, early");
        assert_eq!(trust(Vec2::new(0.0, 0.5), -1.0, 0.1, 0.0), 0.0, "at the edge");
        assert!(trust(Vec2::new(0.04, 0.5), -1.0, 0.1, 0.0) < 1.0);
        assert_eq!(trust(Vec2::new(EDGE_FADE, 0.5), -1.0, 0.1, 0.0), 1.0);
        assert_eq!(trust(centre, FACING_START, 0.1, 0.0), 1.0);
        assert_eq!(trust(centre, FACING_END, 0.1, 0.0), 0.0, "facing the camera");
        assert_eq!(trust(centre, -1.0, MARCH_FADE_START, 0.0), 1.0);
        assert_eq!(trust(centre, -1.0, 1.0, 0.0), 0.0, "the march's whole length");
        let last = trust(centre, -1.0, march_spent(STEPS - 1), 0.0);
        assert!(last > 0.0 && last < 0.1, "the last step can hit, trusted little: {last}");
        assert_eq!(march_spent(0), 0.0);
        assert_eq!(trust(centre, -1.0, 0.1, GAP_FADE_START), 1.0);
        assert_eq!(trust(centre, -1.0, 0.1, 1.0), 0.0, "behind the depth by the whole thickness: a gap, not a hit");
    }

    /// The cone: a mirror reads the sharp copy, a rough surface far from its hit a blurred level,
    /// and a cone wider than the pyramid's top is no longer trusted.
    #[test]
    fn the_cone_picks_the_level() {
        // 1280 x 720 with a vertical field of view of 46 degrees: about 848 px of focal length.
        let focal = 360.0 / (23.0f32).to_radians().tan();
        assert_eq!(cone_level(BEVY_ROUGHNESS_FLOOR, 0.0, 300.0, 600.0, focal), (2.0 * 300.0 * 0.089 * 0.089 * focal / 600.0).max(1.0).log2(), "Bevy's floor on the roughness");
        assert!(cone_level(BEVY_ROUGHNESS_FLOOR, 0.089, 300.0, 600.0, focal) < 3.0, "a smooth surface reads near the sharp copy");
        let rough = cone_level(BEVY_ROUGHNESS_FLOOR, 0.6, 300.0, 600.0, focal);
        assert!((6.0..9.0).contains(&rough), "{rough}");
        assert!(cone_level(BEVY_ROUGHNESS_FLOOR, 0.6, 100.0, 600.0, focal) < rough, "a nearer hit is sharper");
        assert!(cone_level(BEVY_ROUGHNESS_FLOOR, 0.6, 300.0, 1200.0, focal) < rough, "a hit further from the eye covers fewer pixels");
        let top = (MAX_LEVELS - 1) as f32;
        assert_eq!(cone_trust(top, top), 1.0);
        assert_eq!(cone_trust(top + CONE_FADE, top), 0.0);
        assert!(cone_trust(top + 1.0, top) > 0.0 && cone_trust(top + 1.0, top) < 1.0);
    }

    /// A multisampled edge pixel: the samples on sample 0's surface take its change, those on an
    /// object standing on it (another normal, its depth the same where it touches) or on a shape
    /// without data do not; a pixel inside one triangle gives it to every sample.
    #[test]
    fn the_change_goes_to_the_samples_on_sample_0s_surface() {
        let top = Vec3::Y;
        let side = Vec3::X;
        assert_eq!(same_surface_mask(top, &[(1, top); 4]), 0b1111, "one surface: every sample");
        assert_eq!(same_surface_mask(top, &[(1, top), (1, side), (1, top), (1, side)]), 0b0101, "a vise's side against the bench top");
        assert_eq!(same_surface_mask(top, &[(1, top), (0, top), (1, top), (0, Vec3::ZERO)]), 0b0101, "samples without data");
        assert_eq!(same_surface_mask(top, &[(2, top), (1, -top), (1, (top + 0.3 * side).normalize()), (1, (top + side).normalize())]), 0b0101, "within about 26 degrees");
        assert_eq!(same_surface_mask(top, &[(1, top)]), 1, "sample 0 alone");
        assert_eq!(same_surface_mask(top, &[(1, side); 8]), 1, "sample 0 always (its surface was traced)");
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("if nvf_surface_mark(t) != MARK_NONE && dot(nvf_surface_decode_normal(t.rg), n0) >= SAME_SURFACE_COS {"));
        assert!(shader.contains("    @builtin(sample_mask) mask: u32,"));
    }

    /// A multisampled edge pixel at a face parallel to the traced one: the normal agrees, the
    /// plane does not, so its samples keep their own picture; samples on the traced plane, at
    /// their own places in the pixel, take the change.
    #[test]
    fn a_parallel_face_keeps_its_samples() {
        let up = Vec3::Y;
        // The bench top: the plane y = -50 in view space, 150 units ahead; a base plate 2 units
        // above it, parallel.
        let o = Vec3::new(0.0, -50.0, -150.0);
        let top = |x: f32, z: f32| Some(Vec3::new(x, -50.0, z));
        let plate = |x: f32, z: f32| Some(Vec3::new(x, -48.0, z));
        let samples = [(1, up, top(0.0, -150.0)), (1, up, plate(0.1, -150.1)), (1, up, top(-0.1, -149.9)), (1, up, plate(0.05, -150.2))];
        assert_eq!(same_surface_mask_planar(up, o, up, &samples), 0b0101, "the plate's samples are left out");
        assert_eq!(same_surface_mask(up, &samples.map(|(m, n, _)| (m, n))), 0b1111, "by the normal alone they took the change");
        let flat = [(1, up, top(0.0, -150.0)), (1, up, top(0.1, -150.1)), (1, up, top(-0.1, -149.9)), (1, up, None)];
        assert_eq!(same_surface_mask_planar(up, o, up, &flat), 0b0111, "one surface; a sample on the sky left out");
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("if is_world_depth(ds) && on_plane(point_at(vec2<f32>(pixel) + standard_location(count, s), ds), o, plane) {"));
        assert!(shader.contains("if nvf_surface_mark(t) != MARK_NONE && dot(nvf_surface_decode_normal(t.rg), n0) >= SAME_SURFACE_COS {"));
    }

    /// The leak guard: every level above 0 is tested, a fraction too, against the reach of a
    /// trilinear read there; a whole level is held to its texels' reach exactly as before; the
    /// hit's depth is the surface's, not the ray's.
    #[test]
    fn the_leak_guard_tests_every_level_above_0() {
        assert_eq!(level_reach(0.0), 1.5);
        assert_eq!(level_reach(1.0), 3.0, "a whole level: its texels");
        assert_eq!(level_reach(2.0), 6.0);
        assert_eq!(level_reach(7.0), 192.0);
        assert_eq!(level_reach(0.5), 2.25, "half of level 0's reach and half of level 1's");
        assert!((level_reach(0.999) - 3.0).abs() < 0.01, "continuous at a whole level");
        assert_eq!(guarded_level(0.9, |_| false), 0.0, "below 1 the guard still lowers it");
        assert_eq!(guarded_level(0.9, |_| true), 0.9, "clear: kept");
        assert_eq!(guarded_level(0.0, |_| false), 0.0, "0 is never tested");
        assert_eq!(guarded_level(7.0, |_| false), 0.0, "all the way down");
        assert_eq!(guarded_level(7.0, |r| r <= 6.0), 2.0, "clear to 6 px: level 2, whose texels reach 6 px");
        assert_eq!(guarded_level(2.5, |r| r <= 6.0), 2.0, "level 2 alone, as strict as the old 1.5 at its upper level");
        assert_eq!(guarded_level(2.5, |r| r <= 9.0), 2.5, "clear at its own reach: kept");
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("return PROBE_SCALE * exp2(n) * (1.0 + level - n);"));
        assert!(shader.contains("if level <= 0.0 || clear_at(centre, level_reach(level), z) {"));
        assert!(shader.contains("return Hit(uh, hi, select(-ph.z, zh, is_world_depth(sh)),"), "the surface's depth at the hit");
    }

    /// The level follows the distance to the nearest depth edge continuously: as the clear radius
    /// grows the level never falls and never jumps by more than a halving's step (1/8 of a level),
    /// so neighbouring hits at neighbouring distances get neighbouring levels. The whole-level
    /// guard before this round failed this (it jumped by a level).
    #[test]
    fn the_leak_guard_is_continuous_in_the_clear_radius() {
        let step = 1.0 / (1u32 << GUARD_HALVINGS) as f32;
        for wanted in [0.7f32, 2.5, 4.2, 7.0] {
            let mut last = guarded_level(wanted, |r| r <= 0.5);
            let mut radius = 0.5f32;
            while radius < 400.0 {
                radius *= 1.002;
                let level = guarded_level(wanted, |r| r <= radius);
                assert!(level >= last - 1e-6, "wanted {wanted}, radius {radius}: {level} after {last}");
                assert!(level - last <= step + 1e-5, "wanted {wanted}, radius {radius}: {level} after {last}");
                assert!(level == 0.0 || level_reach(level) <= radius, "wanted {wanted}, radius {radius}: the reach of {level} is clear");
                last = level;
            }
            assert_eq!(last, wanted, "clear far enough: the cone's level");
        }
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains(&format!("const GUARD_HALVINGS: i32 = {GUARD_HALVINGS};")));
    }

    /// The shader holds the same numbers as this mirror.
    #[test]
    fn the_shaders_have_the_numbers() {
        let shader = include_str!("../surface_reflections.wesl");
        for line in [
            format!("const STEPS: i32 = {STEPS};"),
            format!("const FIRST: f32 = {FIRST:?};"),
            format!("const GROWTH: f32 = {GROWTH:?};"),
            format!("const REFINE: i32 = {REFINE};"),
            format!("const THICKNESS_STEP: f32 = {THICKNESS_STEP:?};"),
            format!("const THICKNESS_UNITS: f32 = {THICKNESS_UNITS:?};"),
            format!("const EDGE_FADE: f32 = {EDGE_FADE:?};"),
            format!("const FACING_START: f32 = {FACING_START:?};"),
            format!("const FACING_END: f32 = {FACING_END:?};"),
            format!("const MARCH_FADE_START: f32 = {MARCH_FADE_START:?};"),
            format!("const GAP_FADE_START: f32 = {GAP_FADE_START:?};"),
            format!("const CONE_SCALE: f32 = {CONE_SCALE:?};"),
            format!("const LEAK_TOLERANCE: f32 = {LEAK_TOLERANCE:?};"),
            format!("const CONE_FADE: f32 = {CONE_FADE:?};"),
            format!("const GUARD_STEPS: i32 = {MAX_LEVELS};"),
            format!("const SAME_SURFACE_COS: f32 = {SAME_SURFACE_COS:?};"),
            format!("const PROBE_SCALE: f32 = {PROBE_SCALE:?};"),
            format!("const ABOVE_FADE: f32 = {ABOVE_FADE:?};"),
            format!("const PLANE_UNITS: f32 = {PLANE_UNITS:?};"),
            format!("const PLANE_SHARE: f32 = {PLANE_SHARE:?};"),
            format!("const PLANE_SLOPE: f32 = {PLANE_SLOPE:?};"),
            format!("const RIDGE_SLOPE: f32 = {RIDGE_SLOPE:?};"),
            format!("const FILTER_DEPTH: f32 = {FILTER_DEPTH:?};"),
            format!("const FILTER_ROUGHNESS: f32 = {FILTER_ROUGHNESS:?};"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
        assert!(shader.contains("let width = 2.0 * hit.t * CONE_SCALE * roughness * focal_px / max(hit.z, 1.0e-3);"), "the cone as `cone_level` has it");
        let check = include_str!("../surface_reflections_check.wesl");
        for (n, name) in ["changed", "traced", "pixels"].iter().enumerate() {
            assert!(check.contains(&format!("// {n}: {name}")), "{name}");
        }
        assert!(include_str!("../surface_reflections_downsample.wesl").contains("fn downsample("));
    }

    /// The cube's direction and level are Bevy's: the vendored functions the shader repeats are
    /// unchanged there.
    #[test]
    fn the_cube_is_read_as_bevy_reads_it() {
        let environment = include_str!("../../../vendor/bevy_pbr/src/light_probe/environment_map.wesl").replace("\r\n", "\n");
        assert!(environment.contains(
            "fn radiance_sample_direction(N: vec3<f32>, R: vec3<f32>, roughness: f32) -> vec3<f32> {\n    let smoothness = saturate(1.0 - roughness);\n    let lerp_factor = smoothness * (sqrt(smoothness) + roughness);\n    return mix(N, R, lerp_factor);\n}"
        ));
        assert!(environment.contains("radiance_sample_dir = quat_rotate(light_probes.view_rotation, radiance_sample_dir);"));
        assert!(environment.contains("radiance_sample_dir.z = -radiance_sample_dir.z;"));
        assert!(environment.contains("let radiance_level = perceptual_roughness * f32(light_probes.smallest_specular_mip_level_for_view);"));
        assert!(environment.contains("radiance_level).rgb * intensity;"));
        let lighting = include_str!("../../../vendor/bevy_pbr/src/render/pbr_lighting.wesl").replace("\r\n", "\n");
        assert!(lighting.contains("let clampedPerceptualRoughness = clamp(perceptualRoughness, 0.089, 1.0);\n    return clampedPerceptualRoughness * clampedPerceptualRoughness;"));
        let functions = include_str!("../../../vendor/bevy_pbr/src/render/pbr_functions.wesl");
        assert!(functions.contains("let R = reflect(-in.V, in.N);"));
    }

    /// Under Physical lighting the pass takes the floor the forward shading has then (#8336): the
    /// edit's replacement, the shader's constant and the CPU mirror's agree, and Bevy's floor stays
    /// where the edit is not made.
    #[test]
    fn the_roughness_floor_is_the_forward_shadings() {
        let (bevy, physical) = crate::lights::display_shader::ROUGHNESS_FLOOR_EDIT;
        assert!(bevy.contains(&format!("clamp(perceptualRoughness, {BEVY_ROUGHNESS_FLOOR}, 1.0)")), "{bevy}");
        assert!(physical.contains(&format!("clamp(perceptualRoughness, {PHYSICAL_ROUGHNESS_FLOOR}, 1.0)")), "{physical}");
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains(&format!("const PHYSICAL_ROUGHNESS_FLOOR: f32 = {PHYSICAL_ROUGHNESS_FLOOR};")));
        assert!(shader.contains(&format!("clamp(perceptual_roughness, select({BEVY_ROUGHNESS_FLOOR}, PHYSICAL_ROUGHNESS_FLOOR, ssr.flags.w != 0u), 1.0)")));
        assert_eq!(roughness_floor(false), BEVY_ROUGHNESS_FLOOR);
        assert_eq!(roughness_floor(true), PHYSICAL_ROUGHNESS_FLOOR);
        let focal = 900.0;
        let (wide, narrow) = (cone_level(roughness_floor(false), 0.0, 3000.0, 600.0, focal), cone_level(roughness_floor(true), 0.0, 3000.0, 600.0, focal));
        assert!(narrow < wide, "a mirror's cone is narrower under Physical lighting: {narrow} < {wide}");
        assert_eq!(cone_level(roughness_floor(true), 0.5, 300.0, 600.0, focal), cone_level(roughness_floor(false), 0.5, 300.0, 600.0, focal), "above both floors the same");
    }

    /// The pass's values are held finite and within the half floats' range before `changes`, the
    /// filter and the blend (#8336): the cube's term, the hit's colour, the change, and both sides
    /// of the guard in `finish`; and the depth at the hit is divided only where it is the world's.
    #[test]
    fn the_pass_holds_its_values_finite() {
        let shader = include_str!("../surface_reflections.wesl").replace("\r\n", "\n");
        assert!(shader.contains("const HALF_MAX: f32 = 65504.0;"));
        assert_eq!(half::f16::MAX.to_f32(), 65504.0);
        assert!(shader.contains("let finite = (bitcast<vec3<u32>>(v) & vec3(0x7f800000u)) != vec3(0x7f800000u);\n    return select(vec3(0.0), clamp(v, vec3(-HALF_MAX), vec3(HALF_MAX)), finite);"));
        assert!(shader.contains("let cube_term = finite_half(textureSampleLevel(cube, cube_sampler, dir, level).rgb * ssr.params.z * view.exposure);"));
        assert!(shader.contains("var colour = finite_half(textureSampleLevel(opaque, opaque_sampler, texel, levels.x).rgb);"));
        assert!(shader.contains("out.delta = finite_half(out.trust * (colour - cube_term));"));
        assert!(shader.contains("let picture = finite_half(opaque_picture(pixel));"));
        assert!(shader.contains("return output(max(finite_half(change), -picture), mask);"));
        assert!(shader.contains("let zh = near / select(1.0, sh, is_world_depth(sh));"));
        assert!(!shader.contains("near / sh,") && !shader.contains("near / sh)"), "no eager division by a sky depth");
    }

    /// 48 bytes: the cut, the rotation the inverse of the light's (as Bevy passes `view_rotation`).
    #[test]
    fn the_uniform() {
        let rotation = Quat::from_rotation_y(0.5);
        let bytes = uniform_bytes((0.45, 0.6), true, 2.0, rotation, 5, false, false);
        assert_eq!(bytes.len(), 48);
        let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        let u = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((f(0), f(1), f(2), f(3)), (0.45, 0.6, 2.0, PROBE_TRUST));
        let inverse = rotation.inverse();
        assert_eq!((f(4), f(5), f(6), f(7)), (inverse.x, inverse.y, inverse.z, inverse.w));
        assert_eq!((u(8), u(9)), (1, 5));
        assert_eq!(u(10), 0, "a view with temporal anti-aliasing: not stratified");
        assert_eq!(u(11), 0, "Bevy's roughness floor");
        let stratified = uniform_bytes((0.45, 0.6), false, 2.0, rotation, 5, true, false);
        assert_eq!(u32::from_le_bytes(stratified[40..44].try_into().unwrap()), 1, "without: stratified");
        let physical = uniform_bytes((0.45, 0.6), false, 2.0, rotation, 5, false, true);
        assert_eq!(u32::from_le_bytes(physical[44..48].try_into().unwrap()), 1, "Physical lighting: its floor");
    }

    /// A zero output keeps the destination's bits: one times the destination plus one times zero
    /// for the colour, the alpha untouched.
    #[test]
    fn the_blend_adds() {
        assert_eq!(ADD.color, BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add });
        assert_eq!(ADD.alpha.src_factor, BlendFactor::Zero);
        assert_eq!(ADD.alpha.dst_factor, BlendFactor::One);
    }

    /// The pyramid: down to one texel, at most 8 levels; about a third more than the copy.
    #[test]
    fn the_memory() {
        assert_eq!(pyramid_levels(1920, 1080), 8);
        assert_eq!(pyramid_levels(1280, 720), 8);
        assert_eq!(pyramid_levels(64, 32), 7);
        assert_eq!(pyramid_levels(1, 1), 1);
        assert_eq!(copy_bytes(1920, 1080, false), 22_116_960); // 22.1 MB: 16.6 MB and its levels
        assert_eq!(copy_bytes(1280, 720, false), 9_830_000);
        assert_eq!(copy_bytes(1280, 720, true), 9_830_000 + 8 * 1280 * 720);
        assert_eq!(total_bytes(1920, 1080, 1, false), 12 * 1920 * 1080 + 22_116_960); // 47.0 MB
        assert_eq!(total_bytes(1920, 1080, 4, false), 12 * 5 * 1920 * 1080 + 22_116_960); // 146.5 MB
        // Without temporal anti-aliasing, the filter's texture: 8 bytes a pixel more.
        assert_eq!(total_bytes(1920, 1080, 1, true), (12 + 8) * 1920 * 1080 + 22_116_960); // 63.6 MB
        assert_eq!(total_bytes(1920, 1080, 4, true), (12 * 5 + 8) * 1920 * 1080 + 22_116_960); // 163.1 MB
        assert_eq!(
            filter_line(true, UVec2::new(1920, 1080)),
            "screen-space reflections: filtered (no temporal anti-aliasing on this view: the march's start stratified over 3 x 3 pixels, the change smoothed by an edge-aware 3 x 3 filter; its texture 16.6 MB at 1920x1080)"
        );
        assert_eq!(filter_line(false, UVec2::new(1920, 1080)), "screen-space reflections: not filtered (the view's temporal anti-aliasing or upscaler smooths it)");
        assert!(
            temporal_of(true, None)
                && temporal_of(false, Some(crate::upscaler::prep::UpscaleSettings::Dlss(crate::upscaler::UpscaleQuality::Quality)))
                && !temporal_of(false, None)
        );
        let line = active_line(4, UVec2::new(1920, 1080), false);
        assert_eq!(line, "screen-space reflections: active (MSAA 4x, the samples resolved into the copy; the buffer 124.4 MB and the colour pyramid (8 levels) 22.1 MB at 1920x1080)");
        let line = active_line(1, UVec2::new(1280, 720), true);
        assert!(line.starts_with("screen-space reflections: active (single-sample; the buffer 11.1 MB and the colour pyramid (8 levels) 17.2 MB at 1280x720; self-test"), "{line}");
    }

    #[test]
    fn the_row_greys_while_off_where_refused_and_says_its_memory() {
        let refused = RowFacts { size: Some(UVec2::new(1920, 1080)), samples: 8, supported: Some(false), temporal: false };
        assert_eq!(refused_status(refused, false), Some(REFUSED), "off and refused: greyed");
        assert_eq!(refused_status(refused, true), None, "on: live, so it can be turned off");
        assert_eq!(note_of(refused, true).as_deref(), Some("Not with this anti-aliasing on this GPU, so this does nothing. It can be turned off, not on again."));
        let fine = RowFacts { size: Some(UVec2::new(1920, 1080)), samples: 4, supported: Some(true), temporal: false };
        assert_eq!(refused_status(fine, false), None);
        let note = note_of(fine, false).unwrap();
        assert_eq!(note, "On: pack materials also reflect the screen. Uses about 163.1 MB at 1920x1080 with 4x multisampling. Takes effect at the next start. Not in the original.");
        assert!(nvf_play::settings::note_over_budget(&note).is_none());
        assert!(nvf_play::settings::note_says_next_start(&note));
        let single = note_of(RowFacts { size: Some(UVec2::new(3840, 2160)), samples: 1, supported: Some(true), temporal: true }, true).unwrap();
        assert!(single.contains("Uses about 188.0 MB at 3840x2160. Takes effect"), "{single}");
        let unfiltered = note_of(RowFacts { size: Some(UVec2::new(1920, 1080)), samples: 1, supported: Some(true), temporal: false }, true).unwrap();
        assert!(unfiltered.contains("Uses about 63.6 MB at 1920x1080. Takes effect"), "without temporal anti-aliasing, the filter's texture: {unfiltered}");
        assert_eq!(note_of(RowFacts::default(), false), None, "before the view's size: its own note");
        for zero in [UVec2::ZERO, UVec2::new(0, 1080), UVec2::new(1920, 0)] {
            let minimised = RowFacts { size: Some(zero), samples: 4, supported: Some(true), temporal: false };
            assert_eq!(note_of(minimised, true), None, "a zero size ({zero}) is no size to tell: its own note");
        }
        assert_eq!(refused_status(RowFacts::default(), false), None, "before the adapter's answer: live");
    }

    /// The cube goes from every view that held one and has no lit world camera this frame: one
    /// whose camera lost its light, and one that is no longer the world camera's (#8336).
    #[test]
    fn a_cube_goes_from_a_view_no_longer_lit() {
        let [a, b, c] = [Entity::from_raw_u32(1), Entity::from_raw_u32(2), Entity::from_raw_u32(3)].map(Option::unwrap);
        assert_eq!(cubes_to_take(&[a, b], &[a, b]), Vec::<Entity>::new(), "both still lit");
        assert_eq!(cubes_to_take(&[a, b], &[a]), vec![b], "b lost its light or its FlyCam");
        assert_eq!(cubes_to_take(&[], &[c]), Vec::<Entity>::new(), "a new one is inserted, nothing taken");
        assert_eq!(cubes_to_take(&[a], &[]), vec![a]);
    }

    #[test]
    fn the_check_line() {
        let bytes: Vec<u8> = [0u32, 1200, 921600, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(check_line(&bytes).as_deref(), Some("screen-space reflections self-test: 0 of 921600 pixels changed (1200 traced)"));
        assert_eq!(check_line(&bytes[..8]), None);
        // The developer view's words after the self-test's, in the view shader's order.
        let both: Vec<u8> = [0u32, 1200, 921600, 0, 1200, 900, 3, 921600].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(both.len(), COUNT_WORDS * 4);
        assert_eq!(check_line(&both).as_deref(), Some("screen-space reflections self-test: 0 of 921600 pixels changed (1200 traced)"), "the self-test's line reads its words alone");
        assert_eq!(view_line(&both).as_deref(), Some("screen-space reflections view: 1200 of 921600 pixels traced, 900 hit; the guard held 3"));
        assert_eq!(view_line(&bytes), None, "16 bytes: no view counts");
        let view = include_str!("../surface_reflections_view.wesl");
        for (n, name) in ["traced", "hits", "clamped", "pixels"].iter().enumerate() {
            assert!(view.contains(&format!("// {}: {name}", n + 4)), "{name}");
        }
        assert_eq!(switch_asked(VIEW_AID, Some("1")), Ok(true));
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("let clamped = any(change < -finite_half(opaque_picture(pixel)));"), "the view's guard is the pass's: change below -picture");
    }

    /// On single-sample views the copy and its pyramid are sized to the active main-pass rectangle
    /// (avoiding black padding under upscalers and render scale, and respecting non-zero viewport
    /// origins); on MSAA views `take_picture` resolves the whole attachment into level 0, so the
    /// copy stays at `main_size`.
    #[test]
    fn copy_rect_matches_active_rect_on_single_sample_and_main_size_on_msaa() {
        let main = UVec2::new(1920, 1080);
        let full = UVec4::new(0, 0, 1920, 1080);
        assert_eq!(copy_rect(full, None, main, 1), (UVec2::ZERO, main));
        // Upscaled / render-scaled single-sample view: copy equals the active render rect.
        let scaled = UVec2::new(1280, 720);
        assert_eq!(copy_rect(full, Some(scaled), main, 1), (UVec2::ZERO, scaled));
        assert_eq!(pyramid_levels(scaled.x, scaled.y), 8);
        assert_eq!(pyramid_levels(64, 32), 7);
        // Non-zero viewport origin on single-sample view, with and without override.
        let offset_vp = UVec4::new(100, 50, 800, 600);
        assert_eq!(copy_rect(offset_vp, None, main, 1), (UVec2::new(100, 50), UVec2::new(800, 600)));
        assert_eq!(copy_rect(offset_vp, Some(UVec2::new(640, 480)), main, 1), (UVec2::new(100, 50), UVec2::new(640, 480)));
        // Clamping keeps origin + rect inside main_size and at least 1x1, even when origin >=
        // main_size or main_size is zero (no unsigned underflow).
        assert_eq!(copy_rect(UVec4::new(1900, 1070, 500, 500), None, main, 1), (UVec2::new(1900, 1070), UVec2::new(20, 10)));
        assert_eq!(copy_rect(UVec4::new(0, 0, 0, 0), Some(UVec2::ZERO), main, 1), (UVec2::ZERO, UVec2::ONE));
        for (vp, over, size) in [
            (UVec4::new(1920, 1080, 500, 500), None, main),
            (UVec4::new(3000, 2000, 800, 600), Some(UVec2::new(640, 480)), main),
            (UVec4::new(10, 20, 800, 600), None, UVec2::ZERO),
            (UVec4::ZERO, Some(UVec2::new(100, 100)), UVec2::ZERO),
        ] {
            let bound = size.max(UVec2::ONE);
            let (origin, rect) = main_pass_rect(vp, over, size);
            assert!(rect.x >= 1 && rect.y >= 1 && origin.x + rect.x <= bound.x && origin.y + rect.y <= bound.y, "{vp:?} {over:?} {size:?} -> ({origin:?}, {rect:?})");
            let (c_origin, c_rect) = copy_rect(vp, over, size, 1);
            assert_eq!((c_origin, c_rect), (origin, rect));
            assert_eq!(copy_rect(vp, over, size, 4), (UVec2::ZERO, bound));
        }
        // MSAA views keep the copy at main_size from (0, 0), while main_pass_rect still gives the
        // active scissor rectangle.
        assert_eq!(copy_rect(full, Some(scaled), main, 4), (UVec2::ZERO, main));
        assert_eq!(copy_rect(offset_vp, None, main, 4), (UVec2::ZERO, main));
        assert_eq!(main_pass_rect(offset_vp, None, main), (UVec2::new(100, 50), UVec2::new(800, 600)));
        let shader = include_str!("../surface_reflections.wesl");
        assert!(shader.contains("@if(!MULTISAMPLED) let texel = hit.uv;"));
        assert!(shader.contains("@if(MULTISAMPLED) let texel = (view.main_pass_viewport.xy + hit.uv * view.main_pass_viewport.zw) / vec2<f32>(textureDimensions(opaque));"));
        assert!(shader.contains("@if(!MULTISAMPLED) return textureLoad(opaque, pixel - vec2<i32>(view.main_pass_viewport.xy), 0).rgb;"));
        assert!(shader.contains("@if(MULTISAMPLED) return textureLoad(opaque, pixel, 0).rgb;"));
    }

    /// Odd-aware mip pyramid box filter: weights sum to 1, every source texel receives equal total
    /// weight, uniform colours stay exact, `src == 1` is safe, and 1920x1080 / 1366x768 mip 7
    /// centroid drift is eliminated (was ~50-80 px under the old 2x2 filter that dropped odd tails).
    #[test]
    fn odd_aware_downsample_conserves_weights_and_eliminates_mip_drift() {
        for src in [1u32, 2, 3, 4, 5, 6, 7, 16, 17, 33, 67, 135, 683, 1080, 1366, 1920] {
            let dst = (src / 2).max(1);
            let mut coverage = vec![0.0f32; src as usize];
            for i in 0..dst {
                let w = downsample_axis_weights(src, i);
                assert!((w[0] + w[1] + w[2] - 1.0).abs() < 1e-6, "src={src} i={i}: {w:?}");
                for (d, &weight) in w.iter().enumerate() {
                    if weight > 0.0 {
                        let s = (2 * i + d as u32) as usize;
                        assert!(s < src as usize, "src={src} i={i} d={d} out of bounds");
                        coverage[s] += weight;
                    }
                }
            }
            let expected_coverage = dst as f32 / src as f32;
            for (s, &c) in coverage.iter().enumerate() {
                assert!((c - expected_coverage).abs() < 1e-5, "src={src} texel={s}: coverage {c} != {expected_coverage}");
            }
        }
        // Uniform colours stay exact across odd, even, and 1-texel-wide levels.
        let colour = Vec4::new(0.25, 0.75, 1.5, 1.0);
        for (mut w, mut h) in [(17u32, 13u32), (1, 5), (5, 1), (1, 1), (3, 1)] {
            let mut img = vec![colour; (w * h) as usize];
            for _ in 1..pyramid_levels(w, h) {
                (w, h, img) = downsample_level(w, h, &img);
                assert_eq!(img.len(), (w * h) as usize);
                for &px in &img {
                    assert!((px - colour).abs().max_element() < 1e-5, "{w}x{h}: {px}");
                }
            }
        }
        // Mip 7 centroid drift for 1920x1080 and 1366x768 (1D ramp along each axis exercises the
        // separable filter and `src == 1` on the orthogonal axis simultaneously).
        for (dim, horizontal, old_drift_min) in [(1920u32, true, 0.0f32), (1080, false, 50.0), (1366, true, 80.0), (768, false, 0.0)] {
            let (mut w, mut h) = if horizontal { (dim, 1) } else { (1, dim) };
            let mut img: Vec<Vec4> = (0..dim).map(|k| Vec4::splat(k as f32 + 0.5)).collect();
            for _ in 1..MAX_LEVELS {
                (w, h, img) = downsample_level(w, h, &img);
            }
            let n7 = img.len();
            assert_eq!(n7, (w * h) as usize);
            let mean: f32 = img.iter().map(|v| v.x).sum::<f32>() / n7 as f32;
            assert!((mean - 0.5 * dim as f32).abs() < 0.01, "dim={dim}: global centroid drifted to {mean} (expected {})", 0.5 * dim as f32);
            // Center texels have near-zero error; worst edge texel is < 1.5 px (vs > 50-80 px old).
            let mid = n7 / 2;
            let expected_mid = (mid as f32 + 0.5) * dim as f32 / n7 as f32;
            assert!((img[mid].x - expected_mid).abs() < 0.5, "dim={dim} mid={mid}: {} vs {expected_mid}", img[mid].x);
            let max_err = img
                .iter()
                .enumerate()
                .map(|(i, v)| (v.x - (i as f32 + 0.5) * dim as f32 / n7 as f32).abs())
                .fold(0.0f32, f32::max);
            assert!(max_err < 1.5, "dim={dim}: max per-texel mip 7 error {max_err} px");
            if old_drift_min > 0.0 {
                let mut old: Vec<f32> = (0..dim).map(|k| k as f32 + 0.5).collect();
                for _ in 1..MAX_LEVELS {
                    let n = (old.len() / 2).max(1);
                    old = (0..n).map(|i| 0.5 * (old[2 * i] + old[2 * i + 1])).collect();
                }
                let old_max = old
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| (v - (i as f32 + 0.5) * dim as f32 / old.len() as f32).abs())
                    .fold(0.0f32, f32::max);
                assert!(old_max > old_drift_min, "dim={dim}: old 2x2 filter drifted by {old_max} px");
            }
        }
        // 2D non-uniform ramps on odd x even (135x136) and odd x odd (135x135) sizes: verify both
        // axes and their product across the entire pyramid down to 1x1.
        for (w0, h0) in [(135u32, 136u32), (135, 135)] {
            let (mut w, mut h) = (w0, h0);
            let mut img = Vec::with_capacity((w0 * h0) as usize);
            for y in 0..h0 {
                for x in 0..w0 {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    img.push(Vec4::new(cx, cy, cx * cy, 1.0));
                }
            }
            for _ in 1..pyramid_levels(w0, h0) {
                (w, h, img) = downsample_level(w, h, &img);
                assert_eq!(img.len(), (w * h) as usize);
                let count = img.len() as f32;
                let mean = img.iter().copied().sum::<Vec4>() / count;
                assert!((mean.x - 0.5 * w0 as f32).abs() < 1e-2, "{w0}x{h0} -> {w}x{h}: mean.x {}", mean.x);
                assert!((mean.y - 0.5 * h0 as f32).abs() < 1e-2, "{w0}x{h0} -> {w}x{h}: mean.y {}", mean.y);
                assert!((mean.z - 0.25 * w0 as f32 * h0 as f32).abs() < 0.05, "{w0}x{h0} -> {w}x{h}: mean.z {}", mean.z);
                for y in 0..h {
                    let ey = (y as f32 + 0.5) * h0 as f32 / h as f32;
                    for x in 0..w {
                        let ex = (x as f32 + 0.5) * w0 as f32 / w as f32;
                        let px = img[(y * w + x) as usize];
                        assert!((px.x - ex).abs() < 0.25, "{w0}x{h0} -> {w}x{h} ({x},{y}): {} vs {ex}", px.x);
                        assert!((px.y - ey).abs() < 0.25, "{w0}x{h0} -> {w}x{h} ({x},{y}): {} vs {ey}", px.y);
                    }
                }
            }
            assert_eq!((w, h), (1, 1));
        }
        let downsample = include_str!("../surface_reflections_downsample.wesl");
        assert!(downsample.contains("fn axis_weights(src: u32, i: u32) -> vec3<f32>"));
        assert!(downsample.contains("if (src.x & 1u) == 0u && (src.y & 1u) == 0u {"));
        assert!(downsample.contains("return vec3(f32(n - i), f32(n), f32(i + 1u)) / denom;"));
    }

    /// `temporal_of` returns true only for TAA or an active temporal upscaler (FSR, DLSS, SGSR 2);
    /// false when `PreparedUpscale` is absent (including native fallback) or for non-temporal
    /// Bilinear / plain render scale.
    #[test]
    fn temporal_tracks_taa_and_active_temporal_upscalers_only() {
        use crate::upscaler::prep::UpscaleSettings;
        use crate::upscaler::UpscaleQuality;

        assert!(!temporal_of(false, None), "no TAA and no PreparedUpscale (native fallback)");
        assert!(temporal_of(true, None), "TAA alone");
        assert!(temporal_of(false, Some(UpscaleSettings::Fsr(crate::fsr::FsrUpscaling::default()))));
        assert!(temporal_of(false, Some(UpscaleSettings::Dlss(UpscaleQuality::Quality))));
        assert!(temporal_of(false, Some(UpscaleSettings::Sgsr2(UpscaleQuality::Quality))));
        assert!(!temporal_of(false, Some(UpscaleSettings::Bilinear(UpscaleQuality::Quality))), "Bilinear has no temporal filter");
        assert!(!temporal_of(false, Some(UpscaleSettings::Scale(UVec2::new(1280, 720)))), "plain render scale has no temporal filter");
        assert!(temporal_of(true, Some(UpscaleSettings::Bilinear(UpscaleQuality::Quality))), "TAA + Bilinear");
        assert!(temporal_of(true, Some(UpscaleSettings::Scale(UVec2::new(1280, 720)))), "TAA + plain render scale");
    }
}
