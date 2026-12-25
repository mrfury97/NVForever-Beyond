# Smoke scenarios, one file each

Every smoke test of `python tools/smoke` (runner: [cli.py](../smoke/cli.py)) is a
`[[scenario]]` in a file of its own here (#7965). A new file does not conflict with another
pull request's new file. The runner's settings shared by every scenario (the masters, the
test aids that hold times or none, the push checks) are in [suite.toml](../suite.toml). Each
`[[scenario]]` is one check that used to be prose in CLAUDE.md.

**Adding a scenario.** A file `<number>-<name>.toml` holding one `[[scenario]]` and its
comments, nothing else. `<name>` is the scenario's `name` as it is, made of letters, digits,
`.`, `_` and `-` (it also names the run's log, `<name>.log`); no two scenarios share a name,
even in another case. `<number>` is the next free multiple of 10 above the highest here
(`ls tools/smoke/scenarios/*.toml | tail -1`), or a number between two scenarios it must run
between. Two branches that take the same number need nothing: equal numbers run in name
order. Then `python tools/smoke verify`.

**Order.** Everything runs, is planned and is reported in the order of the files' numbers
(then names); the old file's order, kept by the split (its scenarios numbered 10, 20, …).
It matters for scenarios that share an `NVFOREVER_HOME`: the one that writes the save or the
settings must come before the one that reads them (`save-write` before `save-load`), and a
selection brings the earlier ones along. Members of a shared `launch` join their timed test
aids in this order too.

**Checks.** Every smoke command first checks the folder, and `python tools/smoke verify`
(CI's `tools` job, on every pull request) does only that: each file parses and holds one
scenario named as the file is, no name is used twice, and the rules a healthy file keeps
(`smoke/integrity.py`: no expectation spliced in from a scenario of the other kind, no run
of expectation lines doubled by a merge).

**A branch from before the split.** Merging main deletes `tools/smoke/scenarios.toml`, and
git stops on a modify/delete conflict if the branch added or changed scenarios there:

    python tools/smoke migrate       # its new scenarios become files here; the old file goes
    git add -A tools/smoke           # then finish the merge (git commit)

`migrate` skips the scenarios the branch did not change, and stops, writing nothing, on a
scenario the branch changed: carry that change into its file here by hand, delete the block
from the old file and run it again. Values the branch added to the old file's masters,
untimed, timed or check tables are listed for suite.toml. Until the old file is gone, every
smoke command refuses to run.

## Rules

- Carry every expectation over; never loosen one to make a run pass (the parity-lab
  rules apply in spirit). A check that fails on main stays, marked
  `known_failing = "why"` on the expectation, or `known_failing = { linux = "why" }`
  when the check fails on named platforms only. The reason names the issue that follows it
  up (`"#1234, why"`, in each platform's reason; `exit_known_failing` too): a self-test
  fails on one that does not (#7916). The marks from before that rule that no issue covers
  are listed in [known-failing-no-issue.toml](../known-failing-no-issue.toml), which only
  shrinks.
- "about N" in the prose is N ± 25 % (rounded outwards); "a dozen" is 9–15; counts
  the prose says vary are not checked beyond "at least one".
- `paths` are globs over the files a branch changed (`**` any depth); `areas` are
  names for `--area`. A changed file no scenario's `paths` match still selects some:
  tools/smoke/fallback.toml's rules and per-crate baselines (#7893; its header says how).
  `python tools/smoke plan --uncovered` lists those files; name a new source file in the
  `paths` of the scenarios that test it (the smoke self-tests fail for a source file the
  branch adds that no `paths` match, counted from the merge base with origin/main).
- `launch = "<name>"`: scenarios that share one game run (same arguments; test aids
  in suite.toml's `[timed]` are joined, others must agree). Only shares checked by running both ways
  are written down. `offset` moves a member's timed test aids in a shared run.
- `requires = ["VAR", …]`: the scenario is skipped unless these environment variables
  are set (NVIDIA's files: NVF_DLSS_DIR); `"!VAR"` skips it when that one is set.
  NVF_SMOKE_NVIDIA=1 says the machine runs NVIDIA's driver: checks of a known failure in
  that driver require it (a pass elsewhere would wrongly say the mark can go).
  NVF_SMOKE_HDR=1 says the game's screen has HDR on, for checks that need an HDR surface.
- `exit_known_failing` with `known_exit = <code>`: that exit code is a known bug (KNOWN,
  same syntax as `known_failing`); any other wrong code still fails (#5282).
- `xpass_note = "…"`: printed beside each "now passes, drop its known_failing" line, for a
  check whose mark can pass by chance (how many passes it takes to drop it).
- `data_files = ["Mod.esp", …]`: the scenario is skipped unless the Data folder holds these
  files (a mod the repository cannot ship, such as Just Assorted Mods; names without case).
- NVF_SMOKE_DEV_AIDS=1 says the exe was built with the developer aids (`cargo build --release
  -p nvforever --features dev-aids`; engine/nvforever/src/dev_aids.rs): scenarios that set one
  of those aids require it, the one that checks a release build ignores them runs only
  without it.
- `front = true` (game scenarios): the runner holds the launch's window in front while it
  runs (tools/smoke/smoke/front.py, Windows), for checks that need the foreground (DLSS
  Frame Generation generates only there). Front launches, with the rest of their
  NVFOREVER_HOME chains, run last, one at a time with the machine to themselves; the
  window's foreground is logged beside the run log (`<launch>.front.txt`).
- `expect_file = "expected/<file>.toml"`: a path from tools/smoke/ (totals that many
  branches change, in a file of their own; tools/smoke/smoke/scenarios.py).
- Script misses (#7896): every game launch's log ends with the calls of functions not built
  and the units that fell back after a compile error; the runner prints them under the
  launch and fails its first scenario on a rise above the launch's ceiling in
  `expected/script-misses.toml` (tools/smoke/smoke/misses.py). A launch with no ceiling
  there is not judged: write its numbers in from a run of the game, never by guess.
- Expectation syntax: tools/smoke/smoke/expect.py. "run finished" and exit code 0 are
  always expected of a game run.
- Test-aid times: the runner sets NVF_PLAY_AIDS_FROM_SCRIPTS=1 for every `--play`
  launch, so the aids that act on the world (console, script steps, keys, moves, looks,
  controls, activate, talk, wait, hits, the menus' and games' aids, screenshots) wait
  until the scripts first run and are held back by as long as that start came after
  6.5 s (engine/nvf-play/src/pause.rs WorldAidClock; `--run-seconds` grows by as much).
  On an unbusy machine the times mean what they did, and a step need not sit at 14 s or
  later to be safe from a late start. The main menu, intro, pause menu, settings, go-to
  and face aids keep the time since the start. `NVF_PLAY_AIDS_FROM_SCRIPTS = "0"` in a
  scenario's env keeps the old clock for all of them.
