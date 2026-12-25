//! Player combat after leaving an active search in another interior.

use super::*;

#[test]
fn a_headless_place_at_me_attacker_counts_until_the_player_enters_a_cell() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    let player = FormId::PLAYER_REF;
    let place_at_me = g.data.table.by_name("PlaceAtMe").unwrap();
    let start_combat = g.data.table.by_name("StartCombat").unwrap();

    let actor = FormId(call(&mut g, place_at_me, player, &[ArgValue::Value(Value::Ref(RAIDER))]) as u32);
    assert!(g.created_actors().contains(&actor));
    assert!(g.present(actor));
    assert!(g.loaded_cells.is_empty());
    assert_eq!((g.cell_of(player), g.cell_of(actor)), (None, None));
    call(&mut g, start_combat, actor, &[ArgValue::Value(Value::Ref(player.0))]);
    assert_eq!(g.awareness.state(actor), State::Combat);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 1.0);

    g.world.set_enabled(actor, false).unwrap();
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 0.0);
    g.world.set_enabled(actor, true).unwrap();
    enter(&mut g, SAFE_CELL);
    assert_eq!(g.awareness.state(actor), State::Combat);
    assert_eq!(g.cell_of(actor), None);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 0.0);
}

fn enter(g: &mut Game, cell: u32) {
    g.set_actor_place(FormId::PLAYER_REF, Some(FormId(cell)), [100.0, 0.0, 0.0], 0.0).unwrap();
    g.player_entered(Some(FormId(cell)));
}

#[test]
fn unloaded_alert_does_not_keep_the_player_in_combat_or_bark() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    enter(&mut g, CELL);
    round(&mut g, 0.0, &[raider], &[(raider, player, Band::Noticed)]);
    assert_eq!(g.awareness.state(raider), State::Alert);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 1.0);

    enter(&mut g, SAFE_CELL);
    assert!(!g.loaded_cells.contains(&FormId(CELL)));
    assert_eq!(g.awareness.state(raider), State::Alert);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 0.0);

    g.speech.clear();
    g.awareness.barks.clear();
    let elapsed = g.awareness.timers.unwrap_or_default().alarm + 1.0;
    round(&mut g, elapsed, &[], &[]);
    assert_eq!(g.awareness.state(raider), State::Normal);
    assert!(said(&mut g, raider).is_empty());
}

#[test]
fn lost_pursuit_counts_only_in_the_players_loaded_space() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    enter(&mut g, CELL);
    measured_fight(&mut g, raider, player);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 1.0);
    until_lost(&mut g, raider, player);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 1.0);

    enter(&mut g, SAFE_CELL);
    // The old interior can stay loaded for a co-op guest.
    g.set_coop_cells([FormId(CELL)].into_iter().collect());
    assert!(g.loaded_cells.contains(&FormId(CELL)));
    assert_eq!(g.awareness.state(raider), State::Lost);
    assert_eq!(call(&mut g, IS_IN_COMBAT, player, &[]), 0.0);
}
