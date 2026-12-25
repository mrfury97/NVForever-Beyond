# Nightly channel (draft spec)

Players can choose an **experimental nightly build**, made from `main` once a day, instead of
waiting for the next release or building from source. A switch in the launcher moves between
**Stable** (the current release, v0.9.2 today) and **Nightly**. Nothing about stable releases
changes: not the release workflow, not `Cargo.toml`'s version, not `tools/release/notes/`,
and not what a stable launcher shows or offers.

Status: agreed, 2026-12-10. Phase 1 (identity, #7281) and phase 2 (publishing:
`.github/workflows/nightly.yml`, `tools/release/nightly.py`) are on `main` (2026-12-12);
phase 3 (the launcher switch, §5-§7) is in #7714. Stable's warning before loading a
nightly's save (§6) is #7817. The owner's decisions are marked
[design: owner 2026-12-10, #7279] and listed in §12.

## 1. Goals and limits

- A nightly is a full official build of `main` (game, launcher, viewer, fnvtool) for Windows
  and Linux, published automatically, at most once a day and only when `main` changed.
- The release pipeline stays as it is: `release.yml`, version bumps, the notes in
  `tools/release/notes/vX.md`, the GitHub releases page and the release list that shipped
  launchers read.
- A player on Stable never sees, downloads or is offered a nightly.
- Each nightly update **replaces the last one**: one nightly folder on disk, no daily
  copies piling up (owner, 2026-12-10).
- Switching back to Stable is always possible and never needs a download or a repair. The
  Stable install is never touched by anything the nightly does.

## 2. Where nightlies are published: a separate repository

Nightlies go out as releases of a separate, code-free repository,
`LootJunkieAzza/NVForever-Nightly` [design: owner 2026-12-10, #7279], not of `NVForever`
itself. The owner creates the repository and the publishing token when phase 2 starts.

Why not in the main repository:

- Shipped launchers (v0.8.0 to v0.9.2) read
  `api.github.com/repos/LootJunkieAzza/NVForever/releases?per_page=10`
  (`crates/nvf-launcher/src/news.rs`). Each release there becomes a **news post**, and the
  highest version becomes the **"Update to vX" offer** (`news::newest`, `cmp_versions`).
  Daily nightlies would fill the news, push stable releases out of the 10 the launcher reads,
  and with a version-like tag would be offered to every stable player. That cannot be fixed
  for launchers already installed.
- The releases page and its tags stay the project's release history.

The nightly repository holds only a README (what nightlies are, how to report a problem,
link back) and its releases. The main repository's workflow publishes into it with a
fine-grained token limited to that one repository (`contents: write`), kept as an Actions
secret of the main repository (`NIGHTLY_PUBLISH_TOKEN`). The build job never sees it, the
same rule as `release.yml` (#1999): only the publish job has the token.

## 3. Build identity (no version bump)

`[workspace.package] version` is **not** changed for nightlies. A nightly built today is
`0.9.2` to Cargo, and the release process keeps owning that number.

A nightly carries its identity in build-time variables, read with `option_env!` like
`NVF_OFFICIAL_BUILD` already is:

| Variable | Example | Set by |
|---|---|---|
| `NVF_CHANNEL` | `nightly` (absent = stable or a local build) | `nightly.yml` |
| `NVF_BUILD_ID` | `20261210.1` (UTC date, then the day's run number) | `nightly.yml` |
| `NVF_GIT_COMMIT` | `b7a7d5c28` (the name the reports and the pipeline cache already read) | both workflows |

The crate `crates/nvf-build` (#7281) gives one function,
`nvf_build::describe()`, so the strings agree everywhere:

- Stable: `0.9.2`
- Nightly: `0.9.2+nightly.20261210.1` (semver build metadata, which `cmp_versions` already
  ignores), shown to players as **"Nightly 10 Dec 2026 (after 0.9.2)"**.

Every place that today prints or stamps `CARGO_PKG_VERSION` and needs to tell builds apart
moves to it (all found on `main`, 2026-12-10):

| Place | Why it matters for nightlies |
|---|---|
| `crates/fnv-save` `SaveHeader` | add an optional `build` field next to `nvforever_version` (optional fields keep the format version) so a save says it came from a nightly (§6) |
| `engine/nvf-coop/src/online.rs` `build` | **must** include the build id: a guest checks only the co-op protocol number, which a day's changes need not bump. A nightly joins only the very same nightly; two stable builds go by the protocol number as before |
| `engine/nvforever/src/reports/` (`mod.rs`, `summary.rs`, `form.rs`) | dashboard per build and per channel (§8) |
| `engine/nvforever/src/crash.rs` | crash reports name the build |
| `engine/nvf-play/src/pause.rs` version line | the player sees which build runs |
| `engine/nvf-play/src/settings_menu.rs` / launcher `catalog.rs` | the catalogue is keyed by version + layout stamp; add the build id so two builds of "0.9.2" never share one |
| `benchmark` `engine_version` | benchmark results tell builds apart |
| `pipeline_disk_cache.rs` | keyed by `describe()` + commit, so no two builds share a cache stamp |

The release workflow sets `NVF_GIT_COMMIT` too (a one-line `env:` addition, the only change to
`release.yml`, and it can wait).

## 4. The nightly workflow: `.github/workflows/nightly.yml`

A new file. It shares only the build with `release.yml` (below, #7914): no state, no tags,
no publishing.

- **When:** `schedule` once a day (e.g. 04:00 UTC) and `workflow_dispatch`. Scheduled runs
  always use `main`.
- **Skip** when the commit to build is the newest nightly's (nothing merged). Each
  nightly's body ends with `<!-- nvf-commit: <sha> -->`, which is how the next run knows.
- **Gate:** build the newest commit of `main` that `ci.yml` passed on (read with
  `gh api repos/.../commits/<sha>/check-runs`), walking back along `main`'s first parents
  at most 50 commits. No game data in CI, so the smoke tests cannot gate it: a nightly is
  "CI green", nothing more. Two things make the head alone too strict [observed 2026-12-12]:
  - **Docs-only commits** have no `ci` run: `ci.yml`'s `push.paths` leaves out `docs/**`
    and `**/*.md` other than `tools/**/*.md`. They are walked over; when everything above
    the green commit is docs only, the head itself is built (the same code).
  - **Cancelled and never-run `ci`:** a newer push to `main` cancels any `ci` run still
    queued, so commits merged close together often have none (the two newest `ci` runs on
    `main` were cancelled when this was written). Commits whose `ci` failed, is running,
    was cancelled or never ran are passed over, and the run summary lists them.
  No nightly when the chosen commit is the newest nightly's, or no commit in the 50 passed
  [design]. `tools/release/nightly.py gate`.
- **Build:** `release.yml`'s own: both call the reusable `.github/workflows/build.yml`
  (`workflow_call`; the `tools`, `engine` and `package` jobs), the nightly with
  `NVF_CHANNEL=nightly`, `NVF_BUILD_ID` and `NVF_GIT_COMMIT` as inputs; both builds set
  `NVF_OFFICIAL_BUILD=1`. Phase 1 had copied the release's jobs by hand, and the copy had
  already lost the signing step (#7914). `tools/release/tests/test_build_workflow.py` fails
  when either caller builds anything itself, passes `build.yml` an input it does not declare,
  leaves out a required one or a signing secret, or passes the secrets with
  `secrets: inherit`. `tools/release/check_workflows.py` (pinned SHAs, read-only build jobs)
  checks all three files.
- **Signing:** nightlies are signed exactly when stable releases are. `nightly.yml` passes
  `build.yml` the same two secrets as `release.yml` (`WINDOWS_CERT_PFX_BASE64`,
  `WINDOWS_CERT_PASSWORD`; docs/releasing.md), which reach the package job's signing step
  alone; no secret of the nightly's own. While the repository has no certificate (none is
  set as of 2026-12-13) the step logs "Code signing skipped" and both channels ship
  unsigned. The nightly's notes carry no signing footer: the footers name this repository's
  releases page.
- **Archive names:** `NVForever-nightly-<build id>-<target>.zip` / `.tar.gz`, plus
  `SHA256SUMS.txt`, as stable does.
- **Publish:** a release in the nightly repository, tag `nightly-<build id>`, title
  "Nightly 10 Dec 2026 (b7a7d5c)", **not** marked pre-release there, so that repository's
  `/releases/latest` is always the newest nightly.
- **Retention (server side):** keep the newest 7 nightly releases [design: owner 2026-12-10, #7279];
  delete older releases and their tags in the nightly repository. Players' disks are handled
  by §5.

## 5. On the player's disk: one nightly folder, overwritten each update

```
C:\Games\NVForever\                 ← Stable install (unchanged, updater as today)
  nvforever.exe, nvforever-launcher.exe, …
  update\previous\v0.9.1\           ← Stable's one kept previous version (as today)
  nightly\                          ← the Nightly install, created on first switch
    nvforever.exe, nvforever-launcher.exe, …
    update\previous\<last nightly>\ ← at most one earlier nightly, for Roll back
```

- **Side by side, not swapped in place.** The nightly lives in `nightly\` inside the stable
  install. The stable updater already leaves alone any file the archive did not bring
  (`update::plan`: a file the player put in the folder is in neither list), so a stable
  update never touches `nightly\`, and nothing in `nightly\` touches the stable files.
  Switching is instant both ways and never needs a download to go back.
- **Self-overwriting.** Updating the nightly uses the existing updater (`update::prepare`,
  `plan`, `apply`, its journal and crash-safe swap) pointed at `nightly\`. It replaces the
  files in place. One previous nightly is kept under `nightly\update\previous\` for Roll back
  (the updater already keeps only one); when the next update lands the older one is deleted.
  Exactly one, never more: about one extra install's size, so a broken nightly can be left
  without waiting for the next day's build [design: owner 2026-12-10, #7279]. Any older
  nightly still published can be installed from the launcher's **Choose a nightly…** list
  (§7, #8081): a download like an update, which keeps the one it replaces as that one.
- The previous-version folder is named by build id, not version (all nightlies after 0.9.2
  are "0.9.2" to Cargo, so `previous\v0.9.2` would collide).
- The download staging folder (`<cache>\updates\nightly\`) is deleted after each install;
  `stale_staging` removes any left over at start.
- **Leaving the nightly** for good: Game folder page → "Remove Nightly" deletes `nightly\`
  and the nightly cache (§6) after a confirmation. The saves the nightly made stay (§6).
- Size budget: one stable install + one nightly + at most one previous of each, never more,
  however many days pass.

## 6. Saves, settings, mods and caches

The home (`Documents\My Games\NVForever`) holds saves, `NVForever.ini`, `plugins.txt`,
mods, logs. A nightly may write data a stable build cannot read yet.

- **Saves: kept apart** [design: owner 2026-12-10, #7279]. The nightly reads and writes
  `Saves\Nightly\`, so a nightly can never damage a stable save. On the first switch the
  launcher offers **"Copy my saves to Nightly"** (one-way copy; the originals are not
  moved). Stable's Load menu does not list nightly saves; a nightly save copied back by hand
  is loaded with a warning ("made by Nightly 10 Dec 2026; it may not load in 0.9.2") taken from
  the new header `build` field.
  Built (#7817): picking such a save on the Load page (the pause menu's, which the main
  menu's Load Game opens too) asks first, in the thumbnail's place: "Made by a newer build",
  then "Made by Nightly 10 Dec 2026 (after 0.9.2); it may not load in 0.9.2." and "Load it
  anyway?", with **Load** (Y / Enter) and **Cancel** (N / Esc), which stays on the page. It
  asks when the running build is stable and the save's `build` names a nightly of the same
  release or a later one (`fnv_save::SaveHeader::nightly_warning`); a nightly loads any
  save without asking, and a nightly made before the running release is not warned about
  (that release already has its changes). Saves made before the field read as stable.
  `--load` and the console's `load` do not ask. Smoke `save-nightly-warning` (test aid
  `NVF_PLAY_TEST_SAVE_NIGHTLY`).
  Not chosen: one shared save folder with only the warning. It is simpler for players, but
  one bad nightly could break a save the player then loads in Stable.
- **Settings (`NVForever.ini`), `plugins.txt`, mods: shared.** A nightly may add INI keys; a
  stable build must keep unknown keys and ignore them (to check: the INI writer keeps lines
  it does not know). A row whose value a stable build does not know falls back to its default.
- **DLSS files: shared** (#8793). The `dlss` folder sits beside each install's
  `nvforever.exe`, but the INI's DLSS choice is shared, so an install without the four
  upscaling files uses the other install's `dlss` folder (`nvf-dlss-files` `resolve_folder`);
  Remove Nightly moves the nightly's folder into the stable install when that has none.
  Nothing is copied on a switch or an update ([DLSS](../dlss.md#stable-and-nightly-share-one-dlss-folder)).
- **Caches: separate.** `%LOCALAPPDATA%\NVForever\cache\nightly\` for the nightly, because
  every nightly calls itself 0.9.2 and a cache keyed by version alone would mix formats.
  Overwritten, not kept per build.
- Code mods: `codemods/version.rs` checks the engine API version; a nightly reports the API it
  really has, so a mod that needs a newer API can run on Nightly and not on Stable, as it
  should.

## 7. The launcher

The switch ships in the **next stable launcher** (0.9.3 or 0.10.0); v0.9.2 and older have no
switch. Nightlies are reached through the launcher only: the website does not link the
nightly repository [design: owner 2026-12-10, #7279]. The repository is public, so a player
who finds it can still download a nightly zip by hand and unpack it into its own folder.

- **The switch.** Game folder page, Version card: **Build: Stable / Nightly (experimental)**,
  a two-choice list (settings-page rule: few values = list). Stored as `[Launcher] Channel`.
- **First switch to Nightly** opens a dialog: what nightlies are (built from the newest code
  every day, checked only by the automatic tests, may crash or break saves), that saves are
  kept apart (§6, with the copy offer), the download size, and Install / Cancel. Then it
  downloads the newest nightly into `nightly\` with the same dialog and checks as an update.
- **Who runs.** Each install runs its own launcher, so a launcher always drives the game it
  was built with (settings catalogue, command-line options, updater). Switching writes the
  INI and restarts into the other install's launcher (`update::restart` already does this
  for updates). Both launchers read the same `Channel` key, so either one opens the right
  build next time.
- **Look.** On Nightly the launcher shows a clear "NIGHTLY" badge and the build's date; the
  game's pause-menu version line says the same (§3).
- **Updates on Nightly.** The nightly launcher reads
  `api.github.com/repos/LootJunkieAzza/NVForever-Nightly/releases/latest` (one request, with
  the news fetch, the same 60-an-hour budget) and offers "Update to Nightly 11 Dec" when its
  build id is newer. It compares build ids, not versions. A new nightly installs only when
  the player clicks Update now, as on stable; nothing installs by itself at the launcher's
  start [design: owner 2026-12-10, #7279].
- **Choose a nightly.** The Version card's **Choose a nightly…** lists the published nightlies
  (`releases?per_page=30`; the repository keeps 7), newest first; the player can run any of
  them in place of the current one, through the update dialog (#8081, owner request
  2026-12-14).
- **News on Nightly.** The same stable news (the main repository's release list and the
  site), plus a short "What changed since your nightly" list from the nightly's notes (§9).
- **Stable is untouched.** On Stable the launcher reads only the main repository, as today.
  When a new stable release comes out, a nightly player sees "Stable 0.9.3 is out" as a news
  post only; nightlies built after it already contain it.
- **Updater code changes** (`crates/nvf-launcher/src/update.rs`):
  - `fetchable`: also allow `https://github.com/LootJunkieAzza/NVForever-Nightly/releases/download/<tag>/<name>`,
    only while the channel is Nightly.
  - `archive_name` / `choose_asset`: the nightly naming of §4.
  - `previous_dir`, `stale_staging`, `Staging`: keyed by build id on the nightly channel.
  - `check_install`: the nightly folder is a valid install; it is still refused inside the
    game folder (`guard_write`).
  - Tests on fixtures, as the stable updater's are (no real download in any test).

## 8. Player reports

Nightlies are official builds, and their reports are the most useful the project can get.
They send reports when the player said yes to reports, the same as stable; a player who
said no sends nothing from either channel [design: owner 2026-12-10, #7279].

- The `build` section (and the hand report's fields) gains `channel: "nightly"` and
  `build_id`, on a nightly only. `version` and the `X-NVF-Build` header stay the release
  version, so the server's `min_build` check reads them as before; the server learns the
  channel from the new fields (NVForever-Data's side, with the dashboard split below).
- The dashboard (NVForever-Data) splits every chart by channel, so nightly crashes never
  lower Stable's crash-free rate.
- `/v1/config` gains `kill` per channel, so a bad nightly can be silenced without touching
  Stable. Built as `kill_channels` (a list: `["nightly"]`, `["stable"]` or both) beside the
  plain `kill`, which still silences every build so older games keep obeying it (#7822,
  NVForever-Data#25). The game stops sending for the run when its own channel is listed
  (`reports/upload.rs` `parse_config`), and says its channel in an `X-NVF-Channel` header on
  every request, so the server refuses a listed channel before reading the body; for games
  from before the header the server reads the channel from the report itself
  (NVForever-Data `docs/wire-format.md`).
- A nightly player's first report consent is the same popup; no new consent version is
  needed (the same kinds of data are sent).

## 9. Patch notes and versioning stay as they are

- `tools/release/notes/vX.md`, the `PATCHNOTES` texts and the release commit's version bump
  are written exactly as now, only for stable releases.
- A nightly release's body is **generated**, never hand-written: the merged pull requests
  since the previous nightly (titles, numbers, links), from `git log --first-parent`
  between the two commits, and a header: "Experimental build of `main` at b7a7d5c. These
  are not release notes; the next release's notes will cover these changes." A second
  section lists everything since the last stable tag (`v0.9.2..HEAD`).
- Nothing the nightly workflow writes goes into the main repository: no commits, no tags,
  no files.

## 10. Bug reports

- The Bug, Crash and Differs-from-the-original forms gain a required **Build** dropdown
  (Stable / Nightly / Built from source) above the version field, and the version field asks
  for the version line word for word (`0.9.2`, `Nightly 12 Dec 2026 (after 0.9.2)`, plus the
  build id from the launcher). Where to find it: under the pause menu's column, and the
  launcher's Version card. Done (#7818, part of #7279). No in-game link pre-fills a form:
  "Report a Bug" opens the in-game report form, which already sends the channel and build id
  (`reports/form.rs`).
- The `player-report` issues the reports pipeline files carry the channel; a crash only seen
  on Nightly gets a `nightly` label.

## 11. Phases

1. **Identity:** `nvf-build` with `describe()`; the save header `build` field; co-op handshake
   by build id; pause line, crash and report fields. Harmless for stable (no env set = today's
   strings). Ships in the next stable release.
2. **Publishing:** create the nightly repository and the token; `nightly.yml` with the CI
   gate, generated notes and retention. Nightlies can be downloaded by hand from here on.
3. **Launcher switch:** channel setting, side-by-side folder, nightly updater, separate saves
   and cache, Remove Nightly. Ships in a stable release; from then on players switch in the
   launcher. The Load page's warning for a nightly's save (§6, #7817) needs none of it and
   can ship first.
4. **Optional:** signed checksums (minisign) for both channels, as the launcher design's
   "Not yet" already asks. (The reusable `build.yml` shared by both workflows was done
   early, #7914.)

## 12. Owner decisions (all answered 2026-12-10)

1. ~~Repository name for nightlies.~~ Decided 2026-12-10: `LootJunkieAzza/NVForever-Nightly`
   (§2).
2. ~~Saves: separate with a copy offer, or shared with a warning.~~ Decided 2026-12-10:
   kept apart, with the copy offer (§6).
3. ~~Nightly updates: automatic at launcher start, or on a click.~~ Decided 2026-12-10:
   on a click, as on stable (§7).
4. ~~Keep one previous nightly for Roll back, or none.~~ Decided 2026-12-10: keep one
   (§5).
5. ~~Nightly releases kept on GitHub: 7 or 14.~~ Decided 2026-12-10: the newest 7 (§4).
6. ~~Reports from nightlies: on, split by channel.~~ Decided 2026-12-10: on, for players
   who said yes, split by channel on the dashboard (§8).
7. ~~Should the website's download page link the nightly repository, or only the
   launcher?~~ Decided 2026-12-10: the launcher only (§7).
