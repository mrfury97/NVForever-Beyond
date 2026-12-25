//! VATS holds the player where they stand while it plays its attacks (#8919,
//! docs/design/vats-mode.md §11.9): opened at a run, at a walk or standing, with Movement
//! Inertia on, the player does not glide, nor is carried by a ranged attack's clip travel
//! or knocked back.

use super::{step, vats_hold, Lunge, MoveIntent, MoveSpeeds, NoClip, Player, Status};
use crate::phys::PhysState;
use crate::vats_mode::{Phase, VatsMode};
use bevy::prelude::*;
use std::time::Duration;

/// A flat exterior cell with the player standing in it, stepped by `player::step`, with
/// Movement Inertia on (the glide that outlasts the keys).
fn scene() -> App {
    use crate::phys::{cells::PhysCell, LoadedCell};
    let mut phys = PhysState::default();
    phys.cells.insert(PhysCell::Exterior(0, 0), LoadedCell { refs: Vec::new(), surface: None });
    phys.world.add_terrain((0, 0), &vec![0.0; fnv_world::land::SIDE.pow(2)]);
    let feet = phys.arrive_player([2048.0, 2048.0, 0.0]).feet;
    let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet, body_eye: None, body_view: None, placed: None };
    let mut app = App::new();
    app.insert_resource(State::new(crate::PlayState::Playing))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .insert_resource(MoveSpeeds { walk: 77.0, run: 308.0 })
        .insert_resource(player)
        .insert_resource(phys)
        .insert_resource(crate::inertia::MovementInertia::switched(true))
        .init_resource::<Time>()
        .init_resource::<MoveIntent>()
        .init_resource::<Status>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .init_resource::<NoClip>()
        .init_resource::<Lunge>()
        .add_message::<crate::rumble::Landed>()
        .add_message::<crate::falls::Fell>()
        .add_message::<super::jump_event::JumpStarted>()
        .add_systems(Update, step);
    app
}

fn feet(app: &App) -> [f32; 3] {
    app.world().resource::<PhysState>().player.as_ref().unwrap().feet
}

fn ticks(app: &mut App, n: usize) -> [f32; 3] {
    for _ in 0..n {
        let dt = app.world().resource::<PhysState>().world.params.dt;
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(dt));
        app.update();
    }
    feet(app)
}

fn across(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A style's name and the mode it plays in.
type Style = (&'static str, fn() -> VatsMode);

#[derive(Clone, Copy, Debug)]
enum Gait {
    Run,
    Walk,
    Stand,
}

/// Move at `gait` for a second, then let go of the keys with `vats` on (as VATS clears
/// them), and play a second and a half: how far the player went after letting go.
fn after_letting_go(gait: Gait, vats: Option<VatsMode>, push: bool) -> f32 {
    let mut app = scene();
    let (forward, walk) = match gait {
        Gait::Run => (1.0, false),
        Gait::Walk => (1.0, true),
        Gait::Stand => (0.0, false),
    };
    {
        let mut i = app.world_mut().resource_mut::<MoveIntent>();
        (i.forward, i.walk) = (forward, walk);
    }
    ticks(&mut app, 60);
    if let Some(v) = vats {
        app.insert_resource(v);
    }
    {
        let mut i = app.world_mut().resource_mut::<MoveIntent>();
        (i.forward, i.right, i.jump) = (0.0, 0.0, false);
    }
    let from = feet(&app);
    if push {
        // A ranged attack's clip travel and a blow's knockback, as the attacks play.
        let mut l = app.world_mut().resource_mut::<Lunge>();
        l.owed = [40.0, 0.0];
        l.knock(crate::combat::Knockback { form_id: 0x14, dir: [0.0, -1.0], speed: 200.0, secs: 0.3, attacker: 0x801, blow: 1, power: false });
    }
    let to = ticks(&mut app, 90);
    across(from, to)
}

#[test]
fn without_vats_the_inertia_glides_on_after_the_keys() {
    // The control: what VATS has to hold. Running and walking glide; standing does not.
    assert!(after_letting_go(Gait::Run, None, false) > 5.0, "a run's glide");
    assert!(after_letting_go(Gait::Walk, None, false) > 1.0, "a walk's glide");
    assert!(after_letting_go(Gait::Stand, None, false) < 0.5);
    assert!(after_letting_go(Gait::Stand, None, true) > 5.0, "the clip travel and knockback move a free player");
}

#[test]
fn vats_opened_at_a_run_a_walk_or_standing_leaves_the_player_where_they_stood() {
    for gait in [Gait::Run, Gait::Walk, Gait::Stand] {
        let styles: [Style; 3] = [
            ("classic firing", || VatsMode::for_test_classic(Phase::Firing, None)),
            ("classic marking", || VatsMode::for_test_classic(Phase::Marking, None)),
            ("dead eye firing", || VatsMode::for_test_dead_eye(Phase::Firing)),
        ];
        for (style, v) in styles {
            for push in [false, true] {
                let moved = after_letting_go(gait, Some(v()), push);
                assert!(moved < 0.5, "{gait:?}, {style}, pushed {push}: moved {moved:.1} units");
            }
        }
    }
}

#[test]
fn dead_eye_marking_and_keyed_walking_are_not_held() {
    // Dead Eye's marking lets the player move, and the glide with it.
    assert!(after_letting_go(Gait::Run, Some(VatsMode::for_test_dead_eye(Phase::Marking)), false) > 5.0);
    // Walking on purpose while Dead Eye fires is the player's own.
    let v = VatsMode::for_test_dead_eye(Phase::Firing);
    let keyed = MoveIntent { forward: 1.0, ..MoveIntent::default() };
    let hold = vats_hold(Some(&v), &keyed);
    assert!(!hold.on && hold.carry);
    assert!(vats_hold(Some(&v), &MoveIntent::default()).on);
    assert!(!vats_hold(None, &MoveIntent::default()).on);
}

/// A script's one-frame `SetActorVelocity` (#8370), asked every frame for half a second:
/// how far the player went along the ground and up. Made-up speeds.
fn under_a_script_velocity(vats: Option<VatsMode>, axes: [Option<f32>; 3]) -> (f32, f32) {
    let mut app = scene();
    ticks(&mut app, 30);
    if let Some(v) = vats {
        app.insert_resource(v);
    }
    let from = feet(&app);
    let mut top = from[2];
    for _ in 0..30 {
        assert!(app.world_mut().resource_mut::<PhysState>().apply_script_velocity(0x14, axes));
        top = top.max(ticks(&mut app, 1)[2]);
        assert!(app.world().resource::<PhysState>().player_script_vel.is_empty(), "gone after the stepped frame");
    }
    (across(from, feet(&app)), top - from[2])
}

#[test]
fn vats_drops_a_script_velocity_along_the_ground_and_keeps_its_vertical_axis() {
    let firing = || Some(VatsMode::for_test_classic(Phase::Firing, None));
    // The control: without VATS the override moves the player.
    assert!(under_a_script_velocity(None, [Some(120.0), Some(-90.0), None]).0 > 50.0);
    let (moved, _) = under_a_script_velocity(firing(), [Some(120.0), Some(-90.0), None]);
    assert!(moved < 0.5, "held: moved {moved:.1} units");
    let (moved, up) = under_a_script_velocity(firing(), [Some(120.0), None, Some(60.0)]);
    assert!(moved < 0.5 && up > 10.0, "held along the ground, the vertical axis kept: moved {moved:.1}, up {up:.1}");
}
