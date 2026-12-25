# Which way does a texture offset scroll the picture, along U and along V?

Priority: P3
Needs: a person at the keyboard (or a video capture) in the original; three places to
stand: the Magnetohydraulics Complex in Old World Blues (`NVDLC03SLH2OINT`, 0x03006881,
around (-984, -514, -277)), a ground smoke (`dlcpittfxgroundsmoke01.nif`, the camp fire
south of Goodsprings) and a Shishkebab drawn in first person; short videos, a few seconds
each.
Spec: #9072; docs/spec-notes/nif.md §6 "Texture scroll direction"; `engine/nvf-assets/src/material_anim.rs`.

**What NVForever does now** [hypothesis]: a `TT_TRANSLATE_U/V` offset moves the picture by
its value in 3ds Max's UV frame (V up), so in the file's UVs the lookup is
`(u − offset_u, v + offset_v)`. It rests on two looks: the waterfall
(`nvdlc03waterfall.nif`, U keyed 0 → −11) was drawn flowing up toward its source with the
earlier lookup `u + offset` [observed: player report R-7NDXUS6G], and the ground smoke
(V keyed 0 → 1) rises with `v + offset`. Scale and rotation tracks keep their earlier sense.

**Steps in the original and what to report:**

1. The OWB waterfall (REFR 0x03014546): does the water texture run down the arc into the
   pool? Report down or up, for the wide sheet (`FXWaterFallMesh01`) and the thinner one
   (`FXWaterFallMesh02`) if they can be told apart.
2. The ground smoke south of Goodsprings: does its pattern drift up from the ground or
   down into it?
3. The Shishkebab's flame (`shishkebab.nif`, U and V tracks): which way does the fire
   texture run along the blade, toward the tip or toward the hilt? Compare with
   NVForever's at the same commit.
4. Any texture whose rotation track is visible (the Securitron screen's roll, if it uses
   one): clockwise or counter-clockwise, compared with NVForever. This tells whether Max's
   upward V also turns a rotation's sense.

A waterfall that falls and smoke that rises settle the U and V rule as built; a mismatch
in 3 or 4 goes into the spec note and the engine.
