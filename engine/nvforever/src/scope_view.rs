//! A weapon's scope while it is up (`nvf_play::aim_zoom::Scope`,
//! docs/spec-notes/weapon-scopes.md): its picture, its night vision and its sway.
//!
//! - **The picture** (§3): the weapon's MOD3 model (`interface\HUD\*.nif`) drawn by
//!   orthographic cameras of its own looking along the model's +Y, [`VIEW_HEIGHT`] model
//!   units high [hypothesis: the black mask's rectangle, 1480 × 920 in base scopes and
//!   1349 × 923 in add-on scopes, spans the screen height], split by blend mode (`over` for
//!   opaque/alpha-tested/alpha-blended shapes, `multiply` over white for multiply-blended
//!   filters/reticles such as Red Glare's `SuperRedFilter:0`, and `add` over black for
//!   additive glare/filters) and composited over the post-graded zoomed world before the HUD
//!   (`scope_composite_pass`, `scope_composite.wesl`) [design]. Black bars stand beyond the
//!   mask's sides on wider screens, sized to the model's horizontal mask extent, and above
//!   and below its top and bottom edges so the 920-unit mask leaves no uncovered row at the
//!   screen edge (#8653) [design]. The
//!   materials are the model's own (additive shapes use linear add on the off-screen target;
//!   lit shapes take no highlight from the cameras' ambient light, [`without_highlight`], #6517).
//! - **The picture's memory** (#4781): the picture does not change while the scope is up
//!   (the sway turns the main view), so its cameras render it once and are then despawned
//!   with the shapes they drew: they stay on until the render world has drawn every shape
//!   of it ([`PictureCheck`]: mesh, material and pipeline ready for its own camera's view)
//!   on [`PICTURE_READY_FRAMES`] frames in a row.
//!   A camera that is on gets its own window-sized view targets; at 4x MSAA, 3440x1440,
//!   they were about 217 MB beside the picture's 20 MB [observed: `NVF_PLAY_TEST_SAMPLE`
//!   allocator labels, upstream main 6c393607a, #4781, then one camera]. They render
//!   without MSAA or transmission. The pictures are kept (their images held in `Drawn`),
//!   out of the composite while the scope is down, and composited again at the next
//!   scope-up with the same model and window size; another model, the 3D lens or another
//!   window size makes them anew.
//! - **Night vision** (§4): a night-vision scope holds `NightScopeISFX` on the screen at its
//!   first keys in an interior or at night [documented: GECK wiki "Weapons"; hypothesis:
//!   the record, and night as sunset's end to sunrise's start].
//! - **Sway** (§5): `scopewobble.nif`'s 5 s loop of the `Camera1st` node turns the view,
//!   scaled so its widest point is half of PSp × 5.955° [documented: GECK wiki "Gun Spread
//!   Formula (New Vegas)"] × `fGunWobbleMultScope`, × `fNonAttackGunWobbleMult` while the
//!   player is not attacking [documented: the same page; hypothesis: the curve's meaning
//!   and the axes, X up and down, Z sideways]. The shots follow the view.
//! - **3D scopes** (`Scope::lens_3d`, a test version; docs/design/scope-3d-lens.md): the
//!   picture is not shown and the arms stay. A second world camera, under the player's
//!   camera, renders the zoomed world into a square image; a disc on the weapon's
//!   eyepiece (`scope_lens::LensMount`) shows it, with the MOD3 reticle drawn over it
//!   without its black mask. The camera's angle keeps the full zoom's magnification for
//!   the lens's size on screen [design].

use crate::imagespace::{ImageSpaceGrade, LensGrade, ScreenModifiers};
use crate::scope_lens::LensMount;
use crate::sky::SkyState;
use crate::world::WorldData;
use bevy::asset::RenderAssetUsages;
use bevy::asset::UntypedAssetId;
use bevy::camera::visibility::{RenderLayers, ViewVisibility};
use bevy::camera::{ImageRenderTarget, RenderTarget, ScalingMode};
use bevy::core_pipeline::fullscreen_material::fullscreen_material_system;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::light::AmbientLight;
use bevy::math::Affine3A;
use bevy::pbr::{DistanceFog, PreparedMaterial, RenderMaterialInstances, ScreenSpaceTransmission, SpecializedMaterialPipelineCache};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::material_bind_groups::MaterialBindGroupAllocators;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindGroupLayoutId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    Extent3d, FilterMode, FragmentState, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, TextureDataOrder, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::window::PrimaryWindow;
use fnv_nif::anim::TransformTrack;
use nvf_assets::data::GameData;
use nvf_assets::model::{ModelCtx, PreparedModel};
use nvf_assets::nif_material::NifMaterial;
use nvf_play::aim_zoom::Scope;
use nvf_play::combat::Combat;
use nvf_play::player::{Player, MAX_PITCH};
use nvf_play::PlayerCamera;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

/// The render layer of the scope's `over` picture (opaque mask, side bars, reticle) and its camera.
pub const SCOPE_LAYER: usize = 13;
/// The render layer of the scope's multiply-blended shapes (tinted filters/vignettes/reticles)
/// rendered onto opaque white before multiplying the zoomed world [design, #3225].
pub const SCOPE_MULTIPLY_LAYER: usize = 25;
/// The render layer of the scope's additive shapes (lens glare, OWB colour filters) rendered
/// onto black before adding to the zoomed world [design, #3225].
pub const SCOPE_ADDITIVE_LAYER: usize = 26;
/// Where the picture is put, far from the world and the other menus' models (Bevy space)
/// [design].
const PLACE: Vec3 = Vec3::new(0.0, -220_000.0, 0.0);
/// Model units across the screen's height [hypothesis, module docs].
pub const VIEW_HEIGHT: f32 = 920.0;
/// Default mask half width when a scope model carries no usable horizontal bounds: black
/// beyond it [observed: `keepScope01:0` spans ±740].
const MASK_HALF_WIDTH: f32 = 740.0;
/// Bounds sanity range for computing a scope model's mask half width from `PreparedModel::bounds`
/// [design: base scopes are ±740, Gauss Rifle ±779, Red Glare and OWB scopes ±674.5].
const MASK_HALF_WIDTH_RANGE: std::ops::RangeInclusive<f32> = 100.0..=2000.0;
/// The night-vision scope's image space modifier, by Editor ID [hypothesis, §4]. No DOBJ
/// place names a scope image space (default-objects.md §1), so it stays an Editor ID.
pub const NIGHT_SCOPE_IMAD: &str = "NightScopeISFX";
/// The scope's wobble [observed, §5].
pub const WOBBLE_MODEL: &str = "meshes\\characters\\weaponwobbles\\scopewobble.nif";
/// Spread units to degrees of the sway circle's diameter [documented, §5].
pub const SPREAD_TO_DEG: f32 = 5.955;
/// A shot within this many seconds counts as attacking (full sway) [hypothesis].
const ATTACK_SECONDS: f32 = 0.5;
/// 3D scopes: the mask's inner circle (model units) the reticle is cut to [observed:
/// `keepScope01:0`'s ring, weapon-scopes.md §3].
const LENS_CIRCLE: f32 = 361.0;
/// 3D scopes: the reticle's and the zoomed world's images (pixels, square) [design].
const RETICLE_PX: u32 = 512;
const LENS_WORLD_PX: u32 = 768;
/// 3D scopes: the reticle drawn this far in front of the world disc (model units).
const RETICLE_LIFT: f32 = 0.02;

/// Which off-screen pass draws a scope NIF shape [design, #3225].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopePass {
    /// Opaque masks, alpha-tested/alpha-blended reticles and rings, plus black edge bars.
    Over,
    /// Multiply-blended tint filters, vignettes, and reticles (rendered onto white).
    Multiply,
    /// Additive lens glare and tint quads (rendered onto black with linear add).
    Add,
}

/// Counts of shapes placed into each pass of a full-screen scope overlay.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScopePassCounts {
    pub over: usize,
    pub multiply: usize,
    pub add: usize,
}

/// Classify a scope NIF shape's `AlphaMode` into its composite pass [design, #3225].
pub fn classify_alpha_mode(mode: AlphaMode) -> ScopePass {
    match mode {
        AlphaMode::Multiply => ScopePass::Multiply,
        AlphaMode::Add => ScopePass::Add,
        _ => ScopePass::Over,
    }
}

/// Horizontal mask half-width for the side bars that pad screens wider than the scope's own
/// mask, derived from the model's game-space bounds (`PreparedModel::bounds`) with fallback
/// to [`MASK_HALF_WIDTH`] [design, #3225].
pub fn mask_half_width_from_bounds(bounds: Option<(Vec3, Vec3)>) -> f32 {
    match bounds {
        Some((min, max)) => {
            let half = (-min.x).min(max.x);
            if half.is_finite() && MASK_HALF_WIDTH_RANGE.contains(&half) {
                half
            } else {
                MASK_HALF_WIDTH
            }
        }
        None => MASK_HALF_WIDTH,
    }
}

/// CPU mirror of `scope_composite.wesl`: multiply `world` by `mul`, add `add`, then lay
/// premultiplied `over` on top [design, #3225].
#[cfg(test)]
pub fn composite_scope_pixel(world: [f32; 3], mul: [f32; 3], add: [f32; 3], over: [f32; 4]) -> [f32; 3] {
    let inv_a = 1.0 - over[3];
    std::array::from_fn(|i| {
        let tinted = world[i].max(0.0) * mul[i] + add[i];
        over[i] + tinted * inv_a
    })
}

/// Whether a scope NIF shape is excluded from a 3D scope's reticle-only texture (masks,
/// additive glare/tint, multiply filters/shading) [design].
fn is_lens_veil(name: &str, mode: AlphaMode) -> bool {
    if matches!(mode, AlphaMode::Multiply | AlphaMode::Add) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    let prefixes = [
        "keepscope",
        "maskring",
        "tintring",
        "additive",
        "inner lens shading",
        "superredfilter",
        "redfilter",
        "greenfilter",
        "rededge",
        "blueedge",
        "dlcanchgaussscope",
    ];
    lower == "scope:0" || lower == "scope01:0" || lower == "edge:0" || prefixes.iter().any(|p| lower.starts_with(p))
}

/// Active off-screen scope overlay image handles extracted to the render world for
/// [`scope_composite_pass`] [design, #3225].
#[derive(Resource, Default, Clone, PartialEq, Eq)]
pub(crate) struct ScopeCompositeTargets {
    over: Option<AssetId<Image>>,
    multiply: Option<AssetId<Image>>,
    add: Option<AssetId<Image>>,
    /// True when the active 2D scope NIF carries zero drawable shapes (e.g. an empty
    /// placeholder NIF used by scripted 3D PiP scopes to suppress vanilla's 2D mask),
    /// so `player_body` keeps the 1st-person weapon rig visible instead of hiding it [design].
    pub(crate) empty_model: bool,
}

impl ExtractResource<RenderApp> for ScopeCompositeTargets {
    type Source = ScopeCompositeTargets;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

/// The second world camera of a 3D scope (it takes the sun visibility too:
/// sun_visibility.rs).
#[derive(Component)]
pub(crate) struct LensCamera;

pub struct ScopeViewPlugin;

impl Plugin for ScopeViewPlugin {
    fn build(&self, app: &mut App) {
        // Only register the embedded shader when AssetPlugin is present (minimal schedule tests
        // add ScopeViewPlugin to a bare App::new() without EmbeddedAssetRegistry).
        if app.world().contains_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>() {
            bevy::asset::embedded_asset!(app, "scope_composite.wesl");
        }
        app.init_resource::<ScopeCompositeTargets>()
            .add_plugins(ExtractResourcePlugin::<ScopeCompositeTargets>::default())
            .add_systems(
                Update,
                (
                    show.after(nvf_play::PlaySet::Ui).before(nvf_play::PlaySet::Sync),
                    night_vision.after(nvf_play::PlaySet::Sync),
                    sway.in_set(nvf_play::PlaySet::Activation).run_if(resource_exists::<Combat>),
                    // After the desert haze and the aerial perspective (fog.rs FogWriters): the
                    // lens copies the main camera's fog.
                    lens_camera.after(show).after(crate::fog::FogWriters),
                    settle_picture.after(show),
                ),
            )
            .init_resource::<PictureCheck>()
            // After underwater_fog in PostUpdate so the 3D scope lens receives the current
            // frame's underwater fog or freshly restored weather/interior fog.
            .add_systems(PostUpdate, sync_lens_fog.after(crate::underwater::underwater_fog));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .add_systems(RenderStartup, init_scope_composite)
            .add_systems(Render, prepare_scope_composite.in_set(RenderSystems::Prepare))
            .add_systems(Core3d, scope_composite_pass.in_set(Core3dSystems::PostProcess).after(fullscreen_material_system::<ImageSpaceGrade>));
    }

    fn finish(&self, app: &mut App) {
        let Some(check) = app.world().get_resource::<PictureCheck>().cloned() else { return };
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .insert_resource(check)
                .add_systems(ExtractSchedule, extract_picture_check)
                .add_systems(Render, observe_picture.in_set(RenderSystems::Cleanup));
        }
    }
}

/// Render frames in a row with the whole picture drawn before its cameras are turned off
/// [engineering choice: the first frame drawn plus one, for a pipeline compiled during it].
pub const PICTURE_READY_FRAMES: u32 = 2;

/// One shape of the 2D picture as the render world checks it: the camera that draws it
/// (`over`, `multiply` or `add`), the shape, its mesh and its material.
type PictureShape = (MainEntity, MainEntity, AssetId<Mesh>, UntypedAssetId);

/// The 2D picture's cameras and shapes as the render world checks them (#4781): set by
/// [`show`] while the picture's cameras render, empty otherwise. `ready` counts the render
/// frames in a row on which every shape was drawable for its camera's view; shared by
/// both worlds.
#[derive(Resource, Clone, Default)]
struct PictureCheck {
    cameras: Vec<MainEntity>,
    /// The cameras render this frame (they are on).
    active: bool,
    shapes: Vec<PictureShape>,
    ready: Arc<AtomicU32>,
}

/// The shapes the cameras see, only: one outside its camera's view is culled and never
/// drawn (the side bars on a screen of 16:10 or narrower) [observed: 1280x800, the bars
/// never queued, the picture waited for them]. Each pass has a render layer of its own
/// with one camera on it, so a shape's `ViewVisibility` is its visibility in its camera.
fn extract_picture_check(main: Extract<Res<PictureCheck>>, seen: Extract<Query<&ViewVisibility>>, mut render: ResMut<PictureCheck>) {
    render.cameras.clone_from(&main.cameras);
    render.active = main.active;
    render.shapes.clear();
    render.shapes.extend(main.shapes.iter().filter(|(_, e, _, _)| seen.get(e.id()).is_ok_and(|v| v.get())).copied());
}

/// Count the frame as drawn when every shape's mesh and material are on the GPU (the
/// material only prepares once its textures are) and its pipeline for its camera's view
/// is compiled [design: as android_render_admission.rs `Observe::flags`].
#[allow(clippy::too_many_arguments)]
fn observe_picture(
    check: Res<PictureCheck>,
    instances: Res<RenderMaterialInstances>,
    materials: Res<ErasedRenderAssets<PreparedMaterial>>,
    allocators: Res<MaterialBindGroupAllocators>,
    specialized: Res<SpecializedMaterialPipelineCache>,
    pipelines: Res<PipelineCache>,
    meshes: Res<RenderAssets<RenderMesh>>,
    mut waited: Local<u32>,
) {
    if check.cameras.is_empty() || !check.active {
        check.ready.store(0, Relaxed);
        *waited = 0;
        return;
    }
    // Each test in turn: mesh, material instance, material bound, pipeline asked, pipeline ready.
    let flags = |(camera, entity, mesh, material): &PictureShape| {
        let bound = materials.get(*material).is_some_and(|m| allocators.get(&material.type_id()).and_then(|a| a.get(m.binding.group)).is_some_and(|g| g.bind_group().is_some()));
        let ids: Vec<_> = specialized.iter().filter(|(view, _)| view.main_entity == *camera).filter_map(|(_, e)| e.get(entity)).collect();
        [meshes.get(*mesh).is_some(), instances.instances.get(entity).is_some_and(|i| i.asset_id == *material), bound, !ids.is_empty(), ids.iter().any(|id| pipelines.get_render_pipeline(**id).is_some())]
    };
    if !check.shapes.is_empty() && check.shapes.iter().all(|s| flags(s).iter().all(|f| *f)) {
        check.ready.fetch_add(1, Relaxed);
        return;
    }
    check.ready.store(0, Relaxed);
    *waited += 1;
    // Once, should the picture take long: which test holds it.
    if *waited == PICTURE_WAIT_LOG_FRAMES {
        let held: Vec<String> = check.shapes.iter().map(|s| flags(s).iter().map(|f| if *f { '1' } else { '0' }).collect()).collect();
        let views = specialized.iter().filter(|(view, _)| check.cameras.contains(&view.main_entity)).count();
        info!("scope view: the picture not drawn after {PICTURE_WAIT_LOG_FRAMES} frames; per shape mesh/instance/bound/asked/ready: {}; views with pipelines for its cameras: {views}", held.join(" "));
    }
}

/// Render frames of waiting after which [`observe_picture`] says what holds the picture.
const PICTURE_WAIT_LOG_FRAMES: u32 = 60;

/// The picture's cameras on while the scope is up and the picture is not yet drawn (off
/// while it is down). Once drawn, the cameras and the shapes they drew are despawned and
/// only the pictures' images are kept (`Drawn::images`): a camera turned off keeps its
/// view targets on its render-world entity [observed: 60 MB still allocated at 3440x1440
/// with the camera off; vendored bevy_render `extract_cameras` takes away only the
/// extracted components].
fn settle_picture(mut commands: Commands, scope: Res<Scope>, mut check: ResMut<PictureCheck>, mut cameras: Query<(Entity, &mut Camera, &mut PictureCamera)>) {
    if !check.cameras.is_empty() && check.ready.load(Relaxed) >= PICTURE_READY_FRAMES {
        let frames = check.cameras.iter().filter_map(|c| cameras.get(c.id()).ok()).map(|(_, _, p)| p.frames).max().unwrap_or(0);
        info!("scope view: picture drawn in {frames} frames; its {} camera(s) and shapes are gone, the picture kept", check.cameras.len());
        for camera in check.cameras.drain(..) {
            commands.entity(camera.id()).try_despawn();
        }
        for (_, shape, _, _) in check.shapes.drain(..) {
            commands.entity(shape.id()).try_despawn();
        }
        check.active = false;
        check.ready.store(0, Relaxed);
        return;
    }
    let on = scope.on && !scope.lens_3d;
    for (_, mut camera, mut pic) in &mut cameras {
        if on {
            pic.frames += 1;
        }
        if camera.is_active != on {
            camera.is_active = on;
        }
    }
    if !check.cameras.is_empty() && check.active != on {
        check.active = on;
    }
}

/// A camera of the 2D picture, while it has not drawn the picture yet.
#[derive(Component, Default)]
struct PictureCamera {
    frames: u32,
}

/// 2-slot ping-pong bind-group cache for `ViewTarget::post_process_write` source alternation.
struct ScopePingPongCache<S, K, T> {
    scope: Option<S>,
    slots: [Option<(K, T)>; 2],
    next_slot: usize,
}

impl<S, K, T> Default for ScopePingPongCache<S, K, T> {
    fn default() -> Self {
        Self { scope: None, slots: [None, None], next_slot: 0 }
    }
}

impl<S: Copy + PartialEq, K: Copy + PartialEq, T> ScopePingPongCache<S, K, T> {
    fn clear(&mut self) {
        self.scope = None;
        self.slots = [None, None];
        self.next_slot = 0;
    }

    fn get_or_insert_with(&mut self, scope: S, key: K, create: impl FnOnce() -> T) -> &T {
        if self.scope != Some(scope) {
            self.scope = Some(scope);
            self.slots = [None, None];
            self.next_slot = 0;
        }
        let slot_idx = match self.slots.iter().position(|slot| slot.as_ref().is_some_and(|(k, _)| *k == key)) {
            Some(idx) => idx,
            None => {
                let idx = self.slots.iter().position(Option::is_none).unwrap_or_else(|| {
                    let i = self.next_slot;
                    self.next_slot = (i + 1) & 1;
                    i
                });
                self.slots[idx] = Some((key, create()));
                idx
            }
        };
        &self.slots[slot_idx].as_ref().unwrap().1
    }
}

type ScopeBindGroupScope = (BindGroupLayoutId, Extent3d, TextureViewId, TextureViewId, TextureViewId);

/// Render-world pipelines and 1×1 identity fallback views for [`scope_composite_pass`].
#[derive(Resource)]
struct ScopeCompositePipelines {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    white: TextureView,
    black: TextureView,
    base: RenderPipelineDescriptor,
    by_format: HashMap<TextureFormat, CachedRenderPipelineId>,
    /// 2-slot ping-pong bind group cache cleared on scope exit, resize, overlay swap, or view despawn.
    bind_groups: ScopePingPongCache<ScopeBindGroupScope, TextureViewId, BindGroup>,
}

/// Pipeline specialized for the main camera's target format.
#[derive(Component)]
struct ScopeCompositePipelineId(CachedRenderPipelineId, TextureFormat);

fn fallback_1x1(device: &RenderDevice, queue: &RenderQueue, label: &'static str, rgba: [u8; 4]) -> TextureView {
    let texture = device.create_texture_with_data(
        queue,
        &TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        TextureDataOrder::LayerMajor,
        &rgba,
    );
    texture.create_view(&TextureViewDescriptor::default())
}

fn init_scope_composite(mut commands: Commands, device: Res<RenderDevice>, queue: Res<RenderQueue>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>) {
    let tex = || texture_2d(TextureSampleType::Float { filterable: true });
    let layout = BindGroupLayoutDescriptor::new(
        "scope_composite_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), tex(), tex(), tex())),
    );
    let sampler = device.create_sampler(&SamplerDescriptor { mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..default() });
    let white = fallback_1x1(&device, &queue, "scope_composite_white", [255, 255, 255, 255]);
    let black = fallback_1x1(&device, &queue, "scope_composite_black", [0, 0, 0, 0]);
    let base = RenderPipelineDescriptor {
        label: Some("scope_composite_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://nvforever/scope_composite.wesl"), ..default() }),
        ..default()
    };
    commands.insert_resource(ScopeCompositePipelines {
        layout,
        sampler,
        white,
        black,
        base,
        by_format: HashMap::default(),
        bind_groups: ScopePingPongCache::default(),
    });
}

type ScopeCompositeViews<'w, 's> = Query<'w, 's, (Entity, &'static ExtractedView), (With<ImageSpaceGrade>, Without<LensGrade>)>;

fn prepare_scope_composite(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<ScopeCompositePipelines>,
    targets: Res<ScopeCompositeTargets>,
    views: ScopeCompositeViews,
) {
    if views.is_empty() || targets.over.is_none() {
        pipelines.bind_groups.clear();
    }
    let ScopeCompositePipelines { base, by_format, .. } = &mut *pipelines;
    for (entity, view) in &views {
        let format = view.target_format;
        let id = *by_format.entry(format).or_insert_with(|| {
            let mut d = base.clone();
            if let Some(f) = d.fragment.as_mut() {
                f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
            }
            cache.queue_render_pipeline(d)
        });
        commands.entity(entity).insert(ScopeCompositePipelineId(id, format));
    }
}

fn scope_composite_pass(
    view: ViewQuery<(&ViewTarget, &ScopeCompositePipelineId)>,
    targets: Res<ScopeCompositeTargets>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    mut pipelines: ResMut<ScopeCompositePipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let Some(over_id) = targets.over else {
        pipelines.bind_groups.clear();
        return;
    };
    let (target, pid) = view.into_inner();
    if !crate::ssao::format_matches(target, pid.1) {
        pipelines.bind_groups.clear();
        return;
    }
    let Some(pipeline) = cache.get_render_pipeline(pid.0) else {
        pipelines.bind_groups.clear();
        return;
    };
    let Some(over) = gpu_images.get(over_id) else {
        pipelines.bind_groups.clear();
        return;
    };
    let target_size = target.main_texture().size();
    let post = target.post_process_write();
    let pipelines = &mut *pipelines;
    let mul = targets.multiply.and_then(|id| gpu_images.get(id)).map_or(&pipelines.white, |g| &g.texture_view);
    let add = targets.add.and_then(|id| gpu_images.get(id)).map_or(&pipelines.black, |g| &g.texture_view);
    let layout = cache.get_bind_group_layout(&pipelines.layout);
    let scope = (layout.id(), target_size, over.texture_view.id(), mul.id(), add.id());
    let bind_group = pipelines.bind_groups.get_or_insert_with(scope, post.source.id(), || {
        device.create_bind_group(
            "scope_composite_bind_group",
            &layout,
            &BindGroupEntries::sequential((post.source, &pipelines.sampler, &over.texture_view, mul, add)),
        )
    });
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("scope_composite_pass"),
        color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

/// The game path of a MOD3 model (stored without `meshes\`).
pub fn model_path(mod3: &str) -> String {
    let p = mod3.replace('/', "\\");
    if p.to_ascii_lowercase().starts_with("meshes\\") {
        p
    } else {
        format!("meshes\\{p}")
    }
}

/// The time of day counts as night: from the end of sunset to the start of sunrise
/// (hours) [hypothesis, §4].
pub fn is_night(hour: f32, sunrise_begin: f32, sunset_end: f32) -> bool {
    let h = hour.rem_euclid(24.0);
    h >= sunset_end || h < sunrise_begin
}

/// The picture as drawn: its entities, the model and the window size it was built for,
/// and (the 2D picture) its images and what composites them, kept out of the composite
/// while the scope is down.
#[derive(Default)]
struct Drawn {
    entities: Vec<Entity>,
    model: Option<String>,
    lens: bool,
    size: UVec2,
    /// The 2D picture's images, held here: its cameras, which held them as their targets,
    /// are gone once it is drawn (`settle_picture`).
    images: Vec<Handle<Image>>,
    targets: ScopeCompositeTargets,
    hidden: bool,
    warned: Option<String>,
}

/// What [`show`] does with what is drawn, for the scope wanted (`want`: its picture's
/// model path while up) [design, #4781].
#[derive(Debug, PartialEq, Eq)]
enum Keep {
    /// Leave it as it is.
    Leave,
    /// The 2D picture out of the composite (the scope went down) or in again (back up, the same).
    Hide,
    Show,
    /// Despawn it (and build what is wanted, if anything).
    Remake,
}

fn keep(drawn_model: Option<&str>, drawn_lens: bool, drawn_size: UVec2, hidden: bool, want: Option<&str>, lens: bool, size: UVec2) -> Keep {
    let Some(model) = drawn_model else { return Keep::Leave };
    match want {
        // The 3D lens goes with its scope; the 2D picture is kept for the next scope-up.
        None if drawn_lens => Keep::Remake,
        None => if hidden { Keep::Leave } else { Keep::Hide },
        Some(w) if w != model || lens != drawn_lens || (!lens && drawn_size != size) => Keep::Remake,
        Some(_) if hidden => Keep::Show,
        Some(_) => Keep::Leave,
    }
}

/// What [`spawn_scope_overlay`] made.
struct Overlay {
    /// Everything spawned: shapes, edge bars, cameras.
    entities: Vec<Entity>,
    targets: ScopeCompositeTargets,
    counts: ScopePassCounts,
    half_width: f32,
    /// The pictures' images, to be held while they are kept.
    images: Vec<Handle<Image>>,
    /// The cameras, and each shape with the camera that draws it (#4781).
    cameras: Vec<Entity>,
    shapes: Vec<PictureShape>,
}

fn overlay_image(images: &mut Assets<Image>, size: UVec2, fill: [u8; 4]) -> Handle<Image> {
    let mut image = Image::new_fill(
        Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &fill,
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

fn spawn_scope_camera(commands: &mut Commands, name: &'static str, order: isize, clear: Color, target: Handle<Image>, place: Affine3A, layer: RenderLayers) -> Entity {
    let to = |p: Vec3| place.transform_point3(p);
    let eye = Vec3::new(0.0, -1000.0, 0.0);
    // No MSAA and no transmission: each would add window-sized targets while the camera is
    // on (module notes, #4781).
    commands
        .spawn((
            Name::new(name),
            PictureCamera::default(),
            Camera3d::default(),
            Camera { order, clear_color: ClearColorConfig::Custom(clear), ..default() },
            RenderTarget::Image(ImageRenderTarget::from(target)),
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical { viewport_height: VIEW_HEIGHT },
                near: 0.0,
                far: 3000.0,
                ..OrthographicProjection::default_3d()
            }),
            Tonemapping::Linear,
            Msaa::Off,
            ScreenSpaceTransmission { steps: 0, ..default() },
            AmbientLight { color: Color::WHITE, brightness: 500.0, ..default() },
            Transform::from_translation(to(eye)).looking_at(to(Vec3::ZERO), Vec3::Y),
            layer,
        ))
        .id()
}

/// Whether a lit scope shape's material is changed so that it takes no highlight on the
/// scope's own cameras (#6517): no reflectance and no metallic, so its F0 is 0. Returns
/// false for an unlit shape and for one that has neither already.
///
/// The scope's cameras are lit by an ambient light of our own and nothing else (no lamp
/// or sun shares their layers), there for the lit shapes' diffuse term: texture × (that
/// ambient + the emissive colour). Bevy also adds a highlight for its ambient light, F0 ×
/// A + B of its split-sum fit times `saturate(F0 · 16.5)`, which does not scale with the
/// surface colour: on a black texel it is all there is. The NIF shader takes it back out,
/// but not under Physical lighting, where it is kept as the sky's image-based light; a
/// HUD picture has no sky. So `mildotscope.nif`'s lit `keepAdditive03:0`
/// (BSShaderPPLightingProperty, `MilDot_o.dds` black and opaque in its corners, alpha
/// blended over the black mask) drew its corners grey: a grey rectangle round the circle,
/// where the unlit mask and side bars stayed black [observed: the issue's screenshot,
/// corners (60, 59, 59) beside a (0, 0, 0) letterbox; hypothesis: the highlight is
/// what lifted them, as the issue's reading of the shaders says]. The game's lit
/// colour is texture × (ambient + emissive), with highlights from lights only (nif.md §6
/// "Specular": the ambient is a flat colour term) [hypothesis], so with F0 at 0 the
/// shape keeps its diffuse and emissive light and its texture, alpha, blend and vertex
/// colours as they are, and black stays black in every lighting mode
/// (`saturate(0 · 16.5)` = 0 also gates the reflection gate's sky term).
fn without_highlight(base: &mut StandardMaterial) -> bool {
    if base.unlit || (base.reflectance == 0.0 && base.metallic == 0.0) {
        return false;
    }
    base.reflectance = 0.0;
    base.metallic = 0.0;
    true
}

/// The material a scope shape is drawn with on its pass's camera: the model's own, or a
/// private copy (the model's materials may be shared) when [`without_highlight`] changes a
/// lit shape, or when an additive shape needs linear add. Off-screen scope cameras have no
/// view transmission texture; linear add writes the shape's colour directly into the
/// black-cleared additive target (as `dialogue_pipboy.rs` does) [design, #3225].
fn overlay_material(materials: &mut Assets<NifMaterial>, material: &Handle<NifMaterial>, pass: ScopePass) -> Handle<NifMaterial> {
    let Some(mut copy) = materials.get(material).cloned() else {
        return material.clone();
    };
    let lit = without_highlight(&mut copy.base);
    let add = pass == ScopePass::Add && !copy.extension.add_linear;
    copy.extension.add_linear |= add;
    if lit || add {
        materials.add(copy)
    } else {
        material.clone()
    }
}

/// Spawn the off-screen cameras, shapes and edge bars of a full-screen scope overlay,
/// partitioned by blend mode (`Over`, `Multiply`, `Add`) [design, #3225].
fn spawn_scope_overlay(
    commands: &mut Commands,
    model: &PreparedModel,
    materials: &mut Assets<NifMaterial>,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    plain: &mut Assets<StandardMaterial>,
    size: UVec2,
) -> Overlay {
    let half_width = mask_half_width_from_bounds(model.bounds);
    if model.shapes.is_empty() {
        // An empty scope NIF (0 shapes, e.g. a script-installed blank sentinel via
        // `SetScopeModelPath`) carries no mask or reticle; skip edge bars, off-screen
        // cameras, and render targets so nothing composites, leaks VRAM, or waits to
        // settle [design, #6757].
        return Overlay {
            entities: Vec::new(),
            targets: ScopeCompositeTargets::default(),
            counts: ScopePassCounts::default(),
            half_width,
            images: Vec::new(),
            cameras: Vec::new(),
            shapes: Vec::new(),
        };
    }
    let over_layer = RenderLayers::layer(SCOPE_LAYER);
    let mul_layer = RenderLayers::layer(SCOPE_MULTIPLY_LAYER);
    let add_layer = RenderLayers::layer(SCOPE_ADDITIVE_LAYER);
    // Game space (Z up) into Bevy's (Y up), as the world root does.
    let place = Affine3A::from_translation(PLACE) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let to = |p: Vec3| place.transform_point3(p);
    let mut entities = Vec::new();
    let mut counts = ScopePassCounts::default();
    // Each shape the render world must have drawn before the cameras are turned off, by
    // pass (its camera is known only once spawned, below).
    let mut by_pass: Vec<(ScopePass, MainEntity, AssetId<Mesh>, UntypedAssetId)> = Vec::new();
    for s in &model.shapes {
        let world = place * model.root * s.transform;
        let name = s.name.as_deref().unwrap_or("");
        let mode = materials.get(&s.material).map_or(AlphaMode::Opaque, |m| m.base.alpha_mode);
        let pass = classify_alpha_mode(mode);
        let layer = match pass {
            ScopePass::Over => {
                counts.over += 1;
                over_layer.clone()
            }
            ScopePass::Multiply => {
                counts.multiply += 1;
                mul_layer.clone()
            }
            ScopePass::Add => {
                counts.add += 1;
                add_layer.clone()
            }
        };
        let mat = overlay_material(materials, &s.material, pass);
        let material = mat.id().untyped();
        let e = commands.spawn((Name::new(format!("Scope {name}")), Mesh3d(s.mesh.clone()), MeshMaterial3d(mat), Transform::from_matrix(Mat4::from(world)), layer)).id();
        by_pass.push((pass, MainEntity::from(e), s.mesh.id(), material));
        entities.push(e);
    }
    // Black beyond the mask's sides, for screens wider than the mask's own aspect ratio.
    let bar = meshes.add(Rectangle::new(4.0 * VIEW_HEIGHT, 2.0 * VIEW_HEIGHT));
    let black = plain.add(StandardMaterial { base_color: Color::BLACK, unlit: true, ..default() });
    for side in [-1.0f32, 1.0] {
        let at = to(Vec3::new(side * (half_width + 2.0 * VIEW_HEIGHT - 1.0), 0.0, 0.0));
        let e = commands.spawn((Name::new("Scope side bar"), Mesh3d(bar.clone()), MeshMaterial3d(black.clone()), Transform::from_translation(at), over_layer.clone())).id();
        by_pass.push((ScopePass::Over, MainEntity::from(e), bar.id(), black.id().untyped()));
        entities.push(e);
    }
    // Black above and below the mask's top and bottom edges, which sit exactly on the
    // screen edges (`VIEW_HEIGHT`): otherwise a pixel row left uncovered by rasterisation,
    // MSAA or upscaling shows the world (#8653). Each bar overlaps the mask vertically by
    // 1 unit and the side bars horizontally by 3 units.
    let h_bar = meshes.add(Rectangle::new(2.0 * (half_width + 2.0), 2.0 * VIEW_HEIGHT));
    for (name, side) in [("Scope top bar", 1.0f32), ("Scope bottom bar", -1.0f32)] {
        let at = to(Vec3::new(0.0, 0.0, side * (0.5 * VIEW_HEIGHT + VIEW_HEIGHT - 1.0)));
        let e = commands.spawn((Name::new(name), Mesh3d(h_bar.clone()), MeshMaterial3d(black.clone()), Transform::from_translation(at), over_layer.clone())).id();
        by_pass.push((ScopePass::Over, MainEntity::from(e), h_bar.id(), black.id().untyped()));
        entities.push(e);
    }
    let mut cameras = Vec::new();
    let mut shapes = Vec::new();
    let mut camera_for = |pass: ScopePass, camera: Entity, cameras: &mut Vec<Entity>| {
        cameras.push(camera);
        shapes.extend(by_pass.iter().filter(|(p, ..)| *p == pass).map(|&(_, e, mesh, material)| (MainEntity::from(camera), e, mesh, material)));
        camera
    };
    let over_image = overlay_image(images, size, [0, 0, 0, 0]);
    entities.push(camera_for(ScopePass::Over, spawn_scope_camera(commands, "Scope camera", -5, Color::NONE, over_image.clone(), place, over_layer), &mut cameras));
    let mul_image = (counts.multiply > 0).then(|| {
        let img = overlay_image(images, size, [255, 255, 255, 255]);
        entities.push(camera_for(ScopePass::Multiply, spawn_scope_camera(commands, "Scope multiply camera", -6, Color::WHITE, img.clone(), place, mul_layer), &mut cameras));
        img
    });
    let add_image = (counts.add > 0).then(|| {
        let img = overlay_image(images, size, [0, 0, 0, 0]);
        entities.push(camera_for(ScopePass::Add, spawn_scope_camera(commands, "Scope add camera", -7, Color::BLACK, img.clone(), place, add_layer), &mut cameras));
        img
    });
    let targets = ScopeCompositeTargets {
        over: Some(over_image.id()),
        multiply: mul_image.as_ref().map(Handle::id),
        add: add_image.as_ref().map(Handle::id),
        empty_model: false,
    };
    let images = [Some(over_image), mul_image, add_image].into_iter().flatten().collect();
    Overlay { entities, targets, counts, half_width, images, cameras, shapes }
}

fn apply_keep(
    commands: &mut Commands,
    drawn: &mut Drawn,
    composite: &mut ScopeCompositeTargets,
    check: &mut PictureCheck,
    want: Option<&str>,
    lens: bool,
    size: UVec2,
) {
    match keep(drawn.model.as_deref(), drawn.lens, drawn.size, drawn.hidden, want, lens, size) {
        Keep::Leave => {}
        k @ (Keep::Hide | Keep::Show) => {
            drawn.hidden = k == Keep::Hide;
            *composite = if drawn.hidden { ScopeCompositeTargets::default() } else { drawn.targets.clone() };
            if !drawn.hidden {
                info!("scope view: {} shown again (kept)", drawn.model.as_deref().unwrap_or(""));
            }
        }
        Keep::Remake => {
            // The 2D picture's cameras and shapes may be gone already (`settle_picture`).
            for e in drawn.entities.drain(..) {
                commands.entity(e).try_despawn();
            }
            drawn.model = None;
            drawn.images.clear();
            drawn.targets = ScopeCompositeTargets::default();
            drawn.hidden = false;
            *composite = ScopeCompositeTargets::default();
            *check = PictureCheck { ready: check.ready.clone(), ..default() };
            check.ready.store(0, Relaxed);
        }
    }
}

fn mark_empty_scope(
    drawn: &mut Drawn,
    composite: &mut ScopeCompositeTargets,
    path: String,
    size: UVec2,
) {
    let targets = ScopeCompositeTargets { empty_model: true, ..default() };
    *composite = targets.clone();
    drawn.entities.clear();
    drawn.images.clear();
    drawn.targets = targets;
    drawn.model = Some(path);
    drawn.lens = false;
    drawn.size = size;
    info!("scope view: {} has 0 shapes; suppressing 2D overlay and keeping 1st-person rig visible", drawn.model.as_deref().unwrap_or(""));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn show(
    mut commands: Commands,
    bridge: Option<Res<nvf_play::codemod_p3c::Phase3cBridge>>,
    scope: Res<Scope>,
    mut models: ModelCtx,
    mut plain: ResMut<Assets<StandardMaterial>>,
    mut composite: ResMut<ScopeCompositeTargets>,
    window: Query<&Window, With<PrimaryWindow>>,
    (mounts, main_cam): (Query<(Entity, &LensMount)>, Query<Entity, With<PlayerCamera>>),
    mut check: ResMut<PictureCheck>,
    mut drawn: Local<Drawn>,
) {
    let size = window.single().map(|w| UVec2::new(w.physical_width().max(1), w.physical_height().max(1))).unwrap_or(UVec2::new(1280, 720));
    let suppressed = !scope.lens_3d && bridge.is_some_and(|b| b.suppress_vanilla_scope());
    let want = scope.model.as_deref().filter(|_| scope.on && !suppressed).map(model_path);
    let lens = scope.lens_3d;
    apply_keep(&mut commands, &mut drawn, &mut composite, &mut check, want.as_deref(), lens, size);
    let Some(path) = want else { return };
    if drawn.model.is_some() {
        return;
    }
    let Some(model) = models.model(&path) else {
        if drawn.warned.as_deref() != Some(&path) {
            warn!("scope view: {path} not loaded; the scope is shown without its picture");
            drawn.warned = Some(path);
        }
        return;
    };
    if lens {
        let (Some((mount, m)), Ok(cam)) = (mounts.iter().next(), main_cam.single()) else { return };
        drawn.entities = draw_lens(&mut commands, &model, &mut models, mount, m.radius, cam);
        info!("scope view: {path} in the lens (3D scope), radius {:.2}, reticle cut to {LENS_CIRCLE} units", m.radius);
        drawn.model = Some(path);
        drawn.lens = true;
        *composite = ScopeCompositeTargets::default();
        return;
    }
    if model.shapes.is_empty() {
        mark_empty_scope(&mut drawn, &mut composite, path, size);
        return;
    }
    let Overlay { entities, targets, counts, half_width, images, cameras, shapes } = spawn_scope_overlay(
        &mut commands,
        &model,
        &mut models.materials,
        &mut models.meshes,
        &mut models.images,
        &mut plain,
        size,
    );
    *composite = targets.clone();
    check.cameras = cameras.into_iter().map(MainEntity::from).collect();
    check.shapes = shapes;
    check.ready.store(0, Relaxed);
    info!(
        "scope view: {path} drawn ({} shapes), {VIEW_HEIGHT} units high ({} over, {} multiply, {} add, mask ±{half_width:.1})",
        model.shapes.len(),
        counts.over,
        counts.multiply,
        counts.add,
    );
    drawn.entities = entities;
    drawn.images = images;
    drawn.targets = targets;
    drawn.model = Some(path);
    drawn.lens = false;
    drawn.size = size;
}

/// A square image to render into: `hdr` linear (the world, tonemapped by the main
/// camera when drawn on the lens), else sRGB with alpha (the reticle).
fn target_image(images: &mut Assets<Image>, px: u32, hdr: bool) -> Handle<Image> {
    let format = if hdr { TextureFormat::Rgba16Float } else { TextureFormat::Bgra8UnormSrgb };
    let mut image = Image::new_uninit(Extent3d { width: px, height: px, depth_or_array_layers: 1 }, TextureDimension::D2, format, RenderAssetUsages::default());
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

/// The 3D scope: the reticle (the MOD3 model without its mask) and the zoomed world, each
/// rendered into an image, shown on two discs at the eyepiece `mount`.
fn draw_lens(commands: &mut Commands, model: &nvf_assets::model::PreparedModel, models: &mut ModelCtx, mount: Entity, radius: f32, cam: Entity) -> Vec<Entity> {
    let mut entities = Vec::new();
    let reticle = target_image(&mut models.images, RETICLE_PX, false);
    let layer = RenderLayers::layer(SCOPE_LAYER);
    let place = Affine3A::from_translation(PLACE) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    for s in &model.shapes {
        let name = s.name.as_deref().unwrap_or("");
        let mode = models.materials.get(&s.material).map_or(AlphaMode::Opaque, |m| m.base.alpha_mode);
        // The reticle only: not the black mask (vanilla `keepScope01:0`; `Scope:0` and
        // `MaskRing*` in the other layouts), nor the tint ring, the glare (`Additive*`),
        // or multiply/additive lens filters (`SuperRedFilter:0`, `Inner Lens Shading:3`),
        // which over the lens drew as a dark veil (drawn into a clear image they keep
        // their alpha) [observed: scope-3d-lens-interior, the lens much darker than the
        // door behind it until they were left out].
        if is_lens_veil(name, mode) {
            continue;
        }
        let world = place * model.root * s.transform;
        // Lit by the reticle camera's own ambient light, as the 2D picture is (#6517).
        let material = overlay_material(&mut models.materials, &s.material, ScopePass::Over);
        entities.push(commands.spawn((Name::new(format!("Scope lens reticle {name}")), Mesh3d(s.mesh.clone()), MeshMaterial3d(material), Transform::from_matrix(Mat4::from(world)), layer.clone())).id());
    }
    let to = |p: Vec3| place.transform_point3(p);
    entities.push(
        commands
            .spawn((
                Name::new("Scope lens reticle camera"),
                Camera3d::default(),
                Camera { order: -5, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
                RenderTarget::Image(ImageRenderTarget::from(reticle.clone())),
                Projection::Orthographic(OrthographicProjection { scaling_mode: ScalingMode::FixedVertical { viewport_height: 2.0 * LENS_CIRCLE }, near: 0.0, far: 3000.0, ..OrthographicProjection::default_3d() }),
                Tonemapping::Linear,
                Msaa::Sample4,
                AmbientLight { color: Color::WHITE, brightness: 500.0, ..default() },
                Transform::from_translation(to(Vec3::new(0.0, -1000.0, 0.0))).looking_at(to(Vec3::ZERO), Vec3::Y),
                layer,
            ))
            .id(),
    );
    // The zoomed world: the main camera's view without the arms and body and the scope's
    // own layer; the impact decals too (they need a depth prepass, which it has). Its own
    // grade holds only what belongs in the lens (a night-vision scope's modifier).
    let world_image = target_image(&mut models.images, LENS_WORLD_PX, true);
    let lens_cam = commands
        .spawn((
            Name::new("Scope lens camera"),
            LensCamera,
            Camera3d::default(),
            Camera { order: -4, ..default() },
            RenderTarget::Image(ImageRenderTarget::from(world_image.clone())),
            bevy::camera::Hdr,
            Tonemapping::Linear,
            Msaa::Sample4,
            Projection::Perspective(PerspectiveProjection { fov: 0.1, near: 5.0, far: crate::sky::OUTDOOR_FAR, aspect_ratio: 1.0, ..default() }),
            crate::sky::initial_fog(),
            bevy::core_pipeline::prepass::DepthPrepass,
            // On the current seamless doors place's slot (place_layers.rs).
            (RenderLayers::from_layers(&[0, crate::reflection::WATER_LAYER, crate::decals::DECAL_LAYER, crate::volumetric_clouds::FLAT_CLOUD_LAYER]), crate::place_layers::SlotAware),
            (crate::imagespace::ImageSpaceGrade::default(), crate::imagespace::LensGrade),
            Transform::IDENTITY,
        ))
        .id();
    commands.entity(cam).add_child(lens_cam);
    entities.push(lens_cam);
    let disc = models.meshes.add(Circle::new(radius));
    let arms = RenderLayers::layer(crate::sky::ARMS_LAYER);
    // NIF materials drawn as first-person shapes, as the rifle and its scope around them
    // are (docs/design/first-person-depth.md): at world depth the squeezed scope tube hid
    // the discs inside it.
    let first_person = |base: StandardMaterial| {
        let mut m = nvf_assets::nif_material::nif_material(base);
        m.extension.first_person = true;
        m
    };
    let world_mat = models.materials.add(first_person(StandardMaterial { base_color_texture: Some(world_image), unlit: true, fog_enabled: false, ..default() }));
    let reticle_mat = models.materials.add(first_person(StandardMaterial { base_color_texture: Some(reticle), unlit: true, fog_enabled: false, alpha_mode: AlphaMode::Blend, ..default() }));
    for (name, mat, z) in [("Scope lens world", world_mat, 0.0), ("Scope lens reticle", reticle_mat, RETICLE_LIFT)] {
        let e = commands.spawn((Name::new(name), Mesh3d(disc.clone()), MeshMaterial3d(mat), Transform::from_xyz(0.0, 0.0, z), arms.clone(), bevy::light::NotShadowCaster)).id();
        commands.entity(mount).add_child(e);
        entities.push(e);
    }
    entities
}

/// Keep the 3D scope's camera on the main view's fog and far plane, and its angle such
/// that the lens magnifies as the full zoom does: the lens's angular radius on screen
/// (tan a) over the zoom's magnification tan(base/2) / tan(sight/2).
#[allow(clippy::type_complexity)]
fn lens_camera(
    zoom: Option<Res<nvf_play::aim_zoom::AimZoom>>,
    (player, sway): (Option<Res<Player>>, Res<nvf_play::aim_zoom::LensSway>),
    main: Query<(&GlobalTransform, &Projection, &DistanceFog), (With<PlayerCamera>, Without<LensCamera>)>,
    mut lens: Query<(&mut Projection, &mut DistanceFog, &mut Transform), With<LensCamera>>,
    mounts: Query<(&GlobalTransform, &LensMount)>,
    mut told: Local<Option<i32>>,
) {
    let Ok((mut proj, mut fog, mut turn)) = lens.single_mut() else {
        *told = None;
        return;
    };
    let (Ok((cam, main_proj, main_fog)), Some((mount, m)), Some(z)) = (main.single(), mounts.iter().next(), zoom) else { return };
    let (Some(base), Some(sight), Projection::Perspective(mp)) = (z.base(), z.sight, main_proj) else { return };
    let centre = mount.translation();
    let edge = mount.transform_point(Vec3::X * m.radius);
    let tan_a = (edge - centre).length() / (centre - cam.translation()).length().max(1e-3);
    let magnification = (base / 2.0).tan() / (sight / 2.0).tan().max(1e-4);
    let fov = 2.0 * (tan_a / magnification.max(1e-3)).atan();
    if let Projection::Perspective(p) = &mut *proj {
        if (p.fov - fov).abs() > 1e-5 || p.far != mp.far {
            p.fov = fov;
            p.far = mp.far;
            p.aspect_ratio = 1.0;
        }
    }
    *fog = main_fog.clone();
    // The sway turns the lens's view with the gun, off the main view's (§5): the turn
    // from the view's direction to the swayed one, in the main camera's frame.
    let local = match player.as_deref() {
        Some(p) if *sway != nvf_play::aim_zoom::LensSway::default() => {
            let dir = |d: [f32; 3]| nvf_play::space::to_bevy(d) - nvf_play::space::to_bevy([0.0; 3]);
            let (from, to) = (dir(nvf_play::space::look_dir(p.heading, p.pitch)), dir(sway.look_dir(p.heading, p.pitch)));
            let r = cam.compute_transform().rotation;
            r.inverse() * Quat::from_rotation_arc(from.normalize_or(Vec3::NEG_Z), to.normalize_or(Vec3::NEG_Z)) * r
        }
        _ => Quat::IDENTITY,
    };
    if turn.rotation != local {
        turn.rotation = local;
    }
    let deg = (fov.to_degrees() * 10.0).round() as i32;
    if told.is_none_or(|t| (t - deg).abs() > 5) {
        *told = Some(deg);
        info!("scope lens camera: FOV {:.1}°, the lens {:.1}° across on screen, magnification {magnification:.2}", fov.to_degrees(), 2.0 * tan_a.atan().to_degrees());
    }
}

/// Keep the 3D scope lens's fog synchronized with the main camera after `underwater_fog`
/// runs in `PostUpdate`, avoiding 1-frame stale underwater/above-water fog in the lens.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_lens_fog(
    main: Query<&DistanceFog, (crate::fly::WorldCamera, Without<LensCamera>)>,
    mut lens: Query<&mut DistanceFog, With<LensCamera>>,
) {
    let Ok(mut fog) = lens.single_mut() else { return };
    let Ok(main_fog) = main.single() else { return };
    *fog = main_fog.clone();
}

/// Hold the night-vision scope's modifier on the screen while it gives night vision.
fn night_vision(fx: Option<Res<nvf_play::codemod_p3c::Phase3cBridge>>, scope: Res<Scope>, sky: Option<Res<SkyState>>, world: Option<Res<WorldData>>, mut mods: ResMut<ScreenModifiers>, mut state: Local<(Option<Option<u32>>, bool, bool)>, tweaks: Option<Res<nvf_play::tweaks::TweakSettings>>) {
    // The player's Night Vision Toggle tweak's By Day Too [design: docs/design/tweaks.md].
    let by_day = tweaks.as_ref().is_some_and(|t| t.night_vision_toggle && t.night_vision_by_day);
    let night = by_day || sky.as_deref().is_some_and(|s| s.interior.is_some() || is_night(s.hour, s.climate.sunrise.0, s.climate.sunset.1));
    let on = scope.on && scope.night_vision && night && (scope.lens_3d || !fx.is_some_and(|b| b.suppress_vanilla_scope()));
    // A 3D scope gives its night vision in the lens only [design].
    let lens = on && scope.lens_3d;
    if (on, lens) == (state.1, state.2) {
        return;
    }
    (state.1, state.2) = (on, lens);
    let Some(world) = world else { return };
    let form = *state.0.get_or_insert_with(|| fnv_world::image_modifier::find_image_modifier(world.lo, world.schema, NIGHT_SCOPE_IMAD));
    match form {
        Some(f) => {
            mods.hold(f, on && !lens);
            mods.hold_lens(f, lens);
            info!("scope: night vision {NIGHT_SCOPE_IMAD} {}", if lens { "on in the lens" } else if on { "on" } else { "off" });
        }
        None if on => warn!("scope: no image space modifier {NIGHT_SCOPE_IMAD}; the night-vision scope shows no night vision"),
        None => {}
    }
}

/// The wobble's curves: the track, its span (seconds) and its widest point (radians).
struct Wobble {
    track: Arc<TransformTrack>,
    start: f32,
    stop: f32,
    peak: f32,
}

impl Wobble {
    fn load(data: &GameData) -> Option<Wobble> {
        let bytes = data.read(WOBBLE_MODEL)?;
        let file = fnv_nif::NifFile::parse(&bytes, Some(&data.schema)).ok()?;
        let dec = fnv_nif::scene::Decoded::new(&file, &bytes, &data.schema);
        let (_, track, cycle) = nvf_assets::model::free_transform_tracks(&file, &dec).into_iter().find(|(n, ..)| n.eq_ignore_ascii_case("Camera1st"))?;
        let mut w = Wobble { track, start: cycle.start, stop: cycle.stop, peak: 0.0 };
        if !(w.start.is_finite() && w.stop.is_finite()) {
            return None;
        }
        let widths: Vec<f32> = (0..=200).map(|k| w.angles(k as f32 / 200.0)).map(|[x, z]| x.hypot(z)).collect();
        // A broken file's NaN or infinite turn would reach the player's view: no sway.
        if !widths.iter().all(|v| v.is_finite()) {
            return None;
        }
        w.peak = widths.into_iter().fold(0.0, f32::max);
        (w.peak > 0.0).then_some(w)
    }

    /// The node's turn about X and Z (radians) at `share` (0–1) of the loop.
    fn angles(&self, share: f32) -> [f32; 2] {
        let t = self.start + (self.stop - self.start) * share.rem_euclid(1.0);
        if let Some(e) = &self.track.euler {
            let at = |k: usize| e[k].sample(t).map_or(0.0, |v| v[0]);
            return [at(0), at(2)];
        }
        let [w, x, y, z] = self.track.rotation_at(t).unwrap_or([1.0, 0.0, 0.0, 0.0]);
        let (ex, _, ez) = Quat::from_xyzw(x, y, z, w).to_euler(EulerRot::XYZ);
        [ex, ez]
    }

    /// The view's turn (yaw, pitch; degrees) `t` seconds into the loop, scaled so the
    /// widest point is `radius` degrees.
    fn turn(&self, t: f32, radius: f32) -> [f32; 2] {
        let span = (self.stop - self.start).max(0.01);
        let [x, z] = self.angles(t / span);
        [z / self.peak * radius, x / self.peak * radius]
    }
}

#[derive(Default)]
struct SwayState {
    wobble: Option<Option<Wobble>>,
    t: f32,
    last: [f32; 2],
    told: bool,
}

/// The game and real clocks and VATS mode (the sway's clock while marking, #6873).
type SwayClocks<'w> = (Res<'w, Time>, Option<Res<'w, Time<Real>>>, Option<Res<'w, nvf_play::vats_mode::VatsMode>>);

/// Sway the view while the scope is up (§5).
#[allow(clippy::too_many_arguments)]
fn sway(
    fx: Option<Res<nvf_play::codemod_p3c::Phase3cBridge>>,
    (time, real, vats): SwayClocks<'_>,
    scope: Res<Scope>,
    combat: Res<Combat>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    data: Option<Res<GameData>>,
    mut player: ResMut<Player>,
    mut lens_sway: ResMut<nvf_play::aim_zoom::LensSway>,
    mut st: Local<SwayState>,
    tweaks: Option<Res<nvf_play::tweaks::TweakSettings>>,
) {
    let want = if scope.on {
        if st.wobble.is_none() {
            // A panic reading a broken file counts as no wobble.
            let w = data.as_deref().and_then(|d| nvf_assets::guard::guarded(|| Ok(Wobble::load(d))).unwrap_or_else(|e| {
                warn!("scope sway: {WOBBLE_MODEL} not read: {e}");
                None
            }));
            if w.is_none() {
                warn!("scope sway: {WOBBLE_MODEL} has no Camera1st rotation; scopes do not sway");
            }
            st.wobble = Some(w);
        }
        let setting = |name: &str, or: f32| sim.as_deref().and_then(|s| s.forms.setting_f32(name)).unwrap_or(or);
        let spread = combat.player_spread.unwrap_or(0.0);
        let attacking = combat.since_last_shot() < ATTACK_SECONDS;
        let radius = spread * SPREAD_TO_DEG / 2.0 * setting("fGunWobbleMultScope", 1.0) * if attacking { 1.0 } else { setting("fNonAttackGunWobbleMult", 0.5) };
        // The player's Hold Breath tweak steadies it (docs/design/tweaks.md).
        let held = nvf_play::tweaks::BREATH_HELD.load(std::sync::atomic::Ordering::Relaxed);
        let radius = if held { radius * tweaks.as_ref().map_or(1.0, |t| t.breath_sway) } else { radius };
        if !st.told {
            st.told = true;
            info!("scope sway: PSp {spread:.3}, radius {radius:.2}°");
        }
        // Marking in VATS mode the sway (and a held breath's) runs at its usual pace on the
        // real clock, the world slowed (#6873, vats-mode.md §11.5).
        st.t += nvf_play::vats_mode::aim_seconds_in(vats.as_deref(), time.delta_secs(), real.as_ref().map_or(0.0, |r| r.delta_secs()));
        let t = st.t;
        st.wobble.as_ref().and_then(Option::as_ref).map_or([0.0, 0.0], |w| w.turn(t, radius))
    } else {
        st.t = 0.0;
        st.told = false;
        [0.0, 0.0]
    };
    // A 3D scope sways the gun and its lens (`LensSway`); the picture sways the view.
    let (view, lens) = if scope.lens_3d || fx.is_some_and(|b| b.suppress_vanilla_scope()) { ([0.0, 0.0], want) } else { (want, [0.0, 0.0]) };
    let turn = nvf_play::aim_zoom::LensSway { yaw: lens[0].to_radians(), pitch: lens[1].to_radians() };
    if *lens_sway != turn {
        *lens_sway = turn;
    }
    if view == st.last {
        return;
    }
    player.heading += (view[0] - st.last[0]).to_radians();
    player.pitch = (player.pitch + (view[1] - st.last[1]).to_radians()).clamp(-MAX_PITCH, MAX_PITCH);
    st.last = view;
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_assets::model::PreparedShape;

    fn test_shape(name: &str, mode: AlphaMode, meshes: &mut Assets<Mesh>, materials: &mut Assets<NifMaterial>) -> PreparedShape {
        let mut base = StandardMaterial { alpha_mode: mode, unlit: true, ..default() };
        if mode == AlphaMode::Multiply {
            base.base_color = Color::srgb(0.84, 0.46, 0.31);
        }
        PreparedShape {
            mesh: meshes.add(Rectangle::new(100.0, 100.0)),
            material: materials.add(nvf_assets::nif_material::nif_material(base)),
            transform: Affine3A::IDENTITY,
            name: Some(name.to_string()),
            ancestors: Vec::new(),
            node: None,
            own: Affine3A::IDENTITY,
            cpu: None,
            static_cpu: None,
            trans_cpu: None,
            segments: Vec::new(),
            external_emittance: false,
            block: 0,
            look: nvf_assets::material_anim::Look {
                colour: [0.0; 3],
                mult: 1.0,
                uv: [0.0; 2],
                scale: [1.0; 2],
                rotate: 0.0,
                alpha: 1.0,
                refraction: 0.0,
            },
            missing_diffuse: None,
        }
    }

    #[test]
    fn night_runs_from_sunset_end_to_sunrise_begin() {
        assert!(is_night(23.0, 6.0, 20.0));
        assert!(is_night(2.0, 6.0, 20.0));
        assert!(is_night(20.0, 6.0, 20.0));
        assert!(!is_night(6.0, 6.0, 20.0));
        assert!(!is_night(12.0, 6.0, 20.0));
        assert!(is_night(26.0, 6.0, 20.0));
    }

    #[test]
    fn mod3_paths_gain_the_meshes_folder_once() {
        assert_eq!(model_path("interface\\HUD\\mildotscope.NIF"), "meshes\\interface\\HUD\\mildotscope.NIF");
        assert_eq!(model_path("Meshes\\interface\\hud\\x.nif"), "Meshes\\interface\\hud\\x.nif");
    }

    #[test]
    fn classify_alpha_mode_partitions_multiply_add_and_over() {
        assert_eq!(classify_alpha_mode(AlphaMode::Opaque), ScopePass::Over);
        assert_eq!(classify_alpha_mode(AlphaMode::Mask(0.5)), ScopePass::Over);
        assert_eq!(classify_alpha_mode(AlphaMode::Blend), ScopePass::Over);
        assert_eq!(classify_alpha_mode(AlphaMode::Premultiplied), ScopePass::Over);
        assert_eq!(classify_alpha_mode(AlphaMode::Multiply), ScopePass::Multiply);
        assert_eq!(classify_alpha_mode(AlphaMode::Add), ScopePass::Add);
    }

    #[test]
    fn mask_half_width_tracks_base_red_glare_and_gauss_bounds() {
        // Base 4-shape scope (`keepScope01:0`): ±740 × ±460.
        assert_eq!(mask_half_width_from_bounds(Some((Vec3::new(-740.0, -70.0, -460.0), Vec3::new(740.0, 166.0, 460.0)))), 740.0);
        // Red Glare & Old World Blues (`Scope:0`): ±674.5 × ±461.7.
        let red_glare = mask_half_width_from_bounds(Some((Vec3::new(-674.52, 0.0, -461.69), Vec3::new(674.52, 236.29, 461.69))));
        assert!((red_glare - 674.52).abs() < 1e-3, "{red_glare}");
        // Gauss Rifle (`DLCAnchGaussScope01:0`): ±778.9 × ±485.0.
        let gauss = mask_half_width_from_bounds(Some((Vec3::new(-778.9, -224.5, -483.4), Vec3::new(779.0, 109.0, 485.0))));
        assert!((gauss - 778.9).abs() < 1e-3, "{gauss}");
        // Missing or degenerate bounds fall back to the vanilla 740.
        assert_eq!(mask_half_width_from_bounds(None), MASK_HALF_WIDTH);
        assert_eq!(mask_half_width_from_bounds(Some((Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 0.0, 10.0)))), MASK_HALF_WIDTH);
    }

    #[test]
    fn composite_scope_pixel_tints_world_and_masks_frame() {
        // Open window of Red Glare: SuperRedFilter multiplies world contrast instead of hiding it.
        let bright = composite_scope_pixel([0.8, 0.6, 0.4], [0.84, 0.46, 0.31], [0.02, 0.01, 0.0], [0.0, 0.0, 0.0, 0.0]);
        let dark = composite_scope_pixel([0.2, 0.2, 0.2], [0.84, 0.46, 0.31], [0.02, 0.01, 0.0], [0.0, 0.0, 0.0, 0.0]);
        assert!(bright[0] > dark[0] && bright[0] > bright[1] && bright[1] > bright[2], "red tint preserves scene contrast: {bright:?} vs {dark:?}");
        assert!((bright[0] - (0.8 * 0.84 + 0.02)).abs() < 1e-5);
        // Opaque black mask (`Scope:0`, over = (0, 0, 0, 1)) hides world, multiply overhang, and glare.
        let masked = composite_scope_pixel([0.8, 0.6, 0.4], [0.84, 0.46, 0.31], [0.2, 0.2, 0.2], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(masked, [0.0, 0.0, 0.0]);
        // Semi-transparent reticle (`Plane01:0`, premultiplied white at alpha 0.5) blends over tinted world.
        let reticle = composite_scope_pixel([0.8, 0.6, 0.4], [0.84, 0.46, 0.31], [0.0, 0.0, 0.0], [0.5, 0.5, 0.5, 0.5]);
        assert!((reticle[0] - (0.5 + 0.8 * 0.84 * 0.5)).abs() < 1e-5, "{reticle:?}");
        // Vanilla 4-shape scope (identity mul = 1, no add, transparent centre): world passes through untouched.
        let plain = composite_scope_pixel([0.3, 0.5, 0.7], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(plain, [0.3, 0.5, 0.7]);
    }

    /// #4781: the 2D picture is kept out of the composite across a scope-down and put back
    /// for the same model and window size; anything else makes it anew; the 3D lens goes
    /// with it.
    #[test]
    fn the_2d_picture_is_kept_between_scope_ups() {
        let (a, b, s, t) = (Some("meshes\\a.nif"), Some("meshes\\b.nif"), UVec2::new(3440, 1440), UVec2::new(1280, 720));
        assert_eq!(keep(None, false, s, false, a, false, s), Keep::Leave, "nothing drawn: build");
        assert_eq!(keep(a, false, s, false, a, false, s), Keep::Leave, "up and drawn");
        assert_eq!(keep(a, false, s, false, None, false, s), Keep::Hide, "down: hidden, kept");
        assert_eq!(keep(a, false, s, true, None, false, s), Keep::Leave, "down and hidden");
        assert_eq!(keep(a, false, s, true, a, false, s), Keep::Show, "up again, the same");
        assert_eq!(keep(a, false, s, true, None, false, t), Keep::Leave, "a resize while down waits for the next scope-up");
        assert_eq!(keep(a, false, s, true, a, false, t), Keep::Remake, "up again at another window size");
        assert_eq!(keep(a, false, s, false, a, false, t), Keep::Remake, "a resize while up");
        assert_eq!(keep(a, false, s, true, b, false, s), Keep::Remake, "another scope");
        assert_eq!(keep(a, false, s, true, a, true, s), Keep::Remake, "the 3D lens instead");
        assert_eq!(keep(a, true, s, false, None, true, s), Keep::Remake, "the 3D lens goes down with its scope");
        assert_eq!(keep(a, true, s, false, a, true, t), Keep::Leave, "the 3D lens does not follow the window size");
    }

    /// #4781: every pass's camera renders without MSAA, holds its picture's image, and each
    /// shape is checked against the camera of its own pass.
    #[test]
    fn each_shape_is_checked_against_its_own_passes_camera() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plain = Assets::<StandardMaterial>::default();
        let model = PreparedModel {
            shapes: vec![
                test_shape("Plane01:0", AlphaMode::Blend, &mut meshes, &mut materials),
                test_shape("Additive:5", AlphaMode::Add, &mut meshes, &mut materials),
                test_shape("SuperRedFilter:0", AlphaMode::Multiply, &mut meshes, &mut materials),
                test_shape("Scope:0", AlphaMode::Opaque, &mut meshes, &mut materials),
            ],
            ..default()
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let overlay = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_scope_overlay(&mut commands, &model, &mut materials, &mut meshes, &mut images, &mut plain, UVec2::new(1280, 720))
        };
        queue.apply(&mut world);
        assert_eq!(overlay.cameras.len(), 3);
        assert_eq!(overlay.images.len(), 3, "the over, multiply and add pictures are held");
        assert_eq!(overlay.shapes.len(), 4 + 4, "4 shapes + 2 side bars + 2 top/bottom bars");
        for &camera in &overlay.cameras {
            let c = world.entity(camera);
            assert_eq!(c.get::<Msaa>(), Some(&Msaa::Off));
            assert!(c.get::<PictureCamera>().is_some());
        }
        let layer_of = |e: Entity| world.entity(e).get::<RenderLayers>().cloned();
        for (camera, shape, mesh, material) in &overlay.shapes {
            assert_eq!(layer_of(shape.id()), layer_of(camera.id()), "a shape is checked against the camera that sees it");
            assert_eq!(world.entity(shape.id()).get::<Mesh3d>().map(|m| m.id()), Some(*mesh));
            let drawn_with = world.entity(shape.id()).get::<MeshMaterial3d<NifMaterial>>().map(|m| m.id().untyped());
            let bar = world.entity(shape.id()).get::<MeshMaterial3d<StandardMaterial>>().map(|m| m.id().untyped());
            assert_eq!(drawn_with.or(bar), Some(*material), "the material checked is the one drawn (the add pass's linear copy)");
        }
    }

    #[test]
    fn red_glare_five_shape_layout_spawns_multiply_over_white_and_narrower_side_bars() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plain = Assets::<StandardMaterial>::default();
        // Exact 5-shape layout of `nvdlc04RedGlareScope.NIF` (#3225).
        let model = PreparedModel {
            shapes: vec![
                test_shape("Plane01:0", AlphaMode::Blend, &mut meshes, &mut materials),
                test_shape("Additive:5", AlphaMode::Add, &mut meshes, &mut materials),
                test_shape("SuperRedFilter:0", AlphaMode::Multiply, &mut meshes, &mut materials),
                test_shape("TintRing:0", AlphaMode::Add, &mut meshes, &mut materials),
                test_shape("Scope:0", AlphaMode::Opaque, &mut meshes, &mut materials),
            ],
            bounds: Some((Vec3::new(-674.52, 0.0, -461.69), Vec3::new(674.52, 236.29, 461.69))),
            ..default()
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let Overlay { entities, targets, counts, half_width, .. } = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_scope_overlay(&mut commands, &model, &mut materials, &mut meshes, &mut images, &mut plain, UVec2::new(1280, 720))
        };
        queue.apply(&mut world);

        assert_eq!(counts, ScopePassCounts { over: 2, multiply: 1, add: 2 });
        assert!((half_width - 674.52).abs() < 1e-3);
        assert!(targets.over.is_some() && targets.multiply.is_some() && targets.add.is_some());
        assert_eq!(entities.len(), 5 + 4 + 3, "5 shapes + 2 side bars + 2 top/bottom bars + 3 cameras");

        // Verify SuperRedFilter:0 sits on SCOPE_MULTIPLY_LAYER and Scope multiply camera clears to white.
        let mut saw_mul_shape = false;
        let mut saw_mul_cam = false;
        let mut saw_add_linear = 0usize;
        let mut side_bar_xs = Vec::new();
        let mut top_bar_ys = Vec::new();
        let mut bottom_bar_ys = Vec::new();
        for &e in &entities {
            let er = world.entity(e);
            let name = er.get::<Name>().map(Name::as_str).unwrap_or("");
            if name == "Scope SuperRedFilter:0" {
                assert_eq!(er.get::<RenderLayers>(), Some(&RenderLayers::layer(SCOPE_MULTIPLY_LAYER)));
                saw_mul_shape = true;
            }
            if name == "Scope multiply camera" {
                let cam = er.get::<Camera>().expect("camera");
                assert!(matches!(cam.clear_color, ClearColorConfig::Custom(c) if c == Color::WHITE));
                assert_eq!(er.get::<RenderLayers>(), Some(&RenderLayers::layer(SCOPE_MULTIPLY_LAYER)));
                saw_mul_cam = true;
            }
            if name == "Scope Additive:5" || name == "Scope TintRing:0" {
                assert_eq!(er.get::<RenderLayers>(), Some(&RenderLayers::layer(SCOPE_ADDITIVE_LAYER)));
                let mat_handle = er.get::<MeshMaterial3d<NifMaterial>>().expect("material");
                assert!(materials.get(&mat_handle.0).expect("asset").extension.add_linear);
                saw_add_linear += 1;
            }
            if name == "Scope Plane01:0" || name == "Scope Scope:0" {
                assert_eq!(er.get::<RenderLayers>(), Some(&RenderLayers::layer(SCOPE_LAYER)));
            }
            if name == "Scope side bar" {
                side_bar_xs.push(er.get::<Transform>().expect("transform").translation.x.abs());
            }
            if name == "Scope top bar" {
                top_bar_ys.push(er.get::<Transform>().expect("transform").translation.y);
            }
            if name == "Scope bottom bar" {
                bottom_bar_ys.push(er.get::<Transform>().expect("transform").translation.y);
            }
        }
        assert!(saw_mul_shape && saw_mul_cam && saw_add_linear == 2);
        assert_eq!(side_bar_xs.len(), 2);
        let expected_bar_x = 674.52 + 2.0 * VIEW_HEIGHT - 1.0;
        for x in side_bar_xs {
            assert!((x - expected_bar_x).abs() < 1e-2, "side bar at {x}, expected {expected_bar_x}");
        }
        assert_eq!(top_bar_ys.len(), 1);
        assert_eq!(bottom_bar_ys.len(), 1);
        let expected_bar_y = 0.5 * VIEW_HEIGHT + VIEW_HEIGHT - 1.0;
        assert!((top_bar_ys[0] - (PLACE.y + expected_bar_y)).abs() < 1e-2, "top bar at {}, expected {}", top_bar_ys[0], PLACE.y + expected_bar_y);
        assert!((bottom_bar_ys[0] - (PLACE.y - expected_bar_y)).abs() < 1e-2, "bottom bar at {}, expected {}", bottom_bar_ys[0], PLACE.y - expected_bar_y);
    }

    #[test]
    fn base_four_shape_scope_omits_multiply_camera_and_keeps_vanilla_mask_width() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plain = Assets::<StandardMaterial>::default();
        // Exact 4-shape layout of `mildotscope.nif` / `varmitscope.nif`.
        let model = PreparedModel {
            shapes: vec![
                test_shape("keepAdditive03:0", AlphaMode::Blend, &mut meshes, &mut materials),
                test_shape("keepScope01:0", AlphaMode::Opaque, &mut meshes, &mut materials),
                test_shape("TintRing:0", AlphaMode::Add, &mut meshes, &mut materials),
                test_shape("Additive01:5", AlphaMode::Add, &mut meshes, &mut materials),
            ],
            bounds: Some((Vec3::new(-740.0, -70.3, -460.0), Vec3::new(740.0, 165.8, 460.0))),
            ..default()
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let Overlay { entities, targets, counts, half_width, .. } = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_scope_overlay(&mut commands, &model, &mut materials, &mut meshes, &mut images, &mut plain, UVec2::new(1280, 720))
        };
        queue.apply(&mut world);

        assert_eq!(counts, ScopePassCounts { over: 2, multiply: 0, add: 2 });
        assert_eq!(half_width, 740.0);
        assert!(targets.over.is_some());
        assert!(targets.multiply.is_none(), "base 4-shape scopes spawn no multiply camera");
        assert!(targets.add.is_some());
        assert_eq!(entities.len(), 4 + 4 + 2, "4 shapes + 2 side bars + 2 top/bottom bars + 2 cameras");
    }

    #[test]
    fn empty_scope_model_spawns_no_side_bars_cameras_or_targets() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plain = Assets::<StandardMaterial>::default();
        let model = PreparedModel::default();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let overlay = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_scope_overlay(&mut commands, &model, &mut materials, &mut meshes, &mut images, &mut plain, UVec2::new(1280, 720))
        };
        queue.apply(&mut world);

        assert!(overlay.entities.is_empty(), "0-shape scope NIF spawns no entities");
        assert!(overlay.cameras.is_empty(), "0-shape scope NIF spawns no off-screen cameras");
        assert!(overlay.shapes.is_empty(), "0-shape scope NIF registers no picture shapes");
        assert!(overlay.images.is_empty(), "0-shape scope NIF allocates no render targets");
        assert!(overlay.targets.over.is_none() && overlay.targets.multiply.is_none() && overlay.targets.add.is_none());
        assert_eq!(overlay.counts, ScopePassCounts::default());
    }

    /// A lit shape as the loader makes one from a BSShaderPPLightingProperty without a
    /// normal map (nif_spawn `specular`: reflectance 0.3), blended, emissive near white,
    /// with a texture and vertex colours [synthetic: no game data].
    fn lit_reticle(mode: AlphaMode, images: &mut Assets<Image>, materials: &mut Assets<NifMaterial>) -> Handle<NifMaterial> {
        let texture = images.add(Image::default());
        let base = StandardMaterial {
            base_color_texture: Some(texture),
            alpha_mode: mode,
            emissive: LinearRgba::rgb(0.988, 0.988, 0.988),
            reflectance: 0.3,
            perceptual_roughness: 0.6,
            unlit: false,
            ..default()
        };
        materials.add(nvf_assets::nif_material::nif_material(base))
    }

    /// Bevy's ambient highlight (bevy_pbr `pbr_ambient.wesl` `ambient_light`, its specular
    /// half, with `EnvBRDFApprox` and `F_AB` of `pbr_lighting.wesl`) for a grey F0 and a
    /// white ambient light of 1: what it adds whatever the surface colour.
    fn ambient_highlight(f0: f32, roughness: f32, n_dot_v: f32) -> f32 {
        let (c0, c1) = ([-1.0f32, -0.0275, -0.572, 0.022], [1.0f32, 0.0425, 1.04, -0.04]);
        let r: [f32; 4] = std::array::from_fn(|i| roughness * c0[i] + c1[i]);
        let a004 = (r[0] * r[0]).min((-9.28 * n_dot_v).exp2()) * r[0] + r[1];
        let ab = [-1.04 * a004 + r[2], 1.04 * a004 + r[3]];
        let occlusion = (f0 * 3.0 * 50.0 * 0.33).clamp(0.0, 1.0);
        (f0 * ab[0] + ab[1]) * occlusion
    }

    #[test]
    fn lit_scope_shapes_take_no_ambient_highlight() {
        // F0 of the loader's 0.3 reflectance: 0.16 × 0.3². Its highlight lifts a black
        // texel, most where the quad's normal turns from the camera (Bevy clamps N·V to
        // 0.0001); with F0 at 0 it adds nothing at any angle or roughness.
        let f0 = 0.16 * 0.3f32 * 0.3;
        assert!(ambient_highlight(f0, 0.6, 0.0001) > 0.02, "{}", ambient_highlight(f0, 0.6, 0.0001));
        for n_dot_v in [0.0001, 0.3, 1.0] {
            for roughness in [0.0, 0.5, 1.0] {
                assert_eq!(ambient_highlight(0.0, roughness, n_dot_v), 0.0);
            }
        }

        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let lit = lit_reticle(AlphaMode::Blend, &mut images, &mut materials);
        let drawn = overlay_material(&mut materials, &lit, ScopePass::Over);
        assert_ne!(drawn, lit, "a private copy: the model's material may be shared");
        let (source, copy) = (materials.get(&lit).unwrap().clone(), materials.get(&drawn).unwrap().clone());
        assert_eq!((source.base.reflectance, source.base.metallic), (0.3, 0.0), "the model's own material is left as it was");
        assert_eq!((copy.base.reflectance, copy.base.metallic), (0.0, 0.0));
        // Everything else is the NIF's: lit, texture, alpha, blend, emissive, vertex colours.
        assert!(!copy.base.unlit);
        assert_eq!(copy.base.base_color_texture, source.base.base_color_texture);
        assert_eq!(copy.base.alpha_mode, AlphaMode::Blend);
        assert_eq!(copy.base.emissive, source.base.emissive);
        assert_eq!(copy.base.base_color, source.base.base_color);
        assert_eq!(copy.base.perceptual_roughness, source.base.perceptual_roughness);
        assert_eq!(copy.extension.add_linear, source.extension.add_linear);

        // A metallic lit shape: its F0 would be its colour; both go.
        let metal = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial { metallic: 0.4, reflectance: 0.0, ..default() }));
        let drawn = overlay_material(&mut materials, &metal, ScopePass::Over);
        assert_eq!(materials.get(&drawn).map(|m| (m.base.reflectance, m.base.metallic)), Some((0.0, 0.0)));

        // An additive lit shape: one copy, linear add and no highlight.
        let added = lit_reticle(AlphaMode::Add, &mut images, &mut materials);
        let drawn = overlay_material(&mut materials, &added, ScopePass::Add);
        let copy = materials.get(&drawn).unwrap();
        assert!(copy.extension.add_linear && copy.base.reflectance == 0.0);

        // Unlit shapes (the mask, `scope01.nif`'s shapes) and lit ones with F0 already 0
        // are drawn with the model's own material.
        let unlit = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial { unlit: true, reflectance: 0.5, ..default() }));
        assert_eq!(overlay_material(&mut materials, &unlit, ScopePass::Over), unlit);
        assert_eq!(materials.get(&unlit).unwrap().base.reflectance, 0.5);
        let matte = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial { reflectance: 0.0, ..default() }));
        assert_eq!(overlay_material(&mut materials, &matte, ScopePass::Multiply), matte);
    }

    #[test]
    fn mildot_layout_draws_its_lit_reticle_without_highlight() {
        // The four shapes of `mildotscope.nif` (weapon-scopes.md §3), with a lit, blended
        // `keepAdditive03:0` as the file has [synthetic materials].
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plain = Assets::<StandardMaterial>::default();
        let mut reticle = test_shape("keepAdditive03:0", AlphaMode::Blend, &mut meshes, &mut materials);
        reticle.material = lit_reticle(AlphaMode::Blend, &mut images, &mut materials);
        let model = PreparedModel {
            shapes: vec![
                reticle,
                test_shape("keepScope01:0", AlphaMode::Opaque, &mut meshes, &mut materials),
                test_shape("TintRing:0", AlphaMode::Add, &mut meshes, &mut materials),
                test_shape("Additive01:5", AlphaMode::Add, &mut meshes, &mut materials),
            ],
            ..default()
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let overlay = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_scope_overlay(&mut commands, &model, &mut materials, &mut meshes, &mut images, &mut plain, UVec2::new(1280, 720))
        };
        queue.apply(&mut world);
        let mut seen = 0;
        for &e in &overlay.entities {
            let er = world.entity(e);
            let Some(handle) = er.get::<MeshMaterial3d<NifMaterial>>() else { continue };
            let m = materials.get(&handle.0).expect("material");
            let name = er.get::<Name>().map(Name::as_str).unwrap_or("");
            if name == "Scope keepAdditive03:0" {
                assert_eq!(er.get::<RenderLayers>(), Some(&RenderLayers::layer(SCOPE_LAYER)));
                assert!(!m.base.unlit && m.base.reflectance == 0.0 && m.base.metallic == 0.0);
                assert_eq!(m.base.alpha_mode, AlphaMode::Blend);
                seen += 1;
            }
            if name == "Scope keepScope01:0" {
                assert_eq!(handle.0, model.shapes[1].material, "the unlit mask keeps its own material");
                seen += 1;
            }
        }
        assert_eq!(seen, 2);
        // The picture check is against the material drawn.
        let reticle_entity = overlay.entities[0];
        let drawn = world.entity(reticle_entity).get::<MeshMaterial3d<NifMaterial>>().map(|m| m.id().untyped());
        assert!(overlay.shapes.iter().any(|(_, e, _, material)| e.id() == reticle_entity && Some(*material) == drawn));
    }

    #[test]
    fn lens_veil_filters_masks_and_multiply_add_shapes_while_keeping_reticles() {
        assert!(!is_lens_veil("keepAdditive03:0", AlphaMode::Blend));
        assert!(!is_lens_veil("Plane01:0", AlphaMode::Blend));
        assert!(is_lens_veil("keepScope01:0", AlphaMode::Opaque));
        assert!(is_lens_veil("Scope:0", AlphaMode::Opaque));
        assert!(is_lens_veil("SuperRedFilter:0", AlphaMode::Multiply));
        assert!(is_lens_veil("RedFilter:0", AlphaMode::Add));
        assert!(is_lens_veil("Additive:5", AlphaMode::Add));
        assert!(is_lens_veil("TintRing:0", AlphaMode::Add));
    }

    #[test]
    fn scope_view_plugin_builds_with_and_without_embedded_asset_registry() {
        use bevy::asset::io::embedded::EmbeddedAssetRegistry;

        // Bare App::new() without AssetPlugin / EmbeddedAssetRegistry must not panic
        // (minimal schedule-ordering tests add ScopeViewPlugin directly).
        let mut bare = App::new();
        bare.add_plugins(ScopeViewPlugin);
        assert!(bare.world().contains_resource::<ScopeCompositeTargets>());

        // With EmbeddedAssetRegistry present, the composite shader is embedded as expected.
        let mut with_assets = App::new();
        with_assets.init_resource::<EmbeddedAssetRegistry>();
        with_assets.add_plugins(ScopeViewPlugin);
        let removed = with_assets
            .world()
            .resource::<EmbeddedAssetRegistry>()
            .remove_asset(std::path::Path::new("nvforever/scope_composite.wesl"));
        assert!(removed.is_some(), "scope_composite.wesl should be registered in EmbeddedAssetRegistry");
    }

    #[test]
    fn scope_ping_pong_cache_invalidates_on_resize_overlay_swap_and_scope_exit() {
        let mut cache = ScopePingPongCache::<(u32, u32, u32), u32, u32>::default();
        let mut builds = 0u32;
        let scope_a = (1920, 1, 2);

        assert_eq!(*cache.get_or_insert_with(scope_a, 10, || { builds += 1; 1 }), 1);
        assert_eq!(*cache.get_or_insert_with(scope_a, 11, || { builds += 1; 2 }), 2);
        assert_eq!(*cache.get_or_insert_with(scope_a, 10, || panic!("expected hit")), 1);
        assert_eq!(*cache.get_or_insert_with(scope_a, 11, || panic!("expected hit")), 2);
        assert_eq!(builds, 2);

        // Viewport resize or overlay texture change drops both slots.
        let scope_resized = (2560, 1, 2);
        assert_eq!(*cache.get_or_insert_with(scope_resized, 10, || { builds += 1; 3 }), 3);
        assert!(cache.slots[1].is_none());
        assert_eq!(builds, 3);

        // Scope exit (`targets.over == None`) drops all cached handles immediately.
        cache.clear();
        assert!(cache.scope.is_none() && cache.slots.iter().all(Option::is_none));
    }

    #[test]
    fn empty_scope_overlay_sets_empty_model_and_resets_restores_across_hide_show_remake() {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut drawn = Drawn::default();
        let mut composite = ScopeCompositeTargets::default();
        let mut check = PictureCheck::default();
        let size = UVec2::new(1280, 720);

        mark_empty_scope(&mut drawn, &mut composite, "meshes/scope/empty.nif".into(), size);
        assert!(composite.empty_model);
        assert!(composite.over.is_none() && composite.multiply.is_none() && composite.add.is_none());

        {
            let mut commands = Commands::new(&mut queue, &world);
            apply_keep(&mut commands, &mut drawn, &mut composite, &mut check, None, false, size);
        }
        queue.apply(&mut world);
        assert!(drawn.hidden && !composite.empty_model, "Keep::Hide clears active empty_model");

        {
            let mut commands = Commands::new(&mut queue, &world);
            apply_keep(&mut commands, &mut drawn, &mut composite, &mut check, Some("meshes/scope/empty.nif"), false, size);
        }
        queue.apply(&mut world);
        assert!(!drawn.hidden && composite.empty_model, "Keep::Show restores empty_model");

        {
            let mut commands = Commands::new(&mut queue, &world);
            apply_keep(&mut commands, &mut drawn, &mut composite, &mut check, Some("meshes/scope/other.nif"), false, size);
        }
        queue.apply(&mut world);
        assert!(drawn.model.is_none() && !drawn.targets.empty_model && !composite.empty_model, "Keep::Remake resets empty_model");
    }
}
