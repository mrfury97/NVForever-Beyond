# Do One111's ammo effect and weapon mod effect changes reach the damage of a shot?

Priority: P3
Needs: a save with a modded 10mm pistol (or any gun with a mod attached) and its ammunition; One111 installed; the console; a person at the keyboard
Spec: #9205, [ext-one111.md](../../spec-notes/ext-one111.md) §4 ("In combat")

NVForever's combat takes a script's change to an ammunition effect (type, operation,
value: SetAmmoEffectTraitNumericAlt) and to a weapon mod slot (its effect and values:
SetWeaponItemModEffectAlt, SetWeaponItemModValue2) for the shots and blows that follow,
and the record's figures for anything a script left alone (`combat::session_effects`)
[hypothesis: the setters change the form itself, which the original's combat reads].

In the original: shoot an unarmoured target (a gecko) with hollow point ammunition and
note the damage (the target's health before and after, `GetAV Health`). Then from the
console, `SetAmmoEffectTraitNumericAlt AmmoEffectHollowPoint 2 3` (the damage multiplier
from 1.75 to 3: check the effect's ID first) and shoot again. Then attach the pistol's
mod and run `SetWeaponItemModEffectAlt <pistol> 1 1` (the slot to Increase Weapon Damage, which
adds the slot's value A: read it with `GetWeaponItemModValue1 <pistol> 1`), and shoot
again.

Report the damage of each shot, whether the change held without reloading the save, and
whether the Pip-Boy's item card showed the changed figures.
