//! Created references: which cell they belong to, what to draw, and the physics pose
//! written back to the simulation (no game data, no Bevy app).

use super::*;
use crate::phys::{CreatedBody, PhysState};
use fnv_collide::{CollisionObject, Motion, Shape};
use fnv_phys::{PhysParams, PhysWorld, RefPose};
use fnv_sim::world::{Snapshot, SNAPSHOT_FORMAT};
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use fnv_world::transform::{axis, max_diff, ref_angles};
use fnv_world::{Cell, Worldspace, CELL_SIZE};

const WORLD: u32 = 0x3C;
const CELL_00: u32 = 0x200; // exterior (0, 0)
const CELL_10: u32 = 0x201; // exterior (1, 0)
const CELL_INT: u32 = 0x202;
const OTHER_WORLD_CELL: u32 = 0x203;
const DROPPED: u32 = 0xFF00_0000;

fn index() -> WorldIndex {
    let mut ix = WorldIndex::default();
    for (id, world, grid) in [(CELL_00, Some(WORLD), Some((0, 0))), (CELL_10, Some(WORLD), Some((1, 0))), (CELL_INT, None, None), (OTHER_WORLD_CELL, Some(0x99), Some((0, 0)))] {
        ix.cells.insert(id, Cell { form_id: id, world, grid, ..Default::default() });
    }
    let mut ws = Worldspace { form_id: WORLD, ..Default::default() };
    ws.grid.insert((0, 0), CELL_00);
    ws.grid.insert((1, 0), CELL_10);
    ix.worldspaces.insert(WORLD, ws);
    ix
}

/// A state in no World, read from its saved form: its flags are private to `fnv-sim`.
fn state(cell: Option<u32>, pos: [f32; 3]) -> RefState {
    serde_json::from_value(serde_json::json!({
        "base": FormId(0x100),
        "cell": cell.map(FormId),
        "pos": pos,
        "rot": [0.0, 0.0, 0.0],
        "enabled": true,
        "deleted": false,
        "count": 1,
        "open": false,
    }))
    .expect("a whole saved state")
}

/// `s` with other flags, through its saved form as [`state`].
fn with_flags(s: &RefState, enabled: bool, deleted: bool) -> RefState {
    let mut saved = serde_json::to_value(s).expect("a state saves");
    saved["enabled"] = enabled.into();
    saved["deleted"] = deleted.into();
    serde_json::from_value(saved).expect("a whole saved state")
}

#[test]
fn zero_esp_created_props_follow_render_and_physics_residency() {
    use fnv_codemod::phase3b::{CODEMOD_INTERIOR_CELL_FORM_BASE as FIRST, CODEMOD_INTERIOR_CELL_FORM_END as END};

    let ix = index();
    for id in [FIRST, END - 1] {
        let prop = state(Some(id), [1.0, 2.0, 3.0]);
        let wanted = Placed::wanted(&ix, [(FormId(DROPPED), &prop)].into_iter());
        let loaded = |cell| cell == RenderCell::Interior(id);
        assert_eq!(plan(&wanted, &BTreeMap::new(), loaded).spawn, [DROPPED]);
        assert_eq!(plan(&wanted, &wanted, |_| false).despawn, [DROPPED]);
        assert_eq!(phys_cell(&ix, WORLD, Space::Interior(id), &prop), Some(PhysCell::Interior(id)));
        assert_eq!(phys_cell(&ix, WORLD, Space::Interior(CELL_INT), &prop), None);
        assert_eq!(phys_cell(&ix, WORLD, Space::Exterior, &prop), None);
    }
    for id in [FIRST - 1, END] {
        assert_eq!(render_cell(&ix, &state(Some(id), [0.0; 3])), None);
    }
}

#[test]
fn cells_of_a_created_reference() {
    let ix = index();
    // Outdoors: the grid square containing it, whatever cell the drop recorded.
    let s = state(Some(CELL_00), [CELL_SIZE + 10.0, 5.0, 0.0]);
    assert_eq!(render_cell(&ix, &s), Some(RenderCell::Exterior { world: WORLD, x: 1, y: 0 }));
    assert_eq!(phys_cell(&ix, WORLD, Space::Exterior, &s), Some(PhysCell::Exterior(1, 0)));
    assert_eq!(phys_cell(&ix, WORLD, Space::Interior(CELL_INT), &s), None, "not while the player is inside");
    // Another worldspace's cell is not this worldspace's square.
    let s = state(Some(OTHER_WORLD_CELL), [5.0, 5.0, 0.0]);
    assert_eq!(phys_cell(&ix, WORLD, Space::Exterior, &s), None);
    // Indoors: the interior, only while the player is in it.
    let s = state(Some(CELL_INT), [-5.0, 0.0, 0.0]);
    assert_eq!(render_cell(&ix, &s), Some(RenderCell::Interior(CELL_INT)));
    assert_eq!(phys_cell(&ix, WORLD, Space::Interior(CELL_INT), &s), Some(PhysCell::Interior(CELL_INT)));
    assert_eq!(phys_cell(&ix, WORLD, Space::Interior(0x777), &s), None);
    assert_eq!(phys_cell(&ix, WORLD, Space::Exterior, &s), None);
    // No cell, or one the index does not know: nowhere.
    assert_eq!(render_cell(&ix, &state(None, [0.0; 3])), None);
    assert_eq!(render_cell(&ix, &state(Some(0x999), [0.0; 3])), None);
}

#[test]
fn a_drop_becomes_a_spawn_and_a_take_a_despawn() {
    let ix = index();
    let int = RenderCell::Interior(CELL_INT);
    let mut s = state(Some(CELL_INT), [1.0, 2.0, 3.0]);
    let created = |s: &RefState| Placed::wanted(&ix, [(FormId(DROPPED), s)].into_iter());
    let loaded = |c: RenderCell| c == int;
    // Dropped in the loaded interior: drawn there, at the simulation's pose.
    let wanted = created(&s);
    assert_eq!(wanted[&DROPPED], Placed { cell: int, pos: [1.0, 2.0, 3.0], rot: [0.0; 3] });
    let p = plan(&wanted, &BTreeMap::new(), loaded);
    assert_eq!(p, Plan { spawn: vec![DROPPED], ..Default::default() });
    let drawn = wanted.clone();
    assert_eq!(plan(&wanted, &drawn, loaded), Plan::default(), "nothing to do once drawn");
    // It fell: the drawn pose follows.
    s.pos[2] = -20.0;
    s.rot = [0.1, 0.0, 0.0];
    assert_eq!(plan(&created(&s), &drawn, loaded), Plan { moved: vec![DROPPED], ..Default::default() });
    // Taken back: no longer wanted.
    let taken = with_flags(&s, true, true);
    assert!(created(&taken).is_empty());
    assert_eq!(plan(&created(&taken), &drawn, loaded), Plan { despawn: vec![DROPPED], ..Default::default() });
    // A disabled one is not drawn either.
    assert!(created(&with_flags(&s, false, false)).is_empty());
}

#[test]
fn a_shots_reference_is_neither_drawn_nor_collided() {
    // A shot's reference for scripts (`fnv_extender::nvse_proj`, #2186): its flying model is
    // `shot_fx`'s, so the reference itself is not a dropped item; one put back from a save
    // keeps the mark.
    let ix = index();
    let s = state(Some(CELL_INT), [1.0, 2.0, 3.0]);
    let mut saved = serde_json::to_value(&s).expect("a state saves");
    saved["shot"] = true.into();
    let shot: RefState = serde_json::from_value(saved).expect("a whole saved state");
    assert!(present(&s) && !present(&shot));
    assert!(Placed::wanted(&ix, [(FormId(DROPPED), &shot)].into_iter()).is_empty());
    let again: RefState = serde_json::from_value(serde_json::to_value(&shot).expect("saves")).expect("loads");
    assert!(again.shot);
    assert!(serde_json::to_value(&s).expect("saves").get("shot").is_none(), "not written for other references");
}

#[test]
fn cells_streaming_out_and_in_and_rolling_into_the_next_square() {
    let ix = index();
    let c10 = RenderCell::Exterior { world: WORLD, x: 1, y: 0 };
    let mut s = state(Some(CELL_00), [CELL_SIZE - 1.0, 10.0, 0.0]);
    let wanted = Placed::wanted(&ix, [(FormId(DROPPED), &s)].into_iter());
    // Its cell is not loaded: nothing to draw yet.
    assert_eq!(plan(&wanted, &BTreeMap::new(), |c| c == c10), Plan::default());
    // Drawn in (0, 0); the cell streams out: despawn, nothing spawned.
    let drawn = wanted.clone();
    assert_eq!(plan(&wanted, &drawn, |_| false), Plan { despawn: vec![DROPPED], ..Default::default() });
    // It rolls into (1, 0) while both are loaded: moved to the other cell's entity.
    s.pos[0] = CELL_SIZE + 1.0;
    let wanted = Placed::wanted(&ix, [(FormId(DROPPED), &s)].into_iter());
    assert_eq!(wanted[&DROPPED].cell, c10);
    assert_eq!(plan(&wanted, &drawn, |_| true), Plan { despawn: vec![DROPPED], spawn: vec![DROPPED], moved: vec![] });
}

fn object(motion: Motion, half: f32, body_transform: Iso) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform,
        motion,
        layer: fnv_phys::layers::CLUTTER,
        mass: 1.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: [half; 3] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    }
}

#[test]
fn the_body_pose_gives_back_the_reference_pose() {
    let mut w = PhysWorld::new(PhysParams::default());
    let angles = [0.3, -0.2, 1.0];
    let pose = RefPose { form_id: DROPPED, position: [10.0, 20.0, 30.0], rotation: ref_rotation(angles), scale: 1.0 };
    let local = Iso { translation: [1.0, 2.0, 3.0], rotation: axis(2, 0.5) };
    w.add_ref(&pose, &[object(Motion::Static, 2.0, local)]);
    let b = w.ref_bodies(DROPPED)[0];
    // The body is not at the reference's origin ...
    assert!((b.translation[0] - 10.0).abs() > 0.5);
    // ... but gives it back.
    let (pos, rot) = ref_pose_from_body(&b, &local, 1.0);
    for i in 0..3 {
        assert!((pos[i] - pose.position[i]).abs() < 1e-3, "{pos:?}");
    }
    assert!(max_diff(&rot, &pose.rotation) < 1e-5);
    assert!(max_diff(&ref_rotation(ref_angles(&rot)), &pose.rotation) < 1e-5);
}

#[test]
fn the_reference_pose_gives_back_the_body_pose() {
    let mut w = PhysWorld::new(PhysParams::default());
    let pose = RefPose { form_id: DROPPED, position: [10.0, 20.0, 30.0], rotation: ref_rotation([0.3, -0.2, 1.0]), scale: 1.5 };
    let local = Iso { translation: [1.0, 2.0, 3.0], rotation: axis(2, 0.5) };
    w.add_ref(&pose, &[object(Motion::Static, 2.0, local)]);
    let b = w.ref_bodies(DROPPED)[0];
    let (t, r) = body_pose_from_ref(pose.position, &pose.rotation, &local, pose.scale);
    for i in 0..3 {
        assert!((t[i] - b.translation[i]).abs() < 1e-3, "{t:?} {b:?}");
    }
    assert!(max_diff(&r, &b.rotation) < 1e-5);
}

/// A world holding one created reference (as a snapshot would restore it).
fn world_with(s: RefState) -> World<'static> {
    let forms: &'static FormStore = Box::leak(Box::default());
    let refs: &'static RefTable = Box::leak(Box::default());
    let snap = Snapshot {
        format: SNAPSHOT_FORMAT.into(),
        config: SimConfig::default(),
        rng_word_pos: "0".into(),
        next_dynamic: DROPPED + 1,
        refs: [(FormId(DROPPED), s)].into_iter().collect(),
        ..Default::default()
    };
    World::restore(forms, refs, &snap).unwrap()
}

#[test]
fn a_dynamic_drop_falls_settles_and_is_written_back() {
    let ix = index();
    // Dropped 30 above a floor whose top is at z 10, near the east edge of square (0, 0).
    let start = [CELL_SIZE - 40.0, 100.0, 40.0];
    let mut sim = world_with(state(Some(CELL_00), start));
    let mut phys = PhysState::default();
    let floor = RefPose { form_id: 0x500, position: [CELL_SIZE - 40.0, 100.0, 0.0], rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    phys.world.add_ref(&floor, &[object(Motion::Static, 10.0, Iso::IDENTITY).clone()]);
    // The collision body sits 2 above the reference's origin.
    let local = Iso { translation: [0.0, 0.0, 2.0], rotation: Iso::IDENTITY.rotation };
    let pose = RefPose { form_id: DROPPED, position: start, rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    phys.world.add_ref(&pose, &[object(Motion::Dynamic, 3.0, local)]);
    phys.created.insert(DROPPED, CreatedBody { local: Some(local), dynamic: true, start, added_at: 0.0, settled: false, marks: 0, rested_at: None, sank: false });
    let mut moved_once = false;
    for _ in 0..600 {
        phys.world.step();
        moved_once |= phys.settle_created(&ix, WORLD, &mut sim).contains(&DROPPED);
    }
    assert!(moved_once);
    let s = sim.peek(FormId(DROPPED)).unwrap().clone();
    // Body centre on the floor top + its half size; the reference 2 below its body.
    assert!((s.pos[2] - (10.0 + 3.0 - 2.0)).abs() < 1.0, "rests at {:?}", s.pos);
    // Straight down (rapier lets the box drift about a unit on landing).
    assert!((s.pos[0] - start[0]).abs() < 2.0 && (s.pos[1] - start[1]).abs() < 2.0, "fell straight: {:?}", s.pos);
    assert_eq!(s.cell, Some(FormId(CELL_00)));
    assert!(phys.created[&DROPPED].settled, "its body went to sleep");
    // When it came to rest is kept (`phys::sinking`, #2753); no terrain here, so no sinking.
    assert!(phys.created[&DROPPED].rested_at.is_some_and(|r| r > 0.0));
    assert!(!phys.created[&DROPPED].sank);
    // At rest nothing more is written, and the created items' change count
    // (`World::non_actor_created_gen`, what `sync_drawn` keys its plan on) stays: a pose
    // compared each frame is no change.
    let gen = sim.non_actor_created_gen();
    phys.world.step();
    assert!(phys.settle_created(&ix, WORLD, &mut sim).is_empty());
    assert_eq!(sim.non_actor_created_gen(), gen, "a resting item is not counted as changed");
    // A snapshot keeps where it came to rest.
    let again = World::restore(sim.forms, sim.placed, &sim.snapshot()).unwrap();
    assert_eq!(again.peek(FormId(DROPPED)).unwrap().pos, s.pos);
}

#[test]
fn a_body_that_moves_into_the_next_square_changes_cell() {
    let ix = index();
    let start = [CELL_SIZE - 1.0, 100.0, 40.0];
    let mut sim = world_with(state(Some(CELL_00), start));
    let mut phys = PhysState::default();
    let pose = RefPose { form_id: DROPPED, position: start, rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    // Not dynamic in the model: nothing is written back.
    phys.world.add_ref(&pose, &[object(Motion::Static, 3.0, Iso::IDENTITY)]);
    phys.created.insert(DROPPED, CreatedBody { local: Some(Iso::IDENTITY), dynamic: false, start, added_at: 0.0, settled: false, marks: 0, rested_at: None, sank: false });
    assert!(phys.settle_created(&ix, WORLD, &mut sim).is_empty());
    // Dynamic, with no floor, pushed east: written back with the new square's cell.
    phys.world.remove_ref(DROPPED);
    phys.world.add_ref(&pose, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    phys.created.get_mut(&DROPPED).unwrap().dynamic = true;
    phys.world.step();
    let mut pushed = pose;
    pushed.position[0] = CELL_SIZE + 5.0;
    phys.world.add_ref(&pushed, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    phys.world.step();
    assert_eq!(phys.settle_created(&ix, WORLD, &mut sim), vec![DROPPED]);
    assert_eq!(sim.peek(FormId(DROPPED)).unwrap().cell, Some(FormId(CELL_10)));
}

/// A drop put into a wall is pulled back in front of it, towards where it was dropped
/// from; one with a free way stays, and a drop that moved forgets where it came from (#6804).
#[test]
fn a_drop_put_into_a_wall_is_pulled_back_in_front_of_it() {
    let ix = index();
    // A wall whose near face is at y 150 (a box 20 thick round y 160).
    let mut phys = PhysState::default();
    let wall = RefPose { form_id: 0x500, position: [100.0, 160.0, 40.0], rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    phys.world.add_ref(&wall, &[object(Motion::Static, 10.0, Iso::IDENTITY)]);
    let from = [100.0, 100.0, 40.0];
    // Put 55 ahead, inside the wall: its box (half 3) ends 2 short of the face.
    let pose = RefPose { form_id: DROPPED, position: [100.0, 155.0, 40.0], rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    phys.world.add_ref(&pose, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    assert!(phys.pull_back_from_wall(DROPPED, from));
    let c = phys.world.ref_collision_middle(DROPPED).unwrap();
    assert!((c[1] - (150.0 - crate::phys::DROP_WALL_CLEARANCE - 3.0)).abs() < 0.1, "{c:?}");
    assert!((c[0] - 100.0).abs() < 1e-3 && (c[2] - 40.0).abs() < 1e-3, "{c:?}");
    // In front of the wall with room to spare: left where it is.
    assert!(!phys.pull_back_from_wall(DROPPED, from));
    phys.world.remove_ref(DROPPED);
    let free = RefPose { position: [100.0, 130.0, 40.0], ..pose };
    phys.world.add_ref(&free, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    assert!(!phys.pull_back_from_wall(DROPPED, from));
    // Beyond the wall: back in front of it.
    phys.world.remove_ref(DROPPED);
    let beyond = RefPose { position: [100.0, 200.0, 40.0], ..pose };
    phys.world.add_ref(&beyond, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    assert!(phys.pull_back_from_wall(DROPPED, from));
    assert!(phys.world.ref_collision_middle(DROPPED).unwrap()[1] < 150.0);
    // Written back once physics moves it, it forgets where it was dropped from.
    let mut s = state(Some(CELL_00), beyond.position);
    s.dropped_from = Some(from);
    let mut sim = world_with(s);
    phys.created.insert(DROPPED, CreatedBody { local: Some(Iso::IDENTITY), dynamic: true, start: beyond.position, added_at: 0.0, settled: false, marks: 0, rested_at: None, sank: false });
    phys.world.step();
    assert_eq!(phys.settle_created(&ix, WORLD, &mut sim), vec![DROPPED]);
    assert_eq!(sim.peek(FormId(DROPPED)).unwrap().dropped_from, None);
}

#[test]
fn falling_through_the_world_puts_it_back_without_collision() {
    let ix = index();
    let start = [100.0, 100.0, 40.0];
    let mut sim = world_with(state(Some(CELL_00), start));
    let mut phys = PhysState::default();
    let mut pose = RefPose { form_id: DROPPED, position: start, rotation: ref_rotation([0.0; 3]), scale: 1.0 };
    pose.position[2] = start[2] - crate::phys::CREATED_FELL_THROUGH - 100.0;
    phys.world.add_ref(&pose, &[object(Motion::Dynamic, 3.0, Iso::IDENTITY)]);
    phys.created.insert(DROPPED, CreatedBody { local: Some(Iso::IDENTITY), dynamic: true, start, added_at: 0.0, settled: false, marks: 0, rested_at: None, sank: false });
    phys.world.step();
    phys.settle_created(&ix, WORLD, &mut sim);
    assert!(!phys.has_collision(DROPPED));
    assert!(!phys.created.contains_key(&DROPPED));
    assert_eq!(sim.peek(FormId(DROPPED)).unwrap().pos, start);
}

#[test]
fn drops_in_another_worldspace_are_not_drawn_or_colliding() {
    let ix = index();
    // Dropped in WORLD's square (0, 0); the player then travels into worldspace 0x99,
    // whose square (0, 0) is loaded instead.
    let s = state(Some(CELL_00), [10.0, 10.0, 0.0]);
    let here = RenderCell::Exterior { world: 0x99, x: 0, y: 0 };
    let wanted = Placed::wanted(&ix, [(FormId(DROPPED), &s)].into_iter());
    assert_eq!(wanted[&DROPPED].cell, RenderCell::Exterior { world: WORLD, x: 0, y: 0 });
    assert_eq!(plan(&wanted, &BTreeMap::new(), |c| c == here), Plan::default());
    // Drawn before the travel: despawned when only the other worldspace is loaded.
    assert_eq!(plan(&wanted, &wanted, |c| c == here), Plan { despawn: vec![DROPPED], ..Default::default() });
    assert_eq!(phys_cell(&ix, 0x99, Space::Exterior, &s), None);
    assert_eq!(phys_cell(&ix, WORLD, Space::Exterior, &s), Some(PhysCell::Exterior(0, 0)));
}

/// A dropped modded weapon draws the third-person model of its mods; no mods (or no
/// weapon record) leaves the plain world model (weapon-mods.md §3 "In the world").
#[test]
fn a_dropped_modded_weapon_draws_its_mods_model() {
    let mut w = fnv_actor::records::Weapon {
        edid: None,
        model: Some(r"Weapons\2HandRifle\VarmintRifle.NIF".into()),
        anim_type: None,
        damage: 0,
        projectile: None,
        explosion_damage: 0.0,
        skill: None,
        embedded: false,
        non_playable: false,
        not_for_npcs: false,
        first_person: None,
        first_person_model: Some("1st.nif".into()),
        mod_models: Default::default(),
        mod_first_person: [None; 7],
        mod_first_person_models: Default::default(),
        held_world_model: None,
        grip: None,
        hide_backpack: false,
        no_first_person_is: false,
        addons: Vec::new(),
    };
    w.mod_models[1] = Some(r"Weapons\2HandRifle\VarmintRifleScp.NIF".into());
    assert_eq!(modded_model(Some(&w), 2).as_deref(), Some(r"meshes\weapons\2handrifle\varmintriflescp.nif"));
    // A combination without its own model: the plain MODL; never the first-person one.
    assert_eq!(modded_model(Some(&w), 4).as_deref(), Some(r"meshes\weapons\2handrifle\varmintrifle.nif"));
    assert_eq!(modded_model(Some(&w), 0), None);
    assert_eq!(modded_model(None, 2), None);
}

/// Issue #1617: created references go by the filter placed ones do. Markers and bases of
/// a type not drawn (PlaceAtMe of an explosion) draw nothing; items keep their models,
/// a modded weapon its mods' one, and the collision's model is not touched.
#[test]
fn a_created_marker_or_explosion_draws_nothing_and_items_their_models() {
    use crate::script_draw::tests::{play_over, record, sub, top};
    const HEADING: u32 = 0x100; // meshes\markerxheading.nif
    const IN_MARKERS: u32 = 0x101; // meshes\markers\...
    const CLUTTER: u32 = 0x102;
    const MINE_BLAST: u32 = 0x110;
    const CAN: u32 = 0x120;
    const RIFLE: u32 = 0x130;
    const NOTHING: u32 = 0x999;
    let string = |sig: &[u8; 4], s: &str| sub(sig, [s.as_bytes(), &[0]].concat());
    let play = play_over(&[
        top(b"STAT", &[record(b"STAT", 0, HEADING, &[string(b"MODL", "MarkerXHeading.NIF")]), record(b"STAT", 0, IN_MARKERS, &[string(b"MODL", "Markers\\Spot.NIF")]), record(b"STAT", 0, CLUTTER, &[string(b"MODL", "Clutter\\Rock.NIF")])].concat()),
        top(b"EXPL", &record(b"EXPL", 0, MINE_BLAST, &[string(b"MODL", "Effects\\ExplosionGrenadeFrag.NIF")])),
        top(b"MISC", &record(b"MISC", 0, CAN, &[string(b"MODL", "Clutter\\Can.NIF")])),
        top(b"WEAP", &record(b"WEAP", 0, RIFLE, &[string(b"MODL", "Weapons\\Rifle.NIF"), string(b"MWD2", "Weapons\\RifleScope.NIF")])),
    ]);
    for (base, why) in [(HEADING, "a marker by its file name"), (IN_MARKERS, "in the markers folder"), (MINE_BLAST, "an explosion")] {
        assert!(!draws_model(&play, FormId(base), 0), "{why}");
        assert!(model_path(&play, FormId(base), 0).is_some(), "{why}: physics still asks for its model");
    }
    assert!(draws_model(&play, FormId(CLUTTER), 0));
    assert!(draws_model(&play, FormId(CAN), 0));
    assert_eq!(model_path(&play, FormId(CAN), 0).as_deref(), Some(r"meshes\clutter\can.nif"));
    assert!(draws_model(&play, FormId(RIFLE), 0));
    assert_eq!(model_path(&play, FormId(RIFLE), 0).as_deref(), Some(r"meshes\weapons\rifle.nif"));
    assert!(draws_model(&play, FormId(RIFLE), 2));
    assert_eq!(model_path(&play, FormId(RIFLE), 2).as_deref(), Some(r"meshes\weapons\riflescope.nif"));
    // No record at all: left to the warning that has no model to draw.
    assert!(draws_model(&play, FormId(NOTHING), 0));
    assert!(model_path(&play, FormId(NOTHING), 0).is_none());
}

/// Drawing and add_created's collision path share created_model_path. These
/// metadata fixtures do not claim to load a NIF or create a collision body.
#[test]
fn temporary_scene_models_resolve_overrides_and_inherited_paths_consistently() {
    use crate::script_draw::tests::{play_over, record, sub, top};
    use fnv_sim::world::TemporarySceneBase;
    let string = |sig: &[u8; 4], s: &str| sub(sig, [s.as_bytes(), &[0]].concat());
    let play = play_over(&[
        top(b"STAT", &[record(b"STAT", 0, 0xD10, &[string(b"MODL", "owned\\original.nif")]), record(b"STAT", 0, 0xD11, &[string(b"MODL", "owned\\tree.spt")])].concat()),
        top(b"PROJ", &record(b"PROJ", 0, 0xD20, &[string(b"MODL", "owned\\projectile.nif")])),
        top(b"MSTT", &record(b"MSTT", 0, 0xD30, &[string(b"MODL", "owned\\movable.nif")])),
        top(b"MISC", &record(b"MISC", 0, 0xD40, &[
            string(b"FULL", "Authored Magazine"), string(b"MODL", "owned\\magazine.nif"),
            sub(b"DATA", [1u32.to_le_bytes(), 0.5f32.to_le_bytes()].concat()),
        ])),
    ]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let original = FormId(0xD10);
    assert_eq!(created_model_path(&play, &sim.world, original, None, 0).as_deref(), Some(r"meshes\owned\original.nif"));
    let cases = [
        // Isolate the reviewed original-SPT/replacement-NIF selector case first.
        (0xD11, Some("owned/replacement.nif"), Some(r"meshes\owned\replacement.nif"), true),
        (0xD10, None, Some(r"meshes\owned\original.nif"), true),
        (0xD10, Some("OWNED/Replacement.NIF"), Some(r"meshes\owned\replacement.nif"), true),
        (0xD10, Some(""), None, false),
        (0xD10, Some("owned/tree.spt"), None, false),
        (0xD10, Some("markers/own.nif"), Some(r"meshes\markers\own.nif"), false),
        (0xD11, None, None, false),
        (0xD20, Some("owned/projectile-visual.nif"), Some(r"meshes\owned\projectile-visual.nif"), true),
        (0xD30, None, Some(r"meshes\owned\movable.nif"), true),
        (0xD40, None, Some(r"meshes\owned\magazine.nif"), true),
        (0xD40, Some("owned/replacement-magazine.nif"), Some(r"meshes\owned\replacement-magazine.nif"), true),
        (0xD40, Some("markers/own.nif"), None, false),
    ];
    for (i, (base, path, expected, drawn)) in cases.into_iter().enumerate() {
        let original = FormId(base);
        let alias = FormId(0xFF00_F000 + i as u32);
        let placed = sim.world.place_temporary_scene_base(alias, TemporarySceneBase { original, model_override: path.map(str::to_string) }, None, [0.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(sim.world.peek(placed).unwrap().base, alias);
        assert_eq!(created_model_path(&play, &sim.world, alias, Some(placed), 0).as_deref(), expected);
        assert_eq!(created_draws_model(&play, &sim.world, alias, Some(placed), 0), drawn);
        if base == 0xD40 {
            // With no asset data, add_created can distinguish an admitted path
            // awaiting collision from a path rejected before loading.
            let mut physics = crate::phys::PhysState::default();
            let ctx = crate::phys::LoadCtx { d: &play, sim: &sim, data: None };
            assert!(!physics.add_created(&ctx, placed.0));
            let count = if drawn { "awaiting_collision" } else { "created_no_model" };
            assert_eq!(physics.stats.counts.get(count), Some(&1));
        }
        if base == 0xD40 && drawn {
            assert_eq!(
                crate::activate::describe(&sim, play.index, placed.0),
                Some(("Authored Magazine".into(), crate::activate::outcome::Action::Take { count: 1 })),
            );
        }
    }
}

/// One clone placed twice with a model change between (#9132, B42 Loot's hand item):
/// each reference draws, and collides with, the model it was placed with.
#[test]
fn a_clone_placed_again_after_a_model_change_draws_each_placement_s_own_model() {
    use crate::script_draw::tests::{play_over, record, sub, top};
    use fnv_sim::world::TemporarySceneBase;
    let string = |sig: &[u8; 4], s: &str| sub(sig, [s.as_bytes(), &[0]].concat());
    let play = play_over(&[top(b"PROJ", &[record(b"PROJ", 0, 0xD20, &[string(b"MODL", "owned\\projectile.nif")]), record(b"PROJ", 0, 0xD21, &[string(b"MODL", "owned\\other.nif")])].concat())]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let (alias, original) = (FormId(0xFF00_F100), FormId(0xD20));
    let place = |sim: &mut crate::sim::SimState, path: &str| {
        sim.world.place_temporary_scene_base(alias, TemporarySceneBase { original, model_override: Some(path.into()) }, None, [0.0; 3], [0.0; 3], 1).unwrap()
    };
    let first = place(&mut sim, "owned/book.nif");
    let second = place(&mut sim, "owned/grenade.nif");
    assert_eq!(created_model_path(&play, &sim.world, alias, Some(first), 0).as_deref(), Some(r"meshes\owned\book.nif"));
    assert_eq!(created_model_path(&play, &sim.world, alias, Some(second), 0).as_deref(), Some(r"meshes\owned\grenade.nif"));
    assert_eq!(created_model_path(&play, &sim.world, alias, None, 0).as_deref(), Some(r"meshes\owned\grenade.nif"), "the next placement's model");
    assert!(created_draws_model(&play, &sim.world, alias, Some(first), 0) && created_draws_model(&play, &sim.world, alias, Some(second), 0));
    // Another original under the same alias is still refused.
    assert!(sim.world.place_temporary_scene_base(alias, TemporarySceneBase { original: FormId(0xD21), model_override: None }, None, [0.0; 3], [0.0; 3], 1).is_err());
}

#[test]
fn pending_spawn_keeps_dropped_sync_cache_open_until_model_loads() {
    let key_before_spawn = DroppedSyncKey { epoch: 1, non_actor_gen: 7, cell_count: 1, cell_sig: 0x1234, drawn_len: 0 };
    // Model still loading or missing during spawn: cache must stay None so the next frame retries.
    let last_sync = next_sync_key(true, key_before_spawn);
    assert_eq!(last_sync, None);
    assert_ne!(last_sync, Some(key_before_spawn));

    // Once the model becomes available and spawns (drawn_len increments, pending_spawn = false),
    // the key is recorded and subsequent unchanged frames hit the cache.
    let key_after_spawn = DroppedSyncKey { drawn_len: 1, ..key_before_spawn };
    let cached = next_sync_key(false, key_after_spawn);
    assert_eq!(cached, Some(key_after_spawn));
}

#[test]
fn ash_and_goo_piles_are_static_whatever_their_model_says() {
    for pile in ["DefaultAshPile1", "DefaultAshPile2", "defaultgoopile01", "DEFAULTASHPILE3"] {
        assert!(is_static_pile(Some(pile)), "{pile}");
    }
    for other in ["Ash", "AshPileClutter", "BottleCap", ""] {
        assert!(!is_static_pile(Some(other)), "{other}");
    }
    assert!(!is_static_pile(None));
}

/// The up axis of a reference at angles `rot`.
fn up_of(rot: [f32; 3]) -> [f32; 3] {
    let m = ref_rotation(rot);
    [m[2], m[5], m[8]]
}

/// A pile is tilted so its up axis is the ground's normal, at most `PILE_MOST_TILT`, and
/// keeps its heading; level ground leaves it as it was made (#7150).
#[test]
fn a_pile_tilts_to_the_ground_it_lies_on() {
    use crate::phys::{pile_tilt, PILE_MOST_TILT};
    let made = [0.0, 0.0, 1.2];
    assert_eq!(pile_tilt(made, [0.0, 0.0, 1.0]), made);
    assert_eq!(pile_tilt(made, [0.0, 0.0, 0.0]), made);
    assert_eq!(pile_tilt(made, [0.3, 0.0, -0.9]), made);
    // 20 degrees, sloping down towards -x and -y.
    let a = 20f32.to_radians();
    let n = [a.sin() * 0.6, a.sin() * 0.8, a.cos()];
    let up = up_of(pile_tilt(made, n));
    for i in 0..3 {
        assert!((up[i] - n[i]).abs() < 1e-4, "{up:?} {n:?}");
    }
    // Its forward axis, seen from above, still points the way it was made.
    let (m0, m1) = (ref_rotation(made), ref_rotation(pile_tilt(made, n)));
    let (f0, f1) = ([m0[1], m0[4]], [m1[1], m1[4]]);
    let cross = f0[0] * f1[1] - f0[1] * f1[0];
    assert!(cross.abs() < 0.05, "heading kept: {f0:?} {f1:?}");
    // A near wall under its middle tilts it only `PILE_MOST_TILT`.
    let up = up_of(pile_tilt(made, [0.98, 0.0, 0.2]));
    assert!((up[2].acos() - PILE_MOST_TILT).abs() < 1e-4, "{up:?}");
    assert!(up[0] > 0.0 && up[1].abs() < 1e-4, "{up:?}");
}

/// Only a pile's heading counts: tilting a tilted pile to the same ground gives the same
/// pose, so a grounded pile saved and loaded is not tilted further; a tilted pile on level
/// ground lies level (#7150).
#[test]
fn tilting_a_pile_again_gives_the_same_pose() {
    use crate::phys::pile_tilt;
    let same = |a: [f32; 3], b: [f32; 3]| max_diff(&ref_rotation(a), &ref_rotation(b)) < 1e-4;
    let a = 20f32.to_radians();
    for n in [[a.sin() * 0.6, a.sin() * 0.8, a.cos()], [0.98, 0.0, 0.2], [0.0, -0.3, 0.95]] {
        for made in [[0.0, 0.0, 1.2], [0.0, 0.0, -2.9], [0.2, -0.1, 0.4]] {
            let once = pile_tilt(made, n);
            let twice = pile_tilt(once, n);
            assert!(same(once, twice), "{made:?} on {n:?}: {once:?} then {twice:?}");
            assert!(same(pile_tilt(twice, n), once));
        }
    }
    // Made leaning, on level ground: level, its heading kept.
    let level = pile_tilt([0.2, -0.1, 0.4], [0.0, 0.0, 1.0]);
    let up = up_of(level);
    assert!(up[2] > 1.0 - 1e-5, "{up:?}");
    let (m0, m1) = (ref_rotation([0.2, -0.1, 0.4]), ref_rotation(level));
    let (f0, f1) = ([m0[1], m0[4]], [m1[1], m1[4]]);
    assert!((f0[0] * f1[1] - f0[1] * f1[0]).abs() < 0.05 && f0[0] * f1[0] + f0[1] * f1[1] > 0.0, "heading kept: {f0:?} {f1:?}");
}

/// An ash or goo pile is put on the ground under it, on the bare surface and tilted to
/// it, and given back to the simulation; with nothing under it, it stays (#7150).
#[test]
fn a_pile_is_put_on_the_ground_under_it() {
    use crate::phys::{PILE_GROUND_BELOW, PILE_MOST_TILT};
    let mut phys = PhysState::default();
    // A slab 100 thick, its middle at (100, 100, 0), tilted: its top a slope through (100, 100, 50 / cos).
    let slab_rot = [0.25, -0.1, 0.0];
    let slab = RefPose { form_id: 0x500, position: [100.0, 100.0, 0.0], rotation: ref_rotation(slab_rot), scale: 1.0 };
    phys.world.add_ref(&slab, &[object(Motion::Static, 50.0, Iso::IDENTITY)]);
    phys.world.update_queries();
    let n = up_of(slab_rot);
    let top = 50.0 / n[2];
    // Made in the air above the slope, and made with its feet a little into it.
    for z in [top + 40.0, top - 5.0] {
        let (pos, rot) = phys.pile_on_ground(DROPPED, [100.0, 100.0, z], [0.0, 0.0, 0.7]).expect("ground under it");
        assert!((pos[2] - top).abs() < 0.05 && pos[0] == 100.0 && pos[1] == 100.0, "{pos:?}, the top at {top}");
        let up = up_of(rot);
        assert!(n[2].acos() < PILE_MOST_TILT);
        for i in 0..3 {
            assert!((up[i] - n[i]).abs() < 1e-3, "{up:?} {n:?}");
        }
    }
    // Nothing under it within reach: none.
    assert_eq!(phys.pile_on_ground(DROPPED, [100.0, 100.0, top + PILE_GROUND_BELOW + 50.0], [0.0; 3]), None);
    assert_eq!(phys.pile_on_ground(DROPPED, [5000.0, 100.0, 0.0], [0.0; 3]), None);
    // Grounded again (a save loaded: a new physics state sees the saved pose): the same pose.
    let (pos, rot) = phys.pile_on_ground(DROPPED, [100.0, 100.0, top + 40.0], [0.0, 0.0, 0.7]).unwrap();
    let (pos2, rot2) = phys.pile_on_ground(DROPPED, pos, rot).unwrap();
    assert!((pos2[2] - pos[2]).abs() < 0.05 && pos2[0] == pos[0] && pos2[1] == pos[1], "{pos:?} then {pos2:?}");
    assert!(max_diff(&ref_rotation(rot), &ref_rotation(rot2)) < 1e-4, "{rot:?} then {rot2:?}");
    // The simulation takes the place.
    let mut sim = world_with(state(Some(CELL_00), [100.0, 100.0, top + 40.0]));
    let (pos, rot) = phys.pile_on_ground(DROPPED, [100.0, 100.0, top + 40.0], [0.0; 3]).unwrap();
    phys.pile_grounds.push((DROPPED, pos, rot));
    assert_eq!(phys.write_pile_grounds(&mut sim), vec![DROPPED]);
    let s = sim.peek(FormId(DROPPED)).unwrap();
    assert_eq!((s.pos, s.rot), (pos, rot));
    assert!(phys.pile_grounds.is_empty());
    assert!(phys.write_pile_grounds(&mut sim).is_empty());
}
