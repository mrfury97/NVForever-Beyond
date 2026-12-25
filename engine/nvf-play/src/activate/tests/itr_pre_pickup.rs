use super::*;
use crate::script::ScriptState;

#[test]
fn itr_pre_pickup_direct_and_quick_use_honor_veto_and_allow() {
    for (ret, quick, expected) in [(None, false, 3), (Some(""), false, 3), (Some("SetFunctionValue 1"), false, 3), (Some("SetFunctionValue 0"), false, 0), (Some("SetFunctionValue 0"), true, 0)] {
        let mut app = scene(&[(STIM_REF, 60.0)]);
        let mut script = ScriptState::over_no_plugins();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.tweaks.quick_use = quick;
        if let Some(ret) = ret {
            game.run_source(&format!(r#"SetEventHandler "ITR:OnPrePickUp" (Begin Function {{ref baseItem, ref itemRef}}
ref actor
let actor := GetSelf
PrintC "%i|%i|%i" baseItem itemRef actor
{ret}
End)"#), Default::default()).unwrap();
        }
        app.insert_resource(script).add_message::<crate::ItemUsed>();
        app.update();
        assert_eq!(target(&app).map(|(id, _)| id), Some(STIM_REF));
        if quick {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ShiftLeft);
        }
        press_e(&mut app);
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        if ret.is_some() { assert_eq!(game.console_out, ["00000100|00000301|00000014"]); }
        let mut sim = app.world_mut().resource_mut::<SimState>();
        let reference = sim.world.get(FormId(STIM_REF)).unwrap();
        assert_eq!(reference.deleted(), expected > 0, "{ret:?}");
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(0x100)).unwrap(), expected, "{ret:?}");
    }
}
