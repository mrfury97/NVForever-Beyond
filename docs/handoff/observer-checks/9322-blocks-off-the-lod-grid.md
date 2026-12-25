# Does the original draw object LOD blocks that are off the settings file's grid?

Priority: P2
Needs: the original with Tale of Two Wastelands (its `WashMonTop` blocks are off the grid);
a person at the keyboard; a screenshot
Spec: #9322, [world.md](../../spec-notes/world.md) §7 "Settings"

Ours: the object LOD blocks are looked for on the grid `lodsettings\<world>.dlodsettings`
names, and only when none of the world's block files stands on it, on the grid the files
themselves are on (`engine/nvforever/src/lod.rs` `blocks_origin`). For `WashMonTop` the
settings file names (4, -25) and the blocks are at x 11, 15, 19 … [observed: #9322], so ours
draws them from the second grid. That the original draws them at all is a [hypothesis].

**In the original**: go to the top of the Washington Monument (worldspace `WashMonTop`) by
day in clear weather, with the distant object settings at their highest. Look out in each
of the four directions, a screenshot of each. Report whether ruins stand past the nearest
cells, or only bare land.

**In NVForever**: the same place and directions, Distant terrain and objects on. The log
says `distant LOD: washmontop: none of its <n> object blocks is on the grid from (4, -25);
taken from the files, from (11, -25)`. Compare which ruins stand where, and whether any
stands off the land or in the wrong place against the terrain.
