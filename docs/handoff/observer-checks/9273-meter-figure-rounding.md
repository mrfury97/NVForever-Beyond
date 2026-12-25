# How does the original round the figure beside the Pip-Boy's RAD, H2O, FOD and SLP meters?

Priority: P3
Needs: a save in Hardcore mode with some rads and needs; a person at the keyboard; screenshots
and the console
Spec: #9273, [pipboy.md](../../spec-notes/pipboy.md) §5.1.3 (Status, the root's traits)

The file binds each figure's `string` with a `<copy>` of the root trait its arrow reads
(`StatsMenu/user1`, `user11`..`user13`) [observed: `menus\main\stats_menu.xml`]. NVForever keeps
the live value, fraction and all, in those traits for the arrow, takes the copy off the figure
and writes the whole number itself, half away from zero, nothing below 0.5
(`model::meter_figure`) [hypothesis: the rounding rule and the threshold for anything but 0 are
not captured].

In the original, raise the player's rads to a value with a fraction (`player.modav
RadiationRads 12.5`, then `12.4`, `0.4`, `0.6` from 0 in turn; `GetAV RadiationRads` gives the
value) and screenshot STATS > STATUS > RAD at each. Do the same in Hardcore for the three needs
(`Dehydration`, `Hunger`, `SleepDeprevation` actor values) on H2O, FOD and SLP, letting them tick
while unpaused if a co-op or console route allows it. Report, for each value, the figure shown:
whether 12.5 shows 12 or 13 (and 13.5), whether 0.4 and 0.6 show a figure, and whether any
figure ever shows a decimal point. With a UI inspector (`GetUIFloat "StatsMenu/user1"`), also
report whether the root's `user1` holds the fraction or a whole number.
