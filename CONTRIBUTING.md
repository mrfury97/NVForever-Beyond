# Contributing to NVForever

Thanks for helping. NVForever is a clean-room reimplementation of the *Fallout: New Vegas*
engine, so a few rules here are stricter than in most projects. Please read
**[Clean-room rules](#clean-room-rules)** before you write any code. A pull request that
breaks them can't be merged, however good it is.

## Ways to help

- **Report bugs and differences from the original** with the
  [issue forms](https://github.com/LootJunkieAzza/NVForever/issues/new/choose). Never
  attach game files. Crash logs from `Documents\My Games\NVForever\logs` are fine. Say which build you ran (Stable or Nightly, and the version line from the pause
  menu or launcher).
  Report security problems privately instead: see [SECURITY.md](SECURITY.md).
- **Fix something or build something.** [docs/status.md](docs/status.md) says what is
  built and what is partly built, and the open issues say what is left. Every pull
  request starts from an issue: open one first (or use an open one) saying what you will
  add or fix, so we can agree on the approach before you spend time on it. Only a typo or
  broken link in the docs can go straight to a pull request.
- **Document a format or a behaviour** in [docs/spec-notes/](docs/spec-notes/). Notes are
  worth contributing even without code, because they are what the code is written from.

## Clean-room rules

These come from [LEGAL.md](LEGAL.md), which has the full reasoning.

1. **Never use leaked or decompiled code.** No leaked Bethesda/Gamebryo source or debug
   symbols from any platform. No disassembly or decompilation of the game, the G.E.C.K.
   or the engine. If you have worked from such material for *Fallout* or Gamebryo, please
   don't contribute code for the same systems.
2. **Don't circumvent DRM.** The Steam `FalloutNV.exe` code section is encrypted. It is
   not unpacked.
3. **Write it down first.** Formats and behaviour are described in plain language in
   `docs/spec-notes/`, and then the code is written from those notes. Tag every factual
   claim in a note:
   - `[documented]`: from a public source. Cite the page or file. For a mod or plugin,
     give its page (Nexus or other), the version, and quote the text (readme, INI comment,
     changelog) the fact comes from.
   - `[observed]`: measured on your own install or in the running original game. Say how:
     the date, the game and extender versions, the start point and the steps. A claim
     from a probe names a **committed** probe (in a `tools/capture` catalog or in the same
     pull request) whose printed output contains the values quoted.
   - `[hypothesis]`: not yet verified.

   Never invent offsets, opcodes or field meanings. A `[hypothesis]` tag is fine. A guess
   without one is not.
4. **Copy only from code whose provenance is clean.** Some projects are fine to read as
   documentation but not to copy from:
   - **nv-rs**: don't open it, not even for format facts. Its own policy admits leaked
     debug symbols and translated decompiled code.
   - **niftools `nif.xml`** and **xEdit's definitions**: read them as documentation. Don't
     generate code from them.
5. **Take the original's text from the screen, never from the program.** Words the game
   shows that are not in its data files (built-in labels, a terminal's header) are read
   from the load order when it has them. Otherwise a word seen on the original's screen
   in the running game may be used, tagged `[observed: …]` with where it was seen and
   checked in game; or write NVForever's own wording. Never pull text out of
   `FalloutNV.exe` or another game binary (strings tools, hex editors, disassemblers,
   memory dumps) or dump the built-in game-setting values in bulk (LEGAL.md).
6. **Commit no game data.** That means no `.esm`/`.esp`/`.bsa`, meshes, textures, audio,
   saves or executables, and no screenshots or frames rendered from game data. Goldens,
   dumps and captures made from your copy stay in a private folder outside the
   repository. CI checks this (`game-data-guard`), but don't rely on it. It refuses
   every image except the app's own icons and the vendored Bevy files; an image of
   NVForever's own is added to its allow-list by path, in the pull request that adds it.
7. **Don't write into the game.** The NVForever program never writes into the game folder
   or `Documents\My Games\FalloutNV`. See
   [docs/design/install-layout.md](docs/design/install-layout.md).
8. **Refer to the game's data; don't copy its content** (owner decision 2026-12-07,
   #6538). Naming a record by FormID or EditorID, and code that acts on a vanilla record
   the way the original engine does, are fine. Copying what a record holds is not, in
   code, tests, docs, smoke expectations or commit messages: script source (whole or
   shortened), dialogue, message, book, note and quest-objective text, or a record's
   field values. Describe the behaviour in your own words and cite the record; one short
   citation that says *which* record (its id, or a few words of its text to find it) is
   fine. Tests use synthetic scripts, strings and values with made-up names.
9. **The engine adds no game content** (#6538). Ask: *would the original engine do this
   with this data?* If yes, it belongs in the engine, and so do options that change how
   the engine runs (the Stewie's Tweaks-style settings). If it adds something the game
   doesn't have, such as a new perk, item, minigame or quest, it is content: it goes in a
   code mod, which registers its own records and carries its logic
   ([docs/design/code-mods.md](docs/design/code-mods.md); NVForever's own content is a
   first-party code mod, #6540), never hard-coded in the engine.
10. **Say how an `[observed: FalloutNV.esm …]` fact was read**: the tool (`fnvtool`, the
   G.E.C.K., xEdit) and the record, so a reviewer can check it on their own copy.

### The parity lab

The [parity lab](parity-lab/README.md) scores the engine against the original game. Its
rules ([parity-lab/AGENT.md](parity-lab/AGENT.md)) apply to people too:

- Never edit goldens, scenarios, tolerances or comparators to make a test pass. If one
  looks wrong, open an issue with the evidence.
- Never special-case inputs, such as hard-coded FormIDs or expected values.
- Never read holdouts, pass `--reveal` or run `fnvlab baseline`.

## Before you start: check nobody else has it

Several people and the project's own AI sessions work on NVForever at once. To avoid two
people building the same thing:

- **Search the open [pull requests](https://github.com/LootJunkieAzza/NVForever/pulls)
  (drafts included) and [issues](https://github.com/LootJunkieAzza/NVForever/issues)**
  for your topic. A draft pull request means the work is under way. An issue labelled
  `in progress` has been claimed.
- **Claim it.** Comment on the issue that you are taking it (or open one first, if there
  is none). Open the issue when you start the work, not when the pull request is ready:
  it is how others learn the work is taken, and how the maintainer can say early whether
  it is wanted. The maintainer labels it `in progress`. Issues labelled `help wanted` or
  `good first issue` are free to take.
- **Open your pull request early, as a draft**, once you have a first commit, and mark it
  ready for review when it is done. If you stop, say so on the issue so someone else can
  pick it up. CI runs only its quick checks on a draft (the Python suites, licences); the
  build and the Rust tests start when you mark it ready, and on every push after that.
- **Graphics work has a board**: the
  [graphics board](https://github.com/users/LootJunkieAzza/projects/2) shows which rendering
  issues are free (Ready), taken (In progress) or waiting on something. Anyone can read it.
  Take one by commenting on the issue, after checking that nobody else has: a card can lag
  behind. Without write access, say in the comment that the card needs moving.

## Making a change

1. **Fork** the repository and create a branch from `main`.
2. **Build and test.** Setup is in [docs/development.md](docs/development.md). You need
   Rust stable and Python 3.11+. Run the checks your change calls for:

   ```bash
   cargo test --workspace --release --locked
   cargo clippy --workspace --all-targets --release --locked -- -D warnings
   (cd engine && cargo test --release --locked)
   (cd engine && cargo test --release --locked -p gilrs --lib)
   (cd engine && cargo test --release --locked -p nvforever --lib)
   (cd engine && cargo test --release --locked -p nvf-play --lib --features nvf-play/test-support,nvf-play/report-test-support,nvf-play/test-fixtures,nvf-play/dev-aids,nvf-assets/test-support)
   (cd engine && cargo clippy --release --locked --all-targets -- -D warnings)
   cargo deny check licenses advisories bans sources
   cargo deny --manifest-path engine/Cargo.toml check licenses advisories bans sources
   python -m unittest discover -s tools/codemod_wasm
   python -m unittest discover -s parity-lab/tests
   python -m unittest discover -s tools/capture/tests
   python -m unittest discover -s tools/smoke/tests
   python -m unittest discover -s tools/stress/tests
   python -m unittest discover -s tools/profile/tests
   python -m unittest discover -s tools/codemods/tests
   python -m unittest discover -s tools/release/tests
   ```

   These are the commands CI runs (the cargo deny ones need `cargo install cargo-deny`).

   `python tools/smoke plan` lists the checks and smoke scenarios that your changed files
   call for.
3. **With the game installed** (optional, but it helps): run the smoke scenarios
   (`python tools/smoke run …`) and the parity lab (`python -m fnvlab run`), and report
   the summaries in the pull request. You need your own copy of the game for these. If
   you don't have one, say so in the pull request and the maintainer will run them.

   **Don't send player reports from development builds.** NVForever can send opt-in
   reports to the project's server (docs/design/player-reports.md); they are meant to
   show how *players'* games run. A build of yours, a half-finished change or a test
   session would mix into those numbers (crash rates, performance, which quests players
   can finish). Runs with `--data` / `NVFOREVER_DATA` and every smoke test never ask and
   never send. If you start a build of your own like a player would, answer **Not now**
   to the "Help fix NVForever?" popup, or set `NVF_REPORTS=0` in your environment, or
   `Send=0` under `[Reports]` in your `NVForever.ini`. To work on reports themselves, run
   the server locally (LootJunkieAzza/NVForever-Data, `npm run dev:ingest`) and use
   `NVF_REPORTS=1 NVF_REPORTS_ENDPOINT=http://127.0.0.1:8787`; a test run never sends to
   the project's server without its own `NVF_REPORTS_ENDPOINT`. A build you make yourself
   never sends to the project's server anyway: only builds from the release workflow do.
4. **Open a pull request** against `main` and fill in the template. CI runs the build and
   tests on Linux. First-time contributors' CI runs wait for a maintainer's approval.
   The template's **clean-room checklist is required**: a pull request is not merged until
   all six items are in its description and ticked. Tick only what is true. Where a
   constant or behaviour has no cited source or observation in the original game, tag it
   `[hypothesis]` or `[design]` in the notes and list it in the description; item 4 then
   holds and is ticked (owner decision 2026-11-22, #3491). Items 1 and 4 also cover rules 8-10:
   a pull request that copies game content or adds content to the engine is not merged
   until it is moved out, and once it is, it is squash-merged so the copy is not in
   `main`'s history (#6538).

   **When CI fails on something your change does not touch** (a lost runner, a test of
   another system), don't push an empty commit to run it again: that starts a whole new
   run and hides the failure. Re-run only the failed jobs: **Re-run failed jobs** on the
   run's page, or `gh run rerun <run id> --failed` (this needs write access; without it,
   ask in the pull request). Then open an issue (or comment on an open one) naming the
   test and linking the run, so the flaky test gets fixed instead of retried (#7906).

### What a good pull request looks like

- **One topic per pull request.** A fix and an unrelated clean-up go in separate pull
  requests, and so do two unrelated behaviours of the same extender or system. A pull
  request that bundles several is asked to split.
- **Tests.** A new behaviour comes with a test. A user-visible feature that needs the
  game to check comes with a `[[scenario]]` in a file of its own in `tools/smoke/scenarios/`
  (its [README](tools/smoke/scenarios/README.md) says how to name it). Never loosen
  an expectation to make a run pass. Mark it `known_failing` with the reason instead.
- **A branch from before the smoke scenarios were split** (#7965) that still adds to
  `tools/smoke/scenarios.toml`: after merging main, `python tools/smoke migrate` moves its
  scenarios into `tools/smoke/scenarios/` and deletes the old file; then `git add -A tools/smoke`.
- **Follow the surrounding code**: naming, comment density and idiom. Code must pass
  clippy with no warnings.
- **Dependencies.** A new crate needs an entry in
  [docs/design/dependencies.md](docs/design/dependencies.md), and its licence must pass
  `cargo deny` ([deny.toml](deny.toml)).
- **Docs.** Update `docs/status.md` when you finish or start a system.
- **Commit messages** say what changed and how it was checked.

### AI-assisted contributions

Much of NVForever is written with AI coding assistants, so AI-assisted contributions are
welcome. You are still responsible for every line. Check that the result follows the
clean-room rules, and never give an assistant leaked or decompiled code as input.
[AGENTS.md](AGENTS.md) holds the standing instructions the project's own sessions follow,
and it is a good brief for any assistant.

### A row of the settings page

The settings page has one system for its rows (tabs, categories, lists for 7 or fewer
values, greyed rows, Title Case on the page): `docs/design/settings-page.md` §0 says how to
add or change one. A new row needs its place in `crates/nvf-settings-layout/src/lib.rs`
`SECTIONS` (shared with the launcher; the engine's `settings_layout.rs` re-exports it) and a
line under the same tab and category in `docs/settings-reference.md`; the tests fail until it
has one.

## Licence

NVForever is licensed under **GPL-3.0-or-later** ([LICENSE](LICENSE)). By opening a pull
request you agree that your contribution is licensed under the same terms, that it is
your own work or you have the right to submit it, and that it follows the clean-room
rules above.

Sign off every commit (`git commit -s`). The `Signed-off-by:` line certifies the
[Developer Certificate of Origin](https://developercertificate.org/): that you wrote the
change or otherwise have the right to submit it under the project's licence.

The capture plugin (`tools/capture/nvf_capture`) carries an extra permission under
section 7 of the GPL that lets it be loaded into the game and xNVSE
([its README](tools/capture/nvf_capture/README.md#source-building-and-licence)). Contributions to it are
made under the same permission.

## Conduct

Be kind and assume good faith. Criticise code, not people. The maintainer may close
issues or pull requests, or block accounts, that are abusive or that ask for or share
game files or leaked material.
