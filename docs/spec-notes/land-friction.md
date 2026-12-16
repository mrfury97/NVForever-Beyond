# Exterior LAND friction (#7845)

[observed: Fallout_default.ini [Landscape] fLandFriction=2.5000 (Fallout: New Vegas 1.4.0.525 shipped default INI)]

[documented: GECK wiki GetNumericINISetting / SetNumericINISetting]

[hypothesis] In the original game, `fLandFriction:Landscape` controls ground friction
only on LAND terrain and changes take effect live. See observer check 7845-land-friction.

[design] Seed this key alone from the default INI beside Data, with
2.5 as the fallback. Profile INIs and tweaks take precedence, followed
by the script VM's session edits. No game files are written.

[design] Use Rapier's original collider friction multiplied by
(value / 2.5). Stock preserves the original bits. Negative and non-finite
inputs give zero. This mapping makes no claim about Havok's formula.

[design] The next physics update after a write changes the coefficient
on existing LAND colliders in both active and staged worlds. New meshes
receive the current coefficient at insertion, including meshes prepared
before the write. This does not explicitly wake sleeping bodies. Only LAND
handles participate. Static references, objects and actor volumes retain
their own materials.
