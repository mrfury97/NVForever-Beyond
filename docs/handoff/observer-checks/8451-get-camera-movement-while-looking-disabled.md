# Does GetCameraMovement report the mouse while a script has looking disabled?

Priority: P3
Needs: the original with xNVSE and JIP LN NVSE (the versions of the at-rest capture in
ext-unlisted-rest.md or later); a person at the keyboard with a mouse; the console; any
save in an open exterior (Goodsprings is fine). A script running every frame that prints
the two values (as in observer check 7494-get-camera-movement-while-turning).
Spec: #8451; [ext-unlisted-rest.md](../../spec-notes/ext-unlisted-rest.md),
GetCameraMovement.

What NVForever does: while a script has looking disabled (`DisablePlayerControls`, the
looking flag) the view does not turn, but GetCameraMovement still gives the turn the mouse
or right stick asks for that frame, with the order, signs and unit of a free look, and
without the pitch's limit [hypothesis: HIPControl, Weapon Idle Position Adjuster, a
ScriptRunner script read as text (#8451), disables looking and steers the weapon with the
two values; it could not work if they read zero then].

In the original, with the printing script running:

1. `DisablePlayerControls 0 0 0 0 1 0 0` from the console (looking only), close the
   console, move the mouse right, then left, then up and down. Does the view stay still,
   and do the values change as they do with looking free (observer check
   7494-get-camera-movement-while-turning)? About the same size for the same movement?
2. The same after `DisablePlayerControls` with no arguments (every control).
3. Look all the way down, `DisablePlayerControls 0 0 0 0 1 0 0`, and move the mouse down:
   does the second value still grow, or stay 0 at the limit?
4. `EnablePlayerControls`, and say whether the view jumps to catch up with the turns made
   while it was held (it should not).

Report a few printed lines for each step, and whether the view moved.
