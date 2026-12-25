//! An actor its own OnLoad block makes unconscious beside the bed its Sleep package gives
//! it (#9541; docs/spec-notes/unconscious.md §5.2 rule 6a). Synthetic data.

use super::*;
use fnv_game::game::{event, GameSnapshot};
use fnv_game::package::Location;

const ACTOR: FormId = FormId(R_SLEEP_C);
const BED_REF: FormId = FormId(BED_C);
/// 45 units from the bed.
const BESIDE: [f32; 3] = [10318.0, 10741.0, 0.0];

const DOWN_ON_LOAD: &str = "scn SleeperScript\nbegin OnLoad\nSetUnconscious 1\nend\n";
const DOWN_ON_HIT: &str = "scn SleeperScript\nbegin OnHit\nSetUnconscious 1\nend\n";
const UP_ON_HIT: &str = "scn SleeperScript\nbegin OnLoad\nSetUnconscious 1\nend\nbegin OnHit\nSetUnconscious 0\nend\n";

/// The sleeper with `source` as its script, placed at `at`, its Sleep package near the bed
/// itself, radius 0.
fn sleeper(source: &str, at: [f32; 3]) -> Fixture {
    let mut f = fixture_with_script_on_door_base(source);
    let script = f.data.form_script.remove(&FormId(SCRIPT_DOOR_BASE)).unwrap();
    f.data.form_script.insert(FormId(N_SLEEP_C), script);
    f.refs.refs.get_mut(&ACTOR).unwrap().pos = at;
    let def = f.data.package_defs.get_mut(&FormId(P_SLEEP_C)).unwrap();
    def.location = Some(Location { kind: LocationKind::NearReference(Some(BED_REF)), radius: 0 });
    f
}

fn using(s: &Sim) -> Option<FormId> {
    s.ai.agents[&ACTOR].using
}

fn unconscious(s: &Sim) -> bool {
    s.game.extra.get(&ACTOR).is_some_and(|e| e.unconscious)
}

/// Saved as text and loaded into a new game and a new AI.
fn saved_and_loaded<'a>(f: &'a Fixture, s: &Sim) -> Sim<'a> {
    let text = serde_json::to_string(&s.game.snapshot()).unwrap();
    let back: GameSnapshot = serde_json::from_str(&text).unwrap();
    let world = World::restore(&f.forms, &f.refs, &back.sim).unwrap();
    let game = fnv_extender::restore(&f.data, world, s.game.cfg, &back).unwrap();
    let mut ai = Ai::new(AiConfig { walk_speed: 100.0, run_speed: 400.0, ..AiConfig::default() });
    ai.add(&game, ACTOR).unwrap();
    Sim { game, ai, nav: nav() }
}

#[test]
fn one_unconscious_on_load_beside_its_bed_lies_on_it_and_still_does_after_a_load() {
    let f = sleeper(DOWN_ON_LOAD, BESIDE);
    let mut s = sim(&f, &[R_SLEEP_C]);
    assert!(s.game.ref_event(ACTOR, event::ON_LOAD, None, None));
    assert!(unconscious(&s));
    s.run(1.0);
    assert_eq!(using(&s), Some(BED_REF), "{:?}", s.events(R_SLEEP_C));
    assert_eq!(s.ai.furniture_of(ACTOR), Some(BED_REF), "kept for it");
    assert_eq!(s.ai.agents[&ACTOR].activity, Activity::There);
    assert!(!s.events(R_SLEEP_C).iter().any(|e| matches!(e, AiEvent::Trip { .. })), "no walk");
    s.run(60.0);
    assert_eq!(using(&s), Some(BED_REF));

    let mut s = saved_and_loaded(&f, &s);
    assert!(unconscious(&s));
    s.run(1.0);
    assert_eq!(using(&s), Some(BED_REF), "{:?}", s.events(R_SLEEP_C));

    // Conscious again, by any script: it sleeps on, its package unchanged.
    s.game.extra.get_mut(&ACTOR).unwrap().unconscious = false;
    s.run(5.0);
    assert_eq!(using(&s), Some(BED_REF));
}

/// OnLoad may come after the AI has set the actor off (an actor enabled in a loaded cell).
#[test]
fn one_already_on_its_way_when_on_load_runs_lies_on_its_bed_too() {
    let f = sleeper(DOWN_ON_LOAD, [10118.0, 10700.0, 0.0]);
    let mut s = sim(&f, &[R_SLEEP_C]);
    s.run(0.5);
    assert_eq!(s.ai.agents[&ACTOR].activity, Activity::Travelling);
    s.game.ref_event(ACTOR, event::ON_LOAD, None, None);
    s.run(0.5);
    assert_eq!(using(&s), Some(BED_REF), "{:?}", s.events(R_SLEEP_C));
    assert!(s.ai.agents[&ACTOR].walker.follower.is_none());
}

/// Behind a loading screen it is on its bed before the player sees it.
#[test]
fn an_arrival_finds_it_on_its_bed() {
    let f = sleeper(DOWN_ON_LOAD, BESIDE);
    let mut s = sim(&f, &[R_SLEEP_C]);
    s.game.tick();
    s.game.choose_packages_now();
    s.game.ref_event(ACTOR, event::ON_LOAD, None, None);
    assert_eq!(s.ai.arrive(&mut s.game, &s.nav, ACTOR, &|_| true), None, "nothing walked");
    assert_eq!(using(&s), Some(BED_REF));
}

/// Made unconscious in any other way it stays where it is, as before, also after a load.
#[test]
fn one_made_unconscious_by_another_block_or_script_stays_where_it_is() {
    let f = sleeper(DOWN_ON_HIT, BESIDE);
    for by_block in [true, false] {
        let mut s = sim(&f, &[R_SLEEP_C]);
        if by_block {
            s.game.ref_event(ACTOR, event::ON_HIT, None, None);
        } else {
            // As the engine or another reference's script leaves it.
            s.game.extra.entry(ACTOR).or_default().unconscious = true;
        }
        assert!(unconscious(&s));
        s.run(20.0);
        assert_eq!(using(&s), None, "by_block={by_block}: {:?}", s.events(R_SLEEP_C));
        assert_eq!(s.feet(R_SLEEP_C), BESIDE);
        let mut s = saved_and_loaded(&f, &s);
        s.run(20.0);
        assert_eq!(using(&s), None, "by_block={by_block}, loaded");
        assert_eq!(s.feet(R_SLEEP_C), BESIDE);
    }
}

/// Too far from its bed, or with a package that is no Sleep, it stays where it is.
#[test]
fn one_unconscious_on_load_away_from_a_bed_or_not_asleep_stays_where_it_is() {
    let far = [10050.0, 10950.0, 0.0];
    let mut travels = sleeper(DOWN_ON_LOAD, BESIDE);
    travels.data.package_defs.get_mut(&FormId(P_SLEEP_C)).unwrap().ty = fnv_game::package::PackageType::Travel;
    for (what, f, at) in [("far", sleeper(DOWN_ON_LOAD, far), far), ("travels", travels, BESIDE)] {
        let mut s = sim(&f, &[R_SLEEP_C]);
        s.game.ref_event(ACTOR, event::ON_LOAD, None, None);
        s.run(20.0);
        assert!(unconscious(&s), "{what}");
        assert_eq!(using(&s), None, "{what}: {:?}", s.events(R_SLEEP_C));
        assert_eq!(s.feet(R_SLEEP_C), at, "{what}");
    }
}

/// The note OnLoad leaves ends with SetUnconscious 0, and a later SetUnconscious 1 from
/// another block does not bring it back.
#[test]
fn set_unconscious_0_ends_the_note() {
    let f = sleeper(UP_ON_HIT, BESIDE);
    let mut s = sim(&f, &[R_SLEEP_C]);
    s.game.ref_event(ACTOR, event::ON_LOAD, None, None);
    assert!(s.game.extra[&ACTOR].unconscious_on_load);
    assert_eq!(s.game.onload_of, None, "the block is over");
    s.game.ref_event(ACTOR, event::ON_HIT, None, None);
    let e = &s.game.extra[&ACTOR];
    assert!(!e.unconscious && !e.unconscious_on_load);
}
