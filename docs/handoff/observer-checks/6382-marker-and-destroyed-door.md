# After the Hoover Dam battle, does the original's marker lead to the destroyed tower door?

Priority: P3
Needs: a save at Hoover Dam just after the battle's script has destroyed the power plant's
tower door (`VHDPowerPlantTowerElev02REF`, 0x00133881), with the quest target
0x040039EB set; a person at the keyboard; a screenshot of the compass and of the Pip-Boy's
map
Spec: #6382, [quests-dialogue.md](../../spec-notes/quests-dialogue.md) (the marker path
and destroyed doors)

Ours: the compass and the Pip-Boy's maps leave a destroyed door out of the way to a quest
target, so they lead to the next door along, `VHDPowerPlantTowerElev03REF` (0x00133899),
which is the way in [hypothesis: the original's marker path takes only doors that can be
used, as the Objectives Tab's path avoids locked ones; a co-op session of NVForever
showed the marker leading to the destroyed door before this change].

1. With the target set, stand in the power plant yard and say which door the compass
   marker points at (the tower door, or the one next to it), and whether the marker moves
   when you walk from one door toward the other.
2. Open the Pip-Boy's local and world maps: say which door the target's marker sits on.
3. Try the tower door: say whether it gives rollover text and whether it can be
   activated. Say whether the next door along does.
