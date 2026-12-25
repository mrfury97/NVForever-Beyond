# How wide is the steamboat's stack smoke at Point Lookout's Riverboat Landing?

Priority: P3
Needs: Fallout 3 with Point Lookout (the original of the TTW scene), a save that can
reach Riverboat Landing at midday; unattended is enough with a scripted camera, else a
person at the keyboard; screenshots
Spec: #5841, [particles.md](../../spec-notes/particles.md) §7.7 "Update (#5841)"; goes
with observer check 87 (observer-checks.md), which asks the same of New Vegas's placed
smoke and the Ultra-Luxe fountain

PointLookout.esm places `tSmokePillerMesh01` (`effects\tests\testsmokepillermesh01.nif`)
on the steamboat at Riverboat Landing (cell `DLC04RiverboatLanding`), one reference at
scale 0.11 (`0x01010F85` in Fallout 3's load order, `0x0E010F85` in TTW's) and two at
0.03 (`…010F86`, `…010F87`). The file's pSmokePuffs has an emitter radius of 2,447.5,
grows from 0.08 of it over 20 s and lives 21 s [observed: `fnvtool world refs`,
`fnvtool nif decode`].

Ours since #5841: this model's placed references multiply the puffs' radius by the
reference's scale, so they grow to about 270 units (0.11) and 73 (0.03) [design: a fix
for this model alone, maintainer decision 2026-12-13 on #7791]. Every other placed
reference leaves the radius at the file's (particles.md §7.7, the fountain fit of #1547,
observer check 87). Without the exception the puffs grow to about 2,450 units and hide the
boat behind one cloud [observed: the players' TTW screenshots, private].

In Fallout 3 with Point Lookout, at Riverboat Landing around hour 12 in clear weather:

1. Stand on the landing facing the steamboat, about where the boat fills a third of the
   screen. Screenshot it, and again 20 s later (a puff's full size).
2. Note how wide the smoke over each stack is against the stack and the boat: about as
   wide as a stack, several stacks, or wider than the boat.

Report the screenshots and the widths. Smoke about as wide as the stacks says the
reference's scale sizes the puffs (ours); a cloud wider than the boat says it does not,
and the exception needs another explanation. Either answer goes into particles.md §7.7
together with check 87's.
