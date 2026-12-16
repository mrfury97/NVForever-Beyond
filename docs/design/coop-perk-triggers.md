# Co-op: triggers that ask the player's perks (Wild Wasteland)

What a guest sees when it walks into a trigger whose script asks `player.HasPerk`, such as
the Wild Wasteland events. Single player is unchanged: every path below needs a co-op game
(a lobby hosted or joined, with or without another player in it yet; `Game::coop_game`) or
another player's stand-in actor in the world.

## What the plugin does

[observed: FalloutNV.esm, read with `fnvtool esm decode FalloutNV.esm --schema schemas/fnv`
and the `--formid` or `--edid` named at each fact; `fnvtool esm inventory FalloutNV.esm`
listed the records]

- The Wild Wasteland perk is a trait: `--formid 000ED568` (PERK `WildWasteland`), its DATA
  marks it as a trait [documented: the PERK DATA layout, [chargen](../spec-notes/chargen.md)].
- The trigger scripts run in an `OnTriggerEnter player` block, ask `player.HasPerk` for the
  perk, call `ShowMessage` and `PlaySound`: `--edid GenericWildWastelandTriggerSCRIPT`
  (SCPT 0x001718B8), `--edid WWRatCaveSoundScript` (0x00162B39), `--edid
  WWHolyFragGrenadeSoundScript` (0x00162B38), `--edid WWOwenBeruSoundScript` (0x00162B37).
  The generic one calls `Disable`; the other three keep a `doonce` variable.

## What NVForever does [design]

- The host tests every guest's stand-in actor against such perk triggers (those whose
  `OnTriggerEnter player` / `OnTrigger player` block asks `HasPerk` and names no story,
  picked from the load order's scripts, `find_coop_perk_triggers`). The script runs on the
  host for that player (`Game::coop_acting`): `player` is that player, `HasPerk` answers
  with the perks its game told the host (item `repl::kind::PERKS` 0x15, guest to host: on
  a change, on a stream start and every 15 s; forms that are PERK records, at most 256),
  and buttonless corner messages without format arguments and sounds go to that player
  alone (`repl::Effect::Shown`, `Effect::Heard`). Random encounters are unchanged: their
  trigger admission, `player.HasPerk`, `ShowMessage`, and `PlaySound` stay as before.
- What the script does to the world (enabling props) is the world's, seen by all. Enable-parent
  visibility across distant cells (such as `WildWastelandEnabler`) is left to #7768.
- Each player gets such a trigger once, as each would in its own game: a guest's run has
  variables of its own (its `doonce`), and the trigger's own `Disable` or `MarkForDelete` is
  recorded as spent for the player it ran for instead of being done. A spent trigger does not
  run again for that player; the others still get it.
- The host's own player is treated the same in a co-op game, also before anyone has joined,
  so a guest who comes later still gets what the host got. The host's spent set is saved
  (`GameSnapshot::perk_triggers_spent`). A guest's spent set and variables are kept for the
  session and dropped when it leaves.
- A trigger really disabled before (single player, or a save made before this) stays
  disabled: a guest does not get those.
- Wire: negotiated required feature `engine/nvf-coop/features/perk-triggers.wire`
  (`7779 1 required`, per [coop-net-core](coop-net-core.md)): adds `repl::kind::PERKS`
  (0x15) and `repl::Effect::Shown` (tag 16) / `Effect::Heard` (tag 17).

Not covered:
- Enable-parent visibility for distant enablers (handled by #7768).
- Scripts that need a guest's scripted activation rather than a trigger volume (for
  example `VFSRobotShopDoorSCRIPT`).
- Messages with buttons, the Message Box flag, or format arguments during a guest-run perk
  trigger: these are dropped rather than forwarded or shown on the host's screen.
- Random-encounter trigger admission and encounter `player.HasPerk` / `ShowMessage` /
  `PlaySound` (preserved as before).
- Persistence of guest per-player trigger variables or guest spent sets across sessions
  (session-scoped; only the host's own spent set is saved). Triggers already disabled in
  single player or in an older pre-feature save remain disabled.
