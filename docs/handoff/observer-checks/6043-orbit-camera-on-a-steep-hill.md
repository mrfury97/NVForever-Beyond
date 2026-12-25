# Where does the camera go when it is circled into a steep hillside?

Priority: P3
Needs: the original; a person at the keyboard with a mouse; any save outdoors near
Goodsprings; a screenshot at each step, or a video.
Spec: #6043; the answer goes into [controls.md](../../spec-notes/controls.md).

**Answered** [observed: capture jobs `p53h_orbit_look_6043` and `p53j_orbit_hill_6043`,
2026-12-24]: the camera comes nearer along its line, at once, and is neither lifted nor put
through the ground; straight uphill with the view level it keeps about 100 of its 126 units, and
the player stays drawn. Held in by the hill it stays 9.5 to 12 units off the slope; no floor at
the feet and no tilt limit was seen. The numbers for every step: controls.md §3.1. Not tried: zoomed out further.

What NVForever does now: a ray goes from a point at the player's head sideways to the
shoulder, then back along the view, and the camera stops just before the first thing it
hits [observed: the code, `nvf_play::control::place_camera`]. On a hillside of about 46° at
(-78361, 1413, 8613) in WastelandNV (cell 0x000DAEBF; uphill is heading 332°), with Toggle
POV held and the camera circled round, the spot it wants lies inside the hill, so it is
drawn in along that line: to about 100 units with a level view on a plane of that slope, 74 at
the nearest tilted low, 6 to 8 off the slope (controls.md §3.1), not to the player's hat as this check first said. The point it follows never lags
more than about 25 units behind the feet, and only in the first 0.2 s of a run [observed:
per-frame probe, main at 7b6e3bbb1, in the comment of 2026-12-05 on #6043]. A player took
that for the camera coming away from the body.

In the original, in third person at that spot, zoomed out to the usual distance:

1. Stand facing uphill, hold Toggle POV and circle slowly until the camera is on the uphill
   side of the player. Stop there.
2. From there tilt the camera down slowly, so that it would go into the ground.
3. Run uphill with the button held and the camera left in that place, for about 3 seconds.
4. The same without holding the button (the camera behind the player), up and then down.

Report for each step: whether the camera comes nearer to the player along its line, is
lifted over the slope with its distance kept, or goes through the ground; how near it comes
at the nearest, and whether the player's body is still drawn then; whether it moves there at
once or over a moment, and the same on the way back out.
