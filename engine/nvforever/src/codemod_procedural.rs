//! Code Mods API 0.4 — Cut 4B Pillar 4 (`procedural-gfx`) live Bevy consumer (`nvforever`).
//!
//! Consumes `Phase4cProceduralBridge` commands to:
//! - Create/update/free real `Assets<Image>` dynamic textures backed by RGBA8 pixel buffers
//!   and `rasterize_canvas_ops`, accounted against `CodeModAssetBudget`.
//! - Create/update/free real `Assets<Mesh>` + `StandardMaterial` entities for procedural meshes.
//! - Bind dynamic textures onto live `ProceduralMesh`, `PropHandle` (`CodemodVfxState`), or
//!   `HudElement` (`CodemodHudState` `ImageNode`) targets, recording previous textures so
//!   individual `ReleaseHandles` AND full `RetireOwner(mod_id, owner_gen)` restore cleanly
//!   with deduplicated asset/entity/budget reclamation.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, HandleToken};
use nvf_play::codemod_p2a::fnv_codemod::phase4c_procedural::{
    rasterize_canvas_ops, Phase4cProceduralCommand, ProceduralMeshSpec, TextureBindTarget,
};
use nvf_play::codemod_p4c_procedural::Phase4cProceduralBridge;
use std::collections::BTreeMap;

use crate::codemod_gltf::budget::AssetBudget;
use crate::codemod_gltf::CodeModAssetBudget;
use crate::codemod_hud::CodemodHudState;
use crate::codemod_vfx::CodemodVfxState;

#[derive(Component)]
#[allow(dead_code)]
pub struct CodemodProceduralMesh {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: u64,
}

type OwnerKey = (String, u64, u64);

struct LiveDynamicTexture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    image: Handle<Image>,
    accounted_bytes: usize,
    dirty: bool,
}

struct LiveProceduralMesh {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    accounted_bytes: usize,
    accounted_vertices: usize,
    accounted_indices: usize,
}

#[derive(Clone)]
enum SavedTargetTexture {
    Material {
        material: Handle<StandardMaterial>,
        previous: Option<Handle<Image>>,
    },
    HudImageNode {
        entity: Entity,
        previous: Option<ImageNode>,
    },
}

struct ActiveBinding {
    owner_mod_id: String,
    owner_generation: u64,
    tex_token: u64,
    saved: SavedTargetTexture,
}

const MAX_PENDING_BINDS_PER_MOD: usize = 128;
const MAX_PENDING_BINDS_GLOBAL: usize = 512;
const MAX_PENDING_BIND_TICKS: u16 = 600;

#[derive(Clone, Debug)]
struct PendingBind {
    owner_mod_id: String,
    owner_generation: u64,
    tex_token: u64,
    target: TextureBindTarget,
    attempts: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModProceduralBudgetUsage {
    pub texture_bytes: usize,
    pub texture_count: usize,
    pub mesh_bytes: usize,
    pub mesh_vertices: usize,
    pub mesh_indices: usize,
}

#[derive(Resource, Default)]
pub struct CodemodProceduralState {
    textures: BTreeMap<OwnerKey, LiveDynamicTexture>,
    meshes: BTreeMap<OwnerKey, LiveProceduralMesh>,
    /// Active bindings keyed by `(owner_mod_id, owner_gen, target)` so re-binding the same
    /// target preserves the original pre-mod texture for clean restoration on release/retire.
    bindings: BTreeMap<(String, u64, TextureBindTarget), ActiveBinding>,
    /// Bounded queue of unresolved texture bindings (e.g. same-frame prop/HUD spawn or
    /// async glTF materialization), keyed by `(owner_mod_id, owner_gen, target)` so
    /// subsequent binds to the same target replace earlier pending ones cleanly.
    pending_binds: BTreeMap<(String, u64, TextureBindTarget), PendingBind>,
    /// Per-mod accounted `CodeModAssetBudget` usage.
    usage_by_mod: BTreeMap<String, ModProceduralBudgetUsage>,
}

impl CodemodProceduralState {
    pub fn usage_for_mod(&self, mod_id: &str) -> ModProceduralBudgetUsage {
        self.usage_by_mod.get(mod_id).copied().unwrap_or_default()
    }

    pub fn texture_image(&self, mod_id: &str, owner_gen: u64, token: u64) -> Option<Handle<Image>> {
        self.textures
            .get(&(mod_id.to_owned(), owner_gen, token))
            .map(|t| t.image.clone())
    }

    #[cfg(test)]
    pub fn mesh_entity(&self, mod_id: &str, owner_gen: u64, token: u64) -> Option<Entity> {
        self.meshes
            .get(&(mod_id.to_owned(), owner_gen, token))
            .map(|m| m.entity)
    }

    pub fn mesh_material(
        &self,
        mod_id: &str,
        owner_gen: u64,
        token: u64,
    ) -> Option<Handle<StandardMaterial>> {
        self.meshes
            .get(&(mod_id.to_owned(), owner_gen, token))
            .map(|m| m.material.clone())
    }

    #[cfg(test)]
    pub fn pending_bind_count(&self) -> usize {
        self.pending_binds.len()
    }
}

pub struct CodemodProceduralPlugin;

impl Plugin for CodemodProceduralPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodProceduralState>().add_systems(
            Update,
            sync_procedural_gfx
                .after(crate::codemod_vfx::drive_vfx)
                .after(crate::codemod_hud::drive_codemod_hud),
        );
    }
}

fn build_bevy_mesh(spec: &ProceduralMeshSpec) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, spec.positions.clone());
    if !spec.normals.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, spec.normals.clone());
    } else {
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_NORMAL,
            vec![[0.0f32, 1.0, 0.0]; spec.positions.len()],
        );
    }
    if !spec.uvs.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, spec.uvs.clone());
    } else {
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.0f32, 0.0]; spec.positions.len()],
        );
    }
    mesh.insert_indices(Indices::U32(spec.indices.clone()));
    mesh
}

fn restore_binding(
    binding: ActiveBinding,
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
) {
    match binding.saved {
        SavedTargetTexture::Material { material, previous } => {
            if let Some(mut mat) = materials.get_mut(&material) {
                mat.base_color_texture = previous;
            }
        }
        SavedTargetTexture::HudImageNode { entity, previous } => {
            if let Ok(mut ec) = commands.get_entity(entity) {
                match previous {
                    Some(prev_node) => {
                        ec.insert(prev_node);
                    }
                    None => {
                        ec.remove::<ImageNode>();
                    }
                }
            }
        }
    }
}

fn destroy_texture_dedup(
    state: &mut CodemodProceduralState,
    mod_id: &str,
    owner_gen: u64,
    token: u64,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) {
    // Always purge any unresolved pending binds referencing this texture handle.
    state.pending_binds.retain(|_, pb| {
        !(pb.owner_mod_id == mod_id && pb.owner_generation == owner_gen && pb.tex_token == token)
    });
    let key = (mod_id.to_owned(), owner_gen, token);
    // Deduplication: only release assets and subtract budget if the entry is still present.
    let Some(entry) = state.textures.remove(&key) else {
        return;
    };
    let _ = images.remove(entry.image.id());
    if let Some(usage) = state.usage_by_mod.get_mut(mod_id) {
        usage.texture_bytes = usage.texture_bytes.saturating_sub(entry.accounted_bytes);
        usage.texture_count = usage.texture_count.saturating_sub(1);
    }
    // Restore any targets bound to this texture.
    let matching_keys: Vec<_> = state
        .bindings
        .iter()
        .filter(|(_, b)| {
            b.owner_mod_id == mod_id && b.owner_generation == owner_gen && b.tex_token == token
        })
        .map(|(k, _)| k.clone())
        .collect();
    for bk in matching_keys {
        if let Some(binding) = state.bindings.remove(&bk) {
            restore_binding(binding, commands, materials);
        }
    }
}

fn destroy_mesh_dedup(
    state: &mut CodemodProceduralState,
    mod_id: &str,
    owner_gen: u64,
    token: u64,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    // Always purge any active or unresolved pending binding pointing at this mesh handle,
    // even if the mesh was rejected by budget or never materialized.
    if let Some(tok) = HandleToken::new(token) {
        let target_key = (
            mod_id.to_owned(),
            owner_gen,
            TextureBindTarget::ProceduralMesh(tok),
        );
        state.pending_binds.remove(&target_key);
        state.bindings.remove(&target_key);
    }
    let key = (mod_id.to_owned(), owner_gen, token);
    // Deduplication: only despawn and subtract budget if the entry is still present.
    let Some(entry) = state.meshes.remove(&key) else {
        return;
    };
    if let Ok(mut ec) = commands.get_entity(entry.entity) {
        ec.despawn();
    }
    let _ = meshes.remove(entry.mesh.id());
    let _ = materials.remove(entry.material.id());
    if let Some(usage) = state.usage_by_mod.get_mut(mod_id) {
        usage.mesh_bytes = usage.mesh_bytes.saturating_sub(entry.accounted_bytes);
        usage.mesh_vertices = usage.mesh_vertices.saturating_sub(entry.accounted_vertices);
        usage.mesh_indices = usage.mesh_indices.saturating_sub(entry.accounted_indices);
    }
}

fn retire_owner_dedup(
    state: &mut CodemodProceduralState,
    mod_id: &str,
    owner_gen: u64,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    // Purge all pending binds owned by `(mod_id, owner_gen)` so late-arriving targets
    // can never bind a texture from a retired generation.
    state
        .pending_binds
        .retain(|(m, g, _), _| !(m == mod_id && *g == owner_gen));
    let tex_tokens: Vec<u64> = state
        .textures
        .keys()
        .filter(|(m, g, _)| m == mod_id && *g == owner_gen)
        .map(|(_, _, t)| *t)
        .collect();
    for tok in tex_tokens {
        destroy_texture_dedup(state, mod_id, owner_gen, tok, commands, images, materials);
    }
    let mesh_tokens: Vec<u64> = state
        .meshes
        .keys()
        .filter(|(m, g, _)| m == mod_id && *g == owner_gen)
        .map(|(_, _, t)| *t)
        .collect();
    for tok in mesh_tokens {
        destroy_mesh_dedup(state, mod_id, owner_gen, tok, commands, meshes, materials);
    }
    // Restore any remaining bindings owned by `(mod_id, owner_gen)`.
    let rem_bindings: Vec<_> = state
        .bindings
        .keys()
        .filter(|(m, g, _)| m == mod_id && *g == owner_gen)
        .cloned()
        .collect();
    for bk in rem_bindings {
        if let Some(binding) = state.bindings.remove(&bk) {
            restore_binding(binding, commands, materials);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_apply_bind(
    state: &mut CodemodProceduralState,
    mod_id: &str,
    owner_gen: u64,
    target: TextureBindTarget,
    tex_token: u64,
    vfx_state: Option<&CodemodVfxState>,
    hud_state: Option<&CodemodHudState>,
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
    mat_query: &Query<&MeshMaterial3d<StandardMaterial>>,
    children_query: &Query<&Children>,
    hud_image_query: &Query<&ImageNode>,
) -> bool {
    let Some(image_handle) = state.texture_image(mod_id, owner_gen, tex_token) else {
        return false;
    };
    let bind_key = (mod_id.to_owned(), owner_gen, target);
    match target {
        TextureBindTarget::ProceduralMesh(mesh_tok) => {
            let Some(mat_handle) = state.mesh_material(mod_id, owner_gen, mesh_tok.get()) else {
                return false;
            };
            let prev = if let Some(existing) = state.bindings.get(&bind_key) {
                existing.saved.clone()
            } else {
                let prev_img = materials
                    .get(&mat_handle)
                    .and_then(|m| m.base_color_texture.clone());
                SavedTargetTexture::Material {
                    material: mat_handle.clone(),
                    previous: prev_img,
                }
            };
            if let Some(mut mat) = materials.get_mut(&mat_handle) {
                mat.base_color_texture = Some(image_handle);
            }
            state.bindings.insert(
                bind_key,
                ActiveBinding {
                    owner_mod_id: mod_id.to_owned(),
                    owner_generation: owner_gen,
                    tex_token,
                    saved: prev,
                },
            );
            true
        }
        TextureBindTarget::PropHandle(prop_tok) => {
            let Some(root) = vfx_state
                .and_then(|vfx| vfx.mesh_root_by_owner_token(mod_id, owner_gen, prop_tok))
            else {
                return false;
            };
            let Some(mat_handle) = find_material_in_hierarchy(root, mat_query, children_query)
            else {
                return false;
            };
            let prev = if let Some(existing) = state.bindings.get(&bind_key) {
                existing.saved.clone()
            } else {
                let prev_img = materials
                    .get(&mat_handle)
                    .and_then(|m| m.base_color_texture.clone());
                SavedTargetTexture::Material {
                    material: mat_handle.clone(),
                    previous: prev_img,
                }
            };
            if let Some(mut mat) = materials.get_mut(&mat_handle) {
                mat.base_color_texture = Some(image_handle);
            }
            state.bindings.insert(
                bind_key,
                ActiveBinding {
                    owner_mod_id: mod_id.to_owned(),
                    owner_generation: owner_gen,
                    tex_token,
                    saved: prev,
                },
            );
            true
        }
        TextureBindTarget::HudElement(hud_tok) => {
            let Some(entity) = hud_state
                .and_then(|hud| hud.element_entity(mod_id, owner_gen, hud_tok))
            else {
                return false;
            };
            let prev = if let Some(existing) = state.bindings.get(&bind_key) {
                existing.saved.clone()
            } else {
                let prev_node = hud_image_query.get(entity).ok().cloned();
                SavedTargetTexture::HudImageNode {
                    entity,
                    previous: prev_node,
                }
            };
            let Ok(mut ec) = commands.get_entity(entity) else {
                return false;
            };
            ec.insert(ImageNode::new(image_handle));
            state.bindings.insert(
                bind_key,
                ActiveBinding {
                    owner_mod_id: mod_id.to_owned(),
                    owner_generation: owner_gen,
                    tex_token,
                    saved: prev,
                },
            );
            true
        }
    }
}

fn enqueue_pending_bind(
    state: &mut CodemodProceduralState,
    mod_id: &str,
    owner_gen: u64,
    target: TextureBindTarget,
    tex_token: u64,
) {
    let key = (mod_id.to_owned(), owner_gen, target);
    if !state.pending_binds.contains_key(&key) {
        if state.pending_binds.len() >= MAX_PENDING_BINDS_GLOBAL {
            return;
        }
        let mod_pending = state
            .pending_binds
            .keys()
            .filter(|(m, _, _)| m == mod_id)
            .count();
        if mod_pending >= MAX_PENDING_BINDS_PER_MOD {
            return;
        }
    }
    state.pending_binds.insert(
        key,
        PendingBind {
            owner_mod_id: mod_id.to_owned(),
            owner_generation: owner_gen,
            tex_token,
            target,
            attempts: 0,
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub fn sync_procedural_gfx(
    mut commands: Commands,
    bridge: Option<Res<Phase4cProceduralBridge>>,
    asset_budget: Option<Res<AssetBudget>>,
    vfx_state: Option<Res<CodemodVfxState>>,
    hud_state: Option<Res<CodemodHudState>>,
    mut state: ResMut<CodemodProceduralState>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mat_query: Query<&MeshMaterial3d<StandardMaterial>>,
    children_query: Query<&Children>,
    hud_image_query: Query<&ImageNode>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let budget = asset_budget
        .as_deref()
        .map(AssetBudget::effective)
        .unwrap_or_else(CodeModAssetBudget::standard);

    let pending = bridge.drain_commands();
    bridge.reset_frame_budgets();

    for cmd in pending {
        match cmd {
            Phase4cProceduralCommand::CreateDynamicTexture {
                owner,
                token,
                width,
                height,
            } => {
                let mod_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                if width > budget.max_texture_dim || height > budget.max_texture_dim {
                    warn!(
                        "codemod_procedural[{mod_id}]: texture {width}x{height} exceeds CodeModAssetBudget max_texture_dim {}",
                        budget.max_texture_dim
                    );
                    continue;
                }
                let byte_len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
                let usage = state.usage_for_mod(mod_id);
                if usage.texture_count.saturating_add(1) > budget.max_textures
                    || usage.texture_bytes.saturating_add(byte_len) > budget.max_total_texture_bytes
                {
                    warn!(
                        "codemod_procedural[{mod_id}]: dynamic texture exceeds CodeModAssetBudget (textures={}/{}, bytes={}/{})",
                        usage.texture_count + 1,
                        budget.max_textures,
                        usage.texture_bytes + byte_len,
                        budget.max_total_texture_bytes
                    );
                    continue;
                }
                let pixels = vec![0u8; byte_len];
                let image = Image::new(
                    Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    TextureDimension::D2,
                    pixels.clone(),
                    TextureFormat::Rgba8UnormSrgb,
                    RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
                );
                let handle = images.add(image);
                let key = (mod_id.to_owned(), owner_gen, token.get());
                state.textures.insert(
                    key,
                    LiveDynamicTexture {
                        width,
                        height,
                        pixels,
                        image: handle,
                        accounted_bytes: byte_len,
                        dirty: false,
                    },
                );
                let u = state.usage_by_mod.entry(mod_id.to_owned()).or_default();
                u.texture_bytes = u.texture_bytes.saturating_add(byte_len);
                u.texture_count = u.texture_count.saturating_add(1);
            }
            Phase4cProceduralCommand::DrawCanvasOps { owner, token, ops } => {
                let key = (owner.mod_id.to_string(), owner.generation.0, token.get());
                if let Some(tex) = state.textures.get_mut(&key) {
                    rasterize_canvas_ops(tex.width, tex.height, &mut tex.pixels, &ops);
                    tex.dirty = true;
                }
            }
            Phase4cProceduralCommand::BindDynamicTexture { owner, target, tex } => {
                let mod_id = owner.mod_id.to_string();
                let owner_gen = owner.generation.0;
                if state.texture_image(&mod_id, owner_gen, tex.get()).is_none() {
                    continue;
                }
                if !try_apply_bind(
                    &mut state,
                    &mod_id,
                    owner_gen,
                    target,
                    tex.get(),
                    vfx_state.as_deref(),
                    hud_state.as_deref(),
                    &mut commands,
                    &mut materials,
                    &mat_query,
                    &children_query,
                    &hud_image_query,
                ) {
                    enqueue_pending_bind(&mut state, &mod_id, owner_gen, target, tex.get());
                } else {
                    state.pending_binds.remove(&(mod_id, owner_gen, target));
                }
            }
            Phase4cProceduralCommand::CreateProceduralMesh { owner, token, spec } => {
                let mod_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                let est_bytes = spec.estimated_bytes();
                let verts = spec.positions.len();
                let idxs = spec.indices.len();
                let usage = state.usage_for_mod(mod_id);
                if usage.mesh_vertices.saturating_add(verts) > budget.max_vertices
                    || usage.mesh_indices.saturating_add(idxs) > budget.max_indices
                    || usage.mesh_bytes.saturating_add(est_bytes) > budget.max_total_buffer_bytes
                {
                    warn!(
                        "codemod_procedural[{mod_id}]: procedural mesh exceeds CodeModAssetBudget"
                    );
                    continue;
                }
                let mesh_handle = meshes.add(build_bevy_mesh(&spec));
                let mat_handle = materials.add(StandardMaterial {
                    base_color: Color::WHITE,
                    double_sided: spec.double_sided,
                    cull_mode: if spec.double_sided {
                        None
                    } else {
                        Some(bevy::render::render_resource::Face::Back)
                    },
                    ..default()
                });
                let translation = spec
                    .world_pos
                    .map(|p| Vec3::new(p[0], p[1], p[2]))
                    .unwrap_or(Vec3::ZERO);
                let entity = commands
                    .spawn((
                        CodemodProceduralMesh {
                            owner_mod_id: mod_id.to_owned(),
                            owner_generation: owner_gen,
                            handle: token.get(),
                        },
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(mat_handle.clone()),
                        Transform::from_translation(translation),
                        Visibility::Inherited,
                    ))
                    .id();
                state.meshes.insert(
                    (mod_id.to_owned(), owner_gen, token.get()),
                    LiveProceduralMesh {
                        entity,
                        mesh: mesh_handle,
                        material: mat_handle,
                        accounted_bytes: est_bytes,
                        accounted_vertices: verts,
                        accounted_indices: idxs,
                    },
                );
                let u = state.usage_by_mod.entry(mod_id.to_owned()).or_default();
                u.mesh_bytes = u.mesh_bytes.saturating_add(est_bytes);
                u.mesh_vertices = u.mesh_vertices.saturating_add(verts);
                u.mesh_indices = u.mesh_indices.saturating_add(idxs);
            }
            Phase4cProceduralCommand::UpdateProceduralMesh { owner, token, spec } => {
                let mod_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                let key = (mod_id.to_owned(), owner_gen, token.get());
                let Some(existing) = state.meshes.get(&key) else {
                    continue;
                };
                let new_bytes = spec.estimated_bytes();
                let new_verts = spec.positions.len();
                let new_idxs = spec.indices.len();
                let usage = state.usage_for_mod(mod_id);
                let next_bytes = usage
                    .mesh_bytes
                    .saturating_sub(existing.accounted_bytes)
                    .saturating_add(new_bytes);
                let next_verts = usage
                    .mesh_vertices
                    .saturating_sub(existing.accounted_vertices)
                    .saturating_add(new_verts);
                let next_idxs = usage
                    .mesh_indices
                    .saturating_sub(existing.accounted_indices)
                    .saturating_add(new_idxs);
                if next_verts > budget.max_vertices
                    || next_idxs > budget.max_indices
                    || next_bytes > budget.max_total_buffer_bytes
                {
                    warn!(
                        "codemod_procedural[{mod_id}]: procedural mesh update exceeds CodeModAssetBudget"
                    );
                    continue;
                }
                let mesh_handle = existing.mesh.clone();
                let mat_handle = existing.material.clone();
                let entity = existing.entity;
                if let Some(mut m) = meshes.get_mut(&mesh_handle) {
                    *m = build_bevy_mesh(&spec);
                }
                if let Some(mut mat) = materials.get_mut(&mat_handle) {
                    mat.double_sided = spec.double_sided;
                    mat.cull_mode = if spec.double_sided {
                        None
                    } else {
                        Some(bevy::render::render_resource::Face::Back)
                    };
                }
                if let Some(wp) = spec.world_pos {
                    if let Ok(mut ec) = commands.get_entity(entity) {
                        ec.insert(Transform::from_translation(Vec3::new(wp[0], wp[1], wp[2])));
                    }
                }
                if let Some(entry) = state.meshes.get_mut(&key) {
                    entry.accounted_bytes = new_bytes;
                    entry.accounted_vertices = new_verts;
                    entry.accounted_indices = new_idxs;
                }
                let u = state.usage_by_mod.entry(mod_id.to_owned()).or_default();
                u.mesh_bytes = next_bytes;
                u.mesh_vertices = next_verts;
                u.mesh_indices = next_idxs;
            }
            Phase4cProceduralCommand::DestroyDynamicTexture { owner, token } => {
                destroy_texture_dedup(
                    &mut state,
                    owner.mod_id.as_ref(),
                    owner.generation.0,
                    token.get(),
                    &mut commands,
                    &mut images,
                    &mut materials,
                );
            }
            Phase4cProceduralCommand::DestroyProceduralMesh { owner, token } => {
                destroy_mesh_dedup(
                    &mut state,
                    owner.mod_id.as_ref(),
                    owner.generation.0,
                    token.get(),
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                );
            }
            Phase4cProceduralCommand::ReleaseHandles { owner, released } => {
                let mod_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                for (tok, res) in released {
                    match res.kind {
                        HandleKind::DynamicTexture => {
                            destroy_texture_dedup(
                                &mut state,
                                mod_id,
                                owner_gen,
                                tok.get(),
                                &mut commands,
                                &mut images,
                                &mut materials,
                            );
                        }
                        HandleKind::ProceduralMesh => {
                            destroy_mesh_dedup(
                                &mut state,
                                mod_id,
                                owner_gen,
                                tok.get(),
                                &mut commands,
                                &mut meshes,
                                &mut materials,
                            );
                        }
                        HandleKind::MeshInstance => {
                            let key = (
                                mod_id.to_owned(),
                                owner_gen,
                                TextureBindTarget::PropHandle(tok),
                            );
                            state.pending_binds.remove(&key);
                            state.bindings.remove(&key);
                        }
                        HandleKind::HudElement => {
                            let key = (
                                mod_id.to_owned(),
                                owner_gen,
                                TextureBindTarget::HudElement(tok),
                            );
                            state.pending_binds.remove(&key);
                            state.bindings.remove(&key);
                        }
                        _ => {}
                    }
                }
            }
            Phase4cProceduralCommand::RetireOwner { owner } => {
                retire_owner_dedup(
                    &mut state,
                    owner.mod_id.as_ref(),
                    owner.generation.0,
                    &mut commands,
                    &mut images,
                    &mut meshes,
                    &mut materials,
                );
            }
        }
    }

    // Retry unresolved pending texture bindings (e.g. same-frame prop/HUD spawns or async glTF loads).
    if !state.pending_binds.is_empty() {
        let pending_keys: Vec<_> = state.pending_binds.keys().cloned().collect();
        for key in pending_keys {
            let Some(pb) = state.pending_binds.get(&key).cloned() else {
                continue;
            };
            // Drop if the texture itself is no longer live.
            if state
                .texture_image(&pb.owner_mod_id, pb.owner_generation, pb.tex_token)
                .is_none()
            {
                state.pending_binds.remove(&key);
                continue;
            }
            if try_apply_bind(
                &mut state,
                &pb.owner_mod_id,
                pb.owner_generation,
                pb.target,
                pb.tex_token,
                vfx_state.as_deref(),
                hud_state.as_deref(),
                &mut commands,
                &mut materials,
                &mat_query,
                &children_query,
                &hud_image_query,
            ) {
                state.pending_binds.remove(&key);
            } else if let Some(entry) = state.pending_binds.get_mut(&key) {
                entry.attempts = entry.attempts.saturating_add(1);
                if entry.attempts >= MAX_PENDING_BIND_TICKS {
                    state.pending_binds.remove(&key);
                }
            }
        }
    }

    // Upload dirty dynamic textures into Bevy `Assets<Image>`.
    for tex in state.textures.values_mut() {
        if tex.dirty {
            if let Some(mut img) = images.get_mut(&tex.image) {
                img.data = Some(tex.pixels.clone());
            }
            tex.dirty = false;
        }
    }
}

fn find_material_in_hierarchy(
    entity: Entity,
    mat_query: &Query<&MeshMaterial3d<StandardMaterial>>,
    children_query: &Query<&Children>,
) -> Option<Handle<StandardMaterial>> {
    if let Ok(mat) = mat_query.get(entity) {
        return Some(mat.0.clone());
    }
    let mut stack = vec![entity];
    while let Some(e) = stack.pop() {
        if let Ok(children) = children_query.get(e) {
            for child in children.iter() {
                if let Ok(mat) = mat_query.get(child) {
                    return Some(mat.0.clone());
                }
                stack.push(child);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::OwnedResource;
    use nvf_play::codemod_p2a::fnv_codemod::phase4c_procedural::{
        CanvasOp, Phase4cProceduralHost, RectOp, Rgba8,
    };

    fn owner(id: &str, gen: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(gen),
            TierKind::Gameplay,
        )
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<CodemodVfxState>()
            .init_resource::<CodemodHudState>()
            .insert_resource(Phase4cProceduralBridge::new())
            .add_plugins(CodemodProceduralPlugin);
        app
    }

    fn tri_mesh(pos: [f32; 3]) -> ProceduralMeshSpec {
        ProceduralMeshSpec {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            world_pos: Some(pos),
            double_sided: true,
        }
    }

    #[test]
    fn rasterizes_uploads_binds_and_restores_on_release() {
        let mut app = test_app();
        let o = owner("gfx-mod", 1);
        let tex_tok = HandleToken::new(10).unwrap();
        let mesh_tok = HandleToken::new(11).unwrap();
        let hud_tok = HandleToken::new(12).unwrap();

        // Spawn a HUD element in CodemodHudState with no initial ImageNode.
        let hud_entity = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .resource_mut::<CodemodHudState>()
            .insert_test_element(o.clone(), hud_tok, hud_entity);

        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: o.clone(),
                token: tex_tok,
                width: 16,
                height: 16,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::DrawCanvasOps {
                owner: o.clone(),
                token: tex_tok,
                ops: vec![
                    CanvasOp::Clear(Rgba8 { r: 0, g: 0, b: 0, a: 255 }),
                    CanvasOp::FillRect(RectOp {
                        x: 2,
                        y: 2,
                        width: 4,
                        height: 4,
                        color: Rgba8 { r: 255, g: 128, b: 0, a: 255 },
                        stroke_width: 0,
                    }),
                ],
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::CreateProceduralMesh {
                owner: o.clone(),
                token: mesh_tok,
                spec: tri_mesh([1.0, 2.0, 3.0]),
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: o.clone(),
                target: TextureBindTarget::ProceduralMesh(mesh_tok),
                tex: tex_tok,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: o.clone(),
                target: TextureBindTarget::HudElement(hud_tok),
                tex: tex_tok,
            })
            .unwrap();

        app.update();

        let state = app.world().resource::<CodemodProceduralState>();
        let img_handle = state.texture_image("gfx-mod", 1, 10).unwrap();
        let mat_handle = state.mesh_material("gfx-mod", 1, 11).unwrap();
        let img = app.world().resource::<Assets<Image>>().get(&img_handle).unwrap();
        let px = img.data.as_ref().unwrap();
        let idx = (3 * 16 + 3) * 4;
        assert_eq!(&px[idx..idx + 4], &[255, 128, 0, 255]);

        // Verify live bindings on both StandardMaterial and HUD ImageNode.
        let mat = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&mat_handle)
            .unwrap();
        assert_eq!(mat.base_color_texture.as_ref(), Some(&img_handle));
        assert!(app.world().entity(hud_entity).get::<ImageNode>().is_some());

        // Individual destroy restores both targets and frees texture budget.
        bridge
            .execute(Phase4cProceduralCommand::DestroyDynamicTexture {
                owner: o.clone(),
                token: tex_tok,
            })
            .unwrap();
        app.update();

        let mat = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&mat_handle)
            .unwrap();
        assert!(mat.base_color_texture.is_none());
        assert!(app.world().entity(hud_entity).get::<ImageNode>().is_none());
        let usage = app
            .world()
            .resource::<CodemodProceduralState>()
            .usage_for_mod("gfx-mod");
        assert_eq!(usage.texture_count, 0);
        assert_eq!(usage.texture_bytes, 0);
        assert_eq!(usage.mesh_vertices, 3);
    }

    #[test]
    fn same_frame_release_and_retire_deduplicates_budget_and_preserves_gen2() {
        let mut app = test_app();
        let gen1 = owner("gfx-mod", 1);
        let gen2 = owner("gfx-mod", 2);
        let t1 = HandleToken::new(1).unwrap();
        let m1 = HandleToken::new(2).unwrap();
        let t2 = HandleToken::new(3).unwrap();

        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: gen1.clone(),
                token: t1,
                width: 32,
                height: 32,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::CreateProceduralMesh {
                owner: gen1.clone(),
                token: m1,
                spec: tri_mesh([0.0, 0.0, 0.0]),
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: gen2.clone(),
                token: t2,
                width: 16,
                height: 16,
            })
            .unwrap();
        app.update();

        // Queue BOTH ReleaseHandles AND RetireOwner for gen1 in the SAME frame!
        bridge
            .execute(Phase4cProceduralCommand::ReleaseHandles {
                owner: gen1.clone(),
                released: vec![
                    (t1, OwnedResource::new(HandleKind::DynamicTexture, 0)),
                    (m1, OwnedResource::new(HandleKind::ProceduralMesh, 0)),
                ],
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::RetireOwner { owner: gen1 })
            .unwrap();
        app.update();

        // Gen 1 is completely gone; Gen 2's 16x16 texture (1024 bytes) is untouched and exact!
        let state = app.world().resource::<CodemodProceduralState>();
        assert!(state.texture_image("gfx-mod", 1, 1).is_none());
        assert!(state.mesh_entity("gfx-mod", 1, 2).is_none());
        assert!(state.texture_image("gfx-mod", 2, 3).is_some());
        let usage = state.usage_for_mod("gfx-mod");
        assert_eq!(usage.texture_count, 1);
        assert_eq!(usage.texture_bytes, 16 * 16 * 4);
        assert_eq!(usage.mesh_bytes, 0);
        assert_eq!(usage.mesh_vertices, 0);
    }

    #[test]
    fn enforces_asset_budget_quotas() {
        let mut app = test_app();
        let o = owner("quota-mod", 1);
        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        // Standard CodeModAssetBudget allows max_textures = 32. Create 33 small textures: 33rd is rejected.
        for i in 1..=33u64 {
            bridge
                .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                    owner: o.clone(),
                    token: HandleToken::new(i).unwrap(),
                    width: 4,
                    height: 4,
                })
                .unwrap();
        }
        app.update();
        let usage = app
            .world()
            .resource::<CodemodProceduralState>()
            .usage_for_mod("quota-mod");
        assert_eq!(usage.texture_count, 32);
    }

    #[test]
    fn same_frame_create_and_bind_retries_for_prop_and_hud_targets() {
        let mut app = test_app();
        let o = owner("deferred-mod", 1);
        let tex_tok = HandleToken::new(100).unwrap();
        let prop_tok = HandleToken::new(101).unwrap();
        let hud_tok = HandleToken::new(102).unwrap();

        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: o.clone(),
                token: tex_tok,
                width: 8,
                height: 8,
            })
            .unwrap();
        // Bind BEFORE prop and HUD entities materialize (simulating same-frame deferred spawn / async glTF).
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: o.clone(),
                target: TextureBindTarget::PropHandle(prop_tok),
                tex: tex_tok,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: o.clone(),
                target: TextureBindTarget::HudElement(hud_tok),
                tex: tex_tok,
            })
            .unwrap();

        // Tick 1: neither target exists yet -> both retained in pending_binds.
        app.update();
        assert_eq!(
            app.world()
                .resource::<CodemodProceduralState>()
                .pending_bind_count(),
            2
        );

        // Now materialize the prop (with child MeshMaterial3d) and HUD element!
        let prop_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let prop_root = app
            .world_mut()
            .spawn((Transform::default(), Visibility::Inherited))
            .with_children(|p| {
                p.spawn(MeshMaterial3d(prop_mat.clone()));
            })
            .id();
        app.world_mut()
            .resource_mut::<CodemodVfxState>()
            .insert_test_mesh_root(o.clone(), prop_tok, prop_root);

        let hud_entity = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .resource_mut::<CodemodHudState>()
            .insert_test_element(o.clone(), hud_tok, hud_entity);

        // Tick 2: both pending binds resolve cleanly onto the live material & HUD ImageNode!
        app.update();
        let state = app.world().resource::<CodemodProceduralState>();
        assert_eq!(state.pending_bind_count(), 0);
        let img_handle = state.texture_image("deferred-mod", 1, 100).unwrap();
        let mat = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&prop_mat)
            .unwrap();
        assert_eq!(mat.base_color_texture.as_ref(), Some(&img_handle));
        let hud_img = app.world().entity(hud_entity).get::<ImageNode>().unwrap();
        assert_eq!(hud_img.image, img_handle);
    }

    #[test]
    fn destroy_unresolved_mesh_purges_pending_bind_while_texture_stays_live() {
        let mut app = test_app();
        let o = owner("mesh-cancel-mod", 1);
        let tex_tok = HandleToken::new(10).unwrap();
        let absent_mesh_tok = HandleToken::new(11).unwrap();

        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: o.clone(),
                token: tex_tok,
                width: 8,
                height: 8,
            })
            .unwrap();
        // Bind to an unresolved/budget-rejected procedural mesh handle while texture is live.
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: o.clone(),
                target: TextureBindTarget::ProceduralMesh(absent_mesh_tok),
                tex: tex_tok,
            })
            .unwrap();
        app.update();
        assert_eq!(
            app.world()
                .resource::<CodemodProceduralState>()
                .pending_bind_count(),
            1
        );

        // Destroying the absent mesh must purge the pending bind immediately even though
        // the mesh entry is absent and the texture remains live.
        bridge
            .execute(Phase4cProceduralCommand::DestroyProceduralMesh {
                owner: o,
                token: absent_mesh_tok,
            })
            .unwrap();
        app.update();
        let state = app.world().resource::<CodemodProceduralState>();
        assert_eq!(state.pending_bind_count(), 0);
        assert!(state.texture_image("mesh-cancel-mod", 1, 10).is_some());
    }

    #[test]
    fn pending_binds_cancelled_on_release_and_retire_never_bind_late_targets() {
        let mut app = test_app();
        let gen1 = owner("cancel-mod", 1);
        let gen2 = owner("cancel-mod", 2);
        let tex_rel = HandleToken::new(1).unwrap();
        let prop_rel_target = HandleToken::new(2).unwrap();
        let hud_rel_target = HandleToken::new(7).unwrap();
        let tex_retire = HandleToken::new(3).unwrap();
        let hud_retire = HandleToken::new(4).unwrap();
        let tex_gen2 = HandleToken::new(5).unwrap();
        let hud_gen2 = HandleToken::new(6).unwrap();

        let bridge = app.world().resource::<Phase4cProceduralBridge>().clone();
        for (o, t) in [
            (&gen1, tex_rel),
            (&gen1, tex_retire),
            (&gen2, tex_gen2),
        ] {
            bridge
                .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                    owner: o.clone(),
                    token: t,
                    width: 8,
                    height: 8,
                })
                .unwrap();
        }
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: gen1.clone(),
                target: TextureBindTarget::PropHandle(prop_rel_target),
                tex: tex_rel,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: gen1.clone(),
                target: TextureBindTarget::HudElement(hud_rel_target),
                tex: tex_rel,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: gen1.clone(),
                target: TextureBindTarget::HudElement(hud_retire),
                tex: tex_retire,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::BindDynamicTexture {
                owner: gen2.clone(),
                target: TextureBindTarget::HudElement(hud_gen2),
                tex: tex_gen2,
            })
            .unwrap();
        app.update();
        assert_eq!(
            app.world()
                .resource::<CodemodProceduralState>()
                .pending_bind_count(),
            4
        );

        // 1) Release BOTH MeshInstance and HudElement handles individually BEFORE RetireOwner.
        bridge
            .execute(Phase4cProceduralCommand::ReleaseHandles {
                owner: gen1.clone(),
                released: vec![
                    (
                        prop_rel_target,
                        OwnedResource::new(HandleKind::MeshInstance, 0),
                    ),
                    (
                        hud_rel_target,
                        OwnedResource::new(HandleKind::HudElement, 0),
                    ),
                ],
            })
            .unwrap();
        app.update();
        // Both released pending binds must drop immediately while gen1 + tex_rel remain live!
        assert_eq!(
            app.world()
                .resource::<CodemodProceduralState>()
                .pending_bind_count(),
            2
        );
        assert!(app
            .world()
            .resource::<CodemodProceduralState>()
            .texture_image("cancel-mod", 1, 1)
            .is_some());

        // Materialize late prop + HUD targets while gen1 and tex_rel are STILL LIVE:
        // individual ReleaseHandles alone must prevent either target from binding.
        let prop_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let prop_root = app.world_mut().spawn(MeshMaterial3d(prop_mat.clone())).id();
        app.world_mut()
            .resource_mut::<CodemodVfxState>()
            .insert_test_mesh_root(gen1.clone(), prop_rel_target, prop_root);

        let hud_rel_entity = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .resource_mut::<CodemodHudState>()
            .insert_test_element(gen1.clone(), hud_rel_target, hud_rel_entity);

        app.update();
        assert!(app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&prop_mat)
            .unwrap()
            .base_color_texture
            .is_none());
        assert!(app.world().entity(hud_rel_entity).get::<ImageNode>().is_none());

        // 2) Now retire gen1 -> cancels gen1's remaining pending bind, leaving gen2 untouched!
        bridge
            .execute(Phase4cProceduralCommand::RetireOwner { owner: gen1.clone() })
            .unwrap();
        app.update();
        assert_eq!(
            app.world()
                .resource::<CodemodProceduralState>()
                .pending_bind_count(),
            1
        );

        let hud1_entity = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .resource_mut::<CodemodHudState>()
            .insert_test_element(gen1, hud_retire, hud1_entity);

        let hud2_entity = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .resource_mut::<CodemodHudState>()
            .insert_test_element(gen2, hud_gen2, hud2_entity);

        app.update();
        // Retired gen1 HUD MUST NOT bind; gen2 HUD MUST bind!
        assert!(app.world().entity(hud1_entity).get::<ImageNode>().is_none());
        let gen2_img = app
            .world()
            .resource::<CodemodProceduralState>()
            .texture_image("cancel-mod", 2, 5)
            .unwrap();
        assert_eq!(
            app.world()
                .entity(hud2_entity)
                .get::<ImageNode>()
                .unwrap()
                .image,
            gen2_img
        );
    }
}
