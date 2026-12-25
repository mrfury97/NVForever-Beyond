//! What `nvse_notes` and the rules share, apart from the functions that work on it (#9648).

use crate::data::NoteDef;
use crate::game::Game;
use fnv_sim::FormId;

impl Game<'_> {
    /// A note as it is now: the session's edits, else the record.
    pub fn note(&self, id: FormId) -> Option<&NoteDef> {
        self.note_edits.get(&id).or_else(|| self.data.notes.get(&id))
    }

    /// What a note plays now ([`crate::holotapes::tape_of`]), the session's edits applied.
    pub fn note_tape(&self, id: FormId) -> Option<crate::holotapes::Tape> {
        crate::holotapes::tape_of(self.data, self.note(id)?)
    }
}
