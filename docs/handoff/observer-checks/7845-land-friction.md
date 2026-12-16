# Which surfaces does fLandFriction affect, and when does a change take effect?

Priority: P3
Needs: a person at the keyboard, console, video and a save near a bare hillside and a sloping static ramp
Spec: #7845, [land-friction.md](../../spec-notes/land-friction.md)

[design] NVForever changes friction on exterior LAND at the next physics
update. Placed static objects keep their own material.

1. In the original game, record `GetNumericINISetting fLandFriction:Landscape`.
   Drop the same loose item from a fixed point on the hillside and then on
   the ramp. Film each run against fixed landmarks.
2. Enter `SetNumericINISetting fLandFriction:Landscape 0` and check the
   value again. Repeat both drops without leaving the cell. Repeat with
   2.5 and 10, keeping each starting position and orientation fixed.
3. For each value repeat after leaving and returning to the cell, then
   after loading the save. Read back the value before each trial so a
   reset is distinguishable from a delayed effect. Restore the initial value.

Report:
- distance and time to rest on each surface for each value, including no change;
- whether sliding changes on terrain alone or also on the static ramp;
- the first point at which a change appears and which values survive reload.
