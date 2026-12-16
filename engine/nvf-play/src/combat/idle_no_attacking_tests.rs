//! The player's attacks held while an idle flagged "No Attacking" plays (#7378)
//! [documented: GECK wiki Idle Animations].

use super::player_idle_holds_attacks;
use crate::control::PlayerControl;
use crate::script::ScriptState;
use bevy::prelude::*;
use fnv_game::data::IdleDef;
use fnv_sim::FormId;

const HELD: FormId = FormId(0x7A10);
const FREE: FormId = FormId(0x7A11);

fn app() -> App {
    let state = ScriptState::over_plugins_with(&[], |d| {
        d.idles.insert(HELD, IdleDef { model: Some("Characters\\_1stPerson\\Hit.kf".into()), no_attacking: true, conditions: Some(Vec::new()), ..Default::default() });
        d.idles.insert(FREE, IdleDef { model: Some("Characters\\_1stPerson\\Wave.kf".into()), conditions: Some(Vec::new()), ..Default::default() });
    });
    let mut app = App::new();
    app.insert_resource(state).insert_resource(PlayerControl { weapon_out: true, ..Default::default() }).add_systems(Update, player_idle_holds_attacks);
    app
}

/// Pull the trigger this frame, with the player playing `idle`, and say whether it
/// still counts as pulled after the system.
fn pulled_while(app: &mut App, idle: Option<FormId>) -> bool {
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.set_idle_playing(FormId::PLAYER_REF, idle);
    app.world_mut().resource_mut::<PlayerControl>().trigger = true;
    app.update();
    app.world().resource::<PlayerControl>().trigger
}

#[test]
fn a_no_attacking_idle_holds_the_players_trigger_until_it_ends() {
    let mut app = app();
    assert!(pulled_while(&mut app, None), "no idle: the trigger is pulled");
    assert!(pulled_while(&mut app, Some(FREE)), "an idle without the flag does not hold it");
    assert!(!pulled_while(&mut app, Some(HELD)), "No Attacking: no attack starts");
    assert!(!pulled_while(&mut app, Some(HELD)), "still held while it plays");
    assert!(pulled_while(&mut app, None), "the idle over: attacks start again");
}

#[test]
fn without_a_runtime_nothing_is_held() {
    let mut app = App::new();
    app.insert_resource(PlayerControl { weapon_out: true, trigger: true, ..Default::default() }).add_systems(Update, player_idle_holds_attacks);
    app.update();
    assert!(app.world().resource::<PlayerControl>().trigger);
}
