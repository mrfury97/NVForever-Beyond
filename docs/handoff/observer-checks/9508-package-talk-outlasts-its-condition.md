# Does a Dialogue package outlast its own condition while its actors talk?

Priority: P2
Needs: Tale of Two Wastelands (or Fallout 3), a save before MQ06's start in the Citadel courtyard; unattended once the player stands near
Spec: #9508, [dialogue.md](../../spec-notes/dialogue.md) §5.1

Ours: the package a talk between two actors came from is kept until the talk is over, though
the talk's own lines fail its condition; its end script runs then [hypothesis]. A script's
EvaluatePackage during the talk is obeyed at once [documented: GECK wiki].

Elder Lyons (`ElderLyonsREF`) talks to `DoctorLiRef` by `MQ06ElderTalktoLi` (0x0605FD14 in
TTW), whose condition `MQ06.LiConv == 0` fails at the first line's result. Sample about 14
times a second, for both: `GetCurrentAIPackage`, `GetIsCurrentPackage` of that package,
`IsTalking`, and `MQ06.LiConv`, `DoctorLiRef.CitadelForceGreet`.

Report:
1. The sample on which Lyons's package changes, against the last line's end.
2. The sample on which `CitadelForceGreet` becomes 1, against the same.
3. How many lines are said, and when Doctor Li turns to the player.
4. With the console, `ElderLyonsREF.evp` during her first line: does his package change at
   once, and does the talk go on?
