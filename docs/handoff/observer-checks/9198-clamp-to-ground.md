# Where does ClampToGround put a reference, and what does it do with no ground below?

Priority: P3
Needs: any exterior save with JIP PP LN; a person at the keyboard (console); a screenshot
Spec: #9198, [ext-jippp.md](../../spec-notes/ext-jippp.md) §2 (ClampToGround)

JIP's ClampToGround puts the calling reference on the ground below it [documented: the
page]. Ours: the engine takes the requests right after the scripts ran, and puts the
reference's **origin** on the first collision straight below it (from 2 units above the
origin, its own collision left out), as SetPos would move it
(`nvf_play::script::apply_clamps`, `PhysState::clamp_ground`) [hypothesis: the origin,
not the bottom of its model]. A reference outside the loaded cells, or with nothing under
it, stays where it is, and its request is not kept for later [design].

In the original, from the console:

1. Click a crate (its origin is near its base) and a lamp or another object whose model
   hangs below its origin, if one is at hand. `SetPos Z` each 200 units up, then
   `ClampToGround`. Read `GetPos Z` before and after, and the ground's height there
   (`player.GetPos Z` standing on that spot). Is the reference's origin at the ground, or
   does its model's bottom touch it (origin higher than the ground)?
2. `SetPos Z` a crate 2000 units under the terrain (no ground below it) and
   `ClampToGround`: does it move (up to the surface, or anywhere)?
3. Before step 1's ClampToGround, `GetPos Z` in the same console line after the call:
   does the new height show at once (in the same frame) or only on the next?

Report the heights read, and a screenshot of the crate and of the hanging object after
the call.
