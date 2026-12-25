# Which `systemcolor` does `SneakMeter/sneak_nif` hold while a warning sneak word shows?

Priority: P3
Needs: a person at the keyboard or an unattended capture with xNVSE and JIP LN; any save
with an enemy near enough to search for the sneaking player
Spec: #9054, [hud.md](../../spec-notes/hud.md) §9 and §14.7

The original draws `[CAUTION]` and `[DANGER]` in the HUD's alternative red and `[HIDDEN]` /
`[DETECTED]` in the HUD's colour [observed: hud.md §9, the owner's screenshots]. How it does
that in the tile tree is not captured. NVForever, since #9054, writes the word's tile's
`systemcolor` with its string: 2 (`&hudalt;`) for the warnings, 1 (`&hudmain;`) for the
calm words [hypothesis; `fnv_game::ui_hud::write`]. A mod reading the trait would see
these values; the original may instead colour the word another way (its `red`/`green`/`blue`,
a code colour outside the traits, or the trait on `SneakMeter` itself).

Sneak with no one about, then near a creature until the word turns `[CAUTION]` and then
`[DANGER]`, then stand. At each step read with `GetUIFloat`:
`HUDMainMenu/SneakMeter/systemcolor`, `HUDMainMenu/SneakMeter/sneak_nif/systemcolor`,
and `.../sneak_nif/red`, `/green`, `/blue`. Report the values per word, and whether the
last word's values stay after standing (its string stays, hud.md §14.2).
