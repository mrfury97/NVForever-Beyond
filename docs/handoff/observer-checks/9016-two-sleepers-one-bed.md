# Do two NPCs share one two-sided bed, and does a twin bed take two?

Priority: P2
Needs: the original game, no save (a cell loaded at night); unattended captures, one
screenshot each; fnvtool for the marker positions.
Spec: #9016; docs/spec-notes/furniture.md §5 question 3.

**What NVForever does now** [design, #9016]. A bed takes one sleeper per sleeping place:
each enabled bed marker (IDs 1-9) leads to a lying spot 68.4 units ahead of it (the
forward travel of `bedleft_enter`, furniture.md §4), and markers whose spots are less than
40 units apart are one place (`fnv_actor::furniture::one_sleeping_place`). The rule was
written without the bed models' marker positions to hand: it assumes a twin bed's two
sides lead to its middle and a queen bed's to its halves.

**Steps.**

1. With fnvtool, read the markers (offset, orientation, ID) of the models of
   `BedQueenBothSides` (0x0001FB4C) and of every twin bed base with both sides enabled
   (MNAM low bits 0x3), and report where `bedleft_enter` / `bedright_enter` would leave a
   sleeper from each (marker plus 68.4 ahead). Two spots under 40 apart on a queen bed, or
   over 40 on a twin bed, mean the numbers above need changing.
2. In the original, load `PrimmNashResidence` (0x000D70E2) at 23:00 and wait an hour:
   do Johnson Nash (0x000E2882) and Ruby Nash (0x000E2883) both lie on `0x0009A437`?
   Report `GetSleeping` and `GetFurnitureMarkerID` of each.
3. In a cell with a twin bed with both sides enabled, give two NPCs a Sleep package on it
   (or two spawned settlers with `SetOwnership` on the bed, as in
   npc-behaviour-compare.md's owned_bed pair): does the second lie in it too, overlapping,
   or does it go elsewhere? Report what the second does and its `GetSleeping`.
