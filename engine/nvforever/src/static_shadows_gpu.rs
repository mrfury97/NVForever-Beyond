//! GPU-culled indirect static shadow passes (Phase 3 of CPU -> GPU rendering offload).
//!
//! Eliminates Bevy's CPU shadow visibility walks (`check_dir_light_mesh_visibility` across 4
//! directional sun cascades and `light_shadow_casters.rs` / ALCS point & spot cube faces) for
//! strictly-static world geometry by reusing Phase 2's persistent GPU mega-buffer, instance
//! SSBO, material SSBO, cell SSBO, and bindless texture heap (`OuterWorldGpuState` /
//! `OuterWorldGpuBuffers`).
//!
//! Architecture:
//!   - Active `5x5` exterior cells and interior cells register strictly-whitelisted static
//!     `STAT`/`SCOL` shapes (via `static_batch::try_collect_static_ref`) into `OuterWorldGpuState`
//!     with `INST_FLAG_SHADOW_ONLY` (skipped by main-camera `outer_world_cull.wgsl`), tagging
//!     their spawned ECS `Mesh3d` entities with `(NotShadowCaster, GpuStaticShadowCaster)`.
//!   - Outer-ring `9x9` cells (`full_detail.rs`) also route shadow-casting shapes into the same
//!     GPU arenas when `static_shadows_gpu_enabled` is true.
//!   - `NvfStaticShadowPassHook` integrates directly into `bevy_pbr::render::light::per_view_shadow_pass`:
//!     - Upfront before opening the shadow render loops (skipping `ArmsShade`, non-world
//!       `RenderLayers`, late occlusion passes, and ALCS composited dynamic-only faces),
//!       `static_shadow_cull.wgsl` runs ONE batched multi-view compute dispatch over the compact
//!       `shadow_caster_indices` SSBO, loading each caster's instance and cell once into registers
//!       and culling it against up to `MAX_BATCHED_SHADOW_VIEWS` active shadow views in one pass
//!       (one `clear_buffer` + one dispatch + one compute->draw barrier instead of per-view flushes).
//!     - Inside each shadow `RenderPass` right after `shadow_phase.render(...)`,
//!       4 `multi_draw_indexed_indirect_count` calls rasterize that view's compacted buckets directly
//!       with 1:1 `Depth32Float`, reverse-Z `GreaterEqual`, zero depth bias, and native
//!       `DEPTH_CLIP_CONTROL` (`unclipped_depth`) parity with Bevy's shadow pipelines.
//!   - Fully gated on `GpuOffloadCaps::static_shadows_gpu_enabled` (`NVF_GPU_STATIC_SHADOWS=0|1`).
//!     When disabled, zero entities are tagged `NotShadowCaster` and zero GPU buffers, pipelines,
//!     or shadow hooks are created.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::camera::visibility::RenderLayers;
use bevy::pbr::{
    ExtractedPointLight, LightEntity, NvfStaticShadowPassHook, CORE_3D_SHADOW_MAP_FORMAT,
};
use bevy::prelude::*;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer,
    BufferDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId,
    CompareFunction, ComputePassDescriptor, ComputePipelineDescriptor, DepthBiasState,
    DepthStencilState, Face, FragmentState, FrontFace, IndexFormat, MultisampleState,
    PipelineCache, PrimitiveState, PrimitiveTopology, RenderPipelineDescriptor, ShaderStages,
    StencilFaceState, StencilState, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::settings::WgpuFeatures;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use crate::gpu_offload_caps::{GpuOffloadCaps, GpuOffloadEnv};
use crate::outer_world_gpu::{
    DrawIndexedIndirectArgs, OuterCellFade, OuterCellId, OuterWorldGpuBuffers, OuterWorldGpuState,
    MAX_OUTER_CELLS,
};
use crate::place_layers::{PlaceRoot, Slot};

// ---------------------------------------------------------------------------
// Capacities & constants
// ---------------------------------------------------------------------------

/// Maximum distinct shadow views recorded within a single frame (sun cascades + ALCS faces +
/// flashlights). Each view claims one slice in `cull_views_buffer` and `draw_uniform_buffer` so
/// `queue.write_buffer` never overwrites an earlier view's matrix or frustum planes.
pub const MAX_SHADOW_VIEWS_PER_FRAME: u32 = 128;
/// Maximum shadow views culled in a single batched compute dispatch (fits 4 sun cascades +
/// up to 28 hosted ALCS faces in one dispatch, zero per-view GPU barriers).
pub const MAX_BATCHED_SHADOW_VIEWS: u32 = 32;
/// Maximum distinct batched compute dispatches per frame (dynamic-offset slots in `batch_header_buffer`).
pub const MAX_BATCHES_PER_FRAME: u32 = 16;
/// Number of draw buckets per view: (opaque, alpha-mask) x (back-face culled, two-sided).
pub const SHADOW_BUCKET_COUNT: usize = 4;
/// Maximum compacted shadow draws per bucket per batched shadow view.
/// Total indirect slots = `32 * 4 * 8192 = 1_048_576` (~20.97 MB indirect args + ~4.19 MB IDs).
pub const MAX_SHADOW_DRAWS_PER_BUCKET: u32 = 8_192;

const STATIC_SHADOW_CULL_SHADER: Handle<Shader> =
    uuid_handle!("9f3c7d21-6e48-4a82-b51d-2c8e7f09a41b");
const STATIC_SHADOW_DRAW_SHADER: Handle<Shader> =
    uuid_handle!("4b8e2a57-1d93-4f6c-8a24-7e5d9c31b80e");

// ---------------------------------------------------------------------------
// Main-world components & active-cell shadow lifecycle tracker
// ---------------------------------------------------------------------------

/// Marker placed alongside `NotShadowCaster` on active-cell / interior ECS `Mesh3d` entities
/// whose static shadows are rendered by the Phase 3 GPU static shadow pass.
///
/// `light_shadow_casters.rs` (`CasterGrid`) excludes entities carrying this marker so static
/// world shapes are never filed into the CPU spatial caster grid.
#[derive(Component, Clone, Copy, Debug)]
pub struct GpuStaticShadowCaster;

/// Marker placed on a lightweight headless `RefVisual` witness entity whose opaque main-pass
/// and shadow-pass shapes are rendered by `OuterWorldGpu` (for rigid `CONT`/`FURN`/`MSTT`/`ACTI`
/// and persistent / `enable_parent` `STAT`/`SCOL`).
///
/// The witness carries `(RefVisual, merged Aabb, Transform, Visibility, NoCpuCulling)` so
/// activation picking (`PickVisuals`), console/editor selection, `Enable`/`Disable` visibility
/// toggles, `destroyed.rs` model swaps, and `codemod_content` swaps all work identically without
/// spawning CPU `Mesh3d` entities. If a script ever moves, fades, or swaps textures on the ref,
/// `sync_active_shadow_cells` hides the GPU instance in O(1), despawns the witness, and queues a
/// one-shot ECS respawn in [`GpuMainRespawnQueue`].
#[derive(Component, Clone, Copy, Debug)]
pub struct GpuOffloadedMainRef;

/// Pending `(cell_entity, ref_id)` pairs whose [`GpuOffloadedMainRef`] witness triggered a
/// dynamic fallback (runtime `SetPos`/`MoveTo`, `Fading`, or `SwapTexture`) and must be respawned
/// as full ECS `Mesh3d` entities on the next `Update`.
#[derive(Resource, Default)]
pub struct GpuMainRespawnQueue(pub Vec<(Entity, u32)>);

/// Placed on an active `5x5` exterior or interior `CellEntity` that registered shadow-only
/// static geometry into [`OuterWorldGpuState`].
#[derive(Component, Clone, Copy, Debug)]
pub struct GpuStaticShadowCell {
    pub cell_id: OuterCellId,
}

/// Main-world map from active/interior `CellEntity` -> its GPU shadow cell slot (`OuterCellId`).
#[derive(Resource, Default)]
pub struct ActiveShadowCellTracker {
    pub by_entity: HashMap<Entity, OuterCellId>,
}

impl ActiveShadowCellTracker {
    /// Return the existing [`OuterCellId`] for `cell_e`, or lazily allocate one and attach
    /// [`GpuStaticShadowCell`] to `cell_e`.
    pub fn get_or_alloc(
        &mut self,
        commands: &mut Commands,
        cell_e: Entity,
        outer_gpu: &mut OuterWorldGpuState,
    ) -> Option<OuterCellId> {
        if let Some(&cid) = self.by_entity.get(&cell_e) {
            return Some(cid);
        }
        let cid = outer_gpu.alloc_cell()?;
        self.by_entity.insert(cell_e, cid);
        commands.entity(cell_e).insert(GpuStaticShadowCell { cell_id: cid });
        Some(cid)
    }

    /// Hide a reference's shadow-only GPU instances inside `cell_e` (e.g. when a runtime
    /// model override replaces its model in `destroyed.rs`).
    pub fn hide_ref(&self, cell_e: Entity, ref_id: u32, outer_gpu: &mut OuterWorldGpuState) {
        if let Some(&cid) = self.by_entity.get(&cell_e) {
            outer_gpu.hide_ref_in_cell(cid, ref_id);
        }
    }
}

/// Convert seamless-doors [`Slot`] into the GPU `GpuOuterCell::place_slot` index (`0..=2`).
#[inline]
pub const fn place_slot_index(slot: Slot) -> u32 {
    match slot {
        Slot::A => 0,
        Slot::B => 1,
        Slot::C => 2,
    }
}

/// Synchronize active/interior shadow cell visibility, individual persistent/static ref
/// `Visibility` toggles, runtime `Transform` move fallback, seamless-doors place slots, and
/// guaranteed zero-leak cell freeing whenever any `CellEntity` despawns.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync_active_shadow_cells(
    mut commands: Commands,
    mut outer_gpu: Option<ResMut<OuterWorldGpuState>>,
    mut tracker: ResMut<ActiveShadowCellTracker>,
    mut removed: RemovedComponents<GpuStaticShadowCell>,
    cells: Query<(&GpuStaticShadowCell, &Visibility, Option<&ChildOf>)>,
    roots: Query<&PlaceRoot>,
    changed_refs: Query<
        (&nvf_play::RefVisual, &Visibility, &ChildOf),
        (With<GpuStaticShadowCaster>, Changed<Visibility>),
    >,
    moved_refs: Query<
        (Entity, &nvf_play::RefVisual, &ChildOf, Has<GpuOffloadedMainRef>),
        (
            With<GpuStaticShadowCaster>,
            Or<(Changed<Transform>, Added<nvf_play::fade::Fading>)>,
        ),
    >,
    added_shadow: Query<(), Added<GpuStaticShadowCaster>>,
    parents: Query<&ChildOf>,
    shadow_cells: Query<&GpuStaticShadowCell>,
    mut respawn: Option<ResMut<GpuMainRespawnQueue>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut last_swap_gen: Local<u64>,
    main_witnesses: Query<(Entity, &nvf_play::RefVisual, &ChildOf), With<GpuOffloadedMainRef>>,
    added_witnesses: Query<(Entity, &nvf_play::RefVisual, &ChildOf), Added<GpuOffloadedMainRef>>,
) {
    let Some(outer_gpu) = outer_gpu.as_deref_mut() else {
        removed.clear();
        return;
    };
    if !outer_gpu.static_shadows_enabled() {
        removed.clear();
        return;
    }

    for despawned in removed.read() {
        if let Some(cid) = tracker.by_entity.remove(&despawned) {
            outer_gpu.free_cell(cid);
        }
    }

    for (cell, vis, parent) in &cells {
        let slot = parent
            .and_then(|p| roots.get(p.parent()).ok())
            .map_or(0, |r| place_slot_index(r.slot));
        if *vis == Visibility::Hidden {
            outer_gpu.update_cell_slot(cell.cell_id, OuterCellFade::Hidden, false, slot);
        } else {
            outer_gpu.update_cell_slot(
                cell.cell_id,
                OuterCellFade::RingOwn(crate::fade::STEPS),
                true,
                slot,
            );
        }
    }

    for (rv, vis, child_of) in &changed_refs {
        let mut cur = child_of.parent();
        for _ in 0..4 {
            if let Ok(cell) = shadow_cells.get(cur) {
                outer_gpu.set_ref_hidden_in_cell(cell.cell_id, rv.0, *vis == Visibility::Hidden);
                break;
            }
            if let Ok(next) = parents.get(cur) {
                cur = next.parent();
            } else {
                break;
            }
        }
    }

    // Safety net: if a script or physics ever mutates `Transform` or starts `Fading` on a
    // GPU-offloaded entity after spawn, hide its GPU instances in O(1). For shadow-only ECS
    // entities, return them to dynamic CPU shadows immediately; for headless main-pass witnesses
    // (`GpuOffloadedMainRef`), despawn the witness and queue an ECS respawn.
    for (e, rv, child_of, is_main_witness) in &moved_refs {
        if added_shadow.contains(e) {
            continue;
        }
        let mut cur = child_of.parent();
        let mut cell_entity = None;
        for _ in 0..4 {
            if let Ok(cell) = shadow_cells.get(cur) {
                outer_gpu.set_ref_hidden_in_cell(cell.cell_id, rv.0, true);
                cell_entity = Some(cur);
                break;
            }
            if let Ok(next) = parents.get(cur) {
                cur = next.parent();
            } else {
                break;
            }
        }
        if is_main_witness {
            commands.entity(e).try_despawn();
            if let (Some(ce), Some(q)) = (cell_entity, respawn.as_deref_mut()) {
                q.0.push((ce, rv.0));
            }
        } else {
            commands
                .entity(e)
                .remove::<(bevy::light::NotShadowCaster, GpuStaticShadowCaster)>();
        }
    }

    // Safety net for runtime `SwapTexture` calls on witness-backed GPU refs (e.g. Rorschach
    // cards, end slides): O(1) generation check when unchanged.
    if let Some(swaps) = script
        .as_deref()
        .and_then(|s| s.rt.as_ref())
        .map(|rt| &rt.game.texture_swaps)
    {
        if !swaps.by_ref.is_empty() {
            let gen_changed = swaps.generation != *last_swap_gen;
            if gen_changed {
                *last_swap_gen = swaps.generation;
                for (e, rv, child_of) in &main_witnesses {
                    if !swaps.by_ref.contains_key(&fnv_sim::FormId(rv.0)) {
                        continue;
                    }
                    let cell_e = child_of.parent();
                    if let Ok(cell) = shadow_cells.get(cell_e) {
                        outer_gpu.set_ref_hidden_in_cell(cell.cell_id, rv.0, true);
                    }
                    commands.entity(e).try_despawn();
                    if let Some(q) = respawn.as_deref_mut() {
                        q.0.push((cell_e, rv.0));
                    }
                }
            } else {
                for (e, rv, child_of) in &added_witnesses {
                    if !swaps.by_ref.contains_key(&fnv_sim::FormId(rv.0)) {
                        continue;
                    }
                    let cell_e = child_of.parent();
                    if let Ok(cell) = shadow_cells.get(cell_e) {
                        outer_gpu.set_ref_hidden_in_cell(cell.cell_id, rv.0, true);
                    }
                    commands.entity(e).try_despawn();
                    if let Some(q) = respawn.as_deref_mut() {
                        q.0.push((cell_e, rv.0));
                    }
                }
            }
        }
    }
}

/// Respawn any [`GpuOffloadedMainRef`] whose runtime `Transform`, `Fading`, or `SwapTexture`
/// changed into full ECS `Mesh3d` entities so dynamic systems act on it normally.
/// Gated by `.run_if(|q: Res<GpuMainRespawnQueue>| !q.0.is_empty())` so steady-state cost is 0.
#[allow(clippy::too_many_arguments)]
fn respawn_gpu_main_fallbacks(
    mut commands: Commands,
    mut queue: ResMut<GpuMainRespawnQueue>,
    world: Res<crate::world::WorldData>,
    mut streamer: ResMut<crate::world::Streamer>,
    mut models: nvf_assets::model::ModelCtx,
    mut emittance: ResMut<crate::emittance::EmittanceState>,
    cells: Query<&Transform, With<crate::world::CellEntity>>,
    drawn: Query<(Entity, &nvf_play::RefVisual, &ChildOf), crate::lights::NotLightSource>,
) {
    let pending = std::mem::take(&mut queue.0);
    let mut seen = std::collections::HashSet::with_capacity(pending.len());
    for (cell_e, r) in pending {
        if !seen.insert((cell_e, r)) {
            continue;
        }
        let Ok(cell) = cells.get(cell_e) else {
            continue;
        };
        let Some(p) = world.index.placement(world.lo, world.schema, r) else {
            continue;
        };
        let Some(base) = p
            .base
            .and_then(|b| fnv_world::placed::base_object(world.lo, world.schema, b))
        else {
            continue;
        };
        // Despawn any remaining non-light child entities of `r` under `cell_e` (e.g. transparent
        // sibling shapes of a mixed NIF) before respawning the complete ECS model cleanly.
        for (e, rv, child_of) in &drawn {
            if rv.0 == r && child_of.parent() == cell_e {
                commands.entity(e).try_despawn();
            }
        }
        let base = match streamer.model_overrides.get(&r) {
            Some(m) => crate::world::base_object_with_model(base, m),
            None => base,
        };
        let rt = bevy::math::Affine3A::from_translation(-cell.translation)
            * crate::world::ref_affine(&p);
        let crate::world::Streamer { hide, stats, .. } = &mut *streamer;
        crate::world::spawn_model(
            &mut commands,
            cell_e,
            &world,
            &p,
            r,
            &base,
            rt,
            &mut models,
            &mut emittance,
            hide,
            stats,
            crate::world::SpawnMode::Full,
            false,
        );
    }
}

// ---------------------------------------------------------------------------
// GPU POD uniform structs & pure culling math
// ---------------------------------------------------------------------------

/// 32-byte per-batch dynamic uniform matching `ShadowBatchHeader` in `static_shadow_cull.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowBatchHeader {
    /// `x`: `caster_count` (len of `shadow_caster_indices`),
    /// `y`: `view_count` (`1..=MAX_BATCHED_SHADOW_VIEWS`),
    /// `z`: `view_base` (starting index into `cull_views` SSBO),
    /// `w`: `max_draws_per_bucket`.
    pub counts: [u32; 4],
    /// `x`: `cell_count` (`MAX_OUTER_CELLS`), `y/z/w`: unused.
    pub limits: [u32; 4],
}

/// 144-byte per-view cull descriptor matching `ShadowCullView` in `static_shadow_cull.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowCullView {
    /// 6 inward-facing normalized world-space frustum planes (`dot(p, n.xyz) + n.w >= 0`).
    /// For directional lights, plane 4 (near) is `[0, 0, 0, 1e30]` so casters behind the
    /// cascade near plane toward the sun are never culled.
    pub frustum_planes: [[f32; 4]; 6],
    /// `xyz`: point/spot world position; `w`: light range (`0.0` for directional lights).
    pub light_pos_range: [f32; 4],
    /// `x`: `min_radius` (`nvf_small_caster_texels * texel_size` for directional, `0.0` for local),
    /// `y`: `fixture_radius` (`128.0` for point/spot, `0.0` for directional),
    /// `z`: `fixture_margin_sq` (`256.0 = 16^2` for point/spot, `0.0` for directional),
    /// `w`: unused.
    pub params: [f32; 4],
    /// `x`: bits `0..=2` = `place_slot_mask` (`Slot::A/B/C`), bit `3` = `is_directional`;
    /// `y/z/w`: unused.
    pub flags: [u32; 4],
}

/// 112-byte draw uniform matching `ShadowDrawUniforms` in `static_shadow_draw.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowDrawUniforms {
    pub clip_from_world: [[f32; 4]; 4],
    /// `x`: `is_directional`, `y`: `emulate_unclipped_depth`, `z, w`: unused.
    pub flags: [u32; 4],
    /// Shadow light view `+X` (right) basis vector in Bevy world space (for SpeedTree leaf cards).
    pub view_right: [f32; 4],
    /// Shadow light view `+Y` (up) basis vector in Bevy world space (for SpeedTree leaf cards).
    pub view_up: [f32; 4],
}

#[inline]
fn pod_bytes<T: Copy>(v: &T) -> &[u8] {
    // SAFETY: `ShadowBatchHeader`, `ShadowCullView`, and `ShadowDrawUniforms` are `#[repr(C)]`
    // `Copy` POD structs composed exclusively of `f32`/`u32` arrays with zero padding bytes.
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

#[inline]
fn pod_slice_bytes<T: Copy>(slice: &[T]) -> &[u8] {
    // SAFETY: `ShadowCullView` is a tightly packed `#[repr(C)]` POD struct with no padding.
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

/// Extract 6 inward-facing normalized world-space frustum planes from a reverse-Z
/// `clip_from_world` matrix.
///
/// For directional orthographic cascades (`is_directional == true`), plane 4 (near plane,
/// `r3 - r2`) is pushed to `+infinity` (`[0, 0, 0, 1e30]`) matching `bevy_pbr::render::light`
/// so casters between the sun and the cascade near plane are never culled.
pub fn extract_shadow_frustum_planes(clip_from_world: Mat4, is_directional: bool) -> [[f32; 4]; 6] {
    let r0 = clip_from_world.row(0);
    let r1 = clip_from_world.row(1);
    let r2 = clip_from_world.row(2);
    let r3 = clip_from_world.row(3);
    let raw = [
        r3 + r0, // left:   x >= -w
        r3 - r0, // right:  x <=  w
        r3 + r1, // bottom: y >= -w
        r3 - r1, // top:    y <=  w
        r3 - r2, // near:   z <=  w
        r2,      // far:    z >=  0
    ];
    let mut out = [[0.0f32; 4]; 6];
    for (i, p) in raw.into_iter().enumerate() {
        if is_directional && i == 4 {
            out[i] = [0.0, 0.0, 0.0, 1.0e30];
            continue;
        }
        let len = p.truncate().length();
        out[i] = if len > 1e-8 {
            (p / len).to_array()
        } else {
            // Infinite perspective far plane (`r2 = [0, 0, 0, near]`): always inside.
            [0.0, 0.0, 0.0, 1.0]
        };
    }
    out
}

/// Compute the directional cascade small-caster cutoff radius in world units, matching
/// `bevy_light::check_dir_light_mesh_visibility` (`nvf_small_caster_texels() * cascade.texel_size`).
pub fn directional_cascade_min_radius(
    clip_from_world: Mat4,
    map_size: u32,
    small_texels: f32,
) -> f32 {
    if map_size == 0 || small_texels <= 0.0 {
        return 0.0;
    }
    let scale_x = clip_from_world.row(0).truncate().length();
    if scale_x <= 1e-8 {
        return 0.0;
    }
    let cascade_world_width = 2.0 / scale_x;
    let texel_size = cascade_world_width / map_size as f32;
    small_texels * texel_size
}

/// Compute which seamless-doors place slots (`Slot::A/B/C`, bits `0..=2`) a shadow view
/// should render static world geometry from.
///
/// Returns `0` (skip GPU static shadow pass completely) for:
///   - First-person `ArmsShade` directional light (carries `sky::ARMS_LAYER` alongside layer 0).
///   - Menu, studio, Pip-Boy, or preview lights that intersect none of `Slot::A/B/C`.
pub fn shadow_view_place_slot_mask(layers: Option<&RenderLayers>, is_directional: bool) -> u32 {
    let Some(layers) = layers else {
        return 1 << place_slot_index(Slot::A);
    };
    if is_directional && layers.intersects(&RenderLayers::layer(crate::sky::ARMS_LAYER)) {
        return 0;
    }
    let mut mask = 0u32;
    for slot in Slot::ALL {
        if layers.intersects(&RenderLayers::layer(slot.place())) {
            mask |= 1 << place_slot_index(slot);
        }
    }
    mask
}

/// CPU mirror of the sphere-vs-AABB test in `static_shadow_cull.wgsl` (used by unit tests).
#[cfg(test)]
pub fn sphere_intersects_aabb(center: Vec3, radius: f32, aabb_min: Vec3, aabb_max: Vec3) -> bool {
    let clamped = center.clamp(aabb_min, aabb_max);
    center.distance_squared(clamped) <= radius * radius
}

#[inline]
fn align_up(value: u32, alignment: u32) -> u32 {
    let a = alignment.max(1);
    (value + a - 1) & !(a - 1)
}

// ---------------------------------------------------------------------------
// Render-world resources, pipelines, and `NvfStaticShadowPassHook` callbacks
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct StaticShadowGpuResources {
    batch_header_buffer: Buffer,
    cull_views_buffer: Buffer,
    draw_uniform_buffer: Buffer,
    batch_header_stride: u32,
    draw_stride: u32,

    indirect_args_buffer: Buffer,
    bucket_counts_buffer: Buffer,
    #[allow(dead_code)]
    compacted_ids_buffer: Buffer,

    cull_bg_ro: BindGroup,
    cull_bg_rw: BindGroup,
    draw_bg_view: BindGroup,

    cull_pipeline: CachedComputePipelineId,
    dir_pipelines: [CachedRenderPipelineId; SHADOW_BUCKET_COUNT],
    local_pipelines: [CachedRenderPipelineId; SHADOW_BUCKET_COUNT],
    emulate_dir_unclipped: bool,

    frame_view_slot: AtomicU32,
    frame_batch_slot: AtomicU32,
}

fn init_static_shadows_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    outer_bufs: Option<Res<OuterWorldGpuBuffers>>,
) {
    let env = GpuOffloadEnv::from_process_env();
    let caps = GpuOffloadCaps::from_device_info(device.features(), &device.limits(), env);
    if !caps.static_shadows_gpu_enabled {
        info!(
            "static_shadows_gpu: disabled (static_shadows_gpu_enabled=false); using CPU shadow caster paths"
        );
        return;
    }
    let Some(outer_bufs) = outer_bufs else {
        warn!("static_shadows_gpu: OuterWorldGpuBuffers missing; staying disabled");
        return;
    };

    let min_align = device.limits().min_uniform_buffer_offset_alignment.max(256);
    let batch_header_stride = align_up(std::mem::size_of::<ShadowBatchHeader>() as u32, min_align);
    let draw_stride = align_up(std::mem::size_of::<ShadowDrawUniforms>() as u32, min_align);

    let batch_header_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_batch_headers"),
        size: MAX_BATCHES_PER_FRAME as u64 * batch_header_stride as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cull_views_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_cull_views"),
        size: MAX_SHADOW_VIEWS_PER_FRAME as u64 * std::mem::size_of::<ShadowCullView>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let draw_uniform_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_draw_uniforms"),
        size: MAX_SHADOW_VIEWS_PER_FRAME as u64 * draw_stride as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let total_buckets = MAX_BATCHED_SHADOW_VIEWS as u64 * SHADOW_BUCKET_COUNT as u64;
    let total_draws = total_buckets * MAX_SHADOW_DRAWS_PER_BUCKET as u64;
    let indirect_args_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_indirect_args"),
        size: total_draws * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bucket_counts_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_bucket_counts"),
        size: total_buckets * 4,
        usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let compacted_ids_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_static_shadow_compacted_ids"),
        size: total_draws * 4,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // Compute cull layouts & persistent bind groups (dynamic offset on `batch_header_buffer`).
    let cull_ro_desc = BindGroupLayoutDescriptor::new(
        "nvf_static_shadow_cull_ro",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(
                    true,
                    NonZeroU64::new(std::mem::size_of::<ShadowBatchHeader>() as u64),
                ),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let cull_rw_desc = BindGroupLayoutDescriptor::new(
        "nvf_static_shadow_cull_rw",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
            ),
        ),
    );

    let cull_ro_layout = pipeline_cache.get_bind_group_layout(&cull_ro_desc);
    let cull_rw_layout = pipeline_cache.get_bind_group_layout(&cull_rw_desc);

    let cull_bg_ro = device.create_bind_group(
        "nvf_static_shadow_cull_bg_ro",
        &cull_ro_layout,
        &[
            bevy::render::render_resource::BindGroupEntry {
                binding: 0,
                resource: bevy::render::render_resource::BindingResource::Buffer(
                    bevy::render::render_resource::BufferBinding {
                        buffer: &batch_header_buffer,
                        offset: 0,
                        size: NonZeroU64::new(std::mem::size_of::<ShadowBatchHeader>() as u64),
                    },
                ),
            },
            bevy::render::render_resource::BindGroupEntry {
                binding: 1,
                resource: outer_bufs.shadow_caster_indices_buffer().as_entire_binding(),
            },
            bevy::render::render_resource::BindGroupEntry {
                binding: 2,
                resource: outer_bufs.instance_buffer().as_entire_binding(),
            },
            bevy::render::render_resource::BindGroupEntry {
                binding: 3,
                resource: outer_bufs.cell_buffer().as_entire_binding(),
            },
            bevy::render::render_resource::BindGroupEntry {
                binding: 4,
                resource: cull_views_buffer.as_entire_binding(),
            },
        ],
    );
    let cull_bg_rw = device.create_bind_group(
        "nvf_static_shadow_cull_bg_rw",
        &cull_rw_layout,
        &BindGroupEntries::sequential((
            bucket_counts_buffer.as_entire_binding(),
            indirect_args_buffer.as_entire_binding(),
            compacted_ids_buffer.as_entire_binding(),
        )),
    );

    let cull_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_static_shadow_cull_pipeline".into()),
        layout: vec![cull_ro_desc, cull_rw_desc],
        shader: STATIC_SHADOW_CULL_SHADER,
        entry_point: Some("cs_shadow_cull".into()),
        ..default()
    });

    // Draw `@group(0)` layout: dynamic `ShadowDrawUniforms` + compacted instance IDs.
    // `@group(1)` directly reuses `OuterWorldGpuBuffers::draw_bind_group_layout()`.
    let draw_view_desc = BindGroupLayoutDescriptor::new(
        "nvf_static_shadow_draw_group0",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer_sized(
                    true,
                    NonZeroU64::new(std::mem::size_of::<ShadowDrawUniforms>() as u64),
                ),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let draw_view_layout = pipeline_cache.get_bind_group_layout(&draw_view_desc);
    let draw_bg_view = device.create_bind_group(
        "nvf_static_shadow_draw_bg_view",
        &draw_view_layout,
        &[
            bevy::render::render_resource::BindGroupEntry {
                binding: 0,
                resource: bevy::render::render_resource::BindingResource::Buffer(
                    bevy::render::render_resource::BufferBinding {
                        buffer: &draw_uniform_buffer,
                        offset: 0,
                        size: NonZeroU64::new(std::mem::size_of::<ShadowDrawUniforms>() as u64),
                    },
                ),
            },
            bevy::render::render_resource::BindGroupEntry {
                binding: 1,
                resource: compacted_ids_buffer.as_entire_binding(),
            },
        ],
    );

    let depth_clip_control = device.features().contains(WgpuFeatures::DEPTH_CLIP_CONTROL);
    let emulate_dir_unclipped = !depth_clip_control;
    let outer_layout = outer_bufs.draw_bind_group_layout().clone();

    let queue_shadow_pipeline = |is_directional: bool, bucket: usize| -> CachedRenderPipelineId {
        let is_alpha = bucket >= 2;
        let is_two_sided = (bucket & 1) != 0;
        let unclipped_depth = is_directional && depth_clip_control;
        let emulate = is_directional && emulate_dir_unclipped;

        let (vs_entry, fs_entry): (&str, Option<&str>) = match (is_alpha, emulate) {
            (false, false) => ("vs_shadow_opaque", None),
            (false, true) => ("vs_shadow_opaque_emulated", Some("fs_shadow_opaque_emulated")),
            (true, false) => ("vs_shadow_alpha", Some("fs_shadow_alpha")),
            (true, true) => ("vs_shadow_alpha", Some("fs_shadow_alpha_emulated")),
        };

        let cull_mode = if is_two_sided { None } else { Some(Face::Back) };
        let kind = if is_directional { "dir" } else { "local" };

        pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(format!("nvf_static_shadow_{kind}_b{bucket}").into()),
            layout: vec![draw_view_desc.clone(), outer_layout.clone()],
            vertex: VertexState {
                shader: STATIC_SHADOW_DRAW_SHADER,
                shader_defs: Vec::new(),
                entry_point: Some(vs_entry.into()),
                buffers: vec![OuterWorldGpuBuffers::vertex_buffer_layout()],
                constants: default(),
            },
            fragment: fs_entry.map(|ep| FragmentState {
                shader: STATIC_SHADOW_DRAW_SHADER,
                shader_defs: Vec::new(),
                entry_point: Some(ep.into()),
                targets: Vec::new(),
                constants: default(),
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: FrontFace::Ccw,
                cull_mode,
                unclipped_depth,
                ..default()
            },
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_SHADOW_MAP_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: StencilState {
                    front: StencilFaceState::IGNORE,
                    back: StencilFaceState::IGNORE,
                    read_mask: 0,
                    write_mask: 0,
                },
                bias: DepthBiasState {
                    constant: 0,
                    slope_scale: 0.0,
                    clamp: 0.0,
                },
            }),
            multisample: MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            ..default()
        })
    };

    let dir_pipelines = std::array::from_fn(|b| queue_shadow_pipeline(true, b));
    let local_pipelines = std::array::from_fn(|b| queue_shadow_pipeline(false, b));

    info!(
        "static_shadows_gpu: initialized batched multi-view cull (max_batch_views={}, max_views_per_frame={}, max_draws_per_bucket={}, depth_clip_control={})",
        MAX_BATCHED_SHADOW_VIEWS, MAX_SHADOW_VIEWS_PER_FRAME, MAX_SHADOW_DRAWS_PER_BUCKET, depth_clip_control,
    );

    commands.insert_resource(StaticShadowGpuResources {
        batch_header_buffer,
        cull_views_buffer,
        draw_uniform_buffer,
        batch_header_stride,
        draw_stride,
        indirect_args_buffer,
        bucket_counts_buffer,
        compacted_ids_buffer,
        cull_bg_ro,
        cull_bg_rw,
        draw_bg_view,
        cull_pipeline,
        dir_pipelines,
        local_pipelines,
        emulate_dir_unclipped,
        frame_view_slot: AtomicU32::new(0),
        frame_batch_slot: AtomicU32::new(0),
    });
    commands.insert_resource(NvfStaticShadowPassHook {
        max_batch_views: MAX_BATCHED_SHADOW_VIEWS,
        cull_batch: static_shadow_cull_batch_hook,
        draw: static_shadow_draw_hook,
    });
}

fn reset_static_shadow_frame_slots(res: Option<Res<StaticShadowGpuResources>>) {
    if let Some(res) = res {
        res.frame_view_slot.store(0, Ordering::Relaxed);
        res.frame_batch_slot.store(0, Ordering::Relaxed);
    }
}

/// `NvfStaticShadowPassHook::cull_batch` callback invoked by `bevy_pbr::render::light::per_view_shadow_pass`
/// once upfront for up to `MAX_BATCHED_SHADOW_VIEWS` active shadow views before opening their render passes.
fn static_shadow_cull_batch_hook(
    world: &World,
    ctx: &mut RenderContext,
    views: &[(Entity, &ExtractedView)],
) -> Vec<Option<(u32, u32)>> {
    let mut results = vec![None; views.len()];
    if views.is_empty() {
        return results;
    }

    let Some(outer_bufs) = world.get_resource::<OuterWorldGpuBuffers>() else {
        return results;
    };
    if !outer_bufs.is_ready() {
        return results;
    }
    let caster_count = outer_bufs.shadow_caster_count();
    if caster_count == 0 {
        return results;
    }

    let Some(res) = world.get_resource::<StaticShadowGpuResources>() else {
        return results;
    };
    let Some(pipeline_cache) = world.get_resource::<PipelineCache>() else {
        return results;
    };
    let Some(cull_pipeline) = pipeline_cache.get_compute_pipeline(res.cull_pipeline) else {
        return results;
    };
    let Some(queue) = world.get_resource::<RenderQueue>() else {
        return results;
    };

    let mut cull_views: Vec<ShadowCullView> = Vec::with_capacity(views.len());
    let mut draw_uniforms: Vec<ShadowDrawUniforms> = Vec::with_capacity(views.len());
    let mut active_input_indices: Vec<usize> = Vec::with_capacity(views.len());

    let small_texels = bevy::light::nvf_small_caster_texels();
    let fixture_margin = crate::light_shadows::FIXTURE_MARGIN;
    let fixture_margin_sq = fixture_margin * fixture_margin;

    for (input_idx, &(view_light_entity, extracted_light_view)) in views.iter().enumerate() {
        if cull_views.len() >= MAX_BATCHED_SHADOW_VIEWS as usize {
            break;
        }
        let Some(light_entity) = world.get::<LightEntity>(view_light_entity) else {
            continue;
        };
        let is_directional = matches!(light_entity, LightEntity::Directional { .. });

        // Skip `ArmsShade` and non-world preview/menu lights via `RenderLayers`.
        let layers = world.get::<RenderLayers>(view_light_entity);
        let place_slot_mask = shadow_view_place_slot_mask(layers, is_directional);
        if place_slot_mask == 0 {
            continue;
        }

        let clip_from_world = extracted_light_view.clip_from_world.unwrap_or_else(|| {
            extracted_light_view.clip_from_view
                * extracted_light_view.world_from_view.to_matrix().inverse()
        });

        let (light_pos_range, params) = match *light_entity {
            LightEntity::Directional { .. } => {
                let map_size = extracted_light_view.viewport.z;
                let min_radius =
                    directional_cascade_min_radius(clip_from_world, map_size, small_texels);
                ([0.0, 0.0, 0.0, 0.0], [min_radius, 0.0, 0.0, 0.0])
            }
            LightEntity::Point { light_entity, .. } | LightEntity::Spot { light_entity } => {
                let Some(light) = world.get::<ExtractedPointLight>(light_entity) else {
                    continue;
                };
                let pos = light.transform.translation();
                (
                    [pos.x, pos.y, pos.z, light.range],
                    [
                        0.0,
                        crate::light_shadows::FIXTURE_RADIUS,
                        fixture_margin_sq,
                        0.0,
                    ],
                )
            }
        };

        let frustum_planes = extract_shadow_frustum_planes(clip_from_world, is_directional);
        let packed_flags = (place_slot_mask & 0x7) | (u32::from(is_directional) << 3);

        cull_views.push(ShadowCullView {
            frustum_planes,
            light_pos_range,
            params,
            flags: [packed_flags, 0, 0, 0],
        });
        let wfv = extracted_light_view.world_from_view.to_matrix();
        draw_uniforms.push(ShadowDrawUniforms {
            clip_from_world: clip_from_world.to_cols_array_2d(),
            flags: [
                u32::from(is_directional),
                u32::from(is_directional && res.emulate_dir_unclipped),
                0,
                0,
            ],
            view_right: wfv.x_axis.to_array(),
            view_up: wfv.y_axis.to_array(),
        });
        active_input_indices.push(input_idx);
    }

    let view_count = cull_views.len() as u32;
    if view_count == 0 {
        return results;
    }

    let batch_idx = res.frame_batch_slot.fetch_add(1, Ordering::Relaxed);
    if batch_idx >= MAX_BATCHES_PER_FRAME {
        return results;
    }
    let view_base = res.frame_view_slot.fetch_add(view_count, Ordering::Relaxed);
    if view_base + view_count > MAX_SHADOW_VIEWS_PER_FRAME {
        return results;
    }

    let batch_header = ShadowBatchHeader {
        counts: [caster_count, view_count, view_base, MAX_SHADOW_DRAWS_PER_BUCKET],
        limits: [MAX_OUTER_CELLS as u32, 0, 0, 0],
    };
    let batch_header_offset = batch_idx * res.batch_header_stride;
    queue.write_buffer(
        &res.batch_header_buffer,
        batch_header_offset as u64,
        pod_bytes(&batch_header),
    );
    queue.write_buffer(
        &res.cull_views_buffer,
        view_base as u64 * std::mem::size_of::<ShadowCullView>() as u64,
        pod_slice_bytes(&cull_views),
    );

    // Pack all views' `ShadowDrawUniforms` into one contiguous upload at `draw_stride` spacing
    // so the entire batch uploads in 1 `queue.write_buffer` instead of N small calls.
    let stride = res.draw_stride as usize;
    let draw_struct_size = std::mem::size_of::<ShadowDrawUniforms>();
    let mut draw_staging = vec![0u8; draw_uniforms.len() * stride];
    for (local_v, du) in draw_uniforms.iter().enumerate() {
        let start = local_v * stride;
        draw_staging[start..start + draw_struct_size].copy_from_slice(pod_bytes(du));
    }
    queue.write_buffer(
        &res.draw_uniform_buffer,
        view_base as u64 * res.draw_stride as u64,
        &draw_staging,
    );

    // Clear only the active batch's bucket counters (`view_count * 4` u32s).
    let clear_bytes = view_count as u64 * SHADOW_BUCKET_COUNT as u64 * 4;
    ctx.command_encoder()
        .clear_buffer(&res.bucket_counts_buffer, 0, Some(clear_bytes));
    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("nvf_static_shadow_cull_batch"),
                timestamp_writes: None,
            });
        pass.set_pipeline(cull_pipeline);
        pass.set_bind_group(0, &res.cull_bg_ro, &[batch_header_offset]);
        pass.set_bind_group(1, &res.cull_bg_rw, &[]);
        pass.dispatch_workgroups(caster_count.div_ceil(64), 1, 1);
    }

    for (local_v, input_idx) in active_input_indices.into_iter().enumerate() {
        results[input_idx] = Some((view_base + local_v as u32, local_v as u32));
    }
    results
}

/// `NvfStaticShadowPassHook::draw` callback invoked inside `bevy_pbr::render::light::view_shadow_pass`
/// right after Bevy's own `shadow_phase.render(...)`.
fn static_shadow_draw_hook<'a>(
    world: &'a World,
    render_pass: &mut TrackedRenderPass<'a>,
    draw_slot: u32,
    batch_slot: u32,
    is_directional: bool,
) {
    let Some(outer_bufs) = world.get_resource::<OuterWorldGpuBuffers>() else {
        return;
    };
    let Some(outer_bg) = outer_bufs.draw_bind_group() else {
        return;
    };
    let Some(res) = world.get_resource::<StaticShadowGpuResources>() else {
        return;
    };
    let Some(pipeline_cache) = world.get_resource::<PipelineCache>() else {
        return;
    };

    let draw_offset = draw_slot * res.draw_stride;
    render_pass.set_bind_group(0, &res.draw_bg_view, &[draw_offset]);
    render_pass.set_bind_group(1, outer_bg, &[]);
    render_pass.set_vertex_buffer(0, outer_bufs.vertex_buffer().slice(..));
    render_pass.set_index_buffer(outer_bufs.index_buffer().slice(..), IndexFormat::Uint32);

    let pipelines = if is_directional {
        &res.dir_pipelines
    } else {
        &res.local_pipelines
    };
    let indirect_stride =
        MAX_SHADOW_DRAWS_PER_BUCKET as u64 * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64;
    let bucket_base = batch_slot as u64 * SHADOW_BUCKET_COUNT as u64;
    for (b, &pid) in pipelines.iter().enumerate() {
        if let Some(pipeline) = pipeline_cache.get_render_pipeline(pid) {
            let count_idx = bucket_base + b as u64;
            render_pass.set_render_pipeline(pipeline);
            render_pass.multi_draw_indexed_indirect_count(
                &res.indirect_args_buffer,
                count_idx * indirect_stride,
                &res.bucket_counts_buffer,
                count_idx * 4,
                MAX_SHADOW_DRAWS_PER_BUCKET,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin registration
// ---------------------------------------------------------------------------

pub struct StaticShadowsGpuPlugin;

impl Plugin for StaticShadowsGpuPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            STATIC_SHADOW_CULL_SHADER,
            "static_shadow_cull.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            STATIC_SHADOW_DRAW_SHADER,
            "static_shadow_draw.wgsl",
            Shader::from_wgsl
        );

        app.init_resource::<ActiveShadowCellTracker>()
            .init_resource::<GpuMainRespawnQueue>()
            .add_systems(PostUpdate, sync_active_shadow_cells)
            .add_systems(
                Update,
                respawn_gpu_main_fallbacks
                    .after(crate::world::stream)
                    .run_if(|q: Res<GpuMainRespawnQueue>| !q.0.is_empty()),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(
                RenderStartup,
                init_static_shadows_gpu.after(crate::outer_world_gpu::init_outer_world_gpu),
            )
            .add_systems(
                Render,
                reset_static_shadow_frame_slots.in_set(RenderSystems::PrepareResources),
            );
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outer_world_gpu::{
        OuterSubmitItem, INST_FLAG_ACTIVE, INST_FLAG_CAST_SHADOW, INST_FLAG_SHADOW_ONLY,
    };
    use bevy::math::Affine3A;
    use nvf_assets::model::StaticShapeCpu;
    use nvf_assets::NifMaterial;
    use std::mem::size_of;
    use std::sync::Arc;

    #[test]
    fn shadow_uniform_structs_are_16_byte_aligned_and_fit_dynamic_slot() {
        assert_eq!(size_of::<ShadowBatchHeader>(), 32);
        assert_eq!(size_of::<ShadowBatchHeader>() % 16, 0);
        assert!(size_of::<ShadowBatchHeader>() <= 256);

        assert_eq!(size_of::<ShadowCullView>(), 144);
        assert_eq!(size_of::<ShadowCullView>() % 16, 0);

        assert_eq!(size_of::<ShadowDrawUniforms>(), 112);
        assert_eq!(size_of::<ShadowDrawUniforms>() % 16, 0);
        assert!(size_of::<ShadowDrawUniforms>() <= 256);
    }

    #[test]
    fn directional_frustum_keeps_casters_behind_near_plane_and_computes_min_radius() {
        // Reverse-Z orthographic cascade matching `bevy_light::cascade`:
        // world width = 2000 (x, y in [-1000, 1000]), depth range 1000 (z in [-1000, 0]).
        let diameter = 2000.0f32;
        let depth = 1000.0f32;
        let clip_from_world = Mat4::from_cols(
            Vec4::new(2.0 / diameter, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 2.0 / diameter, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0 / depth, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 1.0),
        );

        let planes = extract_shadow_frustum_planes(clip_from_world, true);
        // Plane 4 (near) must be pushed to +infinity for directional cascades.
        assert!(planes[4][3] > 1.0e20, "directional near plane must not clip casters toward sun");

        let point_inside = |p: Vec3| -> bool {
            planes.iter().all(|pl| Vec3::new(pl[0], pl[1], pl[2]).dot(p) + pl[3] >= 0.0)
        };
        assert!(point_inside(Vec3::new(0.0, 0.0, -500.0)), "inside cascade box");
        assert!(
            point_inside(Vec3::new(0.0, 0.0, 5000.0)),
            "caster behind ortho near plane toward sun must remain inside"
        );
        assert!(!point_inside(Vec3::new(0.0, 0.0, -1500.0)), "beyond far plane culled");
        assert!(!point_inside(Vec3::new(1500.0, 0.0, -500.0)), "outside +X culled");

        // Texel size = 2000 / 2048 = 0.9765625; small_texels = 1.0.
        let min_r = directional_cascade_min_radius(clip_from_world, 2048, 1.0);
        assert!((min_r - 2000.0 / 2048.0).abs() < 1e-4, "min_r={min_r}");
        assert_eq!(directional_cascade_min_radius(clip_from_world, 2048, 0.0), 0.0);
    }

    #[test]
    fn point_light_frustum_and_sphere_aabb_culling_work() {
        // Infinite reverse-Z perspective (90 deg FOV, near = 8.0) looking down -Z.
        let proj = bevy::light::spot_light_clip_from_view(std::f32::consts::FRAC_PI_4, 8.0);
        let planes = extract_shadow_frustum_planes(proj, false);
        let point_inside = |p: Vec3| -> bool {
            planes.iter().all(|pl| Vec3::new(pl[0], pl[1], pl[2]).dot(p) + pl[3] >= 0.0)
        };
        assert!(point_inside(Vec3::new(0.0, 0.0, -100.0)), "in front of point face");
        assert!(!point_inside(Vec3::new(0.0, 0.0, -2.0)), "closer than near=8 culled");
        assert!(!point_inside(Vec3::new(200.0, 0.0, -100.0)), "outside 90-deg frustum culled");

        // Sphere-vs-AABB distance check.
        assert!(sphere_intersects_aabb(
            Vec3::ZERO,
            100.0,
            Vec3::new(90.0, -10.0, -10.0),
            Vec3::new(150.0, 10.0, 10.0),
        ));
        assert!(!sphere_intersects_aabb(
            Vec3::ZERO,
            100.0,
            Vec3::new(110.0, -10.0, -10.0),
            Vec3::new(150.0, 10.0, 10.0),
        ));
    }

    #[test]
    fn render_layers_filtering_excludes_arms_shade_and_menu_lights() {
        use crate::sky::{ARMS_LAYER, BODY_LAYER, SHADOW_LAYER};

        // Sun light on Slot A: layer 0 + SHADOW_LAYER + BODY_LAYER -> Slot A active (bit 0).
        let sun = RenderLayers::from_layers(&[0, SHADOW_LAYER, BODY_LAYER]);
        assert_eq!(shadow_view_place_slot_mask(Some(&sun), true), 1);

        // ArmsShade light: includes layer 0 AND ARMS_LAYER -> MUST be skipped (0)!
        let arms_shade = RenderLayers::from_layers(&[0, ARMS_LAYER, BODY_LAYER]);
        assert_eq!(shadow_view_place_slot_mask(Some(&arms_shade), true), 0);

        // Seamless-doors interior lamp on Slot B (layer 5) -> bit 1.
        let slot_b_lamp = RenderLayers::from_layers(&[Slot::B.place(), SHADOW_LAYER, BODY_LAYER]);
        assert_eq!(shadow_view_place_slot_mask(Some(&slot_b_lamp), false), 1 << 1);

        // Seamless-doors interior lamp on Slot C (layer 27) -> bit 2.
        let slot_c_lamp = RenderLayers::layer(Slot::C.place());
        assert_eq!(shadow_view_place_slot_mask(Some(&slot_c_lamp), false), 1 << 2);

        // Menu / studio / Pip-Boy light on non-world layer (e.g. layer 15) -> skipped (0).
        let menu_light = RenderLayers::layer(15);
        assert_eq!(shadow_view_place_slot_mask(Some(&menu_light), true), 0);
        assert_eq!(shadow_view_place_slot_mask(Some(&menu_light), false), 0);

        // Absent RenderLayers defaults to layer 0 (Slot A).
        assert_eq!(shadow_view_place_slot_mask(None, true), 1);
    }

    #[test]
    fn shadow_only_active_cell_lifecycle_has_zero_leaks_and_preserves_texture_slots() {
        let mut gpu = OuterWorldGpuState::with_capacity_and_shadows(true, true, 256);
        assert!(gpu.static_shadows_enabled());

        let mut meshes = Assets::<Mesh>::default();
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<NifMaterial>::default();

        let mesh_id = meshes.add(Mesh::from(Cuboid::default())).id();
        let geom = Arc::new(StaticShapeCpu {
            positions: vec![
                [0.0, 0.0, 0.0],
                [50.0, 0.0, 0.0],
                [50.0, 50.0, 0.0],
                [0.0, 50.0, 0.0],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
            colors: None,
            tangents: None,
            leaf_corners: None,
            indices: vec![0, 1, 2, 0, 2, 3],
            center: Vec3::new(25.0, 25.0, 0.0),
            radius: 35.35,
            bounds_pad: 0.0,
        });
        let tex_opaque = images.add(Image::default());
        let tex_alpha = images.add(Image::default());
        let mat_opaque = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial {
            base_color_texture: Some(tex_opaque),
            ..default()
        }));
        let mat_alpha = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial {
            base_color_texture: Some(tex_alpha),
            alpha_mode: AlphaMode::Mask(0.5),
            double_sided: true,
            ..default()
        }));

        for _ in 0..25 {
            let cid = gpu.alloc_cell().expect("alloc shadow cell");
            let items = vec![
                OuterSubmitItem {
                    ref_id: 1001,
                    mesh_id,
                    geom: geom.clone(),
                    material: mat_opaque.clone(),
                    transform: Affine3A::IDENTITY,
                    cast_shadow: true,
                    blend_eligible: false,
                    tree: None,
                },
                OuterSubmitItem {
                    ref_id: 1002,
                    mesh_id,
                    geom: geom.clone(),
                    material: mat_alpha.clone(),
                    transform: Affine3A::from_translation(Vec3::new(100.0, 0.0, 0.0)),
                    cast_shadow: true,
                    blend_eligible: false,
                    tree: None,
                },
            ];
            let fb = gpu.add_shadow_only_cell_items(cid, Vec3::ZERO, &items, &materials);
            assert!(fb.is_empty(), "both opaque and alpha-mask shadow items should succeed");
            gpu.update_cell_slot(cid, OuterCellFade::RingOwn(crate::fade::STEPS), true, 0);

            let mid = gpu.stats();
            assert_eq!(mid.active_cells, 1);
            assert_eq!(mid.active_instances, 2);
            assert_eq!(gpu.shadow_caster_indices().len(), 2);
            // Opaque shadow-only item must NOT allocate a material or bindless texture slot!
            assert_eq!(mid.unique_materials, 1, "only alpha-mask item needs a material slot");
            assert_eq!(mid.bindless_textures_used, 1, "only alpha-mask base_color texture allocated");

            let flags = gpu.cell_instance_flags(cid);
            assert_eq!(flags.len(), 2);
            for f in flags {
                assert_ne!(f & INST_FLAG_ACTIVE, 0);
                assert_ne!(f & INST_FLAG_CAST_SHADOW, 0);
                assert_ne!(f & INST_FLAG_SHADOW_ONLY, 0, "must be isolated from main camera cull");
            }

            // Hiding ref 1001 removes it immediately from the dense shadow_caster_indices list;
            // unhiding restores it cleanly with zero duplicate entries.
            gpu.hide_ref_in_cell(cid, 1001);
            assert_eq!(gpu.shadow_caster_indices().len(), 1);
            gpu.set_ref_hidden_in_cell(cid, 1001, false);
            assert_eq!(gpu.shadow_caster_indices().len(), 2);
            gpu.set_ref_hidden_in_cell(cid, 1001, false);
            assert_eq!(gpu.shadow_caster_indices().len(), 2);

            gpu.free_cell(cid);
            assert!(gpu.shadow_caster_indices().is_empty());
            let after = gpu.stats();
            assert_eq!(after.active_cells, 0);
            assert_eq!(after.active_instances, 0);
            assert_eq!(after.instance_high_water, 0);
            assert_eq!(after.unique_geoms, 0);
            assert_eq!(after.mega_verts_used, 0);
            assert_eq!(after.mega_indices_used, 0);
            assert_eq!(after.unique_materials, 0);
            assert_eq!(after.bindless_textures_used, 0);
        }
    }

    #[test]
    fn sync_active_shadow_cells_frees_gpu_slot_on_cell_despawn() {
        let mut app = App::new();
        app.insert_resource(OuterWorldGpuState::with_capacity_and_shadows(true, true, 256));
        app.init_resource::<ActiveShadowCellTracker>();
        app.add_systems(Update, sync_active_shadow_cells);

        let root_b = app.world_mut().spawn(PlaceRoot { slot: Slot::B }).id();
        let cell_e = app
            .world_mut()
            .spawn((Visibility::Inherited, ChildOf(root_b)))
            .id();

        let cid = {
            let mut gpu = app.world_mut().resource_mut::<OuterWorldGpuState>();
            gpu.alloc_cell().expect("alloc cell")
        };
        app.world_mut()
            .resource_mut::<ActiveShadowCellTracker>()
            .by_entity
            .insert(cell_e, cid);
        app.world_mut()
            .entity_mut(cell_e)
            .insert(GpuStaticShadowCell { cell_id: cid });

        app.update();
        assert_eq!(app.world().resource::<OuterWorldGpuState>().stats().active_cells, 1);

        // Despawning the cell entity must immediately trigger RemovedComponents cleanup.
        app.world_mut().despawn(cell_e);
        app.update();
        assert_eq!(app.world().resource::<OuterWorldGpuState>().stats().active_cells, 0);
        assert!(app.world().resource::<ActiveShadowCellTracker>().by_entity.is_empty());
    }

    #[test]
    fn moved_gpu_shadow_caster_falls_back_to_dynamic_cpu_shadow() {
        let mut app = App::new();
        app.insert_resource(OuterWorldGpuState::with_capacity_and_shadows(true, true, 256));
        app.init_resource::<ActiveShadowCellTracker>();
        app.add_systems(Update, sync_active_shadow_cells);

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mesh_id = meshes.add(Mesh::from(Cuboid::default())).id();
        let mat = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let geom = Arc::new(StaticShapeCpu {
            positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: None,
            colors: None,
            tangents: None,
            leaf_corners: None,
            indices: vec![0, 1, 2],
            center: Vec3::ZERO,
            radius: 10.0,
            bounds_pad: 0.0,
        });

        let cid = {
            let mut gpu = app.world_mut().resource_mut::<OuterWorldGpuState>();
            let cid = gpu.alloc_cell().unwrap();
            let item = OuterSubmitItem {
                ref_id: 0xDEAD,
                mesh_id,
                geom,
                material: mat,
                transform: Affine3A::IDENTITY,
                cast_shadow: true,
                blend_eligible: false,
                tree: None,
            };
            assert!(gpu.add_shadow_only_cell_items(cid, Vec3::ZERO, &[item], &materials).is_empty());
            cid
        };
        let cell_e = app
            .world_mut()
            .spawn((Visibility::Inherited, GpuStaticShadowCell { cell_id: cid }))
            .id();
        let prop_e = app
            .world_mut()
            .spawn((
                nvf_play::RefVisual(0xDEAD),
                Transform::IDENTITY,
                Visibility::Inherited,
                bevy::light::NotShadowCaster,
                GpuStaticShadowCaster,
                ChildOf(cell_e),
            ))
            .id();

        // Spawn frame: Added<GpuStaticShadowCaster> must NOT trigger fallback.
        app.update();
        assert_eq!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().len(), 1);
        assert!(app.world().entity(prop_e).contains::<GpuStaticShadowCaster>());

        // Subsequent frame: mutating Transform hides GPU shadow and restores CPU shadow casting.
        app.world_mut().entity_mut(prop_e).get_mut::<Transform>().unwrap().translation.x += 25.0;
        app.update();
        assert!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().is_empty());
        assert!(!app.world().entity(prop_e).contains::<GpuStaticShadowCaster>());
        assert!(!app.world().entity(prop_e).contains::<bevy::light::NotShadowCaster>());
    }

    #[test]
    fn gpu_offloaded_main_witness_toggles_visibility_and_queues_respawn_on_move() {
        let mut app = App::new();
        app.insert_resource(OuterWorldGpuState::with_capacity_and_shadows(true, true, 64));
        app.init_resource::<ActiveShadowCellTracker>();
        app.init_resource::<GpuMainRespawnQueue>();
        app.add_systems(Update, sync_active_shadow_cells);

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<nvf_assets::nif_material::NifMaterial>::default();
        let mat = materials.add(nvf_assets::nif_material::NifMaterial::default());
        let mesh_id = meshes.add(Mesh::from(Cuboid::default())).id();
        let geom = std::sync::Arc::new(nvf_assets::model::StaticShapeCpu {
            positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: None,
            colors: None,
            tangents: None,
            leaf_corners: None,
            indices: vec![0, 1, 2],
            center: Vec3::new(3.0, 3.0, 0.0),
            radius: 10.0,
            bounds_pad: 0.0,
        });

        let cid = {
            let mut gpu = app.world_mut().resource_mut::<OuterWorldGpuState>();
            let cid = gpu.alloc_cell().unwrap();
            let item = OuterSubmitItem {
                ref_id: 0xBEEF,
                mesh_id,
                geom,
                material: mat,
                transform: Affine3A::IDENTITY,
                cast_shadow: true,
                blend_eligible: false,
                tree: None,
            };
            assert!(gpu.add_active_cell_items(cid, Vec3::ZERO, &[item], &materials).is_empty());
            cid
        };
        let cell_e = app
            .world_mut()
            .spawn((Visibility::Inherited, GpuStaticShadowCell { cell_id: cid }))
            .id();
        let witness_e = app
            .world_mut()
            .spawn((
                nvf_play::RefVisual(0xBEEF),
                Transform::IDENTITY,
                Visibility::Inherited,
                bevy::camera::visibility::NoCpuCulling,
                GpuStaticShadowCaster,
                GpuOffloadedMainRef,
                ChildOf(cell_e),
            ))
            .id();

        // Spawn frame: GPU instance stays active, no fallback queued.
        app.update();
        assert_eq!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().len(), 1);
        assert!(app.world().resource::<GpuMainRespawnQueue>().0.is_empty());

        // Enable/Disable toggle hides and re-shows the GPU instance in O(1).
        *app.world_mut().entity_mut(witness_e).get_mut::<Visibility>().unwrap() = Visibility::Hidden;
        app.update();
        assert!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().is_empty());
        assert!(app.world().resource::<GpuMainRespawnQueue>().0.is_empty());
        *app.world_mut().entity_mut(witness_e).get_mut::<Visibility>().unwrap() = Visibility::Inherited;
        app.update();
        assert_eq!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().len(), 1);

        // Moving the witness hides the GPU instance, despawns the witness, and queues ECS respawn.
        app.world_mut().entity_mut(witness_e).get_mut::<Transform>().unwrap().translation.y += 12.0;
        app.update();
        assert!(app.world().resource::<OuterWorldGpuState>().shadow_caster_indices().is_empty());
        assert!(app.world().get_entity(witness_e).is_err());
        assert_eq!(app.world().resource::<GpuMainRespawnQueue>().0, vec![(cell_e, 0xBEEF)]);
    }
}
