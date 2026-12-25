//! An hour passed in the Wait menu ages the actors' awareness (`Game::pass_awareness_time`,
//! #8958): an alert or a fight that would have run out in the hour has, before the
//! actors walk the hour.

use super::*;

/// The seconds of play an hour stands for at the default TimeScale (3600 / 30).
const HOUR: f64 = 120.0;

fn waiting(g: &mut Game) {
    g.open_menu(1012);
    g.awareness.barks.clear();
    g.awareness.changes.clear();
    g.speech.clear();
}

#[test]
fn an_hour_waited_ends_an_alert_search_for_the_player() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    round(&mut g, 0.0, &[raider], &[(raider, player, Band::Noticed)]);
    assert_eq!(g.awareness.state(raider), State::Alert);
    waiting(&mut g);
    let before = g.time;
    g.pass_awareness_time(HOUR);
    assert_eq!(g.awareness.state(raider), State::Normal);
    assert!(g.awareness.get(raider).is_none_or(|a| a.alarms.is_empty() && a.targets.is_empty()));
    assert!(!g.searches_for_player(raider));
    // The clock stands; the change is told, nothing is said in the menu.
    assert_eq!(g.time, before);
    assert!(g.awareness.changes.iter().any(|c| c.actor == raider && c.from == State::Alert && c.to == State::Normal));
    assert!(g.awareness.barks.is_empty());
}

#[test]
fn an_hour_waited_ends_a_fight_with_a_player_out_of_sight() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    measured_fight(&mut g, raider, player);
    waiting(&mut g);
    g.pass_awareness_time(HOUR);
    // Combat, then Lost, then given up: no search is walked in the hour.
    let went: Vec<(State, State)> = g.awareness.changes.iter().filter(|c| c.actor == raider).map(|c| (c.from, c.to)).collect();
    assert_eq!(went, vec![(State::Combat, State::Lost), (State::Lost, State::Normal)], "{:?}", g.awareness.get(raider));
    assert_eq!(g.awareness.state(raider), State::Normal);
    assert!(!g.fights_player(raider));
}

#[test]
fn a_few_seconds_waited_leave_a_fresh_alert_as_it_is() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    round(&mut g, 0.0, &[raider], &[(raider, player, Band::Noticed)]);
    waiting(&mut g);
    // Shorter than the alarm's 20 s: the alert is only older.
    g.pass_awareness_time(5.0);
    assert_eq!(g.awareness.state(raider), State::Alert);
    let a = g.awareness.get(raider).unwrap();
    assert!(a.alarms.iter().all(|x| x.expires <= g.time + 15.0 + 1e-9));
    // The rest of the alarm's time runs out in a second short wait.
    g.pass_awareness_time(16.0);
    assert_eq!(g.awareness.state(raider), State::Normal);
}

#[test]
fn a_scripted_fight_not_measured_since_outlasts_the_wait() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    assert!(g.start_combat(raider, player));
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Combat);
    waiting(&mut g);
    g.pass_awareness_time(HOUR);
    assert_eq!(g.awareness.state(raider), State::Combat);
}
