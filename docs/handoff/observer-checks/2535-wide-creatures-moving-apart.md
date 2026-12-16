# How far apart do two large creatures stay while they chase a player who backs away?

Priority: P2
Needs: a person at the keyboard (or a scripted backing-away move), god mode, a save near
Searchlight Airport's runway with the radscorpion pair of check 244; xNVSE + JIP LN for
GetDistance sampling as in capture run15b_b2
Spec: #2535, [physics.md](../../spec-notes/physics.md) §6.8 (walking creatures' widths)

Check 244 measured the pair against a *standing* player: centre spacing median 131, tenth
percentile 93, minimum 32 briefly [observed: capture run15b_b2, 2026-11-15]. It did not
measure the spacing while both creatures *move*, nor as they stop.

Ours since #2535 (2026-12-13): a creature with a skeleton BBX is kept apart at its scaled
BBX half-width everywhere, by its walking block where the character controller walks it,
by its standing block once it stops, and by `fnv_ai::apart` where it stands or walks on
the navmesh: about 113 units centre to centre for the Radscorpion (scale 0.6) and the
Giant Radscorpion (1.0) [hypothesis: the shape fits the standing spacing; the original's
shape was not seen].

In the original, with VCrTier2RadscorpionMed and VCrTier3GiantRadscorpionMed hostile, walk
backwards steadily for 10–15 s so both follow, then stand. Sample GetDistance between the
two (and each one's distance to the player) at 30 samples/s throughout. Report:

- the spacing while both chase (median, tenth percentile, minimum), and while they stop;
- whether one ever passes through the other (spacing under about 40), and for how long;
- whether they line up behind each other or spread side by side.
