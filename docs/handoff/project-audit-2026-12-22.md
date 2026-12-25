# Project audit, 2026-12-22: development process, build and CI, code foundations

At main `37ca5a8f8`. Asked for by the owner: what slows contributors down, what will hurt
in a year, and which bugs are visible in the code. Seven read-only passes over the tree
(CI and process, the format crates, networking and the launcher, Code Mods and the script
VM, the gameplay crates, the Bevy workspace, docs and tests), plus measurements of GitHub
Actions and of one build.

How far to trust it: the tree is about 1.8 million lines of Rust, so the passes sampled. A
finding marked **read** was confirmed by reading the code path named; nothing was
reproduced in a running game. **Measured** means a number taken on 2026-12-22. Findings
about co-op and server security are left out of this file and were given to the owner
privately (SECURITY.md).

## 1. Build and CI: where a contributor's time goes

### 1.1 Measured

| What | Value |
|---|---|
| CI runs started in 15 hours (2026-12-21 18:36 to 12-22 09:54 UTC) | 300, of 154 branches; peak 48 in one hour |
| Pull-request runs: green / failed / cancelled by a newer push | 135 / 10 / 59 |
| Pushes to main: with a verdict / replaced while waiting | 4 / 67 |
| A run's wall time when runners are free (12 latest green runs) | 40 to 66 min |
| A green run's wall time across the 135 | median 248 min, p90 355 min |
| Job-minutes per run | 165 (median) |
| Slowest job | `windows-play-tests`, 39 min (38 of them the build) |
| Then | `engine` 31, `engine-game-tests` 29, `core` 28, `engine-play-tests` 21, `windows-clippy` 10, `engine-clippy` 5, `tools` 3 |

So the code is checked in about 45 minutes, and a contributor waits about four hours. The
difference is the queue: 300 runs of 165 job-minutes in 15 hours is 55 runners busy the
whole time, and a personal account gets far fewer at once (20 on Free, 40 on Pro
[documented: GitHub's "Usage limits" page; check the account's own]). Making one run
faster helps only as much as it cuts job-minutes; the queue goes when demand falls under
the limit.

Where the job-minutes go: almost all of it is compiling. The step that runs 3,900 game
tests spends about 2 of its 28 minutes running them. `Swatinem/rust-cache` keeps the
registry dependencies (Bevy) and drops every path crate, so each of the four engine jobs
and the two Windows jobs compiles `fnv-game`, `nvf-assets`, `nvf-play` and `nvforever`
(1.37 million lines) from nothing, on 4 cores.

Build timings taken for this audit on a 4-core, 15 GB machine (a hosted runner's size) are in
§1.4.

### 1.2 What to change, largest effect first

1. **Test once per batch, not once per pull request (needs an organisation).** A merge
   queue is offered for public repositories only when an organisation owns them;
   `tools/release/main_red.py` already says ownership is the one blocker. With the repo in
   a free organisation: pull requests run the cheap jobs (`tools`, the two clippy jobs,
   about 20 job-minutes), and the queue runs the whole suite on a batch of 5 to 10 merged
   together (`merge_group:` in ci.yml). That cuts job-minutes by about the batch size and
   ends the red-main problem at its root (#7891): main only ever receives a tested state,
   and `main-red.yml` and the "only the fix is merged" rule become a fallback.
2. **Own runners for the repo's own branches.** 244 of the 300 runs came from the
   maintainer's sessions, on branches of this repository. A self-hosted runner that keeps
   its `target/` between runs builds incrementally (the tree's own figures: 10 to 25 s
   after a small edit, against 20 to 30 min from nothing). Give it only pull requests whose
   head is this repository (`github.event.pull_request.head.repo.full_name ==
   github.repository`) and keep fork pull requests on hosted runners: a public repository
   must never run a stranger's code on a machine that persists.
3. **Take `windows-play-tests` off the pull request.** 24% of a run's job-minutes and its
   critical path, to run about a dozen test groups. Either run it on main only (nightly,
   reported like a smoke failure), or move the Windows-only code it covers (cursor warps,
   key layout, clipboard, memory figures, font lookup, folder picker) into a small crate
   whose tests build in a minute or two. The second is also the better structure.
4. **No heavy jobs for a draft (done: #9641).** AGENTS.md has every session open a draft
   at its first commit; `pull_request:` with no `types:` ran all eight jobs on every push to
   it. At least 51 of the 227 pull-request runs (22%) were on pull requests that are still
   drafts, and 59 were cancelled by a newer push part-way: work bought and thrown away.
5. **Choosing jobs by the folders changed: looked at, and not worth it as the tests stand.**
   Of 191 recent merges, 38% touched `engine/` and not `crates/`, which suggests skipping
   the `core` job for them. It cannot be skipped by folder: root-workspace tests read
   `engine/` sources (nvf-launcher's settings and reports checks, `nvf-test-data/tests/
   list.rs`, `fnv-game/tests/contested_rules.rs`, fnv-save's version check), and nvf-play's
   tests read `tools/smoke/scenarios/`. Those cross-folder guards are worth more than the
   saving, which would be about 4% of job-minutes for a reduced `core`, and as much again
   for changes with no Rust at all. If it is wanted later: first declare which crate's
   tests read which outside folders, in one table that a test holds true, then select from
   that table.
6. **A CI profile at a lower optimisation level: little to gain (measured, §1.4).**
   `fnv-game`'s library compiles in 115 s at level 3 and 104 s at level 1: the time is in
   the front end, not in LLVM. That points at item 7, not at profiles.
7. **Split the three big crates** (§3.1). `nvforever` (533k lines), `nvf-play` (462k) and
   `fnv-game` (330k) each compile as one unit, front end on one core. Smaller crates build
   in parallel on the runner's four cores, and an edit rebuilds only what depends on it,
   on a contributor's machine as well.
8. **Small ones.** `core`, `engine-clippy`, `windows-clippy` and `tools` have no
   `timeout-minutes` (6 hours by default); `android.yml` saves a cache from pull requests
   against the rule of #8815; the Rust SDK template step (4 min) could run only when
   `crates/nvforever-codemod` or `templates/` changed.

### 1.3 Things outside the repo that can turn everything red

- **No pinned toolchain.** No `rust-toolchain.toml`; every job installs `stable` and lints
  with `-D warnings`. A new Rust release can fail every pull request and main with no
  commit to blame, and it empties every cache. Only `codemod-wasm` pins a version
  (1.100.1); docs/development.md says 1.99. Pin it in one file, bump it in a pull request
  of its own.
- **Advisories gate pull requests.** `cargo deny … advisories` with `yanked = "deny"`: a
  new advisory fails every code pull request the same day. Keep licences, bans and sources
  on pull requests; run advisories daily and open an issue.
- **`ubuntu-latest` / `windows-latest`** in ci.yml: the move to Ubuntu 26.04 already broke
  apt and releases once. Name the image, as build.yml does.

### 1.4 Build timings (measured: 4 cores, 15 GB, Rust 1.97.1, no debug info)

| Build | Time |
|---|---|
| `fnv-game`'s dependencies and library, from nothing | 170 s |
| The `fnv-game` library alone, optimisation level 3 | 115 s |
| The same at level 1 | 104 s |
| `cargo test -p fnv-game --no-run` after that (the library with its tests, and 34 test binaries) | 503 s |

In the test build the library compiled with its unit tests took 229 s, twice the library
alone, and the largest test binaries 155 s (`integration`), 82 s (`synthetic`) and 80 s
(`ysi_filename_source`); 1,283 s of compiler time ran in 503 s on four cores. Test code is
56% of the crate's lines, so the test build, not the library, is what the `core` job waits
for: splitting the crate helps its tests most, and fewer test binaries (§3.4) fewer links.

## 2. Process

1. **The reference data lives on one machine.** 2,479 smoke scenarios and 542 parity-lab
   scenarios need the game data; the goldens, the baseline and the main run's state are
   private and unversioned, and no document says they are backed up. Keep them in a
   private repository, commit a manifest of their hashes here (a hash is not game data),
   and write down how a second machine is brought up.
2. **Files every session edits.** Commits in 30 days: `docs/design/graphics-enhanced.md`
   416 (8,097 lines), `docs/settings-reference.md` 373, `docs/status.md` 344 (rows of up to
   5,464 characters), `engine/vendor/README.md` 342, each `lang/*.toml` about 337,
   `crates/fnv-game/tests/main.rs` 318, `crates/nvf-settings-layout/src/lib.rs` 310. Each
   is a merge conflict waiting between parallel sessions. The cure worked for the smoke
   scenarios (#7965): one file per entry, the table generated. `luau_host.wasm` (2.8 MB,
   25 commits in a week) cannot be merged at all; build it in CI, or make its
   byte-comparison job required when it runs.
3. **"Read first" is two months old.** AGENTS.md sends every session to the audit of
   2026-10-23, which says there are 553 scenarios and no scenario past Novac; both are long
   untrue. `docs/handoff/` has 20 dated files from October and early November outside
   `archive/`. Replace the list with one short, current start page and add a test that the
   files AGENTS.md names exist.
4. **The reasons live in the issue tracker.** About 23,000 `#NNNN` references in code,
   docs and scenarios; owner decisions are cited by issue number; the GitLab mirror copies
   git only; an account has been suspended once (#7962). Export issues and pull requests
   daily (one bulk call) and record each owner decision as a dated file in the repo.
5. **Vendored forks: 15 crates, about 470k lines, patches kept as prose.**
   `engine/vendor/README.md` (2,615 lines) is the only record; no patch files, upstream
   hashes for 4 crates only, nothing that checks an unpatched file still equals upstream.
   Its own notes say `MeshPipelineKey` has one free flag bit left. Keep each crate's change
   as a patch series and add a check that upstream archive plus patches equals the tree;
   then a Bevy upgrade is `git am`, not archaeology.
6. **Rules kept by habit.** No rustfmt, no `[workspace.lints]`, no lint over 80k lines of
   Python, no CODEOWNERS for `.github/`, `AGENTS.md`, `LEGAL.md`, `deny.toml`,
   `parity-lab/`. The game-data guard runs the pull request's own copy of itself, so a pull
   request can loosen it, and it looks at the tip only: a game file added in one commit
   and removed in the next stays in history. About 30 standalone Cargo workspaces
   (`examples/`, `tools/capture/nvf_capture`, `luau-host`) are outside cargo-deny and CI.
7. **Releases.** `release.yml` runs on any `v*` tag with no check that CI passed on that
   commit or that the tag equals the manifest version; the launcher's updater trusts a
   checksum file from the same release. Gate the release on a green `ci`, attest the
   build, and sign the checksum file with a key whose public half is in the launcher.
8. **`known_failing` marks.** 90 lines in 47 scenarios, 33 without an issue number. Have
   `smoke verify` require an issue and a date.
9. **Pull-request CI never builds what ships.** Tests and clippy unify the test-support
   features; the plain `cargo build -p nvforever` runs only in build.yml. Add one
   `cargo check` of the binary with default features. No Apple target is compiled
   anywhere, though `src/apple/` exists.

## 3. Code foundations

### 3.1 Three crates hold 73% of the code

- `fnv-game`: `Game` has about 398 fields, 219 `impl Game` blocks across files, 257 public
  modules. It holds 86 `nvse_*` files (46k lines of extender compatibility), minigames,
  co-op state and a dependency on the capture plugin. Split in dependency order: data and
  record definitions; the core (`Game`, script host, save); the extender surface behind a
  registry; minigames; the runner and capture job out to `fnvtool`.
- `nvforever` and `nvf-play`: no rule decides which crate code goes in (NPC combat, pilot
  and residents are in the binary crate; photo mode and sound effects in nvf-play);
  nvf-play exposes 257 of 264 modules. Seams seen: rendering (sky, clouds, RTGI, upscalers,
  terrain: almost no references to nvf-play), platform (crash, handoff, DLSS/FSR FFI,
  Apple, Android), actors, UI (tiles, Pip-Boy, pause), minigames.
- Functions of 1,200 to 2,000 lines: `run_with_args`, `fight`, `choose`, `fly`,
  `drive_body`, `step`. 994 `clippy::too_many_arguments` allows in the engine.

### 3.2 Saves

- **A new field of `Game` is silently not saved (read).** `snapshot()` and `restore()`
  (`crates/fnv-game/src/game.rs`) copy field by field; nothing fails when a field is added
  without save support. Destructure `Game` without `..` in `snapshot()` so the compiler
  asks, and group fields into saved and per-session structs.
- **No migration chain.** `fnv.game.state/1` has never changed; old saves are kept
  readable by `#[serde(default)]` and repairs inside `restore`. The engine side matches
  the format by exact string, so the first `/2` refuses every older save.
- **No integrity check, and a damaged or newer save vanishes from the list (read).**
  `fnv-save`'s `list()` drops whatever fails to read. Add a checksum per block and show
  "damaged" or "from a newer version", with the `.bak` offered.
- **Any string shaped `0xXXXXXXXX` is remapped as a FormID on load-order change
  (plausible).** A mod's string variable holding a colour or hash would be rewritten. A
  tagged shape for ids in a second format removes the guess.

### 3.3 Files written without the save's care

- **`NVForever.ini` has six separate read-change-write writers, none atomic (read:
  `engine/nvf-play/src/settings.rs:1480`, `bindings.rs`, `pause.rs`, `editor.rs`,
  `lobby_settings.rs`, `nvforever/src/flashlight_ini.rs`).** A crash mid-write truncates
  the settings and key bindings; the launcher, a split-screen second player and a handoff
  run are other processes on the same file and lose each other's changes. One update
  function: temp file, rename, backup.
- **`guard_write` is a convention.** About 400 raw `fs::write` / `File::create` lines in
  the engine against 68 files that mention the guard; with no game folder remembered yet
  it protects nothing. Make one write module the only way to write, and forbid the `std`
  functions elsewhere with clippy's `disallowed-methods`: the charter rule then holds by
  construction.
- The save's temp file has one fixed name across processes; no directory fsync after the
  rename (Linux, Android).

### 3.4 State that outlives its use or its process

- **`std::env::set_var` at run time in a process with about 90 thread spawns (read:
  `engine/nvforever/src/split.rs`, `coop/leave.rs`, `coop/connect.rs`).** Racing a read on
  another thread is undefined behaviour on Linux and Android. Carry the values in a struct
  and give them to the child with `Command::env`.
- About 396 process-wide statics in the engine and several in `fnv-game` (`mod_files.rs`
  roots, `source_compile.rs` mode): the reason `fnv-game` needs 34 test binaries, each
  linking the whole crate, and the reason loading a save restarts the process. Rule for
  new code: per-run state in the `Game` or a `Resource`, never a `static`.
- `Ai::agents` never shrinks (`crates/fnv-ai/src/carry.rs`), and 151 `.expect("listed")`
  calls depend on that; deleted-reference tombstones are saved for the life of a save
  (`crates/fnv-sim/src/world.rs`, already repaired once for explosions); the dynamic
  FormID counter is a bare `+= 1` that would wrap into plugin ids after 16.7 million
  creations.
- **No overflow checks anywhere tests run.** Every test runs `--release`; neither
  workspace sets `overflow-checks`. Turn it on for the workspace's own crates.

### 3.5 Order and time in the engine

- About 2,450 `add_systems` calls on a single-threaded executor; pairs with no stated
  order run in an order that an unrelated new system can change.
  `nvf-play/tests/play_schedule.rs` checks ambiguities for three resources and none of
  nvforever's plugins. Add a test that counts ambiguous pairs for the whole app and fails
  when the count rises.
- `stray_commands.rs` recognises a despawned-entity error by matching Bevy's message text;
  a reworded message in an upgrade brings the panics back.
- 244 uses of `time.elapsed_secs()` (f32) as "now": about 2 ms steps after 4.5 hours.
- `npc_combat.rs` builds five or more maps every frame, on the one gameplay thread.
- About 247 `NVF_PLAY_TEST_*` variables are read by release builds, with no list and no
  master switch.

### 3.6 Mod-facing surfaces

- **Code Mods' HTTP bridge (read: `engine/nvf-play/src/codemod_p4c_bridge.rs:551`).**
  Header lines are read with no length cap and the timeout is per read, not per request;
  the WebSocket path beside it does both correctly. `telemetry-broadcast` resolves DNS on
  the game thread on every call.
- **Script VM budget counts statements, not work (read: `crates/fnv-script/src/vm.rs`).**
  One statement may build a million-element array and the array store has no total cap; a
  plugin script can exhaust memory inside its step budget.
- Gameplay-tier Code Mods are bounded by fuel only, and host calls cost none
  (plausible); their log is unthrottled. `cache.rs` says wasmtime 51.0.1, the manifest
  pins 51.0.2. The frozen 0.1 interface is protected by "the copies are identical", which
  passes when all copies are edited together: pin its hash in a test.
- `Vfs::read` inflates an archived file up to 1 GiB; plugins are memory-mapped, also from
  the mods folder, where a mod manager may rewrite them while the game runs; menu XML
  includes have a depth limit of 16 and no cycle check.
- No fuzz target exists; `fos.rs` (6,237 lines, player-supplied files), the NVSE co-save
  reader, fnv-spt, fnv-font and the DLSS zip reader have no property test either.

## 4. Found sound

- The format crates: no panic, out-of-bounds read or unbounded allocation found on
  malformed input in BSA, ESM, NIF, DDS, inflate or the save container; counts are
  bounded by the bytes left before allocating.
- The Code Mods sandbox: fuel and epoch limits, memory caps, no WASI filesystem, network
  or environment, deterministic clocks and randomness, host panics contained.
- Determinism: seeded ChaCha8 with its position saved, ordered maps in simulation state,
  no `partial_cmp().unwrap()`.
- Workflows: least-privilege tokens, actions pinned by hash and a test that holds both;
  `--locked` everywhere.
- Co-op wire decoding: bounds-checked and fuzzed with proptest.
- The eight Python suites pass on Linux (1,156 tests, 7 skipped, 85 s).
- Provenance tags on 414 of 428 spec notes; 11 dead links in 832 markdown files.

## 5. Order of work

1. Organisation and merge queue; no builds for drafts (#9641); `windows-play-tests`
   off the pull request; pinned toolchain. (Days; the largest effect on contributors.)
2. The owner's private findings.
3. One guarded, atomic write module; `NVForever.ini` through it.
4. Save coverage checked by the compiler; a numbered format with migrations; checksums.
5. Back up the goldens; split the hot shared files; a current start page.
6. Vendor patches as patch series with a check.
7. Crate splits, starting with the extender surface out of `fnv-game` and rendering out
   of `nvforever`.
8. `overflow-checks`, a fuzz target per reader, the ambiguity ratchet, no new statics.
