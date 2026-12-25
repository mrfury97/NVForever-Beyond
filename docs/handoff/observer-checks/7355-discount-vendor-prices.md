# Does a discount vendor's price stay at or above the item's value?

Priority: P2
Needs: a save at Freeside's Old Mormon Fort with Julie Farkas friendly and the player's
Barter skill known (70 for the report's case; a second skill well below helps); a person
at the keyboard; screenshots of the barter menu
Spec: #7355, [barter-menu.md](../../spec-notes/barter-menu.md) §4 "Discount"

**Answered** [observed: capture job `p53f_discount_prices_7355`, 2026-12-24]: the discount
comes first, then the limits; the prices are in barter-menu.md §4. Asked through Chet's
menu, opened by script at Barter 27, 57, 87 and 117 (screenshots at 27 and 87); Julie
Farkas's own menu was not opened. NVForever does the same since #9878; what follows is the
question as it stood before.

`ShowBarterMenu <discount>` lowers what the merchant sells at and raises what it buys at
by that percentage [documented: GECK wiki ShowBarterMenu]. The barter formula holds a
bought item at or above its value and a sold one at or below it [documented: GECK wiki
"Barter System Formula"]. Which comes first is not documented.

Ours: the discount is applied **after** the limits, so a discount vendor can sell below
the item's value and buy above it [hypothesis] (`engine/nvf-play/src/menu/barter.rs`,
`Prices::buying` / `Prices::selling`). With the formula's defaults at Barter 70 and a
discount D, an item of value V costs V × 1.235 × (1 − D/100) in NVForever, which is below V
once D is above about 19; the other order (discount first, then the limits) gives V.

A player reports that in the original the discount vendors' prices stay at or above base
value [reported: R-GKMZ93AD, #7355; Julie Farkas's barter menu at Barter 70; the log does
not record the prices shown]. Read her script's discount D and the items' values V with
`fnvtool` before the run. A change to that order was made in #7435 and held
until this check is answered (maintainer decision 2026-12-13).

In the original, at a known Barter skill:

1. Open Julie Farkas's barter menu. Screenshot the price of a Stimpak and of two or three
   other items whose base value is known (from the G.E.C.K. or `fnvtool`), and the price
   she pays for an item the player sells (its base value known too).
2. Open the barter menu of an ordinary vendor with no discount at the same skill and
   screenshot the same items' prices.
3. If possible, repeat both at a much lower Barter skill (where 1.55 − 0.45 × skill/100
   times (1 − D/100) is still above 1, so both orders give the same price), and at a
   high one.

Report the prices, the skill and the base values. A price at V or more from Julie at
Barter 70 says the discount comes first; V × 1.235 × (1 − D/100) says ours is right.
Selling prices settle the
other side (at most the value, or above it).
