//! Universal PBR Screen-Space Reflections (Phase G3b).
//!
//! Reads all three resolved G-buffer targets (`nvf_surface_0/1/2`), reverse-Z depth, and an
//! 8-mip odd-aware opaque HDR pyramid (`surface_reflections_downsample.wesl`) to trace
//! physically-based specular reflections on *any* glossy, metallic, or wet world surface — no
//! authored reflection cube required.
//!
//! - Runs in `Core3dSystems::MainPass` after `first_sample_resolve`, `wetness_pass`, and
//!   `ScreenSssPass`, and before `main_transmissive_pass_3d` and `fsr::capture_opaque`.
//! - Skips cube-marked pixels (`mark != MARK_NONE`) when `reflect::running()` is active so
//!   authored PBR cube-reflection replacement never double-reflects.
//! - Live-toggleable from `shader_overlay` (`Lighting -> Indirect`); allocates zero textures
//!   and queues zero pipelines while disabled.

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
    sampler, texture_2d, texture_2d_multisampled, texture_depth_2d, texture_depth_2d_multisampled,
    uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent,
    BlendFactor, BlendOperation, BlendState, Buffer, BufferInitDescriptor, BufferUsages,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState,
    LoadOp, MultisampleState, Operations, Origin3d, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;

const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const MAX_LEVELS: u32 = 8;
const UNIFORM_BYTES: usize = 32;
const FADE_BAND: f32 = 0.15;

/// Premultiplied energy-conserving reflection composite (`src * 1 + dst * (1 - src_alpha)`).
const PREMUL_BLEND: BlendState = BlendState {
    color: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    },
    alpha: BlendComponent {
        src_factor: BlendFactor::Zero,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    },
};

/// Live tuning for Universal PBR Screen-Space Reflections (driven by `shader_overlay`).
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct SsrPbrTuning {
    pub enabled: bool,
    pub strength: f32,
    pub max_roughness: f32,
    pub thickness: f32,
    pub edge_fade: f32,
    pub debug_view: bool,
}

impl Default for SsrPbrTuning {
    fn default() -> Self {
        Self {
            enabled: false,
            strength: 1.0,
            max_roughness: 0.55,
            thickness: 1.5,
            edge_fade: 0.10,
            debug_view: false,
        }
    }
}

pub(super) fn build_main(app: &mut App) {
    app.init_resource::<SsrPbrTuning>()
        .add_plugins(ExtractResourcePlugin::<SsrPbrTuning>::default())
        .add_systems(PostUpdate, follow_ssr_pbr);
}

pub(super) fn build_render(render_app: &mut SubApp) {
    render_app
        .add_systems(RenderStartup, init_pipelines)
        .add_systems(
            Render,
            prepare_ssr_pbr
                .in_set(RenderSystems::PrepareResources)
                .after(super::prepare),
        )
        .add_systems(
            Core3d,
            ssr_pbr_pass
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .after(super::wetness::WetnessPassSet)
                .after(crate::sss::screen::ScreenSssPass)
                .after(super::skin_sss::SkinSssPassSet)
                .before(bevy::pbr::main_transmissive_pass_3d)
                .before(crate::fsr::capture_opaque),
        );
}

fn follow_ssr_pbr(
    tuning: Res<SsrPbrTuning>,
    mut live: ResMut<super::SurfaceBufferLiveConsumers>,
) {
    let want = tuning.enabled || tuning.debug_view;
    if live.ssr_universal != want {
        live.ssr_universal = want;
    }
}

#[derive(Resource)]
struct SsrPbrPipelines {
    single_layout: BindGroupLayoutDescriptor,
    multi_layout: BindGroupLayoutDescriptor,
    downsample_layout: BindGroupLayoutDescriptor,
    linear: Sampler,
    shader: Handle<Shader>,
    downsample_shader: Handle<Shader>,
    downsample: Option<CachedRenderPipelineId>,
    /// Keyed by `(msaa_samples, debug_mode)`.
    trace: HashMap<(u32, bool), CachedRenderPipelineId>,
}

#[derive(Component)]
struct SsrPbrView {
    copy: CachedTexture,
    uniform: Buffer,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>, device: Res<RenderDevice>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let filtered = TextureSampleType::Float { filterable: true };
    let single_layout = BindGroupLayoutDescriptor::new(
        "nvf_ssr_pbr_single_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<[Vec4; 2]>(false),
            ),
        ),
    );
    let multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_ssr_pbr_multi_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(filtered),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<[Vec4; 2]>(false),
                texture_2d_multisampled(unfiltered),
            ),
        ),
    );
    let downsample_layout = BindGroupLayoutDescriptor::new(
        "nvf_ssr_pbr_downsample_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (texture_2d(filtered), sampler(SamplerBindingType::Filtering)),
        ),
    );
    let linear = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_ssr_pbr_linear"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..default()
    });
    commands.insert_resource(SsrPbrPipelines {
        single_layout,
        multi_layout,
        downsample_layout,
        linear,
        shader: assets.load("embedded://nvforever/surface_ssr_pbr.wesl"),
        downsample_shader: assets.load("embedded://nvforever/surface_reflections_downsample.wesl"),
        downsample: None,
        trace: HashMap::default(),
    });
}

fn pyramid_levels(width: u32, height: u32) -> u32 {
    (u32::BITS - width.max(height).max(1).leading_zeros()).min(MAX_LEVELS)
}

fn main_pass_rect(viewport: UVec4, override_size: Option<UVec2>, main_size: UVec2) -> (UVec2, UVec2) {
    let origin = viewport.xy().min(main_size.saturating_sub(UVec2::ONE));
    let avail = main_size.saturating_sub(origin).max(UVec2::ONE);
    let rect = match override_size {
        Some(o) => o.min(avail).max(UVec2::ONE),
        None => viewport.zw().min(avail).max(UVec2::ONE),
    };
    (origin, rect)
}

fn copy_rect(viewport: UVec4, override_size: Option<UVec2>, main_size: UVec2, samples: u32) -> (UVec2, UVec2) {
    if samples > 1 {
        (UVec2::ZERO, main_size.max(UVec2::ONE))
    } else {
        main_pass_rect(viewport, override_size, main_size)
    }
}

fn uniform_bytes(tuning: SsrPbrTuning, frame_index: u32, physical: bool, skip_marked: bool) -> [u8; UNIFORM_BYTES] {
    let max_r = tuning.max_roughness.clamp(0.15, 0.90);
    let fade_start = (max_r - FADE_BAND).max(0.0);
    // Golden-ratio quasirandom phase per frame so temporal AA / DLSS converges cleanly.
    let phase = ((frame_index as f32) * 0.618_034).fract();
    let vals = [
        tuning.strength.clamp(0.0, 2.0),
        max_r,
        tuning.thickness.clamp(0.25, 4.0),
        tuning.edge_fade.clamp(0.01, 0.35),
        fade_start,
        if physical { 1.0 } else { 0.0 },
        phase,
        if skip_marked { 1.0 } else { 0.0 },
    ];
    let mut out = [0u8; UNIFORM_BYTES];
    for (i, v) in vals.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare_ssr_pbr(
    mut commands: Commands,
    tuning: Option<Res<SsrPbrTuning>>,
    mut views: Query<
        (
            Entity,
            &ViewTarget,
            Option<&ExtractedView>,
            Option<&MainPassResolutionOverride>,
            Has<ExtractedCamera>,
            Option<&mut SsrPbrView>,
        ),
        With<NvfSurfaceBuffer>,
    >,
    stale: Query<Entity, (With<SsrPbrView>, Or<(Without<NvfSurfaceBuffer>, Without<ViewTarget>)>)>,
    mut pipelines: ResMut<SsrPbrPipelines>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
    mut textures: ResMut<TextureCache>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut frame: Local<u32>,
) {
    for entity in &stale {
        commands.entity(entity).remove::<SsrPbrView>();
    }
    let tuning = tuning.as_deref().copied().unwrap_or_default();
    let active_wanted = tuning.enabled || tuning.debug_view;
    if !active_wanted {
        for (entity, .., held) in &mut views {
            if held.is_some() {
                commands.entity(entity).remove::<SsrPbrView>();
            }
        }
        return;
    }
    *frame = frame.wrapping_add(1);
    if pipelines.downsample.is_none() {
        pipelines.downsample = Some(cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_ssr_pbr_downsample".into()),
            layout: vec![pipelines.downsample_layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: pipelines.downsample_shader.clone(),
                entry_point: Some("downsample".into()),
                targets: vec![Some(ColorTargetState {
                    format: HDR_FORMAT,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }));
    }
    let physical = nvf_assets::authored::physical_pbr();
    let skip_marked = super::reflect::running();
    let bytes = uniform_bytes(tuning, *frame, physical, skip_marked);

    for (entity, target, extracted_view, over, camera, held) in &mut views {
        let Some(extracted_view) = extracted_view.filter(|_| camera) else {
            if held.is_some() {
                commands.entity(entity).remove::<SsrPbrView>();
            }
            continue;
        };
        if target.main_texture_format() != HDR_FORMAT {
            if held.is_some() {
                commands.entity(entity).remove::<SsrPbrView>();
            }
            continue;
        }
        let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
        let key = (samples, tuning.debug_view);
        if !pipelines.trace.contains_key(&key) {
            let multi = samples > 1;
            let mut defs = Vec::new();
            if multi {
                defs.push(ShaderDefVal::from("MULTISAMPLED"));
            }
            if tuning.debug_view {
                defs.push(ShaderDefVal::from("SSR_DEBUG"));
            }
            let layout = if multi { &pipelines.multi_layout } else { &pipelines.single_layout };
            let blend = if tuning.debug_view { None } else { Some(PREMUL_BLEND) };
            let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("nvf_ssr_pbr_{}x{}", samples, if tuning.debug_view { "_dbg" } else { "" }).into()),
                layout: vec![layout.clone()],
                vertex: fullscreen.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: pipelines.shader.clone(),
                    entry_point: Some("trace_pbr".into()),
                    shader_defs: defs,
                    targets: vec![Some(ColorTargetState {
                        format: HDR_FORMAT,
                        blend,
                        write_mask: ColorWrites::ALL,
                    })],
                    ..default()
                }),
                multisample: MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                ..default()
            });
            pipelines.trace.insert(key, id);
        }

        let main_size = target.main_texture().size();
        let (_, copy_size_2d) = copy_rect(
            extracted_view.viewport,
            over.map(|o| o.0),
            UVec2::new(main_size.width, main_size.height),
            samples,
        );
        let copy_size = Extent3d { width: copy_size_2d.x, height: copy_size_2d.y, depth_or_array_layers: 1 };
        let copy = textures.get(
            &device,
            TextureDescriptor {
                label: Some("nvf_ssr_pbr_copy"),
                size: copy_size,
                mip_level_count: pyramid_levels(copy_size.width, copy_size.height),
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        match held {
            Some(mut held) => {
                queue.write_buffer(&held.uniform, 0, &bytes);
                held.copy = copy;
            }
            None => {
                let uniform = device.create_buffer_with_data(&BufferInitDescriptor {
                    label: Some("nvf_ssr_pbr_uniform"),
                    contents: &bytes,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                });
                commands.entity(entity).insert(SsrPbrView { copy, uniform });
            }
        }
    }
}

fn level_view(texture: &CachedTexture, level: u32) -> TextureView {
    texture.texture.create_view(&TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..default()
    })
}

fn take_picture(ctx: &mut RenderContext, target: &ViewTarget, into: &CachedTexture, level0: &TextureView, origin: UVec2, rect: UVec2) {
    match target.sampled_main_texture_view() {
        Some(samples) => {
            drop(ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("nvf_ssr_pbr_resolve"),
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

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn ssr_pbr_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &ViewPrepassTextures,
        &NvfSurfaceBuffer,
        &SsrPbrView,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
    )>,
    tuning: Option<Res<SsrPbrTuning>>,
    pipelines: Res<SsrPbrPipelines>,
    view_uniforms: Res<ViewUniforms>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let tuning = tuning.as_deref().copied().unwrap_or_default();
    if !tuning.enabled && !tuning.debug_view {
        return;
    }
    let (target, extracted_view, prepass, buffer, ssr_view, offset, over) = view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    let main_size = target.main_texture().size();
    if buffer.attachments(main_size, samples).is_err() {
        return;
    }
    let Some(depth) = prepass.depth.as_ref().filter(|d| {
        d.texture.texture.size() == main_size && d.texture.texture.sample_count() == samples
    }) else {
        return;
    };
    let (Some(surface_0), Some(surface_1), Some(surface_2)) = (
        buffer.reader_view(0),
        buffer.reader_view(1),
        buffer.reader_view(2),
    ) else {
        return;
    };
    let Some(view_binding) = view_uniforms.uniforms.binding() else { return };
    let Some(downsample) = pipelines.downsample.and_then(|id| cache.get_render_pipeline(id)) else { return };
    let Some(trace_pipe) = pipelines.trace.get(&(samples, tuning.debug_view)).and_then(|id| cache.get_render_pipeline(*id)) else { return };
    let main_2d = UVec2::new(main_size.width, main_size.height);
    let (mp_origin, mp_rect) = main_pass_rect(extracted_view.viewport, over.map(|o| o.0), main_2d);
    let (copy_origin, copy_size_2d) = copy_rect(extracted_view.viewport, over.map(|o| o.0), main_2d, samples);
    let copy_size = Extent3d { width: copy_size_2d.x, height: copy_size_2d.y, depth_or_array_layers: 1 };
    if ssr_view.copy.texture.size() != copy_size {
        return;
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_ssr_pbr");

    // 1. Capture current opaque HDR scene (including any wetness darkening/glint) + build 8-mip pyramid.
    let level0 = level_view(&ssr_view.copy, 0);
    take_picture(&mut ctx, target, &ssr_view.copy, &level0, copy_origin, copy_size_2d);
    let ds_layout = cache.get_bind_group_layout(&pipelines.downsample_layout);
    for level in 1..ssr_view.copy.texture.mip_level_count() {
        let src_view = level_view(&ssr_view.copy, level - 1);
        let dst_view = level_view(&ssr_view.copy, level);
        let group = device.create_bind_group(
            "nvf_ssr_pbr_downsample_group",
            &ds_layout,
            &BindGroupEntries::sequential((&src_view, &pipelines.linear)),
        );
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_ssr_pbr_downsample"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &dst_view,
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

    // 2. Trace universal PBR reflections and composite into ViewTarget.
    let group = if samples > 1 {
        let Some(s0_samples) = buffer.textures.first().and_then(|t| t.multisampled.as_ref()) else {
            span.end(ctx.command_encoder());
            return;
        };
        device.create_bind_group(
            "nvf_ssr_pbr_group_msaa",
            &cache.get_bind_group_layout(&pipelines.multi_layout),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                &depth.texture.default_view,
                surface_0,
                surface_1,
                surface_2,
                &ssr_view.copy.default_view,
                &pipelines.linear,
                ssr_view.uniform.as_entire_binding(),
                &s0_samples.default_view,
            )),
        )
    } else {
        device.create_bind_group(
            "nvf_ssr_pbr_group",
            &cache.get_bind_group_layout(&pipelines.single_layout),
            &BindGroupEntries::sequential((
                view_binding.clone(),
                &depth.texture.default_view,
                surface_0,
                surface_1,
                surface_2,
                &ssr_view.copy.default_view,
                &pipelines.linear,
                ssr_view.uniform.as_entire_binding(),
            )),
        )
    };
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_ssr_pbr_trace"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
    pass.set_pipeline(trace_pipe);
    pass.set_bind_group(0, &group, &[offset.offset]);
    pass.draw(0..3, 0..1);
    drop(pass);

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_bytes_match_layout() {
        let bytes = uniform_bytes(SsrPbrTuning { enabled: true, ..default() }, 1, true, false);
        assert_eq!(bytes.len(), UNIFORM_BYTES);
        let max_r = f32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let fade_start = f32::from_le_bytes(bytes[16..20].try_into().unwrap());
        assert!((max_r - 0.55).abs() < 1e-6);
        assert!((fade_start - 0.40).abs() < 1e-6);
    }

    #[test]
    fn shader_composes_for_single_msaa_and_debug() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/surface_ssr_pbr", include_str!("../surface_ssr_pbr.wesl")),
            ("nvf_assets/surface_buffer", include_str!("../../../nvf-assets/src/surface_buffer.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../../nvf-assets/src/first_person_depth.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        for (multi, dbg) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut defs = Vec::new();
            if multi { defs.push(ShaderDefVal::from("MULTISAMPLED")); }
            if dbg { defs.push(ShaderDefVal::from("SSR_DEBUG")); }
            let wgsl = compose(&modules, "embedded://nvforever/surface_ssr_pbr.wesl", &defs);
            assert!(wgsl.contains("trace_pbr"), "multi={multi} dbg={dbg}");
            let module = wgpu::naga::front::wgsl::parse_str(&wgsl)
                .unwrap_or_else(|e| panic!("multi={multi} dbg={dbg}: {}", e.emit_to_string(&wgsl)));
            wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("multi={multi} dbg={dbg}: {e:?}"));
        }
    }
}
