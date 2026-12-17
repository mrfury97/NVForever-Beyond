//! Vertex morphs on models (docs/spec-notes/vertex-morphs.md): a shape's
//! `NiGeomMorpherController` blends its `NiMorphData` targets by weights over time
//! (waving flags, sagging wires, the Big MT's holograms).
//!
//! A morphing shape's mesh is kept in the main world too (its usage includes
//! `MAIN_WORLD`), registered here by asset id when the model is prepared
//! (`ModelCtx::prepare`), and rewritten from the shared clock: every placed
//! copy of a model shares its free-morph meshes, so they all wave in step [hypothesis: the original's
//! controllers run on the game's clock the same way; no capture has compared two flags].
//! [design, #5231] A registered mesh is rewritten only in frames where an entity drawing it
//! ([`MorphUser`], marked by [`mark_morph_user`] when its `Mesh3d` is inserted) is visible
//! in the hierarchy (`InheritedVisibility`, this frame's): the model cache keeps a model's
//! meshes after its cells are unloaded, and nothing on screen needs those. The system runs
//! in `PostUpdate` between visibility propagation and the asset events, so a shape that
//! comes back is written for the current clock in the frame it is drawn again.
//! Normals are left as stored: every morph controller of the base archives has
//! `morpher_flags` UPDATE_NORMALS_DISABLED [observed: `examples/morph_survey.rs`;
//! documented: nif.xml GeomMorpherFlags].
//! [design, #2685] Manager-controlled morphs instead use private meshes and the
//! active rig sequence clock (`play_sequence_morphs`), including its held endpoint.

use crate::anim_play::{OwnCycle, Playing};
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use fnv_nif::anim::{GeomMorpher, Sequence, ValueTrack};
use std::collections::HashSet;
use std::sync::Arc;

/// [design, #2685] Manager morphs retain each named sequence's weights, including
/// non-repeating CLAMP tracks. Their time comes directly from the rig's Playing.
#[derive(Debug)]
pub struct SequenceMorph {
    shape: String,
    sequences: Vec<(String, GeomMorpher)>,
}

impl SequenceMorph {
    pub fn bind(g: &GeomMorpher, sequences: &[Sequence], shape: &str) -> Option<Self> {
        if g.flags & 0x20 == 0 || !g.relative || g.morphs.len() < 2 || g.morphs.iter().any(|m| m.vectors.len() != g.num_vertices) {
            return None;
        }
        let sequences: Vec<_> = sequences.iter().filter_map(|s| {
            let name = s.name.as_ref()?;
            let mut bound = g.clone();
            (bound.take_sequence(s, shape) > 0 && bound.moves()).then(|| (name.clone(), bound))
        }).collect();
        (!sequences.is_empty()).then(|| Self { shape: shape.into(), sequences })
    }

    pub fn num_vertices(&self) -> usize {
        self.sequences[0].1.num_vertices
    }
}

/// [design, #2685] One rig shape's private mesh and last written positions. The
/// source stays shared until the first sample, then only this entity's copy changes.
#[derive(Component)]
pub struct PlayingMorph {
    root: Entity,
    morph: Arc<SequenceMorph>,
    own: bool,
    last: Vec<[f32; 3]>,
    logged: HashSet<String>,
}

impl PlayingMorph {
    pub fn new(root: Entity, morph: Arc<SequenceMorph>) -> Self {
        Self { root, morph, own: false, last: Vec::new(), logged: HashSet::new() }
    }
}

/// [design, #2685] Sample after the rig advances: held and restored CLAMP endpoints
/// use the same sequence_time as alpha/UV. Independent references never share writes.
pub fn play_sequence_morphs(
    players: Query<&Playing>,
    mut shapes: Query<(&mut Mesh3d, &mut PlayingMorph)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (mut handle, mut state) in &mut shapes {
        let Ok(p) = players.get(state.root) else { continue };
        let Some((_, morph)) = state.morph.sequences.iter().find(|(name, _)| name.eq_ignore_ascii_case(&p.name)) else { continue };
        let mut positions = Vec::new();
        morph.positions_at(p.sequence_time(), &mut positions);
        if state.own && positions == state.last {
            continue;
        }
        if !state.own {
            let Some(copy) = meshes.get(&handle.0).cloned() else { continue };
            handle.0 = meshes.add(copy);
            state.own = true;
        }
        let Some(mut mesh) = meshes.get_mut(&handle.0) else { continue };
        if positions.len() != mesh.count_vertices() {
            continue;
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, VertexAttributeValues::Float32x3(positions.clone()));
        state.last = positions;
        if state.logged.insert(p.name.clone()) {
            info!("vertex morphs: {} {} plays {} on rig clock", p.source, state.morph.shape, p.name);
        }
    }
}

/// One morphing shape: its stored vertices, the later morphs' offsets with their
/// weights, and the timing they run on.
#[derive(Debug)]
pub struct ShapeMorph {
    /// `<model path> <shape name>`, for the log.
    pub label: String,
    /// Morph 0, the shape's stored vertices.
    pub base: Vec<[f32; 3]>,
    /// Each later morph's offsets and its weight over time (`None`: weight 0).
    pub offsets: Vec<(Vec<[f32; 3]>, Option<ValueTrack>)>,
    pub cycle: OwnCycle,
}

impl ShapeMorph {
    /// The weights at `clock` seconds of play.
    pub fn weights(&self, clock: f32) -> Vec<f32> {
        let t = self.cycle.time(clock);
        self.offsets.iter().map(|(_, w)| w.as_ref().and_then(|w| w.at(t)).map_or(0.0, |v| v[0])).collect()
    }

    /// The vertex positions for `weights`: the base plus each morph times its weight
    /// (relative targets [hypothesis], docs/spec-notes/vertex-morphs.md §2).
    pub fn positions(&self, weights: &[f32]) -> Vec<[f32; 3]> {
        let mut out = self.base.clone();
        for ((offsets, _), &w) in self.offsets.iter().zip(weights) {
            if w == 0.0 {
                continue;
            }
            for (p, v) in out.iter_mut().zip(offsets) {
                p[0] += w * v[0];
                p[1] += w * v[1];
                p[2] += w * v[2];
            }
        }
        out
    }
}

/// The meshes that morph (kept in [`crate::ModelCache`]), by asset id (weak: a mesh nothing holds any more is dropped
/// from the list), with the weights they were last written for.
#[derive(Default)]
pub struct MorphMeshes {
    entries: Vec<(AssetId<Mesh>, Arc<ShapeMorph>, Vec<f32>)>,
    /// The ids of `entries`, for [`MorphMeshes::contains`] (asked for every `Mesh3d` inserted).
    registered: HashSet<AssetId<Mesh>>,
    logged: HashSet<String>,
    /// Meshes rewritten, summed over frames.
    pub writes: u64,
}

impl MorphMeshes {
    pub fn add(&mut self, mesh: AssetId<Mesh>, morph: Arc<ShapeMorph>) {
        self.entries.push((mesh, morph, Vec::new()));
        self.registered.insert(mesh);
    }

    /// Morphing meshes registered and still present.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The registered meshes (nvforever's profile aid, `profile change sources:`).
    pub fn ids(&self) -> impl Iterator<Item = AssetId<Mesh>> + '_ {
        self.entries.iter().map(|(id, ..)| *id)
    }

    /// Whether `mesh` is a registered morphing mesh.
    pub fn contains(&self, mesh: AssetId<Mesh>) -> bool {
        self.registered.contains(&mesh)
    }
}

/// [design, #5231] An entity whose `Mesh3d` was a registered morphing mesh when it was
/// inserted ([`mark_morph_user`]). The mark is not taken off: [`play_vertex_morphs`]
/// reads the entity's current mesh, so a stale mark costs one query row and no write.
/// The mark needs an insert: a `Mesh3d` whose handle were set in place to a registered
/// mesh would stay unmarked and its shape would not move. No code does that; the rigs'
/// and the trees' in-place changes set private copies, which are not registered.
#[derive(Component)]
pub struct MorphUser;

/// [design, #5231] Mark an entity given a registered morphing mesh, so
/// [`play_vertex_morphs`] queries only those. Registration comes first: a model's
/// morphs are registered when it is put in the cache, before any spawn can use it.
pub fn mark_morph_user(ev: On<Insert<Mesh3d>>, meshes: Query<&Mesh3d>, cache: Option<Res<crate::ModelCache>>, mut commands: Commands) {
    let e = ev.event().entity;
    let Some(cache) = cache else { return };
    if cache.morphs.is_empty() {
        return;
    }
    if meshes.get(e).is_ok_and(|m| cache.morphs.contains(m.id())) {
        commands.entity(e).try_insert(MorphUser);
    }
}

/// Rewrite every registered mesh in use whose weights changed since its last write.
/// [design, #5231] In use: some [`MorphUser`] entity draws it and is visible in the
/// hierarchy this frame. A mesh out of use is not written and forgets its last weights,
/// so it is written for the current clock in the first frame it is in use again.
/// Scheduled in `PostUpdate` after `VisibilitySystems::VisibilityPropagate` (this frame's
/// `InheritedVisibility`) and before `AssetEventSystems` (the write reaches this frame's
/// render). `ViewVisibility` (in a view) is computed after the asset events, so a shape
/// turned into view would show one stale frame; it is not used.
pub fn play_vertex_morphs(
    time: Res<Time>,
    mut cache: ResMut<crate::ModelCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    users: Query<(&Mesh3d, &InheritedVisibility), With<MorphUser>>,
    mut in_use: Local<HashSet<AssetId<Mesh>>>,
) {
    let _probe_span = bevy::log::info_span!("upd::vertex_morphs").entered();
    let clock = time.elapsed_secs();
    in_use.clear();
    in_use.extend(users.iter().filter(|(_, v)| v.get()).map(|(m, _)| m.id()));
    let MorphMeshes { entries, registered, logged, writes } = &mut cache.morphs;
    let before = entries.len();
    entries.retain_mut(|(id, morph, last)| {
        if !in_use.contains(id) {
            last.clear();
            return meshes.contains(*id);
        }
        // Read the weights first: a mesh unchanged is not touched (no re-upload).
        let w = morph.weights(clock);
        if *last == w {
            return meshes.contains(*id);
        }
        let Some(mut mesh) = meshes.get_mut(*id) else { return false };
        let positions = morph.positions(&w);
        if positions.len() != mesh.count_vertices() {
            return false;
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, VertexAttributeValues::Float32x3(positions));
        if !last.is_empty() && logged.insert(morph.label.clone()) {
            info!("vertex morphs: {} running ({} morph(s), weights {:?})", morph.label, w.len(), w.iter().map(|x| (x * 100.0).round() / 100.0).collect::<Vec<_>>());
        }
        *last = w;
        *writes += 1;
        true
    });
    if entries.len() != before {
        registered.clear();
        registered.extend(entries.iter().map(|(id, ..)| *id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_nif::anim::{Channel, Key, KeyKind, Keys};

    #[test]
    fn forward_morph_uses_rig_clock_and_holds_restored_end_per_instance() {
        use crate::anim_play::Clip;
        use crate::model::{Rig, RigNode, RigShape};
        use fnv_nif::anim::{MorphTarget, Track, TrackData};
        let ramp = Keys { kind: KeyKind::Linear, keys: [3.0, 7.0].into_iter().enumerate().map(|(i, time)| Key {
            time, value: [i as f32], forward: [0.0], backward: [0.0], tbc: [0.0; 3],
        }).collect() };
        let seq = Sequence {
            block: 0, name: Some("Forward".into()), start_time: 3.0, stop_time: 7.0,
            frequency: 2.0, cycle_type: 2, accum_root_name: None, text_keys: Vec::new(),
            tracks: vec![Track { node_name: Some("OwnedFog".into()), controller_type: Some("NiGeomMorpherController".into()),
                controller_id: None, interpolator_id: Some("OwnedFrame".into()), priority: None,
                data: TrackData::Other("OwnedSynthetic".into()), values: Some(ValueTrack::Float(Channel::Keys(ramp))), bools: None }],
        };
        let target = |name: &str, vector| MorphTarget {
            name: Some(name.into()), vectors: vec![vector], weight: None, stored_weight: 0.0, interpolator_type: None,
        };
        let g = GeomMorpher {
            controller: 1, target: 0, flags: 0x20, start_time: 0.0, stop_time: 0.0,
            frequency: 1.0, phase: 0.0, update_normals: false, relative: true, num_vertices: 1,
            morphs: vec![target("Base", [1.0, 0.0, 0.0]), target("OwnedFrame", [0.0, 4.0, 0.0])],
        };
        assert!(SequenceMorph::bind(&g, std::slice::from_ref(&seq), "Other").is_none());
        let morph = Arc::new(SequenceMorph::bind(&g, std::slice::from_ref(&seq), "OwnedFog").unwrap());
        let clip = Clip::from_sequence(&seq);
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(Update, play_sequence_morphs);
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[1.0, 0.0, 0.0]]);
        let source = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
        let rig = Rig {
            nodes: vec![RigNode { name: Some("OwnedFog".into()), parent: None, local: Transform::IDENTITY, hidden: false, billboard: None }],
            shapes: vec![RigShape { node: 0, mesh: source.clone(), material: default(), skin: None,
                look: ("OwnedFog".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: false, morph: Some(morph), block: 0 }],
            idle: None, door: None, groups: vec![clip.clone()], effect: None,
        };
        let parent = app.world_mut().spawn_empty().id();
        let mut spawn = || {
            let (root, _, _) = rig.spawn_nodes(&mut app.world_mut().commands(), parent, Transform::IDENTITY, "owned.nif", 0.0);
            app.world_mut().flush();
            root
        };
        let a = spawn();
        let b = spawn();
        let position = |app: &App, e| {
            let handle = &app.world().get::<Mesh3d>(e).unwrap().0;
            let meshes = app.world().resource::<Assets<Mesh>>();
            match meshes.get(handle).unwrap().attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
                VertexAttributeValues::Float32x3(v) => v[0],
                _ => panic!("positions must be Float32x3"),
            }
        };
        // [design, #2685] An inactive group keeps the source pose until PlayGroup.
        app.update();
        assert_eq!(position(&app, a), [1.0, 0.0, 0.0]);
        app.world_mut().entity_mut(a).insert(Playing::new("owned.nif", &clip, |_| None));
        let mut restored = Playing::new("owned.nif", &clip, |_| None);
        restored.time = clip.stop;
        restored.held = true;
        app.world_mut().entity_mut(b).insert(restored);
        app.update();
        assert_eq!(position(&app, a), [1.0, 0.0, 0.0]);
        assert_eq!(position(&app, b), [1.0, 4.0, 0.0]);
        assert_ne!(app.world().get::<Mesh3d>(a).unwrap().0, app.world().get::<Mesh3d>(b).unwrap().0);
        app.world_mut().get_mut::<Playing>(a).unwrap().time = 5.0;
        app.update();
        assert_eq!(position(&app, a), [1.0, 2.0, 0.0]);
        assert_eq!(position(&app, b), [1.0, 4.0, 0.0]);
        app.world_mut().get_mut::<Playing>(a).unwrap().time = 100.0;
        app.world_mut().get_mut::<Playing>(a).unwrap().held = true;
        app.update();
        app.update();
        assert_eq!(position(&app, a), [1.0, 4.0, 0.0]);
        let meshes = app.world().resource::<Assets<Mesh>>();
        assert!(matches!(meshes.get(&source).unwrap().attribute(Mesh::ATTRIBUTE_POSITION), Some(VertexAttributeValues::Float32x3(v)) if v[0] == [1.0, 0.0, 0.0]));
    }

    /// [design, #5231] A registered mesh is written only while a visible entity draws it,
    /// and at once for the current clock when one does again; a mesh gone is dropped.
    #[test]
    fn free_morph_written_only_while_in_use() {
        use std::time::Duration;
        let ramp = Keys { kind: KeyKind::Linear, keys: vec![Key { time: 0.0, value: [0.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }, Key { time: 2.0, value: [1.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }] };
        let morph = Arc::new(ShapeMorph {
            label: "flag.nif Flag:0".into(),
            base: vec![[0.0, 0.0, 0.0]],
            offsets: vec![(vec![[0.0, 4.0, 0.0]], Some(ValueTrack::Float(Channel::Keys(ramp))))],
            cycle: OwnCycle { start: 0.0, stop: 2.0, frequency: 1.0, phase: 0.0, cycle_type: 0 },
        });
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Time>().init_resource::<crate::ModelCache>()
            .add_observer(mark_morph_user).add_systems(Update, play_vertex_morphs);
        let new_mesh = || {
            let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]]);
            mesh
        };
        let flag = app.world_mut().resource_mut::<Assets<Mesh>>().add(new_mesh());
        let other = app.world_mut().resource_mut::<Assets<Mesh>>().add(new_mesh());
        app.world_mut().resource_mut::<crate::ModelCache>().morphs.add(flag.id(), morph);
        let y = |app: &App| match app.world().resource::<Assets<Mesh>>().get(&flag).unwrap().attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
            VertexAttributeValues::Float32x3(v) => v[0][1],
            _ => panic!("positions must be Float32x3"),
        };
        let writes = |app: &App| app.world().resource::<crate::ModelCache>().morphs.writes;
        let step = |app: &mut App, secs: f32| {
            app.world_mut().resource_mut::<Time>().advance_to(Duration::from_secs_f32(secs));
            app.update();
        };
        // Registered, nothing draws it: not written.
        step(&mut app, 0.5);
        assert_eq!((y(&app), writes(&app)), (0.0, 0));
        // Only a registered mesh marks its entity.
        let bystander = app.world_mut().spawn((Mesh3d(other), InheritedVisibility::VISIBLE)).id();
        let user = app.world_mut().spawn((Mesh3d(flag.clone()), InheritedVisibility::VISIBLE)).id();
        app.world_mut().flush();
        assert!(app.world().get::<MorphUser>(bystander).is_none() && app.world().get::<MorphUser>(user).is_some());
        // Drawn: written as the clock moves.
        step(&mut app, 0.5);
        assert_eq!((y(&app), writes(&app)), (1.0, 1));
        step(&mut app, 1.0);
        assert_eq!((y(&app), writes(&app)), (2.0, 2));
        // Hidden: not written.
        app.world_mut().entity_mut(user).insert(InheritedVisibility::HIDDEN);
        step(&mut app, 1.5);
        assert_eq!((y(&app), writes(&app)), (2.0, 2));
        // Shown again with the clock unchanged: written at once for the current clock.
        app.world_mut().entity_mut(user).insert(InheritedVisibility::VISIBLE);
        step(&mut app, 1.5);
        assert_eq!((y(&app), writes(&app)), (3.0, 3));
        // Its user despawned (cell unloaded, model still cached): not written.
        app.world_mut().despawn(user);
        step(&mut app, 2.25);
        assert_eq!((y(&app), writes(&app)), (3.0, 3));
        assert_eq!(app.world().resource::<crate::ModelCache>().morphs.len(), 1);
        // A new user (the cell drawn again): written in the frame it appears, for the
        // current clock (one loop later, 0.25 s into the cycle).
        app.world_mut().spawn((Mesh3d(flag.clone()), InheritedVisibility::VISIBLE));
        app.world_mut().flush();
        step(&mut app, 2.25);
        assert_eq!((y(&app), writes(&app)), (0.5, 4));
        // The mesh asset gone: its entry is dropped.
        app.world_mut().resource_mut::<Assets<Mesh>>().remove(&flag);
        step(&mut app, 2.5);
        assert!(app.world().resource::<crate::ModelCache>().morphs.is_empty());
    }

    #[test]
    fn base_plus_weighted_offsets() {
        let ramp = Keys { kind: KeyKind::Linear, keys: vec![Key { time: 0.0, value: [0.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }, Key { time: 2.0, value: [1.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }] };
        let m = ShapeMorph {
            label: "flag.nif Flag:0".into(),
            base: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            offsets: vec![(vec![[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]], Some(ValueTrack::Float(Channel::Keys(ramp)))), (vec![[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]], None)],
            cycle: OwnCycle { start: 0.0, stop: 2.0, frequency: 1.0, phase: 0.0, cycle_type: 0 },
        };
        // Half way through the loop, and again one cycle later.
        for clock in [1.0, 3.0] {
            let w = m.weights(clock);
            assert!((w[0] - 0.5).abs() < 1e-5 && w[1] == 0.0);
            assert_eq!(m.positions(&w), vec![[0.0, 0.0, 0.0], [10.0, 2.0, 0.0]]);
        }
    }
}
