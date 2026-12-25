# When does a Goodbye, Run Immediately line between two actors run its end result?

Priority: P3
Needs: Tale of Two Wastelands (Fallout3.esm), a save in Megaton before telling Lucas Simms
about Mister Burke (The Power of the Atom), a person at the keyboard, video with sound;
a second run for the Fallout: New Vegas control needs no add-on
Spec: #3407, [dialogue.md](../../spec-notes/dialogue.md) §3.6 Run Immediately

Ours since #3407: in a conversation between actors, a line with both Goodbye and Run
Immediately runs its begin result as it starts and its end result when it is over, or as
it is cut short; every other Run Immediately line runs both results as it starts
[hypothesis, from the owner's report of the original in #2235: "Burke answers him and then
turns on Simms"; the flag's only description, GECK wiki Category:Dialogue, places the
results at conversation generation, `game::end_waits_for_line`].

**Burke.** Load the save, tell Simms about Burke and follow Simms into Moriarty's saloon.
Record from Simms' first line to the shot. Report:

1. whether Burke's last line (INFO 0x0603DA1A, about 9 s of voice, Goodbye and Run
   Immediately; its end result sets `MS11.battle` to 2) is heard to its end before Burke
   gets up, draws or fires, and the time from the line's start to Burke getting up and to
   the shot;
2. in a second run, `battle` in the console's `ShowQuestVars MS11` (`sqv MS11`), opened
   while Burke is still speaking, about 2 s into his line: 1 means the end result has not
   run yet, 2 that it ran as the line started.

**Control.** If question 2 reads 2 (the end ran at the start) while the line is still
heard to its end, the original holds the speaker some other way and the rule in §3.6 is to
be moved there. A non-Goodbye case for comparison, if one is found among Fallout: New
Vegas's Conversation lines with Run Immediately and an end result (`PrimmNCRSheriffConvo`,
`NCRCFMeyersDeputySpeech`; #1592 listed five), read the variable its end result sets in
the same way during the line.
