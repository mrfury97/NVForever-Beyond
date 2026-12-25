# fnv-parity-lab

Differential-testing lab: compares recorded behaviour of the original game (the
**oracle**, stored as JSON goldens) with this engine (the **candidate**, the `fnvtool`
CLI) and writes reports an agent or a human acts on. Python 3.11+, standard library only,
kept separate from the engine code. Agent rules: [AGENT.md](AGENT.md).

## Quick start

```bash
cargo build --release -p fnvtool                    # from the repo root
cp parity-lab/lab.local.example.json parity-lab/lab.local.json   # then edit the two paths
cd parity-lab
python -m fnvlab list
python -m fnvlab run                                # writes runs/latest.json + runs/latest.md
python -m fnvlab baseline                           # HUMAN ONLY: accept current results
```

Self-test and demo (synthetic data, a deliberately buggy fake candidate):

```bash
python -m unittest discover -s tests -v
python -m fnvlab --config selftest/lab.json run     # shows pass, fail, error and a redacted holdout
```

## Concepts

| Term | Meaning |
|---|---|
| Oracle | Ground truth from the user's own install or a trusted tool, as a JSON golden (or `inline` for invariants such as "rewrite is byte-identical") |
| Candidate | `fnvtool …` printing JSON in the golden's schema (`docs/cli-contract.md`), or (`"kind": "game"`) a run of the engine, `nvforever --play` driven by the test aids in `candidate.env`, that writes its answer to `output_file`; a game run takes one of the machine's smoke slots (`tools/smoke/smoke/slots.py`), so it waits while the original game is captured, and its log goes to `<output_file>.log` |
| Scenario | JSON entry: `id`, `layer`, `oracle`, `candidate.argv` (and for a game: `candidate.kind`, `candidate.env`, `candidate.output_file`), `comparator`, `tags`, optional `holdout` |
| Holdout | Failure details are redacted from reports, `list` and `next_work`; only a human at a terminal can `--reveal` (writes `runs/revealed.md` only) |

## Configuration

`lab.json` is committed and contains no private paths. Private values come from
`lab.local.json` (gitignored overlay) or `FNVLAB_<VAR>` environment variables:
`candidate`, `engine_candidate` (the nvforever build of the game candidates), `data_dir`, `goldens_dir`, `schema_dir`, `save_path` (the owner's save the extender goldens were recorded in, only read). `{var}` placeholders expand inside
scenario argv and golden paths.

## Comparators

| Kind | Use | Options |
|---|---|---|
| `exact` | deep diff | `select` (pointer), `abs_tol`, `rel_tol`, `ignore_paths`, `subset` (extra candidate keys allowed) |
| `keyed` | record sets | `select`, `key` (field or list), `fields` (default: all oracle fields), tolerances; reports missing / extra / changed |
| `sequence` | ordered traces | `select`, `fields`, tolerances; score = matching prefix, reports first divergence |
| `image` | rendered frames | `min_ssim` (required), `max_mae`, `max_mean_color_delta`, `width` (working width, default 192); oracle `{"image", "masks"}`, candidate `{"image"}`; PNG and BMP; reports SSIM, colour error and a 4 × 4 tile breakdown (`fnvlab/image.py`) |
| `distribution` | random outcomes | `select`, `key` (default `label`), `field` (default `outcomes`), `alpha` (default 0.01), `min_expected` (default 5); oracle cases `{key, outcomes: {outcome: count}}`, candidate cases the same (two-sample chi-square homogeneity test) or `probabilities: {outcome: p}` (goodness of fit; an oracle outcome with probability 0 fails outright); small expected counts are pooled; a case passes when p >= `alpha`; score = passing cases / (oracle cases + extra candidate cases); stats give p, chi-square, df and total-variation distance per case |

Scores are in [0, 1]. Status: `pass` (no failures), `fail`, `error` (oracle, candidate or
harness problem — never a crash). Each failure has a stable ID: SHA-1 of
(scenario, kind, path), first 12 hex digits.

## Reports and exit codes

`runs/latest.json` (schema `fnvlab.run/1`) and `runs/latest.md`: per-layer pass counts
and mean scores, regressions, `next_work` (lowest layer first, then worst score; holdouts
never listed), details per scenario. A timestamped copy goes to `runs/history/`.

**What a regression is** (#8794). Against `runs/baseline.json`, per scenario: a worse
status, a lower score, or a **new failing row**: a failure the baseline did not have,
whatever the score did. A probe set of 90 rows in which one function was fixed and
another broken keeps its score; the broken row is the regression, listed with its path,
expected and actual value. Rows are told apart by the failure IDs, which the baseline
keeps for the `keyed` and `exact` comparators (independent rows) when the scenario ran
and every failure was recorded (at most 200 a scenario). Not for `sequence` (one failure,
the first divergence, and it moving on is progress), `image`, `distribution`, holdouts
(their details are not in the run a baseline is made from) or errors: those are judged by
status and score. The baseline's failures that are gone are listed as newly passing rows.
A baseline from before this holds no IDs; the report says for how many scenarios the row
check is off until a human takes a new baseline.

**Which commit.** The report and the baseline record the commit of the checkout the lab
stands in and whether tracked files differed from it (the candidates are built by hand,
so build them from that checkout). A report with regressions lists the first-parent
commits since the baseline's.

Exit codes: 0 ok · 1 regression vs `runs/baseline.json` · 2 `--strict` and not all pass ·
3 configuration error.

## Layer 1 scenarios

Generated by `tools/gen_layer1_scenarios.py` into `scenarios/`:

- `layer1_esm.json`: inventory (keyed by FormID), header, stats, round-trip for 10 masters
- `layer1_bsa.json`: listing (keyed by path, SHA-256 of decoded contents), header, round-trip for 15 archives
- `layer1_bsa_local_only.json`: the same for the 7 archives over 400 MB (tag `needs-local-capture`)
- `layer1_xedit.json`: inventory vs FNVEdit exports (tag `needs-local-capture`)

Goldens are produced by `tools/capture/` and must stay out of any public repository.

## Open items

- ~~Image comparator (perceptual metric + region masks) for Layer 3 frames.~~ Built:
  `fnvlab/image.py`, `compare_image` in `fnvlab/comparators.py`.
- ~~Behavioural capture plugin, not yet run in-game.~~ `tools/capture/nvf_capture` runs
  unattended jobs in the original game and the AI observer (tools/capture/README.md
  "nvf_capture"); the L4 and L5 captures and goldens come from it.
- Parallel scenario execution (`--jobs`).
- Moving holdout scenario files and goldens to a location the agent cannot read.
