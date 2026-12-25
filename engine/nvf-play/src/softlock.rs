//! The soft-lock watchdog in the game (issue #2365): `fnv_game::softlock` run each frame
//! the game runs, its findings in the log.
//!
//! - The clock is real seconds in play or in a conversation (a conversation's lines go
//!   on in real time), not the pause menu, another menu or a loading screen; one frame
//!   counts [`FRAME_CAP`] at most, so a hitch is not a hold.
//! - A menu the engine draws itself (the repair menu, a container) has no screen while a
//!   conversation is open (`dialogue::sync_state` keeps the state `Dialogue`), so one set
//!   under a conversation is `menu_never_opens` (#2308). Barter is the exception: it is
//!   drawn over a conversation (`menu::ActiveMenu`), so a menu the engine has open counts
//!   as shown ([`menu_shown`]).
//! - Log, a warning, once per hold: `softlock: <kind> for <s> s: <what holds the player>`.
//!   A `menu_never_opens` hold then closes the menu (`softlock: menu <code> closed: …`), so
//!   the conversation goes on (issue #5713).
//!   The player reports read it as a `softlock` anomaly (nvforever `reports/anomaly.rs`),
//!   and it is a `softlock` line of the script trace.
//! - The controls a load door's script took and no greeter gives back are given back
//!   (`fnv_game::softlock::DoorWatch`, #9468): `softlock: the controls are back: …`.
//! - Test aid `NVF_PLAY_TEST_SOFTLOCK_SECS=<seconds>`: the `controls_held` limit (30 s
//!   otherwise), for a check that cannot wait that long.

use crate::pause::Paused;
use crate::script::{is_script_menu, ScriptState};
use crate::{PlaySet, PlayState};
use bevy::prelude::*;
use fnv_game::softlock::{DoorWatch, Limits, Outside, Watchdog};

/// Seconds one frame may add to a hold.
const FRAME_CAP: f64 = 0.25;

pub struct SoftlockPlugin;

impl Plugin for SoftlockPlugin {
    fn build(&self, app: &mut App) {
        let mut limits = Limits::default();
        if let Some(v) = std::env::var("NVF_PLAY_TEST_SOFTLOCK_SECS").ok().filter(|v| !v.trim().is_empty()) {
            match v.trim().parse::<f64>() {
                Ok(s) if s.is_finite() && s > 0.0 => {
                    limits.controls = s;
                    info!("test aid NVF_PLAY_TEST_SOFTLOCK_SECS: controls held {s} s with no story event is a soft lock");
                }
                _ => warn!("test aid NVF_PLAY_TEST_SOFTLOCK_SECS: expected seconds above 0, got {v:?}"),
            }
        }
        app.insert_resource(SoftlockWatch { dog: Watchdog::new(limits), doors: DoorWatch::default(), found: 0 }).add_systems(Update, watch.in_set(PlaySet::Sync));
    }
}

#[derive(Resource)]
pub struct SoftlockWatch {
    dog: Watchdog,
    doors: DoorWatch,
    /// Findings this session.
    pub found: u32,
}

impl SoftlockWatch {
    pub(crate) fn reset(&mut self) {
        self.dog = Watchdog::new(self.dog.limits);
        self.doors = DoorWatch::default();
        self.found = 0;
    }
}

/// Whether the game's menu (`Game::menu`) has a screen the player can answer: any menu
/// while playing, a script's own menu (a message box) or a menu the engine has open
/// (`engine_open`: barter over a conversation) in a conversation.
fn menu_shown(state: PlayState, menu: Option<u16>, engine_open: bool) -> bool {
    engine_open || !(state == PlayState::Dialogue && menu.is_some_and(|m| !is_script_menu(m)))
}

fn watch(
    real: Res<Time<Real>>,
    state: Res<State<PlayState>>,
    paused: Res<Paused>,
    active: Option<Res<crate::menu::ActiveMenu>>,
    mut script: ResMut<ScriptState>,
    mut watch: ResMut<SoftlockWatch>,
) {
    let state = *state.get();
    if paused.0 || !matches!(state, PlayState::Playing | PlayState::Dialogue) {
        return;
    }
    let dt = real.delta_secs_f64().min(FRAME_CAP);
    let Some(rt) = script.rt.as_mut() else { return };
    if let Some((doors, secs)) = watch.doors.step(&mut rt.game, dt) {
        let names: Vec<String> = doors.iter().map(|d| rt.game.data.name(*d)).collect();
        warn!("softlock: the controls are back: the script of {} held them for {secs:.0} s and nobody came to give them back", names.join(", "));
    }
    let g = &rt.game;
    let outside = Outside { menu_shown: menu_shown(state, g.menu, active.is_some_and(|a| a.0.is_some())) };
    let Some(f) = watch.dog.step(g, dt, outside) else { return };
    watch.found += 1;
    warn!("softlock: {} for {:.0} s: {}", f.kind.name(), f.seconds, f.text);
    script.trace_note(serde_json::json!({"kind": "softlock", "what": f.kind.name(), "seconds": f.seconds.round(), "text": f.text}));
    // A menu no screen answers holds the conversation for good: closed, the conversation
    // goes on (issue #5713: a mod's script left the Pip-Boy's 1002 open with nothing drawn
    // and every conversation after it held its first line).
    if let Some(code) = script.rt.as_mut().and_then(|rt| release(&mut rt.game, f.kind)) {
        warn!("softlock: menu {code} closed: nothing on screen answers for it");
    }
}

/// After a finding of `kind`: a `menu_never_opens` hold closes the menu that holds the
/// conversation (its code returned); other holds are only reported.
fn release(g: &mut fnv_game::game::Game, kind: fnv_game::softlock::Kind) -> Option<u16> {
    if kind != fnv_game::softlock::Kind::MenuNeverOpens {
        return None;
    }
    let code = g.menu?;
    g.close_menu();
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::MENU_BARTER;

    #[test]
    fn barter_over_a_conversation_is_shown() {
        // The engine draws barter while the state stays Dialogue (`menu::ActiveMenu`).
        assert!(menu_shown(PlayState::Dialogue, Some(MENU_BARTER), true));
        // Not open on the engine's side (a menu the scripts set that nothing draws).
        assert!(!menu_shown(PlayState::Dialogue, Some(MENU_BARTER), false));
        assert!(menu_shown(PlayState::Playing, Some(MENU_BARTER), false));
        assert!(menu_shown(PlayState::Dialogue, None, false));
        // A barter held past MENU_SECS is therefore no `menu_never_opens`: with the menu
        // shown, `fnv_game::softlock` finds no hold (its tests: a shown menu holds nothing).
    }

    #[test]
    fn a_menu_never_opened_is_closed_and_other_holds_are_only_reported() {
        // Issue #5713: the scripts' 1002 with no Pip-Boy held every conversation.
        let mut state = ScriptState::over_no_plugins();
        let g = &mut state.rt.as_mut().unwrap().game;
        g.open_menu(fnv_game::game::menus::INVENTORY);
        assert_eq!(release(g, fnv_game::softlock::Kind::ControlsHeld), None);
        assert_eq!(g.menu, Some(fnv_game::game::menus::INVENTORY));
        assert_eq!(release(g, fnv_game::softlock::Kind::MenuNeverOpens), Some(fnv_game::game::menus::INVENTORY));
        assert_eq!(g.menu, None);
        assert_eq!(release(g, fnv_game::softlock::Kind::MenuNeverOpens), None, "nothing left to close");
    }
}
