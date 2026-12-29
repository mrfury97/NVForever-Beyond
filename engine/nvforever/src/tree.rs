//! SpeedTree trees (TREE references): geometry generated from the `.spt` parameters by
//! `fnv_spt` (docs/spec-notes/speedtree.md §5), scaled to the record's billboard size.
//! Branches use [`BarkMaterial`] with the bark texture; leaf cards use [`LeafMaterial`],
//! which turns every card towards the camera. Both move in the wind (tree.wesl).

use bevy::asset::embedded_asset;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::ecs::system::SystemParam;
use bevy::math::Affine3A;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use nvf_assets::model::{ModelCtx, StaticShapeCpu};
use nvf_assets::NifMaterial;
use std::collections::HashMap;
use std::sync::Arc;

use crate::outer_world_gpu::{OuterSubmitItem, OuterTreeParams};
use crate::world::WorldData;

pub type LeafMaterial = ExtendedMaterial<StandardMaterial, LeafCards>;
pub type BarkMaterial = ExtendedMaterial<StandardMaterial, BarkWind>;
/// Distant tree billboards (treelod.rs).
pub type BillboardMaterial = ExtendedMaterial<StandardMaterial, TreeBillboards>;
/// GPU-driven distant tree billboards (treelod_gpu.rs).
pub type BillboardGpuMaterial = ExtendedMaterial<StandardMaterial, TreeBillboardsGpu>;

const SHADER: &str = "embedded://nvforever/tree.wesl";

/// Wind direction in game space (degrees from +x towards +y): where the wind blows to.
/// The records give none [observed: WTHR DATA has a wind speed but no direction], so it
/// is fixed: 120°, north-north-west (330° clockwise from north), where the original's
/// tumbleweeds rolled around Goodsprings [observed: o27_tumble 2026-11-06, 308–357°;
/// docs/spec-notes/wind.md]. Was 30° [chosen] until then.
const WIND_DIRECTION_DEG: f32 = 120.0;

/// The `TreeWind` uniform of tree.wesl.
#[derive(Clone, Copy, Debug, Default, ShaderType, Reflect)]
pub struct WindParams {
    /// xyz: wind direction (Bevy world space, horizontal, unit); w: strength 0-1.
    pub wind: Vec4,
    /// x: unused (time comes from the view globals); y: rock angular speed; z: rustle
    /// angular speed (rad/s); w: tree height in the mesh's own units.
    pub motion: Vec4,
    /// Wind before the most recent change, used only on that rendered frame.
    pub previous_wind: Vec4,
    /// x: rendered frame of the change (FrameCount increments in Last).
    pub change_frame: UVec4,
    /// Leaf cards: the crown sphere in the mesh's own units (centre xyz, radius w), where
    /// the sun's shadow on the cards is taken (tree.wesl `NVF_CROWN_SHADOW`); zero on
    /// bark and billboards.
    pub crown: Vec4,
}

/// Leaf cards: camera-facing, rocking and rustling (vertex shaders of the main pass and
/// the prepass, so depth and shadows match).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct LeafCards {
    #[uniform(100)]
    pub wind: WindParams,
}

/// Bark: rocking with the leaves.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct BarkWind {
    #[uniform(100)]
    pub wind: WindParams,
}

/// Distant tree billboards (treelod.rs): upright cards turned about the vertical towards
/// the camera by the vertex shader (tree.wesl `TREE_BILLBOARD`). They stand still: the
/// wind uniform stays zero.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct TreeBillboards {
    #[uniform(100)]
    pub wind: WindParams,
}

impl MaterialExtension for TreeBillboards {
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
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.shader_defs.push("TREE_BILLBOARD".into());
        // Billboards crossfade with the cells whose trees they stand in for (treelod.rs).
        nvf_assets::fade_prepass(descriptor, key.mesh_key);
        nvf_assets::enable_foliage_canopy(descriptor);
        nvf_assets::soft_edges(descriptor, key.mesh_key);
        Ok(())
    }
}

/// GPU-driven distant tree billboards (treelod_gpu.rs): hardware-instanced unit quads
/// reading compacted [`crate::treelod_gpu::GpuVisibleTree`] records from `@binding(101)`
/// and dithering per-instance via `VISIBILITY_RANGE_DITHER`.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct TreeBillboardsGpu {
    #[uniform(100)]
    pub wind: WindParams,
    #[storage(101, read_only)]
    pub visible_trees: Handle<ShaderBuffer>,
}

impl MaterialExtension for TreeBillboardsGpu {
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
        // Slot 0: shared 1-quad unit prototype mesh (Position, Normal, UV_0).
        // Slot 1: zero-stride per-instance Bevy mesh index (`@location(7)`), fed from
        // `IndirectParametersIndexed.first_instance` or `mesh_id_buffer` by `DrawMesh`.
        let slot0 = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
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

        descriptor.vertex.shader_defs.push("TREE_BILLBOARD_GPU".into());
        if !descriptor.vertex.shader_defs.contains(&"VISIBILITY_RANGE_DITHER".into()) {
            descriptor.vertex.shader_defs.push("VISIBILITY_RANGE_DITHER".into());
        }
        if let Some(fragment) = descriptor.fragment.as_mut() {
            if !fragment.shader_defs.contains(&"VISIBILITY_RANGE_DITHER".into()) {
                fragment.shader_defs.push("VISIBILITY_RANGE_DITHER".into());
            }
        }
        // Per-instance complementary crossfade with loaded/ring cells: attach dithered
        // prepass fragment on depth-only prepasses as well as motion/normal prepasses.
        nvf_assets::fade_prepass(
            descriptor,
            key.mesh_key | bevy::pbr::MeshPipelineKey::VISIBILITY_RANGE_DITHER,
        );
        nvf_assets::enable_foliage_canopy(descriptor);
        nvf_assets::soft_edges(descriptor, key.mesh_key);
        Ok(())
    }
}

/// Whether leaf cards take the ambient occlusion in the lighting (ssao_lighting.rs) where
/// bevy_pbr's rule gives it the def (alpha-masked, in the prepass). On by default; the
/// switch to leave them out if their shimmer in shade outweighs the darker crowns in
/// pictures [engineering choice, #2897 stage two plan §4].
const LEAVES_READ_AMBIENT_OCCLUSION: bool = true;

impl MaterialExtension for LeafCards {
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
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.shader_defs.push("TREE_LEAVES".into());
        // Trees fade in and out with their cells (fade.rs).
        nvf_assets::fade_prepass(descriptor, key.mesh_key);
        nvf_assets::enable_foliage_canopy(descriptor);
        nvf_assets::soft_edges(descriptor, key.mesh_key);
        if !LEAVES_READ_AMBIENT_OCCLUSION {
            nvf_assets::ambient_occlusion_opt_out(descriptor);
        }
        // The sun's shadow from outside the crown: the cards receive none (`spawn`).
        if !descriptor.vertex.shader_defs.contains(&"PREPASS_PIPELINE".into()) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("NVF_CROWN_SHADOW".into());
            }
        }
        Ok(())
    }
}

impl MaterialExtension for BarkWind {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        SHADER.into()
    }
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.shader_defs.push("TREE_BARK".into());
        // Trees fade in and out with their cells (fade.rs).
        nvf_assets::fade_prepass(descriptor, key.mesh_key);
        nvf_assets::depth_equal(descriptor, key.mesh_key);
        Ok(())
    }
}

pub struct TreePlugin;

impl Plugin for TreePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "tree.wesl");
        app.add_plugins((
            MaterialPlugin::<LeafMaterial>::default(),
            MaterialPlugin::<BarkMaterial>::default(),
            MaterialPlugin::<BillboardMaterial>::default(),
            MaterialPlugin::<BillboardGpuMaterial>::default(),
            crate::treelod_gpu::TreeLodGpuPlugin,
        ))
            .init_resource::<TreeCache>()
            .add_systems(Update, wind.after(crate::sky::update_sky))
            .add_systems(
                PostUpdate,
                order_leaves
                    .after(bevy::transform::TransformSystems::Propagate)
                    .run_if(|q: Query<(), With<LeafOrder>>| !q.is_empty()),
            );
    }
}

/// The CNAM rock and rustle speeds as angular speeds (rad/s) [tuned by eye:
/// WastelandShrub01 (rock 0.07, rustle 0.35) rocks about every 4 s and rustles about
/// once a second; trees with 1.0 and 1.0 about twice as fast]. How far trees move is
/// set in tree.wesl.
fn angular_speeds(rock: f32, rustle: f32) -> (f32, f32) {
    let tau = std::f32::consts::TAU;
    (tau * (0.2 + 0.6 * rock.max(0.0)), tau * (0.5 + 1.5 * rustle.max(0.0)))
}

/// The weather's wind as drawn: xyz its direction (Bevy world space, horizontal, unit), w its
/// strength 0-1 (WTHR DATA wind speed / 255, faded with the drawn weather fade, `sky::Look`;
/// none indoors). Also the grass's, the dust's and every drawn thing's wind (grass.rs).
pub fn wind_vector(sky: &crate::sky::SkyState) -> Vec4 {
    wind_vector_by(sky, sky.look.prev.as_ref(), sky.look.fade)
}

/// [`wind_vector`] faded with the game's weather fade: the tumbleweeds' wind (tumble.rs), which
/// is physics, not a picture, and may run up to 90 s ahead of the drawn wind in a stretched fade
/// [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
pub fn game_wind_vector(sky: &crate::sky::SkyState) -> Vec4 {
    wind_vector_by(sky, sky.prev.as_ref(), sky.fade)
}

/// The weather's wind with its speed faded from `prev` at `fade`.
fn wind_vector_by(sky: &crate::sky::SkyState, prev: Option<&fnv_world::sky::Weather>, fade: f32) -> Vec4 {
    if let Some(wind_game) = sky.codemod_override.as_deref().and_then(|o| o.wind_vector_game) {
        if sky.interior.is_some() {
            return Vec4::new(1.0, 0.0, 0.0, 0.0);
        }
        // Game (x, y) -> Bevy (x, 0, -y); normalize direction and scale strength to 0..1.
        let horiz = Vec3::new(wind_game[0], 0.0, -wind_game[1]);
        let speed = horiz.length();
        let dir = if speed > 1e-4 { horiz / speed } else { Vec3::X };
        let strength = (speed / 200.0).clamp(0.0, 1.0);
        return dir.extend((strength * 1000.0).round() / 1000.0);
    }
    let speed = |w: &fnv_world::sky::Weather| w.wind_speed as f32 / 255.0;
    let now = speed(&sky.weather);
    let strength = match prev {
        Some(p) => speed(p) + (now - speed(p)) * fade.clamp(0.0, 1.0),
        None => now,
    };
    let strength = if sky.interior.is_some() { 0.0 } else { strength };
    // A script's direction (SetWindDirection) in place of the fixed one.
    let a = sky.script_wind.unwrap_or(WIND_DIRECTION_DEG).to_radians();
    // Game (x, y, z) is Bevy (x, z, -y).
    // Steps of 1/1000 so a weather fade touches the materials a few hundred times at most.
    Vec3::new(a.cos(), 0.0, -a.sin()).extend((strength * 1000.0).round() / 1000.0)
}

/// Give every tree material the weather's wind ([`wind_vector`]). Materials are only touched when the wind or the set of
/// trees changes: a changed material is prepared again with every entity drawn with it,
/// which every frame cost a third of the frame rate while cells streamed [observed].
fn wind(
    sky: Res<crate::sky::SkyState>,
    cache: Res<TreeCache>,
    frame: Res<bevy::diagnostic::FrameCount>,
    mut leaves: ResMut<Assets<LeafMaterial>>,
    mut bark: ResMut<Assets<BarkMaterial>>,
    mut last: Local<(Vec4, usize)>,
) {
    let dir = wind_vector(&sky);
    let built = cache.0.len();
    if *last == (dir, built) {
        return;
    }
    *last = (dir, built);
    let set = |w: &mut WindParams| {
        w.previous_wind = w.wind;
        w.change_frame.x = frame.0.wrapping_add(1);
        w.wind = dir;
    };
    for v in cache.0.values().flatten() {
        for p in &v.parts {
            match &p.material {
                PartMaterial::Bark(h) => {
                    // Read first: taking the asset mutably marks it changed.
                    if bark.get(h).is_some_and(|m| m.extension.wind.wind != dir) {
                        if let Some(mut m) = bark.get_mut(h) {
                            set(&mut m.extension.wind);
                        }
                    }
                }
                PartMaterial::Leaves(h) => {
                    // Read first: taking the asset mutably marks it changed.
                    if leaves.get(h).is_some_and(|m| m.extension.wind.wind != dir) {
                        if let Some(mut m) = leaves.get_mut(h) {
                            set(&mut m.extension.wind);
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
pub enum PartMaterial {
    Bark(Handle<BarkMaterial>),
    Leaves(Handle<LeafMaterial>),
}

#[derive(Clone)]
pub struct TreePartGpu {
    pub mesh_id: AssetId<Mesh>,
    pub geom: Arc<StaticShapeCpu>,
    pub material: Handle<NifMaterial>,
    pub params: OuterTreeParams,
}

#[derive(Clone)]
pub struct TreePart {
    pub mesh: Handle<Mesh>,
    pub material: PartMaterial,
    /// Bounds in the tree's own space (leaf cards included).
    pub aabb: Aabb,
    /// Leaf cards: the same cards in each draw order ([`LeafOrder`]); `mesh` is the first.
    pub leaf_orders: Option<Arc<[Handle<Mesh>; LEAF_ORDERS]>>,
    /// Pre-built CPU geometry + material handle for entity-less `OuterWorldGpu` +
    /// `StaticShadowsGpu` offload (bark and leaf cards).
    pub gpu: Option<TreePartGpu>,
}

/// Headings around the trunk that leaf cards have a draw order for.
pub const LEAF_ORDERS: usize = 8;

/// Leaf cards are drawn nearest the camera first. They are alpha-tested, so the GPU tests
/// their depth only after their fragment shader has run (it may discard), and what
/// spares it the cards behind is its coarse per-tile test against the depth already
/// written: the nearer cards must be drawn first. A dense shrub filling a quarter of the
/// view ran 160 million prepass fragments a frame in the cards' authored order, 86 million
/// outermost first (docs/design/frame-rate-audit.md §10). Each leaf mesh comes in
/// [`LEAF_ORDERS`] orders, the cards sorted from the side the camera is on for each
/// heading around the trunk, and [`order_leaves`] picks the one for the camera's heading.
#[derive(Component)]
pub struct LeafOrder {
    pub meshes: Arc<[Handle<Mesh>; LEAF_ORDERS]>,
    pub current: usize,
}

/// The heading (of [`LEAF_ORDERS`]) the camera at `eye` lies in from a tree whose own
/// space `local` is (game space, z up): the nearest one.
pub fn leaf_heading(local: &GlobalTransform, eye: Vec3) -> usize {
    let p = local.affine().inverse().transform_point3(eye);
    let a = p.y.atan2(p.x);
    let step = std::f32::consts::TAU / LEAF_ORDERS as f32;
    ((a / step).round() as i64).rem_euclid(LEAF_ORDERS as i64) as usize
}

/// Each leaf mesh drawn in the order for the camera's heading.
pub fn order_leaves(
    camera: Query<&GlobalTransform, With<nvf_play::PlayerCamera>>,
    mut leaves: Query<(&GlobalTransform, &mut LeafOrder, &mut Mesh3d)>,
) {
    let Ok(eye) = camera.single().map(|c| c.translation()) else { return };
    if !leaf_orders_on() {
        return;
    }
    for (local, mut order, mut mesh) in &mut leaves {
        let k = leaf_heading(local, eye);
        if k != order.current {
            order.current = k;
            mesh.0 = order.meshes[k].clone();
        }
    }
}

/// Whether leaf cards change their draw order with the camera (test aid
/// `NVF_PLAY_TEST_LEAF_ORDER=authored` keeps the first: heading 0's).
pub(crate) fn leaf_orders_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NVF_PLAY_TEST_LEAF_ORDER").map_or(true, |v| v != "authored"))
}

/// The index list of leaf cards (each `(first vertex, place)`, four vertices from the
/// first) sorted for heading `k`: the cards furthest towards that heading from the
/// cards' centre first.
fn leaf_indices(cards: &[(u32, Vec3)], k: usize) -> Vec<u32> {
    let n = cards.len().max(1) as f32;
    let centre = cards.iter().fold(Vec3::ZERO, |a, c| a + c.1) / n;
    let a = std::f32::consts::TAU * k as f32 / LEAF_ORDERS as f32;
    let dir = Vec3::new(a.cos(), a.sin(), 0.0);
    let mut sorted: Vec<&(u32, Vec3)> = cards.iter().collect();
    sorted.sort_by(|x, y| (y.1 - centre).dot(dir).total_cmp(&(x.1 - centre).dot(dir)));
    sorted.iter().flat_map(|&&(f, _)| [f, f + 1, f + 2, f, f + 2, f + 3]).collect()
}

/// One TREE base made drawable: parts in tree space (size 1) and the scale to game units.
pub struct TreeVisual {
    pub parts: Vec<TreePart>,
    pub scale: f32,
}

/// Generated trees per TREE FormID; `None` remembers a failure (the caller falls back
/// to the billboard).
#[derive(Resource, Default)]
pub struct TreeCache(HashMap<u32, Option<Arc<TreeVisual>>>);

impl TreeCache {
    /// Trees generated (the stress census).
    pub fn len(&self) -> usize {
        self.0.values().flatten().count()
    }
}

#[derive(SystemParam)]
pub struct TreeCtx<'w> {
    cache: ResMut<'w, TreeCache>,
    leaf_materials: ResMut<'w, Assets<LeafMaterial>>,
    bark_materials: ResMut<'w, Assets<BarkMaterial>>,
}

impl TreeCtx<'_> {
    /// Whether TREE `tree`'s geometry was built (or found missing) already, so
    /// [`Self::visual`] reads nothing.
    pub fn built(&self, tree: u32) -> bool {
        self.cache.0.contains_key(&tree)
    }

    pub fn visual(&mut self, world: &WorldData, tree: u32, models: &mut ModelCtx) -> Option<Arc<TreeVisual>> {
        if let Some(v) = self.cache.0.get(&tree) {
            return v.clone();
        }
        let made = build(world, tree, models, &mut self.leaf_materials, &mut self.bark_materials).map(Arc::new);
        if made.is_none() {
            warn!("TREE {tree:08X}: no generated geometry, drawing its billboard");
        }
        self.cache.0.insert(tree, made.clone());
        made
    }
}

fn build(
    world: &WorldData,
    tree: u32,
    models: &mut ModelCtx,
    leaf_materials: &mut Assets<LeafMaterial>,
    bark_materials: &mut Assets<BarkMaterial>,
) -> Option<TreeVisual> {
    let rec = fnv_world::placed::tree_record(world.lo, world.schema, tree)?;
    let bytes = models.data.read(&rec.model)?;
    // A broken file (an error or a panic) draws the billboard instead.
    let (spt, g) = match nvf_assets::guard::guarded(|| {
        let spt = fnv_spt::Tree::parse(&bytes).map_err(|e| e.to_string())?;
        let mut g = fnv_spt::generate(&spt);
        // Physical lighting: the canopy's dome normals in place of the original-look rule
        // (fnv_spt `canopy_normals`; speedtree.md §6).
        if nvf_assets::authored::physical_pbr() {
            fnv_spt::canopy_normals(&mut g.leaves);
        }
        Ok((spt, g))
    }) {
        Ok(v) => v,
        Err(e) => {
            warn!("{}: {e}", rec.model);
            return None;
        }
    };
    let scale = rec.size? / g.width().max(g.top()).max(1e-6);
    let mut parts = Vec::new();
    let (rock, rustle) = angular_speeds(rec.rock_speed.unwrap_or(1.0), rec.rustle_speed.unwrap_or(1.0));
    let wind = WindParams { wind: Vec4::ZERO, motion: Vec4::new(0.0, rock, rustle, g.top()), ..default() };
    // Room for the swing (tree.wesl ROCK: a quarter of the height at the top).
    let sway = 0.3 * g.top();

    if !g.indices.is_empty() {
        let bark = bark_texture(&spt.bark_texture);
        let image = bark.and_then(|b| models.textures.get(&b, true, &models.data, &mut models.images, models.formats.as_deref()));
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        let aabb = bounds(g.positions.iter().copied(), sway);
        let bark_colors = rec.branch_dimming.map(|d| {
            g.positions
                .iter()
                .map(|p| dim_colour(g.brightness(d, p[2])))
                .collect::<Vec<[f32; 4]>>()
        });
        if let Some(c) = bark_colors.as_ref() {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, c.clone());
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, g.positions.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, g.normals.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, g.uvs.clone());
        mesh.insert_indices(bevy::mesh::Indices::U32(g.indices.clone()));
        let bark_std = StandardMaterial {
            base_color: if image.is_some() { Color::WHITE } else { Color::srgb(0.3, 0.25, 0.2) },
            base_color_texture: image,
            perceptual_roughness: 0.84,
            reflectance: 0.38,
            ..default()
        };
        let gpu_mat = models
            .materials
            .add(nvf_assets::nif_material::nif_material(bark_std.clone()));
        let mat = bark_materials.add(BarkMaterial {
            base: bark_std,
            extension: BarkWind { wind },
        });
        let mesh_handle = models.meshes.add(mesh);
        let gpu = Some(TreePartGpu {
            mesh_id: mesh_handle.id(),
            geom: Arc::new(StaticShapeCpu {
                positions: g.positions.clone(),
                normals: g.normals.clone(),
                uvs: Some(g.uvs.clone()),
                colors: bark_colors,
                tangents: None,
                leaf_corners: None,
                indices: g.indices.clone(),
                center: Vec3::from(aabb.center),
                radius: aabb.half_extents.length(),
                bounds_pad: sway,
            }),
            material: gpu_mat,
            params: OuterTreeParams {
                is_leaves: false,
                has_leaf_orders: false,
                motion: [0.0, rock, rustle, g.top()],
                crown: [0.0; 4],
            },
        });
        parts.push(TreePart {
            mesh: mesh_handle,
            material: PartMaterial::Bark(mat),
            aabb,
            leaf_orders: None,
            gpu,
        });
    }

    if !g.leaves.is_empty() {
        let texture = rec.leaf_texture.as_deref()?;
        let image = models.textures.get(texture, true, &models.data, &mut models.images, models.formats.as_deref())?;
        // Each leaf-map cell's visible part (`trimmed_cells`), worked out once per tree.
        let alpha = trim_leaves().then(|| {
            let path = nvf_assets::texture::resolved_path(texture, |p| models.data.vfs.exists(p));
            models.data.read(&path).and_then(|b| nvf_assets::texture::alpha_map(&b))
        }).flatten();
        let mut kept_parts: HashMap<usize, Option<[f32; 4]>> = HashMap::new();
        let (mut whole_area, mut kept_area) = (0.0f32, 0.0f32);
        let n = g.leaves.len();
        let (mut pos, mut nor, mut uv, mut corner) = (Vec::with_capacity(4 * n), Vec::with_capacity(4 * n), Vec::with_capacity(4 * n), Vec::with_capacity(4 * n));
        let mut colour = Vec::with_capacity(4 * n);
        let mut reach = 0.0f32;
        // Canopy shading (Physical lighting): cards near the crown's core darker, out to
        // their full colour at its rim, the core a third of the way up the crown [design,
        // tuned by eye on #3828's branch].
        let canopy_depth = nvf_assets::authored::physical_pbr();
        let (crown_core, crown_max_dist) = if canopy_depth {
            let (mut c_min, mut c_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for l in &g.leaves {
                let p = Vec3::from_array(l.position);
                c_min = c_min.min(p);
                c_max = c_max.max(p);
            }
            let core = Vec3::new((c_min.x + c_max.x) * 0.5, (c_min.y + c_max.y) * 0.5, c_min.z + 0.35 * (c_max.z - c_min.z));
            let max_d = g.leaves.iter().map(|l| Vec3::from_array(l.position).distance(core)).fold(0.0f32, f32::max).max(1e-4);
            (core, max_d)
        } else {
            (Vec3::ZERO, 1.0)
        };
        // Each card's first vertex and its place, for the draw orders (`LeafOrder`).
        let mut cards: Vec<(u32, Vec3)> = Vec::with_capacity(n);
        for l in &g.leaves {
            let [w, h] = l.size;
            let [px, py] = l.pivot;
            let (x0, x1, y0, y1) = (-px * w, (1.0 - px) * w, -py * h, (1.0 - py) * h);
            reach = reach.max(x0.abs()).max(x1.abs()).max(y0.abs()).max(y1.abs());
            // Leaf-map cell corners as stored: bottom right, bottom left, top left, top
            // right (speedtree.md §3, tag 10002); the whole texture without one.
            let c = spt.leaf_uvs.get(l.map).copied().unwrap_or([1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
            // Corner k's texture coordinate.
            let at = |k: usize| [c[2 * k], c[2 * k + 1]];
            // The card is cut down to its cell's visible part, the texture coordinates with
            // it, so the same texels land on the same places and the clear rest is never
            // rasterised (bottom left is corner 1, bottom right 0, top left 2).
            let [s0, s1, t0, t1] = match &alpha {
                Some(a) => match *kept_parts.entry(l.map).or_insert_with(|| a.kept_part(at(1), at(0), at(2), LEAF_CLEAR, LEAF_PAD)) {
                    Some(k) => k,
                    None => continue,
                },
                None => [0.0, 1.0, 0.0, 1.0],
            };
            whole_area += w * h;
            kept_area += w * h * (s1 - s0) * (t1 - t0);
            let uv_at = |s: f32, t: f32| {
                let (bl, br, tl) = (at(1), at(0), at(2));
                [bl[0] + s * (br[0] - bl[0]) + t * (tl[0] - bl[0]), bl[1] + s * (br[1] - bl[1]) + t * (tl[1] - bl[1])]
            };
            let (x0, x1, y0, y1) = (x0 + s0 * (x1 - x0), x0 + s1 * (x1 - x0), y0 + t0 * (y1 - y0), y0 + t1 * (y1 - y0));
            let first = pos.len() as u32;
            cards.push((first, Vec3::from_array(l.position)));
            let mut tint = dim_colour(rec.leaf_dimming.map_or(1.0, |d| g.brightness(d, l.position[2])));
            if canopy_depth {
                let r_norm = (Vec3::from_array(l.position).distance(crown_core) / crown_max_dist).clamp(0.0, 1.0);
                let depth = 0.60 + 0.40 * r_norm.powf(0.75);
                tint[0] *= depth;
                tint[1] *= depth;
                tint[2] *= depth;
            }
            // Bottom left, bottom right, top right, top left: counter-clockwise on screen.
            for (cx, cy, s, t) in [(x0, y0, s0, t0), (x1, y0, s1, t0), (x1, y1, s1, t1), (x0, y1, s0, t1)] {
                pos.push(l.position);
                nor.push(l.normal);
                uv.push(uv_at(s, t));
                corner.push([cx, cy]);
                colour.push(tint);
            }
        }
        debug!("{}: leaf cards cut to {:.0} % of their area", rec.model, 100.0 * kept_area / whole_area.max(1e-6));
        LEAF_AREA.lock().unwrap_or_else(|e| e.into_inner()).add(whole_area, kept_area);
        let aabb = bounds(pos.iter().copied(), reach + sway);
        let crown = crown_sphere(cards.iter().map(|c| c.1), reach);
        let has_leaf_color = rec.leaf_dimming.is_some() || canopy_depth;
        let order_indices: [Vec<u32>; LEAF_ORDERS] = std::array::from_fn(|k| leaf_indices(&cards, k));
        let mut all_indices = Vec::with_capacity(LEAF_ORDERS * cards.len() * 6);
        for ord in &order_indices {
            all_indices.extend_from_slice(ord);
        }
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, corner.clone());
        if has_leaf_color {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colour.clone());
        }
        let orders: [Handle<Mesh>; LEAF_ORDERS] = std::array::from_fn(|k| {
            let mut m = mesh.clone();
            m.insert_indices(bevy::mesh::Indices::U32(order_indices[k].clone()));
            models.meshes.add(m)
        });
        let leaf_std = StandardMaterial {
            base_color_texture: Some(image),
            alpha_mode: AlphaMode::Mask(0.5),
            cull_mode: None,
            double_sided: false,
            perceptual_roughness: 0.48,
            reflectance: 0.48,
            ..default()
        };
        let gpu_mat = models
            .materials
            .add(nvf_assets::nif_material::nif_material(leaf_std.clone()));
        let mat = leaf_materials.add(LeafMaterial {
            base: leaf_std,
            extension: LeafCards { wind: WindParams { crown, ..wind } },
        });
        let gpu = (!cards.is_empty()).then(|| TreePartGpu {
            mesh_id: orders[0].id(),
            geom: Arc::new(StaticShapeCpu {
                positions: pos,
                normals: nor,
                uvs: Some(uv),
                colors: has_leaf_color.then_some(colour),
                tangents: None,
                leaf_corners: Some(corner),
                indices: all_indices,
                center: Vec3::from(aabb.center),
                radius: aabb.half_extents.length(),
                bounds_pad: reach + sway,
            }),
            material: gpu_mat,
            params: OuterTreeParams {
                is_leaves: true,
                has_leaf_orders: true,
                motion: [0.0, rock, rustle, g.top()],
                crown: crown.to_array(),
            },
        });
        parts.push(TreePart {
            mesh: orders[0].clone(),
            material: PartMaterial::Leaves(mat),
            aabb,
            leaf_orders: Some(Arc::new(orders)),
            gpu,
        });
    }
    (!parts.is_empty()).then_some(TreeVisual { parts, scale })
}

/// The sphere (centre, radius; the mesh's own units) holding every leaf card as the shadow
/// pass draws it: about the centre of the cards' places, out to the farthest place plus
/// a card's reach. A tree without cards gets radius 0 (no crown shadow).
fn crown_sphere(places: impl Iterator<Item = Vec3> + Clone, reach: f32) -> Vec4 {
    let (lo, hi) = places.clone().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)));
    if lo.x > hi.x {
        return Vec4::ZERO;
    }
    let centre = (lo + hi) * 0.5;
    let far = places.map(|p| p.distance(centre)).fold(0.0f32, f32::max);
    centre.extend(far + reach)
}

/// Leaf cards keep the part of their cell above this alpha (of 255), [`LEAF_PAD`] texels
/// wider: well under the cutoff (0.5), so the soft edge a multisampled view draws from the
/// alpha just under the cutoff (nvf_assets coverage.wesl) is kept, and a coarser mip,
/// which spreads the visible texels, loses at most a sliver at the card's edge.
const LEAF_CLEAR: u8 = 8;
const LEAF_PAD: f32 = 2.0;

/// Whether leaf cards are cut to their visible part (test aid
/// `NVF_PLAY_TEST_LEAF_CARDS=whole` keeps them whole).
fn trim_leaves() -> bool {
    std::env::var("NVF_PLAY_TEST_LEAF_CARDS").map_or(true, |v| v != "whole")
}

/// The leaf cards' area before and after cutting, over the trees built so far.
#[derive(Default)]
pub struct LeafArea {
    pub whole: f64,
    pub kept: f64,
    pub trees: u32,
}

impl LeafArea {
    fn add(&mut self, whole: f32, kept: f32) {
        self.whole += f64::from(whole);
        self.kept += f64::from(kept);
        self.trees += 1;
        if self.trees.is_power_of_two() {
            info!("leaf cards: {} tree models' cards cut to {:.0} % of their area", self.trees, 100.0 * self.kept / self.whole.max(1e-6));
        }
    }
}

pub static LEAF_AREA: std::sync::Mutex<LeafArea> = std::sync::Mutex::new(LeafArea { whole: 0.0, kept: 0.0, trees: 0 });

/// Vertex colour for a dimming brightness. The brightness is a display-space factor (the
/// original shades in display space [hypothesis]); this renderer lights in linear space,
/// where the same darkening is the factor to the power 2.2.
fn dim_colour(brightness: f32) -> [f32; 4] {
    let l = brightness.clamp(0.0, 1.0).powf(2.2);
    [l, l, l, 1.0]
}

/// `textures\trees\branches\<file name of the authored bark path, .dds>` (speedtree.md §6).
fn bark_texture(authored: &str) -> Option<String> {
    let name = authored.rsplit(['\\', '/']).next()?.trim();
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    (!stem.is_empty()).then(|| format!("textures\\trees\\branches\\{}.dds", stem.to_ascii_lowercase()))
}

fn bounds(points: impl Iterator<Item = [f32; 3]>, pad: f32) -> Aabb {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in points {
        lo = lo.min(Vec3::from_array(p));
        hi = hi.max(Vec3::from_array(p));
    }
    if lo.x > hi.x {
        (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
    }
    Aabb::from_min_max(lo - pad, hi + pad)
}

/// Build `OuterSubmitItem` entries for every part of `v` so the caller can offload the tree
/// directly to `OuterWorldGpu` + `StaticShadowsGpu`. Returns `None` if any part lacks GPU data.
pub fn gpu_submit_items(
    ref_id: u32,
    v: &TreeVisual,
    rt: Affine3A,
    cast_shadow: bool,
) -> Option<Vec<OuterSubmitItem>> {
    let transform = rt * Affine3A::from_scale(Vec3::splat(v.scale));
    let mut out = Vec::with_capacity(v.parts.len());
    for p in &v.parts {
        let g = p.gpu.as_ref()?;
        out.push(OuterSubmitItem {
            ref_id,
            mesh_id: g.mesh_id,
            geom: g.geom.clone(),
            material: g.material.clone(),
            transform,
            cast_shadow,
            blend_eligible: false,
            tree: Some(g.params),
        });
    }
    Some(out)
}

/// Spawn one specific part of `v` on ECS (used when a GPU arena rejects an individual part).
pub fn spawn_part(
    commands: &mut Commands,
    parent: Entity,
    v: &TreeVisual,
    part_idx: usize,
    rt: Mat4,
    extra: impl Bundle + Clone,
) {
    let Some(p) = v.parts.get(part_idx) else {
        return;
    };
    let t = Transform::from_matrix(rt * Mat4::from_scale(Vec3::splat(v.scale)));
    let common = (Mesh3d(p.mesh.clone()), t, p.aabb, NoAutoAabb, extra, crate::shadow_rate::TreePart);
    match &p.material {
        PartMaterial::Bark(m) => {
            commands.entity(parent).with_child((common, MeshMaterial3d(m.clone())));
        }
        PartMaterial::Leaves(m) => {
            let mut leaves = commands.entity(parent);
            match &p.leaf_orders {
                Some(orders) => leaves.with_child((
                    common,
                    MeshMaterial3d(m.clone()),
                    bevy::light::NotShadowReceiver,
                    LeafOrder { meshes: orders.clone(), current: 0 },
                )),
                None => leaves.with_child((common, MeshMaterial3d(m.clone()), bevy::light::NotShadowReceiver)),
            };
        }
    }
}

/// Spawn a tree's parts under `parent` with the reference transform `rt` (game space,
/// relative to the parent). Returns the number of parts.
pub fn spawn(commands: &mut Commands, parent: Entity, v: &TreeVisual, rt: Mat4, extra: impl Bundle + Clone) -> usize {
    for i in 0..v.parts.len() {
        spawn_part(commands, parent, v, i, rt, extra.clone());
    }
    v.parts.len()
}

#[cfg(test)]
mod tests {
    #[test]
    fn wind_speeds() {
        let (rock, rustle) = super::angular_speeds(0.07, 0.35);
        let period = |w: f32| std::f32::consts::TAU / w;
        assert!((period(rock) - 4.0).abs() < 0.3, "{}", period(rock));
        assert!((period(rustle) - 1.0).abs() < 0.1, "{}", period(rustle));
        assert_eq!(super::angular_speeds(-1.0, -1.0), super::angular_speeds(0.0, 0.0));
    }

    #[test]
    fn crown_sphere_holds_every_card() {
        use bevy::prelude::*;
        let places = [Vec3::new(-2.0, 0.0, 10.0), Vec3::new(2.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 14.0)];
        let s = super::crown_sphere(places.iter().copied(), 1.5);
        assert_eq!(s.truncate(), Vec3::new(0.0, 0.0, 12.0));
        for p in places {
            assert!(p.distance(s.truncate()) + 1.5 <= s.w + 1e-5);
        }
        assert_eq!(super::crown_sphere(std::iter::empty(), 1.0), Vec4::ZERO, "no cards: off");
    }

    #[test]
    fn leaf_cards_are_drawn_from_the_heading_side_first() {
        use bevy::prelude::*;
        // Three cards along x: at -1, 0 and +1 (first vertices 0, 4, 8).
        let cards = [(0u32, Vec3::new(-1.0, 0.0, 0.0)), (4, Vec3::ZERO), (8, Vec3::new(1.0, 0.0, 0.0))];
        // Heading 0 is +x: the card at +1 first.
        assert_eq!(super::leaf_indices(&cards, 0), [8, 9, 10, 8, 10, 11, 4, 5, 6, 4, 6, 7, 0, 1, 2, 0, 2, 3]);
        // Heading 4 is -x.
        assert_eq!(&super::leaf_indices(&cards, 4)[..6], [0, 1, 2, 0, 2, 3]);
        // A camera at +y of a tree turned a quarter turn about z lies at its -x: heading 4.
        let tree = GlobalTransform::from(Transform::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)));
        assert_eq!(super::leaf_heading(&tree, Vec3::new(0.0, 5.0, 0.0)), 0);
        assert_eq!(super::leaf_heading(&tree, Vec3::new(0.0, -5.0, 0.0)), 4);
        assert_eq!(super::leaf_heading(&GlobalTransform::IDENTITY, Vec3::new(-3.0, 0.1, 0.0)), 4);
        assert_eq!(super::leaf_heading(&GlobalTransform::IDENTITY, Vec3::new(1.0, 1.0, 0.0)), 1);
    }

    #[test]
    fn bark_paths() {
        assert_eq!(
            super::bark_texture("C:\\Noah\\Fallout\\Trees\\WastelandShrub01\\\\WastelandShrub01Bark.tga").as_deref(),
            Some("textures\\trees\\branches\\wastelandshrub01bark.dds")
        );
        assert_eq!(super::bark_texture(""), None);
    }
}
