# Launcher mods: a named profile, and where new files go

The launcher's own manager keeps each mod as one folder under the home's `mods`
directory. This note is the design for saving that page as a named profile, and
for a later output folder. It is not an import of another program's code. Reading
an existing instance with `--mo2` stays a separate, read-only path
([mod-folders.md](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/design/mod-folders.md),
[#1526](https://github.com/LootJunkieAzza/NVForever/issues/1526)).
The file layout that reader already understands is written up in
[mod-organizer-profile.md](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/spec-notes/mod-organizer-profile.md).
The files this page writes are in
[launcher-profile.md](../spec-notes/launcher-profile.md).
The rules for the Mods page and for a start without `--mo2` are in
[mod-manager.md](../spec-notes/mod-manager.md).
This note does not add facts about the original game.

No settings row is added. If one is added later it follows
[settings-page.md](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/design/settings-page.md) §0.

## The page layout

[design] On first entry a warning sits over both panes while the sidebar stays usable.
The dialog fits the page width and scrolls its text above the buttons. Windows suggests
Mod Organizer 2 and Linux suggests Fallout Linux Manager (FOLM). Other systems show
only the warning. See the [dismissal rules](../spec-notes/mod-manager.md#first-visit-to-mods).

The Mods page follows Mod Organizer 2's arrangement, as the maintainer suggested on
[#3122](https://github.com/LootJunkieAzza/NVForever/pull/3122). The layout and ideas
come from MO2; its code does not. Only this page changes.

- **Two panes.** The mod list is on the left and a set of tabs is on the right. A splitter
  divides them, and the launcher remembers where it was left.
- **Toolbar.** Above the list: the profile switch, Save, Apply, Refresh and a menu. Every
  other profile action is on the Profile tab.
- **Mod list.** One table row per mod, with these columns:
  - Mod: a tick box and the mod's name.
  - Type: read from the mod's files (data, game-root or both), or `linked` for a folder
    added in place. Mod Organizer 2's own `meta.ini` at the top of a folder is not a
    game-root file, and it is not counted in conflicts either. A folder with no plugin, no
    archive and no file below a folder the game reads in `Data` (`meshes`, `sound`,
    `interface`, `nvse` and the like) is marked "no game files".
  - Tags: the mod's own labels, kept in a launcher-side file that follows a
    renamed mod.
  - Conflicts: how many other mods this one wins and loses files against.

  Priority and plugin count are optional columns. Priority counts from 0 at the top (as MO2
  numbers it [hypothesis: to confirm on a running MO2]); a higher number sits lower and wins. A locked mod or a mod with a problem gets
  an icon, and the details are in its tooltip. Separators are written as MO2's
  `Name_separator`. They can collapse, and dragging one moves its group with it. Dragging
  works only while the list is in priority order. The right-click menu of any row can
  also collapse or expand every separator at once, the ones a filter hides too; whether
  each one is collapsed is kept in the lock file beside the list (`mod-locks.txt`, or a
  profile's `locks.txt`), not in the list itself.
- **Search.** The search box matches name, type, tag and note. A filter list beside it
  picks All, On, Off, Conflicts or Has plugin.
- **Tabs.**
  - Plugins: the load order and backups. Each row shows its mod index in hex, counted only
    over the plugins that load (on, found, readable and not left out for their masters), as the form IDs in a
    save use it; a plugin that does not load, or one past the 255th, shows a dash.
  - Conflicts: which mod wins each file.
  - Overwrite: every file below the launcher home's `overwrite` folder, with its size and a
    **Make a mod from it** button that moves them into a new mod at the bottom of the list, the
    highest priority, where its files win. The game does not load this folder, so until then its files
    win over no mod [design: only Make a mod reads `<home>/overwrite`; the engine writes into
    the mods folder itself, `engine/nvf-play/src/script.rs`].
  - Downloads: the archives kept in the launcher home's `downloads` folder, with their size
    and the mod each one made. A copy of an archive (or of a single file installed by itself,
    such as a plugin) is put there after its install succeeds; one of another size under the
    same name replaces the kept one, and one of the same size is taken as the same archive.
    The copy runs off the UI thread: the tab shows how far it is with a bar, the Mods toolbar
    shows its percentage, and closing the window while it runs asks first. When the launcher
    closes itself meanwhile (Close the launcher when the game starts, or the other launcher
    started by an update or a roll back), it asks whether to close now, losing the copy, or
    when the copy ends. Nothing is downloaded from the internet. **Install…** opens the
    installer with it again, and **Remove** deletes the kept copy after a second click (the
    mods it made stay).
  - Saves.
  - Tools: outside programs the player adds by file picker (a program, a `.sh` file or an
    AppImage), each with its own arguments and starting folder. A path inside the game
    folder is stored relative to it; a path that is gone says "not found" and **Locate…**
    sets it again. **Run** starts the program beside the launcher. Programs see the game
    folder's `Data` as it is: the mod list's layers are not visible to them yet. Nothing is
    downloaded, bundled or looked for online. Such a program (xEdit, for one) may write into
    `Data`: that is the player's choice of program, as the maintainer decided on #5315
    (2026-12-07); NVForever itself still writes nothing into the game folder. So the first
    **Run** of each program shows a notice saying it may change files in `Data`, with **Run
    it** and **Cancel**; once a program has started it is not asked about again, unless its
    path changes (`tools-ack.txt`).
    **Edit…** opens the tool editor as its own window, centred over the page `[design]`:
    Name, Program (**Locate…**), Arguments, Start in (the folder the program starts in;
    **Browse…** picks it, or off Windows opens the path box) and "Close the launcher when it
    starts", with **Save** and **Cancel** at the bottom; Escape or the window's close button
    is Cancel. With the close box ticked, a successful start closes the launcher the way Play
    does when "Close the launcher when the game starts" is on `[design]`. A tool's row shows
    its arguments, its folder and "closes the launcher" on its second line when set.

    `tools.txt` (in the launcher home) holds one tool a line,
    `name<TAB>path<TAB>arguments<TAB>folder`. A tool with the close box set takes a fifth
    field, `…<TAB>1`; a tool without it keeps the four-field line, which older launchers still read; they skip a
    five-field line, so a tool with the close box set is missing from their list, and lost if an older launcher saves the list `[design]`. A line with more than five fields is skipped.
  - Profile: the name box and Add profile, then the profiles as a list: a left click picks
    one, a double click loads it, and Load, Open folder, Duplicate, Rename and Delete act on
    the picked one (right-click a profile for the same menu).
  - FAQ, Resources and Log.

  A tab whose feature has not landed yet says so.
- **Buttons.** Install mod…, Add staged mod… and Catch new files. Dropping a file on
  the list still installs it. No button reorders mods or plugins automatically. Off
  Windows, Install mod… opens the desktop's own file dialog (kdialog, zenity or yad, started as
  a program; it asks for an archive) and installs the pick; when none of them is installed or it
  fails, a small box opens where a full path (an archive or a folder) is typed or pasted, and OK
  installs it as a pick would [design]. The zenity and yad options are [observed] from their own
  `--help`; kdialog's are [hypothesis] (`docs/design/launcher.md`).
- **An install runs in the background** (#5396). Unpacking an archive (Quick Install's OK
  or Manual) and copying a mod into the mods folder (OK, the wizard's Install, Manual's
  OK, the loose-file question, the folder pick) run on a thread of their own. A strip
  above the page names the archive or mod, the step (unpacking, the archive inside,
  copying) and a bar: bytes against the total when it is known, a moving bar for an
  outside unpacker (7z, unar, unrar, bsdtar) or a nested archive, and the file being
  copied. Files are unpacked, and files of 64 MiB and up copied, 1 MiB at a time, so the
  bar moves and **Stop** works inside one big archive file; smaller files keep the
  system's fast copy.
  - The rest of the page is off meanwhile, a second install is refused, and Play,
    Co-Op and the benchmark wait (finishing an install writes the lists and
    `plugins.txt`). An update of the launcher waits too.
  - **Stop** ends the step at the next piece, file or entry, kills an outside unpacker,
    removes the temporary folder (the wizard and Manual keep theirs for another try)
    and what was copied into the mods folder, and puts back a mod of that name it was
    replacing (it went to `recycle` first). When something cannot be removed or put
    back, the message names it. An outside tool's listing is not stopped; it is short.
  - Closing the window asks first, like a running copy into Downloads; the
    launcher's own closes (update, roll back) wait the same way. Quit anyway stops the
    install and closes once it has: an unpack waits at most 3 s, a copy until its undo
    is done. A partly unpacked copy can stay in the system's temporary folder.
  - A copy is made in `mods/.nvf-installing/` and renamed into place, so a crash or a
    kill never leaves a half-made mod folder. A mod being replaced moves into `recycle`
    only once the new copy is complete, after a journal is written; a launcher start puts
    it back if the swap was cut off, and removes dead copies
    ([mod-folders.md](mod-folders.md), "Folders that are never mods").

### Selection (X2)

`[design]` The mod list selects like a file manager's list (`src/mod_select.rs`):

- A plain click selects that mod alone and makes it the anchor.
- Ctrl (Cmd on macOS) + click adds the mod to the selection or takes it out, and makes it the anchor.
- Shift + click selects the visible mods between the anchor and the clicked mod, in either
  direction. Separators and rows hidden by the search or the filter are skipped. The anchor
  stays, so a second Shift + click grows or shrinks the range from the same mod. Without a
  visible anchor it selects the clicked mod alone.
- Ctrl + Shift + click adds that range to the selection.
- A right click on a mod outside the selection selects it alone; on a selected mod it keeps
  the selection.
- A click no longer filters the Plugins tab. The mod's context menu has **Show only its
  plugins** (**Show all plugins** while it is the one shown); the Plugins tab's **Show every
  plugin** button still clears it.

The page is `mods_page` in `src/app.rs`; the tabs, the split and the log's line count are
its constants there.

### Large mod lists (X3)

To size the Mods page data path and per-frame row cost before the column table (X4) and
Milestone 2 views (#7235, relates to #4589), `crates/nvf-launcher/src/mods_bench.rs` builds a
synthetic 1,800-mod home in a temporary folder at run time (no game data or binary art
committed) and times the launcher's own code in `src/app.rs` in three stages: `load_mod_rows`
and `scan_mod_folders` (the folder scan of `refresh_plugin_notes`), `clash_notes`, and the
per-row work `mods_page` does each frame (`shared_paths_text` among it). The module is
compiled into tests only. Setting `NVF_MODS_BENCH_HOME`
lets the ignored benchmark measure an existing home read-only.

**[observed: 2026-12-11, Linux x86_64, `--release` build (`cargo +1.100.1 test -p nvf-launcher --release --locked -- --ignored measure_1800_mod_list --nocapture`), hot NVMe cache]:**

- **Synthetic fixture shape:** 1,836 rows (1,800 mod folders, 1,620 enabled, 36 separators —
  one every 50 mods), 14,850 loose files (~8.25 files/mod across `meshes`, `textures`,
  `scripts`, and `config`, mixing unique paths with per-group and cross-list shared paths, plus
  top-level `meta.ini` ignored by `mod_file_keys`), 450 synthetic `.esp` header stubs (every
  4th mod), and 360 `mod-meta/<mod>/note.txt` files (every 5th mod). Produces 1,620 clashing
  mods and 11,004 clash pairs.
- **Stage 1 (`mod-order.txt` + full folder scan):** `240.46 ms` total
  - `load_mod_rows` (`read_dir` + `mod-order.txt` reconcile): `26.36 ms`
  - `refresh_plugin_notes` folder scan (`mod_file_keys`, `top_level_names`, `folder_type`,
    `note.txt`, `plugins_in_tree`): `214.09 ms` (`118.9 us/mod`)
- **Stage 2 (`clash_notes` across enabled mods):** `7.08 ms`
- **Stage 3 (per-frame row preparation across all 1,800 mod rows):** `2.88 ms` total (`1.6 us/mod`)
  - `modlist::folder_kind`: `0.25 ms`
  - `conflict_counts`: `0.75 ms`
  - `shared_paths` (allocated, sorted, and joined per row even when no context menu is open): `1.55 ms`
  - Priority column O(N^2) prefix count (when enabled): `0.33 ms`

**Recommendations `[design]`:**

1. **Move the folder scan off the UI thread.** Even on a warm Linux NVMe cache with only
   ~8 files per mod, Stage 1 blocks the UI thread for `240.46 ms` (`214.09 ms` in the folder
   scan plus `26.36 ms` in `load_mod_rows`'s O(N^2) reconciliation). On a real 1,800-mod
   instance with cold disk cache, large texture/mesh packs, or Windows NTFS metadata latency,
   this scan will stall the window for seconds `[hypothesis]`: not measured. Run `load_mod_rows`, `refresh_plugin_notes`,
   and `clash_notes` on a worker thread (replacing the O(N^2) scans in `load_mod_rows` with
   hash lookups) and publish the snapshot back to `App` when ready.
2. **Virtualize the mod list rows in X4 and stop doing per-row work for off-screen rows.**
   `2.88 ms` is only the Rust data preparation before `egui` lays out and tessellates 1,836
   row widgets every frame; together they push past a 60 Hz (`16.67 ms`) frame budget
   `[hypothesis]`: the egui layout was not measured. The X4
   column table should virtualize visible rows (e.g. `ScrollArea::show_rows` / `egui_extras`
   table body), compute `shared_paths` lazily only when a row's context menu is opened (saving
   `1.55 ms` — over half of Stage 3), precompute `folder_kind`, `conflict_counts`, and priority
   indices once per scan/reorder instead of per frame, and avoid the O(N^2) priority prefix
   count.

## New, missing and refreshed mods

- A listed mod whose folder is not in `mods` keeps its row, marked "missing", on the page,
  across restarts and in a loaded profile, until the player removes it. Its plugins keep
  their lines, and the game is not given its folder [design].
- `mod-plugins.txt` in the launcher home records each listed mod's plugins, `mod<TAB>plugin`
  a line, the mod's name in lower case, so this works after a restart [design].
- A folder put into `mods` by hand is listed off. With no `mod-order.txt` yet, every folder
  is on. A mod the launcher installs is on [design].
- The game loads a folder `mod-order.txt` does not name, so Play, Co-Op and the benchmark
  first list any such folder, off [design].
- **Refresh** finds new folders and their plugins, drops the lines of plugins whose files are
  gone (not a missing mod's) and reads the launcher's profiles again. If the open profile's
  folder is gone, no profile is open afterwards and the lists stay on the page [design].

## Refresh by itself

When the launcher window gets focus back while the Mods page is open, the page does what
**Refresh** does, without the button [design]:

- The scan of the mods folder runs on a thread of its own and the list on screen stays until
  it is ready (`app/scan.rs`). Reading the profiles is quick and happens when the scan is
  taken [design].
- It waits while the game, the benchmark or an install runs, a row is being dragged, or a
  rename, removal, separator, profile deletion or Apply question is open, or the home folder
  is being copied; it runs after. Selected mods stay selected [design].
- Coming back to the Mods page from another page does the same, so a refresh deferred while
  the page was shut is not lost [design].
- A scan that found what the page already shows changes nothing and says nothing. Otherwise
  one line says what changed (for example "Mods refreshed: 2 new, 1 missing."). An error
  message already on the page is left alone [design].
- If the rows changed while it ran (a rename, an install), its result is dropped and it
  scans again [design].
- A scan whose thread sends nothing, and one that cannot read the mods folder, are tried
  again after a pause a few times, then wait for the next focus [design].
- There is no setting for it. The list files (`modlist.txt`, `plugins.txt`) are not watched
  for outside edits [design].

## A profile is a name and two lists

The player types a name. **Add profile**, and **Save** while a profile is open,
write the profile: the folder order on the left and the plugin order on the right. The name is one
plain folder name, not a path. An empty name is refused.

The profile is a folder under the launcher home, `profiles/<name>/`. Saving
writes these six text files (`write_profile_lists` and `write_profile_side`):

| File | What it holds |
|---|---|
| `modlist.txt` | One mod folder per line. `+` means on, `-` means off. The winning folder is first in the file. The page shows that folder last, which is the order the page already uses when it reads a list. |
| `plugins.txt` | The plugins that are on, one per line, a `*` before the name. |
| `loadorder.txt` | Every plugin on the page, first loaded first. |
| `locks.txt` | The locked mod folders, one name per line. Mod Organizer 2's list has no lock mark, so locks are kept beside it. |
| `note.txt` | The note on the profile. |
| `archives.txt` | Archive names stored with the profile, one per line. The mod list does not show them. |

Saving the same name again replaces those six files and leaves any other file
in the folder. Nothing is copied. The mods folder is not the place a profile is
written.

A dropped folder is only for reading an older list. The drop fills the path
line. The path cannot be typed. **Read** lists profiles in that folder, and
**Load** puts the chosen lists on the page. A save does not write into the
dropped folder, so an older instance is left as it was.

**Load** of a profile this page saved puts both lists back. The plugin backup
list (the dated copies made when the live list is saved) is a different store.
**Save backup** used to write `plugins.txt.bak.1` beside the live list, which
that dated list never shows. It now writes a dated copy into `plugin-backups/`:
a `lists-<stamp>/` folder with the four list files (`modlist.txt`,
`plugins.txt`, `loadorder.txt`, `locks.txt`) and `plugins-<stamp>.txt`
(`save_dated_backup`). It does not write the named profile.

## What is not written

The profile save does not write the game folder, `Documents\My Games\FalloutNV`,
or the original game's plugin list. That is the install rule
([install-layout.md](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/design/install-layout.md)).

**Apply** writes the launcher home's `plugins.txt` and `mod-order.txt`. The same two files are written when the mod list or the load order changes, with no profile open and without pressing **Save** [design]. That write does not make a backup. A dated copy is made only when **Save backup** is pressed. Those home files are what the next launch of the launcher reads. The game process does not read `mod-order.txt`. When the launcher starts the game it passes each enabled folder as `--mod-layer`, lowest priority first. On Windows a command line holds at most 32,767 characters [documented: Microsoft's CreateProcessW reference], and each enabled mod adds its folder's full path, so a long list (some 300 to 400 mods under a usual path [hypothesis: estimated from the path lengths, not measured]) would not start: the launcher counts the line first and, when it is too long, says so and does not start the game (`launch::check_command_line`; the benchmark's start too) [design]. An open profile is updated as well and still overrides the home lists when that profile is opened. **Save**
writes the profile's six text files and **Load** reads them. None of them link or copy
files into the game `Data` folder. The game still reads a plugin, an archive, or a loose file that was installed in `Data`. The facts of what the game process then reads are in
[launcher-mod-visibility.md](../spec-notes/launcher-mod-visibility.md).

## Output folder, not built yet

Files the game or a tool creates while running, other than the saves the
launcher already keeps, should land in one folder under the home, `overwrite`.
It is the last layer: the same relative path in `overwrite` wins over a mod
folder. It is not a profile, and it is not a copy of `Data`. It is not created
by the named-profile save.

## What stays read-only

`--mo2` still only reads another program's instance and profile. The launcher
does not write that instance's profile folders, its output folder, or its INI
files.
