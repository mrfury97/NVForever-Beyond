//! A co-op guest's game never begins its new game's opening quest ([`opening_starts`]):
//! split screen's player 2 waits on its main menu over a held new game, and the start
//! quest of the INI (Tale of Two Wastelands' own) took it over there.
use super::fixtures::opening_clock_app;
use super::*;

/// Runs the fixture's new game through its cover and the first frame after it; whether its
/// opening quest (the fixture's VCG00, made-up records) was started.
fn opening_ran(guest: bool, joining: bool) -> bool {
    let mut app = opening_clock_app(None, false);
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_guest = guest;
    if joining {
        app.insert_resource(crate::save::KeepSolo);
    }
    app.update();
    app.insert_resource(crate::loading::Loading::default());
    app.update();
    let state = app.world().resource::<ScriptState>();
    let rt = state.rt.as_ref().unwrap();
    assert!(!rt.opening_pending, "the new game's start was taken either way");
    let q = rt.game.data.by_edid("VCG00").unwrap();
    rt.game.quest_state(q).running
}

#[test]
fn a_solo_new_game_starts_its_opening_quest() {
    assert!(opening_ran(false, false));
}

#[test]
fn a_co_op_guests_new_game_never_starts_its_opening_quest() {
    assert!(!opening_ran(true, false));
}

#[test]
fn a_game_the_host_is_welcoming_never_starts_its_opening_quest() {
    assert!(!opening_ran(false, true));
}

#[test]
fn only_a_game_that_is_no_guest_begins_the_opening() {
    assert!(opening_starts(false, false));
    assert!(!opening_starts(true, false));
    assert!(!opening_starts(false, true));
    assert!(!opening_starts(true, true));
}
