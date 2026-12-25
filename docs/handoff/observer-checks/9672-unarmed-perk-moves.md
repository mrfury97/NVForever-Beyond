# What do Legion Assault, Scribe Counter, Khan Trick and Super Slam do to the target?

Priority: P3
Needs: any outdoor save on flat ground; a person at the keyboard and video; `player.addperk`
Spec: #9672, [perk-entry-points.md](../../spec-notes/perk-entry-points.md) §11

The records say which direction gives each move and which effect it puts on [observed]. What
NVForever adds is [hypothesis] or [design]. Bare fists, Unarmed 100, against a spawned NPC with
much Health and its AI on:

1. **LegionAssault**, a power attack while running forward, 10 hits: is the target pushed back,
   knocked down, or only hurt? Ours: a knockdown away from the player.
2. **Scribe Counter**: block a blow, then attack at once, after 0.5 s, after 1 s and after 2 s.
   Up to what delay does the counter's own clip play? Does it also play without a block before
   it, and does the player have to hold the attack? Ours: any blow begun within 1 s of a blocked
   one.
3. **KhanTrick**, a power attack to the left and to the right, on dirt, on sand, on a paved road
   and indoors: does the move play on every ground? Ours: everywhere.
4. **SuperSlam** with bare fists, 40 hits: does any knock the target down? The perk's conditions
   leave the fists out [observed], so ours never does. Then 40 with WeapNVMachete (000CE569).
5. **NVDLC01AndStayBack** with a shotgun, 20 shots at 300 units: how many knock the target down?
   A roll for each pellet gives about half of them with seven pellets, one for each shot about
   a tenth.

Report for each move what the target did and the clip or a short video.
