# Does an actor walk out through a load door whose partner is locked?

Priority: P2 (TTW's Canterbury Commons battle, and so the Superhuman Gambit, stalls on it)
Needs: Fallout 3 or TTW, a new game, the console; a save before Canterbury Commons.
Spec: #9013; docs/spec-notes/cells-refs.md §6.

What NVForever does now (`fnv_sim::World::own_lock`, read by `fnv_ai`'s path planning):

- The player's activation, HUD prompt, script queries and picking give a load door with no
  lock of its own its XTEL partner's lock (#2538, capture run15b_a).
- An NPC's path planning reads each side's own lock only. So the Mechanist walks out of
  Forge03 by `ElevatorForge03to01REF` (0x0003D811, no XLOC), though its partner
  `ElevatorForge01to03REF` (0x0003D3DF) is locked, level 75 [hypothesis: from the data's
  intent; observed in Fallout3.esm's records only].

Questions for the original:

1. New game, reach Canterbury Commons before talking to Uncle Roe. Does the Mechanist come
   out to the battle with the AntAgonizer, and does it end (all lines, or combat)?
2. `prid 0003D811`, `getlocked`, `getlocklevel`: does the Forge03 side report locked, level
   75, while 0003D3DF is locked? (TTW: the same with the 0A load index.)
3. If TTW is the game: does TaleOfTwoWastelands.esm give 0003D811 an XLOC of its own (the
   records: `fnvtool esm decode --formid 0A03D811`)? If so, the actor's way out is through
   a locked door it cannot open, and the rule above would have to be something else
   (ownership, a key the Mechanist carries).

If the answers are yes, yes and no: the rule stands as it is. If the Mechanist does not come
out in the original either, the stall is the original's and the rule goes back to #2538's.
