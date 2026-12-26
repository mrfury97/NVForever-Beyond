//! Screen-space skin scattering (the Subsurface scattering row under Physical lighting,
//! unless the developer aid `NVF_SSSS=0`; nvf-assets authored.rs `screen_sss_enabled`).
//!
//! The pre-integrated skin of `NVF_SKIN_SSS` (sss.wesl) scatters only the direct lights'
//! diffuse light; the sky's image-based light and the ambient reached the skin as plain
//! Lambert light, so a face in the shade, most of an outdoor face, looked matte. Here every
//! diffuse light on the skin is blurred across the skin after the opaque pass by the
//! d'Eon & Irving (2007) 6-Gaussian skin diffusion profile [documented: d'Eon & Irving,
//! "A Quantized-Diffusion Model..." / GPU Gems 3 ch. 14 table of variances and weights, the
//! same table as `sss.rs` tests `GAUSSIANS`], as two one-dimensional passes sized by depth
//! (Jimenez, Sundstedt & Gutierrez 2009; Jimenez et al. 2015, "Separable Subsurface
//! Scattering").
//!
//! 1. The skin's shaders (nif_material.rs `skin_split_applies`, def `NVF_SKIN_SPLIT`) leave
//!    their light unblurred and write alpha -1 (any alpha below sss_screen.wesl `SKIN_MARK`
//!    is skin) and, as their colour, only the diffuse share with the post-scatter colour
//!    divided out (the hook in pbr_functions.wesl, `NVF_LIGHTS_SSS`: the diffuse light of each light and of the image-based
//!    light is added up apart; the rest is specular); the full RGB specular light goes to
//!    bevy_pbr's binding 52 (sss.wesl `nvf_skin_spec_buf`), the pass's binding 4.
//! 2. `blur_h` (after the opaque pass, before the transmissive pass and FSR's capture of the
//!    opaque picture): the diffuse share blurred along x into a half-float texture (alpha 0
//!    on the skin, -1 off it).
//! 3. `blur_v`: blurred along y, multiplied by the skin's post-scatter colour, the specular
//!    light added back, times the hairline's shade, drawn over the main texture's skin with
//!    alpha 1, so nothing after this pass sees the mark.
//!
//! The colour is split before and after the blur (Jimenez et al. 2015, pre- and
//! post-scatter texturing; sss.wesl `nvf_skin_post_scatter`): the skin's fragments draw their
//! diffuse light with most of their colour divided out and write that colour to a storage
//! texture the main camera's view binds (bevy_pbr `NvfSkinAlbedoBindings`, binding 51, given
//! by [`extract_skin_albedo`] and pointed at this frame's texture by [`prepare`]), so the
//! lips, the lash line and moles stay sharp under the blur.
//!
//! The fog (#6854): both shares arrive fogged. The material's post-lighting step fogs the
//! skin's whole colour and its specular light apart, the diffuse share is their difference
//! over the post-scatter colour and the specular buffer holds the fogged specular light
//! (sss.wesl `nvf_skin_split_fogged`), so the fog is applied once, to the recombined colour,
//! and its colour is never multiplied by the skin's (the tests' `fog_split` mirrors it).
//! Each tap is fogged before the blur: under a fog affine in the colour (linear light
//! indoors, the Physical aerial perspective LUT outdoors) that is the fog of the blurred
//! colour, for any skin; under the fog blended in display values (outdoors without the
//! LUT) the blurred skin comes out darker where its post-scatter colour and
//! specular light are the same across the kernel, and darker or brighter where they change
//! between taps (a mole, the lips; sss.wesl, the worked examples) [design].
//!
//! The taps are read between pixels along the blur's axis (two texels, each checked for
//! skin and depth on its own, mixed by the fraction), so the narrow green and blue taps
//! still blur where they fall inside one pixel, and each pass's step is shortened by the
//! surface's slope along its axis (Jimenez et al. 2015: the kernel is on the surface, a
//! tilted surface's millimetres are shorter on screen).
//!
//! Views with multisampling are left out (their skin keeps the pre-integration): the
//! multisampled main texture is a render attachment only (vendored bevy_render
//! `prepare_view_targets`), so no pass can read its samples or put the mark back per sample.

use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::camera::MainPassResolutionOverride;
use bevy::ecs::entity::EntityHashMap;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{texture_2d, texture_depth_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindGroupLayoutId, Buffer,
    BufferId, CachedPipelineState, CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d,
    FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, ShaderStages, ShaderType, StoreOp, TextureDescriptor, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages, TextureViewId, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::pbr::NvfSkinAlbedoBindings;
use bevy::render::sync_world::RenderEntity;
use bevy::render::render_resource::{TextureView, TextureViewDescriptor};
use crate::fly::FlyCam;
use bevy::shader::ShaderCacheError;

/// The kernel's taps (`sss_screen.wesl` `TAPS`): the centre and 8 on each side.
pub const TAPS: usize = 17;
/// The kernel's widest offset (mm): three standard deviations of the profile's widest
/// Gaussian (variance 7.41 mm², σ ≈ 2.72 mm) is 8.2 mm; past 8 mm the red weight left is
/// under 1% of the channel [checked: tests, `the_reach_leaves_under_one_percent_of_red_beyond_it`].
pub const REACH_MM: f32 = 8.0;
/// Millimetres in one game unit (`sss_screen.wesl` `MM_PER_UNIT`, the scale sss.wesl's
/// shadow-map thickness uses) [hypothesis: 1 unit ≈ 1.43 cm, the community's usual figure,
/// not checked against the data here].
pub const MM_PER_UNIT: f32 = 14.3;
/// The widest step of the kernel in pixels: in a close-up the outer taps would land
/// farther apart than the skin's detail, and cost the same.
pub const MAX_STEP_PX: f32 = 96.0;

const TEMP_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
/// The skin's post-scatter colour (sss.wesl `nvf_skin_post_scatter`: its square root), the
/// format of bevy_pbr's binding 51.
const ALBEDO_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
/// The skin's exact HDR RGB specular light, fogged (sss.wesl `nvf_skin_spec_buf`,
/// `nvf_skin_split_fogged`; #6854), binding 52.
const SPEC_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// d'Eon & Irving (2007) 6-Gaussian skin diffusion profile: variance (mm²), RGB weight
/// (the same table as `sss.rs` tests `GAUSSIANS` and sss.wesl `nvf_skin_transmittance_profile`).
pub const PROFILE: [(f32, [f32; 3]); 6] = [
    (0.0064, [0.233, 0.455, 0.649]),
    (0.0484, [0.100, 0.336, 0.344]),
    (0.1870, [0.118, 0.198, 0.000]),
    (0.5670, [0.113, 0.007, 0.007]),
    (1.9900, [0.358, 0.004, 0.000]),
    (7.4100, [0.078, 0.000, 0.000]),
];

/// The profile along one axis at `x` mm: each Gaussian's one-dimensional marginal.
pub fn profile_1d(x: f32) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (v, w) in PROFILE {
        let g = (-x * x / (2.0 * v)).exp() / (std::f32::consts::TAU * v).sqrt();
        for c in 0..3 {
            out[c] += w[c] * g;
        }
    }
    out
}

/// The offsets (mm) of the taps, from -[`REACH_MM`] to +[`REACH_MM`], closer together near
/// the centre (quadratic, as Jimenez et al. 2015 place theirs), where the narrow Gaussians
/// that carry most of the green and blue are.
pub fn offsets() -> [f32; TAPS] {
    let half = (TAPS / 2) as f32;
    std::array::from_fn(|i| {
        let t = (i as f32 - half) / half;
        REACH_MM * t * t.abs()
    })
}

/// The one-dimensional kernel: each tap's weight is the profile integrated over the span
/// between the midpoints to its neighbours (the outer taps take the tail beyond), each
/// channel's weights then made to add to 1. Applied along x then y, the product is not the
/// profile's sum of Gaussians exactly (the separable approximation of Jimenez et al. 2015),
/// but its variance along each axis is the profile's [checked: tests].
pub fn kernel() -> [Vec4; TAPS] {
    let o = offsets();
    let mut w = [[0.0f32; 3]; TAPS];
    for i in 0..TAPS {
        let lo = if i == 0 { -REACH_MM * 2.0 } else { 0.5 * (o[i - 1] + o[i]) };
        let hi = if i == TAPS - 1 { REACH_MM * 2.0 } else { 0.5 * (o[i] + o[i + 1]) };
        // Midpoint rule on 64 steps: the narrowest Gaussian (σ 0.08 mm) inside the centre's
        // span of 0.0625 mm each side is resolved too.
        let n = 64;
        let dx = (hi - lo) / n as f32;
        for k in 0..n {
            let p = profile_1d(lo + (k as f32 + 0.5) * dx);
            for c in 0..3 {
                w[i][c] += p[c] * dx;
            }
        }
    }
    let mut sum = [0.0f32; 3];
    for t in &w {
        for c in 0..3 {
            sum[c] += t[c];
        }
    }
    std::array::from_fn(|i| Vec4::new(w[i][0] / sum[0], w[i][1] / sum[1], w[i][2] / sum[2], o[i]))
}

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
struct SsssUniform {
    params: Vec4,
    rect: Vec4,
    kernel: [Vec4; TAPS],
}

#[derive(Resource, Default)]
struct SsssUniformBuffers(HashMap<Entity, (UniformBuffer<SsssUniform>, SsssUniform)>);

#[derive(Resource)]
struct SsssPipelines {
    layout: BindGroupLayoutDescriptor,
    blur_h: CachedRenderPipelineId,
    blur_v_base: RenderPipelineDescriptor,
    blur_v: HashMap<TextureFormat, CachedRenderPipelineId>,
}

#[derive(Component)]
pub(crate) struct SsssView {
    format: TextureFormat,
    blurred_x: CachedTexture,
    albedo: CachedTexture,
    spec: CachedTexture,
    blur_v: CachedRenderPipelineId,
    uniform: Buffer,
}

impl SsssView {
    pub(crate) fn spec_view(&self) -> &TextureView {
        &self.spec.default_view
    }

    pub(crate) fn spec_size(&self) -> Extent3d {
        self.spec.texture.size()
    }
}

/// 1x1 placeholder storage textures bound at bindings 51-52 until [`prepare`] points the
/// view at this frame's textures (and kept where the pass does not run: no skin fragment
/// writes then, the split needing what the pass needs, nif_material.rs `skin_split_applies`).
#[derive(Resource)]
struct AlbedoPlaceholder {
    albedo: TextureView,
    spec: TextureView,
}

/// The set of `prepare` in `RenderSystems::PrepareResources` so G4a `prepare_skin_sss` can
/// inspect this frame's `SsssView` without a race.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScreenSssPrepareSet;

/// The set of the pass that draws the blurred skin over the main texture, for the passes that read
/// the picture after it (the screen-space reflections, surface_buffer/reflect.rs).
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScreenSssPass;

pub struct ScreenSssPlugin;

impl Plugin for ScreenSssPlugin {
    fn build(&self, app: &mut App) {
        if !nvf_assets::authored::screen_sss_enabled() {
            return;
        }
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<SsssUniformBuffers>()
            .init_resource::<SsssBindGroupCache>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(ExtractSchedule, extract_skin_albedo)
            .add_systems(
                Render,
                prepare
                    .in_set(ScreenSssPrepareSet)
                    .in_set(RenderSystems::PrepareResources)
                    .after(bevy::core_pipeline::core_3d::prepare_prepass_textures),
            )
            .add_systems(
                Core3d,
                clear_skin_albedo
                    .in_set(Core3dSystems::MainPass)
                    .before(main_opaque_pass_3d),
            )
            .add_systems(
                Core3d,
                screen_sss_pass
                    .in_set(Core3dSystems::MainPass)
                    .in_set(ScreenSssPass)
                    .after(main_opaque_pass_3d)
                    .before(bevy::pbr::main_transmissive_pass_3d)
                    .before(crate::fsr::capture_opaque),
            );
    }
}

fn init_pipelines(mut commands: Commands, cache: Res<PipelineCache>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        "ssss_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_depth_2d(),
                uniform_buffer::<SsssUniform>(false),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    );
    let shader = assets.load("embedded://nvforever/sss_screen.wesl");
    let base = |label: &'static str, entry: &'static str, defs: Vec<bevy::shader::ShaderDefVal>| RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: shader.clone(), entry_point: Some(entry.into()), shader_defs: defs, ..default() }),
        ..default()
    };
    let mut blur_h = base("ssss_blur_h_pipeline", "blur_h", vec![]);
    if let Some(f) = blur_h.fragment.as_mut() {
        f.targets = vec![Some(ColorTargetState { format: TEMP_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
    }
    let blur_h = cache.queue_render_pipeline(blur_h);
    let blur_v_base = base("ssss_blur_v_pipeline", "blur_v", vec!["VERTICAL".into()]);
    commands.insert_resource(SsssPipelines { layout, blur_h, blur_v_base, blur_v: HashMap::default() });
}

fn create_placeholder(device: &RenderDevice) -> AlbedoPlaceholder {
    let make = |label, format| {
        device
            .create_texture(&TextureDescriptor {
                label: Some(label),
                size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&TextureViewDescriptor::default())
    };
    AlbedoPlaceholder {
        albedo: make("ssss_albedo_placeholder", ALBEDO_FORMAT),
        spec: make("ssss_spec_placeholder", SPEC_FORMAT),
    }
}

/// Give the main camera's view bevy_pbr's `NvfSkinAlbedoBindings` (bindings 51-52), inserted
/// only here as bevy_pbr requires; [`prepare`] points them at this frame's textures.
fn extract_skin_albedo(
    mut commands: Commands,
    cams: Extract<Query<RenderEntity, With<FlyCam>>>,
    bound: Query<Entity, With<NvfSkinAlbedoBindings>>,
    device: Res<RenderDevice>,
    mut placeholder: Local<Option<(TextureView, TextureView)>>,
) {
    if placeholder.is_none() {
        let created = create_placeholder(&device);
        *placeholder = Some((created.albedo.clone(), created.spec.clone()));
        commands.insert_resource(created);
    }
    let Some((albedo, spec)) = placeholder.clone() else { return };
    let cams: Vec<Entity> = cams.iter().collect();
    for e in &bound {
        if !cams.contains(&e) {
            commands.entity(e).try_remove::<NvfSkinAlbedoBindings>();
        }
    }
    for e in cams {
        if !bound.contains(e) {
            commands.entity(e).try_insert(NvfSkinAlbedoBindings { texture: albedo.clone(), spec: spec.clone() });
        }
    }
}

type SsssPassViewFilter<Target, Prepass> = (With<ExtractedView>, With<Target>, With<Prepass>);

fn prune_ssss_bind_group_cache<V, Target: Component, Prepass: Component>(
    cache: &mut EntityHashMap<V>,
    pass_views: &Query<(), SsssPassViewFilter<Target, Prepass>>,
) {
    cache.retain(|entity, _| pass_views.contains(*entity));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SsssPipelines>,
    mut textures: ResMut<TextureCache>,
    mut transient: Option<ResMut<crate::vram_transient::TransientAliasCache>>,
    mut uniform_buffers: ResMut<SsssUniformBuffers>,
    mut bg_cache: ResMut<SsssBindGroupCache>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut views: Query<(Entity, &ExtractedView, &Msaa, Option<&ExtractedCamera>, Option<&MainPassResolutionOverride>, Has<SsssView>, Option<&mut NvfSkinAlbedoBindings>)>,
    pass_views: Query<(), (With<ExtractedView>, With<ViewTarget>, With<ViewPrepassTextures>)>,
    placeholder: Option<Res<AlbedoPlaceholder>>,
) {
    uniform_buffers.0.retain(|e, _| views.contains(*e));
    prune_ssss_bind_group_cache(&mut bg_cache.views, &pass_views);
    for (entity, view, msaa, camera, resolution, has, mut skin_albedo) in &mut views {
        // Without the pass the view keeps the placeholder (and its pipelines no split).
        if let (Some(b), Some(p)) = (skin_albedo.as_deref_mut(), placeholder.as_deref()) {
            b.texture = p.albedo.clone();
            b.spec = p.spec.clone();
        }
        let drop_view = |commands: &mut Commands, bg_cache: &mut SsssBindGroupCache| {
            bg_cache.views.remove(&entity);
            if has {
                commands.entity(entity).remove::<SsssView>();
            }
        };
        // The views whose skin pipelines take NVF_SKIN_SPLIT (nif_material.rs
        // `skin_split_applies`): HDR, perspective, one sample. Their depth prepass is
        // checked in the pass.
        let proj_y = view.clip_from_view.y_axis.y;
        let near = view.clip_from_view.w_axis.z;
        let perspective = view.clip_from_view.w_axis.w == 0.0;
        let Some(full) = camera.and_then(|c| c.physical_target_size).filter(|s| s.x > 0 && s.y > 0) else {
            drop_view(&mut commands, &mut bg_cache);
            continue;
        };
        if !camera.is_some_and(|c| c.hdr) || msaa.samples() > 1 || !perspective || proj_y.abs() <= 1e-4 || near <= 0.0 {
            drop_view(&mut commands, &mut bg_cache);
            continue;
        }
        let format = view.target_format;
        let blur_v = match pipelines.blur_v.get(&format) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.blur_v_base.clone();
                if let Some(f) = d.fragment.as_mut() {
                    f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.blur_v.insert(format, id);
                id
            }
        };
        let render = resolution.map_or(full, |r| r.0.min(full).max(UVec2::ONE));
        let blurred_desc = TextureDescriptor {
            label: Some("ssss_blurred_x"),
            size: Extent3d { width: full.x, height: full.y, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TEMP_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let blurred_x = match transient.as_deref_mut() {
            Some(alias) => alias.get(&device, &mut textures, crate::vram_transient::TransientPassGroup::ScreenSss, blurred_desc),
            None => textures.get(&device, blurred_desc),
        };
        // Without the colour buffer bound, the skin pipelines take no split (nif_material.rs
        // `skin_split_applies`), so there is nothing to blur.
        let Some(mut skin_albedo) = skin_albedo else {
            drop_view(&mut commands, &mut bg_cache);
            continue;
        };
        let albedo = textures.get(
            &device,
            TextureDescriptor {
                label: Some("ssss_skin_albedo"),
                size: Extent3d { width: full.x, height: full.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: ALBEDO_FORMAT,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            },
        );
        let spec = textures.get(
            &device,
            TextureDescriptor {
                label: Some("ssss_skin_spec"),
                size: Extent3d { width: full.x, height: full.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: SPEC_FORMAT,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        skin_albedo.texture = albedo.default_view.clone();
        skin_albedo.spec = spec.default_view.clone();
        // The focal length in pixels of the rectangle drawn (the projection maps y in
        // [-1, 1] onto its height).
        let focal_px = proj_y.abs() * render.y as f32 * 0.5;
        let max_step = if crate::surface_buffer::skin_sss::overrides_legacy_sss() { 0.0 } else { MAX_STEP_PX };
        let value = SsssUniform {
            params: Vec4::new(focal_px / MM_PER_UNIT, near, max_step, REACH_MM),
            rect: Vec4::new(0.0, 0.0, render.x as f32, render.y as f32),
            kernel: kernel(),
        };
        let entry = uniform_buffers.0.entry(entity).or_insert_with(|| {
            let mut buf = UniformBuffer::from(value);
            buf.set_label(Some("ssss_uniform"));
            buf.write_buffer(&device, &queue);
            (buf, value)
        });
        if entry.1 != value {
            entry.0.set(value);
            entry.0.write_buffer(&device, &queue);
            entry.1 = value;
        }
        let Some(buffer) = entry.0.buffer() else { continue };
        commands.entity(entity).insert(SsssView { format, blurred_x, albedo, spec, blur_v, uniform: buffer.clone() });
    }
}

/// The skin-colour texture's alpha when nothing marked a pixel this frame (sss.wesl: hair
/// writes 0, skin from 0.6): cleared before the opaque pass, so a pixel hair or skin left
/// in an earlier frame does not shade the skin beside it now.
const ALBEDO_CLEAR_ALPHA: f64 = 0.3;

fn clear_skin_albedo(view: ViewQuery<&SsssView>, mut ctx: RenderContext) {
    let ssss = view.into_inner();
    let pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssss_skin_albedo_clear"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssss.albedo.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: ALBEDO_CLEAR_ALPHA }),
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

fn canonical_view_pair<T: Ord + Copy>(a: T, b: T) -> (T, T) {
    if a <= b { (a, b) } else { (b, a) }
}

type SsssBlurHScope = (
    BindGroupLayoutId,
    Extent3d,
    TextureViewId,
    BufferId,
    TextureViewId,
    TextureViewId,
    (TextureViewId, TextureViewId),
);

type SsssBlurVKey = (
    BindGroupLayoutId,
    Extent3d,
    TextureViewId,
    BufferId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
);

/// Per-view bind-group cache for the separable horizontal/vertical SSSS passes.
/// `blur_h` splits invariant scope (layout/size/depth/uniform/albedo/spec) from the
/// alternating `ViewTarget` source view so a resize or target swap immediately drops
/// both ping-pong slots instead of pinning one stale handle.
struct SsssViewBindGroupCache<Scope, Key, VKey, T> {
    blur_h_scope: Option<Scope>,
    blur_h: [Option<(Key, T)>; 2],
    next_h: usize,
    blur_v: Option<(VKey, T)>,
}

impl<Scope, Key, VKey, T> Default for SsssViewBindGroupCache<Scope, Key, VKey, T> {
    fn default() -> Self {
        Self { blur_h_scope: None, blur_h: [None, None], next_h: 0, blur_v: None }
    }
}

impl<Scope: Copy + PartialEq, Key: Copy + PartialEq, VKey: Copy + PartialEq, T: Clone>
    SsssViewBindGroupCache<Scope, Key, VKey, T>
{
    fn get_or_create_h(&mut self, scope: Scope, source: Key, create: impl FnOnce() -> T) -> T {
        if self.blur_h_scope != Some(scope) {
            self.blur_h_scope = Some(scope);
            self.blur_h = [None, None];
            self.next_h = 0;
        }
        for (cached_source, bg) in self.blur_h.iter().flatten() {
            if *cached_source == source {
                return bg.clone();
            }
        }
        let idx = self.blur_h.iter().position(Option::is_none).unwrap_or_else(|| {
            let i = self.next_h & 1;
            self.next_h ^= 1;
            i
        });
        let bg = create();
        self.blur_h[idx] = Some((source, bg.clone()));
        bg
    }

    fn get_or_create_v(&mut self, key: VKey, create: impl FnOnce() -> T) -> T {
        if let Some((cached_key, bg)) = &self.blur_v {
            if *cached_key == key {
                return bg.clone();
            }
        }
        let bg = create();
        self.blur_v = Some((key, bg.clone()));
        bg
    }
}

#[derive(Resource, Default)]
struct SsssBindGroupCache {
    views: EntityHashMap<SsssViewBindGroupCache<SsssBlurHScope, TextureViewId, SsssBlurVKey, BindGroup>>,
}

/// Why [`screen_sss_pass`] drew nothing in a frame whose view had the pass prepared
/// ([`SsssView`]): the view's skin pipelines split their light all the same (nif_material.rs
/// `skin_split_applies` reads only the pipeline key), so the skin drawn in that frame is left as
/// its diffuse light with its colour divided out (sss/hook.rs `SKIN_MARK_TEXT`): bright, flat,
/// untextured, as if unlit. One such frame on a settings change goes unseen; a run of them
/// is a figure that glows, which is one candidate for #5450 [hypothesis: not reproduced,
/// read from the code].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkipReason {
    /// The view's format and its main texture disagree (`ssao::format_matches`).
    Format,
    /// The main texture or the prepass depth is multisampled.
    Multisampled,
    /// No depth prepass texture, or no depth-only view of it.
    NoDepth,
    /// The depth, the blur target or the skin buffers are not the main texture's size.
    Size,
    /// A blur pipeline is not compiled (yet, or it failed).
    Pipelines,
}

impl SkipReason {
    fn describe(self) -> &'static str {
        match self {
            SkipReason::Format => "the view's format and its picture disagree",
            SkipReason::Multisampled => "the picture or its depth is multisampled",
            SkipReason::NoDepth => "no depth prepass to read",
            SkipReason::Size => "the depth or the skin buffers are not the picture's size",
            SkipReason::Pipelines => "the blur pipelines are not ready",
        }
    }
}

/// Frames in a row the pass may skip before [`SkipLog`] reports it: about two seconds at 60
/// frames a second, far longer than the frame or two a settings change or a pipeline's
/// compilation takes [engineering choice].
const SKIP_REPORT_FRAMES: u32 = 120;

/// The diagnostic of #5450: counts the frames in a row the pass skipped and says, once a run
/// reaches [`SKIP_REPORT_FRAMES`] and again when it ends, how long it was and why, so a run
/// log tells whether glowing figures were skin left unrecombined.
#[derive(Default)]
struct SkipLog {
    streak: u32,
    reason: Option<SkipReason>,
    detail: String,
}

impl SkipLog {
    /// A frame skipped for `reason`; the line to log, if one is due.
    fn skipped(&mut self, reason: SkipReason, detail: impl FnOnce() -> String) -> Option<String> {
        self.streak = self.streak.saturating_add(1);
        if self.reason != Some(reason) {
            self.reason = Some(reason);
            self.detail = detail();
        }
        (self.streak == SKIP_REPORT_FRAMES).then(|| {
            format!(
                "screen-space skin scattering: skipped {} frames in a row ({}{}); skin drawn meanwhile shows its light without its colour, bright and flat (#5450)",
                self.streak,
                reason.describe(),
                self.suffix(),
            )
        })
    }

    /// A frame drawn; the line to log when it ends a reported run.
    fn drew(&mut self) -> Option<String> {
        let line = (self.streak >= SKIP_REPORT_FRAMES).then(|| {
            format!(
                "screen-space skin scattering: drawing again after {} skipped frames (last: {}{})",
                self.streak,
                self.reason.map_or("unknown", SkipReason::describe),
                self.suffix(),
            )
        });
        self.streak = 0;
        self.reason = None;
        self.detail.clear();
        line
    }

    fn suffix(&self) -> String {
        if self.detail.is_empty() { String::new() } else { format!(": {}", self.detail) }
    }
}

#[allow(clippy::too_many_arguments)]
fn screen_sss_pass(
    view: ViewQuery<(&ViewTarget, &ViewPrepassTextures, &SsssView)>,
    pipelines: Res<SsssPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut bg_cache: ResMut<SsssBindGroupCache>,
    mut ctx: RenderContext,
    mut active_logged: Local<bool>,
    mut error_logged: Local<bool>,
    mut skips: Local<SkipLog>,
) {
    let view_entity = view.entity();
    let (target, prepass, ssss) = view.into_inner();
    let mut skip = |reason: SkipReason, detail: &dyn Fn() -> String| {
        if let Some(line) = skips.skipped(reason, detail) {
            warn!("{line}");
        }
    };
    // Checked against this frame's textures: in the frame the anti-aliasing changes the
    // view's settings and its textures may disagree (ssao.rs `depth_multisampled`).
    if !crate::ssao::format_matches(target, ssss.format) {
        skip(SkipReason::Format, &|| format!("view {:?}, picture {:?}", ssss.format, target.main_texture_format()));
        bg_cache.views.remove(&view_entity);
        return;
    }
    if target.sampled_main_texture().is_some() || crate::ssao::depth_multisampled(prepass) == Some(true) {
        skip(SkipReason::Multisampled, &String::new);
        bg_cache.views.remove(&view_entity);
        return;
    }
    let Some(depth_tex) = prepass.depth.as_ref() else {
        skip(SkipReason::NoDepth, &String::new);
        bg_cache.views.remove(&view_entity);
        return;
    };
    let size = target.main_texture().size();
    if depth_tex.texture.texture.size() != size
        || ssss.blurred_x.texture.size() != size
        || ssss.albedo.texture.size() != size
        || ssss.spec.texture.size() != size
    {
        skip(SkipReason::Size, &|| {
            let wh = |e: Extent3d| format!("{}x{}", e.width, e.height);
            format!(
                "picture {}, depth {}, blur {}, colour {}, specular {}",
                wh(size),
                wh(depth_tex.texture.texture.size()),
                wh(ssss.blurred_x.texture.size()),
                wh(ssss.albedo.texture.size()),
                wh(ssss.spec.texture.size()),
            )
        });
        bg_cache.views.remove(&view_entity);
        return;
    }
    let (Some(blur_h), Some(blur_v)) = (cache.get_render_pipeline(pipelines.blur_h), cache.get_render_pipeline(ssss.blur_v)) else {
        if !*error_logged {
            for (name, id) in [("blur_h", pipelines.blur_h), ("blur_v", ssss.blur_v)] {
                if let CachedPipelineState::Err(err) = cache.get_render_pipeline_state(id) {
                    if !matches!(err, ShaderCacheError::ShaderImportNotYetAvailable | ShaderCacheError::ShaderNotLoaded(_)) {
                        warn!("screen-space skin scattering: {name} pipeline compilation failed: {err:?}");
                        *error_logged = true;
                    }
                }
            }
        }
        skip(SkipReason::Pipelines, &String::new);
        bg_cache.views.remove(&view_entity);
        return;
    };
    let Some(depth_view) = prepass.depth_only_view() else {
        skip(SkipReason::NoDepth, &|| "no depth-only view".to_string());
        bg_cache.views.remove(&view_entity);
        return;
    };
    if let Some(line) = skips.drew() {
        info!("{line}");
    }
    if !*active_logged {
        info!("screen-space skin scattering: active (separable 17-tap diffusion profile blur after the opaque pass)");
        *active_logged = true;
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_screen_sss");
    let layout = cache.get_bind_group_layout(&pipelines.layout);
    let main_view = target.main_texture_view();
    let target_pair = canonical_view_pair(main_view.id(), target.main_texture_other_view().id());
    let view_cache = bg_cache.views.entry(view_entity).or_default();

    let scope_h = (
        layout.id(),
        size,
        depth_view.id(),
        ssss.uniform.id(),
        ssss.albedo.default_view.id(),
        ssss.spec.default_view.id(),
        target_pair,
    );
    let group_h = view_cache.get_or_create_h(scope_h, main_view.id(), || {
        device.create_bind_group(
            "ssss_blur_h_group",
            &layout,
            &BindGroupEntries::sequential((
                depth_view,
                ssss.uniform.as_entire_binding(),
                main_view,
                &ssss.albedo.default_view,
                &ssss.spec.default_view,
            )),
        )
    });
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssss_blur_h_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &ssss.blurred_x.default_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(blur_h);
    pass.set_bind_group(0, &group_h, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);

    let key_v = (
        layout.id(),
        size,
        depth_view.id(),
        ssss.uniform.id(),
        ssss.blurred_x.default_view.id(),
        ssss.albedo.default_view.id(),
        ssss.spec.default_view.id(),
    );
    let group_v = view_cache.get_or_create_v(key_v, || {
        device.create_bind_group(
            "ssss_blur_v_group",
            &layout,
            &BindGroupEntries::sequential((
                depth_view,
                ssss.uniform.as_entire_binding(),
                &ssss.blurred_x.default_view,
                &ssss.albedo.default_view,
                &ssss.spec.default_view,
            )),
        )
    });
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ssss_blur_v_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: main_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(blur_v);
    pass.set_bind_group(0, &group_v, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);

    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5450's diagnostic: a frame or two skipped (a settings change, a pipeline compiling)
    /// says nothing; a run of skips is reported once, with its reason and detail, and its end
    /// once; a new run starts counting again.
    #[test]
    fn skip_log_reports_long_runs_once_and_their_end() {
        let mut log = SkipLog::default();
        assert!(log.skipped(SkipReason::Format, String::new).is_none());
        assert!(log.drew().is_none(), "a short run ends unreported");
        let mut lines = Vec::new();
        for _ in 0..SKIP_REPORT_FRAMES * 3 {
            lines.extend(log.skipped(SkipReason::Size, || "picture 3840x2160, depth 1920x1080".to_string()));
        }
        assert_eq!(lines.len(), 1, "one line for the run: {lines:?}");
        assert!(lines[0].contains(&format!("skipped {SKIP_REPORT_FRAMES} frames")), "{}", lines[0]);
        assert!(lines[0].contains(SkipReason::Size.describe()) && lines[0].contains("depth 1920x1080"), "{}", lines[0]);
        assert!(lines[0].contains("#5450"), "{}", lines[0]);
        let end = log.drew().expect("the end of a reported run");
        assert!(end.contains(&format!("after {} skipped frames", SKIP_REPORT_FRAMES * 3)), "{end}");
        assert!(log.drew().is_none(), "said once");
        for _ in 0..SKIP_REPORT_FRAMES - 1 {
            assert!(log.skipped(SkipReason::Pipelines, String::new).is_none());
        }
        let line = log.skipped(SkipReason::Pipelines, String::new).expect("a new run counts from 0");
        assert!(line.contains(SkipReason::Pipelines.describe()) && !line.contains(": )"), "{line}");
    }

    /// The detail is the latest reason's: a run that changes reason reports the one it has
    /// when it is reported.
    #[test]
    fn skip_log_keeps_the_latest_reason() {
        let mut log = SkipLog::default();
        for _ in 0..SKIP_REPORT_FRAMES - 1 {
            assert!(log.skipped(SkipReason::Format, || "view Rgba16Float, picture Rgba8UnormSrgb".to_string()).is_none());
        }
        let line = log.skipped(SkipReason::NoDepth, String::new).expect("reported at the threshold");
        assert!(line.contains(SkipReason::NoDepth.describe()) && !line.contains("Rgba8"), "{line}");
    }

    #[test]
    fn the_kernel_adds_to_one_per_channel_is_symmetric_and_red_reaches_farthest() {
        let k = kernel();
        for c in 0..3 {
            let sum: f32 = k.iter().map(|t| t[c]).sum();
            assert!((sum - 1.0).abs() < 1e-5, "channel {c} adds to {sum}");
        }
        for i in 0..TAPS {
            let j = TAPS - 1 - i;
            assert!((k[i].w + k[j].w).abs() < 1e-6, "offsets symmetric");
            assert!((k[i].truncate() - k[j].truncate()).abs().max_element() < 1e-6, "weights symmetric");
        }
        assert_eq!(k[TAPS / 2].w, 0.0, "the centre tap at the centre");
        // The share of each channel's light that leaves the centre tap: red most, blue least.
        let spread: Vec<f32> = (0..3).map(|c| 1.0 - k[TAPS / 2][c]).collect();
        assert!(spread[0] > spread[1] && spread[1] > spread[2], "red spreads farthest: {spread:?}");
    }

    #[test]
    fn the_kernel_keeps_the_profiles_variance_along_an_axis() {
        // A separable pair keeps the variance along each axis of the profile's marginal:
        // the weighted sum of the Gaussians' variances.
        let k = kernel();
        for c in 0..3 {
            let want: f32 = PROFILE.iter().map(|(v, w)| v * w[c]).sum::<f32>() / PROFILE.iter().map(|(_, w)| w[c]).sum::<f32>();
            let got: f32 = k.iter().map(|t| t[c] * t.w * t.w).sum();
            // The taps are discrete and the tail past REACH_MM folds onto the outer taps.
            assert!((got - want).abs() < 0.12 * want + 0.002, "channel {c}: variance {got} mm², profile {want} mm²");
        }
    }

    #[test]
    fn the_reach_leaves_under_one_percent_of_red_beyond_it() {
        let n = 4000;
        let dx = 40.0 / n as f32;
        let (mut inside, mut total) = (0.0, 0.0);
        for i in 0..n {
            let x = -20.0 + (i as f32 + 0.5) * dx;
            let r = profile_1d(x)[0] * dx;
            total += r;
            if x.abs() <= REACH_MM {
                inside += r;
            }
        }
        assert!(1.0 - inside / total < 0.01, "red beyond {REACH_MM} mm: {}", 1.0 - inside / total);
    }

    #[test]
    fn uniform_matches_the_shader() {
        let source = include_str!("../sss_screen.wesl");
        let fields = ["params: vec4<f32>,", "rect: vec4<f32>,", "kernel: array<vec4<f32>, 17>,"];
        let at: Vec<usize> = fields.iter().map(|f| source.find(f).unwrap_or_else(|| panic!("{f}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "uniform fields in Rust order");
        assert!(source.contains(&format!("const TAPS: u32 = {TAPS}u;")));
        assert!(source.contains(&format!("const MM_PER_UNIT: f32 = {MM_PER_UNIT};")));
        assert_eq!(<SsssUniform as ShaderType>::min_size().get(), (2 + TAPS as u64) * 16);
    }

    #[test]
    fn the_marks_agree() {
        let shader = include_str!("../sss_screen.wesl");
        let sss = include_str!("../sss.wesl");
        assert!(sss.contains("const NVF_MARK_SKIN: f32 = 0.6;") && shader.contains("const MARK_SKIN: f32 = 0.6;"));
        assert!(sss.contains("const NVF_MARK_STRAND: f32 = 0.4;") && shader.contains("const MARK_STRAND: f32 = 0.4;"));
        assert!(sss.contains("textureStore(nvf_skin_albedo, vec2<i32>(floor(frag_coord.xy)), vec4(0.0));"), "hair writes 0");
        // The clear lies between hair (0, under MARK_HAIR_BELOW) and skin (from 0.6).
        assert!(shader.contains("const MARK_HAIR_BELOW: f32 = 0.15;"));
        const { assert!(ALBEDO_CLEAR_ALPHA > 0.15 && ALBEDO_CLEAR_ALPHA < 0.6) };
    }

    /// sss.wesl `nvf_skin_split_fogged`: the diffuse share the main target carries, from the
    /// fogged whole colour, the fogged specular light and the post-scatter colour.
    fn fog_split(whole: Vec3, spec: Vec3, post: Vec3) -> Vec3 {
        (whole - spec).max(Vec3::ZERO) / post
    }

    /// sss_screen.wesl `blur_v` (no hairline shade): the blurred diffuse share times the
    /// post-scatter colour, plus the specular buffer.
    fn recombine(diffuse: Vec3, post: Vec3, spec: Vec3) -> Vec3 {
        (diffuse * post + spec).max(Vec3::ZERO)
    }

    /// The game's fog (fog.rs `GAME_FOG`) at share `s`: blended in linear light (indoors) or
    /// in display values (outdoors, `bi.x` 1).
    fn fogged(c: Vec3, fog: Vec3, s: f32, display: bool) -> Vec3 {
        if display {
            let g = |v: Vec3| v.max(Vec3::ZERO).powf(1.0 / 2.2);
            g(c).lerp(g(fog), s).powf(2.2)
        } else {
            c.lerp(fog, s)
        }
    }

    fn close(a: Vec3, b: Vec3, what: &str) {
        assert!((a - b).abs().max_element() < 1e-4 * (1.0 + b.abs().max_element()), "{what}: {a} against {b}");
    }

    /// #6854: under the split the fog is applied once, to the recombined colour. The diffuse
    /// light of skin pixels at one distance, a cheek's, with the skin's colour, its specular
    /// light and the fog's share.
    #[test]
    fn the_skin_split_fogs_the_recombined_colour_once() {
        let fog = Vec3::new(0.55, 0.48, 0.40);
        let post = [Vec3::new(0.62, 0.38, 0.30), Vec3::new(0.70, 0.45, 0.36), Vec3::new(0.45, 0.22, 0.20)];
        let diffuse = [Vec3::new(1.4, 1.1, 0.9), Vec3::new(0.2, 0.15, 0.1), Vec3::new(3.0, 2.6, 2.2)];
        let spec = [Vec3::new(0.05, 0.05, 0.06), Vec3::ZERO, Vec3::new(0.6, 0.6, 0.65)];
        let weights = [0.5, 0.3, 0.2];
        for s in [0.0, 0.2, 0.6, 1.0] {
            for display in [false, true] {
                // Where the blur leaves the light as drawn, the pixel is the fogged whole colour.
                for ((d, p), sp) in diffuse.iter().zip(&post).zip(&spec) {
                    let whole = *d * *p + *sp;
                    let spec_f = fogged(*sp, fog, s, display);
                    let carried = fog_split(fogged(whole, fog, s, display), spec_f, *p);
                    close(recombine(carried, *p, spec_f), fogged(whole, fog, s, display), &format!("as drawn, share {s}, display {display}"));
                }
            }
            // Fog in linear light: the fog of the blurred colour, whatever the blur.
            let carried: Vec3 = (0..3)
                .map(|i| fog_split(fogged(diffuse[i] * post[i] + spec[i], fog, s, false), fogged(spec[i], fog, s, false), post[i]) * weights[i])
                .sum();
            let blurred: Vec3 = (0..3).map(|i| diffuse[i] * weights[i]).sum();
            close(
                recombine(carried, post[0], fogged(spec[0], fog, s, false)),
                fogged(blurred * post[0] + spec[0], fog, s, false),
                &format!("blurred, share {s}"),
            );
        }
        // Full fog: the fog's colour on any skin, not the fog's colour times the skin's.
        for display in [false, true] {
            let spec_f = fogged(spec[2], fog, 1.0, display);
            let carried = fog_split(fogged(diffuse[2] * post[2] + spec[2], fog, 1.0, display), spec_f, post[2]);
            close(recombine(carried, post[2], spec_f), fog, &format!("full fog, display {display}"));
        }
    }

    /// #6854, the fog blended in display values (outdoors without the aerial LUT) under the
    /// blur, for one skin colour (the post-scatter colour and the specular light the same
    /// at every tap): each tap is fogged before the blur, so the pass draws the blur of the
    /// fogged colours, which that fog, concave in the colour, puts below, never above, the
    /// fog of the blurred colour (Jensen's inequality) [design]. Where the post-scatter
    /// colour changes between taps this does not hold (the next test). The worked example
    /// of sss.wesl's note: fog share 0.3, fog display value 0.75, two taps at half weight
    /// of whole colour 0.01 and 1, no specular light: 0.460 against 0.513, under 11 %
    /// darker; a 2:1 step between the taps stays within 1 %.
    #[test]
    fn display_fog_under_the_blur_is_the_blur_of_the_fogged_colours() {
        let fog = Vec3::splat(0.75f32.powf(2.2));
        let post = Vec3::new(0.62, 0.38, 0.30);
        // Two taps of the same skin (post-scatter colour, no specular light) at half weight.
        let pass = |a: f32, b: f32, s: f32| {
            let spec_f = fogged(Vec3::ZERO, fog, s, true);
            let carried = [a, b].map(|w| fog_split(fogged(Vec3::splat(w), fog, s, true), spec_f, post) * 0.5);
            recombine(carried[0] + carried[1], post, spec_f)
        };
        let drawn = pass(0.01, 1.0, 0.3);
        let exact = fogged(Vec3::splat(0.505), fog, 0.3, true);
        close(drawn, (fogged(Vec3::splat(0.01), fog, 0.3, true) + fogged(Vec3::ONE, fog, 0.3, true)) * 0.5, "the blur of the fogged colours");
        assert!((drawn.x - 0.4596).abs() < 1e-3 && (exact.x - 0.5127).abs() < 1e-3, "the worked example: {drawn} against {exact}");
        assert!(drawn.max_element() < exact.min_element(), "darker than the fog of the blurred colour: {drawn} against {exact}");
        assert!(drawn.min_element() > 0.89 * exact.max_element(), "within 11 %: {drawn} against {exact}");
        // One skin colour: below, never above, at any share and step; a 2:1 step within 1 %.
        for s in [0.1, 0.3, 0.6, 0.9] {
            for (a, b) in [(0.01, 1.0), (0.1, 1.0), (0.25, 0.5), (0.5, 1.0)] {
                let drawn = pass(a, b, s).x;
                let exact = fogged(Vec3::splat(0.5 * (a + b)), fog, s, true).x;
                assert!(drawn <= exact * (1.0 + 1e-5), "share {s}, taps {a} and {b}: {drawn} above {exact}");
                if b <= 2.0 * a {
                    assert!(drawn > 0.99 * exact, "share {s}, taps {a} and {b}: {drawn} more than 1 % below {exact}");
                }
            }
        }
    }

    /// #6854, the counter-case to the test above: under the fog blended in display values a
    /// post-scatter colour P that changes between taps can come out brighter than the fog
    /// of the blurred colour. Each tap carries (f(P D + S) - f(S)) / P, D times f's slope
    /// from S to P D + S, which is steeper on darker skin, and the pass multiplies the blur
    /// by the centre's P. sss.wesl's second worked example: the same fog, diffuse share 1
    /// and no specular light at both taps, a centre of P 0.6 tapping P 0.2 (a mole, the
    /// lips) at half weight: 0.674 against 0.579, about 16 % brighter; the other way round
    /// 0.250 against 0.281, about 11 % darker. The fog in linear light, affine, gives the
    /// same taps exactly. The pass's formulas are the mirrors above (`fog_split`,
    /// `recombine`), not the shader itself [design].
    #[test]
    fn display_fog_under_the_blur_with_a_changing_skin_colour_takes_either_sign() {
        let fog = Vec3::splat(0.75f32.powf(2.2));
        // Two taps of diffuse share 1, no specular light, post-scatter colours `centre` and
        // `other`, at half weight: what the pass draws at the centre, and the fog of the
        // colour it draws unfogged (the centre's P times the blurred share 1).
        let pass = |centre: f32, other: f32, display: bool| {
            let spec_f = fogged(Vec3::ZERO, fog, 0.3, display);
            let carried = [centre, other].map(|p| fog_split(fogged(Vec3::splat(p), fog, 0.3, display), spec_f, Vec3::splat(p)) * 0.5);
            (recombine(carried[0] + carried[1], Vec3::splat(centre), spec_f).x, fogged(Vec3::splat(centre), fog, 0.3, display).x)
        };
        let (drawn, exact) = pass(0.6, 0.2, true);
        assert!((drawn - 0.6737).abs() < 1e-3 && (exact - 0.5788).abs() < 1e-3, "the bright centre: {drawn} against {exact}");
        assert!(drawn > 1.15 * exact, "a bright centre tapping dark skin comes out brighter: {drawn} against {exact}");
        let (drawn, exact) = pass(0.2, 0.6, true);
        assert!((drawn - 0.2496).abs() < 1e-3 && (exact - 0.2813).abs() < 1e-3, "the dark centre: {drawn} against {exact}");
        assert!(drawn < 0.9 * exact, "a dark centre tapping bright skin comes out darker: {drawn} against {exact}");
        for (centre, other) in [(0.6, 0.2), (0.2, 0.6)] {
            let (drawn, exact) = pass(centre, other, false);
            assert!((drawn - exact).abs() < 1e-5 * (1.0 + exact), "linear fog, P {centre} tapping {other}: {drawn} against {exact}");
        }
    }

    #[test]
    fn the_hook_mark_is_what_the_pass_reads() {
        let hook = include_str!("../../../vendor/bevy_pbr/src/render/pbr_functions.wesl");
        assert!(hook.contains("let nvf_skin_spec_hdr = view_bindings::view.exposure * nvf_skin_spec;"));
        assert!(hook.contains("output_color = vec4(max(output_color.rgb - nvf_skin_spec_hdr, vec3(0.0)) / nvf_skin_post, -1.0);"));
        // #6854: the fog's split, as `fog_split` and `recombine` above mirror it.
        let sss = include_str!("../sss.wesl");
        assert!(sss.contains("return max(whole - spec, vec3(0.0)) / nvf_skin_split_post;"));
        assert!(sss.contains("textureStore(nvf_skin_spec_buf, vec2<i32>(floor(frag_coord.xy)), vec4(max(spec, vec3(0.0)), 1.0));"));
        assert_eq!(sss.matches("textureStore(nvf_skin_spec_buf,").count(), 1, "the specular buffer written once, fogged");
        let material = include_str!("../../../nvf-assets/src/nif_material.wesl");
        assert!(material.contains("let skin_whole = main_pass_post_lighting_processing(pbr_input, vec4(out.color.rgb * nvf_skin_split_post + nvf_skin_split_spec, 1.0)).rgb;"));
        assert!(material.contains("let skin_spec = main_pass_post_lighting_processing(pbr_input, vec4(nvf_skin_split_spec, 1.0)).rgb;"));
        assert!(material.contains("out.color = vec4(nvf_skin_split_fogged(pbr_input.frag_coord, skin_whole, skin_spec), out.color.a);"));
        let shader = include_str!("../sss_screen.wesl");
        assert!(shader.contains("const SKIN_MARK: f32 = -0.5;"));
        assert!(shader.contains("if c.a > SKIN_MARK {"));
    }

    #[test]
    fn ssss_bind_group_cache_clears_both_h_slots_on_resize_or_same_size_target_pair_replacement() {
        let mut cache = SsssViewBindGroupCache::<(u32, u32, (u32, u32)), u32, (u32, u32), u32>::default();
        let mut h_builds = 0u32;
        let mut v_builds = 0u32;

        // Ping-pong across two ViewTarget main views within the same target pair hits 100%.
        let scope_pair_a = (1080, 1, canonical_view_pair(10, 11));
        let scope_pair_a_flipped = (1080, 1, canonical_view_pair(11, 10));
        assert_eq!(scope_pair_a, scope_pair_a_flipped);
        assert_eq!(cache.get_or_create_h(scope_pair_a, 10, || { h_builds += 1; 100 }), 100);
        assert_eq!(cache.get_or_create_h(scope_pair_a_flipped, 11, || { h_builds += 1; 101 }), 101);
        assert_eq!(cache.get_or_create_h(scope_pair_a, 10, || panic!("expected h hit")), 100);
        assert_eq!(cache.get_or_create_h(scope_pair_a_flipped, 11, || panic!("expected h hit")), 101);
        assert_eq!(h_builds, 2);

        // Same-size target-pair replacement (1080, depth=1 unchanged, new pair (20, 21))
        // must immediately clear BOTH old ping-pong slots so neither old view stays pinned.
        let scope_same_size_new_pair = (1080, 1, canonical_view_pair(20, 21));
        assert_eq!(cache.get_or_create_h(scope_same_size_new_pair, 20, || { h_builds += 1; 200 }), 200);
        assert!(cache.blur_h[1].is_none(), "old second ping-pong slot must be cleared on same-size target-pair swap");
        assert_eq!(h_builds, 3);

        // Resize / depth-swap also invalidates both horizontal ping-pong slots.
        let scope_1440 = (1440, 2, canonical_view_pair(30, 31));
        assert_eq!(cache.get_or_create_h(scope_1440, 30, || { h_builds += 1; 300 }), 300);
        assert!(cache.blur_h[1].is_none(), "old second ping-pong slot must be cleared on resize");
        assert_eq!(h_builds, 4);

        // Vertical pass caches by exact key and rebuilds on key change.
        assert_eq!(cache.get_or_create_v((1080, 1), || { v_builds += 1; 400 }), 400);
        assert_eq!(cache.get_or_create_v((1080, 1), || panic!("expected v hit")), 400);
        assert_eq!(cache.get_or_create_v((1440, 2), || { v_builds += 1; 401 }), 401);
        assert_eq!(v_builds, 2);
    }

    #[test]
    fn ssss_prepare_prunes_bind_group_cache_when_view_target_or_prepass_is_lost() {
        use bevy::ecs::system::RunSystemOnce;

        #[derive(Component)]
        struct MockTarget;
        #[derive(Component)]
        struct MockPrepass;
        #[derive(Resource, Default)]
        struct TestCache(EntityHashMap<u32>);

        let extracted = || ExtractedView {
            retained_view_entity: bevy::render::view::RetainedViewEntity::new(
                bevy::render::sync_world::MainEntity::from(Entity::PLACEHOLDER),
                None,
                0,
            ),
            clip_from_view: Mat4::IDENTITY,
            world_from_view: GlobalTransform::IDENTITY,
            clip_from_world: None,
            viewport: UVec4::new(0, 0, 1280, 720),
            color_grading: Default::default(),
            invert_culling: false,
            target_format: TextureFormat::Rgba16Float,
        };

        let mut world = World::new();
        let v_ok = world.spawn((extracted(), MockTarget, MockPrepass)).id();
        let v_lose_target = world.spawn((extracted(), MockTarget, MockPrepass)).id();
        let v_lose_prepass = world.spawn((extracted(), MockTarget, MockPrepass)).id();
        let v_despawn = world.spawn((extracted(), MockTarget, MockPrepass)).id();

        let mut cache = TestCache::default();
        cache.0.insert(v_ok, 1);
        cache.0.insert(v_lose_target, 2);
        cache.0.insert(v_lose_prepass, 3);
        cache.0.insert(v_despawn, 4);
        world.insert_resource(cache);

        let run_prune = |w: &mut World| {
            let _ = w.run_system_once(
                |mut cache: ResMut<TestCache>,
                 pass_views: Query<(), SsssPassViewFilter<MockTarget, MockPrepass>>| {
                    prune_ssss_bind_group_cache(&mut cache.0, &pass_views);
                },
            );
        };

        // All four eligible initially -> all retained.
        run_prune(&mut world);
        assert_eq!(world.resource::<TestCache>().0.len(), 4);

        // Losing ViewTarget, losing ViewPrepassTextures, or despawning each prunes immediately.
        world.entity_mut(v_lose_target).remove::<MockTarget>();
        world.entity_mut(v_lose_prepass).remove::<MockPrepass>();
        world.despawn(v_despawn);
        run_prune(&mut world);

        let kept = &world.resource::<TestCache>().0;
        assert!(kept.contains_key(&v_ok));
        assert!(!kept.contains_key(&v_lose_target), "missing ViewTarget must prune SSSS cache");
        assert!(!kept.contains_key(&v_lose_prepass), "missing ViewPrepassTextures must prune SSSS cache");
        assert!(!kept.contains_key(&v_despawn), "despawned view must prune SSSS cache");
    }
}
