# How is the Lucky 38 casino's elevator wall lit around its two round wall lights?

Priority: P3
Needs: a save that can enter the Lucky 38 casino floor (`Lucky38CasinoFloor01`,
0010D512); unattended is enough (a position and two view angles); screenshots.
Spec: #6060, docs/design/graphics-enhanced.md §3.17 ("Light fixtures cast no shadows from
their own lights", the edge-on slab rule).

**NVForever now.** The wall at y = -2059 around the elevator door holds two identical
`RCLightRounded01` lights (0011D8E0 at x 851, 0011D8E2 at x 1199, z 7868), each with a glow
card `FXGlowSimpFillRndFltHalf` (0011D8DD, 0011D8E1, scale 0.19) 6 units in front. The
nearest light that reaches the wall is the kicker `BasementLightKickerWarm` 0011DA0E at
(1023, -2496, 7959), radius 200 + XRDS 339 = 539, its colour from its emittance
`EnclaveLightKickerRed` (253, 57, 0) [observed: `fnvtool world refs`, `esm decode`]. With
ALC shadows on, NVForever left that wall black but for a red patch next to the right light
until #6060 (the casino's ceiling ring stood in the kicker's way); now, with or without
ALC shadows, the wall is lit by the kicker across both lights alike, a warm red-brown, and
the two lights look alike, a red lens on a small dark ring [observed: smoke scenario
`lucky38-kicker-wall-lit`] [hypothesis: the original lights it the same, as it casts no
shadows of placed lights].

**Steps in the original.** `coc Lucky38CasinoFloor01`, then `player.setpos x 908`,
`player.setpos y -2384`, `player.setpos z 7662`. Face the elevator (north, a little to the
right: heading about 20°, `player.setangle z 20`) and look up about 14° to the two round
red wall lights either side of the ELEVATOR sign. Take a screenshot, then one facing
straight at each light (heading about 350° and 45°).

**Report.** Whether the wall between and around the two lights is lit evenly or dark;
its colour (red, orange, neutral); whether either light sits in a pool of light the other
lacks; and what the glow around each lens looks like (a small soft halo or a larger disc),
the same for both or not.
