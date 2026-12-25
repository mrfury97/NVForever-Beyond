# Is the Transportalponder textured in third person?

Priority: P3
Needs: Old World Blues installed; a save with the Transportalponder
(`NVDLC03WeapTeleporter`, `0300E1B0` in a load order with the DLC third) in the inventory;
a person at the keyboard; the console
Spec: #9133, [first-person-textures.md](../../spec-notes/first-person-textures.md) §5

`OldWorldBlues - Main.bsa` holds the Transportalponder's textures only in their
`1stperson…` form (`1stpersonnvdlc03handteleporter.dds`, `_n`, `em`, `glow`, `spec`);
its world model `NVDLC03\Weapons\1handpistol\NVDLC03HandTeleporter.NIF` names the plain
`nvdlc03handteleporter.dds`, which ships nowhere [observed: `fnvtool bsa list`, #9133].
Ours: a texture missing from every archive and loose folder whose `1stperson` twin exists
draws with the twin, in third person and in the world alike [hypothesis: the original
shows the device textured in third person].

In the original: equip the Transportalponder, draw it, switch to third person and look at
it in the player's hand (the zoomed third-person camera helps). Then drop one
(`player.drop 0300E1B0 1`, with the DLC's load-order index) and look at it on the ground.

Report whether it shows its painted detail (dials, labels, the glow) or a plain white or
grey shape, in the hand and on the ground; a screenshot of each if possible.
