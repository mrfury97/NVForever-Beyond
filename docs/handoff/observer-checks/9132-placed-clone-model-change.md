# Does SetModelPath on a placed temporary clone change the reference already placed?

Priority: P3
Needs: any save (Doc Mitchell's house in Goodsprings); xNVSE; a script or console batch
that can run `TempCloneForm`, `SetModelPath`, `PlaceAtMe`; screenshots; unattended
Spec: #9132, [temporary-scene-bases.md](../../spec-notes/temporary-scene-bases.md)
"Model change on a placed clone"

B42 Loot/Interact places one `TempCloneForm` clone again after each `SetModelPathEx`
(#9132). Ours: a reference placed after the change draws the new model, and one placed
before keeps the model it was placed with (`fnv_sim::World::temporary_scene_placement`)
[hypothesis]. Probe w6d5_29 settled only the getter: it reads the new path after the change
[observed].

In the original: clone a static (`TempCloneForm`), `SetModelPath` it to a model A,
`player.PlaceAtMe` it, then `SetModelPath` the clone to a model B that looks different and
`player.PlaceAtMe` it again, a few units apart. Screenshot both references; then leave the
cell and come back (the first reference's 3D is loaded again) and screenshot once more.
Also print `GetModelPath` on both references.

Report which model each reference draws before and after the cell reload, and the two
printed paths.

## Answer in part, 2026-12-20 (capture job o48b_clone_model_change_9132) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, the 10 official masters, save nvftest, in GSDocMitchellHouse. `TempCloneForm` of `Barrel03static`
(0x0001E009) gave base 0xFF001312. Then
`SetModelPath` to `Clutter\Junk\TireStack01.NIF` (model A), `player.PlaceAtMe` it,
`SetModelPath` to `Architecture\Urban\StreetDressing\FireHydrant01.NIF` (model B),
`PlaceAtMe` again, the two references 140 units apart.

- **Both references have the same base form**, the clone 0xFF001312, so `GetModelPath` of
  either reference's base reads **B** after the second change, the one placed under A as
  well. The same after a trip to the Prospector Saloon and back (the cell loaded anew).
- Which model each reference draws was not settled: in the screenshots (third person) the
  two references did not show at their reported positions before or after the reload.
  This needs a look at the keyboard (`prid` on each, first person).
