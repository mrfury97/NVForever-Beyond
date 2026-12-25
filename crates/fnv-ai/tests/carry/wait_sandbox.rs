use super::*;

const ACTOR: FormId = FormId(R_SB_ALL);

fn wait_until(s: &mut Sim<'_>, hour: f32, days: f32) {
    let time = s.game.time;
    let speech = s.game.speech.len();
    let events = s.ai.events.len();
    set_clock(s, hour, days);
    s.game.choose_packages_now();
    s.ai.pass_time(&mut s.game, &s.nav, 120.0, 0.5);
    assert_eq!(s.game.time, time);
    assert_eq!(s.game.speech.len(), speech);
    assert!(s.game.dialogue.is_none());
    assert!(s.ai.events[events..].iter().all(|e| !matches!(e.event, AiEvent::Hello { .. } | AiEvent::Talk { .. } | AiEvent::Chat { .. })));
}

fn doing(s: &Sim<'_>) -> Doing {
    s.ai.agents[&ACTOR].sandbox.as_ref().unwrap().doing
}

fn assert_furniture(s: &Sim<'_>, furniture: Option<FormId>, phase: SandboxPhase) {
    assert_eq!(s.ai.agents[&ACTOR].using, furniture);
    assert_eq!(s.ai.furniture_of(ACTOR), furniture);
    assert_eq!(s.game.extra[&ACTOR].ai_phase, Some(AiPhase::Sandbox(phase)));
}

fn sleeping(f: &Fixture) -> Sim<'_> {
    let mut s = sim(f, &[R_SB_ALL]);
    set_clock(&mut s, 2.0, 5.1);
    s.run(30.0);
    assert_eq!(doing(&s), Doing::Sleeping(FormId(BED_C)));
    assert_furniture(&s, Some(FormId(BED_C)), SandboxPhase::Sleeping);
    s
}

#[test]
fn expired_sleep_releases_bed_during_wait() {
    let f = fixture();
    let mut s = sleeping(&f);
    wait_until(&mut s, 16.5, 5.7);
    assert_eq!(doing(&s), Doing::Standing);
    assert_furniture(&s, None, SandboxPhase::Standing);
}

#[test]
fn short_wait_preserves_an_unexpired_sleep() {
    let f = fixture();
    let mut s = sleeping(&f);
    let feet = s.feet(ACTOR.0);
    wait_until(&mut s, 2.25, 5.11);
    assert_eq!(s.feet(ACTOR.0), feet);
    assert_eq!(doing(&s), Doing::Sleeping(FormId(BED_C)));
    assert_furniture(&s, Some(FormId(BED_C)), SandboxPhase::Sleeping);
}

#[test]
fn wait_can_enter_a_meal_and_release_the_expired_seat() {
    let f = fixture();
    let mut s = sleeping(&f);
    let meal = lunch(&s, ACTOR.0);
    wait_until(&mut s, meal, 5.0 + meal / 24.0);
    assert_eq!(doing(&s), Doing::Eating(Some(FormId(CHAIR_C))));
    assert_furniture(&s, Some(FormId(CHAIR_C)), SandboxPhase::Eating);
    wait_until(&mut s, 16.5, 5.7);
    assert_eq!(doing(&s), Doing::Standing);
    assert_furniture(&s, None, SandboxPhase::Standing);
}

#[test]
fn short_wait_preserves_an_unexpired_meal() {
    let f = fixture();
    let mut s = sleeping(&f);
    let meal = lunch(&s, ACTOR.0);
    wait_until(&mut s, meal, 5.0 + meal / 24.0);
    let feet = s.feet(ACTOR.0);
    assert_eq!(doing(&s), Doing::Eating(Some(FormId(CHAIR_C))));
    assert_furniture(&s, Some(FormId(CHAIR_C)), SandboxPhase::Eating);

    let events = s.ai.events.len();
    let later = meal + 0.1;
    wait_until(&mut s, later, 5.0 + later / 24.0);
    assert!(s.ai.events[events..].iter().all(|e| e.actor != ACTOR || !matches!(e.event, AiEvent::Furniture { .. } | AiEvent::Sandbox { .. })));
    assert_eq!(s.feet(ACTOR.0), feet);
    assert_eq!(doing(&s), Doing::Eating(Some(FormId(CHAIR_C))));
    assert_furniture(&s, Some(FormId(CHAIR_C)), SandboxPhase::Eating);
}

#[test]
fn wait_can_enter_sleep_from_a_daytime_activity() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_ALL]);
    set_clock(&mut s, 16.5, 5.7);
    s.run(30.0);
    assert!(!matches!(doing(&s), Doing::Sleeping(_)));
    wait_until(&mut s, 2.0, 6.1);
    assert_eq!(doing(&s), Doing::Sleeping(FormId(BED_C)));
    assert_furniture(&s, Some(FormId(BED_C)), SandboxPhase::Sleeping);
}
