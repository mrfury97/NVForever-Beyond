# How much do an NPC's eyes move while it talks in dialogue, and while it listens?

Priority: P3
Needs: a save before a conversation with a human NPC in a close-up (Doc Mitchell in
Goodsprings, Sunny Smiles in the Prospector Saloon); a person at the keyboard; a video of
two or three lines at 30 frames a second or more, the face filling the dialogue view
Spec: #8645, [lipsync.md](../../spec-notes/lipsync.md) §5.3 "while the actor talks"

Ours since #8645 [design]: while an NPC says a line, and while it faces the player in a
conversation listening, its eyes jump every 0.3 to 1.5 s between points about 2.6° to
either side and 3.3° below (the player's eyes and mouth), hold between the jumps, and
about one jump in eight looks away (5° to 10° to a side) for 0.4 to 1 s; this is added
to the line's own `.lip` Look channels, which reach about 4° at most [observed: lipsync.md
§3.1, §3.3]. Before, the eyes moved only by those channels during a line and looked
fixed [observed: owner report, #8645].

**In the original**: talk to the NPC and let two or three lines play without choosing a
reply, then wait a few seconds on the reply list. Report, from the video, frame by frame
where needed:

- whether the irises move during a line beyond what the head's nods carry with them;
- if they do: about how often they jump, how far (a fraction of the iris's width, or
  against the eye's corners), whether they rest between jumps or drift;
- whether the NPC ever looks away from the player and back, and how long it stays away;
- whether the eyes move while the reply list is shown and the NPC is silent;
- how often it blinks while talking (the `.lip` files carry a blink about every 3.2 s).
