# JIP LN NVSE, batch 8 (2026-11-08, #1006)

Actor base data, actor effects, ingestibles and base effects, weapon fields and mods,
idles, body-part names and limb models, cells and water, in
`crates/fnv-extender/src/nvse_jip8.rs`. Sources: the GECK wiki export, each function's page
[documented: the page named]; the fields: xEdit's record definitions as the schema keeps
them (`schemas/fnv`); the probe set `jip8` (`tools/capture/jip_probes.py`, run in the
original from the nvfairport save with JIP LN 57.30; lab `L5.ext.jip8`) [observed]: 263
of 282 rows matched on the first run, and the 18 that differed for a rule are fixed to
follow the game (the 19th, water trait 15, in §5). Choices still open are tagged
[hypothesis]. Setters change the form for the session and are read by this batch's
getters and the earlier ones (GetBodyPartName, GetBodyPartData, GetSkeletonModel,
GetBaseEffectFlag, GetEffectFlag, GetCellFlag, GetCellWaterForm, GetWaterFormEffect,
GetWeaponItemMod, GetWeaponItemModEffect, GetWeaponItemModValue1, GetWeaponOnHitSetting,
GetWeaponSemiAutoFireDelay, GetWeaponModel). Every setter returns 0 [observed: jip8, as
batch 5's did, though the catalogue names a result for some].

47 functions; JIP 248 → 201.

## 1. Actor base data

A `[baseForm]` argument, else the calling reference's base; not an NPC or creature, the
page's nothing (0, none) [documented: each page's `ref.F` and `F … baseForm` forms].

| Function | NVForever |
|---|---|
| Get/SetDeathItem `[item] [base]` | INAM |
| GetActorTemplate `[base]` | TPLT |
| Get/SetActorLevelingData `type [value] [base]` | ACBS: 0 the fixed level, or the level mult when the actor has PC Level Mult (ACBS flag bit 7; the record keeps it × 1000), 1 calc min, 2 calc max, which is not set below calc min [documented: the table and the example's "level multiplier to 0.75"; observed: Boone's raw 750 reads 0.75, Angela's calc max set to 0 reads her calc min 1]; past 2, 0 |
| GetBaseFactionRank `faction [base]` | the base's SNAM rank, or its template's when it takes its factions from one; -1 when not a member [documented; observed: a mercenary with a Use Factions template reads the template's faction] |
| GetInFactionList `list` | the calling actor in one of the list's factions now (AddToFaction and the rest counted) [documented] |
| GetNumActorEffects, GetNthActorEffect `[index] [base]` | SPLO, the record's last first; past the end none [observed: the Super Mutant's two in reverse record order]. The original compiles GetNthActorEffect only straight into a variable (`let r := …`) |
| Add/RemoveBaseEffectListEffect `effect [base]` | the list, an actor effect (SPEL) only; added at the front, once [documented: "the specified Actor Effect"; observed: after two adds the list is one longer and the old first is second]; edits sync immediately with xNVSE `GetBaseSpellListSpells` [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_04_base_spell_list_sync_xnvse_vs_jip_splo` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `init(xN=3,x0=0007D4F3,lN=0,jN=3,j0=0007D4F3,negSt=10,oob=00000000)|add(jN=4,j0=00031D7D,xN=4,xHas=1)|dup=4,bad=2:4|rem(jN=3,xN=3)`; no DLL or source consulted] |
| SetBodyPartData `creature bpd` | CREA PNAM [documented]; GetBodyPartData reads it |
| SetCRESkeletonModel `creature path`, SetNPCSkeletonModel `npc [path]` | MODL; an NPC's path left out, sNPCModelMale or sNPCModelFemale by its ACBS Female bit [documented]; GetSkeletonModel reads it; a creature drawn after the call is drawn on it (actors.md §10.7) |
| Get/SetExcludedCombatActions `[mask]` | the calling actor's mask of the 27 combat actions, bits past 26 dropped; 0 until set; not saved [documented: "reset upon loading a game"; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to game install or Saves), `w6d2_31_actor_leveling_effects_and_factions` (`tools/capture/nvse/catalogs/wave6d2_jip_lutana_observed.json`): `PROBE\|w6d2_31_actor_leveling_effects_and_factions\|lv=0.75,oob=0\|splo=1,2,2,2,1,e0=1\|facN=3\|ex=0->1.34218e+08`; zero DLL, PDB, or third-party source consulted] |

The actor records keep INAM, TPLT and SPLO for these (`ACTOR_SUBS`, data.rs).

## 2. Ingestibles and base effects

| Function | NVForever |
|---|---|
| Get/SetAddictionChance `alch [chance]` | ENIT addiction chance, kept as given (50, 1.5 and -0.5 too) [observed]; accepts `TempCloneForm` `ALCH` clones and feeds `Game::ingest_on` through `Game::ingestible_def` [design] |
| Get/SetAddictionEffect `alch [effect]` | ENIT withdrawal effect, an actor effect; explicit null (`0`) is ignored [observed: Cateye's stays], while a non-null non-`SPEL` form clears `ENIT/withdrawal_effect` to `0` [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_07_addiction_chance_effect_and_consume_sound_edges` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `ch(o=0.10,c0=0.10,c1=0.50,c2=-0.50,c3=50.00,o1=0.10,bad=0.00)|eff(o=00033066,c0=00033066,c1=00033067,bad=00000000,nul=00000000,o1=00033066)|snd(o=000211D0,c0=000211D0,s1=1:0000012C,bad=0:0000012C,nul=0:0000012C,nonA=0,o1=000211D0)`; no DLL or source consulted]; accepts `TempCloneForm` `ALCH` and `SPEL` clones and feeds `Game::ingest_on` and `Game::sated` through `Game::ingestible_def` [design] |
| Get/SetBaseEffectScript `mgef [script]` | the associated script of a script-type base effect (archetype 1); any other, none and unchanged [documented: "script-type Base Effect"]; accepts `TempCloneForm` `MGEF` clones and feeds `Game::apply_magic_item_with` through `Game::magic_effect_def` [design] |
| SetBaseEffectFlag `mgef flag set` | any of MGEF DATA's 32 bits, not only the page's table's [documented: the table; observed: flag 11 is set]; accepts `TempCloneForm` `MGEF` clones and feeds `Game::magic_effect_def` across magic application, aid preview/names, poison detection (`Game::is_poison`, `GetIsPoison`, `GetIsPoisoned`), hit resistance, death dispel, pickpocket explosive harm, and item effect text [design] |
| SetEffectFlag `form flag set` | any bit 0-7 of an actor effect's SPIT or an object effect's or ingestible's ENIT flags, not only the tables' [documented: the three tables; observed: every bit tried sticks]. GetEffectFlag reads SPIT for SPEL and ENIT for ENCH/ALCH through `Game::effect_flags` (including `TempCloneForm` clones), `Game::area_targets` reads SPEL SPIT bit 4 ("Area Effect Ignores LOS") via `Game::spell_ignores_los`, `Dispel` uses `Game::is_ability_effect` for cloned Ability spells, and `Game::aid_preview` / `Game::ingest_on` / `Game::item_service` / `GetIsUsedItemEquipType` read ALCH ENIT flags and `ETYP` via `Game::ingestible_def` [design] |

`TempCloneForm` snapshots effective `SPEL`, `ALCH`, `MGEF`, and `ENCH` trait/flag overrides (`Game::snapshot_magic_traits`) and effect-list edits (`Game::snapshot_magic_effects`) so pre-clone edits carry over while post-clone edits on the source remain isolated [design]. Cloned magic items (`TempCloneForm` `ALCH` / `MGEF`) inherit record effects, support `AddNewEffect` isolated to the clone, and preserve pre-clone `SetEffectFlag` / `SetBaseEffectFlag` edits with post-clone isolation [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to game install or Saves), `w6d2_06_magic_effects_tempclone_isolation` (`tools/capture/nvse/catalogs/wave6d2_magic_effects_tempclone.json`): `PROBE|w6d2_06_magic_effects_tempclone_isolation|n=4/4,e0Ok=1,m0=5.0|add=4,nAft=5/4|ef(pre=1,post=1)|bf(pre=1,post=1)`; zero DLL, PDB, or third-party source consulted]. Original-game capture parity for `TempCloneForm` clone-of-clone isolation and live mid-session consumer re-evaluation of `SetBaseEffectFlag`/`SetBaseEffectScript`/`SetEffectFlag` remains unqualified. `GetIsPoison` and `Game::is_poison` require an `ALCH` form (returning `0` for `SPEL`/`ENCH` even when all effects are Hostile + Detrimental) and read live `Game::effect_list` so `AddNewEffect` of a non-hostile effect flips a poison `ALCH` from `1` to `0` [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_36_getispoison_non_alch_and_dynamic_effect_edits` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `alch(bl=1,si=1,mo=1,st=0,bu=0)|nonAlch(spB=0,spR=0,enE=0,enF=0,ca=0)|dyn(cl0=1,cl1=0)`; no DLL or source consulted].

## 3. Weapons

| Function | NVForever |
|---|---|
| Get/SetWeaponDetectionSoundLevel `weapon [level]` | VNAM, 0 loud, 1 normal, 2 silent [documented] |
| SetWeaponItemMod `weapon slot [mod]` | WMI1-3; left out, null, or a non-IMOD form clears the slot to 0 [documented: the examples; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to game install or Saves), `jip_20_weapon_item_mod_non_imod` (`tools/capture/nvse/catalogs/wave4a_extenders.json`): `PROBE\|jip_20_weapon_item_mod_non_imod\|m0=0010C858,m1=00000000,eq0=1,eqSt=0,eqM0=0`; zero DLL, PDB, or third-party source consulted] |
| SetWeaponItemModEffect, SetWeaponItemModValue `weapon slot value` | DNAM effect_mod1-3 and value_a_mod1-3; an effect 1-16, 0 (none) ignored [documented: the table, 0-14, and the JohnnyGuitar note; observed: 0 leaves the effect, 15 is stored; Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe jip_21_weapon_mod_effect_16 (GetWeaponItemModEffect/SetWeaponItemModEffect): 2,2,2; no DLL or source consulted] |
| SetWeaponOnHitSetting `weapon 0-3` | DNAM on_hit [documented] |
| SetWeaponSemiAutoFireDelay `weapon setMax delay` | DNAM's min or max delay, raw finite floats including negative values stored unclamped [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe jip_22_weapon_semiauto_delay_neg (GetWeaponSemiAutoFireDelay/SetWeaponSemiAutoFireDelay): 0.000,-0.500; no DLL or source consulted] |
| SetWeaponModel `weapon mask path` | 0 MODL, 1-7 MWD1-7, as GetWeaponModel reads them [documented: the table]; accepts `TempCloneForm` `WEAP` clones (`cl=[weapons\w6d2_clone.nif]`), while `GetWeaponModel` returns empty on out-of-range masks (`-1`, `8`) and non-`WEAP` forms (`oob=0/0,bad=0`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to game install or Saves), `w6d2p3_02_weapon_model_paths_and_clone` (`tools/capture/nvse/catalogs/wave6d2_set_weapon_model_tempclone.json`): `PROBE\|w6d2p3_02_weapon_model_paths_and_clone\|len0=34,len7=41,oob=0/0,bad=0\|set=[weapons\w6d2_test.nif],emp=[sEmpty]\|cl=[weapons\w6d2_clone.nif],origEq=0`; zero DLL, PDB, or third-party source consulted]; isolating clone overrides from the original weapon is [hypothesis] / [design] (the probe's `origEq=0` reflected bare `s0` written as literal `"s0"`, not original-weapon isolation), and `SetWeaponModel` rejecting out-of-range masks and non-`WEAP` forms is [documented: the table] / [hypothesis] |
| Get/SetWeaponModReloadAnim `weapon [anim]` | DNAM reload_animation_mod, 0-22 [the enum: xEdit WEAP] |
| WeaponHasModType `weapon type` | the slot 1-3 whose `WMI{k}` form is populated and whose effect is the type, else 0; accepts `TempCloneForm` `WEAP`s and a placed weapon by its base [documented; observed: the 10mm pistol's 2, 3, 11 in slots 1-3; observed: `w6d6_27_weapon_has_mod_type_and_item_mod_getters` below — an effect without a populated `WMI{k}` form returns 0 (`knNoWmi(eff=11,has11=0)`)]; the type IDs are DNAM's effect values [the enum: xEdit WEAP] |
| EquippedWeaponHasModType `type` | an attached mod of the calling actor's equipped weapon (its mod bits 1, 2, 4) has the type [documented] |
| SetEmbeddedWeaponAV `weapon av` | DNAM's embedded weapon actor value: PerceptionCondition … BrainCondition as 0-6 [the enum: xEdit WEAP; documented: the example]; any other actor value changes nothing |
| SetEmbeddedWeaponNode `weapon node` | NNAM [documented] |

## 4. Idles and body parts

| Function | NVForever |
|---|---|
| Get/SetIdleLoopTimes `idle getMax` / `idle min max` | IDLE DATA loop_min, loop_max: negative values wrap modulo 256 as u8 (`-1 -> 255`), values >= 255 clamp to 255, and max is raised to min [documented; observed: RepairWall02 2/5, and 300 2 reads 255 255; observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated staging copy, read-only, `w6d13_37_idle_loop_times_and_anim_path_edges` (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`): `lp0(1,2)\|inv(5,5)\|hi(255,255)\|neg(255,255)`; no DLL or source consulted] |
| Get/SetBodyPartReplacementModel `bpd part [path]` | the part's NAM1; "" without one or without the part; a part the record lacks is not added [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 with the 10 official base masters, clean-room script probe jip_23_bodypart_repl_missing_part (GetBodyPartReplacementModel/SetBodyPartReplacementModel): 0,0; no DLL or source consulted] |
| SetBodyPartName `bpd part name` | the part's BPTN, read by GetBodyPartName |

A part is the group of subrecords from its BPTN (or its BPNN when it has no name) to the
next part, holding the BPND of that part type [documented: xEdit BPTD].

## 5. Cells and water

| Function | NVForever |
|---|---|
| SetCellFlag `cell flag set` | 0-7 DATA's bits (4 too, which the table leaves out), 8-16 the lighting template inherit flags, LNAM bits 0-8 [documented: the table; observed: 4 is set; GetCellFlag 8-16 follow LNAM in this order on Doc Mitchell's house and the saloon]. GetCellFlag reads 8-16 the same way now (it read DATA, so 0) and requires a `CELL` form (and integer `flagID` in `0..=16`), returning `0` for non-`CELL` forms such as `WRLD` so worldspace `DATA` flags are not read as cell flags [documented: GECK wiki GetCellFlag (`cell:ref`, `flagID:int{0-16}`)]; `GetCellFlag` returns `0` on `WRLD` (even after `SetWorldspaceFlag` sets bit 0), `FLST`, null `0`, and out-of-range flags `-1`/`17` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probe; zero writes to game install or Saves), `w6d2p2_49_get_cell_flag_wrld_3757` (`tools/capture/nvse/catalogs/wave6d2_jip_lutana_observed.json`): `PROBE\|w6d2p2_49_get_cell_flag_wrld_3757\|wnv(wf=0->1,cf=0->0)\|free(wf=1,cf=0)\|fl=0,null=0\|doc(0=1,neg=0,17=0)`; zero DLL, PDB, or third-party source consulted] |
| SetCellWaterForm `cell [water]` | XCWT, a water (WATR); omitted arg clears to `0`, while explicit null (`0`) and non-`WATR` replacement forms are no-ops [documented; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only probes; zero writes to game install or Saves), `w6d2_14_cell_water_form_and_set_clear` and `w6d2p2_50_ref_setters_omit_null` (`tools/capture/nvse/catalogs/wave6d2_cell_water_ref_setters_validate.json`): `PROBE\|w6d2_14_cell_water_form_and_set_clear\|curZ=1,dam0z=0\|cw(set=1,badEqW=1,badZ=0,nullEqW=1,nullZ=0)\|ws(badEq0=1,badZ=0)\|we(set=1,clrZ=0)` and `PROBE\|w6d2p2_50_ref_setters_omit_null\|cc(nZ=0,oZ=1)\|lt(nZ=0,oZ=1)\|ws(nZ=0,oZ=1)\|we(oZ=1)\|cw(oZ=1)\|bm(oZ=1)`; zero DLL, PDB, or third-party source consulted]; arg-0 `CELL` target validation is [documented] / [hypothesis]; GetCellWaterForm reads it |
| SetWaterFormEffect `water [effect]` | the actor effect (`SPEL`), or none when omitted; omitted arg clears and explicit null `0` is a no-op [observed: `w6d2_14_cell_water_form_and_set_clear`, `w6d2p2_50_ref_setters_omit_null`]; arg-0 `WATR` target validation and non-`SPEL` replacement rejection are [documented] / [hypothesis]; GetWaterFormEffect and drinking (`Game::drink_from`) read it. In the original it has no result (`let x := SetWaterFormEffect …` does not compile) |
| GetWaterTrait, SetWaterTrait `water trait [value]` | 0 opacity (ANAM), 1 the flags (FNAM), 2-50 DNAM in its order; colours 12-14 as R × 1000000 + G × 1000 + B; the table's "Unknown" 9 (unused bytes), and past 50, 0 [documented: the table; observed: NVCleanWater's 0-14 and 16-50]. `SetWaterTrait` mutates the session field overrides read back by `GetWaterTrait`, rejecting out-of-range opacity (`300`, `-5`), out-of-range trait IDs (`51`), and non-`WATR` forms [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only console probe `w6d10_25_set_water_trait_live_roundtrip_and_bounds` (`tools/capture/nvse/catalogs/wave6d10_world_weather_water_map.json`): `PROBE\|w6d10_25_set_water_trait_live_roundtrip_and_bounds\|t0(50->77:77,300:77,-5:77)\|t1(2->3)\|t6(50.0->25.5)\|t12(33->100150200)\|t50(0.25->0.75)\|oob=0,bad=0`; zero DLL, PDB, or third-party source consulted; design: `u8` `0..=255` bounds on traits 0/1 and `0..=255255255` unmasked RGB packing on traits 12..=14] |

Water trait 15 is the one row left apart: the original reads 6.53e-39 (the bits 0x00471CFE
as a float) where the record's bytes are 0, a value of its own at run time [observed:
jip8]. NVForever gives the record's 0 [decision: no record value to give].

## 6. Not built here, and follow-ups

- SetBaseFactionRank: the base factions feed detection, combat and templates straight
  from the loaded records (`GameData::actors`, `base_factions_at`); a session change
  needs those readers moved onto one lookup first.
- Get/SetActorUnarmedEffect: the NPC and creature records' unarmed attack effect is not
  in the schema yet (`schemas/fnv` NPC_ and CREA list no EITM).
- The engine and the game rules still read some of these records as loaded: the combat AI does
  not skip excluded actions; spawned actors take their abilities from the record's SPLO;
  engine-side UI/audio readers (`engine/nvf-play`) still read loaded MGEF/ALCH maps;
  combat reads the weapon's mods,
  on-hit setting, delays and sound level as loaded; the idle player its loop counts;
  dismemberment its limb models; the level calculation ACBS as loaded; drinking-water
  radiation (`radiation::water_rads`) the record's effect.

### `WeaponHasModType` `WMI{k}` gate and `TempCloneForm` WEAP support [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted), `w6d6_27_weapon_has_mod_type_and_item_mod_getters`, `w6d6_28_set_weapon_item_mod_value_effect_clone`, and `w6d6p3_28_set_item_mod_clone_invref` (`tools/capture/nvse/catalogs/wave6d6_weapon_has_mod_type.json`)]: `WeaponHasModType` and `SetWeaponItemMod*` operate on `TempCloneForm` weapons (`clHas(2,11)=1,3`, `dmg(0,1)=22.00,47.00`), and `WeaponHasModType` returns `0` if a slot has an effect ID (`eff=11`) without a populated `WMI{k}` item mod (`knNoWmi(eff=11,has11=0)`):

```text
PROBE|w6d6_27_weapon_has_mod_type_and_item_mod_getters|clHas(2,11)=1,3|oob(0,17,-1)=0,0,0|knNoWmi(eff=11,has11=0)|m(0,1,3,4)=00000000,0010C858,00129878,00000000|v1(0,1,4)=0.00,4.00,0.00|v2=0.00|las3(v1,v2)=3.00,0.00
PROBE|w6d6_28_set_weapon_item_mod_value_effect_clone|cl(m=0010C869,e=1,v=25.0)|st(m=0010C858,e=2)|dmg(0,1)=0.00,0.00|clrE0=1
PROBE|w6d6p3_28_set_item_mod_clone_invref|dmg(0,1)=22.00,47.00
```

### Wave 6D-6 `SetWeaponItemModEffect` effect 16 rejection [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184` + `JohnnyGuitarNVSE 528`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted; `tools/capture/nvse/catalogs/wave6d6_promote_observed.json`), `w6d6p3_26b_suppressor_effect16_silenced`]: `SetWeaponItemModEffect` rejects value `16`, leaving slot 1 at its prior effect (`2`), while silencer slot 3 returns `IsEquippedWeaponSilenced == 2`:

```text
PROBE|w6d6p3_26b_suppressor_effect16_silenced|eff=2,whas=0|m0(sil=0,has16=0)|m1_supp(sil=0,has16=0)|m4_sil(sil=2)
```

## Wave 6D-8 Live Observation (2026-11-25)

- **`GetWeaponDetectionSoundLevel` / `SetWeaponDetectionSoundLevel` range clamping** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8_44_detection_event_and_weapon_sound_level`: `PROBE|w6d8_44_detection_event_and_weapon_sound_level|v0=-100 v1=-100 v2=-100 l2=0 s0=1 s2=2 s99=2 sNeg=2 sRest=1`]: `SetWeaponDetectionSoundLevel` updates valid sound levels (`1 -> 2 -> 1`) and ignores out-of-range values (`99`, `-1`), retaining `2` (`s0=1 s2=2 s99=2 sNeg=2 sRest=1`).
