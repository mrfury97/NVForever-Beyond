# Which rank does a challenge perk's message name, and does AddPerk return it?

Priority: P3
Needs: any save with the console; a person at the keyboard; a screenshot of the message
Spec: #9168, [challenges.md](../../spec-notes/challenges.md) ("The rank in a challenge perk's message")

The challenge reward scripts set a variable to `player.AddPerk <perk>` and pass it to the
ShowMessage that names the perk's rank [observed: FalloutNV.esm SCPT 0x0015EABB, Animal
Control]. Ours: AddPerk returns the rank the player holds after the call, so the first
Animal Control reads Rank 1, the second Rank 2, the third Rank 3
(`fnv_game::functions::player::add_perk`) [hypothesis: from the scripts' use; the GECK
wiki names no return value]. Before #9168 every such message said Rank 0.

In the original: complete the Animal Control challenge once (or, from the console,
`player.AddPerk` of a three-rank perk inside a script: `set` a quest variable to it and
`ShowVar` it). Read the message's rank; complete it a second time if you can and read it
again.

Report the rank each message names (a screenshot), and, if tried, the value the console
script's variable held after each AddPerk (and after a call at the last rank).
