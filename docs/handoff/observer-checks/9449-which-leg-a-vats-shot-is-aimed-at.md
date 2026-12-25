# Which of a creature's legs does a V.A.T.S. shot at "the legs" go to?

Priority: P3
Needs: any outdoor save with a gun and some Action Points; screenshots or video, unattended if
the pointer can be placed by script
Spec: #9449, [combat-data.md](../../spec-notes/combat-data.md) §1.5,
[vats-mode.md](../../design/vats-mode.md) §17.5

V.A.T.S. has one box for all the legs of a side (a giant radscorpion has four), with one
chance [observed: capture `o50e_vats_parts_9449`]. Ours aims, in the classic
style, at the part with the lowest type (#9886), at the next one when the world hides it whole, and
leaves out a part that is gone [design for the last two].

**Answered for steps 1, 2 and 4** [observed: capture jobs `p53i_vats_legs_shots_9449` and
`p53m_vats_left_legs_9449`, 2026-12-24]: all 15 shots at the legs of the near side went to
the front leg, wherever the pointer was, and two queued attacks to the same leg; at the far side's
legs 6 of 7 did (combat-data.md §1.5). A brahmin and a Military Cyber Dog show the rule that
fits all three: the part of the group with the lowest body part type, not the nearest, nor the
first or last listed [hypothesis]. Step 3 in part:
a post or a wagon in the line of fire stopped 6 of the shots, and neither the leg nor the box's
95 % changed. A front leg wholly out of sight was not tried: the object placed to hide it did not.

With a giant radscorpion, its AI off, seen from the side at about 400 units:

1. Queue one attack on the near legs and play it with a slow, visible projectile (a plasma
   pistol, say), from the first-person view if possible. Which leg does it fly to? Repeat five
   times.
2. The same with the pointer first on the front leg, then on the hindmost, as the box is picked.
   Does the leg follow the pointer?
3. The same with a rock or post hiding the leg found in step 1. Is another leg taken, or does the
   chance fall to 0?
4. Two attacks queued on the box: the same leg twice?

Report the leg for each shot, and the box's chance beside the distance and the view.
