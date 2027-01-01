//! Async outer-ring and distant static mesh batching (Phase 4A).
//!
//! Merges purely static, non-scripted, non-persistent, non-animated `STAT`/`SCOL` shapes
//! inside draw-only outer-ring (`full_detail.rs`) and distant (`distant_objects.rs`) cells
//! into per-`(quadrant, material, attribute_mask)` GPU meshes on `nvf_assets::read_pool`.
//! Reduces entity counts, visibility checks, shadow-caster culling, and GPU draw calls
//! without altering appearance, GI albedo/BLAS validity, or cell fade/unload lifecycle.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::light::NotShadowCaster;
use bevy::math::Affine3A;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::tasks::Task;
use fnv_world::placed::{BaseObject, Placement};
use nvf_assets::model::{ModelCtx, StaticShapeCpu};
use nvf_assets::NifMaterial;

use crate::emittance::EmittanceState;
use crate::world::WorldData;

/// Maximum vertices per merged batch mesh (keeps per-chunk index buffers compact and BLAS
/// builds fast).
pub const MAX_BATCH_VERTS: usize = 65_535;

/// Minimum shapes sharing `(quadrant, material, attr_mask)` required before creating a new
/// merged GPU `Mesh`. Smaller buckets reuse their original shared `Handle<Mesh>` so Bevy's
/// GPU multidraw instancing, `MeshAllocator` slabs, and GI BLAS cache stay compact.
pub const MIN_BATCH_ITEMS: usize = 4;

/// Sub-cell grid size (4×4 = 1024-unit buckets) used for shadow-casting batches so
/// merged AABBs stay compact and never bloat directional shadow cascade frustums.
const SHADOW_SUBCELL_SIZE: f32 = 1024.0;

/// Sub-cell grid size (2×2 = 2048-unit buckets) used for active-cell non-shadow batches
/// so frustum/occlusion culling and HW RTGI TLAS bounds stay compact while collapsing
/// thousands of individual `STAT`/`SCOL` ECS entities per exterior cell.
const ACTIVE_SUBCELL_SIZE: f32 = 2048.0;

/// Fine sub-cell grid size (8×8 = 512-unit buckets) used when merging small static
/// `AlphaMode::Blend` decals/panes so back-to-front transparent sort order stays tight.
const TRANSPARENT_SUBCELL_SIZE: f32 = 512.0;

/// Maximum world bounding radius for a static `AlphaMode::Blend` shape in an active cell
/// to be eligible for `512 u` sub-cell batching (larger sheets stay individual for
/// per-object depth sorting).
const MAX_TRANSPARENT_BATCH_RADIUS: f32 = 384.0;

/// Coarse sub-cell grid size (2×2 = 2048-unit buckets) used when merging static
/// `AlphaMode::Blend` decals/panes in draw-only outer-ring cells (≥3 cells from the camera).
const RING_TRANSPARENT_SUBCELL_SIZE: f32 = 2048.0;

/// Maximum world bounding radius for a static `AlphaMode::Blend` shape in an outer-ring
/// cell to be merged into `2048 u` sub-cell batches.
const MAX_RING_TRANSPARENT_BATCH_RADIUS: f32 = 512.0;

/// Minimum shapes per bucket in active exterior cells (merges 2+ shapes sharing a material).
pub const ACTIVE_MIN_BATCH_ITEMS: usize = 2;

/// Whether active exterior cell static batching is enabled (`NVF_ACTIVE_STATIC_BATCH=0` disables).
pub fn active_static_batch_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("NVF_ACTIVE_STATIC_BATCH").is_ok_and(|v| v.trim() == "0"))
}

/// Outer-ring shapes (≥3 cells / >10,000 units away) smaller than this world radius are
/// already sub-texel in cascade 3 (`texel ~20u`) and culled by `nvf_small_caster_texels`;
/// marking them non-shadow-casting lets them batch cell-wide without inflating shadows.
const SMALL_OUTER_SHADOW_RADIUS: f32 = 32.0;

/// Persistent REFR flag (`0x400`): scripts can target persistent refs by FormID.
const FLAG_PERSISTENT: u32 = 0x400;

/// Session-wide diagnostic counters tracking why `STAT`/`SCOL`/`CONT`/`FURN` references
/// were rejected from static batching or Phase 3 GPU shadow offload (surfaced in `F9`
/// Performance Probe Section 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RejectionSnapshot {
    pub transparent_subshape: u64,
    pub enable_parent: u64,
    pub persistent: u64,
    pub rig_or_anim: u64,
    pub dest_or_script: u64,
    pub fixture_or_hidden: u64,
    pub moved_or_scaled: u64,
    pub disabled: u64,
}

static REJ_TRANSPARENT: AtomicU64 = AtomicU64::new(0);
static REJ_ENABLE_PARENT: AtomicU64 = AtomicU64::new(0);
static REJ_PERSISTENT: AtomicU64 = AtomicU64::new(0);
static REJ_RIG_ANIM: AtomicU64 = AtomicU64::new(0);
static REJ_DEST_SCRIPT: AtomicU64 = AtomicU64::new(0);
static REJ_FIXTURE_HIDDEN: AtomicU64 = AtomicU64::new(0);
static REJ_MOVED_SCALED: AtomicU64 = AtomicU64::new(0);
static REJ_DISABLED: AtomicU64 = AtomicU64::new(0);

pub fn rejection_snapshot() -> RejectionSnapshot {
    RejectionSnapshot {
        transparent_subshape: REJ_TRANSPARENT.load(Ordering::Relaxed),
        enable_parent: REJ_ENABLE_PARENT.load(Ordering::Relaxed),
        persistent: REJ_PERSISTENT.load(Ordering::Relaxed),
        rig_or_anim: REJ_RIG_ANIM.load(Ordering::Relaxed),
        dest_or_script: REJ_DEST_SCRIPT.load(Ordering::Relaxed),
        fixture_or_hidden: REJ_FIXTURE_HIDDEN.load(Ordering::Relaxed),
        moved_or_scaled: REJ_MOVED_SCALED.load(Ordering::Relaxed),
        disabled: REJ_DISABLED.load(Ordering::Relaxed),
    }
}

/// One static shape scheduled to be merged into its cell's static batches.
#[derive(Debug)]
pub struct BatchItem {
    pub mesh: Handle<Mesh>,
    pub geom: Arc<StaticShapeCpu>,
    pub material: Handle<NifMaterial>,
    pub transform: Affine3A,
    pub cast_shadow: bool,
    /// Alpha-tested shapes stay unmerged on the outer-ring CPU fallback path so
    /// per-shape `VisibilityRange` fade semantics match pre-Phase-2 `main`.
    pub is_alpha_mask: bool,
    /// Small static `AlphaMode::Blend` decal/pane batched in `512 u` sub-cells (active cells only).
    pub is_transparent: bool,
    /// Eligible for `mesh_terrain_blend::BlendShape` conversion (active exterior cells).
    pub blend_eligible: bool,
    /// Shadows are already offloaded to Phase 3 `static_shadows_gpu` (`GpuStaticShadowCaster`).
    pub gpu_shadow: bool,
}

/// One merged static mesh ready to insert into `Assets<Mesh>` and spawn under its cell.
pub struct BuiltBatch {
    pub mesh: Mesh,
    pub material: Handle<NifMaterial>,
    pub aabb: Aabb,
    pub cast_shadow: bool,
    pub blend_eligible: bool,
    pub gpu_shadow: bool,
}

/// Output of [`build_cell_batches`]: genuine multi-instance merged meshes plus any
/// under-threshold items that should spawn with their original shared `Handle<Mesh>`.
pub struct BatchResult {
    pub batches: Vec<BuiltBatch>,
    pub passthrough: Vec<BatchItem>,
}

/// Async worker task producing a cell's merged static batches and passthrough items.
pub type BatchTask = Task<BatchResult>;

/// Returns true if `base_id`'s winning ESM record carries a `DEST` (destructible) subrecord.
fn base_has_dest(world: &WorldData, base_id: u32) -> bool {
    fnv_world::fields::winner(world.lo, base_id)
        .and_then(|(pi, record)| fnv_world::fields::Fields::new(record, pi, world.schema).ok())
        .is_some_and(|f| f.raw(b"DEST").is_some())
}

/// Returns true if `base_id`'s winning ESM record carries a `SCRI` (script) subrecord.
fn base_has_script(world: &WorldData, base_id: u32) -> bool {
    fnv_world::fields::winner(world.lo, base_id)
        .and_then(|(pi, record)| fnv_world::fields::Fields::new(record, pi, world.schema).ok())
        .is_some_and(|f| f.raw(b"SCRI").is_some())
}

/// Result of per-shape static collection from a prepared NIF model.
///
/// Supports mixed NIFs (e.g. a 40-shape building with 39 opaque/mask shapes and 1 transparent
/// glass window or billboard glow card): every eligible static shape is pushed onto `out`
/// while `mask` tells the caller which shape indices were handled vs which must fall through
/// to `world::spawn_model_filtered`.
#[derive(Debug)]
pub struct CollectedStatic {
    /// Number of static shapes appended to `out` for this reference.
    pub collected: usize,
    /// Total shapes in the prepared NIF model.
    pub total_shapes: usize,
    /// Original shape index in `model.shapes` for each item appended to `out` (`len == collected`).
    pub shape_indices: Vec<usize>,
    /// Per-shape mask (`len == total_shapes`): `true` for shapes appended to `out`.
    pub mask: Vec<bool>,
    /// True if the model has `BSValueNode` particle add-on nodes so `spawn_emitters` must still run.
    pub has_addon: bool,
}

impl CollectedStatic {
    /// True when every shape was collected and no add-on emitter requires `spawn_model_inner`.
    #[inline]
    pub fn all_handled(&self) -> bool {
        self.collected == self.total_shapes && !self.has_addon
    }
}

/// Returns true if `node` or any of its ancestors in `nodes` is a billboard or damage-stage
/// holder whose child shapes must stay on the normal ECS `spawn_model_inner` path.
fn shape_under_special_node(nodes: &[nvf_assets::model::ModelNode], mut node: Option<usize>) -> bool {
    let mut hops = 0usize;
    while let Some(idx) = node {
        let Some(n) = nodes.get(idx) else {
            break;
        };
        if n.billboard.is_some() || n.damage_stages.is_some() {
            return true;
        }
        node = n.parent;
        hops += 1;
        if hops > 64 {
            break;
        }
    }
    false
}

/// Try to enqueue eligible static opaque/mask shapes of reference `r` for async static
/// batching or GPU outer-world rendering.
///
/// Returns `Some(CollectedStatic)` if at least one shape of `r` passed strict static
/// eligibility and was pushed onto `out`; returns `None` if `r` must take the normal
/// `world::spawn_model` path entirely (animated, persistent, enable-parent, disabled,
/// destructible, scripted, fixture, skinned, or all-transparent).
#[allow(clippy::too_many_arguments)]
pub fn try_collect_static_ref(
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    path: &str,
    alt_textures: &[nvf_assets::model::AltTexture],
    enabled: bool,
    rt: Affine3A,
    sim: Option<&nvf_play::sim::SimState>,
    hide: &[String],
    models: &mut ModelCtx,
    emittance: &mut EmittanceState,
    allow_shadows: bool,
    out: &mut Vec<BatchItem>,
) -> Option<CollectedStatic> {
    try_collect_static_ref_inner(
        world,
        p,
        r,
        base,
        path,
        alt_textures,
        enabled,
        rt,
        sim,
        hide,
        models,
        emittance,
        allow_shadows,
        false,
        false,
        false,
        false,
        None,
        out,
    )
}

/// Like [`try_collect_static_ref`] for draw-only outer-ring cells: also collects static
/// `AlphaMode::Blend` decals/panes (`<= 512 u` radius) and rigid non-animated `MSTT` scenery
/// so outer-ring shapes offload to `OuterWorldGpu` or coarse `2048 u` sub-cell batches instead
/// of spawning individual ECS entities (and individual `SolidCore` clones).
#[allow(clippy::too_many_arguments)]
pub fn try_collect_ring_static_ref(
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    path: &str,
    alt_textures: &[nvf_assets::model::AltTexture],
    enabled: bool,
    rt: Affine3A,
    sim: Option<&nvf_play::sim::SimState>,
    hide: &[String],
    models: &mut ModelCtx,
    emittance: &mut EmittanceState,
    allow_shadows: bool,
    out: &mut Vec<BatchItem>,
) -> Option<CollectedStatic> {
    try_collect_static_ref_inner(
        world,
        p,
        r,
        base,
        path,
        alt_textures,
        enabled,
        rt,
        sim,
        hide,
        models,
        emittance,
        allow_shadows,
        false,
        false,
        true,
        false,
        Some(MAX_RING_TRANSPARENT_BATCH_RADIUS),
        out,
    )
}

/// Like [`try_collect_static_ref`] for active exterior cells: also collects small local
/// static `AlphaMode::Blend` decals/panes (`<= 384 u` radius) into `512 u` transparent
/// sub-cell batches, cutting CPU `Transparent3d` sorted draw calls in heavily decorated towns.
#[allow(clippy::too_many_arguments)]
pub fn try_collect_active_static_ref(
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    path: &str,
    alt_textures: &[nvf_assets::model::AltTexture],
    enabled: bool,
    rt: Affine3A,
    sim: Option<&nvf_play::sim::SimState>,
    hide: &[String],
    models: &mut ModelCtx,
    emittance: &mut EmittanceState,
    allow_shadows: bool,
    out: &mut Vec<BatchItem>,
) -> Option<CollectedStatic> {
    try_collect_static_ref_inner(
        world,
        p,
        r,
        base,
        path,
        alt_textures,
        enabled,
        rt,
        sim,
        hide,
        models,
        emittance,
        allow_shadows,
        false,
        false,
        false,
        false,
        Some(MAX_TRANSPARENT_BATCH_RADIUS),
        out,
    )
}

/// Broader static eligibility for Phase 3 GPU-culled shadows only (`static_shadows_gpu.rs`).
///
/// Unlike [`try_collect_static_ref`] (which merges or removes ECS entities and therefore
/// excludes `FLAG_PERSISTENT`, `enable_parent`, and non-`STAT`/`SCOL` forms), shadow-only
/// offload keeps every ECS `RefVisual` entity intact and synchronizes `Changed<Visibility>` to
/// the GPU instance table in O(1). This safely offloads persistent `STAT`/`SCOL` architecture,
/// initially-enabled `enable_parent` (`XESP`) refs, and non-animated, non-destructible,
/// non-scripted `CONT`/`FURN` props (including mixed opaque+transparent NIFs via per-shape
/// splitting).
#[allow(clippy::too_many_arguments)]
pub fn try_collect_static_shadow_ref(
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    path: &str,
    alt_textures: &[nvf_assets::model::AltTexture],
    enabled: bool,
    rt: Affine3A,
    sim: Option<&nvf_play::sim::SimState>,
    hide: &[String],
    models: &mut ModelCtx,
    emittance: &mut EmittanceState,
    allow_shadows: bool,
    out: &mut Vec<BatchItem>,
) -> Option<CollectedStatic> {
    try_collect_static_ref_inner(
        world,
        p,
        r,
        base,
        path,
        alt_textures,
        enabled,
        rt,
        sim,
        hide,
        models,
        emittance,
        allow_shadows,
        true,
        true,
        true,
        true,
        None,
        out,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_collect_static_ref_inner(
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    path: &str,
    alt_textures: &[nvf_assets::model::AltTexture],
    enabled: bool,
    rt: Affine3A,
    sim: Option<&nvf_play::sim::SimState>,
    hide: &[String],
    models: &mut ModelCtx,
    emittance: &mut EmittanceState,
    allow_shadows: bool,
    allow_persistent: bool,
    allow_enable_parent: bool,
    allow_cont_furn: bool,
    allow_scripted_rigid: bool,
    transparent_max_radius: Option<f32>,
    out: &mut Vec<BatchItem>,
) -> Option<CollectedStatic> {
    // 1. Only pure static / static-collection records (or rigid non-animated CONT/FURN/MSTT/ACTI
    //    and static teleport DOORs for witness-backed GPU offload, guarded by `Changed<Transform>`
    //    dynamic fallback).
    let sig_ok = matches!(&base.sig, b"STAT" | b"SCOL")
        || (allow_cont_furn
            && (matches!(&base.sig, b"CONT" | b"FURN" | b"MSTT" | b"ACTI")
                || (&base.sig == b"DOOR" && p.teleport)));
    if !sig_ok {
        return None;
    }
    // 2. Exclude deleted, disabled, and (unless shadow-only) enable-parented / persistent refs.
    if p.deleted() || !enabled || p.initially_disabled() {
        REJ_DISABLED.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    if !allow_enable_parent && p.enable_parent.is_some() {
        REJ_ENABLE_PARENT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    if !allow_persistent
        && ((p.flags & FLAG_PERSISTENT) != 0
            || world.index.refs.get(&r).is_some_and(|e| e.persistent))
    {
        REJ_PERSISTENT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // 3. Exclude any ref with live script movement or scale overrides.
    if sim.is_some_and(|s| s.moved_pose(r).is_some() || s.script_scale(r).is_some()) {
        REJ_MOVED_SCALED.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // 4. Exclude diagnostic hide patterns and light fixtures (`LightFixture` marker).
    let lower = path.to_ascii_lowercase();
    if hide.iter().any(|h| lower.contains(h.as_str())) || crate::light_shadows::is_fixture_model(path) {
        REJ_FIXTURE_HIDDEN.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // 5. Exclude destructible base forms always; exclude scripted base forms unless
    //    witness-backed rigid GPU offload is enabled (where non-rigged scripted props such as
    //    harvestable flora/activators keep a headless `RefVisual` witness with O(1) visibility
    //    sync and automatic ECS respawn on move/fade/texture-swap/model-swap).
    let is_scripted = base_has_script(world, base.form_id);
    if base_has_dest(world, base.form_id) || (!allow_scripted_rigid && is_scripted) {
        REJ_DEST_SCRIPT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // 6. Model must already be prepared and non-skinned / non-physics-loose.
    //    Multi-shape rigged or particle-bearing NIFs (e.g. a 40-shape building with 1 spinning
    //    fan, blinking sign, or chimney smoke emitter) split per shape: animated sub-trees stay
    //    on the ECS rig/emitter while static sub-shapes batch and GPU-shadow cleanly.
    //    Scripted props with a rig (e.g. animated activators playing sequences) stay on ECS.
    let model = models.model_swapped(path, false, alt_textures)?;
    if model.shapes.is_empty() || model.skinned > 0 || model.jointed || model.loose {
        REJ_RIG_ANIM.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    if is_scripted && model.rig.is_some() {
        REJ_DEST_SCRIPT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let anim_blocks = model.rig.as_ref().map(|rig| rig.animated_shape_blocks());
    // 7. Per-shape static eligibility: collect every non-animated opaque/mask `static_cpu` shape
    //    (and local transparent decals/panes when enabled) that is not under a billboard or
    //    damage-stage node, leaving animated/transparent/billboard/emitter parts on ECS.
    let total_shapes = model.shapes.len();
    let has_addon = model.nodes.iter().any(|n| n.addon.is_some())
        || model.particles
        || model.rig.is_some();
    let mut mask = vec![false; total_shapes];
    let mut shape_indices = Vec::with_capacity(total_shapes);
    let mut skipped_by_anim = 0usize;
    for (idx, s) in model.shapes.iter().enumerate() {
        if anim_blocks.as_ref().is_some_and(|b| b.contains(&s.block)) {
            skipped_by_anim += 1;
            continue;
        }
        let (static_cpu, is_transparent) = if let Some(cpu) = s.static_cpu.as_ref() {
            (cpu, false)
        } else if transparent_max_radius.is_some() {
            let Some(tcpu) = s.trans_cpu.as_ref() else {
                continue;
            };
            (tcpu, true)
        } else {
            continue;
        };
        if shape_under_special_node(&model.nodes, s.node) {
            continue;
        }
        let geom = Arc::clone(static_cpu);
        let transform = rt * s.transform;
        let max_scale = transform
            .matrix3
            .x_axis
            .length()
            .max(transform.matrix3.y_axis.length())
            .max(transform.matrix3.z_axis.length());
        let world_radius = geom.radius * max_scale;
        if is_transparent && transparent_max_radius.is_some_and(|max_r| world_radius > max_r) {
            continue;
        }
        let material = p
            .emittance
            .filter(|_| s.external_emittance)
            .and_then(|x| emittance.material(world, &mut models.materials, &s.material, x))
            .unwrap_or_else(|| s.material.clone());
        let cast_shadow = !is_transparent && allow_shadows && world_radius >= SMALL_OUTER_SHADOW_RADIUS;
        let mat_ref = models.materials.get(&material);
        let is_alpha_mask = !is_transparent
            && mat_ref.is_some_and(|m| matches!(m.base.alpha_mode, AlphaMode::Mask(_)));
        // Matches `mesh_terrain_blend::ReferenceFacts` (#2661): rigged or particle-bearing NIFs
        // are never terrain-blended, so their static split shapes stay eligible for entity-less
        // `OuterWorldGpu` even while mesh-terrain-blend is enabled.
        let blend_eligible = !is_transparent
            && model.rig.is_none()
            && !model.particles
            && !s.external_emittance
            && mat_ref.is_some_and(|m| crate::mesh_terrain_blend::material_reasons(m) == 0);
        out.push(BatchItem {
            mesh: s.mesh.clone(),
            geom,
            material,
            transform,
            cast_shadow,
            is_alpha_mask,
            is_transparent,
            blend_eligible,
            gpu_shadow: false,
        });
        mask[idx] = true;
        shape_indices.push(idx);
    }
    if shape_indices.is_empty() {
        if skipped_by_anim > 0 {
            REJ_RIG_ANIM.fetch_add(1, Ordering::Relaxed);
        } else {
            REJ_TRANSPARENT.fetch_add(1, Ordering::Relaxed);
        }
        return None;
    }
    Some(CollectedStatic {
        collected: shape_indices.len(),
        total_shapes,
        shape_indices,
        mask,
        has_addon,
    })
}

/// Kick off an async merge job on `nvf_assets::read_pool` (outer ring / distant).
pub fn spawn_merge_task(items: Vec<BatchItem>) -> BatchTask {
    nvf_assets::read_pool::read_pool().spawn(async move { build_cell_batches(items) })
}

/// Kick off an async merge job on `nvf_assets::read_pool` for an active exterior cell.
pub fn spawn_active_merge_task(items: Vec<BatchItem>) -> BatchTask {
    nvf_assets::read_pool::read_pool().spawn(async move { build_active_cell_batches(items) })
}

/// Merge `items` for outer-ring / distant cells into per-`(subcell, cast_shadow, material,
/// attr_mask)` meshes capped at [`MAX_BATCH_VERTS`].
pub fn build_cell_batches(items: Vec<BatchItem>) -> BatchResult {
    build_cell_batches_inner(items, false, MIN_BATCH_ITEMS, false)
}

/// Merge `items` for an active exterior cell: merges both opaque and `AlphaMode::Mask`
/// static shapes sharing `(subcell, cast_shadow, blend_eligible, gpu_shadow, material,
/// attr_mask)` into 2×2 sub-quadrants (when GPU shadows handle shadow culling) or 4×4
/// sub-quadrants (when CPU shadows are active), collapsing thousands of active `STAT`/`SCOL`
/// ECS entities while preserving `mesh_terrain_blend` and HW RTGI BLAS/TLAS parity.
pub fn build_active_cell_batches(items: Vec<BatchItem>) -> BatchResult {
    build_cell_batches_inner(items, true, ACTIVE_MIN_BATCH_ITEMS, true)
}

fn build_cell_batches_inner(
    items: Vec<BatchItem>,
    merge_alpha_mask: bool,
    min_batch_items: usize,
    active_subcells: bool,
) -> BatchResult {
    if items.is_empty() {
        return BatchResult { batches: Vec::new(), passthrough: Vec::new() };
    }
    type BucketKey = (u8, bool, bool, bool, AssetId<NifMaterial>, u8);
    let mut buckets: HashMap<BucketKey, Vec<BatchItem>> = HashMap::new();
    let mut passthrough = Vec::new();
    for item in items {
        if !merge_alpha_mask && item.is_alpha_mask {
            passthrough.push(item);
            continue;
        }
        let subcell = if item.is_transparent {
            let c = item.transform.transform_point3(item.geom.center);
            if active_subcells {
                let sx = (c.x / TRANSPARENT_SUBCELL_SIZE).floor().clamp(0.0, 7.0) as u8;
                let sy = (c.y / TRANSPARENT_SUBCELL_SIZE).floor().clamp(0.0, 7.0) as u8;
                0x40 | (sy << 3) | sx
            } else {
                let sx = (c.x / RING_TRANSPARENT_SUBCELL_SIZE).floor().clamp(0.0, 1.0) as u8;
                let sy = (c.y / RING_TRANSPARENT_SUBCELL_SIZE).floor().clamp(0.0, 1.0) as u8;
                0x80 | (sy << 1) | sx
            }
        } else if item.cast_shadow {
            let c = item.transform.transform_point3(item.geom.center);
            let sx = (c.x / SHADOW_SUBCELL_SIZE).floor().clamp(0.0, 3.0) as u8;
            let sy = (c.y / SHADOW_SUBCELL_SIZE).floor().clamp(0.0, 3.0) as u8;
            (sy << 2) | sx
        } else if active_subcells {
            let c = item.transform.transform_point3(item.geom.center);
            let sx = (c.x / ACTIVE_SUBCELL_SIZE).floor().clamp(0.0, 1.0) as u8;
            let sy = (c.y / ACTIVE_SUBCELL_SIZE).floor().clamp(0.0, 1.0) as u8;
            (sy << 1) | sx
        } else {
            0
        };
        let attr_mask = u8::from(item.geom.uvs.is_some())
            | (u8::from(item.geom.colors.is_some()) << 1)
            | (u8::from(item.geom.tangents.is_some()) << 2);
        let blend_key = active_subcells && item.blend_eligible;
        buckets
            .entry((subcell, item.cast_shadow, blend_key, item.gpu_shadow, item.material.id(), attr_mask))
            .or_default()
            .push(item);
    }

    let mut batches = Vec::new();
    for ((subcell, cast_shadow, blend_eligible, gpu_shadow, _, attr_mask), mut group) in buckets {
        // Outer-ring transparent buckets (subcell >= 0x40) merge 2+ shapes sharing a material
        // so pairs of distant decals/windows collapse immediately.
        let min_items = if subcell >= 0x40 {
            min_batch_items.min(ACTIVE_MIN_BATCH_ITEMS)
        } else {
            min_batch_items
        };
        if group.len() < min_items {
            passthrough.append(&mut group);
            continue;
        }
        let has_uv = (attr_mask & 1) != 0;
        let has_color = (attr_mask & 2) != 0;
        let has_tangent = (attr_mask & 4) != 0;
        let material = group[0].material.clone();

        let mut start = 0usize;
        while start < group.len() {
            let mut verts = 0usize;
            let mut idxs = 0usize;
            let mut end = start;
            while end < group.len() {
                let v = group[end].geom.positions.len();
                if end > start && verts + v > MAX_BATCH_VERTS {
                    break;
                }
                verts += v;
                idxs += group[end].geom.indices.len();
                end += 1;
            }
            if end - start < min_items {
                for item in group.drain(start..end) {
                    passthrough.push(item);
                }
                // `drain` removed `start..end`; remaining items shifted down to `start`.
                continue;
            }
            if let Some(batch) = merge_slice(
                &group[start..end],
                material.clone(),
                cast_shadow,
                blend_eligible,
                gpu_shadow,
                verts,
                idxs,
                has_uv,
                has_color,
                has_tangent,
            ) {
                batches.push(batch);
            }
            start = end;
        }
    }
    BatchResult { batches, passthrough }
}

#[allow(clippy::too_many_arguments)]
fn merge_slice(
    slice: &[BatchItem],
    material: Handle<NifMaterial>,
    cast_shadow: bool,
    blend_eligible: bool,
    gpu_shadow: bool,
    vert_cap: usize,
    idx_cap: usize,
    has_uv: bool,
    has_color: bool,
    has_tangent: bool,
) -> Option<BuiltBatch> {
    if vert_cap < 3 || idx_cap < 3 {
        return None;
    }
    let mut positions = Vec::with_capacity(vert_cap);
    let mut normals = Vec::with_capacity(vert_cap);
    let mut uvs = has_uv.then(|| Vec::with_capacity(vert_cap));
    let mut colors = has_color.then(|| Vec::with_capacity(vert_cap));
    let mut tangents = has_tangent.then(|| Vec::with_capacity(vert_cap));
    let mut indices = Vec::with_capacity(idx_cap);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);

    for item in slice {
        let g = &item.geom;
        let base = positions.len() as u32;
        let m = item.transform;
        let det = m.matrix3.determinant();
        let flipped = det < 0.0;
        let normal_mat = if det.abs() > 1e-12 {
            m.matrix3.inverse().transpose()
        } else {
            m.matrix3
        };

        for &p in &g.positions {
            let wp = m.transform_point3(Vec3::from_array(p));
            lo = lo.min(wp);
            hi = hi.max(wp);
            positions.push(wp.to_array());
        }
        for &n in &g.normals {
            let wn = normal_mat * Vec3::from_array(n);
            let len = wn.length();
            let out_n = if len > 1e-8 { wn / len } else { Vec3::Z };
            normals.push(out_n.to_array());
        }
        if let (Some(dst), Some(src)) = (uvs.as_mut(), g.uvs.as_ref()) {
            dst.extend_from_slice(src);
        }
        if let (Some(dst), Some(src)) = (colors.as_mut(), g.colors.as_ref()) {
            dst.extend_from_slice(src);
        }
        if let (Some(dst), Some(src)) = (tangents.as_mut(), g.tangents.as_ref()) {
            let sign = if flipped { -1.0 } else { 1.0 };
            for &t in src {
                let wt = m.matrix3 * Vec3::new(t[0], t[1], t[2]);
                let len = wt.length();
                let dir = if len > 1e-8 { wt / len } else { Vec3::X };
                dst.push([dir.x, dir.y, dir.z, t[3] * sign]);
            }
        }
        if flipped {
            for tri in g.indices.as_chunks::<3>().0 {
                indices.push(base + tri[0]);
                indices.push(base + tri[2]);
                indices.push(base + tri[1]);
            }
        } else {
            for &idx in &g.indices {
                indices.push(base + idx);
            }
        }
    }

    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    if let Some(uvs) = uvs {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    }
    if let Some(colors) = colors {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    if let Some(tangents) = tangents {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    }
    mesh.insert_indices(Indices::U32(indices));

    Some(BuiltBatch {
        mesh,
        material,
        aabb: Aabb::from_min_max(lo, hi),
        cast_shadow,
        blend_eligible,
        gpu_shadow,
    })
}

/// Marker placed on merged or passthrough `Mesh3d` entities spawned by `static_batch.rs`.
#[derive(Component)]
pub struct StaticBatchMesh;

/// Spawn completed [`BatchResult`] (merged batches + shared-mesh passthrough items) as
/// draw-only children of `parent`.
pub fn spawn_built_batches(
    commands: &mut Commands,
    parent: Entity,
    result: BatchResult,
    meshes: &mut Assets<Mesh>,
) {
    for batch in result.batches {
        let mesh = meshes.add(batch.mesh);
        let mut ec = commands.spawn((
            Name::new("Static batch"),
            Mesh3d(mesh),
            MeshMaterial3d(batch.material),
            Transform::IDENTITY,
            batch.aabb,
            nvf_play::DrawOnly,
            StaticBatchMesh,
            ChildOf(parent),
        ));
        if !batch.cast_shadow {
            ec.insert(NotShadowCaster);
        }
    }
    for item in result.passthrough {
        let mut ec = commands.spawn((
            Mesh3d(item.mesh),
            MeshMaterial3d(item.material),
            Transform::from_matrix(Mat4::from(item.transform)),
            nvf_play::DrawOnly,
            StaticBatchMesh,
            ChildOf(parent),
        ));
        if !item.cast_shadow {
            ec.insert(NotShadowCaster);
        }
    }
}

/// Spawn completed active exterior cell [`BatchResult`] under `parent` (`CellEntity`),
/// preserving `mesh_terrain_blend::BlendShape` and Phase 3 `GpuStaticShadowCaster` tags.
pub fn spawn_active_batches(
    commands: &mut Commands,
    parent: Entity,
    result: BatchResult,
    meshes: &mut Assets<Mesh>,
) {
    for batch in result.batches {
        let mesh = meshes.add(batch.mesh);
        let orig_mat = batch.material.clone();
        let mut ec = commands.spawn((
            Name::new("Active static batch"),
            Mesh3d(mesh),
            MeshMaterial3d(batch.material),
            Transform::IDENTITY,
            batch.aabb,
            StaticBatchMesh,
            ChildOf(parent),
        ));
        if batch.blend_eligible {
            ec.insert(crate::mesh_terrain_blend::BlendShape::new(orig_mat));
        }
        if !batch.cast_shadow {
            ec.insert(NotShadowCaster);
        }
        if batch.gpu_shadow {
            ec.insert(crate::static_shadows_gpu::GpuStaticShadowCaster);
        }
    }
    for item in result.passthrough {
        let orig_mat = item.material.clone();
        let mut ec = commands.spawn((
            Mesh3d(item.mesh),
            MeshMaterial3d(item.material),
            Transform::from_matrix(Mat4::from(item.transform)),
            StaticBatchMesh,
            ChildOf(parent),
        ));
        if item.blend_eligible {
            ec.insert(crate::mesh_terrain_blend::BlendShape::new(orig_mat));
        }
        if !item.cast_shadow {
            ec.insert(NotShadowCaster);
        }
        if item.gpu_shadow {
            ec.insert(crate::static_shadows_gpu::GpuStaticShadowCaster);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn tri_geom(with_uv: bool, with_tangent: bool) -> Arc<StaticShapeCpu> {
        Arc::new(StaticShapeCpu {
            positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: with_uv.then(|| vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            colors: None,
            tangents: with_tangent.then(|| vec![[1.0, 0.0, 0.0, 1.0]; 3]),
            leaf_corners: None,
            indices: vec![0, 1, 2],
            center: Vec3::new(3.33, 3.33, 0.0),
            radius: 7.07,
            bounds_pad: 0.0,
        })
    }

    #[test]
    fn merges_buckets_at_or_above_threshold_and_passes_small_buckets_through() {
        let mut mats = Assets::<NifMaterial>::default();
        let mat_a = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let mat_b = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let g = tri_geom(true, true);
        let g_no_uv = tri_geom(false, false);

        let mut items = Vec::new();
        for i in 0..MIN_BATCH_ITEMS {
            items.push(BatchItem {
                mesh: Handle::default(),
                geom: g.clone(),
                material: mat_a.clone(),
                transform: Affine3A::from_translation(Vec3::new(100.0 + i as f32 * 100.0, 100.0, i as f32 * 5.0)),
                cast_shadow: true,
                is_alpha_mask: false,
                is_transparent: false,
                blend_eligible: false,
                gpu_shadow: false,
            });
        }
        // Singletons in different subcell / material / attr mask stay passthrough.
        items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_a.clone(), transform: Affine3A::from_translation(Vec3::new(3000.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false, is_transparent: false, blend_eligible: false, gpu_shadow: false });
        items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_b.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false, is_transparent: false, blend_eligible: false, gpu_shadow: false });
        items.push(BatchItem { mesh: Handle::default(), geom: g_no_uv, material: mat_a.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false, is_transparent: false, blend_eligible: false, gpu_shadow: false });
        // Alpha-masked items stay unmerged passthrough on CPU fallback even when >= MIN_BATCH_ITEMS.
        for _ in 0..MIN_BATCH_ITEMS {
            items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_a.clone(), transform: Affine3A::IDENTITY, cast_shadow: false, is_alpha_mask: true, is_transparent: false, blend_eligible: false, gpu_shadow: false });
        }

        let res = build_cell_batches(items);
        assert_eq!(res.batches.len(), 1, "bucket with MIN_BATCH_ITEMS merges into one batch");
        assert_eq!(res.passthrough.len(), 3 + MIN_BATCH_ITEMS, "singletons and alpha-masked shapes stay passthrough");
        let merged = &res.batches[0];
        assert_eq!(merged.mesh.count_vertices(), 3 * MIN_BATCH_ITEMS);
        assert_eq!(merged.material.id(), mat_a.id());
        let Indices::U32(idx) = merged.mesh.indices().unwrap() else { panic!("expected U32 indices") };
        assert_eq!(idx.len(), 3 * MIN_BATCH_ITEMS);
        assert!((merged.aabb.min().x - 100.0).abs() < 1e-3);
        assert!((merged.aabb.max().x - (100.0 + (MIN_BATCH_ITEMS - 1) as f32 * 100.0 + 10.0)).abs() < 1e-3);
    }

    #[test]
    fn negative_scale_flips_winding_and_tangent_handedness() {
        let mut mats = Assets::<NifMaterial>::default();
        let mat = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let g = tri_geom(true, true);
        let mirror = Affine3A::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let items: Vec<_> = (0..MIN_BATCH_ITEMS)
            .map(|_| BatchItem {
                mesh: Handle::default(),
                geom: g.clone(),
                material: mat.clone(),
                transform: mirror,
                cast_shadow: false,
                is_alpha_mask: false,
                is_transparent: false,
                blend_eligible: false,
                gpu_shadow: false,
            })
            .collect();
        let res = build_cell_batches(items);
        assert_eq!(res.batches.len(), 1);
        let Indices::U32(idx) = res.batches[0].mesh.indices().unwrap() else { panic!("expected U32 indices") };
        assert_eq!(&idx[..3], &[0, 2, 1], "winding swapped for negative determinant");
        let VertexAttributeValues::Float32x4(tans) = res.batches[0].mesh.attribute(Mesh::ATTRIBUTE_TANGENT).unwrap() else { panic!("expected tangents") };
        assert_eq!(tans[0][3], -1.0, "tangent handedness flipped");
    }

    #[test]
    fn active_cell_batches_merge_alpha_mask_into_2x2_quadrants_and_preserve_blend_and_gpu_shadow_tags() {
        let mut mats = Assets::<NifMaterial>::default();
        let mat_opaque = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let mat_mask = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial {
            alpha_mode: AlphaMode::Mask(0.5),
            ..default()
        }));
        let g = tri_geom(true, true);

        let items = vec![
            // Quadrant (0, 0): 2 opaque blendable GPU-shadow items -> merge into 1 batch.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_opaque.clone(), transform: Affine3A::from_translation(Vec3::new(200.0, 200.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: false, blend_eligible: true, gpu_shadow: true },
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_opaque.clone(), transform: Affine3A::from_translation(Vec3::new(900.0, 400.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: false, blend_eligible: true, gpu_shadow: true },
            // Quadrant (1, 0): 2 alpha-mask blendable GPU-shadow items -> ALSO merge in active cells.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_mask.clone(), transform: Affine3A::from_translation(Vec3::new(2500.0, 200.0, 0.0)), cast_shadow: false, is_alpha_mask: true, is_transparent: false, blend_eligible: true, gpu_shadow: true },
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_mask.clone(), transform: Affine3A::from_translation(Vec3::new(3200.0, 400.0, 0.0)), cast_shadow: false, is_alpha_mask: true, is_transparent: false, blend_eligible: true, gpu_shadow: true },
            // Quadrant (1, 1): 1 singleton -> passthrough.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_opaque.clone(), transform: Affine3A::from_translation(Vec3::new(3000.0, 3000.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: false, blend_eligible: false, gpu_shadow: true },
        ];
        let res = build_active_cell_batches(items);
        assert_eq!(res.batches.len(), 2, "opaque + alpha-mask pairs each merge in active cells");
        assert_eq!(res.passthrough.len(), 1, "singleton in quadrant (1,1) stays passthrough");
        assert!(res.batches.iter().all(|b| b.blend_eligible && b.gpu_shadow && !b.cast_shadow));
    }

    #[test]
    fn transparent_decals_batch_within_512u_subcells_and_stay_split_across_subcells() {
        let mut mats = Assets::<NifMaterial>::default();
        let mat_blend = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..default()
        }));
        let g = tri_geom(true, false);
        let items = vec![
            // Subcell (0, 0): 2 same-material decals -> merge into 1 batch.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(350.0, 200.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
            // Subcell (2, 0): 1 decal >512u away -> stays passthrough for tight depth sorting.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(1200.0, 100.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
        ];
        let res = build_active_cell_batches(items);
        assert_eq!(res.batches.len(), 1, "two nearby decals in same 512u subcell merge");
        assert_eq!(res.passthrough.len(), 1, "distant decal in separate 512u subcell stays unmerged");
        assert!(!res.batches[0].cast_shadow && !res.batches[0].gpu_shadow && !res.batches[0].blend_eligible);
    }

    #[test]
    fn ring_transparents_batch_into_2048u_quadrants_and_never_cast_shadows() {
        let mut mats = Assets::<NifMaterial>::default();
        let mat_blend = mats.add(nvf_assets::nif_material::nif_material(StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..default()
        }));
        let g = tri_geom(true, false);
        let items = vec![
            // Quadrant (0, 0): 2 distant decals 1200u apart -> merge in 2048u outer-ring quadrant.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(1300.0, 800.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
            // Quadrant (1, 0): 1 singleton decal -> stays passthrough.
            BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_blend.clone(), transform: Affine3A::from_translation(Vec3::new(2600.0, 100.0, 0.0)), cast_shadow: false, is_alpha_mask: false, is_transparent: true, blend_eligible: false, gpu_shadow: false },
        ];
        let res = build_cell_batches(items);
        assert_eq!(res.batches.len(), 1, "two outer-ring decals in same 2048u quadrant merge");
        assert_eq!(res.passthrough.len(), 1, "singleton outer-ring decal stays passthrough");
        assert!(!res.batches[0].cast_shadow);
    }

    #[test]
    fn shape_under_special_node_detects_billboard_and_damage_ancestors() {
        use nvf_assets::model::ModelNode;
        let nodes = vec![
            ModelNode { name: Some("root_child".into()), parent: None, local: Affine3A::IDENTITY, billboard: None, addon: None, damage_stages: None },
            ModelNode { name: Some("bill".into()), parent: Some(0), local: Affine3A::IDENTITY, billboard: Some(1), addon: None, damage_stages: None },
            ModelNode { name: Some("bill_leaf".into()), parent: Some(1), local: Affine3A::IDENTITY, billboard: None, addon: None, damage_stages: None },
            ModelNode { name: Some("dmg".into()), parent: Some(0), local: Affine3A::IDENTITY, billboard: None, addon: None, damage_stages: Some((1, 2)) },
        ];
        assert!(!shape_under_special_node(&nodes, None));
        assert!(!shape_under_special_node(&nodes, Some(0)));
        assert!(shape_under_special_node(&nodes, Some(1)));
        assert!(shape_under_special_node(&nodes, Some(2)));
        assert!(shape_under_special_node(&nodes, Some(3)));

        let full = CollectedStatic { collected: 3, total_shapes: 3, shape_indices: vec![0, 1, 2], mask: vec![true; 3], has_addon: false };
        assert!(full.all_handled());
        let with_addon = CollectedStatic { has_addon: true, ..full };
        assert!(!with_addon.all_handled(), "addon emitters require spawn_model_inner to still run");
        let mixed = CollectedStatic { collected: 2, total_shapes: 3, shape_indices: vec![0, 2], mask: vec![true, false, true], has_addon: false };
        assert!(!mixed.all_handled());
    }
}
