# After a Bloody Mess torso explosion, are the head and limbs gone too?

Priority: P3 (step 1 answered; the drawing half, step 3, is open)

Needs: Original Fallout: New Vegas with no gameplay mods, xNVSE and JIP LN NVSE for readbacks;
the `dismember_odds` observer setup (save `nvfairport`, a Wastelander 300 units north, the
player with Bloody Mess, sneaking, aimed at the torso). Unattended, plus one screenshot per
torso explosion.

Spec: [#7231](https://github.com/LootJunkieAzza/NVForever/issues/7231), dismemberment §5 and §6.

What NVForever does now: an exploded torso takes the whole body. The renderer draws none of
the actor (§6) [design], and since #7231 the head and the first segment of each limb are
recorded exploded with it (`fnv_combat::dismember::parts_gone`: per actor value, the part
with the lowest location), so `IsLimbGone 1` reads 1 after a torso explosion and the bounty
Fiends' OnDeath gives the mangled head. Step 1 below settles that for people [observed].

1. The `dismember_odds` campaign's samples already record `IsLimbGone 0` to `14` for each
   kill (`tools/capture/dismember_tally.py --rows`). For the Torso, Bloody Mess sessions,
   list the kills whose `gone` holds 0: which other locations are in `gone` with it? Every
   kill showing `[0, 1, 3, 5, 7, 10, …]` settles the state half; kills showing `[0]` alone
   say the head and limbs stay.
2. If the samples do not settle it: kill the Wastelander with torso shots and Bloody Mess
   until 10 torso explosions (gone 0 without the Dismembered flag); for each, read
   `IsLimbGone 0` to `14` within 10 samples of the death and take a screenshot of the corpse.
3. Report, per torso explosion: the gone locations, and whether the head, arms and legs are
   drawn in the screenshot (on the body, as pieces, or not at all).

If the head and limbs stay (gone 0 alone, head drawn), NVForever should keep them drawn
instead: `takes_whole_body` goes, and the renderer's `partition_drawn` stops hiding the
whole body for an exploded torso.

## Step 1 answered (2026-12-13, batch o41, #7739)

[observed: `tools/capture/dismember_tally.py --rows` over the 126 `obs_dismember_odds_*`
outputs of the `dismember_odds` campaign, 2026-10-25, save `nvfairport`, Wastelander
targets, IsLimbGone 0-14 read within 10 samples of each death; 20+ weapons]

Of 2,573 kills, 267 had location 0 gone, and every one of them had exactly 0, 1, 3, 5, 7
and 10 gone: 261 exploded (Dismembered flag clear) and 6 with the flag set. No kill had 0
alone, or 0 with 2, 4, 6, 8, 9, 11, 12, 13 (Brain) or 14. So the state half is settled for
people, and ours follows it (dismemberment.md §4.2 step 6). Creatures are not covered.

Still open: steps 2 and 3, the drawing half (whether the head and limbs are drawn, as
pieces or not at all). Screenshots from unattended runs have failed since 2026-11-27, so
it needs a person at the keyboard.
