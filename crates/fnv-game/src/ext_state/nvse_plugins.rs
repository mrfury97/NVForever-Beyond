//! What `nvse_plugins` and the rules share, apart from the functions that work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

impl Game<'_> {
    /// Whether `item` has been marked unique via `ToggleItemUnique` (and therefore
    /// excluded as an optional repair-part source in the item repair menu)
    /// [documented: GECK wiki ToggleItemUnique / IsItemUnique].
    pub fn is_item_unique(&self, item: FormId) -> bool {
        self.gaps.unique_items.contains(&item)
    }
}
