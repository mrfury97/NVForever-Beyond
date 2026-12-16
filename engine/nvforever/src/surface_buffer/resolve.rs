//! The surface buffer's first-sample resolve (#6151, slice S2; docs/design/graphics-enhanced.md
//! §3.28) [design]. On a multisampled view the main opaque pass stores the samples of a target
//! whose resolve is `NvfSurfaceResolve::FirstSample` (vendored bevy_core_pipeline
//! main_opaque_pass_3d_node.rs) and this pass, right after it and before the transmissive pass,
//! copies sample 0 of each pixel into the single-sample texture readers bind
//! (`NvfSurfaceBuffer::reader_view`), a full-screen triangle a target
//! (surface_buffer_resolve.wesl). Sample 0, not an average: the targets hold an encoded normal,
//! a mark and the weight that goes with them, and a pixel's values must stay one surface's (an
//! average across an edge is a value no surface had). A single-sample view's targets are drawn
//! as they are read and take no pass.

use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, NvfSurfaceBuffer, NvfSurfaceResolve, NVF_SURFACE_BUFFER_TARGETS};
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::app::SubApp;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::texture_2d_multisampled;
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState,
    LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, StoreOp,
    TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::RenderStartup;

/// The resolve's layout (the multisampled texture) and one pipeline a format of the targets
/// that keep sample 0.
#[derive(Resource)]
pub(super) struct ResolvePipelines {
    layout: BindGroupLayoutDescriptor,
    pipelines: Vec<(TextureFormat, CachedRenderPipelineId)>,
}

/// The formats of the targets that keep sample 0, each once, in the list's order.
pub(crate) fn first_sample_formats() -> Vec<TextureFormat> {
    let mut formats: Vec<TextureFormat> = Vec::new();
    for target in NVF_SURFACE_BUFFER_TARGETS.iter().filter(|t| t.resolve == NvfSurfaceResolve::FirstSample) {
        if !formats.contains(&target.format) {
            formats.push(target.format);
        }
    }
    formats
}

/// The pass in the render app: after the main opaque pass, before the transmissive pass (which
/// might one day read the buffer) and before the developer view's count.
pub(super) fn build(render_app: &mut SubApp) {
    render_app.add_systems(RenderStartup, init).add_systems(
        Core3d,
        first_sample_resolve
            .in_set(Core3dSystems::MainPass)
            .after(main_opaque_pass_3d)
            .before(bevy::pbr::main_transmissive_pass_3d),
    );
}

fn init(mut commands: Commands, cache: Res<PipelineCache>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_resolve_layout",
        &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, texture_2d_multisampled(TextureSampleType::Float { filterable: false })),
    );
    let shader = assets.load("embedded://nvforever/surface_buffer_resolve.wesl");
    let pipelines = first_sample_formats()
        .into_iter()
        .map(|format| {
            let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("nvf_surface_resolve_{format:?}").into()),
                layout: vec![layout.clone()],
                vertex: fullscreen.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    entry_point: Some("resolve".into()),
                    targets: vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })],
                    ..default()
                }),
                ..default()
            });
            (format, id)
        })
        .collect();
    commands.insert_resource(ResolvePipelines { layout, pipelines });
}

/// Sample 0 of each multisampled `FirstSample` target into its single-sample texture. A frame
/// whose pipeline is not compiled yet leaves the readers' texture as it was (cleared to "no
/// data" when it was made). Nothing, not even the timing span, on a single-sample view, and
/// nothing on a frame whose opaque pass left the buffer out because its textures did not fit
/// the view (the same test as the pass's, `NvfSurfaceBuffer::attachments`: the samples were not
/// drawn this frame, and the readers keep the texture as it was).
pub(super) fn first_sample_resolve(
    view: ViewQuery<(&NvfSurfaceBuffer, &ViewTarget)>,
    pipelines: Res<ResolvePipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (buffer, target) = view.into_inner();
    if buffer.textures.iter().all(|t| t.multisampled.is_none()) {
        return;
    }
    if buffer.attachments(target.main_texture().size(), target.sampled_main_texture().map_or(1, |t| t.sample_count())).is_err() {
        return;
    }
    let layout = cache.get_bind_group_layout(&pipelines.layout);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_surface_resolve");
    for (texture, target) in buffer.textures.iter().zip(NVF_SURFACE_BUFFER_TARGETS) {
        let Some(multisampled) = texture.multisampled.as_ref() else { continue };
        if target.resolve != NvfSurfaceResolve::FirstSample || multisampled.texture.size() != texture.resolved.texture.size() {
            continue;
        }
        let Some(pipeline) = pipelines.pipelines.iter().find(|(format, _)| *format == target.format).and_then(|(_, id)| cache.get_render_pipeline(*id)) else {
            continue;
        };
        let group = device.create_bind_group("nvf_surface_resolve_group", &layout, &BindGroupEntries::single(&multisampled.default_view));
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_surface_resolve"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &texture.resolved.default_view,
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
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both targets keep sample 0, so the pass has a pipeline for each of their two formats.
    #[test]
    fn one_pipeline_a_first_sample_format() {
        assert_eq!(first_sample_formats(), vec![TextureFormat::Rgb10a2Unorm, TextureFormat::Rgba8Unorm]);
    }

    /// The shader reads sample 0 by its pixel and writes it whole.
    #[test]
    fn the_shader_keeps_sample_0() {
        let shader = include_str!("../surface_buffer_resolve.wesl");
        assert!(shader.contains("texture_multisampled_2d<f32>"));
        assert!(shader.contains("textureLoad(samples, vec2<i32>(position.xy), 0)"));
    }
}
