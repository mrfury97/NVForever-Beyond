# known_failing audit, 2026-12-13 (#7916)

For a session **with game data**. Written in a cloud session without the game, so no smoke
scenario was run: every verdict below comes from reading the smoke scenarios on
origin/main `ad3e8d3cc` (then one file, `tools/smoke/scenarios.toml`; the audit was made
there) and the state of the issues and pull requests each reason names
[observed: GitHub API, 2026-12-13]. **Remove no mark on this table's word alone.** A mark
goes only when a smoke run on a machine with the game prints
`now passes, drop its known_failing` for it (for a mark of a random failure: the number of
passes in a row its row asks for). Never loosen an expectation to make a run pass
(CLAUDE.md, the file's own header).

Since #7971 (#7965) each scenario is a file of its own, so a mark is now found in its
scenario's file, `tools/smoke/scenarios/<number>-<name>.toml`, which the table's first column
names (`git grep -n known_failing -- tools/smoke/scenarios/<file>` for the lines); the marks
were checked against those files on origin/main on 2026-12-14 and are unchanged
[observed].

## Counts

- 69 marks on main at `ad3e8d3cc` (68 `known_failing` on expectations, 1 `exit_known_failing`)
  on 39 scenarios. The issue counted 71 at `e1e19ecfcf`; two went in between.
- 39 name an issue or pull request; 30 name none (dates, branch names or "main" only).
- Of the 21 issues and pull requests named: 4 issues are open (#2753, #5126, #5282, #7147);
  every other is closed or merged. **A closed issue does not mean a fixed check**: in most
  rows below the issue was closed by the very pull request that added the mark (#1162 by
  #4819, #3283 by #3293, #3298 by #3299, #3375 by #3383, #4773 by #4774/#4890), or the named
  pull request is the change that made the check fail by design (#213, #242, #264, #1209,
  #2378, #3053, #6699).

## How to confirm

```
python tools/smoke run --exe <engine target>/release/nvforever.exe --data <Data> --only <scenario>…
```

Look for `now passes, drop its known_failing: '<label>'` in the summary. For a random
failure run the scenario alone (`--slots 1`) as many times as its row says.

## Verdicts

- **May go**: the cause named looks fixed or gone; a run should show "now passes".
- **Stays (open)**: tracked by an open issue or an open owner decision / observer check.
- **Stays, needs an issue**: still expected to fail, but its tracking issue is closed or it
  names none; open one (the issue asks every mark to carry an issue number).
- **Rewrite**: the expectation encodes behaviour the engine changed on purpose (an owner
  decision, a menu overhaul, a new rule); the scenario needs new steps or a new expectation
  written from the spec, never a looser one. Not a removal.

| File (`tools/smoke/scenarios/`) | Scenario | Marks | Named | State of what is named | Verdict | What the session with data does |
|---|---|---|---|---|---|---|
| `00130-memory-budget-capped.toml` | memory-budget-capped | 1 (linux) | none, 2026-11-10 | — | Stays, needs an issue | Linux/RADV only: wgpu-hal is still 30.0.1 in `engine/Cargo.lock` [observed], so the reason holds; open an issue to track the wgpu bump |
| `00940-rtgi-live-torch.toml` | rtgi-live-torch | 3 | none, 2026-11-26 | — | Stays, needs an issue | Per-batch GPU stamps read 0.000 ms on the RTX 5070 Ti; open an issue |
| `02270-settings-resume-pipelines.toml` | settings-resume-pipelines | 2 | #4773 | closed 2026-11-28 (by #4774/#4890, which added the reason) | Stays, needs an issue | Fails on a new build's first run only (cold pipeline caches); a second run passes. Run twice: the second should print "now passes"; that does not make the mark go |
| `02430-ai-packages.toml` | ai-packages | 5 | none, "main 2026-10-11" | — | Rewrite | Counts of 2026-10-10 vs main of 2026-10-11; the scenario's own comment asks for them to be explained (docs/owner-review.md, "Smoke tests reworked"). Run, record today's counts, explain each change from the commits, then update the figures with the explanation |
| `02430-ai-packages.toml` | ai-packages | 4 | none, 2026-10-17 | — | Rewrite | Same group: "as on main 2026-10-11" figures, two months old, two marks doubled on the same check. As above |
| `02830-detection-game.toml` | detection-game | 1 | #970 | closed 2026-11-07 | Stays, needs an issue | #970 changed the light to the original's 100 on purpose; whether the original's settler detects here "is not captured": an observer check, then a rewrite |
| `02830-detection-game.toml` | detection-game | 1 | none, 2026-10-23 | — | Stays, needs an issue | Sight rays stopped passing through walls on purpose; same observer question |
| `02900-combat-violet.toml` | combat-violet | 1 | none, 2026-10-12 | — | Rewrite | "By design" (iron-sights clip beyond 20 m, combat-ai.md §10.6); the check names the old clip |
| `02900-combat-violet.toml` | combat-violet | 1 | none, 2026-10-15 | — | Stays, needs an issue | 8 hits where a dozen are wanted; "cause not looked at" |
| `03570-talk-julie-topic-list-leave.toml` | talk-julie-topic-list-leave | 1 | #2378 | closed 2026-11-13 (the cause) | Stays (open) | Observer check 127 is open; or rewrite with an actor whose top level has no Goodbye, as the reason says |
| `04130-anim-sounds.toml` | anim-sounds | 1 | none, 2026-10-23 | — | Stays, needs an issue | Door count depends on which doors stream in; may pass now, run 3 times |
| `04350-house-items.toml` | house-items | 1 | none, 2026-10-12 | — | Stays, needs an issue | The inventory aid drops the BB Gun; may pass now, run once |
| `04350-house-items.toml` | house-items | 1 | #264 | merged 2026-10-13 (the cause) | Rewrite | A different seeded roll since #264, not lost items; the count needs the new roll |
| `04360-ui-sounds.toml` | ui-sounds | 1 | #242 | merged 2026-10-12 (the cause) | Rewrite | The aid's Take All is a theft Chet sees (correct since #242); the aid needs another container |
| `04360-ui-sounds.toml` | ui-sounds | 1 | #213 | merged 2026-10-11 (the cause) | Rewrite | One scroll sound fewer since the ITEMS page; "not a sound the engine loses" |
| `06260-battle-ncr-fiends-four.toml` | battle-ncr-fiends-four | 1 | #1162 | closed 2026-11-28 (by #4819, which added the mark) | Stays, needs an issue | Random (1 run in 4-7); a closed issue tracks it. Reopen or a new issue |
| `06280-combat-cover.toml` | combat-cover | 4 | #1162 | closed 2026-11-28 | Stays, needs an issue | Random (1 run in 3); passed 4 of 4 when #1162 closed (#4819). Run alone 6 times: all pass is a hint, not proof |
| `06290-combat-cover-room.toml` | combat-cover-room | 1 | #1162 | closed 2026-11-28 | Stays, needs an issue | As above |
| `06700-group-search.toml` | group-search | 1 | #5126 | open | Stays (open) | — |
| `07470-package-duration-geckos.toml` | package-duration-geckos | 2 | none, 2026-10-19 | — | Rewrite | "This check encodes the replaced rule ... To rewrite for the new rule (follow-up)": owner-decision-captures.md §7 |
| `07470-package-duration-geckos.toml` | package-duration-geckos | 1 | none, 2026-10-17 | — | Stays, needs an issue | Geckos still on their way at the end; may change with the rewrite above |
| `09530-settings-scroll.toml` | settings-scroll | 4 | #3375, #2377 | both closed (#3375 by #3383, which added the marks) | Rewrite | Names the 12-line window from before the menu overhaul; #3383 left the rewrite "for the owner's word" (settings-scroll-headings already checks the 11-line one) |
| `09860-death-cam-first.toml`, `09880-death-fade.toml`, `09890-death-cam-third.toml`, `09920-ragdoll-floats.toml`, `11790-death-music-dobj.toml` | death-cam-first, death-fade, death-cam-third, ragdoll-floats, death-music-dobj | 5 | #3283 | closed 2026-11-21 (by #3293, which added the marks) | Stays, needs an issue | No base-game plugin holds fPlayerDeathReloadTime, so `setgs` answers "No game setting"; #3293 offered the owner two fixes. Will not pass until one is chosen |
| `09900-g5-self-kill-1.toml` | g5-self-kill-1 | 1 | #1581 | closed 2026-11-09 after a fix (a blast's line of sight made independent of sub-unit differences, with a deterministic test) | **May go** | Random before the fix (7 in 17 missed). Run alone 10 times; 10 of 10 "now passes" → drop the mark |
| `11150-vats-mode-melee.toml` | vats-mode-melee | 1 | none, 2026-10-23 | — | Stays, needs an issue | Depends on the dog's distance at the click (no teleport needed); a setup fix, not a looser check |
| `11850-lakelurk-rests-on-bed.toml` | lakelurk-rests-on-bed | 2 | none ("dependent: not run yet") | — | Stays, needs an issue | Never run; run once to learn whether it fails at all, and record the result in the reason |
| `12640-mantis-egg-spawn.toml` | mantis-egg-spawn | 1 | #3298, #3053 | closed (by #3299, which added the mark) | Stays (open) | Observer check 247 (12 or 24 nymphs) decides engine or expectation |
| `12860-sinking-drop-varmint-spot.toml`, `12870-sinking-drop-hunting-spot.toml`, `12880-sinking-drop-10mm-spot.toml`, `12890-sinking-drop-shotgun-spot.toml` | sinking-drop-*-spot | 4 | #2753 | open | Stays (open) | Hypothesis marks: a "now passes" line confirms #2753's cause, so report it there |
| `15820-ui-mod-tile-drawn.toml` | ui-mod-tile-drawn | 2 | none, 2026-11-12 | — | **May go** (machine-dependent) | Fails only where Just Assorted Mods's loose `menus/prefabs/J*/` files are in Data (the owner's bench, 2026-11-12). On a Data folder without them it should print "now passes"; if the bench still has them, the scenario needs a `data_files`-style guard for loose files (#4773 notes the JAM ESP was gone by late November), not a removal |
| `18650-ui-typewriter-tile-script.toml` | ui-typewriter-tile-script | 1 | none, 2026-11-12 | — | **May go** (machine-dependent) | As above |
| `18670-ui-texoffset-alphamap.toml` | ui-texoffset-alphamap | 1 | none, 2026-11-12 | — | **May go** (machine-dependent) | As above |
| `16520-deathclaw-lunge-carries.toml` | deathclaw-lunge-carries | 1 | #1209 | merged 2026-10-31 (the cause) | Stays (open) | Owner-review item 36: passes again once the AI lunges from farther out |
| `19230-exit-race-aid.toml` | exit-race-aid | 2 (linux) | #5282, #4959 | #5282 open; #4959 **merged 2026-12-11** | Stays (open); reason out of date | The reason says #4959 "was closed untested on 2026-12-04"; it was reopened and merged on 2026-12-11, but it ends only the handoff's old run without the driver's teardown (`handoff::end_now`), not every exit, so #5282 still stands. Update the reason's wording when next touched; the crash is rare (4 in 1,599 launches), so a pass says nothing |
| `19570-lost-fighter-two-searches.toml` | lost-fighter-two-searches | 1 | #5126, #4990 | #5126 open | Stays (open) | Owner decision (owner-review.md) |
| `19590-controller-switch-on-use.toml` | controller-switch-on-use | 2 | #3375 | closed (by #3383, which added the marks) | Rewrite | The Controls tab's rows changed in the menu overhaul; rewrite awaits the owner's word, as #3383 said |
| `20210-ncr-disguise-dam.toml` | ncr-disguise-dam | 1 | #6699 | closed 2026-12-08 (the cause, by #6700) | Stays (open) | Owner-review item 81: whether the Legion route sets the flag decides the stand-in |
| `20540-use-weapon-gi-blues-shelter.toml` | use-weapon-gi-blues-shelter | 2 | none, 2026-11-16 | — | Stays, needs an issue | 0 packages chosen in the aid-staged start; run once, then an issue |
| `22870-wrangler-dealers-stay-at-markers.toml` | wrangler-dealers-stay-at-markers | 3 | #7147 | open | Stays (open) | — |

Totals: **May go** 5 marks on 4 scenarios (g5-self-kill-1; the three JAM tile scenarios,
machine-dependent). **Rewrite** 21 marks. **Stays (open)** 15 marks. **Stays, needs an
issue** 28 marks. The oldest marks (2026-10-11/12: ai-packages, combat-violet, house-items,
ui-sounds) are all Rewrite: the engine changed on purpose and nobody rewrote the check.

## Follow-ups this audit does not do

- One issue per "needs an issue" group (about a dozen), then put its number in each reason.
- The self-test the issue asks for (a `known_failing` without an issue number fails) landed
  on 2026-12-23: `tools/smoke/tests/test_known_failing.py`. Of the 29 marks without a number
  then, 7 got one (#2104, #2980, #7901); the other 22 are in
  `tools/smoke/known-failing-no-issue.toml` with what each waits for, and leave it as they
  get their issue or go.
- A monthly sweep: `python tools/smoke run --all` on a machine with the game, then drop
  each mark whose "now passes" line repeats as its row asks.

## The proptest regressions file and the `regression` label (#7916)

**Decision: commit `crates/fnv-esm/tests/synthetic.proptest-regressions`, do not ignore it.**
Proptest writes the file when a property fails and replays its seeds before new cases on
every later run; the header it writes says "It is recommended to check this file in to
source control so that everyone who runs the test benefits from these saved cases"
[observed: the header of the tracked `crates/fnv-inflate/tests/vectors.proptest-regressions`].
The repository already tracks three such files (that one, `crates/nvf-nat/tests/fuzz.proptest-regressions`,
`engine/nvf-coop/proptest-regressions/fuzz.txt`) and ignores none, so committing is also
the house rule; docs/development.md now says so. Ignoring it would drop the one case known
to have broken `fnv-esm`'s parser fuzzing.

The file is not in this cloud checkout: it exists only in the working checkouts where the
failure happened. `cargo test --release --locked -p fnv-esm --test synthetic` passes here
(21 of 21, including `malformed::mutated_plugins` and `malformed::schema_decode_random_payloads`,
2026-12-13) and writes no file. So, in the checkout that has it (the owner's machine):

1. `cargo test --release --locked -p fnv-esm --test synthetic`: the saved seeds replay first.
2. If it passes, the bug it caught is fixed; if it fails, the seed's case is a live bug:
   open an issue with the failing property's output.
3. Either way commit the file (`git add crates/fnv-esm/tests/synthetic.proptest-regressions`),
   which also stops the smoke runner listing it among the changed files.

**Label.** The repository's labels are not kept in a file (no labels file under `.github/`,
no workflow syncing them [observed]), so none could be added in the pull request. Proposed:
a `regression` label, "Worked in an earlier version; the fix names the commit that broke it",
created once by the owner (Issues → Labels → New label, or
`gh label create regression --color B60205 --description "Worked in an earlier version"`).
The Bug and Crash forms now ask for the last version that worked; a session applies the
label when that field is filled or when a fix names the commit that broke the behaviour.
Once the label exists, the forms' `labels:` line can stay `bug`/`crash`: the label is a
judgment, not a form choice.
