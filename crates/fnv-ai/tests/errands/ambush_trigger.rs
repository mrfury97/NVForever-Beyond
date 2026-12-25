//! Detection and trigger geometry are both required to spring an ambush.

use super::*;
use fnv_game::awareness::{DetectionEvent, EventType, State, Timers};
use fnv_game::package::TargetKind;
use fnv_game::detection::{Band, Detection};

pub(super) fn measure_guest(s: &mut Sim<'_>, band: Band) {
    measure_target(s, FormId(R_GUEST), band);
}

fn measure_target(s: &mut Sim<'_>, target: FormId, band: Band) {
    let actor = FormId(R_AMBUSHER);
    let at = s.game.world.peek(target).unwrap().pos;
    let det = Detection { band, value: if band == Band::Detected { 40.0 } else { -30.0 }, ..Detection::default() };
    s.game.detection.record(actor, target, det, s.game.time);
    s.game.observe_threat(actor, target, &det, at);
    s.game.settle_awareness();
}

#[test]
fn ambush_waits_for_detection_inside_its_trigger() {
    let f = fixture();
    let mut s = sim(&f, &[R_AMBUSHER]);
    let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
    s.run(10.0);
    assert!(s.game.attacked_by(actor, guest), "ordinary detection would engage this enemy");

    for (pos, band) in [([1000.0, 1550.0, 0.0], Band::Hidden), ([1000.0, 1300.0, 0.0], Band::Detected)] {
        s.put(R_GUEST, pos);
        measure_guest(&mut s, band);
        s.run(1.0);
        assert_eq!(s.game.awareness.state(actor), State::Normal);
        assert!(matches!(s.ai.agents[&actor].errand, Some(Errand::Ambush { lying: true, sprung: false })));
        assert!(!s.events(R_AMBUSHER).iter().any(|e| matches!(e, AiEvent::AmbushSprung { .. })));
    }

    s.put(R_GUEST, [1000.0, 1550.0, 0.0]);
    measure_guest(&mut s, Band::Detected);
    s.run(0.5);
    assert_eq!(s.game.combat_target_of(actor), Some(guest));
    assert!(s.goal_met(R_AMBUSHER));
    assert!(s.events(R_AMBUSHER).iter().any(|e| matches!(e, AiEvent::AmbushSprung { enemy, .. } if *enemy == guest)));
}

#[test]
fn ambush_requires_an_inside_sighting_with_player_detection_enabled() {
    let mut f = fixture();
    let player = FormId::PLAYER_REF;
    f.data.package_defs.get_mut(&FormId(P_AMBUSH)).unwrap().target.as_mut().unwrap().kind =
        TargetKind::Reference(Some(player));
    let mut s = sim(&f, &[R_AMBUSHER]);
    let actor = FormId(R_AMBUSHER);
    let outside = [1000.0, 1300.0, 0.0];
    let inside = [1000.0, 1550.0, 0.0];
    s.put(player.0, outside);
    s.game.detection.measures_player = true;
    s.run(10.0);
    measure_target(&mut s, player, Band::Detected);

    s.game.toggles.detection_off = true;
    s.game.detection.measures_player = false;
    s.put(player.0, inside);
    s.run(0.5);
    assert!(matches!(s.ai.agents[&actor].errand, Some(Errand::Ambush { lying: true, sprung: false })));
    assert_eq!(s.game.awareness.state(actor), State::Normal);
    assert_eq!(s.game.detection.get(actor, player).unwrap().band, Band::Detected, "the outside sighting is still cached");

    s.game.toggles.detection_off = false;
    s.game.detection.measures_player = true;
    s.run(0.5);
    assert_eq!(s.game.awareness.state(actor), State::Normal, "the outside sighting still cannot spring the ambush");

    measure_target(&mut s, player, Band::Detected);
    s.game.toggles.detection_off = true;
    s.run(0.5);
    assert_eq!(s.game.awareness.state(actor), State::Normal, "tdetect takes effect before the measurement flag updates");

    s.game.toggles.detection_off = false;
    s.game.detection.measures_player = false;
    s.run(0.5);
    assert_eq!(s.game.awareness.state(actor), State::Normal, "player measurement disablement also blocks the ambush");

    s.game.detection.measures_player = true;
    measure_target(&mut s, player, Band::Detected);
    s.run(0.5);
    assert_eq!(s.game.combat_target_of(actor), Some(player));
    assert!(s.goal_met(R_AMBUSHER));
}

#[test]
fn hearing_a_hostile_outside_the_trigger_does_not_interrupt_an_ambush() {
    let f = fixture();
    let mut s = sim(&f, &[R_AMBUSHER]);
    let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
    let outside = [1000.0, 1300.0, 0.0];
    s.run(10.0);
    s.put(R_GUEST, outside);
    assert!(s.game.attacked_by(actor, guest), "make the guest hostile to the ambusher");
    let noise = DetectionEvent { owner: guest, at: outside, level: 100.0, kind: EventType::Bullet };
    let heard = Detection { band: Band::Noticed, value: -10.0, ..Detection::default() };
    assert!(!s.game.hear_event(actor, &noise, &heard));
    s.game.settle_awareness();
    measure_guest(&mut s, Band::Detected);
    s.run(0.5);

    assert_eq!(s.game.awareness.state(actor), State::Normal);
    assert!(matches!(s.ai.agents[&actor].errand, Some(Errand::Ambush { lying: true, sprung: false })));
    assert!(!s.goal_met(R_AMBUSHER));
}

#[test]
fn an_attack_outside_the_trigger_can_interrupt_a_waiting_ambusher() {
    let f = fixture();
    let mut s = sim(&f, &[R_AMBUSHER]);
    let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
    let outside = [1000.0, 1300.0, 0.0];
    s.run(10.0);
    s.put(R_GUEST, outside);

    assert!(s.game.attacked_by(actor, guest));
    assert!(s.game.hurt_by(actor, guest, outside));
    s.game.settle_awareness();
    assert_eq!(s.game.awareness.state(actor), State::Alert);
    measure_guest(&mut s, Band::Detected);

    assert_eq!(s.game.awareness.state(actor), State::Combat);
    assert_eq!(s.game.combat_target_of(actor), Some(guest));
    assert!(!s.goal_met(R_AMBUSHER));
}

#[test]
fn an_ambush_target_is_forgotten_after_the_lost_search_completes() {
    let f = fixture();
    let mut s = sim(&f, &[R_AMBUSHER]);
    let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
    s.run(10.0);
    s.put(R_GUEST, [1000.0, 1550.0, 0.0]);
    assert!(!s.game.would_attack(actor, guest), "neutral guest named by the package");
    measure_guest(&mut s, Band::Detected);
    s.run(0.5);
    assert_eq!(s.game.awareness.state(actor), State::Combat);
    assert!(!s.game.awareness.forced.contains(&(actor, guest)));
    measure_guest(&mut s, Band::Detected);
    assert_eq!(s.game.combat_target_of(actor), Some(guest));

    s.game.time += Timers::default().lost + 1.0;
    measure_guest(&mut s, Band::Hidden);
    assert_eq!(s.game.awareness.state(actor), State::Lost);
    let shares = s.game.group_settings().remove_search_count;
    for share in 1..=shares {
        assert_eq!(s.game.searched_once(actor, guest), share == shares);
    }
    s.game.settle_awareness();

    assert_eq!(s.game.awareness.state(actor), State::Normal);
    assert_eq!(s.game.combat_target_of(actor), None);
    assert!(!s.game.would_attack(actor, guest));
}

#[test]
fn moving_a_trigger_over_a_cached_sighting_requires_a_fresh_measurement() {
    use fnv_game::package::LocationKind;

    let marker = FormId(MARK_TRAP);
    let actor = FormId(R_AMBUSHER);
    let guest = FormId(R_GUEST);
    let outside = [1000.0, 1300.0, 0.0];
    for kind in [LocationKind::NearReference(Some(marker)), LocationKind::NearLinked] {
        let mut f = fixture();
        f.refs.refs.get_mut(&actor).unwrap().linked = Some(marker);
        f.data.package_defs.get_mut(&FormId(P_AMBUSH)).unwrap().location2.as_mut().unwrap().kind = kind;
        let mut s = sim(&f, &[R_AMBUSHER]);
        s.run(10.0);
        s.put(R_GUEST, outside);
        measure_guest(&mut s, Band::Detected);

        s.put(MARK_TRAP, outside);
        s.run(0.5);
        assert_eq!(s.game.awareness.state(actor), State::Normal);
        assert!(matches!(s.ai.agents[&actor].errand, Some(Errand::Ambush { lying: true, sprung: false })));
        assert!(!s.goal_met(R_AMBUSHER));

        measure_guest(&mut s, Band::Detected);
        s.run(0.5);
        assert_eq!(s.game.combat_target_of(actor), Some(guest));
        assert!(s.goal_met(R_AMBUSHER));
    }
}

/// "Note that this will not force an actor to attack a friend/ally" [documented: GECK
/// wiki Ambush Package]: an ambusher whose faction counts the target's as an Ally or a
/// Friend lies on in wait when it detects the target inside its trigger, unless one of
/// them is Frenzied (#7376).
#[test]
fn ambush_is_not_sprung_on_a_friend_or_ally() {
    const BAND: u32 = 0xFA0;
    for (reaction, frenzied, springs) in [(2, false, false), (3, false, false), (2, true, true), (0, false, true)] {
        let f = fixture();
        let mut s = sim(&f, &[R_AMBUSHER]);
        let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
        for a in [actor, guest] {
            s.game.extra.entry(a).or_default().factions.insert(FormId(BAND), 0);
        }
        s.game.forms.faction_reactions.entry(FormId(BAND)).or_default().insert(FormId(BAND), reaction);
        if frenzied {
            s.game.extra.entry(actor).or_default().av_permanent.insert(fnv_game::actor_values::AGGRESSION, 3.0);
        }
        s.run(10.0);
        s.put(R_GUEST, [1000.0, 1550.0, 0.0]);
        measure_guest(&mut s, Band::Detected);
        s.run(0.5);
        let sprung = s.events(R_AMBUSHER).iter().any(|e| matches!(e, AiEvent::AmbushSprung { .. }));
        assert_eq!(sprung, springs, "reaction {reaction}, frenzied {frenzied}: {:?}", s.events(R_AMBUSHER));
        assert_eq!(s.game.combat_target_of(actor) == Some(guest), springs, "reaction {reaction}, frenzied {frenzied}");
        if !springs {
            assert!(matches!(s.ai.agents[&actor].errand, Some(Errand::Ambush { lying: true, sprung: false })));
            assert!(!s.goal_met(R_AMBUSHER));
        }
    }
}

/// Stationary ambush target whose live position and recorded detection sighting both graze
/// the outer 22-unit capsule shell of a zero-radius `XPRM` trigger box (18u outside the
/// box face): `errand.rs`'s `spring_ambush` callback must check `holds_actor` so the
/// ambush springs cleanly, while staying un-sprung 23u outside.
#[test]
fn ambush_springs_when_stationary_target_grazes_trigger_box_outer_shell() {
    use fnv_extender::nvse_jip14::ScriptPrimitive;

    let mut f = fixture();
    // P_AMBUSH with zero radius relies solely on MARK_TRAP's primitive volume. Zero MARK_TRAP's
    // test rotation so bounds [200, 100, 100] cover axis-aligned world y in [1600, 1800]:
    // R_GUEST's 22u capsule stays outside at y = 1577 (23u away) and grazes at y = 1582 (18u away).
    f.data.package_defs.get_mut(&FormId(P_AMBUSH)).unwrap().location2.as_mut().unwrap().radius = 0;
    let mut s = sim(&f, &[R_AMBUSHER]);
    let (actor, guest) = (FormId(R_AMBUSHER), FormId(R_GUEST));
    s.game.world.get(FormId(MARK_TRAP)).unwrap().rot = [0.0; 3];
    s.game.other.jip14.primitives.insert(FormId(MARK_TRAP), ScriptPrimitive { shape: 1, bounds: [200.0, 100.0, 100.0] });
    s.run(10.0);

    s.put(R_GUEST, [1000.0, 1577.0, 0.0]);
    measure_guest(&mut s, Band::Detected);
    s.run(0.5);
    assert_eq!(s.game.awareness.state(actor), State::Normal);
    assert!(!s.events(R_AMBUSHER).iter().any(|e| matches!(e, AiEvent::AmbushSprung { .. })));

    s.put(R_GUEST, [1000.0, 1582.0, 0.0]);
    measure_guest(&mut s, Band::Detected);
    s.run(0.5);
    assert_eq!(s.game.combat_target_of(actor), Some(guest), "{:?}", s.events(R_AMBUSHER));
    assert!(s.goal_met(R_AMBUSHER));
    assert!(s.events(R_AMBUSHER).iter().any(|e| matches!(e, AiEvent::AmbushSprung { enemy, .. } if *enemy == guest)));
}
