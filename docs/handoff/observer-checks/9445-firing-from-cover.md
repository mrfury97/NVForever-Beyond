# How loud is a gunshot to a hostile that cannot see the shooter?

Priority: P2
Needs: the original with the console; a save with a hostile NPC and cover the player can
fire past without being in the NPC's line of sight (a corner, a doorway in an interior,
a rock outdoors); a Normal-level and a Loud-level weapon; a person at the keyboard
Spec: #9445, [detection.md](../../design/detection.md) §2 and §11 (sound cover)

Ours: sound reaches a detector with no line of sight to the target ×
`fSneakSoundLosMult` (0.1 when the load order does not set it), on top of the distance
falloff [documented: `crates/fnv-game/src/detection.rs` `Settings`; detection.md §11].
At 2100 units indoors a shot heard through cover keeps about 0.26 % of its sound. Whether
the original cuts sound through cover this hard is a [hypothesis].

**In the original**: sneak behind the cover, out of the NPC's line of sight
(`<npc>.GetLineOfSight player` 0), at about 500, 1000 and 2000 units. Fire into a wall
or the ground away from the NPC, one shot every 2 s. After each shot read
`<npc>.GetDetected player`, `GetDetectionLevel` if there, the sneak word and whether it
comes to look. Report the shots it takes at each distance, for each weapon.

**In NVForever**: the same steps; compare the detection lines' `sound` term shot for
shot.
