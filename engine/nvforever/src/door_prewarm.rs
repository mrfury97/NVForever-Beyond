//! Prepare the material pipelines of a staged interior *before* activation.
//!
//! PlaceLayered isolates the far side from the camera. Even though its meshes and
//! materials have been uploaded, normal Bevy specialization only sees a visible mesh.
//! Pass the prepared asset IDs to the same specializers, using the player's real view
//! keys. This never touches a visible list, draw phase, temporal history, or light.
//!
//! This is opportunistic: materials still arriving, a view-key change, and actors
//! appearing at the swap are handled by normal rendering. In particular this never
//! marks a destination seen or skips the first-arrival black or its readiness checks.

use crate::place_layers::{PlaceLayered, PlaceSlots, Slot};
use bevy::{
    camera::visibility::{RenderLayers, VisibilityRange},
    ecs::query::QueryItem,
    light::NotShadowCaster,
    material::{
        key::{ErasedMaterialPipelineKey, ErasedMeshPipelineKey},
        MaterialProperties,
    },
    mesh::{skinning::SkinnedMesh, MeshVertexBufferLayoutRef},
    pbr::{
        alpha_mode_pipeline_key, nvf_drawn_in_main_opaque_pass, nvf_main_pass_phase, LightKeyCache, MeshPipelineKey as Key,
        PreparedMaterial, PrepassFragmentShader, PrepassVertexShader, ViewKeyCache, ViewKeyPrepassCache,
    },
    prelude::*,
    render::{
        erased_render_asset::ErasedRenderAssets, mesh::RenderMesh, render_asset::RenderAssets, view::RetainedViewEntity, Extract,
        ExtractSchedule, Render, RenderApp, RenderSystems,
    },
};
use nvf_assets::NifMaterial;
use nvf_play::{
    seamless::{Phase, Staged},
    Location, PlayerCamera,
};
use std::{any::TypeId, collections::HashSet, sync::Arc};

pub struct DoorPrewarmPlugin;

// [design] Allow late uploads for a few frames after staging reports ready.
// Normal drawing will request any remaining variants on first use.
const READY_ATTEMPTS: u8 = 8;

impl Plugin for DoorPrewarmPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .init_resource::<Batch>()
                .add_systems(ExtractSchedule, collect)
                .add_systems(Render, submit.in_set(RenderSystems::Queue).run_if(has_work));
        }
    }
}

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
struct Shape {
    mesh: AssetId<Mesh>,
    material: AssetId<NifMaterial>,
    skinned: bool,
    dither: bool,
    shadow: bool,
}

#[derive(Resource, Default)]
struct Batch {
    target: Option<(Location, Slot, Entity)>,
    pending: Vec<Shape>,
    attempts: u8,
    complete: bool,
    submitted: HashSet<Shape>,
}

fn target(stage: &Staged, slots: &PlaceSlots) -> Option<(Location, Slot)> {
    let place = stage.place.as_ref()?;
    let dest = place.link.dest;
    let slot = slots.staged?;
    (stage.on
        && !stage.crossing()
        && dest.interior.is_some()
        && !stage.seen.contains(&dest)
        && slot != Slot::A
        && slot != slots.current)
        .then_some((dest, slot))
}

type ShapeData = (
    &'static Mesh3d,
    &'static MeshMaterial3d<NifMaterial>,
    &'static InheritedVisibility,
    Has<SkinnedMesh>,
    Option<&'static VisibilityRange>,
    Has<NotShadowCaster>,
);

impl Batch {
    fn select(&mut self, next: Option<(Location, Slot, Entity)>) {
        if self.target != next {
            self.target = next;
            self.complete = false;
            self.attempts = 0;
            self.pending.clear();
            self.submitted.clear();
        }
    }

    fn finish_attempt(&mut self) {
        if self.complete {
            self.attempts += 1;
            if self.attempts >= READY_ATTEMPTS {
                self.pending.clear();
            }
        }
    }

    fn add(&mut self, (mesh, material, visible, skinned, range, no_shadow): QueryItem<'_, '_, ShapeData>) {
        if !visible.get() {
            return;
        }
        let shape = Shape {
            mesh: mesh.id(),
            material: material.id(),
            skinned,
            dither: range.is_some_and(|r| !r.is_abrupt()),
            shadow: !no_shadow,
        };
        if self.submitted.insert(shape) {
            self.pending.push(shape);
        }
    }
}

/// Stream in small batches as each group of far-side shapes gets its slot.
/// Once physics and rendering report ready, catch any missing or changed shapes
/// in a single pass. There is no per-frame scan while idle.
#[allow(clippy::too_many_arguments)]
fn collect(
    stage: Extract<Option<Res<Staged>>>,
    slots: Extract<Option<Res<PlaceSlots>>>,
    cameras: Extract<Query<Entity, With<PlayerCamera>>>,
    loading: Extract<Option<Res<nvf_play::loading::Loading>>>,
    added: Extract<Query<(&PlaceLayered, ShapeData), Added<PlaceLayered>>>,
    shapes: Extract<Query<(&PlaceLayered, ShapeData)>>,
    player: Extract<Query<(&RenderLayers, ShapeData), Without<PlaceLayered>>>,
    mut batch: ResMut<Batch>,
) {
    let next = stage
        .as_deref()
        .filter(|_| !loading.as_deref().is_some_and(|l| l.active()))
        .zip(slots.as_deref())
        .and_then(|(s, slots)| target(s, slots))
        .and_then(|(dest, slot)| cameras.single().ok().map(|camera| (dest, slot, camera)));
    batch.select(next);
    let Some((dest, slot, _)) = next else { return };
    if batch.complete {
        return;
    }
    let ready = stage.as_deref().and_then(|s| s.place.as_ref()).is_some_and(|s| s.phase == Phase::Ready);
    if !ready {
        for (layer, data) in &added {
            if layer.0 == slot {
                batch.add(data);
            }
        }
        return;
    }
    for (layer, data) in &shapes {
        if layer.0 == slot {
            batch.add(data);
        }
    }
    // The player's visible equipment crosses with the camera and takes its indoor key.
    for (layers, data) in &player {
        if layers.iter().any(|layer| matches!(layer, crate::sky::ARMS_LAYER | crate::sky::BODY_LAYER)) {
            batch.add(data);
        }
    }
    batch.complete = true;
    info!("door prewarm: {dest:?} slot {slot:?}, {} mesh/material pairs", batch.submitted.len());
    batch.submitted.clear();
}

fn has_work(batch: Res<Batch>) -> bool {
    !batch.pending.is_empty()
}

struct Job {
    key: ErasedMaterialPipelineKey,
    layout: MeshVertexBufferLayoutRef,
    properties: Arc<MaterialProperties>,
    depth: bool,
}

/// Match bevy_pbr's forward, prepass and sun-shadow specialization for NIFs.
/// No lightmaps or morph targets are used by these meshes.
fn keys(shape: Shape, mesh: Key, material: &MaterialProperties, view: Key, prepass: Option<Key>, sun: bool) -> [Option<Key>; 3] {
    let alpha = material.alpha_mode;
    let mode = alpha_mode_pipeline_key(alpha, &Msaa::from_samples(view.msaa_samples()));
    let mut shared = mesh | mode;
    shared.set(Key::VISIBILITY_RANGE_DITHER, shape.dither);
    shared.set(Key::HAS_PREVIOUS_SKIN, shape.skinned && view.contains(Key::MOTION_VECTOR_PREPASS));
    // physical_aerial::update_physical_aerial disables the outdoor perspective LUT in interiors.
    // Keeping this bit would prepare a different bind group layout for every color draw.
    let mut main = (view - Key::NVF_AERIAL_LUT) | shared | material.mesh_pipeline_key_bits.downcast::<Key>();
    if !nvf_drawn_in_main_opaque_pass(nvf_main_pass_phase(
        alpha,
        material.render_phase_type,
        view.contains(Key::VIEW_TRANSMISSION_TEXTURE),
    )) {
        main.remove(Key::NVF_SURFACE_BUFFER);
    }
    let reads = material.get_shader(PrepassVertexShader).is_some() || material.get_shader(PrepassFragmentShader).is_some();
    let mut depth = Key::empty();
    depth.set(Key::PREPASS_READS_MATERIAL, reads);
    let opaque = matches!(alpha, AlphaMode::Opaque | AlphaMode::Mask(_) | AlphaMode::AlphaToCoverage);
    let pre = prepass
        .filter(|_| opaque && material.prepass_enabled && !material.reads_view_transmission_texture)
        .map(|v| v | shared | depth);
    let shadow = (sun && shape.shadow && material.shadows_enabled).then(|| {
        let mut key = mesh | depth | Key::DEPTH_PREPASS | Key::VIEW_PROJECTION_ORTHOGRAPHIC | Key::UNCLIPPED_DEPTH_ORTHO;
        key.set(Key::MAY_DISCARD, !matches!(alpha, AlphaMode::Opaque | AlphaMode::Multiply));
        key
    });
    [Some(main), pre, shadow]
}

/// The normal render path owns all decisions about what is actually drawn. Only
/// request unique specializations, never install speculative entity-to-pipeline IDs.
fn submit(world: &mut World) {
    world.resource_scope(|world, mut batch: Mut<Batch>| {
        let Some((_, _, camera)) = batch.target else { return };
        let view_id = RetainedViewEntity::new(camera.into(), None, 0);
        let Some(&view) = world.resource::<ViewKeyCache>().get(&view_id) else {
            batch.finish_attempt();
            return;
        };
        let prepass = world.resource::<ViewKeyPrepassCache>().get(&view_id).copied();
        let sun = world.resource::<LightKeyCache>().values().any(|k| k.contains(Key::VIEW_PROJECTION_ORTHOGRAPHIC));
        let meshes = world.resource::<RenderAssets<RenderMesh>>();
        let materials = world.resource::<ErasedRenderAssets<PreparedMaterial>>();
        let mut unique = HashSet::new();
        let mut jobs = Vec::new();
        batch.pending.retain(|&shape| {
            let Some(mesh) = meshes.get(shape.mesh) else { return true };
            let Some(mat) = materials.get(shape.material) else { return true };
            let mesh_key = Key::from_bits_retain(mesh.key_bits.bits());
            for (pass, key) in keys(shape, mesh_key, &mat.properties, view, prepass, sun).into_iter().enumerate() {
                let Some(key) = key else { continue };
                let depth = pass != 0;
                let key = ErasedMaterialPipelineKey {
                    type_id: TypeId::of::<NifMaterial>(),
                    mesh_key: ErasedMeshPipelineKey::new(key),
                    material_key: mat.properties.material_key.clone(),
                };
                if unique.insert((depth, key.clone(), mesh.layout.clone())) {
                    jobs.push(Job { key, layout: mesh.layout.clone(), properties: mat.properties.clone(), depth });
                }
            }
            false
        });
        batch.finish_attempt();
        let mut count = [0usize; 2];
        for Job { key, layout, properties, depth } in jobs {
            let result = if depth {
                let Some(f) = properties.prepass_specialize else { continue };
                f(world, &key, &layout, &properties)
            } else {
                let Some(f) = properties.base_specialize else { continue };
                f(world, key, &layout, &properties)
            };
            match result {
                Ok(_) => count[depth as usize] += 1,
                Err(e) => debug!("door prewarm: skipping unavailable specialization: {e}"),
            }
        }
        if count != [0, 0] {
            info!(
                "door prewarm: {} material, {} depth/shadow keys requested, {} pairs pending",
                count[0],
                count[1],
                batch.pending.len()
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_world::doorway::DoorFrame;
    use nvf_play::seamless::{DoorLink, StagedPlace, SwapMode};

    fn fixture() -> (Staged, PlaceSlots, DoorLink) {
        let frame = DoorFrame { origin: [0.0; 3], n: [0.0, 1.0], half_width: 48.0, height: 150.0 };
        let dest = Location { world: 1, interior: Some(2) };
        let link = DoorLink {
            door: 3,
            partner: 4,
            kind: fnv_sim::refs::LinkKind::ExteriorInterior,
            near: frame,
            far: frame,
            dest,
            cell: 2,
            arrival: ([0.0; 3], 0.0),
        };
        let place = Some(StagedPlace { link, phase: Phase::Ready, since: 0.0, away_since: None });
        let stage = Staged { on: true, place, ..default() };
        let slots = PlaceSlots { current: Slot::A, staged: Some(Slot::B) };
        (stage, slots, link)
    }

    #[test]
    fn prepare_an_unseen_interior_in_the_other_slot_during_staging() {
        let (mut stage, mut slots, link) = fixture();
        assert_eq!(target(&stage, &slots), Some((link.dest, Slot::B)));
        slots.current = Slot::B;
        assert_eq!(target(&stage, &slots), None);
        slots.staged = Some(Slot::C);
        assert_eq!(target(&stage, &slots), Some((link.dest, Slot::C)));
        stage.on = false;
        assert_eq!(target(&stage, &slots), None);
        stage.on = true;
        stage.seen.insert(link.dest);
        assert_eq!(target(&stage, &slots), None);
        stage.seen.clear();
        stage.place.as_mut().unwrap().phase = Phase::Loading;
        assert_eq!(target(&stage, &slots), Some((link.dest, Slot::C)));
        stage.place.as_mut().unwrap().phase = Phase::Ready;
        stage.place.as_mut().unwrap().link.dest.interior = None;
        assert_eq!(target(&stage, &slots), None);
        stage.place = None;
        assert_eq!(target(&stage, &slots), None);
    }

    #[test]
    fn a_prediction_is_not_a_rendered_frame() {
        let (mut stage, slots, link) = fixture();
        assert!(target(&stage, &slots).is_some());
        assert_eq!(stage.cross(link, 0.0), SwapMode::Held);
        assert_eq!(target(&stage, &slots), None);
        assert!(!stage.seen.contains(&link.dest));
    }

    fn shape() -> Shape {
        Shape { mesh: default(), material: default(), skinned: true, dither: true, shadow: true }
    }

    #[test]
    fn changing_or_leaving_a_door_discards_the_previous_batch() {
        let (_, _, link) = fixture();
        let mut batch = Batch::default();
        let first = Some((link.dest, Slot::B, Entity::PLACEHOLDER));
        batch.select(first);
        batch.pending.push(shape());
        batch.submitted.insert(shape());
        batch.complete = true;
        batch.finish_attempt();
        batch.select(first);
        assert_eq!(batch.pending.len(), 1);
        assert_eq!(batch.attempts, 1);

        let other = Location { world: 1, interior: Some(5) };
        batch.select(Some((other, Slot::B, Entity::PLACEHOLDER)));
        assert!(batch.pending.is_empty() && batch.submitted.is_empty());
        assert!(!batch.complete);
        assert_eq!(batch.attempts, 0);
        batch.pending.push(shape());
        batch.select(None);
        assert!(batch.pending.is_empty());
    }

    #[test]
    fn missing_view_stops_retrying_only_after_staging_is_complete() {
        let (_, _, link) = fixture();
        let mut world = World::new();
        world.init_resource::<ViewKeyCache>();
        let mut batch = Batch::default();
        batch.select(Some((link.dest, Slot::B, Entity::PLACEHOLDER)));
        batch.pending.push(shape());
        world.insert_resource(batch);
        for _ in 0..READY_ATTEMPTS {
            submit(&mut world);
        }
        assert_eq!(world.resource::<Batch>().attempts, 0);
        world.resource_mut::<Batch>().complete = true;
        for _ in 1..READY_ATTEMPTS {
            submit(&mut world);
        }
        assert_eq!(world.resource::<Batch>().pending.len(), 1);
        submit(&mut world);
        assert!(world.resource::<Batch>().pending.is_empty());
    }

    #[test]
    fn hidden_and_duplicate_meshes_do_not_add_work() {
        let mesh = Mesh3d::default();
        let material = MeshMaterial3d::<NifMaterial>::default();
        let mut batch = Batch::default();
        batch.add((&mesh, &material, &InheritedVisibility::HIDDEN, false, None, false));
        assert!(batch.pending.is_empty());
        for _ in 0..2 {
            batch.add((&mesh, &material, &InheritedVisibility::VISIBLE, false, None, false));
        }
        assert_eq!(batch.pending.len(), 1);
        batch.add((&mesh, &material, &InheritedVisibility::VISIBLE, true, None, false));
        assert_eq!(batch.pending.len(), 2);
    }

    fn mat(alpha_mode: AlphaMode) -> MaterialProperties {
        MaterialProperties {
            alpha_mode,
            mesh_pipeline_key_bits: ErasedMeshPipelineKey::new(Key::NONE),
            prepass_enabled: true,
            shadows_enabled: true,
            ..default()
        }
    }

    #[test]
    fn masked_skin_uses_motion_in_the_camera_and_mask_in_all_three_passes() {
        let depth = Key::DEPTH_PREPASS | Key::MOTION_VECTOR_PREPASS;
        let view = depth | Key::NVF_SURFACE_BUFFER | Key::NVF_AERIAL_LUT;
        let [color, pre, sun] = keys(shape(), Key::NONE, &mat(AlphaMode::Mask(0.5)), view, Some(depth), true);
        for camera in [color.unwrap(), pre.unwrap()] {
            assert!(camera.contains(Key::MAY_DISCARD | Key::HAS_PREVIOUS_SKIN | Key::VISIBILITY_RANGE_DITHER));
        }
        assert!(color.unwrap().contains(Key::NVF_SURFACE_BUFFER));
        assert!(!color.unwrap().contains(Key::NVF_AERIAL_LUT));
        assert!(!pre.unwrap().contains(Key::NVF_SURFACE_BUFFER));
        assert!(sun.unwrap().contains(Key::MAY_DISCARD | Key::VIEW_PROJECTION_ORTHOGRAPHIC));
        assert!(!sun.unwrap().intersects(Key::HAS_PREVIOUS_SKIN | Key::VISIBILITY_RANGE_DITHER));
    }

    #[test]
    fn no_blended_depth_or_inactive_passes() {
        let view = Key::NVF_SURFACE_BUFFER;
        let [color, pre, sun] = keys(shape(), Key::NONE, &mat(AlphaMode::Blend), view, Some(Key::DEPTH_PREPASS), false);
        assert!(!color.unwrap().intersects(Key::NVF_SURFACE_BUFFER | Key::HAS_PREVIOUS_SKIN));
        assert_eq!((pre, sun), (None, None));
        let mut material = mat(AlphaMode::Opaque);
        material.prepass_enabled = false;
        material.shadows_enabled = false;
        let [_, pre, sun] = keys(shape(), Key::NONE, &material, view, Some(Key::DEPTH_PREPASS), true);
        assert_eq!((pre, sun), (None, None));
    }
}
