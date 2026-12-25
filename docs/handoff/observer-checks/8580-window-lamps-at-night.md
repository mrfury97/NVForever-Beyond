# Are the lamps by Doc Mitchell's windows lit at night, and are the window panes dark?

Priority: P3
Needs: any save in Goodsprings (or a new game left in Doc Mitchell's house), unattended,
screenshots; `set gamehour to` for the hours.
Spec: #8580; docs/spec-notes/world.md §8 "External emittance".

What NVForever does now [hypothesis: world.md §8, the emittance rule]: a reference whose XEMI
names a region takes the sunlight colour of that region's weather at the game hour. In
GSDocMitchellHouse the window pieces and ray cards name NVInteriorRegion (NVWastelandInterior:
sunlight black at night), so the panes and rays are black at night; the OfficeLightAmbNeutral
lights by the windows (e.g. 0x0012419A, 0x00124197) name NewVegasRegion, whose weathers'
night sunlight is (152, 171, 192) or (166, 191, 210) [observed: FalloutNV.esm], so those
lamps stay lit at about 0.6 of their colour, pale blue, all night. A player's report read
this as "light placed in front of the windows" while the panes are black.

## Steps in the original

1. In Doc Mitchell's house, stand in the bedroom facing the east windows (about
   (2100, 960, 7360), heading 90). Screenshot at 12:00, 20:00, 23:30, 00:30 and 03:00
   (`set gamehour to`, then wait a few seconds).
2. The same facing the west windows of the front room (about (1200, 960, 7360), heading 270).
3. Report, for each hour: whether the panes glow, whether the ray cards show, and whether the
   wall and floor by the windows are lit (and in what colour) compared with 12:00.

## Answer, 2026-12-19 (capture job o46c_window_lamps_8580, save nvfdoc) [observed]

Screenshots from both spots (bedroom east windows at (2100, 960, 7360) heading 90, front
room west windows at (1200, 960, 7360) heading 270), first person:

- **12:00:** the panes glow white-yellow through the boards, the ray cards are drawn, and
  the wall and bed by the windows are lit warm (frame mean 0.165 east, 0.191 west).
- **20:00, 23:30, 00:30 and 03:00:** the panes are plain grey glass with dark holes where
  they are broken; no ray cards; the wall and floor by the windows show no light of their
  own, and no blue or pale tint. The four hours give the same frames (mean 0.0974 east,
  0.1178 west, to the fourth digit), so nothing changes through the night.

So in the original the lights by the windows add nothing visible at night: they are dark
from 20:00 on, like the panes. NVForever's emittance rule as written above (the
OfficeLightAmbNeutral lights take NewVegasRegion's night sunlight, about 0.6 of their colour,
pale blue) **differs**: the lights by the windows should follow the panes and go dark at
night. Before changing the rule, compare a build that has #8929 (merged 2026-12-19) at
23:30 from the same spots, since that change may already darken the room.
