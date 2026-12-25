# Does the player stay crouched while a first-person idle plays during sneaking?

Priority: P3
Needs: any save outdoors, a person at the keyboard, xNVSE and JIP LN (for `ForcePlayIdle`
and an IDLE whose clip is a first-person one), or the mod B42 Inject (or B42 Interact or
B42 Loot), which starts one on an item's use; a short video or two screenshots.
Spec: #8917; docs/spec-notes/idles.md, "A first-person idle while sneaking".

What NVForever does now (`engine/nvforever/src/player_body.rs` `crouch_under_idle`):

- While the player sneaks, an idle on the first-person rig that does not hold the view (a
  script's, such as B42 Inject's item use, or an activation's drink) plays over the
  crouch: the sneaking clips' `Bip01 NonAccum`, 40 units down, is kept over the idle,
  even where the idle keys that node itself, so the view stays at the crouched height from
  the idle's start to its end [design, #8917; observed in NVForever before the change:
  player report R-CSSYCXFY, the view stood up a few tenths of a second in and crouched
  again as the idle ended].
- The sneaking itself (what detection reads) is not changed by any idle [observed: the
  code; no idle writes the controls' sneak].
- A scene that holds the view (movement locked by `DisablePlayerControls`, such as the
  opening's wake-up) places the view itself, crouched or not [design].

In the original, in first person:

1. Crouch (sneak), stand still, and start a first-person idle by script (`player.ForcePlayIdle
   <an IDLE whose clip lies in a first-person folder>`, or use an item with B42 Inject).
   Does the view stay at the crouched height for the whole idle, or rise to standing
   height and come back down as it ends?
2. The same while walking crouched.
3. During the idle, does the HUD's sneak indicator ([HIDDEN] / [CAUTION]) stay?
4. Press the sneak key during the idle: does the view stand up at once, or after the idle?

Report what the view did for each, with the time into the idle if it moved.
