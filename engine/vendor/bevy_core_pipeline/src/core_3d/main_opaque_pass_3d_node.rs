use crate::{
    core_3d::Opaque3d,
    skybox::{SkyboxBindGroup, SkyboxPipelineId},
};
use bevy_camera::{MainPassResolutionOverride, Viewport};
use bevy_ecs::prelude::*;
use bevy_log::error;
#[cfg(feature = "trace")]
use bevy_log::info_span;
use bevy_render::{
    camera::ExtractedCamera,
    diagnostic::RecordDiagnostics,
    render_phase::{TrackedRenderPass, ViewBinnedRenderPhases},
    render_resource::{
        Extent3d, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
        RenderPassDescriptor, StoreOp, TextureFormat, TextureView,
    },
    renderer::{RenderContext, ViewQuery},
    texture::CachedTexture,
    view::{ExtractedView, ViewDepthStencilTexture, ViewTarget, ViewUniformOffset},
};
use core::sync::atomic::{AtomicBool, Ordering};

use super::AlphaMask3d;

/// NVForever hook allowing GPU-driven outer-world opaque/alpha-mask draws to execute
/// directly inside `main_opaque_pass_3d`'s `RenderPass` (avoiding an extra
/// `finish_command_buffer` and full-screen render-pass load/store).
#[derive(Resource, Clone, Copy)]
pub struct NvfMainOpaqueHook {
    /// Runs on the shared `RenderContext` before opening `main_opaque_pass_3d` (no-op if
    /// `NvfPrepassHook::prepare` already culled `view_entity` this frame; runs cull for
    /// views without prepass such as reflection cameras).
    pub prepare: fn(world: &World, ctx: &mut RenderContext, view_entity: Entity),
    /// Records indirect draws inside `main_opaque_pass_3d` right after `alpha_mask_phase`
    /// and before `skybox_pipeline`.
    pub draw: for<'a> fn(
        world: &'a World,
        render_pass: &mut TrackedRenderPass<'a>,
        view_entity: Entity,
    ),
}

// NVForever surface buffer (#6151, engine/vendor/README.md "bevy_core_pipeline"): extra colour
// targets written by the main opaque pass of a view that has `NvfSurfaceBuffer`, with the view's
// sample count; on a multisampled view each is resolved to a single-sample texture.

/// How a multisampled target becomes the single-sample texture its readers bind: the one place
/// that chooses it, a target at a time. A single-sample view's target needs no resolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NvfSurfaceResolve {
    /// The pass's own attachment resolve (`resolve_target`): the average of a pixel's samples.
    /// Right for a colour; wrong for an encoded value (an octahedral normal, packed fields),
    /// which an average across an edge turns into a value no surface had. The samples are not
    /// stored.
    Average,
    /// Sample 0 of each pixel, one surface's value whole: for an encoded value. The pass stores
    /// the samples (no `resolve_target`) and nvforever (surface_buffer/resolve.rs) copies sample 0
    /// into the single-sample texture in a pass of its own right after the opaque pass, so the
    /// multisampled texture is also a texture binding.
    FirstSample,
}

/// One extra colour target of the surface buffer: its texture's label and format, and how it is
/// resolved on a multisampled view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvfSurfaceTarget {
    pub label: &'static str,
    pub format: TextureFormat,
    pub resolve: NvfSurfaceResolve,
}

/// The surface buffer's targets, at fragment locations 1, 2, ... in this order: the one list to
/// extend. bevy_pbr's mesh pipeline gives a pipeline with `MeshPipelineKey::NVF_SURFACE_BUFFER`
/// one colour target an entry (after the main one; the sample count is the pipeline's, the
/// view's), `forward_io.wesl`'s `FragmentOutput` has one `nvf_surface_<n>` member an entry under
/// the def `NVF_SURFACE_BUFFER` (nvforever surface_buffer.rs tests that the two agree) and
/// nvforever allocates the textures of an entry.
pub const NVF_SURFACE_BUFFER_TARGETS: &[NvfSurfaceTarget] = &[
    // The reflection pass's surface (nvf_assets surface_buffer.wesl has the encoding): the
    // world-space normal (octahedral, 10 + 10 bits), the perceptual roughness (10 bits) and a
    // 2-bit mark, 0 for "no data". Encoded, so sample 0 is kept.
    NvfSurfaceTarget {
        label: "nvf_surface_0",
        format: TextureFormat::Rgb10a2Unorm,
        resolve: NvfSurfaceResolve::FirstSample,
    },
    // Target 1: RGB = sqrt(W) cube reflection weight (0 when non-reflective); A = 8-bit material
    // flags (bit 0 = valid G-buffer data, bits 1..7 = skin/hair/eye/foliage/emissive/1p/terrain).
    // Sample 0 as well, so that a pixel's weight and flags are always the same surface's as its
    // normal and mark, at an edge too.
    NvfSurfaceTarget {
        label: "nvf_surface_1",
        format: TextureFormat::Rgba8Unorm,
        resolve: NvfSurfaceResolve::FirstSample,
    },
    // Target 2: RGB = approximate sRGB base/diffuse albedo (pow(linear, 1/2.2)); A = metallic.
    // Sample 0 to match target 0/1 at multisampled edges.
    NvfSurfaceTarget {
        label: "nvf_surface_2",
        format: TextureFormat::Rgba8Unorm,
        resolve: NvfSurfaceResolve::FirstSample,
    },
];

/// One target's textures.
#[derive(Clone)]
pub struct NvfSurfaceTexture {
    /// On a multisampled view, the attachment the pass draws into, with the view's sample count;
    /// `None` on a single-sample view.
    pub multisampled: Option<CachedTexture>,
    /// The single-sample texture readers bind: the attachment itself on a single-sample view, the
    /// resolve's result on a multisampled one.
    pub resolved: CachedTexture,
}

/// A view whose main opaque pass also writes the surface buffer. nvforever (surface_buffer.rs)
/// inserts it at extraction, so that `check_views_need_specialization` (bevy_pbr) gives the
/// view's mesh pipelines `MeshPipelineKey::NVF_SURFACE_BUFFER` the same frame, and fills
/// `textures` before the pass: one [`NvfSurfaceTexture`] an entry of
/// [`NVF_SURFACE_BUFFER_TARGETS`], in its order and format, the size of the view's main texture.
#[derive(Component, Clone, Default)]
pub struct NvfSurfaceBuffer {
    pub textures: Vec<NvfSurfaceTexture>,
}

impl NvfSurfaceBuffer {
    /// What a reader binds for target `index` of [`NVF_SURFACE_BUFFER_TARGETS`]: a single-sample
    /// texture view, whether the view is multisampled or not.
    pub fn reader_view(&self, index: usize) -> Option<&TextureView> {
        self.textures.get(index).map(|t| &t.resolved.default_view)
    }

    /// The pass's extra colour attachments, cleared to 0 ("no surface data"); or why they do not
    /// fit a main texture of `main_size` drawn with `samples` samples a pixel.
    pub fn attachments(
        &self,
        main_size: Extent3d,
        samples: u32,
    ) -> Result<Vec<Option<RenderPassColorAttachment<'_>>>, &'static str> {
        if self.textures.len() != NVF_SURFACE_BUFFER_TARGETS.len() {
            return Err("its textures are not prepared");
        }
        let fits = |texture: &CachedTexture, format: TextureFormat, count: u32| {
            texture.texture.size() == main_size
                && texture.texture.format() == format
                && texture.texture.sample_count() == count
        };
        for (texture, target) in self.textures.iter().zip(NVF_SURFACE_BUFFER_TARGETS) {
            let drawn = match (&texture.multisampled, samples) {
                (None, 1) => true,
                (Some(multisampled), n) if n > 1 => fits(multisampled, target.format, n),
                _ => false,
            };
            if !drawn || !fits(&texture.resolved, target.format, 1) {
                return Err("a texture's size, format or sample count is not the view's");
            }
        }
        let clear = LoadOp::Clear(Default::default());
        Ok(self
            .textures
            .iter()
            .zip(NVF_SURFACE_BUFFER_TARGETS)
            .map(|(texture, target)| {
                Some(match (&texture.multisampled, target.resolve) {
                    (None, _) => RenderPassColorAttachment {
                        view: &texture.resolved.default_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations { load: clear, store: StoreOp::Store },
                    },
                    (Some(multisampled), NvfSurfaceResolve::Average) => RenderPassColorAttachment {
                        view: &multisampled.default_view,
                        depth_slice: None,
                        resolve_target: Some(&texture.resolved.default_view),
                        ops: Operations { load: clear, store: StoreOp::Discard },
                    },
                    (Some(multisampled), NvfSurfaceResolve::FirstSample) => RenderPassColorAttachment {
                        view: &multisampled.default_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations { load: clear, store: StoreOp::Store },
                    },
                })
            })
            .collect())
    }
}

/// Whether the opaque pass has said once that a view's surface buffer did not fit.
static NVF_SURFACE_BUFFER_MISFIT_SAID: AtomicBool = AtomicBool::new(false);
/// Whether it has said once that it left a skybox out (its pipeline has one target).
static NVF_SURFACE_BUFFER_SKYBOX_SAID: AtomicBool = AtomicBool::new(false);

pub fn main_opaque_pass_3d(
    world: &World,
    view: ViewQuery<(
        &ExtractedCamera,
        &ExtractedView,
        &ViewTarget,
        &ViewDepthStencilTexture,
        Option<&SkyboxPipelineId>,
        Option<&SkyboxBindGroup>,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
        // NVForever surface buffer.
        Option<&NvfSurfaceBuffer>,
    )>,
    opaque_phases: Res<ViewBinnedRenderPhases<Opaque3d>>,
    alpha_mask_phases: Res<ViewBinnedRenderPhases<AlphaMask3d>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let _nvf_opaque_span = bevy_log::info_span!("rgraph::MainOpaque").entered();
    let view_entity = view.entity();

    let (
        camera,
        extracted_view,
        target,
        depth,
        skybox_pipeline,
        skybox_bind_group,
        view_uniform_offset,
        resolution_override,
        nvf_surface_buffer,
    ) = view.into_inner();

    let (Some(opaque_phase), Some(alpha_mask_phase)) = (
        opaque_phases.get(&extracted_view.retained_view_entity),
        alpha_mask_phases.get(&extracted_view.retained_view_entity),
    ) else {
        return;
    };

    #[cfg(feature = "trace")]
    let _main_opaque_pass_3d_span = info_span!("main_opaque_pass_3d").entered();

    let nvf_hook = world.get_resource::<NvfMainOpaqueHook>().copied();
    if let Some(hook) = nvf_hook {
        (hook.prepare)(world, &mut ctx, view_entity);
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();

    // NVForever surface buffer: its targets after the main one. The view's opaque pipelines
    // name them (the key bit comes from the same component), so a view whose buffer does not
    // fit this frame draws no phase rather than a pass its pipelines do not match.
    let nvf_surface = nvf_surface_buffer.map(|buffer| {
        buffer.attachments(
            target.main_texture().size(),
            target.sampled_main_texture().map_or(1, |t| t.sample_count()),
        )
    });
    let nvf_surface_misfit = match &nvf_surface {
        Some(Err(why)) => {
            if !NVF_SURFACE_BUFFER_MISFIT_SAID.swap(true, Ordering::Relaxed) {
                error!("surface buffer: a view's opaque pass drew nothing this frame: {why}");
            }
            true
        }
        _ => false,
    };
    let mut color_attachments = vec![Some(target.get_color_attachment())];
    if let Some(Ok(extra)) = nvf_surface {
        color_attachments.extend(extra);
    }
    let nvf_surface_attached = color_attachments.len() > 1;
    let depth_stencil_attachment = Some(depth.get_attachment(StoreOp::Store));

    let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("main_opaque_pass_3d"),
        color_attachments: &color_attachments,
        depth_stencil_attachment,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let pass_span = diagnostics.pass_span(&mut render_pass, "main_opaque_pass_3d");

    if let Some(viewport) =
        Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution_override)
    {
        render_pass.set_camera_viewport(&viewport);
    }

    if !opaque_phase.is_empty() && !nvf_surface_misfit {
        #[cfg(feature = "trace")]
        let _opaque_main_pass_3d_span = info_span!("opaque_main_pass_3d").entered();
        if let Err(err) = opaque_phase.render(&mut render_pass, world, view_entity) {
            error!("Error encountered while rendering the opaque phase {err:?}");
        }
    }

    if !alpha_mask_phase.is_empty() && !nvf_surface_misfit {
        #[cfg(feature = "trace")]
        let _alpha_mask_main_pass_3d_span = info_span!("alpha_mask_main_pass_3d").entered();
        if let Err(err) = alpha_mask_phase.render(&mut render_pass, world, view_entity) {
            error!("Error encountered while rendering the alpha mask phase {err:?}");
        }
    }

    if !nvf_surface_misfit
        && let Some(hook) = nvf_hook
    {
        (hook.draw)(world, &mut render_pass, view_entity);
    }

    // NVForever surface buffer: the skybox pipeline has the main target alone; NVForever draws
    // no Bevy skybox, so with the buffer's targets attached it is left out, said once.
    if nvf_surface_attached
        && skybox_pipeline.is_some()
        && !NVF_SURFACE_BUFFER_SKYBOX_SAID.swap(true, Ordering::Relaxed)
    {
        error!("surface buffer: a view's Bevy skybox is not drawn while the buffer is attached");
    }
    if let (Some(skybox_pipeline), Some(SkyboxBindGroup(skybox_bind_group))) =
        (skybox_pipeline, skybox_bind_group)
        && !nvf_surface_attached
        && let Some(pipeline) = pipeline_cache.get_render_pipeline(skybox_pipeline.0)
    {
        render_pass.set_render_pipeline(pipeline);
        render_pass.set_bind_group(
            0,
            &skybox_bind_group.0,
            &[view_uniform_offset.offset, skybox_bind_group.1],
        );
        render_pass.draw(0..3, 0..1);
    }

    pass_span.end(&mut render_pass);
}
