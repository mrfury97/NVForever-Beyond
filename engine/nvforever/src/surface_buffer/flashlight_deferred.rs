//! Deferred PBR Tactical Flashlight (Phase G4b).
//!
//! Computes a physically-based GGX + Burley spotlight directly from the 3-target G-buffer
//! (`nvf_surface_0/1/2`, already updated with wet puddle normals/roughness by `wetness_pass`)
//! and reverse-Z depth buffer, complete with:
//! - Karis sphere area light + Kulla-Conty multi-scatter energy compensation
//! - Procedural optical reflector lens cookie
//! - Screen-space contact shadow ray march
//! - Analytical ray-cone volumetric beam shaft
//! - Seamless tracking of NVForever's Pip-Boy/Tactical Flashlight (`PlayerFlashlightSnapshot`,
//!   including weapon-attach, `BetterFlashlightNVSE.ini` battery flicker/warmup, and Tweaks color)
//!   plus an optional `always_on_preview` mode in the `O` Vegas Shaders overlay.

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
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent,
    BlendFactor, BlendOperation, BlendState, Buffer, BufferInitDescriptor, BufferUsages,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState, MultisampleState,
    PipelineCache, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, TextureFormat,
    TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::fly::FlyCam;

const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const UNIFORM_VEC4S: usize = 9; // 144 bytes
const NEAR_FADE_UNITS: f32 = 45.0;
const BULB_RADIUS_UNITS: f32 = 2.0;
const GOLDEN_RATIO_CONJ: f32 = 0.618_034;

/// Additive HDR light accumulation (`src * 1 + dst * 1`, preserving dst alpha).
const ADDITIVE_HDR_BLEND: BlendState = BlendState {
    color: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    },
    alpha: BlendComponent {
        src_factor: BlendFactor::Zero,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    },
};

/// Atomic flag read by `flashlight::sync` so the legacy forward Bevy `SpotLight` is suppressed
/// (zero intensity, no redundant spot shadow pass) while Deferred PBR Flashlight handles lighting.
static REPLACES_FORWARD_SPOT: AtomicBool = AtomicBool::new(false);

pub(crate) fn replaces_forward_spot() -> bool {
    REPLACES_FORWARD_SPOT.load(Ordering::Relaxed)
}

/// Snapshot of the player's gameplay flashlight written every frame by `flashlight::sync`.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct PlayerFlashlightSnapshot {
    pub on: bool,
    pub is_spot: bool,
    pub position: Vec3,
    pub direction: Vec3,
    pub color_linear: Vec3,
    /// Relative multiplier from `BetterFlashlightNVSE.ini` warmup/flicker and Tweaks brightness
    /// normalized against `flashlight::BRIGHTNESS`.
    pub brightness_scale: f32,
}

/// Live tuning for Deferred PBR Tactical Flashlight (driven by `shader_overlay`).
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub struct FlashlightDeferredTuning {
    pub enabled: bool,
    pub always_on_preview: bool,
    pub replace_forward_spot: bool,
    pub intensity: f32,
    pub range: f32,
    pub outer_angle_deg: f32,
    pub inner_ratio: f32,
    pub falloff: f32,
    pub hotspot_limit: f32,
    pub cookie_strength: f32,
    pub contact_shadows: f32,
    pub volumetric_intensity: f32,
    pub debug_view: bool,
}

impl Default for FlashlightDeferredTuning {
    fn default() -> Self {
        Self {
            enabled: false,
            always_on_preview: false,
            replace_forward_spot: true,
            intensity: 2.2,
            range: 2400.0,
            outer_angle_deg: 28.0,
            inner_ratio: 0.48,
            falloff: 4.0,
            hotspot_limit: 1.6,
            cookie_strength: 0.70,
            contact_shadows: 0.85,
            volumetric_intensity: 0.35,
            debug_view: false,
        }
    }
}

/// Per-frame resolved flashlight pose & lighting parameters extracted into the render world.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, PartialEq)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct FlashlightDeferredFrame {
    pub active: bool,
    pub debug_view: bool,
    pub position: Vec3,
    pub direction: Vec3,
    pub color_linear: Vec3,
    pub intensity: f32,
    pub range: f32,
    pub outer_angle_deg: f32,
    pub inner_angle_deg: f32,
    pub falloff: f32,
    pub hotspot_limit: f32,
    pub cookie_strength: f32,
    pub contact_shadows: f32,
    pub volumetric_intensity: f32,
}

impl Default for FlashlightDeferredFrame {
    fn default() -> Self {
        Self {
            active: false,
            debug_view: false,
            position: Vec3::ZERO,
            direction: Vec3::NEG_Z,
            color_linear: Vec3::new(1.0, 0.90, 0.74),
            intensity: 2.2,
            range: 2400.0,
            outer_angle_deg: 28.0,
            inner_angle_deg: 13.4,
            falloff: 4.0,
            hotspot_limit: 1.6,
            cookie_strength: 0.70,
            contact_shadows: 0.85,
            volumetric_intensity: 0.35,
        }
    }
}

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct FlashlightDeferredPassSet;

pub(super) fn build_main(app: &mut App) {
    app.init_resource::<PlayerFlashlightSnapshot>()
        .init_resource::<FlashlightDeferredTuning>()
        .init_resource::<FlashlightDeferredFrame>()
        .add_plugins((
            ExtractResourcePlugin::<FlashlightDeferredTuning>::default(),
            ExtractResourcePlugin::<FlashlightDeferredFrame>::default(),
        ))
        .add_systems(PostUpdate, update_flashlight_deferred);
}

pub(super) fn build_render(render_app: &mut SubApp) {
    render_app
        .init_resource::<FlashlightFrameCounter>()
        .add_systems(RenderStartup, init_pipelines)
        .add_systems(
            Render,
            prepare_flashlight_deferred
                .in_set(RenderSystems::PrepareResources)
                .after(super::prepare),
        )
        .add_systems(
            Core3d,
            flashlight_deferred_pass
                .in_set(FlashlightDeferredPassSet)
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .after(super::wetness::WetnessPassSet)
                .after(crate::sss::screen::ScreenSssPass)
                .before(super::skin_sss::SkinSssPassSet)
                .before(bevy::pbr::main_transmissive_pass_3d)
                .before(crate::fsr::capture_opaque),
        );
}

fn update_flashlight_deferred(
    tuning: Res<FlashlightDeferredTuning>,
    snapshot: Res<PlayerFlashlightSnapshot>,
    cams: Query<&Transform, With<FlyCam>>,
    mut frame: ResMut<FlashlightDeferredFrame>,
    mut live: ResMut<super::SurfaceBufferLiveConsumers>,
) {
    let snapshot_spot_on = snapshot.on && snapshot.is_spot;
    let want_light = tuning.enabled && (snapshot_spot_on || tuning.always_on_preview);
    let active = want_light || tuning.debug_view;

    // Request G-buffer whenever the feature is enabled (or debug view is active) so toggling the
    // Pip-Boy flashlight via Tab never causes a mid-gameplay pipeline hitch.
    let demand_gbuf = tuning.enabled || tuning.debug_view;
    if live.flashlight != demand_gbuf {
        live.flashlight = demand_gbuf;
    }

    REPLACES_FORWARD_SPOT.store(
        tuning.enabled && tuning.replace_forward_spot,
        Ordering::Relaxed,
    );

    let (position, direction, color_linear, scale) = if snapshot_spot_on && snapshot.direction.length_squared() > 0.25 {
        (
            snapshot.position,
            snapshot.direction.normalize(),
            snapshot.color_linear,
            snapshot.brightness_scale.max(0.0),
        )
    } else if let Some(cam) = cams.iter().next() {
        let fwd = cam.forward().as_vec3();
        let right = cam.right().as_vec3();
        let up = cam.up().as_vec3();
        // Slight shoulder/tactical mount offset so contact shadows read clearly off walls & props.
        let pos = cam.translation + right * 7.5 - up * 6.5 + fwd * 8.0;
        let warm = crate::lights::display_color(
            crate::flashlight::COLOUR_RGB.map(|c| f32::from(c) / 255.0),
        )
        .to_linear();
        (pos, fwd, Vec3::new(warm.red, warm.green, warm.blue), 1.0)
    } else {
        (Vec3::ZERO, Vec3::NEG_Z, Vec3::new(1.0, 0.90, 0.74), 1.0)
    };

    let outer_deg = tuning.outer_angle_deg.clamp(10.0, 60.0);
    let inner_deg = (outer_deg * tuning.inner_ratio.clamp(0.10, 0.95)).min(outer_deg - 0.5);

    *frame = FlashlightDeferredFrame {
        active,
        debug_view: tuning.debug_view,
        position,
        direction,
        color_linear,
        intensity: (tuning.intensity.clamp(0.1, 10.0) * scale).max(0.0),
        range: tuning.range.clamp(200.0, 6000.0),
        outer_angle_deg: outer_deg,
        inner_angle_deg: inner_deg,
        falloff: tuning.falloff.clamp(0.0, 12.0),
        hotspot_limit: tuning.hotspot_limit.clamp(0.0, 5.0),
        cookie_strength: tuning.cookie_strength.clamp(0.0, 1.0),
        contact_shadows: tuning.contact_shadows.clamp(0.0, 1.0),
        volumetric_intensity: tuning.volumetric_intensity.clamp(0.0, 2.0),
    };
}

/// Build an orthonormal `(side, up)` basis perpendicular to normalized `dir`.
pub(crate) fn cone_basis(dir: Vec3) -> (Vec3, Vec3) {
    let dir = dir.normalize_or_zero();
    let ref_up = if dir.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
    let side = dir.cross(ref_up).normalize_or_zero();
    let up = side.cross(dir).normalize_or_zero();
    (side, up)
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

pub(crate) fn pack_uniform(
    frame: &FlashlightDeferredFrame,
    rect: Vec4,
    near: f32,
    samples: u32,
    frame_jitter: f32,
) -> [Vec4; UNIFORM_VEC4S] {
    let dir = frame.direction.normalize_or_zero();
    let (side, up) = cone_basis(dir);
    let outer_rad = frame.outer_angle_deg.clamp(5.0, 75.0).to_radians();
    let inner_rad = frame
        .inner_angle_deg
        .clamp(1.0, frame.outer_angle_deg - 0.25)
        .to_radians();
    let cos_outer = outer_rad.cos();
    let cos_inner = inner_rad.cos().max(cos_outer + 1e-4);
    let sin_outer = (1.0 - cos_outer * cos_outer).max(1e-5).sqrt();
    let inv_tan = cos_outer / sin_outer;

    let rw = (rect.z - rect.x).max(1.0);
    let rh = (rect.w - rect.y).max(1.0);

    [
        Vec4::new(frame.position.x, frame.position.y, frame.position.z, frame.range),
        Vec4::new(dir.x, dir.y, dir.z, cos_outer),
        Vec4::new(side.x, side.y, side.z, cos_inner),
        Vec4::new(up.x, up.y, up.z, inv_tan),
        Vec4::new(
            frame.color_linear.x,
            frame.color_linear.y,
            frame.color_linear.z,
            frame.intensity,
        ),
        Vec4::new(
            frame.falloff,
            NEAR_FADE_UNITS,
            frame.hotspot_limit,
            frame.cookie_strength,
        ),
        Vec4::new(
            frame.contact_shadows,
            frame.volumetric_intensity,
            samples as f32,
            BULB_RADIUS_UNITS,
        ),
        rect,
        Vec4::new(1.0 / rw, 1.0 / rh, near.max(1e-4), frame_jitter),
    ]
}

fn main_pass_rect(viewport: UVec4, res_override: Option<UVec2>, main: UVec2) -> (UVec2, UVec2) {
    let origin = viewport.xy().min(main);
    let size = res_override.unwrap_or(viewport.zw()).min(main.saturating_sub(origin));
    (origin, size)
}

#[derive(Resource, Default)]
struct FlashlightFrameCounter(u32);

#[derive(Resource)]
struct FlashlightPipelines {
    single_layout: BindGroupLayoutDescriptor,
    multi_layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    /// Keyed by `(msaa_samples, debug_mode)`.
    pipes: HashMap<(u32, bool), CachedRenderPipelineId>,
}

#[derive(Component)]
struct FlashlightView {
    uniform: Buffer,
}

fn init_pipelines(mut commands: Commands, assets: Res<AssetServer>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let single_layout = BindGroupLayoutDescriptor::new(
        "nvf_flashlight_single_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
            ),
        ),
    );
    let multi_layout = BindGroupLayoutDescriptor::new(
        "nvf_flashlight_multi_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true),
                texture_depth_2d_multisampled(),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer::<[Vec4; UNIFORM_VEC4S]>(false),
                texture_2d_multisampled(unfiltered),
            ),
        ),
    );
    let shader = assets.load("embedded://nvforever/surface_flashlight.wesl");
    commands.insert_resource(FlashlightPipelines {
        single_layout,
        multi_layout,
        shader,
        pipes: HashMap::default(),
    });
}

fn ensure_pipeline(
    pipelines: &mut FlashlightPipelines,
    cache: &PipelineCache,
    fullscreen: &FullscreenShader,
    samples: u32,
    debug: bool,
) -> CachedRenderPipelineId {
    let key = (samples, debug);
    if let Some(&id) = pipelines.pipes.get(&key) {
        return id;
    }
    let multisampled = samples > 1;
    let mut defs = Vec::new();
    if multisampled {
        defs.push(ShaderDefVal::from("MULTISAMPLED"));
    }
    if debug {
        defs.push(ShaderDefVal::from("DEBUG_VIEW"));
    }
    let layout = if multisampled {
        pipelines.multi_layout.clone()
    } else {
        pipelines.single_layout.clone()
    };
    let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("nvf_flashlight_deferred_pipeline".into()),
        layout: vec![layout],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: pipelines.shader.clone(),
            entry_point: Some("flashlight_deferred".into()),
            shader_defs: defs,
            targets: vec![Some(ColorTargetState {
                format: HDR_FORMAT,
                blend: if debug { None } else { Some(ADDITIVE_HDR_BLEND) },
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
    pipelines.pipes.insert(key, id);
    id
}

#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn prepare_flashlight_deferred(
    mut commands: Commands,
    frame: Option<Res<FlashlightDeferredFrame>>,
    mut counter: ResMut<FlashlightFrameCounter>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut pipelines: ResMut<FlashlightPipelines>,
    cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
    views: Query<(
        Entity,
        &ExtractedView,
        &Msaa,
        Option<&ExtractedCamera>,
        Option<&NvfSurfaceBuffer>,
        Option<&MainPassResolutionOverride>,
        Option<&FlashlightView>,
    )>,
) {
    counter.0 = counter.0.wrapping_add(1);
    let frame = frame.as_deref().copied().unwrap_or_default();

    for (entity, view, msaa, cam, buf, res_override, existing) in &views {
        if !frame.active {
            if existing.is_some() {
                commands.entity(entity).remove::<FlashlightView>();
            }
            continue;
        }
        let Some(buf) = buf else {
            if existing.is_some() {
                commands.entity(entity).remove::<FlashlightView>();
            }
            continue;
        };
        if buf.textures.len() < 3 || !cam.is_some_and(|c| c.hdr) {
            if existing.is_some() {
                commands.entity(entity).remove::<FlashlightView>();
            }
            continue;
        }
        let near = view.clip_from_view.w_axis.z;
        let perspective = view.clip_from_view.w_axis.w == 0.0;
        if !perspective || near <= 0.0 {
            continue;
        }
        let size = buf.textures[0].resolved.texture.size();
        if size.width == 0 || size.height == 0 {
            continue;
        }
        let samples = msaa.samples();
        ensure_pipeline(&mut pipelines, &cache, &fullscreen, samples, frame.debug_view);

        let full = UVec2::new(size.width, size.height);
        let (mp_origin, mp_size) = main_pass_rect(view.viewport, res_override.map(|r| r.0), full);
        let rect = Vec4::new(
            mp_origin.x as f32,
            mp_origin.y as f32,
            (mp_origin.x + mp_size.x) as f32,
            (mp_origin.y + mp_size.y) as f32,
        );
        // Only temporally jitter on single-sample views (TAA/DLSS/FSR) to keep MSAA noise-free.
        let jitter = if samples > 1 {
            0.0
        } else {
            ((counter.0 & 63) as f32 * GOLDEN_RATIO_CONJ).fract()
        };
        let data = pack_uniform(&frame, rect, near, samples, jitter);
        let bytes = vec4s_to_bytes(&data);

        let uniform = if let Some(ex) = existing {
            queue.write_buffer(&ex.uniform, 0, &bytes);
            ex.uniform.clone()
        } else {
            device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("nvf_flashlight_deferred_uniform"),
                contents: &bytes,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            })
        };

        commands.entity(entity).insert(FlashlightView { uniform });
    }
}

#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn flashlight_deferred_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &ViewPrepassTextures,
        &NvfSurfaceBuffer,
        &FlashlightView,
        &ViewUniformOffset,
        Option<&MainPassResolutionOverride>,
    )>,
    frame: Option<Res<FlashlightDeferredFrame>>,
    pipelines: Res<FlashlightPipelines>,
    cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    mut ctx: RenderContext,
) {
    let Some(frame) = frame.as_deref() else { return };
    if !frame.active {
        return;
    }
    let (target, extracted_view, prepass, buffer, fl_view, view_offset, res_override) =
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
    let Some(&pipe_id) = pipelines.pipes.get(&(samples, frame.debug_view)) else { return };
    let Some(pipe) = cache.get_render_pipeline(pipe_id) else { return };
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

    let bg = if multisampled {
        let Some(s0_ms) = buffer.textures.first().and_then(|t| t.multisampled.as_ref()) else {
            return;
        };
        if s0_ms.texture.sample_count() != samples || s0_ms.texture.size() != main_size {
            return;
        }
        let layout = cache.get_bind_group_layout(&pipelines.multi_layout);
        ctx.render_device().create_bind_group(
            "nvf_flashlight_deferred_msaa_bg",
            &layout,
            &BindGroupEntries::sequential((
                view_binding,
                &depth_tex.texture.default_view,
                s0_view,
                s1_view,
                s2_view,
                fl_view.uniform.as_entire_binding(),
                &s0_ms.default_view,
            )),
        )
    } else {
        let layout = cache.get_bind_group_layout(&pipelines.single_layout);
        ctx.render_device().create_bind_group(
            "nvf_flashlight_deferred_bg",
            &layout,
            &BindGroupEntries::sequential((
                view_binding,
                &depth_tex.texture.default_view,
                s0_view,
                s1_view,
                s2_view,
                fl_view.uniform.as_entire_binding(),
            )),
        )
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_flashlight_deferred");

    {
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_flashlight_deferred"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(mp_origin.x, mp_origin.y, mp_size.x, mp_size.y);
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bg, &[view_offset.offset]);
        pass.draw(0..3, 0..1);
    }

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cone_basis_is_orthonormal_for_any_direction() {
        for dir in [
            Vec3::NEG_Z,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::new(0.4, -0.7, 0.5).normalize(),
        ] {
            let (side, up) = cone_basis(dir);
            assert!((side.length() - 1.0).abs() < 1e-5);
            assert!((up.length() - 1.0).abs() < 1e-5);
            assert!(side.dot(dir).abs() < 1e-5);
            assert!(up.dot(dir).abs() < 1e-5);
            assert!(side.dot(up).abs() < 1e-5);
        }
    }

    #[test]
    fn uniform_packs_valid_cone_and_inv_tan() {
        let frame = FlashlightDeferredFrame {
            active: true,
            outer_angle_deg: 30.0,
            inner_angle_deg: 15.0,
            range: 2000.0,
            ..default()
        };
        let packed = pack_uniform(&frame, Vec4::new(0.0, 0.0, 1920.0, 1080.0), 0.1, 4, 0.25);
        assert_eq!(packed.len(), UNIFORM_VEC4S);
        assert!((packed[0].w - 2000.0).abs() < 1e-4);
        assert!(packed[2].w > packed[1].w, "cos_inner must exceed cos_outer");
        let expected_inv_tan = 30.0_f32.to_radians().cos() / 30.0_f32.to_radians().sin();
        assert!((packed[3].w - expected_inv_tan).abs() < 1e-5);
    }

    #[test]
    fn surface_flashlight_wesl_validates_all_variants() {
        use crate::mesh_blend_shader_tests::{compose, vendored_modules};
        let mut modules = vendored_modules();
        for (name, source) in [
            ("nvforever/surface_flashlight", include_str!("../surface_flashlight.wesl")),
            ("nvf_assets/surface_buffer", include_str!("../../../nvf-assets/src/surface_buffer.wesl")),
            ("nvf_assets/first_person_depth", include_str!("../../../nvf-assets/src/first_person_depth.wesl")),
        ] {
            modules.push((format!("embedded://{name}.wesl"), source.into()));
        }
        for (multi, dbg) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut defs = Vec::new();
            if multi {
                defs.push(ShaderDefVal::from("MULTISAMPLED"));
            }
            if dbg {
                defs.push(ShaderDefVal::from("DEBUG_VIEW"));
            }
            let wgsl = compose(&modules, "embedded://nvforever/surface_flashlight.wesl", &defs);
            assert!(wgsl.contains("flashlight_deferred"), "multi={multi} dbg={dbg}");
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
