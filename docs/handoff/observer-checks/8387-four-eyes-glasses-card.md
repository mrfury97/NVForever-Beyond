# Does the Pip-Boy's item card show a glasses' Perception bonus to a player without Four Eyes?

Priority: P3
Needs: a save with a character without the Four Eyes trait and one with it (or `player.addperk`
on the trait's perk, 0x00135EC4, and `player.removeperk` to take it off), Reading Glasses (or
any plain glasses) and a Ballcap with Glasses 0x00028FFA in the inventory, a person at the
keyboard, screenshots of the ITEMS page.
Spec: #8387; docs/spec-notes/pipboy.md §5 (the ITEMS card's EFFECTS).

What NVForever does now [hypothesis, #8387]: the card leaves out an enchantment effect whose
conditions fail for the player now, as STATS > EFF leaves out an inactive one (#2495). Without
Four Eyes the plain glasses (EnchFourEyesGlasses 0x00135F74: Perception +2 only with
`HasPerk FourEyes`) show no effects and the Ballcap with Glasses (EnchFourEyesHat 0x0017B78D)
"PER +1"; with the trait the glasses show "PER +2" and the ballcap "PER +2". Before #8387 the
card listed every effect of the record, conditions or not.

## Steps in the original

1. Without Four Eyes, open ITEMS > APPAREL and select the Reading Glasses, then the Ballcap
   with Glasses; screenshot each card, both unworn and worn.
2. Give the player Four Eyes (`player.addperk` with the trait's perk) and do the same.
3. If at hand, the same for the Lucky Shades 0x000CB54B (Luck +1; Perception +3 only with Four
   Eyes).
4. Report, for each card: the EFFECTS line as shown (each value and amount), and whether it
   changes between worn and unworn.
