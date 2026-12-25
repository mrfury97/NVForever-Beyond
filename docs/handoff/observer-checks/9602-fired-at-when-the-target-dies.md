# What does a fighter do when its target dies while a second, unseen enemy fires at it?

Priority: P2
Needs: a save in an open place, unattended with the console and a sample every game loop
Spec: #9602, [alert.md](../../design/alert.md) §4.1

NVForever since #9602 [design]: the fighter does not go back to Normal. It goes to Lost, searches
where the shooter stood, and fights it once it detects it, also when its records would leave
the shooter alone. Only shots of the last 10 s count. It says no ObserveCombat line while
someone in Combat fights it. Known: in Combat an actor ignores detection events, and it goes
from Combat to Normal only with nothing on its target list and its alert list [documented:
GECK wiki Category:Detection].

In the original, the player out of the way and unseen (`tdetect`), with fighter A, its
target B 500 units in front of it, and gunman C 1,000 units behind it:

1. `A.StartCombat B`, `B.StartCombat A`, `C.StartCombat A`. C should miss: a low Guns skill
   and a worn gun. Once C has fired a few times and A has not turned to it, `B.kill`.
2. The same with an Unaggressive A that is neutral to C.
3. The same with C made to stop firing (`C.StopCombat`) 5 s before B dies.

Sample `A.IsInCombat`, `A.GetCombatTarget`, `A.GetDetected C`, `A.GetCurrentAIProcedure`,
`A.IsWeaponOut` and A's heading, and note every line A says.

Report: whether A ever reads IsInCombat 0 or puts its weapon away in 1 and 2, how long after
B's death it turns to C, whether a shot that misses is enough or only a hit turns it, and
whether it ever says an ObserveCombat line with C still firing.
