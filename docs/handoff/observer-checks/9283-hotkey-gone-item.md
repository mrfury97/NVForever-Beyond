# Does the original empty a hotkey once the last unit of its item leaves the inventory?

Priority: P2
Needs: a person at the keyboard, screenshots; any save with a vendor and a few aid items
Spec: #9283, [weapon-wheel.md](../../design/weapon-wheel.md) §3 "Item gone"

A player reports that a hotkey whose item is no longer carried still shows on our weapon
wheel [reported: player report R-6LQXJFAZ, #9283]. Ours since #9283: once the player
carries none of a slot's item (sold, dropped, used up, taken by a script) the slot is
emptied, checked once a frame at the frame's end, and when the player carries the item
again the slot holds it again, unless it was given something else meanwhile; a count that
reaches 0 and comes back within one frame keeps the slot [hypothesis: the original clears
it; the owner 2026-12-21: getting the items back from a script returns the hotkeys, as in
the base game; design: the once-a-frame check]. Before #9283 the
slot kept the item, drawn at half strength [design].

In the original, hotkey these, then look at the hotkey panel (hold a hotkey's key on the
ITEMS page) after each step and write down whether the slot still shows the item:

1. A stimpak (two carried): use one, then the last one.
2. A weapon: sell it to a vendor; then buy it back. Does the slot come back?
3. An apparel item: drop it; then pick the same reference up again.
4. Two copies of one weapon, one modded, the modded one hotkeyed: sell the modded one.
5. A weapon: give it to a companion (the companion's inventory menu) and take it back.
6. The console: `player.removeitem <id> 1` on the last unit, then at once
   `player.additem <id> 1`. Does the slot survive a gap of a few frames?
7. Hotkeyed items moved away by a script and given back later (`player.removeallitems
   <container ref>`, then from that container back to the player): do all the slots come
   back as they were? Also with a save and load in between.

Report, per step, kept or emptied, and for 2, 3, 5 and 7 whether getting the item back fills
the slot again.
