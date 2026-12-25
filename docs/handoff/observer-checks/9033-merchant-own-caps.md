# Does a merchant pay with its own caps as well as its merchant container's?

Priority: P2
Needs: a save near Chet (Goodsprings general store) and, for the second part, one in the
Sink (Old World Blues); a person at the keyboard; the console; screenshots of the barter
menu
Spec: #9033, [barter-menu.md](../../spec-notes/barter-menu.md) "The merchant's goods and caps"

Ours: the barter menu's merchant caps are its merchant container's (XMRC) plus its own
inventory's; it pays from the container first, and caps it is paid go into the container
(`nvf_play::menu::model::Trade::caps_holders`) [hypothesis]. Before #9033 only the
container's counted, so the Sink CIU (NPC_ 0x0100F061, CNTO Caps001 × 10000, container an
empty `Footlocker01Empty`) never had caps to trade [observed: player report R-X79U5ZB8,
`fnvtool esm decode` of OldWorldBlues.esm].

In the original:

1. At Chet: `prid` Chet's reference, `getitemcount f` (his own caps), then the same on his
   merchant container (`VendorContainerChet`; open it with `prid` + `getitemcount f`).
   Open barter with him and read the caps the menu shows for him. Is it the container's
   count alone, or the sum?
2. `prid` Chet, `additem f 500`, open barter again: did his shown caps go up by 500?
3. In the Sink: open barter with the Sink CIU. How many caps does it show? Sell it an item
   and see whether it pays.

Report the counts and the menu's figure each time.
