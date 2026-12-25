use super::*;

#[test]
fn itr_vats_events_follow_playback_and_ignore_targeting_and_cancel() {
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.run_source(r#"SetEventHandler "ITR:OnVATSEnter" (Begin Function {ref target}
if target == player
PrintC "entry player"
endif
End)
SetEventHandler "ITR:OnVATSLeave" (Begin Function {int kills}
PrintC "leave %g" kills
End)"#, Default::default()).unwrap();
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    let mut step = |v: &VatsMode, was_firing, baseline: Option<f64>, total| {
        script.rt.as_mut().unwrap().game.player.misc_stats.insert(fnv_game::misc_stats::PEOPLE_KILLED, total);
        let exit = baseline.map(|kill_baseline| FiringExit { kill_baseline: Some(kill_baseline) });
        tell_itr_playback(v, was_firing, exit, Some(&mut script), &mut sim, None);
        std::mem::take(&mut script.rt.as_mut().unwrap().game.console_out)
    };
    let mut vats = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(20.0, 1, 100), ..Default::default() };
    assert!(step(&vats, false, None, 7.0).is_empty());
    vats.phase = Phase::Off;
    assert!(step(&vats, false, None, 7.0).is_empty());

    vats.queue.push(FormId::PLAYER_REF, None, 100.0).unwrap();
    vats.phase = Phase::Firing;
    let entered = step(&vats, false, None, 7.0);
    assert_eq!(entered, ["entry player"]);
    assert!(step(&vats, true, None, 7.0).is_empty());
    vats.phase = Phase::Off;
    assert_eq!(step(&vats, true, Some(7.0), 7.0), ["leave 0"]);
    assert_eq!(step(&vats, true, Some(7.0), 10.0), ["leave 3"]);
    assert_eq!(step(&vats, true, Some(7.0), 6.0), ["leave 0"]);
    assert!(step(&vats, false, None, 7.0).is_empty());
}

/// #7915: VATS' playback events reach the world as the frame's scripts do.
#[test]
fn itr_vats_handlers_reach_the_world_as_under_run_scripts() {
    use crate::script::world_reach_tests::{as_run_scripts, scripts, walled, REACHED};
    let (mut reference, mut ref_sim) = scripts(&["ITR:OnVATSEnter"]);
    let (mut phys, place) = walled();
    let expected = as_run_scripts(&mut reference, &mut ref_sim, &mut phys, place, "ITR:OnVATSEnter");
    assert_eq!(expected, [REACHED]);
    let (mut script, mut sim) = scripts(&["ITR:OnVATSEnter"]);
    let mut vats = VatsMode { phase: Phase::Firing, queue: MarkQueue::new(20.0, 1, 100), ..Default::default() };
    vats.queue.push(FormId::PLAYER_REF, None, 100.0).unwrap();
    tell_itr_playback(&vats, false, None, Some(&mut script), &mut sim, crate::script::WorldReach::new(Some(&mut phys), Some(place)));
    assert_eq!(std::mem::take(&mut script.rt.as_mut().unwrap().game.console_out), expected);
}
