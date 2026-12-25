# JIP LN `GetNoUnequip`

## Documented contract

- [documented: GECK wiki, [GetNoUnequip](https://geckwiki.com/index.php?title=GetNoUnequip)]
  `reference.GetNoUnequip` is called on the inventory reference of a currently
  equipped item and returns `1` if the item cannot be unequipped through normal
  means (locked via `EquipItem` `NoUnequipFlag` or `SetNoUnequip 1`), or `0`
  otherwise.
- [observed: `data2` capture, `crates/fnv-extender/src/nvse_plugins.rs`]
  An unlocked pistol inventory reference returns `0`.

## NVForever mapping and open questions

- [design] `nvse_plugins` (`GetNoUnequip`) and `nvse_jip11` (`SetNoUnequip`)
  resolve the calling inventory reference via `Game::temp_item(r)` to
  `(actor, item)` and check whether `item` is currently equipped on `actor` via
  `RefState::inventory.is_equipped(item)` directly (matching `GetEquipped`,
  `IsEquipped`, `GetEquippedItemRefForItem`, and `World::unequip_check`, and
  avoiding `World::equipment`'s pre-outfitting `default_choice` preview).
  `GetNoUnequip` returns `1` iff equipped and
  `World::equip_lock(actor, item) == Some(EquipLock::NoUnequip)`, else `0`.
  Non-inventory references, omitted receivers, unequipped items, and
  `EquipLock::NoEquip` items return `0`.
- [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10
  official base masters, clean-room script probe jip_38_get_set_no_unequip_invref
  (GetNoUnequip/SetNoUnequip): nR=1,0,0,0; no DLL or source consulted] Calling
  `GetNoUnequip` / `SetNoUnequip` on a `GetInvRefsForItem` inventory reference in the
  same frame returned `0` before and after `SetNoUnequip 1` / `0`.
- [hypothesis] Per-stack/per-instance NoUnequip differentiation when an actor
  carries multiple identical units of the same base form has not been measured
  in an original-game capture (`World::equip_locks` is currently keyed by base
  `FormId`).

### Scripted `EquipItem` refusal & broken-weapon behavior (`w6d7p2_28`, `w6d7p2_29`)
- **Non-aborting refusal and broken weapons** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probes `w6d7p2_28_equip_pa_broken_unowned_settled` and `w6d7p2_29_equip_locks_settled` in `tools/capture/nvse/catalogs/wave6d7_script_equipitem.json`]: scripted `EquipItem` continues the calling script (`s=2`) on untrained Power Armor (`pa(s=2,eq0=0,eq1=1)`), uncarried items (`unown(s=2,eq=0,cnt=0)`), or `NoUnequip`-locked slots (`ov(s=2,l=1,c=0)`), and succeeds on a `0%`-condition broken weapon (`brk(s=2,eq=1)`). Verbatim outputs: `PROBE|w6d7p2_28_equip_pa_broken_unowned_settled|pa(s=2,eq0=0,eq1=1)|brk(s=2,eq=1)|unown(s=2,eq=0,cnt=0)` and `PROBE|w6d7p2_29_equip_locks_settled|nu(1->0)|ov(s=2,l=1,c=0)|alt(eq=1,nu=1)`.

- [hypothesis] `NotAnItem` and `NotEquippable` are also silent refusals that let the script continue.
- [observed, #6145] Of several carried units of the base, scripted `EquipItem` takes any, plain units first (`World::equip_scripted`), also right after `UnequipItem <base>` took a modded unit off: in the original, with a plain and a scoped 9mm Pistol carried (scope = mod 2, flag 2), `UnequipItem WeapNV9mmPistol 0 1` then `EquipItem WeapNV9mmPistol 0 1` put on the plain copy (`GetEquippedWeaponModFlags` 0) whichever copy was in hand before, and so did `EquipItem` from fists, whether the scoped copy was made before or after the plain one was added [captures o36c_equip_6145 and o36g_equip2_6145, 2026-12-06]. xNVSE `GetInvRefsForItem` listed the plain copy first in every arrangement tried, so "plain first" and "first listed" were not told apart. A handheld Pip-Boy mod that holsters the weapon by its base form so hands back a plain copy, in the original as here (player report R-HEFZWT5W). From 2026-12-06 to the fix NVForever put the copy taken off back on (`last_worn_mods`, removed; old saves that carry it load without it).

### EquipMe / UnequipMe and a lock that outlives its item (#6184)

- [documented: GECK wiki EquipMe, UnequipMe; `schemas/script/functions.json`] Both take
  no parameters, so they set no NoUnequip / NoEquip lock. NVForever ran them as
  `EquipItem <base> 1` / `UnequipItem <base> 1` until #6184, which locked a mod's
  holstered-and-redrawn weapon on for good; they now pass no flag.
- [hypothesis: drawn from where the save keeps it, the `.fos` inventory entry's 0x3E
  extra, `crates/fnv-save/src/fos.rs`; not captured] The original's lock lives on the
  inventory entry, so it goes with the unit. [design] `World::equip_locks` is keyed by
  base form, so `World::prune_equip_locks` drops a NoUnequip lock once no unit of the
  item is worn and a NoEquip lock once none is carried. Every `World` method that takes
  items out of an inventory (remove, transfer, drop, RemoveAllItems) calls it, and
  `World::restore` runs it over every actor, so a save carrying a lock on an item its
  actor no longer has loads without it. A lock on a worn item stays; the player's own
  drop takes it off and frees it, the way out of a lock no loaded script releases.
