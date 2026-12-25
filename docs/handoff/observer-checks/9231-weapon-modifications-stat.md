# What raises the Weapon Modifications statistic?

Priority: P3
Needs: a save with a moddable weapon and two of its mods carried (a 10mm Pistol with
Extended Mags and a Laser Sight), a person at the keyboard, screenshots of the Pip-Boy's
General statistics.
Spec: #9231, [misc-stats.md](../../spec-notes/misc-stats.md) §3.

NVForever counts one Weapon Modifications (misc stat 33) for each mod the player attaches
from the Pip-Boy's mod menu, nothing for taking a mod off, nothing for an attach that
fails, nothing for mod flags a script sets [hypothesis: by the name].

In the original:

1. Read Weapon Modifications in the Pip-Boy (STATS, General).
2. Attach Extended Mags from the Pip-Boy; read the statistic again.
3. Take the mod off; read it again.
4. Attach it again; read it again (does putting the same mod back count once more?).
5. If a workbench or vendor can attach mods in the run, try that too.

Report the value after each step.
