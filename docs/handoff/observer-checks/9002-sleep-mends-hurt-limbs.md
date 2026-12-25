# Does an hour slept outside Hardcore mend a limb that is hurt but not crippled?

Priority: P2
Needs: a normal-mode save with a bed the player may use (Doc Mitchell's house in
Goodsprings); a person at the keyboard; the console; the Pip-Boy's STATS → CND page
Spec: #9002, [crippled-limbs.md](../../spec-notes/crippled-limbs.md) §6

The game's help says sleeping heals crippled limbs outside Hardcore [observed: MESG
`HelpHealingLimbs`, `CGTutorialCripple`]. It says nothing of a limb that is only hurt
(condition under 100, over 0). Ours: the first hour slept outside Hardcore takes away all
the damage of every limb condition, crippled or not, with all Health
(`fnv_game::Game::heal_limbs`) [hypothesis: the hurt ones as the crippled ones]. A
player's report (#9002) had the torso at 88 and the right arm at 96.1 while complaining
that healing did nothing, without a sleep in the log.

In the original, normal mode: `player.damageav EnduranceCondition 12` and
`player.damageav RightAttackCondition 4`, then `player.getav EnduranceCondition` and
`player.getav RightAttackCondition` (88 and 96 expected), and a look at the CND page.
Sleep one hour in a bed, then the same two `getav` and the CND page again. Repeat with
`player.damageav EnduranceCondition 100` (crippled) to see the help's case beside it, and
once more with a 1-hour wait instead of the sleep.

Report the four values after each sleep and wait, and whether the CND page's bars moved.
