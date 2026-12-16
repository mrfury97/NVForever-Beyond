//! Temporal anti-aliasing of the enhanced graphics (`graphics.rs`,
//! docs/design/graphics-enhanced.md §3.6): the projection is shifted by a sub-pixel
//! amount every frame (Halton 2,3, eight steps) and each frame is blended into a history
//! of the frames before, found again where the camera's move put it.
//!
//! It is the other choice to multisampling, not on top of it: while it is on the main
//! view is drawn without multisampling (the alpha-tested plants' edges are then tested
//! per pixel and smoothed by the jitter over the frames instead of by alpha to coverage).
//!
//! Bevy's TAA needs motion vectors from every material's prepass; the game's NIF, grass,
//! tree and water prepasses write depth only. So this pass finds the history from the
//! depth and the camera alone: each pixel's point is carried from this frame's camera to
//! the last frame's (`reproject`, worked out on the CPU in double precision, the world
//! being up to hundreds of thousands of units across). What moves by itself (actors,
//! plants in the wind, the water) is found where it was not; the history is clipped to
//! the colours around the pixel this frame (variance clipping in YCoCg), so it is not
//! smeared but keeps less of the smoothing while it moves. The first-person arms move with
//! the camera: points nearer than [`CAMERA_LOCKED`] are taken as not moving on the
//! screen.
//!
//! On the tonemapped picture after the ambient occlusion, before bloom, sharpening and
//! the image-space grade and its blur. On the main camera only, while it carries
//! [`TemporalAa`].
//!
//! Turned off while the game runs (the anti-aliasing choice, or a temporal upscaler taking
//! over: `graphics.rs` `apply`), the camera keeps its render-world entity and Bevy's sync
//! takes only [`TemporalAa`] off it; the pass's own state on that entity is dropped the
//! same frame ([`drop_stale`], #2955), and the pass runs only on a view that still carries
//! [`TemporalAa`]. Turned on again, its history starts over on its first pass that runs.

use crate::fly::FlyCam;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::schedule::ScheduleConfigs;
use bevy::ecs::system::ScheduleSystem;
use bevy::math::{DMat4, DVec3};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::camera::{MipBias, TemporalJitter};
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_depth_2d, uniform_buffer};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d,
    FilterMode, FragmentState, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

/// Share of this frame in the blend where the camera stands still [engineering choice:
/// about ten frames of history, the usual figure].
const BLEND: f32 = 0.1;
/// Share of this frame where the picture moves by [`FAST`] pixels or more a frame
/// [engineering choice: less history while moving, less blur].
const BLEND_MOVING: f32 = 0.5;
const FAST: f32 = 16.0;
/// Points nearer the camera than this (game units) are taken to move with it: the
/// first-person arms and the weapon [engineering choice; a wall this near also counts].
pub const CAMERA_LOCKED: f32 = 48.0;
/// Texture detail bias while the picture is jittered [engineering choice: a little sharper
/// than without, the jitter averages the extra detail out; Bevy's TAA uses -1].
const MIP_BIAS: f32 = -0.5;
/// The camera jumping further than this in a frame (game units) starts the history over
/// (doors, MoveTo, `--pos` test aids).
const CUT_DISTANCE: f64 = 400.0;

/// Temporal anti-aliasing on a camera. The fields are kept up to date by
/// [`follow_camera`]; only the camera that also has [`TemporalJitter`] is jittered.
#[derive(Component, ExtractComponent, Clone, Copy, Default)]
#[extract_app(bevy::render::RenderApp)]
pub struct TemporalAa {
    /// This frame's clip space (unjittered) to the last frame's.
    pub reproject: Mat4,
    /// x: the projection's near plane, y: [`CAMERA_LOCKED`], z: 1 when the history starts
    /// over this frame, w: unused.
    pub params: Vec4,
}

/// What the GPU gets (`taa.wesl` `Taa`).
#[derive(Clone, Copy, Default, ShaderType)]
struct TaaUniform {
    reproject: Mat4,
    /// x near, y camera-locked distance, z reset, w unused.
    params: Vec4,
    /// x still blend, y moving blend, z fast (pixels), w unused.
    blend: Vec4,
}

/// Live overlay tuning parameters for Temporal AA (`taa.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct TaaTuning {
    pub camera_locked: f32,
}

impl Default for TaaTuning {
    fn default() -> Self {
        Self { camera_locked: CAMERA_LOCKED }
    }
}

pub struct TaaPlugin;

impl Plugin for TaaPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "taa.wesl");
        app.init_resource::<TaaTuning>()
            .add_plugins(ExtractComponentPlugin::<TemporalAa>::default())
            .add_systems(PostUpdate, follow_camera.after(bevy::camera::CameraUpdateSystems).after(bevy::transform::TransformSystems::Propagate));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<Histories>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(Render, prepare_systems())
            .add_systems(
                Core3d,
                taa_pass.in_set(Core3dSystems::PostProcess).after(tonemapping).after(crate::ssao::ao_pass).before(crate::imagespace::blur_pass),
            );
    }
}

/// The render world's preparation, as [`TaaPlugin`] adds it to `Render`: the state of views
/// whose TAA was turned off dropped ([`drop_stale`]), then this frame's ([`prepare`]).
fn prepare_systems() -> ScheduleConfigs<ScheduleSystem> {
    (drop_stale::<TaaView>, prepare).chain().in_set(RenderSystems::PrepareResources).after(bevy::core_pipeline::core_3d::prepare_prepass_textures)
}

/// The 2,3 Halton point `i` (1-based), each part in 0..1.
fn halton(i: u32) -> Vec2 {
    let radical = |mut n: u32, base: u32| {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        while n > 0 {
            f /= base as f32;
            r += f * (n % base) as f32;
            n /= base;
        }
        r
    };
    Vec2::new(radical(i, 2), radical(i, 3))
}

/// The camera's world to clip matrix without jitter, in double precision.
fn clip_from_world(gt: &GlobalTransform, proj: &Projection) -> DMat4 {
    let clip_from_view = proj.get_clip_from_view().as_dmat4();
    clip_from_view * gt.to_matrix().as_dmat4().inverse()
}

/// Per frame: the next jitter step, the reprojection from this frame to the last, and
/// whether the history starts over (first frame, camera cut, window resized, a seamless door
/// crossing: `nvf_play::seamless::SwapCount`, each place keeping coordinates of its own
/// [design, #5771]).
#[allow(clippy::type_complexity)]
fn follow_camera(
    tuning: Option<Res<TaaTuning>>,
    mut cams: Query<(&GlobalTransform, &Projection, &Camera, Mut<TemporalAa>, Option<&mut TemporalJitter>), With<FlyCam>>,
    swaps: Option<Res<nvf_play::seamless::SwapCount>>,
    mut last: Local<Option<(DMat4, DVec3, UVec2)>>,
    mut step: Local<u32>,
    mut swaps_seen: Local<u32>,
) {
    let swaps = swaps.map_or(0, |s| s.0);
    let crossed = std::mem::replace(&mut *swaps_seen, swaps) != swaps;
    let Ok((gt, proj, camera, mut taa, jitter)) = cams.single_mut() else {
        *last = None;
        return;
    };
    let Projection::Perspective(p) = proj else { return };
    *step = *step % 8 + 1;
    if let Some(mut j) = jitter {
        j.offset = halton(*step) - Vec2::splat(0.5);
    }
    let now = clip_from_world(gt, proj);
    let pos = gt.translation().as_dvec3();
    let size = camera.physical_viewport_size().unwrap_or(UVec2::ONE);
    let (reproject, reset) = match *last {
        Some((prev, prev_pos, prev_size)) if !crossed && !taa.is_added() && prev_size == size && prev_pos.distance(pos) < CUT_DISTANCE => ((prev * now.inverse()).as_mat4(), 0.0),
        _ => (Mat4::IDENTITY, 1.0),
    };
    *last = Some((now, pos, size));
    let locked = tuning.as_deref().map_or(CAMERA_LOCKED, |t| t.camera_locked);
    taa.reproject = reproject;
    taa.params = Vec4::new(p.near, locked, reset, 0.0);
}

/// The components that turn temporal anti-aliasing on for a camera (with `Msaa::Off`,
/// which `graphics.rs` sets).
pub fn components() -> (TemporalAa, TemporalJitter, MipBias) {
    (TemporalAa { params: Vec4::new(5.0, CAMERA_LOCKED, 1.0, 0.0), ..default() }, TemporalJitter::default(), MipBias(MIP_BIAS))
}

#[derive(Resource)]
pub(crate) struct TaaPipelines {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    base: RenderPipelineDescriptor,
    by_format: HashMap<TextureFormat, CachedRenderPipelineId>,
}

/// Which history texture holds the last frame and its extent when valid.
#[derive(Default)]
struct History {
    a_holds_last: bool,
    written_size: Option<Extent3d>,
}

impl History {
    /// Read the previous frame's validity, then require a fresh draw to restore it.
    fn prepare(&mut self, wants_reset: bool, extent: Extent3d) -> (bool, bool) {
        let written_size = self.written_size.take();
        (wants_reset || written_size != Some(extent), self.a_holds_last)
    }

    fn record_draw(&mut self, extent: Extent3d) {
        self.a_holds_last = !self.a_holds_last;
        self.written_size = Some(extent);
    }
}

#[derive(Resource, Default)]
pub(crate) struct Histories(HashMap<Entity, History>);

/// A view whose TAA was turned off keeps its render entity, and Bevy's sync takes only
/// [`TemporalAa`] off it: drop the pass state `V` ([`TaaView`]) and the history with it,
/// or the pass would go on blending the frozen history of the last TAA frame into every
/// frame, under an upscaler or the other anti-aliasing (#2955). Generic over the state so
/// a test can stand in for the GPU resources.
fn drop_stale<V: Component>(mut commands: Commands, stale: Query<Entity, (With<V>, Without<TemporalAa>)>, mut histories: ResMut<Histories>) {
    for entity in &stale {
        commands.entity(entity).remove::<V>();
        histories.0.remove(&entity);
        info!("taa: off for a view: its pass state and history dropped");
    }
}

#[derive(Component)]
pub(crate) struct TaaView {
    pipeline: CachedRenderPipelineId,
    /// The picture's format the pipeline was built for.
    format: TextureFormat,
    read: CachedTexture,
    write: CachedTexture,
    uniform: UniformBuffer<TaaUniform>,
}

const HISTORY_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

fn history_descriptor(label: &'static str, target_extent: Extent3d) -> TextureDescriptor<'static> {
    TextureDescriptor {
        label: Some(label),
        size: target_extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: HISTORY_FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }
}

fn history_extents_match(target: Extent3d, read: Extent3d, write: Extent3d) -> bool {
    target == read && target == write
}

fn init_pipelines(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        "taa_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_depth_2d(),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<TaaUniform>(false),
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
    let base = RenderPipelineDescriptor {
        label: Some("taa_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://nvforever/taa.wesl"), ..default() }),
        ..default()
    };
    commands.insert_resource(TaaPipelines { layout, sampler, base, by_format: HashMap::default() });
}

/// What [`prepare`] reads of a view: its prepass and target as far as they are made yet.
type PrepareView = (Entity, &'static ExtractedView, &'static TemporalAa, Option<&'static ViewTarget>);

#[allow(clippy::too_many_arguments)]
fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<TaaPipelines>,
    mut textures: ResMut<TextureCache>,
    mut histories: ResMut<Histories>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    views: Query<PrepareView>,
) {
    let mut seen = Vec::new();
    for (entity, view, taa, target) in &views {
        seen.push(entity);
        let format = target.map_or(view.target_format, ViewTarget::main_texture_format);
        let pipeline = match pipelines.by_format.get(&format) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                if let Some(f) = d.fragment.as_mut() {
                    f.targets = vec![
                        Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL }),
                        Some(ColorTargetState { format: HISTORY_FORMAT, blend: None, write_mask: ColorWrites::ALL }),
                    ];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.by_format.insert(format, id);
                id
            }
        };
        // The viewport can lag a resize or cover only part of the render target.
        let size = history_size(target.map(target_size), view.viewport.zw());
        let extent = Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 };
        let mut history = |label| textures.get(&device, history_descriptor(label, extent));
        let (a, b) = (history("taa_history_a"), history("taa_history_b"));
        let state = histories.0.entry(entity).or_insert_with(|| {
            info!("taa: on for a view: its history starts over");
            History::default()
        });
        let (reset, a_holds_last) = state.prepare(taa.params.z > 0.5, extent);
        let (read, write) = if a_holds_last { (a, b) } else { (b, a) };
        let mut uniform = UniformBuffer::from(TaaUniform {
            reproject: taa.reproject,
            params: taa.params.with_z(if reset { 1.0 } else { 0.0 }),
            blend: Vec4::new(BLEND, BLEND_MOVING, FAST, 0.0),
        });
        uniform.write_buffer(&device, &queue);
        commands.entity(entity).insert(TaaView { pipeline, format, read, write, uniform });
    }
    histories.0.retain(|e, _| seen.contains(e));
}

/// The size of a view target's picture, the texture the pass writes beside the history.
fn target_size(target: &ViewTarget) -> UVec2 {
    let size = target.main_texture_other().size();
    UVec2::new(size.width, size.height)
}

/// The history's size: the view target's picture, which the pass writes in the same render
/// pass, so the two attachments always agree; the viewport only when there is no target
/// yet. The viewport can lag the target for a frame after a resolution change with the
/// upscaler turned off (2560x1440 history against a 1280x720 target, #5440).
fn history_size(target: Option<UVec2>, viewport: UVec2) -> UVec2 {
    target.unwrap_or(viewport).max(UVec2::ONE)
}

/// The views the pass runs on: those that carry [`TemporalAa`] this frame, not only a
/// [`TaaView`] left from an earlier frame (#2955).
type PassViews = With<TemporalAa>;

/// This frame blended into the history: into the picture and into the next history.
pub(crate) fn taa_pass(
    view: ViewQuery<(Entity, &ViewTarget, &TaaView, &ViewPrepassTextures, &Msaa), PassViews>,
    mut histories: ResMut<Histories>,
    pipelines: Res<TaaPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (entity, target, taa, prepass, msaa) = view.into_inner();
    if *msaa != Msaa::Off || crate::ssao::depth_multisampled(prepass) != Some(false) || !crate::ssao::format_matches(target, taa.format) {
        return;
    }
    // Check the next destination before post_process_write flips the target. A skipped
    // pass must leave the last valid picture selected.
    let extent = target.main_texture_other().size();
    if !history_extents_match(extent, taa.read.texture.size(), taa.write.texture.size()) {
        return;
    }
    let Some(depth) = prepass.depth_only_view() else { return };
    let Some(pipeline) = cache.get_render_pipeline(taa.pipeline) else { return };
    let Some(uniform) = taa.uniform.binding() else { return };
    // Both attachments must be the same size; a history from another size is not drawn
    // into (a validation error that ends the run, #5440). `prepare` sizes it from the target.
    let write = taa.write.texture.size();
    if UVec2::new(write.width, write.height) != target_size(target) {
        return;
    }
    // GPU time of the pass (recorded with --log-frame-times, graphics.rs).
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_taa");
    let post = target.post_process_write();
    let layout = cache.get_bind_group_layout(&pipelines.layout);
    let bind_group = device.create_bind_group(
        "taa_bind_group",
        &layout,
        &BindGroupEntries::sequential((post.source, &taa.read.default_view, depth, &pipelines.sampler, uniform)),
    );
    let attachment = |view| Some(RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: Operations::default() });
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("taa_pass"),
        color_attachments: &[attachment(post.destination), attachment(&taa.write.default_view)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    span.end(ctx.command_encoder());
    if let Some(history) = histories.0.get_mut(&entity) {
        history.record_draw(extent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn halton_steps_cover_the_pixel() {
        let pts: Vec<Vec2> = (1..=8).map(halton).collect();
        assert_eq!(pts[0], Vec2::new(0.5, 1.0 / 3.0));
        assert!(pts.iter().all(|p| p.x > 0.0 && p.x < 1.0 && p.y > 0.0 && p.y < 1.0));
        let mean = pts.iter().copied().sum::<Vec2>() / 8.0;
        assert!((mean - Vec2::splat(0.5)).length() < 0.1, "{mean}");
    }

    #[test]
    fn reprojection_of_a_still_camera_is_identity() {
        let gt = GlobalTransform::from(Transform::from_xyz(-69000.0, 8900.0, 3500.0).looking_to(Vec3::X, Vec3::Y));
        let proj = Projection::Perspective(PerspectiveProjection { near: 5.0, ..default() });
        let m = clip_from_world(&gt, &proj);
        let r = (m * m.inverse()).as_mat4();
        assert!(r.abs_diff_eq(Mat4::IDENTITY, 1e-5));
    }

    /// Stands in for [`TaaView`], whose textures need a GPU.
    #[derive(Component)]
    struct PassState;

    /// One render frame of the view `e` the way `prepare` takes it: `drop_stale` first, then,
    /// where the view carries `TemporalAa`, the history step (from a new entry when there is
    /// none) and the pass state put on. Returns whether the history started over, or `None`
    /// without TAA.
    fn frame(world: &mut World, e: Entity, size: Extent3d) -> Option<bool> {
        world.run_system_once(drop_stale::<PassState>).unwrap();
        if !world.entity(e).contains::<TemporalAa>() {
            return None;
        }
        let mut histories = world.resource_mut::<Histories>();
        let state = histories.0.entry(e).or_default();
        let (reset, _) = state.prepare(false, size);
        state.record_draw(size);
        world.entity_mut(e).insert(PassState);
        Some(reset)
    }

    /// Whether `taa_pass`'s view query (its filter) takes the view.
    fn pass_runs_on(world: &mut World, e: Entity) -> bool {
        world.query_filtered::<Entity, (With<PassState>, PassViews)>().iter(world).any(|v| v == e)
    }

    #[test]
    fn taa_off_drops_the_pass_state_and_on_again_starts_the_history_over() {
        let mut world = World::new();
        world.init_resource::<Histories>();
        let e = world.spawn(TemporalAa::default()).id();
        let large = Extent3d { width: 2560, height: 1440, depth_or_array_layers: 1 };
        let small = Extent3d { width: 1280, height: 720, depth_or_array_layers: 1 };
        // On: the first frame starts the history, the next keeps it.
        assert_eq!(frame(&mut world, e, large), Some(true));
        assert_eq!(frame(&mut world, e, large), Some(false));
        assert!(pass_runs_on(&mut world, e));
        // Off on the same render entity (the sync takes only TemporalAa off it): the pass
        // no longer takes it even before the sweep, and the sweep drops its state.
        world.entity_mut(e).remove::<TemporalAa>();
        assert!(!pass_runs_on(&mut world, e), "a left-over pass state alone must not run the pass");
        assert_eq!(frame(&mut world, e, large), None);
        assert!(!world.entity(e).contains::<PassState>(), "the stale pass state stayed on the view");
        assert!(!world.resource::<Histories>().0.contains_key(&e), "the stale history stayed");
        assert_eq!(frame(&mut world, e, small), None);
        // On again: the first frame starts the history over instead of reading the frozen one.
        world.entity_mut(e).insert(TemporalAa::default());
        assert_eq!(frame(&mut world, e, small), Some(true));
        assert_eq!(world.resource::<Histories>().0[&e].written_size, Some(small));
        assert!(pass_runs_on(&mut world, e));
        assert_eq!(frame(&mut world, e, small), Some(false));
    }

    #[test]
    fn history_attachments_match_the_destination_extent() {
        let large = Extent3d { width: 2560, height: 1440, depth_or_array_layers: 1 };
        let small = Extent3d { width: 1280, height: 720, depth_or_array_layers: 1 };
        for extent in [large, small] {
            let a = history_descriptor("taa_history_a", extent).size;
            let b = history_descriptor("taa_history_b", extent).size;
            assert_eq!((a, b), (extent, extent));
            assert!(history_extents_match(extent, a, b));
        }
        assert!(!history_extents_match(small, large, small));
        assert!(!history_extents_match(small, small, large));
    }

    /// The hookup the plugin uses: `drop_stale` (for the real `TaaView`) is in the render
    /// world's preparation and runs before `prepare`.
    #[test]
    fn the_render_world_drops_the_stale_state_before_prepare() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems(prepare_systems());
        assert_drops_before_prepare(&mut world, &mut schedule);
    }

    /// The `Render` schedule [`TaaPlugin`] itself registers, on a render sub-app without a
    /// GPU: registering `prepare` without `drop_stale` (or before it) fails here.
    #[test]
    fn the_plugin_registers_drop_stale_before_prepare() {
        let mut app = App::new();
        app.init_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>();
        app.insert_sub_app(RenderApp, bevy::app::SubApp::new());
        app.add_plugins(TaaPlugin);
        let render = app.sub_app_mut(RenderApp);
        render.world_mut().schedule_scope(Render, assert_drops_before_prepare);
    }

    /// `drop_stale::<TaaView>` and `prepare` are both in `schedule`, the first before.
    fn assert_drops_before_prepare(world: &mut World, schedule: &mut Schedule) {
        use std::any::TypeId;
        schedule.initialize(world).expect("the preparation's schedule builds");
        let order: Vec<TypeId> = schedule.systems().expect("initialized").map(|(_, system)| system.system_type()).collect();
        let at = |id: TypeId| order.iter().position(|t| *t == id);
        let drop = at(IntoSystem::into_system(drop_stale::<TaaView>).system_type()).expect("drop_stale::<TaaView> is not in the preparation");
        let prepare = at(IntoSystem::into_system(prepare).system_type()).expect("prepare is not in the preparation");
        assert!(drop < prepare, "drop_stale must run before prepare");
    }

    /// `taa_pass` itself (not only [`PassViews`]) reads [`TaaView`] only on views with
    /// [`TemporalAa`].
    #[test]
    fn the_pass_query_takes_only_views_that_carry_taa() {
        let mut world = World::new();
        let mut pass = IntoSystem::into_system(taa_pass);
        let access = pass.initialize(&mut world);
        let (taa, view) = (world.component_id::<TemporalAa>().expect("registered"), world.component_id::<TaaView>().expect("registered"));
        let set = access.to_filtered_access_set();
        let reads_view: Vec<_> = set.filtered_accesses().iter().filter(|a| a.access().has_read(view)).collect();
        assert!(!reads_view.is_empty(), "taa_pass reads TaaView");
        assert!(reads_view.iter().all(|a| a.with_filters().any(|c| c == taa)), "taa_pass must take only views with TemporalAa");
    }

    #[test]
    fn the_history_takes_the_target_size_over_a_lagging_viewport() {
        // #5440: the resolution went to 1280x720 and the upscaler off; the viewport still
        // read the old 2560x1440 for a frame.
        let (target, stale) = (UVec2::new(1280, 720), UVec2::new(2560, 1440));
        assert_eq!(history_size(Some(target), stale), target);
        assert_eq!(history_size(None, stale), stale, "no target yet: the viewport");
        assert_eq!(history_size(None, UVec2::ZERO), UVec2::ONE);
    }

    #[test]
    fn the_history_starts_over_when_asked_unwritten_or_resized() {
        let size = Extent3d { width: 1280, height: 720, depth_or_array_layers: 1 };
        let bigger = Extent3d { width: 1600, height: 900, ..size };
        let mut history = History::default();
        assert_eq!(history.prepare(false, size), (true, false), "nothing written yet");
        history.record_draw(size);
        assert_eq!(history.prepare(false, size), (false, true), "the textures swap");
        history.record_draw(size);
        assert_eq!(history.prepare(true, size), (true, false), "the camera cut");
        history.record_draw(size);
        assert!(history.prepare(false, bigger).0, "resized");
    }

    #[test]
    fn rejected_extent_preserves_the_destination_and_history_until_the_next_draw() {
        use bevy::camera::{CameraMainTextureUsages, ClearColorConfig};
        use bevy::ecs::schedule::ScheduleLabel;
        use bevy::render::camera::ExtractedCamera;
        use bevy::render::renderer::{CurrentView, PendingCommandBuffers};
        use bevy::render::texture::DepthStencilAttachment;
        use bevy::render::view::{ExtractedView, RetainedViewEntity, ViewTargetAttachments, prepare_view_targets};
        use bevy::shader::Shader;

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let queue = RenderQueue::new(queue);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Shader>()
            .init_resource::<FullscreenShader>()
            .init_resource::<ClearColor>()
            .init_resource::<ViewTargetAttachments>()
            .init_resource::<Histories>()
            .init_resource::<PendingCommandBuffers>()
            .init_resource::<TextureCache>()
            .insert_resource(device.clone())
            .insert_resource(queue.clone())
            .insert_resource(PipelineCache::new(device.clone(), true))
            .add_systems(Startup, init_pipelines);
        app.update();
        let world = app.world_mut();
        // Supply the actual embedded shaders directly to the cache so this test
        // can compile the real pipeline without waiting for asynchronous asset IO.
        let base = &world.resource::<TaaPipelines>().base;
        let vertex = base.vertex.shader.id();
        let fragment = base.fragment.as_ref().unwrap().shader.id();
        let mut cache = world.resource_mut::<PipelineCache>();
        cache.set_shader(vertex, Shader::from_wesl(
            include_str!("../../vendor/bevy_core_pipeline/src/fullscreen_vertex_shader.wesl"),
            "embedded://bevy_core_pipeline/fullscreen_vertex_shader.wesl",
        ));
        cache.set_shader(fragment, Shader::from_wesl(include_str!("taa.wesl"), "embedded://nvforever/taa.wesl"));

        let size = Extent3d { width: 32, height: 32, depth_or_array_layers: 1 };
        let depth = world.resource_mut::<TextureCache>().get(&device, TextureDescriptor {
            format: TextureFormat::Depth32Float,
            ..history_descriptor("test prepass depth", size)
        });
        let entity = world.spawn((
            ExtractedCamera {
                target: None, physical_viewport_size: Some(UVec2::splat(32)), physical_target_size: Some(UVec2::splat(32)),
                viewport: None, schedule: Core3d.intern(), order: 0, output_mode: default(), msaa_writeback: default(),
                clear_color: ClearColorConfig::None, sorted_camera_index_for_target: 0, exposure: 1.0, hdr: true,
            },
            ExtractedView {
                retained_view_entity: RetainedViewEntity::new(Entity::PLACEHOLDER.into(), None, 0),
                clip_from_view: Mat4::IDENTITY, world_from_view: default(), clip_from_world: None,
                target_format: HISTORY_FORMAT, viewport: UVec4::new(0, 0, 32, 32),
                color_grading: default(), invert_culling: false,
            },
            CameraMainTextureUsages::default(),
            Msaa::Off,
            TemporalAa { reproject: Mat4::IDENTITY, params: Vec4::new(5.0, CAMERA_LOCKED, 0.0, 0.0) },
            ViewPrepassTextures {
                depth: Some(DepthStencilAttachment::new(depth, None, Some(0.0), None)),
                normal: None, motion_vectors: None, deferred: None, deferred_lighting_pass_id: None, size,
            },
        )).id();
        world.insert_resource(CurrentView(entity));
        world.run_system_once(prepare_view_targets).unwrap();
        world.run_system_once(prepare).unwrap();
        let pipeline = world.get::<TaaView>(entity).unwrap().pipeline;
        let mut cache = world.resource_mut::<PipelineCache>();
        cache.process_queue();
        assert!(cache.get_render_pipeline(pipeline).is_some(), "{:?}", cache.get_render_pipeline_state(pipeline));

        // Record and submit through the production system and its command buffer queue.
        let mut pass = IntoSystem::into_system(taa_pass);
        pass.initialize(world);
        let mut render = |world: &mut World| {
            pass.run_without_applying_deferred((), world).unwrap();
            pass.queue_deferred((&mut *world).into());
            let mut pending = world.resource_mut::<PendingCommandBuffers>();
            let recorded = pending.len();
            if recorded > 0 {
                queue.submit(pending.finish());
            }
            recorded
        };
        let history = |world: &World| {
            let h = &world.resource::<Histories>().0[&entity];
            (h.a_holds_last, h.written_size)
        };
        assert_eq!(render(world), 1);
        assert_eq!(history(world), (true, Some(size)));

        world.resource_mut::<TextureCache>().update();
        world.run_system_once(prepare).unwrap();
        assert_eq!(world.get::<TaaView>(entity).unwrap().uniform.get().params.z, 0.0);
        let previous_destination = world.get::<ViewTarget>(entity).unwrap().main_texture_view().id();
        let next_destination = world.get::<ViewTarget>(entity).unwrap().main_texture_other_view().id();
        let wrong_size = Extent3d { width: 48, ..size };
        let wrong = world.resource_mut::<TextureCache>().get(&device, history_descriptor("mismatched history", wrong_size));
        world.get_mut::<TaaView>(entity).unwrap().write = wrong;
        assert_eq!(render(world), 0, "the mismatched pass records no draw");
        assert_eq!(world.get::<ViewTarget>(entity).unwrap().main_texture_view().id(), previous_destination);
        assert_eq!(history(world), (true, None), "rejection preserves the history index and leaves no valid write");

        world.resource_mut::<TextureCache>().update();
        world.run_system_once(prepare).unwrap();
        let prepared = world.get::<TaaView>(entity).unwrap();
        assert_eq!(prepared.write.texture.size(), size);
        assert_eq!(prepared.uniform.get().params.z, 1.0, "the next draw gives the current frame full weight");
        assert_eq!(render(world), 1);
        assert_eq!(world.get::<ViewTarget>(entity).unwrap().main_texture_view().id(), next_destination);
        assert_eq!(history(world), (false, Some(size)));
    }
}
