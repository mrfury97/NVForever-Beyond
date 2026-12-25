# Spec notes: which factions an actor is in (templates, leveled lists) and which way a faction reaction points

Clean-room description in plain language. Tags: **[documented]** cites a public source,
**[observed]** was read from the owner's install (FalloutNV.esm only, FNV 1.4.0.525),
**[hypothesis]** needs verification, **[design]** is our choice where the game's rule is
not known. Counts come from `fnvtool actor factions --survey` (fnv.actor.factions/1, §6).
"The wiki" is the owner's local export of the GECK wiki (page names given).

Code: `fnv_game::templates` (template chain, leveled lists), `fnv_game::data`
(`ActorDef::template_factions`, `LeveledActorDef`), `fnv_game::functions`
(`factions_of`, `faction_rank`, `faction_relation`). Related: actor-behaviour.md §3 (what
factions and reactions mean), actors.md §2.1–2.2 (the same template and leveled rules for
the drawn actor), actor-values.md (Stats and AI Data from templates).

## 1. Records

- **Negative ranks in `SetFactionRank`** [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`, `w6d8_27_faction_rank_bounds_mod_remove_samefaction`: `PROBE|w6d8_27_faction_rank_bounds_mod_remove_samefaction|same0=1 samePc=0 non0=-1 modNon=1 rk3=3 rkNeg=-5 inNeg=0 gsAll=0 sameAft=1`; no DLL, PDB, or third-party source consulted]: `SetFactionRank rF1 -5` preserves the negative signed rank (`rkNeg=-5`) when read back with `GetFactionRank` while `GetInFaction` returns `0` (`inNeg=0`).
- **Base-form writes in `SetFactionRank`**: `SetFactionRank` also writes the rank to the actor's base, so later spawns carry it [documented: `schemas/script/notes.json` `SetFactionRank`, "The rank is written to the actor's base object as well as the reference, so later actors spawned from that base already carry the faction and rank."], and unnamed actors sharing a base inherit the membership [documented: `schemas/script/notes.json` `SetFactionRank` bugs, "Because the rank lives on the base object, random unnamed actors or creatures sharing a base all inherit the faction membership."]; NVForever saves it in `FormChanges::base_faction_ranks`, below JIP's `SetBaseFactionRank` [design].

- NPC_ and CREA `SNAM`: one per faction, the faction and a rank [documented: xEdit;
  schema `gameplay.json`].
- ACBS template flags, one bit per group of data the template supplies: 1 Traits,
  2 Stats, 4 Factions, 8 Actor Effect List, 16 AI Data, 32 AI Packages,
  64 Model/Animation, 128 Base Data, 256 Inventory, 512 Script [documented: wiki
  GetActorTemplateFlag, "Use Factions" = 4; xEdit names the same bits]. `TPLT` names the
  template: an NPC_ or LVLN for an NPC, a CREA or LVLC for a creature [documented:
  xEdit].
- LVLN and LVLC: `LVLD` chance none, `LVLF` flags (bit 0 "Calculate from all levels <=
  player's level"), `LVLO` entries (level, an actor base or another list, count)
  [documented: xEdit; schema `gameplay.json`]. 708 such lists [observed].
- FACT `XNAM`: another faction, a disposition modifier and a group combat reaction
  (0 Neutral, 1 Enemy, 2 Ally, 3 Friend) [documented: xEdit; wiki
  GetFactionCombatReaction for the numbers].

## 2. The "Factions" template flag

- With the flag set, the actor's factions and ranks are its template's, not its own
  `SNAM` list [documented: xEdit hides the faction list when the flag is set; wiki
  GetActorTemplateFlag]. The template can have the flag too, so the chain is followed
  until an actor without the flag (or without a usable template) [hypothesis, the same
  reading as for the other groups, actors.md §2.2].
- How common [observed]: 2,044 of 3,816 NPC_ and 811 of 1,578 CREA have the flag. Their
  template is an NPC_ for 1,604, a CREA for 418, an LVLN for 440, an LVLC for 391; 2 have
  the flag and no template (they keep their own list). The chain is 1 step for 2,190
  actors, 2 for 548, 3 to 9 for 115.
- What the flagged actor's own list holds, for the 2,661 actors whose factions do not
  depend on a leveled pick [observed]: the same factions and ranks as the source for
  1,815, nothing for 669, something else for 177 (for example `Raider1MeleeAM`,
  `WastelanderAF`: leftovers the editor kept). So reading the own list, as the runtime
  did before, is wrong for 846 of them.
- Of the 6,385 placed actors of FalloutNV.esm, 3,970 take their factions from a template.
  Against the own list alone: 3,037 had none and now have some, 104 have different ones,
  3,090 are unchanged, 154 have none either way [observed].
- Example [observed]: `1EFiendViolet` (0x000F56FD) has the flag and template
  `1EFiendRangedAAM`, which has `FiendsFactionNV` and no flag. Violet's own list happens
  to be the same.

## 3. Templates that are leveled lists

- A `TPLT` can name a leveled list; the placed actor then stands for one actor the list
  produces, and takes the flagged groups from it. Example [observed]: creature
  0x00156766 `VSpawnTier1CoyoteMed` (placed as 0x00157B36 and 0x00157B37 near
  Goodsprings) has no `SNAM`, flags Traits, Stats, Factions, Actor Effect List, AI Data,
  Model/Animation, Base Data, Inventory, and template LVLC 0x001567B1
  `VEncTier1CoyoteMed`. The list has one entry, `VCrTier1CoyoteMed`, which takes its
  factions from `CrCoyote`: VCrCoyoteFaction, CreatureFaction, AnimalFriendFaction,
  CreatureHitDog.
- What the game picks: by the player's level against the encounter zone, at the time the
  actor is made [documented: wiki Category:Leveled Lists]. The details (zone level,
  the reference's level modifier, when the pick is redone) are not in the export.
- "When using a leveled list as template, make sure you have a creature/NPC of level 1 in
  the list. Otherwise the game will crash" [documented: wiki Category:Leveled Lists].
  Every list used as a template by a flagged actor has an entry at level 1 [observed:
  0 without].
- Does the pick matter for the factions? Of the 860 flagged actors whose chain passes a
  list, every actor the lists can produce has the same factions for 668; for 192 the pick
  decides (for example `LvlRaiderRifle`, `LvlWastelandDog`, `LvlSupermutantAllWithCentaur`)
  [observed].
- No placed actor of FalloutNV.esm has a list as its base; lists are only reached through
  `TPLT` [observed: 0 of 6,385].
- **Rule built [design]:** a list stands for one entry, chosen as for the drawn actor
  (actors.md §2.1): the entries of the highest level at or under 1, all entries at or
  under 1 with "Calculate from all levels"; uniform among them from a random stream
  seeded by the reference's FormID; each list picked once per actor, nested lists
  followed; chance none not applied. This is not the game's roll: it reads the list for
  a level-1 player and ignores encounter zones. It is repeatable, and the actor that
  behaves is the actor that is drawn: for the first list on the way the entry is the one
  `fnv_actor::resolve` draws for 3,003 of 3,003 placed actors [observed]. A deeper list
  could differ when the drawn actor's inventory rolls come before it [hypothesis: not
  seen in the data, not checked beyond the first list].
- A list with nothing to pick, or a template that is no actor and no list: the actor
  keeps its own data [design].
- The same walk now supplies Stats and AI Data (actor values) through lists; before, an
  actor with a list as template showed its own placeholder values. AI Packages
  (`GameData::base_package_list`) still stop at a list: not built.

## 4. Which way a reaction points

- Each faction has its own list of reactions towards other factions, and the two lists
  of a pair are separate [documented: wiki SetEnemy, "makes the BrotherhoodSteelFaction
  Neutral to EnclaveFaction but EnclaveFaction will treat BrotherhoodSteelFaction as an
  Enemy"; "Will add the second argument faction to the first argument faction's reaction
  list if it is absent"]. An entry in faction A's list for B says how A's members treat
  B's members.
- Pairs not listed are Neutral [documented: wiki Category:Factions].
- Who attacks whom [documented: wiki Category:Factions and GetFactionCombatReaction]:
  Enemies "are attacked on sight by Aggressive and Very Aggressive actors"; Neutrals
  "will be attacked by Very Aggressive actors"; Friends and Allies cannot attack each
  other. Aggression codes: 0 Unaggressive, 1 Aggressive, 2 Very Aggressive, 3 Frenzied
  [documented: xEdit].
- Ours bounds the Neutral rule by the aggro radius [hypothesis, #2547; observer checks
  144 and 163]: a Very Aggressive actor whose AI data turns on Aggro Radius Behavior
  (and whose package allows it) attacks a Neutral actor it detects only inside its
  aggro radius; a fight once begun with that target, a hit (a grudge) and an Enemy are
  not bounded, and the player is left to the aggro radius rules (combat-ai.md §13).
  HELIOS One's guard dogs (CrDogNCRAggressive, radius 2,000) no longer go for the
  troopers 2,800 units west of their yard (`crates/fnv-game/src/awareness.rs`
  `neutral_out_of_reach`). Fighting a third party (such as the player) does not lift the
  bound for unrelated Neutral bystanders, and `join_against_dangers`
  (`crates/fnv-game/src/provocation.rs`) respects the same bound so a Neutral bystander
  outside that aggro radius does not turn on the Very Aggressive actor or alarm its own
  faction when the actor fights the player [design, #3459]. Open observer check (#3459):
  whether `CrDogNCRAggressive` attacks the player in the original game at neutral/low
  NCR standing (the records alone say yes via `GeneralHostileToPlayerFaction`).
- The two lists of a pair often differ [observed]: of the 975 entries naming another
  faction, Enemy is answered by Enemy 178 times, by Neutral 5 times and by no entry 81
  times; Ally by Friend 21 times. One-way enemies include `CentaurFaction → PlayerFaction`,
  `MQ01SupermutantsGNR → PlayerFaction`, `BrotherhoodSteelFaction → PlayerFaction`
  (Neutral back) and `PlayerFaction → VRRCInitiationFaction`.
- Runtime: `faction_relation(a, b)` reads the reactions of a's factions towards b's, so
  "is this actor hostile to the player" is `faction_relation(actor, player)`. This agrees
  with the documentation above. For the player it never matters in FalloutNV.esm: no
  placed actor is named an enemy by the player's factions without naming the player's
  factions an enemy itself [observed: 0].
- `GetFactionRelation` for actors in several factions: any Friend or Ally reaction of
  the first actor's factions towards the second's wins over an Enemy pair, since Allies and Friends "cannot
  attack each other under any circumstances" [documented: wiki
  GetFactionCombatReaction]; **Ally (2) outranks Friend (3)** regardless of faction order [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`, `w6d8_26_multifaction_precedence_and_disguise_override` (`PROBE|w6d8_26_multifaction_precedence_and_disguise_override|enAl=2 enFr=3 alFr=2 pcFlag=1 pcEnFr=1 pcEnAl=2 pcEnOnly=1 pcClr=0`) and `w6d8p2_26_multifaction_swap_order` (`PROBE|w6d8p2_26_multifaction_swap_order|frAl=2 frPcEn=3 alPcEn=2 sameAlPcEn=1`); no DLL, PDB, or third-party source consulted]. The data is built
  for this rule [observed, FalloutNV.esm]: FortVulpesInculta is in VCaesarsLegionFaction
  (which names itself an Ally) and in ArmorNCRFactionNVEnemy (which VCaesarsLegionFaction
  names an Enemy), and he lives among the Legion in the original (#2560, owner); he and
  VLegionaryVulpesInculta are in VCrVoidCritterFaction, a faction that names 31
  factions Friend (animals, raiders, Vipers, Jackals, super mutants, nightkin, feral
  ghouls; DogFaction among those naming it Friend back) and does nothing else; 188GeneralFaction (Ally to itself and to
  NCRFactionNV) is shared by the 188 Trading Post's troopers and BattlegearLegionary.
  Under the earlier enemy-first rule (2026-10 to 2026-11-15) the Legion in Caesar's tent
  killed Vulpes on sight. The player's crime enemies still come first (§5).
- The player's faction enemy flags (SetPCEnemyOfFaction, a witnessed crime) make the
  player an enemy of a flagged faction's members unless another of the member's factions
  is the player's ally or friend: a faction disguise (disguises.md §3) [hypothesis, #2611].

## 5. The player, and why a Fiend reads as neutral

- The player's base (0x00000007) has 22 factions of its own and no template flags:
  `PlayerFaction` (0x0001B2A4), `DukovShareFaction`, `RRShareBed` and nineteen
  `MS08NoteOwnerFaction…` [observed]. They were loaded before this change as well.
- `FiendVioletRef` (0x000F570B): `FiendsFactionNV` lists six factions and
  `PlayerFaction` is not one of them; `PlayerFaction` lists 45 and `FiendsFactionNV` is
  not one of them. So the relation is Neutral in both directions, and the value 0 that
  the sleep work logged is what the records say [observed]. Violet's aggression is 2,
  Very Aggressive, and Very Aggressive actors attack Neutrals [documented, §4]. Whoever
  asks "would this actor attack the player" has to use the aggression together with the
  relation: Enemy and aggression ≥ 1, or Neutral and aggression ≥ 2. Frenzied (3) is not
  described in the export [hypothesis: attacks anyone]. `fnv_game::rest::hostile_to_player`
  (the wait and sleep refusal) reads it this way, so Violet counts as hostile.
- This is how most hostile actors are set up. Placed actors by aggression (AI Data
  source) and their factions' reaction towards the player's [observed]:

  | | Enemy | Neutral | Friend | Ally |
  |---|---|---|---|---|
  | NPCs, Unaggressive | 2 | 806 | 12 | 0 |
  | NPCs, Aggressive | 79 | 2,131 | 6 | 0 |
  | NPCs, Very Aggressive | 36 | 314 | 0 | 0 |
  | creatures, Unaggressive | 0 | 749 | 2 | 7 |
  | creatures, Aggressive | 180 | 618 | 0 | 16 |
  | creatures, Very Aggressive | 70 | 1,357 | 0 | 0 |

  The Very Aggressive, Neutral creatures are the dangerous wildlife: cazadores 191, fire
  geckos 127, small radscorpions 88, bark scorpions 84, lakelurks 61, golden geckos 50,
  deathclaws 44 (counted by factions source).
- **Open:** 618 placed creatures are Aggressive and Neutral to the player, among them
  bighorners 80, giant rats 75, coyotes 51 (the Goodsprings example of §3 is one), worker
  ants 33, bloatflies 32, bark scorpions 31, mole rats 16. By the documented rule they
  leave the player alone until attacked. Whether the game does that for each of them is
  not known from a capture [hypothesis: the rule holds; the AIDT aggro radius fields,
  which the export does not describe, may add to it]. A capture of `GetFactionRelation
  player`, `GetAV Aggression` and `IsInCombat` on a coyote and a giant rat while the
  player walks up would settle it. **2026-10-13:** most of them have Aggro Radius
  Behavior with a radius (giant rats 700, coyotes 1,024, bighorners 500–700, ants 512,
  bloatflies 1,000, bark scorpions 400, mole rats 700) [observed]: they now warn and then
  attack a player who comes inside it (combat-ai.md §13.1). **2026-11-06:**
  ones created at run time (PlaceAtMe) attack inside it at once, without warning
  [observed: capture o25_coyote, a spawned CrCoyote against the placed coyote at the
  same spot; #1341].
  **2026-11-01 (o16_air, nvfairport):** two spawned CrCoyote (GetAV Aggression 1) 700
  units from a still player were in combat with it at once and about 1 s in, with no
  10 s of warnings first, and bit it; two at 250 units the same [observed]. Two
  CrDogWild (Aggression 1) at 250 units never detected the player and never attacked
  [observed]. Whether the coyotes' first second held a warning is not readable from the
  fight fields; #1341.

## 6. CLI contract

`fnvtool actor factions --schema <dir> <Data> <plugins…> [--actor <name>]… [--survey]`
prints `fnv.actor.factions/1`.

- `--actor` (`player`, a placed actor, or an actor base: its first placed reference):
  `chain` (each actor on the way with its own factions and flag, each list with its
  entries and the actor picked), `factions_source`, `factions`, `factions_now` (with
  run-time changes; none in the authored game), `aggression`, `aggro_radius` (when its
  AI data turns the behaviour on), `towards_player` and `player_towards_it`.
- `--survey`: `records` (§2, §3), `reactions` (§4), `placed` (§2, §3, §5; with
  `aggro_radius_not_hostile_on_sight`, combat-ai.md §13.1).

Check after changes to templates, leveled actor lists or faction functions:
`fnvtool actor factions --schema schemas/fnv <Data> FalloutNV.esm --survey --actor player --actor FiendVioletRef --actor 00157B36`
and compare with the figures above; explain any change.

## 7. Not built

- The game's own leveled pick (player level, encounter zone, level modifier) and when it
  is redone.
- Applying `XNAM` disposition modifiers to NPC disposition; source modifier queries
  and bounded integer edits are separate (§8). (Assistance: combat-ai.md §10.3; the aggro radius,
  cowards and every template group through leveled lists: combat-ai.md §13, 2026-10-13.)

## 8. Source disposition-modifier queries and integer changes

[documented] [GetFactionReaction](https://geckwiki.com/index.php/GetFactionReaction)
returns the disposition modifier between two factions.
[ModFactionReaction](https://geckwiki.com/index.php/ModFactionReaction) changes the
first faction's reaction towards the second by an amount; its example uses an
integer delta, while the parameter is documented as float.
[SetFactionReaction](https://geckwiki.com/index.php?title=SetFactionReaction) assigns
an integer value. These are distinct from
[GetFactionCombatReaction](https://geckwiki.com/index.php/GetFactionCombatReaction),
which returns neutral/enemy/ally/friend codes.

[hypothesis] GetFactionReaction reports a value set by SetFactionReaction or
ModFactionReaction in place of the record's XNAM modifier, otherwise the winning
record's XNAM modifier, and a pair with no XNAM entry reads zero. The pages above do
not state this precedence or the missing-pair value; neither is observed.

[design] Engine design choice: invalid/non-FACT getter inputs read zero as a source
mapping; native failure/default semantics are open. No new raw record decoder or
native numeric opcode is introduced.

[observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`, `w6d8p2_24_modfactionreaction_float_var`: `PROBE|w6d8p2_24_modfactionreaction_float_var|st=2 r1=16`; no DLL, PDB, or third-party source consulted] `ModFactionReaction` accepts float variable deltas without aborting (`st=2`) and truncates toward zero (starting from `15`, adding `0.5` and `1.9` yields `16`).

[design] Engine design choice: ModFactionReaction truncates finite deltas representable in the existing signed 64-bit modifier storage.
It adds with checked integer arithmetic, refusing invalid factions, nonfinite/
out-of-range deltas or overflow before mutation with an engine error. Zero
adds nothing and creates no override. Nonfinite/out-of-range/overflow guards and
signed 64-bit storage bounds are NVForever's own engineering choices rather than
observed native overflow semantics. Source void calls return the engine's ordinary
zero value; native return semantics are open.

The existing setter remains authoritative for its pair, and existing JSON snapshot
and restore carry the same integer map. Reverse directions remain independent.
This gives compiled source a real numeric predicate for inventory/quest branches;
it does not implement faction-modifier aggregation in GetDisposition or NPC AI.
Combat reactions, SetAlly/SetEnemy, faction relations and actor-specific disposition
overrides retain their existing consumers and behavior. No complete function,
native, installed-mod or NPC disposition acceptance is claimed.

Seven authored library controls exercise compiled modifier queries/changes leading
to a real World inventory branch; setter/zero/negative precedence; ordinary combat
and NPC disposition preservation; explicit-empty receiver and invalid-form stop/no-
mutation; unsupported numeric values and actual storage overflow; real JSON save/
restore and new sessions; and independent modifier/combat fields from a winning
record. The fixture-only baseline and candidate retain identical assertions.
Hosted checkout `9f79eec1` (parents `72b385a5`, `ba9145af`) has the exact
`ba9145af` tree. All seven library controls passed once; full root tests reported
3,470 passed, zero failed and five ignored, and engine tests reported 3,421 passed,
zero failed and three ignored. Both strict Clippy checks and all seven hosted
checks passed ([run](https://github.com/LootJunkieAzza/NVForever/actions/runs/44172574256)).
These results qualify that source tree; the identical-fixture baseline outcomes and
native/installed-mod checks remain **UNRUN**. Ignored checks receive no execution
credit. Earlier failure history remains recorded in PR #2888.

### `HasFriendDisposition` threshold (`w6d7_44`, `w6d7p3_44b`)
- **Threshold is `50`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probes `w6d7_44_appearance_agerace_sexchange_and_disposition` and `w6d7p3_44b_friend_disposition_sweep` in `tools/capture/nvse/catalogs/wave6d7_friend_disposition.json`]: `HasFriendDisposition` returns `0` at dispositions `0..=49` and `1` at `50..=75` (`PROBE|w6d7p3_44b_friend_disposition_sweep|fd(0=0,25=0,34=0,35=0,49=0,50=1,59=1,60=1,64=1,65=1)` and `PROBE|w6d7_44_appearance_agerace_sexchange_and_disposition|race=Asian|ss(1->1->1)|fd(65=1,69=1,70=1,71=1,75=1,d=75)`), replacing the earlier `70` `[hypothesis]`.

## Wave 6D-8 Live Observations (2026-11-25)

- **Asymmetric `SetFactionReaction` & `ModFactionReaction`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8_24_faction_reaction_set_mod_fractional_and_disp`: `PROBE|w6d8_24_faction_reaction_set_mod_fractional_and_disp|r0=0 rev0=0 d0=35 r1=20 rev1=0 d1=35 r2=15 fracSt=0 r3=15`]: `SetFactionReaction A B 20` modifies only `A -> B` (`r1=20`) leaving `B -> A` unchanged (`rev1=0`), and `ModFactionReaction A B -5` updates `20 -> 15`.
- **Asymmetric `SetAlly` / `SetEnemy` flag pairs** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8_25_setally_setenemy_asymmetric_combat_reactions`: `PROBE|w6d8_25_setally_setenemy_asymmetric_combat_reactions|a10=3,2 rel1=3 a01=2,3 e10=0,1 rel3=0 e00=1,1 rel4=1`]: confirms asymmetric friend/ally (`a10=3,2`, `a01=2,3`) and neutral/enemy (`e10=0,1`, `e00=1,1`) directional reactions.
- **Faction array ordering (`GetBaseNthFaction`/`GetBaseFactions`/`GetActiveFactions` vs JIP `GetFactions`) and `GetInFactionList`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probes `w6d8_28_faction_arrays_base_active_and_flst` (`PROBE|w6d8_28_faction_arrays_base_active_and_flst|bNum=3 bn0Mil=0 br0=0 bfSz=3 bf0Mil=0 jf0Mil=1 afSz=4 arSz=4 jf1Sz=4 inL1=1 inL0=0 brSz=3`) and `w6d8p2_28_faction_order_exact_ids` (`PROBE|w6d8p2_28_faction_order_exact_ids|bn=000251D8,00104C6E,0015EC58 bf=000251D8,00104C6E,0015EC58 jf=0015EC58,00104C6E,000251D8 af=000251D8,00104C6E,0015EC58 sab=1 sba=1 asz=-1`)]: confirms `GetBaseNthFaction`/`GetBaseFactions`/`GetActiveFactions` yield reversed `SNAM` order while JIP `GetFactions` yields forward `SNAM` order, and `GetInFactionList` matches membership (`inL1=1 inL0=0`).
- **`SameFaction` after `RemoveFromAllFactions` note** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p4_27b_samefaction_diff_base`: `PROBE|w6d8p4_27b_samefaction_diff_base|s0=1 s1=1 s1r=1 s2=1 s3=1`]: between two distinct Goodsprings NPCs, `SameFaction` still returned `1` after `RemoveFromAllFactions` on both in the probe; recorded for future investigation without altering existing `SameFaction` semantics.

## 9. A faction in common that names no reactions (Honest Hearts' tribals, #8576)

- `NVDLC02TribalsFaction` (FACT 0x0100F675 with FalloutNV.esm and HonestHearts.esm
  loaded) has no XNAM at all, not even to itself [observed: fnvtool esm decode]. 125
  NPC_ records list it: 47 with the White Legs' factions, 37 with
  NVDLC02DeadHorseFaction, 23 with NVDLC02SorrowsFaction, 2 with both of those, 14
  with no faction that names reactions, 2 with other factions
  [observed: a count over the records' own SNAM lists, templates not followed]. The
  tribes are at war by their own factions' XNAMs (NVDLC02WhiteLegsFaction names the
  Dead Horses' and the Sorrows' Enemy, and they it), so the faction is no side: a
  condition asks it for the tribals' floor-sitting idles (furniture.md).
- The factions that are sides name themselves: NVDLC02SorrowsFaction,
  NVDLC02DeadHorseFaction and NVDLC02WhiteLegsFaction each carry an XNAM to
  themselves with group combat reaction Ally [observed]. In the six masters 497 of
  772 factions carry an XNAM and 381 carry one to themselves that says Ally or Friend
  [observed: the same count].
- At the Three Marys the scripted killers of Honest Hearts' "Crush the White Legs" are
  in that faction and no tribe's: NVDLC02Sorrow3M (0x0100F093; AI data from its
  template: Unaggressive, Helps Friends and Allies) and the two NVDLC02DeadHorse…3M
  bases (also NVDLC02NPCWeaponFaction, which names nothing; Aggressive, Helps Nobody)
  [observed]. Their scripts set NVDLC02MQ06 ("Chaos in Zion") to stage 10 in an
  `OnStartCombat player` block [observed: fnvtool script decompile].
- Ours [engineering choice]: a faction in common keeps two actors from fighting each
  other (`Game::kin`). A faction that names no reactions and that two actor records
  list beside factions one of which names the other's Enemy is no side of a fight
  (`GameData::divided_faction`; records that take their factions from a template are
  left to the template's): 15 of the 275 factions without an XNAM in the six masters,
  AnimalFriendFaction, CreatureFaction, CreatureHitDog, GeneralIdleFaction,
  NVDLC01HologramFaction, NVDLC01TrapFaction, NVDLC02TribalsFaction,
  NVDLC03RobotFaction, SmokerFaction, WastelanderFaction and five dialogue factions
  [observed: a count over the records]. Two actors whose factions in common are all
  of that kind, one of them with a faction that names reactions and the other with
  none, do not help each other in a fight (docs/design/combat-ai.md §12.4).
  Before, the Sorrow there took up a White Leg guard's fight against the player
  (`provocation: NVDLC02DeadHorse3M05 … helps MarysFinalGuard01 … against the player`),
  its script set NVDLC02MQ06 10, that stage made both tribes the player's enemies and
  failed the running quests, and the finale trigger (which asks `GetStage NVDLC02MQ06 <
  10`) never faded [observed: a run of 2026-12-18, NVDLC02MQ04 stage 10 set by console
  and the player walked through the ravine's triggers]. What the original does
  between two actors whose only faction in common names no reactions is not
  documented. In the original [observed: capture job o47c_bare_faction_help_8576,
  2026-12-20], a Helps Friends and Allies NPC sharing only GeneralIdleFaction (no XNAM)
  with an attacker did not join it against the player in 20 s, with the attacker in its
  sight; sharing GoodspringsFaction (XNAM to itself, Ally) it joined within 2 s. So help
  comes through a faction's own reactions, not through membership alone; observer check
  [8576-help-through-a-bare-faction](../handoff/observer-checks/8576-help-through-a-bare-faction.md).
