# With MAPMO's StatsMenu, does EFF show its rows, and where does its list put row 0?

Priority: P3
Needs: TTW (or FNV) with MAPMO and the UI mods of reports R-M6ENPGHP and R-MG7627AA,
hardcore on, a save with at least one effect on the player (a drink, a meal, Well Rested),
a person at the keyboard and a controller, screenshots; then the same save in NVForever.
Spec: #8719; docs/spec-notes/pipboy.md §5.1.3 (`stats_effects_container/height`).

What NVForever does now (`engine/nvf-play/src/tiles/stats_menu.rs`, `geometry_from_heights`,
`effect_lead`):

- The EFF list is given the rows' total height, up to what `stats_status_container` holds
  [observed: the runs, 168 at 3 rows, vanilla file].
- A file that places the first row below the list's own top (its `y` past the `_y` the code
  writes) has that lead added to the list's height and taken from the area, so a list that
  crops (`clipwindow`) still takes in row 0 [design, #8719]. That MAPMO's file does this is a
  [hypothesis] from the report's log (`StatsMenu drawn by hand: row 0 is not shown` at the
  first visit to EFF); the mod's file was not at hand.

In the original, with the mods:

1. Open STATUS > EFF with the controller, then with the keyboard: are the effect rows shown,
   and do FOD, H2O and SLP stay in view? A screenshot of each.
2. Is MAPMO's hardcore needs widget shown and filled in correctly?

In NVForever, on the same save and mods: the same two, and the log's `pipboy stats: Status
EFF` line and whether a `StatsMenu drawn by hand` warning follows it (quote it). If it still
falls back, attach `stats_menu.xml` from the mod's archive (path only, not the file, in a
public issue) so the effect template's `y` and the list's crop can be read. If the needs
widget is wrong for another cause, open an issue of its own for it.
