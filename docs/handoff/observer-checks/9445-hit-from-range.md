# Does a hostile hit from range know at once who shot it, and where from?

Priority: P1
Needs: the original with the console; the save of check 9445-gunfire-at-range (an unaware
hostile NPC, outdoors and indoors); a silenced weapon and a Normal-level one; a person at
the keyboard; screenshots or video of the NPC's reaction
Spec: #9445, [detection.md](../../design/detection.md) §6, [alert.md](../../design/alert.md)
(the detection states)

Ours: a hit from a hostile puts an alarm (`Cause::Hurt`) on the victim's list about the
shooter, at the spot it is given [documented: `crates/fnv-game/src/awareness.rs`
`Game::hurt_by`]. That makes the victim **Alert** (it searches). It does not make it
detect the shooter or start Combat. It fights only once its own detection value reaches
Detected. So a player who keeps out of its sight can keep shooting a victim that only
searches. Whether the original gives the shooter away
on a hit, and how far, is a [hypothesis].

**In the original**: sneak, with the NPC unaware, at 1000, 2000 and 3000 units, outdoors
and indoors. Shoot it once (a body hit, not a kill), first with the silenced weapon, then
from a fresh load with the Normal one. Right after the hit, and each second for 10 s,
read `<npc>.GetDetected player`, `<npc>.IsInCombat`, `<npc>.GetCombatTarget` and the sneak
word. Watch where it goes: straight at the player, to the place the shot came from, or
looking about where it stands. Report whether it shoots back, and after how long. Then
repeat with the player behind cover after the shot (out of its line of sight).

**In NVForever**: the same steps. The log's awareness lines name the cause (`was hurt`)
and the state; the detection lines give the value after the hit.
