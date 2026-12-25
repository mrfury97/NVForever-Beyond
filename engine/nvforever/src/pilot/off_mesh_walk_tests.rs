use super::*;
use bevy::ecs::system::SystemState;
use fnv_nav::record::{NavMeshRecord, Triangle};

const CELL: FormId = FormId(1);
const SPACE: Space = Space::Interior(CELL.0);
const START: [f32; 3] = [-32.0, 0.0, 100.0];
const GOAL: Place = Place { space: SPACE, pos: [192.0, 0.0, 0.0] };

fn snap_ground(top: f32, shell: f32) -> PhysState {
    use fnv_collide::{CollisionObject, Iso, Motion, Shape};
    let mut phys = PhysState::default();
    let box_shape = CollisionObject {
        node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
        motion: Motion::Static, layer: fnv_phys::layers::STATIC, mass: 0.0, friction: 0.5,
        restitution: 0.0, shape: Shape::Box { half_extents: [64.0, 64.0, 5.0] }.into(),
        shell, material: None, wind: false,
    };
    phys.world.add_ref(&fnv_phys::RefPose {
        form_id: 0x100, position: [0.0, 0.0, top - 5.0], rotation: Iso::IDENTITY.rotation, scale: 1.0,
    }, &[box_shape]);
    phys
}


fn with_walk(top: f32, shell: f32, test: impl FnOnce(&mut Pilot, &mut Walk, &mut Hands<'_, '_>)) {
    let mesh = NavMeshRecord {
        form_id: 2,
        vertices: vec![[0.0, -256.0, 0.0], [512.0, 0.0, 0.0], [0.0, 256.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1; 3], flags: 0, cover: 0 }],
        ..Default::default()
    };
    let mut nav = crate::nav::NavState::without_graph();
    nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&mesh, Some(CELL.0), Some(SPACE))]));
    let mut script = nvf_play::script::fixtures::over_plugins(&[]);
    let game = &mut script.rt.as_mut().unwrap().game;
    let start = START;
    let mut phys = snap_ground(top, shell);
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState {
        forms,
        refs,
        world: fnv_sim::World::new(forms, refs, Default::default()),
    };
    std::mem::swap(&mut game.world, &mut sim.world);

    let mut app = App::new();
    app.add_message::<nvf_play::wait::OpenWait>()
        .add_message::<nvf_play::wait::WaitInput>()
        .add_message::<nvf_play::terminal::TerminalInput>()
        .add_message::<TravelRequest>()
        .add_message::<nvf_play::world_sounds::Activated>();
    let mut writers = SystemState::<(
        MessageWriter<nvf_play::wait::OpenWait>,
        MessageWriter<nvf_play::wait::WaitInput>,
        MessageWriter<nvf_play::terminal::TerminalInput>,
        MessageWriter<TravelRequest>,
        MessageWriter<nvf_play::world_sounds::Activated>,
    )>::new(app.world_mut());
    let (mut wait_open, mut wait_input, mut terminal_input, mut travel, mut activated) =
        writers.get_mut(app.world_mut()).unwrap();
    let mut hands = Hands {
        script: &mut script,
        sim: &mut sim,
        phys: &mut phys,
        player: &mut Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 0.0,
            feet: start,
            body_eye: None,
            body_view: None,
            placed: None,
        },
        intent: &mut MoveIntent::default(),
        control: &mut PlayerControl::default(),
        locks: &ControlLocks::default(),
        location: &Location {
            world: 0,
            interior: Some(CELL.0),
        },
        target: &Target::default(),
        nav: Some(&nav),
        world: &crate::outfits::tests::empty_world_data(),
        doors: &nvf_play::doors::Doors::default(),
        in_menu: false,
        wait_menu: &nvf_play::wait::WaitMenu::default(),
        wait_open: &mut wait_open,
        wait_input: &mut wait_input,
        terminal: &nvf_play::terminal::TerminalScreen::default(),
        terminal_input: &mut terminal_input,
        travel: &mut travel,
        activated: &mut activated,
        combat: None,
        object_hits: None,
        hud: None,
        next_state: None,
        dt: 0.0,
    };
    let mut pilot = Pilot::new(vec![], None, false);
    let mut route = walk_to(GOAL, None, 12.0, 0.0, start);
    assert!(nav.graph.locate(SPACE, start, 96.0).is_none());
    test(&mut pilot, &mut route, &mut hands);
}

#[test]
fn raised_support_replans_from_the_landing_and_does_not_snap_there_again() {
    // The ray can hit this raised support within its upward reach. Its synthetic
    // contact shell leaves the resulting feet outside the walk's 96-unit navmesh guard.
    with_walk(40.0, 70.0, |pilot, route, hands| {
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        let landed = hands.feet();
        assert!((landed[2] - 110.0).abs() < 1.0);
        assert_eq!(landed[0], 0.0);
        assert_eq!(route.rejected_snap.map(|p| p.pos), Some(landed));
        assert_eq!(pilot.walked_from.map(|p| p.pos), Some(landed));
        assert!(route.follower.is_some());

        // Force another route search at the same feet. A second placement would ground
        // the character again, since the support is still there.
        route.follower = None;
        hands.phys.player.as_mut().unwrap().grounded = false;
        assert!(hands.nav.unwrap().graph.locate(SPACE, landed, 96.0).is_none());
        pilot.now = 0.1;
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert!(!hands.phys.player.as_ref().unwrap().grounded);
        assert_eq!(pilot.walked_from.map(|p| p.pos), Some(landed));
        assert!(route.follower.is_some());
    });
}

#[test]
fn valid_ground_snap_resumes_the_walk_on_the_next_frame() {
    with_walk(0.0, 0.0, |pilot, route, hands| {
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        let landed = hands.feet();
        assert!(landed[2].abs() <= OFF_MESH_PUT);
        assert!(route.rejected_snap.is_none());
        assert!(route.follower.is_none());

        pilot.now = 0.1;
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert_eq!(pilot.walked_from.map(|p| p.pos), Some(landed));
        assert!(route.follower.is_some());
    });
}
