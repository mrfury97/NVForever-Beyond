//! A fighter left without a target while another enemy fires at it turns to the shooter
//! instead of going back to Normal (`fnv_game::under_fire`, #9602).

use super::{fixture, game, round, said, Band, Fixture, FormId, Game, State, CELL, RAIDER, RAIDER_REF, WATCHMAN, WATCHMAN_REF};
use fnv_game::awareness::Timers;
use fnv_game::under_fire::UNDER_FIRE_SECONDS;

const FIGHTER: FormId = FormId(RAIDER_REF);
const TARGET: FormId = FormId(WATCHMAN_REF);
/// The shooters' weapon: no record needs to back it.
const GUN: FormId = FormId(0xEEE);
const SHOOTER_AT: [f32; 3] = [900.0, 300.0, 0.0];

/// A second watchman, which the fighter has not detected.
fn shooter(g: &mut Game) -> FormId {
    g.world.place(FormId(WATCHMAN), Some(FormId(CELL)), SHOOTER_AT, [0.0; 3], 1).unwrap()
}

/// The fighter fights its target while the shooter, unseen, fights the fighter.
fn two_against_one(g: &mut Game) -> FormId {
    let shooter = shooter(g);
    g.start_combat(FIGHTER, TARGET);
    g.start_combat(shooter, FIGHTER);
    engaged(g, shooter, 0.5);
    assert_eq!(g.combat_target_of(FIGHTER), Some(TARGET));
    assert_eq!(g.combat_target_of(shooter), Some(FIGHTER));
    g.awareness.barks.clear();
    g.awareness.changes.clear();
    shooter
}

/// A round in which the fighter detects its target, the shooter the fighter, and the fighter
/// not the shooter.
fn engaged(g: &mut Game, shooter: FormId, dt: f64) {
    round(g, dt, &[FIGHTER, TARGET, shooter], &[(FIGHTER, TARGET, Band::Detected), (shooter, FIGHTER, Band::Detected), (FIGHTER, shooter, Band::Hidden)]);
}

/// A round in which only the shooter detects anyone; `sees`, how the fighter measures it.
fn shot_at(g: &mut Game, shooter: FormId, dt: f64, sees: Band) {
    round(g, dt, &[FIGHTER, TARGET, shooter], &[(FIGHTER, TARGET, Band::Hidden), (shooter, FIGHTER, Band::Detected), (FIGHTER, shooter, sees)]);
}

/// The fighter's records leave the shooter alone, as Paladin Hoss's did the super mutant.
fn unaggressive() -> Fixture {
    let mut f = fixture();
    f.data.actors.get_mut(&FormId(RAIDER)).unwrap().aggression = Some(0);
    f
}

#[test]
fn a_fighter_whose_target_dies_turns_to_the_enemy_firing_at_it() {
    for f in [fixture(), unaggressive()] {
        let mut g = game(&f);
        let shooter = two_against_one(&mut g);
        g.weapon_fired(shooter, GUN);
        engaged(&mut g, shooter, 0.5);
        // Still busy with its own target: the shots change nothing yet.
        assert_eq!(g.combat_target_of(FIGHTER), Some(TARGET));
        assert!(g.awareness.get(FIGHTER).unwrap().alarms.is_empty());

        assert!(g.kill(TARGET, Some(FIGHTER)));
        shot_at(&mut g, shooter, 0.5, Band::Hidden);
        assert_eq!(g.awareness.state(FIGHTER), State::Lost, "it searches for the shooter");
        let alarm = *g.awareness.get(FIGHTER).unwrap().search_alarm().unwrap();
        assert_eq!((alarm.owner, alarm.at), (shooter, SHOOTER_AT));
        assert!(!said(&mut g, FIGHTER).contains(&"CombatToNormal"));

        shot_at(&mut g, shooter, 0.5, Band::Detected);
        assert_eq!(g.awareness.state(FIGHTER), State::Combat);
        assert_eq!(g.combat_target_of(FIGHTER), Some(shooter));
        assert!(g.awareness.take_changes().iter().all(|c| c.actor != FIGHTER || c.to != State::Normal), "never Normal on the way");
    }
}

#[test]
fn a_fighter_whose_target_got_away_and_then_died_turns_to_the_shooter() {
    // The report's order: the mutant leaves by a door, the fighter goes Lost, the mutant
    // dies elsewhere.
    let f = unaggressive();
    let mut g = game(&f);
    let shooter = two_against_one(&mut g);
    shot_at(&mut g, shooter, Timers::default().lost + 1.0, Band::Hidden);
    assert_eq!(g.awareness.state(FIGHTER), State::Lost);
    g.weapon_fired(shooter, GUN);
    assert!(g.kill(TARGET, None));
    shot_at(&mut g, shooter, 0.5, Band::Hidden);
    assert_eq!(g.awareness.state(FIGHTER), State::Lost);
    assert_eq!(g.awareness.get(FIGHTER).unwrap().search_alarm().unwrap().owner, shooter);
    shot_at(&mut g, shooter, 0.5, Band::Detected);
    assert_eq!(g.combat_target_of(FIGHTER), Some(shooter));
}

#[test]
fn an_enemy_that_does_not_fire_or_is_out_of_the_fight_holds_nobody_in_combat() {
    let f = fixture();
    // Not a shot fired, or the last one too long ago.
    for fired_ago in [None, Some(UNDER_FIRE_SECONDS)] {
        let mut g = game(&f);
        let shooter = two_against_one(&mut g);
        if let Some(ago) = fired_ago {
            g.weapon_fired(shooter, GUN);
            engaged(&mut g, shooter, ago);
        }
        assert!(g.kill(TARGET, Some(FIGHTER)));
        shot_at(&mut g, shooter, 0.0, Band::Hidden);
        assert_eq!(g.awareness.state(FIGHTER), State::Normal, "fired {fired_ago:?} s ago");
    }
    // The shooter dies too.
    let mut g = game(&f);
    let shooter = two_against_one(&mut g);
    g.weapon_fired(shooter, GUN);
    assert!(g.kill(TARGET, Some(FIGHTER)) && g.kill(shooter, None));
    round(&mut g, 0.5, &[FIGHTER], &[]);
    assert_eq!(g.awareness.state(FIGHTER), State::Normal);
}

#[test]
fn a_bystander_in_normal_is_not_drawn_in_by_the_shots() {
    // Only a fighter turns: who is in no fight is left to what it hears (`Game::hear_event`).
    let f = unaggressive();
    let mut g = game(&f);
    let shooter = shooter(&mut g);
    g.start_combat(shooter, FIGHTER);
    g.weapon_fired(shooter, GUN);
    shot_at(&mut g, shooter, 0.5, Band::Detected);
    assert_eq!(g.awareness.state(FIGHTER), State::Normal);
    assert!(g.fought_by_someone(FIGHTER) && !g.fought_by_someone(shooter));
}

#[test]
fn a_shot_from_before_a_wait_holds_nobody_in_combat_after_it() {
    // The waited hour ages the noted shots with the rest of the awareness
    // (`Awarenesses::age_kept`): the shot is an hour old when the next settle reads it.
    let f = fixture();
    let mut g = game(&f);
    let shooter = two_against_one(&mut g);
    g.weapon_fired(shooter, GUN);
    assert!(g.kill(TARGET, Some(FIGHTER)));
    g.pass_awareness_time(3600.0);
    shot_at(&mut g, shooter, 0.0, Band::Hidden);
    assert_ne!(g.awareness.state(FIGHTER), State::Lost, "no search for a shooter that fired an hour ago");
    let searching = g.awareness.get(FIGHTER).and_then(|a| a.search_alarm().map(|al| al.owner));
    assert_ne!(searching, Some(shooter));
}
