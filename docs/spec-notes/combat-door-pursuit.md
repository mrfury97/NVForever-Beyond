# Spec notes: a fighter follows its target through a load door (#5580)

Clean-room description in plain language. Tags: **[documented]** cites a public source,
**[observed]** was seen in the original game (the capture is cited), **[hypothesis]** is a
reading not yet checked, **[design]** / **[our choice]** is NVForever's own decision. The
code: `crates/fnv-game/src/door_pursuit.rs` (the bookkeeping and the move) and
`crates/fnv-ai/src/alert.rs` (`Ai::door_pursuit_step`, the walk to the door).

## 1. What the original does

- **It follows.** A `LvlFiendGun` with a machete, fighting the player outdoors in Goodsprings
  (combat target the player, `GetDetected player == 1`), entered `GSProspectorSaloonInterior`
  **1.7 s** after the player went through `ProspectorSaloonDoor`, still in combat with the
  player as its target, and went on fighting inside (three more blows landed)
  [observed: AI observer capture `combat_load_door`, 2026-12-03,
  docs/spec-notes/npc-behaviour-compare.md §17.1]. One run, one actor, one door; the
  distance from the Fiend to the door when the player crossed was not recorded.
- **Door-search settings.** The running game reported `fCombatSearchCheckDoorDistance`
  1536, `fCombatSearchCheckDoorMovingDistance` 1024, `fCombatSearchCheckDoorMovingTime` 5
  and `iCombatSearchMaxSearchDoorFailure` 5 [observed: same capture, §17.1]. They are
  listed among the game settings with no description [documented: GECK wiki, Complete
  List of GameSettings, as cited in issue #5580]. What each one does is not documented:
  - `fCombatSearchCheckDoorDistance`: read here as how near a door a fighter must be for
    the door to count as the way its target went [hypothesis: the setting's name].
  - The other three (a moving distance, a moving time, a count of failures) are read as
    belonging to a door *search* of a target that was not seen to leave [hypothesis: the
    names]; NVForever does not use them (§3).
- **Combat style data has no door field.** The CSTY record's fields (dodging, blocking,
  attack chances, timers, rushing attacks, the flags) carry nothing about doors
  [documented: `schemas/fnv/ai.json` CSTY, after xEdit `wbDefinitionsFNV.pas`]. Nor does a
  package: the Continue During Combat flag is what holds a fighter to its package
  [documented: GECK wiki "Combat Package Flags"; docs/design/alert.md §5.2].

## 2. What NVForever does

When the player goes through a load door — behind a loading screen or across a seamless
door (by hand, `Game::complete_door_crossing`, or by a script's Activate: wherever
`Game::bring_teammates` brings the teammates and followers along) — each actor that is
**pursuing the player** is noted as a **door pursuer** of that door
(`Game::note_door_pursuers`) [design]. A pursuer:

1. is in the Combat state (not Alert or Lost), its combat target the player, and had the
   player **detected** at the crossing (the latest measurement in the Detected band): it
   "saw the player go through" [hypothesis: the capture's Fiend had `GetDetected 1`; an
   actor that had lost the player is left to its search, which stays in its own space];
2. stands in the space the player left, within `fCombatSearchCheckDoorDistance` (default
   1536, the observed value) of the door, measured flat [hypothesis: the setting's name,
   §1];
3. is alive, enabled, not restrained, not fleeing, not with the player (a teammate or
   follower comes along by `bring_teammates` already), and can open doors (a creature
   flagged Can't Open Doors uses no load door: the AI's own path rule,
   docs/spec-notes/packages.md §7.1) [design];
4. is not held by a Guard package with Continue During Combat (a guard "will not move
   outside the guard radius in order to pursue the target", and the door is outside it)
   [documented: GECK wiki "Combat Package Flags"; design: any such Guard is left behind,
   without measuring the radius];
5. did not come through a load door after the player less than
   `DOOR_PURSUIT_COOLDOWN` (3 s) ago [our choice, against door thrashing (#3224): a
   player stepping in and out does not drag a fighter back and forth every few frames].

Then:

- **It walks to the door.** While noted, a pursuer the AI moves runs to the door it saw
  the player take, in place of chasing where the player was last measured
  (`Ai::door_pursuit_step`) [design]. A pursuer the AI does not move (its cell no longer
  loaded) simply waits out the delay.
- **It comes through after a delay.** It is moved to the destination door's marker (the
  door's XTEL position, where the player arrived) **`DOOR_PURSUIT_DELAY` (1.7 s)** after
  the crossing once it has reached the door (within `DOOR_PURSUIT_REACH`, 128 units), and
  at the latest after 1.7 s plus the time a run of `DOOR_PURSUIT_RUN_SPEED` (300 units/s)
  takes over its flat distance to the door at the crossing [observed: 1.7 s, one run;
  our choice: the reach, the run speed and the rule that a farther fighter takes longer].
- **It arrives fighting.** It keeps its awareness: the player stays its target, and its
  foes left in the other space are forgotten as a brought-along teammate's are
  (`Game::leave_foes_behind`). The engine takes it up as it takes up a teammate brought
  along (`Game::brought_along`), moves it onto the navmesh near the player if the marker
  is off it (`brought_onto_navmesh`, #5860; its body is not tried there as a follower's is, #9224), and across a seamless door where the place
  left is still staged, despawns its staged-root body and spawns one fresh body under the
  current place's root (`residents::clear_other_place_body`) so its `PlaceLayered` slot
  and `StagedActors` membership update with no duplicates or stale-slot ghosts [design].
- **No stacking.** It is put on the marker when nobody stands within
  `DOOR_PURSUIT_APART` (64 units) of it; otherwise beside the marker, to the left, then
  the right, one step of 64 units further for each, as teammates are put beside the
  player (`followers::BESIDE`'s pattern) [our choice: about two bodies' width, as
  `BROUGHT_APART`].
- **Called off.** At a classic load door, a noted pursuit is checked at its due time and
  dropped when the player is no longer in the destination's space (the player came back, or
  went on), or the pursuer died, was disabled, restrained, left combat, already entered the
  destination space, or no longer has the player among its targets [design]. Across a
  seamless door (`DoorPursuit::seamless`, where the place left stays staged behind the door),
  stale pursuits are dropped immediately (`Game::cancel_stale_door_pursuits`, checked on
  crossings and every `Game::door_pursuit_tick`, without waiting for `earliest` or `latest`,
  and also when the pursuer starts fleeing) so a staged fighter resumes fighting right away
  if the player steps back [design].

## 3. Not built

- A fighter that did **not** see the player go through (Lost, or Alert) searching nearby
  doors (`fCombatSearchCheckDoorMovingDistance`, `fCombatSearchCheckDoorMovingTime`,
  `iCombatSearchMaxSearchDoorFailure`): what the original does is not known [hypothesis
  §1]; an observer check would need a target hidden before it crosses.
- Pursuit of a target other than the player (an NPC fleeing through a door): NPCs use load
  doors through the AI's own paths, which already cross them.
- How the original times the crossing for a fighter far from the door: one run only, the
  distance not recorded (§1).
