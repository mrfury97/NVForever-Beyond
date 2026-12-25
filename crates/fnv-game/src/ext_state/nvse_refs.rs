//! What `nvse_refs` and the rules share, apart from the functions that work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

impl Game<'_> {
    pub fn persistent(&self, r: FormId) -> bool {
        if let Some(&on) = self.other.persistent_overrides.get(&r) {
            return on;
        }
        if r == FormId::PLAYER_REF {
            return true;
        }
        self.world.placed.get(r).is_some_and(|p| p.flags & fnv_sim::refs::FLAG_PERSISTENT != 0 || p.in_persistent_group)
    }
}

impl Game<'_> {
    /// The references now in `cell`, in FormID order: placed there or moved there. One
    /// picked up (deleted) only with `taken` [documented: GetFirstRef, IncludeTakenRefs].
    pub fn refs_in_cell(&self, cell: FormId, taken: bool) -> Vec<FormId> {
        let mut out: Vec<FormId> = self.world.placed.by_cell.get(&cell).into_iter().flatten().copied().collect();
        self.world.changed_in_cell(cell, &mut out);
        out.sort();
        out.dedup();
        out.retain(|&r| self.cell_of(r) == Some(cell) && (taken || !self.world.peek(r).is_some_and(|s| s.deleted())));
        out
    }
}
