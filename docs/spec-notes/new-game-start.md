# Spec note: the new-game start

NVForever's own reading of two public settings. This is not a claim copied from another
program. The game files it cites are the ones the player provides in their own game folder
(`Fallout_default.ini` and the file names in `Data\Video`); none is copied into NVForever.

## Quest

A new game's start quest, when `sCharGenQuest` is not set to something else, is form
`00102037`.

- [observed: `fnvtool esm decode` and `fnvtool script decompile` of FalloutNV.esm] It is the
  quest `VCG00`, and its stage scripts are those of the opening (crates/fnv-game/tests/showoff_quest_imod_events.rs).
- [documented: GECK Wiki, "INI Settings"] `SCharGenQuest` default value is `00102037`.
- [documented: `Fallout_default.ini` in the player's game folder] `SCharGenQuest=00102037`.
- [observed: `fnvtool script decompile`] `00104C1C` is `VCG01`, the quest after the opening, not the
  opening itself.
- [observed: `fnvtool esm decode` of FalloutNV.esm] It has no form `001FFFF8`, the start
  quest Tale of Two Wastelands' install guide gives (`TTW_QUEST` in
  `crates/nvf-launcher/src/start.rs`). The observation is recorded at `not_a_quest` in
  `engine/nvf-play/src/game_start.rs`.
- Without the key, NVForever starts `VCG00` (code: `DEFAULT_CHARGEN_QUEST` in
  `engine/nvf-play/src/game_start.rs`).

## Film

The intro a new game plays is `Data\Video\FNVIntro.bik`. It is the base game's own file,
in the game folder the player provides, not a mod's; NVForever ships no film.

- [hypothesis: observer check 9672-console-tcg-and-opening-film] The film plays before the
  first playable part.
- [observed: a Steam install's `Data\Video`, 2026-11-23] The folder holds `FNVIntro.bik` and
  no other file. It was written with the game's own files (with `FalloutNV.esm`, seconds
  apart), not by a mod.
- A mod can replace that file with its own `Video\FNVIntro.bik`. The game then plays the
  mod's film under the same name, so neither the launcher nor the INI changes (code:
  `open_film` in `engine/nvf-play/src/intro.rs` takes the loose file that wins among the
  data's layers, through `Vfs::loose_path`).
- [documented: `Fallout_default.ini` in the player's game folder; GECK Wiki, "INI Settings"]
  `sIntroMovie` is `Fallout INTRO Vsk.bik`. The `Data\Video` above has no such file.
- [owner, 2026-10-15] Without the key NVForever plays `FNVIntro.bik`, not the original's
  default `Fallout INTRO Vsk.bik`, which is Fallout 3's film; New Vegas does not ship it and
  TTW brings it (the module doc of `engine/nvf-play/src/game_start.rs`).
- [hypothesis] The opening's own call for `FNVIntro.bik` (VCG00 stage 0, a PlayBink) is a
  script's film and plays whatever `sIntroMovie` names, as in the original (same module doc).
- With no `sIntroMovie` line, NVForever plays `video\fnvintro.bik`, and an empty
  `sIntroMovie=` plays no film (code: `DEFAULT_INTRO` and `film_path` in
  `engine/nvf-play/src/game_start.rs`).

## What TTW off writes

TTW off sets the fields to `00102037` and `FNVIntro.bik`, with "No intro film" off. Save
writes those two lines into the home's ini. A missing key still means the same opening,
so the written lines match a fresh game (code: `GameStart::parse` in
`engine/nvf-play/src/game_start.rs` reads those values as quest `00102037` and film
`video\fnvintro.bik`).

## TTW's lines left in (#3229)

- Since #3229, New Game with a `sCharGenQuest` that names no quest of the load order (TTW's
  `001FFFF8` with TTW off or removed) starts VCG00 instead, logs it and shows a corner message
  naming the setting (code: `not_a_quest` and `fallback_notice` in
  `engine/nvf-play/src/game_start.rs`).
- #3229 asked the launcher to clear or flag those lines. The card flags them
  (`start::ttw_missing` in `crates/nvf-launcher/src/start.rs`), and TTW off clears them in
  one step: it writes the base game's two values above over TTW's.

## A co-op guest's game (#9353)

- A co-op guest's game, or one the host is welcoming, never starts the start quest, whatever
  `sCharGenQuest` names [design: a guest plays the host's world with a character of its own].
  The NewGame event still runs (code: `opening_starts` in `engine/nvf-play/src/script.rs`).
- Why it matters: split screen's player 2 opens on its main menu over a held new game, joins
  the host's lobby there, and gets a copy of the host's `NVForever.ini`. Its scripts run under
  that menu while the host plays. With TTW's `001FFFF8`, TTW's start quest moved player 2 to
  TTW's start and opened its message boxes over the character picker [observed:
  TaleOfTwoWastelands.esm with the TTW masters, player 2's run log, 2026-12-21].
