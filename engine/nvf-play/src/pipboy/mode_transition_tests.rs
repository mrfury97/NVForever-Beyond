//! Scoped regression tests verifying `GetPipBoyMode` reports transition phases
//! (`0` closed, `2` raising, `3` up, `4` lowering) across the full Pip-Boy open/close
//! animation lifecycle so scripts do not hide `pipboyscreen:0` during dismissal, while
//! resting phases defer to live `Game::menu_open(menus::PIPBOY)` for same-frame toggles.

use super::*;
use bevy::ecs::system::RunSystemOnce;
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;

fn query_mode(world: &mut World) -> f64 {
    let mut state = world.resource_mut::<crate::script::ScriptState>();
    let rt = state.rt.as_mut().unwrap();
    match rt
        .game
        .run_query(
            "Begin Function {}\nSetFunctionValue (GetPipBoyMode)\nEnd",
            RunCtx::default(),
        )
        .unwrap()
    {
        XVal::Num(n) => n,
        other => panic!("GetPipBoyMode must return a number, got {other:?}"),
    }
}

#[test]
fn get_pipboy_mode_reports_raising_up_lowering_and_down_transitions() {
    let mut world = World::new();
    world.insert_resource(crate::script::ScriptState::over_no_plugins());
    world.insert_resource(PipBoy::default());

    // Initial state: closed (0).
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 0.0);

    // Tab opens Pip-Boy: arm begins raising -> mode 2.
    world.resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.open_menu(menus::INVENTORY);
    world.resource_mut::<PipBoy>().raise();
    assert_eq!(world.resource::<PipBoy>().phase, Phase::Raising);
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 2.0);

    // Raise finishes at HOLD_SECONDS -> Phase::Up -> mode 3 (via live menu_open).
    world.resource_mut::<PipBoy>().advance(HOLD_SECONDS + 0.01);
    assert_eq!(world.resource::<PipBoy>().phase, Phase::Up);
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 3.0);

    // Tab closes Pip-Boy: menu closes immediately while arm plays lowering clip -> mode 4
    // (must NOT drop straight to 0 while lowering!).
    world.resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.close_menu();
    world.resource_mut::<PipBoy>().lower();
    assert_eq!(world.resource::<PipBoy>().phase, Phase::Lowering);
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 4.0);

    // Mid-lowering frame still reports 4.
    world.resource_mut::<PipBoy>().advance(0.15);
    assert_eq!(world.resource::<PipBoy>().phase, Phase::Lowering);
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 4.0);

    // Lowering clip completes -> Phase::Down -> mode 0.
    world.resource_mut::<PipBoy>().advance(CLIP_SECONDS);
    assert_eq!(world.resource::<PipBoy>().phase, Phase::Down);
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 0.0);
}

#[test]
fn hidden_startup_warming_still_reports_closed_mode_zero() {
    let mut world = World::new();
    world.insert_resource(crate::script::ScriptState::over_no_plugins());
    world.insert_resource(PipBoy {
        phase: Phase::Raising,
        warming: Some(Warming {
            since: std::time::Instant::now(),
            frames: 0,
            asked_at: 0,
            covered: true,
            device: true,
            saved_frame: Frame::Device,
            saved_page: None,
            drawn: false,
        }),
        ..default()
    });
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 0.0);
}

#[test]
fn same_frame_toggle_pipboy_updates_get_pipboy_mode_immediately_in_resting_phase() {
    let mut world = World::new();
    world.insert_resource(crate::script::ScriptState::over_no_plugins());
    world.insert_resource(PipBoy::default());

    // Sync in resting Phase::Down leaves `ui.pipboy_mode == None` so live script menu
    // toggles are reflected immediately on the same frame before the next sync runs.
    world.run_system_once(sync_pipboy_mode).unwrap();
    assert_eq!(query_mode(&mut world), 0.0);

    let mode_after_toggle = {
        let mut state = world.resource_mut::<crate::script::ScriptState>();
        let rt = state.rt.as_mut().unwrap();
        match rt
            .game
            .run_query(
                "Begin Function {}\nTogglePipBoy 1003\nSetFunctionValue (GetPipBoyMode)\nEnd",
                RunCtx::default(),
            )
            .unwrap()
        {
            XVal::Num(n) => n,
            other => panic!("GetPipBoyMode must return a number, got {other:?}"),
        }
    };
    assert_eq!(mode_after_toggle, 3.0);
}

#[test]
fn menu_close_before_follow_menu_publishes_lowering_mode_four_for_device_pipboy() {
    let mut world = World::new();
    world.insert_resource(crate::script::ScriptState::over_no_plugins());
    world.insert_resource(ActiveMenu::default());
    world.insert_resource(PipBoy { frame: Frame::Device, phase: Phase::Up, ..default() });

    // `OnExit(PlayState::Menu)` cleared `ActiveMenu` and `run_scripts` closed menu 1002,
    // while `follow_menu` has not yet run in `PlaySet::Ui` to transition `Phase::Up` -> `Lowering`.
    // Pre-script sync must report mode 4 (lowering) instead of a 1-frame 0 dip.
    world.run_system_once(sync_pipboy_lowering_before_scripts).unwrap();
    assert_eq!(query_mode(&mut world), 4.0);

    // Screen-mode Pip-Boy has no lowering animation: it drops straight to 0.
    world.resource_mut::<PipBoy>().frame = Frame::Screen;
    world.resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.ui.pipboy_mode = None;
    world.run_system_once(sync_pipboy_lowering_before_scripts).unwrap();
    assert_eq!(query_mode(&mut world), 0.0);
}

#[test]
fn engine_menu_open_and_close_run_handlers_with_live_world_and_transition_modes() {
    use fnv_esm::{
        raw::{write_subrecords, Subrecord},
        Plugin,
    };
    use fnv_sim::{FormId, World as SimWorld};

    const TEST_PIPBOY: FormId = FormId(0x0001_5038);
    let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
    let z = |text: &str| [text.as_bytes(), &[0]].concat();
    let rec = |sig: &[u8; 4], id: u32, subs: &[Subrecord]| {
        let body = write_subrecords(subs);
        [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
    };
    let top = |sig: &[u8; 4], body: &[u8]| {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
    };
    let mut bmdt = Vec::with_capacity(8);
    bmdt.extend(PIPBOY_SLOT.to_le_bytes());
    bmdt.extend([0u8; 4]);
    let plugin_bytes = [
        rec(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(b"NPC_", &rec(b"NPC_", FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))])),
        top(
            b"ARMO",
            &rec(
                b"ARMO",
                TEST_PIPBOY.0,
                &[sub(b"EDID", z("PipBoy")), sub(b"FULL", z("Pip-Boy 3000")), sub(b"BMDT", bmdt)],
            ),
        ),
    ]
    .concat();
    let plugins = [Plugin::parse(&plugin_bytes, "PipBoyModeTest.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let forms = script.rt.as_ref().unwrap().game.world.forms;
    let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
    let mut sim_world = SimWorld::new(forms, refs, Default::default());
    sim_world.add_item(FormId::PLAYER_REF, TEST_PIPBOY, 1).unwrap();
    sim_world.equip_scripted(FormId::PLAYER_REF, TEST_PIPBOY).unwrap();
    // Power Armor holo-panel mod masks the Pip-Boy to slot 0 while closed, keeping it equipped.
    sim_world.mutate_item_override(TEST_PIPBOY, |o| o.slots = Some(0));
    let mut sim = crate::sim::SimState { forms, refs, world: sim_world };

    // An authored Pip-Boy masked to 0 while closed still resolves to Frame::Device.
    assert!(wears_pipboy(&sim));
    assert_eq!(frame_for(false, wears_pipboy(&sim)), Frame::Device);

    {
        let rt = script.rt.as_mut().unwrap();
        let setup = r#"Begin Function {}
SetOnMenuOpenEventHandler (Begin Function {int iMenu}
    Player.AuxVarSetFlt "*_open_mode" (GetPipBoyMode)
    if GetPipBoyMode == 3
        return
    endif
    if Player.GetEquipped PipBoy
        Player.AuxVarSetFlt "*_open_ran" 1
        SetEquipmentSlotsMask 64 PipBoy
        ResetPipboyManager
    endif
End) 1 1002
SetOnMenuCloseEventHandler (Begin Function {int iMenu}
    Player.AuxVarSetFlt "*_close_mode" (GetPipBoyMode)
    if GetPipBoyMode <= 3
        return
    endif
    if Player.GetEquipped PipBoy
        Player.AuxVarSetFlt "*_close_ran" 1
        SetEquipmentSlotsMask 0 PipBoy
    endif
End) 1 1002
End"#;
        crate::script::with_world(rt, &mut sim, |rt| {
            rt.game.run_query(setup, RunCtx::default()).unwrap();
        });
    }

    // Fresh open publishes GetPipBoyMode == 2 and swaps the live simulation world in so
    // OnMenuOpen 1002 sees Player.GetEquipped, restores slot 64, and calls ResetPipboyManager.
    crate::script::engine_menu_opened_in_world(Some(&mut script), Some(&mut sim), Mode::Inventory);
    assert_eq!(sim.world.effective_slots(TEST_PIPBOY), Some(PIPBOY_SLOT));
    {
        let rt = script.rt.as_mut().unwrap();
        let read = |rt: &mut crate::script::Runtime, expr: &str| match rt
            .game
            .run_query(&format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd"), RunCtx::default())
            .unwrap()
        {
            XVal::Num(n) => n,
            other => panic!("expected numeric result for {expr}, got {other:?}"),
        };
        assert_eq!(read(rt, "Player.AuxVarGetFlt \"*_open_mode\""), 2.0);
        assert_eq!(read(rt, "Player.AuxVarGetFlt \"*_open_ran\""), 1.0);
        assert_eq!(rt.game.ui.pipboy_resets, 1);
    }

    // Closing publishes GetPipBoyMode == 4 and runs OnMenuClose 1002 against the live world,
    // restoring the zeroed slot mask on the live simulation world.
    crate::script::engine_menu_closed_in_world(Some(&mut script), Some(&mut sim), Mode::Inventory);
    assert_eq!(sim.world.effective_slots(TEST_PIPBOY), Some(0));
    {
        let rt = script.rt.as_mut().unwrap();
        let read = |rt: &mut crate::script::Runtime, expr: &str| match rt
            .game
            .run_query(&format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd"), RunCtx::default())
            .unwrap()
        {
            XVal::Num(n) => n,
            other => panic!("expected numeric result for {expr}, got {other:?}"),
        };
        assert_eq!(read(rt, "Player.AuxVarGetFlt \"*_close_mode\""), 4.0);
        assert_eq!(read(rt, "Player.AuxVarGetFlt \"*_close_ran\""), 1.0);
    }
}
