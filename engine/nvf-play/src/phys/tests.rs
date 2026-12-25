//! Streaming through the loader, over cells made up in memory (no game data): the world
//! must come out the same whatever order the loader finishes cells in, the same as
//! loading every cell on the main thread, and the same on every run.

use fnv_extender::traits::*;
use super::*;
use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::{CharacterInput, PreparedRef, PreparedTerrain, RefPose};
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use fnv_world::land::SIDE;
use fnv_world::WorldIndex;
use prepare::{Entry, RefShapes};

mod travel;

fn sim() -> SimState {
    let forms: &'static FormStore = Box::leak(Box::default());
    let refs: &'static RefTable = Box::leak(Box::default());
    SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
}

fn play_data() -> PlayData {
    let lo: &'static fnv_esm::LoadOrder<'static> = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).expect("empty load order")));
    let schema: &'static fnv_esm::Schema = Box::leak(Box::default());
    let index: &'static WorldIndex = Box::leak(Box::default());
    PlayData { lo, schema, index, world: 0x3C, interior: None, eye: [0.0; 3], heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false }
}

fn object(half: f32, motion: Motion) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion,
        layer: fnv_phys::layers::STATIC,
        mass: 20.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: [half; 3] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    }
}

/// A made-up exterior cell: gently sloping terrain, a row of static boxes and a dynamic
/// crate dropped from above (so that stepping depends on when and in what order bodies
/// arrived), with FormIDs derived from the grid square.
fn fake_cell(job: &Job) -> Prepared {
    let PhysCell::Exterior(gx, gy) = job.cell else { panic!("exterior cells only") };
    let params = PhysParams::default();
    let (x0, y0) = (gx as f32 * CELL_SIZE, gy as f32 * CELL_SIZE);
    // A plane rising to the north-east, continuous across cells.
    let heights: Vec<f32> =
        (0..SIDE * SIDE).map(|i| 0.01 * (x0 + (i % SIDE) as f32 * 128.0) + 0.005 * (y0 + (i / SIDE) as f32 * 128.0)).collect();
    let base = 0x0100_0000 + (((gx + 100) as u32) << 12) + (((gy + 100) as u32) << 4);
    let mut refs = Vec::new();
    for i in 0..6u32 {
        let dynamic = i == 5;
        let position = [x0 + 300.0 + i as f32 * 600.0, y0 + 1500.0 + (i % 2) as f32 * 900.0, if dynamic { 400.0 } else { 60.0 }];
        let pl = Placement {
            form_id: base + i,
            sig: *b"REFR",
            flags: 0,
            base: None,
            position,
            rotation: [0.0, 0.0, i as f32 * 0.4],
            scale: 1.0,
            enable_parent: None,
            open_by_default: false,
            teleport: false,
            emittance: None,
            imposter: false,
            primitive: false,
        };
        // As `prepare::cell` does: at the simulation's pose when it holds another.
        let pose = job.pose_of(pl.form_id);
        let pl = prepare::at_pose(pl, pose);
        let obj = object(if dynamic { 15.0 } else { 50.0 }, if dynamic { Motion::Dynamic } else { Motion::Static });
        let prepared = PreparedRef::new(&params, &RefPose::from_placement(&pl), &[obj]);
        let dynamic_local = dynamic.then_some(Iso::IDENTITY);
        // As `prepare::reference` does: built from its destruction model when it has one.
        let model = job.model_of(pl.form_id).map(str::to_string);
        refs.push(Entry { form_id: pl.form_id, placement: Some(pl), shapes: Some(RefShapes { tallies: vec!["fake"], water: Vec::new(), prepared: Some(prepared), dynamic_local, door: None, animated: None, drawn: None, model }) });
    }
    // A pond: a reference with only a water volume (placed water, physics.md §6.6).
    let pond = Placement {
        form_id: base + 6,
        sig: *b"REFR",
        flags: 0,
        base: None,
        position: [x0 + 2000.0, y0 + 3500.0, 0.0],
        rotation: [0.0; 3],
        scale: 1.0,
        enable_parent: None,
        open_by_default: false,
        teleport: false,
        emittance: None,
        imposter: false,
        primitive: false,
    };
    let water = vec![CollisionObject { layer: fnv_phys::layers::WATER, ..object(100.0, Motion::Static) }];
    refs.push(Entry { form_id: pond.form_id, placement: Some(pond), shapes: Some(RefShapes { tallies: vec!["water_volume"], water, prepared: None, dynamic_local: None, door: None, animated: None, drawn: None, model: None }) });
    let terrain = Some(PreparedTerrain::new(&params, (gx, gy), &heights));
    Prepared { cell: job.cell, surface: Some(fnv_world::land_surface::Surface::stored(&heights)), terrain, refs, times: LoadTimes::default() }
}

/// [`fake_cell`] with its second box keyframed (as a swing trap's held bodies).
fn fake_cell_keyframed(job: &Job) -> Prepared {
    let mut c = fake_cell(job);
    let e = &mut c.refs[1];
    let pl = e.placement.as_ref().expect("placed");
    let prepared = PreparedRef::new(&PhysParams::default(), &RefPose::from_placement(pl), &[object(50.0, Motion::Keyframed)]);
    e.shapes.as_mut().expect("shapes").prepared = Some(prepared);
    c
}

fn state(manual: bool) -> PhysState {
    let loader = if manual { loader::Loader::manual() } else { loader::Loader::default() };
    PhysState { fake: Some(fake_cell), loader, ..Default::default() }
}

fn centre(gx: i32, gy: i32) -> [f32; 3] {
    [(gx as f32 + 0.5) * CELL_SIZE, (gy as f32 + 0.5) * CELL_SIZE, 50.0]
}

/// Bit-identical worlds: every body's state in handle order, and what is loaded.
fn fingerprint(p: &PhysState) -> (u64, Vec<PhysCell>, fnv_phys::Stats) {
    (p.world.state_digest(), p.cells.keys().copied().collect(), p.world.stats())
}

/// FormID of made-up reference `i` of cell (`gx`, `gy`) ([`fake_cell`]).
fn fake_ref(gx: i32, gy: i32, i: u32) -> u32 {
    0x0100_0000 + (((gx + 100) as u32) << 12) + (((gy + 100) as u32) << 4) + i
}

const ENABLE_PARENT: u32 = 0x0200_0000;

/// How [`parented_cell`] sets up made-up reference `i`: (header flags, its enable parent
/// and opposite flag). Reference 4 is flagged too, but the simulation's table leaves it out.
fn parented(i: u32) -> (u32, Option<(u32, bool)>) {
    use fnv_world::placed::ref_flags::{DELETED, INITIALLY_DISABLED};
    match i {
        0 => (INITIALLY_DISABLED, Some((ENABLE_PARENT, false))),
        1 => (INITIALLY_DISABLED, Some((ENABLE_PARENT, true))),
        2 | 4 => (INITIALLY_DISABLED, None),
        3 => (0, Some((ENABLE_PARENT, false))),
        _ => (DELETED, Some((ENABLE_PARENT, false))),
    }
}

/// [`fake_cell`] with its first six references as [`parented`] says.
fn parented_cell(job: &Job) -> Prepared {
    let mut c = fake_cell(job);
    for (i, e) in c.refs.iter_mut().take(6).enumerate() {
        let pl = e.placement.as_mut().expect("placed");
        (pl.flags, pl.enable_parent) = parented(i as u32);
    }
    c
}

/// The simulation's side of [`parented_cell`]: the parent and the references it holds.
fn parented_sim() -> SimState {
    use fnv_sim::refs::{EnableParent, PlacedRef};
    let child = |i: u32| {
        let (flags, parent) = parented(i);
        let enable_parent = parent.map(|(p, opposite)| EnableParent { reference: FormId(p), opposite, pop_in: false });
        PlacedRef { flags, enable_parent, ..crate::sim::placed_ref(fake_ref(0, 0, i)) }
    };
    SimState::over_placed([crate::sim::placed_ref(ENABLE_PARENT), child(0), child(1), child(2), child(3), child(5)])
}

/// Issue #1620: a reference with an enable parent follows the parent, whatever its own
/// Initially Disabled flag, and no state is made for it to find that out (the reflector
/// rows at HELIOS One were drawn but had no collision until a console read made state).
#[test]
fn an_enable_parents_children_collide_by_the_parents_state() {
    let d = play_data();
    let mut sim = parented_sim();
    let mut p = PhysState { fake: Some(parented_cell), loader: loader::Loader::manual(), ..Default::default() };
    let cell = PhysCell::Exterior(0, 0);
    let (child, opposite, alone, plain, not_simulated, deleted) = (fake_ref(0, 0, 0), fake_ref(0, 0, 1), fake_ref(0, 0, 2), fake_ref(0, 0, 3), fake_ref(0, 0, 4), fake_ref(0, 0, 5));
    let untouched = |sim: &SimState| [child, opposite, alone, plain, not_simulated, deleted].iter().all(|&r| sim.world.peek(FormId(r)).is_none());

    // The parent is enabled.
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, cell);
    assert!(p.has_collision(child), "flagged: follows its parent");
    assert!(!p.has_collision(opposite), "flagged, opposite of its parent");
    assert!(!p.has_collision(alone), "flagged, no parent: its own flag");
    assert!(p.has_collision(plain));
    assert!(!p.has_collision(not_simulated), "flagged, not in the simulation's table: its own flag");
    assert!(!p.has_collision(deleted));
    assert!(untouched(&sim), "asking makes no state");

    // Disabled while the cell is away: the other way round when it comes back.
    p.unload(cell);
    sim.world.set_enabled(FormId(ENABLE_PARENT), false).unwrap();
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, cell);
    assert!(!p.has_collision(child));
    assert!(p.has_collision(opposite));
    assert!(!p.has_collision(alone));
    assert!(!p.has_collision(plain));
    assert!(!p.has_collision(not_simulated));
    assert!(!p.has_collision(deleted));
    assert!(untouched(&sim));

    // Enabled again while it is away.
    p.unload(cell);
    sim.world.set_enabled(FormId(ENABLE_PARENT), true).unwrap();
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, cell);
    assert!(p.has_collision(child));
    assert!(!p.has_collision(opposite));
    assert!(untouched(&sim));
}

/// A save of [`parented_sim`]'s world with its enable parent enabled as `enabled`. The
/// parent has state of its own in the save (set off and back for `true`); its children
/// have none.
fn parented_save(rt: &mut crate::script::Runtime, enabled: bool) -> fnv_game::game::GameSnapshot {
    let mut played = parented_sim();
    played.world.set_enabled(FormId(ENABLE_PARENT), false).unwrap();
    if enabled {
        played.world.set_enabled(FormId(ENABLE_PARENT), true).unwrap();
    }
    let save = crate::script::with_world(rt, &mut played, |rt| rt.game.snapshot());
    for i in [0, 1, 3] {
        assert!(!save.sim.refs.contains_key(&FormId(fake_ref(0, 0, i))), "child {i} has no state of its own");
    }
    assert!(save.sim.refs.contains_key(&FormId(ENABLE_PARENT)));
    save
}

/// Issue #7225: a load builds the cell's collision before the save is put back, as the
/// plugins place the world; after the restore the children of an enable parent the save
/// changed collide by the parent's saved state, though only the parent has state in it
/// (Point Lookout's bookcase, hidden through its parent, kept blocking a doorway).
#[test]
fn after_a_load_an_enable_parents_children_collide_by_its_saved_state() {
    let d = play_data();
    let (child, opposite, alone, plain) = (fake_ref(0, 0, 0), fake_ref(0, 0, 1), fake_ref(0, 0, 2), fake_ref(0, 0, 3));
    let cell = PhysCell::Exterior(0, 0);
    let load = |sim: &mut SimState, save: fnv_game::game::GameSnapshot| {
        let mut rt = crate::script::ScriptState::over_no_plugins().rt.unwrap();
        rt.index_enable_children(sim.refs);
        // The cell as the plugins place it, before the save goes back.
        let mut p = PhysState { fake: Some(parented_cell), loader: loader::Loader::manual(), ..Default::default() };
        p.load(&LoadCtx { d: &d, sim, data: None }, cell);
        let before = [child, opposite, plain].map(|r| p.has_collision(r));
        let changed = rt.restore_save(sim, save).unwrap();
        // What `crate::script` sends as `RefChanged::restored`, and `ref_changed` does.
        for r in &changed {
            p.sync_ref(&LoadCtx { d: &d, sim, data: None }, r.0);
        }
        (before, changed, p)
    };

    // The parent enabled in the plugins, disabled in the save.
    let mut sim = parented_sim();
    let mut rt = crate::script::ScriptState::over_no_plugins().rt.unwrap();
    let save = parented_save(&mut rt, false);
    let (before, changed, p) = load(&mut sim, save);
    assert_eq!(before, [true, false, true], "built by the plugins' state");
    for r in [child, opposite, plain] {
        assert!(changed.contains(&FormId(r)), "{r:08X} is named for the redraw and the collision");
    }
    assert!(!changed.contains(&FormId(alone)), "no parent, no state: not named");
    assert!(!p.has_collision(child), "hidden through its parent: no collision");
    assert!(p.has_collision(opposite), "shown through its parent: solid");
    assert!(!p.has_collision(plain));
    assert!(!p.has_collision(alone));

    // The other way round: the parent disabled where the cell was built, enabled in the save.
    let mut sim = parented_sim();
    sim.world.set_enabled(FormId(ENABLE_PARENT), false).unwrap();
    let save = parented_save(&mut rt, true);
    let (before, _, p) = load(&mut sim, save);
    assert_eq!(before, [false, true, false]);
    assert!(p.has_collision(child), "shown through its parent: solid");
    assert!(!p.has_collision(opposite));
    assert!(p.has_collision(plain));
    assert!(!p.has_collision(alone));
}

/// How [`nested_cell`] sets up made-up reference `i`: its enable parent and opposite
/// flag. Two levels under [`ENABLE_PARENT`]: 0 and 1 (opposite) follow it, 2 and 5
/// (opposite) follow 0, 3 follows 1; 4 has no parent.
fn nested(i: u32) -> Option<(u32, bool)> {
    match i {
        0 => Some((ENABLE_PARENT, false)),
        1 => Some((ENABLE_PARENT, true)),
        2 => Some((fake_ref(0, 0, 0), false)),
        3 => Some((fake_ref(0, 0, 1), false)),
        5 => Some((fake_ref(0, 0, 0), true)),
        _ => None,
    }
}

/// [`fake_cell`] with its six references parented as [`nested`] says.
fn nested_cell(job: &Job) -> Prepared {
    let mut c = fake_cell(job);
    for (i, e) in c.refs.iter_mut().take(6).enumerate() {
        e.placement.as_mut().expect("placed").enable_parent = nested(i as u32);
    }
    c
}

/// The simulation's side of [`nested_cell`].
fn nested_sim() -> SimState {
    use fnv_sim::refs::{EnableParent, PlacedRef};
    let child = |i: u32| {
        let enable_parent = nested(i).map(|(p, opposite)| EnableParent { reference: FormId(p), opposite, pop_in: false });
        PlacedRef { enable_parent, ..crate::sim::placed_ref(fake_ref(0, 0, i)) }
    };
    SimState::over_placed(std::iter::once(crate::sim::placed_ref(ENABLE_PARENT)).chain((0..6).map(child)))
}

/// Issue #8300: while its cell is loaded, a script's Disable or Enable of an enable
/// parent names every reference under it, at every level, and each one's collision goes
/// or comes by its state then: the children set opposite the other way, a child of a
/// child with it, the references without a parent not at all (Point Lookout's Calvert
/// Mansion, whose marker the blast's script disables with the player in front of it).
#[test]
fn a_script_switching_an_enable_parent_switches_its_childrens_collision_at_every_level() {
    let d = play_data();
    let mut sim = nested_sim();
    let mut rt = crate::script::ScriptState::over_no_plugins().rt.unwrap();
    rt.index_enable_children(sim.refs);
    let mut p = PhysState { fake: Some(nested_cell), loader: loader::Loader::manual(), ..Default::default() };
    let cell = PhysCell::Exterior(0, 0);
    let refs: [u32; 6] = std::array::from_fn(|i| fake_ref(0, 0, i as u32));
    let solid = |p: &PhysState| refs.map(|r| p.has_collision(r));
    // What `crate::script` sends as `RefChanged` after the script ran, and `ref_changed` does.
    let run = |rt: &mut crate::script::Runtime, sim: &mut SimState, p: &mut PhysState, on: u32, source: &str| {
        let named = rt.changed_by_script(sim, d.index, FormId(on), source);
        for r in &named {
            p.sync_ref(&LoadCtx { d: &d, sim, data: None }, r.0);
        }
        named
    };

    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, cell);
    let as_placed = [true, false, true, false, true, false];
    assert_eq!(solid(&p), as_placed, "the parent enabled, as the plugins place it");

    let named = run(&mut rt, &mut sim, &mut p, ENABLE_PARENT, "Disable\n");
    for i in [0, 1, 2, 3, 5] {
        assert!(named.contains(&FormId(refs[i])), "reference {i} is under the parent: named");
    }
    assert!(named.contains(&FormId(ENABLE_PARENT)));
    assert!(!named.contains(&FormId(refs[4])), "no parent: not named");
    assert_eq!(solid(&p), [false, true, false, true, true, true], "the parent disabled: each one the other way, the one without a parent as it was");

    // A plain Disable of a reference that has an enable parent does nothing.
    assert!(run(&mut rt, &mut sim, &mut p, refs[1], "Disable\n").is_empty());
    assert_eq!(solid(&p), [false, true, false, true, true, true]);

    let named = run(&mut rt, &mut sim, &mut p, ENABLE_PARENT, "Enable\n");
    for i in [0, 1, 2, 3, 5] {
        assert!(named.contains(&FormId(refs[i])), "reference {i} is named again");
    }
    assert_eq!(solid(&p), as_placed, "the parent enabled again: as placed");

    // A cell loaded after the switch is built by the state then.
    run(&mut rt, &mut sim, &mut p, ENABLE_PARENT, "Disable 0\n");
    p.unload(cell);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, cell);
    assert_eq!(solid(&p), [false, true, false, true, true, true]);
}

#[test]
fn a_destroyed_reference_collides_as_its_destruction_model_and_back() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = state(true);
    p.load(&ctx, PhysCell::Exterior(0, 0));
    let (car, other) = (fake_ref(0, 0, 1), fake_ref(0, 0, 2));
    let hulk = "Vehicles\\CarHulk01.NIF".to_string();
    assert_eq!(p.built_model(car), None);
    // The stage that names a model: built again from it, the others left alone.
    let built = p.refs_built;
    p.set_destruction_models(&ctx, HashMap::from([(car, hulk.clone())]));
    assert_eq!(p.built_model(car), Some(hulk.as_str()));
    assert!(p.has_collision(car));
    assert_eq!(p.built_model(other), None);
    assert_eq!(p.refs_built, built + 1, "only the destroyed reference is built again");
    // Nothing changed: nothing built.
    p.set_destruction_models(&ctx, HashMap::from([(car, hulk.clone())]));
    assert_eq!(p.refs_built, built + 1);
    // ClearDestruction: the base model's collision again.
    p.set_destruction_models(&ctx, HashMap::new());
    assert_eq!(p.built_model(car), None);
    assert!(p.has_collision(car));
    assert_eq!(p.refs_built, built + 2);
    // A reference whose cell is not loaded gets nothing now, and its model when the
    // cell loads.
    let far = fake_ref(5, 5, 1);
    p.set_destruction_models(&ctx, HashMap::from([(far, hulk.clone())]));
    assert_eq!(p.built_model(far), None);
    assert!(!p.has_collision(far));
    p.load(&ctx, PhysCell::Exterior(5, 5));
    assert_eq!(p.built_model(far), Some(hulk.as_str()));
    // Its cell unloaded: forgotten with it.
    p.unload(PhysCell::Exterior(5, 5));
    assert_eq!(p.built_model(far), None);
}

#[test]
fn a_job_knows_its_references_destruction_models() {
    let job = Job { cell: PhysCell::Exterior(0, 0), refs: vec![1, 5, 9], land: None, lands: Default::default(), surface: fnv_world::land_surface::SurfaceSpec::Stored, poses: Vec::new(), scales: Vec::new(), models: vec![(5, "a.nif".into()), (9, "b.nif".into())] };
    assert_eq!(job.model_of(5), Some("a.nif"));
    assert_eq!(job.model_of(9), Some("b.nif"));
    assert_eq!(job.model_of(1), None);
}

#[test]
fn cells_go_in_in_request_order_whatever_order_they_finish() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let run = |reverse: bool| {
        let mut p = state(true);
        p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
        // The cell underfoot went in at once; its eight neighbours wait for the loader.
        assert_eq!(p.cells.keys().copied().collect::<Vec<_>>(), vec![PhysCell::Exterior(0, 0)]);
        assert_eq!(p.loader.pending().count(), 8);
        p.loader.run_manual(reverse);
        for _ in 0..8 {
            p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
        }
        assert_eq!(p.cells.len(), 9);
        for _ in 0..30 {
            p.world.step();
        }
        fingerprint(&p)
    };
    let forward = run(false);
    assert_eq!(run(true), forward);
    // The same as loading every cell on the main thread, nearest first.
    let mut sync = state(true);
    for (x, y) in cells::wanted((0, 0)) {
        sync.load(&ctx, PhysCell::Exterior(x, y));
    }
    for _ in 0..30 {
        sync.world.step();
    }
    assert_eq!(fingerprint(&sync), forward);
    // The check can fail: in another order the same cells give another world.
    let mut other = state(true);
    for (x, y) in cells::wanted((0, 0)).into_iter().rev() {
        other.load(&ctx, PhysCell::Exterior(x, y));
    }
    for _ in 0..30 {
        other.world.step();
    }
    assert_ne!(fingerprint(&other), forward);
}

/// Walk east across three cells, streaming as the game does and waiting for the loader
/// thread each frame.
fn walk() -> ((u64, Vec<PhysCell>, fnv_phys::Stats), [f32; 3]) {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = state(false);
    let start = centre(0, 0);
    p.stream(&ctx, start, CELLS_PER_FRAME);
    p.finish_loading(&ctx);
    p.place_player(start, 200.0, 1000.0).expect("ground under the start");
    for _ in 0..900 {
        let feet = p.player.as_ref().unwrap().feet;
        p.stream(&ctx, feet, CELLS_PER_FRAME);
        p.finish_loading(&ctx);
        assert!(p.ready_at(feet));
        let c = p.player.as_mut().unwrap();
        p.world.move_character(c, CharacterInput { velocity: [700.0, 0.0], ..Default::default() });
        p.world.step();
    }
    let feet = p.player.as_ref().unwrap().feet;
    assert!(feet[0] > 2.0 * CELL_SIZE, "walked into the third cell: {feet:?}");
    assert_eq!(p.stats.loaded_inline, 0);
    (fingerprint(&p), feet)
}

#[test]
fn two_runs_are_identical() {
    let a = walk();
    let b = walk();
    assert_eq!(a.0, b.0);
    assert_eq!(a.1.map(f32::to_bits), b.1.map(f32::to_bits));
}

#[test]
fn the_cell_underfoot_never_waits_for_the_loader() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    // A loader that never finishes anything.
    let mut p = state(true);
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    p.place_player(centre(0, 0), 200.0, 1000.0).expect("ground");
    assert_eq!(p.stats.loaded_inline, 0, "the start is not a hitch");
    // The player steps into the next cell before the loader delivered it.
    let next = centre(1, 0);
    assert!(!p.ready_at(next));
    p.stream(&ctx, next, CELLS_PER_FRAME);
    assert!(p.ready_at(next));
    assert_eq!(p.stats.loaded_inline, 1);
    // Its request was dropped: the loader's late result is not inserted twice.
    assert!(!p.loader.pending().any(|c| c == PhysCell::Exterior(1, 0)));
    p.loader.run_manual(false);
    let bodies = p.world.stats().refs;
    for _ in 0..20 {
        p.stream(&ctx, next, CELLS_PER_FRAME);
    }
    assert_eq!(p.cells.len(), 12);
    assert_eq!(p.world.stats().refs, bodies + 10 * 6, "ten more cells of six references");
}

#[test]
fn placed_water_comes_and_goes_with_its_cell() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    // Only the cell underfoot goes in: the neighbours wait for a loader that never runs.
    let mut p = state(true);
    let pond = [2000.0, 3500.0, 50.0];
    assert_eq!(p.world.water_surface_for(pond), None);
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    assert_eq!(p.world.water_surface_for(pond), Some(100.0), "the box's top");
    assert_eq!(p.stats.counts.get("water_volume_refs"), Some(&1));
    p.unload(PhysCell::Exterior(0, 0));
    assert_eq!(p.world.water_surface_for(pond), None);
}

#[test]
fn cells_left_behind_are_cancelled_and_reset_forgets_requests() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = state(true);
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    // Far away before anything arrived: the old requests go, new ones replace them.
    p.stream(&ctx, centre(10, 0), CELLS_PER_FRAME);
    assert!(p.loader.pending().all(|c| matches!(c, PhysCell::Exterior(x, _) if x >= 9)));
    assert_eq!(p.cells.keys().copied().collect::<Vec<_>>(), vec![PhysCell::Exterior(10, 0)]);
    p.loader.run_manual(false);
    for _ in 0..20 {
        p.stream(&ctx, centre(10, 0), CELLS_PER_FRAME);
    }
    assert_eq!(p.cells.len(), 9);
    assert!(p.cells.keys().all(|c| matches!(c, PhysCell::Exterior(x, _) if (9..=11).contains(x))));
    // Door travel: everything requested is forgotten with the cells.
    p.stream(&ctx, centre(20, 0), CELLS_PER_FRAME);
    assert!(p.loader.pending().count() > 0);
    p.reset(Space::Interior(7));
    assert_eq!(p.loader.pending().count(), 0);
    assert!(p.cells.is_empty());
}

/// [`fake_cell`], with square (1, 0) also holding a walkway: a slab 20 units thick whose
/// top is at z 420, reaching 500 units west over the border into square (0, 0).
fn bridge_cell(job: &Job) -> Prepared {
    let mut p = fake_cell(job);
    if job.cell == PhysCell::Exterior(1, 0) {
        let pl = Placement {
            form_id: 0x0200_0001,
            sig: *b"REFR",
            flags: 0,
            base: None,
            position: [CELL_SIZE + 100.0, 0.5 * CELL_SIZE, 400.0],
            rotation: [0.0; 3],
            scale: 1.0,
            enable_parent: None,
            open_by_default: false,
            teleport: false,
            emittance: None,
            imposter: false,
            primitive: false,
        };
        let obj = CollisionObject { shape: Shape::Box { half_extents: [600.0, 600.0, 20.0] }.into(), ..object(0.0, Motion::Static) };
        let prepared = PreparedRef::new(&PhysParams::default(), &RefPose::from_placement(&pl), &[obj]);
        p.refs.push(Entry { form_id: pl.form_id, placement: Some(pl), shapes: Some(RefShapes { tallies: vec!["fake"], water: Vec::new(), prepared: Some(prepared), dynamic_local: None, door: None, animated: None, drawn: None, model: None }) });
    }
    p
}

#[test]
fn a_start_over_a_neighbours_walkway_waits_for_it() {
    // #1103: a save made on the Bison Steve rollercoaster loaded the player on the ground
    // under it. The start's own square goes in at once; the track's, next door, later.
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(bridge_cell), loader: loader::Loader::manual(), ..Default::default() };
    // Saved standing on the walkway, in square (0, 0) 300 units from the border.
    let saved = [CELL_SIZE - 300.0, 0.5 * CELL_SIZE, 420.0];
    p.stream(&ctx, saved, CELLS_PER_FRAME);
    assert!(p.ready_at(saved), "the square underfoot is in");
    assert!(!p.ready_around(saved), "the walkway's square is not");
    // Placed now, the start would find only the terrain (about z 51).
    let early = p.place_player(saved, 120.0, 100_000.0).expect("terrain");
    assert!(early.point[2] < 100.0, "{early:?}");
    p.loader.run_manual(false);
    for _ in 0..8 {
        p.stream(&ctx, saved, CELLS_PER_FRAME);
    }
    assert!(p.ready_around(saved));
    let hit = p.place_player(saved, 120.0, 100_000.0).expect("the walkway");
    assert!((hit.point[2] - 420.0).abs() < 1.0, "{hit:?}");
    let feet = p.player.as_ref().unwrap().feet;
    assert!((feet[2] - 420.0).abs() < 5.0, "back at the saved height: {feet:?}");
}

/// A made-up slab placed in square (2, 0) whose bounds reach west over (1, 0) into (0, 0)
/// (#2795: HELIOS One's plaza, placed two squares from its south end).
const SLAB: u32 = 0x0200_0002;

/// [`fake_cell`], with the slab wherever the job lists it: 40 units thick, top at z 420,
/// from x 3240 (square 0) to x 17240 (square 4), 600 units either side of y 2048.
fn reach_cell(job: &Job) -> Prepared {
    let mut p = fake_cell(job);
    if job.refs.contains(&SLAB) {
        let pl = Placement {
            form_id: SLAB,
            sig: *b"REFR",
            flags: 0,
            base: None,
            position: [2.5 * CELL_SIZE, 0.5 * CELL_SIZE, 400.0],
            rotation: [0.0; 3],
            scale: 1.0,
            enable_parent: None,
            open_by_default: false,
            teleport: false,
            emittance: None,
            imposter: false,
            primitive: false,
        };
        let obj = CollisionObject { shape: Shape::Box { half_extents: [7000.0, 600.0, 20.0] }.into(), ..object(0.0, Motion::Static) };
        let prepared = PreparedRef::new(&PhysParams::default(), &RefPose::from_placement(&pl), &[obj]);
        p.refs.push(Entry { form_id: pl.form_id, placement: Some(pl), shapes: Some(RefShapes { tallies: vec!["fake"], water: Vec::new(), prepared: Some(prepared), dynamic_local: None, door: None, animated: None, drawn: None, model: None }) });
    }
    p
}

#[test]
fn a_reference_reaching_into_loaded_squares_is_added_once_and_removed_with_the_last() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(reach_cell), loader: loader::Loader::manual(), ..Default::default() };
    // The index as `fnv_world::reach` builds it: placed in (2, 0), reaching (0, 0)..(4, 0).
    p.reach = Arc::new(fnv_world::reach::ReachIndex::from_entries([(SLAB, (2, 0), ((0, 0), (4, 0)))]));
    // A square its bounds do not reach does not load it.
    p.load(&ctx, PhysCell::Exterior(0, 1));
    assert!(!p.has_collision(SLAB));
    assert!(!p.cells[&PhysCell::Exterior(0, 1)].refs.contains(&SLAB));
    // The player's square, two squares from where the slab is placed: it loads it, and the
    // player stands on it rather than on the terrain (about z 46 there).
    p.load(&ctx, PhysCell::Exterior(0, 0));
    assert!(p.has_collision(SLAB));
    let hit = p.place_player([3600.0, 0.5 * CELL_SIZE, 500.0], 120.0, 100_000.0).expect("ground");
    assert!((hit.point[2] - 420.0).abs() < 1.0, "on the slab: {hit:?}");
    let bodies = p.world.ref_bodies(SLAB).len();
    assert!(bodies > 0);
    // The next square reaches it too: still one body.
    p.load(&ctx, PhysCell::Exterior(1, 0));
    assert_eq!(p.world.ref_bodies(SLAB).len(), bodies, "added once");
    assert_eq!(p.held.get(&SLAB), Some(&2));
    // The first holder goes: the other keeps it.
    p.unload(PhysCell::Exterior(0, 0));
    assert_eq!(p.world.ref_bodies(SLAB).len(), bodies, "kept by the square still loaded");
    assert_eq!(p.ref_cell.get(&SLAB), Some(&PhysCell::Exterior(1, 0)));
    // The last goes: so does the slab.
    p.unload(PhysCell::Exterior(1, 0));
    assert!(!p.has_collision(SLAB));
    assert!(!p.held.contains_key(&SLAB) && !p.ref_cell.contains_key(&SLAB));
    // Nothing is left held once every square is gone.
    p.unload(PhysCell::Exterior(0, 1));
    assert!(p.held.is_empty());
}

#[test]
fn indoors_the_one_cell_is_all_a_start_waits_for() {
    let mut p = state(true);
    p.space = Space::Interior(7);
    assert!(!p.ready_around([0.0; 3]));
    p.cells.insert(PhysCell::Interior(7), LoadedCell::default());
    assert!(p.ready_around([0.0; 3]));
}

/// The dynamic crate of cell (0, 0) as a placed reference the simulation knows.
fn sim_with_crate() -> (SimState, u32, [f32; 3]) {
    let id = fake_ref(0, 0, 5);
    let pos = [300.0 + 5.0 * 600.0, 1500.0 + 900.0, 400.0];
    (sim_with_placed(id, pos, [0.0, 0.0, 2.0]), id, pos)
}

/// A simulation that places made-up reference `id` ([`fake_cell`]) at `pos`, turned `rot`.
fn sim_with_placed(id: u32, pos: [f32; 3], rot: [f32; 3]) -> SimState {
    let mut table = RefTable::default();
    table.refs.insert(
        FormId(id),
        fnv_sim::refs::PlacedRef {
            id: FormId(id),
            sig: *b"REFR",
            edid: None,
            base: FormId(0x0500_0000),
            cell: None,
            stored_in: None,
            plugin: 0,
            flags: 0,
            in_persistent_group: false,
            pos,
            rot,
            scale: None,
            count: None,
            ammo: None,
            health: None,
            owner: None,
            lock: None,
            teleport: None,
            enable_parent: None,
            linked: None,
            patrol_idle: None,
            patrol_topic: None,
            merchant_container: None,
            marker_reputation: None,
            open_by_default: false,
            primitive: None,
            activate_parents: Vec::new(),
            parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None,
            radiation: None,
            radius: None,
            encounter_zone: None,
            level_modifier: None,
            map_marker: None,
            radio: None,
        },
    );
    let forms: &'static FormStore = Box::leak(Box::default());
    let refs: &'static RefTable = Box::leak(Box::new(table));
    SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
}

/// The ground probe of the `actor_feet` test aid sees through a dynamic body resting on
/// the spot (pete-terrain met a tumbleweed at Pete's feet, #2149); a character's own
/// ground query still meets it.
#[test]
fn the_fixed_ground_leaves_out_dynamic_bodies() {
    let d = play_data();
    let (sim, _id, crate_at) = sim_with_crate();
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    let from = [crate_at[0], crate_at[1], crate_at[2] + 100.0];
    let terrain = 0.01 * crate_at[0] + 0.005 * crate_at[1];
    let (with_crate, _) = p.ground_drawn(from, 600.0, None).expect("the crate");
    assert!(with_crate > crate_at[2], "ground_drawn meets the crate's top: {with_crate}");
    let (fixed, _) = p.fixed_ground_drawn(from, 600.0).expect("the terrain");
    assert!((fixed - terrain).abs() < 1.0, "fixed_ground_drawn meets the terrain at {terrain}: {fixed}");
}

#[test]
fn a_co_op_guests_copy_of_a_host_moved_object_is_not_written_back() {
    let d = play_data();
    let (mut sim, id, _) = sim_with_crate();
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    p.follow_only.insert(id);
    for _ in 0..240 {
        p.world.step();
        assert!(p.settle_placed(&mut sim.world).is_empty(), "the host owns its pose");
    }
    assert!(sim.moved_pose(id).is_none());
}

#[test]
fn placed_clutter_moved_by_physics_is_written_back_and_reloads_there() {
    let d = play_data();
    let (mut sim, id, placed) = sim_with_crate();
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    assert!(p.placed_dynamic.get(&id).is_some_and(|c| !c.moved), "tracked, not moved yet");
    assert!(sim.moved_pose(id).is_none());
    let mut written = 0;
    for _ in 0..240 {
        p.world.step();
        written += p.settle_placed(&mut sim.world).len();
    }
    assert!(p.placed_dynamic[&id].moved && written > 0);
    let (pos, rot) = sim.moved_pose(id).expect("written back");
    assert!(pos[2] < placed[2] - 200.0, "fell onto the terrain: {pos:?}");
    // At rest: nothing more to write.
    assert!(p.settle_placed(&mut sim.world).is_empty());
    // Unloaded and loaded again: built at the simulation's pose, not the placement's.
    p.unload(PhysCell::Exterior(0, 0));
    assert!(!p.placed_dynamic.contains_key(&id));
    // (The made-up cells have no records, so the job names the crate itself.)
    let cell = PhysCell::Exterior(0, 0);
    let job = with_poses(Job { cell, refs: vec![id], land: None, lands: Default::default(), surface: fnv_world::land_surface::SurfaceSpec::Stored, poses: Vec::new(), scales: Vec::new(), models: Vec::new() }, &sim);
    p.insert(&LoadCtx { d: &d, sim: &sim, data: None }, fake_cell(&job));
    let b = p.world.ref_bodies(id)[0];
    for i in 0..3 {
        assert!((b.translation[i] - pos[i]).abs() < 1e-2, "{b:?} against {pos:?}");
    }
    assert!(fnv_world::transform::max_diff(&b.rotation, &fnv_world::transform::ref_rotation(rot)) < 1e-4);
    assert!(!p.placed_dynamic[&id].moved, "a fresh start from where it rests");
}

/// Placed clutter falling under physics is drawn between its last two steps
/// (`PhysState::drawn_ref_pose`, `fnv_phys::drawn`): at the share of a step the stepper
/// holds, from the pose before the step to the one after it, while the simulation holds
/// the stepped pose; it is listed for drawing while it moves and for one frame after.
#[test]
fn falling_clutter_is_drawn_between_its_last_two_steps() {
    let d = play_data();
    let (mut sim, id, _) = sim_with_crate();
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    let dt = p.world.params.dt;
    let frame = |p: &mut PhysState, sim: &mut SimState| {
        p.world.step();
        p.settle_placed(&mut sim.world);
        p.update_between();
    };
    for _ in 0..20 {
        frame(&mut p, &mut sim);
    }
    assert!(p.placed_dynamic[&id].moved, "falling");
    let pd = &p.placed_dynamic[&id];
    let (local, scale) = (pd.local, pd.scale);
    let before = dropped::ref_pose_from_body(&p.world.ref_bodies(id)[0], &local, scale);
    frame(&mut p, &mut sim);
    let after = dropped::ref_pose_from_body(&p.world.ref_bodies(id)[0], &local, scale);
    assert!(after.0[2] < before.0[2] - 1.0, "{before:?} {after:?}");
    assert_eq!((p.between.now.clone(), p.between.redraw.clone()), (vec![id], vec![id]));
    // The one place the share of a step is worked out.
    p.stepper.accumulated = 0.0;
    assert_eq!(p.draw_alpha(), 0.0);
    assert_eq!(p.drawn_ref_pose(id), Some(before));
    p.stepper.accumulated = f64::from(dt);
    assert_eq!(p.draw_alpha(), 1.0);
    assert_eq!(p.drawn_ref_pose(id), Some(after));
    p.stepper.accumulated = f64::from(dt) * 0.25;
    let quarter = p.drawn_ref_pose(id).unwrap().0[2];
    assert!((quarter - (before.0[2] * 0.75 + after.0[2] * 0.25)).abs() < 1e-2, "{quarter}");
    // The simulation holds the stepped pose.
    let (pos, _) = sim.moved_pose(id).expect("written back");
    assert!((pos[2] - after.0[2]).abs() < 0.02, "{pos:?} {after:?}");
    // At rest: listed once more, then no longer.
    let mut frames = 0;
    while !p.world.ref_bodies(id)[0].sleeping {
        frame(&mut p, &mut sim);
        frames += 1;
        assert!(frames < 1200, "comes to rest");
    }
    frame(&mut p, &mut sim);
    assert!(p.between.now.is_empty());
    frame(&mut p, &mut sim);
    assert!(p.between.redraw.is_empty());
    assert!(p.between.most >= 1 && p.between.frames > 20, "{:?}", p.between);
    // A placed reference physics has not moved is drawn at its placement.
    assert!(p.drawn_ref_pose(fake_ref(0, 0, 1)).is_none());
}

/// A script's move of a reference whose collision physics never moves (a fixed box, as
/// a STAT's) builds it again at the simulation's pose, not left at the old one (issue
/// #1466); a repose where it already stands builds nothing.
#[test]
fn a_script_moved_fixed_reference_collides_at_its_new_pose() {
    let d = play_data();
    let id = fake_ref(0, 0, 1);
    let placed = [300.0 + 600.0, 1500.0 + 900.0, 60.0];
    let mut sim = sim_with_placed(id, placed, [0.0, 0.0, 0.4]);
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    assert!(p.has_collision(id) && !p.placed_dynamic.contains_key(&id), "fixed collision, not one dynamic body");
    let built = p.refs_built;
    // Told of a move it has not made: nothing built.
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert_eq!(p.refs_built, built);
    // SetPos and SetAngle.
    let (to, angles) = ([placed[0] + 400.0, placed[1] - 200.0, placed[2] + 30.0], [0.0, 0.0, 1.2]);
    {
        let s = sim.world.get(FormId(id)).expect("placed");
        s.pos = to;
        s.rot = angles;
    }
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert_eq!(p.refs_built, built + 1, "built again");
    let bodies = p.world.ref_bodies(id);
    assert_eq!(bodies.len(), 1);
    for i in 0..3 {
        assert!((bodies[0].translation[i] - to[i]).abs() < 1e-2, "{:?} against {to:?}", bodies[0]);
    }
    assert!(fnv_world::transform::max_diff(&bodies[0].rotation, &fnv_world::transform::ref_rotation(angles)) < 1e-4);
    // Where it was built now: nothing more.
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert_eq!(p.refs_built, built + 1);
}

/// JIP's ClampToGround (#9198): a fixed box raised 200 units by a script is put back on
/// the terrain below it, past its own collision; the queue is empty afterwards and the
/// box's collision follows it down. A request for a reference outside the loaded cells
/// leaves it where it is, and is dropped too.
#[test]
fn clamp_to_ground_drops_a_raised_box_onto_the_ground_below_it() {
    let d = play_data();
    let id = fake_ref(0, 0, 1);
    let placed = [300.0 + 600.0, 1500.0 + 900.0, 60.0];
    let terrain = 0.01 * placed[0] + 0.005 * placed[1];
    let mut sim = sim_with_placed(id, placed, [0.0, 0.0, 0.4]);
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    // Raised 200 units, its collision with it: the ray starts inside its own box.
    let raised = [placed[0], placed[1], placed[2] + 200.0];
    sim.world.get(FormId(id)).expect("placed").pos = raised;
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert!((p.world.ref_bodies(id)[0].translation[2] - raised[2]).abs() < 1e-2);
    // A box in a square that is not loaded, as another request.
    let far = fake_ref(5, 5, 1);
    let mut script = crate::script::ScriptState::over_plugins(&[]);
    let rt = script.rt.as_mut().expect("runtime");
    crate::script::with_world(rt, &mut sim, |rt| {
        rt.game.jippp.clamp.extend([FormId(id), FormId(far)]);
        crate::script::apply_clamps(&mut rt.game, &mut p, d.index);
        assert!(rt.game.take_clamp_requests().is_empty(), "the queue is taken");
        assert!(rt.game.turned.contains(&FormId(id)), "moved as SetPos moves it");
    });
    let now = sim.world.peek(FormId(id)).expect("placed").pos;
    assert_eq!((now[0], now[1]), (raised[0], raised[1]));
    assert!((now[2] - terrain).abs() < 1.0, "on the terrain at {terrain}: {now:?}");
    // Its collision follows (the RefRepose the script frame sends for `turned`).
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert!((p.world.ref_bodies(id)[0].translation[2] - now[2]).abs() < 1e-2);
    // Not loaded: left alone.
    let out = [5.0 * CELL_SIZE + 900.0, 5.0 * CELL_SIZE + 2400.0, 500.0];
    assert_eq!(p.clamp_ground(d.index, far, out, None), Err(ClampMiss::NotLoaded));
}

/// A script that turns a fixed reference a little every frame (Rotate, 10 degrees a
/// second at 60 frames a second) does not build its collision again every frame: only
/// when it strays [`super::REPOSE_NOW_ANGLE`] from its build, and once when it rests.
#[test]
fn a_reference_turned_every_frame_is_built_again_a_bounded_number_of_times() {
    let d = play_data();
    let id = fake_ref(0, 0, 1);
    let placed = [300.0 + 600.0, 1500.0 + 900.0, 60.0];
    let mut sim = sim_with_placed(id, placed, [0.0, 0.0, 0.4]);
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    assert!(p.has_collision(id) && !p.placed_dynamic.contains_key(&id));
    let (dt, frames) = (1.0 / 60.0, 180);
    let step = 10f32.to_radians() * dt as f32;
    for f in 1..=frames {
        sim.world.get(FormId(id)).expect("placed").rot[2] += step;
        let now = f as f64 * dt;
        let ctx = LoadCtx { d: &d, sim: &sim, data: None };
        p.repose_ref(&ctx, id, now);
        p.flush_reposes(&ctx, now);
    }
    // 30 degrees in 3 s: twice past 15 degrees from the last build, at most.
    assert!(p.reposes <= 2, "built again {} times in {frames} frames", p.reposes);
    assert!(p.repose_waiting(id), "the last turn waits for it to rest");
    // It rests: built once more, where the script left it.
    let rest = frames as f64 * dt + super::REPOSE_SETTLE;
    let before = p.reposes;
    p.flush_reposes(&LoadCtx { d: &d, sim: &sim, data: None }, rest);
    assert_eq!(p.reposes, before + 1);
    assert!(!p.repose_waiting(id));
    let rot = fnv_world::transform::ref_rotation([0.0, 0.0, 0.4 + step * frames as f32]);
    assert!(fnv_world::transform::max_diff(&p.world.ref_bodies(id)[0].rotation, &rot) < 1e-3);
    p.flush_reposes(&LoadCtx { d: &d, sim: &sim, data: None }, rest + 1.0);
    assert_eq!(p.reposes, before + 1, "nothing more once built where it rests");
}

/// A co-op guest follows the host's thrown mine: a made body, its pose set by the host's
/// stream a little off where this game's physics holds it, every frame. Its collision is
/// not built again at each of them (a mine's was, 2,200 times in one run), only once the
/// host's pose has rested.
#[test]
fn a_followed_made_body_is_built_again_once_it_rests_not_every_frame() {
    let d = play_data();
    let (mut sim, id, placed) = sim_with_crate();
    let mut p = state(true);
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    // Hand the body over to the made references' bookkeeping.
    let local = p.placed_dynamic.remove(&id).expect("a dynamic body").local;
    p.created.insert(id, super::CreatedBody { local: Some(local), dynamic: true, start: placed, added_at: 0.0, settled: false, marks: 0, rested_at: None, sank: false });
    p.follow_only.insert(id);
    let (dt, frames) = (1.0 / 60.0, 20);
    for f in 1..=frames {
        sim.world.get(FormId(id)).expect("placed").pos[0] += 1.5;
        let now = f as f64 * dt;
        let ctx = LoadCtx { d: &d, sim: &sim, data: None };
        p.repose_ref(&ctx, id, now);
        p.flush_reposes(&ctx, now);
    }
    assert_eq!(p.reposes, 0, "no build while the host's pose moves");
    assert!(p.repose_waiting(id));
    // A little past the wait: the sum of the frame times is not exact.
    let rest = frames as f64 * dt + super::REPOSE_SETTLE + 1e-6;
    p.flush_reposes(&LoadCtx { d: &d, sim: &sim, data: None }, rest);
    assert_eq!(p.reposes, 1, "built once where it rests");
    assert!(!p.repose_waiting(id));
}

/// Keyframed collision switched off (a swing trap's held bodies after let-go) stays off
/// when a script's move builds it again.
#[test]
fn a_switched_off_collision_stays_off_when_built_again() {
    let d = play_data();
    let id = fake_ref(0, 0, 1);
    let placed = [300.0 + 600.0, 1500.0 + 900.0, 60.0];
    let mut sim = sim_with_placed(id, placed, [0.0, 0.0, 0.4]);
    let mut p = PhysState { fake: Some(fake_cell_keyframed), ..state(true) };
    p.load(&LoadCtx { d: &d, sim: &sim, data: None }, PhysCell::Exterior(0, 0));
    assert_eq!(p.world.set_ref_keyframed_solid(id, false), 1, "its keyframed box switched off");
    sim.world.get(FormId(id)).expect("placed").pos[0] += 400.0;
    p.repose_ref(&LoadCtx { d: &d, sim: &sim, data: None }, id, 0.0);
    assert_eq!(p.reposes, 1);
    assert_eq!(p.world.set_ref_keyframed_solid(id, false), 0, "still off after the build");
    assert_eq!(p.world.set_ref_keyframed_solid(id, true), 1, "and there to switch on again");
}

/// A STAT's dynamic bodies are fixed (the saloon's motorcycles, playtest list 5 item 59);
/// a moveable static's stay dynamic.
#[test]
fn statics_never_move_whatever_their_model_says() {
    let model = || vec![object(10.0, Motion::Dynamic), object(5.0, Motion::Keyframed)];
    let mut tallies = Vec::new();
    let mut stat = model();
    prepare::fix_static_base(Some(*b"STAT"), &mut stat, &mut tallies);
    assert_eq!(stat.iter().map(|o| o.motion).collect::<Vec<_>>(), [Motion::Static, Motion::Keyframed]);
    assert_eq!(tallies, ["static_base_fixed"]);
    let mut mstt = model();
    prepare::fix_static_base(Some(*b"MSTT"), &mut mstt, &mut tallies);
    assert_eq!(mstt[0].motion, Motion::Dynamic);
    assert_eq!(tallies.len(), 1);
}

/// A clutter skeleton's collision lies in the pose its `XRGD` stores, as its drawing does
/// (playtest list 5 item 71): a torso standing 69 up with a skull 45 above it, laid on its
/// back 10 above the floor, puts the skull 45 along the floor, not over the torso.
#[test]
fn stored_pose_lays_the_collision_down() {
    use fnv_collide::nif::{NodeTree, Similarity};
    use fnv_world::xrgd::Bone;
    let at = |t: [f32; 3]| Similarity { iso: Iso { translation: t, rotation: Iso::IDENTITY.rotation }, scale: 1.0 };
    // Root 0 → torso 1 → neck 2 (no body) → skull 3.
    let tree = NodeTree::from_nodes([(0, None, Similarity::IDENTITY), (1, Some(0), at([0.0, 0.0, 69.0])), (2, Some(1), at([0.0, 0.0, 40.0])), (3, Some(2), at([0.0, 0.0, 5.0]))]);
    let body = |block: usize, z: f32| CollisionObject { node: Some(format!("n{block}")), node_block: block, node_transform: Iso { translation: [0.0, 0.0, z], rotation: Iso::IDENTITY.rotation }, ..object(4.0, Motion::Dynamic) };
    let standing = vec![body(1, 69.0), body(3, 114.0)];
    // The torso turned a quarter about y (z onto x), the skull unturned under the neck.
    let bones = [Bone { position: [0.0, 0.0, 10.0], angles: [0.0, -std::f32::consts::FRAC_PI_2, 0.0] }, Bone { position: [0.0, 0.0, 5.0], angles: [0.0; 3] }];
    let mut objects = standing.clone();
    assert!(prepare::pose_stored(&tree, &bones, &mut objects));
    let p = |o: &CollisionObject| o.node_transform.translation;
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
    assert!(near(p(&objects[0]), [0.0, 0.0, 10.0]), "{:?}", p(&objects[0]));
    assert!(near(p(&objects[1]), [45.0, 0.0, 10.0]), "{:?}", p(&objects[1]));
    assert!(near(objects[1].node_transform.apply([0.0, 0.0, 1.0]), [46.0, 0.0, 10.0]), "the skull lies turned with the torso");
    // Entries that do not fit leave the file's pose.
    let mut objects = standing.clone();
    assert!(!prepare::pose_stored(&tree, &bones[..1], &mut objects));
    assert_eq!(objects, standing);
}

/// A skeleton part copied with the whole skeleton's `XRGD` poses its bodies from the
/// first entries, the extra entries ignored (issue #1400).
#[test]
fn a_skeleton_part_poses_its_collision_from_the_first_entries() {
    use fnv_collide::nif::{NodeTree, Similarity};
    use fnv_world::xrgd::Bone;
    let at = |t: [f32; 3]| Similarity { iso: Iso { translation: t, rotation: Iso::IDENTITY.rotation }, scale: 1.0 };
    let tree = NodeTree::from_nodes([(0, None, Similarity::IDENTITY), (1, Some(0), at([40.0, 0.0, 0.0])), (2, Some(1), at([23.0, 0.0, 0.0]))]);
    let body = |block: usize| CollisionObject { node: Some(format!("n{block}")), node_block: block, node_transform: Iso::IDENTITY, ..object(4.0, Motion::Dynamic) };
    let standing = vec![body(1), body(2)];
    // Three entries (a whole skeleton's), the first two for the two bodies, the third spare.
    let bones = [Bone { position: [5.0, 0.0, 0.0], angles: [0.0; 3] }, Bone { position: [10.0, 0.0, 0.0], angles: [0.0; 3] }, Bone { position: [999.0; 3], angles: [0.0; 3] }];
    let mut objects = standing.clone();
    assert!(prepare::pose_stored(&tree, &bones, &mut objects));
    assert_eq!(objects[0].node_transform.translation, [5.0, 0.0, 0.0], "entry 0");
    assert_eq!(objects[1].node_transform.translation, [15.0, 0.0, 0.0], "entry 0 + entry 1");
    // A single body below the root with several entries is refused (which one is meant is
    // ambiguous).
    let mut one = vec![standing[0].clone()];
    assert!(!prepare::pose_stored(&tree, &bones, &mut one));
}

/// A body on the mesh root keeps the reference's place; the bodies below it take their
/// entries (issue #6068: the globe, whose first entry holds the reference's own world
/// place). A model whose only body is on the root is left as the file has it.
#[test]
fn a_body_on_the_root_stays_with_the_reference() {
    use fnv_collide::nif::{NodeTree, Similarity};
    use fnv_world::xrgd::Bone;
    let at = |t: [f32; 3]| Similarity { iso: Iso { translation: t, rotation: Iso::IDENTITY.rotation }, scale: 1.0 };
    // Root 0 (the stand's body) → ball 1, 17 up.
    let tree = NodeTree::from_nodes([(0, None, Similarity::IDENTITY), (1, Some(0), at([0.0, 0.0, 17.0]))]);
    let body = |block: usize, z: f32| CollisionObject { node: Some(format!("n{block}")), node_block: block, node_transform: Iso { translation: [0.0, 0.0, z], rotation: Iso::IDENTITY.rotation }, ..object(4.0, Motion::Dynamic) };
    let file = vec![body(0, 0.0), body(1, 17.0)];
    let world = Bone { position: [1000.0, -2000.0, 500.0], angles: [0.0, 0.0, 0.7] };
    let tilted = Bone { position: [0.0, 0.0, 17.0], angles: [0.5, 0.0, 0.0] };
    let mut objects = file.clone();
    assert!(prepare::pose_stored(&tree, &[world, tilted], &mut objects));
    assert_eq!(objects[0].node_transform, Iso::IDENTITY, "the stand stays at the reference");
    assert_eq!(objects[1].node_transform.translation, [0.0, 0.0, 17.0]);
    assert_eq!(objects[1].node_transform.rotation, tilted.rotation(), "the ball takes its entry under the root");
    // One body on the root with three entries (the unlit office light): nothing to pose,
    // left as the file has it.
    let mut lone = vec![file[0].clone()];
    assert!(!prepare::pose_stored(&tree, &[world, tilted, tilted], &mut lone));
    assert_eq!(lone, vec![file[0].clone()]);
}

/// A small creature's character is its own size, a person's the player's (playtest list
/// 7 item 35: the mantis nymphs, drawn about 30 units tall, had the player's capsule).
#[test]
fn small_actors_get_characters_of_their_size() {
    let person = super::npc_params(Some(127.0));
    assert_eq!((person.radius, person.height), (22.0, fnv_phys::CharacterParams::default().height));
    assert_eq!(super::npc_params(None).radius, 22.0);
    let nymph = super::npc_params(Some(30.0));
    assert_eq!((nymph.radius, nymph.height), (crate::blocking::MIN_RADIUS, 30.0));
    let dog = super::npc_params(Some(80.0));
    assert!((dog.radius - 13.6).abs() < 1e-3 && dog.height == 80.0, "{dog:?}");
    assert_eq!(super::npc_params(Some(3.0)).height, super::NPC_MIN_HEIGHT);
    for params in [person, super::npc_params(None), nymph, dog] {
        assert_eq!(params.max_slope_deg, fnv_phys::character::ACTOR_MAX_SLOPE_DEG);
        assert!(params.max_slope_deg < params.bottom_slope.atan().to_degrees());
        assert_eq!(params.step_height, 24.0);
    }
}

/// The gate of [`gate_cell`]: placed at x 1000 in square (0, 0); its "Forward" (played
/// once, 1 s) slides its keyframed panel 300 units along x.
const GATE: u32 = 0x0200_0002;
const GATE_X: f32 = 1000.0;

fn gate_anim() -> fnv_collide::anim::ModelAnim {
    use fnv_collide::nif::Similarity;
    use fnv_nif::anim::{Channel, Key, KeyKind, Keys, TransformTrack};
    let mut anim = fnv_collide::anim::ModelAnim::from_nodes([(0, Some("Root".to_string()), None, Similarity::IDENTITY), (1, Some("Panel".to_string()), Some(0), Similarity::IDENTITY)]);
    let key = |time: f32, x: f32| Key { time, value: [x, 0.0, 0.0], forward: [0.0; 3], backward: [0.0; 3], tbc: [0.0; 3] };
    let slide = TransformTrack {
        translation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: vec![key(0.0, 0.0), key(1.0, 300.0)] }),
        rotation: Channel::Static(None),
        euler: None,
        scale: Channel::Static(None),
        per_cycle: None,
    };
    anim.add_sequence("Forward", 1.0, 2, vec![(1, slide)]);
    anim
}

/// [`fake_cell`], with square (0, 0) also holding [`GATE`]: an activator (as
/// `prepare::reference` finds it) whose one collision object, a keyframed 100-unit wall,
/// hangs from the node its sequence moves.
fn gate_cell(job: &Job) -> Prepared {
    let mut p = fake_cell(job);
    if job.cell == PhysCell::Exterior(0, 0) {
        let pl = Placement {
            form_id: GATE,
            sig: *b"REFR",
            flags: 0,
            base: None,
            position: [GATE_X, 3000.0, 100.0],
            rotation: [0.0; 3],
            scale: 1.0,
            enable_parent: None,
            open_by_default: false,
            teleport: false,
            emittance: None,
            imposter: false,
            primitive: false,
        };
        let obj = CollisionObject { node: Some("Panel".into()), node_block: 1, shape: Shape::Box { half_extents: [50.0, 10.0, 100.0] }.into(), ..object(0.0, Motion::Keyframed) };
        let prepared = PreparedRef::new(&PhysParams::default(), &RefPose::from_placement(&pl), &[obj]);
        let animated = Some(prepare::AnimatedBodies { anim: Arc::new(gate_anim()), objects: vec![(0, 1, Iso::IDENTITY)] });
        p.refs.push(Entry { form_id: pl.form_id, placement: Some(pl), shapes: Some(RefShapes { tallies: vec!["fake"], water: Vec::new(), prepared: Some(prepared), dynamic_local: None, door: None, animated, drawn: None, model: None }) });
    }
    p
}

/// Issue #1396: an animated object's collision follows the group its drawn model plays
/// (the TTW Megaton gate stayed solid where it stood closed), stays at the end of a group
/// played once, and is posed there from the last group asked when nothing draws it (after
/// a load).
#[test]
fn an_animated_objects_collision_follows_its_group() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(gate_cell), loader: loader::Loader::manual(), ..Default::default() };
    p.load(&ctx, PhysCell::Exterior(0, 0));
    assert!(p.animated.contains_key(&GATE));
    let x = |p: &PhysState| p.world.ref_bodies(GATE)[0].translation[0];
    // A ray along y, 20 units off the ground, through where the panel stands closed.
    let blocks = |p: &mut PhysState, at: f32| p.world.queries().ray([at, 2900.0, 120.0], [0.0, 1.0, 0.0], 200.0, &Filter { no_terrain: true, ..Default::default() }).is_some_and(|h| matches!(h.owner, Owner::Ref { form_id: GATE, .. }));
    assert!((x(&p) - GATE_X).abs() < 1e-3);
    assert!(blocks(&mut p, GATE_X));
    // Nothing plays: the bind pose stays.
    p.pose_animated(None, |_| None);
    assert!((x(&p) - GATE_X).abs() < 1e-3);
    // Halfway through, as drawn.
    let mut poses = ObjectPoses::default();
    poses.playing.insert(GATE, ("Forward".into(), 0.5));
    p.pose_animated(Some(&poses), |_| None);
    assert!((x(&p) - (GATE_X + 150.0)).abs() < 1e-2, "{}", x(&p));
    // At its end: out of the way, solid where it is drawn open.
    poses.playing.insert(GATE, ("Forward".into(), 1.0));
    p.pose_animated(Some(&poses), |_| None);
    assert!((x(&p) - (GATE_X + 300.0)).abs() < 1e-2, "{}", x(&p));
    assert!(!blocks(&mut p, GATE_X), "the way through is open");
    assert!(blocks(&mut p, GATE_X + 300.0), "the open panel is solid");
    // Reloaded (the cell and its collision built again, nothing drawn yet): posed at the
    // end of the last group asked, which the saved game keeps.
    p.unload(PhysCell::Exterior(0, 0));
    assert!(!p.animated.contains_key(&GATE));
    p.load(&ctx, PhysCell::Exterior(0, 0));
    assert!((x(&p) - GATE_X).abs() < 1e-3, "built closed");
    p.pose_animated(None, |r| (r == GATE).then_some("forward"));
    assert!((x(&p) - (GATE_X + 300.0)).abs() < 1e-2, "{}", x(&p));
    assert!(!blocks(&mut p, GATE_X));
    // A sequence the model does not have, or none: the bind pose again.
    p.pose_animated(None, |_| Some("Backward"));
    assert!((x(&p) - GATE_X).abs() < 1e-3);
}

#[test]
fn the_pose_of_a_group_not_drawn_is_its_end_or_its_loops_start() {
    let mut anim = gate_anim();
    anim.add_sequence("Idle", 2.0, 0, Vec::new());
    assert_eq!(super::group_pose(&anim, None, Some("Forward")), (Some(0), 1.0));
    assert_eq!(super::group_pose(&anim, None, Some("idle")), (Some(1), 0.0));
    assert_eq!(super::group_pose(&anim, Some(&("Idle".into(), 0.7)), Some("Forward")), (Some(1), 0.7));
    // What is drawn but not in the collision's model: the last group asked.
    assert_eq!(super::group_pose(&anim, Some(&("Other".into(), 0.7)), Some("Forward")), (Some(0), 1.0));
    assert_eq!(super::group_pose(&anim, None, None), (None, 0.0));
}

#[test]
fn a_place_near_loaded_collision_only_is_refused_and_a_character_goes_exactly_where_told() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(fake_cell), loader: loader::Loader::manual(), ..Default::default() };
    let start = centre(0, 0);
    p.stream(&ctx, start, CELLS_PER_FRAME);
    // The loader has not delivered: only the cell underfoot is in.
    assert!(p.ready_at(start));
    assert!(p.ready_near(start, 256.0), "the middle of a square is far from its neighbours");
    assert!(!p.ready_near([CELL_SIZE - 10.0, start[1], 50.0], 256.0), "the square next door is not in");
    // Standing on the terrain there; from 200 units up the ground is not its floor (#5332).
    let at = [start[0] + 200.0, start[1] + 200.0, 200.0];
    let ground = p.ground_below(at, 0.0, 400.0).expect("terrain under the place").point[2];
    assert!(ground < at[2] - super::NPC_SNAP_DOWN, "the fixture's terrain lies far under 200");
    assert!(!p.add_npc(7, at), "ground far below is not the actor's floor");
    assert!(p.add_npc(7, [at[0], at[1], ground + 1.0]));
    assert_eq!(p.npc_spot(7, [CELL_SIZE - 10.0, start[1], 50.0]), Err(NpcSpotRefused::NotLoaded));
    assert_eq!(p.npc_spot(8, start), Err(NpcSpotRefused::NotLoaded), "no character");
    // Everything in: a spot on the sloping terrain, and the character put on it to the unit.
    p.loader.run_manual(false);
    for _ in 0..8 {
        p.stream(&ctx, start, CELLS_PER_FRAME);
    }
    assert!(p.ready_near([CELL_SIZE - 10.0, start[1], 50.0], 256.0));
    let ground = p.terrain_z(start[0] + 200.0, start[1] - 400.0).expect("terrain");
    let at = [start[0] + 200.0, start[1] - 400.0, ground];
    let feet = p.npc_spot(7, at).expect("open ground");
    assert!((feet[2] - ground).abs() < 6.0, "{feet:?} on {ground}");
    p.npcs.get_mut(&7).unwrap().velocity = [100.0, 0.0];
    assert!(p.place_npc(7, feet));
    let b = &p.npcs[&7];
    assert_eq!((b.ch.feet, b.prev_feet, b.velocity), (feet, feet, [0.0, 0.0]));
    assert!(!p.place_npc(8, feet));
    // Too far over the ground for the level asked for.
    assert_eq!(p.npc_spot(7, [at[0], at[1], ground + 1000.0]), Err(NpcSpotRefused::NoSupport));
    // The player takes up room.
    p.place_player(feet, 48.0, 400.0);
    assert_eq!(p.npc_spot(7, [at[0] + 5.0, at[1], at[2]]), Err(NpcSpotRefused::NoRoom));
}

/// #9290: a creature drawn larger than its character is not to stand where only the
/// character fits; an actor of a person's size is not looked at.
#[test]
fn a_body_drawn_larger_than_its_character_needs_room_of_its_own() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(fake_cell), loader: loader::Loader::manual(), ..Default::default() };
    let start = centre(0, 0);
    p.stream(&ctx, start, CELLS_PER_FRAME);
    let ground = p.terrain_z(start[0], start[1]).expect("terrain");
    assert!(p.add_npc(7, [start[0], start[1], ground + 1.0]));
    // A person-sized character standing 10 units off: in the way of any body put here, so
    // an actor that is looked at gets a no.
    let at = [start[0], start[1], ground];
    p.place_player([at[0] + 10.0, at[1], at[2] + 1.0], 48.0, 400.0);
    assert_eq!(p.npc_spot(7, at), Err(NpcSpotRefused::NoRoom));
    assert!(p.drawn_body_fits(7, at), "not measured: not refused");
    p.actor_heights.insert(7, 120.0);
    p.actor_block_radii.insert(7, 15.0);
    assert!(p.drawn_body_fits(7, at), "no larger than its character: not refused");
    p.actor_heights.insert(7, 150.0);
    assert!(!p.drawn_body_fits(7, at), "taller");
    p.actor_heights.insert(7, 100.0);
    p.actor_block_radii.insert(7, 35.0);
    assert!(!p.drawn_body_fits(7, at), "wider");
    p.actor_heights.insert(7, 150.0);
    let open = [start[0] + 300.0, start[1], p.terrain_z(start[0] + 300.0, start[1]).expect("terrain")];
    assert!(p.drawn_body_fits(7, open), "in the open");
    // Its own size counts: a roof 140 over the ground at the spot lets the character under.
    let low = [start[0] - 300.0, start[1], p.terrain_z(start[0] - 300.0, start[1]).expect("terrain")];
    assert!(p.world.add_static_box(0x900, [low[0], low[1], low[2] + 160.0], [100.0, 100.0, 20.0]));
    assert!(p.npc_spot(7, low).is_ok(), "the character fits under the roof");
    assert!(!p.drawn_body_fits(7, low), "its body does not");
    assert!(p.drawn_body_fits(7, [open[0], open[1], open[2] + 1000.0]), "no ground there: not told");
    assert!(p.drawn_body_fits(7, [CELL_SIZE - 10.0, start[1], 50.0]), "not loaded: not told");
    assert!(p.drawn_body_fits(8, at), "no character: not told");
}

/// #5397: adding an actor read the drawn ground under it with a ray after the character had
/// joined the world, and that ray rebuilt the whole broad and narrow phase for a ground it
/// leaves characters out of. The ray now comes first, and the body sits where it did.
#[test]
fn adding_an_actor_reads_the_drawn_ground_without_a_query_rebuild() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(fake_cell), loader: loader::Loader::manual(), ..Default::default() };
    let start = centre(0, 0);
    p.stream(&ctx, start, CELLS_PER_FRAME);
    let at = [start[0] + 200.0, start[1] + 200.0, 200.0];
    let ground = p.ground_below(at, 0.0, 400.0).expect("terrain under the place").point[2];
    let before = p.world.refresh_stats().refreshes;
    assert!(p.add_npc(7, [at[0], at[1], ground + 1.0]));
    assert_eq!(p.world.refresh_stats().refreshes, before, "adding an actor rebuilt the world's queries");
    let ch = p.npcs[&7].ch.clone();
    let sink = p.npcs[&7].sink;
    let later = super::drawn_sink(&ch, p.drawn_ground(&ch));
    assert_eq!(p.world.refresh_stats().refreshes, before + 1, "the same ray after the add rebuilds the world: what the old order ran");
    assert!((sink - later).abs() < 1e-4, "the sink is the drawn ground's: {sink} against {later}");
}

/// #3428: a placed item of several dynamic bodies (the teddy bear) becomes one dynamic
/// body, which the grab key can hold; a fixture of several (a hanging lamp, base STAT or
/// ACTI) is left for `hold_jointed`; an item of one body or with a fixed part is left too.
/// #9037: so is a moveable static of exactly two.
#[test]
fn a_jointed_item_is_joined_and_a_jointed_fixture_is_not() {
    let part = |x: f32, motion: Motion| CollisionObject { node_transform: Iso { translation: [x, 0.0, 0.0], rotation: Iso::IDENTITY.rotation }, mass: 1.0, ..object(2.0, motion) };
    let bear = || vec![part(0.0, Motion::Dynamic), part(5.0, Motion::Dynamic), part(-5.0, Motion::Dynamic)];
    let mut tallies = Vec::new();
    let mut item = bear();
    prepare::join_jointed_item(Some(*b"MISC"), &mut item, &mut tallies);
    assert_eq!((item.len(), item[0].motion, item[0].mass), (1, Motion::Dynamic, 3.0));
    assert_eq!(tallies, vec!["jointed_item_joined"]);
    for sig in [*b"STAT", *b"ACTI", *b"MSTT", *b"LIGH"] {
        let mut fixture = bear();
        prepare::join_jointed_item(Some(sig), &mut fixture, &mut tallies);
        assert_eq!(fixture.len(), 3, "{}", String::from_utf8_lossy(&sig));
    }
    // #9037: a moveable static of two dynamic bodies (the bucket and its handle) is joined;
    // one of three (a skeleton's limb) or with a fixed part is not.
    let mut bucket = vec![part(0.0, Motion::Dynamic), part(5.0, Motion::Dynamic)];
    prepare::join_jointed_item(Some(*b"MSTT"), &mut bucket, &mut tallies);
    assert_eq!((bucket.len(), bucket[0].motion), (1, Motion::Dynamic));
    let mut lamp = vec![part(0.0, Motion::Dynamic), part(5.0, Motion::Static)];
    prepare::join_jointed_item(Some(*b"MSTT"), &mut lamp, &mut tallies);
    assert_eq!(lamp.len(), 2);
    let mut pair_stat = vec![part(0.0, Motion::Dynamic), part(5.0, Motion::Dynamic)];
    prepare::join_jointed_item(Some(*b"STAT"), &mut pair_stat, &mut tallies);
    assert_eq!(pair_stat.len(), 2, "only a moveable static's pair");
    assert_eq!(tallies, vec!["jointed_item_joined", "jointed_pair_joined"]);
    let mut no_base = bear();
    prepare::join_jointed_item(None, &mut no_base, &mut tallies);
    assert_eq!(no_base.len(), 3);
    let mut with_fixed = vec![part(0.0, Motion::Dynamic), part(5.0, Motion::Static)];
    prepare::join_jointed_item(Some(*b"MISC"), &mut with_fixed, &mut tallies);
    assert_eq!(with_fixed.len(), 2);
    assert_eq!(tallies.len(), 2);
}

#[test]
fn several_dynamic_bodies_join_into_one_with_their_shapes_in_place() {
    let at = |x: f32| Iso { translation: [x, 0.0, 0.0], rotation: Iso::IDENTITY.rotation };
    let body = |x: f32, motion: Motion| CollisionObject {
        node: Some(format!("Bone{x}")),
        node_block: 0,
        node_transform: at(x),
        body_transform: at(1.0),
        motion,
        layer: 4,
        mass: 2.0,
        friction: 0.3,
        restitution: 0.8,
        shape: Arc::new(Shape::Sphere { radius: 3.0 }),
        shell: x / 10.0,
        material: None,
        wind: false,
    };
    let j = one_dynamic_body(&[body(0.0, Motion::Dynamic), body(10.0, Motion::Dynamic)]).unwrap();
    assert_eq!(j.node_transform.translation, [1.0, 0.0, 0.0]);
    assert_eq!(j.body_transform, Iso::IDENTITY);
    assert_eq!((j.mass, j.shell, j.layer), (4.0, 1.0, 4));
    let Shape::Compound { children } = &*j.shape else { panic!("{:?}", j.shape) };
    // The second body's shape sits 10 units along from the first's, as in the file.
    assert_eq!(children.iter().map(|(p, _)| p.translation[0]).collect::<Vec<_>>(), vec![0.0, 10.0]);
    // One body, or a static or keyframed one among them: left as they are.
    assert!(one_dynamic_body(&[body(0.0, Motion::Dynamic)]).is_none());
    assert!(one_dynamic_body(&[body(0.0, Motion::Dynamic), body(10.0, Motion::Keyframed)]).is_none());
    assert!(one_dynamic_body(&[body(0.0, Motion::Static), body(10.0, Motion::Dynamic)]).is_none());
}

/// Places in a smoothed cell (cell-local x, y) where the smoothed surface lies more than
/// 5 units off the stored triangles, from the south-west on.
fn lifted_spots(s: &fnv_world::land_surface::Surface) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for k in 0..4000 {
        let (x, y) = (300.0 + (k as f32 * 97.31) % 3500.0, 300.0 + (k as f32 * 61.17) % 3500.0);
        if s.lift_at(x, y).is_some_and(|l| l.abs() > 5.0) && out.iter().all(|&(a, b): &(f32, f32)| (a - x).hypot(b - y) > 400.0) {
            out.push((x, y));
        }
    }
    out
}

/// The top of the static box [`smooth_cell_with`] stands at (`x`, `y`): above the stored
/// triangles by the surface's bound and 4 units more, so above the smoothed surface too
/// whatever the bound (12 units at the default's 8).
fn box_top(s: &fnv_world::land_surface::Surface, x: f32, y: f32) -> f32 {
    s.stored_height_at(x, y).unwrap() + s.bound() + 4.0
}

/// The default smoothing's made-up cell ([`smooth_cell_with`]).
fn smooth_cell(job: &Job) -> Prepared {
    smooth_cell_with(job, fnv_world::land_surface::SmoothParams::DEFAULT)
}

/// The previous default, kept explicitly so the interpolation mode stays covered.
fn interpolated_cell(job: &Job) -> Prepared {
    use fnv_world::land_surface::{SmoothMode, SmoothParams};
    smooth_cell_with(job, SmoothParams { mode: SmoothMode::Interpolate, subdiv: 2, max_deviation: 8.0 })
}

/// The same cell fitted, 4 × 4, within 16 units: its LAND vertices move ([`smooth_cell_with`]).
fn fitted_cell(job: &Job) -> Prepared {
    use fnv_world::land_surface::{SmoothMode, SmoothParams};
    smooth_cell_with(job, SmoothParams { mode: SmoothMode::Fit, subdiv: 4, max_deviation: 16.0 })
}

/// The made-up smoothed cells the landscape tests run on, the default first.
const SMOOTH_CELLS: [fn(&Job) -> Prepared; 3] = [smooth_cell, interpolated_cell, fitted_cell];

/// A made-up exterior cell on a smoothed landscape (#2149): hills in steps of 8, and a
/// static box standing on the ground at the second of [`lifted_spots`], its top at
/// [`box_top`].
fn smooth_cell_with(job: &Job, params: fnv_world::land_surface::SmoothParams) -> Prepared {
    let PhysCell::Exterior(gx, gy) = job.cell else { panic!("exterior cells only") };
    let heights: Vec<f32> = (0..SIDE * SIDE)
        .map(|i| {
            let (r, c) = ((i / SIDE) as f32, (i % SIDE) as f32);
            ((140.0 * (c * 0.7).sin() * (r * 0.5).cos() + 60.0 * ((c - r) * 0.9).sin()) / 8.0).round() * 8.0
        })
        .collect();
    let mut block: fnv_world::land_surface::Block = [[None; 3]; 3];
    block[1][1] = Some(&heights);
    let surface = fnv_world::land_surface::Surface::smoothed(&block, params).expect("heights");
    let params = PhysParams::default();
    let (x0, y0) = (gx as f32 * CELL_SIZE, gy as f32 * CELL_SIZE);
    let (bx, by) = lifted_spots(&surface)[1];
    let top = box_top(&surface, bx, by);
    let pl = Placement {
        form_id: 0x0200_0000,
        sig: *b"REFR",
        flags: 0,
        base: None,
        position: [x0 + bx, y0 + by, top - 50.0],
        rotation: [0.0; 3],
        scale: 1.0,
        enable_parent: None,
        open_by_default: false,
        teleport: false,
        emittance: None,
        imposter: false,
        primitive: false,
    };
    let prepared = PreparedRef::new(&params, &RefPose::from_placement(&pl), &[object(50.0, Motion::Static)]);
    let refs = vec![Entry { form_id: pl.form_id, placement: Some(pl), shapes: Some(RefShapes { tallies: vec!["fake"], water: Vec::new(), prepared: Some(prepared), dynamic_local: None, door: None, animated: None, drawn: None, model: None }) }];
    let terrain = Some(PreparedTerrain::from_surface(&params, (gx, gy), &surface));
    Prepared { cell: job.cell, surface: Some(surface), terrain, refs, times: LoadTimes::default() }
}

/// An actor standing without a character at an authored or navmesh height over the bare
/// landscape is drawn on the smoothed surface as it stood on the stored triangles; at
/// furniture, on a static or well above the ground it stays where its feet are (#2149).
#[test]
fn an_actor_standing_on_the_landscape_follows_the_smoothed_surface() {
    for make in SMOOTH_CELLS {
        an_actor_standing_on_the_landscape_follows(make);
    }
}

fn an_actor_standing_on_the_landscape_follows(make: fn(&Job) -> Prepared) {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(make), loader: loader::Loader::manual(), ..Default::default() };
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    let s = p.cells[&PhysCell::Exterior(0, 0)].surface.clone().expect("terrain");
    let spots = lifted_spots(&s);
    let (x, y) = spots[0];
    let (stored, smooth) = (s.stored_height_at(x, y).unwrap(), s.height_at(x, y).unwrap());
    assert!((smooth - stored).abs() > 5.0);
    assert_eq!(p.terrain_z(x, y), Some(smooth), "the collision is the smoothed surface");
    // On the stored ground (an authored height): drawn on the smoothed ground.
    let drawn = p.standing_drawn_feet(1, [x, y, stored], true);
    assert!((drawn[2] - smooth).abs() < 1e-3, "{drawn:?}, ground {smooth}");
    assert!((p.drawn_sink_of(1) - (stored - smooth)).abs() < 1e-3);
    // A navmesh height 6 units over the stored ground: 6 over the smoothed.
    let drawn = p.standing_drawn_feet(1, [x, y, stored + 6.0], true);
    assert!((drawn[2] - (smooth + 6.0)).abs() < 1e-3, "{drawn:?}");
    // A navmesh height 27 units under the stored ground (a coarse triangle across a
    // slope, #8354): on the smoothed ground, not in it.
    let drawn = p.standing_drawn_feet(1, [x, y, stored - 27.0], true);
    assert!((drawn[2] - smooth).abs() < 1e-3, "{drawn:?}, ground {smooth}");
    // At furniture: where its feet are.
    assert_eq!(p.standing_drawn_feet(1, [x, y, stored], false), [x, y, stored]);
    // Far above the ground (on something the collision does not know): where its feet are.
    assert_eq!(p.standing_drawn_feet(2, [x, y, stored + 200.0], true), [x, y, stored + 200.0]);
    // Resting on the collision as a character would: on the drawn ground, as before.
    let rest = p.standing_drawn_feet(3, [x, y, smooth + fnv_phys::TERRAIN_SHELL], true);
    assert!((rest[2] - smooth).abs() < 0.1, "{rest:?}");
    // On the static box standing on the ground: where its feet are.
    let (bx, by) = spots[1];
    let top = box_top(&s, bx, by);
    // (On the box's top as the ray finds it: within a float's rounding of `top`.)
    let on_box = p.standing_drawn_feet(4, [bx, by, top], true);
    assert!(on_box[..2] == [bx, by] && (on_box[2] - top).abs() < 1e-3, "{on_box:?}, box top {top}");
    assert_eq!(p.landscape_lift([bx, by, top]), None);
    // At a LAND vertex the fit moved: the collision and the lift are the moved height's.
    if s.spec().knot_shift() > 0.0 {
        let moved = (2..31).flat_map(|r| (2..31).map(move |c| (r, c))).find(|&(r, c)| (s.heights()[s.land_vertex(r, c)] - s.land_height(r, c)).abs() > 1.0);
        let (r, c) = moved.expect("the fit moves some LAND vertex");
        let (kx, ky) = (c as f32 * fnv_world::land::SPACING, r as f32 * fnv_world::land::SPACING);
        let knot = s.heights()[s.land_vertex(r, c)];
        assert_eq!(p.terrain_z(kx, ky), Some(knot));
        assert!((s.lift_at(kx, ky).unwrap() - (knot - s.land_height(r, c))).abs() < 1e-3);
        let drawn = p.standing_drawn_feet(6, [kx, ky, s.land_height(r, c)], true);
        assert!((drawn[2] - knot).abs() < 1e-3, "{drawn:?}, moved knot {knot}");
    }
    // Indoors nothing follows the landscape.
    p.space = Space::Interior(7);
    assert_eq!(p.landscape_lift([x, y, stored]), None);
}

/// An actor asked about before the collision under it loads is looked at again once it
/// has: the lift is not kept at none (#2149, review round 2).
#[test]
fn a_standing_actor_is_looked_at_again_when_its_collision_loads() {
    for make in SMOOTH_CELLS {
        a_standing_actor_is_looked_at_again_when_its_collision_loads_on(make);
    }
}

fn a_standing_actor_is_looked_at_again_when_its_collision_loads_on(make: fn(&Job) -> Prepared) {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(make), loader: loader::Loader::manual(), ..Default::default() };
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    assert!(!p.cells.contains_key(&PhysCell::Exterior(1, 0)), "only the cell underfoot is in");
    // The made-up cells all have the same landscape: (0, 0)'s spots are (1, 0)'s too.
    let s = p.cells[&PhysCell::Exterior(0, 0)].surface.clone().expect("terrain");
    let (x, y) = lifted_spots(&s)[0];
    let (stored, smooth) = (s.stored_height_at(x, y).unwrap(), s.height_at(x, y).unwrap());
    let feet = [CELL_SIZE + x, y, stored];
    assert_eq!(p.standing_drawn_feet(5, feet, true), feet, "no collision there yet: where its feet are");
    p.loader.run_manual(false);
    for _ in 0..8 {
        p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    }
    assert!(p.cells.contains_key(&PhysCell::Exterior(1, 0)));
    let drawn = p.standing_drawn_feet(5, feet, true);
    assert!((drawn[2] - smooth).abs() < 1e-3, "the same feet, now on the smoothed ground: {drawn:?}, ground {smooth}");
    // And back when the collision goes again.
    p.unload(PhysCell::Exterior(1, 0));
    assert_eq!(p.standing_drawn_feet(5, feet, true), feet);
}

/// A character that walks and stops on a sloping, smoothed landscape and is then taken
/// away is drawn where it was drawn: its feet came from physics and are not lifted onto
/// the landscape a second time (#2149, review round 2).
#[test]
fn feet_a_character_left_are_drawn_as_the_character_was() {
    for make in SMOOTH_CELLS {
        feet_a_character_left_are_drawn_as_the_character_was_on(make);
    }
}

fn feet_a_character_left_are_drawn_as_the_character_was_on(make: fn(&Job) -> Prepared) {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(make), loader: loader::Loader::manual(), ..Default::default() };
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    let s = p.cells[&PhysCell::Exterior(0, 0)].surface.clone().expect("terrain");
    let spots = lifted_spots(&s);
    let (x, y) = spots[spots.len() - 1];
    assert!(p.add_npc(7, [x, y, s.height_at(x, y).unwrap() + 20.0]));
    for i in 0..90 {
        let go = if i < 45 { [120.0, 60.0] } else { [0.0, 0.0] };
        let b = p.npcs.get_mut(&7).unwrap();
        p.world.move_character(&mut b.ch, CharacterInput { velocity: go, ..Default::default() });
        p.world.step();
    }
    p.update_drawn_sinks();
    let b = &p.npcs[&7];
    let (feet, sink) = (b.ch.feet, b.sink);
    assert!(b.ch.grounded, "it came to rest on the landscape: {feet:?}");
    assert!((feet[0] - x).hypot(feet[1] - y) > 1.0, "it walked: {feet:?} from ({x}, {y})");
    p.remove_npc(7);
    let drawn = p.standing_drawn_feet(7, feet, true);
    assert_eq!(drawn, [feet[0], feet[1], feet[2] - sink], "drawn where its character was drawn");
    // Feet moved since (a walk on the navmesh): no longer the character's.
    let moved = [feet[0] + 50.0, feet[1], feet[2]];
    let _ = p.standing_drawn_feet(7, moved, true);
    assert!(!p.left.contains_key(&7));
}

/// A made-up exterior cell with no references and steep terrain: rising 0.4 units a unit
/// eastwards (about 22 degrees), for the lifts out of the terrain (#2753).
fn steep_cell(job: &Job) -> Prepared {
    let PhysCell::Exterior(gx, gy) = job.cell else { panic!("exterior cells only") };
    let x0 = gx as f32 * CELL_SIZE;
    let heights: Vec<f32> = (0..SIDE * SIDE).map(|i| 0.4 * (x0 + (i % SIDE) as f32 * 128.0)).collect();
    let terrain = Some(PreparedTerrain::new(&PhysParams::default(), (gx, gy), &heights));
    Prepared { cell: job.cell, surface: Some(fnv_world::land_surface::Surface::stored(&heights)), terrain, refs: Vec::new(), times: LoadTimes::default() }
}

/// [`steep_cell`] (0, 0) loaded, and the terrain height at (2000, 2000) in it.
fn steep() -> (PhysState, f32) {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(steep_cell), loader: loader::Loader::manual(), ..Default::default() };
    p.load(&ctx, PhysCell::Exterior(0, 0));
    let t = p.terrain_z(2000.0, 2000.0).expect("terrain");
    assert!((t - 800.0).abs() < 1e-2, "{t}");
    (p, t)
}

fn box_at(p: &mut PhysState, form_id: u32, at: [f32; 3], rotation: [f32; 9], o: CollisionObject) {
    p.world.add_ref(&RefPose { form_id, position: at, rotation, scale: 1.0 }, &[o]);
}

const LEVEL: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

#[test]
fn a_drop_started_under_the_terrain_is_lifted_onto_it_and_rests_there() {
    let (mut p, t) = steep();
    let id = 0x0900_0001;
    box_at(&mut p, id, [2000.0, 2000.0, t - 30.0], LEVEL, object(4.0, Motion::Dynamic));
    assert!(p.lift_out_of_terrain(id), "its centre is 30 under the terrain");
    let c = p.world.ref_center(id).expect("bodies");
    assert!(c[2] > t, "lifted over the terrain: {c:?} against {t}");
    for _ in 0..300 {
        p.world.step();
    }
    let c = p.world.ref_center(id).expect("bodies");
    let ground = p.terrain_z(c[0], c[1]).expect("terrain");
    assert!(c[2] > ground, "it stays on the ground: {c:?} against {ground}");
}

#[test]
fn a_long_drop_resting_on_a_slope_is_not_lifted_when_added_again() {
    // A rifle-sized box lying down the slope (as one at rest is added again by a cell load):
    // its downhill end reaches far under the terrain under its centre, its centre does not.
    let (mut p, t) = steep();
    let id = 0x0900_0002;
    let (s, c) = (0.4f32.atan().sin(), 0.4f32.atan().cos());
    let long = CollisionObject { shape: Shape::Box { half_extents: [50.0, 4.0, 4.0] }.into(), ..object(4.0, Motion::Dynamic) };
    let at = [2000.0, 2000.0, t + 4.0 / c + fnv_phys::TERRAIN_SHELL];
    box_at(&mut p, id, at, [c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c], long);
    let low = p.world.ref_lowest_z(id).expect("bodies");
    assert!(t + fnv_phys::TERRAIN_SHELL - low > LIFT_ONTO_SUPPORT_MOST, "measured under its centre it reaches into the terrain ({low} against {t})");
    let before = p.world.ref_center(id).expect("bodies");
    assert!(!p.lift_out_of_terrain(id));
    assert_eq!(p.world.ref_center(id), Some(before));
}

#[test]
fn a_drop_over_a_floor_below_the_terrain_is_not_lifted() {
    let (mut p, t) = steep();
    // A floor (a static box) whose top is 250 under the terrain, and a drop just over it.
    box_at(&mut p, 0x0900_0010, [2000.0, 2000.0, t - 300.0], LEVEL, object(50.0, Motion::Static));
    let id = 0x0900_0003;
    box_at(&mut p, id, [2000.0, 2000.0, t - 240.0], LEVEL, object(4.0, Motion::Dynamic));
    assert!(!p.lift_out_of_terrain(id));
}

#[test]
fn a_ragdoll_started_under_the_terrain_rises_onto_what_stands_there() {
    use super::sinking::{SANK_NOTE, START_CLEARANCE};
    let (mut p, t) = steep();
    let t2 = p.terrain_z(2030.0, 2000.0).expect("terrain");
    // Two bodies 3 under the terrain each (a placed-dead corpse a little in the ground).
    let pose = [(0, [2000.0, 2000.0, t - 3.0]), (1, [2030.0, 2000.0, t2 - 3.0])];
    let lift = p.lift_from_under(&pose, 0.0).expect("under the terrain");
    assert!((lift.up - (3.0 + START_CLEARANCE)).abs() < 0.1, "{lift:?}");
    assert!(lift.onto.starts_with("terrain"), "{lift:?}");
    // A saved pose so little under is left as it is.
    assert_eq!(p.lift_from_under(&pose, SANK_NOTE), None);
    // Over the surface: nothing to do.
    assert_eq!(p.lift_from_under(&[(0, [2000.0, 2000.0, t + 10.0])], 0.0), None);
    // A rock on the terrain there, its top 80 over it: lifted onto the rock, not into it.
    box_at(&mut p, 0x0900_0011, [2000.0, 2000.0, t + 30.0], LEVEL, object(50.0, Motion::Static));
    let lift = p.lift_from_under(&[(0, [2000.0, 2000.0, t - 30.0])], 0.0).expect("under the terrain");
    assert!((lift.up - (110.0 + START_CLEARANCE)).abs() < 0.5, "{lift:?}");
    assert!(lift.onto.starts_with("ref 09000011"), "{lift:?}");
}

#[test]
fn a_ragdoll_standing_on_a_floor_below_the_terrain_is_not_lifted() {
    let (mut p, t) = steep();
    // A floor whose top is 350 under the terrain; the feet 5 over it. The head lies uphill,
    // about 440 under the terrain there with no floor under it: the body that needs the most
    // lift, and the one a check under the neediest body alone would have lifted from.
    box_at(&mut p, 0x0900_0012, [2000.0, 2000.0, t - 400.0], LEVEL, object(50.0, Motion::Static));
    let pose = [(0, [2600.0, 2000.0, t - 200.0]), (1, [2000.0, 2010.0, t - 345.0])];
    assert_eq!(p.lift_from_under(&pose, 0.0), None);
}

#[test]
fn swapping_equal_ref_count_cells_advances_ref_cell_rev_and_invalidates_mines_idle_key() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = state(true);
    let cell_a = PhysCell::Exterior(0, 0);
    let cell_b = PhysCell::Exterior(1, 0);

    p.load(&ctx, cell_a);
    let len_a = p.ref_cell.len();
    let rev_a = p.ref_cell_or_created_rev();
    let key_a = crate::mines::mines_idle_key(&sim, &p, None, 0);
    assert!(len_a > 0 && rev_a > 0);

    // Swap cell A for cell B with the exact same ref count: len() matches, but the revision
    // and MinesIdleKey must advance so mines::tick rescans the new cell's placed mines.
    p.unload(cell_a);
    p.load(&ctx, cell_b);
    assert_eq!(p.ref_cell.len(), len_a);
    assert!(p.ref_cell_or_created_rev() > rev_a);
    let key_b = crate::mines::mines_idle_key(&sim, &p, None, 0);
    assert_ne!(key_a, key_b);
}

/// A seamless crossing (#5771), with the staged place in another part of the made-up
/// worldspace: it streams around its arrival from its own loader alone and is ready for
/// that arrival only; a crossing hands the player's character to the world it arrives in,
/// put down at the arrival standing still, and out of the one it left, takes the actors'
/// characters out of the place left while its cells stay loaded, and keeps the step clock
/// with the player; going back loads nothing.
#[test]
fn a_seamless_crossing_hands_the_player_over_and_the_place_left_stays_loaded() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut here = state(true);
    let start = centre(0, 0);
    here.load(&ctx, PhysCell::Exterior(0, 0));
    here.place_player(start, 200.0, 1000.0).expect("ground under the start");
    let npc = [start[0] + 200.0, start[1] + 200.0];
    let ground = here.ground_below([npc[0], npc[1], 500.0], 0.0, 1000.0).expect("terrain").point[2];
    assert!(here.add_npc(7, [npc[0], npc[1], ground + 1.0]));
    here.stepper.accumulated = f64::from(here.world.params.dt) * 0.5;
    let clock = here.stepper;

    let mut there = here.staged_like(&d, here.location());
    assert!(Arc::ptr_eq(&there.models, &here.models), "one model cache for both places");
    there.loader = loader::Loader::manual();
    let far = centre(5, 5);
    there.stream_ahead(&ctx, far, CELLS_PER_FRAME);
    assert!(there.cells.is_empty() && !there.ready_around(far), "nothing is prepared on the main thread for a staged place");
    there.loader.run_manual(false);
    for _ in 0..9 {
        there.stream_ahead(&ctx, far, CELLS_PER_FRAME);
    }
    let staged = StagedPhys(Some(Box::new(there)));
    assert!(staged_ready(&staged, far));
    assert!(!staged_ready(&staged, centre(9, 9)), "streamed around another arrival");
    let mut staged = staged.0.expect("staged");

    // Through, to the arrival a little above the ground: put down on it, standing still.
    let t = staged.terrain_z(far[0], far[1]).expect("terrain at the arrival");
    let feet = here.swap_place(&mut staged, SwapArrival { feet: [far[0], far[1], t + 20.0], heading_deg: 90.0 });
    assert_eq!(here.placed_at, Some(feet), "the crossing's arrival is where the game put the player (#6805)");
    let c = here.player.as_ref().expect("the player's character");
    assert!(c.velocity == [0.0, 0.0] && feet[2] > t && feet[2] < t + 10.0, "put down by the arrival rule: {feet:?}, terrain {t}");
    assert_eq!(here.stepper, clock, "the step clock stays with the player");
    assert!(here.ready_around(feet) && staged.player.is_none() && staged.npcs.is_empty());
    assert!(staged.cells.contains_key(&PhysCell::Exterior(0, 0)), "the place left stays loaded");
    let down = [0.0, 0.0, -1.0];
    let hit = here.world.queries().ray([feet[0], feet[1], feet[2] + 300.0], down, 600.0, &Filter::default()).expect("the player");
    assert_eq!(hit.owner, Owner::Character { id: 0 });
    for at in [start, [npc[0], npc[1], ground]] {
        let hit = staged.world.queries().ray([at[0], at[1], at[2] + 300.0], down, 600.0, &Filter::default()).expect("the ground");
        assert!(!matches!(hit.owner, Owner::Character { .. }), "no character left behind: {hit:?}");
    }

    // And back.
    let back = here.swap_place(&mut staged, SwapArrival { feet: start, heading_deg: 0.0 });
    assert!(here.cells.contains_key(&PhysCell::Exterior(0, 0)) && staged.cells.contains_key(&PhysCell::Exterior(5, 5)), "going back loads nothing");
    let floor = here.terrain_z(start[0], start[1]).expect("terrain at the start");
    let c = here.player.as_ref().expect("the player's character");
    assert!(c.grounded && c.velocity == [0.0, 0.0] && back[2] > floor && back[2] < floor + 10.0, "put down on the ground by the arrival rule: {back:?}, terrain {floor}");
}

/// #6805: a character at the world origin under the terrain before the game has placed
/// the player is left to the placement (the fall-through rule waits); once the game has
/// put the player elsewhere, it goes back there instead of onto the origin's terrain.
#[test]
fn a_character_at_the_origin_waits_for_the_placement() {
    use crate::player::{fall_rule, FallRule};
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = state(false);
    assert_eq!(p.placed_at, None, "nothing placed in a new physics state");
    p.load(&ctx, PhysCell::Exterior(0, 0));
    let t = p.terrain_z(0.0, 0.0).expect("terrain at the origin");
    p.place_player([0.0, 0.0, t - 5000.0], 0.0, 0.0);
    let feet = p.player.as_ref().expect("a character").feet;
    assert!(p.ready_at(feet), "its cell is in: only the placement holds the rule back");
    assert_eq!(fall_rule(feet, p.terrain_z(feet[0], feet[1]), p.placed_at), FallRule::Stay);
    let start = centre(0, 0);
    p.placed_at = Some(start);
    assert_eq!(fall_rule(feet, p.terrain_z(feet[0], feet[1]), p.placed_at), FallRule::BackToPlaced(start, t));
}

/// The panic of #6655, as it happened: an index past the end of a node array of 32767
/// entries (`len 32767, index 32769`, parry's BVH refit while a cell was prepared).
fn bvh_overflow() -> ! {
    let nodes = vec![0u32; 32767];
    let i = std::hint::black_box(32769usize);
    std::hint::black_box(nodes[i]);
    unreachable!("index {i} is past the end")
}

/// [`fake_cell`], but preparing the cell east of the origin panics as #6655 did.
fn overflowing_cell(job: &Job) -> Prepared {
    if job.cell == PhysCell::Exterior(1, 0) {
        bvh_overflow();
    }
    fake_cell(job)
}

#[test]
fn a_panic_preparing_a_cell_skips_it_and_the_loader_lives_6655() {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let bad = PhysCell::Exterior(1, 0);
    // On the loader thread.
    let mut p = PhysState { fake: Some(overflowing_cell), loader: loader::Loader::default(), ..Default::default() };
    p.stream(&ctx, centre(0, 0), CELLS_PER_FRAME);
    p.finish_loading(&ctx);
    assert!(!p.loader.is_dead(), "the loader thread survives the panic");
    assert_eq!(p.cells.len(), 9, "every cell around is in, the bad one skipped");
    assert!(p.cells[&bad].refs.is_empty() && p.cells[&bad].surface.is_none(), "the bad cell holds nothing");
    assert!(!p.cells[&PhysCell::Exterior(0, 0)].refs.is_empty());
    // The loader still serves the cells asked for later.
    p.stream(&ctx, centre(2, 0), CELLS_PER_FRAME);
    p.finish_loading(&ctx);
    assert!(!p.loader.is_dead());
    assert!(p.cells.contains_key(&PhysCell::Exterior(3, 0)));
    // On the main thread (the player standing in the cell): skipped too, not a crash.
    let mut q = PhysState { fake: Some(overflowing_cell), loader: loader::Loader::manual(), ..Default::default() };
    q.load(&ctx, bad);
    assert!(q.cells[&bad].refs.is_empty());
}

#[test]
fn a_panic_building_smoothed_terrain_falls_back_to_the_stored_grid_6655() {
    let heights: Vec<f32> = (0..SIDE * SIDE).map(|i| ((i % SIDE) as f32 * 0.7).sin() * 90.0 + (i / SIDE) as f32 * 4.0).collect();
    let mut block: fnv_world::land_surface::Block = [[None; 3]; 3];
    block[1][1] = Some(&heights);
    let smoothed = || fnv_world::land_surface::Surface::smoothed(&block, fnv_world::land_surface::SmoothParams::DEFAULT).expect("heights");
    assert!(smoothed().side() > SIDE, "the default surface is subdivided");
    let params = PhysParams::default();
    let cell = PhysCell::Exterior(0, 0);
    // The smoothed mesh's build panics: the stored grid's goes in instead.
    let only_stored = |s: &fnv_world::land_surface::Surface| {
        if s.side() != SIDE {
            bvh_overflow();
        }
        PreparedTerrain::from_surface(&params, (0, 0), s)
    };
    let (surface, terrain) = prepare::terrain_guarded(cell, smoothed(), Some(&heights), only_stored);
    assert_eq!(surface.expect("a surface").side(), SIDE, "built on the LAND grid as stored");
    assert!(terrain.is_some());
    // Both panic: no ground, and no panic out of it.
    let (surface, terrain) = prepare::terrain_guarded(cell, smoothed(), Some(&heights), |_| bvh_overflow());
    assert!(surface.is_none() && terrain.is_none());
    // A build that works is used as it is.
    let (surface, terrain) = prepare::terrain_guarded(cell, smoothed(), Some(&heights), |s| PreparedTerrain::from_surface(&params, (0, 0), s));
    assert!(surface.expect("a surface").side() > SIDE && terrain.is_some());
}

/// Grub n' Gulp's figures (#6651): the terrain at 4176, the road deck's top at 4231 and the
/// navmesh under it at 4201.5 [observed: issue #6651].
const GNG_TERRAIN: f32 = 4176.0;
const GNG_DECK: f32 = 4231.0;
const GNG_NAVMESH: f32 = 4201.5;

/// A made-up exterior cell with no references and level terrain at [`GNG_TERRAIN`].
fn level_cell(job: &Job) -> Prepared {
    let heights = vec![GNG_TERRAIN; SIDE * SIDE];
    let PhysCell::Exterior(gx, gy) = job.cell else { panic!("exterior cells only") };
    let terrain = Some(PreparedTerrain::new(&PhysParams::default(), (gx, gy), &heights));
    Prepared { cell: job.cell, surface: Some(fnv_world::land_surface::Surface::stored(&heights)), terrain, refs: Vec::new(), times: LoadTimes::default() }
}

/// [`level_cell`] (0, 0) loaded, with a road deck at [`GNG_DECK`] over x, y 1000..3000: a
/// zero-thickness triangle mesh whose two triangles face up and down (as
/// HighwayEndCap01's do, #6651).
fn under_a_deck() -> PhysState {
    let (d, sim) = (play_data(), sim());
    let ctx = LoadCtx { d: &d, sim: &sim, data: None };
    let mut p = PhysState { fake: Some(level_cell), loader: loader::Loader::manual(), ..Default::default() };
    p.load(&ctx, PhysCell::Exterior(0, 0));
    assert_eq!(p.terrain_z(2000.0, 2000.0), Some(GNG_TERRAIN));
    let vertices = vec![[-1000.0, -1000.0, 0.0], [1000.0, -1000.0, 0.0], [1000.0, 1000.0, 0.0], [-1000.0, 1000.0, 0.0]];
    // The first faces up, the second down.
    let deck = Shape::TriMesh { vertices, triangles: vec![[0, 1, 2], [0, 2, 3]], materials: Vec::new() };
    box_at(&mut p, 0x0900_0020, [2000.0, 2000.0, GNG_DECK], LEVEL, CollisionObject { shape: deck.into(), ..object(0.0, Motion::Static) });
    p
}

/// An actor standing without a character at the navmesh's height under a road deck is
/// drawn on the deck (#6651); at furniture, under a table, under a high bridge or off the
/// deck it stays where its feet are.
#[test]
fn an_actor_standing_at_the_navmesh_under_a_road_deck_is_drawn_on_it() {
    use super::deck::{DECK_FOOT_GAP, DECK_REACH};
    let mut p = under_a_deck();
    for (id, (x, y)) in [(1, (1500.0, 1500.0)), (2, (2500.0, 2500.0))] {
        // Both triangles: the one facing up and the one facing down.
        let feet = [x, y, GNG_NAVMESH];
        let drawn = p.standing_drawn_feet(id, feet, true);
        assert!((drawn[2] - GNG_DECK).abs() < 0.01, "drawn on the deck: {drawn:?}");
        assert!((p.drawn_sink_of(id) - (GNG_NAVMESH - GNG_DECK)).abs() < 0.01, "raised: a negative sink");
        // At furniture: where its feet are.
        assert_eq!(p.standing_drawn_feet(10 + id, feet, false), feet);
    }
    // Off the deck: where its feet are.
    let off = [500.0, 500.0, GNG_NAVMESH];
    assert_eq!(p.standing_drawn_feet(3, off, true), off);
    // Feet more than the reach under the deck: under a bridge, not in it.
    let deep = [1500.0, 1500.0, GNG_DECK - DECK_REACH - 1.0];
    assert!(deep[2] - GNG_TERRAIN > DECK_FOOT_GAP);
    assert_eq!(p.standing_drawn_feet(4, deep, true), deep);
    // A table: its top 30 over the terrain, feet 2 over the terrain under it (on the floor).
    box_at(&mut p, 0x0900_0021, [3500.0, 3500.0, GNG_TERRAIN + 25.0], LEVEL, object(5.0, Motion::Static));
    let under_table = [3500.0, 3500.0, GNG_TERRAIN + 2.0];
    assert_eq!(p.standing_drawn_feet(5, under_table, true), under_table);
    // On the deck already: drawn on it, as a character's resting feet are.
    let on = [1500.0, 1500.0, GNG_DECK];
    assert_eq!(p.standing_drawn_feet(6, on, true), on);
}

/// Feet inside a closed slab (a box whose top is the deck) stand on its top (#6651).
#[test]
fn an_actor_standing_inside_a_closed_slab_is_drawn_on_its_top() {
    let (mut p, t) = steep();
    // A slab 30 thick over the slope at (2000, 2000), its top 55 over the terrain there.
    let slab = CollisionObject { shape: Shape::Box { half_extents: [200.0, 200.0, 15.0] }.into(), ..object(0.0, Motion::Static) };
    box_at(&mut p, 0x0900_0022, [2000.0, 2000.0, t + 40.0], LEVEL, slab);
    let feet = [2000.0, 2000.0, t + 30.0];
    let drawn = p.standing_drawn_feet(1, feet, true);
    assert!((drawn[2] - (t + 55.0)).abs() < 0.01, "{drawn:?} against the top {}", t + 55.0);
}

/// A ragdoll about to start straddling a road deck its lowest bone is under (a corpse
/// killed at the navmesh's height, #6651) is lifted whole onto the deck; one under a table
/// top, on the deck or standing on the floor under a low deck is not.
#[test]
fn a_ragdoll_started_straddling_a_road_deck_rises_onto_it() {
    use super::sinking::{SANK_NOTE, START_CLEARANCE};
    let mut p = under_a_deck();
    // Feet at the navmesh's height, the pelvis and the head over the deck.
    let pose = [(0, [1500.0, 1500.0, GNG_NAVMESH + 4.0]), (1, [1510.0, 1500.0, GNG_NAVMESH + 50.0]), (2, [1505.0, 1500.0, GNG_NAVMESH + 110.0])];
    let lift = p.lift_onto_deck(&pose, 0.0).expect("straddling the deck");
    assert_eq!(lift.index, 0);
    let foot_under = GNG_DECK - (GNG_NAVMESH + 4.0);
    assert!((lift.under - foot_under).abs() < 0.01, "{lift:?}");
    assert!((lift.up - (foot_under + START_CLEARANCE)).abs() < 0.01, "{lift:?}");
    assert!(lift.onto.starts_with("ref 09000020"), "{lift:?}");
    // The lift from under the terrain finds nothing: the pose is over the terrain.
    assert_eq!(p.lift_from_under(&pose, 0.0), None);
    // A saved pose only 10 under is left as it is.
    let saved = [(0, [1500.0, 1500.0, GNG_DECK - 10.0]), (1, [1510.0, 1500.0, GNG_DECK + 20.0])];
    assert_eq!(p.lift_onto_deck(&saved, SANK_NOTE), None);
    assert!(p.lift_onto_deck(&saved, 0.0).is_some());
    // Lying on the deck: nothing to do.
    let lying = [(0, [1500.0, 1500.0, GNG_DECK + 6.0]), (1, [1550.0, 1500.0, GNG_DECK + 8.0])];
    assert_eq!(p.lift_onto_deck(&lying, 0.0), None);
    // Under a table top 30 over the terrain, wholly under it: not lifted onto it.
    box_at(&mut p, 0x0900_0021, [3500.0, 3500.0, GNG_TERRAIN + 25.0], LEVEL, object(5.0, Motion::Static));
    let under_table = [(0, [3500.0, 3500.0, GNG_TERRAIN + 5.0]), (1, [3510.0, 3500.0, GNG_TERRAIN + 15.0])];
    assert_eq!(p.lift_onto_deck(&under_table, 0.0), None);
    // Standing on the floor with the head through a low shelf: its feet have footing.
    let through_shelf = [(0, [3500.0, 3500.0, GNG_TERRAIN + 5.0]), (1, [3505.0, 3500.0, GNG_TERRAIN + 60.0])];
    assert_eq!(p.lift_onto_deck(&through_shelf, 0.0), None);
}

/// Only actors marked drawn standing in the current frame are yielded by
/// [`PhysState::standing_drawn`]; cached sinks for undrawn actors stay kept without
/// showing up as drawn.
#[test]
fn standing_drawn_yields_only_actors_drawn_this_frame() {
    let mut p = PhysState::default();
    let here = [100.0, 200.0, 30.0];
    let away = [400.0, 500.0, 60.0];
    p.begin_standing_drawn();
    let drawn = p.standing_drawn_feet(1, here, true);
    p.mark_standing_drawn(1);
    let _ = p.standing_drawn_feet(2, away, true);
    let shown: Vec<_> = p.standing_drawn().collect();
    assert_eq!(shown, vec![(1, drawn)]);
    // Next frame: an actor not marked again drops out of `standing_drawn`.
    p.begin_standing_drawn();
    assert_eq!(p.standing_drawn().count(), 0);
}

#[test]
fn script_velocity_merges_axes_clamps_overlays_and_ignores_non_finite() {
    let mut sv = ScriptVelocity::default();
    assert!(sv.is_empty());

    // Merge X, Y, Z across separate calls in the same frame.
    assert!(sv.merge([Some(210.0), None, None]));
    assert!(sv.merge([None, Some(-140.0), None]));
    assert!(sv.merge([None, None, Some(320.0)]));
    assert_eq!(sv.axes, [Some(210.0), Some(-140.0), Some(320.0)]);
    assert_eq!(sv.horizontal(), [Some(210.0), Some(-140.0)]);

    // Non-finite inputs are ignored and do not overwrite valid axes.
    assert!(!sv.merge([Some(f32::NAN), Some(f32::INFINITY), Some(f32::NEG_INFINITY)]));
    assert_eq!(sv.axes, [Some(210.0), Some(-140.0), Some(320.0)]);

    // Overlay preserves unset axes from base and overrides set axes (0-step visibility).
    assert_eq!(sv.overlay([10.0, 20.0, 30.0]), [210.0, -140.0, 320.0]);
    assert_eq!(sv.vertical(), Some(320.0));

    // Dropping the horizontal axes (VATS holds the player) keeps the vertical one.
    let mut held = sv;
    assert!(held.drop_horizontal());
    assert_eq!(held.axes, [None, None, Some(320.0)]);
    assert!(!held.drop_horizontal(), "none left to drop");

    // Clamping: single axis clamps to MAX_CHAR_SPEED, diagonal overlay clamps hypot.
    assert!(sv.merge([Some(90_000.0), Some(4000.0), Some(-90_000.0)]));
    assert_eq!(sv.axes[0], Some(fnv_phys::MAX_CHAR_SPEED));
    assert_eq!(sv.axes[2], Some(-fnv_phys::MAX_CHAR_SPEED));
    let overlaid = sv.overlay([0.0; 3]);
    assert!((overlaid[0].hypot(overlaid[1]) - fnv_phys::MAX_CHAR_SPEED).abs() < 1.0, "{overlaid:?}");
    assert_eq!(overlaid[2], -fnv_phys::MAX_CHAR_SPEED);

    sv.clear();
    assert!(sv.is_empty());
}

#[test]
fn phys_state_apply_script_velocity_overlay_and_reset() {
    let mut p = PhysState::default();
    // Before characters exist, queries return None and apply returns false.
    assert_eq!(p.player_velocity(), None);
    assert!(!p.apply_script_velocity(FormId::PLAYER_REF.0, [Some(100.0), None, None]));

    let mut ch = p.world.add_character(FormId::PLAYER_REF.0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 10.0]);
    ch.velocity = [50.0, -25.0];
    ch.vertical_speed = 12.0;
    p.player = Some(ch);

    let npc_id = 0x7701;
    let mut npc_ch = p.world.add_character(npc_id, fnv_phys::CharacterParams::default(), [100.0, 0.0, 10.0]);
    npc_ch.velocity = [15.0, 20.0];
    npc_ch.vertical_speed = -5.0;
    let standing_height = npc_ch.params.height;
    p.npcs.insert(
        npc_id,
        NpcBody {
            prev_feet: npc_ch.feet,
            ch: npc_ch,
            velocity: [0.0; 2],
            script_vel: ScriptVelocity::default(),
            jump: false,
            sink: 0.0,
            lift: Default::default(),
            standing_height,
            sneak_crouch: false,
            step_accum: 0.0,
            last_step_dt: 0.0,
        },
    );

    assert_eq!(p.player_velocity(), Some([50.0, -25.0, 12.0]));
    assert!(p.apply_script_velocity(FormId::PLAYER_REF.0, [Some(220.0), None, None]));
    assert!(p.apply_script_velocity(FormId::PLAYER_REF.0, [None, Some(80.0), Some(290.0)]));
    assert_eq!(p.player_velocity(), Some([220.0, 80.0, 290.0]));

    assert!(p.apply_script_velocity(npc_id, [None, Some(-90.0), None]));
    assert_eq!(p.npc_velocity(npc_id), Some([15.0, -90.0, -5.0]));
    assert!(!p.apply_script_velocity(0x7799, [Some(10.0), None, None]));

    // place_player / arrive_player / reset clear pending player script velocity.
    p.place_player([0.0, 0.0, 10.0], 10.0, 10.0);
    assert!(p.player_script_vel.is_empty());

    p.apply_script_velocity(FormId::PLAYER_REF.0, [Some(180.0), None, None]);
    p.arrive_player([0.0, 0.0, 10.0]);
    assert!(p.player_script_vel.is_empty());

    p.apply_script_velocity(FormId::PLAYER_REF.0, [Some(180.0), None, None]);
    p.reset(Space::Exterior);
    assert!(p.player_script_vel.is_empty());
}
