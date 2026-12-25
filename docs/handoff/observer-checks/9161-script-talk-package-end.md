# When does a script's Say To package to an actor go, once its line is said?

Priority: P2
Needs: Tale of Two Wastelands (or Fallout 3), a save at Fort Independence before the Outcasts' first talk; unattended after it
Spec: #9161, [packages.md](../../spec-notes/packages.md) §3

Ours: a Dialogue package given by AddScriptPackage for a talk with another actor goes on the
update its line ends, and the actor chooses its next package at once [hypothesis]. Finished
script packages of other types were seen to stay about 0.12 game hours, reading DONE
[observed: packages.md §4].

Talk to Defender Morgan so that `DefenderMorganREF` gets FFOutcastMorganYellForCasdin
(0x0A0777B5 in TTW), stay in the courtyard, and sample about 14 times a second:
`GetIsCurrentPackage` of it, `GetCurrentAIPackage`, `GetCurrentAIProcedure` and `IsTalking`
on her.

Report:
1. The seconds from the sample `IsTalking` falls to 0 to the one her package changes.
2. Whether `ProtectorCasdinREF` can be talked to right after his interview, and again later.
3. From the record (`fnvtool ai show`): does the package carry Continue If PC Near (general
   flag bit 9)?
