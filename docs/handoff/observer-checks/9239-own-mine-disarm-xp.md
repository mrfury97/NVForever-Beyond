# Does disarming a mine the player put down give XP, Mines Disarmed or challenge progress?

Priority: P3
Needs: any save with a Bottlecap Mine (or Frag Mine) in the inventory; a person at the keyboard; screenshots of the XP shown and of the Pip-Boy's Mines Disarmed stat
Spec: #9239, [experience.md](../../spec-notes/experience.md) §2 ("Disarmed mine") and §8

Documented sources say only that `iMineDisarmExperience` (5 in FalloutNV.esm) is given "on a
successful deactivation" of a projectile that Can be Disabled [documented: GECK wiki
Projectile]. A player report (R-PX6P2Z7Q) showed NVForever giving the XP, Mines Disarmed and
the Disarming Personality challenge for a Bottlecap Mine the player had thrown 3 s before,
so place, disarm and pick up farmed them. Ours now: a mine whose placer is the player (the
reference's owner, set when the player puts it down) gives none of the three when the
player disarms it; a mine an NPC or a plugin put down gives them as before
(`Game::run_default_activation`, the Disarmed outcome) [hypothesis].

In the original: note the XP and the Pip-Boy's Mines Disarmed (Data, General Stats). Put
down a Bottlecap Mine, step back, crouch and activate it to disarm it. Read whether an XP
gain shows, then the XP total and Mines Disarmed again. If a Disarming Personality challenge
is open, read its count before and after too.

Report: whether XP was given (and how much), whether Mines Disarmed rose, and whether the
challenge count rose, each with a screenshot.
