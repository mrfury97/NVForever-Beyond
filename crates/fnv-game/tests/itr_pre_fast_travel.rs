use fnv_extender::traits::*;
use crate::jip_fast_travel_event::{fixture, game, LINKED_MARKER, WRLD};
use fnv_sim::FormId;

#[test]
fn itr_pre_fast_travel_passes_the_map_marker_and_a_zero_return_is_sticky() {
    for return_value in [None, Some(""), Some("SetFunctionValue 1"), Some("SetFunctionValue 0")] {
        let fixture = fixture();
        let mut game = game(&fixture);
        game.set_found_markers([FormId(LINKED_MARKER)]);
        let before = game.world.get(FormId::PLAYER_REF).unwrap().clone();
        if let Some(line) = return_value {
            game.run_source(&format!(r#"SetEventHandler "ITR:OnPreFastTravel" (begin function {{ref rPlayer, ref rMarker, ref rWorld}}
PrintC "%i|%i|%i" rPlayer rMarker rWorld
{line}
end)
SetEventHandler "ITR:OnPreFastTravel" (begin function {{ref rPlayer}}
SetFunctionValue 1
end)"#), Default::default()).unwrap();
        }
        let allowed = return_value != Some("SetFunctionValue 0");
        assert_eq!(game.fast_travel(FormId(LINKED_MARKER)), allowed, "{return_value:?}");
        let after = game.world.get(FormId::PLAYER_REF).unwrap();
        if allowed {
            assert_eq!(after.pos, [2150.0, 620.0, 12.0]);
        } else {
            assert_eq!((after.cell, after.pos, after.rot), (before.cell, before.pos, before.rot));
        }
        if return_value.is_some() {
            assert_eq!(game.console_out, [format!("00000014|{LINKED_MARKER:08X}|{WRLD:08X}")]);
        } else {
            assert!(game.console_out.is_empty());
        }
    }
}
