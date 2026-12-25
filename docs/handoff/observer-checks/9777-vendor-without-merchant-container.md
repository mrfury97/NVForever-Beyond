# What does a vendor with no merchant container sell?

Priority: P2
Needs: a save that can `coc`; screenshots of the barter lists, or xNVSE and JIP LN for the counts. Unattended is enough.
Spec: #9777; docs/spec-notes/barter-menu.md §5.3

NVForever now: a vendor whose reference has no merchant container (XMRC) trades from the respawning container it owns in its cell, as from a merchant container: its goods are for sale, its caps pay the player, and what the player sells goes into it (`menu::model::owned_shop`) [hypothesis]. Two vendors of FalloutNV.esm are like this [observed: the records]: Contreras (`SupplyOfficerContrerasREF` 0x000E5517, container 0x000E5516) and Doctor Kemp (`DoctorKempREF` 0x000F3BD5, container `DoctorKempStoreREF` 0x000F3BD6).

In the original:

1. Fresh game, beside Contreras (Camp McCarran's terminal, cell `CampMCTermInt04`): `inv` on 0x000E5516 and on 0x000E5517, then `ShowBarterMenu` with Contreras. Which of the two inventories is listed, and how many caps does the vendor have?
2. Add 7 Stimpaks to 0x000E5516 and open the menu again. Are there 7 more?
3. Buy one item and sell one. Which inventory does each come from or go to?
4. The same three with Doctor Kemp.
5. Empty 0x000E5516, then wait inside past a Sunday and a Wednesday midnight; then from empty again, stay outside for more than 72 hours. When are its goods back? NVForever: only after the second.
6. After Contreras's quest ends (INFO 0x000FCD55 gives `ContrerasStashREF` 0x000F2482 to him; `setownership` does the same): are the stash's goods listed too? (#8955 asks the same of another container.)

Report the lists, the caps, and which reference each traded item left or entered.
