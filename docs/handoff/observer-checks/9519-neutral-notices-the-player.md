# Does a neutral that only half-notices the player change the sneak word or GetPCDetectionState?

Priority: P2
Needs: a save beside one neutral NPC with no hostile about (Doc Mitchell's house),
unattended with JIP LN's functions
Spec: #9519, [hud.md](../../spec-notes/hud.md) §9,
[jip-traits-4.md](../../spec-notes/jip-traits-4.md) §10

Ours since #9519: the sneak word and GetPCDetectionState are one rule
(`Game::player_sneak_state`), and a neutral whose detection value is between -20 and 0
leaves them at `[HIDDEN]` and 0 [hypothesis]. Known: with a lone hostile the function read 1
as long as the Alert lasted, also with the player hidden again [observed:
alert_quick_drop_10, npc-behaviour-compare.md §17.2].

In the original, the player sneaking beside the neutral:

1. `ForceActorDetectionValue -10` on the neutral for 15 s: log GetPCDetectionState,
   GetDetected and GetDetectionValue twice a second; a screenshot of the word.
2. The same with 50, then with -100.
3. Repeat 1 and 2 standing: does the function read the same without the word on screen?

Report the function's value and the word for each forced value.
