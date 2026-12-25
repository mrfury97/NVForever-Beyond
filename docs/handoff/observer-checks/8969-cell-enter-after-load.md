# Does Lutana's OnCellEnter run for the cell a save loads into, and after a new game's first cell?

Priority: P2

Needs: any save outdoors and any save indoors; xNVSE with JIP LN (which carries Lutana's
functions); unattended (console only); no screenshots. Desert Natural Weathers optional.

Spec: #8969, `docs/spec-notes/ext-lutana.md` §10 (OnCellEnter, OnCellExit).

Ours [hypothesis]: the first frame the player is in a cell after a game starts or a save
loads sends OnCellEnter with that cell and no OnCellExit, as if the player came from no
cell (`fnv_extender::nvse_lu3`, `Game::lu3_tick`). Before #8969 nothing was sent until the
player crossed a cell border, so Desert Natural Weathers, which sets its quest's
`CurrentWorldspace` only from its OnCellEnter handler (registered in `Begin MenuMode 4`
under `GetGameRestarted`), had its weather shuffle (Shift+Backslash) do nothing after a
load [observed: player report R-EFBM8TBS, the plugin's script source].

In the original:

1. From the main menu, before loading, open the console and register a handler that
   counts and records its argument (a script file compiled with CompileScript, as the
   `wave4c` probes do):
   `SetEventHandler "OnCellEnter" rCe` where the handler runs
   `Player.AuxVarSetFlt "ce_n" ((Player.AuxVarGetFlt "ce_n") + 1)` and
   `Player.AuxVarSetRef "ce_c" rCell`; the same for `OnCellExit` with `cx_n`.
   (A handler registered in the main menu stays across the load, as DNW's does. The
   names have no `*`: a temporary AuxVar is cleared by the load; one the save does not
   hold reads 0 after it, so the count is the handler's alone.)
2. Load the outdoor save. Without moving, after 2 s read `Player.AuxVarGetFlt "ce_n"`,
   `Player.AuxVarGetRef "ce_c"`, `Player.GetParentCell` and `Player.AuxVarGetFlt "cx_n"`.
3. The same with the indoor save, and once more loading a save from inside a game
   (Pause → Load), not from the main menu.
4. Start a new game (or `coc` from the main menu) and read the same after the first cell.

Report: for each, whether OnCellEnter ran (count 1 or 0), with which cell, and whether
OnCellExit ran. A load from inside a game may send OnCellExit for the cell left: say so.
