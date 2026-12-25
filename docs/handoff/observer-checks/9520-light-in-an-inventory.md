# Does a body list the ambient light its inventory data names?

Priority: P3
Needs: a save that can reach Gomorrah, a person at the keyboard, screenshots
Spec: #9520, [simulation.md](../../spec-notes/simulation.md) "Carried entries that are not items"

The Omerta thug 0x0011D218 (base `VGOMBouncer02` 0x0011D21F, Gomorrah interior
0x0010D629, at the door to the chips exchange) names `GomorrahLightAmbWarm` 0x0011995F in
its inventory data: a light without "Can be Carried" and without a name [observed:
`fnvtool esm decode`]. Ours lists no row for it in any menu, and Take All leaves it on the
body [hypothesis].

1. Before the fight, screenshot the thug: is it lit by a warm light that moves with it?
2. Pick the living thug's pocket (sneak, E):
   screenshot the list, scrolled to its end.
3. Kill it, open the body and screenshot the whole list. Is there a row that is blank or
   has no name? Does the list have more positions than names?
4. Take All, then open the body again: is anything listed, and does the crosshair prompt
   say "[Empty]"? Log `GetItemCount GomorrahLightAmbWarm` on the thug and on the player,
   before and after.

Report the rows seen, the counts, and whether a light stays on the body.
