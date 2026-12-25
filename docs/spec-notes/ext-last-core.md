# The last core xNVSE functions (2026-10-30)

The xNVSE and FOSE functions left after the 2026-10-26 batches, and two JIP/LU getters the
lab asked for. Built in `crates/fnv-extender/src/nvse_rest.rs`, `ui_functions.rs`,
`nvse_misc.rs`, `nvse_gaps.rs` and the script VM (`fnv-script/src/vm.rs`). Sources: the
GECK wiki export [documented: the page named], the lab's probe goldens [observed], and
the HUD captures in hud.md §14 [observed]. Changes last for the session unless an entry states a saved lifetime.

## 1. Setters whose getters were built

| Function | What it changes | Read back by |
|---|---|---|
| SetEyes `eyes` | the NPC base's eyes (ENAM), including placed `TempCloneForm` NPCs; returns `1` when `eyes` is an `EYES` form and `0` without mutating on non-`EYES` forms (`Stimpak`) [documented: "Returns 1 for success", "affects their baseform"; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL, PDB, or third-party source consulted, JIP LN 57.30, probe `w6d4p3_07_set_eyes_and_nth_package_placed` (`tools/capture/nvse/catalogs/wave6d4_set_eyes.json`): `PROBE\|w6d4p3_07_set_eyes_and_nth_package_placed\|eyes(e0=00004253,ok=1,m1=1,bad=0,m2=1)\|pkg(cnt=9,mPk=1,mOld=1)\|pkgBad(oob=00000000,neg=00104C1D,bad=00000000,kept=1)\|anim(add=0,a0=[w6d4_anim.kf],del=0,a1Len=12)`]; cloned `EYES` acceptance via `g.unclone(e)` and non-`NPC_` subject rejection (returning `0` without mutating) remain [hypothesis] | GetEyes |
| SetHairLength `length [npc]` | the NPC base's LNAM [documented] | GetHairLength |
| SetNPCWeight `weight [npc]` | the NPC base's NAM7 [documented] | GetNPCWeight |
| SetActorBaseFlagsHigh `flags [npc]` | the ACBS flags' high 16 bits, the low ones kept, reaching `fnv-game` actor-flag consumers (§10) [documented; observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe `b3_core_01_hair_weight_flags_high` (`tools/capture/nvse/catalogs/wave4b_extenders.json`, #3678 / PR #3679), round-tripping `SetHairLength 0.75`, `SetNPCWeight 0.42`, and `SetActorBaseFlagsHigh (SetBit fh0 0)` on Doc Mitchell base `0x00104C0C`: `hair=0.29->0.75|wt=0.00->0.42|flH=0->1`; no DLL or source consulted] | GetActorBaseFlagsHigh |
| SetOwningFactionRequiredRank `rank` | the rank a reference's owning faction needs (XRNK) [documented; observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe `core_26_owning_faction_req_rank` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3678 / PR #3679), calling `SetOwningFactionRequiredRank 3` and reading `GetOwningFactionRequiredRank` then restoring on door `0x00103E61`: `0,3`; no DLL or source consulted], carried across same-run loads in `Game::Session` and not saved [hypothesis] | GetOwningFactionRequiredRank, `Game::ownership`, IsOwned, HasOwnership |
| SetPackageTargetDistance `package value` (alias SetPackageTargetCount) | the package target's count or distance, for every reader, the AI too (`Game::package_def`) [documented]; authored package edits (`SetPackageFlag`, `SetPackageLocation*`, `SetPackageTarget*`) are carried across same-run loads in `Game::Session` and not saved [hypothesis] | GetPackageTargetDistance |
| SetRefCount `count` | a placed stack's count [documented]; counts `<= 0` (`0`, `-5`) are ignored and preserve the prior count [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only console probe `w6d10_07_placeatme_count_dist_dir_and_refcount_edges` (`tools/capture/nvse/catalogs/wave6d10_world_weather_water_map.json`): `PROBE|w6d10_07_placeatme_count_dist_dir_and_refcount_edges|item(dN=5,rc0=1,dist=111.0)|setRC(10=10,z=10,neg=10)|pers(0,1,0)|xmk(dN=3,rc=1)`; zero DLL, PDB, or third-party source consulted]; an inventory reference's stack is left alone [hypothesis] | GetRefCount |
| SetCurrentQuest `quest` | the active quest, "identical to ForceActiveQuest" [documented] | GetCurrentQuest |
| SetStringGameSettingEx `"Name\|Value"` | a string game setting, as SetStringSetting [documented; the page calls it broken and its replacement working] | GetStringGameSetting |
| SetAltControl `control button` | the control's mouse button, as SetControl with the mouse; `SetControl c bare 1`, `SetControl c (256+bare) 1`, and `SetAltControl c bare` all round-trip through `GetControl c 1` (`256+bare`) and `GetAltControl c` (`bare`) [documented: "saved to the ini"; decision: NVForever never writes the game's INI files; observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated staging copy, read-only, `w6d13_17_setcontrol_setaltcontrol_roundtrip_and_restore` (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`): `init(k=44,m=-1,a=-1)\|k87=87\|mBare3(259,3)\|m260(260,4)\|alt4(260,4)\|rest(k=44,a=-1)`; no DLL or source consulted] | GetAltControl |

## 2. Input and menus

- MenuHoldKey / MenuReleaseKey (`mhk`, `mrk`) hold and release a key in menu mode
  [documented]; they share the keys HoldKey holds [hypothesis: the menus read the same
  held keys].
- ShowLevelUpMenu opens the level-up menu for the player's level now, without raising it
  [documented: "does NOT cause an increase in level"].
- GetUIFloatInherited `path [ExcludeMenuRoot]`: `x`, `y` and `depth` with the values of
  every parent tile whose `locus` is on added, up to the menu's root, which
  ExcludeMenuRoot leaves out; a tile without the trait counts 0; any other trait as
  GetUIFloatAlt [documented: GetUIFloatInherited; observed: hud.md §14, the page's example
  gives -50, and 0 with ExcludeMenuRoot, though `radiation_text` has no `depth` in the
  file]. A parent with `<locus>0</locus>` is skipped without stopping the sum across
  higher `<locus>1</locus>` ancestors (`2 + 7 + 100 = 109.0` for `x`, `1 + 3 + 40 = 44.0`
  for `y`, `3 + 10 - 50 = -37.0` with `ExcludeMenuRoot=0` and `3 + 10 = 13.0` with
  `ExcludeMenuRoot=1`, while non-inherited `alpha` stays `88.0` and missing paths return
  `-999`) [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE
  57.30 (5730), 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
  isolated staging copy, read-only, `w6d13_02_uifloat_inherited_locus_chain_and_root_flag`
  (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`):
  `inj=1|root(x=0.0,d=-50.0)|x(109.0,109.0)|y(44.0,44.0)|d(-37.0,13.0)|alp=88.0|mis=-999,-999`;
  no DLL or source consulted].
- GetFontFile `n`: fonts 1-8 and 10-89 [documented], the INI's `sFontFile_N` (category
  Fonts), else Fallout_default.ini's names for 1-8 [documented: Fallout_default.ini]; 9
  and fonts nothing names give "" [observed: jip-forms fontfile.2, fontfile.9].
- GetNthPerkEntryString `perk n`: an activate choice's button label (EPF2) [documented:
  "Activate Prompt" for type 4]; "" for any other entry [observed: jip-forms perkentry.0].

## 3. Scripts and debugging

- CompileScript `path [forceRecompile]` (alias GetUDFFromFile): the text file
  `Data\NVSE\user_defined_functions\<path>` compiled into a script that Call runs like a
  UDF, cached by path unless forceRecompile [documented]. Its id is NVForever's own, above
  every plugin's FormIDs [decision, as the lambdas', script-compiler.md §9]. A missing
  file or a compile error returns `00000000` (no form) [observed: Fallout: New Vegas
  1.4.0.525 + xNVSE 6.4.9, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official
  base masters, read-only `PrintToConsole` probes
  `core_10_compilescript_missing_and_escape`
  (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679):
  `PROBE|core_10_compilescript_missing_and_escape|00000000,00000000` and
  `b3_core_ex_02b_compilescript_real_err`
  (`tools/capture/nvse/catalogs/wave4b_extenders.json`, #3679):
  `PROBE|b3_core_ex_02b_compilescript_real_err|ref=00000000,valid=0`; no DLL or source
  consulted].
- PrintVar / DebugPrintVar (`PrintV`, `DPrintV`) print each variable as `name: value` on a
  line of its own, up to 15; DebugPrintVar only with the calling mod's debug mode on
  [documented: PrintVar, "fMyVariable: 2.5" and "aMyVariable: [2, 4]"; DebugPrintVar]. A
  map shows `key: value` pairs in the brackets [hypothesis].
- ToString `value`: converts a number, string, or form to text [documented: ToString],
  and returns `"NULL"` for list arrays (`ar_List 1 2`) and stringmaps (`ar_Map "k"::5`)
  while keeping `ToString 42` as `"42"` [observed: Fallout: New Vegas 1.4.0.525 +
  xNVSE 6.4.9, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
  read-only `PrintToConsole` probe (zero writes to game install or Saves),
  `b3_core_05_tostring_array_map` (`tools/capture/nvse/catalogs/wave4b_extenders.json`,
  #3679): `PROBE|b3_core_05_tostring_array_map|L=[NULL]|M=[NULL]|N=[42]`; zero DLL, PDB,
  or third-party source consulted]. Returning `"NULL"` for other `XVal::Array(_)` variants
  (such as numeric maps or unset array ID `0`) in `ToString` while leaving unary `$expr`,
  `PrintVar`, `ArrayToString`, `Ar_Dump`, and `Sv_Join` on `Vm::text_of` stays
  [hypothesis].
- PrintF, PrintDebugF, Ar_DumpF, DecompileScript, DumpDocs and DumpCommandWikiDoc write
  files (the Fallout folder, DecompiledScripts, nvse.log) [documented]; NVForever writes
  none of them and they do nothing else [decision: NVForever writes nothing beside the
  game, docs/design/install-layout.md]. DecompileScript gives an empty array.

## 4. Found by probing the original (2026-10-30, #1021, #1025)

Probe sets `rules1` and `rules2` (`tools/capture/jip_probes.py`, run from the owner's save
nvfairport; goldens private). They read to eight or ten decimals, more than the lab's sets.

- **SetNthPackage** `ref.SetNthPackage package index` (the page gives no arguments): the
  package at the index of the actor's base list is replaced, for the AI too, and the result
  is the package it replaced; an index past the end changes nothing [observed: Doc's 9
  packages, index 0 15ED62 became 10B756 and back, the count stayed 9; index 99 left 9;
  the result 15ED62]. Index `-1` replaces the last entry of a non-empty list and returns the
  replaced package, and non-`PACK` forms return `00000000` without mutating the list
  [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25,
  `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging
  copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL,
  PDB, or third-party source consulted, probe `w6d4p7_08_set_nth_package_isolated`
  (`tools/capture/nvse/catalogs/wave6d4_set_nth_package.json`):
  `PROBE|w6d4p7_08_set_nth_package_isolated|cnt=9|ok(m=1,old=1)|oob=00000000|neg(oldEqLast=1,newEq=1)|bad(ret=00000000,kept=1)`].
  Negative indices `< -1` and index `-1` on an empty package list returning `0` remain
  [hypothesis]; omitting the index argument or passing a non-finite (`NaN`/`inf`) index
  returning `0` without mutating is [design]. Only `let x := ref.SetNthPackage p i`
  compiled in the game; the statement forms did not. The catalogue takes its parameters
  from `PARAM_FIXES` (`tools/capture/script_functions.py`).
- **FATan / FATan2** are the game's own approximation, not the exact angle: an odd
  polynomial of degree 11 in 32-bit floats of min(|y|,|x|)/max(|y|,|x|), then π/2 less it
  when |y| is the larger, π less it when x is negative, negated when y is negative; π and
  π/2 are 32-bit floats (FATan2 1 0 = 90.0000025). The coefficients are a least-squares fit
  of the 21 readings in (0, 1] (residual 4.6e-8 radians, the 32-bit noise there), so
  NVForever matches every reading within 0.000014° and at six significant digits, not to
  the last decimal [observed: 29 readings; `fast_atan2` in fnv-script `vm/jip.rs`].
- **GetRunSpeed** (JohnnyGuitar) reads 338.8 for the player and for Doc Mitchell, and kept
  338.8 while Speed Mult (50), Agility (10), `fMoveRunMult` (5) and `fMoveBaseSpeed` (100)
  were changed one at a time, and while sneaking [observed: rules2]. 338.8 is
  `fMoveBaseSpeed` 77 × 4.4, and no human run clip moves at it (`fnvtool actor
  locomotion`); where the number comes from is open [hypothesis: worked out when the actor
  loads, so live setting changes do not reach it]. Not built.
- **The reference walk in Doc Mitchell's house**: the one reference the game counts only
  with taken references included is `VCG01CasualHardcoreMessageREF` (0011F293), a
  persistent reference the opening quest's state in the owner's save has taken away
  [observed: rules1, both lists]. A new game has it, so the count belongs to the save
  (#1023), not to a counting rule. The game lists the cell's references in its own order,
  not by FormID [observed]; NVForever's order is FormID order.

## 5. PrintActiveTile

The highlighted tile's name, printed on the console [documented: PrintActiveTile, "Prints
name of highlighted UI component"]; nothing with none [hypothesis]. The highlighted tile
is the tile tree's pointer's (`Game::ui_pointer`, #957), as GetActiveUIComponentName reads
it. The console's exact line is not documented: the name alone [hypothesis].

## 5a. `GetHeadingAngleX` (`nvse_items.rs`)

`ref.GetHeadingAngleX target` returns the vertical pitch angle in degrees
`-atan2(dz, hypot(dx, dy))` (negative when the target is above the calling reference,
positive when below), independent of the calling reference's own X angle [observed:
Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL, PDB, or third-party source consulted, probes `w6d4p3_02_heading_angle_x_placed_weap` and
`w6d4p4_02b_heading_angle_x_exact_coords` (`tools/capture/nvse/catalogs/wave6d4_heading_angle_x.json`):
`PROBE|w6d4p3_02_heading_angle_x_placed_weap|ang(0.0,270.0)|up(x=-44.66,z=3.56)|dn(x=-24.75)|e(x=-36.99,z=11.99)|p30(up=-44.66,doc=0.07)|pm30(up=-44.66)`
and
`PROBE|w6d4p4_02b_heading_angle_x_exact_coords|p(2352.0,1603.6,7360.4)|doc(2285.0,2265.4,7359.7,x=0.05,rev=-0.05)|dr(2042.7,810.5,7458.7,x=-6.59)|ch(1171.6,1971.1,7398.4,x=-1.76)|door(2430.0,1536.0,7359.9,x=0.23)`].
On a coincident/self target (`dx = dy = dz = 0`), NVForever returns `0.0` rather than
propagating `-nan(ind)`, and normalizes `-0.0` to `0.0` [design].

## 5b. `GetEquippedCurrentHealth` out-of-bounds slots (`nvse_items.rs`)

`actor.GetEquippedCurrentHealth slot` returns `100000.0` for out-of-bounds equipment
slots (`-1`, `99`), `0.0` for a valid empty slot (`0`), and the equipped item's current
health points for occupied slots (`2`, `5`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL, PDB, or third-party source consulted, probes
`w6d4_03_current_and_equipped_health_edges` and `w6d4p2_03_equipped_health_full_and_oob`
(`tools/capture/nvse/catalogs/wave6d4_equipped_health_oob.json`):
`PROBE|w6d4_03_current_and_equipped_health_edges|gun(79.9,r=0,50.0,hi=80.0,neg=0.0)|stim(0.0,r=0,0.0)|eq(r=0,s5=0.0,s2=0.0,neg=100000.0,oob=100000.0)`
and
`PROBE|w6d4p2_03_equipped_health_full_and_oob|init(s5=79.9,s2=149.9,s0=0.0,neg=100000.0,oob=100000.0)|set(r=0,b=40.0,hi=80.0,lo=0.0)`].
The exact valid slot upper bound (`0..20`, matching Fallout's 20 equipment slots) and
short-circuiting out-of-bounds slots before subject validation remain [hypothesis].

## 5c. `GetAgeClass` (`nvse_items.rs`)

`actor.GetAgeClass` returns the actor's race age class rather than constant `-1`: Adult
(`1`, race has both `ONAM` older and `YNAM` younger links) on `Player` and `SunnyRef`,
Old (`2`, race has `YNAM` only) on `DocMitchellREF`, and `-1` on loaded non-actor
references (`DocMitchellDresserRef`), superseding the earlier `nvse-fourth` `-1` stub
[observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25,
`GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging
copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL,
PDB, or third-party source consulted, probes `w6d4_06_headparts_lev_refs_age_grids_ingrid`
and `w6d4p3_06b_age_class_races` (`tools/capture/nvse/catalogs/wave6d4_age_class.json`):
`PROBE|w6d4_06_headparts_lev_refs_age_grids_ingrid|hp(2,0)|lvln(2,0)|lvlc(2,0)|age(1,2)|grids=5|inG(1,1)`
and `PROBE|w6d4p3_06b_age_class_races|p=1,doc=2,sun=1,tru=0,dog=0,dr=-1`]. In
`w6d4p3_06b_age_class_races`, `0x00104E8A` and `0x00104E86` are non-persistent unloaded
`STAT` references rather than Trudy or Cheyenne, so `GetFormFromMod` resolved both to null
(`00000000`) and calling `.GetAgeClass` on a null reference evaluated to `0` (`tru=0,dog=0`).
Returning `0` for Child (`ONAM` only), `-1` for ageless `RACE` / `CREA` forms (unprobed by
`w6d4p3_06b_age_class_races`), and accepting the optional `actor` parameter remain [hypothesis].

## 5d. `RemoveMeIR` return value (`nvse_items.rs`)

`invRef.RemoveMeIR [targetContainer]` removes the inventory stack and returns `1` both
when transferring to `targetContainer` and when deleting without a target container
(superseding the earlier `nvse-fourth` no-target `0` assumption) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL, PDB, or third-party source consulted,
probe `w6d4p3_10b_uifloat_inherited_and_copyir` (`tools/capture/nvse/catalogs/wave6d4_remove_me_ir.json`):
`PROBE|w6d4p3_10b_uifloat_inherited_and_copyir|ui(x=-999.0/-999.0,v=-999.0/-999.0)|copy(r=1,d=0->1,altV=1,d=2)|rm(r=1,d=2,p=8)|eq(0,0,del=1,g=1)`].
Returning `0` when the inventory reference has no remaining items (`gone == 0`) or the
target transfer fails remains [hypothesis].

## 5e. Wave 6D-4 clean-room `[observed]` confirmations (`wave6d4_promote_observed.json`)

All probes below ran in Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves); zero DLL, PDB, or third-party source consulted:

- **Ammo queries, `BuildRef`, and `GetLocalRefIndex`**: `BuildRef` returns the loaded
  form for valid `(modIdx, localIdx)` and `00000000` for `255`/`-1`/missing IDs;
  `GetLocalRefIndex` masks the low 24 bits; settled ammo queries (`GetWeaponCanUseAmmo`,
  `HasAmmoEquipped`, `GetEquippedWeaponCanUseAmmo`, `IsEquippedAmmoInList`,
  `GetEquippedWeaponUsesAmmoList`, `GetPlayerCurrentAmmo`) agree with NVForever
  [observed: probes `w6d4_05_ammo_queries_and_buildref_localidx`:
  `PROBE|w6d4_05_ammo_queries_and_buildref_localidx|ammo(0,0,has=0,eq=0/0,lst=0/0,cur=0)|build(ok=1,255=00000000,neg=00000000,miss=00000000)|loc(17231,1.06805e+06,4897)`
  and `w6d4p3_05_ammo_queries_settled`:
  `PROBE|w6d4p3_05_ammo_queries_settled|can(1,0)|has(1,0)|eqCan(1,0)|lst(1,1)|cur=1`].
- **`SetStringSetting` and `GetAltControl` / `SetAltControl`**: `SetStringSetting`
  round-trips string GMSTs and returns `0` without aborting on missing or float GMSTs
  (matching NVForever default non-strict mode; `strict=true` errors remain [design]);
  `GetAltControl` / `SetAltControl` round-trip (`-1 -> 38 -> -1`) and return `-1` for
  negative/OOB control codes [observed: probe `w6d4_09_set_string_setting_and_alt_control`:
  `PROBE|w6d4_09_set_string_setting_and_alt_control|gmst(ok=0,mod=[W6D4Talk],restEq=1,miss=0,flt=0)|ctrl(c0=-1,c1=38,rest=-1,neg=-1,oob=-1)`].
- **`ToString` and `PrintActiveTile`**: `ToString` returns `"NULL"` for `ar_Null`,
  list arrays, numeric maps, and stringmaps, ref display names for forms, and formatted
  numbers for floats; `PrintActiveTile` returns `0` [observed: probe
  `w6d4_10_tostring_maps_null_and_print_tile`:
  `PROBE|w6d4_10_tostring_maps_null_and_print_tile|ts(null=[NULL],lst=[NULL],map=[NULL],smap=[NULL],ref=[Doc Mitchell],flt=[3.5])|pat=0|ui(v0=-999.0,v1=-999.0,miss=-999.0)`].
- **`MenuHoldKey` / `MenuReleaseKey` and `CompareScripts`**: both key helpers return
  `0` on valid and invalid codes; `CompareScripts` returns `0` for identical, distinct,
  and non-script forms [observed: probe `w6d4_11_menu_hold_release_and_compare_scripts`:
  `PROBE|w6d4_11_menu_hold_release_and_compare_scripts|key(h=0,r=0,hb=0,rb=0)|cmp(eq=0,neq=0,bad=0)`].
- **`SetActorBaseFlagsLow` / `SetActorBaseFlagsHigh` and `ActorHasBaseFlag`**: low/high
  16-bit flag setters align with `ActorHasBaseFlag` bits `1` and `16` on `TempCloneForm`
  NPCs [observed: JIP LN 57.30 + ShowOffNVSE 184, probe
  `w6d4_12_actor_base_flags_high_low_immobile`:
  `PROBE|w6d4_12_actor_base_flags_high_low_immobile|lo(0->2,b1=1)|hi(0->1,b16=1)|imm(0->0)`].

## 6. Not a function

- `eval` is the if-statement form (ext-syntax.md), built in the compiler; the census
  counts it only because it calls every catalogue name as a function.

## 7. Critical weapon damage in hit calculation

[documented: https://fose.silverlock.org/fose_command_doc.html#SetWeaponCritDamage;
`schemas/script/functions.json`, SetWeaponCritDamage] `SetWeaponCritDamage amount
[weapon]` changes the weapon base's critical hit damage. The first argument is an
integer. An omitted weapon selects the calling weapon reference's base form, as
the matching getter does [documented:
https://geckwiki.com/index.php?title=GetWeaponCritDamage].

[design] The effective critical damage must reach the existing melee and projectile
hit calculations, for player and NPC attacks alike. The getter and combat read the
same session override; no second setter store or extra per-frame weapon scan is
needed. The existing setter's receiver and argument admission are retained.
[hypothesis] That the original game's hits use the changed value on every one of
these paths (player and NPC melee, player and NPC projectiles) is inferred from
the documented base-form change, not observed.

[documented: `schemas/fnv/objects.json`, WEAP CRDT] The accepted data model holds
critical damage in an unsigned 16-bit field. Negative integers and values above `65535`
wrap modulo `65536` into that unsigned 16-bit field [observed: 2026-11-23 & 2026-11-24,
`GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 with the
10 official base masters, clean-room script probes `core_16_set_weapon_crit_damage_edge`
(`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679: `22.0,77.0,65531.0` on
`Weap10mmPistol` — initial `22.0`, after `SetWeaponCritDamage 77` a `TempCloneForm`
clone read `77.0`, and `SetWeaponCritDamage -5` read back `65531.0`) and
`w4c_b2_11_crit_dmg_bounds` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679:
`c0=22,neg=65531,frac=12,over=4464,aliasOp=5259` — `-5 -> 65531` and `70000 -> 4464`); no
DLL or source consulted]. [hypothesis] Fractional truncation (`12.7 -> 12`) remains a
hypothesis because `w4c_b2_11_crit_dmg_bounds` stored the fractional readback in an `int`
variable rather than a `float`. [design] `SetWeaponCritDamage` stores finite numeric
inputs truncated toward zero and wrapped into `u16` (`0..=65535`, non-finite as `0`) so
both script readback and combat consume the same unsigned 16-bit value. [hypothesis]
Non-numeric conversion remains uncaptured. The accepted generic setter's explicit invalid
weapon-argument fallback remains unchanged pending behavioral evidence.

[observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas
1.4.0.525 + xNVSE 6.4.9 with the 10 official base masters, clean-room black-box
script probes `b3_core_02_setcritdam_alias_check` (`GetWeaponCritDamage rW` ->
`SetCritDam 55 rW` -> `22.0 -> 55.0` on `Weap10mmPistol` `0x0000434F`) and
`w1_2704_setcritdam_alias` (`SetCritDam 77 r10mm` -> `22 -> 77`; swapped
`SetCritDam r10mm 77` -> `COMPILE_FAIL`; `Player.SetCritDam 88` -> `22 -> 88`;
and with `Player.SetAV CritChance 100`, live 10mm critical shots at baseline
`critDmg=22` -> `GetHitBaseWeaponDamage = 44.000` vs `SetCritDam 200 r10mm` ->
`222.000`, `+178`; reproducible via `#3678` / PR `#3679`, `tools/capture/nvse/`);
no DLL or source consulted] `SetCritDam` is a live alias for `SetWeaponCritDamage`
with identical argument order (`[ref.]SetCritDam <int> [weapon]`). `SetCritDam` is
registered as an unnumbered alias of `SetWeaponCritDamage` in
`crates/fnv-script/data/encodings.json` (`compiler.aliases`, `#2704`);
wiki-generated `schemas/script/functions.json` is left untouched. [hypothesis]
Native wire/opcode encoding remains uncaptured; this note does not import FOSE
opcode numbers into New Vegas.

[hypothesis] `SetWeaponCritDamage` edits are session-only (not saved in `.fos` or `.nvse`
cosaves), persist across same-process save loads, revert to the ESM value on a fresh
process restart, and stay isolated on a `TempCloneForm` clone after clone creation so
later edits to the source weapon do not leak into the clone (initial inheritance on
`TempCloneForm` is observed in `core_16_set_weapon_crit_damage_edge` above, while
subsequent source-edit isolation and same-run save/reload persistence await a committed
reproducible observation or manual save/load write-up). [design] Loaded base-form
`CRDT/critical_damage` overrides carry across same-run loads via `Game::take_session` /
`Game::put_session` (excluded from `GameSnapshot` and excluding transient `TempCloneForm`
clones), and `TempCloneForm` snapshots the source weapon's effective
`CRDT/critical_damage` onto the clone (`Game::snapshot_weapon_crit_damage`) for
bi-directional isolation. Core source execution, engine hit calculation, native captures
and real installed-mod acceptance are separate validation states.

## 8. Player swimming and Hardcore achievement eligibility

[documented: https://geckwiki.com/index.php?title=IsPlayerSwimming]
`IsPlayerSwimming` takes no arguments and returns whether the player is swimming.
It is global: the calling object's motion does not select its result. The existing
source handler reads the player's `Game::motion` state. [design] The engine keeps
that state supplied from the player's physics character; it must not substitute
water contact, height or NPC motion. Vanilla `IsSwimming` keeps its documented
player-zero behavior.

[documented: `schemas/script/functions.json`, DisableHardcoreTracking]
`DisableHardcoreTracking` (alias `babby`) permanently invalidates the playthrough's
always-Hardcore eligibility. [design] It sets the existing saved
`PlayerState::hardcore_was_off` field, consumed by `IsAlwaysHardcore`; repeated calls
are idempotent. The eligibility state survives a serialized snapshot and cannot be
restored by calling `SetHardcore 1` (the documented "permanently").
`DisableHardcoreTracking` returns 0 and clears `IsAlwaysHardcore` (`1 -> 0`) [observed:
2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE
6.4.9 with the 10 official base masters, clean-room script probe
`core_17_disable_hardcore_tracking_ret` (`tools/capture/nvse/catalogs/wave4a_extenders.json`,
#3678 / PR #3679), reading `IsAlwaysHardcore`, calling `DisableHardcoreTracking`, and
re-reading `IsAlwaysHardcore`: `1,0,0`; no DLL or source consulted]. [hypothesis] It does
not turn off Hardcore mode or toggle needs accumulation; the documentation describes only
the eligibility flag.
This is separate from `ToggleHardcoreTracking` and `GetHardcoreTracking`, whose
existing needs-tracking switch is unchanged. `GetHardcoreTracking` reads 0 while the game
is not Hardcore [observed: extender lab gaps7 `hctracking` 0 where gaps5 `save.hardcore`
(IsHardcore) reads 0, #2130], and 1 in Hardcore until `ToggleHardcoreTracking 0`.

[hypothesis] Receiver quirks, exact native return values and native command/condition
encoding remain capture work. Source compiler support is exercised independently
of numeric bytecode admission. Native command identity is insufficient evidence for
an argument decoder or CTDA mapping.

## 9. SetCombatDisabled / GetCombatDisabled (`nvse_gaps.rs`)

[documented: https://geckwiki.com/index.php?title=SetCombatDisabled]
`actor.SetCombatDisabled 0/1` disables or re-enables combat for the calling actor:
a combat-disabled actor never enters combat with other actors (though others may
still attack it, and `UseWeapon` / `Use Weapon` packages are unaffected), and the
state resets on every saved-game load (kept out of both `GameSnapshot` and
`Game::Session`). `SetCombatDisabled` returns 0 [observed: gaps2] and
`GetCombatDisabled` reads the flag [observed: gaps3]. Enabling `SetCombatDisabled 1` on an
actor already in combat leaves `IsInCombat == 1` in the same frame (`t0`) and ends active
combat on subsequent AI ticks (`IsInCombat == 0` by `t2` and `t5`) [observed: Fallout: New
Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-23 & 2026-11-24, `GSDocMitchellHouse`
(`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only
`PrintToConsole` probes; zero writes to game install or Saves),
`core_20_set_combat_disabled_stops_combat` (`tools/capture/nvse/catalogs/wave4a_extenders.json`,
#3679: `StartCombat` -> `IsInCombat 1` -> `SetCombatDisabled 1` -> `GetCombatDisabled 1`,
`IsInCombat 1`: `1,1,1`) and `w4h_05_set_combat_disabled_multitick`
(`tools/capture/nvse/catalogs/wave4h_reconcile.json`, PR #3803 / #3802):
`PROBE|w4h_05_set_combat_disabled_multitick|pre=1|t0(cd=1,inCmb=1)|t2(cd=1,inCmb=0)|t5(cd=1,inCmb=0)`;
zero DLL, PDB, or third-party source consulted]. NVForever matches this by setting
`combat_disabled` without calling `Game::stop_combat` immediately (preserving same-frame
`IsInCombat == 1`) and clearing active combat to `State::Normal` on the next AI awareness
tick in `Game::settle_awareness` (`awareness.rs`). Calling `SetCombatDisabled 1`
on a non-combat actor suppresses new combat entry via `StartCombat` (`IsInCombat` remains
`0` same-tick and on subsequent ticks) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE
6.4.9 + JIP LN 57.30, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base
masters, `w4d_07_setcombatdisabled_new_combat`
(`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679):
`c0=0,cd(0->1->1),sameTick=0,nextTick=0`; no DLL or source consulted].
[hypothesis] Exact tick latency (`t1` vs `t2`) and whether `SetCombatDisabled 1` also
suppresses ally/provocation alarms (`awareness.rs`, `combat_group.rs`, `provocation.rs`)
remain uncaptured.

## 10. Live `SetActorBaseFlagsLow` / `SetActorBaseFlagsHigh` consumers (`actor_values.rs`)

[documented: https://geckwiki.com/index.php?title=SetActorBaseFlagsLow,
https://geckwiki.com/index.php?title=SetActorBaseFlagsHigh,
https://geckwiki.com/index.php?title=GetActorBaseFlagsLow,
https://geckwiki.com/index.php?title=GetActorBaseFlagsHigh,
https://geckwiki.com/index.php?title=ActorHasBaseFlag; `schemas/fnv/gameplay.json`
NPC_ and CREA ACBS]
`SetActorBaseFlagsLow` and `SetActorBaseFlagsHigh` update the low and high 16-bit
halves of an actor base form's 32-bit `ACBS` flags for the current session while
preserving the opposite half. Record-type-specific bits stay guarded by the resolved
actor record signature (`NPC_` vs `CREA`): for example, bit 0 is `Female` on `NPC_`
(`Biped` on `CREA`), bit 4 is `Auto-calc stats` on `NPC_` (`Swims` on `CREA`), bit 23
is `Autocalc Service` on `NPC_` (`Immobile` on `CREA`), and bits 15–18, 21–22, 28–29,
and 31 apply to `CREA` only.

[design] Session overrides are indexed in `OtherState::acbs_flags` (`HashMap<FormId,
u32>`) alongside `field_overrides` (`"ACBS/flags"`) so hot gameplay consumers perform
an O(1) zero-allocation check (and an empty-map fast path when no overrides are set),
while `GetActorBaseFlagsLow`, `GetActorBaseFlagsHigh`, `ActorHasBaseFlag`, and
`GetIsImmobile` read the same override. Every existing `fnv-game` ACBS flag consumer
now checks the resolved template source's live override before falling back to
authored `ActorDef` fields: `can_knock_down` (`No Knockdowns`, `Immobile`),
`no_vats_melee` (`No VATS Melee`), `no_blood` (`No Blood Spray`/`Decal`),
`allows_pc_dialogue` (`Allow PC Dialogue`), `cant_open_doors` (`Can't Open Doors`),
`keeps_out_of_water` (`Walks`/`Flies`/`Swims`), `no_combat_in_water`
(`No Combat in Water`), `flies` (`Flies`, the Model/Animation source as
`keeps_out_of_water`), `base_is_ghost` (`Is Ghost`), `is_immobile` (`Immobile`, the
creature's own record or its leveled list's pick, as `base_is_ghost`; read by `is_fixture`
and the engine's residents, #7069, #9900),
`actor_level` (`PC Level Mult`), `max_health` (`Auto-calc stats`),
`no_low_level_processing` (`No Low Level Processing`), `is_immune` (`Invulnerable`),
`essential_flagged` (`Essential`, below saved `SetEssential` overrides), `respawns`
(`Respawn`), `pickpocket_refusal` (`Allow Pickpocket`), `services`
(`Autocalc Service`), `vats_untargetable` (`Flies`), `actor_female` (`Female`, below
explicit `SetFemale`/character-creator look overrides), and `runtime_minor_flags`
(`Not Pushable`, `No Rotating To Head-track`, `No Head`, `No Right Arm`,
`No Left Arm`).

[design] For placed actor references (including `LVLN`/`LVLC` leveled actors),
`Get/SetActorBaseFlagsLow/High` and `GetIsImmobile` resolve the spawned `NPC_`/`CREA`
base via `template_source(..., |_| false)` without following template links, while
each consumer retains its existing template-flag inheritance policy (`No Knockdowns`
and `No VATS Melee` stay on the actor's own record; Base Data, Model/Animation, Stats,
AI Data, and Traits flags follow their respective template flags). A live
`SetActorBaseFlagsHigh` takes effect on an actor already loaded, with no reload
[observed: issue #7419, 2026-12-11, Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN
57.30: `SetActorBaseFlagsHigh 128` (Immobile) on a spawned `NVCrGecko` left it standing
through a Fatigue knockdown at once, while an unmodified control was knocked down].
[design] The engine follows it for the residents' rooting: every flags write (and a
leveled pick rolled again by `ResurrectActor 0`, or a load) bumps
`Game::actor_flags_generation`; the residents compare it each frame and, only when it
moved, read Immobile and Flies again, rooting, letting go of or fixing the heading of
each actor whose rooting changed (`engine/nvforever/src/residents.rs`,
`Core::refresh_rooted`). [hypothesis] That every other consumer path reacts the same
way, and the exact precedence when `SetEssential` or `SetFemale` has already run on the
same actor, remain uncaptured; overrides retain the module's session-only lifetime (not
saved in `GameSnapshot`).

[hypothesis] `SetEssential` writes the named base's own ACBS Essential bit
([observed: save-files.md, NPC_ change flag bit 1]), so `essential_flagged` reads its
write on the same Base Data source as the bit (`base_data_source`), not on the placed
base (#7072): `SetEssential` on a template reaches every child whose `Use Base Data`
chain ends there, over any number of links, and `SetEssential` on a child (or a middle
link) whose own Base Data comes from a template is hidden by the template, as its own
ACBS bit is. An actor without a Base Data template reads its own base, as before.
[design] A reference placed with a leveled list (`LVLN`/`LVLC`) or a temporary clone
still reads the write on its placed base.

## 11. Live `ARMO` flag, slot, trait, and repair-list overrides (`armor_overrides.rs`)

[documented: https://geckwiki.com/index.php?title=SetEquipmentSlotsMask,
https://geckwiki.com/index.php?title=SetEquipmentBipedMask,
https://geckwiki.com/index.php?title=SetArmorClass,
https://geckwiki.com/index.php?title=SetIsPowerArmor,
https://geckwiki.com/index.php?title=SetIsPlayable,
https://geckwiki.com/index.php?title=SetArmorDT,
https://geckwiki.com/index.php?title=SetArmorArmorRating,
https://geckwiki.com/index.php?title=SetRepairList,
https://geckwiki.com/index.php?title=TempCloneForm; `schemas/fnv/objects.json` ARMO BMDT/DNAM/DATA]
`ARMO` `BMDT/general_flags` encodes Medium (bit 3), Power Armor (bit 5), Non-Playable
(bit 6), and Heavy (bit 7) in one byte; `BMDT/biped_flags` encodes the occupied biped
slot mask; `DNAM/dt` stores Damage Threshold; `DNAM/dr` stores Damage Resistance × 100
(so `SetArmorArmorRating 2000` sets 20 DR); `DATA/weight` and `DATA/health` store
weight and full condition health; and `REPL` names the repair `FLST`.

[design] Session overrides written by `SetEquipmentSlotsMask`, `SetEquipmentBipedMask`,
`SetArmorClass`, `SetIsPowerArmor`, `SetIsPlayable`, `LNSetIsPlayable`, `SetArmorDT`,
`SetArmorArmorRating`/`SetArmorARAlt`, `SetWeight`, and `SetObjectHealth` stay
synchronized across `field_overrides`, `OtherState::power_armor`,
`Game::playable_overrides`, and `fnv_sim::World`'s session-only `ItemOverride` map
(never serialized in `WorldSnapshot` or `GameSnapshot`), while `SetRepairList` flows
through `Game::effective_repair_list_form` into `functions::repair_list` and
`Game::player_repair_list`. Consumers across `fnv-sim` (`equip_at`, `equip_check`,
`default_choice`, `outfit`, `carried_weight`, `encumbrance`, `stays`), `fnv-game`
(`worn_armor_class`, `armor_speed_mult`, `body_armor`, `wears_power_armor`, `jury_kind`,
`get_armor_rating`, `GetCalculatedItemValue`, `GetBaseEquippedWeight`/`GetCalculatedEquippedWeight`,
`GetEquippedItems`, `GetAllItemRefs`, `RemoveAllItems`, `TestEquippedSlots`,
`GetArmorEffectiveDT`/`DR`, `IsPowerArmor`, `IsPlayable`, `LNIsPlayable`,
`GetEquipmentSlotsMask`/`GetEquipmentBipedMask`), and `fnv-combat`
(`CombatForms::armor_stats_with`, `armor_struck_with`, `armor_values_worn_with_lookup`,
`item_health_with`) read the same effective values.

[design] `TempCloneForm` on an `ARMO` snapshots the source armor's current live
overrides onto the clone (`Game::snapshot_armor_overrides`) and registers the clone in
`World::add_clone_item`, so cloned armor can be equipped, evaluated, and edited
without leaking changes back to the original or inheriting later edits to the original
[observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 +
xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe
`core_29_armo_tempclone_override_isolation` (`tools/capture/nvse/catalogs/wave4a_extenders.json`,
#3678 / PR #3679), setting `SetArmorDT 25` on `0x00020423`, cloning via `TempCloneForm`,
changing source DT to `5`, and reading clone DT before and after: `6.0,25.0,25.0`; no DLL
or source consulted].
[hypothesis] Whether every original-game consumer (including worn armor speed, Jury
Rigging, and already-equipped Power Armor training checks) re-evaluates immediately
without re-equipping or reloading the cell remains uncaptured; overrides retain the
module's session-only lifetime.

### Zero biped slots mask (`w6d7p2_31`)
- **`SetEquipmentSlotsMask 0` makes armor unequippable** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probe `w6d7p2_31_set_equipment_slots_mask_settled` in `tools/capture/nvse/catalogs/wave6d7_zero_slot_armor.json`]: clearing an `ARMO`'s biped slots mask to `0` prevents equipping it (`m0=0(eq=0,occ=72)`), while moving it to another non-zero slot (`128`, slot 7) allows equipping alongside an UpperBody armor (`PROBE|w6d7p2_31_set_equipment_slots_mask_settled|orig=4|m80=128(l=1,c=1,s7=1,s2=1,occ=204)|m0=0(eq=0,occ=72)`).

## 12. Read-only INI getters (`GetNumericINISetting`, `GetStringINISetting`)

- `GetNumericINISetting "key:section"` and `GetStringINISetting "key:section"` look up INI
  keys case-insensitively and return `-1` for missing numeric keys, keys without a `:section`
  suffix, or string-typed keys queried via `GetNumericINISetting` [observed: Fallout: New Vegas
  1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`),
  10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to
  game install or Saves), `w6d2p3_20_numeric_and_string_ini_readonly`
  (`tools/capture/nvse/catalogs/wave6d2_jip_lutana_observed.json`):
  `PROBE|w6d2p3_20_numeric_and_string_ini_readonly|wh=1280/720,eqLo=1|fov=75.0,grid=5|miss=-1,noCol=-1,strNum=-1|lang=[ENGLISH]`;
  zero DLL, PDB, or third-party source consulted].

## UI getters work out the tree before answering (2026-12-01)

`GetUIFloat`, `GetUIFloatAlt`, `GetUIFloatInherited` and `GetUIString` bring the tile tree's
traits up to date (the trait pass of `Ui::update`, `Ui::update_values`, which leaves the
count of frames that reshaped the tree alone) before they answer [design]. A script that
injects a tile whose traits copy another tile's (the screen's size, say) and reads them on
the next line then gets the copied value; before this the tree worked traits out once a
frame, so the read gave 0 (a headless NVForever run of a minigame mod, whose menu opener read
the screen size of a tile it had just injected and returned silently, showed it; the unit test
`an_injected_tile_reads_what_it_copies_at_once` reproduces the shape) [design]. That the original
answers from an up-to-date tree [hypothesis: a minigame mod written for it reads its injected
tile at once and works there; nothing in this repo observes the original answering a read in the frame a trait was set except menu-xml.md §10.1's word-width case, which is a measured text trait and does not decide this]. Only GetUIFloat, GetUIFloatAlt, GetUIFloatInherited and GetUIString work the tree out first; GetMCMFloat and the tile readers of ui_more still answer from the last frame.
