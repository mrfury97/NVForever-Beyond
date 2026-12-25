"""Scenario execution, scoring, baseline/regression logic.

Any problem in the oracle, the candidate, or the harness itself becomes an
"error" result for that scenario. Nothing here is allowed to crash the run.
"""
from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
import time
import traceback
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .comparators import COMPARATORS, ComparatorError, Failure
from .config import LabConfig, Scenario, substitute

STATUS_RANK = {"pass": 0, "fail": 1, "error": 2}
SCORE_EPS = 1e-9
# Comparators whose failures are independent rows: a failure the baseline did not have is
# a row that got worse. Not `sequence` (one failure, the first divergence: it moving on
# is progress), nor `image` and `distribution` (measures, judged by the score).
ROW_COMPARATORS = ("keyed", "exact")
REGRESSION_EPS = 1e-6  # baseline scores are stored rounded to 6 places


@dataclass
class ScenarioResult:
    id: str
    layer: int
    status: str                 # pass | fail | error
    score: float
    holdout: bool
    tags: list[str]
    duration_s: float
    failures: list[dict] = field(default_factory=list)
    total_failures: int = 0
    stats: dict = field(default_factory=dict)
    error: str | None = None
    description: str = ""
    comparator: str = ""        # the comparator's kind

    def to_json(self, reveal: bool) -> dict:
        d = {"id": self.id, "layer": self.layer, "status": self.status,
             "score": round(self.score, 6), "holdout": self.holdout}
        if self.holdout and not reveal:
            d["redacted"] = True
            return d
        d.update({"description": self.description, "tags": self.tags, "comparator": self.comparator,
                  "duration_s": round(self.duration_s, 3), "stats": self.stats,
                  "total_failures": self.total_failures, "failures": self.failures})
        if self.error:
            d["error"] = self.error
        return d


def failure_id(scenario_id: str, kind: str, path: str) -> str:
    """Stable across runs so the agent and humans can refer to a failure by ID."""
    return hashlib.sha1(f"{scenario_id}\x1f{kind}\x1f{path}".encode()).hexdigest()[:12]


def _load_oracle(s: Scenario, cfg: LabConfig) -> Any:
    if "inline" in s.oracle:
        return s.oracle["inline"]
    gp = Path(substitute(s.oracle["golden"], cfg.vars))
    if not gp.is_absolute():
        gp = cfg.goldens_dir / gp
    if not gp.exists():
        raise FileNotFoundError(f"golden not found: {gp}")
    with gp.open("r", encoding="utf-8") as f:
        return json.load(f)


# Candidate kinds: "tool" (the default: a command whose output is the answer) and "game"
# (a run of the engine, `nvforever --play`, driven by test aids, that writes its answer to
# `output_file`). A game run takes one of the machine's smoke slots
# (tools/smoke/smoke/slots.py), so it waits while the original game is captured and runs
# beside at most the slots' other nvforever games, as the smoke runner's do.
CANDIDATE_KINDS = ("tool", "game")
# Test aids the lab's own environment may hold are not passed on to a game run: only the
# scenario's `env` drives it (as the smoke runner's aid_free_environ).
AID_PREFIXES = ("NVF_PLAY_TEST_", "NVF_PLAY_DEBUG_", "NVF_PLAY_AIDS_")
# A game run starts muted, as the smoke runner's: the output device plays silence while the
# sound runs on as heard (engine/nvf-play/src/audio_out.rs); a scenario's `env` can set it
# to "0".
MUTE = "NVF_PLAY_TEST_MUTE"


def smoke_slot_gate(cfg: LabConfig):
    """A context manager holding one smoke slot for a game run, from the smoke runner's
    module beside the lab (`{lab_root}/../tools/smoke`); its lock paths are the smoke
    runner's (NVF_SMOKE_LOCKS, else this machine's two game locks)."""
    smoke_dir = (cfg.root / ".." / "tools" / "smoke").resolve()
    if str(smoke_dir) not in sys.path:
        sys.path.insert(0, str(smoke_dir))
    from smoke import slots  # noqa: PLC0415 - the smoke runner's package, beside the lab
    from smoke.runner import default_lock_paths  # noqa: PLC0415

    class Gate:
        def __enter__(self):
            paths = default_lock_paths(cfg.root.resolve().parent)
            self.pool = None
            if not paths:
                return self
            self.pool = slots.Slots(paths[-1], paths[:-1], want=1,
                                    say=lambda m: print(f"  [game slot] {m}", file=sys.stderr))
            self.slot = self.pool.acquire()
            return self

        def __exit__(self, *exc):
            if self.pool is not None:
                self.pool.release(self.slot)
                self.pool.finish()
            return False
    return Gate()


def _run_game(s: Scenario, cfg: LabConfig, gate) -> Any:
    """A "game" candidate: the engine run under a smoke slot with the scenario's test aids
    (`env`), its answer read from `output_file` (removed first, so a stale answer is never
    read), its log written beside it (`<output_file>.log`)."""
    argv = [substitute(a, cfg.vars) for a in s.candidate["argv"]]
    timeout = float(s.candidate.get("timeout_s", cfg.default_timeout_s))
    out_file = s.candidate.get("output_file")
    if not out_file:
        raise RuntimeError("a game candidate needs output_file")
    op = Path(substitute(out_file, cfg.vars))
    op.parent.mkdir(parents=True, exist_ok=True)
    op.unlink(missing_ok=True)
    log = op.with_name(op.name + ".log")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(AID_PREFIXES)}
    env.update({k: substitute(str(v), cfg.vars) for k, v in s.candidate.get("env", {}).items()})
    env.setdefault(MUTE, "1")
    cwd = s.candidate.get("cwd")
    cwd = substitute(cwd, cfg.vars) if cwd else str(op.parent)
    with gate(cfg), open(log, "w", encoding="utf-8", errors="replace") as f:
        try:
            p = subprocess.Popen(argv, stdout=f, stderr=subprocess.STDOUT, cwd=cwd, env=env)
        except FileNotFoundError as e:
            raise RuntimeError(f"candidate executable not found: {argv[0]} ({e})") from e
        try:
            code = p.wait(timeout=timeout)
        except subprocess.TimeoutExpired as e:
            p.kill()  # this run's own process, by its handle
            p.wait()
            raise RuntimeError(f"game candidate timed out after {timeout}s; log {log}") from e
    if code != 0:
        tail = log.read_text(encoding="utf-8", errors="replace").strip().splitlines()[-20:]
        raise RuntimeError(f"game candidate exited with code {code}; log {log}\n--- log tail ---\n" + "\n".join(tail))
    try:
        with op.open("r", encoding="utf-8") as f:
            return json.load(f)
    except (json.JSONDecodeError, UnicodeDecodeError, OSError) as e:
        raise RuntimeError(f"game candidate wrote no answer ({e}); log {log}") from e


def _run_candidate(s: Scenario, cfg: LabConfig, gate=smoke_slot_gate) -> Any:
    if s.candidate.get("kind", "tool") == "game":
        return _run_game(s, cfg, gate)
    argv = [substitute(a, cfg.vars) for a in s.candidate["argv"]]
    timeout = float(s.candidate.get("timeout_s", cfg.default_timeout_s))
    cwd = s.candidate.get("cwd")
    cwd = substitute(cwd, cfg.vars) if cwd else str(cfg.root)
    try:
        proc = subprocess.run(argv, capture_output=True, timeout=timeout, cwd=cwd)
    except FileNotFoundError as e:
        raise RuntimeError(f"candidate executable not found: {argv[0]} ({e})") from e
    except subprocess.TimeoutExpired as e:
        raise RuntimeError(f"candidate timed out after {timeout}s") from e
    if proc.returncode != 0:
        tail = proc.stderr.decode("utf-8", "replace").strip()[-2000:]
        last = tail.splitlines()[-1] if tail else "(no stderr)"
        raise RuntimeError(f"candidate exited with code {proc.returncode}: {last}\n--- stderr tail ---\n{tail}")
    out_file = s.candidate.get("output_file")
    try:
        if out_file:
            op = Path(substitute(out_file, cfg.vars))
            with op.open("r", encoding="utf-8") as f:
                return json.load(f)
        return json.loads(proc.stdout.decode("utf-8"))
    except (json.JSONDecodeError, UnicodeDecodeError, OSError) as e:
        head = proc.stdout[:300].decode("utf-8", "replace")
        raise RuntimeError(f"candidate output is not valid JSON: {e}; stdout head: {head!r}") from e


def run_scenario(s: Scenario, cfg: LabConfig) -> ScenarioResult:
    t0 = time.monotonic()

    def err(msg: str) -> ScenarioResult:
        return ScenarioResult(s.id, s.layer, "error", 0.0, s.holdout, s.tags,
                              time.monotonic() - t0, error=msg, description=s.description,
                              comparator=s.comparator.get("kind", ""))
    try:
        expected = _load_oracle(s, cfg)
    except Exception as e:  # noqa: BLE001 - every failure must become a result
        return err(f"oracle: {type(e).__name__}: {e}")
    try:
        actual = _run_candidate(s, cfg)
    except Exception as e:  # noqa: BLE001
        return err(f"candidate: {e}")
    try:
        cmp = COMPARATORS[s.comparator["kind"]]
        res = cmp(expected, actual, {**s.comparator, "_goldens_dir": str(cfg.goldens_dir)})
    except ComparatorError as e:
        return err(f"comparator: {e}")
    except Exception as e:  # noqa: BLE001
        return err(f"harness: {type(e).__name__}: {e}\n{traceback.format_exc(limit=5)}")
    fails = []
    for f in res.failures:
        fj = f.to_json()
        fj["id"] = failure_id(s.id, f.kind, f.path)
        fails.append(fj)
    status = "pass" if res.total_failures == 0 and res.score >= 1.0 - SCORE_EPS else "fail"
    return ScenarioResult(s.id, s.layer, status, max(0.0, min(1.0, res.score)), s.holdout, s.tags,
                          time.monotonic() - t0, fails, res.total_failures, res.stats,
                          description=s.description, comparator=s.comparator.get("kind", ""))


def run_all(scenarios: list[Scenario], cfg: LabConfig, progress=None) -> list[ScenarioResult]:
    out = []
    for s in scenarios:
        if progress:
            progress(s)
        out.append(run_scenario(s, cfg))
    return out


# --------------------------------------------------------------------------- baseline

def load_baseline(cfg: LabConfig) -> dict | None:
    if not cfg.baseline_path.exists():
        return None
    try:
        return json.loads(cfg.baseline_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        return None


def _baseline_ids(b: dict) -> set[str] | None:
    """The failure IDs a baseline entry holds, or None when it holds none: a baseline
    from before the row-level check, a holdout (its details are redacted from the run a
    baseline is made from), or a scenario whose failures were not all recorded."""
    ids = b.get("failures")
    return set(ids) if isinstance(ids, list) else None


def _all_recorded(r: ScenarioResult) -> bool:
    return len(r.failures) == r.total_failures


def find_regressions(results: list[ScenarioResult], baseline: dict | None) -> list[dict]:
    """Scenarios that got worse: a worse status, a lower score, or (where the baseline
    holds the scenario's failure IDs) a failure the baseline did not have, whatever the
    score did. A probe set in which one row was fixed and another broken keeps its score;
    the new failure is the regression (#8794)."""
    if not baseline:
        return []
    base = baseline.get("scenarios", {})
    regs = []
    for r in results:
        b = base.get(r.id)
        if b is None:
            continue
        worse_status = STATUS_RANK[r.status] > STATUS_RANK.get(b["status"], 2)
        worse_score = round(r.score, 6) < float(b["score"]) - REGRESSION_EPS
        known = None if r.holdout else _baseline_ids(b)
        # Every recorded failure the baseline lacks is new, also when the run recorded
        # only the first of many (the baseline holds all of the scenario's IDs).
        rows = known is not None and r.comparator in ROW_COMPARATORS
        new = [f for f in r.failures if f["id"] not in known] if rows else []
        if worse_status or worse_score or new:
            reg = {"id": r.id, "layer": r.layer, "holdout": r.holdout,
                   "baseline_status": b["status"], "baseline_score": b["score"],
                   "status": r.status, "score": round(r.score, 6)}
            if new:
                reg["new_failures"] = new
            regs.append(reg)
    return regs


def find_fixed(results: list[ScenarioResult], baseline: dict | None) -> list[dict]:
    """Per scenario, the baseline's failure IDs the run no longer has (newly passing rows).
    Only where both sides hold every failure of the scenario."""
    if not baseline:
        return []
    base = baseline.get("scenarios", {})
    out = []
    for r in results:
        b = base.get(r.id)
        known = _baseline_ids(b) if b is not None and not r.holdout else None
        if known is None or r.status == "error" or not _all_recorded(r):
            continue
        gone = sorted(known - {f["id"] for f in r.failures})
        if gone:
            out.append({"id": r.id, "layer": r.layer, "fixed": gone})
    return out


def row_level_off(results: list[ScenarioResult], baseline: dict | None) -> int:
    """How many visible row-comparator scenarios of the run the baseline knows but holds no
    failure IDs for: their regressions are judged by status and score alone. Other
    comparators never have IDs in a baseline (make_baseline), so they are not counted."""
    if not baseline:
        return 0
    base = baseline.get("scenarios", {})
    return sum(1 for r in results if not r.holdout and r.comparator in ROW_COMPARATORS
               and r.id in base and _baseline_ids(base[r.id]) is None)


def repo_commit(root: Path) -> dict | None:
    """The commit of the checkout the lab stands in and whether tracked files differ from
    it: what the run judged, as far as the lab can tell (the candidates are built by
    hand). None outside a git checkout or without git."""
    def git(*args: str) -> str | None:
        try:
            p = subprocess.run(["git", "-C", str(root), *args], capture_output=True, timeout=30)
        except (OSError, subprocess.TimeoutExpired):
            return None
        return p.stdout.decode("utf-8", "replace").strip() if p.returncode == 0 else None
    sha = git("rev-parse", "HEAD")
    if not sha:
        return None
    status = git("status", "--porcelain", "--untracked-files=no")
    return {"commit": sha, "dirty": bool(status)}


def commits_since(root: Path, old: str, new: str, most: int = 30) -> list[str] | None:
    """`<short sha> <subject>` of the first-parent commits after `old` up to `new`, newest
    first, at most `most`; None when git cannot say (a commit not in this checkout)."""
    try:
        p = subprocess.run(["git", "-C", str(root), "log", "--first-parent", "--format=%h %s", f"-{most}", f"{old}..{new}"],
                           capture_output=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if p.returncode != 0:
        return None
    return [ln for ln in p.stdout.decode("utf-8", "replace").splitlines() if ln.strip()]


def make_baseline(latest: dict) -> dict:
    """The baseline from a run report. A scenario's failure IDs are kept when its
    failures are independent rows (ROW_COMPARATORS), it ran (not an error) and the run
    recorded every one of them (not a redacted holdout, not more than the recording
    cap), so a later run can tell a new failure from an old one."""
    scenarios = {}
    for s in latest.get("results", []):
        e = {"status": s["status"], "score": s["score"]}
        fails = s.get("failures")
        rows = s.get("comparator") in ROW_COMPARATORS and s["status"] != "error"
        if rows and not s.get("redacted") and isinstance(fails, list) and len(fails) == s.get("total_failures", 0):
            e["failures"] = sorted(f["id"] for f in fails)
        scenarios[s["id"]] = e
    out = {"created_from_run": latest.get("started_at"), "scenarios": scenarios}
    if latest.get("commit"):
        out["commit"] = latest["commit"]
    return out
