# Spec notes: the actors' minor fields (ESM audit low-impact list, "Actors")

From the low-impact list of docs/handoff/esm-gap-audit-2026-10-21.md, "Actors". Field
names [documented: xEdit wbDefinitionsFNV.pas NPC_, CREA, RACE, HAIR, FACT, BPTD, LVLI;
`schemas/fnv/gameplay.json`]. Counts are FalloutNV.esm's [observed 2026-10-23, private
survey, not committed].

## 1. ACBS flags (built)

Read from the actor's Model/Animation source (template flag "Model/Animation")
(`fnv_game::data::GameData::minor_flags`, `fnv_game::Game::runtime_minor_flags` with the
session's SetActorBaseFlags overrides; head tracking, pushing and dismemberment all read
the latter). Not Pushable and No Rotating To Head-track are on the Animation tab, No Head
and No Left/Right Arm on the creatures' Model List tab, and each template checkbox
supplies its own tabs, "Use Model/Animation" the Animation and Model List ones
[documented: GECK wiki Category:NPC and Category:Creatures, Template Data, "Each
checkbox corresponds to a tab"; Animation Tab; Model List Tab; as cited in issue #7380,
the pages were not re-read from this machine]. Until #7380 they were read from the Base
Data source, a misreading: Base Data's configuration flags are the Base Data tab's.

- **Not Pushable** (bit 27, NPC_ and CREA [documented: GECK wiki ActorHasBaseFlag flag
  table]): 25 creatures, 26 placed; no NPC. The player and walking actors do not push it
  aside (`nvf_play::hitvol`, `blocking`). (Before 2026-10-24 the schema named this bit
  "Not Pushable / Allow Pickpocket" after xEdit; the later CREA bits are in
  actor-flags.md §3.)
- **No Rotating To Head-track** (bit 30, NPC_ and CREA [documented: ActorHasBaseFlag]):
  1 NPC, 4 creatures in FalloutNV.esm (the three tumbleweeds and CG02Andy) [observed:
  raw read, 2026-10-24; the earlier count of 6 read CREA bit 29, Is Ghost]. The head does not turn to look at things, as with a package's
  HeadTracking Off; a forced look (a conversation, a script's Look) still turns it
  [hypothesis] (nvforever `head_look.rs`).
- **No Head, No Right Arm, No Left Arm** (CREA bits 15–17): 48 creatures each, 38 placed.
  Such a part is never cut off or blown off (`nvf_play::dismember`) [hypothesis: the
  creature has no such limb to lose].

## 2. CREA CNAM Impact Dataset (built)

793 creatures name one: `BiteDataSet` 172, `FeralGhoulImpactDataSet` 97,
`SuperMutantHandImpactDataSet` 84, `GeckoClawAttack` 64, `NPCHandtoHandDataSet` 58,
`ClawDataSet` 57 … [observed]: the impacts of the creature's own attacks, a weapon's INAM
for a creature that has none [hypothesis]. A creature's own blow (no weapon) now shows the
impact of that set for the struck actor's material; before, it showed the player's fists'
(`nvf_play::combat`, `fnv_combat::fx::FxForms::creature_impact_set`).

## 3. Nothing to build: no master record uses the field

- RACE DATA skill boosts: every race's seven boosts are 0 or unused.
- HAIR "Fixed": no hair sets it (67 hairs).
- LVLI COED owner: 1,926 entries, none with an owner.
- CREA "No Shadow": 3 creatures, none placed.
- AIDT mood and ACBS "Autocalc Service": built before (GetAV Mood; services.rs).

## 4. Not built, and why

- **CREA Swims / Walks / No Combat in Water** (190, 1,526, 3): keeping creatures out of
  water needs pathing that knows water; every character may swim (swimming.rs).
- **CREA Tilt Front/Back, Left/Right**: nothing aligns creatures to the slope yet.
- **CREA WNAM foot weight, LNAM melee list; NPC_ NAM7 weight; RACE weights and FaceGen
  clamps**: no system uses them (footstep loudness is the sound's, there is no body
  morphing, the character creator keeps its own slider limits).
- **NPC_ KFFZ** (extra animation files): the NPC clip sets are found by folder; adding a
  record's own list is animation work (animation.md).
- **RACE XNAM relations**: race relations are not modelled (faction relations are).
- **FACT ranks and titles, Hidden, Allow Sell**: no Pip-Boy faction page; no stolen-goods
  barter rule.
- **BPTD IK flags** other than "IK Data - Headtracking": no IK system but head tracking,
  which reads that flag, the IK start node and Tracking Max Angle (`head_look.rs`). BPTD To
  Hit Chance is read since 2026-10-23: VATS mode's chance per mark starts from it
  (`fnv-combat` vats.rs, vats-mode.md §17).

### `SetLevel` PC-relative thousandths multiplier (`w6d7_11`, `w6d7p2_11b`)
- **Thousandths scaling with `levelToPCFlag != 0`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probes `w6d7_11_setlevel_npc_bounds_and_faction_rank_edges` and `w6d7p2_11b_setlevel_pct_and_faction_rank_diff` in `tools/capture/nvse/catalogs/wave6d7_setlevel_pc_mult.json`]: with the player at level `10`, `SetLevel mult 1 min max` computes `round(pc_level * mult / 1000)` clamped to `[min, max]` (`PROBE|w6d7p2_11b_setlevel_pct_and_faction_rank_diff|pc10(500=5,1000=10,2000=20,min15=15,max12=12)|diff(out=0,in=0,rev=0)`).
