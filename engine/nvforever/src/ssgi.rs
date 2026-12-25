//! 1-bounce linear HDR Screen-Space Global Illumination (the `ssgi` row, docs/design/graphics-enhanced.md §3.27; #3827).
//!
//! Runs on the main [`FlyCam`] view in [`Core3dSystems::EarlyPostProcess`] after any
//! temporal upscaler (`dlss_pass`, `fsr_pass`) and before `bloom`, `bright_pass_hdr`, and
//! tonemapping:
//! 1. If the prepass depth is multisampled, resolves sample 0 once to a single-sampled
//!    depth target.
//! 2. `prefilter` (#5222): per half-resolution texel, the emitter light of its drawn texels
//!    (skipping sky, `FIRST_PERSON_DEPTH`, and `SCREEN_MARK`) and an emitter normal; then
//!    `downsample` makes the light's levels ([`LIGHT_MIPS`]).
//! 3. `trace`: half-resolution horizon-based diffuse indirect radiance march over nearby lit
//!    surfaces (`SSGI_RADIUS`), reading the prefilter's light and normals at each step.
//! 4. `denoise`: half-resolution 4×4 reverse-Z plane-aware bilateral filter matching `ssao.wesl`.
//! 5. `composite`: full-resolution depth-aware 2×2 upsample modulated by estimated surface
//!    diffuse reflectance and added to the linear HDR picture.
//!
//! Controlled by the `ssgi` graphics setting (off in both presets; live-toggled via
//! `Graphics::ssgi` / `graphics::apply`) and can be overridden per run, in a build with the developer aids (dev_aids.rs), via `NVF_SSGI=1`
//! / `0` / `debug`.

use crate::fly::FlyCam;
use bevy::core_pipeline::core_3d::{prepare_prepass_textures, NvfSurfaceBuffer};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferId,
    CachedPipelineState, CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction,
    DepthStencilState, Extent3d, FilterMode, FragmentState, PipelineCache,
    RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewId, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::CachedTexture;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderCacheError;

const SSGI_RADIUS: f32 = 900.0;
const SSGI_MAX_SCREEN_RADIUS: f32 = 260.0;
const SSGI_FADE_START: f32 = 3500.0;
const SSGI_FADE_END: f32 = 6500.0;
const SSGI_STRENGTH_OUTDOORS: f32 = 2.40;
const SSGI_STRENGTH_INDOORS: f32 = 0.75;
/// Physical lighting outdoor/indoor gains: calibrated to preserve deep AO crevices and
/// contact shadows alongside physical sky/ground IBL [design, #6077; owner decision
/// 2026-12-06, #6129]. Display values keep the strengths above (2.40 outdoors decided on #4264).
const SSGI_PHYSICAL_OUTDOORS: f32 = 0.90;
const SSGI_PHYSICAL_INDOORS: f32 = 0.60;
/// When an RTGI probe volume is active, narrow SSGI into close-range contact bounce so the
/// two indirect bounces complement each other instead of double-lighting rooms.
/// RTGI has no settings row yet (only the developer aid `NVF_PLAY_DEBUG_RTGI_MADE`), so this
/// scaling acts only in developer runs; no player's game reaches it (graphics-enhanced.md §3.27).
const SSGI_RTGI_RADIUS_SCALE: f32 = 0.30;
const SSGI_RTGI_STRENGTH_SCALE: f32 = 0.55;
const SSGI_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const RESOLVED_DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;
/// The prefilter's light levels at most (#5222): the trace's widest emitter footprint, 16 picture
/// pixels across 1.4 times, is level 3.5 of a native half texel (ssgi.wesl `prefiltered_light`).
const LIGHT_MIPS: u32 = 5;

/// The light levels a half-resolution target of `size` gets: [`LIGHT_MIPS`], fewer when it is
/// too small for them (each level halves it, down to 1 texel).
fn light_mips(size: UVec2) -> u32 {
    (u32::BITS - size.max_element().max(1).leading_zeros()).min(LIGHT_MIPS)
}

/// The half-resolution targets' size: half the drawn texels each way. Under an upscaler the
/// world is drawn at its render size and the depth expanded to the picture's, so the trace and
/// denoise stages work on the render size's half (#5222: the picture's half cost 2.25 times the
/// pixels at FSR Quality, 4 times at Performance, for no more drawn detail). `upscaled` is the
/// upscaler's (render, output) size.
fn half_size(picture: UVec2, upscaled: Option<(UVec2, UVec2)>) -> UVec2 {
    let drawn = match upscaled {
        Some((render, output)) if render != output => render,
        _ => picture,
    };
    ((drawn.max(UVec2::ONE) + UVec2::ONE) / 2).max(UVec2::ONE)
}

/// Whether 1-bounce SSGI is active: `NVF_SSGI` env var overrides (`1`/`debug` on,
/// `0`/`off` off), otherwise follows the `ssgi` graphics setting (off by default).
pub(crate) fn effective_enabled(setting_on: bool) -> bool {
    effective_enabled_with_env(setting_on, crate::dev_aids::var("NVF_SSGI").as_deref())
}

fn effective_enabled_with_env(setting_on: bool, env_val: Option<&str>) -> bool {
    match env_val.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "0" | "off" | "false" | "no") => false,
        Some(v) if matches!(v.as_str(), "1" | "on" | "true" | "yes" | "debug") => true,
        _ => setting_on,
    }
}

/// Optional `NVF_SSGI=debug`: visualizes the denoised bounce irradiance directly.
fn debug_mode() -> bool {
    crate::dev_aids::var("NVF_SSGI").is_some_and(|v| v.trim().eq_ignore_ascii_case("debug"))
}

fn strength_for_interior(interior: bool) -> f32 {
    if interior {
        SSGI_STRENGTH_INDOORS
    } else {
        SSGI_STRENGTH_OUTDOORS
    }
}

/// Effective SSGI `(strength, radius)` accounting for Physical lighting shadow-preservation
/// calibration and automatic close-range scaling when an RTGI probe volume is active.
fn effective_params(interior: bool, physical: bool, rtgi_active: bool) -> (f32, f32) {
    let base_strength = match (physical, interior) {
        (true, true) => SSGI_PHYSICAL_INDOORS,
        (true, false) => SSGI_PHYSICAL_OUTDOORS,
        (false, _) => strength_for_interior(interior),
    };
    if rtgi_active {
        (base_strength * SSGI_RTGI_STRENGTH_SCALE, SSGI_RADIUS * SSGI_RTGI_RADIUS_SCALE)
    } else {
        (base_strength, SSGI_RADIUS)
    }
}

/// Camera component enabling 1-bounce HDR Screen-Space Global Illumination.
#[derive(Component, ExtractComponent, Clone, Copy, Debug)]
#[extract_app(bevy::render::RenderApp)]
pub struct ScreenSpaceGi {
    pub strength: f32,
    pub radius: f32,
}

impl Default for ScreenSpaceGi {
    fn default() -> Self {
        Self { strength: SSGI_STRENGTH_OUTDOORS, radius: SSGI_RADIUS }
    }
}

/// Live overlay tuning multipliers and debug toggle for SSGI.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct SsgiTuning {
    pub strength_scale: f32,
    pub radius_scale: f32,
    pub debug_view: bool,
}

impl Default for SsgiTuning {
    fn default() -> Self {
        Self {
            strength_scale: 1.0,
            radius_scale: 1.0,
            debug_view: false,
        }
    }
}

pub struct SsgiPlugin;

impl Plugin for SsgiPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "ssgi.wesl");
        app.init_resource::<SsgiTuning>()
            .add_plugins((
                ExtractComponentPlugin::<ScreenSpaceGi>::default(),
                ExtractResourcePlugin::<SsgiTuning>::default(),
            ))
            .add_systems(PostUpdate, follow_ssgi);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<SsgiUniformBuffers>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(
                Render,
                prepare
                    .in_set(RenderSystems::PrepareResources)
                    .after(prepare_prepass_textures)
                    .after(crate::surface_buffer::prepare),
            )
            .add_systems(
                Core3d,
                ssgi_pass
                    .in_set(SsgiPassSet)
                    .in_set(Core3dSystems::EarlyPostProcess)
                    .after(crate::dlss::dlss_pass)
                    .after(crate::fsr::fsr_pass)
                    .before(bevy::post_process::bloom::bloom)
                    .before(crate::post::bright_pass_hdr),
            );
    }
}

fn follow_ssgi(
    sky: Option<Res<crate::sky::SkyState>>,
    rtgi: Option<Res<crate::rtgi_volume::RtgiRequest>>,
    tuning: Option<Res<SsgiTuning>>,
    mut surface_live: Option<ResMut<crate::surface_buffer::SurfaceBufferLiveConsumers>>,
    mut cams: Query<&mut ScreenSpaceGi, With<FlyCam>>,
) {
    let any_active = !cams.is_empty();
    if let Some(live) = surface_live.as_mut() {
        if live.ssgi != any_active {
            live.ssgi = any_active;
        }
    }
    let interior = sky.as_ref().is_some_and(|s| s.interior.is_some());
    let physical = nvf_assets::authored::physical_pbr();
    let rtgi_active = crate::rtgi_volume::is_active(rtgi.as_deref());
    let (base_strength, base_radius) = effective_params(interior, physical, rtgi_active);
    let (s_mult, r_mult) = tuning.as_deref().map_or((1.0, 1.0), |t| (t.strength_scale, t.radius_scale));
    let want_strength = (base_strength * s_mult).clamp(0.0, 6.0);
    let want_radius = (base_radius * r_mult).clamp(100.0, 2400.0);
    for mut gi in &mut cams {
        if gi.strength != want_strength || gi.radius != want_radius {
            gi.strength = want_strength;
            gi.radius = want_radius;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct SsgiUniform {
    params: Vec4,
    proj: Vec4,
    render_scale: Vec4,
    flags: Vec4,
    view_rot_x: Vec4,
    view_rot_y: Vec4,
    view_rot_z: Vec4,
}

#[derive(Resource, Default)]
struct SsgiUniformBuffers(HashMap<Entity, (UniformBuffer<SsgiUniform>, SsgiUniform)>);

#[derive(Resource)]
struct SsgiPipelines {
    resolve_layout: BindGroupLayoutDescriptor,
    prefilter_layout: BindGroupLayoutDescriptor,
    downsample_layout: BindGroupLayoutDescriptor,
    trace_layout: BindGroupLayoutDescriptor,
    denoise_layout: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    /// 1x1 zero fallback bound at `@binding(8..=10)` when a view has no `NvfSurfaceBuffer`.
    dummy_surface: TextureView,
    /// The resolve, prefilter, downsample, trace, denoise, and separable wide-denoise pipelines,
    /// queued by [`prepare`] the first time a view carries [`ScreenSpaceGi`]: with the row off
    /// (every preset) none is compiled.
    queued: Option<SsgiPipelineIds>,
    /// Their descriptors until then, in that order.
    pending: [RenderPipelineDescriptor; 7],
    composite_base: RenderPipelineDescriptor,
    composite: HashMap<TextureFormat, CachedRenderPipelineId>,
}

#[derive(Clone, Copy)]
struct SsgiPipelineIds {
    resolve: CachedRenderPipelineId,
    prefilter: CachedRenderPipelineId,
    downsample: CachedRenderPipelineId,
    trace: CachedRenderPipelineId,
    denoise: CachedRenderPipelineId,
    denoise_wide_h: CachedRenderPipelineId,
    denoise_wide_v: CachedRenderPipelineId,
}

impl SsgiPipelines {
    /// The pipeline ids, queueing the pipelines on the first call.
    fn ids(&mut self, cache: &PipelineCache) -> SsgiPipelineIds {
        *self.queued.get_or_insert_with(|| {
            let [resolve, prefilter, downsample, trace, denoise, denoise_wide_h, denoise_wide_v] =
                self.pending.clone().map(|d| cache.queue_render_pipeline(d));
            SsgiPipelineIds {
                resolve,
                prefilter,
                downsample,
                trace,
                denoise,
                denoise_wide_h,
                denoise_wide_v,
            }
        })
    }
}

#[derive(Component)]
struct SsgiView {
    format: TextureFormat,
    multi: bool,
    resolve: Option<CachedTexture>,
    /// The prefilter's light (with [`light_mips`] levels, `light_levels` one view each) and
    /// emitter normals.
    light: CachedTexture,
    light_levels: Vec<TextureView>,
    normals: CachedTexture,
    // Trace and wide denoise both write to raw.
    raw: CachedTexture,
    denoised: CachedTexture,
    composite: CachedRenderPipelineId,
    uniform: Buffer,
    resources: SsgiViewResources,
    bind_groups: SsgiBindGroupCache,
}

#[derive(PartialEq, Eq)]
struct SsgiViewResources {
    picture: UVec2,
    multi: bool,
    colors: [TextureViewId; 2],
    depths: [Option<TextureViewId>; 2],
    light: TextureViewId,
    normals: TextureViewId,
    raw: TextureViewId,
    denoised: TextureViewId,
    resolved_depth: Option<TextureViewId>,
    surface_views: [TextureViewId; 3],
    uniform: BufferId,
}

// The layouts and sampler are fixed by init_pipelines. The keys track all
// per-view bindings, including the buffer identity rather than its contents.
type DepthUniformKey = (TextureViewId, BufferId);

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SsgiPassSet;

#[derive(Default)]
struct SsgiBindGroupCache {
    resolve: BindGroupCache<TextureViewId, 2>,
    // A double-buffered prepass can alternate depth independently of the
    // two ViewTarget color sources.
    prefilter: BindGroupCache<(DepthUniformKey, TextureViewId), 4>,
    // One per light level below the first, reading the level above; they bind only the view's
    // own light texture, so they live as long as the cache.
    downsample: Vec<BindGroup>,
    // The trace reads the prefilter's targets, not the picture.
    trace: BindGroupCache<DepthUniformKey, 2>,
    denoise: BindGroupCache<(DepthUniformKey, TextureViewId), 2>,
    denoise_wide: BindGroupCache<(DepthUniformKey, TextureViewId), 2>,
    composite: BindGroupCache<(DepthUniformKey, TextureViewId, TextureViewId), 4>,
}

struct BindGroupCache<K, const N: usize>([Option<(K, BindGroup)>; N]);

impl<K, const N: usize> Default for BindGroupCache<K, N> {
    fn default() -> Self {
        Self([const { None }; N])
    }
}

impl<K: Eq, const N: usize> BindGroupCache<K, N> {
    fn get_or_create(&mut self, key: K, create: impl FnOnce() -> BindGroup) -> &BindGroup {
        // Keep the most recently used entry at the front.
        if let Some(index) = self.0.iter().position(|entry| {
            entry.as_ref().is_some_and(|(cached, _)| *cached == key)
        }) {
            self.0[..=index].rotate_right(1);
        } else {
            self.0.rotate_right(1);
            self.0[0] = Some((key, create()));
        }
        &self.0[0].as_ref().unwrap().1
    }
}

fn init_pipelines(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
) {
    let resolve_layout = BindGroupLayoutDescriptor::new(
        "ssgi_resolve_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_depth_2d_multisampled(),)),
    );
    let prefilter_layout = BindGroupLayoutDescriptor::new(
        "ssgi_prefilter_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<SsgiUniform>(false)),
                (2, texture_2d(TextureSampleType::Float { filterable: true })),
                (8, texture_2d(TextureSampleType::Float { filterable: false })),
                (9, texture_2d(TextureSampleType::Float { filterable: false })),
            ),
        ),
    );
    let downsample_layout = BindGroupLayoutDescriptor::new(
        "ssgi_downsample_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (3, sampler(SamplerBindingType::Filtering)),
                (7, texture_2d(TextureSampleType::Float { filterable: true })),
            ),
        ),
    );
    let trace_layout = BindGroupLayoutDescriptor::new(
        "ssgi_trace_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<SsgiUniform>(false)),
                (3, sampler(SamplerBindingType::Filtering)),
                (5, texture_2d(TextureSampleType::Float { filterable: true })),
                (6, texture_2d(TextureSampleType::Float { filterable: false })),
                (8, texture_2d(TextureSampleType::Float { filterable: false })),
                (9, texture_2d(TextureSampleType::Float { filterable: false })),
            ),
        ),
    );
    let denoise_layout = BindGroupLayoutDescriptor::new(
        "ssgi_denoise_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<SsgiUniform>(false)),
                (4, texture_2d(TextureSampleType::Float { filterable: false })),
            ),
        ),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "ssgi_composite_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<SsgiUniform>(false)),
                (2, texture_2d(TextureSampleType::Float { filterable: true })),
                (4, texture_2d(TextureSampleType::Float { filterable: false })),
                (8, texture_2d(TextureSampleType::Float { filterable: false })),
                (9, texture_2d(TextureSampleType::Float { filterable: false })),
                (10, texture_2d(TextureSampleType::Float { filterable: false })),
            ),
        ),
    );

    let shader = assets.load("embedded://nvforever/ssgi.wesl");
    let base = |label: &'static str, entry: &'static str| RenderPipelineDescriptor {
        label: Some(label.into()),
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: shader.clone(),
            entry_point: Some(entry.into()),
            ..default()
        }),
        ..default()
    };

    let mut resolve_desc = base("ssgi_resolve_depth_pipeline", "resolve_depth");
    resolve_desc.layout = vec![resolve_layout.clone()];
    resolve_desc.depth_stencil = Some(DepthStencilState {
        format: RESOLVED_DEPTH_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(CompareFunction::Always),
        stencil: default(),
        bias: default(),
    });
    if let Some(f) = resolve_desc.fragment.as_mut() {
        f.shader_defs.push("MULTISAMPLED".into());
    }

    let half_target = || vec![Some(ColorTargetState { format: SSGI_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
    let mut prefilter_desc = base("ssgi_prefilter_pipeline", "prefilter");
    prefilter_desc.layout = vec![prefilter_layout.clone()];
    if let Some(f) = prefilter_desc.fragment.as_mut() {
        f.targets = [half_target(), half_target()].concat();
    }
    let mut downsample_desc = base("ssgi_downsample_pipeline", "downsample");
    downsample_desc.layout = vec![downsample_layout.clone()];
    if let Some(f) = downsample_desc.fragment.as_mut() {
        f.targets = half_target();
    }
    let mut trace_desc = base("ssgi_trace_pipeline", "trace");
    trace_desc.layout = vec![trace_layout.clone()];
    if let Some(f) = trace_desc.fragment.as_mut() {
        f.targets = half_target();
    }

    let mut denoise_desc = base("ssgi_denoise_pipeline", "denoise");
    denoise_desc.layout = vec![denoise_layout.clone()];
    if let Some(f) = denoise_desc.fragment.as_mut() {
        f.targets = half_target();
    }

    let mut denoise_wide_h_desc = base("ssgi_denoise_wide_h_pipeline", "denoise_wide_h");
    denoise_wide_h_desc.layout = vec![denoise_layout.clone()];
    if let Some(f) = denoise_wide_h_desc.fragment.as_mut() {
        f.targets = half_target();
    }

    let mut denoise_wide_v_desc = base("ssgi_denoise_wide_v_pipeline", "denoise_wide_v");
    denoise_wide_v_desc.layout = vec![denoise_layout.clone()];
    if let Some(f) = denoise_wide_v_desc.fragment.as_mut() {
        f.targets = half_target();
    }

    let mut composite_base = base("ssgi_composite_pipeline", "composite");
    composite_base.layout = vec![composite_layout.clone()];

    // Linear between the light levels too: the trace reads a fractional level (`prefiltered_light`).
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..default()
    });

    let dummy_tex = device.create_texture(&TextureDescriptor {
        label: Some("ssgi_dummy_surface"),
        size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let dummy_surface = dummy_tex.create_view(&default());

    commands.insert_resource(SsgiPipelines {
        resolve_layout,
        prefilter_layout,
        downsample_layout,
        trace_layout,
        denoise_layout,
        composite_layout,
        sampler,
        dummy_surface,
        queued: None,
        pending: [
            resolve_desc,
            prefilter_desc,
            downsample_desc,
            trace_desc,
            denoise_desc,
            denoise_wide_h_desc,
            denoise_wide_v_desc,
        ],
        composite_base,
        composite: HashMap::default(),
    });
}

// These attachments belong to the view. Frame-local pool allocation would let
// one view take another's textures when a camera becomes inactive.
fn prepare_attachment(
    device: &RenderDevice,
    descriptor: TextureDescriptor<'_>,
    existing: Option<&CachedTexture>,
) -> CachedTexture {
    if let Some(existing) = existing.filter(|existing| existing.texture.size() == descriptor.size) {
        return existing.clone();
    }
    let texture = device.create_texture(&descriptor);
    CachedTexture {
        default_view: texture.create_view(&default()),
        depth_view: None,
        stencil_view: None,
        texture,
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SsgiPipelines>,
    mut uniform_buffers: ResMut<SsgiUniformBuffers>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    tuning: Option<Res<SsgiTuning>>,
    mut views: Query<(
        Entity,
        &ExtractedView,
        &Msaa,
        &ScreenSpaceGi,
        &ViewTarget,
        &ViewPrepassTextures,
        Option<&ExtractedCamera>,
        Option<&crate::upscaler::prep::PreparedUpscale>,
        Option<&NvfSurfaceBuffer>,
        Option<&mut SsgiView>,
    )>,
    prepared_views: Query<Entity, With<SsgiView>>,
) {
    for entity in &prepared_views {
        if !views.contains(entity) {
            commands.entity(entity).remove::<SsgiView>();
        }
    }
    uniform_buffers.0.retain(|e, _| views.contains(*e));
    if !views.is_empty() {
        pipelines.ids(&cache);
    }

    for (entity, view, msaa, gi, target, prepass, camera, upscale, surface_buf, existing) in &mut views {
        let proj_x = view.clip_from_view.x_axis.x;
        let proj_y = view.clip_from_view.y_axis.y;
        let near = view.clip_from_view.w_axis.z;
        let valid_projection = [proj_x, proj_y, near].into_iter().all(f32::is_finite)
            && proj_x.abs() > 1e-4 && proj_y.abs() > 1e-4 && near > 0.0;
        let multi = msaa.samples() > 1;
        let target_size = target.main_texture().size();
        let resolve_size = if multi {
            camera.and_then(|c| c.physical_target_size).map(|size| size.max(UVec2::ONE))
        } else {
            None
        };
        let valid_resolve = !multi || resolve_size == Some(UVec2::new(target_size.width, target_size.height));
        let Some(depth) = prepass.depth.as_ref().filter(|depth| {
            valid_projection && valid_resolve
                && depth.texture.texture.size() == target_size
                && depth.texture.texture.sample_count() == msaa.samples()
        }) else {
            // Losing the required resolve target also drops every group that binds its depth.
            commands.entity(entity).remove::<SsgiView>();
            uniform_buffers.0.remove(&entity);
            continue;
        };
        let resolve = resolve_size.map(|size| {
            prepare_attachment(
                &device,
                TextureDescriptor {
                    label: Some("ssgi_resolved_depth"),
                    size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: RESOLVED_DEPTH_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                existing.as_ref().and_then(|view| view.resolve.as_ref()),
            )
        });

        let format = view.target_format;
        let composite = match pipelines.composite.get(&format) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.composite_base.clone();
                if let Some(f) = d.fragment.as_mut() {
                    f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.composite.insert(format, id);
                id
            }
        };

        let picture = view.viewport.zw().max(UVec2::ONE);
        let upscaled = upscale.map(|u| (u.render_size, u.output_size));
        let half_size = half_size(picture, upscaled);
        let half_desc = |label: &'static str| TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: half_size.x, height: half_size.y, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: SSGI_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let raw = prepare_attachment(&device, half_desc("ssgi_raw"), existing.as_ref().map(|view| &view.raw));
        let denoised = prepare_attachment(
            &device,
            half_desc("ssgi_denoised"),
            existing.as_ref().map(|view| &view.denoised),
        );
        let normals = prepare_attachment(
            &device,
            half_desc("ssgi_emitter_normals"),
            existing.as_ref().map(|view| &view.normals),
        );
        // The light's level count follows its size, so a kept texture keeps its levels too.
        let light = prepare_attachment(
            &device,
            TextureDescriptor { mip_level_count: light_mips(half_size), ..half_desc("ssgi_emitter_light") },
            existing.as_ref().map(|view| &view.light),
        );
        let light_levels = match existing.as_ref().filter(|view| view.light.texture.id() == light.texture.id()) {
            Some(view) => view.light_levels.clone(),
            None => (0..light.texture.mip_level_count())
                .map(|level| {
                    light.texture.create_view(&TextureViewDescriptor {
                        label: Some("ssgi_emitter_light_level"),
                        base_mip_level: level,
                        mip_level_count: Some(1),
                        ..default()
                    })
                })
                .collect(),
        };

        let render_scale = match upscaled {
            Some((render, output)) if render != output => Vec4::new(
                render.x.max(1) as f32,
                render.y.max(1) as f32,
                output.x.max(1) as f32,
                output.y.max(1) as f32,
            ),
            _ => Vec4::ONE,
        };
        let strength = if debug_mode() || tuning.as_ref().is_some_and(|t| t.debug_view) { -4.0 } else { gi.strength };
        let radius = if gi.radius > 0.0 { gi.radius } else { SSGI_RADIUS };
        let phys_flag = if nvf_assets::authored::physical_pbr() { 1.0 } else { 0.0 };
        let gbuffer_views = surface_buf
            .filter(|b| b.attachments(target_size, msaa.samples()).is_ok())
            .and_then(|b| Some([b.reader_view(0)?, b.reader_view(1)?, b.reader_view(2)?]));
        let has_gbuffer = if gbuffer_views.is_some() { 1.0 } else { 0.0 };
        let surface_views = match gbuffer_views {
            Some([v0, v1, v2]) => [v0.id(), v1.id(), v2.id()],
            None => [pipelines.dummy_surface.id(); 3],
        };
        let right = view.world_from_view.right().as_vec3();
        let up = view.world_from_view.up().as_vec3();
        let back = view.world_from_view.back().as_vec3();
        let uniform_val = SsgiUniform {
            params: Vec4::new(radius, strength, near, SSGI_FADE_END),
            proj: Vec4::new(proj_x, proj_y, SSGI_MAX_SCREEN_RADIUS, SSGI_FADE_START),
            render_scale,
            flags: Vec4::new(phys_flag, has_gbuffer, 1.65, 1.0),
            view_rot_x: right.extend(0.0),
            view_rot_y: up.extend(0.0),
            view_rot_z: back.extend(0.0),
        };
        let entry = uniform_buffers.0.entry(entity).or_insert_with(|| {
            let mut buf = UniformBuffer::from(uniform_val);
            buf.set_label(Some("ssgi_uniform"));
            buf.write_buffer(&device, &queue);
            (buf, uniform_val)
        });
        if entry.1 != uniform_val {
            entry.0.set(uniform_val);
            entry.0.write_buffer(&device, &queue);
            entry.1 = uniform_val;
        }
        let Some(buffer) = entry.0.buffer() else {
            commands.entity(entity).remove::<SsgiView>();
            uniform_buffers.0.remove(&entity);
            continue;
        };

        // Both pairs can swap active views without changing their allocations.
        let mut colors = [target.main_texture_view().id(), target.main_texture_other_view().id()];
        colors.sort_unstable();
        let mut depths = [
            Some(depth.texture.default_view.id()),
            depth.previous_frame_texture.as_ref().map(|texture| texture.default_view.id()),
        ];
        depths.sort_unstable();
        let resources = SsgiViewResources {
            picture,
            multi,
            colors,
            depths,
            light: light.default_view.id(),
            normals: normals.default_view.id(),
            raw: raw.default_view.id(),
            denoised: denoised.default_view.id(),
            resolved_depth: resolve.as_ref().map(|texture| texture.default_view.id()),
            surface_views,
            uniform: buffer.id(),
        };
        let mut prepared = SsgiView {
            format,
            multi,
            resolve,
            light,
            light_levels,
            normals,
            raw,
            denoised,
            composite,
            uniform: buffer.clone(),
            resources,
            bind_groups: default(),
        };
        if let Some(mut existing) = existing {
            if existing.resources == prepared.resources {
                prepared.bind_groups = std::mem::take(&mut existing.bind_groups);
            }
            *existing = prepared;
        } else {
            commands.entity(entity).insert(prepared);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn ssgi_pass(
    view: ViewQuery<(&ViewTarget, &ViewPrepassTextures, Option<&NvfSurfaceBuffer>, &mut SsgiView)>,
    pipelines: Res<SsgiPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
    mut active_logged: Local<bool>,
    mut error_logged: Local<bool>,
) {
    let (target, prepass, surface_buf, mut ssgi) = view.into_inner();
    let ssgi = &mut *ssgi;
    let Some(ids) = pipelines.queued else { return };
    if !crate::ssao::format_matches(target, ssgi.format)
        || crate::ssao::depth_multisampled(prepass) != Some(ssgi.multi)
    {
        return;
    }
    let Some(depth_tex) = prepass.depth.as_ref() else { return };
    if depth_tex.texture.texture.size() != target.main_texture().size() {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    let (s0_view, s1_view, s2_view, gbuffer_active) = match surface_buf
        .filter(|b| b.attachments(target.main_texture().size(), samples).is_ok())
        .and_then(|b| Some((b.reader_view(0)?, b.reader_view(1)?, b.reader_view(2)?)))
    {
        Some((v0, v1, v2)) => (v0, v1, v2, true),
        None => (&pipelines.dummy_surface, &pipelines.dummy_surface, &pipelines.dummy_surface, false),
    };
    let (
        Some(prefilter_pipe),
        Some(downsample_pipe),
        Some(trace_pipe),
        Some(denoise_pipe),
        Some(denoise_wide_h_pipe),
        Some(denoise_wide_v_pipe),
        Some(composite_pipe),
    ) = (
        cache.get_render_pipeline(ids.prefilter),
        cache.get_render_pipeline(ids.downsample),
        cache.get_render_pipeline(ids.trace),
        cache.get_render_pipeline(ids.denoise),
        cache.get_render_pipeline(ids.denoise_wide_h),
        cache.get_render_pipeline(ids.denoise_wide_v),
        cache.get_render_pipeline(ssgi.composite),
    ) else {
        if !*error_logged {
            for (name, id) in [
                ("prefilter", ids.prefilter),
                ("downsample", ids.downsample),
                ("trace", ids.trace),
                ("denoise", ids.denoise),
                ("denoise_wide_h", ids.denoise_wide_h),
                ("denoise_wide_v", ids.denoise_wide_v),
                ("composite", ssgi.composite),
            ] {
                if let CachedPipelineState::Err(err) = cache.get_render_pipeline_state(id) {
                    if !matches!(
                        err,
                        ShaderCacheError::ShaderImportNotYetAvailable | ShaderCacheError::ShaderNotLoaded(_)
                    ) {
                        warn!("ssgi: {name} pipeline compilation failed: {err:?}");
                        *error_logged = true;
                    }
                }
            }
        }
        return;
    };
    let resolve_pipe = if ssgi.multi {
        let Some(resolve) = ssgi.resolve.as_ref() else { return };
        if resolve.texture.size() != depth_tex.texture.texture.size() {
            return;
        }
        let Some(pipe) = cache.get_render_pipeline(ids.resolve) else {
            if !*error_logged {
                if let CachedPipelineState::Err(err) = cache.get_render_pipeline_state(ids.resolve) {
                    if !matches!(
                        err,
                        ShaderCacheError::ShaderImportNotYetAvailable | ShaderCacheError::ShaderNotLoaded(_)
                    ) {
                        warn!("ssgi: resolve pipeline compilation failed: {err:?}");
                        *error_logged = true;
                    }
                }
            }
            return;
        };
        Some((resolve, pipe))
    } else {
        None
    };

    // Core3d's Depth32Float prepass texture has only a depth aspect.
    // Its cached default view is stable, while DepthStencilAttachment
    // creates an equivalent depth-only view each frame.
    let prepass_depth_view = &depth_tex.texture.default_view;
    if !*active_logged {
        info!(
            "ssgi: active (1-bounce HDR visibility-bitmask half-res trace + plane-aware denoise, {}, {})",
            if ssgi.multi { "MSAA resolved depth" } else { "single-sampled depth" },
            if gbuffer_active { "3-target G-buffer" } else { "depth-fallback normals" }
        );
        *active_logged = true;
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_ssgi");

    let depth_view = if let Some((resolved, resolve_pipeline)) = resolve_pipe {
        let group = ssgi.bind_groups.resolve.get_or_create(prepass_depth_view.id(), || {
            let layout = cache.get_bind_group_layout(&pipelines.resolve_layout);
            device.create_bind_group(
                "ssgi_resolve_depth_group",
                &layout,
                &BindGroupEntries::sequential((prepass_depth_view,)),
            )
        });
        // Every pass here draws a fullscreen triangle with no blend or discard, so it writes
        // its whole target (the resolve writes every depth texel): nothing to load or clear
        // (#5222, as ssao.rs).
        let ops = crate::ssao::overwrite_ops();
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssgi_resolve_depth_pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &resolved.default_view,
                depth_ops: Some(ops),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(resolve_pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        &resolved.default_view
    } else {
        prepass_depth_view
    };

    let post = target.post_process_write();
    let depth_uniform = (depth_view.id(), ssgi.uniform.id());

    // Sub-spans (`nvf_ssgi/trace` and so on, logged with `--log-frame-times`): each stage's cost.
    // The prefilter: the emitter light and normals once per half texel, then the light's levels.
    let stage = diagnostics.time_span(ctx.command_encoder(), "prefilter");
    let prefilter_group = ssgi.bind_groups.prefilter.get_or_create((depth_uniform, post.source.id()), || {
        let layout = cache.get_bind_group_layout(&pipelines.prefilter_layout);
        device.create_bind_group(
            "ssgi_prefilter_group",
            &layout,
            &BindGroupEntries::with_indices((
                (0, depth_view),
                (1, ssgi.uniform.as_entire_binding()),
                (2, post.source),
                (8, s0_view),
                (9, s1_view),
            )),
        )
    });
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_prefilter_pass"),
        color_attachments: &[
            Some(RenderPassColorAttachment {
                view: &ssgi.light_levels[0],
                depth_slice: None,
                resolve_target: None,
                ops: crate::ssao::overwrite_ops(),
            }),
            Some(RenderPassColorAttachment {
                view: &ssgi.normals.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: crate::ssao::overwrite_ops(),
            }),
        ],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(prefilter_pipe);
    pass.set_bind_group(0, prefilter_group, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    if ssgi.bind_groups.downsample.is_empty() {
        let layout = cache.get_bind_group_layout(&pipelines.downsample_layout);
        ssgi.bind_groups.downsample = ssgi.light_levels.windows(2)
            .map(|pair| {
                device.create_bind_group(
                    "ssgi_downsample_group",
                    &layout,
                    &BindGroupEntries::with_indices(((3, &pipelines.sampler), (7, &pair[0]))),
                )
            })
            .collect();
    }
    for (below, group) in ssgi.light_levels[1..].iter().zip(&ssgi.bind_groups.downsample) {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("ssgi_downsample_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: below,
                depth_slice: None,
                resolve_target: None,
                ops: crate::ssao::overwrite_ops(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(downsample_pipe);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
    }
    stage.end(ctx.command_encoder());

    let trace_group = ssgi.bind_groups.trace.get_or_create(depth_uniform, || {
        let layout = cache.get_bind_group_layout(&pipelines.trace_layout);
        device.create_bind_group(
            "ssgi_trace_group",
            &layout,
            &BindGroupEntries::with_indices((
                (0, depth_view),
                (1, ssgi.uniform.as_entire_binding()),
                (3, &pipelines.sampler),
                (5, &ssgi.light.default_view),
                (6, &ssgi.normals.default_view),
                (8, s0_view),
                (9, s1_view),
            )),
        )
    });
    let stage = diagnostics.time_span(ctx.command_encoder(), "trace");
    let mut trace_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_trace_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssgi.raw.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: crate::ssao::overwrite_ops(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    trace_pass.set_pipeline(trace_pipe);
    trace_pass.set_bind_group(0, trace_group, &[]);
    trace_pass.draw(0..3, 0..1);
    drop(trace_pass);
    stage.end(ctx.command_encoder());

    let denoise_group = ssgi.bind_groups.denoise.get_or_create(
        (depth_uniform, ssgi.raw.default_view.id()),
        || {
            let layout = cache.get_bind_group_layout(&pipelines.denoise_layout);
            device.create_bind_group(
                "ssgi_denoise_group",
                &layout,
                &BindGroupEntries::with_indices((
                    (0, depth_view),
                    (1, ssgi.uniform.as_entire_binding()),
                    (4, &ssgi.raw.default_view),
                )),
            )
        },
    );
    let stage = diagnostics.time_span(ctx.command_encoder(), "denoise");
    let mut denoise_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_denoise_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssgi.denoised.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: crate::ssao::overwrite_ops(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    denoise_pass.set_pipeline(denoise_pipe);
    denoise_pass.set_bind_group(0, denoise_group, &[]);
    denoise_pass.draw(0..3, 0..1);
    drop(denoise_pass);
    stage.end(ctx.command_encoder());

    let denoise_wide_h_group = ssgi.bind_groups.denoise_wide.get_or_create(
        (depth_uniform, ssgi.denoised.default_view.id()),
        || {
            let layout = cache.get_bind_group_layout(&pipelines.denoise_layout);
            device.create_bind_group(
                "ssgi_denoise_wide_h_group",
                &layout,
                &BindGroupEntries::with_indices((
                    (0, depth_view),
                    (1, ssgi.uniform.as_entire_binding()),
                    (4, &ssgi.denoised.default_view),
                )),
            )
        },
    );
    let stage = diagnostics.time_span(ctx.command_encoder(), "denoise_wide");
    let mut denoise_wide_h_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_denoise_wide_h_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssgi.raw.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: crate::ssao::overwrite_ops(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    denoise_wide_h_pass.set_pipeline(denoise_wide_h_pipe);
    denoise_wide_h_pass.set_bind_group(0, denoise_wide_h_group, &[]);
    denoise_wide_h_pass.draw(0..3, 0..1);
    drop(denoise_wide_h_pass);

    // Vertical 7-tap pass reuses the `denoise` bind group (which already binds `ssgi.raw`)
    // and writes the final denoised result back into `ssgi.denoised`.
    let denoise_wide_v_group = ssgi.bind_groups.denoise.get_or_create(
        (depth_uniform, ssgi.raw.default_view.id()),
        || {
            let layout = cache.get_bind_group_layout(&pipelines.denoise_layout);
            device.create_bind_group(
                "ssgi_denoise_group",
                &layout,
                &BindGroupEntries::with_indices((
                    (0, depth_view),
                    (1, ssgi.uniform.as_entire_binding()),
                    (4, &ssgi.raw.default_view),
                )),
            )
        },
    );
    let mut denoise_wide_v_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_denoise_wide_v_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssgi.denoised.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: crate::ssao::overwrite_ops(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    denoise_wide_v_pass.set_pipeline(denoise_wide_v_pipe);
    denoise_wide_v_pass.set_bind_group(0, denoise_wide_v_group, &[]);
    denoise_wide_v_pass.draw(0..3, 0..1);
    drop(denoise_wide_v_pass);
    stage.end(ctx.command_encoder());

    let composite_group = ssgi.bind_groups.composite.get_or_create(
        (depth_uniform, post.source.id(), ssgi.denoised.default_view.id()),
        || {
            let layout = cache.get_bind_group_layout(&pipelines.composite_layout);
            device.create_bind_group(
                "ssgi_composite_group",
                &layout,
                &BindGroupEntries::with_indices((
                    (0, depth_view),
                    (1, ssgi.uniform.as_entire_binding()),
                    (2, post.source),
                    (4, &ssgi.denoised.default_view),
                    (8, s0_view),
                    (9, s1_view),
                    (10, s2_view),
                )),
            )
        },
    );
    let stage = diagnostics.time_span(ctx.command_encoder(), "composite");
    let mut composite_pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssgi_composite_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: post.destination,
            depth_slice: None,
            resolve_target: None,
            ops: crate::ssao::overwrite_ops(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    composite_pass.set_pipeline(composite_pipe);
    composite_pass.set_bind_group(0, composite_group, &[]);
    composite_pass.draw(0..3, 0..1);
    drop(composite_pass);
    stage.end(ctx.command_encoder());

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::{CameraMainTextureUsages, ClearColorConfig};
    use bevy::ecs::schedule::ScheduleLabel;
    use bevy::render::render_resource::BindGroupId;
    use bevy::render::texture::{DepthStencilAttachment, TextureCache};
    use bevy::render::view::{RetainedViewEntity, ViewTargetAttachments, prepare_view_targets};

    #[test]
    fn bind_group_cache_hits_and_rebuilds_when_bindings_change() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let layout = device.create_bind_group_layout("ssgi test layout", &[]);
        let mut cache = BindGroupCache::<_, 1>::default();
        let mut builds = 0;
        let mut create = || {
            builds += 1;
            device.create_bind_group("ssgi test group", &layout, &[])
        };
        let depth = TextureViewId::new();
        let raw = TextureViewId::new();
        let uniform = BufferId::new();
        let key = ((depth, uniform), raw);
        let original = cache.get_or_create(key, &mut create).id();
        assert_eq!(cache.get_or_create(key, &mut create).id(), original);

        let resized_depth = TextureViewId::new();
        let resized_raw = TextureViewId::new();
        let resized = ((resized_depth, uniform), resized_raw);
        let after_resize = cache.get_or_create(resized, &mut create).id();
        assert_ne!(after_resize, original);
        let new_uniform = ((resized_depth, BufferId::new()), resized_raw);
        let after_buffer_change = cache.get_or_create(new_uniform, &mut create).id();
        assert_ne!(after_buffer_change, after_resize);
        assert_eq!(cache.get_or_create(new_uniform, &mut create).id(), after_buffer_change);
        assert_eq!(builds, 3);
    }

    #[test]
    fn bind_group_cache_reuses_both_ping_pong_sources() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let layout = device.create_bind_group_layout("ssgi test layout", &[]);
        let mut cache = BindGroupCache::<_, 2>::default();
        let mut builds = 0;
        let mut create = || {
            builds += 1;
            device.create_bind_group("ssgi test group", &layout, &[])
        };
        let depth_uniform = (TextureViewId::new(), BufferId::new());
        let a = (depth_uniform, TextureViewId::new());
        let b = (depth_uniform, TextureViewId::new());
        let a_id = cache.get_or_create(a, &mut create).id();
        let b_id = cache.get_or_create(b, &mut create).id();
        assert_ne!(a_id, b_id);
        for (key, id) in [(a, a_id), (b, b_id)].into_iter().cycle().take(16) {
            assert_eq!(cache.get_or_create(key, &mut create).id(), id);
        }
        assert_eq!(builds, 2);

        let c = (depth_uniform, TextureViewId::new());
        cache.get_or_create(c, || device.create_bind_group("ssgi test group", &layout, &[]));
        assert_eq!(cache.get_or_create(b, || panic!("evicted most recently used source")).id(), b_id);
        assert_ne!(
            cache.get_or_create(a, || device.create_bind_group("ssgi test group", &layout, &[])).id(),
            a_id,
        );
    }

    #[test]
    fn prefilter_cache_covers_independent_depth_and_color_pairs() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let layout = device.create_bind_group_layout("ssgi test layout", &[]);
        let mut cache = SsgiBindGroupCache::default();
        let uniform = BufferId::new();
        let [depth_a, depth_b, color_a, color_b] = [(); 4].map(|()| TextureViewId::new());
        let keys = [
            ((depth_a, uniform), color_a),
            ((depth_b, uniform), color_b),
            ((depth_a, uniform), color_b),
            ((depth_b, uniform), color_a),
        ];
        let ids = keys.map(|key| {
            cache.prefilter.get_or_create(key, || device.create_bind_group("ssgi test group", &layout, &[])).id()
        });
        for (key, id) in keys.into_iter().zip(ids).cycle().take(16) {
            assert_eq!(cache.prefilter.get_or_create(key, || panic!("evicted a live depth/color pair")).id(), id);
        }
    }

    fn prepare_test_views() -> (App, [Entity; 2]) {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<bevy::shader::Shader>()
            .init_resource::<FullscreenShader>()
            .init_resource::<ClearColor>()
            .init_resource::<ViewTargetAttachments>()
            .insert_resource(device.clone())
            .insert_resource(RenderQueue::new(queue))
            .insert_resource(PipelineCache::new(device, true))
            .init_resource::<TextureCache>()
            .init_resource::<SsgiUniformBuffers>()
            .add_systems(Startup, init_pipelines)
            .add_systems(Update, prepare);
        let views = [(); 2].map(|()| {
            app.world_mut().spawn((
                ExtractedView {
                    retained_view_entity: RetainedViewEntity::new(Entity::PLACEHOLDER.into(), None, 0),
                    clip_from_view: bevy::camera::CameraProjection::get_clip_from_view(&PerspectiveProjection::default()),
                    world_from_view: default(),
                    clip_from_world: None,
                    target_format: SSGI_FORMAT,
                    viewport: UVec4::new(0, 0, 32, 32),
                    color_grading: default(),
                    invert_culling: false,
                },
                ExtractedCamera {
                    target: None,
                    physical_viewport_size: Some(UVec2::splat(32)),
                    physical_target_size: Some(UVec2::splat(32)),
                    viewport: None,
                    schedule: Core3d.intern(),
                    order: 0,
                    output_mode: default(),
                    msaa_writeback: default(),
                    clear_color: ClearColorConfig::None,
                    sorted_camera_index_for_target: 0,
                    exposure: 1.0,
                    hdr: true,
                },
                CameraMainTextureUsages::default(),
                Msaa::Sample4,
                ScreenSpaceGi::default(),
            )).id()
        });
        for entity in views {
            set_test_prepass(app.world_mut(), entity, Msaa::Sample4, 32);
        }
        app.world_mut().run_system_cached(prepare_view_targets).unwrap();
        app.update();
        (app, views)
    }

    fn set_test_prepass(world: &mut World, entity: Entity, msaa: Msaa, width: u32) {
        let size = Extent3d { width, height: width, depth_or_array_layers: 1 };
        let device = world.resource::<RenderDevice>().clone();
        let [current, previous] = ["test prepass current", "test prepass previous"].map(|label| {
            prepare_attachment(&device, TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: msaa.samples(),
                dimension: TextureDimension::D2,
                format: RESOLVED_DEPTH_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }, None)
        });
        world.entity_mut(entity).insert(ViewPrepassTextures {
            depth: Some(DepthStencilAttachment::new(current, Some(previous), Some(0.0), None)),
            normal: None,
            motion_vectors: None,
            deferred: None,
            deferred_lighting_pass_id: None,
            size,
        });
    }

    fn cached_groups(
        world: &mut World,
        entity: Entity,
        mut create: impl FnMut() -> BindGroup,
    ) -> Vec<BindGroupId> {
        let target = world.get::<ViewTarget>(entity).unwrap();
        let mut colors = [target.main_texture_view().id(), target.main_texture_other_view().id()];
        colors.sort_unstable();
        let prepass = world.get::<ViewPrepassTextures>(entity).unwrap().depth.as_ref().unwrap();
        let mut depths = [
            prepass.texture.default_view.id(),
            prepass.previous_frame_texture.as_ref().unwrap().default_view.id(),
        ];
        depths.sort_unstable();

        let mut view = world.get_mut::<SsgiView>(entity).unwrap();
        let raw = view.raw.default_view.id();
        let denoised = view.denoised.default_view.id();
        let uniform = view.uniform.id();
        let resolved = view.resolve.as_ref().map(|texture| texture.default_view.id());
        let cache = &mut view.bind_groups;
        let mut groups = Vec::new();
        for depth in depths {
            if resolved.is_some() {
                groups.push(cache.resolve.get_or_create(depth, &mut create).id());
            }
            let key = (resolved.unwrap_or(depth), uniform);
            groups.push(cache.denoise.get_or_create((key, raw), &mut create).id());
            groups.push(cache.denoise_wide.get_or_create((key, denoised), &mut create).id());
            groups.push(cache.trace.get_or_create(key, &mut create).id());
            for color in colors {
                groups.push(cache.prefilter.get_or_create((key, color), &mut create).id());
                groups.push(cache.composite.get_or_create((key, color, raw), &mut create).id());
            }
        }
        groups
    }

    fn assert_caches_empty(view: &SsgiView) {
        let cache = &view.bind_groups;
        assert!(cache.resolve.0.iter().all(Option::is_none), "old resolve views retained");
        assert!(cache.prefilter.0.iter().all(Option::is_none), "old prefilter views retained");
        assert!(cache.downsample.is_empty(), "old light levels retained");
        assert!(cache.trace.0.iter().all(Option::is_none), "old trace views retained");
        assert!(cache.denoise.0.iter().all(Option::is_none), "old denoise views retained");
        assert!(cache.denoise_wide.0.iter().all(Option::is_none), "old wide denoise views retained");
        assert!(cache.composite.0.iter().all(Option::is_none), "old composite views retained");
    }

    fn test_group_factory(app: &App) -> impl FnMut() -> BindGroup + use<> {
        let device = app.world().resource::<RenderDevice>().clone();
        let layout = device.create_bind_group_layout("ssgi test layout", &[]);
        move || device.create_bind_group("ssgi test group", &layout, &[])
    }

    #[test]
    fn msaa_transition_drops_every_old_bind_group() {
        let (mut app, [entity, _]) = prepare_test_views();
        let mut create = test_group_factory(&app);
        let old = cached_groups(app.world_mut(), entity, &mut create);
        assert!(app.world().get::<SsgiView>(entity).unwrap().resolve.is_some());

        app.world_mut().entity_mut(entity).insert(Msaa::Off);
        set_test_prepass(app.world_mut(), entity, Msaa::Off, 32);
        app.world_mut().run_system_cached(prepare_view_targets).unwrap();
        app.update();

        let view = app.world().get::<SsgiView>(entity).unwrap();
        assert!(view.resolve.is_none());
        assert_caches_empty(view);
        let new = cached_groups(app.world_mut(), entity, &mut create);
        assert!(new.iter().all(|id| !old.contains(id)));
    }

    #[test]
    fn resize_drops_every_old_bind_group() {
        let (mut app, [entity, _]) = prepare_test_views();
        let mut create = test_group_factory(&app);
        let old = cached_groups(app.world_mut(), entity, &mut create);
        let view = app.world().get::<SsgiView>(entity).unwrap();
        let old_attachments = (view.resources.raw, view.resources.denoised, view.resources.resolved_depth, view.resources.light);

        app.world_mut().get_mut::<ExtractedView>(entity).unwrap().viewport = UVec4::new(0, 0, 64, 64);
        app.world_mut().get_mut::<ExtractedCamera>(entity).unwrap().physical_target_size = Some(UVec2::splat(64));
        set_test_prepass(app.world_mut(), entity, Msaa::Sample4, 64);
        app.world_mut().run_system_cached(prepare_view_targets).unwrap();
        app.update();

        let view = app.world().get::<SsgiView>(entity).unwrap();
        assert_eq!(view.resources.picture, UVec2::splat(64));
        assert_ne!(view.resources.raw, old_attachments.0);
        assert_ne!(view.resources.denoised, old_attachments.1);
        assert_ne!(view.resources.resolved_depth, old_attachments.2);
        assert_ne!(view.resources.light, old_attachments.3);
        assert_caches_empty(view);
        let new = cached_groups(app.world_mut(), entity, &mut create);
        assert!(new.iter().all(|id| !old.contains(id)));
    }

    #[test]
    fn unpreparable_view_releases_its_cache_and_uniform() {
        type Invalidate = fn(&mut World, Entity);
        let cases: [(&str, Invalidate); 6] = [
            ("missing view target", |world, entity| {
                world.entity_mut(entity).remove::<ViewTarget>();
            }),
            ("missing prepass", |world, entity| {
                world.entity_mut(entity).remove::<ViewPrepassTextures>();
            }),
            ("missing prepass depth", |world, entity| {
                world.get_mut::<ViewPrepassTextures>(entity).unwrap().depth = None;
            }),
            ("invalid projection", |world, entity| {
                world.get_mut::<ExtractedView>(entity).unwrap().clip_from_view = Mat4::ZERO;
            }),
            ("missing resolve size", |world, entity| {
                world.get_mut::<ExtractedCamera>(entity).unwrap().physical_target_size = None;
            }),
            ("SSGI disabled", |world, entity| {
                world.entity_mut(entity).remove::<ScreenSpaceGi>();
            }),
        ];
        for (case, make_unpreparable) in cases {
            let (mut app, [a, b]) = prepare_test_views();
            let mut create = test_group_factory(&app);
            let ids_a = cached_groups(app.world_mut(), a, &mut create);
            let ids_b = cached_groups(app.world_mut(), b, &mut create);
            assert!(ids_a.iter().all(|id| !ids_b.contains(id)));

            make_unpreparable(app.world_mut(), a);
            app.update();
            assert!(app.world().get::<SsgiView>(a).is_none(), "{case}: SSGI view retained");
            let uniforms = &app.world().resource::<SsgiUniformBuffers>().0;
            assert!(!uniforms.contains_key(&a), "{case}: inactive view's uniform retained");
            assert!(uniforms.contains_key(&b), "{case}: active view's uniform dropped");
            assert_eq!(
                cached_groups(app.world_mut(), b, || panic!("{case}: active view's cache invalidated")),
                ids_b,
            );

            assert!(app.world_mut().despawn(b));
            app.update();
            assert!(app.world().resource::<SsgiUniformBuffers>().0.is_empty());
        }
    }

    #[test]
    fn same_size_depth_or_uniform_replacement_drops_old_groups() {
        let (mut app, [entity, _]) = prepare_test_views();
        let mut create = test_group_factory(&app);
        cached_groups(app.world_mut(), entity, &mut create);
        set_test_prepass(app.world_mut(), entity, Msaa::Sample4, 32);
        app.update();
        assert_caches_empty(app.world().get::<SsgiView>(entity).unwrap());

        cached_groups(app.world_mut(), entity, &mut create);
        app.world_mut().resource_mut::<SsgiUniformBuffers>().0.remove(&entity);
        app.update();
        assert_caches_empty(app.world().get::<SsgiView>(entity).unwrap());
    }

    #[test]
    fn prepared_view_keeps_both_color_and_depth_views_when_they_swap() {
        let (mut app, [entity, _]) = prepare_test_views();
        let mut create = test_group_factory(&app);
        let old = cached_groups(app.world_mut(), entity, &mut create);

        app.world().get::<ViewTarget>(entity).unwrap().post_process_write();
        let mut prepass = app.world_mut().get_mut::<ViewPrepassTextures>(entity).unwrap();
        let depth = prepass.depth.take().unwrap();
        prepass.depth = Some(DepthStencilAttachment::new(
            depth.previous_frame_texture.unwrap(), Some(depth.texture), Some(0.0), None,
        ));

        app.update();
        assert_eq!(
            cached_groups(app.world_mut(), entity, || panic!("swapping live views invalidated this cache")),
            old,
        );
    }

    fn resolved_shader(multisampled: bool) -> String {
        let source = include_str!("ssgi.wesl").replace("\r\n", "\n");
        let mut out = String::from(
            "struct FullscreenVertexOutput { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>, };\n\
             const FIRST_PERSON_DEPTH_SHARE: f32 = 0.015625;\n\
             const FLAG_VALID: u32 = 1u;\n\
             const FLAG_FOLIAGE: u32 = 16u;\n\
             const FLAG_EMISSIVE: u32 = 32u;\n\
             const FLAG_FIRST_PERSON: u32 = 64u;\n\
             fn nvf_surface_decode_normal(e: vec2<f32>) -> vec3<f32> { let f = e * 2.0 - 1.0; return normalize(vec3(f, 1.0 - abs(f.x) - abs(f.y))); }\n\
             fn nvf_surface_decode_flags(t1: vec4<f32>) -> u32 { return u32(round(clamp(t1.a, 0.0, 1.0) * 255.0)); }\n\
             fn nvf_surface_has_data(t0: vec4<f32>, t1: vec4<f32>) -> bool { return (nvf_surface_decode_flags(t1) & FLAG_VALID) != 0u || u32(round(t0.a * 3.0)) != 0u; }\n\
             fn nvf_surface_albedo(t2: vec4<f32>) -> vec3<f32> { return pow(clamp(t2.rgb, vec3(0.0), vec3(1.0)), vec3(2.2)); }\n\
             fn nvf_surface_metallic(t2: vec4<f32>) -> f32 { return clamp(t2.a, 0.0, 1.0); }\n",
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
            assert!(
                line.trim_start().starts_with("//") || !line.contains("@if"),
                "unhandled conditional in ssgi.wesl: {line}"
            );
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
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|e| panic!("multisampled {multisampled}: {}", e.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::default(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("multisampled {multisampled}: {e:?}"));
            let expected: &[&str] = if multisampled {
                &["resolve_depth"]
            } else {
                &["prefilter", "downsample", "trace", "denoise", "denoise_wide_h", "denoise_wide_v", "composite"]
            };
            for entry in expected {
                assert!(module.entry_points.iter().any(|e| e.name == *entry), "missing entry point {entry}");
            }
        }
    }

    #[test]
    fn uniform_matches_shader_layout() {
        let source = include_str!("ssgi.wesl");
        let fields = [
            "params: vec4<f32>,",
            "proj: vec4<f32>,",
            "render_scale: vec4<f32>,",
            "flags: vec4<f32>,",
            "view_rot_x: vec4<f32>,",
            "view_rot_y: vec4<f32>,",
            "view_rot_z: vec4<f32>,",
        ];
        let at: Vec<usize> = fields.iter().map(|f| source.find(f).unwrap_or_else(|| panic!("{f}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "uniform fields in Rust order");
        assert_eq!(<SsgiUniform as ShaderType>::min_size().get(), 7 * 16);
    }

    #[test]
    fn the_half_targets_follow_the_drawn_size() {
        let picture = UVec2::new(3840, 2160);
        assert_eq!(half_size(picture, None), UVec2::new(1920, 1080), "native: the picture's half");
        let quality = Some((UVec2::new(2560, 1440), picture));
        assert_eq!(half_size(picture, quality), UVec2::new(1280, 720), "FSR Quality: the render size's half");
        let performance = Some((UVec2::new(1920, 1080), picture));
        assert_eq!(half_size(picture, performance), UVec2::new(960, 540), "Performance");
        assert_eq!(half_size(picture, Some((picture, picture))), UVec2::new(1920, 1080), "native AA: the picture's half");
        assert_eq!(half_size(UVec2::new(1281, 721), None), UVec2::new(641, 361), "odd sizes round up");
        assert_eq!(half_size(UVec2::ZERO, None), UVec2::ONE, "never empty");
    }

    #[test]
    fn the_light_gets_its_levels_down_to_one_texel() {
        assert_eq!(light_mips(UVec2::new(960, 540)), LIGHT_MIPS);
        assert_eq!(light_mips(UVec2::new(8, 3)), 4, "8, 4, 2, 1");
        assert_eq!(light_mips(UVec2::new(16, 1)), LIGHT_MIPS);
        assert_eq!(light_mips(UVec2::ONE), 1);
        assert_eq!(light_mips(UVec2::ZERO), 1);
    }

    #[test]
    fn the_trace_reads_the_prefilter_not_the_picture() {
        let source = include_str!("ssgi.wesl").replace("\r\n", "\n");
        let march = &source[source.find("fn march_slice_side(").unwrap()..source.find("fn resolve_depth(").unwrap()];
        // #5222: one light read and one normal read a step, from the prefilter's targets.
        assert!(march.contains("prefiltered_light(st, step_px)") && march.contains("emitter_normal(st, q_pos)"), "{march}");
        assert!(!march.contains("textureSample") && !march.contains("emitter_normal_at"), "no picture taps or depth normals in the march");
        assert_eq!(march.matches("raw_depth_at(").count(), 1, "one depth read a step");
        // The levels the trace may read stay within what prepare makes.
        assert!(source.contains("let top = f32(textureNumLevels(light_tex) - 1);"));
    }

    #[test]
    fn the_shader_maps_half_texels_through_the_drawn_size() {
        let source = include_str!("ssgi.wesl").replace("\r\n", "\n");
        // Every stage finds its picture pixel through `half_origin`, and the composite its
        // half texel through `pitch()`: none may assume the targets are the picture's half.
        assert_eq!(source.matches("let px = half_origin(half);").count(), 3, "trace, denoise, denoise_wide");
        assert!(!source.contains("half * 2;"), "no stage takes half * 2 as its picture pixel");
        assert!(!source.contains("q * 2 - px"), "tap offsets go through the drawn size");
        assert!(source.contains("let t = vec2<f32>(px) * 0.5 / pitch();"), "the composite's half texel");
        assert_eq!(source.matches("if z >= fade_end() * BEYOND_FADE {").count(), 2, "both denoise stages skip far pixels");
    }

    #[test]
    fn every_pass_overwrites_its_target_without_a_load() {
        let source = include_str!("ssgi.rs").replace("\r\n", "\n");
        let pass = &source[source.find("fn ssgi_pass(").unwrap()..source.find("#[cfg(test)]").unwrap()];
        // resolve, prefilter (two targets), downsample, trace, denoise, denoise_wide_h, denoise_wide_v, composite.
        assert_eq!(pass.matches("crate::ssao::overwrite_ops()").count(), 9);
        assert!(!pass.contains("Operations::default()") && !pass.contains("LoadOp::Clear"));
    }

    #[test]
    fn strength_adapts_to_interior_and_exterior() {
        assert_eq!(strength_for_interior(false), SSGI_STRENGTH_OUTDOORS);
        assert_eq!(strength_for_interior(true), SSGI_STRENGTH_INDOORS);
        assert!(strength_for_interior(false) > strength_for_interior(true));
        let (phys_out, phys_r) = effective_params(false, true, false);
        let (phys_in, _) = effective_params(true, true, false);
        assert_eq!((phys_out, phys_r), (SSGI_PHYSICAL_OUTDOORS, SSGI_RADIUS));
        assert_eq!(phys_in, SSGI_PHYSICAL_INDOORS);
        let (rtgi_s, rtgi_r) = effective_params(true, true, true);
        assert!(rtgi_s < phys_in && rtgi_r < SSGI_RADIUS);
    }

    #[test]
    fn effective_enabled_defaults_to_setting_and_respects_env_override() {
        assert!(!effective_enabled_with_env(false, None));
        assert!(effective_enabled_with_env(true, None));
        assert!(effective_enabled_with_env(false, Some("1")));
        assert!(effective_enabled_with_env(false, Some("debug")));
        assert!(effective_enabled_with_env(false, Some("true")));
        assert!(!effective_enabled_with_env(true, Some("0")));
        assert!(!effective_enabled_with_env(true, Some("off")));
        assert!(!effective_enabled_with_env(true, Some("false")));
        assert!(effective_enabled_with_env(true, Some("")));
    }

    #[test]
    fn composes_via_bevy_wesl_for_both_depth_modes() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        use bevy::shader::ShaderDefVal;
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/ssgi", include_str!("ssgi.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../nvf-assets/src/first_person_depth.wesl")),
            ("nvf_assets/surface_buffer", include_str!("../../nvf-assets/src/surface_buffer.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        for multi in [false, true] {
            let defs = vec![ShaderDefVal::Bool("MULTISAMPLED".into(), multi)];
            let source = compose(&modules, "embedded://nvforever/ssgi.wesl", &defs);
            assert!(source.contains("trace") && source.contains("composite"), "multi {multi}");
        }
    }

    #[test]
    fn emitter_light_rejects_non_finite_and_out_of_range_radiance() {
        use wgpu::naga;
        let source = include_str!("ssgi.wesl").replace("\r\n", "\n");
        let emitter = &source[source.find("fn emitter_light(").unwrap()..source.find("struct Prefiltered").unwrap()];
        assert!(!emitter.contains("s.rgb == s.rgb"), "NaN-only check lets +Inf divide +Inf/+Inf into NaN");
        let expr = emitter
            .lines()
            .find_map(|l| l.trim().strip_prefix("let safe_l = ")?.strip_suffix(';'))
            .expect("safe_l expression");
        assert!(expr.contains("65504.0") && !expr.contains("65505.0"), "{expr}");
        for (input, want) in [
            ("vec4<f32>(-1.0, 0.0, 4.0, 1.0)", "vec3<f32>(0.0, 0.0, 4.0)"),
            ("vec4<f32>(65504.0, 65504.5, 70000.0, 1.0)", "vec3<f32>(65504.0, 65504.0, 65504.0)"),
        ] {
            let wgsl = format!("const s = {input}; const safe_l = {expr}; const_assert all(safe_l == {want});");
            naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
        }
    }
}
