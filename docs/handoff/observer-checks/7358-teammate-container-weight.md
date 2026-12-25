# Does the original's container menu show a teammate's carried weight and capacity?

Priority: P3
Needs: a save with a companion hired (ED-E or Boone will do), a person at the keyboard,
screenshots of the companion's inventory screen
Spec: #7358, [companion-wheel.md](../../spec-notes/companion-wheel.md) §1

A player could not see a follower's carry capacity while trading with them [reported:
the player's report on #7358]. The original's wheel shows the companion's load against its
capacity on the Open Inventory slice ("95/100") [observed: the owner's word, companion-wheel.md §1]; what
its container menu shows on the companion's side is not observed.

Ours since #7532: the container menu opened on a teammate shows, on the container's half,
the teammate's load against its Carry Weight in the player's own wording (the
`sInventoryWeight` label, `carried/capacity`), the figure the wheel shows; any other
container, barter and pickpocketing show none there [design: maintainer decision on #7532,
2026-12-13, kept as NVForever's own addition until this is answered].

In the original, hire the companion, open the companion wheel and pick Open Inventory
(or talk to them and ask to trade). On the screen that opens, screenshot both halves of the
menu: write down every figure shown on the companion's side (weight, capacity, caps or
none) and on the player's side, and the labels beside them. Then give the companion an
item heavy enough to show a change (or take one), and screenshot again. Do the same with
the tiled menu if a UI mod is installed, noting which. Report whether any figure of the
companion's own load or capacity appears anywhere on that screen.

If the original shows none, the figure stays as our design (the maintainer's decision); if
it shows one, ours follows its place and wording.
