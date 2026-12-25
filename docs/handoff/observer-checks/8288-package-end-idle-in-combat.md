# Does a package's end idle play out while its actor is in combat?

Priority: P3
Needs: the base game, a job script and a short recording. Step 3 needs Tale of Two Wastelands and a save on Liberty Prime's march (MQ11).
Spec: #8288; [idles.md §15](../../spec-notes/idles.md); `engine/nvforever/src/idles.rs` (`drive`, `holds_in_place`)

NVForever now: combat breaks off any idle that poses the legs, a package's end idle too, whether the fight was on when it was asked for or not [design: owner 2026-10-31]. Liberty Prime's gate idle does not pose his legs by our rule and plays out. Whether the next package's walk breaks an end idle off is the check of #9506.

In the original:

1. Give an NPC by `AddScriptPackage` a package with an end idle that has leg tracks, one that may run in combat (its flags let the actor keep it), and `StartCombat` on an actor it can see but not reach. Let the package end. Sample `IsInCombat`, `IsIdlePlaying` and `GetCurrentAIPackage` every game loop: does the idle start, and for how long does it play?
2. The same with the fight begun half a second after the idle started.
3. At the last gate of the march, record Liberty Prime as his package 0x0A078828 ends: does `LPpylonShake` (0x0008F7BD) play to its end, and is he in combat when it starts?

Step 3 was not run on 2026-12-24 (#9874): the gate is outdoors, and in the profile with Tale of
Two Wastelands, whose saves are the owner's, a move between indoors and outdoors could write the
autosave. It needs a save of our own made with Tale of Two Wastelands, outdoors, on the march.
