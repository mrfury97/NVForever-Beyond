//! When a package that carries a conversation with another actor starts and ends
//! (#9161, #9491, #9508), on made-up actors in the orders the reports' logs show. An
//! elder's Dialogue package talks to a doctor; the lines' result scripts are played by
//! the test setting the globals the packages' conditions read.

use super::*;
use fnv_ai::carry::Mover;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::functions::Ctx;
use fnv_game::trace::EventKind;
use fnv_nav::{WalkEvent, Walker};
use fnv_script::vm::{ArgValue, Value};

const ELDER: FormId = FormId(R_ELDER);
const DOCTOR: FormId = FormId(R_DOCTOR);
/// Where the player overhears from, out of the way of the elder's walk.
const ASIDE: [f32; 3] = [1000.0, 300.0, 0.0];

/// "GetGlobalValue `global` == `value`".
fn global_is(global: u32, value: f64) -> Condition {
    Condition { cmp: Cmp::Eq, or: false, run_on: RunOn::Subject, function: 74, params: vec![ArgValue::Value(Value::Ref(global))], rhs: Operand::Value(value) }
}

/// The elder's package runs while nothing of the talk was said (`MQ06.LiConv == 0`), the
/// doctor's force greet once the elder's package has ended (`CitadelForceGreet == 1`);
/// each line of the talk leads to the next.
fn elder_fixture() -> Fixture {
    let mut f = fixture();
    f.data.package_defs.get_mut(&FormId(P_ELDER)).unwrap().conditions = vec![global_is(G_TALK, 0.0)];
    f.data.package_defs.get_mut(&FormId(P_DOCTOR_GREET)).unwrap().conditions = vec![global_is(G_ENDED, 1.0)];
    for i in 0..2 {
        f.data.infos.get_mut(&FormId(I_ELDER[i])).unwrap().choices = vec![FormId(T_ELDER[i + 1])];
    }
    f
}

fn elder_sim(f: &Fixture) -> Sim<'_> {
    let mut s = sim(f, R_ELDER, ASIDE);
    s.ai.add(&s.game, DOCTOR).unwrap();
    s
}

/// The lines said so far, by speaker.
fn said(s: &Sim) -> Vec<(FormId, u32)> {
    s.game.events.iter().filter_map(|e| if let EventKind::LineStarted { speaker, info, .. } = e.kind { Some((speaker, info.0)) } else { None }).collect()
}

fn ended(s: &Sim) -> Vec<(&'static str, u32)> {
    s.game.events.iter().filter_map(|e| if let EventKind::ActorConversationEnded { reason, lines, .. } = e.kind { Some((reason, lines)) } else { None }).collect()
}

fn current(s: &Sim, actor: FormId) -> Option<u32> {
    s.game.extra.get(&actor).and_then(|e| e.current_package).map(|p| p.0)
}

/// Run until `until`, a frame at a time, the result scripts played: each line of the
/// talk that has ended raises [`G_TALK`], the end of the elder's package sets [`G_ENDED`].
fn run_until(s: &mut Sim, seconds: f64, mut until: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..(seconds * 4.0) as usize {
        s.run(0.25);
        let over = s.game.events.iter().filter(|e| matches!(e.kind, EventKind::LineEnded { info, .. } if I_ELDER.contains(&info.0))).count();
        s.game.world.set_global(FormId(G_TALK), over as f32).unwrap();
        if said(s).contains(&(ELDER, I_CHATTER)) {
            s.game.world.set_global(FormId(G_ENDED), 1.0).unwrap();
        }
        if until(s) {
            return true;
        }
    }
    false
}

fn call(s: &mut Sim, name: &str, on: FormId, args: &[ArgValue]) {
    let opcode = s.game.data.table.by_name(name).unwrap();
    let ctx = Ctx { unit: "test".into(), opcode, on: Some(on), self_ref: Some(on), action_ref: None, quest: None, inst: None, in_condition: false };
    s.game.call_function(&ctx, args);
}

/// The elder's talk under way, at its second line (the doctor's), its package's condition
/// failing since the first line ended.
fn mid_talk(f: &Fixture) -> Sim<'_> {
    let mut s = elder_sim(f);
    assert!(run_until(&mut s, 60.0, |s| said(s).contains(&(DOCTOR, I_ELDER[1]))), "{:?}", s.events());
    assert!(!s.game.package_conditions_pass(ELDER, FormId(P_ELDER)));
    s
}

// ---- #9508: the talk runs to its end first -------------------------------------------

/// #9508, in the order of the report's log: the first line's result fails the elder's
/// package's own condition, and the package's end lets the doctor's force greet start.
/// The package is kept until all three lines are said, its end runs then, and only then
/// does the doctor turn to the player. Before, the elder walked off during the doctor's
/// line and her greeting cut it.
#[test]
fn a_package_whose_condition_its_own_lines_fail_talks_to_the_end() {
    let f = elder_fixture();
    let mut s = elder_sim(&f);
    let mut kept = true;
    let over = run_until(&mut s, 120.0, |s| {
        if s.game.in_actor_conversation(ELDER) {
            kept &= current(s, ELDER) == Some(P_ELDER) && current(s, DOCTOR) == Some(P_STAND);
            assert!(!said(s).contains(&(ELDER, I_CHATTER)), "its end ran during the talk");
        }
        !ended(s).is_empty()
    });
    assert!(over && kept, "{:?} {:?}", said(&s), s.events());
    assert_eq!(ended(&s), [("goodbye", 3)]);
    assert_eq!(said(&s)[..3], [(ELDER, I_ELDER[0]), (DOCTOR, I_ELDER[1]), (ELDER, I_ELDER[2])]);
    assert!(!s.game.events.iter().any(|e| matches!(e.kind, EventKind::LineEnded { cut: true, .. })));
    // Its end runs once, and then the doctor greets.
    assert!(run_until(&mut s, 30.0, |s| s.game.dialogue_actor() == Some(DOCTOR)), "{:?}", s.events());
    assert_eq!(said(&s).iter().filter(|l| **l == (ELDER, I_CHATTER)).count(), 1);
    assert!(s.events().iter().any(|e| matches!(e, AiEvent::TalkOver { package } if package.0 == P_ELDER)));
    s.game.end_dialogue();
    assert!(run_until(&mut s, 15.0, |s| current(s, ELDER) == Some(P_STAND)), "the elder goes on to its next package");
}

/// A talk whose last frame is the frame of the periodic choice still ends its package as
/// done, its end run, whatever the package's condition says by then.
#[test]
fn a_talk_that_ends_as_its_actor_chooses_still_runs_the_packages_end() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    while s.game.in_actor_conversation(ELDER) {
        // The next choice is always due.
        s.game.extra.get_mut(&ELDER).unwrap().package_due = Some(0.0);
        run_until(&mut s, 0.25, |_| true);
    }
    assert!(run_until(&mut s, 1.0, |s| said(s).contains(&(ELDER, I_CHATTER))), "{:?}", said(&s));
}

/// A package SetPackDuration timed out during its talk ends with the talk, not in it.
#[test]
fn a_duration_that_runs_out_in_the_talk_waits_for_its_end() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    let e = s.game.extra.get_mut(&ELDER).unwrap();
    (e.package_ends, e.package_ends_by_schedule) = (Some((FormId(P_ELDER), 0.0)), false);
    run_until(&mut s, 0.5, |_| false);
    assert_eq!(current(&s, ELDER), Some(P_ELDER));
    assert!(run_until(&mut s, 60.0, |s| !s.game.in_actor_conversation(ELDER)));
    assert_eq!(ended(&s), [("goodbye", 3)]);
    assert!(run_until(&mut s, 1.0, |s| current(s, ELDER) == Some(P_STAND)));
}

/// The doctor's own force greet, given to her by a script during the talk, waits for its
/// end rather than cut it.
#[test]
fn a_force_greet_of_the_one_talked_to_waits_for_the_talks_end() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    call(&mut s, "AddScriptPackage", DOCTOR, &[ArgValue::Value(Value::Ref(P_DOCTOR_GREET))]);
    assert!(run_until(&mut s, 60.0, |s| s.game.dialogue_actor() == Some(DOCTOR)));
    assert_eq!(ended(&s), [("goodbye", 3)]);
}

/// A script's EvaluatePackage during the talk is obeyed at once, as before (GECK wiki: it
/// drops even a Must Complete package).
#[test]
fn a_scripts_evaluate_package_during_the_talk_is_obeyed() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    call(&mut s, "EvaluatePackage", ELDER, &[]);
    assert_eq!(current(&s, ELDER), Some(P_STAND));
}

/// A talk begun by a Say To line that leads on is its package's until its last line.
#[test]
fn a_say_to_package_that_leads_on_lasts_for_the_whole_talk() {
    let mut f = elder_fixture();
    f.data.package_defs.get_mut(&FormId(P_ELDER)).unwrap().dialogue.as_mut().unwrap().say_to = true;
    let mut s = elder_sim(&f);
    assert!(run_until(&mut s, 120.0, |s| {
        assert!(s.game.speech.is_empty() || said(s).contains(&(ELDER, I_CHATTER)) || current(s, ELDER) == Some(P_ELDER));
        !ended(s).is_empty()
    }));
    assert_eq!(said(&s)[..3], [(ELDER, I_ELDER[0]), (DOCTOR, I_ELDER[1]), (ELDER, I_ELDER[2])]);
    assert!(run_until(&mut s, 1.0, |s| said(s).contains(&(ELDER, I_CHATTER))), "its end runs after the talk");
}

/// A game saved during the talk and loaded: the talk goes on, and is the package's.
#[test]
fn a_talk_goes_on_over_a_save_and_a_load() {
    let f = elder_fixture();
    let old = mid_talk(&f);
    let snap = old.game.snapshot();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let game = fnv_extender::restore(&f.data, world, old.game.cfg, &snap).unwrap();
    let mut ai = Ai::new(AiConfig { walk_speed: 100.0, run_speed: 400.0, ..AiConfig::default() });
    for a in [ELDER, DOCTOR] {
        ai.add(&game, a).unwrap();
    }
    let mut s = Sim { game, ai, nav: nav() };
    s.run(1.0);
    assert_eq!((current(&s, ELDER), s.agent(R_ELDER).talk), (Some(P_ELDER), Some(Talking::Speaking)));
    for _ in 0..240 {
        s.run(0.25);
        if !s.game.in_actor_conversation(ELDER) {
            break;
        }
        assert_eq!(current(&s, ELDER), Some(P_ELDER));
        assert!(!said(&s).contains(&(ELDER, I_CHATTER)));
    }
    assert_eq!(ended(&s), [("goodbye", 3)]);
    s.run(1.0);
    assert!(said(&s).contains(&(ELDER, I_CHATTER)));
}

// ---- nobody waits for ever -----------------------------------------------------------

/// What breaks a talk off still does, and its package lets both sides go: either one
/// dead or disabled.
#[test]
fn a_talk_ends_when_either_side_dies_or_is_disabled() {
    for gone in [ELDER, DOCTOR] {
        for kill in [true, false] {
            let f = elder_fixture();
            let mut s = mid_talk(&f);
            if kill {
                s.game.extra.entry(gone).or_default().dead = true;
            } else {
                call(&mut s, "Disable", gone, &[]);
            }
            let left = if gone == ELDER { DOCTOR } else { ELDER };
            assert!(run_until(&mut s, 30.0, |s| !s.game.in_actor_conversation(left)), "{gone} kill={kill}");
            assert_ne!(ended(&s), [("goodbye", 3)], "{gone} kill={kill}");
            assert!(!s.game.in_package_talk(ELDER) && !s.game.in_package_talk(DOCTOR));
            if left == ELDER {
                assert!(run_until(&mut s, 15.0, |s| current(s, ELDER) == Some(P_STAND)), "{gone} kill={kill}");
            }
        }
    }
}

/// One in a fight, or moved by a script, is not kept in its package by the talk.
#[test]
fn a_fight_or_a_scripts_move_releases_the_package() {
    for fight in [true, false] {
        let f = elder_fixture();
        let mut s = mid_talk(&f);
        assert!(s.game.in_package_talk(ELDER));
        if fight {
            s.game.awareness.actors.entry(ELDER).or_default().state = fnv_game::awareness::State::Combat;
        } else {
            call(&mut s, "MoveTo", ELDER, &[ArgValue::Value(Value::Ref(MARK_WAIT))]);
        }
        assert!(!s.game.in_package_talk(ELDER), "fight={fight}");
        assert_eq!(s.game.update_package(ELDER), Some(FormId(P_STAND)), "fight={fight}");
    }
}

/// Both sides out of the loaded area: the talk ends there, with the package's end.
#[test]
fn a_talk_left_behind_in_the_unloaded_area_ends() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    for a in [ELDER, DOCTOR] {
        assert!(s.ai.set_high(&s.game, a, false));
    }
    assert!(run_until(&mut s, 60.0, |s| said(s).contains(&(ELDER, I_CHATTER))));
    assert!(run_until(&mut s, 40.0, |s| current(s, ELDER) == Some(P_STAND)));
}

/// The player's own talk with either side ends it, as before (#9090).
#[test]
fn the_players_talk_still_ends_a_packages_talk() {
    for who in [ELDER, DOCTOR] {
        let f = elder_fixture();
        let mut s = mid_talk(&f);
        assert!(s.game.start_dialogue(who, None).is_ok());
        assert_eq!(ended(&s), [("cut", 2)], "{who}");
        assert!(!s.game.in_package_talk(ELDER) && !s.game.in_package_talk(DOCTOR));
        s.game.end_dialogue();
        assert!(run_until(&mut s, 15.0, |s| current(s, ELDER) == Some(P_STAND)), "{who}");
    }
}

/// In a co-op game the world runs on behind a conversation with a player: the end of a
/// package whose talk the player's own cut waits until that conversation closes.
#[test]
fn in_co_op_the_packages_end_waits_for_the_players_conversation() {
    let f = elder_fixture();
    let mut s = mid_talk(&f);
    (s.game.coop_game, s.game.world_runs_in_menu) = (true, true);
    assert!(s.game.start_dialogue(ELDER, None).is_ok());
    assert_eq!(ended(&s), [("cut", 2)]);
    s.game.tick();
    assert!(s.game.in_player_conversation(ELDER));
    assert!(!s.game.extra[&ELDER].package_goal_met);
    s.game.end_dialogue();
    assert!(run_until(&mut s, 2.0, |s| said(s).contains(&(ELDER, I_CHATTER))), "{:?}", said(&s));
}

// ---- #9161: a script package that has said its line goes ------------------------------

/// #9161, in the order of the report's log: a script gives an actor a Say To package, it
/// walks up, says its one line (Goodbye, Say Once) to the other actor, and the package is
/// over with the line: the next script check finds it gone, with the player in the cell
/// and the package Continue If PC Near too. Before, it stayed current (done) for 14.4 s
/// of running time and then until the next choice, or for as long as the player was near.
#[test]
fn a_script_package_that_has_said_its_line_to_an_actor_is_over() {
    for general in [0, flags::CONTINUE_IF_PC_NEAR, flags::MUST_COMPLETE] {
        let mut f = elder_fixture();
        f.data.package_defs.get_mut(&FormId(P_CALL)).unwrap().flags |= general;
        f.data.infos.get_mut(&FormId(I_CALL)).unwrap().say_once = true;
        let mut s = elder_sim(&f);
        s.game.world.set_global(FormId(G_TALK), 1.0).unwrap();
        s.run(1.0);
        assert_eq!(current(&s, ELDER), Some(P_STAND));
        call(&mut s, "AddScriptPackage", ELDER, &[ArgValue::Value(Value::Ref(P_CALL))]);
        let mut frames = 0;
        while !said(&s).contains(&(ELDER, I_CALL)) || s.game.is_talking(ELDER) {
            assert_eq!(current(&s, ELDER), Some(P_CALL));
            s.run(0.25);
            frames += 1;
            assert!(frames < 200, "{:?}", s.events());
        }
        assert_eq!(ended(&s), [("goodbye", 1)]);
        s.run(0.25);
        assert_eq!(current(&s, ELDER), Some(P_STAND), "flags {general:#x}: {:?}", s.game.extra[&ELDER]);
        assert_eq!(s.game.extra[&ELDER].script_package, None);
        assert!(s.events().iter().any(|e| matches!(e, AiEvent::TalkOver { package } if package.0 == P_CALL)));
        // Said once, and not taken up again.
        s.run(30.0);
        assert_eq!(said(&s).iter().filter(|l| l.1 == I_CALL).count(), 1);
        assert_eq!(current(&s, ELDER), Some(P_STAND));
    }
}

/// With a schedule duration still running the finished script package stays, as any does.
#[test]
fn a_script_talk_package_with_time_left_stays() {
    let mut f = elder_fixture();
    f.data.package_defs.get_mut(&FormId(P_CALL)).unwrap().schedule.duration = 3;
    let mut s = elder_sim(&f);
    s.game.world.set_global(FormId(G_TALK), 1.0).unwrap();
    call(&mut s, "AddScriptPackage", ELDER, &[ArgValue::Value(Value::Ref(P_CALL))]);
    s.run(60.0);
    assert!(s.game.extra[&ELDER].package_goal_met);
    assert_eq!(current(&s, ELDER), Some(P_CALL));
}

// ---- #9491: a walk-up that fails ------------------------------------------------------

/// A mover that stops the elder's walk where it stands, as the engine's does when its
/// body has no room on the way ahead (`WalkEvent::Arrived`), until freed.
struct Stuck(bool);

impl Mover for Stuck {
    fn open(&mut self, _: FormId, _: u32) -> bool {
        true
    }

    fn walk(&mut self, actor: FormId, walker: &mut Walker, _: &NavGraph, _: f32) -> Option<WalkEvent> {
        (self.0 && actor == ELDER).then(|| {
            walker.follower = None;
            WalkEvent::Arrived
        })
    }
}

fn run_stuck(s: &mut Sim, seconds: f64, stuck: bool) {
    for _ in 0..(seconds * 4.0) as usize {
        s.game.tick();
        s.ai.update_moved(&mut s.game, &s.nav, 0.25, &mut Stuck(stuck));
    }
}

/// #9491, in the order of the report's log: the walk to the other actor ends where it
/// began, over 1,200 units away. No talk opens from there: the elder waits, tries the way
/// again, and talks once it has got there.
#[test]
fn a_failed_walk_up_does_not_open_the_talk_from_afar() {
    let f = elder_fixture();
    let mut s = elder_sim(&f);
    run_stuck(&mut s, 40.0, true);
    assert_eq!((s.talks(), said(&s).len()), (0, 0), "{:?}", s.events());
    let tries = s.events().iter().filter(|e| matches!(e, AiEvent::FollowNoWay { target, .. } if *target == DOCTOR)).count();
    assert!((3..=6).contains(&tries), "{tries}: {:?}", s.events());
    assert_eq!(current(&s, ELDER), Some(P_ELDER));
    // Free again: it comes up and talks face to face.
    run_stuck(&mut s, 60.0, false);
    assert_eq!(s.talks(), 1, "{:?}", s.events());
    assert!(s.events().iter().any(|e| matches!(e, AiEvent::Talk { away, .. } if *away <= 200.0)));
}

/// One that never gets there gives the package up after [`FOLLOW_NO_WAY_GIVE_UP`], Must
/// Complete or not, and goes on to its next one: neither side waits for ever.
#[test]
fn a_walk_up_that_never_succeeds_gives_the_package_up() {
    let mut f = elder_fixture();
    f.data.package_defs.get_mut(&FormId(P_ELDER)).unwrap().flags |= flags::MUST_COMPLETE;
    let mut s = elder_sim(&f);
    run_stuck(&mut s, fnv_ai::carry::FOLLOW_NO_WAY_GIVE_UP + 40.0, true);
    assert_eq!(s.talks(), 0);
    assert!(s.events().iter().any(|e| matches!(e, AiEvent::Unreachable { package, .. } if package.0 == P_ELDER)), "{:?}", s.events());
    assert_eq!(current(&s, ELDER), Some(P_STAND));
}

/// A target off the navmesh (an intercom on a wall) is talked to from the end of the way,
/// farther than the activate distance, as before.
#[test]
fn a_target_off_the_navmesh_is_talked_to_from_the_ways_end() {
    let f = elder_fixture();
    let mut s = elder_sim(&f);
    s.game.set_actor_place(DOCTOR, Some(FormId(CELL)), [1600.0, 1000.0, 0.0], 0.0).unwrap();
    s.ai.agents.remove(&DOCTOR);
    run_stuck(&mut s, 40.0, false);
    assert!(s.events().iter().any(|e| matches!(e, AiEvent::Talk { away, .. } if *away > 300.0)), "{:?}", s.events());
}
