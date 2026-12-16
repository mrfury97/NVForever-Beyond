# What do GetCameraMovement's two out-variables hold while the player turns?

Priority: P2
Needs: the original with xNVSE and JIP LN NVSE (the versions of the at-rest capture below
or later); a person at the keyboard with a mouse; the console; any save in an open
exterior (Goodsprings is fine). A script running every frame that prints the two values
(a quest script with a short delay, or the probe of
`tools/capture/nvse/catalogs/wave6d4_camera_movement.json` run in a loop).
Spec: #7494; [ext-unlisted-rest.md](../../spec-notes/ext-unlisted-rest.md),
GetCameraMovement.

What is known: at rest the function returns 0 and writes `(0.0, 0.0)` [observed: probe
`w6d4_14_get_camera_movement_outvars`, ext-unlisted-rest.md]. What NVForever writes while
the look input turns the view: the first variable the turn about Z of the last frame
(growing to the right), the second the turn about X (growing looking down), in radians; a
script's own SetAngle is not in it [hypothesis: read from B42 Recoil's use of the two
values and its thresholds (Nexus `#90536`, version 0.5, its user-defined functions
`ApplyRecoil`, `ApplyReturn` and `OnFire`; ext-unlisted-rest.md), no capture of a moving
camera].

In the original, with a script printing both values every frame (and the frame time,
`GetSecondsPassed`, so a per-frame value can be told from a per-second one):

1. Stand still, then turn right slowly with the mouse for about a second, and stop.
2. The same turning left.
3. Look up slowly, then look down slowly.
4. Turn right fast (a flick), then left fast.
5. Turn right while looking up at the same time.
6. Optional: in a menu (Pip-Boy open), and right after a script `SetAngle Z` on the player
   (`player.setangle z 90` from the console), print the values once more.

Report for each step a few printed lines: which variable changes for the heading and which
for the pitch, their signs for right/left and up/down, and their size against the turn
(degrees or radians, per frame or per second: compare a known turn, such as a quarter turn
of about 90 degrees over a counted number of frames, with the sum of the printed values).
For step 6, whether a menu frame or a script's SetAngle shows up in them.
