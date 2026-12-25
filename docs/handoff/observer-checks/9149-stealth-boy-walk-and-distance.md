# Is a player who walks with a Stealth Boy on detected, and what does a hostile do after a shot?

Priority: P3
Needs: a save outdoors in daylight with one hostile NPC and nobody else about (one Powder
Ganger, as in the captures of 2026-12-24), a Stealth Boy, a gun, unattended
Spec: #9149, #9881, [actor-behaviour.md](../../spec-notes/actor-behaviour.md) §2.3

Known [observed: the captures of 2026-12-24, one hostile]: running, standing still, sneaking,
a shot past the hostile and a Stealth Boy put on in a fight; no fight began in any of them.
The table: [detection.md](../../design/detection.md) §9. The trials meant as
a walk moved at the running speed.

Ours [design, `Game::fights_cloaked`, `Game::knows_of`]: steps alone start nothing at any
speed; a shot has the hostile search; a hit or a comrade's call has it fight [hypothesis].

In the original, reading GetDetected, GetDetectionValue, IsInCombat, GetCombatTarget and
GetPCDetectionState four times a second, not sneaking, the Stealth Boy put on out of the
hostile's sight:

1. **Walk** (the measured speed is the walk's) sideways at 600, 300 and 150 units, 10 s each.
2. **One shot past it** from 600 units, standing still, 60 s, twice: does it draw its weapon,
   does it walk to where the shot was fired or where it hit, and when does it go back?
3. **One shot that hits it** and does not kill it, from 600 units, standing still, 40 s.

Report for each trial the distance, the first sample with GetDetected 1, the first with
IsInCombat 1 and the values of GetPCDetectionState in between.
