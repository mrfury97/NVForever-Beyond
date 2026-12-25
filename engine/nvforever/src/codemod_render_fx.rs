//! Code Mods 0.3 Pillar 3 (`render-fx` / `render.shader`) engine adapter (`engine/nvforever`).
//!
//! Implements:
//! 1. **Naga-validated sandboxed WGSL post-process shaders** executed in a real Bevy
//!    `Core3dSystems::PostProcess` render pass on the main camera by default or an
//!    explicitly selected owned RTT. The host admits only sandboxed, re-emitted WGSL
//!    for both depth variants before assigning an owned handle.
//! 2. **Secondary Render-to-Texture (RTT) `Camera3d`s** rendering into bounded
//!    `64..=512` `Rgba8UnormSrgb` `Image`s throttled at `update-hz`, wired live to both
//!    2D PiP HUD frames (`bind-render-camera-to-hud`) and in-world `.glb`/`procedural:*`
//!    mesh materials (`bind-render-camera-to-mesh`).
//! 3. **Layered PBR Material Overrides** folding deterministically from per-entity
//!    unpatched `StandardMaterial` snapshots (never compounding across frames/re-folds)
//!    and restoring exact original materials on clear or `OwnerRetired`.

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::fullscreen_material::fullscreen_material_system;
use bevy::core_pipeline::prepass::{DepthPrepass, ViewPrepassTextures};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer,
    BufferDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    Extent3d, FilterMode, FragmentState, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::window::PrimaryWindow;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b1::Rgba;
use fnv_codemod::phase3c::{
    MaterialOverrideSpec, MaterialTarget, MAX_GLOBAL_POST_SHADERS,
};
use nvf_assets::NifMaterial;
use nvf_play::codemod_p2a::fnv_codemod;
use nvf_play::codemod_p3c::{ActiveMaterialLayer, Phase3cBridge, Phase3cEngineOp};
use nvf_play::hud::HudView;
use nvf_play::RefVisual;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::codemod_vfx::CodemodVfxState;
use crate::fly::FlyCam;
use crate::imagespace::ImageSpaceGrade;
use crate::reflection::{ReflectionCamera, WATER_LAYER};
use crate::volumetric_clouds::FLAT_CLOUD_LAYER;

/// Uniform buffer size in bytes for `ModPostUniforms`:
/// `time: f32` (4) + `dt: f32` (4) + `resolution: vec2<f32>` (8) + `params: array<vec4<f32>, 8>` (128) = 144.
const MOD_POST_UNIFORM_BYTES: u64 = 144;

/// Uniform buffer size in bytes for `ModPostCamera` [design, #6713]:
/// `forward` (16) + `right` (16) + `up` (16) + `position` (16) = 64.
const MOD_POST_CAMERA_BYTES: u64 = 64;

/// Marker component on secondary RTT cameras spawned by `render-fx`.
#[derive(Component)]
pub struct CodemodRttCamera;

/// Marker component on the HUD PiP root container for `bind-render-camera-to-hud`.
#[derive(Component)]
pub struct CodemodHudRttRoot;

// ---------------------------------------------------------------------------
// 2. Extracted Component & Render World Post-Process Pass
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ActivePostPass {
    slot: usize,
    shader: Handle<Shader>,
    shader_msaa: Handle<Shader>,
    params: [f32; 32],
    time: f32,
    dt: f32,
    resolution: [f32; 2],
}

/// Extracted onto the main camera or the specific owner-selected RTT camera.
#[derive(Component, Clone, Default, ExtractComponent)]
#[extract_app(RenderApp)]
struct CodemodPostShaders {
    passes: Vec<ActivePostPass>,
}

#[derive(Resource)]
struct CodemodPostPipelines {
    layout_single: BindGroupLayoutDescriptor,
    layout_msaa: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fallback_depth_view: TextureView,
    vertex: bevy::render::render_resource::VertexState,
    by_shader_format: HashMap<(AssetId<Shader>, TextureFormat, bool), CachedRenderPipelineId>,
    uniform_bufs: Vec<Buffer>,
    camera_bufs: Vec<Buffer>,
}

fn init_codemod_post_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
) {
    let layout_single = BindGroupLayoutDescriptor::new(
        "codemod_post_fx_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, std::num::NonZeroU64::new(MOD_POST_UNIFORM_BYTES)),
                texture_depth_2d(),
                uniform_buffer_sized(false, std::num::NonZeroU64::new(MOD_POST_CAMERA_BYTES)),
            ),
        ),
    );
    let layout_msaa = BindGroupLayoutDescriptor::new(
        "codemod_post_fx_layout_msaa",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, std::num::NonZeroU64::new(MOD_POST_UNIFORM_BYTES)),
                texture_depth_2d_multisampled(),
                uniform_buffer_sized(false, std::num::NonZeroU64::new(MOD_POST_CAMERA_BYTES)),
            ),
        ),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });
    // 1x1 Depth32Float fallback (zero-initialized -> reversed-Z sky = 0.0) for views without a prepass.
    let fallback_depth_tex = device.create_texture(&TextureDescriptor {
        label: Some("codemod_post_fx_fallback_depth"),
        size: Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Depth32Float,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let fallback_depth_view = fallback_depth_tex.create_view(&TextureViewDescriptor {
        aspect: TextureAspect::DepthOnly,
        ..default()
    });
    let mut uniform_bufs = Vec::with_capacity(MAX_GLOBAL_POST_SHADERS);
    let mut camera_bufs = Vec::with_capacity(MAX_GLOBAL_POST_SHADERS);
    for _ in 0..MAX_GLOBAL_POST_SHADERS {
        uniform_bufs.push(device.create_buffer(&BufferDescriptor {
            label: Some("codemod_post_fx_uniform"),
            size: MOD_POST_UNIFORM_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        camera_bufs.push(device.create_buffer(&BufferDescriptor {
            label: Some("codemod_post_fx_camera"),
            size: MOD_POST_CAMERA_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    commands.insert_resource(CodemodPostPipelines {
        layout_single,
        layout_msaa,
        sampler,
        fallback_depth_view,
        vertex: fullscreen.to_vertex_state(),
        by_shader_format: HashMap::new(),
        uniform_bufs,
        camera_bufs,
    });
}

fn prepare_codemod_post_pipelines(
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<CodemodPostPipelines>,
    views: Query<(&ExtractedView, &CodemodPostShaders, Option<&ViewPrepassTextures>)>,
) {
    let mut live_ids: BTreeSet<AssetId<Shader>> = BTreeSet::new();
    for (view, post, prepass) in &views {
        let format = view.target_format;
        let multisampled = prepass
            .and_then(crate::ssao::depth_multisampled)
            .unwrap_or(false);
        for pass in post.passes.iter().take(MAX_GLOBAL_POST_SHADERS) {
            let shader = if multisampled {
                &pass.shader_msaa
            } else {
                &pass.shader
            };
            let shader_id = shader.id();
            live_ids.insert(shader_id);
            let key = (shader_id, format, multisampled);
            if !pipelines.by_shader_format.contains_key(&key) {
                let layout = if multisampled {
                    pipelines.layout_msaa.clone()
                } else {
                    pipelines.layout_single.clone()
                };
                let desc = RenderPipelineDescriptor {
                    label: Some("codemod_post_fx_pipeline".into()),
                    layout: vec![layout],
                    vertex: pipelines.vertex.clone(),
                    fragment: Some(FragmentState {
                        shader: shader.clone(),
                        entry_point: Some("fs_main".into()),
                        targets: vec![Some(ColorTargetState {
                            format,
                            blend: None,
                            write_mask: ColorWrites::ALL,
                        })],
                        ..default()
                    }),
                    ..default()
                };
                let pid = cache.queue_render_pipeline(desc);
                pipelines.by_shader_format.insert(key, pid);
            }
        }
    }
    // Hot-remove stale cached pipeline entries when shaders are unloaded/reloaded.
    pipelines
        .by_shader_format
        .retain(|(id, _, _), _| live_ids.contains(id));
}

fn build_mod_post_camera_bytes(
    extracted: &ExtractedView,
    has_depth: bool,
) -> [u8; MOD_POST_CAMERA_BYTES as usize] {
    let xf = extracted.world_from_view;
    let fwd = crate::world::bevy_to_game(xf.forward().as_vec3()).normalize_or_zero();
    let right = crate::world::bevy_to_game(xf.right().as_vec3()).normalize_or_zero();
    let up = crate::world::bevy_to_game(xf.up().as_vec3()).normalize_or_zero();
    let pos = crate::world::bevy_to_game(xf.translation());
    let m = extracted.clip_from_view;
    let py = m.y_axis.y.abs();
    let px = m.x_axis.x.abs();
    let tan_half_fov = if py > 1e-5 {
        (1.0 / py).clamp(0.05, 4.0)
    } else {
        0.57735027
    };
    let aspect = if px > 1e-5 && py > 1e-5 {
        (py / px).clamp(0.25, 8.0)
    } else {
        let w = extracted.viewport.z.max(1) as f32;
        let h = extracted.viewport.w.max(1) as f32;
        (w / h).clamp(0.25, 8.0)
    };
    let near = m.w_axis.z.abs();
    let vals = [
        fwd.x,
        fwd.y,
        fwd.z,
        tan_half_fov,
        right.x,
        right.y,
        right.z,
        aspect,
        up.x,
        up.y,
        up.z,
        if has_depth { 1.0 } else { 0.0 },
        pos.x,
        pos.y,
        pos.z,
        near,
    ];
    let mut bytes = [0u8; MOD_POST_CAMERA_BYTES as usize];
    for (i, v) in vals.iter().enumerate() {
        let off = i * 4;
        bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn codemod_post_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &CodemodPostShaders,
        Option<&ViewPrepassTextures>,
    )>,
    pipelines: Res<CodemodPostPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let (target, extracted, post, prepass) = view.into_inner();
    if post.passes.is_empty() {
        return;
    }
    let format = extracted.target_format;
    if !crate::ssao::format_matches(target, format) {
        return;
    }
    let (depth_view, multisampled, has_depth) = match prepass
        .and_then(|p| p.depth_only_view().zip(crate::ssao::depth_multisampled(p)))
    {
        Some((view, msaa)) => (view, msaa, true),
        None => (&pipelines.fallback_depth_view, false, false),
    };
    let layout = cache.get_bind_group_layout(if multisampled {
        &pipelines.layout_msaa
    } else {
        &pipelines.layout_single
    });
    let cam_bytes = build_mod_post_camera_bytes(extracted, has_depth);
    // Slot numbers are global: writes queued for a second camera must never
    // overwrite the uniforms of the first before submission.
    for pass_spec in &post.passes {
        let slot = pass_spec.slot;
        let Some(camera_buf) = pipelines.camera_bufs.get(slot) else { continue };
        queue.write_buffer(camera_buf, 0, &cam_bytes);
        let shader = if multisampled {
            &pass_spec.shader_msaa
        } else {
            &pass_spec.shader
        };
        let Some(&pid) = pipelines
            .by_shader_format
            .get(&(shader.id(), format, multisampled))
        else {
            continue;
        };
        let Some(pipeline) = cache.get_render_pipeline(pid) else {
            continue;
        };
        let Some(buf) = pipelines.uniform_bufs.get(slot) else {
            continue;
        };

        let mut bytes = [0u8; MOD_POST_UNIFORM_BYTES as usize];
        bytes[0..4].copy_from_slice(&pass_spec.time.to_le_bytes());
        bytes[4..8].copy_from_slice(&pass_spec.dt.to_le_bytes());
        bytes[8..12].copy_from_slice(&pass_spec.resolution[0].to_le_bytes());
        bytes[12..16].copy_from_slice(&pass_spec.resolution[1].to_le_bytes());
        for (i, v) in pass_spec.params.iter().enumerate() {
            let off = 16 + i * 4;
            bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(buf, 0, &bytes);

        let post_write = target.post_process_write();
        let bind_group = device.create_bind_group(
            "codemod_post_fx_bind_group",
            &layout,
            &BindGroupEntries::sequential((
                post_write.source,
                &pipelines.sampler,
                buf.as_entire_binding(),
                depth_view,
                camera_buf.as_entire_binding(),
            )),
        );
        let mut rpass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("codemod_post_fx_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_write.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(pipeline);
        rpass.set_bind_group(0, &bind_group, &[]);
        rpass.draw(0..3, 0..1);
    }
}

// ---------------------------------------------------------------------------
// 3. Main-World State: Post Shaders, RTT Cameras, HUD/Mesh Bindings, PBR Overrides
// ---------------------------------------------------------------------------

struct LivePostShader {
    target: Option<HandleToken>,
    shader_key: String,
    priority: i32,
    shader_handle: Handle<Shader>,
    shader_handle_msaa: Handle<Shader>,
    params: [f32; 32],
    enabled: bool,
}

struct LiveRttCamera {
    camera_entity: Entity,
    image: Handle<Image>,
    update_hz: f32,
    accum_secs: f32,
    enabled: bool,
    rendered_once: bool,
}

struct LiveHudRtt {
    node_entity: Entity,
    cam_owner: OwnerScope,
    cam_token: HandleToken,
}

enum RttOrigMaterial {
    Standard(Handle<StandardMaterial>),
    Pbr(Handle<crate::codemod_gltf_pbr::CodemodPbrMaterial>),
}

struct MeshRttBinding {
    owner: OwnerScope,
    cam_token: HandleToken,
    mesh_token: HandleToken,
    part_name: Option<String>,
    viewmodel: bool,
    applied_entities: Vec<Entity>,
}

/// Unpatched original `StandardMaterial` fields snapshotted before any override
/// so repeated folds NEVER compound and clearing restores exact original values.
#[derive(Clone, Debug)]
pub struct MaterialSnapshot {
    pub orig_handle: Handle<StandardMaterial>,
    pub cloned_handle: Handle<StandardMaterial>,
    pub orig_pbr_handle: Option<Handle<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    pub cloned_pbr_handle: Option<Handle<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    pub base_color: Color,
    pub perceptual_roughness: f32,
    pub metallic: f32,
    pub emissive: LinearRgba,
    pub alpha_mode: AlphaMode,
}

#[derive(Resource, Default)]
pub struct CodemodRenderFxState {
    post_shaders: BTreeMap<(OwnerScope, HandleToken), LivePostShader>,
    rtt_cameras: BTreeMap<(OwnerScope, HandleToken), LiveRttCamera>,
    hud_root: Option<Entity>,
    hud_rtts: BTreeMap<(OwnerScope, HandleToken), LiveHudRtt>,
    mesh_rtt_bindings: Vec<MeshRttBinding>,
    material_snapshots: HashMap<Entity, MaterialSnapshot>,
    materials_dirty: bool,
    pending_mesh_layers: bool,
    elapsed_secs: f32,
}

impl CodemodRenderFxState {
    pub(crate) fn pipboy_image(&self, bridge: &Phase3cBridge) -> Option<&Handle<Image>> {
        self.rtt_cameras.get(&bridge.pipboy_camera()?).map(|cam| &cam.image)
    }
}

fn fill_params(src: &[f32]) -> [f32; 32] {
    let mut out = [0.0f32; 32];
    for (i, &v) in src.iter().take(32).enumerate() {
        out[i] = if v.is_finite() { v } else { 0.0 };
    }
    out
}

fn rtt_camera_transform(pos: [f32; 3], rot: [f32; 4]) -> Transform {
    let translation = nvf_play::space::to_bevy(pos);
    let q = Quat::from_xyzw(rot[0], rot[1], rot[2], rot[3]);
    let q_norm = if q.length_squared() > 1e-8 && q.is_finite() {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let bevy_rot = (z_to_y * q_norm * z_to_y.conjugate()).normalize();
    Transform {
        translation,
        rotation: bevy_rot,
        scale: Vec3::ONE,
    }
}

struct MountedFeed {
    disc: Entity,
    mount: Entity,
    proxy: Entity,
    camera: Entity,
    owner: OwnerScope,
    mesh: HandleToken,
}

/// [design] A viewmodel:ScopeLens binding on the suppressing owner's
/// display uses the actual ocular when available. The supplied mesh is a
/// fallback for unmeasured rigs. Never change the shared weapon material.
#[allow(clippy::too_many_arguments)]
fn sync_scope_surface(
    mut commands: Commands,
    bridge: Option<Res<Phase3cBridge>>,
    state: Res<CodemodRenderFxState>,
    vfx: Option<Res<CodemodVfxState>>,
    scope: Option<Res<nvf_play::aim_zoom::Scope>>,
    body: Option<Res<crate::player_body::PlayerBody>>,
    mounts: Query<(Entity, &ChildOf, &crate::scope_lens::LensMount)>,
    surfaces: Query<&MeshMaterial3d<NifMaterial>>,
    mut visibility: Query<&mut Visibility>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mounted: Local<Option<MountedFeed>>,
) {
    let wanted = (|| {
        let bridge = bridge.as_deref()?;
        let vfx = vfx.as_deref()?;
        if scope.as_deref().is_some_and(|s| s.lens_3d) {
            return None;
        }
        let model = body.as_deref()?.aimed_lens_model()?;
        let (mount, _, lens) = mounts.iter().find(|(_, parent, _)| parent.parent() == model)?;
        state.mesh_rtt_bindings.iter().rev().find_map(|b| {
            if !b.viewmodel || b.part_name.as_deref() != Some("ScopeLens") || !bridge.suppresses_scope_for(&b.owner) {
                return None;
            }
            let cam = state.rtt_cameras.get(&(b.owner.clone(), b.cam_token)).filter(|c| c.enabled)?;
            let proxy = vfx.mesh_root_entity(&b.owner, b.mesh_token)?;
            if vfx.mesh_visibility(&b.owner, b.mesh_token)? == Visibility::Hidden {
                return None;
            }
            let material = surfaces.get(*b.applied_entities.first()?).ok()?;
            Some((mount, lens.radius, proxy, cam.camera_entity, b, material))
        })
    })();
    if let Some(old) = mounted.as_ref() {
        if wanted.is_some_and(|(m, _, p, c, _, _)| (m, p, c) == (old.mount, old.proxy, old.camera)) {
            if let Ok(mut vis) = visibility.get_mut(old.proxy) {
                vis.set_if_neq(Visibility::Hidden);
            }
            return;
        }
        commands.entity(old.disc).try_despawn();
        if let Some(vis) = vfx.as_deref().and_then(|v| v.mesh_visibility(&old.owner, old.mesh)) {
            if let Ok(mut root) = visibility.get_mut(old.proxy) {
                root.set_if_neq(vis);
            }
        }
        *mounted = None;
    }
    let Some((mount, radius, proxy, camera, binding, material)) = wanted else { return };
    let Ok(mut root) = visibility.get_mut(proxy) else { return };
    *root = Visibility::Hidden;
    let disc = commands.spawn((
        Name::new("Code Mod scope display"),
        Mesh3d(meshes.add(Circle::new(radius))),
        MeshMaterial3d(material.0.clone()),
        ChildOf(mount),
        RenderLayers::layer(crate::sky::ARMS_LAYER),
        NotShadowCaster,
    )).id();
    *mounted = Some(MountedFeed {
        disc, mount, proxy, camera, owner: binding.owner.clone(), mesh: binding.mesh_token,
    });
}

fn world_rtt_camera(image: Handle<Image>, order: isize, fov: f32, aspect_ratio: f32, pose: Transform) -> impl Bundle {
    (
        CodemodRttCamera,
        Camera3d::default(),
        Camera { order, ..default() },
        RenderTarget::Image(ImageRenderTarget::from(image)),
        Hdr,
        // The main pass grades the displayed texture, as for the native lens.
        bevy::core_pipeline::tonemapping::Tonemapping::Linear,
        DepthPrepass,
        crate::place_layers::SlotAware,
        Projection::Perspective(PerspectiveProjection {
            fov, near: 5.0, far: crate::sky::OUTDOOR_FAR, aspect_ratio, ..default()
        }),
        crate::sky::initial_fog(),
        world_rtt_layers(),
        pose,
    )
}

/// Bevy skips draws whose view-specific pipeline is still compiling. Some
/// lighting modes specialize the main view differently even at equal MSAA.
/// Submit one small view while pipeline_prewarm exposes the whole scene to
/// the loading screen's existing pipeline gate. No guest texture or handle.
fn warm_world_rtt(
    mut commands: Commands,
    (loading, launch): (Option<Res<nvf_play::loading::Loading>>, Option<Res<nvf_play::codemods::Launch>>),
    camera: Query<&Transform, With<FlyCam>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<NifMaterial>>,
    mut warm: Local<Option<Entity>>,
) {
    let active = loading.is_some_and(|l| (l.starting() || l.travelling()) && !l.settling());
    if !active {
        if let Some(e) = warm.take() {
            commands.entity(e).try_despawn();
        }
        return;
    }
    if warm.is_some() || !launch.is_some_and(|l| l.uses_render_cameras()) {
        return;
    }
    let Ok(pose) = camera.single() else { return };
    let image = create_rtt_image(&mut images, 64, 64);
    let view = commands.spawn((
        Name::new("Code Mod world display warm-up"),
        world_rtt_camera(image.clone(), -100, 1.0, 1.0, *pose),
        Visibility::Inherited,
    )).id();
    // Warm the receiving surface as well. A tiny disc behind the camera
    // requests the arms pass without covering a pixel. ChildOf ties its
    // lifetime and both image handles to this loading screen.
    commands.spawn((
        Mesh3d(meshes.add(Circle::new(0.01))),
        MeshMaterial3d(materials.add(viewmodel_display(image))),
        Transform::from_xyz(0.0, 0.0, 10.0),
        RenderLayers::layer(crate::sky::ARMS_LAYER),
        bevy::camera::visibility::NoFrustumCulling,
        NotShadowCaster,
        ChildOf(view),
    ));
    *warm = Some(view);
}

fn world_rtt_layers() -> RenderLayers {
    RenderLayers::from_layers(&[0, WATER_LAYER, crate::decals::DECAL_LAYER, FLAT_CLOUD_LAYER])
}

// Keep the world pipeline key aligned with the loaded scene. A different sample
// count or absent depth prepass makes Bevy compile new terrain variants on ADS.
// Never copy the player transform, FOV, aspect ratio, or first-person layers.
#[allow(clippy::type_complexity)]
fn sync_world_rtt_views(
    main: Query<(&Projection, &Msaa, &DistanceFog), (With<FlyCam>, Without<CodemodRttCamera>)>,
    mut views: Query<(&mut Projection, &mut Msaa, &mut DistanceFog), With<CodemodRttCamera>>,
) {
    let Ok((Projection::Perspective(source), samples, fog)) = main.single() else { return };
    for (mut projection, mut msaa, mut current_fog) in &mut views {
        let changed = matches!(&*projection, Projection::Perspective(p) if p.near != source.near || p.far != source.far);
        if changed {
            if let Projection::Perspective(p) = &mut *projection {
                p.near = source.near;
                p.far = source.far;
            }
        }
        msaa.set_if_neq(*samples);
        *current_fog = fog.clone();
    }
}

fn create_rtt_image(images: &mut Assets<Image>, width: u32, height: u32) -> Handle<Image> {
    let mut image = Image::new_uninit(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |=
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
    images.add(image)
}

fn ensure_hud_rtt_root(
    commands: &mut Commands,
    state: &mut CodemodRenderFxState,
    shown: bool,
) -> Entity {
    if let Some(root) = state.hud_root {
        return root;
    }
    let root = commands
        .spawn((
            CodemodHudRttRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(205),
            if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
            Pickable::IGNORE,
        ))
        .id();
    state.hud_root = Some(root);
    root
}

fn rgba_to_color(c: Rgba) -> Color {
    Color::srgba(c.r, c.g, c.b, c.a)
}

/// Apply sorted active PBR material override layers onto a `StandardMaterial` starting
/// strictly from the unpatched [`MaterialSnapshot`] (never compounding!).
pub fn fold_material_from_snapshot(
    mat: &mut StandardMaterial,
    snap: &MaterialSnapshot,
    layers: &[&MaterialOverrideSpec],
    elapsed_secs: f32,
) {
    mat.base_color = snap.base_color;
    mat.perceptual_roughness = snap.perceptual_roughness;
    mat.metallic = snap.metallic;
    mat.emissive = snap.emissive;
    mat.alpha_mode = snap.alpha_mode;

    for spec in layers {
        if let Some(scale) = spec.roughness_scale {
            mat.perceptual_roughness = (mat.perceptual_roughness * scale).clamp(0.04, 1.0);
        }
        if let Some(metallic) = spec.metallic_override {
            mat.metallic = metallic.clamp(0.0, 1.0);
        }
        if let Some(wet) = spec.wetness {
            let w = wet.clamp(0.0, 1.0);
            mat.perceptual_roughness = mat.perceptual_roughness * (1.0 - w) + 0.08 * w;
            let s = mat.base_color.to_srgba();
            let darken = 1.0 - 0.25 * w;
            mat.base_color = Color::srgba(s.red * darken, s.green * darken, s.blue * darken, s.alpha);
        }
        if let Some(snow) = spec.snow_amount {
            let s_amt = snow.clamp(0.0, 1.0);
            let cur = mat.base_color.to_srgba();
            mat.base_color = Color::srgba(
                cur.red * (1.0 - s_amt) + 0.92 * s_amt,
                cur.green * (1.0 - s_amt) + 0.95 * s_amt,
                cur.blue * (1.0 - s_amt) + 0.98 * s_amt,
                cur.alpha,
            );
            mat.perceptual_roughness = mat.perceptual_roughness * (1.0 - s_amt) + 0.85 * s_amt;
        }
        if let Some(em) = spec.emissive_color {
            let pulse = match spec.emissive_pulse_hz {
                Some(hz) if hz > 0.0 => {
                    0.55 + 0.45 * (elapsed_secs * hz * std::f32::consts::TAU).sin()
                }
                _ => 1.0,
            };
            mat.emissive = LinearRgba::rgb(
                mat.emissive.red + em.r * pulse,
                mat.emissive.green + em.g * pulse,
                mat.emissive.blue + em.b * pulse,
            );
        }
        if let Some(dissolve) = spec.hologram_dissolve {
            let d = dissolve.clamp(0.0, 1.0);
            if d > 0.0 {
                let cur = mat.base_color.to_srgba();
                mat.alpha_mode = AlphaMode::Blend;
                mat.base_color = Color::srgba(
                    cur.red * (1.0 - 0.4 * d) + 0.1 * d,
                    cur.green * (1.0 - 0.2 * d) + 0.85 * d,
                    cur.blue * (1.0 - 0.1 * d) + 1.0 * d,
                    (cur.alpha * (1.0 - 0.65 * d)).clamp(0.15, 1.0),
                );
                mat.emissive = LinearRgba::rgb(
                    mat.emissive.red + 0.15 * d,
                    mat.emissive.green + 1.2 * d,
                    mat.emissive.blue + 1.8 * d,
                );
            }
        }
    }
}

fn collect_mesh_descendants(
    root: Entity,
    part_name: Option<&str>,
    children_q: &Query<&Children>,
    names_q: &Query<&Name>,
    mesh_mats: &Query<&MeshMaterial3d<StandardMaterial>>,
    mesh_pbr_mats: &Query<&MeshMaterial3d<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
) -> Vec<Entity> {
    let mut start_roots = Vec::new();
    if let Some(target_part) = part_name {
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if names_q.get(e).is_ok_and(|n| n.as_str() == target_part) {
                start_roots.push(e);
            } else if let Ok(ch) = children_q.get(e) {
                stack.extend(ch.iter());
            }
        }
    } else {
        start_roots.push(root);
    }

    let mut out = Vec::new();
    let mut stack = start_roots;
    while let Some(e) = stack.pop() {
        if mesh_mats.get(e).is_ok() || mesh_pbr_mats.get(e).is_ok() {
            out.push(e);
        }
        if let Ok(ch) = children_q.get(e) {
            stack.extend(ch.iter());
        }
    }
    out
}

/// [design] Opt in explicitly. World screens can be close to the eye too.
fn mesh_rtt_target(part: Option<String>) -> (Option<String>, bool) {
    if let Some(name) = part.as_deref().and_then(|p| p.strip_prefix("viewmodel:")) {
        return ((!name.is_empty()).then(|| name.to_owned()), true);
    }
    (part, false)
}

#[derive(Component)]
struct RttOriginal {
    material: RttOrigMaterial,
    viewmodel: Option<(Option<RenderLayers>, bool)>,
}

fn viewmodel_display(image: Handle<Image>) -> NifMaterial {
    let mut mat = nvf_assets::nif_material(StandardMaterial {
        base_color_texture: Some(image),
        unlit: true,
        fog_enabled: false,
        ..default()
    });
    mat.extension.first_person = true;
    mat
}

// Capture and restore in command order so a same-frame rebind never snapshots
// the outgoing camera texture as the original material.
fn apply_mesh_rtt(world: &mut World, entity: Entity, image: Handle<Image>, viewmodel: bool) {
    let Ok(mut e) = world.get_entity_mut(entity) else {
        return;
    };
    let material = if let Some(m) = e.take::<MeshMaterial3d<StandardMaterial>>() {
        RttOrigMaterial::Standard(m.0)
    } else if let Some(m) = e.take::<MeshMaterial3d<crate::codemod_gltf_pbr::CodemodPbrMaterial>>() {
        RttOrigMaterial::Pbr(m.0)
    } else {
        return;
    };
    let saved = viewmodel.then(|| (e.get::<RenderLayers>().cloned(), e.contains::<NotShadowCaster>()));
    e.insert(RttOriginal {
        material,
        viewmodel: saved,
    });
    if viewmodel {
        // Same depth range as the arms and native lens in scope_view::draw_lens.
        let handle = world.resource_mut::<Assets<NifMaterial>>().add(viewmodel_display(image));
        world.entity_mut(entity).insert((
            MeshMaterial3d(handle),
            RenderLayers::layer(crate::sky::ARMS_LAYER),
            NotShadowCaster,
        ));
    } else {
        let handle = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(image.clone()),
            emissive: LinearRgba::rgb(0.85, 0.85, 0.85),
            emissive_texture: Some(image),
            perceptual_roughness: 0.25,
            metallic: 0.05,
            ..default()
        });
        world.entity_mut(entity).insert(MeshMaterial3d(handle));
    }
}

fn restore_mesh_rtt(world: &mut World, entity: Entity) {
    let Ok(mut e) = world.get_entity_mut(entity) else {
        return;
    };
    let Some(orig) = e.take::<RttOriginal>() else { return };
    if let Some((layers, no_shadow)) = orig.viewmodel {
        e.remove::<MeshMaterial3d<NifMaterial>>();
        if let Some(layers) = layers {
            e.insert(layers);
        } else {
            e.remove::<RenderLayers>();
        }
        if !no_shadow {
            e.remove::<NotShadowCaster>();
        }
    }
    match orig.material {
        RttOrigMaterial::Standard(h) => {
            e.insert(MeshMaterial3d(h));
        }
        RttOrigMaterial::Pbr(h) => {
            e.remove::<MeshMaterial3d<StandardMaterial>>();
            e.insert(MeshMaterial3d(h));
        }
    }
}

fn restore_mesh_rtt_binding(binding: &mut MeshRttBinding, commands: &mut Commands) {
    for entity in binding.applied_entities.drain(..) {
        commands.queue(move |world: &mut World| {
            restore_mesh_rtt(world, entity);
            // Re-evaluate overrides after the original material is queryable again.
            world.resource_mut::<CodemodRenderFxState>().materials_dirty = true;
        });
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_render_fx(
    mut commands: Commands,
    bridge: Option<Res<Phase3cBridge>>,
    mut state: ResMut<CodemodRenderFxState>,
    (vfx_state, hud_view, sim, p2c, real): (
        Option<Res<CodemodVfxState>>,
        Option<Res<HudView>>,
        Option<Res<nvf_play::sim::SimState>>,
        Option<Res<nvf_play::codemod_p2c::Phase2cBridge>>,
        Option<Res<Time<Real>>>,
    ),
    time: Res<Time>,
    mut shaders: ResMut<Assets<Shader>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    (rtt_originals, mut pbr_materials, mesh_pbr_mats): (
        Query<(), With<RttOriginal>>,
        Option<ResMut<Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>>,
        Query<&MeshMaterial3d<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    ),
    windows: Query<&Window, With<PrimaryWindow>>,
    mut main_cams: Query<
        (Entity, Option<&mut CodemodPostShaders>),
        (With<FlyCam>, Without<ReflectionCamera>, Without<CodemodRttCamera>),
    >,
    mut rtt_cams: Query<
        (&mut Camera, &mut Projection, &mut Transform, Option<&mut CodemodPostShaders>),
        (With<CodemodRttCamera>, Without<FlyCam>),
    >,
    mut hud_roots: Query<&mut Visibility, With<CodemodHudRttRoot>>,
    (children_q, names_q, mesh_mats, ref_visuals, added_refs): (
        Query<&Children>,
        Query<&Name>,
        Query<&MeshMaterial3d<StandardMaterial>>,
        Query<(Entity, &RefVisual)>,
        Query<(), Added<RefVisual>>,
    ),
) {
    let Some(bridge) = bridge else {
        return;
    };
    let dt = time.delta_secs();
    state.elapsed_secs += dt;

    let shown = hud_view.as_deref().is_none_or(|v| v.shown);
    if let Some(root) = state.hud_root {
        if let Ok(mut vis) = hud_roots.get_mut(root) {
            let want = if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if *vis != want {
                *vis = want;
            }
        }
    }

    let ops = bridge.drain_engine_ops();
    for op in ops {
        match op {
            Phase3cEngineOp::RegisterPostShader { owner, token, spec } => {
                let (wrapped_wgsl, wrapped_msaa) = std::sync::Arc::unwrap_or_clone(spec.program).into_sources();
                let path = format!("codemod://{}/{}", owner.mod_id, spec.shader_key);
                let path_msaa =
                    format!("codemod://{}/{}_msaa", owner.mod_id, spec.shader_key);
                let shader_handle = shaders.add(Shader::from_wgsl(wrapped_wgsl, path));
                let shader_handle_msaa =
                    shaders.add(Shader::from_wgsl(wrapped_msaa, path_msaa));
                info!(
                    "render-fx[{}]: registered Naga-validated post-shader {:?} (priority {})",
                    owner.mod_id, spec.shader_key, spec.priority
                );
                state.post_shaders.insert(
                    (owner, token),
                    LivePostShader {
                        target: None,
                        shader_key: spec.shader_key,
                        priority: spec.priority,
                        shader_handle,
                        shader_handle_msaa,
                        params: fill_params(&spec.params),
                        enabled: true,
                    },
                );
            }
            Phase3cEngineOp::UpdatePostShaderUniforms {
                owner,
                token,
                params,
                enabled,
            } => {
                if let Some(live) = state.post_shaders.get_mut(&(owner, token)) {
                    live.params = fill_params(&params);
                    live.enabled = enabled;
                }
            }
            Phase3cEngineOp::RemovePostShader { owner, token } => {
                if let Some(live) = state.post_shaders.remove(&(owner, token)) {
                    shaders.remove(live.shader_handle.id());
                    shaders.remove(live.shader_handle_msaa.id());
                }
            }
            Phase3cEngineOp::CameraShader { owner, camera, shader } => {
                if let Some(pass) = state.post_shaders.get_mut(&(owner, shader)) {
                    // A retired camera leaves the pass dormant, never fullscreen.
                    pass.target = Some(camera);
                }
            }
            Phase3cEngineOp::CreateRenderCamera { owner, token, spec } => {
                let image = create_rtt_image(&mut images, spec.width, spec.height);
                let tf = rtt_camera_transform(spec.pos, spec.rot);
                let aspect = spec.width as f32 / spec.height.max(1) as f32;
                let order = -20 - (state.rtt_cameras.len() as isize);
                let camera_entity = commands.spawn((
                    Name::new(format!("CodemodRttCamera {}:{}", owner.mod_id, spec.camera_key)),
                    world_rtt_camera(image.clone(), order, spec.fov_deg.to_radians(), aspect, tf),
                )).id();
                info!(
                    "render-fx[{}]: spawned RTT camera {:?} ({}x{}, {:.0} Hz)",
                    owner.mod_id, spec.camera_key, spec.width, spec.height, spec.update_hz
                );
                state.rtt_cameras.insert(
                    (owner, token),
                    LiveRttCamera {
                        camera_entity,
                        image,
                        update_hz: spec.update_hz,
                        accum_secs: 0.0,
                        enabled: true,
                        rendered_once: false,
                    },
                );
            }
            Phase3cEngineOp::UpdateRenderCamera {
                owner,
                token,
                pos,
                rot,
                fov_deg,
                enabled,
            } => {
                if let Some(live) = state.rtt_cameras.get_mut(&(owner, token)) {
                    live.enabled = enabled;
                    if let Ok((mut cam, mut proj, mut tf, _)) = rtt_cams.get_mut(live.camera_entity) {
                        *tf = rtt_camera_transform(pos, rot);
                        if let Projection::Perspective(p) = &mut *proj {
                            p.fov = fov_deg.to_radians();
                        }
                        if !enabled {
                            cam.is_active = false;
                        }
                    }
                }
            }
            Phase3cEngineOp::BindRenderCameraToHud {
                owner,
                hud_token,
                cam_token,
                rect,
            } => {
                let Some(cam_image) = state
                    .rtt_cameras
                    .get(&(owner.clone(), cam_token))
                    .map(|c| c.image.clone())
                else {
                    bridge.report_finished_handle(owner, hud_token);
                    continue;
                };
                let root = ensure_hud_rtt_root(&mut commands, &mut state, shown);
                let border_px = rect.border_width;
                let border_color = rect
                    .border_color
                    .map(rgba_to_color)
                    .unwrap_or(Color::srgba(0.2, 0.9, 0.4, 0.9));
                let node_entity = commands
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(rect.x * 100.0),
                            top: Val::Percent(rect.y * 100.0),
                            width: Val::Percent(rect.w * 100.0),
                            height: Val::Percent(rect.h * 100.0),
                            border: UiRect::all(Val::Px(border_px)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BorderColor::all(border_color),
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.03, 0.92)),
                        ZIndex(rect.z_order),
                        Pickable::IGNORE,
                        ChildOf(root),
                    ))
                    .with_children(|parent| {
                        parent.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            ImageNode::new(cam_image),
                            Pickable::IGNORE,
                        ));
                        if let Some(label) = rect.label {
                            parent
                                .spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(4.0),
                                        top: Val::Px(3.0),
                                        padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.68)),
                                    Pickable::IGNORE,
                                ))
                                .with_children(|badge| {
                                    badge.spawn((
                                        Text::new(label),
                                        TextFont {
                                            font_size: FontSize::Px(13.0),
                                            ..default()
                                        },
                                        TextColor(Color::srgba(0.35, 1.0, 0.55, 1.0)),
                                        Pickable::IGNORE,
                                    ));
                                });
                        }
                    })
                    .id();
                state.hud_rtts.insert(
                    (owner.clone(), hud_token),
                    LiveHudRtt {
                        node_entity,
                        cam_owner: owner,
                        cam_token,
                    },
                );
            }
            Phase3cEngineOp::RemoveHudRtt { owner, hud_token } => {
                if let Some(live) = state.hud_rtts.remove(&(owner, hud_token)) {
                    commands.entity(live.node_entity).try_despawn();
                }
            }
            Phase3cEngineOp::BindRenderCameraToMesh {
                owner,
                cam_token,
                mesh_token,
                part_name,
            } => {
                let (part_name, viewmodel) = mesh_rtt_target(part_name);
                // Remove any prior binding for the same (owner, mesh_token, part_name).
                let mut i = 0;
                while i < state.mesh_rtt_bindings.len() {
                    if state.mesh_rtt_bindings[i].owner == owner
                        && state.mesh_rtt_bindings[i].mesh_token == mesh_token
                        && state.mesh_rtt_bindings[i].part_name == part_name
                    {
                        let mut old = state.mesh_rtt_bindings.remove(i);
                        restore_mesh_rtt_binding(&mut old, &mut commands);
                    } else {
                        i += 1;
                    }
                }
                state.mesh_rtt_bindings.push(MeshRttBinding {
                    owner,
                    cam_token,
                    mesh_token,
                    part_name,
                    viewmodel,
                    applied_entities: Vec::new(),
                });
            }
            Phase3cEngineOp::UnbindMeshRtt { owner, mesh_token } => {
                let mut i = 0;
                while i < state.mesh_rtt_bindings.len() {
                    if state.mesh_rtt_bindings[i].owner == owner
                        && state.mesh_rtt_bindings[i].mesh_token == mesh_token
                    {
                        let mut old = state.mesh_rtt_bindings.remove(i);
                        restore_mesh_rtt_binding(&mut old, &mut commands);
                    } else {
                        i += 1;
                    }
                }
            }
            Phase3cEngineOp::DestroyRenderCamera { owner, token } => {
                if let Some(live) = state.rtt_cameras.remove(&(owner.clone(), token)) {
                    commands.entity(live.camera_entity).try_despawn();
                }
                // Remove any HUD RTTs referencing this camera.
                let hud_keys: Vec<_> = state
                    .hud_rtts
                    .iter()
                    .filter(|(_, h)| h.cam_owner == owner && h.cam_token == token)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in hud_keys {
                    if let Some(h) = state.hud_rtts.remove(&k) {
                        commands.entity(h.node_entity).try_despawn();
                    }
                }
                // Restore any mesh RTT bindings referencing this camera.
                let mut i = 0;
                while i < state.mesh_rtt_bindings.len() {
                    if state.mesh_rtt_bindings[i].owner == owner
                        && state.mesh_rtt_bindings[i].cam_token == token
                    {
                        let mut old = state.mesh_rtt_bindings.remove(i);
                        restore_mesh_rtt_binding(&mut old, &mut commands);
                    } else {
                        i += 1;
                    }
                }
            }
            Phase3cEngineOp::MaterialLayersChanged => {
                state.materials_dirty = true;
            }
            Phase3cEngineOp::RetireOwner { owner } => {
                let shader_keys: Vec<_> = state
                    .post_shaders
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for k in shader_keys {
                    if let Some(s) = state.post_shaders.remove(&k) {
                        shaders.remove(s.shader_handle.id());
                        shaders.remove(s.shader_handle_msaa.id());
                    }
                }
                let hud_keys: Vec<_> = state
                    .hud_rtts
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for k in hud_keys {
                    if let Some(h) = state.hud_rtts.remove(&k) {
                        commands.entity(h.node_entity).try_despawn();
                    }
                }
                let cam_keys: Vec<_> = state
                    .rtt_cameras
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for k in cam_keys {
                    if let Some(c) = state.rtt_cameras.remove(&k) {
                        commands.entity(c.camera_entity).try_despawn();
                    }
                }
                let mut i = 0;
                while i < state.mesh_rtt_bindings.len() {
                    if state.mesh_rtt_bindings[i].owner == owner {
                        let mut old = state.mesh_rtt_bindings.remove(i);
                        restore_mesh_rtt_binding(&mut old, &mut commands);
                    } else {
                        i += 1;
                    }
                }
                state.materials_dirty = true;
            }
        }
    }

    // Throttle RTT cameras at `update_hz` (always render first frame so textures are never black!).
    for live in state.rtt_cameras.values_mut() {
        let Ok((mut cam, _, _, _)) = rtt_cams.get_mut(live.camera_entity) else {
            continue;
        };
        if !live.enabled {
            cam.is_active = false;
            continue;
        }
        let period = 1.0 / live.update_hz.max(1.0);
        if !live.rendered_once {
            cam.is_active = true;
            live.rendered_once = true;
            live.accum_secs = 0.0;
        } else {
            live.accum_secs += real.as_deref().map_or(dt, Time::delta_secs);
            if live.accum_secs >= period {
                cam.is_active = true;
                live.accum_secs %= period;
            } else {
                cam.is_active = false;
            }
        }
    }

    // Preserve the existing global shader cap and stable ordering across views.
    let mut passes = BTreeMap::<Option<Entity>, Vec<ActivePostPass>>::new();
    let mut sorted: Vec<_> = state.post_shaders.iter().filter(|(_, s)| s.enabled).collect();
    sorted.sort_by_key(|((owner, _), s)| (s.priority, &owner.mod_id, &s.shader_key));
    for (slot, ((owner, _), shader)) in sorted.into_iter().take(MAX_GLOBAL_POST_SHADERS).enumerate() {
        let (target, resolution) = if let Some(token) = shader.target {
            let Some(cam) = state.rtt_cameras.get(&(owner.clone(), token)) else { continue };
            let Some(image) = images.get(&cam.image) else { continue };
            (Some(cam.camera_entity), [image.width() as f32, image.height() as f32])
        } else {
            (None, windows.iter().next().map_or([1280.0, 720.0], |w| [w.width().max(1.0), w.height().max(1.0)]))
        };
        passes.entry(target).or_default().push(ActivePostPass {
            slot,
            shader: shader.shader_handle.clone(),
            shader_msaa: shader.shader_handle_msaa.clone(),
            params: shader.params,
            time: state.elapsed_secs,
            dt,
            resolution,
        });
    }
    for (entity, existing) in &mut main_cams {
        if let Some(active) = passes.get(&None) {
            if let Some(mut comp) = existing {
                comp.passes.clone_from(active);
            } else {
                commands.entity(entity).insert(CodemodPostShaders { passes: active.clone() });
            }
        } else if existing.is_some() {
            commands.entity(entity).remove::<CodemodPostShaders>();
        }
    }
    for live in state.rtt_cameras.values() {
        let existing = rtt_cams.get_mut(live.camera_entity).ok().and_then(|(_, _, _, post)| post);
        match (existing, passes.remove(&Some(live.camera_entity))) {
            (Some(mut post), Some(active)) => post.passes = active,
            (None, Some(active)) => {
                commands.entity(live.camera_entity).insert(CodemodPostShaders { passes: active });
            }
            (Some(_), None) => {
                commands.entity(live.camera_entity).remove::<CodemodPostShaders>();
            }
            (None, None) => {}
        }
    }

    // Always prune despawned entities from `material_snapshots` so cloned materials never leak.
    let dead_snapshots: Vec<Entity> = state
        .material_snapshots
        .keys()
        .copied()
        .filter(|&e| !rtt_originals.contains(e) && mesh_mats.get(e).is_err() && mesh_pbr_mats.get(e).is_err())
        .collect();
    for dead in dead_snapshots {
        if let Some(snap) = state.material_snapshots.remove(&dead) {
            if let Some(cloned_pbr) = snap.cloned_pbr_handle {
                if let Some(ref mut pbr_mats) = pbr_materials {
                    pbr_mats.remove(cloned_pbr.id());
                }
            } else {
                materials.remove(snap.cloned_handle.id());
            }
        }
    }

    // Layered PBR material overrides: fold from unpatched snapshots when dirty, pulsing,
    // waiting on a late-spawned mesh, or when newly streamed `RefVisual`s appear.
    let active_layers: Vec<ActiveMaterialLayer> = bridge.active_material_layers();
    let has_pulsing = active_layers
        .iter()
        .any(|l| l.spec.emissive_pulse_hz.is_some_and(|hz| hz > 0.0));
    let has_new_refs = !active_layers.is_empty() && !added_refs.is_empty();
    if state.materials_dirty
        || has_pulsing
        || state.pending_mesh_layers
        || has_new_refs
        || (!active_layers.is_empty() && state.material_snapshots.is_empty())
    {
        state.materials_dirty = false;
        state.pending_mesh_layers = false;
        let mut entity_layers: HashMap<Entity, Vec<&MaterialOverrideSpec>> = HashMap::new();

        for layer in &active_layers {
            let mut matched = Vec::new();
            match layer.spec.target {
                MaterialTarget::MeshHandle(mesh_token) => {
                    if let Some(vfx) = vfx_state.as_deref() {
                        if let Some(root) = vfx.mesh_root_entity(&layer.owner, mesh_token) {
                            matched.extend(collect_mesh_descendants(
                                root,
                                None,
                                &children_q,
                                &names_q,
                                &mesh_mats,
                                &mesh_pbr_mats,
                            ));
                        }
                    }
                    if matched.is_empty() {
                        state.pending_mesh_layers = true;
                    }
                }
                MaterialTarget::WorldRef(ref_id) => {
                    let resolved = p2c.as_deref().map_or(ref_id, |b| b.resolve_world_ref(ref_id));
                    for (e, rv) in &ref_visuals {
                        if rv.0 == resolved {
                            matched.extend(collect_mesh_descendants(
                                e,
                                None,
                                &children_q,
                                &names_q,
                                &mesh_mats,
                                &mesh_pbr_mats,
                            ));
                        }
                    }
                }
                MaterialTarget::Form(form_id) => {
                    if let Some(sim_state) = sim.as_deref() {
                        for (e, rv) in &ref_visuals {
                            if sim_state
                                .refs
                                .get(fnv_sim::FormId(rv.0))
                                .is_some_and(|r| r.base.0 == form_id)
                            {
                                matched.extend(collect_mesh_descendants(
                                    e,
                                    None,
                                    &children_q,
                                    &names_q,
                                    &mesh_mats,
                                    &mesh_pbr_mats,
                                ));
                            }
                        }
                    }
                }
                MaterialTarget::GlobalWetness => {
                    for (e, _) in &ref_visuals {
                        matched.extend(collect_mesh_descendants(
                            e,
                            None,
                            &children_q,
                            &names_q,
                            &mesh_mats,
                            &mesh_pbr_mats,
                        ));
                    }
                }
            }
            for e in matched {
                if !rtt_originals.contains(e) {
                    entity_layers.entry(e).or_default().push(&layer.spec);
                }
            }
        }

        // Restore any snapshotted entity no longer targeted by any active layer.
        let to_restore: Vec<Entity> = state
            .material_snapshots
            .keys()
            .copied()
            .filter(|e| !rtt_originals.contains(*e) && !entity_layers.contains_key(e))
            .collect();
        for entity in to_restore {
            if let Some(snap) = state.material_snapshots.remove(&entity) {
                if let (Some(orig_pbr), Some(cloned_pbr)) =
                    (snap.orig_pbr_handle, snap.cloned_pbr_handle)
                {
                    if let Ok(mut ec) = commands.get_entity(entity) {
                        ec.insert(MeshMaterial3d(orig_pbr));
                    }
                    if let Some(ref mut pbr_mats) = pbr_materials {
                        pbr_mats.remove(cloned_pbr.id());
                    }
                } else {
                    if let Ok(mut ec) = commands.get_entity(entity) {
                        ec.insert(MeshMaterial3d(snap.orig_handle));
                    }
                    materials.remove(snap.cloned_handle.id());
                }
            }
        }

        // Snapshot & fold each targeted entity from its unpatched baseline.
        let elapsed = state.elapsed_secs;
        for (entity, specs) in entity_layers {
            if let std::collections::hash_map::Entry::Vacant(e) = state.material_snapshots.entry(entity) {
                if let Ok(mat_comp) = mesh_mats.get(entity) {
                    let orig_handle = mat_comp.0.clone();
                    let Some(orig_mat) = materials.get(&orig_handle).cloned() else {
                        continue;
                    };
                    let snap = MaterialSnapshot {
                        base_color: orig_mat.base_color,
                        perceptual_roughness: orig_mat.perceptual_roughness,
                        metallic: orig_mat.metallic,
                        emissive: orig_mat.emissive,
                        alpha_mode: orig_mat.alpha_mode,
                        orig_handle,
                        cloned_handle: materials.add(orig_mat),
                        orig_pbr_handle: None,
                        cloned_pbr_handle: None,
                    };
                    commands
                        .entity(entity)
                        .insert(MeshMaterial3d(snap.cloned_handle.clone()));
                    e.insert(snap);
                } else if let (Ok(pbr_comp), Some(ref mut pbr_mats)) =
                    (mesh_pbr_mats.get(entity), pbr_materials.as_deref_mut())
                {
                    let orig_pbr = pbr_comp.0.clone();
                    let Some(orig_mat) = pbr_mats.get(&orig_pbr).cloned() else {
                        continue;
                    };
                    let cloned_pbr = pbr_mats.add(orig_mat.clone());
                    let snap = MaterialSnapshot {
                        base_color: orig_mat.base.base_color,
                        perceptual_roughness: orig_mat.base.perceptual_roughness,
                        metallic: orig_mat.base.metallic,
                        emissive: orig_mat.base.emissive,
                        alpha_mode: orig_mat.base.alpha_mode,
                        orig_handle: Handle::default(),
                        cloned_handle: Handle::default(),
                        orig_pbr_handle: Some(orig_pbr),
                        cloned_pbr_handle: Some(cloned_pbr.clone()),
                    };
                    commands.entity(entity).insert(MeshMaterial3d(cloned_pbr));
                    e.insert(snap);
                } else {
                    continue;
                }
            }
            if let Some(snap) = state.material_snapshots.get(&entity) {
                if let Some(ref cloned_pbr) = snap.cloned_pbr_handle {
                    if let Some(ref mut pbr_mats) = pbr_materials {
                        if let Some(mut ext_mat) = pbr_mats.get_mut(cloned_pbr) {
                            fold_material_from_snapshot(&mut ext_mat.base, snap, &specs, elapsed);
                        }
                    }
                } else if let Some(mut mat) = materials.get_mut(&snap.cloned_handle) {
                    fold_material_from_snapshot(&mut mat, snap, &specs, elapsed);
                }
            }
        }
    }

    // Bind last so the saved handle includes any override applied in this tick.
    // While bound, preserve that snapshot and leave the camera feed untouched.
    if let Some(vfx) = vfx_state.as_deref() {
        let mut to_bind: Vec<(usize, Handle<Image>, Vec<Entity>)> = Vec::new();
        for (idx, binding) in state.mesh_rtt_bindings.iter().enumerate() {
            if !binding.applied_entities.is_empty() {
                continue;
            }
            let Some(cam_image) = state
                .rtt_cameras
                .get(&(binding.owner.clone(), binding.cam_token))
                .map(|c| c.image.clone())
            else {
                continue;
            };
            let Some(root_entity) = vfx.mesh_root_entity(&binding.owner, binding.mesh_token) else {
                continue;
            };
            let targets = collect_mesh_descendants(
                root_entity,
                binding.part_name.as_deref(),
                &children_q,
                &names_q,
                &mesh_mats,
                &mesh_pbr_mats,
            );
            if !targets.is_empty() {
                to_bind.push((idx, cam_image, targets));
            }
        }
        let mut occupied = bevy::ecs::entity::EntityHashSet::default();
        if !to_bind.is_empty() {
            for b in &state.mesh_rtt_bindings {
                occupied.extend(b.applied_entities.iter().copied());
            }
        }
        for (idx, cam_image, targets) in to_bind {
            let viewmodel = state.mesh_rtt_bindings[idx].viewmodel;
            for entity in targets {
                // Overlapping part selectors must not overwrite an active snapshot.
                if !occupied.insert(entity) {
                    continue;
                }
                let image = cam_image.clone();
                commands.queue(move |world: &mut World| apply_mesh_rtt(world, entity, image, viewmodel));
                state.mesh_rtt_bindings[idx].applied_entities.push(entity);
            }
        }
    }
}

// [design] Capture both transforms after the same propagation pass. The camera
// looks down -Z, while a sight node uses the rig's +X forward, +Z up convention.
fn game_pose(xf: &GlobalTransform, camera: bool) -> fnv_codemod::phase3c::NodePose {
    let axis = |v| crate::world::bevy_to_game(xf.affine().transform_vector3(v)).normalize_or_zero();
    let forward = axis(if camera { Vec3::NEG_Z } else { Vec3::X });
    let right = forward.cross(axis(if camera { Vec3::Y } else { Vec3::Z })).normalize_or_zero();
    fnv_codemod::phase3c::NodePose {
        pos: crate::world::bevy_to_game(xf.translation()).to_array(),
        forward: forward.to_array(),
        right: right.to_array(),
        up: right.cross(forward).to_array(),
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_player_view(
    bridge: Option<Res<Phase3cBridge>>,
    cameras: Query<(&GlobalTransform, &Projection, &Camera), With<nvf_play::PlayerCamera>>,
    nodes: Query<&GlobalTransform>,
    lenses: Query<(&ChildOf, &GlobalTransform), With<crate::scope_lens::LensMount>>,
    target: Option<Res<nvf_play::activate::Target>>,
    player: Option<Res<nvf_play::player::Player>>,
    body: Option<Res<crate::player_body::PlayerBody>>,
    control: Option<Res<nvf_play::control::PlayerControl>>,
    free: Option<Res<nvf_play::free_cam::FreeCam>>,
    zoom: Option<Res<nvf_play::aim_zoom::AimZoom>>,
    scope: Option<Res<nvf_play::aim_zoom::Scope>>,
    combat: Option<Res<nvf_play::combat::Combat>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
) {
    let Some(bridge) = bridge else { return };
    let snapshot = || {
        let control = control.as_deref()?;
        let (xf, Projection::Perspective(projection), cam) = cameras.single().ok()? else { return None };
        if !cam.is_active || control.third_person_view() || control.cinematic || free.as_deref().is_some_and(|c| c.on) {
            return None;
        }
        let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
        let weapon = combat.as_deref().and_then(|c| c.player_weapon());
        let has_scope = combat.as_deref().is_some_and(|c| c.player_weapon_scoped(game));
        let sight = scope.as_deref().filter(|s| s.on && s.weapon == weapon).map(|s| s.sight_fov)
            .or_else(|| combat.as_deref()?.sight_fov_with(game).map(|(_, fov)| fov));
        let sighting_node = weapon.filter(|_| control.weapon_out).and_then(|w| {
            let body = body.as_deref()?;
            let model = body.held_model(w)?;
            let lens = || lenses.iter().find(|(parent, _)| has_scope && parent.parent() == model)
                .map(|(_, mount)| game_pose(mount, true));
            let node = || body.sighting_node(w).and_then(|e| nodes.get(e).ok()).map(|xf| game_pose(xf, false));
            if bridge.suppress_vanilla_scope() { lens().or_else(node) } else { node().or_else(lens) }
        });
        let camera = game_pose(xf, true);
        let picked = target.as_deref().and_then(|t| t.0.as_ref());
        let distant = game.and_then(|g| {
            let ray = g.senses.reticle.as_ref()?;
            Some((g.senses.crosshair_far?.0, ray.hit?, ray.point(f32::MAX)?))
        });
        // Use the activation ray itself, which can differ from the final camera
        // after cosmetic shake or a shoulder offset.
        let point = picked.zip(player.as_deref()).map(|(t, player)| {
            let (eye, dir) = nvf_play::control::Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
            (Vec3::from_array(eye) + Vec3::from_array(dir) * t.distance).to_array()
        });
        Some(fnv_codemod::phase3c::PlayerView {
            crosshair_ref: picked.map(|t| t.form_id).or_else(|| distant.map(|t| t.0)),
            crosshair_dist: picked.map(|t| t.distance).or_else(|| distant.map(|t| t.1)),
            crosshair_point: point.or_else(|| distant.map(|t| t.2)),
            camera,
            fov_deg: projection.fov.to_degrees(),
            is_aiming: zoom.as_deref().is_some_and(|z| z.aimed),
            aim_blend: zoom.as_deref().map_or(0.0, |z| z.share()),
            weapon_drawn: control.weapon_out && weapon.is_some(),
            weapon_form: weapon.map(|w| w.0),
            weapon_editor_id: weapon.and_then(|w| game?.data.edid_of.get(&w).cloned()),
            has_scope,
            scope_fov_deg: sight.filter(|_| has_scope),
            sighting_node,
        })
    };
    bridge.publish_player_view(snapshot());
}

fn surface_weather(
    bridge: Option<Res<Phase3cBridge>>,
    sky: Option<Res<crate::sky::SkyState>>,
    mut weather: ResMut<bevy::render::globals::SurfaceWeather>,
) {
    use fnv_codemod::phase2a::PrecipitationKind;
    let wet = bridge.as_deref().filter(|_| sky.as_deref().is_none_or(|s| s.interior.is_none()))
        .map_or(0.0, Phase3cBridge::global_wetness);
    let rain = sky.as_deref().filter(|s| s.interior.is_none() && wet > 0.0).map_or(0.0, |s| {
        match s.codemod_override.as_deref().and_then(|o| o.precipitation) {
            Some(p) if p.kind == PrecipitationKind::Rain => p.density.clamp(0.0, 1.0),
            Some(_) => 0.0,
            None => f32::from(s.raining()),
        }
    });
    weather.0 = (wet * 65535.0).round() as u32 | (((rain * 65535.0).round() as u32) << 16);
}

/// Bevy plugin wiring Code Mods 0.3 Pillar 3 (`render-fx`).
pub struct CodemodRenderFxPlugin;

impl Plugin for CodemodRenderFxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodRenderFxState>()
            .add_plugins(ExtractComponentPlugin::<CodemodPostShaders>::default())
            .init_resource::<bevy::render::globals::SurfaceWeather>()
            .init_resource::<bevy::render::globals::SurfaceField>()
            .init_resource::<crate::surface_weather::WeatherField>()
            .add_systems(PostUpdate, (surface_weather, crate::surface_weather::update).chain())
            .add_systems(PostUpdate, (
                (warm_world_rtt, sync_render_fx),
                (sync_world_rtt_views, sync_scope_surface),
            ).chain().before(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate))
            .add_systems(PostUpdate, publish_player_view
                .after(bevy::transform::TransformSystems::Propagate)
                .run_if(nvf_play::codemods::host_active));

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_codemod_post_pipeline)
            .add_systems(
                Render,
                prepare_codemod_post_pipelines.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                codemod_post_pass
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .after(fullscreen_material_system::<ImageSpaceGrade>),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_rtt_tracks_main_depth_and_samples_without_overwriting_lens_or_pose() {
        let mut app = App::new();
        app.add_systems(Update, sync_world_rtt_views);
        let projection = |near, far, fov, aspect_ratio| {
            Projection::Perspective(PerspectiveProjection { near, far, fov, aspect_ratio, ..default() })
        };
        let main = app.world_mut().spawn((
            FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 },
            projection(5.0, crate::sky::OUTDOOR_FAR, 1.0, 1.6),
            Msaa::Sample4,
            crate::sky::initial_fog(),
        )).id();
        let pose = Transform::from_xyz(17.0, 3.0, -4.0);
        let rtt = app.world_mut().spawn((
            world_rtt_camera(Handle::default(), -20, 0.3, 1.2, pose), Msaa::Off,
        )).id();
        app.world_mut().entity_mut(rtt).insert(projection(0.1, 40000.0, 0.3, 1.2));
        app.update();
        let view = app.world().entity(rtt);
        let Projection::Perspective(p) = view.get::<Projection>().unwrap() else { panic!("perspective") };
        assert_eq!((p.near, p.far), (5.0, crate::sky::OUTDOOR_FAR));
        assert_eq!((p.fov, p.aspect_ratio), (0.3, 1.2));
        assert_eq!(view.get::<Transform>(), Some(&pose));
        assert_eq!(view.get::<Msaa>(), Some(&Msaa::Sample4));
        assert!(view.contains::<DepthPrepass>() && view.contains::<crate::place_layers::SlotAware>());
        let layers = world_rtt_layers();
        assert!(layers.intersects(&RenderLayers::layer(crate::decals::DECAL_LAYER)));
        assert!(!layers.intersects(&RenderLayers::layer(crate::sky::ARMS_LAYER)));
        app.world_mut().entity_mut(main).insert(Msaa::Off);
        app.update();
        assert_eq!(app.world().get::<Msaa>(rtt), Some(&Msaa::Off));
    }

    #[test]
    fn viewmodel_rtt_is_opt_in_and_restores_material_layers_and_shadows() {
        use crate::codemod_gltf_pbr::CodemodPbrMaterial;
        assert_eq!(mesh_rtt_target(None), (None, false));
        assert_eq!(mesh_rtt_target(Some("Display".into())), (Some("Display".into()), false));
        assert_eq!(
            mesh_rtt_target(Some("viewmodel:Display".into())),
            (Some("Display".into()), true)
        );
        assert_eq!(mesh_rtt_target(Some("viewmodel:".into())), (None, true));

        let mut world = World::new();
        world.init_resource::<Assets<NifMaterial>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        let feed = world.resource_mut::<Assets<Image>>().add(Image::default());
        let orig = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let e = world.spawn(MeshMaterial3d(orig.clone())).id();
        apply_mesh_rtt(&mut world, e, feed.clone(), true);
        let mat = world.get::<MeshMaterial3d<NifMaterial>>(e).unwrap();
        let surface = world.resource::<Assets<NifMaterial>>().get(&mat.0).unwrap();
        assert!(surface.extension.first_person && surface.base.unlit && !surface.base.fog_enabled);
        assert_eq!(surface.base.base_color_texture.as_ref(), Some(&feed));
        assert!(world.get::<MeshMaterial3d<StandardMaterial>>(e).is_none());
        assert_eq!(
            world.get::<RenderLayers>(e),
            Some(&RenderLayers::layer(crate::sky::ARMS_LAYER))
        );
        assert!(world.get::<NotShadowCaster>(e).is_some());
        restore_mesh_rtt(&mut world, e);
        assert!(world.get::<MeshMaterial3d<NifMaterial>>(e).is_none());
        assert!(world.get::<RenderLayers>(e).is_none());
        assert!(world.get::<NotShadowCaster>(e).is_none());
        assert_eq!(world.get::<MeshMaterial3d<StandardMaterial>>(e).unwrap().0, orig);

        let layers = RenderLayers::from_layers(&[0, 2]);
        let pbr = Handle::<CodemodPbrMaterial>::default();
        let e = world
            .spawn((MeshMaterial3d(pbr.clone()), layers.clone(), NotShadowCaster))
            .id();
        apply_mesh_rtt(&mut world, e, feed.clone(), true);
        restore_mesh_rtt(&mut world, e);
        apply_mesh_rtt(&mut world, e, feed, false);
        assert!(world.get::<MeshMaterial3d<StandardMaterial>>(e).is_some());
        assert!(world.get::<MeshMaterial3d<NifMaterial>>(e).is_none());
        assert_eq!(world.get::<RenderLayers>(e), Some(&layers));
        assert!(world.get::<NotShadowCaster>(e).is_some());
        restore_mesh_rtt(&mut world, e);
        assert_eq!(world.get::<MeshMaterial3d<CodemodPbrMaterial>>(e).unwrap().0, pbr);
        assert!(world.get::<MeshMaterial3d<StandardMaterial>>(e).is_none());
    }

    #[test]
    fn view_and_node_use_their_own_propagated_axes() {
        let xf = GlobalTransform::from_xyz(1.0, 3.0, -2.0);
        let cam = game_pose(&xf, true);
        assert_eq!(cam.pos, [1.0, 2.0, 3.0]);
        assert_eq!(cam.forward, [0.0, 1.0, 0.0]);
        assert_eq!(cam.right, [1.0, 0.0, 0.0]);
        assert_eq!(cam.up, [0.0, 0.0, 1.0]);
        let node = game_pose(&xf, false);
        assert_eq!(node.forward, [1.0, 0.0, 0.0]);
        assert_eq!(node.up, [0.0, -1.0, 0.0]);
    }

    #[test]
    fn build_mod_post_camera_bytes_matches_game_z_up_basis_and_fov() {
        use bevy::camera::CameraProjection;
        let proj = PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 2.5,
            near: 5.0,
            ..default()
        }
        .get_clip_from_view();
        let view = ExtractedView {
            retained_view_entity: bevy::render::view::RetainedViewEntity::new(
                Entity::PLACEHOLDER.into(),
                None,
                0,
            ),
            clip_from_view: proj,
            world_from_view: GlobalTransform::from_translation(Vec3::new(10.0, 20.0, -30.0)),
            clip_from_world: None,
            viewport: UVec4::new(0, 0, 3440, 1376),
            color_grading: default(),
            invert_culling: false,
            target_format: TextureFormat::Rgba8UnormSrgb,
        };
        let bytes = build_mod_post_camera_bytes(&view, true);
        let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        // Bevy identity camera looks down -Z -> Game +Y (north), right = +X (east), up = +Z (up).
        assert!((f(0) - 0.0).abs() < 1e-4 && (f(1) - 1.0).abs() < 1e-4 && (f(2) - 0.0).abs() < 1e-4);
        assert!((f(3) - 1.0).abs() < 1e-3, "tan(45 deg) should be 1.0, got {}", f(3));
        assert!((f(4) - 1.0).abs() < 1e-4 && (f(5) - 0.0).abs() < 1e-4 && (f(6) - 0.0).abs() < 1e-4);
        assert!((f(7) - 2.5).abs() < 1e-3, "aspect should be 2.5, got {}", f(7));
        assert!((f(8) - 0.0).abs() < 1e-4 && (f(9) - 0.0).abs() < 1e-4 && (f(10) - 1.0).abs() < 1e-4);
        assert!((f(11) - 1.0).abs() < 1e-4, "has_depth flag should be 1.0");
        // Position: bevy_to_game(10, 20, -30) = (10, 30, 20), near = 5.0
        assert!((f(12) - 10.0).abs() < 1e-4 && (f(13) - 30.0).abs() < 1e-4 && (f(14) - 20.0).abs() < 1e-4);
        assert!((f(15) - 5.0).abs() < 1e-4);
    }



    #[test]
    fn material_fold_from_snapshot_never_compounds_and_restores_exact_baseline() {
        let orig = StandardMaterial {
            base_color: Color::srgba(0.8, 0.6, 0.4, 1.0),
            perceptual_roughness: 0.7,
            metallic: 0.1,
            emissive: LinearRgba::BLACK,
            alpha_mode: AlphaMode::Opaque,
            ..default()
        };
        let snap = MaterialSnapshot {
            orig_handle: Handle::default(),
            cloned_handle: Handle::default(),
            orig_pbr_handle: None,
            cloned_pbr_handle: None,
            base_color: orig.base_color,
            perceptual_roughness: orig.perceptual_roughness,
            metallic: orig.metallic,
            emissive: orig.emissive,
            alpha_mode: orig.alpha_mode,
        };
        let layer = MaterialOverrideSpec {
            target: MaterialTarget::GlobalWetness,
            roughness_scale: Some(0.5),
            metallic_override: Some(0.4),
            wetness: Some(0.5),
            snow_amount: None,
            emissive_color: Some(Rgba {
                r: 0.0,
                g: 1.0,
                b: 1.2,
                a: 1.0,
            }),
            emissive_pulse_hz: None,
            hologram_dissolve: Some(0.5),
        };
        let mut mat = orig.clone();
        fold_material_from_snapshot(&mut mat, &snap, &[&layer], 1.0);
        let first_roughness = mat.perceptual_roughness;
        let first_color = mat.base_color;
        let first_emissive = mat.emissive;

        // Re-folding 10 times must produce bit-identical results (zero compounding!).
        for _ in 0..10 {
            fold_material_from_snapshot(&mut mat, &snap, &[&layer], 1.0);
        }
        assert_eq!(mat.perceptual_roughness, first_roughness);
        assert_eq!(mat.base_color, first_color);
        assert_eq!(mat.emissive, first_emissive);
        assert_eq!(mat.alpha_mode, AlphaMode::Blend);

        // Folding empty layers restores exact original baseline.
        fold_material_from_snapshot(&mut mat, &snap, &[], 1.0);
        assert_eq!(mat.base_color, orig.base_color);
        assert_eq!(mat.perceptual_roughness, orig.perceptual_roughness);
        assert_eq!(mat.metallic, orig.metallic);
        assert_eq!(mat.emissive, orig.emissive);
        assert_eq!(mat.alpha_mode, orig.alpha_mode);
    }


    #[test]
    fn sync_render_fx_prunes_despawned_snapshots_and_applies_to_late_ref_visual() {
        use fnv_codemod::modifiers::{InstanceGeneration, LayerName, SessionEpoch, TierKind};
        use fnv_codemod::phase3c::{Phase3cAction, Phase3cCommand, Phase3cHost};

        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Shader>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<CodemodRenderFxState>();
        let bridge = Phase3cBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch::FIRST,
            "m",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        // Set a material override targeting WorldRef(0x1234) BEFORE the RefVisual exists!
        bridge.apply_actions(&[Phase3cAction::Command {
            owner: owner.clone(),
            command: Phase3cCommand::SetMaterialOverrideLayer {
                layer: LayerName::new("wet_ref").unwrap(),
                spec: MaterialOverrideSpec {
                    target: MaterialTarget::WorldRef(0x1234),
                    roughness_scale: None,
                    metallic_override: Some(0.9),
                    wetness: None,
                    snow_amount: None,
                    emissive_color: None,
                    emissive_pulse_hz: None,
                    hologram_dissolve: None,
                },
            },
        }]);
        app.insert_resource(bridge.clone());
        app.add_systems(Update, sync_render_fx);

        // Tick 1: RefVisual not spawned yet -> 0 snapshots.
        app.update();
        assert_eq!(
            app.world().resource::<CodemodRenderFxState>().material_snapshots.len(),
            0
        );

        // Tick 2: RefVisual(0x1234) streams in late -> Added<RefVisual> triggers fold!
        let orig_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                metallic: 0.1,
                ..default()
            });
        let e = app
            .world_mut()
            .spawn((RefVisual(0x1234), MeshMaterial3d(orig_mat.clone())))
            .id();
        app.update();
        {
            let st = app.world().resource::<CodemodRenderFxState>();
            assert_eq!(st.material_snapshots.len(), 1);
            let snap = st.material_snapshots.get(&e).unwrap();
            let cloned = app
                .world()
                .resource::<Assets<StandardMaterial>>()
                .get(&snap.cloned_handle)
                .unwrap();
            assert!((cloned.metallic - 0.9).abs() < 1e-4);
        }

        // An active first-person display temporarily replaces the material
        // component. Keep the override clone alive until it can be restored.
        app.init_resource::<Assets<NifMaterial>>();
        let saved = app.world().get::<MeshMaterial3d<StandardMaterial>>(e).unwrap().0.clone();
        apply_mesh_rtt(app.world_mut(), e, Handle::default(), true);
        app.world_mut().resource_mut::<CodemodRenderFxState>().materials_dirty = true;
        app.update();
        assert!(app.world().get::<MeshMaterial3d<StandardMaterial>>(e).is_none());
        assert!(app.world().resource::<Assets<StandardMaterial>>().contains(saved.id()));
        restore_mesh_rtt(app.world_mut(), e);
        assert_eq!(app.world().get::<MeshMaterial3d<StandardMaterial>>(e).unwrap().0, saved);

        // Despawn entity -> snapshot & cloned StandardMaterial asset are pruned!
        let cloned_id = app
            .world()
            .resource::<CodemodRenderFxState>()
            .material_snapshots
            .get(&e)
            .unwrap()
            .cloned_handle
            .id();
        app.world_mut().despawn(e);
        app.update();
        assert_eq!(
            app.world().resource::<CodemodRenderFxState>().material_snapshots.len(),
            0
        );
        assert!(
            app.world()
                .resource::<Assets<StandardMaterial>>()
                .get(cloned_id)
                .is_none(),
            "despawned entity's cloned StandardMaterial must be removed from Assets"
        );
    }
}
