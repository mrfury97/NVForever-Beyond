# Where does the original's protectron head hit volume lie: does a shot at the glass dome count as a head hit?

Priority: P3
Needs: a save near protectrons (the Mojave's Repconn test site or Big MT's
`NVDLC03CrProtectronLvlRespawn`); a person at the keyboard; JIP LN for `GetHitLocation`
in an OnHit handler, or VATS percentages; screenshots
Spec: #9131, [combat-rules.md](../../spec-notes/combat-rules.md) §12, "A model on a
creature's head bone"

Ours since #9131: a creature's head part gets one more capsule fitted to the box around a
model hung on its head bones, here the protectron's dome (`blowawaydome.nif` on
`Bip01 Head`), and the torso's capsule stops below it [hypothesis]. Before, the head was a
thin capsule around the head bone and the torso, as wide as the robot's ragdoll body,
took shots at the dome [observed: player report R-S6NKX678, 7 hits all Torso or Right
Arm].

In the original, with a scoped rifle from the front, the side and from above, fire single
shots at: the top of the dome, its middle, its lower rim where it meets the body, the
face plate below it, and the upper body just under the rim. For each shot write down the
hit location (`GetHitLocation` from an OnHit handler: the BodyLocation number, Torso 0
and Head 1 among them), and whether the dome is blown away. In VATS, note the Head and Torso percentages and where the Head target sits
on the model (a screenshot).

Report which aims are head hits and which torso hits, and whether the dome's lower rim
or the face plate counts as the head. Compare aim for aim with NVForever after.
