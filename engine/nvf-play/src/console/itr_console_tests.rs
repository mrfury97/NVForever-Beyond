use super::*;

#[test]
fn itr_console_open_and_close_fire_once_per_edge() {
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.run_source(r#"SetEventHandler "ITR:OnConsoleOpen" (Begin Function {}
PrintC "opened"
End)
SetEventHandler "ITR:OnConsoleClose" (Begin Function {}
PrintC "closed"
End)"#, Default::default()).unwrap();
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    let mut console = Console::default();
    for open in [false, true, true, false, false] {
        set_console_open(&mut console, open, false, Some(&mut script), Some(&mut sim), None);
    }
    assert_eq!(script.rt.as_mut().unwrap().game.console_out, ["opened", "closed"]);
}

#[test]
fn itr_console_commands_report_prefix_selection_and_batch_order_before_execution() {
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.game.run_source(r#"SetEventHandler "ITR:OnConsoleCommand" (Begin Function {string_var cmd, string_var line, ref caller}
float health
if caller == player
PrintC "player caller"
else
PrintC "no caller"
endif
PrintC "%z|%z" cmd line
let health := player.GetAV Health
if health == 70
PrintC "before 70"
elseif health == 91
PrintC "before 91"
else
PrintC "before other"
endif
End)"#, Default::default()).unwrap();
    let run = |rt: &mut Runtime, line: &str, selected, origin| {
        run_call(rt, &ConsoleCall { line: line.into(), selected, active_quest: None, origin, repl_mode: false });
        std::mem::take(&mut rt.game.console_out)
    };
    let direct = run(rt, "Player.SetAV Health 70", None, CommandOrigin::Typed);
    assert_eq!(direct[0], "player caller");
    assert_eq!(direct[1], "setav|Player.SetAV Health 70");
    let direct = run(rt, "GetAV Health", None, CommandOrigin::Typed);
    assert_eq!(direct, ["no caller", "getav|GetAV Health", "before 70"]);
    let direct = run(rt, "GetAV Health", Some(FormId::PLAYER_REF.0), CommandOrigin::Typed);
    assert_eq!(direct[0], "player caller");

    let selected = FormId::PLAYER_REF;
    run_call(rt, &ConsoleCall::programmatic("SetPos X 12".into(), Some(selected.0)));
    assert_eq!(rt.game.world.get(selected).unwrap().pos[0], 12.0);
    assert!(rt.game.console_out.is_empty(), "the editor move must stay silent");

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("commands.bat"), "player.SetAV Health 91
player.GetAV Health
").unwrap();
    let (_, lines) = batch_lines("commands.bat", &[dir.path().to_path_buf()]).unwrap();
    let mut queue = VecDeque::new();
    prepend_batch(&mut queue, &lines, CommandOrigin::Typed);
    let (line, origin) = queue.pop_front().unwrap();
    assert_eq!(origin, CommandOrigin::Batch);
    let first = run(rt, &line, None, origin);
    assert_eq!(first, ["player caller", "setav|player.SetAV Health 91", "before 70"]);
    let (line, origin) = queue.pop_front().unwrap();
    let second = run(rt, &line, None, origin);
    assert_eq!(second, ["player caller", "getav|player.GetAV Health", "before 91"]);
    assert!(queue.is_empty());
    prepend_batch(&mut queue, &lines, CommandOrigin::Programmatic);
    assert!(queue.iter().all(|(_, origin)| *origin == CommandOrigin::Programmatic));
}

#[test]
fn itr_console_mixed_batch_waits_for_the_script_line_before_cls() {
    let dir = tempfile::tempdir().unwrap();
    let batch = dir.path().join("mixed.txt");
    std::fs::write(&batch, "player.SetAV Health 91\ncls\n").unwrap();
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.run_source(r#"player.SetAV Health 70
SetEventHandler "ITR:OnConsoleCommand" (Begin Function {string_var cmd, string_var line, ref caller}
PrintC "%z %g" cmd (player.GetAV Health)
End)"#, Default::default()).unwrap();
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) })
        .insert_resource(script)
        .insert_resource(Console { open: true, input: format!("bat \"{}\"", batch.display()), ..Default::default() })
        .insert_resource(crate::save::SaveConfig::with_dir(None))
        .init_resource::<NextState<PlayState>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::pause::PlayClock>()
        .init_resource::<ConsoleAid>()
        .init_resource::<SearchIndex>()
        .init_resource::<crate::save::SaveLog>()
        .init_resource::<crate::collision_view::CollisionView>()
        .init_resource::<crate::editor::Editor>()
        .add_message::<KeyboardInput>()
        .add_message::<crate::loading::TravelRequest>()
        .add_message::<crate::poker::OpenPoker>()
        .add_message::<crate::save::SaveRequest>()
        .add_message::<crate::save::LoadRequest>()
        .add_systems(Update, typing);
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Enter, logical_key: Key::Enter, state: bevy::input::ButtonState::Pressed,
        text: None, repeat: false, window: Entity::PLACEHOLDER,
    });
    app.update();
    // Stand in for the script frame while keeping the overlay's actual input and batch path.
    app.world_mut().resource_scope(|world, mut sim: Mut<SimState>| {
        let mut st = world.resource_mut::<ScriptState>();
        let call = st.console.pop().unwrap();
        let rt = st.rt.as_mut().unwrap();
        assert_eq!(rt.game.console_out, ["bat 70"]);
        let reply = crate::script::with_world(rt, &mut sim, |rt| run_call(rt, &call));
        assert_eq!(rt.game.console_out, ["bat 70", "setav 70"]);
        st.console_out.push(reply);
    });
    app.update();
    assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_out, ["bat 70", "setav 70"]);
    app.world_mut().resource_mut::<ScriptState>().console_out.clear();
    app.update();
    assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_out, ["bat 70", "setav 70", "cls 91"]);
    assert!(app.world().resource::<Console>().lines.is_empty());
}

/// #7915: the console's open and close events reach the world as the frame's scripts do.
#[test]
fn itr_console_handlers_reach_the_world_as_under_run_scripts() {
    use crate::script::world_reach_tests::{as_run_scripts, scripts, walled, REACHED};
    let (mut phys, place) = walled();
    for (event, open) in [("ITR:OnConsoleOpen", true), ("ITR:OnConsoleClose", false)] {
        let (mut reference, mut ref_sim) = scripts(&[event]);
        let expected = as_run_scripts(&mut reference, &mut ref_sim, &mut phys, place, event);
        assert_eq!(expected, [REACHED]);
        let (mut script, mut sim) = scripts(&[event]);
        let mut console = Console { open: !open, ..Default::default() };
        set_console_open(&mut console, open, false, Some(&mut script), Some(&mut sim), crate::script::WorldReach::new(Some(&mut phys), Some(place)));
        assert_eq!(std::mem::take(&mut script.rt.as_mut().unwrap().game.console_out), expected, "{event}");
    }
}
