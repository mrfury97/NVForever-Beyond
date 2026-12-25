# Does the original's eye adaptation start again after a loading screen into another worldspace?

Priority: P3
Needs: a save in Freeside's north side (FreesideNorthWorld) by day near the east gate;
a person at the keyboard; video (or screenshots every half second) from the moment the
loading screen comes down.
Spec: #6178, docs/spec-notes/world.md §6 "Eye adaptation" (the paragraph "Across a door
into another worldspace").

**NVForever now** [hypothesis]: after a door into another worldspace, the view adapts at
once for 0.5 s of play after the loading screen comes down (`eye_adapt.rs` `Resettle`),
then at the destination image space's Eye Adapt Speed. Doors into interiors keep the
ordinary adaptation. Before #6178 the exposure of the old worldspace was carried across
the screen and chased from there at 3 EV/s [observed: smoke runs pt-gate-east and
pt-gate-east-off, 2026-12-06].

**In the original**: leave Freeside by the east gate at noon, under a clear sky, and
record the first two seconds of the Mojave after the loading screen. Report whether the
first frames are brighter (or darker) than the frames two seconds later, and by how much
(the mean level of a few frames is enough); then the same through the Freeside north gate
into the Strip at night (bright to dark). A first frame already at its settled exposure
confirms the hypothesis; a visible brightening or darkening over a second or more says
the adapted lum is carried, and how fast it moves.
