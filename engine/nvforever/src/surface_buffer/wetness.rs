//! Screen-Space Wetness & Puddles (Phase G3c).
//!
//! Drives rain wetness, shoreline waterline darkening, procedural world-space puddles, and
//! animated raindrop ripples from vanilla FNV weather (`SkyState` / `WTHR`), Code Mod
//! `Phase3cBridge::global_wetness()`, cell water height (`DistantWater`), or a manual preview
//! override in `shader_overlay`.
//!
//! Runs in `Core3dSystems::MainPass` right after `first_sample_resolve` and before
//! `ssr_pbr_pass` / `surface_reflections`, updating `nvf_surface_0.resolved` (flattened/rippled
//! puddle normals + low wet roughness) and applying porosity darkening + wet sky/sun sheen onto
//! `ViewTarget` so Universal PBR SSR reflects off every puddle automatically.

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
    sampler as sampler_binding, texture_2d, texture_depth_2d, texture_depth_2d_multisampled,
    uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent,
    BlendFactor, BlendOperation, BlendState, Buffer, BufferInitDescriptor, BufferUsages,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState, LoadOp,
    MultisampleState, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, SamplerBindingType, ShaderStages, StoreOp, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, FallbackImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;

use crate::fly::FlyCam;

const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const SURFACE_0_FORMAT: TextureFormat = TextureFormat::Rgb10a2Unorm;
const FILM_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const UNIFORM_BYTES: usize = 64;
const NO_WATER_HEIGHT: f32 = -1.0e9;

/// Premultiplied darkening + wet sheen (`sheen * 1 + dst * (1 - alpha)` where `alpha = 1 - darken`).
const WET_DARKEN_BLEND: BlendState = BlendState {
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

/// Live tuning for Screen-Space Wetness & Puddles (driven by `shader_overlay`).
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct WetnessTuning {
    pub enabled: bool,
    pub force_wetness: bool,
    pub wetness_amount: f32,
    pub puddle_coverage: f32,
    pub rain_ripples: f32,
    pub porosity_darkening: f32,
    pub puddle_roughness: f32,
    pub waterline_height: f32,
    pub debug_view: bool,
}

impl Default for WetnessTuning {
    fn default() -> Self {
        Self {
            enabled: false,
            force_wetness: false,
            wetness_amount: 0.75,
            puddle_coverage: 0.55,
            rain_ripples: 0.85,
            porosity_darkening: 0.55,
            puddle_roughness: 0.06,
            waterline_height: 48.0,
            debug_view: false,
        }
    }
}

/// Per-frame weather-resolved wetness parameters extracted into the render world.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct WetnessFrame {
    pub active: bool,
    pub wetness: f32,
    pub rain_rate: f32,
    pub puddle_coverage: f32,
    pub porosity: f32,
    pub puddle_roughness: f32,
    pub water_height_bevy: f32,
    pub waterline_height: f32,
    pub outdoors: bool,
    pub sky_color: [f32; 3],
    pub sun_dir: [f32; 3],
    pub sun_sheen: f32,
    pub time_secs: f32,
    pub debug_view: bool,
}

impl Default for WetnessFrame {
    fn default() -> Self {
        Self {
            active: false,
            wetness: 0.0,
            rain_rate: 0.0,
            puddle_coverage: 0.55,
            porosity: 0.55,
            puddle_roughness: 0.06,
            water_height_bevy: NO_WATER_HEIGHT,
            waterline_height: 0.0,
            outdoors: true,
            sky_color: [0.35, 0.42, 0.52],
            sun_dir: [0.0, 1.0, 0.0],
            sun_sheen: 0.35,
            time_secs: 0.0,
            debug_view: false,
        }
    }
}

pub(super) fn build_main(app: &mut App) {
    app.init_resource::<WetnessTuning>()
        .init_resource::<WetnessFrame>()
        .add_plugins((
            ExtractResourcePlugin::<WetnessTuning>::default(),
            ExtractResourcePlugin::<WetnessFrame>::default(),
        ))
        .add_systems(PostUpdate, update_wetness);
}

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct WetnessPassSet;

pub(super) fn build_render(render_app: &mut SubApp) {
    render_app
        .add_systems(RenderStartup, init_pipelines)
        .add_systems(
            Render,
            prepare_wetness
                .in_set(RenderSystems::PrepareResources)
                .after(super::prepare),
        )
        .add_systems(
            Core3d,
            wetness_pass
                .in_set(WetnessPassSet)
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .before(crate::sss::screen::ScreenSssPass)
                .before(bevy::pbr::main_transmissive_pass_3d)
                .before(crate::fsr::capture_opaque),
        );
}

#[allow(clippy::too_many_arguments)]
fn update_wetness(
    tuning: Res<WetnessTuning>,
    sky: Option<Res<crate::sky::SkyState>>,
    streamer: Option<Res<crate::world::Streamer>>,
    world: Option<Res<crate::world::WorldData>>,
    p3c: Option<Res<nvf_play::codemod_p3c::Phase3cBridge>>,
    time: Option<Res<Time>>,
    cams: Query<&Transform, With<FlyCam>>,
    mut frame: ResMut<WetnessFrame>,
    mut live: ResMut<super::SurfaceBufferLiveConsumers>,
    mut accum_wet: Local<f32>,
) {
    let dt = time.as_deref().map_or(0.0, Time::delta_secs).clamp(0.0, 0.25);
    let elapsed = time.as_deref().map_or(0.0, Time::elapsed_secs);

    let in_interior = streamer.as_ref().is_some_and(|s| s.interior.is_some())
        || sky.as_ref().is_some_and(|s| s.interior.is_some());

    let mut rain_now = 0.0f32;
    if !in_interior {
        if let Some(sky) = sky.as_deref() {
            if sky.rain_on_water() || (sky.weather.classification & 4) != 0 {
                rain_now = rain_now.max(sky.precipitation_share().max(0.75));
            }
            if let Some(ov) = sky.codemod_override.as_deref() {
                if let Some(p) = ov.precipitation.as_ref() {
                    if matches!(
                        p.kind,
                        nvf_play::codemod_p2a::fnv_codemod::phase2a::PrecipitationKind::Rain
                            | nvf_play::codemod_p2a::fnv_codemod::phase2a::PrecipitationKind::RadStorm
                    ) {
                        rain_now = rain_now.max(p.density.clamp(0.0, 1.0));
                    }
                }
            }
        }
        if let Some(bridge) = p3c.as_deref() {
            rain_now = rain_now.max(bridge.global_wetness().clamp(0.0, 1.0));
        }
    }

    if in_interior {
        *accum_wet = (*accum_wet - 0.10 * dt).max(0.0);
    } else if rain_now > 0.05 {
        *accum_wet = (*accum_wet + 0.045 * rain_now * dt).min(rain_now.clamp(0.0, 1.0));
    } else {
        *accum_wet = (*accum_wet - 0.015 * dt).max(0.0);
    }

    let water_y = if !in_interior {
        cams.iter()
            .next()
            .and_then(|t| {
                let wd = world.as_deref()?;
                let ws = wd.index.worldspaces.get(&wd.world)?;
                let cam_game = crate::world::bevy_to_game(t.translation);
                let cell_h = wd
                    .grid_cell(fnv_world::cell_of(cam_game.x, cam_game.y))
                    .and_then(|c| crate::water::near_water_surface(c, ws))
                    .map(|(h, _)| h);
                cell_h.or(ws.default_water_height)
            })
            .unwrap_or(NO_WATER_HEIGHT)
    } else {
        NO_WATER_HEIGHT
    };

    let (eff_wetness, eff_rain, eff_outdoors) = if tuning.force_wetness {
        let w = tuning.wetness_amount.clamp(0.0, 1.0);
        (w, w * tuning.rain_ripples.clamp(0.0, 1.5), true)
    } else {
        let w = (*accum_wet * tuning.wetness_amount.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        (w, rain_now * tuning.rain_ripples.clamp(0.0, 1.5), !in_interior)
    };

    let has_shore = eff_outdoors && water_y > NO_WATER_HEIGHT * 0.5 && tuning.waterline_height > 0.5;
    let active = (tuning.enabled && (eff_wetness > 0.005 || has_shore)) || tuning.debug_view;

    let (sky_color, sun_dir, sun_sheen) = if let Some(sky) = sky.as_deref() {
        let hor = sky.physical_horizon_color();
        let sun_d = sky.sun_dir().normalize_or_zero();
        let sun_vis = (sun_d.y.max(0.0) * 4.0).clamp(0.0, 1.0);
        (hor, sun_d.to_array(), 0.45 * sun_vis)
    } else {
        ([0.35, 0.42, 0.52], [0.0, 1.0, 0.0], 0.35)
    };

    *frame = WetnessFrame {
        active,
        wetness: eff_wetness,
        rain_rate: eff_rain,
        puddle_coverage: tuning.puddle_coverage.clamp(0.0, 1.0),
        porosity: tuning.porosity_darkening.clamp(0.0, 1.0),
        puddle_roughness: tuning.puddle_roughness.clamp(0.02, 0.25),
        water_height_bevy: water_y,
        waterline_height: if has_shore { tuning.waterline_height.clamp(0.0, 160.0) } else { 0.0 },
        outdoors: eff_outdoors,
        sky_color,
        sun_dir,
        sun_sheen,
        time_secs: elapsed,
        debug_view: tuning.debug_view,
    };

    if live.wetness != active {
        live.wetness = active;
    }
}

#[derive(Resource)]
struct WetnessPipelines {
    compute_single_layout: BindGroupLayoutDescriptor,
    compute_multi_layout: BindGroupLayoutDescriptor,
    writeback_layout: BindGroupLayoutDescriptor,
    darken_single_layout: BindGroupLayoutDescriptor,
    darken_multi_layout: BindGroupLayoutDescriptor,
    fallback_skylight_uniform: Buffer,
    shader: Handle<Shader>,
    /// Keyed by `multisampled`.
    compute: HashMap<bool, CachedRenderPipelineId>,
    writeback: Option<CachedRenderPipelineId>,
    /// Keyed by `(msaa_samples, debug_view)`.
    darken: HashMap<(u32, bool), CachedRenderPipelineId>,
}

#[derive(Component)]
struct WetnessView {
    updated_s0: CachedTexture,
    film: CachedTexture,
    uniform: Buffer,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>, device: Res<RenderDevice>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let filtered = TextureSampleType::Float { filterable: true };
    let compute_single_layout = BindGroupLayoutDescriptor::new(
        "nvf_wetness_compute_single_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, texture_depth_2d()),
                (2, texture_2d(unfiltered)),
                (3, texture_2d(unfiltered)),
                (4, texture_2d(unfiltered)),
                (5, uniform_buffer::<[Vec4; 4]>(false)),
                (8, uniform_buffer::<[Vec4; 4]>(false)),
                (9, texture_2d(filtered)),
                (10, sampler_binding(SamplerBindingType::Filtering)),
            ),
        ),
    );
    let compute_multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_wetness_compute_multi_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, texture_depth_2d_multisampled()),
                (2, texture_2d(unfiltered)),
                (3, texture_2d(unfiltered)),
                (4, texture_2d(unfiltered)),
                (5, uniform_buffer::<[Vec4; 4]>(false)),
                (8, uniform_buffer::<[Vec4; 4]>(false)),
                (9, texture_2d(filtered)),
                (10, sampler_binding(SamplerBindingType::Filtering)),
            ),
        ),
    );
    let fallback_skylight_uniform = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("nvf_wetness_fallback_skylight_uniform"),
        contents: &[0u8; 64],
        usage: BufferUsages::UNIFORM,
    });
    let writeback_layout = BindGroupLayoutDescriptor::new(
        "nvf_wetness_writeback_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            ((6, texture_2d(unfiltered)),),
        ),
    );
    let darken_single_layout = BindGroupLayoutDescriptor::new(
        "nvf_wetness_darken_single_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, texture_depth_2d()),
                (2, texture_2d(unfiltered)),
                (5, uniform_buffer::<[Vec4; 4]>(false)),
                (7, texture_2d(unfiltered)),
            ),
        ),
    );
    let darken_multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_wetness_darken_multi_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, texture_depth_2d_multisampled()),
                (2, texture_2d(unfiltered)),
                (5, uniform_buffer::<[Vec4; 4]>(false)),
                (7, texture_2d(unfiltered)),
            ),
        ),
    );
    commands.insert_resource(WetnessPipelines {
        compute_single_layout,
        compute_multi_layout,
        writeback_layout,
        darken_single_layout,
        darken_multi_layout,
        fallback_skylight_uniform,
        shader: assets.load("embedded://nvforever/surface_wetness.wesl"),
        compute: HashMap::default(),
        writeback: None,
        darken: HashMap::default(),
    });
}

fn uniform_bytes(frame: WetnessFrame) -> [u8; UNIFORM_BYTES] {
    let vals = [
        frame.wetness,
        frame.rain_rate,
        frame.puddle_coverage,
        frame.porosity,
        frame.puddle_roughness,
        frame.water_height_bevy,
        frame.waterline_height,
        frame.time_secs,
        frame.sky_color[0],
        frame.sky_color[1],
        frame.sky_color[2],
        if frame.outdoors { 1.0 } else { 0.0 },
        frame.sun_dir[0],
        frame.sun_dir[1],
        frame.sun_dir[2],
        frame.sun_sheen,
    ];
    let mut out = [0u8; UNIFORM_BYTES];
    for (i, v) in vals.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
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

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare_wetness(
    mut commands: Commands,
    frame: Option<Res<WetnessFrame>>,
    mut views: Query<
        (
            Entity,
            &ViewTarget,
            Option<&ExtractedView>,
            Has<ExtractedCamera>,
            Option<&mut WetnessView>,
        ),
        With<NvfSurfaceBuffer>,
    >,
    stale: Query<Entity, (With<WetnessView>, Or<(Without<NvfSurfaceBuffer>, Without<ViewTarget>)>)>,
    mut pipelines: ResMut<WetnessPipelines>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
    mut textures: ResMut<TextureCache>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
) {
    for entity in &stale {
        commands.entity(entity).remove::<WetnessView>();
    }
    let frame = frame.as_deref().copied().unwrap_or_default();
    if !frame.active {
        for (entity, .., held) in &mut views {
            if held.is_some() {
                commands.entity(entity).remove::<WetnessView>();
            }
        }
        return;
    }

    let bytes = uniform_bytes(frame);
    if pipelines.writeback.is_none() {
        pipelines.writeback = Some(cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_wetness_writeback".into()),
            layout: vec![pipelines.writeback_layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: pipelines.shader.clone(),
                entry_point: Some("wetness_writeback".into()),
                targets: vec![Some(ColorTargetState {
                    format: SURFACE_0_FORMAT,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }));
    }

    for (entity, target, extracted_view, camera, held) in &mut views {
        if !camera || extracted_view.is_none() || target.main_texture_format() != HDR_FORMAT {
            if held.is_some() {
                commands.entity(entity).remove::<WetnessView>();
            }
            continue;
        }
        let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
        let multi = samples > 1;
        if !pipelines.compute.contains_key(&multi) {
            let mut defs = Vec::new();
            if multi {
                defs.push(ShaderDefVal::from("MULTISAMPLED"));
            }
            let layout = if multi {
                &pipelines.compute_multi_layout
            } else {
                &pipelines.compute_single_layout
            };
            let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(if multi { "nvf_wetness_compute_msaa" } else { "nvf_wetness_compute" }.into()),
                layout: vec![layout.clone()],
                vertex: fullscreen.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: pipelines.shader.clone(),
                    entry_point: Some("wetness_compute".into()),
                    shader_defs: defs,
                    targets: vec![
                        Some(ColorTargetState {
                            format: SURFACE_0_FORMAT,
                            blend: None,
                            write_mask: ColorWrites::ALL,
                        }),
                        Some(ColorTargetState {
                            format: FILM_FORMAT,
                            blend: None,
                            write_mask: ColorWrites::ALL,
                        }),
                    ],
                    ..default()
                }),
                ..default()
            });
            pipelines.compute.insert(multi, id);
        }
        let dk_key = (samples, frame.debug_view);
        if !pipelines.darken.contains_key(&dk_key) {
            let mut defs = Vec::new();
            if multi {
                defs.push(ShaderDefVal::from("MULTISAMPLED"));
            }
            if frame.debug_view {
                defs.push(ShaderDefVal::from("WETNESS_DEBUG"));
            }
            let layout = if multi {
                &pipelines.darken_multi_layout
            } else {
                &pipelines.darken_single_layout
            };
            let blend = if frame.debug_view { None } else { Some(WET_DARKEN_BLEND) };
            let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("nvf_wetness_darken_{}x{}", samples, if frame.debug_view { "_dbg" } else { "" }).into()),
                layout: vec![layout.clone()],
                vertex: fullscreen.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: pipelines.shader.clone(),
                    entry_point: Some("wetness_darken".into()),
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
            pipelines.darken.insert(dk_key, id);
        }

        let main_size = target.main_texture().size();
        let make = |label: &'static str, format: TextureFormat| {
            TextureDescriptor {
                label: Some(label),
                size: main_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }
        };
        let updated_s0 = textures.get(&device, make("nvf_wetness_surface_0", SURFACE_0_FORMAT));
        let film = textures.get(&device, make("nvf_wetness_film", FILM_FORMAT));
        match held {
            Some(mut held) => {
                queue.write_buffer(&held.uniform, 0, &bytes);
                held.updated_s0 = updated_s0;
                held.film = film;
            }
            None => {
                let uniform = device.create_buffer_with_data(&BufferInitDescriptor {
                    label: Some("nvf_wetness_uniform"),
                    contents: &bytes,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                });
                commands.entity(entity).insert(WetnessView { updated_s0, film, uniform });
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn wetness_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &ViewPrepassTextures,
        &NvfSurfaceBuffer,
        &WetnessView,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
    )>,
    frame: Option<Res<WetnessFrame>>,
    pipelines: Res<WetnessPipelines>,
    skylight: Option<Res<crate::skylighting::SkylightingWetnessBindings>>,
    fallback_image: Res<FallbackImage>,
    view_uniforms: Res<ViewUniforms>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let frame = frame.as_deref().copied().unwrap_or_default();
    if !frame.active {
        return;
    }
    let (target, extracted_view, prepass, buffer, wet_view, offset, over) = view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    let multi = samples > 1;
    let main_size = target.main_texture().size();
    if buffer.attachments(main_size, samples).is_err()
        || wet_view.updated_s0.texture.size() != main_size
        || wet_view.film.texture.size() != main_size
    {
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
    let Some(compute_pipe) = pipelines.compute.get(&multi).and_then(|id| cache.get_render_pipeline(*id)) else { return };
    let Some(writeback_pipe) = pipelines.writeback.and_then(|id| cache.get_render_pipeline(id)) else { return };
    let Some(darken_pipe) = pipelines.darken.get(&(samples, frame.debug_view)).and_then(|id| cache.get_render_pipeline(*id)) else { return };

    let main_2d = UVec2::new(main_size.width, main_size.height);
    let (mp_origin, mp_rect) = main_pass_rect(extracted_view.viewport, over.map(|o| o.0), main_2d);
    let compute_layout = cache.get_bind_group_layout(if multi {
        &pipelines.compute_multi_layout
    } else {
        &pipelines.compute_single_layout
    });
    let wb_layout = cache.get_bind_group_layout(&pipelines.writeback_layout);
    let darken_layout = cache.get_bind_group_layout(if multi {
        &pipelines.darken_multi_layout
    } else {
        &pipelines.darken_single_layout
    });

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_wetness");

    // 1. Compute updated wet surface_0 (normals + puddle roughness) and wet_film mask.
    let (sky_u, sky_tex, sky_samp) = match skylight.as_deref() {
        Some(s) => (s.uniform.as_entire_binding(), &s.texture, &s.sampler),
        None => (
            pipelines.fallback_skylight_uniform.as_entire_binding(),
            &fallback_image.d2.texture_view,
            &fallback_image.d2.sampler,
        ),
    };
    let compute_group = device.create_bind_group(
        "nvf_wetness_compute_group",
        &compute_layout,
        &BindGroupEntries::with_indices((
            (0, view_binding.clone()),
            (1, &depth.texture.default_view),
            (2, surface_0),
            (3, surface_1),
            (4, surface_2),
            (5, wet_view.uniform.as_entire_binding()),
            (8, sky_u),
            (9, sky_tex),
            (10, sky_samp),
        )),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_wetness_compute"),
        color_attachments: &[
            Some(RenderPassColorAttachment {
                view: &wet_view.updated_s0.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
            }),
            Some(RenderPassColorAttachment {
                view: &wet_view.film.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
            }),
        ],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
    pass.set_pipeline(compute_pipe);
    pass.set_bind_group(0, &compute_group, &[offset.offset]);
    pass.draw(0..3, 0..1);
    drop(pass);

    // 2. Write updated surface_0 back into `NvfSurfaceBuffer` resolved target 0 so downstream
    // SSR, SSGI, and G-buffer debug views automatically observe flattened puddles & rain ripples.
    let wb_group = device.create_bind_group(
        "nvf_wetness_writeback_group",
        &wb_layout,
        &BindGroupEntries::with_indices(((6, &wet_view.updated_s0.default_view),)),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_wetness_writeback"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: surface_0,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
    pass.set_pipeline(writeback_pipe);
    pass.set_bind_group(0, &wb_group, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);

    // 3. Apply porosity darkening + wet Fresnel sky/sun sheen onto ViewTarget.
    let darken_group = device.create_bind_group(
        "nvf_wetness_darken_group",
        &darken_layout,
        &BindGroupEntries::with_indices((
            (0, view_binding.clone()),
            (1, &depth.texture.default_view),
            (2, surface_0),
            (5, wet_view.uniform.as_entire_binding()),
            (7, &wet_view.film.default_view),
        )),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_wetness_darken"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_rect.x, mp_rect.y);
    pass.set_pipeline(darken_pipe);
    pass.set_bind_group(0, &darken_group, &[offset.offset]);
    pass.draw(0..3, 0..1);
    drop(pass);

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_bytes_match_layout() {
        let bytes = uniform_bytes(WetnessFrame { active: true, wetness: 0.8, ..default() });
        assert_eq!(bytes.len(), UNIFORM_BYTES);
        assert!((f32::from_le_bytes(bytes[0..4].try_into().unwrap()) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn shader_composes_for_single_msaa_and_debug() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/surface_wetness", include_str!("../surface_wetness.wesl")),
            ("nvf_assets/surface_buffer", include_str!("../../../nvf-assets/src/surface_buffer.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../../nvf-assets/src/first_person_depth.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        for (multi, dbg) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut defs = Vec::new();
            if multi { defs.push(ShaderDefVal::from("MULTISAMPLED")); }
            if dbg { defs.push(ShaderDefVal::from("WETNESS_DEBUG")); }
            let wgsl = compose(&modules, "embedded://nvforever/surface_wetness.wesl", &defs);
            assert!(wgsl.contains("wetness_compute") && wgsl.contains("wetness_darken"), "multi={multi} dbg={dbg}");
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
