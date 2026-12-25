# When do Ghost People throw their Gas Tanks, and how do they dodge?

Priority: P2
Needs: Dead Money installed and a save in the Villa (`NVDLC01EastTownN`, by the Seeker
`ETNGhost09` 0x01010284 and the Trappers 0x01010822 and 0x01010823, or any street with a
Seeker); god mode; unattended for the samples, video for step 3.
Spec: #8449; docs/design/combat-ai.md §17.1 (dodges) and §20 (grenades),
docs/spec-notes/idles.md §14.4, docs/spec-notes/creature-weapon-list.md §3.

What NVForever does now. A Seeker holding its knife spear takes up its Gas Tank
(`NVDLC01WeapGhostGasBomb` 0x0100119F) while its target is more than 614 units away and
throws it 0 to 1 s after it is ready on a target it sees between 550 and 1,500 units, then
takes up its spear again [design: the people's grenade rule, combat-ai.md §20; observed:
DeadMoney.esm, `fnvtool esm decode`: the tank is a Grenade Throw (1 Hand) weapon in its
inventory and its weapon list]. A Ghost
in melee dodges at its style's Dodge % times the under-attack multiplier, the Encumbered
Speed Modifier taken as 0 for a Ghost nothing slows [documented: "Encumbered Speed is
usually somewhere around 110"; design: reading 110 as that Ghost's speed], walking a step
left, right or back while it faces its target [design]; standing, it plays its hop idles
[observed: the idle tree]. The Harvesters' throwing spears (Thrown (1 Hand)) are never
thrown [not built]. All of this is the Ghost People's alone (owner decision 2026-12-19):
every other actor's dodge chance still reads its walking speed, other creatures turn to
the way they dodge, and no other creature throws a grenade.

In the original:

1. **The speed the dodge chance reads.** On a Trapper, a Seeker and a person (any NPC):
   `GetWalkSpeed` if xNVSE or JIP offers it on the installed plugin, else the distance
   walked in 5 s of a walk package. Report the numbers: whether an unhampered actor reads
   about 110, or its walking speed in units a second (72 to 87 in ours).
2. **Gas Tanks.** A Seeker made to fight the player (StartCombat) with the player held at
   300, 600, 900, 1,200 and 1,600 units, 60 s each: sample `GetEquippedObject 5` (or
   `GetEquipped NVDLC01WeapGhostGasBomb`), `GetItemCount NVDLC01WeapGhostGasBomb`,
   `GetAnimAction` and the distance every 5 game loops. Report at which distances the tank
   is held, when the count falls (a throw), how long after combat began, and what it holds
   afterwards. A Seeker carries one tank: does it get more?
3. **Throwing spears.** The same for a Harvester and `NVDLC01WeapThrowingSpearGhost1`…`6`
   (10 carried): do they throw, from where, how often?
4. **Hops and dodges** (video, 60 s each, the player standing still in god mode, then
   swinging a melee weapon): how often a Trapper and a Seeker hop
   (`combatidle_hopleft`/`hopright`: `IsIdlePlaying` needs plugin version 9), whether a
   hop moves the Ghost over the ground or only in place, and whether they also step
   sideways or back between attacks with the walking clips, facing the player. Report
   counts per minute and the distances moved.
