# Does B leaving the classic VATS screen on a controller also act as a control bound to B?

Priority: P3
Needs: the original with a controller, a save with a weapon and a hostile in sight;
Sneak (or Jump) moved to B in the controller's control settings if the original allows
it, else an INI `[Controls]` line doing so; a person at the controller; screenshots
Spec: #9251, [vats-mode.md](../../design/vats-mode.md) §11.8 (the Pip-Boy exception and
the controller's classic screen)

A player report: leaving NVForever's classic VATS screen with B while crouched stood the
player up; Sneak was very likely bound to B [reported: #9251]. Ours since #9251's fix: on
the controller's classic screen, the screen's own buttons (A accept, B return, Y special,
the right trigger mark) are the screen's alone while it is up and until they are let go;
no other control bound to one of them acts, V.A.T.S. itself excepted [design]. That the
original also keeps such a press from the game's controls is a [hypothesis].

**In the original**: bind Sneak to B. Crouch, open VATS on the hostile, mark nothing and
press B to leave. Report whether the player is still crouched after leaving. Then mark a
part, press B to unmark it (the screen stays), and report the stance again. If the
original lets Jump or another control be bound to A or Y, do the same with A (accept
with a mark queued) and Y (the special attack), and report whether the player jumps or
the other control acts.

**In NVForever**: the same steps; the log shows `vats mode: off (…; right click with no
marks)` with no `Crouch/Sneak pressed` line on the same frame.
