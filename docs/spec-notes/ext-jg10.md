# JohnnyGuitar NVSE, batch 10 (2026-11-09, #1007)

The last 26 JohnnyGuitar functions the census lists once batch 9 (#1930) and the NIF and
camera slice (#1928) are counted, in `crates/fnv-extender/src/nvse_jg10.rs`. Sources: the
GECK wiki export [documented: the page named, in our own words], the ESM records, and
NVForever's own systems where a page leaves a value open [hypothesis, with the reason].
Probe set `jg10` (`tools/capture/jip_probes.py`, lab scenario `L5.ext.jg10`) was run in the
original on 2026-11-09; §4 has its answers. Tests: `crates/fnv-game/tests/jg10.rs`.

26 functions. Census: JohnnyGuitar 78 → 52 on main, 0 with #1928 and #1930.

The batch's state is the session's (`OtherState::jg10`) and is not saved:
DisableMuzzleFlashLights "does not persist through saves" and HighlightBodyPartAlt is
"session-persistent" [documented]; the rest is a session's too [hypothesis].

## 1. The functions

| Function | What it does here |
|---|---|
| AddNavmeshObstacle, RemoveNavmeshobstacle | The calling reference joins or leaves the script obstacle list [documented]. Returns 1 both on a reference [observed: §4 returns] and without a calling reference [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w4c_b3_10_jg10_safe_edges` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679): `obsNoRef=1/1,farTri=4,dm(4.29497e+09,0),fg(badT=0,oob=1),refIdle=0,spl0=1`; no DLL or source consulted]. The engine does not cut the navmesh round it yet (§3). |
| GetNearestNavMeshTriangle `x y z skipDisabled [zLimit]` | [x, y, z, distance] of the nearest loaded triangle's centre [documented]. Asked of the engine's navmesh through `nav_ask` (a new `triangle` question); an empty array when there is no answer [hypothesis]. |
| GetPointInNavMesh `x y z skipDisabled [zLimit]` | The same for the triangle whose area holds the point seen from above [documented]. |
| PathToPoint `x y z [radius] [angle]`, PathToRef `target [radius] [face]` | The actor walks there and keeps its package [documented]. NVForever queues the request for the engine (§3). Returns `1.0` when queued on a valid actor/target [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probe `b3_jg10_01_navmesh_and_path_rets` (`tools/capture/nvse/catalogs/wave4b_extenders.json`, #3679, calling `rDoc.PathToPoint` and `rDoc.PathToRef Player`): `PROBE\|b3_jg10_01_navmesh_and_path_rets\|obs=1/1,triSz=4,inSz=4,pp=1.0,pr=1.0`; no DLL or source consulted], and `0` with no actor or target [hypothesis: invalid/missing actor or target unprobed]. A new request replaces the actor's last one. |
| ApplyWeaponPoison `[poison]` | Puts the poison on the actor's equipped weapon or the weapon's inventory reference; none, or a null form, takes it off [documented]. Requires an `ALCH` poison (`Game::is_poison`: Hostile + Detrimental effects): applying a real poison (`BleakVenom` `0x001613D0`, `SilverSting` `0x00167475`) or clearing with an omitted argument returns `1`, while passing non-poison `ALCH` (`Stimpak` `0x0015169`, `GetIsPoison == 0`), passing a non-`ALCH` form (`Weap10mmPistol` `0x434F` or `Caps001`, leaving an already-applied poison intact), or calling unarmed without an equipped `WEAP` returns `0`, and an inventory-reference target is accepted (`inv(1:00000000)`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528 + JIP LN 57.30, 2026-11-24 and 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves), `w4h_09_apply_weapon_poison_stimpak` (`tools/capture/nvse/catalogs/wave4h_reconcile.json`, PR #3803): `PROBE\|w4h_09_apply_weapon_poison_stimpak\|eq=00004326\|isPois(b=1,s=1,st=0)\|init=00000000\|bleak(1:001613D0)\|clr1(1:00000000)\|stim(0:00000000)\|silver(1:00167475)\|clr2(1:00000000)`, `w6t2p2_27_jg10_apply_poison_and_muzzle_hex` (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`): `PROBE\|w6t2p2_27_jg10_apply_poison_and_muzzle_hex\|unarm=0,ok=1,bad=0,kept=1,clr=1\|muz=4294967295,neg=4.29497e+09`, and `w6d12_37_apply_weapon_poison_invref_unarmed_and_rejection_keep` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `unarm=0\|ap1=0:00000000\|rej(st=0:00000000,ca=0:00000000)\|clr(nul=0:00000000,om=0:00000000)\|inv(1:00000000)`; zero DLL, PDB, or third-party source consulted]. GetEquippedWeaponPoison (JIP batch 11) reads it. A hit by that actor with that weapon gives the poison to whoever it strikes, the player's and NPCs' alike, for `weapon_poison::POISON_HITS` (5) landed hits, the player's own rule, then it comes off (GetEquippedWeaponPoison then answers none); applying it again starts the count again, and a script's poison on the player's weapon is given before the player's own (`Game::take_hit_poison`, #9202) [hypothesis: no page says how long a script's poison lasts; the player's rule is observer check 189's; observer check `9202-script-weapon-poison-hits`]. |
| EjectCasing `[node] [model]` | A casing from the reference's weapon [documented]. On the player, the engine throws the weapon's casing from ShellCasingNode on its next combat frame. |
| DisableMuzzleFlashLights `[mode]` | 0 on, 1 off for all, 2 the player's off, 3 NPCs' off [documented]. nvforever's `shot_fx` leaves the flash's light out. A mode outside 0–3 leaves the setting unchanged and returns exact `u32::MAX` (`4_294_967_295`, `0xFFFFFFFF`, printed as `FFFFFFFF` under `%x` and `4.29497e+09` under `%g`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `w4c_b3_10_jg10_safe_edges` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679): `dm(4.29497e+09,0)`, `w4h_06_disable_muzzle_flash_hex` (`tools/capture/nvse/catalogs/wave4h_reconcile.json`, #3803): `PROBE\|w4h_06_disable_muzzle_flash_hex\|dm99(hex=FFFFFFFF,i=00000000,g=4.29497e+09)\|dm1(1,1)\|dm0(0,0)\|dt(c1=1,ex1=1,c2=-1,ex2=1,ex3=0)\|getOps(0,0,0)`, and `w6t2p2_27_jg10_apply_poison_and_muzzle_hex` (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`): `PROBE\|w6t2p2_27_jg10_apply_poison_and_muzzle_hex\|unarm=0,ok=1,bad=0,kept=1,clr=1\|muz=4294967295,neg=4.29497e+09`; zero DLL, PDB, or third-party source consulted]. |
| SetWeaponScopeUIModel `path [weapon]` | The scope picture; a weapon gives its own MOD3 and the path is ignored [documented]. |
| ToggleWeaponScopeUIModel `visible` | Hides (0) or shows (1) the scope [documented]; `ToggleWeaponScopeUIModel 0` returns `1` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_toggle_weapon_scope_ui_return_one.json`, `w6d3p2_42_jg10_scope_ui_highlight_path_remap_ui`: `sc=0,0,1,0\|hl=0,0,0,0,0,0\|pth=1,0,0,0\|rm=1\|ej=0\|ui=0,0`, no DLL or source consulted]; returning `1` for `visible != 0` (`1`) or an omitted argument [hypothesis]. |
| ClearWeaponScopeUIModel | Hides the scope and takes its picture away [documented]. |
| RemoveScopeModelPath `weapon` | Clears the weapon's MOD3 (as SetScopeModelPath's override) [documented]. Returns 0 when the weapon has no scope or is not a `WEAP` form [observed: §4 scope.remove; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528 with the 10 official base masters, clean-room script probe jg_35_remove_scope_model_path_ret (RemoveScopeModelPath): 0; no DLL or source consulted], and returns `1` for a scoped weapon (including `TempCloneForm` clones with clone isolation) even on repeated calls after `MOD3` is cleared [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_remove_scope_model_path_repeat_ret.json`, `w6d3p2_24_scope_model_path_set_get_remove_clone`: `snLen=29,rm=1/1,aft=0,rest=29\|p10=[],rm=0,aft=0,rmE=0\|bad=0\|cl=29,1,0,29`, no DLL or source consulted]. Also `1` when it had one (clearing the scope path to `""`) [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated staging copy, read-only, `w6d13_44_model_icon_texture_scope_and_biped_paths_all` (`tools/capture/nvse/catalogs/wave6d13_ui_controls_camera_anim.json`): `scp(l0=29,[w6d13_sc.nif],rm=1:[],no=0)`; no DLL or source consulted]. Checking scoped-weapon eligibility via the `has_scope_flag \|\| has_authored_mod3` disjunction (`DNAM flags1` `HasScope` bit `1 << 2` or non-empty authored base `MOD3`) [hypothesis/design]. |
| FaceGenGetNthProperty `base type n` | The base's nth FaceGen value of the type. Type 0 is FGGS (50 values), 1 FGGA (30), 2 FGTS (50) [hypothesis: the page leaves the types undocumented; this is the records' order, xEdit wbFaceGen; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528 with the 10 official base masters, clean-room script probe jg_36_facegen_property_type_mapping (FaceGenGetNthProperty/FaceGenSetNthProperty): -0.2281,0.0000,-0.2281,1.00,0.2500; no DLL or source consulted — reproduces §4 open finding that types 0 and 2 both read -0.2281 and set/get round-trips 0.2500; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w4d_31_jg_facegen_bounds` (`tools/capture/nvse/catalogs/wave4d_extenders.json`): `t0(0=-0.2281,49=0.0000)\|t1(0=0.0000)` on Doc Mitchell (`0x00104C0C`); no DLL or source consulted]. The player's comes from the character creator's look. Returning 0.0 for out-of-range indices (`>= 50` / `>= 30` / `< 0`) or invalid types (`>= 3`) is NVForever's crash-safety guard avoiding out-of-bounds reads, which crash/hang JohnnyGuitarNVSE 528 [design]; non-NPC forms return `0.0` from `FaceGenGetNthProperty` and `0` from `FaceGenSetNthProperty` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_facegen_refresh_return_one.json`, `w6d3p2_41b_facegen_type1_type2_and_oob`: `s1=1(-0.23,0.00,-0.23)\|s2=1(-0.23,0.00,-0.23)\|non=0.0,sNon=0`, no DLL or source consulted]. |
| FaceGenSetNthProperty `base type n value` | Sets it. On the player, in the look (drawn again); on an NPC, as the base's record value [documented: the arguments]. Invalid type returns 0, while a valid type with an out-of-bounds index leaves data unchanged and returns 1 [observed: `w4c_b3_10_jg10_safe_edges` (`fg(badT=0,oob=1)`)]. |
| FaceGenRefreshAppearance | The reference is drawn again (an appearance change, as SexChange's) [documented]; returns `1` on an actor [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_facegen_refresh_return_one.json`, `w6d3_41_jg10_facegen_cross_npc_and_aliasing`: `doc(0=-0.2281/0.6047,1=0.0000,2=-0.2281/0.6047)\|pl(6.4424,0.0000,6.4424)\|sun(-3.7959,-3.7959)\|set=1(0=0.4200,2=0.4200)\|rf=1`, no DLL or source consulted]; returning `0` on bare or non-actor calls [hypothesis]. |
| HighlightBodyPartAlt `[part]` | One actor at a time; no part, or 15, is everything but the weapon [documented]. A part outside 0–15 is not taken [hypothesis]. Calling `rDoc.HighlightBodyPartAlt` with `0`, `1`, `15`, `-1`, `16`, and an omitted argument completes cleanly (`hlDone=1`) [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 10 official base masters, read-only `PrintToConsole` probe `w6d12_23_toggle_hit_effects_and_highlight_bodypart_alt` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `hit(q0=1,off=1,qOff=0,on=0,qOn=1)\|hlDone=1`; no DLL or source consulted]. |
| DeactivateAllHighlightsAlt | Every highlight goes [documented]. |
| RemoveHighlightedRef | The calling reference's highlight goes [hypothesis: the page is empty; read from its name]. |
| GetLandTextureUnderFeet | The land texture (LTEX) under the reference; nothing indoors [documented], though the original gave LRockCanyonRubbleDirt01 (00038A28) inside Doc Mitchell's house [observed: §4 underfeet], taken as the last texture found under the reference outside [hypothesis]. A cast straight down from 64 units above (`ray::CastKind::LandTexture`). The engine answers with the texture showing most where it meets the terrain, from the LAND's BTXT/ATXT layers, as footsteps choose their sound. It gives 0 where the default texture shows more [hypothesis]. |
| RemapLand `land world x y` / `land` | The LAND takes the cell's landscape; the form alone puts it back [documented]. Returns 1 when done. It returns 0 for a source cell that does not exist, or a reset of a LAND never remapped [hypothesis]. The game's data keeps no LAND record types, so any form of no other known type is taken as a LAND [hypothesis]. The terrain is not redrawn yet (§3). |
| RefreshIdle `[stop]` | The actor picks its own idles again after PlayIdle; 1 stops the one playing at once [documented]. NVForever's PlayIdle holds no override past its idle, so the stop (StopIdle's) is all that is left to do [hypothesis]. |
| ShowBarberMenuEx `flag list` | The barber menu (1036). 0 blacklists hairs and beards, 1 blacklists beards and whitelists hairs, 2 the reverse, 3 whitelists both [documented]. `Game::barber_allows` answers for the menu. A flag outside 0–3 or no list opens it unfiltered [hypothesis]. The filter is cleared when menu 1036 closes and by a plain ShowBarberMenu, so a later barber menu is unfiltered (#2018) [design]. |
| TriggerScreenSplatterEx `count duration size opacity alpha colour flare fade` | TriggerScreenSplatter's splats; the textures and the fade are kept for the engine [documented]. Returns 1 both when splats are queued and when `count == 0` (without queuing splats) [observed: `w4c_b3_10_jg10_safe_edges` (`spl0=1`)]. |
| UpdateCrosshairPrompt, UpdateRepairMenu | Counted (`Game::ui_refreshes`) [documented: what they do]. The engine is to work the prompt or the repair list out again on each new count; it does not read the counts yet (§3, settled in #2018: no engine code reads `ui_refreshes`). |

The functions that change something and document no return value return 0.

## 2. Data

The NPC and CREA records now also keep FGGS, FGGA and FGTS among their decoded subrecords
(`ACTOR_SUBS`, data.rs), for FaceGenGetNthProperty.

## 3. Follow-ups (engine)

The game side of each is built; the engine does not read these yet:

- The navmesh answerer: `nav_ask::with_nav` around the script tick (ITR's follow-up,
  ext-itr.md §12), now with `triangle` too. Until it is lent, the triangle functions
  give empty arrays in the game.
- Script obstacles (`Game::script_nav_obstacles`) cut into the nav graph
  (`fnv_nav::obstacles`).
- PathToPoint and PathToRef (`Game::take_path_requests`): the walker goes there
  without a new package.
- EjectCasing's own node and model, and other actors' casings.
- The scope picture and its hiding (`Game::script_scope`) in `aim_zoom` / `scope_view`.
- An NPC's FaceGen values set by script, drawn from the base's override when the head
  is built.
- VATS body part highlights (`Game::body_part_highlight`).
- RemapLand's swaps (`Game::land_remaps`) in the terrain.
- The barber menu's filter in the creator's hair and beard lists.
- TriggerScreenSplatterEx's textures in `screen_splatter`.
- The prompt and repair menu refreshes.

## 4. Probe answers (set jg10, run 2026-11-09)

On the player at Doc Mitchell's (an interior), in the original game with the extenders
[observed], and what NVForever does with each:

| Probe | Original | NVForever |
|---|---|---|
| `tri`: GetNearestNavMeshTriangle at the player, size and distance under 200 | `4 1` | the engine's navmesh (§3: no answerer lent yet); the records-only lab candidate gives `0` |
| `tri.under`: GetPointInNavMesh at the player and 100,000 units east | `4 4` | as `tri`; far off the navmesh still gives four values in the original |
| `underfeet`: GetLandTextureUnderFeet indoors | `00038A28`, LRockCanyonRubbleDirt01 | the last texture found under the reference outside [hypothesis]; the lab candidate has found none, `00000000` |
| `facegen`: types 0-2 index 0, FGGA index 30, type 3 in one step | crashed the game | split into one read per type, last in the set; the out-of-range reads are not asked again |
| `facegen.fggs`, `.fgga`, `.fgts`: index 0 of types 0, 1, 2 | `-0.228`, `0.000`, `-0.228` | `0.309`, `0.000`, `-1.245`, the record's FGGS, FGGA, FGTS; open (below) |
| `facegen.set`: set FGGS 1 to 0.5, read it, put the first read back, read again | `1 0.500 0.605` | `1 0.500 0.508`, the record's FGGS 1; open (below) |
| `returns`: HighlightBodyPartAlt, RemoveHighlightedRef, DeactivateAllHighlightsAlt, Add/RemoveNavmeshObstacle, UpdateCrosshairPrompt, UpdateRepairMenu, DisableMuzzleFlashLights 0 | `0 0 0 1 1 0 0 0` | the obstacle functions now return 1 |
| `scope.remove`: the 10mm pistol, no scope | `0` | `0` |
| `remapland`: a reset of nothing | `0` | `0` |

FaceGen stays open [observed: the answers above; #2018 rechecked, the golden holds only these rows, so it cannot settle the type mapping]. The original's values are not the
record's (Doc's FGGS starts 0.309, 0.508), not his race's defaults (CaucasianOld's male
FGGS starts -0.204, 0.715), and types 0 and 2 both read -0.228 at index 0. So the types may
not be FGGS/FGGA/FGTS, or the values may be ones the game works out for the loaded face
[hypothesis]. NVForever keeps reading the record until a probe tells more.

Left out, because they move actors, open menus, draw on the screen or need a poison form
not listed here: PathToPoint, PathToRef, ShowBarberMenuEx, TriggerScreenSplatterEx,
ApplyWeaponPoison, EjectCasing and the scope picture functions.

[design] Malformed non-null ApplyWeaponPoison arguments return zero and preserve
any applied poison. Omitted arguments and explicit null forms request a clear on
an eligible weapon. The script VM rejects an explicitly empty receiver before
evaluating arguments.

### `ApplyWeaponPoison` weapon-class gate [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 528`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probe; zero DLL, PDB, or third-party source consulted), `w6d6p2_32_weapon_poison_classes_settled` (`tools/capture/nvse/catalogs/wave6d6_apply_weapon_poison_class.json`)]: `ApplyWeaponPoison` accepts Melee (`kn`), Unarmed (`bk`), and Thrown melee (`tk`) weapons (`1:001613D0`), rejects ranged guns (`10(0:00000000)`) and unarmed with no weapon (`un=0`), and leaves existing poisons intact on invalid inputs (`rejSt`, `rejAm`):

```text
PROBE|w6d6p2_32_weapon_poison_classes_settled|kn(1:001613D0)|rejSt(0:001613D0)|rejAm(0:001613D0)|bk(1:001613D0)|10(0:00000000)|tk(1:001613D0)|un=0
```
