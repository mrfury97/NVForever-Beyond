# Spec notes: actor values

What the 77 actor values of an NPC, a creature and the player start at, and how scripts
change them. Code: `crates/fnv-game/src/actor_values.rs` (the base values) and
`crates/fnv-game/src/functions/actor.rs` (the pools and the script functions). Tool:
`fnvtool actor values` (§7).

Sources, and what each tag means here:

- **[documented]**: the owner's GECK wiki export (pages ActorValue, Derived Skill
  Settings, Stats Tab - NPC, Stats Tab - Creatures, Class, Settings, Critical Hit Chance
  Formula, Weapon Damage Formula, Confidence, Movement Settings and the actor value
  function pages) or xEdit's record definitions (through `schemas/fnv`).
- **[observed]**: counted in the owner's FalloutNV.esm with `fnvtool actor values
  --survey` (§7), or captured in game where a capture is named.
- **[hypothesis]**: our reading, to be settled by a capture (§8).

The wiki's "Stats List" and "Actor Value Codes" pages and the pages of the single
`fAVD…` settings are not in the export, and the live wiki turns automated readers away.
What they would settle is listed in §8.

## 1. The model

An actor value is a base value and three pools added to it [documented: ActorValue]:

| Part | What changes it | What reads it |
|---|---|---|
| Base | the record or a formula (§2 to §5); `SetActorValue` puts a number in its place | `GetBaseActorValue` |
| Permanent modifier | `ModActorValue`; `ForceActorValue` moves it so the current value is the number asked for; skill books; for the player, abilities without conditions | `GetPermanentActorValue` = base + this |
| Temporary modifier | active effects and worn enchantments ("Value Modifier" effects with Recover) | `GetActorValue` (aid-items.md §3) |
| Damage | `DamageActorValue`, `RestoreActorValue` (never past zero); combat's health and limb damage; effects without Recover | `GetActorValue` = base + both modifiers − damage (or + damage for growing meters below) |

- **Growing actor values** (`RadiationRads` 54, `Dehydration` 73, `Hunger` 74,
  `SleepDeprivation` 75; issue #4375): `DamageActorValue`, `RestoreActorValue`, Hardcore
  need ticks, ambient radiation ticks, aid deltas, and `.fos` AV3 growing meters all
  route through the damage pool (`av_damage`, clamped at `>= 0`) rather than shifting the
  base, and actor-value readers add `+ damage` so `GetBaseActorValue` remains `0` while
  natural rads/needs accumulate [observed: vanilla `.fos` AV3 stores natural growing
  rads/needs meters in the damage pool, save-files.md; hypothesis: unclamped
  `GetAVDamage` sign and mixed `SetAV` + `DamageAV` interactions on growing meters].
  `Game::restore` preserves `actor_values` base overrides untouched (for `SetActorValue`
  and `.fos` AV2 imports), while `RestoreActorValue` and negative aid/need deltas drain
  `av_damage` first and only reduce a non-zero `base` toward `0` once `av_damage` is
  empty so older pre-fix saves still drain cleanly [design].
- `DamageActorValue` on Health at 0 or less kills, or knocks out an essential actor
  [hypothesis: unconscious.md §2.2].
- NVForever keeps the base override, the permanent modifier, the temporary modifier and
  the damage. Active effects (aid items, spells cast or added) feed the temporary pool and
  the damage as aid-items.md §3 says; worn enchantments do not yet (the Pip-Boy adds them
  itself), and the abilities in an actor's SPLO list are not applied.
- `SetActorValue` replaces the base only: a modifier and damage stay on top of the new
  number [documented: ActorValue, "the game uses this base value as a starting point …
  it then adds three pools"].
- `ResetHealth` clears the damage of Health and of the seven limb conditions
  [documented: ResetHealth, "restores the actor's health and cures crippling damage"].
- The game calculates with a value kept inside its range: S.P.E.C.I.A.L. 1 to 10, skills
  0 to 100; the stored value may lie outside [documented: GetThresholdedActorValue;
  ModActorValue, "can exceed the maximum cap"]. The formulas below read their inputs
  that way (`actor_values::capped`).
- The formulas read the *current* value of the attribute or skill they use, so damage
  to Charisma lowers Barter while it lasts [hypothesis; the wiki does not say which
  value feeds them]. Health's maximum is an exception: player and hand-set NPC Health
  use permanent Endurance. Auto-calculated NPC Health uses the Stats supplier's
  unmodified Endurance [observed: [NPC natural Health](npc-natural-health.md), #8400].
- `SetActorValue` on a player skill sets the part beside the attributes' formula: the
  value and the base read the number given plus the formula's result. From the console
  and from a script alike; set twice it stays (no compounding); `SetAV 0` leaves the
  formula's part; a `ModAV` stays on top [observed: o26_setav, 2026-11-06, save
  `nvfdoc`, level 1, every skill 17 from the attributes: `player.setav repair 35` read
  52 (GetBaseAV 52), Guns 50 read 67, Science 0 read 17, Barter ModAV +10 then SetAV 35
  read 62 with base 52; gaps6 saw the same, Guns 17 to 67 after SetActorValue 50; issue
  #1575]. This matches the wiki's remark that the player's skill points sit in a SetAV
  override added to the derived base. The points spent go: on `nvfLanius` (level 50,
  Intelligence read 20 and counted as 10, 27 from the attributes) Repair 127 read 62
  after SetAV 35 and Science 127 read 27 after SetAV 0; Guns 142 read 92 after SetAV
  50, 15 more than the rest [observed: o26_setav, 2026-11-06]. Here the 15 is taken
  for Guns' tag bonus (fAVDTagSkillBonus), which stays: SetActorValue sets the number
  plus the formula plus the tag bonus (`functions::actor::set_actor_value`)
  [hypothesis: the save's tagged skills were not read].
- Not modelled: `UnsetAV` and `UnforceAV`.

Where the numbers live: the permanent value of S.P.E.C.I.A.L. is in the Layer 4 world
(`World::actor_value`), because the carry weight rule and the menus read and write it
there; `functions::actor` subtracts the permanent modifier to get the base. Everything
else, and the attributes of creatures (the world holds none for them), is in
`Game::extra` (`actor_values`, `av_permanent`, `av_damage`).

## 2. S.P.E.C.I.A.L. (codes 5 to 11)

- NPC_ DATA and CREA DATA "Attributes", seven bytes in the order Strength, Perception,
  Endurance, Charisma, Intelligence, Agility, Luck [documented: xEdit].
- All 3,816 NPC_ and all 1,578 CREA records of FalloutNV.esm have them [observed].
- An actor whose ACBS template flag "Stats" is set takes them (and the rest of §3 and
  §4) from its template when the template is an NPC_ or CREA [documented: xEdit flag
  name]. A template that is a leveled list is not followed: the actor's own record is
  read [hypothesis; such records hold placeholder values].
- Auto-calculated NPCs keep the attributes their record stores. 2,124 of the 2,283 have
  exactly their class's attributes (CLAS ATTR) and 159 do not [observed]. How the GECK
  auto-calculates them from class and level [documented: Stats Tab - NPC, in words only]
  is not needed while the stored bytes are used.

## 3. Skills (codes 32 to 45)

### 3.1 The formula

`fAVDSkill<Name>Base` + attribute × `fAVDSkillPrimaryBonusMult` + ⌈Luck ×
`fAVDSkillLuckBonusMult`⌉, with defaults 2, 2 and 0.5 [documented: Derived Skill
Settings]. A tagged skill gains `fAVDTagSkillBonus` (15) [documented].

- The masters set the fourteen `…Base` settings (all 2.0) and `fAVDTagSkillBonus`
  (15); they set neither multiplier, so the defaults apply [observed]. Guns reads
  `fAVDSkillSmallGunsBase` (its Fallout 3 name; there is no `fAVDSkillGunsBase`) and
  Survival reads `fAVDSkillSurvivalBase` [observed: the masters' settings].
- Which attribute each skill uses is not in the export. It is read off the data: for
  every auto-calculated NPC whose class does not tag the skill, the formula is tried
  with each of the seven attributes against the stored skill value [observed]:

| Skill | NPCs | Attribute that fits | Share it fits | Next best |
|---|---|---|---|---|
| Barter | 1,923 | Charisma | 100 % | Intelligence 72 % |
| Energy Weapons | 1,945 | Perception | 98.7 % | Luck 50 % |
| Explosives | 1,582 | Perception | 99.1 % | Luck 49 % |
| Lockpick | 2,234 | Perception | 100 % | Luck 52 % |
| Medicine | 2,190 | Intelligence | 100 % | Charisma 72 % |
| Melee Weapons | 854 | Strength | 100 % | Luck 64 % |
| Repair | 2,133 | Intelligence | 100 % | Charisma 72 % |
| Science | 2,063 | Intelligence | 100 % | Charisma 70 % |
| Guns | 367 | Agility | 100 % | Perception 39 % |
| Sneak | 1,946 | Agility | 100 % | Strength 42 % |
| Speech | 2,070 | Charisma | 100 % | Intelligence 69 % |
| Unarmed | 1,439 | Endurance | 97.3 % | Strength 44 % |
| Big Guns | 2,240 | Endurance | 40.8 % | Agility 10 % |
| Survival | 2,239 | Intelligence | 85.6 % | Charisma 61 % |

- Twelve skills are settled by that table. Big Guns (unused in New Vegas) and Survival
  are not: no attribute fits all their stored values. The code uses Endurance for both
  [hypothesis for Big Guns: its best fit]. For the player, Survival follows Endurance
  [observed: the tag-skill screenshot, Endurance 7 and Intelligence 5, Survival tagged
  at 35 = 2 + 14 + 4 + 15, chargen.md §2; and probe `w6d7_03`, Wave 6D-7 below, where Survival rises
  with Endurance], although the NPCs' stored Survival values fit Intelligence more often
  (85.6 % against 25.6 %). Only the player and creatures are affected (§3.2).

### 3.2 NPCs

- NPC_ DNAM holds fourteen "Skill Values" and fourteen "Skill Offsets", one byte each,
  Barter to Unarmed in actor value order [documented: xEdit]. Every NPC_ has it
  [observed].
- The skill's base is **value + offset** [hypothesis]. What supports it:
  - The wiki says a skill's base "includes any GECK entered offsets" and that
    `GetActorValueInfo` shows "the amount from the actor base (i.e. the amount
    autocalced or entered into the GECK)" [documented].
  - For auto-calculated NPCs the stored value of an untagged skill is the formula's
    result (§3.1), and a tagged skill holds more (Sunny Smiles, level 2: Guns 35 where
    the formula gives 16 and the tag bonus 15) [observed], so the value is what the
    GECK calculated and showed.
  - Offsets appear on 284 NPCs, none of them auto-calculated, 1,550 skill entries in
    all. Value + offset stays at or under 100 in all but 17 of them, and no value
    alone exceeds 100 [observed]. Some sums land on exactly 100 (a stored 77 with an
    offset of 23), which reads as a designer topping a skill up.
- NPCs whose level follows the player's ("PC Level Mult", 268 NPCs, all
  auto-calculated [observed]) would have their tagged skills recalculated for the
  level in the original; here they keep the stored value [hypothesis: open].

### 3.3 Creatures

- CREA DATA "Combat Skill" is the creature's Guns, Big Guns, Energy Weapons, Explosives
  and Melee Weapons [documented: Stats Tab - Creatures, "used for the matching skill"
  of a creature with a weapon], and its Unarmed as well: `CrRadroach` (Combat Skill 25,
  Stealth Skill 0) reads Guns, Melee Weapons and Unarmed 25 [hypothesis: reported in #4365 from probes no catalog in the repository holds yet; as reported: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy, read-only `PrintToConsole` probes `w6d7_04_npc_and_creature_skills_offsets_and_ai_avs` and `w6d7p2_05b_healrate_all_end_and_melee_dmg_odd_str`; zero DLL, PDB, or third-party source consulted; reported in #4365]:

  ```text
  PROBE|w6d7_04_npc_and_creature_skills_offsets_and_ai_avs|npc(gun=31.0->31.0/31.0,bg=12.0,srv=12.0,ai=1/2/1)|cre(gun=25.0,mel=25.0,una=25.0->25.0/30.0,ai=0/1)
  PROBE|w6d7p2_05b_healrate_all_end_and_melee_dmg_odd_str|hr(5..10=5.0,10.0,10.0,10.0,10.0,10.0)|md(1,3,5,6,7,9,10=2.00,3.00,4.00,4.00,5.00,5.00,5.00)|cre(e=3,l=1,g=25.0,u=25.0,snk=0.0,sci=0.0)
  ```
  The second line's `md(…)` part (2 to 5 for Strength 1 to 10) is not the base value
  of §4 and is not explained here [hypothesis: a value with modifiers]. Asked again
  (o43a, 2026-12-13), the original read 0 to 5, the rounded-down form of §4 [observed].
- "Stealth Skill" is its Sneak [hypothesis from the field name and the radroach's
  reported Sneak 0 above; every creature of FalloutNV.esm has 50, observed]. "Magic Skill" (50 everywhere) is not used.
- The other skills are 0, not the formula: the radroach reads Science 0 [hypothesis:
  the report above; the other non-combat skills alike]. Before #4365 they came from
  the formula and the creature's attributes.

### 3.4 The player

- The formula, plus the tag bonus for the skills in `PlayerState::tag_skills`
  [documented: ActorValue, skills "are derived from a formula"; Derived Skill Settings].
  A new character with every attribute at 5 has 15 in every skill.
- The player record's DNAM (values between 12 and 30) is not read [hypothesis].

## 4. Derived statistics

| Code | Value | Base | Tag |
|---|---|---|---|
| 12 | Action Points | `fAVDActionPointsBase` (65) + `fAVDActionPointsMult` (3) × Agility | names [documented: Settings]; values [observed: masters]; the form [hypothesis] |
| 13 | Carry Weight | `fAVDCarryWeightsBase` (150) + `fAVDCarryWeightMult` (10) × Strength | [observed in game: 200 at Strength 5, 160 at Strength 1, simulation.md §3] |
| 14 | Critical Chance | `fAVDCritLuckBase` (0) + `fAVDCritLuckMult` (1) × Luck | [documented: Critical Hit Chance Formula] |
| 15 | Heal Rate | `fAVDHealRateBase` (0) + `fAVDHealRateEndurance<6..10>Bonus` (0 for END 1–5; 5 for END 6–8; 10 for END 9–10) | values [observed: `FalloutNV.esm` holds `fAVDHealRateEndurance6Bonus` to `…10Bonus` (5, 5, 5, 10, 10)]; `fAVDHealRateBase` [documented: Complete_List_of_GameSettings]; the form [hypothesis] |
| 16 | Health | the maximum health of combat-rules.md §9 | as there |
| 17 | Melee Damage | `fAVDMeleeDamageStrengthMult` (0.5) × (`fAVDMeleeDamageStrengthOffset` (0) + Strength), rounded down | the form [documented: Weapon Damage Formula]; the rounding [observed: o43a, 2026-12-13, #4363: on the player, Strength 1 to 10 read 0, 1, 1, 2, 2, 3, 3, 4, 4, 5 with GetAV and GetPermanentActorValue alike; Strength 6 damaged by 3 read 1, restored 3; settings 0.5 and 0] |
| 56 | Unarmed Damage | `fAVDUnarmedDamageBase` (0.5) + `fAVDUnarmedDamageMult` (0.05) × Unarmed | [documented: Weapon Damage Formula] |
| 19 | Poison Resistance | (Endurance − 1) × 5 | the share of poison damage ignored, derived from Endurance [documented: Stats Tab - NPC]; the figures [hypothesis: no GECK wiki page gives any; observer check 9672-poison-and-rad-resistance; no setting in the masters] |
| 20 | Rad Resistance | (Endurance − 1) × 2 | as Poison Resistance, for radiation; the figures too [hypothesis: the same check] |
| 21 | Speed Multiplier | ACBS "Speed Multiplier" (percent) | [documented: xEdit; Stats Tab pages, "Speed Mult %"] |
| 22 | Fatigue | ACBS "Fatigue" | creatures [documented: Stats Tab - Creatures]; NPCs [hypothesis: the page calls the field unused] |
| 23 | Karma | ACBS "Karma" of the actor's own record | [documented: xEdit; GetBaseKarma] |
| 46 | Inventory Weight | the weight the actor carries | an actor value [documented: GetCalculatedMaxCarryWeight]; that it is the carried weight [hypothesis] |
| 18, 76 | Damage Resistance, Damage Threshold | 0 | worn armour is added by the engine's combat, outside the actor value |
| — | Companion Nerve | a teammate's damage and armour × (1 + 0.05 × the player's Charisma) | [hypothesis: observer check 9672-companion-nerve; the player's Charisma does not change a teammate's DT or DR actor values, observed: `w6d6p2_10`, Wave 6D-6 below]; no setting in the masters [observed]; not an actor value. `Game::companion_nerve`; combat-rules.md §2 says where it applies [hypothesis] |
| — | Reload speed | the reload clips play at (0.5 + 0.1 × Agility) × the Reload Speed perks (Rapid Reload × 1.25) | Agility's part [hypothesis: observer check 9672-agility-weapon-handling-times], Rapid Reload's [observed: its PRKE, entry point 37, Multiply Value 1.25]; no setting in the masters [observed]. `fnv_combat::attack::reload_rate`; combat-rules.md §2 |

Settings not in the load order take the number in brackets: the wiki's default where it
gives one [documented], else the masters' value [observed].

## 5. The rest

- **AI attributes** (0 Aggression, 1 Confidence, 2 Energy, 3 Responsibility, 4 Mood, 57
  Assistance): the AIDT fields; for the enumerated ones the code of the choice
  (Confidence 0 Cowardly to 4 Foolhardy) [documented: xEdit; Confidence for that
  scale; hypothesis: that the actor value is the code]. From the template when the
  ACBS template flag "AI Data" is set.
- **Limb conditions** (25 to 31): 100; combat lowers them (combat-rules.md §9).
- **Everything else** (XP, Paralysis, Invisibility, Chameleon, Night Eye, Turbo, the
  other resistances, Water Breathing, Rad Level, Bloody Mess, Variable01 to 10, Ignore
  Crippled Limbs, Dehydration, Hunger, Sleep Deprivation): 0 until a script sets it.
  Variable01 to 10 have no game function; quests use them as per-actor data
  [documented: ActorValue].
- Something that is no actor has no attributes (reading one is an error) and 0 for the
  rest, 100 for limb conditions.
- **Damage Resistance from abilities** (18): an ability's Damage Resistance counts
  twice, in the base value and again as the effect [observed 2026-11-21, issue #3219,
  the AI observer]. A placed `CrSuperMutantNightkin` (its only source the ability
  NightkinToughness, +15) read GetActorValue 30, GetBaseActorValue 15 and
  GetPermanentActorValue 15 from its third game loop on, and its hits lost 30 %; nine
  nightkin the world places read the same. `WestsideMeanSonofabitch` (PerkToughness,
  +10) read 20 with a base of 10, `MQ08Fawkes` (MQ08FawkesDR, +50) 100 with a base of
  50. Restraining it, turning its AI off, moving it or setting its Health changed
  nothing. An ability's Damage Threshold counts once: the alpha deathclaw
  (AlphaMotherDeathclawDT, +15) read 15 with a base of 0. NVForever: the base value of
  Damage Resistance is what the actor's active abilities give, for everyone but the
  player [hypothesis: the player, an actor with two such abilities and the other
  resistances were not measured].

## 6. Who reads the values

- Scripts and conditions (`GetActorValue` and its family, dialogue's skill checks).
- The player's attacks (`engine/nvf-play/src/combat.rs`): the weapon's skill, Strength,
  Luck and Unarmed, and whatever Melee Damage, Unarmed Damage and Critical Chance hold
  above their formulas. Before this, the skill was a guess from the attribute.
- Hits on an actor: its Agility for knockdown and knockback (creatures now have one),
  and its own Damage Threshold and Damage Resistance on top of its armour.
- Not yet: NPC attacks, Action Points, poison and
  radiation.

## 7. Tool

```
fnvtool actor values --schema schemas/fnv <Data> FalloutNV.esm \
    --actor player --actor SunnyRef --actor DocMitchellREF --survey
```

- `--actor`: `player`, a placed actor, or an actor base (its first placed reference).
  Prints the 77 base values in a game where nothing has happened (`fnv.actor.values/1`).
- `--survey`: the counts of §2 and §3 (the fit table of §3.1, the offsets of §3.2, the
  creature skills of §3.3) and the settings of §4 as the load order has them (`null`
  where it has none).

Checked with it on 2026-10-10 (FalloutNV.esm): Sunny Smiles has Guns, Melee Weapons and
Sneak 35 and Health 100 (90 since the NPC Health form was corrected to the original's,
2026-10-19, combat-rules.md §9); Doc Mitchell has Medicine and Science 33 and Energy Weapons 50
(a stored 16 and an offset of 34); the player has 15 in every skill, 80 Action Points
and 200 Carry Weight.

## 8. To capture

The job `tools/capture/jobs/av_actor_values.steps.json` (written by
`make_actor_value_jobs.py`; unattended, save `nvfdoc`, under a minute) reads the level
and `GetActorValue` and `GetBaseActorValue` of all 77 codes on the player, Sunny Smiles,
Doc Mitchell, Easy Pete, Chet, Ringo, Cheyenne and Victor, then changes three values on
the player. It has not been run yet. Compared with `fnvtool actor values` for the same
actors, it answers:

1. NPC skills: stored value + offset, or the formula + offset (§3.2). Easy Pete tells
   them apart: his stored Big Guns is 5 where the formula gives 12, and his Explosives
   is a stored 14 with an offset of 36.
2. Survival's and Big Guns' attribute on the player (every attribute at 5 will not
   show it; a later job on a character with uneven attributes will); a creature's
   skills with and without a field, on Cheyenne and Victor (§3.1, §3.3).
3. Action Points, Poison and Rad Resistance, Heal Rate, Fatigue of the player and of
   NPCs (§4).
4. Whether the AI attributes read as the enumeration codes (§5).
5. Whether the formulas follow a damaged attribute (§1): Charisma damaged by 2, then
   Barter and Speech.
6. The pools: Barter after `ModActorValue 5` (current, base, permanent), and Carry
   Weight after Strength is modified.
7. `SetActorValue` on a player skill: answered (§1, o26_setav): added to the formula.

Not covered: an NPC whose level follows the player's (§3.2), and the template rule for
actors whose template is a leveled list (§2).

## Player attribute source changes (#2271)

The source handler in `functions/player_source.rs` runs `ModPCAttribute Strength 1`
through the existing attribute base writer, retaining modifiers, damage, event
delivery and carry synchronization. The SPECIAL-only contract and the distinction
between portable source behavior and unmeasured native behavior are recorded in
[player source commands](player-source-commands.md). Portable controls passed for c4
in hosted composite `23388a32d`; revision-specific results are recorded in PR #2772.
No additional original-game observation is claimed.

### `DamageActorValue` and `RestoreActorValue` sign handling (`w6d7_01`)
- **Absolute magnitude on negative arguments** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probe `w6d7_01_av_four_pools_set_mod_force_dmg_rest` in `tools/capture/nvse/catalogs/wave6d7_damage_restore_abs.json`]: on both `Strength` and `Health`, negative `DamageAV` still applies damage (`dmgNeg1(4.0)` from `5.0`, `hp dNeg10=-5.0` from `5.0`) and negative `RestoreAV` still restores damage (`restNeg2(6.0)` from `4.0`, `hp rNeg5=0.0` from `-5.0`) (`PROBE|w6d7_01_av_four_pools_set_mod_force_dmg_rest|init(6.0,6.0,6.0)|set6mod2(6.0,8.0,8.0)|dmg3(p=8.0,c=5.0)|dmgNeg1(4.0)|restNeg2(6.0)|rest5(8.0)|force4(6.0,4.0,4.0)|hp(d20=5.0,dNeg10=-5.0,rNeg5=0.0)`).

### Wave 6D-6 armor DT condition scaling, helmet stacking, and Nerve [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184` + `JohnnyGuitarNVSE 528`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted; `tools/capture/nvse/catalogs/wave6d6_promote_observed.json`), `w6d6p2_10_armor_rating_condition_and_nerve`]: Combat Armor DT scales by condition (`20.00 -> 15.00` at 25%), helmet DT stacks (`+3 -> 23.00`), and Charisma (`1` vs `10`) does not alter `DamageThreshold` or `DamageResist` AVs directly:

```text
PROBE|w6d6p2_10_armor_rating_condition_and_nerve|cl(dt=20.0,ar=10)|100(ar=0.00,dr=0.00,dt=20.00)|+hlm(ar=0.00,dt=23.00)|25(ar=0.00,dr=0.00,dt=15.00)|nerve(c1=15.00/0.00,c10=15.00/0.00)
```

## Wave 6D-7 Live Observations (2026-11-25)
- **Player skill `SetAV`, tag slots, and governing attributes** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7_03_player_skill_setav_tag_and_governing_attrs`]: `SetAV Barter 30` keeps the derived attribute base (`bar(b0=15.0,t0=0,set30=45.0/45.0,tag=60.0,t1=1,t2=0)`), `SetPlayerTagSkill` ignores out-of-range slot `4` (`gun(t0=0,oob4=0,t2=1)`), and both `BigGuns` and `Survival` are governed by `Endurance` (`bg(15.0,e=19.0,a=15.0,l=16.0)|srv(15.0,e=19.0,a=15.0,l=16.0)`).
- **Runtime `AddSpell` Ability DR vs authored SPLO DR** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7p2_06_ability_dr_settled`]: runtime `AddSpell NightkinToughness` (`+15` DR) on top of `PerkToughness` (`+10` DR) read `0.0/25.0/25.0` on the player and `0.0/0.0/25.0` on a spawned NPC (`pl(tgh=0.0/10.0,+nk=dt0.0,dr0.0/25.0/25.0)|npc(tgh=2.0/10.0,+nk=dt2.0,dr0.0/0.0/25.0)`), unlike authored-SPLO Nightkin double-counting recorded in `#3219`.
- **Carry weight and Hardcore ammo weight** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7_08_carry_weight_temp_str_and_hardcore_ammo_weight`]: `CarryWeight` and `GetCalculatedMaxCarryWeight` follow damaged STR, Buffout temp STR, `ModAV CarryWeight 25`, `StrongBack`, and Hardcore ammo weight (`base(200.0/200.0/200.0,c=200.0)|dmgStr(180.0/180.0)|buf(220.0/220.0)|mod25(225.0/225.0)|sb(250.0/250.0)|iw(pre=37.50/37.50,nh=37.50/37.50,hc=45.05/45.05)`).
- **`GetHealthPercentage` and `GetFatiguePercentage` edge cases** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7_09_health_and_fatigue_percentage_edges`]: `GetHealthPercentage` divides by raw base (`hp(base=1.000,mod100=2.000,dmg50=1.500,frc250=2.500,dead=2.500)`); `GetFatiguePercentage` returns negative when over-damaged and `1.000` when base Fatigue is `0` (`ft(base=1.000,overDmg=-0.300,zero=1.000,dead=1.000)`).
- **`ResetHealth` scope** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7_39_resurrect_living_and_reset_health_scope`]: `ResetHealth` cures `Health`, limb conditions, and `BrainCondition` while leaving `Strength`/`Fatigue`/`ActionPoints` damaged (`rh(hp=100.0,per=100.0,brn=100.0,str=4.0,fat=160.0,ap=-20.0)`), and heals a dead actor while keeping `GetDead == 1` (`liveRes(r0=25.0/0,r1=25.0/0)|deadRh(dead=1,hp=25.0)`).

### `GetArmorRating`: armour condition and the Damage Resistance actor value

With one worn piece set to DR 10 (`SetArmorAR 1000`), `GetArmorRating` reads the same as
`GetAV DamageResist`: 10.00 at full condition, 25.00 after `ModAV DamageResist 15`, and
8.00 at 25 % condition [hypothesis: reported in #4331 from a probe no catalog in the repository holds yet; as reported: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy, read-only `PrintToConsole` probe `w6d6p3_10b_armor_rating_dr1000`; zero DLL, PDB, or third-party source consulted; reported in #4331]:

```text
PROBE|w6d6p3_10b_armor_rating_dr1000|getAR=1000.0|100(ar=10.00,dr=10.00)|+mod15(ar=25.00,dr=25.00)|25(ar=8.00,dr=8.00)
```

NVForever (`functions::fighting::get_armor_rating`): each worn piece's DR times its
condition's share (`Game::armor_condition_mult`; 25 % gives 10 × (1 − 0.25 × 0.8) = 8.0
at the original's armour condition slope [observed: #7272, docs/spec-notes/combat-rules.md
§ item condition], which matches the reported 8.00 with no rounding; the documented
formula without the 0.8 gave 7.5), plus the Damage Resistance actor value, rounded to the
nearest whole number [hypothesis: kept from the earlier 7.5 → 8 reading; the reported
case no longer needs it, and no case the probe printed tells rounding apart]. The combat AI's armour rating
(`Game::armour_rating`) reads the same condition-scaled sum [design]. In the same session
#4363's probe `w6d7_05_derived_stats_damaged_special_and_heal_rate` printed
`md(3.0->d=1.0,m=4.0,t=4.0,rT=16.0)` (Melee Damage, §4): read either as Strength 3
giving 1.0 or as Melee Damage 3.0 becoming 1.0 after Strength is damaged, the line's
other parts using the same `before->after` form. Asked again (o43a, 2026-12-13), Strength
3 reads 1 and Strength 6 damaged by 3 reads 1 too, both the rounded-down base of §4
[observed]; `ModAV MeleeDamage 0.5` at Strength 3 left GetAV at 1, so the rounding may
take in a script's change as well [observed: o43a; hypothesis: the whole value rounded
down, not followed: ours adds the change to the rounded base]. Not yet followed: that
`GetAV DamageResist` itself counts worn armour (the table in §4 still says the armour stays outside the actor value).
