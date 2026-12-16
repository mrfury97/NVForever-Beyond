# What colour is a radscorpion's blood on the ground and on rock?

Priority: P3
Needs: any save near radscorpions in daylight (the rocks south of Goodsprings); a person at
the keyboard; close screenshots
Spec: #6976 (docs/spec-notes/impact-decals.md §2, `engine/nvforever/src/decals.rs` `decal_tint`)

Bug blood uses `BloodSpoutBugData` (IPCT 0x000B549D), ant blood `BloodSpoutAntData`
(0x00031DE6): both the texture set `DecalBloodSplatter01` (`Decals\FXBloodSplatterDecals01.dds`,
grey 38 to 74 where opaque, median 49), with the DODT colours (241, 255, 193) and
(255, 245, 176). Their sprays (`Gore\BloodSprayLimbBug01.NIF`, `MPS\MPSBloodBugSplat01.NIF`)
are unlit particles of colour (244, 255, 184) over white or mid-grey textures
[observed: `fnvtool esm decode` of the two IPCTs (their own DODT colours) and of the
TXST `DecalBloodSplatter01`; the texture's greys as in observer check
5447-blood-decal-colour; the two spray meshes and their textures read out of the game's
archives with fnvtool, the command not recorded by the session that read them]. So the
data gives the decal and the spray nearly the same pale lime colour; how pale the
original draws the decal is unknown.

Ours since #6976: the decal keeps the DODT colour's hue but is no lighter than the human blood
(its strongest channel at most 170 at the texture's brightest texel), so bug blood reads as an
olive green, about sRGB (110, 118, 86) at the median texel before lighting [design].

In the original, kill a radscorpion with a rifle on rock and on sand at noon, and shoot a
giant ant the same way. Screenshot the blood on the ground and rock close (within 150 units)
next to the spray while it shows. Report:

- the decal's colour: pale cream or white, pale lime like the spray, olive or dark green, or
  dark grey;
- whether it is lighter or darker than the rock or sand under it;
- the ant blood's colour the same way.
