//! Grass: plants generated on the landscape textures that name grass types (LTEX GNAM →
//! GRAS), not placed by references.
//!
//! Full GPU-driven compute scatter + `DrawIndexedIndirect` + automatic distance LOD cards:
//!   - Each loaded grass NIF uploads its real indexed LOD0 prototype mesh (plus an
//!     automatically generated LOD1 crossed-card / blade-quad mesh) once, and spawns a
//!     single global indirect draw entity per LOD.
//!   - Loaded exterior cells upload a 65×65 height/normal grid and per-(texture, grass_type)
//!     4×17×17 coverage grids into `GrassGpuState` (`grass_gpu.rs`).
//!   - Every frame before Prepass & Cascade-0 Shadows, `grass_scatter.wgsl` scatters,
//!     frustum/distance/burn-culls, selects LOD0 vs LOD1, and compacts visible instances
//!     into the shared `visible_plants` storage buffer rendered by `grass.wesl`.
//!   - Grass fires (`nvf_play::grass_fire`): cell fuel patches are populated directly from
//!     the landscape surface + coverage grid, and `GrassBurn` is read by both compute culling
//!     and `grass.wesl`.

use crate::grass_gpu::{
    create_visible_plants_buffer, pack_cell_surface, pack_pair_coverage, GpuGrassBucket,
    GrassGpuCellMarker, GrassGpuPlugin, GrassGpuState, PreparedCellGrass,
};
use crate::world::WorldData;
use bevy::asset::{embedded_asset, RenderAssetUsages};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::ecs::system::SystemParam;
use bevy::light::{NotShadowCaster, NvfDirectionalShadowOnly};
use bevy::math::Affine3A;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    NvfDrawIndexedIndirect,
};
use bevy::prelude::*;
use bevy::render::batching::NoAutomaticBatching;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use bevy::tasks::{futures::check_ready, Task};
use fnv_nif::scene::{mesh_data, scene_objects, Decoded, SceneObject};
use fnv_nif::NifFile;
use fnv_world::grass::{load_grass, normal_at, texture_grasses, Coverage, Grass, GrassSettings};
use fnv_world::land::{load_land, Land, LandParts};
use fnv_world::land_surface::Surface;
use fnv_world::CELL_SIZE;
use nvf_assets::model::ModelCtx;
use nvf_play::grass_fire::GrassFires;
use std::collections::{HashMap, HashSet};

pub type GrassMaterial = ExtendedMaterial<StandardMaterial, GrassSway>;

const SHADER: &str = "embedded://nvforever/grass.wesl";

/// How far a vertex with sway weight 1 moves at no wind and at full wind (game units):
/// the game's `[Grass] fGrassWindMagnitudeMin` and `fGrassWindMagnitudeMax`.
const WIND_MAGNITUDE: (f32, f32) = (5.0, 125.0);

/// Default distance (game units) where grass swaps from full LOD0 NIF to automatic LOD1 cards.
pub const DEFAULT_GRASS_LOD_DISTANCE: f32 = 2200.0;

/// The `GrassParams` uniform of `grass.wesl`.
#[derive(Clone, Copy, Debug, Default, ShaderType, Reflect)]
pub struct GrassParams {
    /// xyz: wind direction (Bevy world space, horizontal, unit); w: how far a vertex with
    /// sway weight 1 moves (game units).
    pub wind: Vec4,
    /// x: wave angular speed (rad/s); y: distance at which the grass starts to go; z:
    /// distance over which it goes (game units); w: the shape's tuft height before the plant's
    /// scale (game units), for the canopy's root shading (`grass.wesl` `NVF_CANOPY`).
    pub motion: Vec4,
    /// x: factor on the ambient light; y: factor on every other light (the sun);
    /// z: tuft horizontal radius before plant scale (game units); w: >0.5 uses canopy normals.
    pub light: Vec4,
    /// Parameters before the most recent change; used only on that rendered frame.
    pub previous_wind: Vec4,
    pub previous_motion: Vec4,
    /// xyz: player camera position (Bevy world space), w: >0.5 valid.
    pub camera_pos: Vec4,
    pub previous_camera_pos: Vec4,
    /// x: rendered frame of the change (FrameCount increments in Last);
    /// y: unused; z: scrub translucency enabled (>0).
    pub change_frame: UVec4,
}

/// Pipeline specialization key for [`GrassSway`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GrassSwayKey {
    pub translucency: bool,
}

impl From<&GrassSway> for GrassSwayKey {
    fn from(s: &GrassSway) -> Self {
        Self { translucency: s.translucency }
    }
}

/// The extension part of [`GrassMaterial`]: indexed hardware instancing reading GPU-scattered
/// plants from the shared `visible_plants` storage buffer (`@binding(102)`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(GrassSwayKey)]
pub struct GrassSway {
    /// Whether grass backlit scrub translucency / foliage SSS is enabled.
    pub translucency: bool,
    #[uniform(100)]
    pub params: GrassParams,
    /// The grass fires' burn map ([`GrassBurn`]), read by the vertex and fragment shaders.
    #[texture(101)]
    pub burn: Handle<Image>,
    /// Shared GPU-compacted visible plant instances (`GrassPlant`, 3 × vec4 = 48 bytes/plant).
    #[storage(102, read_only)]
    pub plants: Handle<ShaderBuffer>,
}

impl Default for GrassSway {
    fn default() -> Self {
        Self {
            translucency: true,
            params: GrassParams::default(),
            burn: Handle::default(),
            plants: Handle::default(),
        }
    }
}

/// The grass fires' burn map as a texture: one texel per patch, wrapping
/// (`nvf_play::grass_fire`), copied from the fires when it changes (`crate::grass_fire_fx`).
#[derive(Resource)]
pub struct GrassBurn(pub Handle<Image>);

impl FromWorld for GrassBurn {
    fn from_world(world: &mut World) -> Self {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let n = nvf_play::grass_fire::MAP as u32;
        let image = Image::new_fill(
            Extent3d { width: n, height: n, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[0],
            TextureFormat::R8Unorm,
            RenderAssetUsages::default(),
        );
        GrassBurn(world.resource_mut::<Assets<Image>>().add(image))
    }
}

/// Whether any patch in [`GrassBurn`] currently has a non-zero burn value (`grass_fire_fx`).
/// When `false` (99.9% of gameplay), `grass_scatter.wgsl` and `grass.wesl` skip all `burn_map`
/// texture fetches completely.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct GrassBurnActive(pub bool);

const GRASS_READS_AMBIENT_OCCLUSION: bool = true;

impl MaterialExtension for GrassSway {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        SHADER.into()
    }
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Slot 0: real indexed prototype mesh vertex buffer (Position, UV_0, Color+sway).
        // Slot 1: zero-stride per-instance Bevy mesh index (`@location(7)`), fed from
        // `IndirectParametersIndexed.first_instance` or `mesh_id_buffer` by `DrawMesh`.
        let slot0 = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(2),
        ])?;
        let slot1 = bevy::mesh::VertexBufferLayout {
            array_stride: 0,
            step_mode: bevy::render::render_resource::VertexStepMode::Instance,
            attributes: vec![bevy::render::render_resource::VertexAttribute {
                format: bevy::render::render_resource::VertexFormat::Uint32,
                offset: 0,
                shader_location: 7,
            }],
        };
        descriptor.vertex.buffers = vec![slot0, slot1];

        nvf_assets::fade_prepass(descriptor, key.mesh_key);
        nvf_assets::enable_foliage_canopy(descriptor);
        if key.bind_group_data.translucency
            && nvf_assets::authored::physical_pbr()
            && nvf_assets::authored::sss_enabled()
            && !descriptor.vertex.shader_defs.contains(&"PREPASS_PIPELINE".into())
        {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                if !fragment.shader_defs.contains(&"NVF_FOLIAGE_SSS".into()) {
                    fragment.shader_defs.push("NVF_FOLIAGE_SSS".into());
                }
            }
        }
        if !GRASS_READS_AMBIENT_OCCLUSION {
            nvf_assets::ambient_occlusion_opt_out(descriptor);
        }
        if nvf_assets::grass_edges(descriptor, key.mesh_key) {
            return Ok(());
        }
        let prepass = descriptor.vertex.shader_defs.contains(&"PREPASS_PIPELINE".into());
        if !prepass && descriptor.multisample.count > 1 {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("GRASS_COVERAGE".into());
                descriptor.multisample.alpha_to_coverage_enabled = true;
            }
        }
        nvf_assets::depth_equal(descriptor, key.mesh_key);
        // When `depth_equal` is active on a 1x-MSAA view (DLSS/FSR/TAA/FXAA/SMAA), the depth
        // prepass already alpha-tested every blade and settled the exact front depth. Omitting
        // `discard` in the main pass re-enables hardware Early-Z with zero visual change.
        if !prepass
            && descriptor.multisample.count == 1
            && descriptor.depth_stencil.as_ref().is_some_and(|ds| {
                ds.depth_compare == Some(bevy::render::render_resource::CompareFunction::Equal)
                    && ds.depth_write_enabled == Some(false)
            })
        {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("GRASS_DEPTH_EQUAL".into());
            }
        }
        Ok(())
    }
}

/// Grass settings from the command line / INI.
#[derive(Resource, Clone, Copy, Debug)]
pub struct GrassConfig {
    pub enabled: bool,
    pub fade_start: f32,
    pub fade_range: f32,
    pub light: (f32, f32),
    pub generate: GrassSettings,
}

struct LoadedGrassShape {
    lod0_mesh: Handle<Mesh>,
    lod0_index_count: u32,
    lod1_mesh: Option<(Handle<Mesh>, u32)>,
    lod2_mesh: Option<(Handle<Mesh>, u32)>,
    base_material: StandardMaterial,
    params: GrassParams,
    max_r: f32,
    max_h: f32,
}

struct LoadedGrassModel {
    shapes: Vec<LoadedGrassShape>,
}

/// Grass types, textures that grow them, and their global GPU prototype registrations.
#[derive(Resource, Default)]
pub struct GrassCache {
    types: Vec<Grass>,
    by_form: HashMap<u32, Option<usize>>,
    /// LTEX FormID → indices into `types`.
    texture_types: HashMap<u32, Vec<usize>>,
    /// Per index into `types`: `Some(true)` = registered in `GrassGpuState`, `Some(false)` = failed.
    registered_models: HashMap<usize, bool>,
    /// All global `GrassMaterial` handles created for loaded shapes (for O(shapes) wind/camera updates).
    shape_materials: Vec<Handle<GrassMaterial>>,
    /// Lightweight far-LOD2 `GrassMaterial` handles (translucency disabled; still track wind/fade/camera).
    far_materials: Vec<Handle<GrassMaterial>>,
    /// Latest wind & fade parameters pushed by [`wind`].
    current_wind: Vec4,
    current_fade: Vec2,
    wind_initialized: bool,
    /// Diagnostic counters kept for HUD / stress telemetry.
    #[allow(dead_code)]
    pub plants: usize,
    #[allow(dead_code)]
    pub plants_in_range: usize,
    pub plants_generated: usize,
    pub build_ms: f64,
}

impl GrassCache {
    /// Grass models made (the stress census).
    pub fn models(&self) -> usize {
        self.registered_models.values().filter(|&&ok| ok).count()
    }

    pub fn describe(&self) -> String {
        format!(
            "grass GPU-indirect ({} types, {} draw materials)",
            self.models(),
            self.shape_materials.len()
        )
    }
}

/// Marker on global GPU-indirect grass draw entities.
/// Keeps `NvfDirectionalShadowOnly` so `sky.rs::sun_casters_over_slice` restricts grass shadows
/// to Cascade 0, `player_body.rs` excludes grass from first-person shade, `light_shadow_casters.rs`
/// excludes grass from point/spot lights, and `gi/scene.rs` excludes grass from RTGI BLASes.
#[derive(Component)]
#[require(NvfDirectionalShadowOnly)]
pub struct GrassChunk {
    /// `true` on whichever prototype entity owns `shadow_slot` (LOD1 when available for 3-4x
    /// cheaper Cascade-0 shadows, else LOD0); `false` on camera-only entities (always `NotShadowCaster`).
    pub casts_shadow: bool,
}

#[cfg(test)]
impl GrassChunk {
    pub(crate) fn test_stub() -> Self {
        Self { casts_shadow: true }
    }
}

/// On a cell whose grass was not registered because grass was switched off: what registering
/// it takes once grass is switched on ([`grow_owed`]).
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassOwed {
    land: u32,
    grid: (i32, i32),
    water: Option<f32>,
}

/// Remembers a loaded exterior cell's landscape identity.
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassSource {
    #[allow(dead_code)]
    land: u32,
    #[allow(dead_code)]
    grid: (i32, i32),
    #[allow(dead_code)]
    water: Option<f32>,
}

#[derive(SystemParam)]
pub struct GrassCtx<'w> {
    config: Res<'w, GrassConfig>,
    cache: ResMut<'w, GrassCache>,
    gpu: ResMut<'w, GrassGpuState>,
    materials: ResMut<'w, Assets<GrassMaterial>>,
    burn: Res<'w, GrassBurn>,
    fires: Option<ResMut<'w, GrassFires>>,
    tuning: Option<Res<'w, GrassTuning>>,
}

/// Live overlay tuning for grass generation, wind, fade distance, LOD cards, and PBR toggles.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct GrassTuning {
    pub density_scale: f32,
    pub min_size: f32,
    pub wind_scale: f32,
    pub fade_start_scale: f32,
    pub fade_range_scale: f32,
    /// Cast sun/moon shadows into Cascade 0 under Physical lighting (`#6075`).
    pub cast_shadows: bool,
    /// Enable backlit grass/scrub translucency & foliage SSS under Physical lighting (`#6075`).
    pub scrub_translucency: bool,
    /// Automatically swap distant tufts to lightweight generated LOD1/LOD2 cards.
    pub lod_enabled: bool,
    /// Distance from camera (game units) where grass swaps from LOD0 to LOD1 cards.
    pub lod_distance: f32,
    /// Distance-compensated stochastic thinning: smoothly drops far tufts while widening
    /// surviving tufts by sqrt(1 / keep) to preserve carpet density at 2-4x lower cost.
    pub distance_thinning: bool,
    /// Distance (game units) where distance-compensated thinning starts ramping in.
    pub thin_start: f32,
    /// Maximum fraction of far tufts culled at `fade_end` (`0.0..=0.85`).
    pub thin_strength: f32,
    /// Previous-frame Hi-Z depth pyramid occlusion culling inside `grass_scatter.wgsl`.
    pub hiz_cull: bool,
}

impl Default for GrassTuning {
    fn default() -> Self {
        let gen_def = GrassSettings::default();
        Self {
            density_scale: gen_def.density_scale,
            min_size: gen_def.min_size,
            wind_scale: 1.0,
            fade_start_scale: 1.0,
            fade_range_scale: 1.0,
            cast_shadows: true,
            scrub_translucency: true,
            lod_enabled: true,
            lod_distance: DEFAULT_GRASS_LOD_DISTANCE,
            distance_thinning: true,
            thin_start: 1800.0,
            thin_strength: 0.65,
            hiz_cull: true,
        }
    }
}

/// Live-sync `GrassTuning.cast_shadows` and `GrassTuning.scrub_translucency` onto global
/// LOD0 draw entities and shared materials.
fn sync_grass_pbr_toggles(
    tuning: Option<Res<GrassTuning>>,
    cache: Res<GrassCache>,
    mut commands: Commands,
    chunks: Query<(Entity, &GrassChunk, Option<&NotShadowCaster>)>,
    mut materials: ResMut<Assets<GrassMaterial>>,
    mut last: Local<Option<(bool, bool)>>,
) {
    let Some(tuning) = tuning else { return };
    let want_shadows = nvf_assets::authored::physical_pbr() && tuning.cast_shadows;
    let want_trans = tuning.scrub_translucency;
    let state = (want_shadows, want_trans);
    if *last == Some(state) {
        return;
    }
    *last = Some(state);
    for (entity, chunk, has_no_shadow) in &chunks {
        if !chunk.casts_shadow {
            if has_no_shadow.is_none() {
                commands.entity(entity).insert(NotShadowCaster);
            }
            continue;
        }
        if want_shadows && has_no_shadow.is_some() {
            commands.entity(entity).remove::<NotShadowCaster>();
        } else if !want_shadows && has_no_shadow.is_none() {
            commands.entity(entity).insert(NotShadowCaster);
        }
    }
    let trans_flag = u32::from(want_trans);
    for mat_h in &cache.shape_materials {
        let Some(mut mat) = materials.get_mut(mat_h) else { continue };
        if mat.extension.translucency != want_trans
            || mat.extension.params.change_frame.z != trans_flag
        {
            mat.extension.translucency = want_trans;
            mat.extension.params.change_frame.z = trans_flag;
        }
    }
}

pub struct GrassPlugin(pub GrassConfig);

impl Plugin for GrassPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "grass.wesl");
        app.add_plugins((MaterialPlugin::<GrassMaterial>::default(), GrassGpuPlugin))
            .insert_resource(self.0)
            .init_resource::<GrassTuning>()
            .init_resource::<GrassCache>()
            .init_resource::<GrassBurn>()
            .init_resource::<GrassBurnActive>();

        // Allocate the single shared GPU `visible_plants` storage buffer and init `GrassGpuState`.
        let burn_handle = app.world().resource::<GrassBurn>().0.clone();
        let visible_buf = {
            let mut buffers = app.world_mut().resource_mut::<Assets<ShaderBuffer>>();
            create_visible_plants_buffer(&mut buffers)
        };
        let mut gpu_state = GrassGpuState::new(visible_buf, burn_handle);
        gpu_state.enabled = self.0.enabled;
        gpu_state.min_size = self.0.generate.min_size;
        gpu_state.density_scale = self.0.generate.density_scale;
        gpu_state.texture_threshold = self.0.generate.texture_threshold;
        gpu_state.fade_start = self.0.fade_start;
        gpu_state.fade_range = self.0.fade_range.max(1.0);
        app.insert_resource(gpu_state);

        app.add_systems(
            Update,
            (
                wind.after(crate::sky::update_sky),
                sync_gpu_scatter_params.after(crate::world::stream).after(wind),
                sync_grass_pbr_toggles.after(grow_owed),
            ),
        )
        .add_systems(
            Update,
            (sync_generation_tuning, grow_owed)
                .chain()
                .after(crate::world::stream)
                .before(crate::fade::fade_cells)
                .before(sync_gpu_scatter_params),
        );
    }
}

/// Waves per minute (GRAS wave period) as an angular speed in rad/s.
fn wave_speed(wave_period: f32) -> f32 {
    std::f32::consts::TAU * wave_period.max(0.0) / 60.0
}

/// How far a vertex with sway weight 1 moves for a wind strength of 0-1.
fn wind_magnitude(strength: f32) -> f32 {
    WIND_MAGNITUDE.0 + (WIND_MAGNITUDE.1 - WIND_MAGNITUDE.0) * strength.clamp(0.0, 1.0)
}

/// Push weather wind, fade distances, and live player camera position to global grass materials
/// (only ~10–40 shared materials total, zero per-cell material duplication).
#[allow(clippy::too_many_arguments)]
fn wind(
    sky: Res<crate::sky::SkyState>,
    config: Res<GrassConfig>,
    tuning: Option<Res<GrassTuning>>,
    burn_active: Option<Res<GrassBurnActive>>,
    mut cache: ResMut<GrassCache>,
    frame: Res<bevy::diagnostic::FrameCount>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    mut materials: ResMut<Assets<GrassMaterial>>,
    mut last_wind_fade: Local<(Vec4, Vec2)>,
    mut last_cam: Local<Option<Vec3>>,
    mut last_burn: Local<bool>,
) {
    let dir = crate::tree::wind_vector(&sky);
    let gt = tuning.as_deref().copied().unwrap_or_default();
    let wind = dir.truncate().extend(wind_magnitude(dir.w) * gt.wind_scale);
    let fade = Vec2::new(
        config.fade_start * gt.fade_start_scale,
        (config.fade_range * gt.fade_range_scale).max(1.0),
    );
    cache.current_wind = wind;
    cache.current_fade = fade;
    let first = !cache.wind_initialized;
    cache.wind_initialized = true;
    let wind_changed = first || *last_wind_fade != (wind, fade);
    if wind_changed {
        *last_wind_fade = (wind, fade);
    }

    let has_burn = burn_active.as_deref().is_some_and(|b| b.0);
    let burn_changed = first || *last_burn != has_burn;
    if burn_changed {
        *last_burn = has_burn;
    }

    let cur_cam = camera.single().ok().map(|t| t.translation());
    let prev_cam = (*last_cam).or(cur_cam);
    let cam_changed = cur_cam != *last_cam || first;
    if let Some(c) = cur_cam {
        *last_cam = Some(c);
    }

    if !wind_changed && !cam_changed && !burn_changed {
        return;
    }

    let cam_v4 = cur_cam.map_or(Vec4::ZERO, |c| c.extend(1.0));
    let prev_cam_v4 = prev_cam.map_or(Vec4::ZERO, |c| c.extend(1.0));
    let burn_flag = u32::from(has_burn);

    for mat_h in cache.shape_materials.iter().chain(cache.far_materials.iter()) {
        let Some(mut m) = materials.get_mut(mat_h) else { continue };
        if wind_changed
            && (m.extension.params.wind != wind || m.extension.params.motion.yz() != fade)
        {
            m.extension.params.previous_wind = m.extension.params.wind;
            m.extension.params.previous_motion = m.extension.params.motion;
            m.extension.params.change_frame.x = frame.0.wrapping_add(1);
            m.extension.params.wind = wind;
            m.extension.params.motion.y = fade.x;
            m.extension.params.motion.z = fade.y;
        }
        m.extension.params.change_frame.y = burn_flag;
        m.extension.params.camera_pos = cam_v4;
        m.extension.params.previous_camera_pos = prev_cam_v4;
    }
}

/// Immediately sync live `GrassTuning` density/spacing changes into `GrassConfig` — with GPU
/// compute scatter, there is no CPU despawn/regrow delay; changes apply on the very next frame!
fn sync_generation_tuning(
    tuning: Option<Res<GrassTuning>>,
    mut config: ResMut<GrassConfig>,
) {
    let Some(t) = tuning else { return };
    let want_density = if t.density_scale.is_finite() {
        t.density_scale.clamp(0.0, 2.0)
    } else {
        1.0
    };
    let want_min_size = if t.min_size.is_finite() {
        t.min_size.clamp(25.0, 160.0)
    } else {
        80.0
    };
    if (config.generate.density_scale - want_density).abs() > 1e-4 {
        config.generate.density_scale = want_density;
    }
    if (config.generate.min_size - want_min_size).abs() > 1e-4 {
        config.generate.min_size = want_min_size;
    }
}

/// Grass was switched on while cells were already loaded: register owed cells into the GPU
/// cell table, nearest to the camera first (fast: ~0.2 ms per cell, no per-plant CPU scatter).
#[allow(clippy::too_many_arguments)]
fn grow_owed(
    mut commands: Commands,
    world: Res<WorldData>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    owed: Query<(Entity, &GrassOwed)>,
    mut grass: GrassCtx,
    mut models: ModelCtx,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    if !grass.config.enabled {
        return;
    }
    let next = if let Ok(cam) = camera.single() {
        let eye = crate::world::bevy_to_game(cam.translation());
        owed.iter().min_by(|(_, a), (_, b)| {
            let d2 = |o: &GrassOwed| {
                let cx = (o.grid.0 as f32 + 0.5) * CELL_SIZE - eye.x;
                let cy = (o.grid.1 as f32 + 0.5) * CELL_SIZE - eye.y;
                cx * cx + cy * cy
            };
            d2(a).total_cmp(&d2(b))
        })
    } else {
        owed.iter().next()
    };
    let Some((cell, &o)) = next else { return };
    commands.entity(cell).remove::<GrassOwed>();
    let Some(land) = load_land(world.lo, world.schema, o.land, LandParts::ALL) else { return };
    let Some(surface) = world.land_surface(o.grid) else { return };
    grass.spawn(&mut commands, cell, &world, o.land, &land, &surface, o.grid, o.water, &mut models, &mut buffers);
}

/// Sync live scatter parameters into [`GrassGpuState`] and toggle global entity visibility
/// when grass is switched off or no exterior grass cells are loaded (e.g. interiors).
#[allow(clippy::too_many_arguments)]
fn sync_gpu_scatter_params(
    config: Res<GrassConfig>,
    tuning: Option<Res<GrassTuning>>,
    burn_active: Option<Res<GrassBurnActive>>,
    cache: Res<GrassCache>,
    mut gpu: ResMut<GrassGpuState>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    mut chunks: Query<&mut Visibility, With<GrassChunk>>,
) {
    let gt = tuning.as_deref().copied().unwrap_or_default();
    let physical = nvf_assets::authored::physical_pbr();
    gpu.enabled = config.enabled;
    gpu.min_size = config.generate.min_size.clamp(25.0, 160.0);
    gpu.density_scale = config.generate.density_scale.clamp(0.0, 2.0);
    gpu.texture_threshold = config.generate.texture_threshold;
    gpu.fade_start = config.fade_start * gt.fade_start_scale;
    gpu.fade_range = (config.fade_range * gt.fade_range_scale).max(1.0);
    gpu.lod_enabled = gt.lod_enabled;
    gpu.lod_distance = gt.lod_distance.clamp(500.0, 10_000.0);
    gpu.distance_thinning = gt.distance_thinning;
    gpu.thin_start = gt.thin_start.clamp(400.0, 12_000.0);
    gpu.thin_strength = gt.thin_strength.clamp(0.0, 0.85);
    gpu.hiz_cull = gt.hiz_cull;
    gpu.has_burn = burn_active.as_deref().is_some_and(|b| b.0);
    gpu.cast_shadows = physical && gt.cast_shadows;
    gpu.wind_cull_pad = cache.current_wind.w.abs() + 24.0;
    if let Ok(cam) = camera.single() {
        gpu.previous_camera_pos = gpu.camera_pos;
        gpu.camera_pos = cam.translation();
    }

    let show = config.enabled && gpu.active_cell_count() > 0;
    let vis = if show { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut chunks {
        v.set_if_neq(vis);
    }
}

impl GrassCtx<'_> {
    /// Index of a grass type in the cache (loading its record on first use).
    fn kind(&mut self, world: &WorldData, grass: u32) -> Option<usize> {
        if let Some(k) = self.cache.by_form.get(&grass) {
            return *k;
        }
        let k = load_grass(world.lo, world.schema, grass).map(|g| {
            self.cache.types.push(g);
            self.cache.types.len() - 1
        });
        if k.is_none() {
            warn!("grass {grass:08X}: no GRAS record");
        }
        self.cache.by_form.insert(grass, k);
        k
    }

    /// Ensure `GRAS` type `kind` has its prototype LOD0/LOD1 meshes, global indirect draw
    /// entities, and `GrassGpuState` type/bucket entries registered once.
    fn ensure_model_registered(
        &mut self,
        commands: &mut Commands,
        kind: usize,
        models: &mut ModelCtx,
    ) -> bool {
        if let Some(&ok) = self.cache.registered_models.get(&kind) {
            return ok;
        }
        let g = self.cache.types[kind].clone();
        let params = GrassParams {
            wind: if self.cache.wind_initialized { self.cache.current_wind } else { Vec4::ZERO },
            motion: Vec4::new(
                wave_speed(g.wave_period),
                if self.cache.wind_initialized { self.cache.current_fade.x } else { self.config.fade_start },
                if self.cache.wind_initialized { self.cache.current_fade.y } else { self.config.fade_range.max(1.0) },
                0.0,
            ),
            light: Vec4::new(self.config.light.0, self.config.light.1, 0.0, 0.0),
            ..default()
        };
        let name = g.edid.clone().unwrap_or_else(|| format!("{:08X}", g.form_id));
        let made = match g.model.as_deref().map(model_path) {
            None => Err("no model".to_string()),
            Some(path) => nvf_assets::guard::guarded(|| load_model(&path, models, params))
                .map_err(|e| format!("{path}: {e}")),
        };
        let model = match made {
            Ok(m) => m,
            Err(e) => {
                warn!("grass {name}: {e}");
                self.cache.registered_models.insert(kind, false);
                return false;
            }
        };

        let physical = nvf_assets::authored::physical_pbr();
        let cast_shadows = physical && self.tuning.as_deref().map_or(true, |t| t.cast_shadows);
        let translucency = self.tuning.as_deref().map_or(true, |t| t.scrub_translucency);
        let visible_buf = self.gpu.visible_plants_buf.clone();
        let burn = self.burn.0.clone();
        let global_aabb = Aabb::from_min_max(Vec3::splat(-1.0e6), Vec3::splat(1.0e6));

        let mut shape_buckets = Vec::with_capacity(model.shapes.len());
        let mut tuft_radius = 4.0f32;
        let mut tuft_height = 6.0f32;

        for shape in model.shapes {
            tuft_radius = tuft_radius.max(shape.max_r);
            tuft_height = tuft_height.max(shape.max_h);

            // Front-to-back LOD0 ring split: near ring spawns first so Bevy's unbatched bin draws
            // close foreground tufts before mid-range tufts, maximizing hardware Early-Z rejection.
            let Some(cam_lod0_near_slot) = self.gpu.alloc_draw_slot(shape.lod0_mesh.id(), shape.lod0_index_count) else {
                break;
            };
            let cam_lod0_mid_slot = self
                .gpu
                .alloc_draw_slot(shape.lod0_mesh.id(), shape.lod0_index_count)
                .unwrap_or(cam_lod0_near_slot);

            let mut shape_params = shape.params;
            shape_params.light.w = if physical { 1.0 } else { 0.0 };
            shape_params.change_frame.z = u32::from(translucency);

            let material = self.materials.add(GrassMaterial {
                base: shape.base_material.clone(),
                extension: GrassSway {
                    translucency,
                    params: shape_params,
                    burn: burn.clone(),
                    plants: visible_buf.clone(),
                },
            });
            self.cache.shape_materials.push(material.clone());

            // Pre-allocate LOD1 camera slot before shadow_slot so LOD1 shadow ownership can never
            // be orphaned if MAX_DRAW_SLOTS fills up mid-registration.
            let lod1_slot_and_mesh = shape.lod1_mesh.and_then(|(lod1_mesh, lod1_idx_count)| {
                self.gpu
                    .alloc_draw_slot(lod1_mesh.id(), lod1_idx_count)
                    .map(|slot| (slot, lod1_mesh, lod1_idx_count))
            });

            // Use LOD1 for Cascade-0 grass shadows when available (3-4x fewer shadow vertices with
            // an identical silhouette); fall back to LOD0 for tiny <=8-tri vanilla NIFs.
            let lod1_casts_shadow = lod1_slot_and_mesh.is_some();
            let shadow_slot = if let Some((_, ref lod1_mesh, lod1_idx_count)) = lod1_slot_and_mesh {
                self.gpu
                    .alloc_draw_slot(lod1_mesh.id(), lod1_idx_count)
                    .unwrap_or(NvfDrawIndexedIndirect::NONE)
            } else {
                self.gpu
                    .alloc_draw_slot(shape.lod0_mesh.id(), shape.lod0_index_count)
                    .unwrap_or(NvfDrawIndexedIndirect::NONE)
            };

            // 1) Near-ring LOD0 entity (drawn first for Early-Z).
            let near_shadow_slot = if lod1_casts_shadow { NvfDrawIndexedIndirect::NONE } else { shadow_slot };
            let mut lod0_near_ent = commands.spawn((
                Mesh3d(shape.lod0_mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::IDENTITY,
                global_aabb,
                NoFrustumCulling,
                NoAutomaticBatching,
                NvfDrawIndexedIndirect {
                    camera_slot: cam_lod0_near_slot,
                    shadow_slot: near_shadow_slot,
                },
                GrassChunk { casts_shadow: !lod1_casts_shadow && near_shadow_slot != NvfDrawIndexedIndirect::NONE },
            ));
            if lod1_casts_shadow || !cast_shadows {
                lod0_near_ent.insert(NotShadowCaster);
            }

            // 2) Mid-ring LOD0 entity (drawn after near-ring).
            if cam_lod0_mid_slot != cam_lod0_near_slot {
                commands.spawn((
                    Mesh3d(shape.lod0_mesh),
                    MeshMaterial3d(material.clone()),
                    Transform::IDENTITY,
                    global_aabb,
                    NoFrustumCulling,
                    NoAutomaticBatching,
                    NotShadowCaster,
                    NvfDrawIndexedIndirect {
                        camera_slot: cam_lod0_mid_slot,
                        shadow_slot: NvfDrawIndexedIndirect::NONE,
                    },
                    GrassChunk { casts_shadow: false },
                ));
            }

            // 3) Automatic distance LOD1 verbatim-decimated entity (also casts Cascade-0 shadows).
            let (cam_lod1_slot, has_lod1) = if let Some((slot, lod1_mesh, _)) = lod1_slot_and_mesh {
                let mut lod1_ent = commands.spawn((
                    Mesh3d(lod1_mesh),
                    MeshMaterial3d(material),
                    Transform::IDENTITY,
                    global_aabb,
                    NoFrustumCulling,
                    NoAutomaticBatching,
                    NvfDrawIndexedIndirect {
                        camera_slot: slot,
                        shadow_slot,
                    },
                    GrassChunk { casts_shadow: shadow_slot != NvfDrawIndexedIndirect::NONE },
                ));
                if !cast_shadows || shadow_slot == NvfDrawIndexedIndirect::NONE {
                    lod1_ent.insert(NotShadowCaster);
                }
                (slot, 1u32)
            } else {
                (cam_lod0_mid_slot, 0u32)
            };

            // 4) Ultra-lightweight far LOD2 entity (6-20 tris, translucency/SSS disabled for
            //    fast far fragment shading on distant hillsides).
            let (cam_lod2_slot, has_lod2) = if let Some((lod2_mesh, lod2_idx_count)) = shape.lod2_mesh {
                if let Some(slot) = self.gpu.alloc_draw_slot(lod2_mesh.id(), lod2_idx_count) {
                    let mut far_params = shape_params;
                    far_params.change_frame.z = 0;
                    let far_mat = self.materials.add(GrassMaterial {
                        base: shape.base_material,
                        extension: GrassSway {
                            translucency: false,
                            params: far_params,
                            burn: burn.clone(),
                            plants: visible_buf.clone(),
                        },
                    });
                    self.cache.far_materials.push(far_mat.clone());
                    commands.spawn((
                        Mesh3d(lod2_mesh),
                        MeshMaterial3d(far_mat),
                        Transform::IDENTITY,
                        global_aabb,
                        NoFrustumCulling,
                        NoAutomaticBatching,
                        NotShadowCaster,
                        NvfDrawIndexedIndirect {
                            camera_slot: slot,
                            shadow_slot: NvfDrawIndexedIndirect::NONE,
                        },
                        GrassChunk { casts_shadow: false },
                    ));
                    (slot, 1u32)
                } else {
                    (cam_lod1_slot, 0u32)
                }
            } else {
                (cam_lod1_slot, 0u32)
            };

            shape_buckets.push(GpuGrassBucket {
                cam_lod0_near_slot,
                cam_lod0_mid_slot,
                cam_lod1_slot,
                cam_lod2_slot,
                shadow_slot,
                flags: has_lod1 | (has_lod2 << 1),
                _pad0: 0,
                _pad1: 0,
            });
        }

        if shape_buckets.is_empty() {
            self.cache.registered_models.insert(kind, false);
            return false;
        }

        self.gpu.register_type(kind, &g, &shape_buckets, tuft_radius, tuft_height);
        self.cache.registered_models.insert(kind, true);
        true
    }

    /// Register one exterior cell's terrain & coverage for GPU compute grass scatter.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &mut self,
        commands: &mut Commands,
        cell: Entity,
        world: &WorldData,
        land_id: u32,
        land: &Land,
        surface: &Surface,
        grid: (i32, i32),
        water: Option<f32>,
        models: &mut ModelCtx,
        _buffers: &mut Assets<ShaderBuffer>,
    ) {
        commands.entity(cell).insert(GrassSource { land: land_id, grid, water });
        if !self.config.enabled {
            commands.entity(cell).insert(GrassOwed { land: land_id, grid, water });
            return;
        }
        let t0 = std::time::Instant::now();
        let Some(seed) = self.seed(commands, world, land, models) else { return };
        let grown = seed.grow(land, surface, grid, water);
        self.take_in(commands, cell, grid, grown);
        self.cache.build_ms += t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Resolve the cell's landscape textures → `GRAS` types, register any new NIF models once
    /// on the main thread, and return a lightweight owned `GrassSeed` for the read pool.
    fn seed(
        &mut self,
        commands: &mut Commands,
        world: &WorldData,
        land: &Land,
        models: &mut ModelCtx,
    ) -> Option<GrassSeed> {
        let max_types = self.config.generate.max_types_per_texture;
        let mut texture_types: HashMap<u32, Vec<usize>> = HashMap::new();
        for t in land.layers.iter().filter_map(|l| l.texture) {
            if !self.cache.texture_types.contains_key(&t) {
                let kinds: Vec<usize> = texture_grasses(world.lo, world.schema, t)
                    .into_iter()
                    .filter_map(|g| self.kind(world, g))
                    .take(max_types)
                    .collect();
                self.cache.texture_types.insert(t, kinds);
            }
            texture_types.insert(t, self.cache.texture_types[&t].clone());
        }
        let kinds: HashSet<usize> = texture_types.values().flatten().copied().collect();
        if kinds.is_empty() {
            return None;
        }
        let mut active_kinds = HashSet::new();
        for k in kinds {
            if self.ensure_model_registered(commands, k, models) {
                active_kinds.insert(k);
            }
        }
        if active_kinds.is_empty() {
            return None;
        }
        Some(GrassSeed {
            types: self.cache.types.clone(),
            texture_types,
            active_kinds,
            texture_threshold: self.config.generate.texture_threshold,
            patches: self.fires.is_some(),
        })
    }

    /// Take in a prepared cell's GPU height/coverage grids and grass-fire fuel patches.
    fn take_in(&mut self, commands: &mut Commands, cell: Entity, grid: (i32, i32), grown: Grown) {
        if let Some(fires) = self.fires.as_deref_mut().filter(|_| !grown.patches.is_empty()) {
            fires.fires.add_fuel(grid, grown.patches);
        }
        let Some(prepared) = grown.prepared else { return };
        commands.entity(cell).insert(GrassGpuCellMarker);
        self.gpu.upsert_cell(cell, prepared);
    }

    /// Asynchronous cell grass preparation on the read pool (surface + coverage packing only;
    /// zero per-plant CPU scatter).
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &mut self,
        commands: &mut Commands,
        cell: Entity,
        world: &WorldData,
        land_id: u32,
        land: Land,
        surface: Surface,
        grid: (i32, i32),
        water: Option<f32>,
        models: &mut ModelCtx,
        _buffers: &mut Assets<ShaderBuffer>,
    ) -> Option<GrassGrowth> {
        commands.entity(cell).insert(GrassSource { land: land_id, grid, water });
        if !self.config.enabled {
            commands.entity(cell).insert(GrassOwed { land: land_id, grid, water });
            return None;
        }
        let t0 = std::time::Instant::now();
        let seed = self.seed(commands, world, &land, models);
        self.cache.build_ms += t0.elapsed().as_secs_f64() * 1000.0;
        let seed = seed?;
        let task = nvf_assets::read_pool::read_pool()
            .spawn(async move { seed.grow(&land, &surface, grid, water) });
        Some(GrassGrowth { task, grid })
    }

    /// Finish taking in the cell's prepared GPU grass payload.
    pub fn finish(
        &mut self,
        commands: &mut Commands,
        cell: Entity,
        grid: (i32, i32),
        grown: Grown,
        _models: &mut ModelCtx,
        _buffers: &mut Assets<ShaderBuffer>,
    ) {
        let t0 = std::time::Instant::now();
        self.take_in(commands, cell, grid, grown);
        self.cache.build_ms += t0.elapsed().as_secs_f64() * 1000.0;
    }
}

struct GrassSeed {
    types: Vec<Grass>,
    texture_types: HashMap<u32, Vec<usize>>,
    active_kinds: HashSet<usize>,
    texture_threshold: f32,
    patches: bool,
}

pub struct Grown {
    patches: HashMap<nvf_play::grass_fire::Key, f32>,
    prepared: Option<PreparedCellGrass>,
}

/// A cell's GPU grass grids being prepared on a read thread ([`GrassCtx::begin`]).
pub struct GrassGrowth {
    task: Task<Grown>,
    pub grid: (i32, i32),
}

impl std::fmt::Debug for GrassGrowth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GrassGrowth({}, {})", self.grid.0, self.grid.1)
    }
}

impl GrassGrowth {
    pub fn ready(&mut self) -> Option<Grown> {
        check_ready(&mut self.task)
    }
}

impl GrassSeed {
    /// Pack the cell's 65×65 height/normal grid, per-(texture, grass_type) 4×17×17 coverage
    /// grids, and lightweight 64-unit grass-fire fuel map on a background read thread.
    fn grow(&self, land: &Land, surface: &Surface, grid: (i32, i32), water: Option<f32>) -> Grown {
        let cover = Coverage::new(land);
        let pairs_meta: Vec<(u32, usize)> = cover
            .textures()
            .into_iter()
            .flat_map(|t| self.texture_types.get(&t).into_iter().flatten().map(move |&k| (t, k)))
            .filter(|&(_, k)| {
                self.active_kinds.contains(&k)
                    && self.types.get(k).is_some_and(|g| g.density > 0)
            })
            .collect();

        if pairs_meta.is_empty() {
            return Grown { patches: HashMap::new(), prepared: None };
        }

        let heights = pack_cell_surface(land, surface);
        let mut cov_by_tex: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut pairs = Vec::with_capacity(pairs_meta.len());
        for &(tex, kind) in &pairs_meta {
            let words = cov_by_tex
                .entry(tex)
                .or_insert_with(|| pack_pair_coverage(&cover, tex))
                .clone();
            pairs.push((tex, kind, words));
        }

        // Fast 64-unit fuel patch scan for `GrassFires` (no per-tuft CPU scattering).
        let mut patches = HashMap::new();
        if self.patches {
            let origin_x = grid.0 as f32 * CELL_SIZE;
            let origin_y = grid.1 as f32 * CELL_SIZE;
            const PATCH: f32 = 64.0;
            let steps = (CELL_SIZE / PATCH) as usize;
            for py in 0..steps {
                let ly = (py as f32 + 0.5) * PATCH;
                for px in 0..steps {
                    let lx = (px as f32 + 0.5) * PATCH;
                    let mut has_grass = false;
                    let mut z_val = 0.0f32;
                    for &(tex, kind) in &pairs_meta {
                        if cover.at(tex, lx, ly) <= self.texture_threshold {
                            continue;
                        }
                        let g = &self.types[kind];
                        let z = surface.height_at_clamped(lx, ly);
                        if !g.water_rule.allows(z, g.water_distance as f32, water) {
                            continue;
                        }
                        let n = surface.normal_at(lx, ly).unwrap_or_else(|| normal_at(land, lx, ly));
                        let slope = n[2].clamp(-1.0, 1.0).acos().to_degrees();
                        if slope >= g.min_slope as f32 && slope <= g.max_slope as f32 {
                            has_grass = true;
                            z_val = z;
                            break;
                        }
                    }
                    if has_grass {
                        let key = nvf_play::grass_fire::key(origin_x + lx, origin_y + ly);
                        patches.entry(key).and_modify(|e: &mut f32| *e = e.min(z_val)).or_insert(z_val);
                    }
                }
            }
        }

        Grown {
            patches,
            prepared: Some(PreparedCellGrass { grid, water, heights, pairs }),
        }
    }
}

/// A stored colour value (display space) as a linear one.
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Archive path of a GRAS model: `meshes\...`, lower case.
fn model_path(model: &str) -> String {
    let m = model.trim().replace('/', "\\").to_ascii_lowercase();
    let m = m.trim_start_matches('\\');
    if m.starts_with("meshes\\") {
        m.to_string()
    } else {
        format!("meshes\\{m}")
    }
}

fn affine(t: &fnv_nif::scene::Transform) -> Affine3A {
    let m = Mat3::from_cols_array(&t.rotation).transpose();
    Affine3A::from_mat3_translation(m * t.scale, Vec3::from_array(t.translation))
}

/// Build an indexed Bevy `Mesh` carrying the 5 vertex attributes expected by `GrassSway`
/// (`POSITION`, `NORMAL`, `UV_0`, `UV_1`, `COLOR`) so Bevy sets all PBR shader defs while
/// `GrassSway::specialize` binds real indexed hardware vertex/index buffers.
fn build_grass_mesh(
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
) -> Mesh {
    let n = positions.len();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; n]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32, 0.0]; n]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Automatically generate a lightweight distance LOD1 mesh from any multi-component grass
/// NIF shape by keeping a UV-tile- and spatially-stratified subset of its **real authored
/// components verbatim** (exact original UVs, blade curvature, vertex colors, and sway)
/// tuned to match LOD0 nearly 1:1 in silhouette, color, and coverage at 3–4× fewer triangles:
/// - Anchors the 2 tallest components so upper silhouette height never drops.
/// - Preserves per-UV-atlas-region area proportions (4×4 UV buckets) so mixed-species NIFs
///   keep their exact balance of leaves, dark stalks, and flowers without color shift.
/// - Stratifies each UV bucket over a 4×4 (narrow) or 5×5 (wide, `r > 40`) spatial grid,
///   scoring components by triangle-efficiency × height prominence (`target = (tris/3).clamp(16, 96)`).
/// - Applies adaptive gentle horizontal widening (`1.12–1.38×`, derived from kept surface-area
///   fraction) around each component's own centroid so projected coverage holds near LOD0.
fn build_lod_card_mesh(
    positions: &[Vec3],
    uvs: &[[f32; 2]],
    colors: &[[f32; 4]],
    indices: &[u32],
) -> Option<(Mesh, u32)> {
    build_lod_mesh_tiered(positions, uvs, colors, indices, 3, 16, 96, 2, (1.12, 1.38))
}

/// Ultra-lightweight far LOD2 verbatim silhouette card (6-20 tris, >=4x reduction) for distant
/// grass past `max(lod1 * 2.2, lod1 + 1800u)`.
fn build_lod2_card_mesh(
    positions: &[Vec3],
    uvs: &[[f32; 2]],
    colors: &[[f32; 4]],
    indices: &[u32],
) -> Option<(Mesh, u32)> {
    if indices.len() / 3 < 24 {
        return None;
    }
    build_lod_mesh_tiered(positions, uvs, colors, indices, 10, 6, 20, 4, (1.25, 1.55))
}

#[allow(clippy::too_many_arguments)]
fn build_lod_mesh_tiered(
    positions: &[Vec3],
    uvs: &[[f32; 2]],
    colors: &[[f32; 4]],
    indices: &[u32],
    tri_div: usize,
    min_target_tris: usize,
    max_target_tris: usize,
    min_reduction: usize,
    widen_range: (f32, f32),
) -> Option<(Mesh, u32)> {
    let tri_count = indices.len() / 3;
    if tri_count <= 8 || positions.is_empty() {
        return None;
    }

    // Union-find connected components over vertices sharing triangles.
    let n = positions.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let ra = find(&mut parent, a);
        let rb = find(&mut parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
        let rc = find(&mut parent, c);
        let ra2 = find(&mut parent, a);
        if ra2 != rc {
            parent[rc] = ra2;
        }
    }

    struct Comp {
        tris: Vec<[u32; 3]>,
        verts: Vec<usize>,
        area: f32,
        center_xy: Vec2,
        z_max: f32,
        tile: usize,
        eff: f32,
    }
    let mut comp_map: HashMap<usize, Comp> = HashMap::new();
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let root = find(&mut parent, a);
        let area = 0.5 * (positions[b] - positions[a]).cross(positions[c] - positions[a]).length();
        let entry = comp_map.entry(root).or_insert_with(|| Comp {
            tris: Vec::new(),
            verts: Vec::new(),
            area: 0.0,
            center_xy: Vec2::ZERO,
            z_max: f32::MIN,
            tile: 0,
            eff: 0.0,
        });
        entry.area += area;
        entry.tris.push([tri[0], tri[1], tri[2]]);
        entry.verts.push(a);
        entry.verts.push(b);
        entry.verts.push(c);
    }

    if comp_map.len() < 4 {
        return None;
    }

    let mut max_r_all = 0.0f32;
    let (mut x_min_all, mut x_max_all) = (f32::MAX, f32::MIN);
    let (mut y_min_all, mut y_max_all) = (f32::MAX, f32::MIN);
    let (mut z_min_all, mut z_max_all) = (f32::MAX, f32::MIN);
    for &p in positions {
        max_r_all = max_r_all.max(Vec2::new(p.x, p.y).length());
        x_min_all = x_min_all.min(p.x);
        x_max_all = x_max_all.max(p.x);
        y_min_all = y_min_all.min(p.y);
        y_max_all = y_max_all.max(p.y);
        z_min_all = z_min_all.min(p.z);
        z_max_all = z_max_all.max(p.z);
    }
    let max_h = (z_max_all - z_min_all).max(1.0);
    let x_span = (x_max_all - x_min_all).max(1.0);
    let y_span = (y_max_all - y_min_all).max(1.0);

    let mut comps: Vec<Comp> = comp_map.into_values().collect();
    let mut total_area = 0.0f32;
    for c in &mut comps {
        c.verts.sort_unstable();
        c.verts.dedup();
        let (mut z_min, mut z_max) = (f32::MAX, f32::MIN);
        let mut xy_sum = Vec2::ZERO;
        let mut uv_sum = Vec2::ZERO;
        for &vi in &c.verts {
            let p = positions[vi];
            z_min = z_min.min(p.z);
            z_max = z_max.max(p.z);
            xy_sum += Vec2::new(p.x, p.y);
            uv_sum += Vec2::new(uvs[vi][0], uvs[vi][1]);
        }
        let inv_n = 1.0 / (c.verts.len().max(1) as f32);
        c.center_xy = xy_sum * inv_n;
        c.z_max = z_max;
        let uv_avg = uv_sum * inv_n;
        let bu = (uv_avg.x * 4.0).floor().clamp(0.0, 3.0) as usize;
        let bv = (uv_avg.y * 4.0).floor().clamp(0.0, 3.0) as usize;
        c.tile = bv * 4 + bu;
        let h_span = (z_max - z_min).max(0.0);
        // Triangle-efficiency × height prominence so tall slender stalks compete fairly
        // against wide low leaves and high-tri branches don't starve the tuft.
        c.eff = (c.area / (c.tris.len().max(1) as f32).sqrt()) * (0.35 + h_span / max_h);
        total_area += c.area;
    }

    let target_tris = (tri_count / tri_div).clamp(min_target_tris, max_target_tris);
    let grid: usize = if max_r_all > 40.0 { 5 } else { 4 };
    let grid_cell = |xy: Vec2| -> usize {
        let gx = (((xy.x - x_min_all) / x_span) * grid as f32)
            .floor()
            .clamp(0.0, (grid - 1) as f32) as usize;
        let gy = (((xy.y - y_min_all) / y_span) * grid as f32)
            .floor()
            .clamp(0.0, (grid - 1) as f32) as usize;
        gy * grid + gx
    };

    let mut chosen_flag = vec![false; comps.len()];
    let mut chosen: Vec<usize> = Vec::new();
    let mut kept_tris = 0usize;
    let mut kept_area = 0.0f32;

    // Step 1: Anchor the top 2 tallest components so upper silhouette height matches LOD0.
    let mut by_height: Vec<usize> = (0..comps.len()).collect();
    by_height.sort_by(|&a, &b| comps[b].z_max.total_cmp(&comps[a].z_max));
    for ci in by_height.into_iter().take(2) {
        if kept_tris + comps[ci].tris.len() <= target_tris + 6 {
            chosen_flag[ci] = true;
            chosen.push(ci);
            kept_tris += comps[ci].tris.len();
            kept_area += comps[ci].area;
        }
    }

    // Step 2: Per-UV-tile proportional spatially-stratified selection (preserves color & species mix).
    let mut by_tile: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut tile_area: HashMap<usize, f32> = HashMap::new();
    for (ci, c) in comps.iter().enumerate() {
        by_tile.entry(c.tile).or_default().push(ci);
        *tile_area.entry(c.tile).or_insert(0.0) += c.area;
    }
    let mut tile_order: Vec<usize> = by_tile.keys().copied().collect();
    tile_order.sort_by(|a, b| tile_area[b].total_cmp(&tile_area[a]));

    let mut cell_taken = vec![false; grid * grid];
    for tile in tile_order {
        let share = tile_area[&tile] / total_area.max(1e-6);
        let quota = ((target_tris as f32 * share).round() as usize).max(2);
        let mut tile_comps = by_tile.remove(&tile).unwrap_or_default();
        tile_comps.sort_by(|&a, &b| comps[b].eff.total_cmp(&comps[a].eff));

        cell_taken.fill(false);
        let mut tile_tris = 0usize;
        for &ci in &chosen {
            if comps[ci].tile == tile {
                cell_taken[grid_cell(comps[ci].center_xy)] = true;
                tile_tris += comps[ci].tris.len();
            }
        }
        // Spatial stratified pass within this UV tile.
        for &ci in &tile_comps {
            if tile_tris >= quota || kept_tris >= target_tris {
                break;
            }
            if chosen_flag[ci] {
                continue;
            }
            let cell = grid_cell(comps[ci].center_xy);
            if !cell_taken[cell] {
                cell_taken[cell] = true;
                chosen_flag[ci] = true;
                chosen.push(ci);
                tile_tris += comps[ci].tris.len();
                kept_tris += comps[ci].tris.len();
                kept_area += comps[ci].area;
            }
        }
        // Top-up pass within this UV tile.
        for &ci in &tile_comps {
            if tile_tris >= quota || kept_tris >= target_tris {
                break;
            }
            if !chosen_flag[ci] {
                chosen_flag[ci] = true;
                chosen.push(ci);
                tile_tris += comps[ci].tris.len();
                kept_tris += comps[ci].tris.len();
                kept_area += comps[ci].area;
            }
        }
    }

    // Step 3: Global efficiency top-up if rounding left budget unused.
    if kept_tris < target_tris {
        let mut by_eff: Vec<usize> = (0..comps.len()).collect();
        by_eff.sort_by(|&a, &b| comps[b].eff.total_cmp(&comps[a].eff));
        for ci in by_eff {
            if kept_tris >= target_tris {
                break;
            }
            if !chosen_flag[ci] {
                chosen_flag[ci] = true;
                chosen.push(ci);
                kept_tris += comps[ci].tris.len();
                kept_area += comps[ci].area;
            }
        }
    }

    // Skip LOD if decimation does not achieve the requested triangle reduction.
    if kept_tris == 0 || kept_tris * min_reduction >= tri_count {
        return None;
    }

    // Adaptive gentle horizontal widening around each component's centroid to compensate
    // for removed blades without bloating the silhouette.
    let area_frac = (kept_area / total_area.max(1e-6)).max(0.20);
    let horiz_widen = (1.0 / area_frac).powf(0.35).clamp(widen_range.0, widen_range.1);

    let mut out_pos: Vec<[f32; 3]> = Vec::new();
    let mut out_uv: Vec<[f32; 2]> = Vec::new();
    let mut out_col: Vec<[f32; 4]> = Vec::new();
    let mut out_idx: Vec<u32> = Vec::with_capacity(kept_tris * 3);
    let mut vert_remap: HashMap<u32, u32> = HashMap::new();

    for ci in chosen {
        let c = &comps[ci];
        let cx = c.center_xy.x;
        let cy = c.center_xy.y;
        vert_remap.clear();
        for &tri in &c.tris {
            for old_i in tri {
                let new_i = *vert_remap.entry(old_i).or_insert_with(|| {
                    let idx = out_pos.len() as u32;
                    let p = positions[old_i as usize];
                    out_pos.push([
                        cx + (p.x - cx) * horiz_widen,
                        cy + (p.y - cy) * horiz_widen,
                        p.z,
                    ]);
                    out_uv.push(uvs[old_i as usize]);
                    out_col.push(colors[old_i as usize]);
                    idx
                });
                out_idx.push(new_i);
            }
        }
    }

    if out_idx.is_empty() || out_idx.len() >= indices.len() {
        return None;
    }
    let idx_count = out_idx.len() as u32;
    Some((build_grass_mesh(out_pos, out_uv, out_col, out_idx), idx_count))
}

/// Parse a `GRAS` NIF into real indexed LOD0 + automatic LOD1 prototype Bevy meshes.
fn load_model(path: &str, models: &mut ModelCtx, params: GrassParams) -> Result<LoadedGrassModel, String> {
    let bytes = models.data.read(path).ok_or("not in any archive")?;
    let schema = models.data.schema.clone();
    let file = NifFile::parse(&bytes, Some(&schema)).map_err(|e| e.to_string())?;
    let dec = Decoded::new(&file, &bytes, &schema);
    let objects = scene_objects(&file, &dec);
    let by_block: HashMap<usize, &SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    let mut shapes = Vec::new();
    for o in objects.iter().filter(|o| !o.is_node) {
        let mut chain: Vec<&SceneObject> = vec![o];
        while let Some(&p) = chain.last().and_then(|c| c.parent).and_then(|p| by_block.get(&p)) {
            if chain.len() > 64 {
                break;
            }
            chain.push(p);
        }
        let block = |b: usize| dec.blocks[b].as_ref().ok();
        if chain.iter().any(|c| block(c.block).and_then(|s| s.int("flags")).unwrap_or(0) & 1 != 0) {
            continue;
        }
        let to_model = chain.iter().fold(Affine3A::IDENTITY, |t, c| affine(&c.transform) * t);
        let Some(data) = block(o.block).and_then(|s| s.block_ref("data")).and_then(|r| dec.get(r)) else { continue };
        let md = mesh_data(data);
        let n = md.positions.len();
        if n == 0 || md.triangles.is_empty() {
            continue;
        }
        let (mut texture, mut cutoff) = (None, None);
        for c in &chain {
            for &r in block(c.block).and_then(|s| s.refs("properties")).unwrap_or_default() {
                let Some(s) = dec.get(r) else { continue };
                match file.blocks[r as usize].type_name.as_str() {
                    "NiAlphaProperty" if cutoff.is_none() => {
                        let (flags, threshold) = (s.int("flags").unwrap_or(0), s.int("threshold").unwrap_or(128));
                        let strict = (flags >> 10) & 7 == 4;
                        cutoff = (flags & 0x200 != 0).then_some((threshold as f32 + if strict { 0.5 } else { 0.0 }) / 255.0);
                    }
                    _ if texture.is_none() && dec.is_a(r as usize, "BSShaderProperty") => {
                        texture = s.text("file_name").map(str::to_string).filter(|t| !t.trim().is_empty());
                    }
                    _ => {}
                }
            }
        }
        let alpha_cutoff = cutoff.unwrap_or(0.5);
        let image = texture.as_deref().and_then(|t| {
            models.textures.get_grass(
                t,
                true,
                alpha_cutoff,
                &models.data,
                &mut models.images,
                models.formats.as_deref(),
            )
        });
        if image.is_none() {
            warn!("{path}: grass texture {texture:?} not loaded");
        }
        let clean = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 };
        let colors: Vec<[f32; 4]> = if md.colors.len() == n {
            md.colors
                .iter()
                .map(|c| [srgb_to_linear(clean(c[0])), srgb_to_linear(clean(c[1])), srgb_to_linear(clean(c[2])), clean(c[3])])
                .collect()
        } else {
            vec![[1.0, 1.0, 1.0, 0.0]; n]
        };

        let uvs = md.uv_sets.first().filter(|u| u.len() == n).cloned().unwrap_or_else(|| vec![[0.0, 0.0]; n]);
        let positions: Vec<Vec3> = md.positions.iter().map(|p| to_model.transform_point3(Vec3::from_array(*p))).collect();
        let indices: Vec<u32> = md.triangles.iter().filter(|t| t.iter().all(|&i| (i as usize) < n)).flatten().copied().collect();
        if indices.is_empty() {
            continue;
        }
        let max_height = positions.iter().fold(0.0f32, |m, p| m.max(p.z)).max(6.0);
        let max_r = positions.iter().fold(0.0f32, |m, p| m.max(Vec2::new(p.x, p.y).length())).max(4.0);

        let lod1_raw = build_lod_card_mesh(&positions, &uvs, &colors, &indices);
        let lod1_idx_count = lod1_raw.as_ref().map(|(_, cnt)| *cnt);
        let lod1_mesh = lod1_raw.map(|(m, cnt)| (models.meshes.add(m), cnt));
        let lod2_mesh = build_lod2_card_mesh(&positions, &uvs, &colors, &indices)
            .filter(|(_, cnt)| lod1_idx_count.is_none_or(|c1| *cnt < c1))
            .map(|(m, cnt)| (models.meshes.add(m), cnt));

        let lod0_index_count = indices.len() as u32;
        let lod0_pos: Vec<[f32; 3]> = positions.iter().map(|p| p.to_array()).collect();
        let lod0_mesh = models.meshes.add(build_grass_mesh(lod0_pos, uvs, colors, indices));

        let mut shape_params = params;
        shape_params.motion.w = max_height;
        shape_params.light.z = max_r;

        let base_material = StandardMaterial {
            base_color: if image.is_some() { Color::WHITE } else { Color::srgb(0.55, 0.5, 0.3) },
            base_color_texture: image,
            alpha_mode: AlphaMode::Mask(alpha_cutoff),
            cull_mode: None,
            double_sided: false,
            perceptual_roughness: 1.0,
            reflectance: 0.0,
            ..default()
        };
        shapes.push(LoadedGrassShape {
            lod0_mesh,
            lod0_index_count,
            lod1_mesh,
            lod2_mesh,
            base_material,
            params: shape_params,
            max_r,
            max_h: max_height,
        });
    }
    if shapes.is_empty() {
        return Err("no shapes".into());
    }
    Ok(LoadedGrassModel { shapes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_paths() {
        assert_eq!(model_path("Landscape\\Grass\\GrassWasteland05.NIF"), "meshes\\landscape\\grass\\grasswasteland05.nif");
        assert_eq!(model_path("meshes/landscape/grass/a.nif"), "meshes\\landscape\\grass\\a.nif");
    }

    #[test]
    fn wave_and_wind() {
        assert!((wave_speed(60.0) - std::f32::consts::TAU).abs() < 1e-5);
        assert_eq!(wave_speed(-3.0), 0.0);
        assert_eq!(wind_magnitude(0.0), 5.0);
        assert_eq!(wind_magnitude(1.0), 125.0);
        assert_eq!(wind_magnitude(7.0), 125.0);
    }

    #[test]
    fn automatic_lod_generator_decimates_high_poly_blades_and_cards() {
        // 1) Tiny 2-quad (4-tri) card stays LOD0-only (None).
        let tiny_pos = vec![
            Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 20.0), Vec3::new(-5.0, 0.0, 20.0),
            Vec3::new(0.0, -5.0, 0.0), Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 5.0, 20.0), Vec3::new(0.0, -5.0, 20.0),
        ];
        let tiny_uv = vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let tiny_col = vec![[1.0, 1.0, 1.0, 0.5]; 8];
        let tiny_idx = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        assert!(build_lod_card_mesh(&tiny_pos, &tiny_uv, &tiny_col, &tiny_idx).is_none());

        // 2) High-poly 3D blade mesh (20 blades × 6 tris = 120 tris, with rotated horizontal UVs)
        //    keeps verbatim real blades (~24 tris = 72 indices) with zero UV distortion.
        let mut pos = Vec::new();
        let mut uv = Vec::new();
        let mut col = Vec::new();
        let mut idx = Vec::new();
        for b in 0..20 {
            let ang = (b as f32 / 20.0) * std::f32::consts::TAU;
            let cx = ang.cos() * 12.0;
            let cy = ang.sin() * 12.0;
            let base = pos.len() as u32;
            for seg in 0..4 {
                let z = seg as f32 * 8.0;
                let u_along = 0.2 + 0.15 * (seg as f32 / 3.0); // rotated 90 deg in UV space
                let sway = seg as f32 / 3.0;
                pos.push(Vec3::new(cx - 1.0, cy, z));
                pos.push(Vec3::new(cx + 1.0, cy, z));
                uv.push([u_along, 0.76]);
                uv.push([u_along, 0.79]);
                col.push([0.8, 0.9, 0.7, sway]);
                col.push([0.8, 0.9, 0.7, sway]);
            }
            for seg in 0..3u32 {
                let r = base + seg * 2;
                idx.extend_from_slice(&[r, r + 1, r + 3, r, r + 3, r + 2]);
            }
        }
        let (lod_mesh, lod_indices) = build_lod_card_mesh(&pos, &uv, &col, &idx).expect("high-poly blades generate LOD1");
        assert!(lod_indices >= 72 && lod_indices <= 162, "expected ~40 tris (120 indices, ~3x reduction), got {lod_indices}");
        if let Some(bevy::mesh::VertexAttributeValues::Float32x2(lod_uvs)) = lod_mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            assert!(lod_uvs.iter().all(|u| uv.contains(u)), "every LOD1 UV must be verbatim from LOD0");
        } else {
            panic!("LOD1 mesh missing UV_0");
        }

        // 3) Wide multi-tuft carpet (100 quads = 200 tris across [-60..60]^2, max_r > 40)
        //    stratifies onto the 5x5 spatial grid with verbatim quads (~66 tris = ~198 indices).
        let (mut cpos, mut cuv, mut ccol, mut cidx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for gy in 0..10 {
            for gx in 0..10 {
                let cx = -60.0 + gx as f32 * 13.0;
                let cy = -60.0 + gy as f32 * 13.0;
                let base = cpos.len() as u32;
                cpos.extend_from_slice(&[
                    Vec3::new(cx - 5.0, cy, 0.0),
                    Vec3::new(cx + 5.0, cy, 0.0),
                    Vec3::new(cx + 5.0, cy, 18.0),
                    Vec3::new(cx - 5.0, cy, 18.0),
                ]);
                cuv.extend_from_slice(&[[0.0, 1.0], [0.2, 1.0], [0.2, 0.8], [0.0, 0.8]]);
                ccol.extend_from_slice(&[[0.7, 0.8, 0.6, 0.0], [0.7, 0.8, 0.6, 0.0], [0.7, 0.8, 0.6, 0.3], [0.7, 0.8, 0.6, 0.3]]);
                cidx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        let (_, carpet_lod_indices) = build_lod_card_mesh(&cpos, &cuv, &ccol, &cidx).expect("wide carpet generates spatial LOD1");
        assert!(carpet_lod_indices >= 150 && carpet_lod_indices <= 222, "expected ~66 tris (~198 indices), got {carpet_lod_indices}");

        // 4) Far LOD2 card achieves >=4x reduction with verbatim UVs and strictly fewer tris than LOD1.
        let (lod2_mesh, lod2_indices) = build_lod2_card_mesh(&cpos, &cuv, &ccol, &cidx).expect("wide carpet generates LOD2");
        assert!(lod2_indices < carpet_lod_indices && lod2_indices <= 66, "LOD2 should be <=22 tris (got {lod2_indices} indices)");
        if let Some(bevy::mesh::VertexAttributeValues::Float32x2(lod2_uvs)) = lod2_mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            assert!(lod2_uvs.iter().all(|u| cuv.contains(u)), "every LOD2 UV must be verbatim from LOD0");
        } else {
            panic!("LOD2 mesh missing UV_0");
        }
    }

    #[test]
    fn live_tuning_updates_config_immediately_without_despawn() {
        let mut app = App::new();
        app.insert_resource(GrassConfig {
            enabled: true,
            fade_start: 7000.0,
            fade_range: 1000.0,
            light: (1.0, 1.0),
            generate: GrassSettings::default(),
        });
        app.init_resource::<GrassTuning>();
        app.add_systems(Update, sync_generation_tuning);

        let chunk = app.world_mut().spawn(GrassChunk::test_stub()).id();
        {
            let mut t = app.world_mut().resource_mut::<GrassTuning>();
            t.density_scale = 1.75;
            t.min_size = 45.0;
        }
        app.update();
        let cfg = app.world().resource::<GrassConfig>();
        assert!((cfg.generate.density_scale - 1.75).abs() < 1e-4);
        assert!((cfg.generate.min_size - 45.0).abs() < 1e-4);
        assert!(app.world().get_entity(chunk).is_ok(), "global indirect chunk stays alive");
    }
}
