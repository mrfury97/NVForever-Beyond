# What does a Dialogue package do when its actor cannot get to the other one?

Priority: P3
Needs: any save with two actors in one cell; the console; unattended
Spec: #9491, [packages.md](../../spec-notes/packages.md) §3

Ours: an actor whose walk up to another actor is stopped far short (its body has no room on
the way) opens no conversation from there. It waits, tries again after 2 to 16 s, and after
180 s sets the package aside for a game hour [design].

Give an actor a Dialogue package aimed at another actor over 1,500 units away (TTW:
MQ04MabelTalktoMartha in Tranquility Lane, with a large static placed across Mabel's way),
so that it cannot get near. Sample once a second for 5 minutes: both positions,
`GetIsCurrentPackage`, `IsTalking`, `GetCurrentAIProcedure`.

Report:
1. Whether the talk ever starts, and from how far.
2. Whether the actor goes on trying to walk, stands, or leaves the package, and when.
3. What it does once the way is free again.
