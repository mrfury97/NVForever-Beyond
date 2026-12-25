# Which `systemcolor` do the prompt's and the crosshair's tiles hold over something another owns?

Priority: P3
Needs: a person at the keyboard or an unattended capture with xNVSE and JIP LN; any save
near owned items left out in the world (a saloon's bar, a shop's counter)
Spec: #9093, [hud.md](../../spec-notes/hud.md) §14.7, [reticle.md](../../spec-notes/reticle.md) §6

The original draws the activation prompt over something another owns, and the crosshair
over it, in the crime colour, the HUD's alternative red [documented: GECK wiki
IsCrimeOrEnemy, "the red color of the crosshair or the activation prompt";
HudBarSetSystemColor, the system colour "Crime" of the prompt]. How it says that in the
tile tree is not captured. NVForever, since #9093, writes the prompt box's tiles' and the
crosshair copy's `systemcolor` with the target: 2 (`&hudalt;`) over such a target, 1
(`&hudmain;`) otherwise [hypothesis; `fnv_game::ui_hud::write` and
`ui_hud::copies::write_under`]. A mod reading those traits would see these values; the
original may colour them another way (their `red`/`green`/`blue`, a code colour outside the
traits, or the trait on `Info` or `ReticleCenter` itself).

Look at an owned item out in the world until the prompt reads "Steal", then at an unowned
one of the same kind, then away. At each step read with `GetUIFloat`:
`HUDMainMenu/Info/systemcolor`, `HUDMainMenu/Info/justify_center_hotrect/systemcolor`,
`.../justify_center_hotrect/button_text/systemcolor`,
`.../justify_center_hotrect/PCShortcutLabel/systemcolor`, `HUDMainMenu/Info/*:0/systemcolor`
through `*:8` (the divider, the figure rows and the name, hud.md §14.6),
`HUDMainMenu/ReticleCenter/systemcolor` and `.../reticle_center/systemcolor`, and
`red`, `green`, `blue` on the name tile and on `reticle_center`.

Report the values per step, a screenshot of the "Steal" prompt (which parts of the box are
red: the key, the verb, the name, the weight and value rows, the divider), and whether the
last prompt's values stay after it goes (its strings stay, hud.md §14.2).
