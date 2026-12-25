# Does an actor inside a trigger still get its OnTriggerLeave when it leaves while the trigger's cell is not loaded?

Priority: P2

Needs: any save that can reach Hidden Valley Bunker L1 on friendly terms; unattended
(console only); no screenshots.

Spec: #8724, `docs/spec-notes/trigger-occupancy.md` §2.

Ours [design]: an actor (not the player) inside a trigger whose cell unloads is kept as
inside. When the cell is loaded again, one still touching the volume gets no second
OnTriggerEnter, and one that is elsewhere by then gets its OnTriggerLeave on that frame.
Before #8724 the pair was dropped at the unload and the Leave never ran, which left Hidden
Valley's Paladins undressed (the dormitory's trigger 0x000E297E takes their power armour
off on the way to bed and puts it back in OnTriggerLeave) [observed in NVForever: smoke
scenario `hv-paladins-dressed`].

In the original:

1. `coc HiddenValley01`, `set gamehour to 17` (the Paladins' sleep package runs 15:00 to
   23:00). `000E2975.moveto 000E298B` and `000E2979.moveto 000E298B` (the sleep marker,
   inside the trigger). After 5 s read `000E2975.GetEquipped 000EE68D` and the same on
   000E2979 (expected 0: the trigger undressed them) and
   `000E2975.GetIsCurrentPackage HVPaladinDaySleep`.
2. `coc HiddenValley02`, `set gamehour to 23.5`, wait 5 s, `coc HiddenValley01`.
3. At once, then 10 s and 30 s later: `GetEquipped 000EE68D`, `GetPos x`, `GetPos y` and
   `GetIsCurrentPackage HVPaladinDaySleep` on both.

Report: whether they wear the armour after the return and from when (at once, or only
after walking out of the dormitory, which says they were put back inside it), and where
they stood on the return. A second run that waits in HiddenValley02 for two game hours at
the default timescale instead of setting the clock (step 2), to see whether the original
runs the Leave while the cell is away.

## Answer, 2026-12-19 (capture jobs o46a_trigger_leave_8724, o46g_trigger_away_no_clock_8724, o46h_trigger_clock_present_8724) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, 10 official base masters. The
trigger's box (`0x000E297E`): centre (2347.5, −5835), half extents 559.5 × 329, not
rotated, so x 1788..2907, y −6164..−5506. In each run only one of the two Paladins was on
`HVPaladinDaySleep` after the move (`GetIsCurrentPackage`); the other kept its armour on
throughout, so each run has one sleeper.

| Run | What changed while the sleeper was undressed | The sleeper on the return / after |
|---|---|---|
| o46a | `coc HiddenValley02`, `set gamehour to 23.5` there, back to HiddenValley01 | 000E2979 wore the armour already in HiddenValley02 (read at (2777, −5954), inside the box) and at once on the return at (2875, −5919), still inside; then walked off |
| o46g | to HiddenValley02 for 600 frames, the clock left alone (17:11, package still on), back | 000E2979 still undressed for the 30 s read after the return, walking to x 4742 (outside the box); it had walked out of the box at about 10 s, before the trip, while still on the package |
| o46h | no trip: `set gamehour to 23.5` with the player beside them | 000E2975's package ended at once (`pk` 1 → 0); it had walked out of the box at about 10 s while still on the package, and stayed undressed for the 30 s read, walking to x 5677 |

- Unloading the cell alone does not re-dress a sleeper: the package has to have ended.
- Ending the package does not re-dress one who already left the box while still on the
  package: its OnTriggerLeave ran then and found the sleep package (the script re-equips
  only when the package is neither 0E2967 nor 0E2968), and nothing runs it again. That
  matches the script.
- With the package ended while the cell was away, the sleeper was dressed **while still
  standing in the box**, and before the return was even finished (o46a). So the original
  runs the trigger's OnTriggerLeave for an occupant when the cell unloads or loads again,
  and the script then sees whatever package it has by that time [hypothesis: which of the
  two, unload or load, is not separated: at the unload the package was still on, so the
  load is the likelier; a run that reads `GetEquipped` in HiddenValley02 before and after
  the clock change settles it].

NVForever's rule since #8724 keeps the occupant as inside and gives one still touching the
volume no Leave, which leaves such a Paladin undressed: it differs. The rule that matches is
a Leave for each kept occupant on the frame the cell loads again (then an Enter if still
inside), not "no second Enter". Engine fix follows (trigger-occupancy.md §2).
