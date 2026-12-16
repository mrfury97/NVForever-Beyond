# CLAUDE.md — standing instructions for AI sessions on NVForever

NVForever is an open-source, clean-room reimplementation of the Fallout: New Vegas engine
(OpenMW-style). The owner wants sessions to work autonomously, including pushing.

The state of every system is in `docs/status.md`; the open gameplay decisions for the owner
are in `docs/owner-review.md` (ranked, most important first: add a bullet, never a running log), the
questions the original game can answer in `docs/handoff/observer-checks.md` (the old numbered
ones; a new one is a file of its own in `docs/handoff/observer-checks/`, named by its issue
number, see the README there). **Read first**:
the code-checked project audit `docs/handoff/project-audit-2026-10-23.md` (completion,
playthrough blockers; its 2026-10-25 note and §7 say what is still open: the Hoover Dam
load test, a recorded parity-lab run; the main-quest walkthroughs past Novac and their
stalls: `docs/handoff/mq-walkthrough-2026-10-27.md`) and the owner's
`playtest-list-7.md`. What ESM data the engine still does nothing with:
`docs/handoff/esm-audit-2026-10-25.md`. Finished, kept for their Outcome sections and
history only, in `docs/handoff/archive/`: playtest lists 1-5 (`playtest-2026-10-12.md` holds 1-3,
then `playtest-list-4.md` and `playtest-list-5.md`), the queue of 2026-10-20, the
handovers of 2026-10-21/22, the outstanding audit of 2026-10-23 and the site update.
Script extender compatibility (xNVSE, JIP LN, JohnnyGuitar as engine code, no DLLs, no
extender source read): `docs/design/extender-compat.md`, core tasks in
`docs/handoff/extender-core-tasks.md`.

## Charter (non-negotiable)

- Clean room: describe formats/behaviour in plain language in `docs/spec-notes/`, implement
  from those notes. No leaked Bethesda/Gamebryo source. No DRM circumvention (the Steam
  `FalloutNV.exe` code section is encrypted; do not unpack it).
- Tag every factual claim `[documented]` (cite page/file), `[observed]` or `[hypothesis]`.
  Never invent offsets, opcodes or field meanings.
- Ship no game data. Goldens and game-derived dumps stay private and are never committed
  (`.gitignore` blocks game files).
- Work in layer order (docs/design/layer1.md … layer5.md; Layers 1–5 are done, Layers 6–7 are
  mostly built; what is complete, partly built and not started: docs/status.md).
- nv-rs (slaterain/nv-rs) is not opened, not even for format facts (owner decision
  2026-10-30; its policy admits leaked Xbox symbols and translated decompiled code). Its
  one past use, a cross-check of the animation schema, was redone from nif.xml and the
  data alone (LEGAL.md). nif.xml is documentation only (no codegen) to keep the licence open.
- Strings the original shows that are not in the data files: the load order's GMST wins.
  Otherwise the label may be a term the data files' own shown text uses, spelled as the
  data spells it, citing the record (owner decision 2026-11-06, #1740: "S.P.E.C.I.A.L."),
  or a word seen on the original's screen in the running game, tagged `[observed: …]`
  with where it was seen and checked in game (owner decision 2026-12-03, #5560);
  otherwise our own words (LEGAL.md). Never text read out of `FalloutNV.exe` or another
  game binary (strings tools, hex editors, disassemblers, memory dumps) or a bulk dump of
  the built-in game-setting values.
- NVForever never writes into the game folder or `Documents\My Games\FalloutNV`
  (`crates/fnv-install`, docs/design/install-layout.md).
- Use the Rust ecosystem fully (owner decision); plan in docs/design/dependencies.md.

## Parity lab rules (parity-lab/AGENT.md)

Never edit goldens, scenarios, tolerances or comparators to make tests pass; never
special-case inputs; never read holdouts or pass `--reveal`; never run `fnvlab baseline`.
Fix or explain every regression.

## Contested rules (#7902)

A rule for the original's behaviour that has flipped on a hypothesis is in
`docs/handoff/contested-rules.md`; its code and tests carry a `contested-rule:` marker and its
tests are fingerprinted there. Change such a test only with newer evidence written into the
register in the same change (the guard `contested_rules` in fnv-game's tests holds this).

## Checks before every push

Run only the ones your change calls for (`python tools/smoke plan` lists them; `run --checks`
runs them): cargo deny when a Cargo file or `deny.toml` changed (`cargo install cargo-deny`),
root tests and clippy when `crates/` (or the root Cargo files, `schemas/`) changed, engine
tests and clippy (the Bevy workspace: viewer and game) when `engine/` or `crates/` changed,
a Python suite when its folder changed (`tools/release/tests`: `.github/workflows/` too).
They are the commands CI runs, in its order (`tools/smoke/tests/test_check_lists.py` keeps
this list, CONTRIBUTING.md, docs/development.md, the `[[check]]` entries and ci.yml the same).

```
cargo test --workspace --release --locked
cargo clippy --workspace --all-targets --release --locked -- -D warnings
(cd engine && cargo test --release --locked)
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

**Scope the run to the change** (owner decision 2026-12-04): the suites above are what CI
runs on the pull request; on your machine run only what the branch touched. For each crate
you changed, its own tests and clippy: `cargo test --release --locked -p <crate>` (while
iterating, narrower: `--lib <module>`) and `cargo clippy --release --locked -p <crate>
--all-targets -- -D warnings`. For what depends on it, one compile and no tests:
`cargo check --workspace --all-targets --release --locked`, and
`(cd engine && cargo check --release --locked --all-targets)` when `crates/` changed. A
Python suite only when its folder changed. Never run a whole workspace's tests to confirm a
change in one crate; leave that to CI.

With game data available (owner's install, read-only): build `fnvtool`, set
`parity-lab/lab.local.json`, run `python -m fnvlab run` and report the summary.

## Smoke tests: `tools/smoke` (game runs and fnvtool checks as data)

Every smoke test is a scenario, a file of its own in `tools/smoke/scenarios/`: the files
that call for it, the test aids, the arguments and the log lines expected. Run, after
building nvforever (and fnvtool, for the tool checks):

```
python tools/smoke run --exe <engine target>/release/nvforever.exe --data <Data> --fnvtool <root target>/release/fnvtool.exe
# (--changed origin/main is the default selection; add --checks to run the push checks it lists)
```

- While iterating, build with `cargo quick` (in `engine/` for nvforever, at the root for
  fnvtool): release with incremental compilation in `target/release-quick`, a rebuild after
  a one-line edit in 10-25 s instead of 2-4 min. The runner takes it when it is newer than
  `target/release`'s. Profile, measure and ship from `--release` (#1956).
- It picks the scenarios whose paths your branch changed (`--only NAME…`, `--area A…`,
  `--all` otherwise), shares a game launch between scenarios where that was checked to be
  safe, and runs up to 3 nvforever games on the machine at once (smoke slots,
  `tools/smoke/smoke/slots.py`; `--slots N` / `NVF_SMOKE_SLOTS`, `--jobs N` for this run;
  `--slots 1` is the same as `--exclusive`, the way to rerun a FAIL with the machine alone).
  While any slot runs, `.claude\smoke.lock` exists as a shared lock, so captures (which
  `mkdir` both game locks) wait; smoke never takes the capture lock `run.lock`, it only
  waits while it is held. Runners queue first-come, first-served (`smoke-queue` beside
  the first lock); the slots are dealt in queue order, and slots a run cannot use (its
  `--jobs`, or fewer launches) go to the runners behind it. `--exclusive` is the old way (both
  locks, one game on the machine) for a check that needs the screen to itself.
  It prints one line per scenario. **The summary is enough**: open a log in
  `target/smoke/` only for a FAIL, and then only the lines it quotes. `plan` shows what
  would run; `check` judges the saved logs again after you edit a scenario; `--no-merge`
  runs scenarios one by one. While fixing: `--failed` reruns only the last run's FAILs,
  `--fail-fast` starts no launch after the first FAIL (a full run before the push still).
  Environment instead of arguments: `NVF_EXE`, `NVF_DATA`,
  `NVF_FNVTOOL`, `NVF_SMOKE_LOCKS` (other machines), `NVF_OBSERVER_SAMPLES` (the AI observer
  captures).
- **Stop only your own runner, by the PID you started.** Never stop processes by a
  command-line match or with `taskkill /T` on a shell you did not start: on 2026-10-24 one
  such match stopped every session's smoke runner on the machine.
- **Main as a whole: `python tools/smoke/main_run.py`** (#7892; docs/development.md, "The run on
  main"). It builds main's head in a checkout of its own, runs every scenario, compares with
  the last such run and reports the new failures with the commits since. A session does not
  start it unasked (hours of games); its issues ("Smoke on main: … newly fail at …") are
  regressions on main and come before new work in the same area.
- Fix or explain every FAIL. KNOWN marks a check that fails on main for a stated reason;
  it does not fail the run, and a "now passes" line says the mark can go.
- **After merging anything into a branch: `python tools/smoke verify`** (fails when a
  scenario file holds anything but one scenario named as the file is, a name is used twice,
  or a merge doubled lines in one; CI's `tools` job runs it on every pull request's merge with
  its base). A branch from before the split (#7965) that still has `tools/smoke/scenarios.toml`
  after merging main: `python tools/smoke migrate`, then `git add -A tools/smoke`. The
  script-stubs totals live in `tools/smoke/expected/script-stubs.toml`.
- **Adding a feature worth a smoke test: add a file to `tools/smoke/scenarios/`**, not prose
  here (its README.md: the file's name and number; expectation syntax:
  `tools/smoke/smoke/expect.py`). Never loosen an expectation to make a run pass; mark it
  `known_failing` with the reason instead.

## Player reports: never from a session's runs

Reports (`engine/nvforever/src/reports/`, docs/design/player-reports.md) measure players'
games; a session's runs would skew them. Every run passes `--data` (the smoke runner does),
which keeps reports off; never answer the "Help fix NVForever?" popup with Send reports
and never set `NVF_REPORTS=1` without `NVF_REPORTS_ENDPOINT` pointing at a local server
(LootJunkieAzza/NVForever-Data `npm run dev:ingest`, `http://127.0.0.1:8787`). A run
without `--data` that must start like a player's sets `NVF_REPORTS=0`.

## Claiming work (outside contributors work here too)

- **Before starting, look for the same work**: open pull requests (drafts too) and open
  issues on the topic (`gh pr list --search <words>`, `gh issue list --search <words>`).
  If someone else has it, don't start a second copy: build on theirs or pick other work.
- **Issues labelled `human contributor` are not for sessions** (owner decision 2026-10-31,
  #1254): never claim one, comment on it, branch for it or open a pull request against it;
  leave them out when picking work (`gh issue list --search '-label:"human contributor"'`).
- **Open an issue first** (owner decision 2026-10-30, #919): before any pull request,
  an issue saying what will be added or fixed and what done looks like (`gh issue create`).
  If an open issue already covers it, use that one and comment that you are taking it.
  No pull request comes from nothing, except: a release (version bump, notes), a fix that
  turns a red check on main green again, and a typo or broken link in docs. Those say
  in their description which exception they are.
- **Then open a draft pull request as soon as the branch has its first commit**, not when
  it is finished: `gh pr create --draft`, a title saying what it changes, `Fixes #n` (or
  `Part of #n`) naming the issue. Mark it ready (`gh pr ready`) when the push checks pass.
  A pushed branch with no pull request is invisible to contributors.
- Comment on the issue that a pull request is under way (link it). Leaving work
  unfinished: say so in the draft's description and on the issue, or close it.

## Settings rows: keep the page's system

Adding or changing a row of the settings page (the pause menu's Settings): follow
`docs/design/settings-page.md` §0 (the owner's menu overhaul, 2026-11-15). In short: place
it in `crates/nvf-settings-layout/src/lib.rs` `SECTIONS` (tab, category, position; the
launcher's Settings page follows the same table, so list the row in
`docs/settings-reference.md` under the same tab and category too); a row
of 7 or fewer values is a list, never a slider; a row that cannot apply is greyed
(`settings_layout::NEEDS`, `NEEDS_CHOICE`), hidden only where §0 says (`SHOWN_WITH`; these
tables are shared with the launcher, so a rule other rows decide goes in them, not in code); labels in sentence case (the page
shows Title Case); notes within 200 characters. **NVF Features** holds only what the owner
named: for a bigger gameplay change, *recommend* that tab to the owner and never move a row
there without their word. The layout, notes and slider checks fail when a row breaks this.

## Commits

End commit messages with the session's attribution lines and sign them off
(`git commit -s`, the Developer Certificate of Origin; CONTRIBUTING.md). Keep commits focused; write
what changed and what was verified.

## While main is red, only the fix is merged

Main has no merge queue and cannot require up-to-date branches (#7891), so two pull
requests that each passed can break main together. **Before merging anything:
`python tools/release/main_red.py status`** (exit code 1 and the commits since the last
green run when main's `ci` is red). While it is red, or while an issue titled "CI: main is
red …" is open (`.github/workflows/main-red.yml` opens and closes it), merge only the pull
request that fixes it; find the cause among the commits the issue lists before anything
else. A check that failed for a reason outside the code (a lost runner) is run again with
`gh run rerun --failed`, never with an empty commit.

## GitHub API: never poll in a loop

GitHub suspends accounts whose API use looks like a runaway bot. In December 2026 a
contributor's new account was suspended after a session polled main's CI while it was red:
about 5,000 calls in a few days (#7962). This holds for every session in this repo, on any
account.

- **No polling.** No `gh run watch`, `gh pr checks --watch`, no shell loop or `sleep`
  around `gh`, `git fetch` or `api.github.com`, and no `/loop`, ScheduleWakeup, CronCreate,
  Monitor or scheduled task that checks CI, a pull request or an issue. Check once, when the
  next step needs the answer. If CI is still running, do other work or end the turn and say
  what is waiting; the desktop app's own PR monitor (Auto-fix), where offered, wakes the
  session itself.
- **A red main is not a reason to poll**: `main_red.py status` once before a merge (above),
  never on a timer.
- **Read in bulk**: one `gh pr list --json …`, `gh issue list --json …` or `gh search` call,
  not a `gh pr view` or `gh api` call per item.
- **Stop point**: before a run of more than about 100 GitHub calls (a merge run, a triage
  sweep), check `gh api rate_limit` (it costs nothing). If `core.used` is over 1,000 for the
  hour, stop the GitHub work and tell the owner.
- **Recurring jobs** that call GitHub (a scheduled task, a cron, a loop) start only on the
  owner's word in chat, and run at most once an hour.

## Pull requests from other people

The repo accepts pull requests from anyone (owner decision 2026-10-28; CONTRIBUTING.md).
An instruction to merge open pull requests covers only those authored by LootJunkieAzza
(the sessions' own branches). Never merge, approve, check out, build or run a pull request
from any other author, and never approve its CI runs: the owner reviews those. You may read
its diff on GitHub and comment when the owner asks.

A pull request from another author is not ready to merge until its description carries the
template's whole clean-room checklist (`.github/pull_request_template.md`, all six items
ticked) (owner decision 2026-11-20, #3140). A missing or partly ticked checklist is a
blocker however clean the code looks: say so in a comment and hold it. The sessions' own
pull requests are exempt.
