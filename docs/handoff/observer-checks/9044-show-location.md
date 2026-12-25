# Where does the Quests tab's Show Location put the World Map?

Priority: P3
Needs: a save with two running quests, each with an objective target (one indoors, e.g.
"Talk to Sunny Smiles in the Prospector Saloon"), and one with several objectives
targeted; a person at the keyboard and with a controller; screenshots.
Spec: #9044, docs/spec-notes/pipboy.md (the hints, "Show Location").

NVForever now [hypothesis: the owner's play of the original, player report on #9044]:
Show Location (X, or the hint's click) on Quests turns to the World Map centred on the
selected quest's first objective target shown and not done, draws that quest's markers
beside the active quest's, and puts the highlight box on the target. A target indoors is
shown at the door outdoors into its interior. The selected quest does not become the
active one. A quest with no target leaves the map where it was.

In the original:

1. Select a quest that is not the active one and press Show Location. Is the map centred
   on its target? Is its marker drawn? Does the quest become the active one (check the
   Quests list and the compass afterwards)?
2. A quest whose target is indoors: is the map on the door outdoors into the interior?
3. A quest with several objectives targeted: which target is the map on?
4. Where is the highlight box, and what does its label say?
5. A quest with no target (or one in another worldspace's map): what happens?
