# Does a kNVSE AnimGroupOverride entry with a plugin and no form apply, and to whom?

Priority: P2
Needs: any save with the player bare-handed (no weapon equipped) and a vanilla NPC who
fights unarmed nearby (or one placed by `player.PlaceAtMe`), xNVSE and kNVSE, New Vegas
Animation Overhaul - Melee installed (its `meshes\AnimGroupOverride\Rock_Fists.json`) and
no other unarmed animation mod; a person at the keyboard; screenshots or a short video.
Spec: #8613; docs/spec-notes/knvse-anim-folders.md §3, §4.

What NVForever does now (`crates/fnv-extender/src/nvse_anim_folders.rs`, `load`,
`folder_entry_names`):

- An entry naming a plugin and no form (`{"mod": "FalloutNV.esm", "folder": "Rock_Fists",
  "condition": "!(GetEquippedObject 5)"}`) is for "a mod's forms": it holds for an actor
  whose reference, base, race or equipped weapon comes from that plugin, when its
  condition holds [documented: kNVSE README, "a weapon, an actor, a race, a mod's forms or
  every actor"; hypothesis: which of the actor's forms count]. Before #8613 it was logged
  ("an entry for FalloutNV.esm without a form") and left out.
- A plugin's folder with `_male` or `_1stperson` directly in it
  (`AnimGroupOverride\FalloutNV.esm\_male\…`, no form folder between) is not read
  [design: owner decision 2026-12-19; step 5 asks what the original does with it].

In the original:

1. Bare-handed player, first and third person: punch. Do the `Rock_Fists` animations play
   (NVAO Melee's punches) or the vanilla ones?
2. Equip `Fists` (`player.EquipItem 1F4`) or boxing gloves: which punches play then?
3. A vanilla NPC fighting bare-handed: which punches?
4. If a DLC or mod NPC (base and reference from another plugin, a FalloutNV.esm race) is
   at hand, bare-handed: which punches? (Separates "the actor's race counts" from "only
   the reference or base counts", and both from "every actor".)
5. Optional: copy `Rock_Fists\_1stPerson` to `AnimGroupOverride\FalloutNV.esm\_1stPerson`
   with `Rock_Fists.json` removed: do the punches change in first person?

Report for each which set plays.
