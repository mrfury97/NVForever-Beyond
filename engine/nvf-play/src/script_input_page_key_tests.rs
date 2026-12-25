use super::*;
use crate::script::ScriptState;
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;

#[test]
fn dik_page_navigation_keys_reach_queries_and_key_handlers() {
    for (key, code) in [(KeyCode::PageUp, 0xC9u16), (KeyCode::PageDown, 0xD1)] {
        assert_eq!(key_code(key), Some(code));
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ScriptBlocked>()
            .add_message::<MouseWheel>()
            .insert_resource(ScriptState::over_no_plugins())
            .add_systems(PreUpdate, script_input)
            .add_systems(Update, |mut state: ResMut<ScriptState>| {
                state.rt.as_mut().unwrap().game.tick();
            });

        {
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let files = fnv_ui::MemSource::default().with(
                "keys.xml",
                r#"<menu name="HUDMainMenu"><_Down>0</_Down><_Up>0</_Up></menu>"#,
            );
            game.ui_tree.load_menu(&files, "keys.xml").unwrap();
            for (event, field) in [("SetOnKeyDownEventHandler", "_Down"), ("SetOnKeyUpEventHandler", "_Up")] {
                let setup = format!(
                    "Begin Function {{}}\nSetFunctionValue ({event} (Begin Function {{int key}}\n\
                     SetUIFloat \"HUDMainMenu/{field}\" key\nEnd) 1 {code})\nEnd"
                );
                assert_eq!(game.run_query(&setup, RunCtx::default()).unwrap(), XVal::Num(1.0));
            }
        }

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        for _ in 0..2 {
            app.update();
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let mut call = |name, arg| fnv_extender::nvse::call(game, &RunCtx::default(), name, None, &[XVal::Num(arg)]).unwrap().unwrap();
            assert_eq!(call("iskeypressed", f64::from(code)), XVal::Num(1.0));
            assert_eq!(call("getkeypress", 0.0), XVal::Num(f64::from(code)));
            assert_eq!(game.ui_tree.get_float("HUDMainMenu/_Down"), Some(f64::from(code)));
            assert_eq!(game.ui_tree.get_float("HUDMainMenu/_Up"), Some(0.0));
        }

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(key);
        app.update();
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        assert!(!game.input.held.contains(&code));
        assert_eq!(game.ui_tree.get_float("HUDMainMenu/_Up"), Some(f64::from(code)));
    }
}
