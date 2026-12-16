# How clear are the Prospector Saloon's drinking glasses and broken mirrors?

Priority: P3
Needs: any save that can reach Goodsprings; a person at the keyboard (interior captures fail
in the capture setup); screenshots at the same spot and hour as NVForever's frame
Spec: #5910 (docs/spec-notes/nif.md §6 "Alpha blend of lit glass";
`engine/nvf-assets/src/nif_material.rs` `LIT_BLEND_DISPLAY_DEF`)

A player report (0.9.0) said the drinking glasses on the Prospector Saloon's bar and "the
broken pane above the counter" look milky. The glasses are `DrinkingGlass02`
(`clutter\junk\drinkingglass01.nif`, e.g. 0x00107CBF) on the bar counter (`LowerBar02`
at x -56); their texture is grey at about alpha 0.58 [observed: `fnvtool nif decode`, the
texture]. The pane is most likely one of the broken mirrors on the wall behind the bar
(`RestroomMirror02`/`03`, 0x00107C89 and 0x00107D66-0x00107D69, x -22, z 3570): an
alpha-tested grey sheet (`BrokenGlassSheet01.dds`) with an environment map [observed].
Ours since #5910: a lit blended shape is blended as the unlit ones are, so the glass is
dimmer over a dark wall; the mirror is unchanged [hypothesis].

In the original, in `GSProspectorSaloonInterior` at hour 12, stand on the customers' side
of the bar at about x -150, y -40, face east (heading 90) and look about 25° down at the
glasses on the counter, then stand at x -230, y -130 and look east about 8° down (the
mirrors above the counter and the glasses below). Screenshot both. NVForever's frames come
from the smoke scenario `prospector-glass-clear` (`prospector_glasses.png`,
`prospector_bar.png` in `target/smoke`). Report:

- how bright a glass is against the dark back of the bar beside it (mean colour of a patch
  of glass and of the wall next to it), and whether the bottles and wall behind a glass
  show through it;
- whether the mirror shards look pale grey like NVForever's or dark, and whether a strafe
  moves bright streaks across them (the environment map);
- whether anything over the counter is a pane of glass other than these mirrors.
