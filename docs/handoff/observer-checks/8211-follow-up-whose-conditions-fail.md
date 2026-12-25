# Is a line's only follow-up said when its conditions fail?

Priority: P2
Needs: a save that can `coc`; xNVSE. A person at the keyboard, or the dialogue captures.
Spec: #8211; docs/spec-notes/dialogue.md §3.4

NVForever now: after a line, the first of its follow-ups (TCFU) whose conditions hold is said; with none, the choices are offered [hypothesis]. The rule was read from lines that list several follow-ups told apart by conditions.

It decides how Contreras's supplies end (`VFreeformMcCarran` 0x000E7363) [observed: the records, walked with `fnvtool dialogue talk`]:

- His line 0x000F8D49 is offered when the Ranger Keller (`KellerREF` 0x000FBC4B) was killed, and also when Keller took Contreras's offer. Its one follow-up, 0x000FCD55, gives the unique rifle, sets `iSuppliesStatus` to 5 and hands over the stash, and has the condition GetDead on `KellerREF` equal to 1.
- So in NVForever the reward comes only with Keller dead. After the peaceful deal Contreras says 0x000F8D49, the topics come back, and `iSuppliesStatus` stays 4.

In the original, beside Contreras (cell `CampMCTermInt04`), with these set by console on a save where he has been met: `iSuppliesStatus` 4, `iNCRAgent` 3, `iSuppliesNCRAgentStatus` 1, Keller alive:

1. Pick the topic that tells him the Ranger will work with him (`VFreeformMcCarranSupplyOfficerContrerasTopic032`). Is 0x000FCD55 said after 0x000F8D49, and is the rifle (0x000F062B) given?
2. Reload, kill Keller, set `iNCRAgent` 5 and `iSuppliesNCRAgentStatus` 3, and pick it again (the control: it should be).
3. With `iNCRAgent` 2 and `iSuppliesNCRAgentStatus` 1, what Keller's own deal lines (0x000F2466, 0x000F2708) leave behind: is there any topic with which Contreras can be told? By the records there is none: every topic his greeting offers that reads `iNCRAgent` asks for 1, 3 to 5, or 6.

If 1 says yes, a sole follow-up is said whatever its conditions, and `Game::next_follow_up` has to change for every line.
