//! What `nvse_jip3` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use std::collections::HashMap;

/// The JohnnyGuitar events whose handlers this file keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JgEvent {
    /// Every frame (SetJohnnyOnRenderUpdateEventHandler).
    RenderUpdate,
    /// An actor is killed (SetJohnnyOnDyingEventHandler).
    Dying,
    /// A quest is completed (SetJohnnyOnCompleteQuestEventHandler).
    CompleteQuest,
    /// A challenge is completed (SetJohnnyOnChallengeCompleteEventHandler).
    ChallengeComplete,
}

/// This file's session state (not saved).
#[derive(Debug, Default)]
pub struct Jip3State {
    /// The last exterior door the player used (GetPCLastExteriorDoor).
    pub last_exterior_door: Option<FormId>,
    /// The player's cell when each script last asked GetPCMovedCell, by the script's
    /// calling reference and quest.
    pub moved_seen: HashMap<(Option<FormId>, Option<FormId>), Option<FormId>>,
    /// JohnnyGuitar's event handlers set here: (event, function, filter form or list).
    pub jg_handlers: Vec<(JgEvent, XVal, Option<FormId>)>,
    /// FreezeTime's mode: game time stands still (`Game::tick`).
    pub time_frozen: bool,
    /// The quantized game clock at the last RenderUpdate dispatch: its handlers'
    /// GetSecondsPassed is the time since (docs/spec-notes/jip-callback-clock.md).
    pub render_clock: Option<f64>,
    /// Transient `RefreshItemsList` request for the engine's open item/recipe menu.
    pub refresh_items_list: bool,
}

impl Game<'_> {
    /// The player used door `door`: kept when it stands outside (GetPCLastExteriorDoor).
    pub fn note_player_door(&mut self, door: FormId) {
        let outside = self.cell_of(door).is_some_and(|c| self.world.placed.world_of(c).is_some());
        if outside {
            self.gaps.jip3.last_exterior_door = Some(door);
        }
    }
}
