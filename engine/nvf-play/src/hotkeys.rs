//! The player's hotkeys (docs/design/weapon-wheel.md §3, §4): eight slots on the keys
//! 1 to 8, the second of them Ammo Swap.
//!
//! - **What a slot holds**: one carried item the ITEMS page can equip or use (a weapon,
//!   apparel, an aid item, a book that teaches), with the mod flags and condition of the
//!   unit it came from, so a modded gun comes back as the modded one and of two copies
//!   the one hotkeyed comes back, not the other (#6173) [documented: menus\prefabs\
//!   hotkeys.xml, eight boxes; hypothesis: which kinds can be hotkeyed]. Slot 2 is Ammo
//!   Swap and holds nothing [documented: the same file puts `IM_AmmoSwap` in its place].
//!   An item is in one slot at most: putting it in another moves it [hypothesis].
//! - **Assigning**: on the Pip-Boy's ITEMS page, hold a hotkey's key and left-click an
//!   item (or press Enter on the selected one); the hotkey panel shows while the key is
//!   held (`crate::pipboy::hotkey_panel`) [design, the owner 2026-10-26: the game opens
//!   its panel with a Hotkey button (`IM_HotkeyButton`) instead].
//! - **Using a slot** ([`use_slot`]): as Enter on the ITEMS page, except that the weapon in
//!   hand stays in hand [design: no unequip by accident]: equip a weapon, put on or take
//!   off apparel, use one aid item. Of the units with the slot's mods the one whose
//!   condition is closest to the slot's is equipped (the hotkeyed one, worn a little
//!   since); with another copy of the same weapon in hand it is swapped for that one
//!   [design, #6173].
//! - **Item gone** ([`clear_gone`], #9283): once the player carries none of a slot's item
//!   (sold, dropped, used up, taken by a script) the slot is emptied, so the wheel, the
//!   HUD and the Pip-Boy's panel show it empty [hypothesis: the original clears it then;
//!   observer check `docs/handoff/observer-checks/9283-hotkey-gone-item.md`]. The slot
//!   remembers the item ([`GoneHotkeys`], saved too): when the player carries it again (a
//!   script that took the player's things gives them back) it is back in its slot, unless
//!   the player has put something else there or that item in another slot since [the
//!   owner 2026-12-21, base game behaviour as they know it; the observer check asks].
//!   Checked once a frame, after the frame's other systems ([`ClearGone`] in `Last`): a
//!   count that reaches 0 and comes back within one frame (a script's RemoveItem then
//!   AddItem, a stack moved to new extra data) keeps the slot [design].
//!   A weapon equipped from a slot (a key or the wheel) comes in holstered: one in hand
//!   is put away first, and the player draws the new one with Ready Item [design, the
//!   owner 2026-10-31, #1106; it may not match the original]. With a weapon drawn the
//!   equip waits until its holster clip has run, so the old weapon is the one seen and
//!   heard going away (`crate::weapon_wheel`'s `SwapWait`).
//! - **Saved** under `hotkeys` in the engine's part of a save ([`SAVE_HOOK`]); the
//!   remembered slots of gone items under `hotkeys_gone` ([`GONE_SAVE_HOOK`]).
//!
//! Log lines: `hotkeys: slot <n> holds <name> (<form>)`, `hotkeys: slot <n>: <outcome>`.

use fnv_extender::traits::*;
use crate::bindings::Control;
use crate::save::SaveHook;
use bevy::prelude::*;
use fnv_sim::forms::{FormStore, ItemKind};
use fnv_sim::world::SimError;
use fnv_sim::{FormId, Pick, World};
use serde::{Deserialize, Serialize};

/// The number of slots.
pub const SLOTS: usize = 8;
/// The slot that is Ammo Swap (key 2) [documented: hotkeys.xml].
pub const AMMO_SWAP: usize = 1;
/// Each slot's control, slot 0 first (key 1).
pub const CONTROLS: [Control; SLOTS] = [Control::Hotkey1, Control::AmmoSwap, Control::Hotkey3, Control::Hotkey4, Control::Hotkey5, Control::Hotkey6, Control::Hotkey7, Control::Hotkey8];

/// What a slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    /// The item's base form.
    pub item: u32,
    /// The mod flags of the unit it was assigned from (`Extra::mods`).
    #[serde(default)]
    pub mods: u8,
    /// The condition (0 to 1) of the unit it was assigned from, when it has one (weapons
    /// and armour): of several units with the slot's mods, the one closest to it is used
    /// (#6173). `None` in older saves: any of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<f32>,
}

impl Slot {
    /// A slot for `item` with no condition (any unit with `mods`).
    pub fn new(item: u32, mods: u8) -> Slot {
        Slot { item, mods, condition: None }
    }

    /// The text the assignment log line adds for the slot's condition.
    pub fn condition_note(&self) -> String {
        self.condition.map_or_else(String::new, |c| format!(", condition {:.0}%", c * 100.0))
    }
}

/// The eight slots, slot 0 being key 1, and whether slot 2 (key 2) is a hotkey like the
/// others instead of Ammo Swap: the player's Hotkey 2 tweak (#6527, not in the original;
/// `crate::tweaks::TweakSettings::hotkey_two`, kept in step each frame). Off, an item
/// left in slot 2 stays but is not used.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Hotkeys(pub [Option<Slot>; SLOTS], pub bool);

/// Why an item cannot go in a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Slot 2 is Ammo Swap.
    AmmoSwap,
    /// Not a weapon, apparel or aid item.
    NotUsable,
}

impl Hotkeys {
    /// Whether slot `index` is Ammo Swap now: slot 2, unless the Hotkey 2 tweak is on.
    pub fn is_ammo_swap(&self, index: usize) -> bool {
        index == AMMO_SWAP && !self.1
    }

    /// Empty slot `index` when it holds `slot` already (the Deselect Hotkeys tweak);
    /// whether it did.
    pub fn clear_if_holding(&mut self, index: usize, slot: Slot) -> bool {
        let holds = self.0.get(index).is_some_and(|s| s.is_some_and(|s| s.item == slot.item && s.mods == slot.mods));
        if holds {
            self.0[index] = None;
        }
        holds
    }

    /// Put `slot` in slot `index`; returns the slot it moved from, if it was in another.
    pub fn assign(&mut self, index: usize, slot: Slot, kind: Option<ItemKind>) -> Result<Option<usize>, Refused> {
        if self.is_ammo_swap(index) {
            return Err(Refused::AmmoSwap);
        }
        if !kind.is_some_and(can_hold) {
            return Err(Refused::NotUsable);
        }
        let from = self.0.iter().position(|s| s.is_some_and(|s| s.item == slot.item && s.mods == slot.mods)).filter(|&i| i != index);
        if let Some(i) = from {
            self.0[i] = None;
        }
        self.0[index] = Some(slot);
        Ok(from)
    }
}

/// The kinds of item a slot can hold.
pub fn can_hold(kind: ItemKind) -> bool {
    matches!(kind, ItemKind::Weapon | ItemKind::Armor | ItemKind::Aid | ItemKind::Book)
}

/// The slot a control is, if it is a hotkey.
pub fn index_of(c: Control) -> Option<usize> {
    CONTROLS.iter().position(|&k| k == c)
}

/// Normalise a `SetItemHotkeyIconPath` override to a path relative to `textures\` (lower
/// case, backslashes, collapsed separators, no leading separator or redundant
/// `data\textures\` / `textures\` prefix), returning `None` when empty [design:
/// `crate::interface::Pictures` prepends `textures\` when opening a picture's own file].
pub fn normalize_icon_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let norm = fnv_vfs::normalize(trimmed);
    let rel = norm.strip_prefix("data\\textures\\").or_else(|| norm.strip_prefix("textures\\")).unwrap_or(&norm);
    let rel = rel.trim_start_matches('\\');
    (!rel.is_empty()).then(|| rel.to_string())
}

/// The normalised hotkey icon override for `item`: first any explicit
/// `SetItemHotkeyIconPath` override, else the item's resolved ySI icon when `yUI.ini`
/// enables `[General] bSortingIcons = 1` and `[Sorting and Icons] bReplaceHotkeyIcons = 1`
/// [documented: SetItemHotkeyIconPath, yUI v1.4d `Data\NVSE\Plugins\yUI.ini`; design:
/// `normalize_icon_path`, `docs/spec-notes/yui-ini.md`].
pub fn icon_override(item: FormId, script: Option<&crate::script::ScriptState>) -> Option<String> {
    let game = &script?.rt.as_ref()?.game;
    game.item_hotkey_icon_path(item)
        .and_then(normalize_icon_path)
        .or_else(|| game.ysi_hotkey_icon_path(item).and_then(|p| normalize_icon_path(&p)))
}

/// What using a slot did.
#[derive(Debug, Clone, PartialEq)]
pub enum Used {
    /// Nothing in the slot.
    Empty,
    /// The slot's item is not carried.
    NotCarried,
    /// The weapon is already in hand.
    InHand,
    Equipped,
    TookOff,
    /// An aid item (or a book) was used up: its effects are the script runtime's
    /// (`crate::ItemUsed`).
    UsedUp(FormId),
    /// The simulation refused (broken, locked by a script, no Power Armor Training …).
    Refused(String),
}

impl Used {
    pub fn describe(&self, name: &str) -> String {
        match self {
            Used::Empty => "empty".into(),
            Used::NotCarried => format!("{name} is not carried"),
            Used::InHand => format!("{name} is already in hand"),
            Used::Equipped => format!("equipped {name}"),
            Used::TookOff => format!("took off {name}"),
            Used::UsedUp(_) => format!("used {name}"),
            Used::Refused(why) => format!("{name}: {why}"),
        }
    }
}

const PLAYER: FormId = FormId::PLAYER_REF;

/// The slots emptied because their item was gone, by slot (module notes): each is put
/// back when the player carries its item again.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct GoneHotkeys(pub [Option<Slot>; SLOTS]);

/// What [`clear_gone`] did to one slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GoneChange {
    /// Its item is no longer carried: emptied, and remembered.
    Emptied(usize, Slot),
    /// Its remembered item is carried again: back in the slot.
    Restored(usize, Slot),
}

/// Empty every slot whose item the player carries none of, remembering it in `gone`, and
/// put a remembered item back in its slot once the player carries it again (module notes);
/// what changed. A remembered item is forgotten when its slot holds something else now or
/// the item is in another slot. Nothing when the player has no inventory (no game yet).
pub fn clear_gone(hotkeys: &mut Hotkeys, gone: &mut GoneHotkeys, world: &mut World<'_>) -> Vec<GoneChange> {
    let Ok(inv) = world.inventory_mut(PLAYER) else { return Vec::new() };
    let mut changes = Vec::new();
    for i in 0..SLOTS {
        match (hotkeys.0[i], gone.0[i]) {
            (Some(s), _) if inv.count(FormId(s.item)) <= 0 => {
                hotkeys.0[i] = None;
                gone.0[i] = Some(s);
                changes.push(GoneChange::Emptied(i, s));
            }
            (Some(_), Some(_)) => gone.0[i] = None,
            (None, Some(s)) => {
                let elsewhere = hotkeys.0.iter().flatten().any(|h| h.item == s.item && h.mods == s.mods);
                if elsewhere || hotkeys.is_ammo_swap(i) {
                    gone.0[i] = None;
                } else if inv.count(FormId(s.item)) > 0 {
                    hotkeys.0[i] = Some(s);
                    gone.0[i] = None;
                    changes.push(GoneChange::Restored(i, s));
                }
            }
            _ => {}
        }
    }
    changes
}

/// The once-a-frame check that empties the slots of items no longer carried
/// ([`clear_gone`]).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClearGone;

/// [`clear_gone`] as a system: not while a save is being put back (the old game's slots
/// would be checked against the new game's inventory).
pub(crate) fn clear_gone_items(mut hotkeys: ResMut<Hotkeys>, mut gone: ResMut<GoneHotkeys>, sim: Option<ResMut<crate::sim::SimState>>, pending: Option<Res<crate::save::PendingEngine>>) {
    let Some(mut sim) = sim else { return };
    if pending.is_some() || (hotkeys.0.iter().all(Option::is_none) && gone.0.iter().all(Option::is_none)) {
        return;
    }
    let sim = &mut *sim;
    // Only a slot emptied or put back marks the resources changed.
    let before = gone.0;
    let changes = clear_gone(hotkeys.bypass_change_detection(), gone.bypass_change_detection(), &mut sim.world);
    if gone.0 != before {
        gone.set_changed();
    }
    if changes.is_empty() {
        return;
    }
    hotkeys.set_changed();
    for c in changes {
        let (i, s, what) = match c {
            GoneChange::Emptied(i, s) => (i, s, "no longer carried, emptied"),
            GoneChange::Restored(i, s) => (i, s, "carried again, back in its slot"),
        };
        let name = sim.name(FormId(s.item)).as_deref().unwrap_or("?").to_string();
        info!("hotkeys: slot {}: {name} ({}) {what}", i + 1, FormId(s.item));
    }
}

/// How many of a slot's item the player carries: of its units with the slot's mods, else
/// of any; and the units using the slot takes: with the slot's mods and, when the slot
/// has a condition, at the condition closest to it among them (#6173).
pub fn carried(world: &mut World<'_>, slot: Slot) -> (i32, Pick) {
    let item = FormId(slot.item);
    let Ok(inv) = world.inventory_mut(PLAYER) else { return (0, Pick::ANY) };
    let exact: i32 = inv.groups().filter(|g| g.0 == item && g.1.mods == slot.mods).map(|g| g.2).sum();
    if exact <= 0 {
        return (inv.count(item), Pick::ANY);
    }
    let mods = Pick::row(None, slot.mods);
    let near = slot.condition.and_then(|want| {
        inv.groups()
            .filter(|g| g.0 == item && g.1.picked(mods))
            .map(|g| g.1.condition_or_whole())
            .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
    });
    (exact, Pick::row(near, slot.mods))
}

/// Whether the unit of `item` in the player's hand (or on the body) is one `pick` names.
fn worn_is(world: &mut World<'_>, item: FormId, pick: Pick) -> bool {
    world.inventory_mut(PLAYER).is_ok_and(|inv| inv.groups().any(|g| g.0 == item && g.1.equipped && g.1.is_at(pick.condition) && pick.mods.is_none_or(|m| g.1.mods == m)))
}

/// Whether using the slot would put a new weapon in the player's hand: a carried weapon
/// that is not the one equipped (`use_slot` gives `Used::Equipped` for it).
pub fn takes_hand(world: &mut World<'_>, slot: Option<Slot>) -> bool {
    let Some(slot) = slot else { return false };
    let item = FormId(slot.item);
    if world.forms.item(item).map(|i| i.kind) != Some(ItemKind::Weapon) {
        return false;
    }
    let (count, pick) = carried(world, slot);
    // Another copy of the same weapon in hand is swapped for the slot's (#6173).
    count > 0 && !worn_is(world, item, pick)
}

/// Use a slot from a live engine path, notifying scripts before a weapon switch.
pub(crate) fn use_live_slot(
    sim: &mut crate::sim::SimState, script: Option<&mut crate::script::ScriptState>, slot: Option<Slot>,
) -> Used {
    if let Some(slot) = slot {
        crate::script::with_itr_weapon_events(script, sim, |game| {
            let (count, pick) = carried(&mut game.world, slot);
            if count > 0 {
                game.itr_before_weapon_equip(PLAYER, FormId(slot.item), pick, false);
            }
        });
    }
    use_slot(&mut sim.world, slot)
}

/// Use the item in a slot (module notes).
pub fn use_slot(world: &mut World<'_>, slot: Option<Slot>) -> Used {
    let Some(slot) = slot else { return Used::Empty };
    let item = FormId(slot.item);
    let forms: &FormStore = world.forms;
    let Some(kind) = forms.item(item).map(|i| i.kind) else { return Used::NotCarried };
    let (count, pick) = carried(world, slot);
    if count <= 0 {
        return Used::NotCarried;
    }
    let worn = world.inventory_mut(PLAYER).is_ok_and(|i| i.is_equipped(item));
    if worn {
        match kind {
            ItemKind::Armor => {
                return match world.unequip(PLAYER, item) {
                    Ok(_) => Used::TookOff,
                    Err(e) => Used::Refused(refusal(&e)),
                };
            }
            // Another copy of the same weapon in hand is swapped for the slot's (#6173).
            _ if worn_is(world, item, pick) => return Used::InHand,
            _ => {}
        }
    }
    match world.equip_at(PLAYER, item, pick) {
        Ok(e) if e.consumed => Used::UsedUp(item),
        Ok(_) => Used::Equipped,
        Err(e) => Used::Refused(refusal(&e)),
    }
}

fn refusal(e: &SimError) -> String {
    match e {
        SimError::Broken(_) => "broken".into(),
        SimError::EquipLocked { .. } => "locked by a script".into(),
        SimError::NoPowerArmorTraining(_) => "needs Power Armor Training".into(),
        other => other.to_string(),
    }
}

/// The slots in a save: eight entries, `null` for an empty one.
pub const SAVE_HOOK: SaveHook = SaveHook {
    key: "hotkeys",
    save: |w| {
        let h = w.get_resource::<Hotkeys>()?;
        h.0.iter().any(Option::is_some).then(|| serde_json::to_value(h.0).ok()).flatten()
    },
    load: |w, v| {
        let slots: [Option<Slot>; SLOTS] = serde_json::from_value(v.clone()).unwrap_or_default();
        // The Hotkey 2 tweak is the player's setting, not the save's.
        let two = w.get_resource::<Hotkeys>().is_some_and(|h| h.1);
        w.insert_resource(Hotkeys(slots, two));
        // The game before's remembered slots go; the save's own come with its
        // `hotkeys_gone` part (loaded after this one).
        w.insert_resource(GoneHotkeys::default());
    },
    remap: Some(remap_slots),
};

/// The remembered slots of gone items in a save ([`GoneHotkeys`]): eight entries, `null`
/// for none. Registered after [`SAVE_HOOK`].
pub const GONE_SAVE_HOOK: SaveHook = SaveHook {
    key: "hotkeys_gone",
    save: |w| {
        let g = w.get_resource::<GoneHotkeys>()?;
        g.0.iter().any(Option::is_some).then(|| serde_json::to_value(g.0).ok()).flatten()
    },
    load: |w, v| {
        let slots: [Option<Slot>; SLOTS] = serde_json::from_value(v.clone()).unwrap_or_default();
        w.insert_resource(GoneHotkeys(slots));
    },
    remap: Some(remap_slots),
};

/// Items by FormID: moved to the current load order; those of plugins no longer loaded
/// leave their slot empty.
fn remap_slots(v: &mut serde_json::Value, r: &fnv_save::PluginRemap) {
    if let Some(a) = v.as_array_mut() {
        for s in a.iter_mut() {
            let id = s.get("item").and_then(serde_json::Value::as_u64).map(|n| n as u32);
            match id.and_then(|id| r.map(id)) {
                Some(new) => s["item"] = serde_json::Value::from(new),
                None => *s = serde_json::Value::Null,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(item: u32) -> Slot {
        Slot::new(item, 0)
    }

    #[test]
    fn the_deselect_tweak_empties_the_slot_an_item_has() {
        let mut h = Hotkeys::default();
        assert_eq!(h.assign(4, slot(10), Some(ItemKind::Weapon)), Ok(None));
        assert!(!h.clear_if_holding(5, slot(10)), "another slot is left alone");
        assert!(!h.clear_if_holding(4, slot(11)), "another item is left alone");
        assert!(h.clear_if_holding(4, slot(10)));
        assert!(!h.clear_if_holding(4, slot(10)), "empty now");
    }

    #[test]
    fn an_item_takes_one_slot_and_moves() {
        let mut h = Hotkeys::default();
        assert_eq!(h.assign(0, slot(10), Some(ItemKind::Weapon)), Ok(None));
        assert_eq!(h.assign(4, slot(10), Some(ItemKind::Weapon)), Ok(Some(0)));
        assert_eq!(h.0[0], None);
        assert_eq!(h.0[4], Some(slot(10)));
        // Again in the same slot: nothing moves.
        assert_eq!(h.assign(4, slot(10), Some(ItemKind::Weapon)), Ok(None));
        // The same gun with mods is another unit: both may be hotkeyed.
        assert_eq!(h.assign(5, Slot::new(10, 1), Some(ItemKind::Weapon)), Ok(None));
        assert!(h.0[4].is_some() && h.0[5].is_some());
    }

    /// Of two copies of one weapon at different conditions, the key equips the one it was
    /// assigned from, and swaps to it from the other in hand (#6173).
    #[test]
    fn a_hotkey_equips_the_copy_it_was_assigned_from() {
        use crate::sim::test_world;
        use fnv_sim::forms::BaseData;
        use fnv_sim::inventory::Extra;
        let gun = FormId(0x100);
        let mut base = test_world::item_base(gun.0);
        let BaseData::Item(item) = &mut base.data else { unreachable!() };
        item.kind = ItemKind::Weapon;
        item.health = Some(100);
        let mut sim = test_world::sim(vec![base], Vec::new());
        let w = &mut sim.world;
        w.add_item_extra(PLAYER, gun, 1, Extra { condition: Some(0.3), ..Extra::default() }).unwrap();
        w.add_item_extra(PLAYER, gun, 1, Extra { condition: Some(0.9), ..Extra::default() }).unwrap();
        let in_hand = |w: &mut World<'_>| w.inventory_mut(PLAYER).unwrap().groups().find(|g| g.1.equipped).and_then(|g| g.1.condition);
        let hotkeyed = Slot { item: gun.0, mods: 0, condition: Some(0.9) };
        assert!(takes_hand(w, Some(hotkeyed)));
        assert_eq!(use_slot(w, Some(hotkeyed)), Used::Equipped);
        assert_eq!(in_hand(w), Some(0.9), "the hotkeyed copy, not the older one");
        assert!(!takes_hand(w, Some(hotkeyed)));
        assert_eq!(use_slot(w, Some(hotkeyed)), Used::InHand);
        // The other copy in hand: the key swaps to the hotkeyed one.
        w.equip_at(PLAYER, gun, Pick::at(Some(0.3))).unwrap();
        assert_eq!(in_hand(w), Some(0.3));
        assert!(takes_hand(w, Some(hotkeyed)));
        assert_eq!(use_slot(w, Some(hotkeyed)), Used::Equipped);
        assert_eq!(in_hand(w), Some(0.9));
        // Hotkeyed at 95 % and worn to 90 % since: still the closest.
        w.equip_at(PLAYER, gun, Pick::at(Some(0.3))).unwrap();
        assert_eq!(use_slot(w, Some(Slot { condition: Some(0.95), ..hotkeyed })), Used::Equipped);
        assert_eq!(in_hand(w), Some(0.9));
        // A slot from an older save (no condition): any copy will do, the one in hand stays.
        assert_eq!(use_slot(w, Some(Slot::new(gun.0, 0))), Used::InHand);
        assert_eq!(w.item_count(PLAYER, gun).unwrap(), 2);
    }

    /// A sim with a weapon (0x100), an aid item (0x101), a book (0x102) and apparel
    /// (0x103), two of each carried, all four hotkeyed (slots 1, 3, 4, 5).
    fn carried_four() -> (crate::sim::SimState, Hotkeys) {
        use crate::sim::test_world;
        use fnv_sim::forms::BaseData;
        let bases = [(0x100, ItemKind::Weapon), (0x101, ItemKind::Aid), (0x102, ItemKind::Book), (0x103, ItemKind::Armor)].map(|(id, kind)| {
            let mut b = test_world::item_base(id);
            let BaseData::Item(item) = &mut b.data else { unreachable!() };
            item.kind = kind;
            b
        });
        let mut sim = test_world::sim(bases.to_vec(), Vec::new());
        let mut h = Hotkeys::default();
        for (n, (i, b)) in [0, 2, 3, 4].into_iter().zip(bases.iter().enumerate()) {
            sim.world.add_item(PLAYER, b.id, 2).unwrap();
            let kind = [ItemKind::Weapon, ItemKind::Aid, ItemKind::Book, ItemKind::Armor][i];
            assert_eq!(h.assign(n, slot(b.id.0), Some(kind)), Ok(None));
        }
        (sim, h)
    }

    /// #9283: the last unit sold, dropped or used up empties its slot, and only its slot;
    /// one of two going keeps it.
    #[test]
    fn the_last_unit_gone_empties_its_slot_and_no_other() {
        let (mut sim, mut h) = carried_four();
        let mut g = GoneHotkeys::default();
        let w = &mut sim.world;
        let before = h.clone();
        // One of two: the slots stay.
        w.remove_item(PLAYER, FormId(0x100), 1).unwrap();
        assert!(matches!(use_slot(w, h.0[2]), Used::UsedUp(_)));
        assert!(clear_gone(&mut h, &mut g, w).is_empty());
        assert_eq!(h, before);
        // Sold (the vendor takes it): slot 1 empties, the others stay.
        w.remove_item(PLAYER, FormId(0x100), 1).unwrap();
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![GoneChange::Emptied(0, slot(0x100))]);
        assert_eq!(h.0[0], None);
        assert_eq!(&h.0[1..], &before.0[1..]);
        // Used up: the second aid item through its own hotkey.
        assert!(matches!(use_slot(w, h.0[2]), Used::UsedUp(_)));
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![GoneChange::Emptied(2, slot(0x101))]);
        // Dropped: both books at once.
        w.drop_item(PLAYER, FormId(0x102), 2).unwrap();
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![GoneChange::Emptied(3, slot(0x102))]);
        assert_eq!(h.0.iter().flatten().copied().collect::<Vec<_>>(), vec![slot(0x103)], "the apparel's slot is untouched");
        // The weapon given back (a script returning the player's things): back in slot 1.
        w.add_item(PLAYER, FormId(0x100), 1).unwrap();
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![GoneChange::Restored(0, slot(0x100))]);
        assert_eq!(h.0[0], Some(slot(0x100)));
        assert_eq!(g.0[0], None);
        // The book's slot given something else meanwhile: the book is forgotten there.
        assert_eq!(h.assign(3, slot(0x100), Some(ItemKind::Weapon)), Ok(Some(0)));
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![]);
        assert_eq!(g.0[3], None, "slot 4 holds the weapon now");
        w.add_item(PLAYER, FormId(0x102), 1).unwrap();
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![]);
        assert_eq!(h.0[3], Some(slot(0x100)));
        // The aid item hotkeyed again in another slot before it came back: forgotten in slot 3.
        w.add_item(PLAYER, FormId(0x101), 1).unwrap();
        assert_eq!(h.assign(6, slot(0x101), Some(ItemKind::Aid)), Ok(None));
        assert_eq!(clear_gone(&mut h, &mut g, w), vec![]);
        assert_eq!((h.0[2], g.0[2]), (None, None));
    }

    /// #9283, the owner 2026-12-21: a script that takes all the player's things and gives
    /// them back later leaves every hotkey as it was.
    #[test]
    fn items_taken_and_given_back_return_to_their_slots() {
        let (mut sim, mut h) = carried_four();
        let mut g = GoneHotkeys::default();
        let before = h.clone();
        let w = &mut sim.world;
        for id in 0x100..=0x103 {
            w.remove_item(PLAYER, FormId(id), 2).unwrap();
        }
        assert_eq!(clear_gone(&mut h, &mut g, w).len(), 4);
        assert!(h.0.iter().all(Option::is_none));
        // Frames pass with nothing carried: still remembered.
        assert!(clear_gone(&mut h, &mut g, w).is_empty());
        for id in 0x100..=0x103 {
            w.add_item(PLAYER, FormId(id), 2).unwrap();
        }
        assert_eq!(clear_gone(&mut h, &mut g, w).len(), 4);
        assert_eq!(h, before);
        assert_eq!(g, GoneHotkeys::default());
    }

    /// A modded unit hotkeyed and gone while a plain one of the same item is carried: the
    /// slot stays (using it takes the plain one, as `carried` says).
    #[test]
    fn another_unit_of_the_item_keeps_the_slot() {
        let (mut sim, mut h) = carried_four();
        h.0[0] = Some(Slot::new(0x100, 1));
        assert!(clear_gone(&mut h, &mut GoneHotkeys::default(), &mut sim.world).is_empty());
        assert_eq!(carried(&mut sim.world, h.0[0].unwrap()).0, 2);
    }

    /// The check as it runs: at the frame's end, not while a save is being put back, and a
    /// save made after it keeps the slot empty.
    #[test]
    fn the_frame_check_empties_gone_slots_and_the_save_keeps_them_empty() {
        let (sim, h) = carried_four();
        let mut app = App::new();
        app.insert_resource(sim).insert_resource(h.clone()).init_resource::<GoneHotkeys>().add_systems(Last, clear_gone_items.in_set(ClearGone));
        // Gone and back within one frame (outside the frame's systems): the slot stays [design].
        {
            let w = &mut app.world_mut().resource_mut::<crate::sim::SimState>().into_inner().world;
            w.remove_item(PLAYER, FormId(0x100), 2).unwrap();
            w.add_item(PLAYER, FormId(0x100), 1).unwrap();
        }
        app.update();
        assert_eq!(*app.world().resource::<Hotkeys>(), h);
        // Gone while a save is being put back: left for after it.
        app.world_mut().resource_mut::<crate::sim::SimState>().world.remove_item(PLAYER, FormId(0x101), 2).unwrap();
        app.world_mut().insert_resource(crate::save::PendingEngine(crate::save::EngineSnapshot::default(), "pending.nvfsave".into(), None));
        app.update();
        assert_eq!(*app.world().resource::<Hotkeys>(), h);
        app.world_mut().remove_resource::<crate::save::PendingEngine>();
        app.update();
        let now = app.world().resource::<Hotkeys>().clone();
        assert_eq!(now.0[2], None);
        assert_eq!(now.0.iter().flatten().count(), 3, "the other slots are untouched");
        // Saved and loaded: still empty, and the aid item still remembered for slot 3.
        let v = (SAVE_HOOK.save)(app.world()).expect("slots saved");
        assert!(v[2].is_null());
        let gv = (GONE_SAVE_HOOK.save)(app.world()).expect("remembered slots saved");
        (SAVE_HOOK.load)(app.world_mut(), &v);
        assert_eq!(*app.world().resource::<GoneHotkeys>(), GoneHotkeys::default(), "the hotkeys part clears the game before's");
        (GONE_SAVE_HOOK.load)(app.world_mut(), &gv);
        assert_eq!(*app.world().resource::<Hotkeys>(), now);
        assert_eq!(app.world().resource::<GoneHotkeys>().0[2], Some(slot(0x101)));
        // An older save that still holds a gone item: emptied on the first frame.
        let mut old = now.clone();
        old.0[2] = Some(slot(0x101));
        (SAVE_HOOK.load)(app.world_mut(), &serde_json::to_value(old.0).unwrap());
        app.update();
        assert_eq!(*app.world().resource::<Hotkeys>(), now);
        // The aid item given back after the load: in slot 3 again.
        app.world_mut().resource_mut::<crate::sim::SimState>().world.add_item(PLAYER, FormId(0x101), 1).unwrap();
        app.update();
        assert_eq!(*app.world().resource::<Hotkeys>(), h);
    }

    #[test]
    fn a_slots_condition_is_saved_and_old_slots_read_without_one() {
        let s = Slot { item: 7, mods: 1, condition: Some(0.5) };
        let back: Slot = serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
        assert_eq!(back, s);
        let old: Slot = serde_json::from_str(r#"{"item":7,"mods":1}"#).unwrap();
        assert_eq!(old, Slot::new(7, 1));
        assert!(!serde_json::to_string(&Slot::new(7, 1)).unwrap().contains("condition"));
    }

    #[test]
    fn slot_two_is_ammo_swap_and_misc_items_are_refused() {
        let mut h = Hotkeys::default();
        assert_eq!(h.assign(AMMO_SWAP, slot(10), Some(ItemKind::Weapon)), Err(Refused::AmmoSwap));
        assert_eq!(h.assign(2, slot(11), Some(ItemKind::Misc)), Err(Refused::NotUsable));
        assert_eq!(h.assign(2, slot(11), Some(ItemKind::Ammo)), Err(Refused::NotUsable));
        assert_eq!(h.assign(2, slot(12), None), Err(Refused::NotUsable));
        assert_eq!(h.assign(2, slot(13), Some(ItemKind::Aid)), Ok(None));
        assert_eq!(index_of(Control::AmmoSwap), Some(AMMO_SWAP));
        assert_eq!(index_of(Control::Hotkey8), Some(7));
    }

    /// #6527: with the Hotkey 2 tweak slot 2 takes an item like the others; the switch
    /// is the player's setting and outlives a load, which keeps the slot's item.
    #[test]
    fn with_hotkey_two_slot_two_is_a_hotkey() {
        let mut h = Hotkeys::default();
        assert!(h.is_ammo_swap(AMMO_SWAP) && !h.is_ammo_swap(0), "off by default");
        h.1 = true;
        assert!(!h.is_ammo_swap(AMMO_SWAP));
        assert_eq!(h.assign(AMMO_SWAP, slot(10), Some(ItemKind::Weapon)), Ok(None));
        assert_eq!(h.0[AMMO_SWAP], Some(slot(10)));
        let mut w = bevy::ecs::world::World::new();
        w.insert_resource(h.clone());
        let v = (SAVE_HOOK.save)(&w).expect("slots saved");
        (SAVE_HOOK.load)(&mut w, &v);
        assert_eq!(w.resource::<Hotkeys>(), &h);
        // Switched off again: the item stays, but slot 2 is Ammo Swap and takes nothing.
        h.1 = false;
        assert!(h.is_ammo_swap(AMMO_SWAP));
        assert_eq!(h.assign(AMMO_SWAP, slot(11), Some(ItemKind::Weapon)), Err(Refused::AmmoSwap));
        assert_eq!(h.0[AMMO_SWAP], Some(slot(10)));
    }

    #[test]
    fn the_save_keeps_the_slots_and_drops_gone_plugins() {
        let mut w = bevy::ecs::world::World::new();
        let mut h = Hotkeys::default();
        h.0[0] = Some(slot(0x0000_1234));
        h.0[6] = Some(Slot::new(0x0500_0001, 3));
        w.insert_resource(h.clone());
        let v = (SAVE_HOOK.save)(&w).expect("slots saved");
        let mut back = bevy::ecs::world::World::new();
        (SAVE_HOOK.load)(&mut back, &v);
        assert_eq!(back.resource::<Hotkeys>(), &h);
        // Nothing hotkeyed: nothing saved.
        let mut empty = bevy::ecs::world::World::new();
        empty.insert_resource(Hotkeys::default());
        assert!((SAVE_HOOK.save)(&empty).is_none());
    }

    #[test]
    fn hotkey_icon_path_normalization_strips_textures_prefix_and_normalizes_slashes() {
        assert_eq!(normalize_icon_path(""), None);
        assert_eq!(normalize_icon_path("   "), None);
        assert_eq!(normalize_icon_path("/"), None);
        assert_eq!(normalize_icon_path("textures\\"), None);
        assert_eq!(normalize_icon_path("data\\textures\\"), None);

        let expected = "interface\\icons\\custom_hotkey.dds";
        for raw in [
            "interface\\icons\\custom_hotkey.dds",
            "Interface/Icons/Custom_Hotkey.dds",
            "\\Interface\\Icons\\Custom_Hotkey.dds",
            "/Interface/Icons/Custom_Hotkey.dds",
            "textures\\interface\\icons\\custom_hotkey.dds",
            "Textures/Interface/Icons/Custom_Hotkey.dds",
            "/textures/interface/icons/custom_hotkey.dds",
            "textures\\\\interface\\\\icons//custom_hotkey.dds",
            "data\\textures\\interface\\icons\\custom_hotkey.dds",
            "  Textures\\Interface\\Icons\\Custom_Hotkey.dds  ",
        ] {
            let norm = normalize_icon_path(raw).unwrap_or_else(|| panic!("expected path for {raw:?}"));
            assert_eq!(norm, expected, "raw={raw:?}");
            let located = crate::interface::Pictures::default().locate(&norm, None, &|_| None);
            assert_eq!(located.texture, "textures\\interface\\icons\\custom_hotkey.dds", "no double textures\\ prefix for {raw:?}");
        }
    }

    #[test]
    fn icon_override_reads_updates_and_clears_from_script_runtime() {
        let mut script = crate::script::ScriptState::over_no_plugins();
        let item = FormId(0x0000_434F);
        assert_eq!(icon_override(item, None), None);
        assert_eq!(icon_override(item, Some(&script)), None);

        let rt = script.rt.as_mut().unwrap();
        rt.game.showoff.hotkey_icons.insert(item, "Textures/Interface/Icons/First.dds".into());
        assert_eq!(icon_override(item, Some(&script)).as_deref(), Some("interface\\icons\\first.dds"));

        script.rt.as_mut().unwrap().game.showoff.hotkey_icons.insert(item, "interface\\icons\\second.dds".into());
        assert_eq!(icon_override(item, Some(&script)).as_deref(), Some("interface\\icons\\second.dds"));

        script.rt.as_mut().unwrap().game.showoff.hotkey_icons.remove(&item);
        assert_eq!(icon_override(item, Some(&script)), None);
    }

    #[test]
    fn icon_override_honors_yui_replace_hotkey_icons_and_set_item_hotkey_precedence() {
        let mut script = crate::script::ScriptState::over_no_plugins();
        let item = FormId(0x0000_434F);
        {
            let rt = script.rt.as_mut().unwrap();
            rt.game.small.ysi_icon.insert(item, "Textures/Interface/Icons/ySI_Pistol.dds".into());
            // Without yUI.ini (vanilla): ySI icon does not replace hotkey icons.
            rt.game.set_yui_config(None);
        }
        assert_eq!(icon_override(item, Some(&script)), None);

        // bSortingIcons = 0 disables bReplaceHotkeyIcons.
        script.rt.as_mut().unwrap().game.set_yui_config(Some(fnv_game::yui_ini::YuiConfig {
            sorting_icons: false,
            replace_hotkey_icons: true,
            ..Default::default()
        }));
        assert_eq!(icon_override(item, Some(&script)), None);

        // bSortingIcons = 1 with bReplaceHotkeyIcons = 0 keeps vanilla hotkey icons.
        script.rt.as_mut().unwrap().game.set_yui_config(Some(fnv_game::yui_ini::YuiConfig {
            sorting_icons: true,
            replace_hotkey_icons: false,
            ..Default::default()
        }));
        assert_eq!(icon_override(item, Some(&script)), None);

        // bSortingIcons = 1 and bReplaceHotkeyIcons = 1 surfaces normalized ySI icon.
        script.rt.as_mut().unwrap().game.set_yui_config(Some(fnv_game::yui_ini::YuiConfig {
            sorting_icons: true,
            replace_hotkey_icons: true,
            ..Default::default()
        }));
        assert_eq!(icon_override(item, Some(&script)).as_deref(), Some("interface\\icons\\ysi_pistol.dds"));

        // Explicit SetItemHotkeyIconPath takes precedence over ySI icon; clearing falls back to ySI.
        script.rt.as_mut().unwrap().game.showoff.hotkey_icons.insert(item, "interface\\icons\\explicit.dds".into());
        assert_eq!(icon_override(item, Some(&script)).as_deref(), Some("interface\\icons\\explicit.dds"));
        script.rt.as_mut().unwrap().game.showoff.hotkey_icons.remove(&item);
        assert_eq!(icon_override(item, Some(&script)).as_deref(), Some("interface\\icons\\ysi_pistol.dds"));
    }
}
