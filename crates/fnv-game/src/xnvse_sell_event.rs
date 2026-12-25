//! xNVSE's `OnSell` event and `GetSoldItemInvRef` (docs/spec-notes/ext-events.md §2.1,
//! #9154).
//!
//! [documented: NVSE Event Handling; GECK wiki event handler table, OnSell] `OnSell`
//! passes the sold item (base form), then the seller (the player or the vendor); it never
//! fired before xNVSE 6.2.8, which NVForever's handler lists follow past
//! (`nvse_handler_lists.rs`). [documented: GetSoldItemInvRef] the inventory reference of
//! the item sold; [observed: jip-world-12.md, probe `w6d9_36`] it reads 0 outside a sale.
//!
//! Where it fires: nvf-play's barter (`menu::model`, `accept`) calls [`Game::sold`] once
//! the trade has moved the goods and the caps, with one [`Sale`] per line that changed
//! hands, both ways: what the player sold (the player the seller) and what the vendor
//! sold (the vendor the seller) [hypothesis: the "player or vendor" of the table means
//! both directions; after the trade, not before; docs/handoff/observer-checks/
//! 9154-onsell.md].
//!
//! Not this: the `OnSell` begin block of a script stays unrun, as in the original
//! (`game::event::ON_SELL`).

use crate::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// One line of an accepted trade: `count` of `item` went from `seller` to `buyer` (the
/// container that now holds it: the player, or the vendor's stock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sale {
    /// The item's base form.
    pub item: FormId,
    /// The player, or the vendor (the actor, not its stock container).
    pub seller: FormId,
    /// Where the item went: the player, or the container holding the vendor's goods.
    pub buyer: FormId,
    pub count: i32,
}

impl Game<'_> {
    /// A trade was accepted: `OnSell` once per line, when a handler waits for it. While
    /// each handler runs, GetSoldItemInvRef answers the sold item's inventory reference in
    /// the inventory it went to (the item is there now) [hypothesis: which inventory]; 0
    /// again once the handlers are done.
    pub fn sold(&mut self, sales: &[Sale]) {
        if !self.handled("onsell") {
            return;
        }
        for s in sales.iter().filter(|s| s.count > 0) {
            let inv_ref = self.temp_ref(s.buyer, s.item);
            let before = self.other.sold_item.replace(inv_ref);
            self.dispatch_event("OnSell", vec![XVal::Ref(s.item.0), XVal::Ref(s.seller.0)], None);
            self.other.sold_item = before;
        }
    }

    /// GetSoldItemInvRef: the item an `OnSell` handler is running for, else 0.
    pub fn sold_item_inv_ref(&self) -> FormId {
        self.other.sold_item.unwrap_or(FormId(0))
    }
}

#[cfg(test)]
#[path = "xnvse_sell_event_tests.rs"]
mod tests;
