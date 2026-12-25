# Does Amata get through the locked Overseer's office door in "Escape!"?

Priority: P2
Needs: Tale of Two Wastelands; a save in Vault 101 during "Escape!" (CG04) before Amata shoots the officer, the Overseer's office door still locked; the console; unattended (read positions, packages and the door's state).
Spec: #6065; docs/spec-notes/navmesh.md ("Door locks"), docs/spec-notes/doors.md §5.2

NVForever now [observed: `fnvtool esm decode`, `script decompile`, TTW load order; player
report R-2N862H23's log]: after Amata shoots the officer, `CG04AmataCower` (Fallout3.esm
PACK 0x0002E0B3, Travel, Always Run, CG04 stage 38 done and under 200) sends her to a
place behind `CG04OverseerOfficeDoorREF` (TaleOfTwoWastelands.esm REFR 0x06053992, opens
in place, lock level 0 "Very Easy", key 0x0002E0B4 the Overseer's, no owner). She never
carries the key; no script of the load order unlocks or opens the door. The door's own
script (Fallout3.esm SCPT 0x0008F77F) is a `Begin OnActivate` block that calls `Activate`
only when the action reference is the player, with no `else Activate` for anyone else.
So two of our rules each close the way to her: the lock without its key, and the block
that does not activate the door for an NPC (doors.md §5.2, [hypothesis]: 111 doors of
FalloutNV.esm carry an explicit `else Activate` for NPCs, which only matters if the block
runs for them). Her walk is set aside as out of reach and she sits back down in her chair
(her next package).

In the original:

1. Before the shot, read `053992.GetLocked`, `053992.GetOpenState` (TTW load order:
   use the door's load-order FormID) and Amata's position.
2. Let the scene run: Amata shoots the officer. Every 2 seconds for 30 seconds, read
   Amata's `GetPos x/y/z`, `GetParentCell`, `GetCurrentAIPackage`, and the door's
   `GetLocked` and `GetOpenState`.
3. Does she (a) go through the door into the office (does the door open, does it stay
   locked), (b) run to the door and stop there, (c) stay or sit where she was, or
   (d) get there another way (a teleport, another door)?

Report the positions, packages and the door's state at each sample. If (a), say whether
the door's lock reads 0 afterwards; if (a) or (b), the answer also settles whether an
actor's walk stops at a door whose block refuses it (doors.md §5.2).
