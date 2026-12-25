//! Followers brought out of a door beside the player (#5860, #9224): synthetic rooms, the
//! player at the origin looking north, the follower put 160 units to the left.

use super::{Clock, Core, Residents};
use crate::outfits::tests::{actor_forms, empty_world_data, game, OTHER};
use fnv_game::Game;
use fnv_nav::record::{NavMeshRecord, Triangle};
use fnv_nav::{NavGraph, Space};
use fnv_sim::FormId;
use nvf_play::phys::cells::{PhysCell, Space as PhysSpace};
use nvf_play::phys::PhysState;

const CELL: u32 = 0x810;
/// Where the game puts the first follower: to the player's left at the door marker's
/// height, here 33 units over the ground as in the report of #9224.
const LEFT: [f32; 3] = [-160.0, 0.0, 33.0];

type Box3 = ([f32; 3], [f32; 3]);
/// Ground whose top is at z 0.
const GROUND: Box3 = ([0.0, 0.0, -10.0], [600.0, 600.0, 10.0]);

/// A flat navmesh at z 0, 1,200 units square, that knows nothing of what stands on it.
fn nav() -> NavGraph {
    let mesh = NavMeshRecord {
        form_id: 0x830,
        vertices: vec![[-600.0, -600.0, 0.0], [600.0, -600.0, 0.0], [600.0, 600.0, 0.0], [-600.0, 600.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1, -1, 1], flags: 0, cover: 0 }, Triangle { v: [0, 2, 3], edges: [0, -1, -1], flags: 0, cover: 0 }],
        ..Default::default()
    };
    NavGraph::assemble(&[(&mesh, Some(CELL), Some(Space::Interior(CELL)))])
}

/// The cell's collision with the player standing at the origin.
fn phys(boxes: &[Box3]) -> PhysState {
    let mut phys = PhysState::default();
    phys.space = PhysSpace::Interior(CELL);
    phys.cells.insert(PhysCell::Interior(CELL), Default::default());
    for (i, (center, half)) in boxes.iter().enumerate() {
        assert!(phys.world.add_static_box(0x900 + i as u32, *center, *half));
    }
    phys.arrive_player([0.0, 0.0, 1.0]);
    phys
}

struct Scene {
    game: Game<'static>,
    core: Core,
    nav: NavGraph,
    follower: FormId,
}

/// The follower just brought along to `at`.
fn scene(at: [f32; 3]) -> Scene {
    let forms = Box::leak(Box::new(actor_forms(vec![])));
    let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
    let mut game = game(fnv_sim::World::new(forms, refs, Default::default()));
    let cell = FormId(CELL);
    let follower = game.world.place(OTHER, Some(cell), at, [0.0; 3], 1).unwrap();
    game.set_actor_place(FormId::PLAYER_REF, Some(cell), [0.0, 0.0, 0.0], 0.0).unwrap();
    let mut residents = Residents::build(&empty_world_data(), &[], Clock { hour: Some(12.0), days_passed: Some(0.0), rate: 0.0 }, 100.0, true).unwrap();
    residents.core.ai.add(&game, follower).unwrap();
    game.teleported.insert(follower);
    game.brought_along.insert(follower);
    Scene { game, core: residents.core, nav: nav(), follower }
}

impl Scene {
    fn take(&mut self, phys: &mut PhysState) -> [f32; 3] {
        self.core.take_moved(&mut self.game, true, &self.nav, Some(phys));
        let at = self.game.world.peek(self.follower).unwrap().pos;
        assert_eq!(self.core.ai.agents[&self.follower].walker.feet, at, "the AI goes on from there");
        assert!(self.game.brought_along.is_empty() && self.game.teleported.is_empty());
        at
    }
}

/// `at` is on the ground with room for the follower, who can walk from there to beside the
/// player.
fn can_follow(phys: &mut PhysState, id: FormId, at: [f32; 3]) {
    assert!(at[2].abs() < 6.0, "on the navmesh, at its height: {at:?}");
    assert!(phys.add_npc(id.0, at));
    let feet = phys.npc_spot(id.0, at).unwrap_or_else(|e| panic!("room for its body at {at:?}: {e:?}"));
    assert!((feet[2] - at[2]).abs() < 6.0, "{feet:?}");
    // It walks towards the player until it is close.
    for _ in 0..240 {
        let b = phys.npcs.get_mut(&id.0).unwrap();
        let (dx, dy) = (-b.ch.feet[0], -b.ch.feet[1]);
        let left = dx.hypot(dy);
        if left < 60.0 {
            return;
        }
        let velocity = [100.0 * dx / left, 100.0 * dy / left];
        let mut ch = phys.npcs.remove(&id.0).unwrap();
        phys.world.move_character(&mut ch.ch, fnv_phys::CharacterInput { velocity, ..Default::default() });
        phys.npcs.insert(id.0, ch);
    }
    panic!("it never got to the player from {at:?}: {:?}", phys.npcs[&id.0].ch.feet);
}

/// #9224: the place beside a cliff's door is inside the rock, over a navmesh that runs on
/// under it.
#[test]
fn a_follower_is_not_put_in_the_rock_beside_a_cliffs_door() {
    let mut s = scene(LEFT);
    // The cliff to the left, from 60 units off the player.
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let at = s.take(&mut p);
    assert!(at[0] > -60.0, "out of the rock: {at:?}");
    can_follow(&mut p, s.follower, at);
}

/// A place with room behind a wall is none: the follower could not walk after the player.
#[test]
fn a_follower_is_not_put_behind_a_wall() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND, ([-80.0, 0.0, 100.0], [2.0, 600.0, 100.0])]);
    let at = s.take(&mut p);
    assert!(at[0] > -78.0, "on the player's side: {at:?}");
    can_follow(&mut p, s.follower, at);
}

/// In the open the follower keeps its place beside the player, on the ground.
#[test]
fn a_follower_in_the_open_is_put_on_the_ground_where_it_was() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND]);
    let at = s.take(&mut p);
    assert_eq!([at[0], at[1]], [LEFT[0], LEFT[1]]);
    can_follow(&mut p, s.follower, at);
}

/// The game moves the player before the physics has loaded the far side: the follower is
/// tried once it has.
#[test]
fn a_followers_body_is_tried_once_the_place_is_loaded() {
    let mut s = scene(LEFT);
    let mut before = PhysState::default();
    before.space = PhysSpace::Interior(0x999);
    assert_eq!(s.take(&mut before), LEFT, "nothing is known of the place yet");
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let at = s.take(&mut p);
    can_follow(&mut p, s.follower, at);
    // Only once.
    assert_eq!(s.take(&mut p), at);
    // One that has gone elsewhere meanwhile is left there.
    let mut s = scene(LEFT);
    s.take(&mut before);
    let away = [-260.0, 0.0, 0.0];
    s.game.world.get(s.follower).unwrap().pos = away;
    s.game.teleported.insert(s.follower);
    assert_eq!(s.take(&mut phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])])), away);
}

/// With no room anywhere it is on the navmesh, not over it.
#[test]
fn a_follower_with_no_room_anywhere_is_put_on_the_navmesh() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND, ([0.0, 0.0, 200.0], [500.0, 500.0, 195.0])]);
    assert_eq!(s.take(&mut p), [LEFT[0], LEFT[1], 0.0]);
}

/// Two followers do not take the same place, and one off the navmesh is still moved onto
/// it with no physics at all (#5860).
#[test]
fn followers_keep_apart_and_come_onto_the_navmesh_without_physics() {
    let mut s = scene(LEFT);
    let second = s.game.world.place(OTHER, Some(FormId(CELL)), [160.0, 0.0, 33.0], [0.0; 3], 1).unwrap();
    s.core.ai.add(&s.game, second).unwrap();
    s.game.teleported.insert(second);
    s.game.brought_along.insert(second);
    // Rock on both sides: both have to go somewhere else.
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0]), ([260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let a = s.take(&mut p);
    let b = s.game.world.peek(second).unwrap().pos;
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= 64.0, "{a:?} {b:?}");
    let mut s = scene([-700.0, 0.0, 0.0]);
    s.core.take_moved(&mut s.game, true, &s.nav, None);
    assert_eq!(s.game.world.peek(s.follower).unwrap().pos, [-160.0, 0.0, 0.0]);
}
