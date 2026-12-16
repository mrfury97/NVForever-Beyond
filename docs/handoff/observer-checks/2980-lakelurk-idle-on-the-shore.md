# What does an idle lakelurk on the Lake Mead shore play, and does ours find a standing idle for it?

Priority: P2
Needs: a save near Boulder Beach or another Lake Mead shore with lakelurks (or
`placeatme 00145EDB` on dry land and in water to the knees); a person at the keyboard;
screenshots; on the NVForever side, the owner's install and the game log
Spec: #2980, [actors.md](../../spec-notes/actors.md) §8.3 "A set without an idle"

Players report lakelurks standing in a T-pose until they start fighting [reported: #2980].
Ours since #2980's fix: a skeleton whose unarmed stance has no `mtidle.kf` that loads takes
its fists', crouched or swimming idle as its idle, where before the creature got no clips
at all and stood in its bind pose [design]. That this is the lakelurk's case is a
[hypothesis]: the issue reads `mtidle.kf` (sequence `Idle`, looping, 21.3 s) in
`meshes\creatures\mirelurkking\` [observed: `fnvtool actor anims`, the issue's report], so
either our reader does not load it, or the T-pose comes from elsewhere (the issue's leads 2
and 3: a non-finite base layer, `set_alert`).

**In NVForever** (the owner's install, any start near Lake Mead): in the log, the line
`actor locomotion: meshes\creatures\mirelurkking Male mt: …`. Report whether it lists
`Idle` as missing or `does not load`, and whether `Idle stood in for by …` follows; and
whether `creature_clip_missing` is above 0 in the actor summary. If `mtidle.kf` loads, the
fix here does not touch the lakelurk and the leads of the issue stay open.

**In the original**: walk up to an unaware lakelurk on dry land and one standing in shallow
water, from out of its detection range, and take a screenshot of each from the side.
Report its pose (standing on its legs, crouched, limbs out), whether it moves while idle
(sways, turns), and whether it changes once it notices the player.
