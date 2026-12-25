# Does an actor killed far off fall at once, as a ragdoll or in a death animation?

Priority: P3
Needs: any save in the open Mojave with actors two or more grid squares off (the plain
east of Goodsprings, or Novac's dinosaur over the road); a person at the keyboard; a
scoped rifle; the console; screenshots or a short video through the scope
Spec: #9144, [ragdoll.md](../../spec-notes/ragdoll.md) §4 "Killed out where physics does
not reach"

NVForever loads physics outdoors in the player's square and one ring around it only (an
engineering choice), while actors further out are drawn and can be shot. A corpse out
there is laid down in its death pose from its first frame (or on its back) until physics
reaches it, then its ragdoll takes over from that pose [design, #9144]. A player's report
had such a corpse standing until they came near [observed: player report R-GUZKVBD6].
Whether the original simulates a ragdoll that far out is not known [hypothesis: it does,
in every loaded cell of uGridsToLoad].

In the original: stand still, pick an actor 2-3 squares off through the scope (`player.getpos
x`, `player.getpos y`, and the actor's `getpos x`/`getpos y` after clicking it in the
console: a square is 4,096 units), kill it (a shot, or `kill` on the clicked actor), and
watch it through the scope without moving.

Report the distance, whether it drops loose at once (a ragdoll: limbs flop, it slides
down a slope) or plays a canned fall, and whether its pose changes when you walk up to it.
