# Victor comes to the player's fights near Goodsprings (VES01VictorGSMyBodyguard)

Issue #8456: a player's report had Goodsprings' Victor dead in WastelandNV cell -13,1 (the
radscorpion ground east of Goodsprings), a few hundred units from the player, with the
Dialogue package `VES01VictorGSTalkToPCPackage` as his package and VMQ01 at stage 10. This
note says what the data has him do there, what NVForever does with it, and what only the
original can answer. No engine rule changed: nothing NVForever does here was found to go
against the data.

The records are named by FormID and EditorID; what they hold is described, not copied
(CONTRIBUTING.md rule 8, #6538). To see a value, decode the record named. All of §1-§3 is
[observed: FalloutNV.esm, `fnvtool esm decode`, `fnvtool script decompile`,
`fnvtool dialogue lines`, `fnvtool world refs`], unless tagged otherwise.

## 1. The records

- **GSVictorRef** 0x001073E8: a persistent placed creature (ACRE) of base CREA `Victor`
  0x00103DFD, placed in Goodsprings. He is not Essential. His stats, abilities and
  inventory come from the template `VSecuritronMk1TEMPLATE` 0x00158646 (ACBS template
  flags); the template's DATA gives his health and damage. His abilities (SPLO, the same
  on both records) are `SecuritronDT` 0x0012B891, a constant Damage Threshold, and
  `RadImmunity` 0x00060C16 and `PoisonImmunity` 0x0007D4F3, full resistances. AIDT makes
  him aggressive and willing to help friends and allies. He is in `VVictorFaction`
  0x0011CD0D, which has no relations. His own packages (PKID) are
  `VGSVictorCircuitPatrol` 0x0016ADDC (a patrol, on a `VFreeformGoodsprings` variable),
  and `VCG00VictorIdle` 0x001111C5 and `VCG00VictorDefault` 0x0010AAE9 (both a walk back
  to his editor location, on the stage of quest 0x00102037).
- **Quest `VES01VictorGSMyBodyguard`** 0x00154151: runs from the start of the game, with
  quest script SCPT 0x00154150. Its variables (SCVR) are `nVictorAttack`, `nVictorTalk`,
  `nCombatDone`, `nVictorTryTalk` and `nVictorArrived`.
- **Packages the quest's scripts add** (none has conditions; each is flagged to be
  completed, run to, and run at a run rather than a walk, skipping fallout behaviour):
  - `VES01VictorGSPathToPCPackage` 0x00155547: Travel to near the player; its end script
    takes the package off him again.
  - `VES01VictorGSTalkToPCPackage` 0x00154153: Dialogue, a conversation with the player
    begun within the package's activate distance (PKDD); no topic, wait or trigger
    location.
  - `VES01VictorGSGoHomePackage` 0x00154152: Travel to `VES01VictorGSHomeBase`
    0x00154154 in Goodsprings; its end script stops the quest.
- **`VESVictorMyBodyguardFaction`** 0x0017B76B: an ally of PlayerFaction 0x0001B2A4.
- **Markers**: `VES01VictorsRescueRangeCenter` 0x00155545, east of Goodsprings, the centre
  of the area in which the quest script answers a call; `VES01GSVictorPortNorthMarker`
  0x001597FE, on the road north of Goodsprings.
- **The north trigger** REFR 0x00159816 (base ACTI `VES1GSVictorNorthTrigger01`
  0x00159780, script SCPT 0x0015977F), on the road north of Goodsprings near that marker.

## 2. What the scripts do

The quest script's GameMode block (SCPT 0x00154150), as its compiled code reads. One call
in the source of its "else" branch is not in the bytecode, so that branch does nothing,
and its package removals name no package.

1. **Waiting** (none of `nVictorTalk`, `nVictorAttack` and `nVictorArrived` set): the
   script answers when the player is in combat, at or under the health fraction it tests,
   within its distance of `VES01VictorsRescueRangeCenter`, with VCG02 not running and none
   of a list of Goodsprings actors (the townspeople, the Powder Gangers, the tutorial
   geckos, the bighorners and brahmin) alerted or fighting the player. Then:
   - Victor far from the player (past the script's far distance): it moves him to a point
     offset from the player, gives him `VES01VictorGSPathToPCPackage`, adds him to
     `VESVictorMyBodyguardFaction` and sets `nVictorAttack` and `nVictorArrived`.
   - Victor already close (within the script's near distance): the faction and the two
     variables only, no move and no package. Between the two distances nothing happens.
2. **After the fight** (`nVictorAttack` set, `nVictorTalk` not): once the player is out of
   combat, once only (`nVictorTryTalk`), it takes him out of the bodyguard faction and
   gives him `VES01VictorGSTalkToPCPackage`. The part that would take that package back
   when a new fight starts sits inside the same out-of-combat test and the same
   once-only test, so it can only run in the frame the package is added: a fight that
   starts later leaves Victor with the talk package and out of the bodyguard faction.
3. **Talked** (`nVictorTalk` set, `nVictorAttack` not): every time the block runs it
   removes his script package and gives him `VES01VictorGSGoHomePackage`, until that
   package's end script stops the quest.

The north trigger (SCPT 0x0015977F), the first time the player enters it while
`nVictorTalk` is not set: it moves Victor to `VES01GSVictorPortNorthMarker`, makes the
quest script run often, and sets `nVictorAttack`. Step 2 then gives him the talk package
as soon as the player is out of combat.

The conversation: the GREETING INFO 0x00154065 of quest `VES01VictorGSMyBodyguard`, said
by Victor while `nVictorAttack` is set; its begin script takes him out of the faction and
sets `nVictorTalk`. Its choices lead to Goodbye lines; the end script of INFO 0x0015553F
(topic `VES01VictorGSMyBodyguardVictorTopic011`) takes him out of the faction, swaps his
script package for `VES01VictorGSGoHomePackage`, sets `nVictorTalk` and clears
`nVictorAttack` (the topic's other two lines, INFO 0x00155540 and 0x00155541, have end
scripts too; not read here).

Between the end of `VES01VictorGSPathToPCPackage` and step 2, Victor has no script
package: his own package list gives him `VCG00VictorIdle` or `VCG00VictorDefault`, a walk
(not a run) to his editor location in Goodsprings, unless he is in combat.

## 3. The report's place

- The report's player stood inside the quest script's rescue distance of
  `VES01VictorsRescueRangeCenter`.
- `VERGSRadscorpion2REF` 0x00157B43 (`VSpawnTier1RadscorpionSmall30`), the dead small
  radscorpion of the report, is scenery: its script SCPT 0x00159603 kills it when it
  loads. It is no sign of a fight.
- The living ones near the place are placed `VSpawnTier2RadscorpionMed*` and
  `VSpawnTier3GiantRadscorpionMed*` creatures, of `VCrTier2RadscorpionMed` 0x0014F403 and
  `VCrTier3GiantRadscorpionMed` 0x0014F401: both very aggressive, with aggro radii
  (AIDT) of over a thousand units, the giant's the larger. The blows NVForever logs for
  the placed ones are those records' DATA damage. A giant's blow, less the Damage
  Threshold of `SecuritronDT`, takes about a third of Victor's health: three blows kill
  him [hypothesis: by NVForever's damage rule, combat-rules.md; the original's blows on
  Victor were not measured].
- Victor's body lay on the way `VCG00VictorIdle` plans from the player's place to his
  editor location [observed: NVForever's log of that walk, 2026-12-19, passes within a
  few hundred units of it].

So the report is read as [hypothesis: the fight itself is not in the report's log]: the
player, hurt, was in combat within the rescue range; Victor was moved near the player and
ran in; his path package ended and he set off home on foot; the player read as out of
combat at one run of the quest script, which took him out of the bodyguard faction and
gave him the talk package; radscorpions then killed him on his way back to the player.

## 4. NVForever [observed: smoke runs on main 9483c5b068, 2026-12-19]

- The summons (smoke `victor-bodyguard-summon`): at the report's place with the player
  hurt past the script's threshold and a radscorpion set on the player, the quest script
  moves Victor to the point it names beside the player; he runs to within the package's
  radius, helps the player against the radscorpion (his bodyguard faction) and, the path
  package over, walks off towards Goodsprings. Loaded there he reads the Damage Threshold
  of `SecuritronDT` and his template's base health (`GetActorValue`,
  `GetBaseActorValue`; his Poison Resistance read above the ability's alone in a run of
  a branch build one commit from main); out of the loaded area his abilities are not
  active and he reads Damage Threshold 0, as the original's does (aid-items.md §13).
- The warning on the north road (smoke `victor-north-warning`): walking into the trigger
  moves Victor to the marker, he runs up, starts the conversation within the activate
  distance with INFO 0x00154065, and after the Goodbye runs home with
  `VES01VictorGSGoHomePackage`.
- `player.IsInCombat` reads 1 there before anything attacks. With no actor set on the
  player, `VERGSRadscorpion6REF` 0x00157B46 noticed the standing player from about 3,500
  units 15 s after the cell loaded and went to Alert, and the quest script moved Victor
  under a second later, no blow struck (in three runs of a branch build one commit from
  main, `VSpawnTier2RadscorpionMed30` 0x0015981C noticed from under 3,000 units within a
  second). Alert is a combat state, and the player is in combat while such an actor has
  it on its target or alert list [documented: GECK wiki IsInCombat, as cited in
  `fnv_game::awareness::is_in_combat`]. A hurt player is therefore sent Victor on coming
  there, without a fight. Whether the original reads 1 as early is observer check
  8456-victor-bodyguard-summon.
- While the developer console is open the actors' characters stand still but the AI and
  the scripts go on (an actor on a walk is counted as stuck and moved along its path in
  steps of about 160 units a second): a run that reads values with the console aid closes
  it again at once. Seen while reproducing this; not part of the report.

## 5. Open, for the original (observer check 8456-victor-bodyguard-summon)

- How soon `player.IsInCombat` reads 1 at the report's place, and so whether Victor is
  sent before a fight.
- What Victor does between his path package's end and the talk package while the player
  is still fought: walks home (ours) or stays in the fight.
- Whether Victor, given the talk package while radscorpions attack, fights them or keeps
  running at the player, and whether he survives.
