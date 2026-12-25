# Do overlapping explosion shakes add up, or does the strongest one lead?

Priority: P3
Needs: Mothership Zeta (the bridge battle) or a console test; a person at the keyboard;
video of the view.
Spec: #9055, docs/spec-notes/camera.md §6

NVForever now shakes the view as hard as the strongest shake under way; overlapping
shakes do not add up [hypothesis: #9055]. The strengths and lengths are ours [design].

In the original:

1. Stand in an open spot and run, in the console, `player.placeatme <a grenade
   explosion> 1` once, then the same line bound to a key and held (or repeated quickly
   ten times within half a second).
2. Compare the view's shake: is the repeated one visibly stronger than one explosion, or
   the same shake held for longer?
3. If Mothership Zeta is at hand: on the bridge during the ship battle (`DLC05BridgeLD`
   stage 51), how strong is the view's shake, does it last the whole minute of the
   rumble, and does it stop when the rumble ends?

Report: one or the other for step 2 (a video of each), and step 3's shake by eye
(gentle tremor, strong, violent) and how long it lasted.
