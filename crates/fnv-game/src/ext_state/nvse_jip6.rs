//! What `nvse_jip6` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use crate::data::DestructionDef;
use fnv_sim::FormId;
use std::collections::HashMap;
use std::collections::HashSet;

/// What this batch keeps for the session (none of it is saved: AddDestructionStage's
/// "the changes will not be saved with the game" [documented]; the rest [hypothesis]).
#[derive(Debug, Default)]
pub struct Jip6State {
    /// Destruction data a setter changed, whole, by base form (`Game::destruction`).
    /// Carried across same-run loads via `Game::take_session` / `put_session`, not saved.
    pub destruction: HashMap<FormId, DestructionDef>,
    /// A creature's model list with each model on or off (ToggleCreatureModel), by base.
    pub creature_models: HashMap<FormId, Vec<(String, bool)>>,
    /// `crate::nvse::next_revision` at the last change of `creature_models`; 0 before any.
    /// Whatever changes `creature_models` sets it ([`Game::creature_model_stamp`]).
    pub creature_models_rev: u64,
    /// Messages SetMessageDisabled turned off.
    pub disabled_messages: HashSet<FormId>,
    /// ToggleCraftingMessages 0.
    pub crafting_messages_off: bool,
}

impl Game<'_> {
    /// A base form's destruction data: a setter's session copy first, else the record's.
    pub fn destruction(&self, base: FormId) -> Option<&DestructionDef> {
        self.other.jip6.destruction.get(&base).or_else(|| self.data.destructibles.get(&base))
    }

    /// A message's flags (DNAM: 1 Message Box, 2 Auto-display), SetMessageFlags' change
    /// first [documented: GetMessageFlags].
    pub fn message_flags(&self, m: FormId) -> u32 {
        match crate::live_reads::record_value(self, m, "DNAM", "") {
            Some(XVal::Num(x)) => x as u32,
            _ => self.data.messages.get(&m).map_or(0, |d| u32::from(d.message_box)),
        }
    }

    /// Whether SetMessageDisabled turned a message off: "a disabled message will never be
    /// displayed by the game" [documented: SetMessageDisabled].
    pub fn message_disabled(&self, m: FormId) -> bool {
        self.other.jip6.disabled_messages.contains(&m)
    }
}
