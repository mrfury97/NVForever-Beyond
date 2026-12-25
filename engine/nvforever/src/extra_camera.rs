//! Clean-room JIP LN `AttachExtraCamera` / `ProjectExtraCamera` consumer
//! (`fnv_extender::nvse_jip14`, `docs/spec-notes/jip-last-14.md`).
//!
//! Spawns a bounded secondary Bevy `Camera3d` rendering the world (excluding first-person
//! arms) into an `Rgba16Float` `Image` render target and binds that image onto a private
//! cloned `NifMaterial` of the requested target geometry node. When no extra cameras are
//! registered in `Game::extra_cameras`, the system exits immediately with zero queries or
//! allocations [design].

use fnv_extender::traits::*;
use crate::nif_mirror::{rig_names, root_of_cached, MirrorSystems, RenamedNifNode, RigNames, Rigs, VisualRootCache, Visuals};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::camera::{CameraUpdateSystems, Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::SimulationLightSystems;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use fnv_game::nif_blocks::ModelView;
use fnv_extender::nvse_jip14::{ExtraCameraTarget, EXTRA_CAMERA_MAX};
use fnv_sim::FormId;
use nvf_assets::actor::ShapeName;
use nvf_assets::NifMaterial;
use nvf_play::script::ScriptState;
use nvf_play::PlayerCamera;
use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

/// Base render order for extra cameras (well before the main camera `0` and 3D scope
/// lens `-4`, so projected textures are up to date before the main pass draws them) [design].
const EXTRA_CAMERA_BASE_ORDER: isize = -10;

/// Align an anchor node's world rotation to Bevy `Camera3d`'s local `(-Z, +Y, +X)`
/// (forward, up, right) basis by rotating `-FRAC_PI_2` around local `+Y`, mapping
/// Bevy's camera basis onto the anchor's `(+X, +Y, +Z)` axes [design].
///
/// Assumes an extra camera attached under `parentNode` by JIP LN `AttachExtraCamera`
/// sits at an identity local transform and looks along local `+X` with `+Y` up and
/// `+Z` right [hypothesis: `docs/spec-notes/jip-last-14.md` documents only that
/// `AttachExtraCamera` anchors the camera to `parentNode`, and JIP LN's DLL/source
/// was not consulted].
fn nif_node_to_camera_rotation(anchor_rotation: Quat) -> Quat {
    anchor_rotation * Quat::from_rotation_y(-FRAC_PI_2)
}

/// Safely derive a unit-scale world camera transform from an anchor node's
/// `GlobalTransform`. Returns `None` for non-finite or zero/degenerate-scale matrices so
/// degenerate NIF nodes never panic in `to_scale_rotation_translation` or emit `NaN`
/// camera orientations [design].
fn safe_camera_transform(anchor: &GlobalTransform) -> Option<Transform> {
    const MIN_SCALE: f32 = 1e-5;
    const MIN_DET: f32 = 1e-12;
    let affine = anchor.affine();
    let translation = Vec3::from(affine.translation);
    if !translation.is_finite() {
        return None;
    }
    let m = Mat3::from(affine.matrix3);
    if !m.is_finite() {
        return None;
    }
    let det = m.determinant();
    let sx = m.x_axis.length();
    let sy = m.y_axis.length();
    let sz = m.z_axis.length();
    if !det.is_finite() || det.abs() < MIN_DET || sx < MIN_SCALE || sy < MIN_SCALE || sz < MIN_SCALE {
        return None;
    }
    let sign = if det < 0.0 { -1.0 } else { 1.0 };
    let rot_mat = Mat3::from_cols(m.x_axis / sx, m.y_axis / sy, (m.z_axis / sz) * sign);
    let rot = Quat::from_mat3(&rot_mat);
    if !rot.is_finite() || rot.length_squared() < 1e-6 {
        return None;
    }
    let rotation = nif_node_to_camera_rotation(rot.normalize());
    if !rotation.is_finite() {
        return None;
    }
    Some(Transform { translation, rotation, scale: Vec3::ONE })
}

/// Marker on Bevy secondary camera entities managed by [`ExtraCameraPlugin`].
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ExtraCameraTag;

/// Per-target-entity ownership record ensuring multi-camera contention on one geometry
/// entity never overwrites `original_material` with another camera's projected clone [design].
struct TargetMaterialOwner {
    original_material: Handle<NifMaterial>,
    projected_material: Handle<NifMaterial>,
}

struct LiveExtraCamera {
    camera_entity: Entity,
    image: Handle<Image>,
    pixel_size: u32,
}

#[derive(Default, Clone)]
struct CachedNode {
    reference: u32,
    node_name: Option<String>,
    first_drawn: bool,
    primary_root: Option<Entity>,
    entity: Option<Entity>,
}

#[derive(Default)]
struct CachedExtraNodes {
    anchor: CachedNode,
    target: CachedNode,
}

#[derive(Resource, Default)]
pub(crate) struct ExtraCameraState {
    session: Option<Arc<()>>,
    active: HashMap<String, LiveExtraCamera>,
    /// Cached anchor/target entity resolution per camera key to avoid walking NIF trees every frame [design].
    cached_nodes: HashMap<String, CachedExtraNodes>,
    /// True original vs projected material handles keyed by target geometry entity.
    bound_targets: HashMap<Entity, TargetMaterialOwner>,
    /// Number of non-idle sync passes executed (remains `0` when no extra cameras are
    /// registered; read by tests to verify zero-work idle control) [design].
    #[cfg(test)]
    pub(crate) sync_work_count: u64,
}

pub struct ExtraCameraPlugin;

impl Plugin for ExtraCameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ExtraCameraState>().add_systems(
            PostUpdate,
            sync.after(MirrorSystems)
                .after(TransformSystems::Propagate)
                .after(crate::underwater::underwater_fog)
                .before(VisibilitySystems::UpdateFrusta)
                // Active secondary cameras need sun cascades and camera projection
                // updates in the same frame (matching `reflection` and `minimap_render`).
                .before(SimulationLightSystems::UpdateDirectionalLightCascades)
                .before(CameraUpdateSystems),
        );
    }
}

type NodesRead<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static Name>,
        Option<&'static Children>,
        Option<&'static ShapeName>,
        Has<RenamedNifNode>,
        Option<&'static Visibility>,
        Option<&'static ChildOf>,
        Option<&'static InheritedVisibility>,
    ),
>;

type DrawnMaterials<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static MeshMaterial3d<NifMaterial>>,
        Option<&'static crate::mesh_terrain_blend::BlendShape>,
        Option<&'static nvf_assets::nif_material::MaterialOverride>,
        Option<&'static nvf_assets::nif_material::HoledCopy>,
        Option<&'static nvf_assets::nif_material::ProjectedCopy>,
    ),
>;

type LiveCameras<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Camera,
        &'static mut RenderTarget,
        &'static mut Projection,
        &'static mut DistanceFog,
        &'static mut Transform,
        &'static mut GlobalTransform,
    ),
    With<ExtraCameraTag>,
>;

type MainCamQuery<'w, 's> = Query<'w, 's, (&'static Projection, &'static DistanceFog), (With<PlayerCamera>, Without<ExtraCameraTag>)>;

fn target_image(images: &mut Assets<Image>, px: u32) -> Handle<Image> {
    let mut image = Image::new_uninit(
        Extent3d { width: px, height: px, depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

fn node_label(e: Entity, nodes: &NodesRead, rig: &RigNames) -> String {
    let entry = nodes.get(e).ok();
    if let Some(name) = entry.as_ref().filter(|n| n.3).and_then(|n| n.0) {
        return name.as_str().to_string();
    }
    if rig.is_root(e) {
        if let Some(n) = rig.name_of(e) {
            return n.to_string();
        }
    }
    entry
        .and_then(|n| n.0.map(|n| n.as_str().to_string()))
        .or_else(|| rig.name_of(e).map(str::to_string))
        .unwrap_or_default()
}

fn walk_read(root: Entity, nodes: &NodesRead, rig: &RigNames) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    if rig.is_root(root) {
        out.push(root);
    }
    if let Ok((_, Some(ch), ..)) = nodes.get(root) {
        stack.extend(ch.iter().rev());
    }
    while let Some(e) = stack.pop() {
        out.push(e);
        if let Ok((_, Some(ch), ..)) = nodes.get(e) {
            stack.extend(ch.iter().rev());
        }
    }
    if out.is_empty() {
        out.push(root);
    }
    out
}

fn find_node_read(root: Entity, target: &str, nodes: &NodesRead, rig: &RigNames, eligible: impl Fn(Entity) -> bool) -> Option<Entity> {
    let mut all = walk_read(root, nodes, rig);
    all.retain(|&entity| eligible(entity));
    let exact = all.iter().copied().find(|&e| node_label(e, nodes, rig) == target);
    if exact.is_some() {
        return exact;
    }
    let ci = all.iter().copied().find(|&e| node_label(e, nodes, rig).eq_ignore_ascii_case(target));
    if ci.is_some() {
        return ci;
    }
    let trimmed = target.trim_start_matches('#');
    all.into_iter().find(|&e| {
        nodes.get(e).ok().and_then(|n| n.2).is_some_and(|shape| {
            shape.0.trim_start_matches('#').eq_ignore_ascii_case(trimmed)
        })
    })
}

fn view_order(r: u32, rigs: &Rigs) -> &'static [ModelView] {
    if r != FormId::PLAYER_REF.0 {
        return &[ModelView::Reference];
    }
    let first_drawn = rigs.1.as_deref().is_some_and(|pb| pb.first_person_drawn());
    if first_drawn {
        &[ModelView::FirstPerson, ModelView::ThirdPerson]
    } else {
        &[ModelView::ThirdPerson, ModelView::FirstPerson]
    }
}

fn resolve_node_with_view(
    r: u32,
    node: Option<&str>,
    rigs: &Rigs,
    visuals: &Visuals,
    cache: Option<&VisualRootCache>,
    nodes: &NodesRead,
    eligible: impl Fn(Entity) -> bool,
) -> Option<(ModelView, Entity)> {
    for &view in view_order(r, rigs) {
        let Some(root) = root_of_cached(r, view, rigs, visuals, cache) else { continue };
        match node {
            None if eligible(root) => return Some((view, root)),
            None => {}
            Some(name) => {
                let rig = rig_names(r, view, rigs);
                if let Some(found) = find_node_read(root, name, nodes, &rig, &eligible) {
                    return Some((view, found));
                }
            }
        }
    }
    None
}

#[cfg_attr(not(test), allow(dead_code))]
fn resolve_node(
    r: u32,
    node: Option<&str>,
    rigs: &Rigs,
    visuals: &Visuals,
    cache: Option<&VisualRootCache>,
    nodes: &NodesRead,
    eligible: impl Fn(Entity) -> bool,
) -> Option<Entity> {
    resolve_node_with_view(r, node, rigs, visuals, cache, nodes, eligible).map(|(_, entity)| entity)
}

fn entity_matches_node(
    entity: Entity,
    r: u32,
    node: Option<&str>,
    rigs: &Rigs,
    visuals: &Visuals,
    cache: Option<&VisualRootCache>,
    nodes: &NodesRead,
) -> bool {
    let Ok(entry) = nodes.get(entity) else {
        return false;
    };
    let Some(target) = node else {
        return view_order(r, rigs)
            .iter()
            .find_map(|&view| root_of_cached(r, view, rigs, visuals, cache))
            == Some(entity);
    };
    let trimmed = target.trim_start_matches('#');
    if entry.2.is_some_and(|shape| shape.0.trim_start_matches('#').eq_ignore_ascii_case(trimmed)) {
        return true;
    }
    for &view in view_order(r, rigs) {
        let rig = rig_names(r, view, rigs);
        if node_label(entity, nodes, &rig).eq_ignore_ascii_case(target) {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn resolve_node_cached(
    slot: &mut CachedNode,
    r: u32,
    node: Option<&str>,
    rigs: &Rigs,
    visuals: &Visuals,
    cache: Option<&VisualRootCache>,
    nodes: &NodesRead,
    eligible: impl Fn(Entity) -> bool,
) -> Option<Entity> {
    let primary_view = view_order(r, rigs)[0];
    let first_drawn = r == FormId::PLAYER_REF.0 && rigs.1.as_deref().is_some_and(|pb| pb.first_person_drawn());
    let primary_root = root_of_cached(r, primary_view, rigs, visuals, cache);
    if slot.reference == r
        && slot.node_name.as_deref() == node
        && slot.first_drawn == first_drawn
        && slot.primary_root == primary_root
    {
        if let Some(entity) = slot.entity {
            if eligible(entity) && entity_matches_node(entity, r, node, rigs, visuals, cache, nodes) {
                return Some(entity);
            }
        }
    }
    let resolved = resolve_node_with_view(r, node, rigs, visuals, cache, nodes, eligible);
    slot.reference = r;
    if slot.node_name.as_deref() != node {
        slot.node_name = node.map(str::to_string);
    }
    slot.first_drawn = first_drawn;
    match resolved {
        // Only cache hits from the primary view (and keyed to primary_root) so secondary-view
        // fallbacks (e.g. 3P while 1P attachment is still spawning) re-check primary_view on
        // the next frame, and primary root rebuilds invalidate immediately [design].
        Some((view, entity)) if view == primary_view => {
            slot.primary_root = primary_root;
            slot.entity = Some(entity);
            Some(entity)
        }
        Some((_, entity)) => {
            slot.primary_root = None;
            slot.entity = None;
            Some(entity)
        }
        None => {
            slot.primary_root = None;
            slot.entity = None;
            None
        }
    }
}

/// Checks whether the projected lens target (or any of its ancestors) is currently hidden.
/// Evaluates `Visibility` up the `ChildOf` chain directly because `extra_camera::sync` runs
/// after `MirrorSystems` (which applies `SetNifBlockFlag` visibility edits) and before
/// `VisibilityPropagate`, ensuring zero-frame ADS reveal lag while gating hipfire off [design].
fn is_target_hidden(target: Entity, nodes: &NodesRead) -> bool {
    let mut cur = target;
    for _ in 0..32 {
        let Ok((_, _, _, _, vis, parent, inherited)) = nodes.get(cur) else {
            return false;
        };
        match vis {
            Some(Visibility::Hidden) => return true,
            Some(Visibility::Visible) => return false,
            Some(Visibility::Inherited) => {
                if let Some(p) = parent {
                    cur = p.parent();
                    continue;
                }
                return false;
            }
            None => {
                return inherited.is_some_and(|iv| !iv.get());
            }
        }
    }
    false
}

fn same_fog(a: &DistanceFog, b: &DistanceFog) -> bool {
    a.color == b.color
        && a.directional_light_color == b.directional_light_color
        && a.directional_light_exponent == b.directional_light_exponent
        && a.nvf_params == b.nvf_params
        && match (&a.falloff, &b.falloff) {
            (FogFalloff::Linear { start: s0, end: e0 }, FogFalloff::Linear { start: s1, end: e1 }) => {
                s0 == s1 && e0 == e1
            }
            (FogFalloff::Exponential { density: d0 }, FogFalloff::Exponential { density: d1 }) => d0 == d1,
            (FogFalloff::ExponentialSquared { density: d0 }, FogFalloff::ExponentialSquared { density: d1 }) => d0 == d1,
            (
                FogFalloff::Atmospheric { extinction: x0, inscattering: i0 },
                FogFalloff::Atmospheric { extinction: x1, inscattering: i1 },
            ) => x0 == x1 && i0 == i1,
            _ => false,
        }
}

/// Put `material` on the screen in place of what it wears (`worn`, beneath a cloak): beneath
/// an effect shader's holed copy as its source when one is worn, which the play copies again,
/// so no frame shows it bare (#5134); else worn.
fn wear(commands: &mut Commands, e: Entity, material: Handle<NifMaterial>, worn: &Handle<NifMaterial>, holed: Option<&nvf_assets::nif_material::HoledCopy>) {
    match holed.filter(|h| h.copy == *worn) {
        Some(h) => commands.entity(e).try_insert(nvf_assets::nif_material::HoledCopy { source: material, copy: h.copy.clone() }),
        None => commands.entity(e).try_insert(MeshMaterial3d(material)),
    };
}

fn restore_target_material(entity: Entity, owner: TargetMaterialOwner, commands: &mut Commands, drawn: &DrawnMaterials) {
    if let Ok((handle, blend, drawing, holed, projected)) = drawn.get(entity) {
        // Blend-aware as the bind is: a mesh-terrain blend shape's own material.
        let Some(current) = nvf_assets::nif_surface_blend::source_material(handle, blend) else { return };
        let worn = nvf_assets::nif_material::plain_material(current, drawing);
        let mark = projected.filter(|p| p.copy == owner.projected_material);
        if nvf_assets::nif_material::unholed(worn, holed).id() == owner.projected_material.id() {
            // A swap or an edit since the last bind left its material as the mark's source.
            let original = mark.map_or(owner.original_material, |p| p.source.clone());
            wear(commands, entity, original, worn, holed);
        }
        if mark.is_some() {
            commands.entity(entity).try_remove::<nvf_assets::nif_material::ProjectedCopy>();
        }
    }
}

fn teardown_all(
    active: &mut HashMap<String, LiveExtraCamera>,
    bound_targets: &mut HashMap<Entity, TargetMaterialOwner>,
    commands: &mut Commands,
    drawn: &DrawnMaterials,
) {
    for (_, live) in active.drain() {
        commands.entity(live.camera_entity).try_despawn();
    }
    for (entity, owner) in bound_targets.drain() {
        restore_target_material(entity, owner, commands, drawn);
    }
}

/// The projected screen's material: a copy of the shape's own showing the camera's picture,
/// unlit and out of the fog, with every authored map cleared as other unlit copies are
/// (`authored::clear_for_unlit_copy`): Bevy runs the depth-map parallax before its unlit
/// test, so a height-mapped screen would otherwise shift the feed.
fn projected_copy(source: &NifMaterial, image: &Handle<Image>) -> NifMaterial {
    let mut copy = source.clone();
    copy.base.base_color_texture = Some(image.clone());
    copy.base.unlit = true;
    copy.base.fog_enabled = false;
    nvf_assets::authored::clear_for_unlit_copy(&mut copy);
    copy
}

fn bind_target_material(
    target_entity: Entity,
    image: &Handle<Image>,
    bound_targets: &mut HashMap<Entity, TargetMaterialOwner>,
    commands: &mut Commands,
    drawn: &DrawnMaterials,
    materials: &mut Assets<NifMaterial>,
) {
    let Ok((handle, blend, drawing, holed, projected)) = drawn.get(target_entity) else { return };
    let Some(handle) = nvf_assets::nif_surface_blend::source_material(handle, blend) else { return };
    // The screen's material as worn, beneath a cloak and an effect shader's holed copy (#5134).
    let worn = nvf_assets::nif_material::plain_material(handle, drawing);
    let current_plain = nvf_assets::nif_material::unholed(worn, holed).clone();

    let source = match bound_targets.get(&target_entity) {
        Some(entry) if current_plain.id() == entry.projected_material.id() => {
            // A swap or a script's edit put a new own material beneath the projection (the
            // mark's source, #5134): project that one.
            match projected.filter(|p| p.copy == entry.projected_material && p.source != entry.original_material) {
                Some(p) => p.source.clone(),
                None => {
                    if let Some(mut mat) = materials.get_mut(&entry.projected_material) {
                        if mat.base.base_color_texture.as_ref().map(Handle::id) != Some(image.id()) {
                            mat.base.base_color_texture = Some(image.clone());
                        }
                    }
                    return;
                }
            }
        }
        // First bound, or an external system replaced the entity's material while projected:
        // adopt the new external handle as the true original and rebuild the projected clone.
        _ => current_plain,
    };
    let Some(copy) = materials.get(&source).map(|m| projected_copy(m, image)) else { return };
    let projected_material = materials.add(copy);
    wear(commands, target_entity, projected_material.clone(), worn, holed);
    commands.entity(target_entity).try_insert(nvf_assets::nif_material::ProjectedCopy { source: source.clone(), copy: projected_material.clone() });
    let current_plain = source;
    bound_targets.insert(
        target_entity,
        TargetMaterialOwner {
            original_material: current_plain,
            projected_material,
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn sync(
    script: Option<Res<ScriptState>>,
    mut state: ResMut<ExtraCameraState>,
    commands: Commands,
    rigs: Rigs,
    visuals: Visuals,
    visual_cache: Option<Res<VisualRootCache>>,
    nodes: NodesRead,
    globals: Query<&GlobalTransform, Without<ExtraCameraTag>>,
    drawn: DrawnMaterials,
    main_cam: MainCamQuery,
    live_cams: LiveCameras,
    images: Option<ResMut<Assets<Image>>>,
    materials: Option<ResMut<Assets<NifMaterial>>>,
) {
    let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else {
        if !state.active.is_empty() || !state.bound_targets.is_empty() || !state.cached_nodes.is_empty() {
            let mut commands = commands;
            let state = &mut *state;
            teardown_all(&mut state.active, &mut state.bound_targets, &mut commands, &drawn);
            state.cached_nodes.clear();
            state.session = None;
        }
        return;
    };
    let (Some(images), Some(materials)) = (images, materials) else { return };
    sync_game_with_cache(
        &rt.game,
        &mut state,
        commands,
        &rigs,
        &visuals,
        visual_cache.as_deref(),
        &nodes,
        &globals,
        &drawn,
        &main_cam,
        live_cams,
        images,
        materials,
    );
}

/// Core extra-camera reconciler separated from `ScriptState` so headless ECS tests can
/// exercise the full attach -> project -> update -> detach -> session-reset pipeline.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn sync_game(
    game: &fnv_game::game::Game<'_>,
    state: &mut ExtraCameraState,
    commands: Commands,
    rigs: &Rigs,
    visuals: &Visuals,
    nodes: &NodesRead,
    globals: &Query<&GlobalTransform, Without<ExtraCameraTag>>,
    drawn: &DrawnMaterials,
    main_cam: &MainCamQuery,
    live_cams: LiveCameras,
    images: ResMut<Assets<Image>>,
    materials: ResMut<Assets<NifMaterial>>,
) {
    sync_game_with_cache(game, state, commands, rigs, visuals, None, nodes, globals, drawn, main_cam, live_cams, images, materials);
}

#[allow(clippy::too_many_arguments)]
fn sync_game_with_cache(
    game: &fnv_game::game::Game<'_>,
    state: &mut ExtraCameraState,
    mut commands: Commands,
    rigs: &Rigs,
    visuals: &Visuals,
    visual_cache: Option<&VisualRootCache>,
    nodes: &NodesRead,
    globals: &Query<&GlobalTransform, Without<ExtraCameraTag>>,
    drawn: &DrawnMaterials,
    main_cam: &MainCamQuery,
    mut live_cams: LiveCameras,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<NifMaterial>>,
) {
    // Fast path: zero work when no extra cameras are registered and none are live.
    if game.extra_cameras().is_empty()
        && state.active.is_empty()
        && state.bound_targets.is_empty()
        && state.cached_nodes.is_empty()
    {
        return;
    }
    #[cfg(test)]
    {
        state.sync_work_count += 1;
    }

    let cur_session = game.extra_camera_session();
    if state.session.as_ref().is_none_or(|prev| !Arc::ptr_eq(prev, &cur_session)) {
        teardown_all(&mut state.active, &mut state.bound_targets, &mut commands, drawn);
        state.cached_nodes.clear();
        state.session = Some(cur_session);
    }

    let wanted_keys: HashSet<&str> = game
        .extra_cameras()
        .iter()
        .take(EXTRA_CAMERA_MAX)
        .filter(|(_, cam)| {
            cam.projection
                .as_ref()
                .is_some_and(|p| matches!(p.target, ExtraCameraTarget::Geometry { .. }))
        })
        .map(|(k, _)| k.as_str())
        .collect();

    let stale: Vec<String> = state.active.keys().filter(|k| !wanted_keys.contains(k.as_str())).cloned().collect();
    for key in stale {
        if let Some(live) = state.active.remove(&key) {
            commands.entity(live.camera_entity).try_despawn();
        }
    }
    state.cached_nodes.retain(|k, _| wanted_keys.contains(k.as_str()));

    let (main_far, main_fog) = match main_cam.single() {
        Ok((Projection::Perspective(p), fog)) => (p.far, fog.clone()),
        Ok((_, fog)) => (crate::sky::OUTDOOR_FAR, fog.clone()),
        Err(_) => (crate::sky::OUTDOOR_FAR, crate::sky::initial_fog()),
    };

    // Track the deterministic winning camera per target entity (highest projection
    // sequence, breaking ties by camera key) so two cameras targeting the same mesh never
    // fight over or corrupt its original material handle [design].
    let mut target_winners: HashMap<Entity, (u64, String, Handle<Image>)> = HashMap::new();

    for (idx, (key, cam)) in game.extra_cameras().iter().take(EXTRA_CAMERA_MAX).enumerate() {
        let Some(proj) = cam.projection.as_ref() else { continue };
        let ExtraCameraTarget::Geometry { reference: target_ref, node: target_node } = &proj.target else {
            continue;
        };
        let order = EXTRA_CAMERA_BASE_ORDER - idx as isize;
        let cached = state.cached_nodes.entry(key.clone()).or_default();
        let anchor_entity = resolve_node_cached(&mut cached.anchor, cam.reference.0, cam.parent_node.as_deref(), rigs, visuals, visual_cache, nodes, |_| true);
        // A named transform can anchor a camera. Geometry projection needs the same
        // material source used by binding, including terrain-blended surfaces.
        let target_entity = resolve_node_cached(&mut cached.target, target_ref.0, Some(target_node.as_str()), rigs, visuals, visual_cache, nodes, |e| {
            drawn.get(e).is_ok_and(|(handle, blend, ..)| nvf_assets::nif_surface_blend::source_material(handle, blend).is_some())
        });
        let cam_tf = anchor_entity.and_then(|e| globals.get(e).ok()).and_then(safe_camera_transform);

        let (Some(cam_tf), Some(target_entity)) = (cam_tf, target_entity) else {
            if let Some(live) = state.active.get_mut(key) {
                if let Ok((mut camera, ..)) = live_cams.get_mut(live.camera_entity) {
                    if camera.is_active {
                        camera.is_active = false;
                    }
                }
            }
            continue;
        };

        // Gate dormant PiP cameras off when the target lens mesh is hidden (e.g. hipfire or
        // holstering), preserving any already-bound material so first-frame ADS reveal has zero
        // material-clone churn [design].
        if is_target_hidden(target_entity, nodes) {
            if let Some(live) = state.active.get(key) {
                if let Ok((mut camera, ..)) = live_cams.get_mut(live.camera_entity) {
                    if camera.is_active {
                        camera.is_active = false;
                    }
                }
                let replace = target_winners
                    .get(&target_entity)
                    .is_none_or(|(seq, prev_key, _)| proj.sequence > *seq || (proj.sequence == *seq && key.as_str() > prev_key.as_str()));
                if replace {
                    target_winners.insert(target_entity, (proj.sequence, key.clone(), live.image.clone()));
                }
            }
            continue;
        }

        let cam_global = GlobalTransform::from(cam_tf);
        let fov_rad = proj.fov_deg.to_radians();

        let img = if let Some(live) = state.active.get_mut(key) {
            if live.pixel_size != proj.pixel_size {
                let new_img = target_image(&mut images, proj.pixel_size);
                live.image = new_img.clone();
                live.pixel_size = proj.pixel_size;
                if let Ok((_, mut rt, ..)) = live_cams.get_mut(live.camera_entity) {
                    *rt = RenderTarget::Image(ImageRenderTarget::from(new_img));
                }
            }
            if let Ok((mut camera, _, mut projection, mut fog, mut tf, mut gtf)) = live_cams.get_mut(live.camera_entity) {
                if !camera.is_active {
                    camera.is_active = true;
                }
                if camera.order != order {
                    camera.order = order;
                }
                let proj_differs = matches!(
                    &*projection,
                    Projection::Perspective(p) if p.fov != fov_rad || p.far != main_far || p.aspect_ratio != 1.0
                );
                if proj_differs {
                    if let Projection::Perspective(p_mut) = &mut *projection {
                        p_mut.fov = fov_rad;
                        p_mut.far = main_far;
                        p_mut.aspect_ratio = 1.0;
                    }
                }
                if !same_fog(&fog, &main_fog) {
                    *fog = main_fog.clone();
                }
                if *tf != cam_tf {
                    *tf = cam_tf;
                }
                if *gtf != cam_global {
                    *gtf = cam_global;
                }
            }
            live.image.clone()
        } else {
            let img = target_image(&mut images, proj.pixel_size);
            let camera_entity = commands
                .spawn((
                    Name::new(format!("ExtraCamera {}", cam.name)),
                    ExtraCameraTag,
                    Camera3d::default(),
                    Camera { order, is_active: true, ..default() },
                    RenderTarget::Image(ImageRenderTarget::from(img.clone())),
                    Hdr,
                    Tonemapping::Linear,
                    Msaa::Off,
                    Projection::Perspective(PerspectiveProjection {
                        fov: fov_rad,
                        near: 5.0,
                        far: main_far,
                        aspect_ratio: 1.0,
                        ..default()
                    }),
                    main_fog.clone(),
                    // Render world and water only; exclude `ARMS_LAYER` and `DECAL_LAYER`
                    // (avoiding a per-PiP-camera `DepthPrepass` requirement for ForwardDecal) [design].
                    // The weather's flat clouds too while the volumetric clouds take their place in
                    // the main view, as the mirror and the scope's lens (the layer is empty otherwise).
                    RenderLayers::from_layers(&[0, crate::reflection::WATER_LAYER, crate::volumetric_clouds::FLAT_CLOUD_LAYER]),
                    // On the current seamless doors place's slot (place_layers.rs).
                    crate::place_layers::SlotAware,
                    cam_tf,
                    cam_global,
                ))
                .id();
            state.active.insert(
                key.clone(),
                LiveExtraCamera {
                    camera_entity,
                    image: img.clone(),
                    pixel_size: proj.pixel_size,
                },
            );
            img
        };

        let replace = target_winners
            .get(&target_entity)
            .is_none_or(|(seq, prev_key, _)| proj.sequence > *seq || (proj.sequence == *seq && key.as_str() > prev_key.as_str()));
        if replace {
            target_winners.insert(target_entity, (proj.sequence, key.clone(), img));
        }
    }

    // Restore original materials for any target entity no longer claimed by an active camera.
    let unbound: Vec<Entity> = state
        .bound_targets
        .keys()
        .copied()
        .filter(|e| !target_winners.contains_key(e))
        .collect();
    for entity in unbound {
        if let Some(owner) = state.bound_targets.remove(&entity) {
            restore_target_material(entity, owner, &mut commands, drawn);
        }
    }

    // Bind each winning camera's image onto its target entity's material.
    for (target_entity, (_, _, img)) in target_winners {
        bind_target_material(target_entity, &img, &mut state.bound_targets, &mut commands, drawn, &mut materials);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_esm::raw::{write_subrecords, Subrecord};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_game::game::{Game, GameConfig, RunCtx};
    use fnv_game::GameData;
    use fnv_script::vm::XVal;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};
    use nvf_play::RefVisual;
    use std::path::PathBuf;

    const STAT_BASE: u32 = 0x1001;
    const CELL_ID: u32 = 0x2001;
    const STAT_REF: u32 = 0x3001;

    fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
        Subrecord { sig: *sig, data, extended: false }
    }

    fn z(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    fn record(sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]) -> Vec<u8> {
        let payload = write_subrecords(subs);
        [
            sig.as_slice(),
            &(payload.len() as u32).to_le_bytes(),
            &flags.to_le_bytes(),
            &fid.to_le_bytes(),
            &[0; 4],
            &15u16.to_le_bytes(),
            &[0; 2],
            &payload,
        ]
        .concat()
    }

    fn group(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
        [b"GRUP".as_slice(), &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
    }

    struct TestWorld {
        forms: FormStore,
        refs: RefTable,
        data: GameData,
    }

    impl TestWorld {
        fn build() -> Self {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv");
            let schema = Schema::load_dir(&dir).expect("load fnv schema");
            let hedr = [&1.34f32.to_le_bytes()[..], &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
            let tes4 = record(b"TES4", 1, 0, &[sub(b"HEDR", hedr)]);
            let stat = record(b"STAT", 0, STAT_BASE, &[sub(b"EDID", z("SynOpticStat"))]);
            let cell = record(b"CELL", 0, CELL_ID, &[sub(b"EDID", z("SynOpticCell")), sub(b"DATA", vec![1])]);
            let posrot: Vec<u8> = [0.0f32; 6].iter().flat_map(|f| f.to_le_bytes()).collect();
            let refr = record(
                b"REFR",
                0x400,
                STAT_REF,
                &[sub(b"EDID", z("OpticRef")), sub(b"NAME", STAT_BASE.to_le_bytes().to_vec()), sub(b"DATA", posrot)],
            );
            let children = group(CELL_ID.to_le_bytes(), 6, &group(CELL_ID.to_le_bytes(), 8, &refr));
            let cells = group(
                *b"CELL",
                0,
                &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat())),
            );
            let bytes = [tes4, group(*b"STAT", 0, &stat), cells].concat();
            let plugins = [Plugin::parse(&bytes, "SynOptic.esm".into()).expect("parse")];
            let lo = LoadOrder::new(&plugins).expect("lo");
            let fn_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
            let fn_json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&fn_path).unwrap()).unwrap();
            let table = FunctionTable::load(&fn_path).expect("load functions.json");
            let forms = FormStore::build(&lo, &schema);
            let refs = RefTable::build(&lo, &schema);
            let data = GameData::build(&lo, &schema, table, &fn_json, &refs);
            Self { forms, refs, data }
        }

        fn game(&self) -> Game<'_> {
            let world = World::new(&self.forms, &self.refs, SimConfig::default());
            let mut g = fnv_extender::new_game(&self.data, world, GameConfig::default());
            g.player_entered(Some(FormId(CELL_ID)));
            g
        }
    }

    fn run_script(g: &mut Game<'_>, expr: &str) -> f64 {
        let src = format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n");
        match g.run_query(&src, RunCtx::default()).unwrap() {
            XVal::Num(x) => x,
            XVal::Ref(r) => f64::from(r),
            other => panic!("unexpected result: {other:?}"),
        }
    }

    fn base_app() -> (App, Entity, Entity, Handle<NifMaterial>) {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<NifMaterial>>()
            .init_resource::<ExtraCameraState>();
        let orig_mat = app
            .world_mut()
            .resource_mut::<Assets<NifMaterial>>()
            .add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let root = app
            .world_mut()
            .spawn((
                Name::new("Scene Root"),
                RefVisual(STAT_REF),
                Transform::from_translation(Vec3::new(10.0, 20.0, 30.0)),
                GlobalTransform::from_translation(Vec3::new(10.0, 20.0, 30.0)),
            ))
            .id();
        let anchor = app
            .world_mut()
            .spawn((
                Name::new("ScopeAnchor"),
                Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)),
                GlobalTransform::from_translation(Vec3::new(11.0, 22.0, 33.0)),
                ChildOf(root),
            ))
            .id();
        let lens = app
            .world_mut()
            .spawn((
                Name::new("ScopeLens"),
                MeshMaterial3d(orig_mat.clone()),
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                ChildOf(root),
            ))
            .id();
        (app, anchor, lens, orig_mat)
    }

    /// Two shapes of a reference drawn flat below its cell, the first with a solid core
    /// (solid_cores.rs, a loose entity): switching the light in the air leaves the shapes'
    /// components and children, the reference's root and the node lookups as they were.
    #[test]
    fn a_solid_core_of_one_flat_shape_does_not_change_the_root() {
        use crate::solid_cores::tests as cores;
        let mut app = cores::app(Some(true));
        let cored = cores::add(&mut app, cores::tank());
        let plain = cores::add(&mut app, nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let cell = app.world_mut().spawn((Transform::IDENTITY, Visibility::Inherited)).id();
        let shapes = [(&cored, "Tank"), (&plain, "Lens")].map(|(m, name)| {
            let e = cores::place(&mut app, m);
            app.world_mut().entity_mut(e).insert((RefVisual(STAT_REF), Name::new(name), ChildOf(cell)));
            e
        });
        let mut resolve = |on: bool| {
            app.insert_resource(crate::medium_air_demand::AirDraws(on));
            app.update();
            assert_eq!(cores::cores(&mut app).len(), usize::from(on));
            let w = app.world_mut();
            let kept = shapes.map(|e| (w.entity(e).archetype().id(), w.get::<Children>(e).map(|c| c.to_vec())));
            let found = w
                .run_system_once(|rigs: Rigs, visuals: Visuals, nodes: NodesRead| {
                    [None, Some("Tank"), Some("Lens")].map(|n| resolve_node(STAT_REF, n, &rigs, &visuals, None, &nodes, |_| true))
                })
                .unwrap();
            (kept, found)
        };
        let off = resolve(false);
        assert_eq!(off.1[0], Some(shapes[0]));
        for on in [true, false, true] {
            assert!(resolve(on) == off, "light {on}");
        }
    }

    fn run_sync(app: &mut App, game: &Game<'_>) {
        let game_ptr = game as *const Game<'_> as usize;
        app.world_mut()
            .run_system_once(
                move |mut state: ResMut<ExtraCameraState>,
                      commands: Commands,
                      rigs: Rigs,
                      visuals: Visuals,
                      nodes: NodesRead,
                      globals: Query<&GlobalTransform, Without<ExtraCameraTag>>,
                      drawn: DrawnMaterials,
                      main_cam: MainCamQuery,
                      live_cams: LiveCameras,
                      images: ResMut<Assets<Image>>,
                      materials: ResMut<Assets<NifMaterial>>| {
                    // SAFETY: `game` outlives this synchronous `run_system_once` call.
                    let g = unsafe { &*(game_ptr as *const Game<'_>) };
                    sync_game(g, &mut state, commands, &rigs, &visuals, &nodes, &globals, &drawn, &main_cam, live_cams, images, materials);
                },
            )
            .expect("run sync_game");
    }

    #[test]
    fn projection_binds_a_mesh_below_a_same_named_transform_anchor() {
        let tw = TestWorld::build();
        for (mesh_name, shape_name) in [
            ("ScopeLens", "ScopeLens"),
            ("scopelens", "scopelens"),
            ("Drawn shape", "##scopelens"),
        ] {
            let mut game = tw.game();
            let (mut app, anchor, lens, orig_mat) = base_app();
            app.world_mut().entity_mut(anchor).insert(Name::new("ScopeLens"));
            app.world_mut().entity_mut(lens).insert((
                Name::new(mesh_name),
                ShapeName(shape_name.into()),
                ChildOf(anchor),
            ));

            assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 1 \"ScopeLens\""), 1.0);
            assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 12 256"), 1.0);
            run_sync(&mut app, &game);

            let world = app.world();
            let camera = world.resource::<ExtraCameraState>().active.values().next().unwrap();
            let RenderTarget::Image(target) = world.get::<RenderTarget>(camera.camera_entity).unwrap() else {
                panic!("expected an image target");
            };
            assert_eq!(world.get::<Transform>(camera.camera_entity).unwrap().translation, Vec3::new(11.0, 22.0, 33.0));
            assert!(world.get::<MeshMaterial3d<NifMaterial>>(anchor).is_none());
            let projected = &world.get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0;
            assert_ne!(projected.id(), orig_mat.id(), "{mesh_name} / {shape_name}");
            let material = world.resource::<Assets<NifMaterial>>().get(projected).unwrap();
            assert_eq!(material.base.base_color_texture.as_ref().map(Handle::id), Some(target.handle.id()));
        }
    }

    #[test]
    fn idle_zero_work_when_no_extra_cameras_registered() {
        let tw = TestWorld::build();
        let game = tw.game();
        let (mut app, _, lens, orig_mat) = base_app();

        run_sync(&mut app, &game);
        run_sync(&mut app, &game);

        assert_eq!(app.world().resource::<ExtraCameraState>().sync_work_count, 0);
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());
    }

    #[test]
    fn attach_project_updates_fov_and_resolution_and_restores_material_on_detach() {
        let tw = TestWorld::build();
        let mut game = tw.game();
        let (mut app, _, lens, orig_mat) = base_app();

        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 12 256"), 1.0);

        run_sync(&mut app, &game);

        // One secondary camera spawned at anchor world position with 12-deg FoV and 256x256 Rgba16Float target.
        let mut cam_q = app.world_mut().query::<(Entity, &Name, &Camera, &RenderTarget, &Projection, &Transform)>();
        let cams: Vec<_> = cam_q.iter(app.world()).filter(|(_, n, ..)| n.as_str().starts_with("ExtraCamera ")).collect();
        assert_eq!(cams.len(), 1);
        let (cam_e, tag, cam, rt, proj, tf) = cams[0];
        assert_eq!(tag.as_str(), "ExtraCamera Optic");
        assert!(cam.is_active);
        assert_eq!(tf.translation, Vec3::new(11.0, 22.0, 33.0));
        let Projection::Perspective(pp) = proj else { panic!("expected perspective") };
        assert!((pp.fov - 12.0f32.to_radians()).abs() < 1e-5);
        let RenderTarget::Image(irt) = rt else { panic!("expected image render target") };
        let img_256 = irt.handle.clone();
        let img_asset = app.world().resource::<Assets<Image>>().get(&img_256).expect("256 image");
        assert_eq!(img_asset.texture_descriptor.size.width, 256);
        assert_eq!(img_asset.texture_descriptor.size.height, 256);
        assert_eq!(img_asset.texture_descriptor.format, TextureFormat::Rgba16Float);

        // Target geometry material cloned and bound to the render target image.
        let lens_mat_handle = app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.clone();
        assert_ne!(lens_mat_handle.id(), orig_mat.id());
        let lens_mat = app.world().resource::<Assets<NifMaterial>>().get(&lens_mat_handle).unwrap();
        assert_eq!(lens_mat.base.base_color_texture.as_ref().map(Handle::id), Some(img_256.id()));
        assert!(lens_mat.base.unlit);

        // Changing FoV alone updates projection in-place without reallocating the Image target.
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 6 256"), 1.0);
        run_sync(&mut app, &game);
        let Projection::Perspective(pp) = app.world().get::<Projection>(cam_e).unwrap() else { panic!() };
        assert!((pp.fov - 6.0f32.to_radians()).abs() < 1e-5);
        let RenderTarget::Image(irt_after_fov) = app.world().get::<RenderTarget>(cam_e).unwrap() else { panic!() };
        assert_eq!(irt_after_fov.handle.id(), img_256.id());

        // Changing pixelSize reallocates the Image target and updates both camera and material.
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 6 512"), 1.0);
        run_sync(&mut app, &game);
        let RenderTarget::Image(irt_512) = app.world().get::<RenderTarget>(cam_e).unwrap() else { panic!() };
        let img_512 = irt_512.handle.clone();
        assert_ne!(img_512.id(), img_256.id());
        assert_eq!(app.world().resource::<Assets<Image>>().get(&img_512).unwrap().texture_descriptor.size.width, 512);
        let lens_mat_512 = app.world().resource::<Assets<NifMaterial>>().get(&lens_mat_handle).unwrap();
        assert_eq!(lens_mat_512.base.base_color_texture.as_ref().map(Handle::id), Some(img_512.id()));

        // Detaching despawns the secondary camera and restores the original material handle.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 0"), 1.0);
        run_sync(&mut app, &game);
        assert!(app.world().get_entity(cam_e).is_err());
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());
    }

    #[test]
    fn projected_copy_clears_every_authored_map() {
        use nvf_assets::authored::{is_authored, LegacyLook, Parallax, AUTHORED_MARK};
        let mut images = Assets::<Image>::default();
        let feed = images.add(Image::default());
        let orm = images.add(Image::default());
        let height = images.add(Image::default());
        let mut source = NifMaterial::default();
        source.base.depth_map = Some(height.clone());
        source.base.metallic_roughness_texture = Some(orm.clone());
        source.base.occlusion_texture = Some(orm);
        source.extension.emissive_rule.w = AUTHORED_MARK;
        source.extension.metal_gain = 12.0;
        source.extension.height_overlay = true;
        source.extension.legacy = Some(LegacyLook {
            normal: None,
            specular: None,
            roughness: 0.5,
            reflectance: 0.5,
            metallic: 0.0,
            tangents: true,
            specular_tint: Color::WHITE,
            parallax: Parallax::default(),
            scripted_tint: None,
        });
        let copy = projected_copy(&source, &feed);
        assert_eq!(copy.base.base_color_texture.as_ref().map(Handle::id), Some(feed.id()));
        assert!(copy.base.unlit && !copy.base.fog_enabled);
        assert!(copy.base.depth_map.is_none(), "no parallax shift of the feed");
        assert!(copy.base.metallic_roughness_texture.is_none() && copy.base.occlusion_texture.is_none());
        assert!(!is_authored(&copy));
        assert_eq!(copy.extension.metal_gain, 0.0);
        assert!(copy.extension.legacy.is_none(), "no later swap puts a set on the screen");
        // The source (put back on detach) keeps its own maps.
        assert_eq!(source.base.depth_map.as_ref().map(Handle::id), Some(height.id()));
    }

    /// #5134: `SwapTexture` on a projected screen goes to the screen's own material beneath
    /// the projection (the projected copy's mark), the projected copy staying worn; the next
    /// bind projects the swapped material, and the detach gives it back lit.
    #[test]
    fn a_swap_on_a_projected_screen_is_projected_and_given_back_after_detach() {
        use nvf_assets::nif_material::{HoledCopy, ProjectedCopy};
        fn bind(world: &mut bevy::ecs::world::World, screen: Entity, feed: Handle<Image>, bound: HashMap<Entity, TargetMaterialOwner>) -> HashMap<Entity, TargetMaterialOwner> {
            let mut bound_in = bound;
            world
                .run_system_once(move |drawn: DrawnMaterials, mut materials: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
                    let mut b = std::mem::take(&mut bound_in);
                    bind_target_material(screen, &feed, &mut b, &mut commands, &drawn, &mut materials);
                    b
                })
                .unwrap()
        }
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<Assets<NifMaterial>>();
        world.init_resource::<Assets<Image>>();
        let (feed, tex_a, tex_b) = {
            let mut images = world.resource_mut::<Assets<Image>>();
            (images.add(Image::default()), images.add(Image::default()), images.add(Image::default()))
        };
        let (own, swapped) = {
            let mut materials = world.resource_mut::<Assets<NifMaterial>>();
            let lit = |t: &Handle<Image>| nvf_assets::nif_material(StandardMaterial { base_color_texture: Some(t.clone()), ..default() });
            (materials.add(lit(&tex_a)), materials.add(lit(&tex_b)))
        };
        let screen = world.spawn(MeshMaterial3d(own.clone())).id();
        let worn = |world: &bevy::ecs::world::World| world.get::<MeshMaterial3d<NifMaterial>>(screen).unwrap().0.clone();
        let mark = |world: &bevy::ecs::world::World| world.get::<ProjectedCopy>(screen).map(|p| (p.source.clone(), p.copy.clone()));

        let bound = bind(&mut world, screen, feed.clone(), HashMap::new());
        let projected = worn(&world);
        assert_ne!(projected, own);
        assert_eq!(mark(&world), Some((own.clone(), projected.clone())));

        // The swap, as texture_swap.rs applies it.
        let (own_in, swapped_in) = (own.clone(), swapped.clone());
        world
            .run_system_once(move |q: Query<(&MeshMaterial3d<NifMaterial>, Option<&HoledCopy>, Option<&ProjectedCopy>)>, mut commands: Commands| {
                let (m, h, p) = q.get(screen).unwrap();
                assert_eq!(nvf_play::fade::persistent_material(&m.0, None, None, h, p), &own_in, "the swap reads the screen's own material");
                nvf_play::fade::put_own_material(&mut commands, screen, swapped_in.clone(), &m.0, None, None, h, p);
            })
            .unwrap();
        assert_eq!(worn(&world), projected, "no frame shows the swapped material bare");
        assert_eq!(mark(&world), Some((swapped.clone(), projected.clone())));

        let bound = bind(&mut world, screen, feed.clone(), bound);
        let reprojected = worn(&world);
        assert_ne!(reprojected, projected);
        assert_eq!(bound[&screen].original_material, swapped);
        assert_eq!(mark(&world), Some((swapped.clone(), reprojected.clone())));
        {
            let m = world.resource::<Assets<NifMaterial>>().get(&reprojected).unwrap();
            assert!(m.base.unlit && !m.base.fog_enabled);
            assert_eq!(m.base.base_color_texture.as_ref().map(Handle::id), Some(feed.id()));
        }

        // Detach: the swapped material, lit, and no mark.
        let mut bound_in = bound;
        world
            .run_system_once(move |drawn: DrawnMaterials, mut commands: Commands| {
                for (e, owner) in std::mem::take(&mut bound_in) {
                    restore_target_material(e, owner, &mut commands, &drawn);
                }
            })
            .unwrap();
        assert_eq!(worn(&world), swapped);
        assert!(mark(&world).is_none());
        assert!(!world.resource::<Assets<NifMaterial>>().get(&swapped).unwrap().base.unlit);
    }

    #[test]
    fn session_change_despawns_cameras_and_restores_target_material() {
        let tw = TestWorld::build();
        let mut game1 = tw.game();
        let (mut app, _, lens, orig_mat) = base_app();

        assert_eq!(run_script(&mut game1, "OpticRef.AttachExtraCamera \"Optic\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game1, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 10 256"), 1.0);
        run_sync(&mut app, &game1);
        assert_ne!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());

        // A fresh Game instance (e.g. save load) clears live cameras and restores the original material.
        let game2 = tw.game();
        run_sync(&mut app, &game2);
        let mut cam_q = app.world_mut().query::<&ExtraCameraTag>();
        assert_eq!(cam_q.iter(app.world()).count(), 0);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());
    }

    #[test]
    fn degenerate_anchor_transform_deactivates_camera_without_panicking() {
        let tw = TestWorld::build();
        let mut game = tw.game();
        let (mut app, anchor, lens, orig_mat) = base_app();

        // Start with a valid camera, then collapse anchor scale to zero.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 10 256"), 1.0);
        run_sync(&mut app, &game);

        let mut cam_q = app.world_mut().query_filtered::<Entity, With<ExtraCameraTag>>();
        let cam_e = cam_q.single(app.world()).expect("spawned camera");
        assert!(app.world().get::<Camera>(cam_e).unwrap().is_active);
        assert_ne!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());
        // The weather's flat clouds while the volume draws in the main view; the volume itself never.
        let layers = app.world().get::<RenderLayers>(cam_e).unwrap();
        assert!(layers.intersects(&RenderLayers::layer(crate::volumetric_clouds::FLAT_CLOUD_LAYER)));
        assert!(!layers.intersects(&RenderLayers::layer(crate::volumetric_clouds::VOLUME_LAYER)));

        // Zero-scale anchor must deactivate camera and restore original material without panicking.
        *app.world_mut().get_mut::<GlobalTransform>(anchor).unwrap() = GlobalTransform::from(Transform::from_scale(Vec3::ZERO));
        run_sync(&mut app, &game);
        assert!(!app.world().get::<Camera>(cam_e).unwrap().is_active);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());

        // Non-finite translation on a fresh camera must never spawn or panic.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 0"), 1.0);
        run_sync(&mut app, &game);
        *app.world_mut().get_mut::<GlobalTransform>(anchor).unwrap() = GlobalTransform::from(Transform::from_translation(Vec3::NAN));
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic2\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic2\" \"ScopeLens\" 10 256"), 1.0);
        run_sync(&mut app, &game);
        assert_eq!(app.world_mut().query::<&ExtraCameraTag>().iter(app.world()).count(), 0);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());
    }

    #[test]
    fn two_cameras_contending_on_same_target_restore_true_original_in_both_detach_orders() {
        let tw = TestWorld::build();
        let mut game = tw.game();
        let (mut app, _, lens, orig_mat) = base_app();

        // Order 1: CamA (256px) then CamB (512px, later sequence wins) on ScopeLens; detach CamB then CamA.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamA\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"CamA\" \"ScopeLens\" 12 256"), 1.0);
        run_sync(&mut app, &game);
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamB\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"CamB\" \"ScopeLens\" 6 512"), 1.0);
        run_sync(&mut app, &game);

        let bound_mat = app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.clone();
        assert_ne!(bound_mat.id(), orig_mat.id());
        let bound_tex = app.world().resource::<Assets<NifMaterial>>().get(&bound_mat).unwrap().base.base_color_texture.clone().unwrap();
        assert_eq!(app.world().resource::<Assets<Image>>().get(&bound_tex).unwrap().texture_descriptor.size.width, 512);

        // Detach winner (CamB) first: ScopeLens switches to CamA's 256px image while preserving orig_mat.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamB\" 0"), 1.0);
        run_sync(&mut app, &game);
        let bound_tex_a = app.world().resource::<Assets<NifMaterial>>().get(&bound_mat).unwrap().base.base_color_texture.clone().unwrap();
        assert_eq!(app.world().resource::<Assets<Image>>().get(&bound_tex_a).unwrap().texture_descriptor.size.width, 256);

        // Detach remaining camera (CamA): restores the true original material.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamA\" 0"), 1.0);
        run_sync(&mut app, &game);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), orig_mat.id());

        // Order 2: CamA then CamB; detach CamA first, then CamB — still restores true orig_mat.
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamA\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"CamA\" \"ScopeLens\" 12 256"), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamB\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"CamB\" \"ScopeLens\" 6 512"), 1.0);
        run_sync(&mut app, &game);

        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamA\" 0"), 1.0);
        run_sync(&mut app, &game);
        let bound_mat2 = app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.clone();
        assert_ne!(bound_mat2.id(), orig_mat.id());
        let bound_tex_b = app.world().resource::<Assets<NifMaterial>>().get(&bound_mat2).unwrap().base.base_color_texture.clone().unwrap();
        assert_eq!(app.world().resource::<Assets<Image>>().get(&bound_tex_b).unwrap().texture_descriptor.size.width, 512);

        // External material replacement while bound is adopted as the new true original and restored on detach.
        let external_mat = app
            .world_mut()
            .resource_mut::<Assets<NifMaterial>>()
            .add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        app.world_mut().entity_mut(lens).insert(MeshMaterial3d(external_mat.clone()));
        run_sync(&mut app, &game);
        assert_ne!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), external_mat.id());

        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"CamB\" 0"), 1.0);
        run_sync(&mut app, &game);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), external_mat.id());
    }

    #[test]
    fn nif_node_to_camera_rotation_aligns_bevy_camera_to_gamebryo_nicamera_basis() {
        // Identity anchor: hypothesized (+X forward, +Y up, +Z right) camera basis.
        let cam_rot = nif_node_to_camera_rotation(Quat::IDENTITY);
        assert!((cam_rot * Vec3::NEG_Z - Vec3::X).length() < 1e-5, "forward (-Z) must map to +X");
        assert!((cam_rot * Vec3::Y - Vec3::Y).length() < 1e-5, "up (+Y) must map to +Y");
        assert!((cam_rot * Vec3::X - Vec3::Z).length() < 1e-5, "right (+X) must map to +Z");

        // Arbitrary rotated anchor: Bevy camera basis tracks anchor's (+X, +Y, +Z) axes.
        let anchor_rot = Quat::from_euler(EulerRot::YXZ, 0.7, -0.35, 0.2);
        let tf = safe_camera_transform(&GlobalTransform::from(Transform::from_rotation(anchor_rot)))
            .expect("valid anchor transform");
        assert!((tf.rotation * Vec3::NEG_Z - anchor_rot * Vec3::X).length() < 1e-5);
        assert!((tf.rotation * Vec3::Y - anchor_rot * Vec3::Y).length() < 1e-5);
        assert!((tf.rotation * Vec3::X - anchor_rot * Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn hidden_target_lens_deactivates_camera_and_reactivates_immediately_on_reveal() {
        let tw = TestWorld::build();
        let mut game = tw.game();
        let (mut app, _, lens, orig_mat) = base_app();

        let parent = app.world().get::<ChildOf>(lens).unwrap().parent();
        app.world_mut().entity_mut(lens).insert(Visibility::Inherited);
        app.world_mut().entity_mut(parent).insert(Visibility::Hidden);
        assert_eq!(run_script(&mut game, "OpticRef.AttachExtraCamera \"Optic\" 1 \"ScopeAnchor\""), 1.0);
        assert_eq!(run_script(&mut game, "OpticRef.ProjectExtraCamera \"Optic\" \"ScopeLens\" 12 256"), 1.0);
        run_sync(&mut app, &game);

        let mut cam_q = app.world_mut().query_filtered::<Entity, With<ExtraCameraTag>>();
        assert_eq!(cam_q.iter(app.world()).count(), 0);
        *app.world_mut().get_mut::<Visibility>(parent).unwrap() = Visibility::Inherited;
        run_sync(&mut app, &game);
        let cam_e = cam_q.single(app.world()).expect("spawned camera on first reveal");
        assert!(app.world().get::<Camera>(cam_e).unwrap().is_active);
        let bound_mat = app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.clone();
        assert_ne!(bound_mat.id(), orig_mat.id());

        // Hide the lens (hipfire): camera switches off while keeping the projected material ready.
        *app.world_mut().get_mut::<Visibility>(lens).unwrap() = Visibility::Hidden;
        run_sync(&mut app, &game);
        assert!(!app.world().get::<Camera>(cam_e).unwrap().is_active);
        assert_eq!(app.world().get::<MeshMaterial3d<NifMaterial>>(lens).unwrap().0.id(), bound_mat.id());

        // Reveal the lens (ADS first frame): camera activates immediately on the same sync.
        *app.world_mut().get_mut::<Visibility>(lens).unwrap() = Visibility::Inherited;
        run_sync(&mut app, &game);
        assert!(app.world().get::<Camera>(cam_e).unwrap().is_active);
    }

    #[test]
    fn resolve_node_cached_promotes_from_third_person_fallback_when_first_person_node_spawns() {
        let mut app = App::new();
        let third_root = app.world_mut().spawn((Name::new("3P Root"), Visibility::Hidden)).id();
        let lens_3p = app.world_mut().spawn((Name::new("ScopeLens"), ChildOf(third_root))).id();
        let first_root = app.world_mut().spawn((Name::new("1P Root"), Visibility::Inherited)).id();
        app.insert_resource(crate::player_body::PlayerBody::for_extra_camera_test(third_root, first_root, true));

        let mut slot = CachedNode::default();
        let resolve = |app: &mut App, slot: &mut CachedNode| {
            let mut slot_val = std::mem::take(slot);
            let hit = app
                .world_mut()
                .run_system_once(move |rigs: Rigs, visuals: Visuals, nodes: NodesRead| {
                    let res = resolve_node_cached(
                        &mut slot_val,
                        FormId::PLAYER_REF.0,
                        Some("ScopeLens"),
                        &rigs,
                        &visuals,
                        None,
                        &nodes,
                        |_| true,
                    );
                    (res, slot_val.clone())
                })
                .unwrap();
            *slot = hit.1;
            hit.0
        };

        // Frame 1: in 1P (first_drawn == true), 1P lacks ScopeLens so fallback resolves 3P,
        // without pinning the 3P fallback entity in the cache slot.
        assert_eq!(resolve(&mut app, &mut slot), Some(lens_3p));
        assert_eq!(slot.entity, None);

        // Frame 2: 1P attachment spawns ScopeLens under first_root -> immediately promotes to 1P
        // and caches it under the current primary_root.
        let lens_1p = app.world_mut().spawn((Name::new("ScopeLens"), ChildOf(first_root))).id();
        assert_eq!(resolve(&mut app, &mut slot), Some(lens_1p));
        assert_eq!(slot.entity, Some(lens_1p));
        assert_eq!(slot.primary_root, Some(first_root));

        // Frame 3: replacing the 1P rig root invalidates the cached entity even while first_drawn stays true.
        let first_root_rebuilt = app.world_mut().spawn((Name::new("1P Root Rebuilt"), Visibility::Inherited)).id();
        let lens_1p_rebuilt = app.world_mut().spawn((Name::new("ScopeLens"), ChildOf(first_root_rebuilt))).id();
        app.insert_resource(crate::player_body::PlayerBody::for_extra_camera_test(third_root, first_root_rebuilt, true));
        assert_eq!(resolve(&mut app, &mut slot), Some(lens_1p_rebuilt));
        assert_eq!(slot.primary_root, Some(first_root_rebuilt));
    }
}
