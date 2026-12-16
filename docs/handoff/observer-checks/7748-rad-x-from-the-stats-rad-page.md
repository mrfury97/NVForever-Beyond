# Does the Pip-Boy's STATS > Status > RAD page use a Rad-X when its hint is pressed?

Priority: P3
Needs: any save with at least one Rad-X and one RadAway in the inventory (the `nvfstrip`
save with both added through the console will do); a person at the keyboard, and a
controller for the second half if one is at hand; screenshots or a short video.
Spec: #7748, docs/spec-notes/pipboy.md (Status, the hints; and the table of the tile page's
hint `target`).

**NVForever now.** On RAD only RadAway's hint is lit and used: A, or a click on its hint,
uses one carried RadAway and stays on the page; the Rad-X hint ("Rad-X X)") is drawn but
always dim, and neither X nor a click on it does anything
(`engine/nvf-play/src/pipboy/stats/model.rs` `Hints::new`, test
`radaway_is_lit_while_carried_and_rad_x_never`) [design: #1899]. The menu file places a
`stats_radx_button` with the key setting `sPCMenuHintX` beside `stats_radaway_button`
(`engine/nvf-play/src/tiles/stats_menu.rs`, `HINT_BUTTONS`, `HINT_SETTINGS`) [documented:
the file's tree], but the file only places and labels the hints; what a press does is the
game's code, not the file, so it does not answer the question. No spec note or GECK wiki
page in the repository says either way. A player reported that Rad-X cannot be used from
there while RadAway can (report R-X4MZ4SD9) [observed: a player's report on NVForever,
not the original]. In the original the X hint using a Rad-X as A uses a RadAway is
[hypothesis].

**Steps in the original.**

1. Note the counts of Rad-X and RadAway carried, and Rad Resistance on STATS > Status > RAD
   (screenshot).
2. On RAD, look at the Rad-X hint: is it drawn as bright as RadAway's, or dim? (screenshot)
3. Press X on the keyboard. Note whether a Rad-X is used (the count drops, the consume
   sound plays, Rad Resistance rises, "Rad-X" appears under EFF), and whether the page
   stays on RAD.
4. Click the Rad-X hint with the mouse and note the same.
5. With a controller, if at hand: press the button the hint shows (Xbox X) and note the same.
6. Drop or sell every Rad-X, come back to RAD, and note how the hint is drawn with none
   carried and what X does then.
7. For comparison, do 3 and 4 with RadAway's hint (A).

**Report.** Whether X, a click and the controller button each use a Rad-X on RAD; whether
the page stays on RAD; how the hint is drawn with Rad-X carried and with none; and anything
shown when the press does nothing (a message, a sound).

**What follows.** If the original uses Rad-X from there: the Rad-X hint is lit while one is
carried and its key and click use one as RadAway's do, with a test (`Hints::new`,
`stats::use_hints`, `stats::hint_pressed`). If it does not: the hint stays dim and
`Hints::new` cites this answer.
