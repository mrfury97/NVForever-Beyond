# Launcher (`nvforever-launcher`, #2708)

A small window beside `nvforever.exe` (`crates/nvf-launcher`, egui/eframe on OpenGL) that
shows the project's news, starts the game and changes the settings in `NVForever.ini` without
starting the game first (owner request, 2026-11-15). The game does not need it: a start
without the launcher is the same as before.

On Windows, the release launcher and game use the GUI subsystem. Starting the game
from Explorer or using Play or Continue in the launcher opens no console window.
To see live output, start the game with `--console`. It uses the parent terminal if one
is available and opens a console otherwise. Run logs are still written to the NVForever
home's `logs/` folder. See [Windows launch console](../spec-notes/windows-launch-console.md).

On a Windows laptop with an NVIDIA GPU beside the integrated one (Optimus), the launcher
asks to run on the NVIDIA GPU, as the game does (#7986): `nvforever-launcher.exe` exports
`NvOptimusEnablement = 1` (`src/main.rs`, exported by `build.rs`; `nvforever.exe` the same
and AMD's `AmdPowerXpressRequestHighPerformance` since #9135, `engine/nvforever/build.rs`) [documented: NVIDIA
GameWorks, "NVIDIA Optimus", driver release 302 and later]. Its window is OpenGL, and an
integrated GPU's OpenGL driver can draw nothing: on a Radeon 780M with AMD Software 26.11.2
the window stayed white, and so did a bare WGL window [observed: 2026-12-13]. With a second
GPU that is not NVIDIA's the workaround is the player's: Windows Settings → Display →
Graphics, the launcher on High performance [design].

## Pages

- **Home**: news posts. First the site's `https://nv-forever.com/news.json`
  (`{"posts":[{"title","date","author","image","body" (Markdown),"url"}]}`, see
  `src/news.rs`), and while the site has none, this repository's GitHub releases (title, date,
  notes). The last list is kept in the home's cache folder (`launcher-news.json`) for offline
  starts. "Fetch news" (`[Launcher] News=0/1`) turns every request off.
- **Settings**: the game's own menu, never a copy that can drift [design: owner 2026-11-16]:
  the game's tabs **Gameplay, Display, Graphics, Co-op and Tweaks** (`src/catalog.rs`
  `LAUNCHER_TABS`; Audio, Controls, NVF Features and Debug are set in the game only, owner
  2026-11-16), with the same categories and rows in the same order, the Tweaks tab's
  groups too (as "Group › Category" headings). The game writes its page beside the INI at every start
  (`settings-menu.json`, `nvf_settings_layout::menu`, `engine/nvf-play/src/settings_menu.rs`):
  each row's label and note as the page shows them, its kind (switch, slider and its
  steps' words, list and its choices) and its default (the value the game takes while the INI
  has none). Only a player's start writes it: a run given a switch a row names (`--no-voice`,
  `--graphics-only`, …) leaves the file there as it is, and so does a run with fewer rows than
  the same build's file there (a module missing that run); the log says
  `settings: menu for the launcher not written: …` with the reason. The launcher shows that
  file while its version and its table stamp (`nvf_settings_layout::layout_stamp`, a hash of
  the tabs, categories, rows and rules) are the launcher's (`src/catalog.rs`): dev builds
  between releases share a version, the stamp keeps one from showing another build's rows.
  Another build's file still lends its words to the built-in copy (below): a row's label,
  note, kind and default, and a tab's label, where the key is the same and the label is a
  real name, not the key; the built-in rows, order and rules stay (`Catalog::load`,
  `with_game_words`).
  Rows are hidden and greyed as the game's page does it, by
  the same tables (`nvf_settings_layout::SHOWN_WITH`, `NEEDS`, `NEEDS_CHOICE`, the
  controller's rows by `[Controls] Input Device`), live as rows are changed on the page; a
  greyed row keeps its value and says why ("Greyed out: Needs Sun Shadows."). A rule's row
  the INI does not hold yet counts as the game's default for it (the menu file's); with no
  default known (the built-in copy) the rule holds, so the launcher never greys or hides a row
  the game may not. No tab the launcher shows can have every row hidden (only the game's
  Controls tab can). Greying the game decides from the machine (the
  GPU, DLSS's files, a run's command line) is the game's alone. One hint stands in for it
  (#8367): on the four ray-traced rows the game's known-crash rule (#8069, AMD integrated
  graphics under Windows) may refuse, a line names the rule and the key
  `rt-ignore-known-crash` where it may apply, the rows not greyed
  (`nvf_settings_layout::known_crash::hint_applies`: a Windows build not under Wine, the key
  off, the card the game will use AMD's). The launcher lists cards by PCI IDs and cannot tell
  integrated from discrete, so the line also shows for a lone discrete AMD card. Blend meshes
  into ground has a line of its own in the same way (#8607, `known_crash::mesh_blend`), shown for
  the cards its rule lists by device ID; the launcher does not know the driver's version, so the
  line names the versions; a choice that is an action, not a value (Download DLSS… on
  the Upscaler row), is not in it. A row whose INI value the game's row takes is drawn from the
  game's row before the launcher's own lists (`src/display.rs`), which stay for the rows the INI
  keeps by another word than the choice's name (Display sync `variable`, Language `en`, …). Before the game has written one (a first start, a game
  older than the file, an update not started yet) it shows its built-in copy: the tabs,
  categories and order from the game's own table (`crates/nvf-settings-layout`, `SECTIONS`,
  which the game's pause menu draws from), the labels and notes from
  `docs/settings-reference.md` (a test in the game holds the reference to the table; a
  Tweaks row the reference does not name is shown only while the INI holds it, labelled in
  sentence case from its key, `tweak-aiming-draws-weapon` as "Aiming draws weapon",
  `readable_tweak`). A row with no kind
  from the game goes by the value in the INI: `1`/`0` a switch, `0.50` a
  slider (as a percentage, or the step's words for Difficulty; the words can be typed into it too), anything else text; Kill camera, V.A.T.S. style and the Display rows (Resolution as a Window and a Full screen
  list of the chosen display's sizes, Monitor from the displays Windows lists, Display sync,
  Frame rate limit; `src/display.rs`, words and values the game's)
  get their choices as a list (a test checks the engine still has them). A
  row the game has not written yet shows "game default". There is no tab of the launcher's own: a
  `[Settings]` key the game's menu does not place (an older build's) is not shown. A slider the player
  moves is fitted onto its steps as the game fits it (from 0, to the thousandth); one only
  drawn keeps the INI's value, so opening a tab changes nothing. Save writes only the changed keys over the file as it is on disk then.
- **Mods**: two panes, the mod list on the left and tabs on the right, with a splitter between
  them (`[Launcher] ModsSplit`: the list's share of the width in percent, written when the drag
  ends and put back by a double-click; a value that is not a finite number is read as the
  default, 55; it is the launcher's own key, not a row of the
  NVForever.ini card). Above the list: the profile switch, Save, Apply (after a confirm),
  Refresh and a menu with Open mods folder… and Profiles…; under the lists: Install mod…,
  Add staged mod… and Catch new files (the last two not built yet). Ctrl+F focuses the search
  box, and the list beside it filters All, On, Off, Conflicts and Has plugin. Drag a row
  anywhere but its box to move it, with a gold line where it lands. The tabs are **Plugins**
  (NVForever's own `plugins.txt`: turn a plugin on and off with the box or a click on the name;
  FalloutNV.esm stays first; the plugin backup row sits above the list), **Conflicts** (each
  loose file two enabled mods both have, winner and losers, for every mod or the selected ones
  only, a line expanded to its paths), **Overwrite**, **Downloads**, **Saves**, **Tools**,
  **Profile** (the profiles as a list a left click picks from, with add, load, duplicate,
  rename and delete),
  **FAQ**, **Resources** and **Log**
  (`mods.log`'s newest lines, with Reload and Open logs folder); a tab whose feature has not
  landed yet says so. The new game's start is in the Game folder page's NVForever.ini card
  (#4313). Opening the page runs
  `fnv_install::plugins::sync`, as the game's start does, so new plugins get their lines.
  [design] The unfinished-manager warning remembers the skipped build in the home
  `NVForever.ini` under `[Launcher]`, separately in `ModsWarningSkippedStable` and
  `ModsWarningSkippedNightly`. To undo a skip, remove that key or set it to `0`
  before restarting the launcher. There is no settings row.
- **Game folder**: `[Game] Path` with the required-files check, the program to start
  (`[Launcher] Exe` unless it is inside the game folder, where it can only be the original
  game's program, which the page then says; else `nvforever(.exe)` beside the launcher, else
  this checkout's `engine/target/release`), and buttons that open the saves, logs, screenshots and settings
  folders. With no usable game folder (none in the INI that holds the game, no Mod
  Organizer 2 start, no `NVFOREVER_DATA`) the launcher opens on this page and says so
  (#2938). The box then starts on the game's usual place when the game is there (Steam's
  default library: `~/.local/share/Steam` or `~/.steam/steam` on Linux, `C:\Program Files
  (x86)\Steam` on Windows, and GOG's `C:\GOG Games\Fallout New Vegas`); it is stored only
  by Save.
  The same page holds the launcher's other NVForever.ini keys, which are not rows of the
  game's menu (#3483; the Settings page stays the game's own menu, maintainer decision
  2026-11-24): an **NVForever.ini** card with the new game's start first (below),
  `[Launcher] News`, `CloseOnPlay` and `Exe`
  (empty: the program beside the launcher), the game-written `[Controls] Input Device` shown but not changed, and the file's place. The
  card's Save writes the keys that changed over the file as it is on disk and leaves every
  other line; only a changed program is checked, so one that went missing does not stop the
  other keys being saved. Each Save on the page (the folder's, the card's) keeps the other's
  unsaved change. The file is in `Documents\My Games\NVForever` on Windows,
  `~/Library/Application Support/NVForever` on macOS and `~/.local/share/nvforever` (or
  `$XDG_DATA_HOME/nvforever`) on Linux, unless the Home folder row below moved it;
  `NVFOREVER_HOME` overrides all of them (`fnv_install::EngineHome::default_root`).
  A **Home folder** card (#6080, `src/home_folder.rs`) shows where the home is and where
  that comes from: "the default", "chosen here" or the `NVFOREVER_HOME` variable (then
  nothing on the card can change it). **Change…** picks a folder, then asks to copy the
  settings, load order, saves and mods there (the default; files already there are kept,
  the old folder is left as it is) or to start empty there; **Move** checks the folder
  (refused inside or around the game install, `My Games\FalloutNV`, or the current home,
  and while the game, a benchmark or an install runs; the reason is said), copies off the
  UI thread, then writes `home-location.txt` and starts the launcher again on the new
  home. **Reset to default** is the same move back to the default folder; when the chosen
  folder is gone (an unplugged drive: the card says so in red and the default is in use) it
  only forgets the choice. The rules: install-layout.md, Moving the home.
  The start's row (`src/start.rs`, #2945; on the Mods page until #4313) is `[General]
  sCharGenQuest` and `sIntroMovie`, written by the card's Save only when it changed (an empty
  field takes its line out, the game's default; "No intro film" writes `sIntroMovie=`). A
  **TTW on/off** switch fills in TTW's values (`001FFFF8`, no film) or the base game's
  (`00102037` (VCG00), `FNVIntro.bik`; docs/spec-notes/new-game-start.md); a gold "custom" tag
  shows while the start is neither (`start::Fields::is_custom`); **Custom…** opens a window
  with the start quest, the intro film (a `.bik` file in `Data\Video`) and "No intro film",
  whose OK puts them on the card (Cancel, Escape or a click outside changes nothing; #4288).
  The values are not shown on the card. Turning the switch back, or Cancel, undoes before
  Save. The row warns while the start quest is TTW's and `TaleOfTwoWastelands.esm` is off or
  not in the load order (`start::ttw_missing`, #3229); for it the page reads `plugins.txt`
  as it is on disk, without the Mods page's sync, so opening the page writes nothing.
- **Co-op**: what co-op is and how the game turns it on (the Co-op row of Settings, under Gameplay, off by default;
  `nvf_play::lobby`), and **Play Co-Op**, also on the bottom bar (every page). Play Co-Op starts the
  same program as Play, at its main menu (`--play --menu`), in the game's own home with its
  saves, settings and mods: co-op is part of the game, so there is no co-op program and
  nothing co-op on the command line [design; review of #3723].
- **Benchmark** (#5085, `src/bench.rs`): **Run benchmark** starts the engine's benchmark driver
  ([benchmark mode](benchmark-mode.md#from-the-launcher)) with the same program and mod folders
  as Play and no `--data`, so the player's INI and load order hold. It runs the eight New Vegas
  scenes (`--benchmark default`) and, when `TaleOfTwoWastelands.esm` and `Fallout3.esm` are both on in the
  load order (the masters the engine's TTW scenes need; read as the Game folder page reads it), then the three TTW scenes (`--benchmark ttw`) as a
  second driver process with the same look: one press, two runs, each with its own result
  folder that the launcher names (`<home>/benchmarks/<id>` and `<id>-ttw`). The second run
  starts only when the first wrote its `benchmark.md`; a run that fails, or whose window the
  player closes, ends the press, and the page says why (the scene's own `benchmark:` reason, else the
  driver's; in our words when the window was closed) and where its finished scenes are kept.
  Scenes the driver skipped are named in the end message. The look: **Fixed look** Vanilla or Enhanced
  (`--benchmark-presets`, the benchmark's own 1280×800 window: comparable between PCs and
  builds) at a **Quality** the game folder has a preset file for (`--benchmark-quality`; Low to
  Very High, High by default, else the nearest below; no choice and a line saying so without
  the files; Steam Deck is not offered), or **My settings** (`--benchmark-settings stored`, in the player's window: `--window
  borderless`, the main display at its own resolution, when `[Settings] borderless` is on (a
  benchmark does not read the Monitor row), else the window part of `[Settings]
  resolution` as `--size`). The stock New Vegas scenes load the base game only, so the
  player's mods are not in them; the TTW scenes use the load order and mods. Run first saves
  the Settings page's edits and checks the game folder as Play does (`ready_to_start`). There
  is no Stop: closing the benchmark's window stops it (stopping the driver would leave its scene
  process running), and the launcher refuses to close while a benchmark runs. A run that ended
  reads its last lines over the next frames (at most a second), so the window never waits. The driver's stderr is read for its `benchmark…` lines (progress: "Run 1 of
  2, New Vegas: measuring vanilla / goodsprings-day…"); its stdout goes nowhere. The
  **Last result** card renders the newest press's `benchmark.md` (both runs' when it ran both)
  with Open folder and All results; `benchmark.json` is never read. Charts, a live HUD and the
  in-game results screen are #5086's. **Send the result to NVForever's results** (#5090,
  #5371): a checkbox shown only while the INI has `[Reports] Send=1`, off by default, that adds
  `--benchmark-upload` to every run of the press (a My settings run too); with reports off the
  page instead says they must be turned on (Settings › Gameplay › Bug Reports). The engine
  decides whether it can send (consent version, install ID, its server; a build that is not an
  official release sends a result marked as modified, kept out of the shared figures) and
  prints one `benchmark upload: …` line a run, which the card shows under that run's result for
  the runs of this session.
- **Code Mods** (shown to everyone, unhidden in #8655; `src/codemods/view.rs`,
  `view/store.rs`; #8187) [design]: a store page with two tabs. **Browse** is a grid of cards,
  3 across, or 2 while the page is narrower than 800 points (the 900×560 window): a picture area (the mod's initial until
  catalogs carry pictures), name, authors, two lines of description, the source badge (a
  third party's names `owner/repo`) and one status (Hotfix available, Update available, Changed
  without a new version, Installed x.y.z, Needs a newer NVForever, or none). An entry this build
  can't read is greyed and does not open.
  **Installed** holds every installed mod, those no source lists included: also one copied into
  the home's `codemods/` by hand, one in `Data/NVForever/CodeMods` and one in an enabled mod of
  the Mods page, found as the game finds them (`src/codemods/install.rs` `Local`; the home copy
  wins, a later mod over an earlier one over `Data`; between those layers the later copy counts
  even when the game cannot take it, while a home copy it cannot take leaves the layer's in use).
  The Mods page's are listed under Mod Organizer 2 too, as this launcher's Play passes them to
  the game. An ID with a copy in any of these has no Install button. These take their name, version, authors and description from their own manifest, get on
  and off only, and their card says where they are (Copied in by hand, From the Data folder,
  From *mod*). One whose manifest the game could not take is greyed with the reason. A card (click, or Tab
  and Enter) puts the mod's details in the grid's place: the main button beside the name
  (Install, Update, Hotfix, or Rollback and pin), the source, description, permissions, requirements,
  changelog, older versions, pin and uninstall; **Back** returns to the same place in the grid.
  An empty grid says why (sources still being read, none readable, none listed, nothing matching).
  **Sources** [design] (#8188; `view/sources.rs`): **Manage sources…** opens a panel with a row per
  source: badge, name (the ID on hover), `owner/repo`, mod count, the day it was updated, any error,
  **Switch off/on** and **Remove**. The stock source can be switched off, never removed. A switched-off
  source is not fetched and its mods are not in Browse; what is installed from it stays installed and
  on or off as it was (its card says the source is switched off). **Add a source** has two steps: the
  player enters `owner/repo` or an add-source link and presses **Check**, which fetches it and shows
  its name, mod count and, for a third party, the warning; only **Add** saves it, and only while the
  text is still what was checked. A failed Check says why and saves nothing; a source already added (in
  any letter case) and the 33rd are refused. An `add-source` link or `--add-source` opens the panel with
  the repository filled in and fetches nothing until Check. **Remove** lists the mods installed from the
  source: **Keep mods** (the default), **Remove mods too** (the receipt-checked uninstall, turning off
  and naming the mods that need them, as an uninstall does) or **Cancel**; a source with none asks a
  plain question; saved games are never touched. Nothing here changes while a game the launcher started
  runs (Developer mode excepted, as for the mods).
  **Offline** [design]: each fetch that works keeps its index in
  `.codemod-browser/catalogs/<owner>~<repo>.json` with the UTC day (atomic write, at most 4 MiB, read
  back through the same validation). When a fetch fails the page lists that saved copy, says "this list
  is from <day>" with the error, and greys Install and Update for that source until a refresh works; a
  copy that is missing, corrupt or too big is no copy and the error stands. One source failing never
  hides the others. **Files**: `codemod_sources.toml` is as before (`deny_unknown_fields`, so a
  launcher from before reads it); which sources are off is `.codemod-browser/sources-off.json`, which
  such a launcher never opens (it then lists a source this one switched off, as it always did) [hypothesis] (no older launcher was run; the registry file is tested byte for byte).
  **Finding** [design]: search (names, descriptions, authors) and the source and status filters
  and the order (name or source) are always above the grid; **More filters** opens a pop-up with
  the tier and the permission: the permissions some mod on the tab has (and the one selected),
  each with the number of the tab's mods that have it. The filter row is one row at 900x560: the
  source, status and order boxes have a fixed width and cut their text, shown whole on hover.
  **Clear filters** shows while one is set. Official mods come first in every order. A third
  party's mod whose ID an official mod also uses is left out unless that one is installed; the
  page says how many were left out, and **Show third-party copies** (off at every start) lists them.
  **Judging** [design]: a mod is shown as Visual when it has a `visual.*` permission and nothing
  else but `config` and `ui`, else Gameplay, one with no permission included (the source
  template's rule, `release_notes` in `templates/codemods-repo/scripts/generate_index.py`; the
  index's `tier` is not used). The details list the mod's own
  permissions under The game, Looks and sound, Menus and controls, Saves and settings, and Other
  mods and co-op; those that change the game or the saves say so in words. An update that asks for
  more than the installed package does lists the added ones first, as New in this version.
  A **hotfix** is a newer version with the same first two numbers and a higher third (0.1.9 to
  0.1.10, also 1.0.0 to 1.0.1-rc.1); every other newer version is an **update**, a pre-release to
  its release included (1.0.0-rc.1 to 1.0.0), as the three numbers are the same.
  The receipt records the installed package's SHA-256, in `.nvforever-source.sha256` beside
  `.nvforever-source.json` (an older launcher refuses a receipt with a field it doesn't know).
  When the source lists other files under the installed version, the mod is shown as **Changed
  without a new version** and that mod is not updated until the number rises; after an uninstall
  it can be installed as it is now. When the installed version is an earlier one the source
  lists (`previous_versions`), the mod's details say so too and a higher number is still offered
  (its card then shows the hotfix or update). An install without a recorded hash compares nothing.
  **The newest release it can use** (`src/codemods.rs`, `read_entry`) [design]: each release of
  an entry (the current one and each of `previous_versions`) is judged on its own. One with a
  field, runtime or `tier` this build doesn't know, an API it doesn't support or a permission it
  doesn't know is too new for it; the newest release that is readable and runs here is the one
  the card, Install and Update use, and the too-new ones above it get a line each in the details
  ("Version X: <why>", or "Version X uses something this NVForever doesn't understand.").
  An older release it can't read is left out, and the roll-back list holds only releases that run
  here; when the installed version is above the offered one, the offered one is in that list.
  The entry is greyed only when no release is readable. A bad value in any release (a bad
  hash, a foreign URL, a version that doesn't parse) still rejects the whole source, and `js`
  stays refused. A too-new release is never installable.
  **On and off** (`src/codemods/needs.rs`, `view/toggle.rs`) [design]: a button on the card of
  the Installed tab and in the details. It writes `codemods.ini` as the game does (switch `1`,
  approval the sorted permissions joined by `", "`, or switch `0`) by the game's own reading
  rules. Turning on a mod that needs others (`load.requires` and the dependencies that aren't
  optional, at every level) or asks for a permission asks once, naming the ones that are off and
  each one's permissions, with **Turn on all** and **Cancel**. A need that is missing, of another
  version or part of a circle (among the mods that can run) blocks it, and the card of a missing
  one opens from there when a source lists it; a needed mod that is installed but cannot run is
  said with its reason. Optional ones are only named. NVForever.ini's switch for all code mods is
  turned on with it when it is off, and the prompt says which mods come back with that. Turning
  off or uninstalling a mod that others on need names them: **Turn off all** or **Cancel**, so no
  mod stays on whose need is off. Each on or off press writes `codemods.ini` once, keeping other
  lines; a write that fails changes nothing.
  **Updates and rollbacks** of a mod that is on switch it and the mods needing it off in one write
  before its files are replaced, and on again in a second. It stays off, with **Review and turn
  on**, when the new version asks for a permission not yet approved or needs a mod that is not on
  or not of a version that will do; a mod needing it that no longer can run stays off too. An
  install that fails with nothing replaced puts the switches back. If the second write fails,
  they are all left off and the page names them. A new install is off.
  **While the game runs** (one this launcher started, a benchmark included), on and off,
  install, update, rollback, uninstall and pin are greyed with a line saying why, and checked
  again when the change is made (also after a download). When that game was started with
  Developer mode they stay usable, and the line says to press the refresh key, or "Refresh code
  mods" in the F8 panel, in the game. Ticking Developer mode while a game started without it
  runs changes nothing until the next start, and the line says so.
  **Testing with made-up mods**: a launcher built with `--features dev-source` reads a source's
  files from `$NVF_LAUNCHER_CODEMODS_DIR/<owner>/<repo>/<file>` instead of GitHub; no release
  or CI build has the feature. For screenshots `NVF_LAUNCHER_PAGE=codemods`,
  `codemods:installed`, `codemods:filters`, `codemods:details:<id>`, `codemods:on:<id>` or
  `codemods:off:<id>` (that button pressed on the Installed tab), each also after `running:`
  (as if the game ran).
- **Website / GitHub**: open nv-forever.com and the repository in the browser.
- **Introduction** (#6624, `src/intro.rs`): a few short pages over the window on what
  NVForever adds and how each part is reached: the Vanilla and Enhanced looks, the settings
  here and on the pause menu's Settings page, mods and code mods, and where logs, screenshots
  and photos go, with buttons to the launcher's pages and the home's folders. It opens by
  itself while `[Launcher] IntroSeen` is absent or `0` in the home's `NVForever.ini` (a new
  home), and from **INTRODUCTION** under Website and GitHub at any time. Skip, Done, Escape
  or a page's button closes it and writes `IntroSeen=1`; with "Show this again at the next
  start" ticked it writes `IntroSeen=0`. A test aid that names a page (`NVF_LAUNCHER_PAGE`)
  or a screenshot (`NVF_LAUNCHER_SHOT`) does not get it unless the page is `intro`. The
  words are NVForever's own; a test holds the Settings page's tab names to `LAUNCHER_TABS`.

## Top and bottom bars

- The site's next-release countdown (the `nextRelease` block of the site's
  `assets/js/config.js`, the same that drives the site's own bar), in the middle of the top
  bar; nothing when the site announces none or the moment has passed.
- "Update to vX": when GitHub's newest release (the highest version of the release list,
  drafts left out; `releases/latest` skips pre-releases) is later than the launcher's version,
  a button that opens the update dialog (see Updater).
- Continue (the newest save, with its picture, name, level and place: `--play --load`),
  Main menu (`--play --menu`), Play Co-Op (`--play --menu`, shown whenever the game exe is found), and More: New game (`--play --new-game`), the explorer
  (`--explore`) and "Close the launcher when the game starts" (`[Launcher] CloseOnPlay`).
  No `--data` is passed: the game reads its folder from the INI, so a launcher start is a
  player's start in every way (reports included, by the player's own choice).
- With no usable game folder every start goes to the Game folder page and says the folder
  must be set first, instead of starting a game that would only ask for it (Windows) or
  quit (elsewhere) (#2938).
- While a benchmark runs the big button reads "Benchmarking…" and every start waits, as
  "Running…" does for the game; Apply, the updater and the reports' deletion wait too.
- A game that ends with an error is said in the message line, with its exit code and the
  logs folder; a clean exit clears "The game is starting…" (#2938). Not when the launcher
  closed at the start (`CloseOnPlay`).
- The game is watched off the window's thread (`src/watch.rs`, #6520): one thread waits for
  the process, one reads its stderr to the end (so the game never blocks on the pipe), and
  the window only polls, never waits. A game that ended for a lost graphics device (the
  engine's own log lines for it, or a crash report it wrote since the start) is said as a
  graphics driver error, in our own words; one that crashed inside an overlay another program
  put into it (ReShade, RivaTuner) names it and says what to do (#9767). A program the game started that keeps the pipe
  open delays the end by at most 2 s. While only the game runs the window is not woken
  every second; the watch asks for a repaint when the game ends (#6520 [hypothesis]: a
  window drawing through OpenGL while the driver is reset for the game may stop answering).

## Fonts

The system's own interface font, read from its font folder at start and never shipped (Windows:
Segoe UI, Semibold for titles; Linux: Noto Sans or DejaVu Sans when installed), else egui's
built-in fonts. Their taller lines, a 16-point news body and wider paragraph spacing answer the
contributors' note that the news read "very squished together" (2026-11-15). egui has no
line-height setting for Markdown text, so the room comes from the font and its size.

## Themes

Three looks, picked from a small dropdown under the top bar's "NVForever" title and switched
live: **Classic** (the site's gold on dark blue, the default), **Mojave amber** and
**Phosphor green** (square corners, capital headings, a soft glow and optional scanlines)
[design: launcher-themes.md, #6749]. The same dropdown holds **Scanlines** (Off, Subtle,
Strong), greyed in Classic. Both are kept in `NVForever.ini`: `[Launcher] Theme=classic|mojave|phosphor`
(unknown or missing: Classic) and `[Launcher] Scanlines=0|1|2` (default 2). Every theme
passes the same contrast tests (`src/theme.rs`); the Android launcher stays Classic.

**Customise…** in the same dropdown makes a player's own theme from the one in use and opens the
theme editor: **Simple** (a Background and an Accent; the rest is worked out to stay readable) or
**Advanced** (every colour and the look switches), **Show** to see the edits across the launcher,
**Save & Apply** to keep them. Player themes live in `<home>\themes\<name>\theme.json`, are listed
in the dropdown and kept across updates; `[Launcher] Theme=custom:<name>`. While one is in use a
**Reset** button beside the dropdown goes back to the built-in it was made from
[design: launcher-custom-themes.md, #6949]. The player page is `docs/launcher-themes.md`.

## Rules it keeps

- Writes only NVForever's own files (the INI, `plugins.txt`), through
  `fnv_install::guard_write`; never the game folder or `Documents\My Games\FalloutNV`.
- Sends nothing but GET requests, and only while "Fetch news" is on (it is on at first, so the
  first start asks before the player has seen the switch): the site's `news.json` and
  `assets/js/config.js`, GitHub's release list (at most once a minute, shared by the news and
  the update check; GitHub allows 60 an hour without a sign-in), and each `https://` image a post names, on
  whatever host it names, side by side, at most 8 MiB and 15 s each (20 posts at most). Nothing fetched is
  saved but the news cache, and nothing is run. An update adds two more (the release's
  `SHA256SUMS.txt` and its archive, `https://` only), only when the player presses Update now;
  the archive is saved in the cache and run only after its checksum matched.
- Off Windows, where it has no file picker library, every button that opens one on Windows starts
  the desktop's own file dialog as an outside program on a thread of its own (`src/system_dialog.rs`;
  KDE's kdialog first on KDE, else zenity, then the other, then yad), and opens a path box
  (`src/path_box.rs`) only when none of them is installed or the one started fails; macOS goes
  straight to the box [design]. zenity's and yad's options are from their own `--help`
  [observed: `zenity --help-file-selection` and `--help-general`, `yad --help-file`, `--help-general` and `--help-all`]; kdialog's
  (`--getopenfilename`, `--getexistingdirectory`, `--title`) are [hypothesis] (not installed
  where this was written). Exit 0 with a path is a pick, 1 a cancel, and for yad 252 too (Escape
  or the window closed) [documented: zenity's help, "Exit Codes"; yad(1), "EXIT STATUS"];
  kdialog's codes are [hypothesis]. A dialog still open when the launcher closes is closed
  with it [design]. In the path box the path is typed or pasted (`~` is the home folder),
  checked, and taken as a pick would be. The buttons: the Mods page's Install mod…; the Tools
  tab's Add a tool…, a row's Locate… and the tool editor's Locate…; the NVForever.ini card's
  Choose… beside Game program; and the Game folder page's Browse… (the game folder) and Choose
  the game program… [design].
- Opens only `https://` pages in the browser (`launch::open_url`): the news, release and
  update links come from the network, and the system's opener would also run a program, a
  `\\host\share` path or a `file:` link; only URL characters pass (no spaces, quotes,
  backslashes or commas). Links inside a post's text go the same way: each frame ends by taking
  them out of egui's output (eframe is built without its own link opener). Its own
  folders open through `launch::open_folder`.
- Test aid: `NVF_LAUNCHER_SHOT=<file.png>` saves the window once the news has arrived and
  closes; `NVF_LAUNCHER_PAGE=home|settings|mods|game|coop|benchmark` opens that page first (`settings:<tab>`: that tab; `delete-reports`: the reports question, open; `dlss-licence`: NVIDIA's licence before Download DLSS, open; `update`: the
  update dialog over Home, once a newer release is known); `NVF_LAUNCHER_ZOOM=0.6` draws everything smaller (a whole page in one shot).
  Only in debug builds and tests (`update::test_aids`, never in a release's launcher):
  `NVF_LAUNCHER_RELEASES=<url>` reads the release list from that address instead of GitHub (a
  local server with a fixture release), `NVF_LAUNCHER_VERSION=0.6.9` makes the launcher take
  itself for that version so a real release counts as newer (the restarted launcher inherits
  it), `NVF_LAUNCHER_UPDATE=now` presses Update now once the dialog offers it (with
  `NVF_LAUNCHER_PAGE=update`: a whole update without a hand on the window; the launcher the
  update starts with `--updated` does not update again, #5453), and plain `http` to this machine is allowed; a release's launcher fetches over HTTPS
  only.

## DLSS (#2765)

Settings > Graphics starts with an NVIDIA DLSS card (`src/dlss.rs`): the requirements with a
green or red dot (Windows; an NVIDIA RTX card by the name Windows gives the attached
displays' adapters, the game asks the driver itself at start; the four upscaling and four
frame generation files in the `dlss` folder), and Download DLSS…, Open dlss folder, NVIDIA's
release page, Check again. Download DLSS… opens NVIDIA's licence (`nvf_dlss_files::LICENCE`);
**I accept** takes a mouse click only, as in the game, and starts
`nvf_dlss_files::download::start_into`: the game's own download, moved into the shared crate
`crates/nvf-dlss-files` with its pins, signature checks and folder rule, so the two cannot
differ. Its progress shows on the card; the folder is `dlss` beside the game program the
launcher starts (`dlss::folder_for`; the same folder as the launcher's in a release, and
`engine/target/release/dlss` for a source checkout's launcher in `target/release`, where a
folder beside the launcher was never read by the game), `NVF_DLSS_DIR` when set. The launcher
never passes the developer test address.

## Updater (#2713)

`src/update.rs`; the deciding steps are pure functions with tests, the acting ones are tested
on fixture folders and a fixture zip/tar.gz (no real release is downloaded by any test).

- **Check.** Only while "Fetch news" is on (`[Launcher] News`): the release list is fetched
  with the news, so turning news off turns update checks off too. The newest release is the
  highest version of the list, drafts left out (every release so far is a pre-release, so
  `releases/latest` answers 404); it counts when it is later than the launcher's own version
  (the workspace version, the same as the game's in a release archive).
- **Which file.** The archive for this build's target, by the exact name the release workflow
  packs (`.github/workflows/release.yml`): `NVForever-<tag>-x86_64-pc-windows-msvc.zip` on
  Windows, `NVForever-<tag>-x86_64-unknown-linux-gnu.tar.gz` on Linux. Another system, or a
  release without that file, gets the release page only.
- **Integrity.** Every release carries `SHA256SUMS.txt` (the publish job's `sha256sum *`). The
  launcher reads it first, hashes the archive as it arrives and compares; no list, no line for
  the archive, or a different hash: nothing is installed (the partial file is deleted). This
  catches a broken or cut download, not a release replaced on GitHub itself (the list comes
  from the same place); signing the list (minisign or similar) would be the next step. What ties
  the archive and the list to this project is their address: both must be files of that very
  release of this repository, named as the asset is
  (`https://github.com/LootJunkieAzza/NVForever/releases/download/<tag>/<asset name>`,
  `update::fetchable`), or the update is refused. The same address under `Forever-Engine/NVForever`
  is taken too: the repository is to move to that organisation (#9647), and GitHub then
  redirects the release list but names the files in it under the new owner
  [observed: spf13/hugo, now gohugoio/hugo, 2026-12-22].
- **Staging.** `<cache>/updates/<tag>/` in NVForever's cache folder (`EngineHome::cache`, the
  local data folder on Windows): `<archive>.part` while it downloads, the archive once checked
  (a second Update now with a checked archive there skips the download), `unpacked/`. The
  folder goes through `guard_write` (never the game folder or `My Games\FalloutNV`); the tag
  comes from the network, so it must be letters, digits, `.`, `_`, `-`. Unpacking refuses an
  entry that would land outside (`..`, absolute, a drive), links and devices, and an archive
  without `nvforever` in it (releases before v0.8.0 have no launcher: the running one stays
  and restarts as itself). Staging folders of versions no newer than the
  running one are removed at the launcher's start.
- **Where it installs.** The folder the launcher runs from, wherever the player unpacked the
  archive. Refused (the dialog says why and offers the release page) when the launcher is a
  build of a source checkout (an ancestor has `engine/Cargo.toml`: update with git), when
  `nvforever(.exe)` is not beside it, or when the folder is inside the game folder the INI
  names (`[Game] Path`): `check_install` refuses it, every path the swap writes goes through
  `guard_write` with that folder, and the launcher registers it at start (`remember_game`), so
  no write of the launcher's lands in it.
  The home (saves, `NVForever.ini`, `plugins.txt`, mods, logs) is a different folder and is
  never touched: it is not in the archive, and the swap only moves the archive's files and the
  ones the last update listed.
- **The swap** (`update::plan`, then `update::apply`), in two phases so that a launcher
  closed or a PC losing power at any moment never leaves an install that cannot start:
  1. Plan: copy every file of the unpacked release; keep a copy of each of those already in
     the install, and of each file of `update/installed.json` (what the last update installed)
     the new release no longer has. A file the player put in the folder is never in either
     list. A payload path outside the install or in `update/` refuses the whole update.
  2. Stage (`stage`; nothing the install runs from changes): the files to be replaced or
     retired are copied into `<install>/update/previous/v<running version>/` (beside the
     install, not in the cache, which may be on another drive), each new file is copied whole
     beside its place as `<name>.nvf-new`, then the journal `update/swap.json` is written. A
     failure removes what was made and says so (naming anything that could not be removed).
  3. Commit (`commit`; renames only): each `.nvf-new` takes its place (a running program, the
     launcher itself, is first renamed to `<name>.nvf-old`: Windows lets a running program be
     renamed, not replaced), the retired files go, `update/installed.json` is written and the
     journal removed.
  If the second rename of a running program fails (a virus scanner holding the new file), the
  old program is renamed back, so the install never lacks it; the journal stays.
  A launcher that finds the journal at its start (`resume_interrupted`, in the folder it runs
  from even when `nvforever` is not there) finishes the commit: every new file is whole by
  then, so the swap rolls forward. An install or a roll back finishes a pending swap first and
  refuses when it cannot, so a new swap never stages over the kept previous version; when it
  did finish one, it stops there (the install now holds that release, not the running one):
  an install returns that version and the launcher restarts into it, a roll back asks for a
  restart first. The journal names the folder it was written for, and is followed only
  there; its paths are checked before they are followed (plain paths below the install,
  outside `update/`, through `guard_write` with the game folder), and each file to put in
  place must be staged or already in place. The manifest write and the journal's removal go
  through `guard_write` too. Without a journal it removes
  stray `.nvf-new` (a swap cut short while staging; the old release runs as before) and
  `.nvf-old` files. While the swap runs the window does not close (the close is cancelled with
  a word) and Play waits. Afterwards only the one previous version is kept under
  `update/previous/`: older ones are removed, and one that cannot be removed (a file in use)
  stays, with a `warning:` line on stderr naming it, and is tried again at the next update
  (#4593). The staging folder is deleted.
- **Not while it runs.** The game, the viewer and fnvtool of the install must not be running:
  the launcher waits while the game it started runs ("installs as soon as the game is
  closed"), and before the swap opens each program for writing, which Windows (sharing
  violation) and Linux (ETXTBSY) refuse while it runs; one that is running stops the install
  with its name.
- **Restart.** After the swap the launcher starts the new `nvforever-launcher` in the install
  with `--updated` and closes; the new one says "Updated to vX". A click on the window's X is
  refused only during the swap itself, so the launcher's own close afterwards goes through
  (#3117).
- **Roll back.** The Game folder page's Version card shows "Roll back to vX" when
  `update/previous/v<X>/` holds the game program. It is the same swap with the kept
  folder as the payload, so the current version is kept in its place (a second roll back goes
  forward again); the launcher restarts with `--rolled-back`.
- **The dialog.** Version, download size, the release notes (Markdown), "Your saves, settings
  and mods are not touched", Update now / Later / Release page. Then a progress bar (MB of MB
  while downloading, Cancel), "Checking the download", "Unpacking", "Installing". Offline, a
  failed check or a failed swap: the reason, "The NVForever folder is as it was", Try again /
  Release page. Closing the dialog lets a download carry on; the Update button opens it again.
  Downloads use their own HTTP agent: 15 s to connect and 30 s for any one read, no limit on
  the whole, so a slow line finishes and a dead one ends in an error.
- **Stable / Nightly** (#7279, docs/design/nightly-channel.md §5-§7, `src/channel.rs`). The
  Version card's **Build** row picks Stable or Nightly (experimental), stored as
  `[Launcher] Channel` (`Stable`, the default, or `Nightly`). The nightly is a second install
  in `<install>/nightly/` with its own launcher; each launcher drives its own game (the
  nightly ignores `[Launcher] Exe`). The first switch opens a dialog (what nightlies are, the
  size, "Copy my saves to Nightly", Install / Cancel), downloads the newest nightly from
  NVForever-Nightly's `releases/latest` with the same checks as an update
  (`update::install_new`), then writes the key and restarts into the nightly's launcher with
  `--channel`. Later switches only write the key and restart. At start, before any window,
  a launcher that is not the one the key asks for hands over to the other when it is
  installed (`hand_over_to_wanted_channel`; never after `--channel`, `--updated` or
  `--rolled-back`). On Nightly the version is the build id (`20261212.1`), shown as
  "Nightly 12 Dec 2026" with a NIGHTLY mark; its updater compares build ids and keeps one
  previous nightly as `update/previous/v<build id>/`. The nightly's Version card also has
  **Choose a nightly…** (#8081): every nightly still published on NVForever-Nightly (the
  newest 7), newest first, the running one marked; the kept one rolls back at once, any other
  goes through the update dialog ("Run Nightly 12 Dec 2026 in place of …", Install it), so the
  one it replaces is kept and the next start offers the newest again. Remove Nightly (Stable's Version card,
  after a question) deletes `nightly/` and the nightly cache; its saves stay in
  `saves/Nightly`.
- **Crates.** `zip` 9 (MIT; deflate only, no AES/bzip2/lzma/zstd), `tar` 0.4 (MIT/Apache-2.0,
  no xattr), `flate2` on zlib-rs and `sha2`, both already in the workspace; `cargo deny`
  passes.

## Add Source links (#8454)

[design] At startup the installed desktop launcher registers `nvforever://` for
the current user in the background. Windows uses the URL Protocol marker under
`HKCU\Software\Classes\nvforever`. Linux installs a hidden desktop entry in
the XDG user applications directory and asks xdg-mime to select it. Matching
values and files stay untouched. Registration failure never blocks startup.

[design] Channel switches preserve `--add-source`. The first launcher holds a
file lock in the home and checks its inbox once a second. Other invocations atomically queue validated repository names. The
receiver validates again and requests focus for one confirmation at a time.
A link alone neither saves a source nor fetches its catalog. The OS releases
the lock on exit, including after a crash.

[design] Release the lock before a channel switch, rollback or update restart
and reclaim it if spawning fails. Defer delivery during manual source entry.
Reject symlinks and Windows reparse points at the inbox, lock and message paths.
Scan in filename order, skipping non-files and discarding malformed messages
or messages larger than 512 bytes so later links can still reach the user.

[design] Only absolute Windows executable paths without percent placeholders,
trailing backslashes, quotes or control characters qualify. Request registry
query and set access only. On Linux, if the desktop entry is unchanged, query
the scheme default before setting it. Neither command inherits terminal I/O.

[documented: Microsoft, Registering an Application to a URI Scheme,
https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/platform-apis/aa767914(v=vs.85)]
The Windows open command quotes both the executable and `%1`.
[documented: freedesktop.org Desktop Entry Specification 1.5, The Exec key,
https://specifications.freedesktop.org/desktop-entry-spec/latest/exec-variables.html]
The Linux entry escapes the quoted executable for both parsing layers and
passes one URL with `%u`.

## Not yet

- What kind a row is, its default and a list's choices come from the INI and a short table, not
  from the game. Better: the game writes its settings catalogue (kinds, steps' words, choices,
  defaults) to the home at each start, and the launcher reads it.
- Screen readers: eframe's `accesskit` brings zbus on Linux (unmaintained, RustSec), so it is off.
- No folder picker on Linux (rfd's portal backend brings zbus too): the folder is typed.
- Updater: the checksum list is not signed; no automatic install without the player's click;
  no update of a launcher installed outside a release folder (a package manager's copy).
