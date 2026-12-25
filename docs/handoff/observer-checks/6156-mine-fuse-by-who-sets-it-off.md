# How long does a frag mine's fuse burn, by who sets it off?

Priority: P2
Needs: any save with frag mines in reach (the Primm bridge mines 0x00172DB5, 0x00172DDA,
0x00172DDC), the console, a person at the keyboard; a video, or the console's timing, of
each fuse.
Spec: #6156; docs/spec-notes/combat-rules.md §11a ("Fuse").

What NVForever does now (`fnv_combat::mine::MineRules::fuse_by`, `nvf_play::mines::setter_of`):

- A creature: `fMinesDelayMin` alone, 0.2 s [documented: GECK wiki, Projectile].
- An NPC: 0.2 + 3 × Explosives ÷ 100 s for the frag mine [documented: the same page].
- The player: 3 × (0.35 + 0.65 × Explosives ÷ 100) s, 1.05 s at 0 and 3 s at 100 [design,
  #1659]. The documented formula would give 0.2 s at 0 and 3.2 s at 100.

In the original, time from the first beep to the blast:

1. Lead a creature (a gecko, `player.placeatme` one beside the mine) onto a frag mine.
2. An NPC with a known Explosives (`setav explosives 0`, then `100` on the same NPC with a
   fresh mine) walking onto one.
3. The player at `player.setav explosives 0`, then `20`, then `100` (god mode), stepping onto
   a fresh mine each time.

Report the seconds for each.
