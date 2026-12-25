# Where does the original draw an actor put at the navmesh's height under Grub n' Gulp's road deck, and where does its corpse come to rest?

Priority: P3
Needs: a save near Grub n' Gulp Rest Stop (WastelandNV, cell GrubnGulp 0x000DDEEA); a person
at the keyboard with the console; screenshots
Spec: #6651, [physics.md](../../spec-notes/physics.md) §6.11.1

At (4860, 58950) the navmesh (NAVM 0x0015FA02) runs about 30 units under the top of the
static road slab HighwayEndCap01 (0x000F0E5B): navmesh z 4201.5, deck 4230.95, terrain 4176
[observed: `fnvtool nav near`, `fnvtool phys cell --drop`, issue #6651]. Ours since #6651: an
actor standing there without a character is drawn on the deck (its position stays at the
navmesh's height), and its ragdoll, if it is killed there, starts lifted onto the deck
[design; physics.md §6.11.1].

In the original, stand near that spot and, in the console:

1. `prid 000EFB4E` (GnGLupe), `setpos x 4860`, `setpos y 58950`, `setpos z 4201`. Wait 5 s
   without looking away; screenshot her from the side at deck level. Then `getpos z` (twice,
   2 s apart): does her position stay at 4201, rise to the deck (about 4231) or go elsewhere?
   Is she drawn on the deck, inside it (her legs hidden) or under it?
2. `kill` on her. Wait 10 s; screenshot the corpse from the side and from above, and
   `getpos z` again. Does it lie on the asphalt, wedged into the deck's edge or under it?
3. Do 1 and 2 again with a creature that has AI packages (any of the Brahmin there), to see
   whether a moving actor differs.

Report each `getpos z` reading and what the screenshots show, without reading a rule into
them; we compare with ours at the same spot afterwards.
