//! Repairs a load makes to a save that an earlier NVForever left in a state the original
//! game cannot reach, where the game's own scripts would then leave the player stuck.
//! Each is [design]: a fix for our own earlier fault, made once, said in the log, and
//! doing nothing to a save the original's rules could have made.
//!
//! - **The Lucky 38's outer door** (#6059). Victor's entrance lines and his scripts open
//!   the outer door `Lucky38EntranceDoorActor` with `SetOpenState 1` and set
//!   `VDialogueLucky38Entrance.L38EntranceOpen` to 1 in the same lines, so a player who
//!   has been inside has both [observed: every script of FalloutNV.esm that names the
//!   door or the variable, `fnvtool script decompile`; nothing closes the door or clears
//!   the variable]. Before v0.7.0 the door did not block (#1541), so a player could walk
//!   in past Victor and leave neither set. Once House is neutralized, Victor's own
//!   script and the casino's exit door disable him without opening the door (SCPT
//!   0x001629AA, `VLucky38ExitDoorScript` 0x0016450B), and nothing else opens it: such a
//!   save could never go back in. A save that says the player has been inside
//!   (`VStoryEventVisitsLucky38` ≥ 1) without the door's variable set gets the door
//!   opened and the variable set, as Victor's lines do.
//! - **Stopped MCM quest** (#3916, #6261, #6455) [design]. The Mod Configuration Menu's
//!   start-enabled `MCM` quest is meant to remain running so it can register and drive
//!   the pause-menu entry. An earlier build could leave `MCM` stopped in a saved game,
//!   and nothing in the mod restarts it once stopped. When both `MCM` and `MCMMods` are
//!   present in the load order, `MCM` is start-enabled, and the restored save has `MCM`
//!   stopped, restore restarts `MCM` via `Game::start_quest` while preserving existing
//!   quest script variables.
//! - **Caravan cards carried as items** [design]. The original never keeps the player's
//!   cards as items: each card's script runs `AddCardToPlayer` when it is added and takes
//!   it away (docs/spec-notes/caravan.md §2). Until 2026-10-23 RemoveAllItems ran no OnAdd,
//!   so the cards of Ringo's Caravan Deck stayed in the inventory, and a save made then
//!   lists each as a barter and Misc row. On load every card item the player carries goes
//!   into `PlayerState::caravan.cards`, one entry per card form, and the items go.

use crate::game::{Game, InstKey};
use fnv_script::vm::Value;
use fnv_sim::FormId;

/// Run every repair on a game just restored from a save, logging a line for each made;
/// the references they changed, to be drawn again.
pub fn after_restore(g: &mut Game) -> Vec<FormId> {
    let mut changed = Vec::new();
    if let Some((door, line)) = lucky38_entrance(g) {
        tracing::info!("save repair: {line}");
        changed.push(door);
    }
    if let Some(line) = stopped_mcm_quest(g) {
        tracing::info!("save repair: {line}");
    }
    if let Some(line) = carried_caravan_cards(g) {
        tracing::info!("save repair: {line}");
    }
    changed
}

/// Caravan cards a save carries as items, see the module notes: each moves into the
/// player's cards as the card's own script would have (`crate::caravan::add_card`, one per
/// card form) and the items go. `None` when the player carries none.
fn carried_caravan_cards(g: &mut Game) -> Option<String> {
    use fnv_sim::forms::ItemKind;
    let inv = g.world.peek(FormId::PLAYER_REF)?.inventory.as_ref()?;
    let mut carried: Vec<(FormId, i32)> = Vec::new();
    for (item, _, _) in inv.groups() {
        let is_card = g.world.forms.item(item).is_some_and(|f| f.kind == ItemKind::CaravanCard) && g.data.caravan_cards.contains_key(&item);
        if is_card && !carried.iter().any(|(i, _)| *i == item) {
            carried.push((item, inv.count(item)));
        }
    }
    let mut moved = 0;
    for (item, n) in carried {
        if n > 0 && g.world.remove_item(FormId::PLAYER_REF, item, n).is_ok() && crate::caravan::add_card(g, item) {
            moved += 1;
        }
    }
    (moved > 0).then(|| format!("{moved} Caravan cards carried as items moved into the player's cards: an earlier build left the cards Ringo's deck gave in the inventory, where the original's card scripts take them away"))
}

/// Restart a stopped start-enabled `MCM` quest when The Mod Configuration Menu (`MCM` +
/// `MCMMods`) is loaded, see the module notes. `None` when the mod is absent, `MCM` is not
/// start-enabled, or `MCM` is already running.
fn stopped_mcm_quest(g: &mut Game) -> Option<String> {
    let mcm = g.data.by_edid("MCM")?;
    g.data.by_edid("MCMMods")?;
    if !g.data.quests.get(&mcm)?.start_enabled() {
        return None;
    }
    if g.quest_state(mcm).running {
        return None;
    }
    if !g.start_quest(mcm) {
        return None;
    }
    Some(format!(
        "restarted stopped start-enabled MCM quest {mcm}: an earlier build could leave The Mod Configuration Menu stopped on restore (#3916, #6261, #6455)"
    ))
}

/// The Lucky 38's outer door, see the module notes. `None` when the load order has no
/// such door, variable or global, or the save needs nothing.
fn lucky38_entrance(g: &mut Game) -> Option<(FormId, String)> {
    let data = g.data;
    let visited = data.by_edid("VStoryEventVisitsLucky38")?;
    let quest = data.by_edid("VDialogueLucky38Entrance")?;
    let door = data.by_edid("Lucky38EntranceDoorActor")?;
    if g.world.global(visited).ok()? < 1.0 {
        return None;
    }
    let script = data.quests.get(&quest)?.script;
    let index = data.script(script?)?.var_index("L38EntranceOpen")?;
    let key = InstKey::Quest { quest };
    if g.var(key, index).num() == 1.0 {
        return None;
    }
    g.set_ref_open(door, true).ok()?;
    g.store(key, script, index, Value::Num(1.0), "save repair", false);
    Some((door, format!(
        "the Lucky 38's outer door {door} opened and VDialogueLucky38Entrance.L38EntranceOpen set: the player has been inside, but an earlier build let them in past Victor without opening it, and with House neutralized nothing else would (#6059)"
    )))
}
