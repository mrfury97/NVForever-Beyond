//! AAA Physically Based Depth of Field (`pbr_dof`): ported from Vegas Shaders'
//! `DepthOfFieldPbr` compute + GPU-driven indirect HDR bokeh scatter + YCoCg temporal pipeline.
//!
//! Passes in `Core3dSystems::PostProcess` (after TAA/FXAA/SMAA/Shafts, before `post_pass` and
//! `imagespace::blur_pass`, running in linear space on [`ViewTarget`]):
//! 0. `focus` (`pbr_dof_focus.wesl`): 64-tap Vogel disk world autofocus, deadband hysteresis,
//!    indirect draw argument reset.
//! 1. `prefilter` (`pbr_dof_prefilter.wesl`): half-res Karis HDR prefilter, signed thin-lens CoC,
//!    2x2 quad highlight extraction into `SpriteBuf` + energy-conserving subtraction.
//! 2. `tile` (`pbr_dof_tile.wesl`): 8x8 half-res tile classification + separable H/V dilation.
//! 3. `scatter` (`pbr_dof_scatter.wesl`): GPU-driven `draw_indirect` additive analytical bokeh
//!    sprites (polygonal blades, cat's-eye pupil clipping, LoCA, diffraction spikes).
//! 4. `gather` (`pbr_dof_gather.wesl`): tile-classified separated near & far bokeh gather.
//! 5. `temporal` (`pbr_dof_temporal.wesl`): 3x3 CoC-aware tent flood-fill + clipped-matrix
//!    reprojected YCoCg variance-clamped temporal accumulation.
//! 6. `combine` (`pbr_dof_combine.wesl`): full-res hybrid composite with sharp Pip-Boy &
//!    ADS/weapon viewmodel protection, optical vignetting, and 12 debug views.

use crate::fly::FlyCam;
use bevy::asset::{embedded_asset, load_internal_asset, uuid_handle};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::math::{DMat4, DVec3};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::TemporalJitter;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer, storage_buffer_read_only, storage_buffer_read_only_sized,
    storage_buffer_sized, texture_2d, texture_depth_2d, texture_depth_2d_multisampled,
    texture_storage_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent,
    BlendFactor, BlendOperation, BlendState, Buffer, BufferDescriptor, BufferUsages,
    CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, FilterMode, FragmentState, LoadOp,
    Operations, PipelineCache, PrimitiveState, PrimitiveTopology, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, ShaderType, StorageTextureAccess, StoreOp, Texture,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, UniformBuffer, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa, ViewTarget};
use bevy::render::{Extract, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderDefVal};

const COMMON_SHADER: Handle<Shader> = uuid_handle!("6e24c381-9f2a-4b4e-8f75-3c1f12d4a902");

const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const MAX_SPRITES_CAP: usize = 16_384;
const SPRITE_STRIDE_BYTES: u64 = 48;
const FOCUS_BUF_BYTES: u64 = 32;
const INDIRECT_BUF_BYTES: u64 = 16;
const CUT_DISTANCE: f64 = 400.0;
const UNITS_PER_METER: f32 = 70.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PbrDofQuality {
    Performance = 0,
    High = 1,
    Cinematic = 2,
}

impl PbrDofQuality {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Performance,
            2 => Self::Cinematic,
            _ => Self::High,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Performance => "Performance (19 taps)",
            Self::High => "High (37 taps + Scatter)",
            Self::Cinematic => "Cinematic (91 taps + Scatter)",
        }
    }
}

/// Live tuning parameters for AAA Modern PBR Depth of Field, driven from `ShaderOverlayState`.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PbrDofTuning {
    pub enabled: bool,
    pub quality: u32,
    pub aperture: f32,
    pub focal_length: f32,
    pub sensor_size: f32,
    pub crop_factor: f32,
    pub lens_breathing: f32,
    pub max_blur: f32,
    pub near_blur: f32,
    pub far_blur: f32,
    pub manual_focus: f32,
    pub focus_speed: f32,
    pub focus_deadband: f32,
    pub bokeh_blades: u32,
    pub blade_curvature: f32,
    pub aperture_rotation: f32,
    pub anamorphic_squeeze: f32,
    pub cat_eye: f32,
    pub pupil_clipping: f32,
    pub optical_vignetting: f32,
    pub bokeh_distortion: f32,
    pub spherical_aberration: f32,
    pub chromatic_aberration: f32,
    pub onion_ring: f32,
    pub bokeh_highlight: f32,
    pub scatter_enabled: bool,
    pub scatter_threshold: f32,
    pub scatter_intensity: f32,
    pub scatter_max_sprites: u32,
    pub diffraction: f32,
    pub temporal_stability: f32,
    pub weapon_blur: f32,
    pub ads_aperture_scale: f32,
    pub ads_weapon_blur: f32,
    pub ads_clear_radius: f32,
    pub pipboy_blur: f32,
    pub pipboy_focus: f32,
    pub dialogue_aperture: f32,
    pub distant_blur: bool,
    pub distant_blur_start: f32,
    pub distant_blur_end: f32,
    pub distant_blur_strength: f32,
    pub debug_view: u32,
}

impl Default for PbrDofTuning {
    fn default() -> Self {
        Self {
            enabled: false,
            quality: 1,
            aperture: 2.8,
            focal_length: 50.0,
            sensor_size: 36.0,
            crop_factor: 1.0,
            lens_breathing: 0.15,
            max_blur: 16.0,
            near_blur: 0.65,
            far_blur: 1.0,
            manual_focus: 0.0,
            focus_speed: 0.35,
            focus_deadband: 0.015,
            bokeh_blades: 6,
            blade_curvature: 0.25,
            aperture_rotation: 0.0,
            anamorphic_squeeze: 1.0,
            cat_eye: 0.35,
            pupil_clipping: 0.35,
            optical_vignetting: 0.15,
            bokeh_distortion: 0.0,
            spherical_aberration: 0.20,
            chromatic_aberration: 0.25,
            onion_ring: 0.20,
            bokeh_highlight: 0.85,
            scatter_enabled: true,
            scatter_threshold: 0.95,
            scatter_intensity: 1.0,
            scatter_max_sprites: 8192,
            diffraction: 0.20,
            temporal_stability: 0.82,
            weapon_blur: 0.0,
            ads_aperture_scale: 0.75,
            ads_weapon_blur: 0.55,
            ads_clear_radius: 0.14,
            pipboy_blur: 1.0,
            pipboy_focus: 0.55,
            dialogue_aperture: 2.0,
            distant_blur: true,
            distant_blur_start: 30_000.0,
            distant_blur_end: 150_000.0,
            distant_blur_strength: 1.0,
            debug_view: 0,
        }
    }
}

/// Per-frame extracted camera & gameplay state on the world camera (`FlyCam`).
#[derive(Component, ExtractComponent, Clone, Copy, Debug)]
#[extract_app(bevy::render::RenderApp)]
pub struct PbrDofCamera {
    pub active: bool,
    pub reproject: Mat4,
    pub reset_focus: bool,
    pub reset_temporal: bool,
    pub near_units: f32,
    pub jitter_uv: Vec2,
    pub first_person: bool,
    pub ads_blend: f32,
    pub pipboy_blend: f32,
    pub dialogue_blend: f32,
    pub dialogue_focus_m: f32,
    pub vats_focus_m: f32,
    pub frame_index: u32,
}

impl Default for PbrDofCamera {
    fn default() -> Self {
        Self {
            active: false,
            reproject: Mat4::IDENTITY,
            reset_focus: true,
            reset_temporal: true,
            near_units: 5.0,
            jitter_uv: Vec2::ZERO,
            first_person: true,
            ads_blend: 0.0,
            pipboy_blend: 0.0,
            dialogue_blend: 0.0,
            dialogue_focus_m: 0.0,
            vats_focus_m: 0.0,
            frame_index: 0,
        }
    }
}

/// Matches `PbrDofUniforms` in `pbr_dof_common.wesl` field-for-field (16-byte aligned only).
#[derive(Clone, Copy, Default, ShaderType)]
struct PbrDofUniforms {
    reproject: Mat4,
    res: Vec4,
    half_res: Vec4,
    tile_res: Vec4,
    lens: Vec4,
    focus: Vec4,
    depth_cfg: Vec4,
    jitter: Vec4,
    weapon: Vec4,
    pipboy: Vec4,
    aperture: Vec4,
    optics: Vec4,
    aberrations: Vec4,
    hdr: Vec4,
    quality: Vec4,
    distant: Vec4,
    mode: Vec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct PbrFocusDataGpu {
    focus_meters: f32,
    focus_diopter: f32,
    prev_focus_meters: f32,
    focus_velocity: f32,
    target_meters: f32,
    effective_focal: f32,
    magnification: f32,
    pad0: f32,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct PbrIndirectArgsGpu {
    vertex_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

fn clip_from_world(gt: &GlobalTransform, proj: &Projection) -> DMat4 {
    proj.get_clip_from_view().as_dmat4() * gt.to_matrix().as_dmat4().inverse()
}

/// Pure uniform-packing math exposed for unit tests.
fn build_uniforms(
    cam: &PbrDofCamera,
    tuning: &PbrDofTuning,
    dt: f32,
    size: UVec2,
) -> PbrDofUniforms {
    let full_w = size.x.max(1) as f32;
    let full_h = size.y.max(1) as f32;
    let half_w = size.x.div_ceil(2).max(1) as f32;
    let half_h = size.y.div_ceil(2).max(1) as f32;
    let tile_w = (half_w as u32).div_ceil(8).max(1) as f32;
    let tile_h = (half_h as u32).div_ceil(8).max(1) as f32;

    let res_scale = full_h / 1080.0;
    let focal_m = (tuning.focal_length.clamp(18.0, 200.0)) * 0.001;
    let sensor_eff_m =
        (tuning.sensor_size.clamp(8.0, 70.0) / tuning.crop_factor.clamp(0.5, 3.0)) * 0.001;

    let ads = cam.ads_blend.clamp(0.0, 1.0);
    let talk = cam.dialogue_blend.clamp(0.0, 1.0);
    let mut f_stop = tuning.aperture.clamp(1.0, 16.0);
    f_stop *= 1.0 + (tuning.ads_aperture_scale.clamp(0.35, 2.0) - 1.0) * ads;
    if talk > 0.01 {
        let talk_f = tuning.dialogue_aperture.clamp(1.0, 16.0);
        f_stop = f_stop + (talk_f - f_stop) * talk;
    }
    f_stop = f_stop.clamp(0.7, 22.0);

    let max_coc_px = (tuning.max_blur.clamp(4.0, 40.0) * res_scale).max(2.0);
    let smooth_alpha = if cam.reset_focus {
        1.0
    } else {
        1.0 - (-dt.max(1.0 / 240.0) / tuning.focus_speed.clamp(0.02, 2.0)).exp()
    };

    // Priority: VATS target -> NPC dialogue face -> user ManualFocus -> autofocus (0.0).
    let manual_focus_m = if cam.vats_focus_m > 0.05 {
        cam.vats_focus_m
    } else if talk > 0.01 && cam.dialogue_focus_m > 0.05 {
        cam.dialogue_focus_m
    } else {
        tuning.manual_focus.max(0.0)
    };

    let preset = tuning.quality.min(2);
    let scatter_on = tuning.scatter_enabled && preset > 0;
    let mut max_sprites = tuning.scatter_max_sprites.clamp(256, MAX_SPRITES_CAP as u32);
    if preset == 2 {
        max_sprites = max_sprites.max(12_288).min(MAX_SPRITES_CAP as u32);
    }

    let flags: u32 = (u32::from(cam.first_person))
        | (u32::from(tuning.distant_blur) << 1)
        | (u32::from(cam.reset_focus) << 2)
        | (u32::from(cam.reset_temporal) << 3)
        | (u32::from(scatter_on) << 4);

    let distant_start = tuning.distant_blur_start.max(100.0);
    let distant_end = tuning.distant_blur_end.max(distant_start + 100.0);

    PbrDofUniforms {
        reproject: cam.reproject,
        res: Vec4::new(full_w, full_h, 1.0 / full_w, 1.0 / full_h),
        half_res: Vec4::new(half_w, half_h, 1.0 / half_w, 1.0 / half_h),
        tile_res: Vec4::new(tile_w, tile_h, 1.0 / tile_w, 1.0 / tile_h),
        lens: Vec4::new(focal_m, f_stop, sensor_eff_m, max_coc_px),
        focus: Vec4::new(smooth_alpha, 0.25, 1000.0, manual_focus_m),
        depth_cfg: Vec4::new(
            cam.near_units.max(0.01),
            0.0,
            tuning.near_blur.clamp(0.0, 2.0),
            tuning.far_blur.clamp(0.0, 2.0),
        ),
        jitter: Vec4::new(
            cam.jitter_uv.x,
            cam.jitter_uv.y,
            0.0,
            tuning.temporal_stability.clamp(0.0, 0.95),
        ),
        weapon: Vec4::new(
            tuning.weapon_blur.clamp(0.0, 1.0),
            ads,
            tuning.ads_weapon_blur.clamp(0.0, 1.0),
            tuning.ads_clear_radius.clamp(0.05, 0.35),
        ),
        pipboy: Vec4::new(
            cam.pipboy_blend.clamp(0.0, 1.0),
            tuning.pipboy_blur.clamp(0.0, 2.0),
            tuning.pipboy_focus.clamp(0.25, 2.0),
            flags as f32,
        ),
        aperture: Vec4::new(
            tuning.bokeh_blades as f32,
            tuning.blade_curvature.clamp(0.0, 1.0),
            tuning.aperture_rotation.to_radians(),
            tuning.anamorphic_squeeze.clamp(1.0, 2.0),
        ),
        optics: Vec4::new(
            tuning.cat_eye.clamp(0.0, 1.0),
            tuning.pupil_clipping.clamp(0.0, 1.0),
            tuning.optical_vignetting.clamp(0.0, 1.0),
            tuning.lens_breathing.clamp(0.0, 1.0),
        ),
        aberrations: Vec4::new(
            tuning.spherical_aberration.clamp(-1.0, 1.0),
            tuning.chromatic_aberration.clamp(0.0, 1.0),
            tuning.onion_ring.clamp(0.0, 1.0),
            tuning.bokeh_distortion.clamp(-0.5, 0.5),
        ),
        hdr: Vec4::new(
            tuning.bokeh_highlight.clamp(0.0, 2.0),
            tuning.scatter_threshold.clamp(0.4, 4.0),
            tuning.scatter_intensity.clamp(0.0, 3.0),
            tuning.diffraction.clamp(0.0, 1.0),
        ),
        quality: Vec4::new(
            preset as f32,
            max_sprites as f32,
            tuning.focus_deadband.clamp(0.0, 0.15),
            (cam.frame_index % 64) as f32,
        ),
        distant: Vec4::new(
            distant_start,
            distant_end,
            tuning.distant_blur_strength.clamp(0.0, 4.0),
            full_w / full_h,
        ),
        mode: Vec4::new(tuning.debug_view.min(12) as f32, 1.0, 0.0, 0.0),
    }
}

#[derive(Resource, Default)]
struct ExtractedPbrDof {
    tuning: PbrDofTuning,
    dt: f32,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_pbr_dof_camera(
    mut commands: Commands,
    tuning: Res<PbrDofTuning>,
    (pip, aim, talk, vats, control, creator, photo): (
        Option<Res<nvf_play::pipboy::PipBoy>>,
        Option<Res<nvf_play::aim_zoom::AimZoom>>,
        Option<Res<nvf_play::dialogue_zoom::DialogueZoom>>,
        Option<Res<nvf_play::vats_mode::VatsMode>>,
        Option<Res<nvf_play::control::PlayerControl>>,
        Option<Res<nvf_play::creator::CreatorMenu>>,
        Option<Res<nvf_play::photo_mode::PhotoMode>>,
    ),
    cams: Query<(
        Entity,
        Ref<FlyCam>,
        &GlobalTransform,
        &Projection,
        &Camera,
        Option<&TemporalJitter>,
        Option<&mut PbrDofCamera>,
    )>,
    mut last_cam: Local<Option<(DMat4, DVec3, UVec2)>>,
    mut was_active: Local<bool>,
    mut frame_counter: Local<u32>,
) {
    let yield_to_other = photo.as_deref().and_then(|p| p.depth_of_field()).is_some()
        || creator
            .as_deref()
            .is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let active = tuning.enabled && !yield_to_other;

    *frame_counter = frame_counter.wrapping_add(1);
    let first_person = !control.as_deref().is_some_and(nvf_play::control::PlayerControl::third_person_view);
    let ads_blend = aim
        .as_deref()
        .map_or(0.0, |a| if a.sight.is_some() { a.blend } else { 0.0 });
    let pipboy_blend = pip
        .filter(|p| p.on_arm() && !p.live)
        .map_or(0.0, |p| crate::player_body::pipboy_ease(p.clip_time));

    for (entity, fly, gt, proj, camera, jitter, existing) in cams {
        let _ = fly;
        let Projection::Perspective(persp) = proj else {
            continue;
        };
        let now_clip = clip_from_world(gt, proj);
        let pos = gt.translation().as_dvec3();
        let size = camera.physical_viewport_size().unwrap_or(UVec2::ONE);

        let (reproject, cut) = match *last_cam {
            Some((prev_clip, prev_pos, prev_size))
                if active
                    && *was_active
                    && !fly.is_added()
                    && prev_size == size
                    && prev_pos.distance(pos) < CUT_DISTANCE =>
            {
                ((prev_clip * now_clip.inverse()).as_mat4(), false)
            }
            _ => (Mat4::IDENTITY, true),
        };
        *last_cam = Some((now_clip, pos, size));

        let dialogue_pair = talk
            .as_deref()
            .and_then(|z| z.face().map(|p| (z.blend(), p)))
            .map(|(b, p)| {
                let d_m = (nvf_play::space::to_bevy(p) - gt.translation()).length() / UNITS_PER_METER;
                (b, d_m)
            });
        let (dialogue_blend, dialogue_focus_m) = dialogue_pair.unwrap_or((0.0, 0.0));

        let vats_focus_m = vats
            .as_deref()
            .and_then(|v| v.focus())
            .map_or(0.0, |p| {
                ((nvf_play::space::to_bevy(p) - gt.translation()).dot(*gt.forward()) / UNITS_PER_METER)
                    .max(0.0)
            });

        let jitter_uv = jitter.map_or(Vec2::ZERO, |j| {
            Vec2::new(j.offset.x / size.x.max(1) as f32, j.offset.y / size.y.max(1) as f32)
        });

        let state = PbrDofCamera {
            active,
            reproject,
            reset_focus: cut || !*was_active,
            reset_temporal: cut || !*was_active,
            near_units: persp.near,
            jitter_uv,
            first_person,
            ads_blend,
            pipboy_blend,
            dialogue_blend,
            dialogue_focus_m,
            vats_focus_m,
            frame_index: *frame_counter,
        };
        if let Some(mut comp) = existing {
            *comp = state;
        } else if active {
            commands.entity(entity).insert(state);
        }
    }
    *was_active = active;
}

fn extract_pbr_dof_globals(
    mut commands: Commands,
    tuning: Extract<Option<Res<PbrDofTuning>>>,
    time: Extract<Res<Time>>,
) {
    commands.insert_resource(ExtractedPbrDof {
        tuning: tuning.as_deref().copied().unwrap_or_default(),
        dt: time.delta_secs(),
    });
}

#[derive(Resource)]
struct PbrDofPipelines {
    sampler_linear: Sampler,
    sampler_point: Sampler,
    focus_layouts: [BindGroupLayoutDescriptor; 2],
    focus_pipelines: [CachedComputePipelineId; 2],
    prefilter_layouts: [BindGroupLayoutDescriptor; 2],
    prefilter_pipelines: [CachedComputePipelineId; 2],
    tile_layout: BindGroupLayoutDescriptor,
    tile_reduce: CachedComputePipelineId,
    tile_dilate_h: CachedComputePipelineId,
    tile_dilate_v: CachedComputePipelineId,
    scatter_layout: BindGroupLayoutDescriptor,
    scatter_pipeline: CachedRenderPipelineId,
    gather_layout: BindGroupLayoutDescriptor,
    gather_pipeline: CachedComputePipelineId,
    temporal_layouts: [BindGroupLayoutDescriptor; 2],
    temporal_pipelines: [CachedComputePipelineId; 2],
    combine_layouts: [BindGroupLayoutDescriptor; 2],
    combine_base: RenderPipelineDescriptor,
    combine_pipelines: HashMap<(TextureFormat, bool), CachedRenderPipelineId>,
}

fn init_pipelines(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
) {
    let sampler_linear = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });
    let sampler_point = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Nearest,
        min_filter: FilterMode::Nearest,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });

    let tex_f = || texture_2d(TextureSampleType::Float { filterable: true });
    let sto_rw = || texture_storage_2d(HDR_FORMAT, StorageTextureAccess::WriteOnly);
    let depth_e = |multi: bool| {
        if multi {
            texture_depth_2d_multisampled()
        } else {
            texture_depth_2d()
        }
    };
    let defs_for = |multi: bool| {
        if multi {
            vec![ShaderDefVal::from("MULTISAMPLED")]
        } else {
            Vec::new()
        }
    };

    // Pass 0: Focus
    let focus_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_focus.wesl");
    let make_focus_layout = |multi: bool| {
        BindGroupLayoutDescriptor::new(
            if multi { "pbr_dof_focus_msaa_l" } else { "pbr_dof_focus_l" },
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    depth_e(multi),
                    storage_buffer::<PbrFocusDataGpu>(false),
                    storage_buffer::<PbrIndirectArgsGpu>(false),
                    uniform_buffer::<PbrDofUniforms>(false),
                ),
            ),
        )
    };
    let focus_layouts = [make_focus_layout(false), make_focus_layout(true)];
    let focus_pipelines = [false, true].map(|m| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(if m { "pbr_dof_focus_msaa".into() } else { "pbr_dof_focus".into() }),
            layout: vec![focus_layouts[m as usize].clone()],
            shader: focus_shader.clone(),
            shader_defs: defs_for(m),
            entry_point: Some("focus".into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        })
    });

    // Pass 1: Prefilter
    let prefilter_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_prefilter.wesl");
    let make_prefilter_layout = |multi: bool| {
        BindGroupLayoutDescriptor::new(
            if multi { "pbr_dof_prefilter_msaa_l" } else { "pbr_dof_prefilter_l" },
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    tex_f(),
                    depth_e(multi),
                    sampler(SamplerBindingType::Filtering),
                    sampler(SamplerBindingType::NonFiltering),
                    storage_buffer_read_only::<PbrFocusDataGpu>(false),
                    sto_rw(),
                    sto_rw(),
                    sto_rw(),
                    storage_buffer::<PbrIndirectArgsGpu>(false),
                    storage_buffer_sized(false, core::num::NonZeroU64::new(SPRITE_STRIDE_BYTES)),
                    uniform_buffer::<PbrDofUniforms>(false),
                ),
            ),
        )
    };
    let prefilter_layouts = [make_prefilter_layout(false), make_prefilter_layout(true)];
    let prefilter_pipelines = [false, true].map(|m| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(if m { "pbr_dof_prefilter_msaa".into() } else { "pbr_dof_prefilter".into() }),
            layout: vec![prefilter_layouts[m as usize].clone()],
            shader: prefilter_shader.clone(),
            shader_defs: defs_for(m),
            entry_point: Some("prefilter".into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        })
    });

    // Pass 2: Tile reduce + dilate H/V
    let tile_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_tile.wesl");
    let tile_layout = BindGroupLayoutDescriptor::new(
        "pbr_dof_tile_l",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (tex_f(), sto_rw(), uniform_buffer::<PbrDofUniforms>(false)),
        ),
    );
    let q_tile = |entry: &'static str| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(entry.into()),
            layout: vec![tile_layout.clone()],
            shader: tile_shader.clone(),
            shader_defs: vec![],
            entry_point: Some(entry.into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        })
    };
    let tile_reduce = q_tile("tile_reduce");
    let tile_dilate_h = q_tile("tile_dilate_h");
    let tile_dilate_v = q_tile("tile_dilate_v");

    // Pass 3: Scatter (indirect additive render)
    let scatter_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_scatter.wesl");
    let scatter_layout = BindGroupLayoutDescriptor::new(
        "pbr_dof_scatter_l",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                storage_buffer_read_only_sized(false, core::num::NonZeroU64::new(SPRITE_STRIDE_BYTES)),
                uniform_buffer::<PbrDofUniforms>(false),
                tex_f().visibility(ShaderStages::FRAGMENT),
            ),
        ),
    );
    let scatter_pipeline = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("pbr_dof_scatter".into()),
        layout: vec![scatter_layout.clone()],
        vertex: VertexState {
            shader: scatter_shader.clone(),
            shader_defs: vec![],
            entry_point: Some("vs_scatter".into()),
            buffers: vec![],
            ..default()
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            ..default()
        },
        fragment: Some(FragmentState {
            shader: scatter_shader,
            shader_defs: vec![],
            entry_point: Some("fs_scatter".into()),
            targets: vec![Some(ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::One,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                    alpha: BlendComponent {
                        src_factor: BlendFactor::One,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                }),
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        ..default()
    });

    // Pass 4: Gather
    let gather_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_gather.wesl");
    let gather_layout = BindGroupLayoutDescriptor::new(
        "pbr_dof_gather_l",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                tex_f(),
                tex_f(),
                sampler(SamplerBindingType::Filtering),
                sampler(SamplerBindingType::NonFiltering),
                sto_rw(),
                sto_rw(),
                uniform_buffer::<PbrDofUniforms>(false),
            ),
        ),
    );
    let gather_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("pbr_dof_gather".into()),
        layout: vec![gather_layout.clone()],
        shader: gather_shader,
        shader_defs: vec![],
        entry_point: Some("gather".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });

    // Pass 5: Temporal
    let temporal_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_temporal.wesl");
    let make_temporal_layout = |multi: bool| {
        BindGroupLayoutDescriptor::new(
            if multi { "pbr_dof_temporal_msaa_l" } else { "pbr_dof_temporal_l" },
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    depth_e(multi),
                    sampler(SamplerBindingType::Filtering),
                    storage_buffer_read_only::<PbrFocusDataGpu>(false),
                    sto_rw(),
                    sto_rw(),
                    sto_rw(),
                    uniform_buffer::<PbrDofUniforms>(false),
                ),
            ),
        )
    };
    let temporal_layouts = [make_temporal_layout(false), make_temporal_layout(true)];
    let temporal_pipelines = [false, true].map(|m| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(if m { "pbr_dof_temporal_msaa".into() } else { "pbr_dof_temporal".into() }),
            layout: vec![temporal_layouts[m as usize].clone()],
            shader: temporal_shader.clone(),
            shader_defs: defs_for(m),
            entry_point: Some("temporal".into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        })
    });

    // Pass 6: Combine
    let combine_shader = assets.load("embedded://nvforever/pbr_dof/pbr_dof_combine.wesl");
    let make_combine_layout = |multi: bool| {
        BindGroupLayoutDescriptor::new(
            if multi { "pbr_dof_combine_msaa_l" } else { "pbr_dof_combine_l" },
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    tex_f(),
                    depth_e(multi),
                    sampler(SamplerBindingType::Filtering),
                    sampler(SamplerBindingType::NonFiltering),
                    storage_buffer_read_only::<PbrFocusDataGpu>(false),
                    uniform_buffer::<PbrDofUniforms>(false),
                ),
            ),
        )
    };
    let combine_layouts = [make_combine_layout(false), make_combine_layout(true)];
    let combine_base = RenderPipelineDescriptor {
        label: Some("pbr_dof_combine".into()),
        layout: vec![combine_layouts[0].clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: combine_shader,
            entry_point: Some("fs_combine".into()),
            ..default()
        }),
        ..default()
    };

    commands.insert_resource(PbrDofPipelines {
        sampler_linear,
        sampler_point,
        focus_layouts,
        focus_pipelines,
        prefilter_layouts,
        prefilter_pipelines,
        tile_layout,
        tile_reduce,
        tile_dilate_h,
        tile_dilate_v,
        scatter_layout,
        scatter_pipeline,
        gather_layout,
        gather_pipeline,
        temporal_layouts,
        temporal_pipelines,
        combine_layouts,
        combine_base,
        combine_pipelines: HashMap::default(),
    });
}

struct HistoryTexture {
    _texture: Texture,
    view: TextureView,
}

fn create_history_texture(device: &RenderDevice, label: &'static str, sz: UVec2) -> HistoryTexture {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: sz.x,
            height: sz.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: HDR_FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    HistoryTexture {
        _texture: texture,
        view,
    }
}

fn create_history_pair(
    device: &RenderDevice,
    label_a: &'static str,
    label_b: &'static str,
    sz: UVec2,
) -> [HistoryTexture; 2] {
    [
        create_history_texture(device, label_a, sz),
        create_history_texture(device, label_b, sz),
    ]
}

#[derive(Component)]
struct PbrDofView {
    size: UVec2,
    half_size: UVec2,
    tile_size: UVec2,
    multisampled: bool,
    target_format: TextureFormat,
    combine_pipeline: CachedRenderPipelineId,
    prefilter_tex: CachedTexture,
    coc_depth_tex: CachedTexture,
    hl_mask_tex: CachedTexture,
    tile_a_tex: CachedTexture,
    tile_b_tex: CachedTexture,
    scatter_tex: CachedTexture,
    far_cur_tex: CachedTexture,
    near_cur_tex: CachedTexture,
    far_hist: [HistoryTexture; 2],
    near_hist: [HistoryTexture; 2],
    meta_hist: [HistoryTexture; 2],
    hist_read_idx: usize,
    pipelines_were_ready: bool,
    focus_buf: Buffer,
    indirect_buf: Buffer,
    sprite_buf: Buffer,
    uniform_buf: UniformBuffer<PbrDofUniforms>,
}

fn drop_stale_pbr_dof(
    mut commands: Commands,
    views: Query<(Entity, Option<&PbrDofCamera>), With<PbrDofView>>,
) {
    for (entity, cam) in &views {
        if !cam.is_some_and(|c| c.active) {
            commands.entity(entity).remove::<PbrDofView>();
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare_pbr_dof(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<PbrDofPipelines>,
    mut textures: ResMut<TextureCache>,
    mut transient: Option<ResMut<crate::vram_transient::TransientAliasCache>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    globals: Res<ExtractedPbrDof>,
    mut views: Query<(
        Entity,
        &ExtractedView,
        &Msaa,
        Option<&ViewTarget>,
        &PbrDofCamera,
        Option<&mut PbrDofView>,
    )>,
) {
    for (entity, view, msaa, target, cam, existing) in &mut views {
        if !cam.active {
            continue;
        }
        let Some(target) = target else {
            continue;
        };
        let raw_size = target.main_texture().size();
        let size = UVec2::new(raw_size.width, raw_size.height);
        if size.x == 0 || size.y == 0 {
            continue;
        }
        let half_size = UVec2::new(size.x.div_ceil(2).max(1), size.y.div_ceil(2).max(1));
        let tile_size = UVec2::new(half_size.x.div_ceil(8).max(1), half_size.y.div_ceil(8).max(1));
        let multisampled = msaa.samples() > 1;
        let idx = multisampled as usize;
        let format = view.target_format;

        let combine_pipeline =
            if let Some(&id) = pipelines.combine_pipelines.get(&(format, multisampled)) {
                id
            } else {
                let mut desc = pipelines.combine_base.clone();
                desc.label = Some(if multisampled {
                    "pbr_dof_combine_msaa".into()
                } else {
                    "pbr_dof_combine".into()
                });
                desc.layout = vec![pipelines.combine_layouts[idx].clone()];
                if let Some(frag) = desc.fragment.as_mut() {
                    if multisampled {
                        frag.shader_defs.push(ShaderDefVal::from("MULTISAMPLED"));
                    }
                    frag.targets = vec![Some(ColorTargetState {
                        format,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })];
                }
                let id = cache.queue_render_pipeline(desc);
                pipelines
                    .combine_pipelines
                    .insert((format, multisampled), id);
                id
            };

        let pipes_ready = cache.get_compute_pipeline(pipelines.focus_pipelines[idx]).is_some()
            && cache.get_compute_pipeline(pipelines.prefilter_pipelines[idx]).is_some()
            && cache.get_compute_pipeline(pipelines.tile_reduce).is_some()
            && cache.get_compute_pipeline(pipelines.tile_dilate_h).is_some()
            && cache.get_compute_pipeline(pipelines.tile_dilate_v).is_some()
            && cache.get_render_pipeline(pipelines.scatter_pipeline).is_some()
            && cache.get_compute_pipeline(pipelines.gather_pipeline).is_some()
            && cache.get_compute_pipeline(pipelines.temporal_pipelines[idx]).is_some()
            && cache.get_render_pipeline(combine_pipeline).is_some();

        let mut tex = |label: &'static str, sz: UVec2, extra: TextureUsages| {
            let desc = TextureDescriptor {
                label: Some(label),
                size: Extent3d {
                    width: sz.x,
                    height: sz.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::TEXTURE_BINDING | extra,
                view_formats: &[],
            };
            match transient.as_deref_mut() {
                Some(alias) => alias.get(&device, &mut textures, crate::vram_transient::TransientPassGroup::PbrDof, desc),
                None => textures.get(&device, desc),
            }
        };

        let rw = TextureUsages::STORAGE_BINDING;
        let prefilter_tex = tex("pbr_dof_prefilter", half_size, rw);
        let coc_depth_tex = tex("pbr_dof_coc_depth", half_size, rw);
        let hl_mask_tex = tex("pbr_dof_hl_mask", half_size, rw);
        let tile_a_tex = tex("pbr_dof_tile_a", tile_size, rw);
        let tile_b_tex = tex("pbr_dof_tile_b", tile_size, rw);
        let scatter_tex = tex("pbr_dof_scatter", half_size, TextureUsages::RENDER_ATTACHMENT);
        let far_cur_tex = tex("pbr_dof_far_cur", half_size, rw);
        let near_cur_tex = tex("pbr_dof_near_cur", half_size, rw);

        let mut cam_eff = *cam;

        if let Some(mut old) = existing {
            let resized = old.size != size;
            let half_resized = old.half_size != half_size;
            if half_resized {
                old.far_hist = create_history_pair(&device, "pbr_dof_far_h0", "pbr_dof_far_h1", half_size);
                old.near_hist = create_history_pair(&device, "pbr_dof_near_h0", "pbr_dof_near_h1", half_size);
                old.meta_hist = create_history_pair(&device, "pbr_dof_meta_h0", "pbr_dof_meta_h1", half_size);
            }
            if resized || !old.pipelines_were_ready {
                cam_eff.reset_temporal = true;
                if !old.pipelines_were_ready {
                    cam_eff.reset_focus = true;
                }
            }
            if old.pipelines_were_ready && pipes_ready && !resized {
                old.hist_read_idx = 1 - old.hist_read_idx;
            }
            old.pipelines_were_ready = pipes_ready;
            old.size = size;
            old.half_size = half_size;
            old.tile_size = tile_size;
            old.multisampled = multisampled;
            old.target_format = format;
            old.combine_pipeline = combine_pipeline;
            old.prefilter_tex = prefilter_tex;
            old.coc_depth_tex = coc_depth_tex;
            old.hl_mask_tex = hl_mask_tex;
            old.tile_a_tex = tile_a_tex;
            old.tile_b_tex = tile_b_tex;
            old.scatter_tex = scatter_tex;
            old.far_cur_tex = far_cur_tex;
            old.near_cur_tex = near_cur_tex;
            old.uniform_buf
                .set(build_uniforms(&cam_eff, &globals.tuning, globals.dt, size));
            old.uniform_buf.write_buffer(&device, &queue);
        } else {
            cam_eff.reset_temporal = true;
            cam_eff.reset_focus = true;
            let uniforms = build_uniforms(&cam_eff, &globals.tuning, globals.dt, size);
            let far_hist = create_history_pair(&device, "pbr_dof_far_h0", "pbr_dof_far_h1", half_size);
            let near_hist = create_history_pair(&device, "pbr_dof_near_h0", "pbr_dof_near_h1", half_size);
            let meta_hist = create_history_pair(&device, "pbr_dof_meta_h0", "pbr_dof_meta_h1", half_size);
            let focus_buf = device.create_buffer(&BufferDescriptor {
                label: Some("pbr_dof_focus_buf"),
                size: FOCUS_BUF_BYTES,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let indirect_buf = device.create_buffer(&BufferDescriptor {
                label: Some("pbr_dof_indirect_buf"),
                size: INDIRECT_BUF_BYTES,
                usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let sprite_buf = device.create_buffer(&BufferDescriptor {
                label: Some("pbr_dof_sprite_buf"),
                size: (MAX_SPRITES_CAP as u64) * SPRITE_STRIDE_BYTES,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            let mut uniform_buf = UniformBuffer::from(uniforms);
            uniform_buf.write_buffer(&device, &queue);
            commands.entity(entity).insert(PbrDofView {
                size,
                half_size,
                tile_size,
                multisampled,
                target_format: format,
                combine_pipeline,
                prefilter_tex,
                coc_depth_tex,
                hl_mask_tex,
                tile_a_tex,
                tile_b_tex,
                scatter_tex,
                far_cur_tex,
                near_cur_tex,
                far_hist,
                near_hist,
                meta_hist,
                hist_read_idx: 0,
                pipelines_were_ready: pipes_ready,
                focus_buf,
                indirect_buf,
                sprite_buf,
                uniform_buf,
            });
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn pbr_dof_pass(
    view: ViewQuery<(
        &ViewTarget,
        &PbrDofCamera,
        &PbrDofView,
        Option<&ViewPrepassTextures>,
    )>,
    globals: Res<ExtractedPbrDof>,
    pipelines: Res<PbrDofPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, cam, dof, prepass) = view.into_inner();
    if !cam.active {
        return;
    }
    let Some(prepass) = prepass else { return };
    let Some(depth_tex) = prepass.depth.as_ref() else { return };
    let depth_multi = depth_tex.texture.texture.sample_count() > 1;
    if depth_multi != dof.multisampled {
        return;
    }
    let Some(depth_view) = prepass.depth_only_view() else { return };
    let Some(u_binding) = dof.uniform_buf.binding() else { return };

    let idx = depth_multi as usize;
    let Some(focus_pipe) = cache.get_compute_pipeline(pipelines.focus_pipelines[idx]) else {
        return;
    };
    let Some(prefilter_pipe) = cache.get_compute_pipeline(pipelines.prefilter_pipelines[idx]) else {
        return;
    };
    let Some(tile_reduce_pipe) = cache.get_compute_pipeline(pipelines.tile_reduce) else {
        return;
    };
    let Some(tile_dilate_h_pipe) = cache.get_compute_pipeline(pipelines.tile_dilate_h) else {
        return;
    };
    let Some(tile_dilate_v_pipe) = cache.get_compute_pipeline(pipelines.tile_dilate_v) else {
        return;
    };
    let Some(scatter_pipe) = cache.get_render_pipeline(pipelines.scatter_pipeline) else {
        return;
    };
    let Some(gather_pipe) = cache.get_compute_pipeline(pipelines.gather_pipeline) else {
        return;
    };
    let Some(temporal_pipe) = cache.get_compute_pipeline(pipelines.temporal_pipelines[idx]) else {
        return;
    };
    let Some(combine_pipe) = cache.get_render_pipeline(dof.combine_pipeline) else {
        return;
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_pbr_dof");

    let half_wg_x = dof.half_size.x.div_ceil(8).max(1);
    let half_wg_y = dof.half_size.y.div_ceil(8).max(1);
    let tile_wg_x = dof.tile_size.x.div_ceil(8).max(1);
    let tile_wg_y = dof.tile_size.y.div_ceil(8).max(1);

    let read_idx = dof.hist_read_idx;
    let write_idx = 1 - read_idx;

    let post = target.post_process_write();

    // Pass 0: Focus
    {
        let bg = device.create_bind_group(
            "pbr_dof_focus_bg",
            &cache.get_bind_group_layout(&pipelines.focus_layouts[idx]),
            &BindGroupEntries::sequential((
                depth_view,
                dof.focus_buf.as_entire_binding(),
                dof.indirect_buf.as_entire_binding(),
                u_binding.clone(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("pbr_dof_focus"),
            timestamp_writes: None,
        });
        pass.set_pipeline(focus_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    // Pass 1: Prefilter + Highlight Extraction
    {
        let bg = device.create_bind_group(
            "pbr_dof_prefilter_bg",
            &cache.get_bind_group_layout(&pipelines.prefilter_layouts[idx]),
            &BindGroupEntries::sequential((
                post.source,
                depth_view,
                &pipelines.sampler_linear,
                &pipelines.sampler_point,
                dof.focus_buf.as_entire_binding(),
                &dof.prefilter_tex.default_view,
                &dof.coc_depth_tex.default_view,
                &dof.hl_mask_tex.default_view,
                dof.indirect_buf.as_entire_binding(),
                dof.sprite_buf.as_entire_binding(),
                u_binding.clone(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("pbr_dof_prefilter"),
            timestamp_writes: None,
        });
        pass.set_pipeline(prefilter_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(half_wg_x, half_wg_y, 1);
    }

    // Pass 2: Tile Reduce -> Dilate H -> Dilate V
    {
        let tile_l = cache.get_bind_group_layout(&pipelines.tile_layout);
        let bg_reduce = device.create_bind_group(
            "pbr_dof_tile_reduce_bg",
            &tile_l,
            &BindGroupEntries::sequential((
                &dof.coc_depth_tex.default_view,
                &dof.tile_a_tex.default_view,
                u_binding.clone(),
            )),
        );
        let bg_dil_h = device.create_bind_group(
            "pbr_dof_tile_dh_bg",
            &tile_l,
            &BindGroupEntries::sequential((
                &dof.tile_a_tex.default_view,
                &dof.tile_b_tex.default_view,
                u_binding.clone(),
            )),
        );
        let bg_dil_v = device.create_bind_group(
            "pbr_dof_tile_dv_bg",
            &tile_l,
            &BindGroupEntries::sequential((
                &dof.tile_b_tex.default_view,
                &dof.tile_a_tex.default_view,
                u_binding.clone(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("pbr_dof_tile"),
            timestamp_writes: None,
        });
        pass.set_pipeline(tile_reduce_pipe);
        pass.set_bind_group(0, &bg_reduce, &[]);
        pass.dispatch_workgroups(dof.tile_size.x, dof.tile_size.y, 1);

        pass.set_pipeline(tile_dilate_h_pipe);
        pass.set_bind_group(0, &bg_dil_h, &[]);
        pass.dispatch_workgroups(tile_wg_x, tile_wg_y, 1);

        pass.set_pipeline(tile_dilate_v_pipe);
        pass.set_bind_group(0, &bg_dil_v, &[]);
        pass.dispatch_workgroups(tile_wg_x, tile_wg_y, 1);
    }

    // Pass 3: Scatter (clear even if scatter disabled so combine/debug reads clean zero)
    let scatter_on = globals.tuning.scatter_enabled && globals.tuning.quality > 0;
    {
        let bg = device.create_bind_group(
            "pbr_dof_scatter_bg",
            &cache.get_bind_group_layout(&pipelines.scatter_layout),
            &BindGroupEntries::sequential((
                dof.sprite_buf.as_entire_binding(),
                u_binding.clone(),
                &dof.coc_depth_tex.default_view,
            )),
        );
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("pbr_dof_scatter"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &dof.scatter_tex.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if scatter_on {
            pass.set_pipeline(scatter_pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw_indirect(&dof.indirect_buf, 0);
        }
    }

    // Pass 4: Gather
    {
        let bg = device.create_bind_group(
            "pbr_dof_gather_bg",
            &cache.get_bind_group_layout(&pipelines.gather_layout),
            &BindGroupEntries::sequential((
                &dof.prefilter_tex.default_view,
                &dof.tile_a_tex.default_view,
                &pipelines.sampler_linear,
                &pipelines.sampler_point,
                &dof.far_cur_tex.default_view,
                &dof.near_cur_tex.default_view,
                u_binding.clone(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("pbr_dof_gather"),
            timestamp_writes: None,
        });
        pass.set_pipeline(gather_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(half_wg_x, half_wg_y, 1);
    }

    // Pass 5: Temporal
    {
        let bg = device.create_bind_group(
            "pbr_dof_temporal_bg",
            &cache.get_bind_group_layout(&pipelines.temporal_layouts[idx]),
            &BindGroupEntries::sequential((
                &dof.far_cur_tex.default_view,
                &dof.near_cur_tex.default_view,
                &dof.far_hist[read_idx].view,
                &dof.near_hist[read_idx].view,
                &dof.meta_hist[read_idx].view,
                depth_view,
                &pipelines.sampler_linear,
                dof.focus_buf.as_entire_binding(),
                &dof.far_hist[write_idx].view,
                &dof.near_hist[write_idx].view,
                &dof.meta_hist[write_idx].view,
                u_binding.clone(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("pbr_dof_temporal"),
            timestamp_writes: None,
        });
        pass.set_pipeline(temporal_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(half_wg_x, half_wg_y, 1);
    }

    // Pass 6: Combine
    {
        let bg = device.create_bind_group(
            "pbr_dof_combine_bg",
            &cache.get_bind_group_layout(&pipelines.combine_layouts[idx]),
            &BindGroupEntries::sequential((
                post.source,
                &dof.far_hist[write_idx].view,
                &dof.near_hist[write_idx].view,
                &dof.scatter_tex.default_view,
                &dof.tile_a_tex.default_view,
                &dof.meta_hist[write_idx].view,
                &dof.hl_mask_tex.default_view,
                depth_view,
                &pipelines.sampler_linear,
                &pipelines.sampler_point,
                dof.focus_buf.as_entire_binding(),
                u_binding,
            )),
        );
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("pbr_dof_combine"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(combine_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    span.end(ctx.command_encoder());
}

pub struct PbrDofPlugin;

impl Plugin for PbrDofPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            COMMON_SHADER,
            "pbr_dof/pbr_dof_common.wesl",
            |s, _| Shader::from_wesl(s, "embedded://nvforever/pbr_dof/pbr_dof_common.wesl")
        );
        embedded_asset!(app, "pbr_dof/pbr_dof_focus.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_prefilter.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_tile.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_scatter.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_gather.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_temporal.wesl");
        embedded_asset!(app, "pbr_dof/pbr_dof_combine.wesl");

        app.init_resource::<PbrDofTuning>()
            .add_plugins(ExtractComponentPlugin::<PbrDofCamera>::default())
            .add_systems(
                PostUpdate,
                update_pbr_dof_camera
                    .after(bevy::camera::CameraUpdateSystems)
                    .after(bevy::transform::TransformSystems::Propagate),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedPbrDof>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(ExtractSchedule, extract_pbr_dof_globals)
            .add_systems(
                Render,
                (drop_stale_pbr_dof, prepare_pbr_dof)
                    .chain()
                    .in_set(RenderSystems::PrepareResources)
                    .after(bevy::core_pipeline::core_3d::prepare_prepass_textures),
            )
            .add_systems(
                Core3d,
                pbr_dof_pass
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .after(crate::ssao::ao_pass)
                    .after(crate::taa::taa_pass)
                    .after(bevy::anti_alias::fxaa::fxaa)
                    .after(bevy::anti_alias::smaa::smaa)
                    .after(crate::shafts::shafts_pass)
                    .before(crate::post::post_pass)
                    .before(crate::imagespace::blur_pass),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_uniforms_packs_lens_flags_and_focus_overrides() {
        let tuning = PbrDofTuning {
            enabled: true,
            quality: 2,
            aperture: 4.0,
            focal_length: 85.0,
            sensor_size: 36.0,
            crop_factor: 1.5,
            manual_focus: 12.0,
            ..Default::default()
        };

        let cam = PbrDofCamera {
            active: true,
            ads_blend: 1.0,
            first_person: true,
            near_units: 5.0,
            dialogue_blend: 0.0,
            vats_focus_m: 6.5,
            frame_index: 67,
            ..default()
        };

        let u = build_uniforms(&cam, &tuning, 1.0 / 60.0, UVec2::new(1920, 1080));
        // focal_m = 0.085, sensor = 0.024, f_stop = 4.0 * 0.75 = 3.0
        assert!((u.lens.x - 0.085).abs() < 1e-5);
        assert!((u.lens.y - 3.0).abs() < 1e-5);
        assert!((u.lens.z - 0.024).abs() < 1e-5);
        // VATS overrides manual_focus cleanly.
        assert!((u.focus.w - 6.5).abs() < 1e-5);
        // Cinematic quality raises max sprites floor to at least 12288.
        assert!(u.quality.y >= 12_288.0);
        // Frame index wraps modulo 64.
        assert!((u.quality.w - 3.0).abs() < 1e-5);
        let flags = u.pipboy.w.round() as u32;
        assert_ne!(flags & 1, 0, "first_person flag");
        assert_ne!(flags & 2, 0, "distant_blur flag");
        assert_ne!(flags & 16, 0, "scatter flag");
    }

    #[test]
    fn shader_type_sizes_match_wgsl_layout() {
        use bevy::render::render_resource::ShaderSize;
        assert_eq!(PbrFocusDataGpu::SHADER_SIZE.get(), FOCUS_BUF_BYTES);
        assert_eq!(PbrIndirectArgsGpu::SHADER_SIZE.get(), INDIRECT_BUF_BYTES);
    }
}
