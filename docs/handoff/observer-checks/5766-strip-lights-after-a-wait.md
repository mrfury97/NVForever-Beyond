# Do the Strip's street-light beams stay on by day after a wait through the dusk light show?

Priority: P3
Needs: a save on the Strip (TheStripWorldNew) shortly before 20:00, outdoors; a person at
the keyboard or a scripted wait; a screenshot by day; console `sqv VStreetLighting`
Spec: #5766, [wait-menu.md](../../spec-notes/wait-menu.md) (scripts during a wait)

The quest VStreetLighting (0x00127E9D, script 0x00127E9E) turns the Strip's lamps on at
night as a light show inside the Strip: three stages, each flickering one of the parents
0x0013BAE3, 0x0013BAE2, 0x0013BAE1 on and off over about 5 s of `GetSecondsPassed`, with
`LightsOn` set to 1 only after the last stage. By day (6 < hour < 20) it disables the parents
**only when `LightsOn` is 1**, and returns otherwise [documented: `fnvtool script
decompile --form 00127E9E` of FalloutNV.esm].

Ours: the wait menu runs MenuMode blocks only, not GameMode blocks (wait-menu.md,
engineering choice), so a wait started while the show runs stops it part-way. Waiting 12
hours from 20:01 on the Strip left `LightShowMid` 1 and `LightsOn` 0 at 08:07, with
0x0013BAE3's beams enabled; the day branch then returns every run and the beams stay on
until the next night finishes the show [observed: NVForever, 2026-12-04, `sqv 00127E9D`
after `NVF_PLAY_TEST_WAIT`]. A show that finishes before the wait, and a save made after it
and loaded by day, turn the lights off as they should [observed: same session].

In the original, stand outdoors on the Strip at about 19:55, wait for 20:00 and the first
lamps to flicker, then at once wait 12 hours. Report:

- `sqv VStreetLighting` right after the wait (`LightsOn`, `LightShowStart`, `LightShowMid`,
  `LightShowEnd`);
- whether street-light beams are drawn by day, a screenshot, and whether they go off within
  a minute of play;
- the same with a sleep in a bed instead of a wait, if one is at hand outdoors.

Since #5766's fix NVForever runs each running quest's GameMode block once per waited hour,
GetSecondsPassed being the hour's seconds of play (wait-menu.md §7,
`Game::run_quests_for_waited_hour`) [hypothesis]: the show finishes in the first hours of the
night and the beams go off by day. If the original's beams go off too, that stays (and the
check can tell whether it ran the quest hour by hour or once after the wait: `LightShowEnd`).
If the original keeps them on, the behaviour is the script's own: take the per-hour quest run
out again and note it in wait-menu.md.
