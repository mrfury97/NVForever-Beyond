# Are bodies that an OnLoad KillActor dismembers already in pieces when the room appears?

Priority: P3
Needs: unattended with video (60 frames a second or more) from the loading screen on; a save outside the room
Spec: #9164, [dismemberment.md](../../spec-notes/dismemberment.md) §5 "Dressing a room"

Some rooms hold markers with the script `GenericBipedRandomMultiDismembermentSCRIPT`
(FalloutNV.esm SCPT 0x000C0B09), whose OnLoad block calls KillActor with random limbs on the
bodies linked to them. A player saw those bodies explode just after the loading screen in
ours (Andale's basement, `AndaleTheSmithsBasement`, on a Tale of Two Wastelands load order).
Ours now takes the limbs under the loading screen's picture, exploded where the part can
explode, with no blast, sound or thrown pieces [design].

Pick a room with such a marker (`fnvtool` lists the references whose base has that script)
that the save has never entered. Enter by its door, the bodies in view from it, and record:

1. whether any frame after the loading screen shows a body whole that is in pieces later;
2. whether an explosion, its sound, blood spray or flying pieces are seen or heard;
3. where the pieces of gore lie once still, and how far from their body;
4. for each body and each location 0 to 14, `IsLimbGone` and (xNVSE with ShowOff or ITR)
   `GetLimbGoneType`: severed or exploded.

Then leave, come back and say whether anything of it plays again. The same four answers for
a room entered with `coc` instead of its door are worth having if they differ.
