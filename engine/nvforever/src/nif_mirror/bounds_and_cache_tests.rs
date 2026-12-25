use super::*;
use bevy::ecs::system::RunSystemOnce;
use fnv_game::game::Game;
use nvf_assets::particles::{Emitter, ParticleSystemDef};

#[derive(Resource)]
struct CacheTestGame(Game<'static>);

#[derive(Resource, Default)]
struct CacheTestMemory(Memory);

#[allow(clippy::too_many_arguments)]
fn produce_with_cache(
    mut game: ResMut<CacheTestGame>,
    rigs: Rigs,
    visuals: Visuals,
    parents: Query<&ChildOf>,
    nodes: NodeQuery,
    changed_nodes: ChangedNodes,
    mut removed_nodes: RemovedNodes,
    commands: Commands,
    mut memory: ResMut<CacheTestMemory>,
    materials: Materials,
    shapes: Shapes,
    extra: Extra,
    dropped: Dropped,
) {
    mirror_game_impl(
        &mut game.0,
        rigs,
        visuals,
        parents,
        nodes,
        Some(&changed_nodes),
        Some(&mut removed_nodes),
        commands,
        &mut memory.0,
        materials,
        shapes,
        extra,
        dropped,
        None,
    );
}

#[test]
fn compute_node_bounds_accumulates_descendants_and_reuses_scratch() {
    let mut world = World::new();
    let root = world.spawn(GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0))).id();
    let branch = world.spawn(GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0))).id();
    let leaf_a = world
        .spawn((
            GlobalTransform::from(Transform::from_xyz(10.0, 2.0, 0.0).with_scale(Vec3::new(2.0, 1.0, 1.0))),
            Aabb::from_min_max(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)),
        ))
        .id();
    let leaf_b = world
        .spawn((
            GlobalTransform::from(Transform::from_xyz(10.0, -2.0, 0.0)),
            Aabb::from_min_max(Vec3::new(-0.5, -0.5, -0.5), Vec3::new(0.5, 0.5, 0.5)),
        ))
        .id();
    let empty_sibling = world.spawn(GlobalTransform::from(Transform::from_xyz(-5.0, 0.0, 0.0))).id();

    let tree = vec![
        (root, None),
        (branch, Some(0)),
        (leaf_a, Some(1)),
        (leaf_b, Some(1)),
        (empty_sibling, Some(0)),
    ];
    let smaller_tree = vec![(empty_sibling, None)];

    world
        .run_system_once(move |globals: Query<&GlobalTransform>, boxes: Query<&Aabb>| {
            let mut scratch = Vec::new();
            let bounds = compute_node_bounds(&tree, &globals, &boxes, &mut scratch);
            assert_eq!(bounds.len(), 5);
            // Empty sibling has radius 0 at its own position.
            assert_eq!(bounds[4].unwrap()[3], 0.0);
            // Leaf A has half_extents = (1,1,1) => length sqrt(3), max axis scale = 2.0.
            let expected_a_r = Vec3::ONE.length() * 2.0;
            assert!((bounds[2].unwrap()[3] - expected_a_r).abs() < 1e-4);
            // Branch and root both enclose leaf_a and leaf_b, so they share identical bounds.
            assert_eq!(bounds[0], bounds[1]);
            assert!(bounds[0].unwrap()[3] > expected_a_r);

            // Reusing `scratch` on a shorter tree must clear buckets so stale spheres do not leak.
            let second = compute_node_bounds(&smaller_tree, &globals, &boxes, &mut scratch);
            assert_eq!(second.len(), 1);
            assert_eq!(second[0].unwrap()[3], 0.0);
            assert!(scratch.len() >= 5, "scratch capacity should be reused");
        })
        .unwrap();
}

#[test]
fn cistr_deduplicates_ascii_case_insensitively() {
    let mut seen: HashMap<CiStr<'_>, u32> = HashMap::new();
    for name in ["Object", "object", "OBJECT", "Other"] {
        *seen.entry(CiStr(name)).or_insert(0) += 1;
    }
    assert_eq!(seen.len(), 2);
    assert_eq!(seen.get(&CiStr("oBjEcT")), Some(&3));
    assert_eq!(seen.get(&CiStr("other")), Some(&1));
}

#[test]
fn placed_ref_set_tracks_only_placed_particle_owners() {
    let mut particles = crate::particles::Particles::default();
    assert!(crate::particles::placed_ref_set(&particles).is_empty());

    let mut world = World::new();
    let placed_owner = world.spawn_empty().id();
    let attached_owner = world.spawn_empty().id();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let def = ParticleSystemDef {
        name: "Smoke".into(),
        max: 16,
        material: Handle::default(),
        look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
        emitter: Emitter {
            frame: bevy::math::Affine3A::IDENTITY,
            size: Vec3::ONE,
            round: false,
            speed: 1.0,
            speed_variation: 0.0,
            declination: 0.0,
            declination_variation: 0.0,
            planar_angle: 0.0,
            planar_angle_variation: 0.0,
            color: [1.0; 4],
            radius: 1.0,
            radius_variation: 0.0,
            life: 1.0,
            life_variation: 0.0,
            mesh: None,
            keyed: Vec::new(),
            object: None,
        },
        rate: 1.0,
        rate_keys: None,
        active: vec![(0.0, true)],
        period: 1.0,
        loops: true,
        sequences: Vec::new(),
        max_emitters: 0,
        grow_time: 0.0,
        fade_time: 0.0,
        base_scale: 1.0,
        system_scale: 1.0,
        color: None,
        color_keys: None,
        rotation: None,
        gravity: Vec::new(),
        drag: Vec::new(),
        bombs: Vec::new(),
        colliders: Vec::new(),
        strip: None,
        subtextures: Vec::new(),
        mover: None,
        alpha_keys: None,
        soft: 0.0,
    };
    crate::particles::seed_test_system(&mut particles, placed_owner, 0x0010_0001, false, "a.nif", def.clone(), Handle::default(), e1);
    crate::particles::seed_test_system(&mut particles, attached_owner, 0x0010_0002, true, "b.nif", def, Handle::default(), e2);

    let refs = crate::particles::placed_ref_set(&particles);
    assert!(refs.contains(&0x0010_0001));
    assert!(!refs.contains(&0x0010_0002));
}

#[test]
fn mirror_published_cache_skips_unchanged_and_invalidates_on_transform_or_hidden_removal() {
    const R: u32 = 0x0012_3456;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::from_xyz(1.0, 2.0, 3.0), GlobalTransform::IDENTITY, NifHidden, ChildOf(root)))
        .id();

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    // Frame 1: initial publish records the hidden flag and child position.
    app.update();
    assert!(app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)));
    let node_a = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").expect("NodeA published");
    assert_eq!(node_a.flags & 1, 1);
    assert_eq!(node_a.translation, [1.0, 2.0, 3.0]);

    // Frame 2 (no changes): steady-state fast path runs cleanly without ECS access conflicts.
    app.update();
    let node_a2 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(node_a2.translation, [1.0, 2.0, 3.0]);
    assert_eq!(node_a2.flags & 1, 1);

    // Frame 3: mutate Transform -> must invalidate fast path and publish new translation.
    app.world_mut().get_mut::<Transform>(child).unwrap().translation = Vec3::new(4.0, 5.0, 6.0);
    app.update();
    let node_a3 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(node_a3.translation, [4.0, 5.0, 6.0]);

    // Frame 4: remove NifHidden -> RemovedNodes must invalidate fast path and clear hidden bit.
    app.world_mut().entity_mut(child).remove::<NifHidden>();
    app.update();
    let node_a4 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(node_a4.flags & 1, 0);

    // Frame 5: add Aabb, publish, then remove Aabb -> RemovedNodes must invalidate fast path and clear radius.
    app.world_mut().entity_mut(child).insert(Aabb::from_min_max(Vec3::splat(-2.0), Vec3::splat(2.0)));
    app.update();
    let node_a5 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert!(node_a5.info.as_ref().and_then(|i| i.bound).is_some_and(|b| b[3] > 0.0));
    app.world_mut().entity_mut(child).remove::<Aabb>();
    app.update();
    let node_a6 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(node_a6.info.as_ref().and_then(|i| i.bound).map(|b| b[3]), Some(0.0));

    // Frame 6: remove Name -> RemovedNodes must invalidate fast path and clear the node's name.
    app.world_mut().entity_mut(child).remove::<Name>();
    app.update();
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").is_none());
}

#[test]
fn mirror_published_cache_clears_stale_emitter_when_placed_particles_disappear() {
    const R: u32 = 0x0012_3457;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let _child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(root)))
        .id();
    let placed_owner = app.world_mut().spawn_empty().id();
    let particle_entity = app.world_mut().spawn_empty().id();
    let mut particles = crate::particles::Particles::default();
    let def = ParticleSystemDef {
        name: "NodeA".into(),
        max: 16,
        material: Handle::default(),
        look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
        emitter: Emitter {
            frame: bevy::math::Affine3A::IDENTITY,
            size: Vec3::ONE,
            round: false,
            speed: 1.0,
            speed_variation: 0.0,
            declination: 0.0,
            declination_variation: 0.0,
            planar_angle: 0.0,
            planar_angle_variation: 0.0,
            color: [1.0; 4],
            radius: 1.0,
            radius_variation: 0.0,
            life: 1.0,
            life_variation: 0.0,
            mesh: None,
            keyed: Vec::new(),
            object: None,
        },
        rate: 2.0,
        rate_keys: None,
        active: vec![(0.0, true)],
        period: 1.0,
        loops: true,
        sequences: Vec::new(),
        max_emitters: 0,
        grow_time: 0.0,
        fade_time: 0.0,
        base_scale: 1.0,
        system_scale: 1.0,
        color: None,
        color_keys: None,
        rotation: None,
        gravity: Vec::new(),
        drag: Vec::new(),
        bombs: Vec::new(),
        colliders: Vec::new(),
        strip: None,
        subtextures: Vec::new(),
        mover: None,
        alpha_keys: None,
        soft: 0.0,
    };
    crate::particles::seed_test_system(&mut particles, placed_owner, R, false, "a.nif", def, Handle::default(), particle_entity);

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .insert_resource(particles)
        .add_systems(Update, produce_with_cache);

    // Frame 1: placed particle system is active -> emitter data is published and cache is not locked.
    app.update();
    let node_with = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").expect("NodeA published");
    assert!(node_with.info.as_ref().and_then(|i| i.emitter).is_some());
    assert!(!app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)));

    // Frame 2: placed particle disappears without any ECS node change -> must republish with emitter == None.
    *app.world_mut().resource_mut::<crate::particles::Particles>() = crate::particles::Particles::default();
    app.update();
    let node_without = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").expect("NodeA republished");
    assert!(node_without.info.as_ref().and_then(|i| i.emitter).is_none());
    assert!(app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)));
}

const CREATED_ACTOR: u32 = 0xFF00_0001;

/// The player's root (watched at startup, as `nvf-play`'s script.rs does before any
/// script runs) and a created (0xFF) actor's rig; `nif_scripts` is what the load order's
/// scripts give (`GameData::scripts_use_nif_blocks`, set by `Game::new`).
fn created_actor_app(nif_scripts: bool) -> App {
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    assert!(!game.scene.tells_created_trees(), "an empty load order has no NIF block script");
    game.scene = fnv_game::nif_blocks::SceneMirror::for_load_order(nif_scripts);
    game.scene.watch(FormId::PLAYER_REF);

    let player_root = app
        .world_mut()
        .spawn((RefVisual(FormId::PLAYER_REF.0), Name::new("PlayerRoot"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let _player_child = app
        .world_mut()
        .spawn((Name::new("Head"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(player_root)))
        .id();

    let created_root = app
        .world_mut()
        .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let created_bone = app
        .world_mut()
        .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(created_root)))
        .id();
    let skel = nvf_assets::actor::PreparedSkeleton {
        names: vec![Some("Scene Root".into()), Some("Bip01 Head".into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::IDENTITY],
        ..Default::default()
    };
    app.world_mut().entity_mut(created_root).insert(ActorRig {
        reference: CREATED_ACTOR,
        base: 0x0010_0001,
        body: 0x0010_0001,
        skeleton: "test.nif".into(),
        skel: std::sync::Arc::new(skel),
        nodes: vec![created_root, created_bone],
        base_scale: 1.0,
    });

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);
    app
}

#[test]
fn load_order_with_nif_scripts_mirrors_created_actor_before_any_script_asks() {
    let mut app = created_actor_app(true);
    // Frame 1: no script has called a NIF block function or asked about the created
    // actor, yet its tree is told, so a script's first read finds it (#2133, #5247).
    app.update();
    let game = &app.world().resource::<CacheTestGame>().0;
    assert!(game.scene.tells_created_trees());
    assert!(!game.scene.is_watched(FormId(CREATED_ACTOR)), "told without being watched");
    assert!(game.scene.has_tree(FormId(CREATED_ACTOR), ModelView::Reference));
    assert!(app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(CREATED_ACTOR, ModelView::Reference)));
}

#[test]
fn load_order_without_nif_scripts_walks_no_created_actor_tree() {
    let mut app = created_actor_app(false);
    // Only the player is watched (startup); the created actor's tree is not walked.
    app.update();
    app.update();
    {
        let game = &app.world().resource::<CacheTestGame>().0;
        assert!(!game.scene.tells_created_trees());
        assert!(game.scene.is_watched(FormId::PLAYER_REF));
        assert!(!game.scene.has_tree(FormId(CREATED_ACTOR), ModelView::Reference));
        assert!(!app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(CREATED_ACTOR, ModelView::Reference)));
    }
    // A question about it watches it: told from the next frame, as any other reference;
    // the load order's answer stays.
    let _ = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(CREATED_ACTOR), ModelView::Reference, "Bip01 Head");
    app.update();
    let game = &app.world().resource::<CacheTestGame>().0;
    assert!(!game.scene.tells_created_trees());
    assert!(game.scene.has_tree(FormId(CREATED_ACTOR), ModelView::Reference));
}

#[allow(clippy::too_many_arguments)]
fn produce_with_index(
    mut game: ResMut<CacheTestGame>,
    rigs: Rigs,
    visuals: Visuals,
    parents: Query<&ChildOf>,
    nodes: NodeQuery,
    changed_nodes: ChangedNodes,
    mut removed_nodes: RemovedNodes,
    commands: Commands,
    mut memory: ResMut<CacheTestMemory>,
    materials: Materials,
    shapes: Shapes,
    extra: Extra,
    dropped: Dropped,
    cache: Res<VisualRootCache>,
) {
    mirror_game_impl(
        &mut game.0,
        rigs,
        visuals,
        parents,
        nodes,
        Some(&changed_nodes),
        Some(&mut removed_nodes),
        commands,
        &mut memory.0,
        materials,
        shapes,
        extra,
        dropped,
        Some(&cache),
    );
}

#[test]
fn the_watched_references_looked_at_are_the_new_the_told_and_the_drawn() {
    let ids = |v: Vec<FormId>| {
        let mut v: Vec<u32> = v.into_iter().map(|r| r.0).collect();
        v.sort_unstable();
        v
    };
    let watched = |refs: &'static [u32]| refs.iter().map(|r| FormId(*r));
    let mut w = WatchedDrawn::default();
    // The first frame: every watched reference once; 9 is drawn and not watched.
    assert_eq!(ids(w.candidates(1, watched(&[1, 2, 3]), 1, [2, 9].into_iter(), [3, 9].into_iter())), [1, 2, 3]);
    assert_eq!(w.visual, [2]);
    w.told = vec![2, 3];
    // Nothing new: the told and the drawn ones, each once; `watched` and `marked` are not read.
    let unread = || -> std::vec::IntoIter<u32> { panic!("read without a change") };
    assert_eq!(ids(w.candidates(1, std::iter::from_fn(|| -> Option<FormId> { panic!("read without a change") }), 1, std::iter::from_fn(|| unread().next()), [3].into_iter())), [2, 3]);
    // Nothing told and nothing drawn but the marked one: 1 and 3 are left alone.
    w.told.clear();
    assert_eq!(ids(w.candidates(1, watched(&[]), 1, [].into_iter(), [].into_iter())), [2]);
    // The marked entities changed: 1 has one now, 2 has none.
    assert_eq!(ids(w.candidates(1, watched(&[]), 2, [1].into_iter(), [].into_iter())), [1]);
    // A reference newly watched is looked at once, drawn or not.
    assert_eq!(ids(w.candidates(2, watched(&[1, 2, 3, 4]), 2, [1].into_iter(), [].into_iter())), [1, 4]);
    assert_eq!(ids(w.candidates(2, watched(&[]), 2, [].into_iter(), [].into_iter())), [1]);
    // Another mirror (a loaded game): its references are all new, and what the earlier
    // one was told is not looked at.
    w.told = vec![1];
    assert_eq!(ids(w.candidates(7, watched(&[5]), 2, [1].into_iter(), [].into_iter())), [5]);
}

#[test]
fn a_watched_reference_is_told_when_it_is_drawn_later_and_forgotten_when_it_goes() {
    const DRAWN: u32 = 0x0012_4001;
    const LATER: u32 = 0x0012_4002;
    const NEVER: u32 = 0x0012_4003;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();
    nvf_play::visual_root_cache::install(&mut app);

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    for r in [DRAWN, LATER, NEVER] {
        game.scene.watch(FormId(r));
    }
    let model = |app: &mut App, r: u32| {
        let root = app.world_mut().spawn((RefVisual(r), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY)).id();
        app.world_mut().spawn((Name::new("NodeA"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(root)));
        root
    };
    let told = |app: &mut App, r: u32| app.world().resource::<CacheTestGame>().0.scene.has_tree(FormId(r), ModelView::Reference);
    let looked_at = |app: &mut App| {
        let mut v = app.world().resource::<CacheTestMemory>().0.watch.told.clone();
        v.sort_unstable();
        v
    };
    let drawn = model(&mut app, DRAWN);
    app.insert_resource(CacheTestGame(game)).insert_resource(CacheTestMemory::default()).add_systems(Update, produce_with_index);

    app.update();
    assert!(told(&mut app, DRAWN) && !told(&mut app, LATER) && !told(&mut app, NEVER));
    assert_eq!(looked_at(&mut app), [DRAWN]);
    // Standing still: the same.
    app.update();
    assert!(told(&mut app, DRAWN));
    assert_eq!(looked_at(&mut app), [DRAWN]);

    // A watched reference drawn later is told the frame it is drawn.
    let later = model(&mut app, LATER);
    app.update();
    assert!(told(&mut app, DRAWN) && told(&mut app, LATER) && !told(&mut app, NEVER));
    assert_eq!(looked_at(&mut app), [DRAWN, LATER]);

    // One that goes is forgotten, the other stays.
    app.world_mut().entity_mut(drawn).despawn();
    app.update();
    app.update();
    assert!(!told(&mut app, DRAWN) && told(&mut app, LATER));
    assert_eq!(looked_at(&mut app), [LATER]);
    assert!(!app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(DRAWN, ModelView::Reference)));

    // And is told again when it comes back; a reference watched from now on too.
    model(&mut app, DRAWN);
    app.world_mut().resource_mut::<CacheTestGame>().0.scene.watch(FormId(0x0012_4004));
    model(&mut app, 0x0012_4004);
    app.update();
    assert!(told(&mut app, DRAWN) && told(&mut app, LATER) && told(&mut app, 0x0012_4004));
    let _ = later;
}

#[test]
fn bound_entity_upward_ancestor_check_matches_walk_across_all_invariants() {
    let mut world = World::new();
    let rig_root = world.spawn(Transform::IDENTITY).id();
    let mid_bone = world.spawn((Transform::IDENTITY, Name::new("Mid"), ChildOf(rig_root))).id();
    let leaf_bone = world.spawn((Transform::IDENTITY, Name::new("Leaf"), ChildOf(mid_bone))).id();
    let non_rig_root = world.spawn(Transform::IDENTITY).id();
    let non_rig_child = world.spawn((Transform::IDENTITY, Name::new("Child"), ChildOf(non_rig_root))).id();
    let other_root = world.spawn(Transform::IDENTITY).id();
    let outside_node = world.spawn((Transform::IDENTITY, ChildOf(other_root))).id();
    let no_transform_parent = world.spawn(ChildOf(rig_root)).id();
    let hidden_under_no_transform = world.spawn((Transform::IDENTITY, ChildOf(no_transform_parent))).id();

    // Verify against the exact old `walk()` oracle for every (root, is_rig_root, target) combination.
    let assert_matches_oracle = |world: &mut World, root: Entity, is_rig_root: bool, identity: SceneIdentity, expected: Option<Entity>| {
        let rig = RigNames {
            root: is_rig_root.then_some(root),
            names: HashMap::new(),
        };
        let actual = world
            .run_system_once(move |nodes: NodeQuery, parents: Query<&ChildOf>| {
                let fast = bound_entity(root, identity, is_rig_root, &nodes, &parents);
                let oracle = if identity.model != root.to_bits() || nodes.get(root).is_err() {
                    None
                } else {
                    walk(root, &nodes, &rig)
                        .into_iter()
                        .map(|(e, _)| e)
                        .find(|e| e.to_bits() == identity.node && nodes.get(*e).is_ok())
                };
                assert_eq!(fast, oracle, "bound_entity diverged from walk oracle for root={root:?} identity={identity:?}");
                fast
            })
            .unwrap();
        assert_eq!(actual, expected);
    };

    // Accepts rig root itself, descendant bones, and non-rig descendant; rejects non-rig root itself,
    // wrong-root/ModelView identity, outside subtree, and nodes behind a Transform-less parent.
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: rig_root.to_bits() }, Some(rig_root));
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: leaf_bone.to_bits() }, Some(leaf_bone));
    assert_matches_oracle(&mut world, non_rig_root, false, SceneIdentity { model: non_rig_root.to_bits(), node: non_rig_root.to_bits() }, None);
    assert_matches_oracle(&mut world, non_rig_root, false, SceneIdentity { model: non_rig_root.to_bits(), node: non_rig_child.to_bits() }, Some(non_rig_child));
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: other_root.to_bits(), node: leaf_bone.to_bits() }, None);
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: outside_node.to_bits() }, None);
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: hidden_under_no_transform.to_bits() }, None);
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: u64::MAX }, None);

    // Renaming and reparenting within the same model keeps identity valid.
    world.entity_mut(leaf_bone).insert((Name::new("RenamedLeaf"), RenamedNifNode, ChildOf(rig_root)));
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: leaf_bone.to_bits() }, Some(leaf_bone));

    // Reparenting outside the model subtree rejects the identity.
    world.entity_mut(leaf_bone).insert(ChildOf(other_root));
    assert_matches_oracle(&mut world, rig_root, true, SceneIdentity { model: rig_root.to_bits(), node: leaf_bone.to_bits() }, None);

    // Despawning and reusing the slot with a newer generation (ABA) rejects the stale identity.
    let stale_id = SceneIdentity { model: non_rig_root.to_bits(), node: non_rig_child.to_bits() };
    let reused = world.despawn_no_free(non_rig_child).unwrap();
    world.spawn_at(reused, (Transform::IDENTITY, ChildOf(non_rig_root))).unwrap();
    assert_matches_oracle(&mut world, non_rig_root, false, stale_id, None);
}

#[test]
fn mirror_dirty_gate_skips_untouched_and_republishes_on_every_input_change() {
    const R: u32 = 0x0012_5555;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let branch = app
        .world_mut()
        .spawn((Name::new("Branch"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(root)))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::from_xyz(1.0, 2.0, 3.0), GlobalTransform::IDENTITY, ChildOf(root)))
        .id();

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: initial publish runs one full build.
    app.update();
    assert_eq!(counts(&app), (1, 0));

    // Frame 2: completely untouched -> skips both full rebuild and fast update.
    app.update();
    assert_eq!(counts(&app), (1, 0));

    // Frame 3-4: push a SceneEdit::Translation (bound_held); Frame 3 applies & republishes,
    // Frame 4 is stationary with active bound_held and MUST skip completely.
    let node_id = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId(R), ModelView::Reference, "NodeA")
        .unwrap()
        .info
        .unwrap()
        .identity
        .unwrap();
    let _ = node_id;
    app.world_mut().resource_mut::<CacheTestGame>().0.scene.push_edit(SceneEdit::Translation {
        r: FormId(R),
        node: "NodeA".into(),
        v: [4.0, 5.0, 6.0],
    });
    app.update();
    assert_eq!(counts(&app), (2, 0), "SceneEdit frame triggers rebuild");
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().translation,
        [4.0, 5.0, 6.0]
    );
    app.update();
    assert_eq!(counts(&app), (2, 0), "stationary held ref skips rebuild on subsequent frame");

    // Frame 5: Transform mutation -> uses Tier 2 fast_update (zero full rebuilds) and republishes.
    app.world_mut().get_mut::<Transform>(branch).unwrap().translation = Vec3::new(9.0, 0.0, 0.0);
    app.update();
    assert_eq!(counts(&app), (2, 1));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "Branch").unwrap().translation,
        [9.0, 0.0, 0.0]
    );
    app.update();
    assert_eq!(counts(&app), (2, 1), "untouched after transform update skips again");

    // Frame 6: Visibility (NifHidden) change -> republishes immediately with hidden flag.
    app.world_mut().entity_mut(child).insert(NifHidden);
    app.update();
    assert_eq!(counts(&app), (2, 2));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().flags & 1,
        1
    );

    // Frame 7: Name change -> invalidates Tier 2 and runs full rebuild immediately.
    app.world_mut().entity_mut(child).insert(Name::new("NodeRenamed"));
    app.update();
    assert_eq!(counts(&app), (3, 2));
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeRenamed").is_some());
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").is_none());

    // Frame 8: ChildOf reparent -> invalidates Tier 2 and runs full rebuild with new parent.
    app.world_mut().entity_mut(child).insert(ChildOf(branch));
    app.update();
    assert_eq!(counts(&app), (4, 2));
    let reparented = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId(R), ModelView::Reference, "NodeRenamed")
        .unwrap();
    assert!(reparented.parent.is_some(), "reparented under Branch");

    // Frame 9: AttachedNode change -> invalidates Tier 2 and runs full rebuild with attachment flags/material.
    app.world_mut().entity_mut(child).insert(crate::nif_attachments::AttachedNode {
        source: nvf_assets::model::ModelObject {
            block: 1,
            parent: None,
            name: Some("NodeRenamed".into()),
            local: Transform::IDENTITY,
            flags: 4,
            shape: None,
            rig_node: None,
            material: Some([0.5; 9]),
            alpha: None,
            stencil: None,
        },
        material: Some([0.5; 9]),
        emitter_owner: None,
    });
    app.update();
    assert_eq!(counts(&app), (5, 2));
    let attached = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId(R), ModelView::Reference, "NodeRenamed")
        .unwrap();
    assert_eq!(attached.flags, 5);
    assert_eq!(attached.material, Some([0.5; 9]));
}

#[test]
fn bound_entity_matches_walk_beyond_fast_limit_at_depths_1024_and_1025() {
    let mut world = World::new();
    let root = world.spawn(Transform::IDENTITY).id();
    let mut chain = Vec::with_capacity(1026);
    chain.push(root);
    let mut parent = root;
    for _ in 0..1025 {
        let next = world.spawn((Transform::IDENTITY, ChildOf(parent))).id();
        chain.push(next);
        parent = next;
    }

    let assert_matches_oracle = |world: &mut World, target: Entity, expected: Option<Entity>| {
        let identity = SceneIdentity { model: root.to_bits(), node: target.to_bits() };
        let rig = RigNames { root: Some(root), names: HashMap::new() };
        let actual = world
            .run_system_once(move |nodes: NodeQuery, parents: Query<&ChildOf>| {
                let fast = bound_entity(root, identity, true, &nodes, &parents);
                let oracle = walk(root, &nodes, &rig)
                    .into_iter()
                    .map(|(e, _)| e)
                    .find(|e| e.to_bits() == identity.node && nodes.get(*e).is_ok());
                assert_eq!(fast, oracle, "bound_entity diverged from walk oracle for target={target:?}");
                fast
            })
            .unwrap();
        assert_eq!(actual, expected);
    };

    // Exercises both sides of BOUND_ANCESTOR_FAST_LIMIT (64) and depths 1,024 & 1,025.
    for depth in [BOUND_ANCESTOR_FAST_LIMIT, BOUND_ANCESTOR_FAST_LIMIT + 1, 1024, 1025] {
        assert_matches_oracle(&mut world, chain[depth], Some(chain[depth]));
    }

    // Removing Transform mid-chain breaks walk() reachability and must reject deep descendants.
    world.entity_mut(chain[500]).remove::<Transform>();
    assert_matches_oracle(&mut world, chain[499], Some(chain[499]));
    assert_matches_oracle(&mut world, chain[1024], None);
    assert_matches_oracle(&mut world, chain[1025], None);
}

#[test]
fn mirror_dirty_gate_reapplies_overwritten_hold_handles_release_and_promotes_pending_hold() {
    const R: u32 = 0x0012_5556;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let other_root = app
        .world_mut()
        .spawn((Name::new("OtherRoot"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::from_xyz(1.0, 2.0, 3.0), GlobalTransform::IDENTITY, ChildOf(root)))
        .id();

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: initial publish.
    app.update();
    assert_eq!(counts(&app), (1, 0));

    // Frame 2: establish a bound hold on NodeA.
    app.world_mut().resource_mut::<CacheTestGame>().0.scene.push_edit(SceneEdit::Translation {
        r: FormId(R),
        node: "NodeA".into(),
        v: [4.0, 5.0, 6.0],
    });
    app.update();
    assert_eq!(counts(&app), (2, 0));
    assert_eq!(app.world().get::<Transform>(child).unwrap().translation, Vec3::new(4.0, 5.0, 6.0));
    assert!(app.world().get::<ScriptHeldNode>(child).is_some());
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().translation,
        [4.0, 5.0, 6.0]
    );

    // Frame 3: untouched stationary hold hits Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (2, 0));

    // Frame 4: external animation overwrites held node -> mirror reapplies held transform & republishes.
    app.world_mut().get_mut::<Transform>(child).unwrap().translation = Vec3::new(99.0, 99.0, 99.0);
    app.update();
    assert_eq!(counts(&app), (2, 1));
    assert_eq!(app.world().get::<Transform>(child).unwrap().translation, Vec3::new(4.0, 5.0, 6.0));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().translation,
        [4.0, 5.0, 6.0]
    );

    // Frame 5: untouched again -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (2, 1));

    // Frame 6: release bound hold by reparenting NodeA outside the model subtree.
    app.world_mut().entity_mut(child).insert(ChildOf(other_root));
    app.update();
    assert_eq!(counts(&app), (3, 1));
    assert!(app.world().resource::<CacheTestMemory>().0.bound_held.is_empty());
    assert!(app.world().get::<ScriptHeldNode>(child).is_none());
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").is_none());

    // Frame 7: reparenting back with a new transform must NOT re-apply the released hold.
    app.world_mut().entity_mut(child).insert((ChildOf(root), Transform::from_xyz(11.0, 12.0, 13.0)));
    app.update();
    assert_eq!(counts(&app), (4, 1));
    assert!(app.world().get::<ScriptHeldNode>(child).is_none());
    assert_eq!(app.world().get::<Transform>(child).unwrap().translation, Vec3::new(11.0, 12.0, 13.0));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().translation,
        [11.0, 12.0, 13.0]
    );

    // Frame 8-9: queue a hold for a not-yet-spawned node -> stays in pending_held; next frame skips.
    app.world_mut().resource_mut::<CacheTestGame>().0.scene.push_edit(SceneEdit::Translation {
        r: FormId(R),
        node: "LateNode".into(),
        v: [7.0, 8.0, 9.0],
    });
    app.update();
    assert_eq!(counts(&app), (5, 1));
    assert_eq!(app.world().resource::<CacheTestMemory>().0.pending_held.len(), 1);
    assert!(app.world().resource::<CacheTestMemory>().0.bound_held.is_empty());
    app.update();
    assert_eq!(counts(&app), (5, 1), "waiting pending hold does not force rebuild while untouched");

    // Frame 10: spawn LateNode -> pending hold transitions to bound_held, applies & publishes immediately.
    let late = app
        .world_mut()
        .spawn((Name::new("LateNode"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(root)))
        .id();
    app.update();
    assert_eq!(counts(&app), (6, 1));
    assert!(app.world().resource::<CacheTestMemory>().0.pending_held.is_empty());
    assert_eq!(app.world().resource::<CacheTestMemory>().0.bound_held.len(), 1);
    assert_eq!(app.world().get::<Transform>(late).unwrap().translation, Vec3::new(7.0, 8.0, 9.0));
    assert!(app.world().get::<ScriptHeldNode>(late).is_some());
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "LateNode").unwrap().translation,
        [7.0, 8.0, 9.0]
    );

    // Frame 11: stationary newly-bound hold hits Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (6, 1));

    // Frame 12-13: SceneEdit::Remove releases bound_held immediately and removes node from publication.
    app.world_mut().resource_mut::<CacheTestGame>().0.scene.push_edit(SceneEdit::Remove {
        r: FormId(R),
        node: "LateNode".into(),
    });
    app.update();
    assert_eq!(counts(&app), (7, 1));
    assert!(app.world().resource::<CacheTestMemory>().0.bound_held.is_empty());
    app.update();
    assert_eq!(counts(&app), (8, 1));
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "LateNode").is_none());
}

#[test]
fn mirror_dirty_gate_refreshes_live_nif_material_on_asset_replace_and_remove() {
    const R: u32 = 0x0012_5557;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let make_mat = |spec: [f32; 3], alpha: f32| {
        let mut m = NifMaterial::default();
        m.base.specular_tint = Color::linear_rgb(spec[0], spec[1], spec[2]);
        m.base.base_color = Color::srgba(1.0, 1.0, 1.0, alpha);
        m
    };
    let handle = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(make_mat([0.2, 0.3, 0.4], 0.75));

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let _shape = app
        .world_mut()
        .spawn((Name::new("Shape"), Transform::IDENTITY, GlobalTransform::IDENTITY, MeshMaterial3d(handle.clone()), ChildOf(root)))
        .id();

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };
    let published_mat = |app: &mut App| {
        app.world_mut()
            .resource_mut::<CacheTestGame>()
            .0
            .scene
            .node_for_model(FormId(R), ModelView::Reference, "Shape")
            .unwrap()
            .material
    };

    // Frame 1: initial publish captures live material fallback values.
    app.update();
    assert_eq!(counts(&app), (1, 0));
    let m1 = published_mat(&mut app).expect("live material published");
    assert!((m1[0] - 0.2).abs() < 1e-4 && (m1[7] - 0.75).abs() < 1e-4);

    // Frame 2: untouched -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (1, 0));

    // Frame 3: replace asset in Assets<NifMaterial> -> Tier 2 refreshes live material.
    app.world_mut()
        .resource_mut::<Assets<NifMaterial>>()
        .insert(&handle, make_mat([0.8, 0.6, 0.1], 0.4))
        .unwrap();
    app.update();
    assert_eq!(counts(&app), (1, 1));
    let m2 = published_mat(&mut app).expect("replaced live material published");
    assert!((m2[0] - 0.8).abs() < 1e-4 && (m2[1] - 0.6).abs() < 1e-4 && (m2[7] - 0.4).abs() < 1e-4);

    // Frame 4: untouched -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (1, 1));

    // Frame 5: remove handle from Assets<NifMaterial> -> Tier 2 clears published material.
    app.world_mut().resource_mut::<Assets<NifMaterial>>().remove(&handle);
    app.update();
    assert_eq!(counts(&app), (1, 2));
    assert_eq!(published_mat(&mut app), None);

    // Frame 6: re-insert handle -> Tier 2 restores live material.
    app.world_mut()
        .resource_mut::<Assets<NifMaterial>>()
        .insert(&handle, make_mat([0.5, 0.25, 0.75], 0.9))
        .unwrap();
    app.update();
    assert_eq!(counts(&app), (1, 3));
    let m3 = published_mat(&mut app).expect("restored live material published");
    assert!((m3[0] - 0.5).abs() < 1e-4 && (m3[7] - 0.9).abs() < 1e-4);

    // Frame 7: remove Assets<NifMaterial> resource -> full rebuild clears live material.
    app.world_mut().remove_resource::<Assets<NifMaterial>>();
    app.update();
    assert_eq!(counts(&app), (2, 3));
    assert_eq!(published_mat(&mut app), None);
}

#[test]
fn mirror_dirty_gate_hits_tier1_for_unchanged_player_rig_and_invalidates_on_node_remap() {
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId::PLAYER_REF);

    let third_root = app.world_mut().spawn((Transform::IDENTITY, GlobalTransform::IDENTITY)).id();
    let third_bone_a = app.world_mut().spawn((Transform::from_xyz(30.0, 0.0, 0.0), GlobalTransform::IDENTITY, ChildOf(third_root))).id();
    let third_bone_b = app.world_mut().spawn((Transform::from_xyz(77.0, 0.0, 0.0), GlobalTransform::IDENTITY, ChildOf(third_root))).id();
    let first_root = app.world_mut().spawn((Transform::IDENTITY, GlobalTransform::IDENTITY)).id();
    let first_bone = app.world_mut().spawn((Transform::from_xyz(10.0, 0.0, 0.0), GlobalTransform::IDENTITY, ChildOf(first_root))).id();

    let third_skel = std::sync::Arc::new(nvf_assets::actor::PreparedSkeleton {
        names: vec![Some("ThirdRoot".into()), Some("SharedBone".into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::from_xyz(30.0, 0.0, 0.0)],
        ..Default::default()
    });
    let first_skel = std::sync::Arc::new(nvf_assets::actor::PreparedSkeleton {
        names: vec![Some("FirstRoot".into()), Some("SharedBone".into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::from_xyz(10.0, 0.0, 0.0)],
        ..Default::default()
    });
    let third_rig = (
        third_root,
        ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: FormId::PLAYER_BASE.0,
            body: FormId::PLAYER_BASE.0,
            skeleton: "third.nif".into(),
            skel: third_skel,
            nodes: vec![third_root, third_bone_a],
            base_scale: 1.0,
        },
    );
    let first_rig = (
        first_root,
        ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: FormId::PLAYER_BASE.0,
            body: FormId::PLAYER_BASE.0,
            skeleton: "first.nif".into(),
            skel: first_skel,
            nodes: vec![first_root, first_bone],
            base_scale: 1.0,
        },
    );

    app.insert_resource(crate::player_body::PlayerBody::synthetic_script_models(third_rig, Some(first_rig.clone())))
        .insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: initial publish builds both third- and first-person player rigs.
    app.update();
    assert_eq!(counts(&app), (2, 0));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, "SharedBone").unwrap().translation,
        [30.0, 0.0, 0.0]
    );
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId::PLAYER_REF, ModelView::FirstPerson, "SharedBone").unwrap().translation,
        [10.0, 0.0, 0.0]
    );

    // Frames 2-3: unchanged player rigs hit Tier 1 repeatedly with zero rebuilds.
    app.update();
    assert_eq!(counts(&app), (2, 0));
    app.update();
    assert_eq!(counts(&app), (2, 0));

    // Frame 4: mutate third-person animator.nodes[1] in place (same Vec ptr/len and Arc<PreparedSkeleton>,
    // zero ECS Children/Transform changes) -> ThirdPerson must invalidate & rebuild while FirstPerson skips.
    app.world_mut().resource_mut::<crate::player_body::PlayerBody>().set_test_rig_node(false, 1, third_bone_b);
    app.update();
    assert_eq!(counts(&app), (3, 0));
    let remapped = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, "SharedBone")
        .unwrap();
    assert_eq!(remapped.translation, [77.0, 0.0, 0.0]);
    assert_eq!(remapped.info.unwrap().identity.unwrap().node, third_bone_b.to_bits());

    // Frame 5: untouched again -> both views hit Tier 1.
    app.update();
    assert_eq!(counts(&app), (3, 0));

    // Frame 6: replace third-person skeleton Arc with a renamed bone on the same root/nodes -> must rebuild.
    let renamed_skel = std::sync::Arc::new(nvf_assets::actor::PreparedSkeleton {
        names: vec![Some("ThirdRoot".into()), Some("RenamedBone".into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::from_xyz(77.0, 0.0, 0.0)],
        ..Default::default()
    });
    let replaced_third = (
        third_root,
        ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: FormId::PLAYER_BASE.0,
            body: FormId::PLAYER_BASE.0,
            skeleton: "third.nif".into(),
            skel: renamed_skel,
            nodes: vec![third_root, third_bone_b],
            base_scale: 1.0,
        },
    );
    app.insert_resource(crate::player_body::PlayerBody::synthetic_script_models(replaced_third, Some(first_rig)));
    app.update();
    assert_eq!(counts(&app), (4, 0));
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, "SharedBone").is_none());
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, "RenamedBone").unwrap().translation,
        [77.0, 0.0, 0.0]
    );
}

#[test]
fn mirror_dirty_gate_invalidates_tier1_on_same_root_modl_replacement() {
    const R: u32 = 0x0012_5558;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));
    fnv_extender::nvse::call(
        &mut game,
        &fnv_game::game::RunCtx::default(),
        "setmodelpath",
        Some(FormId(R)),
        &[fnv_script::vm::XVal::Str("model-a.nif".into())],
    )
    .unwrap()
    .unwrap();

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let _child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(root)))
        .id();

    let mut memory = Memory::default();
    memory.tables.insert("model-a.nif".into(), [("NodeA".into(), [0.25; 9])].into());
    memory.props.insert("model-a.nif".into(), [("NodeA".into(), (Some([4845.0, 128.0]), Some([19840.0, 7.0, 255.0])))].into());
    memory.tables.insert("model-b.nif".into(), [("NodeA".into(), [0.75; 9])].into());
    memory.props.insert("model-b.nif".into(), [("NodeA".into(), (Some([4333.0, 64.0]), Some([12345.0, 3.0, 127.0])))].into());

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory(memory))
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: initial publish uses model-a.nif tables.
    app.update();
    assert_eq!(counts(&app), (1, 0));
    let n1 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(n1.material, Some([0.25; 9]));
    let i1 = n1.info.unwrap();
    assert_eq!(i1.alpha, Some([4845.0, 128.0]));
    assert_eq!(i1.stencil, Some([19840.0, 7.0, 255.0]));

    // Frame 2: untouched -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (1, 0));

    // Frame 3: swap MODL path on the exact same root/components/transforms -> must NOT hit Tier 1.
    fnv_extender::nvse::call(
        &mut app.world_mut().resource_mut::<CacheTestGame>().0,
        &fnv_game::game::RunCtx::default(),
        "setmodelpath",
        Some(FormId(R)),
        &[fnv_script::vm::XVal::Str("model-b.nif".into())],
    )
    .unwrap()
    .unwrap();
    app.update();
    assert_eq!(counts(&app), (2, 0));
    let n2 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(n2.material, Some([0.75; 9]));
    let i2 = n2.info.unwrap();
    assert_eq!(i2.alpha, Some([4333.0, 64.0]));
    assert_eq!(i2.stencil, Some([12345.0, 3.0, 127.0]));

    // Frame 4: untouched again -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (2, 0));
}

#[test]
fn mirror_dirty_gate_evicts_cache_on_skipped_frame_and_rebuilds_after_mutations() {
    const R: u32 = 0x0012_5559;
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>();
    app.init_resource::<Assets<Mesh>>();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::IDENTITY, GlobalTransform::IDENTITY, NifHidden, ChildOf(root)))
        .id();

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory::default())
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: initial hierarchical publish with NifHidden set on NodeA.
    app.update();
    assert_eq!(counts(&app), (1, 0));
    assert!(app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)));
    let n1 = app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap();
    assert_eq!(n1.flags & 1, 1);

    // Frame 2: R leaves the watched set for a frame while root still has Transform; mutate Name
    // and remove NifHidden during the skipped interval so ECS Changed/Removed events are consumed.
    let saved_scene = std::mem::take(&mut app.world_mut().resource_mut::<CacheTestGame>().0.scene);
    app.world_mut().entity_mut(child).remove::<NifHidden>();
    app.world_mut().entity_mut(child).insert(Name::new("RenamedWhileSkipped"));
    app.update();
    assert_eq!(counts(&app), (1, 0));
    assert!(
        !app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)),
        "skipped frame must evict unexamined hierarchical cache entry"
    );

    // Frame 3: re-enter watched set with the same root (even while SceneMirror still holds Frame 1's tree).
    app.world_mut().resource_mut::<CacheTestGame>().0.scene = saved_scene;
    app.update();
    assert_eq!(counts(&app), (2, 0));
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").is_none());
    let n3 = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId(R), ModelView::Reference, "RenamedWhileSkipped")
        .expect("rebuilt with renamed node");
    assert_eq!(n3.flags & 1, 0, "NifHidden removal during skipped frame must be reflected");

    // Frame 4: untouched again -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (2, 0));
}

#[test]
fn mirror_dirty_gate_evicts_hierarchical_cache_on_flat_path_and_rebuilds_on_reentry() {
    const R: u32 = 0x0012_555A;
    let (mut app, _authored_files) = crate::outfits::tests::asset_fixture();

    let forms = Box::leak(Box::<fnv_sim::FormStore>::default());
    let refs = Box::leak(Box::<fnv_sim::RefTable>::default());
    let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
    game.scene.watch(FormId(R));

    let root = app
        .world_mut()
        .spawn((RefVisual(R), Name::new("Root"), Transform::IDENTITY, GlobalTransform::IDENTITY))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("NodeA"), Transform::IDENTITY, GlobalTransform::IDENTITY, NifHidden, ChildOf(root)))
        .id();

    let mut memory = Memory::default();
    memory.files.insert(
        "authored-flat.nif".into(),
        vec![FileNode { name: "FlatShape".into(), parent: None, translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 }],
    );
    memory.tables.insert("authored-flat.nif".into(), [("FlatShape".into(), [0.5; 9])].into());

    app.insert_resource(CacheTestGame(game))
        .insert_resource(CacheTestMemory(memory))
        .add_systems(Update, produce_with_cache);

    let counts = |app: &App| {
        let mem = &app.world().resource::<CacheTestMemory>().0;
        (mem.full_rebuilds, mem.fast_updates)
    };

    // Frame 1: hierarchical publish caches (R, Reference) with NodeA hidden.
    app.update();
    assert_eq!(counts(&app), (1, 0));
    assert!(app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)));
    assert_eq!(
        app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").unwrap().flags & 1,
        1
    );

    // Frame 2: ref takes the flat-model path while NifHidden is removed and NodeA is renamed.
    app.world_mut().entity_mut(root).insert((
        nvf_play::dropped::DroppedRoot(R),
        nvf_play::dropped::DroppedModel("authored-flat.nif".into()),
    ));
    app.world_mut().entity_mut(child).remove::<NifHidden>();
    app.world_mut().entity_mut(child).insert(Name::new("RenamedWhileFlat"));
    app.update();
    assert_eq!(counts(&app), (1, 0));
    assert!(
        !app.world().resource::<CacheTestMemory>().0.published_models.contains_key(&(R, ModelView::Reference)),
        "flat-model path must evict cached hierarchical model"
    );
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "FlatShape").is_some());

    // Frame 3: return to hierarchical path with the exact same root after ECS events were drained.
    app.world_mut().entity_mut(root).remove::<(nvf_play::dropped::DroppedRoot, nvf_play::dropped::DroppedModel)>();
    app.update();
    assert_eq!(counts(&app), (2, 0));
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "FlatShape").is_none());
    assert!(app.world_mut().resource_mut::<CacheTestGame>().0.scene.node_for_model(FormId(R), ModelView::Reference, "NodeA").is_none());
    let n3 = app
        .world_mut()
        .resource_mut::<CacheTestGame>()
        .0
        .scene
        .node_for_model(FormId(R), ModelView::Reference, "RenamedWhileFlat")
        .expect("rebuilt hierarchical tree after flat re-entry");
    assert_eq!(n3.flags & 1, 0, "NifHidden removal during flat interval must be reflected");

    // Frame 4: untouched again -> Tier 1 skip.
    app.update();
    assert_eq!(counts(&app), (2, 0));
}
