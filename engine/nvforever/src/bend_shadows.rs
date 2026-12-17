//! Bend Studio wave-parallel screen-space shadows for the outdoor sun.
//!
//! Runs a compute pass between `Core3dSystems::Prepass` and `Core3dSystems::MainPass` reading
//! the view's reverse-Z depth prepass (single-sampled or MSAA sample 0) and writing a
//! full-resolution `Rgba8Unorm` shadow mask bound at mesh view binding 53
//! (`NvfBendShadowsBindings`). The patched `apply_pbr_lighting` multiplies the outdoor sun's
//! shadow factor by `.r` (skipping squeezed first-person shapes).
//!
//! Algorithm: Bend Studio Screen Space Shadows (Copyright 2023 Sony Interactive Entertainment,
//! Apache-2.0). Defaults match Vegas Shaders' Bottled Shaders port (`sample_count_multiplier = 1`,
//! `surface_thickness = 0.02`, `bilinear_threshold = 0.02`, `shadow_contrast = 1.0`).

use std::sync::atomic::{AtomicU8, Ordering};

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::pbr::NvfBendShadowsBindings;
use bevy::prelude::*;
use bevy::render::camera::{ExtractedCamera, TemporalJitter};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{
    texture_depth_2d, texture_depth_2d_multisampled, texture_storage_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor,
    BufferUsages, CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor,
    Extent3d, LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    ShaderStages, StorageTextureAccess, StoreOp, TextureDescriptor, TextureDimension,
    TextureFormat, TextureUsages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, FallbackImage, TextureCache};
use bevy::render::view::ExtractedView;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderDefVal};

use crate::fly::FlyCam;
use crate::graphics::Graphics;
use crate::sky::{SkyState, Sun};

pub mod dispatch;
pub mod hook;

pub(crate) use hook::hook_patched;

const COMPUTE_SHADER: Handle<Shader> = uuid_handle!("4a6d8e3f-9b2c-4c11-8f5e-21b3a07e94c2");
const LIGHTING_SHADER: Handle<Shader> = uuid_handle!("7c91b4e2-3d58-4a80-b6f2-95e1d40c7a63");

const MASK_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
/// WebGPU guaranteed `min_uniform_buffer_offset_alignment`.
const UNIFORM_STRIDE: usize = 256;
const UNIFORM_BUFFER_SIZE: u64 = (UNIFORM_STRIDE * dispatch::MAX_DISPATCHES) as u64;

/// Default tuning matching Vegas Shaders' Bottled Shaders defaults.
pub const DEFAULT_SAMPLE_MULTIPLIER: u32 = 1;
pub const DEFAULT_SURFACE_THICKNESS: f32 = 0.02;
pub const DEFAULT_BILINEAR_THRESHOLD: f32 = 0.02;
pub const DEFAULT_SHADOW_CONTRAST: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookState {
    Pending,
    Installed,
    Failed,
}

static HOOK_STATE: AtomicU8 = AtomicU8::new(0);

pub(crate) fn set_hook_state(state: HookState) {
    HOOK_STATE.store(
        match state {
            HookState::Pending => 0,
            HookState::Installed => 1,
            HookState::Failed => 2,
        },
        Ordering::Relaxed,
    );
}

pub(crate) fn hook_state() -> HookState {
    match HOOK_STATE.load(Ordering::Relaxed) {
        0 => HookState::Pending,
        1 => HookState::Installed,
        _ => HookState::Failed,
    }
}

/// Live tuning parameters for Bend SSS (overridable via `NVF_PLAY_DEBUG_BEND_*` env vars
/// at startup and adjustable live via the shader overlay).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct BendTuning {
    pub sample_multiplier: u32,
    pub surface_thickness: f32,
    pub bilinear_threshold: f32,
    pub shadow_contrast: f32,
    pub debug_view: bool,
}

impl Default for BendTuning {
    fn default() -> Self {
        Self {
            sample_multiplier: DEFAULT_SAMPLE_MULTIPLIER,
            surface_thickness: DEFAULT_SURFACE_THICKNESS,
            bilinear_threshold: DEFAULT_BILINEAR_THRESHOLD,
            shadow_contrast: DEFAULT_SHADOW_CONTRAST,
            debug_view: false,
        }
    }
}

impl BendTuning {
    pub fn from_env() -> Self {
        let sample_multiplier = std::env::var("NVF_PLAY_DEBUG_BEND_SAMPLES")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .map(|v| v.clamp(1, 4))
            .unwrap_or(DEFAULT_SAMPLE_MULTIPLIER);
        let surface_thickness = std::env::var("NVF_PLAY_DEBUG_BEND_THICKNESS")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|v| v.clamp(0.005, 0.05))
            .unwrap_or(DEFAULT_SURFACE_THICKNESS);
        let bilinear_threshold = std::env::var("NVF_PLAY_DEBUG_BEND_BILINEAR")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|v| v.clamp(0.02, 1.0))
            .unwrap_or(DEFAULT_BILINEAR_THRESHOLD);
        let shadow_contrast = std::env::var("NVF_PLAY_DEBUG_BEND_CONTRAST")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|v| v.clamp(0.0, 4.0))
            .unwrap_or(DEFAULT_SHADOW_CONTRAST);
        let debug_view = std::env::var("NVF_PLAY_DEBUG_BEND_SHADOWS")
            .ok()
            .is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"));
        if debug_view {
            info!("bend screen-space shadows: NVF_PLAY_DEBUG_BEND_SHADOWS=1 (raw mask debug view)");
        }
        Self { sample_multiplier, surface_thickness, bilinear_threshold, shadow_contrast, debug_view }
    }
}

/// Extracted outdoor sun state for the render world.
#[derive(Resource, Clone, Copy, Debug, Default)]
struct ExtractedBendSun {
    /// Unit world-space vector toward the outdoor sun (or moon), when outdoors & shining.
    to_sun: Option<Vec3>,
}

/// Marker on the render-world camera entity when Bend screen-space shadows are active.
#[derive(Component)]
struct BendShadowsActive;

/// Per-view GPU resources for the Bend screen-space shadow compute pass.
#[derive(Component)]
struct BendShadowsView {
    mask: CachedTexture,
    /// Active render rect inside `mask` (matches `MainPassResolutionOverride` under upscalers).
    render_size: UVec2,
    uniform_buffer: Buffer,
    multisampled: bool,
}

#[derive(Resource)]
struct BendShadowsPipelines {
    layouts: [BindGroupLayoutDescriptor; 2],
    pipelines: [CachedComputePipelineId; 2],
}

fn init_pipelines(mut commands: Commands, cache: Res<PipelineCache>) {
    let make_layout = |multi: bool| {
        let depth_entry = if multi {
            texture_depth_2d_multisampled()
        } else {
            texture_depth_2d()
        };
        BindGroupLayoutDescriptor::new(
            if multi { "bend_shadows_layout_msaa" } else { "bend_shadows_layout" },
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    depth_entry,
                    texture_storage_2d(MASK_FORMAT, StorageTextureAccess::WriteOnly),
                    uniform_buffer_sized(true, core::num::NonZeroU64::new(80)),
                ),
            ),
        )
    };
    let layouts = [make_layout(false), make_layout(true)];
    let make_pipeline = |multi: bool, layout: &BindGroupLayoutDescriptor| {
        let defs = if multi { vec![ShaderDefVal::from("MULTISAMPLED")] } else { Vec::new() };
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(if multi { "bend_shadows_compute_msaa".into() } else { "bend_shadows_compute".into() }),
            layout: vec![layout.clone()],
            shader: COMPUTE_SHADER.clone(),
            shader_defs: defs,
            entry_point: Some("raymarch".into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        })
    };
    let pipelines = [make_pipeline(false, &layouts[0]), make_pipeline(true, &layouts[1])];
    commands.insert_resource(BendShadowsPipelines { layouts, pipelines });
}

#[allow(clippy::type_complexity)]
fn extract_bend_shadows(
    mut commands: Commands,
    world_res: Extract<(
        Option<Res<Graphics>>,
        Option<Res<BendTuning>>,
        Option<Res<SkyState>>,
        Option<Res<crate::world::Streamer>>,
    )>,
    suns: Extract<Query<(&DirectionalLight, &GlobalTransform), With<Sun>>>,
    cams: Extract<Query<RenderEntity, With<FlyCam>>>,
    bound: Query<Entity, With<NvfBendShadowsBindings>>,
    fallback: Res<FallbackImage>,
) {
    let (graphics, tuning, sky, streamer) = &*world_res;
    commands.insert_resource(tuning.as_deref().copied().unwrap_or_default());
    let enabled = hook_state() == HookState::Installed && graphics.as_ref().is_some_and(|g| g.screen_space_shadows);
    let outdoors = sky.is_some() && !crate::sky::indoors(streamer.as_deref(), sky.as_deref());
    let to_sun = if enabled && outdoors {
        suns.iter()
            .next()
            .filter(|(light, _)| light.illuminance > 0.0)
            .map(|(_, gt)| gt.back().as_vec3().normalize_or(Vec3::Y))
            .filter(|dir| dir.y > 0.02)
    } else {
        None
    };

    commands.insert_resource(ExtractedBendSun { to_sun });

    if !enabled {
        for entity in &bound {
            commands.entity(entity).remove::<(NvfBendShadowsBindings, BendShadowsActive, BendShadowsView)>();
        }
        return;
    }

    for render_entity in &cams {
        commands.entity(render_entity).insert(BendShadowsActive);
        if bound.get(render_entity).is_err() {
            // White fallback until `prepare` supplies the view's own mask texture.
            commands.entity(render_entity).insert(NvfBendShadowsBindings { texture: fallback.d2.texture_view.clone() });
        }
    }
}

#[allow(clippy::type_complexity)]
fn prepare_bend_shadows(
    mut commands: Commands,
    mut textures: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    fallback: Res<FallbackImage>,
    mut views: Query<
        (
            Entity,
            &ExtractedView,
            &Msaa,
            Option<&ExtractedCamera>,
            Option<&MainPassResolutionOverride>,
            Option<&BendShadowsView>,
            &mut NvfBendShadowsBindings,
        ),
        With<BendShadowsActive>,
    >,
) {
    for (entity, view, msaa, camera, res_override, existing, mut bindings) in &mut views {
        let tex_size = camera
            .and_then(|c| c.physical_target_size)
            .unwrap_or_else(|| UVec2::new(view.viewport.z.max(1), view.viewport.w.max(1)));
        if tex_size.x == 0 || tex_size.y == 0 {
            bindings.texture = fallback.d2.texture_view.clone();
            continue;
        }
        let render_size = res_override
            .map(|r| UVec2::new(r.0.x.min(tex_size.x).max(1), r.0.y.min(tex_size.y).max(1)))
            .unwrap_or(tex_size);

        let mask = textures.get(
            &device,
            TextureDescriptor {
                label: Some("nvf_bend_shadows_mask"),
                size: Extent3d { width: tex_size.x, height: tex_size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: MASK_FORMAT,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            },
        );
        bindings.texture = mask.default_view.clone();

        let uniform_buffer = match existing {
            Some(old) => old.uniform_buffer.clone(),
            None => device.create_buffer(&BufferDescriptor {
                label: Some("nvf_bend_shadows_uniforms"),
                size: UNIFORM_BUFFER_SIZE,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };

        commands.entity(entity).insert(BendShadowsView {
            mask,
            render_size,
            uniform_buffer,
            multisampled: msaa.samples() > 1,
        });
    }
}

fn clear_mask(ctx: &mut RenderContext, mask: &CachedTexture, debug_view: bool) {
    let pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_bend_shadows_clear"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &mask.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(wgpu::Color {
                    r: 1.0,
                    g: if debug_view { 1.0 } else { 0.0 },
                    b: 0.0,
                    a: 1.0,
                }),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    drop(pass);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BendParamsRaw {
    light_coordinate: [f32; 4],
    wave_offset: [i32; 2],
    size: [i32; 2],
    depth_params: [f32; 4],
    shadow_params: [f32; 4],
    counts: [u32; 4],
}

fn pack_params(raw: &BendParamsRaw) -> [u8; 80] {
    let mut out = [0u8; 80];
    for (i, v) in raw.light_coordinate.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out[16..20].copy_from_slice(&raw.wave_offset[0].to_le_bytes());
    out[20..24].copy_from_slice(&raw.wave_offset[1].to_le_bytes());
    out[24..28].copy_from_slice(&raw.size[0].to_le_bytes());
    out[28..32].copy_from_slice(&raw.size[1].to_le_bytes());
    for (i, v) in raw.depth_params.iter().enumerate() {
        let o = 32 + i * 4;
        out[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in raw.shadow_params.iter().enumerate() {
        let o = 48 + i * 4;
        out[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in raw.counts.iter().enumerate() {
        let o = 64 + i * 4;
        out[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[allow(clippy::too_many_arguments)]
fn bend_shadows_pass(
    view: ViewQuery<(
        &ExtractedView,
        &BendShadowsView,
        Option<&TemporalJitter>,
        Option<&ViewPrepassTextures>,
    )>,
    sun: Res<ExtractedBendSun>,
    tuning: Res<BendTuning>,
    pipelines: Res<BendShadowsPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
    mut logged: Local<bool>,
    mut bg_cache: Local<Option<((usize, bevy::render::render_resource::TextureViewId, bevy::render::render_resource::TextureViewId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup)>>,
) {
    let (extracted_view, bend, jitter, prepass) = view.into_inner();
    let cfg = *tuning;
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_bend_shadows");

    // Always clear to lit (1.0) first: sky pixels early-out in compute, and indoors or while
    // pipelines compile the main pass reads neutral 1.0.
    clear_mask(&mut ctx, &bend.mask, cfg.debug_view);

    let Some(to_sun) = sun.to_sun else {
        span.end(ctx.command_encoder());
        return;
    };
    let Some(prepass) = prepass else {
        span.end(ctx.command_encoder());
        return;
    };
    let Some(depth_tex) = prepass.depth.as_ref() else {
        span.end(ctx.command_encoder());
        return;
    };
    let depth_multi = depth_tex.texture.texture.sample_count() > 1;
    if depth_multi != bend.multisampled {
        span.end(ctx.command_encoder());
        return;
    }
    let Some(depth_view) = prepass.depth_only_view() else {
        span.end(ctx.command_encoder());
        return;
    };
    let idx = depth_multi as usize;
    let Some(pipeline) = cache.get_compute_pipeline(pipelines.pipelines[idx]) else {
        span.end(ctx.command_encoder());
        return;
    };

    // Match `prepare_view_uniforms` clip_from_world (including temporal jitter when active).
    let mut clip_from_view = extracted_view.clip_from_view;
    if let Some(jitter) = jitter {
        jitter.jitter_projection(&mut clip_from_view, bend.render_size.as_vec2());
    }
    let view_from_world = extracted_view.world_from_view.to_matrix().inverse();
    let clip_from_world = if jitter.is_some() {
        clip_from_view * view_from_world
    } else {
        extracted_view.clip_from_world.unwrap_or_else(|| clip_from_view * view_from_world)
    };

    let clip = clip_from_world * to_sun.extend(0.0);
    if !clip.is_finite() {
        span.end(ctx.command_encoder());
        return;
    }

    let size = [bend.render_size.x as i32, bend.render_size.y as i32];
    let list = dispatch::build_dispatch_list(
        [clip.x, clip.y, clip.z, clip.w],
        size,
        [0, 0],
        size,
        false,
    );
    if list.count == 0 {
        span.end(ctx.command_encoder());
        return;
    }

    let sample_count = dispatch::scaled_sample_count(bend.render_size.x, bend.render_size.y, cfg.sample_multiplier);
    let read_count = dispatch::read_count_for(sample_count);
    let horizon_fade = smoothstep(0.02, 0.08, to_sun.y);

    let mut staging = [0u8; UNIFORM_STRIDE * dispatch::MAX_DISPATCHES];
    for (i, dd) in list.slice().iter().enumerate() {
        let raw = BendParamsRaw {
            light_coordinate: list.light_coordinate,
            wave_offset: dd.wave_offset,
            size,
            depth_params: [0.0, 1.0, cfg.surface_thickness, cfg.bilinear_threshold],
            shadow_params: [cfg.shadow_contrast, if cfg.debug_view { 1.0 } else { 0.0 }, horizon_fade, 0.0],
            counts: [sample_count, read_count, 0, 0],
        };
        let bytes = pack_params(&raw);
        let offset = i * UNIFORM_STRIDE;
        staging[offset..offset + bytes.len()].copy_from_slice(&bytes);
    }
    queue.write_buffer(&bend.uniform_buffer, 0, &staging[..list.count * UNIFORM_STRIDE]);

    let bg_key = (idx, depth_view.id(), bend.mask.default_view.id(), bend.uniform_buffer.id());
    let bind_group = match bg_cache.as_ref() {
        Some((k, bg)) if *k == bg_key => bg,
        _ => {
            let layout = cache.get_bind_group_layout(&pipelines.layouts[idx]);
            let bg = device.create_bind_group(
                "nvf_bend_shadows_bg",
                &layout,
                &BindGroupEntries::sequential((
                    depth_view,
                    &bend.mask.default_view,
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &bend.uniform_buffer,
                        offset: 0,
                        size: core::num::NonZeroU64::new(80),
                    }),
                )),
            );
            &bg_cache.insert((bg_key, bg)).1
        }
    };

    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
        label: Some("nvf_bend_shadows"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    for (i, dd) in list.slice().iter().enumerate() {
        pass.set_bind_group(0, bind_group, &[(i * UNIFORM_STRIDE) as u32]);
        pass.dispatch_workgroups(dd.wave_count[0], dd.wave_count[1], dd.wave_count[2]);
    }
    drop(pass);

    if !*logged {
        *logged = true;
        info!(
            "bend screen-space shadows: active ({} dispatches, {}x{}, {} samples, msaa={}, light=({:.1}, {:.1}, z={:.4}, w={:+.0}))",
            list.count,
            bend.render_size.x,
            bend.render_size.y,
            sample_count,
            depth_multi,
            list.light_coordinate[0],
            list.light_coordinate[1],
            list.light_coordinate[2],
            list.light_coordinate[3],
        );
    }

    span.end(ctx.command_encoder());
}

pub struct BendShadowsPlugin;

impl Plugin for BendShadowsPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            COMPUTE_SHADER,
            "bend_shadows_compute.wesl",
            |s, _| Shader::from_wesl(s, "embedded://nvforever/bend_shadows_compute.wesl")
        );
        load_internal_asset!(
            app,
            LIGHTING_SHADER,
            "bend_shadows_lighting.wesl",
            |s, _| Shader::from_wesl(s, "embedded://nvforever/bend_shadows_lighting.wesl")
        );

        app.insert_resource(BendTuning::from_env());

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<ExtractedBendSun>()
            .init_resource::<BendTuning>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(ExtractSchedule, extract_bend_shadows)
            .add_systems(Render, prepare_bend_shadows.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                bend_shadows_pass
                    .after(Core3dSystems::Prepass)
                    .before(Core3dSystems::MainPass),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::unix_lines;

    fn vendored_pbr_functions() -> String {
        let path = format!("{}/../vendor/bevy_pbr/src/render/pbr_functions.wesl", env!("CARGO_MANIFEST_DIR"));
        unix_lines(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
    }

    #[test]
    fn hook_applies_to_display_and_physical_lighting() {
        let src = vendored_pbr_functions();

        let display = crate::lights::display_patched(&src).expect("display patch");
        let display = crate::sun_visibility::hook_patched(&display).expect("sun visibility hook");
        let display = crate::ssao_lighting::hook_patched(&display).expect("ao hook");
        let display_bend = hook_patched(&display, false).expect("bend hook on display");
        assert!(display_bend.contains("nvf_bend_shadow(in.frag_coord.xy)"));
        assert!(display_bend.contains("nvf_bend_debug_texel"));

        let physical = crate::lights::physical_patched(&src).expect("physical patch");
        let physical = crate::sun_visibility::hook_patched(&physical).expect("sun visibility hook");
        let physical = crate::ssao_lighting::physical_hook_patched(&physical).expect("physical ao hook");
        let physical_bend = hook_patched(&physical, true).expect("bend hook on physical");
        assert!(physical_bend.contains("nvf_bend_shadow(in.frag_coord.xy)"));
        assert!(physical_bend.contains("@if(NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS)"));
    }
}
