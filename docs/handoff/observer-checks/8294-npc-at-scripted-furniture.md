# Does an NPC use furniture whose OnActivate block does not call Activate for it, and does the block run for the NPC at all?

Priority: P2

Needs: any save; a console-written script or an extender handler; a person at the keyboard
or an unattended run over ten game hours.

Spec: #8294, [furniture.md §11](../../spec-notes/furniture.md).

What NVForever does now [design]: a sandboxing NPC, and a Sleep or Eat package's search,
pass over furniture whose script's OnActivate block reaches no `Activate` for that NPC,
read without running the block; the block is never run for an NPC, and furniture a package
names is used whatever its script.

In the original:

- (a) Attach to a chair near a sandboxing NPC (any Goodsprings settler indoors) an
  OnActivate block that only counts its runs and prints `GetActionRef`, and never calls
  `Activate`. Over ten game hours: does the count rise, does it name the NPC, and does
  `GetSitting` on the NPC ever read 3 with that chair as its furniture?
- (b) The same with the block calling `Activate` only for the NPC.
- (c) An NPC given a Travel package to that chair (location: near the chair reference),
  with block (a): does it sit?
- (d) A player-home bed (the Novac motel room's, script 0x000B5431) with an NPC sent to
  sleep in it: does the block run for the NPC?

What to report: if (a) shows the NPC sitting without the block running, the rule of
furniture.md §11 goes; if (c) shows it standing by the chair, named furniture joins the
rule; if the count rises for NPCs, the block is to be run when one sits.
