# Can a skill raised by a worn item or a chem take level-up points up to 100 of its own value?

Priority: P3
Needs: a save just before a level-up (enough XP that one kill or `player.rewardxp` brings
it), one apparel item or chem that raises a skill (for example a hat with +Sneak or Mentats'
Intelligence, any item whose effect lists a skill bonus), a person at the keyboard,
screenshots of the level-up menu.
Spec: #8353; docs/spec-notes/levelup.md §2 and §4.

What NVForever does now [hypothesis, #8353]: the row shows the skill's current value
(permanent value and what worn items and chems add, as the menu file's comments say), never
above 100. Its "+" and the points it keeps go by the permanent value: a skill at 90 with a
+10 item shows 100 and still takes 10 points, which go into its permanent value.

## Steps in the original

1. Raise one skill with `player.setav <skill> 90` (or pick one near 90) and put on an item
   or take a chem that adds to it, so its shown value is 100 or near it. Note its shown value
   in STATS > SKILLS.
2. Level up (`player.rewardxp` with enough XP) and open the level-up menu.
3. Report:
   - the value the row shows at the start (the boosted one, or the permanent one);
   - whether its "+" shows, and how many points it takes before the "+" goes;
   - after Done, with the item taken off or the chem worn out, the skill's value in STATS.
4. The same with the item taken off before the level-up, for comparison.
