# Does the original draw the splash disc and spray squares of Zion's tilted waterfalls standing out of the pool?

Priority: P3

Needs: a save in Honest Hearts' Zion Canyon (any point of the DLC), a person at the
keyboard or the capture plugin; screenshots of the original at two poses.

Spec: #8970, `docs/spec-notes/world.md` §4 "Tilted waterfall effects in Zion".

Ours [observed in NVForever, 2026-12-19, build of 1b240657e9]: the waterfall in the
Narrows is two `HDWaterJet01` references. 0x0100CE52 is level and lays its splash disc and
four spray squares flat on the pool (water at 5000). 0x0100CE53 is tilted (x −0.232,
y −0.665 rad), so the same parts stand at an angle from 4777 to 5135, up to 135 units out of
the water, through the rubble pile right of the falls. We draw them there as a light-grey
flat slanted sheet over the rocks; a player took it for untextured rocks (report
R-CBZDLGC8). The same holds for 0x0100CE49 in cell (2, 8) [hypothesis: same geometry,
not looked at]. The model's parts are rigid; no controller hides or moves the disc (the
squares only turn about their own z). The FormIDs here have HonestHearts.esm at load-order
slot 01; in the original's console use its slot in that game's load order as the first
byte (often 02 or later with the other DLC loaded), the last six digits as given.

In the original:

1. `coc` into Zion Canyon and `player.setpos x 6950`, `player.setpos y 34250`,
   `player.setpos z 5000`; face south-west, toward the waterfall (the rubble pile at its
   foot on the right). 07:40, weather `NVDLC02TheNarrowsWeather` (`fw`), or any clear one.
2. Screenshot. Then stand at the player report's spot (7261, 34434, 4947) facing the
   waterfall with its plume on the left of the view, and screenshot again.
3. `tfc` and fly round the rubble pile right of the falls, about 300 units from it.

Report: whether a pale sheet stands slanted out of the water through the rubble pile right
of the falls (as in NVForever), or the pile's rocks show plain; if a sheet is there, how
opaque it looks and whether its texture scrolls. If the original draws it too, the owner
decides whether NVForever keeps the parity or hides it (a note in
`docs/owner-review.md`); if not, the engine needs the rule that hides it.
