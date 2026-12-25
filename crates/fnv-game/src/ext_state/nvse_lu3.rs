//! The state `nvse_lu3` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use crate::data::PerkDef;
use fnv_sim::FormId;
use std::collections::HashMap;

/// The session state of batch 3.
#[derive(Debug, Clone, Default)]
pub struct Lu3State {
    /// Perks whose definition a script changed for the session (entries, `SetPerkLevel`,
    /// `SetPerkFlag`, `LNSetIsPlayable`): a copy of the record with the changes. Carried
    /// across same-run loads via `Game::take_session` / `put_session`, not saved
    /// [hypothesis: session-only, like other record setters].
    pub perk_edits: HashMap<FormId, PerkDef>,
    /// CopyFaceGenFrom's backup of an actor's look before its first copy, to undo it:
    /// its race, its sex and how many face matches it had.
    pub face_backup: HashMap<FormId, (Option<FormId>, bool, usize)>,
    /// The player's cell at the last frame, for OnCellEnter and OnCellExit; `None` in a
    /// game just started or loaded, so its first cell is entered (`Game::lu3_tick`).
    pub last_cell: Option<FormId>,
}

impl Game<'_> {
    /// A perk's definition as the session has it: the copy a script changed, else the
    /// record's.
    pub fn perk_def(&self, perk: FormId) -> Option<&PerkDef> {
        self.lu3.perk_edits.get(&perk).or_else(|| self.data.perk(perk))
    }
}
