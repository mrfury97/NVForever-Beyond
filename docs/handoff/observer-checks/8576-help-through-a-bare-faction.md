# Does an actor take up the fight of another whose only faction in common with it names no reactions?

Priority: P2
Needs: the Honest Hearts add-on for the case itself; any save for the plain case; the
console.
Spec: #8576; `Game::kin_takes_no_side`; [combat-ai.md](../../design/combat-ai.md) §12.4;
[factions.md](../../spec-notes/factions.md) §9.

What NVForever does now [hypothesis, #8576]: an actor does not come to the help of
another when the only faction they share names no reactions (no XNAM). Before #8576 it
did: in the Three Marys ravine a Sorrow sharing only NVDLC02TribalsFaction with the White
Legs guards joined their fight with the player, which set NVDLC02MQ06's stage 10 (Chaos in
Zion) and kept the finale from starting.

## Steps in the original

1. Honest Hearts, Joshua's path (`SetStage NVDLC02MQ04 10` after the add-on's start),
   then on foot through the Three Marys ravine to the pool. The Sorrow that kills a White
   Leg captive by the third massacre trigger (NVDLC02DeadHorse3M05, 0x0100A36D) is in
   NVDLC02TribalsFaction only, as are the White Legs guards beyond it (with their own
   factions).
2. When a guard starts fighting the player in its sight: does `GetCombatTarget` of
   0x0100A36D become the player, and does `GetStage NVDLC02MQ06` stay 0? (Ours before
   #8576: yes to the first, and the stage went to 10; now no, and it stays 0.)
3. The plain case, anywhere: two NPCs placed with one faction in common that has no XNAM
   (GeneralIdleFaction), one of them also in a faction hostile to the player, the other
   set to Helps Friends and Allies. The first attacks the player in the second's sight:
   does the second join?

## Answer, the plain case (step 3), 2026-12-20 (capture job o47c_bare_faction_help_8576) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the 10 official masters, save
nvftest, out in the open west of Goodsprings (`cow WastelandNV -20 2`). Each case placed two
copies of `VMS49Vagrant` (NPC_ 0x0014E83C, which lists no faction) beside the player in god
mode. The helper was set to Assistance 2 (Helps Friends and Allies), Aggression 1,
Confidence 4; the attacker to Aggression 1, Confidence 4. Then `StartCombat player` on the
attacker, and both read for 20 s (`IsInCombat`, `GetCombatTarget`, `GetLOS`).

| Faction both were added to (`AddToFaction … 0`) | Helper in the attacker's sight | Helper joined the fight |
|---|---|---|
| none | no (never in line of sight) | no, 20 s |
| `GeneralIdleFaction` (0x000711A6, no XNAM at all) | yes at 0-1 s, 43-76 units apart | **no**, 20 s |
| `GoodspringsFaction` (0x00104C6E, XNAM to itself: Ally) | yes at 1 s | **yes**, from 2 s on, target the player |

- **A faction in common that names no reactions does not make the other help**; one whose
  own XNAM says Ally does. NVForever's rule since #8576 (no help through such a faction)
  matches.
- The control without any faction had no line of sight, so it shows less. The idle case is
  the one that answers.
- Steps 1-2 (Honest Hearts' ravine itself) not run.
