# Which way does xNVSE's OnSell fire, when, and what is GetSoldItemInvRef inside it?

Priority: P3
Needs: the original with xNVSE 6.4.9 (and JIP LN for `GetSoldItemInvRef`'s neighbours, not
needed here); a save beside a merchant (Chet in Goodsprings); a person at the keyboard; the
console
Spec: #9154, [ext-events.md](../../spec-notes/ext-events.md) §2.1 (the OnSell row)

The extender's event table gives OnSell (the sold item as a base form, the seller: "player
or vendor") [documented: NVSE Event Handling], and GetSoldItemInvRef reads 0 outside a
barter [observed: jip-world-12.md, probe `w6d9_36`]. Ours (`fnv_game::Game::sold`): when a
trade is accepted, one OnSell per line that changed hands, both ways (what the player sold
with the player as seller, what the merchant sold with the merchant actor as seller), after
the goods and the caps moved; inside the handler GetSoldItemInvRef is the item's inventory
reference in the inventory it went to, 0 again afterwards [hypothesis: all three].

In the original, from a small test plugin or a `RunBatchScript`: set a handler
`SetEventHandler "OnSell" (Begin Function {ref rItem, ref rSeller} ... End)` that prints
`rItem`, `rSeller`, `GetSoldItemInvRef`, `GetSoldItemInvRef.GetContainer`,
`GetSoldItemInvRef.GetBaseObject` and the player's item count of `rItem`. Then trade with
Chet three times: sell one item only; buy one item only; sell two kinds and buy one in the
same trade.

Report, for each trade: how many times the handler ran and with which arguments; whether a
purchase fires it at all (and the seller then: Chet's actor reference, or his vendor
container?); whether the item count shows the trade done or not yet; GetSoldItemInvRef's
container; and whether it fires once per line, once per unit, or once per trade.
