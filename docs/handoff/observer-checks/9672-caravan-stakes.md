# What does a Caravan opponent bid, how far does it raise, and is a card owned twice offered twice?

Priority: P3
Needs: a person at the keyboard; screenshots; Ringo and one merchant who plays
Spec: #9672, [caravan.md](../../spec-notes/caravan.md) §3 and §4

NVForever's opponent bids its caps, those in its merchant container too, times the deck item's
`maxBetPercent`, rounded down; the player may raise to one and a half times the bid; a card
owned twice is offered once in the deck builder [hypothesis, all three].

1. Before a game note the caps the opponent carries (`GetItemCount Caps001`) and those in its
   container. Open the betting screen: its bid. Do this at two different amounts of caps (add or
   take 500).
2. Press Raise until it stops: each step's amount and the highest one. Again with the player
   holding fewer caps than that.
3. Give the player a second copy of a card they own (`player.additem`), open the deck builder:
   is the card listed once, twice, or with a count? Can both be put in the deck?
4. In the opening, before three caravans are begun: does Discard Card work with a number card
   chosen, and with a face card?

Report the figures and one screenshot of each screen.
