# Data-relative file enumeration

[documented] `GetFilesInFolder` (alias `GetFiles`) and `GetFoldersInFolder`
(alias `GetFolders`) enumerate names under Data, accept an optional wildcard
filter, and accept an empty directory to enumerate Data itself. Sources:
https://geckwiki.com/index.php/GetFilesInFolder (revision37182) and
https://geckwiki.com/index.php/GetFoldersInFolder (revision34868), read2026-11-14 by the original proposal author. Fresh independent retrieval
returned HTTP403; no new page revision was independently verified.

Repository source context (original7201 inspection; preserved in this main78408 integration):
`mod_files::Roots::read` is the ordered Data-layer list. The engine's
`script_input::mod_file_roots` supplies home/mods followed by VFS Data; the
fnvtool script/query routes supply Data, and script-runner can prepend authored
Data-layout roots. `script::ScriptState::new` separately selects the write root.
`docs/design/install-layout.md` describes home/mods layered over game Data.
Enumeration does not consult `Roots::config` or archives (the host's index, below, aside); this
leaf preserves that existing scope. The host's once-per-process root setup is
unchanged.

Repository source context: `mod_files.rs`. The old enumeration branch directly
joined a request to each root and its parent. That could include names from a
parent namesake directory; on Windows a parent-component request could escape
Data. Other Data path consumers already use `find_dir`/`on_disk` for component
validation and case-insensitive directory resolution.

[hypothesis: implementation policy] Enumerate only each Data read root through
that existing checked directory resolver. Preserve optional glob matching,
empty-directory behavior, original name spelling, first-root case-insensitive
deduplication and sorted results. Preserve extensionless, dot-prefixed and
deployment-marker filenames. This is the existing lexical policy, not a new
physical symlink/junction guarantee.

[documented] `ReadArrayFromFile` is game-relative:
https://geckwiki.com/index.php/ReadArrayFromFile. Its separate `read_root`
GameRoot/game-parent behavior was unchanged by that work (#9642 changed it
since: the next section). INI sibling-path handling is also unchanged. Restricting enumeration roots does not remove an ordinary metadata
file already inside Data or suppress a caller's schema warning.

[hypothesis: authored controls] Four dedicated-process Game query controls use
fresh owned directories. They discriminate parent-only files and folders, invalid
requests beside outside sentinels, and legitimate Data/layer/case/nested/dot-folder/
extensionless/filter neighbors. A game-relative array-read positive control
protects the other API's root policy. Original source assertions are unchanged.
The controls cover the public compiled-query boundary; execution results belong
to the exact tested revision. No native or installed-mod compatibility claim is
made from this authored coverage contract.

## Reads of `Data\...` paths (#9642)

The readers whose path is relative to the game's folder (ReadArrayFromFile,
ReadStringFromFile, RunBatchScript, SUP's ReadINI...FromFile set and pReadFile through
`ModFiles::read_root`; ReadFromJSON and SUP's JSON and Excel files through
`read_root_bytes`) share one order, `ModFiles::root_source` [design]:

1. this session's write of that path;
2. NVForever's copy, `GameRoot\<path>` in its layer;
3. for a path that starts with `Data\`, the Data the game sees: this session's write
   there, then `read_data_file` (NVForever's layer, the game's Data and the other read
   roots on disk, then the host's index: a Mod Organizer 2 merge's mod folders, and the
   archives);
4. the game folder's own file.

Every part of the path is matched in any case, and a path `on_disk` refuses (a root, a
drive, `.`, `..`) reads nothing. The writers that append start from the text found so and
write only NVForever's copy. Before, the text readers skipped step 3, so a file that only
a mod folder held read as missing while GetFiles listed it and FileExists gave 1
[observed: NVForever 0.10.1 with `--mo2`, issue #9642: ReadArrayFromFile gave no array].
Under Mod Organizer 2 the original sees the mod's file there [hypothesis: the issue's
expectation, not run in the original].

Two things the order does not settle: whether the original's text readers see a file that
is only in an archive (NVForever's do, as its byte readers did before) [hypothesis: they do
not], and a file both loose in the game's own Data and in a mod folder, for which the
game's Data answers in every reader here since #4490, where Mod Organizer 2 gives the
mod's [hypothesis].

## Roots the host's index holds (#4490)

With a Mod Organizer 2 profile merged over Data (`--mo2`) the read roots also hold every
enabled mod folder, and the host's VFS already indexes their loose files. From
`Roots::hosted_from` on (the game's Data excepted) those roots are not walked on disk:
the file questions (FileExists, the INI and CompileScript reads, `read_loose`, the
folder listings, GetFilesInFolder and GetFoldersInFolder, the data-folder INIs) ask the
host's `lookup` and `reader`, and the listings its `list` (`Vfs::loose_paths_under`, a
range of the sorted loose keys). Loose files only: archives are still not listed. NVForever's
own layer and the game's Data are still walked on disk. [observed in FadedLight's
Nuclear Sunset fork: 1,665 mod folders, FileExists ~133 ms a call and the start's Script
Runner files holding the loading screen 98 s; 6 s after. A mod's `Config` INI that sits
only in its mod folder is found through the reader.] Script Runner names a file that takes
250 ms or more, and after each moment the slowest extender functions of its files.
