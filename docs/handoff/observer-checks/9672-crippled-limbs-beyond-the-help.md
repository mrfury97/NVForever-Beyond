# Which effects do crippled limbs have beyond what the help message says?

Priority: P2
Needs: any outdoor save; a person at the keyboard and video in first and third person; steps 4
and 5 can run unattended
Spec: #9672, [crippled-limbs.md](../../spec-notes/crippled-limbs.md) §1 to §4

The game's help (MESG `HelpCrippling`) names lower Perception, worse aim, a higher chance to be
staggered, slower running, disarming and no leaps [observed]. NVForever also builds the
following, each a [hypothesis]. Cripple a limb with `player.DamageAV <condition> 200`
(PerceptionCondition, EnduranceCondition, LeftAttackCondition, RightAttackCondition,
LeftMobilityCondition, RightMobilityCondition), and compare with the same run uncrippled:

1. **Arms, the sway.** Aim down the sights of a WeapHuntingRifle and through a scope for 20 s,
   with neither, one and both arms crippled. Does the weapon sway? How far, and does the shot
   follow it?
2. **Torso, the flinch.** An NPC with a 10mm Pistol hits the player 20 times. Does the view jump,
   does a swing or a reload break off, and at how many of the 20 hits?
3. **Head, the aim.** 20 shots at a wall from the hip at 1,000 units, head crippled or not: is
   the spread wider?
4. **Arms, melee damage.** Blows at a spawned target with much Health: a machete (WeapNVMachete)
   with the right, then the left arm crippled; a two-handed weapon and bare fists with one and
   both. The Health lost for each. Ours: 40 % less of the weapon's damage where the arms that
   count are all crippled, 20 % less with one of two.
5. **Legs, power attacks.** Both legs crippled, a power attack while running forward: does the
   forward one play, or the standing one? Does one crippled leg make the player limp in third
   person, or only two?
6. **V.A.T.S.** The chance shown for one part at one distance with neither, one and both arms
   crippled.

Report each step on its own; a partial answer helps.
