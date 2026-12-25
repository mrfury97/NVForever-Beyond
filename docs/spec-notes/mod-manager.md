# Spec note: the launcher's mod manager

NVForever's own rules for the Mods page and for what a start without `--mo2`
reads. This is not a claim about the original game, and it is not another
program's deploy step. No code was copied. The game `Data` folder is not
written.

The smaller notes are
[launcher-mod-visibility.md](launcher-mod-visibility.md) (what the game
process reads) and [launcher-profile.md](launcher-profile.md) (a named
profile). `--mo2` is a different, read-only path
([mod-organizer-profile.md](mod-organizer-profile.md)).

## First visit to Mods

[design] The first visit in each launcher process warns that the manager is unfinished,
even before a game folder is picked. The sidebar, the introduction after it closes and
`NVF_LAUNCHER_PAGE=mods` use the same entry point. Only `--mo2`, launcher screenshots
(`NVF_LAUNCHER_SHOT`) and mobile builds are exempt. An open dialog finishes first.
The warning then precedes new dialogs and blocks only Mods. The missing-master check
on Play is unchanged.

[design] “Continue for now” starts focused and lasts across page and profile changes
until the process exits. It writes nothing. Escape does nothing here. “Skip…” asks
twice, first “Skip for good” and then “Yes, skip it”. Each question focuses Cancel.
Cancel, Escape or closing a question returns to the warning. Only a successful final
save dismisses it. A failed save leaves the error on the second question for retry.

[design] In the home `NVForever.ini`, the launcher compares its own channel's
`[Launcher]` key (`ModsWarningSkippedStable` or `ModsWarningSkippedNightly`) with
`version()`. Only an exact match suppresses the warning. Missing, zero, malformed or
older values show it again. Changing channels preserves the other channel's choice.
Official nightlies get a new `NVF_BUILD_ID` from the workflow. Without a build id,
`version()` uses `CARGO_PKG_VERSION`, so local builds can keep the skip until the
release version changes.

## Where a mod lives

[design] Each mod is one folder under the launcher home's `mods` directory.
The home is `~/.local/share/nvforever` on Linux (or `$XDG_DATA_HOME/nvforever`)
and `Documents\My Games\NVForever` on Windows, unless `NVFOREVER_HOME` is set
(code: `EngineHome::default_root` in `crates/fnv-install/src/lib.rs`).

A mod's meshes, textures, and archives sit in that folder, or in a `Data`
folder inside it when the mod has one (code: `plugins::mod_content_root`).
They are not copied, hard-linked, or symlinked into the game `Data` folder.

A plugin, archive, or loose file that is already in `Data` is still read. The
mods folder does not hide the base game or a mod that was installed there by
hand (code: `plugin_path_layered`, `Vfs::open_launcher_mods`).

## The home lists

(code: `App::save_mods` and `App::remember_lists`) The launcher
keeps three text files in the home:

- `plugins.txt`: which plugins are on, and their load order. A `*` turns a
  line on. The format is NVForever's own
  (code: `crates/fnv-install/src/plugins.rs`).
- `mod-order.txt`: which mod folders are on, and their order, in Mod Organizer
  2's `modlist.txt` form, so MO2 can read it [design: every list
  file stays readable by MO2]. One line a row, the **highest priority
  first**: `+name` on, `-name` off, a separator as `-<name>_separator`, CRLF
  line ends, no header [documented: docs/spec-notes/mod-organizer-profile.md,
  `modlist.txt`; `fnv_install::mod_order`]. The first on-line wins a loose-file
  overlap (code: `plugins::mod_content_layers`). The page shows that
  winner at the bottom of the list.
- `mod-locks.txt`: the locked mods, one name a line. MO2's list has no lock
  mark, so locks are kept beside it [design].
- `mod-tags.txt`: each mod's own tags, one line a mod: `Name<TAB>tag1,tag2`,
  names compared without case; a mod with no tags has no line. Unlike the
  three above it is not a list and it is the same in every profile: the page's
  Tags column and its Tags window read it; that window writes it, and so does a
  rename, which carries the mod's tags to its new name [design] (code:
  `fnv_install::mod_tags`, `App::write_mod_tags`).
- A rename (Rename mod…, refused while the game runs) also carries the mod's
  `mod-meta/<name>/` folder (its note, install source and installer choices)
  to the new name; a folder already there under the new name, left by a mod
  removed earlier, goes into `recycle` first. If that move fails, the mod
  folder gets its old name back. The new name is then written into every list
  kept on disk that names the old one: the home's `mod-order.txt` and
  `mod-locks.txt`, and each launcher profile's `modlist.txt` and `locks.txt`,
  read and written back in their own forms (order, on/off, locks and
  separators kept). An MO2 instance's profiles and the dated backups are not
  changed. A list that cannot be written is named in the page's message
  [design] (code: `modlist::rename_in_list`, `modlist::move_mod_meta`,
  `App::rename_in_saved_lists`).
- `tools.txt`: the Tools tab's outside programs, one a line:
  `name<TAB>path<TAB>arguments<TAB>folder`. A path inside the game folder is
  stored relative to it, forward slashes and all; arguments are split where
  whitespace is outside double quotes [design] (code: `crate::tools`,
  `App::run_tool`).
- `mod-plugins.txt`: each listed mod's plugins, `mod<TAB>plugin` a line, so a mod
  whose folder is gone keeps its plugins' places [design] (code:
  `modlist::read_mod_plugins`, `App::refresh_plugin_notes`).
- `tools-ack.txt`: the programs whose first Run showed the notice that they may
  change files in the game's `Data` folder and then started, one stored path (as
  in `tools.txt`) a line, sorted. A program not listed, or one whose path
  changed, is asked about again [design] (code: `tools::read_acks`,
  `App::tool_ask_window`).

The home also keeps the Downloads tab's archives in `downloads/`: a copy of each archive
(or single file, such as a plugin, installed by itself) whose install succeeded, so it can
be installed again. The copy is made off the window's
thread after the install. Nothing is downloaded there. The mod
each archive made is read from the install record in `mod-meta/<mod>/source.txt`
[design] (code: `App::keep_download`, `App::library_tab`). A copy is written as
`<archive>.nvf<pid>.part` (the launcher's process id) and renamed once whole; the tab never
lists a `.part`. On start the launcher removes the `.part` files of copies cut short: those
whose launcher is gone, and plain `<archive>.part` ones from earlier launchers, never a running
launcher's [design, #5395] (code: `part_path`, `sweep_parts`).

A `mod-order.txt` in the launcher's earlier form is still read: lowest priority
first, `*` on, a bare name off, `=` locked, `% name` a separator, `;` a comment.
The `;` comment, a `*` line or a bare name marks that form. The next write
turns it into MO2's form (code: `mod_order::read_mod_order` and its
tests).

All three are written when the list changes, with no profile open and without
pressing **Save** (code: `App::save_mods`, `App::write_mod_order`). Closing the launcher and opening it again restores that
list. A profile is not required for this.

When the page opens, a plugin found only in mod folders that are off is
unticked; it stays in the load order. A plugin the game would still read on a
start through the launcher keeps its tick: one that a folder that is on has,
one loose at the top of the mods folder, or one in `Data` [design]
(code: `App::drop_inactive_mod_plugins`, `only_in_off_folders`).

Writing them does not make a backup. A dated copy is made only when
**Save backup** is pressed (code: `App::save_dated_backup`).
Lowering the number of backups kept asks before the oldest copies are deleted.
The mods themselves are not deleted.

## Where an install may write

The archive formats and the FOMOD installer's rules, with their sources, are in
[fomod.md](fomod.md).

An install writes only inside the new mod's folder [design]. Every path an archive
entry or a FOMOD installer names is taken as plain names under that folder
(`fomod::rel_path`). A path is refused when it holds `..`, starts with `/` or `\`
(a root), or holds `:` (a drive such as `C:`, or a Windows stream name). Then each
file's folder is made and checked to be inside the mod folder once it exists, so a
link already there cannot lead out (`fomod::place_in`). Zip, tar and FOMOD copies
go through both checks, and a zip entry's name also through the zip reader's own
check (`enclosed_name`). An outside program (for `.7z` and `.rar`)
unpacks by its own rules, so it first lists the archive and every name it lists goes
through `rel_path`; links are refused after it unpacks (`fomod::extract_external`).

The one plugin link outside an install (`NVFOREVER_PLUGIN_SEARCH`, see
`plugins::link_into_mods`) is refused into the game folder (Data's parent, Data
included) and anywhere `guard_write` refuses: the remembered game install and
`Documents\My Games\FalloutNV`. The variable's folders are split as the system
splits `PATH` (`;` on Windows), so `C:\Mods` stays whole [design].

## What the game is given

The game process does not read `mod-order.txt`. When the launcher starts the
game it passes each enabled folder as `--mod-layer`, lowest priority first
(code: `launch::spawn`). The last layer wins.

A start that was not given `--mod-layer` still layers every mod folder, in
name order. Folder on/off is not applied on that path
(code: `plugins::mod_folder_layers`). A start from Mod Organizer 2 (its virtual
file system loaded) is the exception: it layers no launcher mod folder, as
`--mo2` does, unless `--mod-layer` names some [design, #6738] (code:
`setup::launcher_mods_used`). Every start other than `--mo2` and the stock
benchmark logs which: `setup: launcher mods folder: N folder(s) layered (…)` or
`… not used (Mod Organizer 2 start: …)`.

`--mo2` is not this path. It still only reads another program's instance.
The launcher does not write that instance.

## Masters the game would refuse

The game starts without an enabled plugin whose master is not in the load order
or loads after it, and without every plugin that needs a plugin it left out
[documented: `fnv_esm::loadorder::drop_unloadable`, called by the game's
`world::open_plugins`]. The plugin list marks those plugins before the start, so
the player sees it before playing:

- A plugin's masters are the `MAST` names of its header record, in order
  [documented: docs/spec-notes/esm.md, "TES4"; `plugins::read_masters`]. Only
  the 24-byte record header and that record are read.
- A master is **missing** when the game would open no file of that name: none in
  a mod folder that is on, none loose at the top of the mods folder, none in
  Data. The check asks the game's own lookup for this, from the page's rows
  [documented: `plugins::layered_plugin_files`, which the game uses on a start
  through the launcher]. A master whose only copy is in a folder that is off is
  missing.
  A master is **off** when its file is there but it is not ticked. A master
  **loads after** the plugin when it is ticked but lower in the list. A master
  the game leaves out for its own masters makes its dependents go too.
- A header record that is compressed (flag `0x00040000`) or cannot be read is
  shown as "masters not checked". It is never shown as fine, and it is not
  counted as left out [design].
- The check runs again only when the load order, a plugin's on/off or the mod
  folders change; the mod folders are walked again only when the folders' order
  or on/off or the folder scan change, and each header is read once per scan. A
  frame compares a fingerprint of those [design].
- The count by the Load order heading is of plugins left out for their masters.
  A ticked plugin whose own file is in no folder that is on is already greyed on
  its row ("Not in a ticked mod, and not in Data") and is not in that count
  [design].
- Play, Continue and the other starts ask "Play anyway" or "Cancel" while a
  plugin would be left out [design]. Nothing is written by the check.

## The plugin list's Origin column

[design] The Origin column names where the game reads each plugin on a start
through the launcher. It uses the game's own lookup over the page's mod
folders that are on, lowest priority first, then `Data`
[documented: `plugins::layered_plugin_files`, and
`launcher-mod-visibility.md` "What the game process reads"]:

- the name of the highest-priority mod folder that is on and has the plugin,
  anywhere in that folder (a plugin beside a mod's `Data` folder counts);
- `mods folder` for a plugin left loose at the top of the mods folder, outside
  every mod folder;
- `Data` for a plugin that only the game's `Data` folder has.

A plugin found only in mod folders that are off shows the highest such folder,
greyed, with "(off)": the game does not read that copy. A plugin with no file
in any of these shows a dash [design].

The column follows the page as it is, before **Apply**: turning a folder on or
off, or moving it, changes the column at once. What each folder holds comes
from the page's last scan of the mods folder (opening the page, **Refresh**,
an install, a rename), so turning a folder on or off reads no file. The scan
lists a folder as the game's lookup does (`plugins::plugins_in_tree`), and a
test checks the column against `plugins::layered_plugin_files` [design].

Clicking the column's heading sorts the list by origin, A to Z, then Z to A,
then back to the load order. The sort changes only what is shown: the load
order and `plugins.txt` stay as they are. A sorted list cannot be dragged
[design].

**Open Origin in Explorer** on a plugin's menu opens the folder the column
names with the system's file browser: the mod folder, the mods folder, or the
game's `Data` folder. Opening a folder writes nothing. Clicking a plugin marks
the mod its origin names in the mod list [design].

## A named profile

[documented: docs/spec-notes/launcher-profile.md] **Save** writes
`<home>/profiles/<name>/` and only its six text files: `modlist.txt`,
`plugins.txt`, `loadorder.txt`, `locks.txt`, `note.txt` and `archives.txt`.
**Load** puts those back on the page. An open profile
overrides the home lists the next time that profile is opened. The home lists
still exist on their own.

## Not in this manager

- The game `Data` folder is not written. Neither is
  `Documents\My Games\FalloutNV` (code: `guard_write` in
  `crates/fnv-install/src/lib.rs`).
- An `overwrite` folder is not a layer: the game is not given it, so a file
  there does not win over a mod folder (code: `launch::spawn`,
  `plugins::mod_content_layers`). The launcher uses `<home>/overwrite` only for
  **Make mod below**, which moves that folder's loose files into a new mod and
  then makes the folder again, empty (code: `App::make_mod_below`). Nothing
  else creates it. As the highest layer it is planned, not built
  [design: docs/design/launcher-mods.md].
- Nexus and ModPub downloads are not part of the running launcher.
