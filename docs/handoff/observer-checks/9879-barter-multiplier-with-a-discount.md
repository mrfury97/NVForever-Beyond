# What do SetBarterPriceMult and GetCalculatedItemValue do in a menu with a discount?

Priority: P3
Needs: any save that can reach a vendor; JIP LN and ShowOff xNVSE; a script that opens the
menu; screenshots of the barter menu. Can run unattended, as job `p53f_discount_prices_7355`
did.
Spec: #9879; [jip-world-12.md](../../spec-notes/jip-world-12.md) §3 (GetBarterPriceMult,
SetBarterPriceMult), [ext-showoff.md](../../spec-notes/ext-showoff.md)
(GetCalculatedItemValue)

Known: `GetBarterPriceMult` leaves out the discount of `ShowBarterMenu`, and the prices shown
count it [observed: capture job `p53f_discount_prices_7355`, 2026-12-24].

NVForever now [hypothesis, all three]:

- a multiplier set with `SetBarterPriceMult` replaces the whole one: neither the discount nor
  the value limits are applied to it again;
- `GetBarterPriceMult` then returns the multiplier that was set;
- `GetCalculatedItemValue 1` on an inventory reference counts the discount, as the price
  shown does.

In the original, with a vendor's menu opened by script at a Barter skill where the normal
multipliers are well away from 1 (27, as in the job), one item in full condition on each
side whose value is known:

1. Open it with discount 0. Note both prices, `GetBarterPriceMult 0` and `1`, and
   `GetCalculatedItemValue 1` for both items.
2. The same with discount 20, then -50. Does `GetCalculatedItemValue 1` move with the price?
3. With discount 20 open, `SetBarterPriceMult 0 1.25` and `SetBarterPriceMult 1 0.8`. Note
   the prices and all four figures again.
4. The same as 3 with discount 50. A bought price at the value says the discount and the
   limit still apply to the multiplier set (1.25 × 0.5, held at 1); 1.25 × the value says
   they do not.

Report the skill, the items' values, the prices and the figures for each step.
