# How long does the reference PlaceAtMe returns for an explosion stay?

Priority: P3
Needs: unattended; no particular save; xNVSE and JIP LN
Spec: #9550, [ext-showoff.md](../../spec-notes/ext-showoff.md) (the blast's live reference)

Ours since #9550: the reference PlaceAtMe returns for an `EXPL` is the blast's own live
reference (the one GetHitProjectile gives), is deleted a frame after the blast, and is in no
save [hypothesis].

In a test cell, with an actor in reach:

1. Set a ref variable to `actor.PlaceAtMe GrenadeFragExplosion 1`. In a SetOnHitEventHandler
   function on the actor, log GetHitProjectile beside it: the same FormID?
2. Each frame for 10 s after, log `IsFormValid`, `IsReference`, `GetDisabled` and
   `GetBaseObject` of the variable. On which frame, or after how many seconds, does each
   change? Repeat with an explosion with a longer effect (a radiation or fire one).
3. Place one every frame for 10 s, save 5 s later, and compare the number of created
   references (0xFF......) of an `EXPL` base in the save with one saved before.
4. Load that save and log the variable again.
