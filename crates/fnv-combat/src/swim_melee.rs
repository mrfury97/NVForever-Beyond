//! How an actor fights in close combat while it swims (#7535). Headless; the engine asks
//! [`holds_blows`] each frame of an NPC's fight.
//!
//! An actor whose character swims (its feet off the bed, deeper than wading:
//! docs/spec-notes/physics.md §6.6) strikes no blow in close combat, neither an ordinary
//! one nor a power attack or a lunge. Once it wades or stands it fights as on land.
//!
//! - **In the original** [observed: captures p55b_swim_ghoul_7535, p55b_swim_coyote_7535,
//!   p55b_swim_lakelurk_7535 and p55b_swim_fiend_7535, 2026-12-24, an open lake, one run
//!   each]: a ghoul, a coyote, a lakelurk and a bare-handed fiend came up to a swimming
//!   player and trod water in front of them, still in combat: two blows in 11 trials of
//!   about 36 s, against 20 to 25 a trial on dry land. Where they could stand in shallow
//!   water they struck at about their pace on land.
//! - Those two blows came early, 250 to 300 units from the player, before the attacker had
//!   reached them. Ours strikes none at all [design].
//! - An actor with a melee weapon in hand and an indoor pool (Vault 34's, the player's
//!   report R-VK2Q8SCS) were not watched; they follow the same rule [hypothesis].
//!
//! Creatures flagged No Combat in Water hold their shots too (`npc_combat.rs`)
//! [documented: GECK wiki Animation Tab]; this rule leaves guns alone.

/// Whether an actor holds its blows now: it swims (`swims`) and fights in close combat
/// (`melee`: a melee weapon, bare hands or a creature's own attack), module notes.
pub fn holds_blows(swims: bool, melee: bool) -> bool {
    swims && melee
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swimmer_strikes_no_blow() {
        assert!(holds_blows(true, true));
    }

    #[test]
    fn wading_or_standing_fights_as_on_land() {
        assert!(!holds_blows(false, true));
    }

    #[test]
    fn a_swimmers_gun_is_not_held_by_this_rule() {
        assert!(!holds_blows(true, false));
    }
}
