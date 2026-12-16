//! Code Mods 0.4 root motion through the player's step (`codemod_p4a::RootMotionOverride`).

use super::{step, Lunge, MoveIntent, MoveSpeeds, NoClip, Player, Status};
use crate::codemod_p4a::RootMotionOverride;
use crate::phys::PhysState;
use bevy::prelude::*;
use std::time::Duration;

const NPC: u32 = 0x801;

/// A flat exterior cell with the player standing in it, stepped by `player::step`.
fn walk_scene(root_motion: Option<[f32; 2]>) -> App {
    walk_scene_with(RootMotionOverride {
        player: root_motion,
        ..Default::default()
    })
}

fn walk_scene_with(root_motion: RootMotionOverride) -> App {
    use crate::phys::{cells::PhysCell, LoadedCell};
    let mut phys = PhysState::default();
    phys.cells.insert(
        PhysCell::Exterior(0, 0),
        LoadedCell {
            refs: Vec::new(),
            surface: None,
        },
    );
    phys.world
        .add_terrain((0, 0), &vec![0.0; fnv_world::land::SIDE.pow(2)]);
    let feet = phys.arrive_player([2048.0, 2048.0, 0.0]).feet;
    assert!(phys.add_npc(NPC, [1024.0, 1024.0, 0.0]));
    let player = Player {
        heading: 0.0,
        pitch: 0.0,
        eye_height: 120.0,
        feet,
        body_eye: None,
        body_view: None,
        placed: None,
    };
    let mut app = App::new();
    app.insert_resource(State::new(crate::PlayState::Playing))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .insert_resource(MoveSpeeds {
            walk: 77.0,
            run: 308.0,
        })
        .insert_resource(player)
        .insert_resource(phys)
        .insert_resource(root_motion)
        .init_resource::<Time>()
        .init_resource::<MoveIntent>()
        .init_resource::<Status>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .init_resource::<NoClip>()
        .init_resource::<Lunge>()
        .init_resource::<crate::inertia::MovementInertia>()
        .add_message::<crate::rumble::Landed>()
        .add_message::<crate::falls::Fell>()
        .add_message::<super::jump_event::JumpStarted>()
        .add_systems(Update, step);
    app
}

fn walk(app: &mut App, ticks: usize) -> [f32; 3] {
    for _ in 0..ticks {
        let dt = app.world().resource::<PhysState>().world.params.dt;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(dt));
        app.update();
    }
    app.world()
        .resource::<PhysState>()
        .player
        .as_ref()
        .unwrap()
        .feet
}

#[test]
fn root_motion_moves_the_player_on_the_ground() {
    let mut still = walk_scene(None);
    let start = walk(&mut still, 5);
    let after = walk(&mut still, 30);
    assert!(
        (after[0] - start[0]).abs() < 1.0,
        "no keys, no root motion: {start:?} {after:?}"
    );

    let mut driven = walk_scene(Some([150.0, 0.0]));
    let start = walk(&mut driven, 5);
    let dt = driven.world().resource::<PhysState>().world.params.dt;
    let after = walk(&mut driven, 30);
    let expected = 150.0 * dt * 30.0;
    let moved = after[0] - start[0];
    assert!(
        (moved - expected).abs() < expected * 0.1,
        "moved {moved}, expected about {expected}"
    );
    assert!((after[1] - start[1]).abs() < 1.0);
}

fn npc_feet(app: &App) -> [f32; 3] {
    app.world().resource::<PhysState>().npcs[&NPC].ch.feet
}

#[test]
fn root_motion_moves_a_walked_actor() {
    let mut npcs = std::collections::HashMap::new();
    npcs.insert(NPC, [0.0, 120.0]);
    let mut app = walk_scene_with(RootMotionOverride { player: None, npcs, ..Default::default() });
    walk(&mut app, 5);
    let start = npc_feet(&app);
    let dt = app.world().resource::<PhysState>().world.params.dt;
    walk(&mut app, 30);
    let moved = npc_feet(&app)[1] - start[1];
    let expected = 120.0 * dt * 30.0;
    assert!(
        (moved - expected).abs() < expected * 0.1,
        "moved {moved}, expected about {expected}"
    );
}

#[test]
fn a_pass_through_lifts_the_player_as_given_and_holds_them_up() {
    // 2 units up and 1 ahead a tick: up a ledge.
    let mut app = walk_scene_with(RootMotionOverride {
        player_pass: Some([1.0, 0.0, 2.0]),
        ..Default::default()
    });
    let start = walk(&mut app, 1);
    let after = walk(&mut app, 20);
    assert!((after[2] - start[2] - 40.0).abs() < 1.0, "rose {} of 40", after[2] - start[2]);
    assert!((after[0] - start[0] - 20.0).abs() < 1.0, "went {} of 20", after[0] - start[0]);
    // Left up there by the pass: the game's own movement takes over (and falls)
    // only once the mod stops asking.
    app.world_mut().resource_mut::<RootMotionOverride>().player_pass = Some([0.0; 3]);
    let held = walk(&mut app, 10);
    assert!((held[2] - after[2]).abs() < 0.5, "held at {} from {}", held[2], after[2]);
    app.world_mut().resource_mut::<RootMotionOverride>().player_pass = None;
    let fell = walk(&mut app, 60);
    assert!(fell[2] < after[2] - 20.0, "back to the game: falls from {} to {}", after[2], fell[2]);
}
