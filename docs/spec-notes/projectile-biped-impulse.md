# Projectile pushes on actor ragdolls (#7844)

[observed: fnvtool esm decode --schema schemas/fnv --edid fGameplayImpulseMultBiped FalloutNV.esm -> GMST 00018940 = 0.04]

[documented: GECK wiki GetNumericGameSetting / SetNumericGameSetting]

[hypothesis] In the original game, projectile push on a biped grows with
`fGameplayImpulseMultBiped`. Zero means no push. See observer check
7844-projectile-biped-impulse.

[design] At each non-player actor projectile impact, read the simulation
world's current GMST. A script override takes precedence over the winning
record. A missing value uses 0.04. A load in the same session carries
over overrides through WorldSession. A fresh session starts from records.

[design] Multiply the existing 140 game units per second by (value / 0.04).
Stock thus multiplies by exactly one. Negative or non-finite speeds,
including overflow, give zero. Zero emits no push, so a resting body
stays asleep. This is a Rapier mapping. No vanilla
impulse curve was measured. Melee, loose objects and blasts keep their
own rules. The ragdoll receives the resulting ActorPush once.
