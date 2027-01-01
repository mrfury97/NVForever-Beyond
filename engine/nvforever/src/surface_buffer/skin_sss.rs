//! G-Buffer Burley Normalized Diffusion Screen-Space Skin SSS (Phase G4a).
//!
//! Driven directly by the 3-target G-buffer (`nvf_surface_0/1/2` + `FLAG_SKIN`) so subsurface
//! skin scattering works universally on single-sample, TAA, DLSS, FSR, and MSAA 2x/4x/8x views
//! with or without Physical PBR enabled.
//!
//! - Implements Christensen & Burley (2015) normalized diffusion with a 24-tap importance-sampled
//!   golden-angle spiral disc, Jimenez pre/post-scatter albedo split, perceptual sRGB dark-texel
//!   participation, and depth + G-buffer normal bilateral weighting.
//! - On single-sample views where upstream's `NVF_SKIN_SPLIT` is compiled in, signals `sss/screen.rs`
//!   to perform a zero-blur recombine (`params.z = 0`) and directly consumes its exact `spec`
//!   buffer so specular highlights are never double-blurred.
//! - On MSAA views, resolves `ViewTarget` to a single-sample HDR copy for reading, then writes
//!   back with exact per-sample `FLAG_SKIN` + depth `@builtin(sample_mask)` coverage.

use bevy::app::SubApp;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::NvfSurfaceBuffer;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::{
    texture_2d, texture_2d_multisampled, texture_depth_2d, texture_depth_2d_multisampled,
    uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer,
    BufferInitDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    Extent3d, FragmentState, LoadOp, MultisampleState, Operations, PipelineCache,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages,
    StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;
use std::sync::atomic::{AtomicBool, Ordering};

const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const TAPS: usize = 24;
const UNIFORM_VEC4S: usize = 4 + TAPS; // 28 * 16 = 448 bytes
const MM_PER_UNIT: f32 = 14.3;
const MAX_RADIUS_PX: f32 = 64.0;
const GOLDEN_RATIO_CONJ: f32 = 0.618_034;

/// Atomic flag read by `sss/screen.rs` so single-sample `NVF_SKIN_SPLIT` views perform a fast
/// zero-blur recombine when G4a Burley Skin SSS is enabled (preventing double-blur).
static OVERRIDES_LEGACY_SSS: AtomicBool = AtomicBool::new(false);

pub(crate) fn overrides_legacy_sss() -> bool {
    OVERRIDES_LEGACY_SSS.load(Ordering::Relaxed)
}

/// Live tuning for G-Buffer Burley Normalized Diffusion Skin SSS (driven by `shader_overlay`).
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct SkinSssTuning {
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

impl Default for SkinSssTuning {
    fn default() -> Self {
        Self {
            enabled: false,
            strength: 1.0,
            radius_mm: 8.5,
            albedo_detail: 0.85,
            depth_follow: 1.2,
            normal_follow: 0.55,
            spec_protect: 0.85,
            warmth: 1.0,
            debug_view: false,
        }
    }
}

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct SkinSssPassSet;

pub(super) fn build_main(app: &mut App) {
    app.init_resource::<SkinSssTuning>()
        .add_plugins(ExtractResourcePlugin::<SkinSssTuning>::default())
        .add_systems(PostUpdate, follow_skin_sss);
}

pub(super) fn build_render(render_app: &mut SubApp) {
    render_app
        .init_resource::<SkinSssFrameCounter>()
        .add_systems(RenderStartup, init_pipelines)
        .add_systems(
            Render,
            prepare_skin_sss
                .in_set(RenderSystems::PrepareResources)
                .after(super::prepare)
                .after(crate::sss::screen::ScreenSssPrepareSet),
        )
        .add_systems(
            Core3d,
            skin_sss_pass
                .in_set(SkinSssPassSet)
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .after(super::wetness::WetnessPassSet)
                .after(crate::sss::screen::ScreenSssPass)
                .before(bevy::pbr::main_transmissive_pass_3d)
                .before(crate::fsr::capture_opaque),
        );
}

fn follow_skin_sss(
    tuning: Res<SkinSssTuning>,
    mut live: ResMut<super::SurfaceBufferLiveConsumers>,
) {
    let want = tuning.enabled || tuning.debug_view;
    if live.sss != want {
        live.sss = want;
    }
    OVERRIDES_LEGACY_SSS.store(tuning.enabled, Ordering::Relaxed);
}

/// Christensen & Burley (2015) normalized diffusion radial profile `2 * pi * r * R(r)`:
/// `p(r; d) = (exp(-r / d) + exp(-r / (3d))) / (4 d)`.
/// Note the `r` factor cancels in `R_c(r) / R_r(r) = (p(r; d_c) / p(r; d_r))`.
pub(crate) fn burley_pdf_radial(r: f32, d: f32) -> f32 {
    let d = d.max(1e-5);
    let e1 = (-r / d).exp();
    let e3 = (-r / (3.0 * d)).exp();
    (e1 + e3) / (4.0 * d)
}

/// Exact Christensen & Burley (2015) CDF:
/// `CDF(r; d) = 1 - 0.25 * exp(-r / d) - 0.75 * exp(-r / (3d))`.
#[cfg(test)]
pub(crate) fn burley_cdf(r: f32, d: f32) -> f32 {
    let d = d.max(1e-5);
    1.0 - 0.25 * (-r / d).exp() - 0.75 * (-r / (3.0 * d)).exp()
}

/// Invert `burley_cdf(r, 1.0) = u` for `u in (0, 1)` via safeguarded Newton-Raphson.
/// Returns dimensionless `x = r / d`.
pub(crate) fn burley_inv_cdf_unit(u: f32) -> f32 {
    let u = u.clamp(1e-5, 1.0 - 1e-5);
    // Good initial guess from the slow tail `1 - 0.75 * exp(-x/3) ≈ u`.
    let mut x = (-3.0 * ((1.0 - u) / 0.75).max(1e-6).ln()).max(0.05);
    for _ in 0..10 {
        let e1 = (-x).exp();
        let e3 = (-x / 3.0).exp();
        let f = (1.0 - 0.25 * e1 - 0.75 * e3) - u;
        let df = 0.25 * e1 + 0.25 * e3;
        if df <= 1e-12 {
            break;
        }
        let step = f / df;
        x = (x - step).max(1e-5);
        if step.abs() < 1e-6 {
            break;
        }
    }
    x
}

/// Precompute the 24 importance-sampled Burley taps for a given `warmth` (`0.5..=2.0`):
/// `tap[i] = Vec4(r_i / d_r, 1.0, R_g(r_i) / R_r(r_i), R_b(r_i) / R_r(r_i))`.
pub(crate) fn burley_taps(warmth: f32) -> [Vec4; TAPS] {
    let w = warmth.clamp(0.5, 2.0);
    let d_r = 1.0_f32;
    let d_g = (0.42 / w).clamp(0.12, 0.85);
    let d_b = (0.22 / w).clamp(0.06, 0.65);

    std::array::from_fn(|i| {
        let u = (i as f32 + 0.5) / TAPS as f32;
        let x = burley_inv_cdf_unit(u);
        let pr = burley_pdf_radial(x, d_r).max(1e-12);
        let wg = (burley_pdf_radial(x, d_g) / pr).clamp(0.0, 20.0);
        let wb = (burley_pdf_radial(x, d_b) / pr).clamp(0.0, 20.0);
        Vec4::new(x, 1.0, wg, wb)
    })
}

#[derive(Resource, Default)]
struct SkinSssFrameCounter(u32);

#[derive(Resource)]
struct SkinSssPipelines {
    prep_single_layout: BindGroupLayoutDescriptor,
    prep_multi_layout: BindGroupLayoutDescriptor,
    blur_single_layout: BindGroupLayoutDescriptor,
    blur_multi_layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    dummy_spec: TextureView,
    /// Keyed by `multisampled`.
    prep: HashMap<bool, CachedRenderPipelineId>,
    /// Keyed by `(msaa_samples, debug_mode)`.
    blur: HashMap<(u32, bool), CachedRenderPipelineId>,
}

#[derive(Component)]
struct SkinSssView {
    scene_copy: CachedTexture,
    prep: CachedTexture,
    uniform: Buffer,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>, device: Res<RenderDevice>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let prep_single_layout = BindGroupLayoutDescriptor::new(
        "nvf_skin_sss_prep_single_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
            ),
        ),
    );
    let prep_multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_skin_sss_prep_multi_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
            ),
        ),
    );
    let blur_single_layout = BindGroupLayoutDescriptor::new(
        "nvf_skin_sss_blur_single_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
                texture_2d(unfiltered),
            ),
        ),
    );
    let blur_multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_skin_sss_blur_multi_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
                texture_2d(unfiltered),
                texture_2d_multisampled(unfiltered),
            ),
        ),
    );
    let dummy_spec = device
        .create_texture(&TextureDescriptor {
            label: Some("nvf_skin_sss_dummy_spec"),
            size: Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: HDR_FORMAT,
            usage: TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default());

    let shader = assets.load("embedded://nvforever/surface_skin_sss.wesl");
    commands.insert_resource(SkinSssPipelines {
        prep_single_layout,
        prep_multi_layout,
        blur_single_layout,
        blur_multi_layout,
        shader,
        dummy_spec,
        prep: HashMap::default(),
        blur: HashMap::default(),
    });
}

fn ensure_prep_pipeline(
    pipelines: &mut SkinSssPipelines,
    cache: &PipelineCache,
    fullscreen: &FullscreenShader,
    multisampled: bool,
) -> CachedRenderPipelineId {
    if let Some(&id) = pipelines.prep.get(&multisampled) {
        return id;
    }
    let mut defs = Vec::new();
    if multisampled {
        defs.push(ShaderDefVal::from("MULTISAMPLED"));
    }
    let layout = if multisampled {
        pipelines.prep_multi_layout.clone()
    } else {
        pipelines.prep_single_layout.clone()
    };
    let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some(if multisampled {
            "nvf_skin_sss_prep_msaa_pipeline".into()
        } else {
            "nvf_skin_sss_prep_pipeline".into()
        }),
        layout: vec![layout],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: pipelines.shader.clone(),
            entry_point: Some("skin_sss_prep".into()),
            shader_defs: defs,
            targets: vec![Some(ColorTargetState {
                format: HDR_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        ..default()
    });
    pipelines.prep.insert(multisampled, id);
    id
}

fn ensure_blur_pipeline(
    pipelines: &mut SkinSssPipelines,
    cache: &PipelineCache,
    fullscreen: &FullscreenShader,
    samples: u32,
    debug: bool,
) -> CachedRenderPipelineId {
    let key = (samples, debug);
    if let Some(&id) = pipelines.blur.get(&key) {
        return id;
    }
    let multisampled = samples > 1;
    let mut defs = vec![ShaderDefVal::from("BLUR_PASS")];
    if multisampled {
        defs.push(ShaderDefVal::from("MULTISAMPLED"));
    }
    if debug {
        defs.push(ShaderDefVal::from("DEBUG_VIEW"));
    }
    let layout = if multisampled {
        pipelines.blur_multi_layout.clone()
    } else {
        pipelines.blur_single_layout.clone()
    };
    let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("nvf_skin_sss_blur_pipeline".into()),
        layout: vec![layout],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: pipelines.shader.clone(),
            entry_point: Some("skin_sss_blur".into()),
            shader_defs: defs,
            targets: vec![Some(ColorTargetState {
                format: HDR_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        multisample: MultisampleState {
            count: samples,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        ..default()
    });
    pipelines.blur.insert(key, id);
    id
}

fn vec4s_to_bytes<const N: usize>(vecs: &[Vec4; N]) -> Vec<u8> {
    let mut out = Vec::with_capacity(N * 16);
    for v in vecs {
        for f in v.to_array() {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    out
}

fn pack_uniform(
    rect: Vec4,
    focal_px: f32,
    near: f32,
    samples: u32,
    has_spec_buf: bool,
    frame_angle: f32,
    tuning: &SkinSssTuning,
) -> [Vec4; UNIFORM_VEC4S] {
    let mut out = [Vec4::ZERO; UNIFORM_VEC4S];
    let d_r_world = (tuning.radius_mm.clamp(1.0, 20.0)) / MM_PER_UNIT;
    out[0] = rect;
    out[1] = Vec4::new(
        focal_px.max(1.0),
        d_r_world,
        MAX_RADIUS_PX,
        tuning.strength.clamp(0.0, 1.5),
    );
    out[2] = Vec4::new(
        tuning.albedo_detail.clamp(0.50, 1.0),
        tuning.depth_follow.clamp(0.2, 4.0),
        tuning.normal_follow.clamp(0.0, 1.0),
        tuning.spec_protect.clamp(0.0, 1.0),
    );
    out[3] = Vec4::new(
        frame_angle,
        if has_spec_buf { 1.0 } else { 0.0 },
        samples as f32,
        near.max(1e-4),
    );
    let taps = burley_taps(tuning.warmth);
    out[4..UNIFORM_VEC4S].copy_from_slice(&taps);
    out
}

fn main_pass_rect(viewport: UVec4, res_override: Option<UVec2>, main: UVec2) -> (UVec2, UVec2) {
    let origin = viewport.xy().min(main);
    let size = res_override.unwrap_or(viewport.zw()).min(main.saturating_sub(origin));
    (origin, size)
}

#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn prepare_skin_sss(
    mut commands: Commands,
    tuning: Option<Res<SkinSssTuning>>,
    mut counter: ResMut<SkinSssFrameCounter>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut textures: ResMut<TextureCache>,
    mut pipelines: ResMut<SkinSssPipelines>,
    cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
    views: Query<(
        Entity,
        &ExtractedView,
        &Msaa,
        Option<&ExtractedCamera>,
        Option<&NvfSurfaceBuffer>,
        Option<&MainPassResolutionOverride>,
        Option<&crate::sss::screen::SsssView>,
        Option<&SkinSssView>,
    )>,
) {
    counter.0 = counter.0.wrapping_add(1);
    let active = tuning
        .as_deref()
        .is_some_and(|t| t.enabled || t.debug_view);
    let tuning = tuning.as_deref().copied().unwrap_or_default();

    for (entity, view, msaa, cam, buf, res_override, legacy_ssss, existing) in &views {
        if !active {
            if existing.is_some() {
                commands.entity(entity).remove::<SkinSssView>();
            }
            continue;
        }
        let Some(buf) = buf else {
            if existing.is_some() {
                commands.entity(entity).remove::<SkinSssView>();
            }
            continue;
        };
        if buf.textures.len() < 3 || !cam.is_some_and(|c| c.hdr) {
            if existing.is_some() {
                commands.entity(entity).remove::<SkinSssView>();
            }
            continue;
        }
        let proj_y = view.clip_from_view.y_axis.y;
        let near = view.clip_from_view.w_axis.z;
        let perspective = view.clip_from_view.w_axis.w == 0.0;
        if !perspective || proj_y.abs() <= 1e-4 || near <= 0.0 {
            if existing.is_some() {
                commands.entity(entity).remove::<SkinSssView>();
            }
            continue;
        }
        let size = buf.textures[0].resolved.texture.size();
        if size.width == 0 || size.height == 0 {
            continue;
        }
        let samples = msaa.samples();
        let multisampled = samples > 1;
        ensure_prep_pipeline(&mut pipelines, &cache, &fullscreen, multisampled);
        ensure_blur_pipeline(&mut pipelines, &cache, &fullscreen, samples, tuning.debug_view);

        let scene_copy = textures.get(
            &device,
            TextureDescriptor {
                label: Some("nvf_skin_sss_scene_copy"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::COPY_DST
                    | TextureUsages::RENDER_ATTACHMENT
                    | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let prep = textures.get(
            &device,
            TextureDescriptor {
                label: Some("nvf_skin_sss_prep"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );

        let full = UVec2::new(size.width, size.height);
        let (mp_origin, mp_size) = main_pass_rect(view.viewport, res_override.map(|r| r.0), full);
        let rect = Vec4::new(
            mp_origin.x as f32,
            mp_origin.y as f32,
            (mp_origin.x + mp_size.x) as f32,
            (mp_origin.y + mp_size.y) as f32,
        );
        let focal_px = proj_y.abs() * mp_size.y as f32 * 0.5;
        // Only rotate per-frame on single-sample views (TAA/DLSS/FSR); keep static IGN on MSAA
        // so there is zero temporal shimmer without a temporal filter.
        let frame_angle = if multisampled {
            0.0
        } else {
            ((counter.0 & 63) as f32 * GOLDEN_RATIO_CONJ).fract() * std::f32::consts::TAU
        };
        let has_spec_buf = !multisampled && legacy_ssss.is_some_and(|s| s.spec_size() == size);
        let data = pack_uniform(rect, focal_px, near, samples, has_spec_buf, frame_angle, &tuning);
        let bytes = vec4s_to_bytes(&data);

        let uniform = if let Some(ex) = existing {
            queue.write_buffer(&ex.uniform, 0, &bytes);
            ex.uniform.clone()
        } else {
            device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("nvf_skin_sss_uniform"),
                contents: &bytes,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            })
        };

        commands.entity(entity).insert(SkinSssView {
            scene_copy,
            prep,
            uniform,
        });
    }
}

/// Capture the current opaque HDR scene into `scene_copy` (resolving MSAA or copying single-sample).
fn capture_scene(ctx: &mut RenderContext, target: &ViewTarget, copy: &CachedTexture, full: UVec2) {
    if let Some(msaa_view) = target.sampled_main_texture_view() {
        let _pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_skin_sss_resolve_scene"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: msaa_view,
                depth_slice: None,
                resolve_target: Some(&copy.default_view),
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    } else {
        ctx.command_encoder().copy_texture_to_texture(
            target.main_texture().as_image_copy(),
            copy.texture.as_image_copy(),
            Extent3d {
                width: full.x,
                height: full.y,
                depth_or_array_layers: 1,
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn skin_sss_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &ViewPrepassTextures,
        &NvfSurfaceBuffer,
        &SkinSssView,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
        Option<&crate::sss::screen::SsssView>,
    )>,
    tuning: Option<Res<SkinSssTuning>>,
    pipelines: Res<SkinSssPipelines>,
    cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    mut ctx: RenderContext,
) {
    let Some(tuning) = tuning.as_deref() else { return };
    if !tuning.enabled && !tuning.debug_view {
        return;
    }
    let (target, extracted_view, prepass, buffer, sss_view, view_offset, res_override, legacy_ssss) =
        view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    let multisampled = samples > 1;
    let main_size = target.main_texture().size();
    if buffer.attachments(main_size, samples).is_err() {
        return;
    }
    let Some(depth_tex) = prepass.depth.as_ref().filter(|d| {
        d.texture.texture.size() == main_size && d.texture.texture.sample_count() == samples
    }) else {
        return;
    };
    let Some(view_binding) = view_uniforms.uniforms.binding() else { return };
    if sss_view.scene_copy.texture.size() != main_size || sss_view.prep.texture.size() != main_size {
        return;
    }
    let Some(&prep_id) = pipelines.prep.get(&multisampled) else { return };
    let Some(&blur_id) = pipelines.blur.get(&(samples, tuning.debug_view)) else { return };
    let (Some(prep_pipe), Some(blur_pipe)) = (
        cache.get_render_pipeline(prep_id),
        cache.get_render_pipeline(blur_id),
    ) else {
        return;
    };
    let (Some(s0_view), Some(s1_view), Some(s2_view)) = (
        buffer.reader_view(0),
        buffer.reader_view(1),
        buffer.reader_view(2),
    ) else {
        return;
    };

    let full = UVec2::new(main_size.width, main_size.height);
    let (mp_origin, mp_size) = main_pass_rect(extracted_view.viewport, res_override.map(|r| r.0), full);
    if mp_size.x == 0 || mp_size.y == 0 {
        return;
    }

    let spec_view = if !multisampled {
        legacy_ssss
            .filter(|s| s.spec_size() == main_size)
            .map_or(&pipelines.dummy_spec, |s| s.spec_view())
    } else {
        &pipelines.dummy_spec
    };

    let surface_1_ms = if multisampled {
        let Some(ms) = buffer.textures.get(1).and_then(|t| t.multisampled.as_ref()) else {
            return;
        };
        if ms.texture.sample_count() != samples || ms.texture.size() != main_size {
            return;
        }
        Some(&ms.default_view)
    } else {
        None
    };

    let depth_view = &depth_tex.texture.default_view;

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_skin_sss");

    capture_scene(&mut ctx, target, &sss_view.scene_copy, full);

    let prep_layout_desc = if multisampled {
        &pipelines.prep_multi_layout
    } else {
        &pipelines.prep_single_layout
    };
    let prep_layout = cache.get_bind_group_layout(prep_layout_desc);
    let prep_bg = ctx.render_device().create_bind_group(
        "nvf_skin_sss_prep_bg",
        &prep_layout,
        &BindGroupEntries::sequential((
            view_binding.clone(),
            depth_view,
            s0_view,
            s1_view,
            s2_view,
            &sss_view.scene_copy.default_view,
            spec_view,
            sss_view.uniform.as_entire_binding(),
        )),
    );

    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_skin_sss_prep"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &sss_view.prep.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: -1.0,
                    }),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_size.x, mp_size.y);
        pass.set_pipeline(prep_pipe);
        pass.set_bind_group(0, &prep_bg, &[view_offset.offset]);
        pass.draw(0..3, 0..1);
    }

    let blur_bg = if let Some(s1_ms) = surface_1_ms {
        let blur_layout = cache.get_bind_group_layout(&pipelines.blur_multi_layout);
        ctx.render_device().create_bind_group(
            "nvf_skin_sss_blur_msaa_bg",
            &blur_layout,
            &BindGroupEntries::sequential((
                view_binding,
                depth_view,
                s0_view,
                s1_view,
                s2_view,
                &sss_view.scene_copy.default_view,
                spec_view,
                sss_view.uniform.as_entire_binding(),
                &sss_view.prep.default_view,
                s1_ms,
            )),
        )
    } else {
        let blur_layout = cache.get_bind_group_layout(&pipelines.blur_single_layout);
        ctx.render_device().create_bind_group(
            "nvf_skin_sss_blur_bg",
            &blur_layout,
            &BindGroupEntries::sequential((
                view_binding,
                depth_view,
                s0_view,
                s1_view,
                s2_view,
                &sss_view.scene_copy.default_view,
                spec_view,
                sss_view.uniform.as_entire_binding(),
                &sss_view.prep.default_view,
            )),
        )
    };

    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_skin_sss_blur"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_size.x, mp_size.y);
        pass.set_pipeline(blur_pipe);
        pass.set_bind_group(0, &blur_bg, &[view_offset.offset]);
        pass.draw(0..3, 0..1);
    }

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burley_cdf_inversion_is_accurate_and_monotonic() {
        let mut prev = 0.0_f32;
        for i in 0..TAPS {
            let u = (i as f32 + 0.5) / TAPS as f32;
            let x = burley_inv_cdf_unit(u);
            assert!(x > prev, "tap {i} radius {x} must strictly exceed {prev}");
            let cdf = burley_cdf(x, 1.0);
            assert!(
                (cdf - u).abs() < 1e-5,
                "tap {i}: burley_cdf({x}) = {cdf}, expected {u}"
            );
            prev = x;
        }
    }

    #[test]
    fn burley_taps_decay_green_and_blue_faster_than_red() {
        let taps = burley_taps(1.0);
        for (i, t) in taps.iter().enumerate() {
            assert!(t.x.is_finite() && t.x > 0.0);
            assert!((t.y - 1.0).abs() < 1e-6, "red ratio must stay 1.0 at tap {i}");
            assert!(t.z.is_finite() && t.z >= 0.0);
            assert!(t.w.is_finite() && t.w >= 0.0);
        }
        // Farther taps carry strictly less green and blue than red (characteristic warm skin halo).
        let outer = taps[TAPS - 1];
        assert!(outer.z < 0.25, "outer green ratio should be small, got {}", outer.z);
        assert!(outer.w < 0.10, "outer blue ratio should be smaller, got {}", outer.w);
        assert!(outer.w < outer.z, "blue must decay faster than green");
    }

    #[test]
    fn surface_skin_sss_wesl_validates_all_variants() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/surface_skin_sss", include_str!("../surface_skin_sss.wesl")),
            ("nvf_assets/surface_buffer", include_str!("../../../nvf-assets/src/surface_buffer.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../../nvf-assets/src/first_person_depth.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        let variants: &[(&str, &[&str], &str)] = &[
            ("prep_single", &[], "skin_sss_prep"),
            ("prep_msaa", &["MULTISAMPLED"], "skin_sss_prep"),
            ("blur_single", &["BLUR_PASS"], "skin_sss_blur"),
            ("blur_single_debug", &["BLUR_PASS", "DEBUG_VIEW"], "skin_sss_blur"),
            ("blur_msaa", &["BLUR_PASS", "MULTISAMPLED"], "skin_sss_blur"),
            ("blur_msaa_debug", &["BLUR_PASS", "MULTISAMPLED", "DEBUG_VIEW"], "skin_sss_blur"),
        ];
        for (name, defs, entry) in variants {
            let shader_defs: Vec<ShaderDefVal> = defs.iter().map(|d| ShaderDefVal::from(*d)).collect();
            let wgsl = compose(&modules, "embedded://nvforever/surface_skin_sss.wesl", &shader_defs);
            assert!(wgsl.contains(entry), "variant {name} missing {entry}");
            let module = wgpu::naga::front::wgsl::parse_str(&wgsl)
                .unwrap_or_else(|e| panic!("surface_skin_sss.wesl ({name}): {}", e.emit_to_string(&wgsl)));
            wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("surface_skin_sss.wesl ({name}) validation failed: {e:?}"));
        }
    }
}
