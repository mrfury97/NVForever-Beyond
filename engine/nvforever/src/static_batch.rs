//! Async outer-ring and distant static mesh batching (Phase 4A).
//!
//! Merges purely static, non-scripted, non-persistent, non-animated `STAT`/`SCOL` shapes
//! inside draw-only outer-ring (`full_detail.rs`) and distant (`distant_objects.rs`) cells
//! into per-`(quadrant, material, attribute_mask)` GPU meshes on `nvf_assets::read_pool`.
//! Reduces entity counts, visibility checks, shadow-caster culling, and GPU draw calls
//! without altering appearance, GI albedo/BLAS validity, or cell fade/unload lifecycle.

use std::collections::HashMap;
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

/// Outer-ring shapes (≥3 cells / >10,000 units away) smaller than this world radius are
/// already sub-texel in cascade 3 (`texel ~20u`) and culled by `nvf_small_caster_texels`;
/// marking them non-shadow-casting lets them batch cell-wide without inflating shadows.
const SMALL_OUTER_SHADOW_RADIUS: f32 = 32.0;

/// Persistent REFR flag (`0x400`): scripts can target persistent refs by FormID.
const FLAG_PERSISTENT: u32 = 0x400;

/// One static shape scheduled to be merged into its cell's static batches.
pub struct BatchItem {
    pub mesh: Handle<Mesh>,
    pub geom: Arc<StaticShapeCpu>,
    pub material: Handle<NifMaterial>,
    pub transform: Affine3A,
    pub cast_shadow: bool,
    /// Alpha-tested shapes stay unmerged on the CPU `static_batch` fallback path so
    /// per-shape alpha-mask prepass / culling semantics match pre-Phase-2 `main`.
    pub is_alpha_mask: bool,
}

/// One merged static mesh ready to insert into `Assets<Mesh>` and spawn under its cell.
pub struct BuiltBatch {
    pub mesh: Mesh,
    pub material: Handle<NifMaterial>,
    pub aabb: Aabb,
    pub cast_shadow: bool,
}

/// Output of [`build_cell_batches`]: genuine multi-instance merged meshes plus any
/// under-threshold items that should spawn with their original shared `Handle<Mesh>`.
pub struct BatchResult {
    pub batches: Vec<BuiltBatch>,
    pub passthrough: Vec<BatchItem>,
}

/// Async worker task producing a cell's merged static batches and passthrough items.
pub type BatchTask = Task<BatchResult>;

/// Returns true if `base_id`'s winning ESM record carries a `DEST` (destructible) or
/// `SCRI` (script) subrecord.
fn base_has_dest_or_script(world: &WorldData, base_id: u32) -> bool {
    fnv_world::fields::winner(world.lo, base_id)
        .and_then(|(pi, record)| fnv_world::fields::Fields::new(record, pi, world.schema).ok())
        .is_some_and(|f| f.raw(b"DEST").is_some() || f.raw(b"SCRI").is_some())
}

/// Try to enqueue all shapes of reference `r` for async static batching instead of
/// spawning individual per-shape entities.
///
/// Returns `Some(shape_count)` if every shape of `r` passed strict static eligibility and
/// was pushed onto `out`; returns `None` if `r` must take the normal `world::spawn_model`
/// path (animated, persistent, enable-parent, disabled, destructible, scripted, transparent,
/// fixture, billboard, skinned, morphing, etc.).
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
) -> Option<usize> {
    // 1. Only pure static / static-collection records.
    if !matches!(&base.sig, b"STAT" | b"SCOL") {
        return None;
    }
    // 2. Exclude deleted, disabled, enable-parented, and persistent (script-targetable) refs.
    if p.deleted()
        || !enabled
        || p.initially_disabled()
        || p.enable_parent.is_some()
        || (p.flags & FLAG_PERSISTENT) != 0
        || world.index.refs.get(&r).is_some_and(|e| e.persistent)
    {
        return None;
    }
    // 3. Exclude any ref with live script movement or scale overrides.
    if sim.is_some_and(|s| s.moved_pose(r).is_some() || s.script_scale(r).is_some()) {
        return None;
    }
    // 4. Exclude diagnostic hide patterns and light fixtures (`LightFixture` marker).
    let lower = path.to_ascii_lowercase();
    if hide.iter().any(|h| lower.contains(h.as_str())) || crate::light_shadows::is_fixture_model(path) {
        return None;
    }
    // 5. Exclude destructible or scripted base forms.
    if base_has_dest_or_script(world, base.form_id) {
        return None;
    }
    // 6. Model must already be prepared and strictly non-animated / non-special.
    let model = models.model_swapped(path, false, alt_textures)?;
    if model.shapes.is_empty()
        || model.rig.is_some()
        || model.skinned > 0
        || model.particles
        || model.jointed
        || model.loose
        || model.nodes.iter().any(|n| n.billboard.is_some() || n.damage_stages.is_some() || n.addon.is_some())
    {
        return None;
    }
    // 7. Every shape must have compact opaque/mask CPU geometry (guarantees no Blend/Add/
    //    Multiply/refract/blended_cutout/morph/skin shapes are ever batched).
    if !model.shapes.iter().all(|s| s.static_cpu.is_some()) {
        return None;
    }
    // Collect all shapes with their resolved material (including shared XEMI emittance
    // copies, which mutate the shared `NifMaterial` asset in place).
    let count = model.shapes.len();
    for s in &model.shapes {
        let geom = Arc::clone(s.static_cpu.as_ref().expect("checked above"));
        let material = p
            .emittance
            .filter(|_| s.external_emittance)
            .and_then(|x| emittance.material(world, &mut models.materials, &s.material, x))
            .unwrap_or_else(|| s.material.clone());
        let transform = rt * s.transform;
        let max_scale = transform
            .matrix3
            .x_axis
            .length()
            .max(transform.matrix3.y_axis.length())
            .max(transform.matrix3.z_axis.length());
        let world_radius = geom.radius * max_scale;
        let cast_shadow = allow_shadows && world_radius >= SMALL_OUTER_SHADOW_RADIUS;
        let is_alpha_mask = models
            .materials
            .get(&material)
            .is_some_and(|m| matches!(m.base.alpha_mode, AlphaMode::Mask(_)));
        out.push(BatchItem { mesh: s.mesh.clone(), geom, material, transform, cast_shadow, is_alpha_mask });
    }
    Some(count)
}

/// Kick off an async merge job on `nvf_assets::read_pool`.
pub fn spawn_merge_task(items: Vec<BatchItem>) -> BatchTask {
    nvf_assets::read_pool::read_pool().spawn(async move { build_cell_batches(items) })
}

/// Merge `items` into per-`(subcell, cast_shadow, material, attr_mask)` meshes capped at
/// [`MAX_BATCH_VERTS`]. Shadow-casting batches are bucketed into compact 1024u sub-cells
/// so they never bloat directional shadow frustums; non-shadow-casting batches merge
/// cell-wide. Buckets with fewer than [`MIN_BATCH_ITEMS`] items pass through untouched
/// with their original shared `Handle<Mesh>`.
pub fn build_cell_batches(items: Vec<BatchItem>) -> BatchResult {
    if items.is_empty() {
        return BatchResult { batches: Vec::new(), passthrough: Vec::new() };
    }
    type BucketKey = (u8, bool, AssetId<NifMaterial>, u8);
    let mut buckets: HashMap<BucketKey, Vec<BatchItem>> = HashMap::new();
    let mut passthrough = Vec::new();
    for item in items {
        if item.is_alpha_mask {
            passthrough.push(item);
            continue;
        }
        let subcell = if item.cast_shadow {
            let c = item.transform.transform_point3(item.geom.center);
            let sx = (c.x / SHADOW_SUBCELL_SIZE).floor().clamp(0.0, 3.0) as u8;
            let sy = (c.y / SHADOW_SUBCELL_SIZE).floor().clamp(0.0, 3.0) as u8;
            (sy << 2) | sx
        } else {
            0
        };
        let attr_mask = u8::from(item.geom.uvs.is_some())
            | (u8::from(item.geom.colors.is_some()) << 1)
            | (u8::from(item.geom.tangents.is_some()) << 2);
        buckets.entry((subcell, item.cast_shadow, item.material.id(), attr_mask)).or_default().push(item);
    }

    let mut batches = Vec::new();
    for ((_, cast_shadow, _, attr_mask), mut group) in buckets {
        if group.len() < MIN_BATCH_ITEMS {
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
            if end - start < MIN_BATCH_ITEMS {
                for item in group.drain(start..end) {
                    passthrough.push(item);
                }
                // `drain` removed `start..end`; remaining items shifted down to `start`.
                continue;
            }
            if let Some(batch) = merge_slice(&group[start..end], material.clone(), cast_shadow, verts, idxs, has_uv, has_color, has_tangent) {
                batches.push(batch);
            }
            start = end;
        }
    }
    BatchResult { batches, passthrough }
}

fn merge_slice(
    slice: &[BatchItem],
    material: Handle<NifMaterial>,
    cast_shadow: bool,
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
            for tri in g.indices.chunks_exact(3) {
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
            indices: vec![0, 1, 2],
            center: Vec3::new(3.33, 3.33, 0.0),
            radius: 7.07,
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
            });
        }
        // Singletons in different subcell / material / attr mask stay passthrough.
        items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_a.clone(), transform: Affine3A::from_translation(Vec3::new(3000.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false });
        items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_b.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false });
        items.push(BatchItem { mesh: Handle::default(), geom: g_no_uv, material: mat_a.clone(), transform: Affine3A::from_translation(Vec3::new(100.0, 100.0, 0.0)), cast_shadow: true, is_alpha_mask: false });
        // Alpha-masked items stay unmerged passthrough on CPU fallback even when >= MIN_BATCH_ITEMS.
        for _ in 0..MIN_BATCH_ITEMS {
            items.push(BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat_a.clone(), transform: Affine3A::IDENTITY, cast_shadow: false, is_alpha_mask: true });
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
            .map(|_| BatchItem { mesh: Handle::default(), geom: g.clone(), material: mat.clone(), transform: mirror, cast_shadow: false, is_alpha_mask: false })
            .collect();
        let res = build_cell_batches(items);
        assert_eq!(res.batches.len(), 1);
        let Indices::U32(idx) = res.batches[0].mesh.indices().unwrap() else { panic!("expected U32 indices") };
        assert_eq!(&idx[..3], &[0, 2, 1], "winding swapped for negative determinant");
        let VertexAttributeValues::Float32x4(tans) = res.batches[0].mesh.attribute(Mesh::ATTRIBUTE_TANGENT).unwrap() else { panic!("expected tangents") };
        assert_eq!(tans[0][3], -1.0, "tangent handedness flipped");
    }
}
