# Spec notes: the items' minor fields (ESM audit low-impact list, "Items")

From the low-impact list of docs/handoff/esm-gap-audit-2026-10-21.md, "Items". Field
names [documented: xEdit wbDefinitionsFNV.pas WEAP, AMMO, ARMO, MISC, KEYM, CSNO;
`schemas/fnv/objects.json`]. Counts are FalloutNV.esm's [observed 2026-10-23, private
survey, not committed]: 261 weapons.

## 1. Weapons (WEAP DNAM)

Built:

- **No Jam After Reload** (flags 2 bit 2; 17 weapons): the first shot after a reload
  cannot jam [documented: the flag's name; hypothesis: "after reload" is the first shot].
  `nvf_play::combat` (`Combat::fresh_reload`).
- **Jam Time** (seconds; 1.4 on 66 weapons, 1.33 on 36, 1.67 on 34, 0 on 59): the length
  of a jam when the weapon has no jam clip, before the 1.5 s default (combat-rules.md
  §17) [hypothesis: the field is the jam's length]. Read with **Reload Time** (1.3 on 63,
  3.0 on 38, 0 on 57), which is not used: reloads last as long as their clips.
- **Rumble** (left and right motor strength 0–1, duration; set on 128 weapons, e.g. 0.8,
  0.8, 0.4 s on 12): a shot rumbles the pad with the left motor as the strong one and the
  right as the weak, for the duration [hypothesis: the Xbox 360 pad's left motor is the
  low-frequency one]; a weapon without them keeps the weight-based pulse (controller.md).
  Rumble Pattern, Wavelength and the "Rumble Alternate" flag (16 weapons) are not used:
  what they shape is not documented.

Not built, and why:

- **Short Burst / Long Burst** (flags 2 bits 9 and 11; 0 and 13 weapons): how many shots a
  burst is, is not documented; VATS mode's bursts come from the fire rate (vats-mode.md).
- **Don't Use 1st Person IS Animations** (63 weapons): built 2026-12-19 (#8381). It decides
  whether the first-person arms play the down-the-sights clips while aimed; with it they
  keep the hip clips and the view only zooms (camera.md §4.1) [documented: GECK wiki
  Weapons, "the player will not use the weapon's iron sight animation in 1st person
  mode"; hypothesis: that the flag, not the model's sighting node, is what decides;
  observer check 8381]. Read as `fnv_actor::records::Weapon::no_first_person_is`.
- **Don't Use 3rd Person IS Animations** (44 weapons): which clip plays instead is not
  documented; the third-person body always plays the down-the-sights clips (camera.md
  §4.1).
- **Hide Backpack** (16 weapons over the masters): built 2026-10-24 (weapon-data-fields.md
  §7). This note said there was nothing to hide; 4 ARMO and 7 ARMA use the Backpack slot
  (the power armours' backpack addons, the flamer and Rock-It hoses, `NVSlaveBackpack`)
  [observed].
- **EAMT** on WEAP is "Enchantment Capacity" in xEdit, not an animation; the actors'
  unarmed animation type (NPC_/CREA EAMT) is built.

## 2. Other items

- **MISC and KEYM RNAM** "Sound - Random/Looping" [documented: xEdit]: built as the
  placed objects' own sounds are (audio.md §15.2): 1 MISC names one, 26 placed; no key.
- **AMMO QNAM** "Abbrev." is shown on the HUD left of the ammo counter, the HUD's
  `AmmoTypeLabel` (hud.md §4); standard rounds have none.
- **ARMO ICO2** (female inventory icon): built, §2.1.
- **ARMO MOD4 and MIC2** (female world model and message icon; 107 armours have MOD4): the
  ground model stays the male one; whose sex picks the ground model (the player's, the
  last wearer's) is not documented. **BNAM** "Overrides Animation Sounds" (5 of 378 set):
  armour foley is played for every armour that names sounds; what is overridden when the
  flag is clear is not documented.
- **CMNY value**: built since 20f6c6dc (caravan currencies).
- **CSNO**: the chip models are named in the code and only the last ICO2 deck back is
  kept (casino.rs); which deck back a table uses when a casino names several is not
  documented.

### 2.1 Which icon the menus show of an item (#9643)

One answer, `fnv_sim::World::item_icon` (`item_icons.rs`), read by the Pip-Boy's ITEMS,
barter (the co-op one too), containers, item mods, both repair menus, crafting and the
weapon wheel. In this order:

1. The player is female and the item is an armour with a female icon: that one. The field
   is `ICO2` [documented: xEdit wbDefinitionsFNV.pas ARMO], or what `SetBipedIconPathAlt
   path 1` or `SetBipedIconPath path 1` put there [documented: the G.E.C.K. wiki
   pages in ext-jg5.md]. That the menus pick it by the **player's** sex is [hypothesis: no source
   in the repo says when the original reads ICO2; observer check
   9643-female-inventory-icon].
2. Else `ICON`, or what `SetTexturePath`, `SetIconPath` or a biped setter's male code put
   there.

- `SetTexturePath` writes `ICON` only, so an armour with an `ICO2` keeps its female icon
  for a female player after it [hypothesis: the same observer check].
- An empty path stands for an empty field: an armour without its female icon shows the
  male one, an item without `ICON` shows none [design].
- A temporary clone without a path of its own shows its original's, as `GetTexturePath`
  reads it.
- The game layer copies the set paths and the player's sex to the world once a frame, only
  when they changed (`Game::sync_world_icons`), as it does the names SetName sets [design].
- **Loads:** the set paths last for the session: a load in the same run keeps them, a save
  file does not hold them, so a new run starts from the records (`Game::take_session`)
  [hypothesis: the original keeps a base form's change until it exits; the same observer
  check]. Names set with SetName are lost at every load.
- A perk's icon in STATS shows a `SetTexturePath` path too.

## 3. Checks

Unit test `weapon_rumble_from_the_record` (rumble.rs). The jam rule is logged per jam
(`combat: … jammed …`).

## 4. `SetValueAlt` / `GetValueAlt` on `ALCH` ingestibles

- **`SetValueAlt` writes `ENIT/value` on `ALCH`** [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9_39_item_value_setitemvalue_getvaluealt_setvaluealt`: `PROBE|w6d9_39_item_value_setitemvalue_getvaluealt_setvaluealt|weap(750:750->888:888)|armo(160:160->444:444)|misc(1:1)|stim(0:75->0:123)`; no DLL, PDB, or third-party source consulted]: `SetValueAlt` updates `ENIT/value` for `ALCH` forms (visible to `GetValueAlt`, while vanilla `GetItemValue` stays `0`) and `DATA/value` for `WEAP`/`ARMO`/`MISC`.
