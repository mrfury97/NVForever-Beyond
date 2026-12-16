# Vortex-deployed mods (#7951)

How NVForever reads a game folder whose mods were set up with the Vortex mod manager, and
what it says about it. Code: `crates/fnv-vfs/src/data_setup.rs`, the mount in
`crates/fnv-vfs/src/lib.rs`, the start log in `engine/nvforever/src/main.rs`. Player page:
docs/vortex.md.

## What Vortex leaves in `Data`

- Each mod stays in Vortex's staging folder; deploying puts its files into `Data` as hard
  links, or as symbolic links when staging is on another drive (deployment methods
  `hardlink_activator`, `symlink_activator`, `symlink_activator_elevate`, `move_activator`
  [documented: the folder names under Vortex `src/renderer/src/extensions`; the strings
  stored are not checked]).
- A game file a mod replaces is moved aside as `<name>.vortex_backup` [documented: Vortex
  `LinkingDeployment.ts`, `BACKUP_TAG`].
- Archive invalidation ("BSA redirection") adds a mod holding `Vortex - BSA Redirection.bsa`
  and an INI tweak putting it first in `[Archive] SArchiveList`, with
  `bInvalidateOlderFiles=1` [documented: Vortex
  `extensions/gamebryo-archive-invalidation/src/constants.ts`, `bsaRedirection.ts`,
  `util/gameSupport.ts`].
- Its load order goes to the original game's `plugins.txt` [hypothesis: not read in
  Vortex's source].

## What NVForever does with it

- **Links.** A hard link is an ordinary file. A symbolic link or junction, to a file or a
  folder, is followed by the archive lookup (`top_archives`, `Archive::open`) and the loose
  walk (`walk_layers`, cycles and dangling links skipped). A `Data` reached through a link
  mounts the same. Tests: `crates/fnv-vfs/tests/vortex_deploy.rs` (a synthetic Vortex
  `Data`: base archives hard-linked from a staging folder, a TTW-like mod's master and
  archive symlinked, its loose folder a linked folder; Windows falls back to hard links
  where a file symlink needs developer mode).
- **Load order.** NVForever loads the plugins on in its own `plugins.txt`, never the
  original game's (install-layout.md, owner decision 2026-10-16). A mod turned on in Vortex
  is off in NVForever until the player turns it on (the launcher's Mods page), and its
  archives (`<plugin> - *.bsa`) are not mounted until then. The #6085 log's `archives:`
  line has no TTW archive: this is the likely reason [hypothesis].
- **The INIs.** NVForever does not read the original's `Fallout.ini`, so Vortex's
  redirection archive is not mounted. It holds only a placeholder [documented, above], so
  nothing is lost; NVForever has no archive invalidation to need it (loose files always win,
  lib.rs "Precedence").
- **Replaced base archives.** A base archive with a `.vortex_backup` beside it is a mod's
  copy (for example a rewritten archive from a BSA tool installed as a Vortex mod). The run
  mounts it, as the original game would, and says so once, naming the archive and what to
  do. Whether such a copy lacks files the game's own lists is the first hypothesis of
  #7951, unconfirmed.

## What a run says

At start (`vfs:` lines, only when there is something to say):

- `Data was set up by Vortex (<the files that show it>)`;
- `warning: <archive> in Data is a mod's copy, not the game's own (...)`, with the fix;
- `<archive> in Data is a link to <target>`, for a symbolically linked base archive;
- `warning: N plugin(s) in Data are off in NVForever's own load order (...)`, with Vortex's
  signs only (without them an off plugin is the player's own choice).

Once the log is up, `base archive files: <archive> <files>, ...`: how many files each base
archive lists, to compare with a stock install's.

## Open

- The cause of the #6085 / #6139 missing base meshes is not confirmed: an affected install's
  `fnvtool bsa list` of its `Fallout - Meshes.bsa`, and the new start lines, settle it.
- Vortex's deployment manifest (`vortex.deployment*.json` [hypothesis: name]) is only taken
  as a sign; its contents (which mod each file came from) are not read.
