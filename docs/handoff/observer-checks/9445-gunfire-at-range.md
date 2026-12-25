# How many shots does a sneaking player fire at range before an unaware hostile detects them?

Priority: P1
Needs: the original with the console; a save with a hostile NPC that has not yet noticed the
player (outdoors, and a long interior where 2000 units fit in a straight line); a
Normal-level and a Loud-level weapon (the WEAP's sound level, read with `fnvtool`); a
person at the keyboard; the console's output written down or screenshots
Spec: #9445, [detection.md](../../design/detection.md) §2 (the formula) and §8 (the
records' sound levels)

The owner found that enemies take far longer than expected to find a player shooting at
them from about 30 m (about 2100 units [hypothesis: 1 unit ≈ 1.43 cm]) [observed: the owner,
play session 2026-12-21]. Ours: every term but the target's skill fades with distance as
`((r - d) / r) ^ fSneakDistanceAttenuationExponent`. `r` is `fSneakMaxDistance` (2500
when the load order does not set it), × `fSneakExteriorDistanceMult` (2) outdoors
[documented: `crates/fnv-game/src/detection.rs` `Settings::attenuation`]. So at 2100 units
a shot keeps about 2.6 % of its sound indoors and about 34 % outdoors. A shot is heard at
the weapon's sound level (`iSoundLevelLoud` / `Normal` / `Silent`) [documented:
`engine/nvforever/src/detection.rs` `hear_shot`]. Whether the original falls off as
steeply is a [hypothesis].

**In the original**: sneak, with the NPC facing away and unaware (`GetDetected player` 0).
At 1000, 2000 and 3000 units (`GetDistance player` on the NPC), outdoors and then indoors:
fire single shots that miss it, landing about 200 units from it, one shot every 2 s.
After each shot read `<npc>.GetDetected player`, `<npc>.GetDetectionLevel player` if it is
there, the sneak word on the HUD, and `<npc>.IsInCombat` / `GetCombatTarget`. Report the
shot count and time until the word turns to CAUTION and to DANGER, and until the NPC is in
combat with the player. Do this once with the Normal weapon and once with the Loud one.
Keep the NPC unhurt here: a hit is check 9445-hit-from-range.

**In NVForever**: the same save spot and steps. The log shows each change as
`detected → noticed (value …: sound …, visual …, skills … against …; <d> units, …)` and
the awareness changes (`Normal → Alert`, `→ Combat`). Compare shot for shot.
