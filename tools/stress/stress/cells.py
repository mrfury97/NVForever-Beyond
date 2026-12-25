"""cells: every cell of the masters loads without crashing (docs/design/stress-tests.md §3).

The cells come from fnvtool (`world list`, then `world cells` for each worldspace and
for the interiors) over the same ten masters in the same order as the engine's own
load order, so the FormIDs agree; the engine checks each exterior against its own grid
and skips one that does not fit (the log says so). Visits go in batches, one launch
each, through the `NVF_PLAY_TEST_CELLS` aid (nvf-play stress.rs): a crash or hang ends
its batch, and the next batch starts after the cell it was on.
"""
from __future__ import annotations

import json
import re
import subprocess
from dataclasses import dataclass
from pathlib import Path

from . import lib

START = re.compile(r"stress cell: (\d+)/(\d+) start (.*)$")
LOADED = re.compile(r"stress cell: (\d+)/(\d+) loaded in ([\d.]+) s (.*)$")
SKIPPED = re.compile(r"stress cell: (\d+)/(\d+) skipped: (.*)$")
PROGRESS = re.compile(r"stress cell")
# What went wrong in a cell, from the engine's own warnings (nvf-assets guard.rs `failed`,
# nvf-play script.rs): a model or texture file missing or broken, a script stopped.
PROBLEMS = {
    "model": re.compile(r"model not loaded: (.*)$"),
    "texture": re.compile(r"texture not loaded: (.*)$"),
    "script": re.compile(r"script error in (.*?)(?: \(and \d+ more since\))?$"),
}


@dataclass(frozen=True)
class Cell:
    kind: str  # interior | exterior
    cell: str  # FormID, 8 hex digits
    label: str
    world: str = ""
    x: int = 0
    y: int = 0

    def line(self) -> str:
        if self.kind == "interior":
            return f"interior {self.cell} {self.label}".rstrip()
        return f"exterior {self.world} {self.x} {self.y} {self.cell} {self.label}".rstrip()

    def name(self) -> str:
        if self.kind == "interior":
            return f"{self.label or self.cell} ({self.cell})"
        return f"{self.label or ''} {self.world}:{self.x},{self.y} ({self.cell})".strip()


def fid(s) -> str:
    return f"{int(str(s), 16):08X}"


def cells_from_json(world_list: dict, per_world: dict[str, dict], interiors: dict) -> list[Cell]:
    """Cells from fnvtool's fnv.world.list/1 and fnv.world.cells/1 documents: the interiors,
    then each worldspace's grid cells (its persistent cell has no grid and is left out)."""
    out = [Cell("interior", fid(c["formid"]), c.get("edid") or "") for c in interiors.get("cells", [])]
    for w in world_list.get("worldspaces", []):
        doc = per_world.get(w["formid"])
        if not doc:
            continue
        wname = w.get("edid") or ""
        for c in doc.get("cells", []):
            g = c.get("grid")
            if not g:
                continue
            out.append(Cell("exterior", fid(c["formid"]), c.get("edid") or wname, fid(w["formid"]), int(g[0]), int(g[1])))
    return out


def choose(cells: list[Cell], kinds: str = "all", stride: int = 1, worlds: list[str] | None = None,
           limit: int | None = None) -> list[Cell]:
    """The cells to visit: by kind, exteriors on every `stride`-th grid line both ways, only
    the named worldspaces (Editor IDs or FormIDs), at most `limit`."""
    want = {w.lower() for w in worlds or []}
    out = []
    for c in cells:
        if kinds != "all" and c.kind != kinds:
            continue
        if c.kind == "exterior":
            if stride > 1 and (c.x % stride or c.y % stride):
                continue
            if want and c.world.lower() not in want and c.label.lower() not in want:
                continue
        out.append(c)
    return out[:limit] if limit else out


def batches(cells: list[Cell], size: int) -> list[list[Cell]]:
    return [cells[i:i + size] for i in range(0, len(cells), size)]


def read_batch(lines: list[str]) -> dict:
    """What one launch's log says: loaded cells (1-based index -> seconds), skipped ones,
    and the last cell started (the one a crash or hang was on)."""
    loaded, skipped, last = {}, {}, None
    for ln in lines:
        if m := LOADED.search(ln):
            loaded[int(m.group(1))] = float(m.group(3))
        elif m := SKIPPED.search(ln):
            skipped[int(m.group(1))] = m.group(3)
        elif m := START.search(ln):
            last = int(m.group(1))
    return {"loaded": loaded, "skipped": skipped, "last_started": last}


def read_problems(lines: list[str]) -> dict[int, dict[str, list[str]]]:
    """The missing or broken files and script errors logged while each cell (1-based
    index) was the one visited: from its start line to the next cell's."""
    out: dict[int, dict[str, list[str]]] = {}
    at = None
    for ln in lines:
        if m := START.search(ln):
            at = int(m.group(1))
            continue
        if at is None:
            continue
        for kind, rx in PROBLEMS.items():
            if m := rx.search(ln):
                out.setdefault(at, {}).setdefault(kind, []).append(m.group(1).strip())
                break
    return out


def problem_key(kind: str, text: str) -> str:
    """What problems are grouped by: a file's path (before its error), a script's unit."""
    if kind in ("model", "texture"):
        return text.split(": ", 1)[0]
    return text.split(": ", 1)[0] + ": " + re.sub(r"\d+", "#", text.split(": ", 1)[1]) if ": " in text else text


def enumerate_cells(ctx: lib.Ctx) -> list[Cell]:
    def tool(*args) -> dict:
        cmd = [str(ctx.fnvtool), "world", *args[:1], str(ctx.data), *ctx.masters, "--schema", "schemas/fnv", *args[1:]]
        r = subprocess.run(cmd, capture_output=True, text=True, cwd=ctx.repo, check=True)
        return json.loads(r.stdout)

    wl = tool("list")
    per = {w["formid"]: tool("cells", "--world", w["formid"]) for w in wl["worldspaces"]}
    return cells_from_json(wl, per, tool("cells"))


STATE = "state.json"


def save_state(out: Path, rows: list[dict], crashes: list[tuple[str, lib.Crash]], launches: int,
               start_failures: list[dict] | None = None) -> None:
    """The run so far (written after every batch): what `--resume` goes on from."""
    doc = {"rows": rows, "launches": launches, "start_failures": start_failures or [],
           "crashes": [{"where": w, "message": c.message, "location": c.location, "frames": c.frames, "path": c.path} for w, c in crashes]}
    tmp = out / (STATE + ".tmp")
    tmp.write_text(json.dumps(doc), encoding="utf-8")
    tmp.replace(out / STATE)


def load_state(out: Path) -> tuple[list[dict], list[tuple[str, lib.Crash]], int, list[dict]]:
    p = out / STATE
    if not p.exists():
        return [], [], 0, []
    doc = json.loads(p.read_text(encoding="utf-8"))
    crashes = [(c["where"], lib.Crash(c["message"], c["location"], c["frames"], "", c.get("path", ""))) for c in doc["crashes"]]
    return doc["rows"], crashes, doc["launches"], doc.get("start_failures", [])


# Launches in a row that end before their first cell (the game does not start: an exe
# being rebuilt, 0xC0000142 "DLL init failed", 2026-10-18) after which a sweep stops.
ABORT_AFTER = 3


def run(ctx: lib.Ctx, cells: list[Cell], batch: int, dwell: float, hang: float, start_args: list[str],
        on_batch=None, abort_after: int = ABORT_AFTER) -> dict:
    """Visit `cells` in batches. A run folder that holds a saved state (an earlier run of
    the same sweep, `--resume`) goes on from it: cells it has a row for are not visited
    again, and its rows and crashes stay in the results. After every batch the state is
    saved and `on_batch(results)` is called (the CLI rewrites results.json and report.md).

    A launch that ends before its first cell is the game failing to start, not a cell's
    fault: no cell gets a row from it, and the batch is tried again. After `abort_after`
    such launches in a row the sweep stops with status "aborted": its state is saved,
    the cells left stay not reached, and `--resume` goes on with them."""
    rows, crashes, n_launch, start_failures = load_state(ctx.out)
    failed_starts = 0
    seen_names = {r["cell"] for r in rows}
    todo = [c for c in cells if c.name() not in seen_names]
    if rows:
        ctx.say(f"cells: resuming: {len(rows)} cells done in {n_launch} launches, {len(todo)} to go")
    while todo:
        n_launch += 1
        part = todo[:batch]
        name = f"batch-{n_launch:03d}"
        listing = ctx.out / f"{name}.cells.txt"
        listing.write_text("# tools/stress cells\n" + "".join(c.line() + "\n" for c in part), encoding="utf-8")
        launch = lib.Launch(name, start_args, {"NVF_PLAY_TEST_CELLS": f"{listing};{dwell:g}"},
                            run_seconds=len(part) * (dwell + 40) + 120, progress=PROGRESS, hang_seconds=hang)
        ctx.say(f"cells: {name}: {len(part)} cells ({part[0].name()} ...)")
        r = lib.run(ctx, launch)
        seen = read_batch(r.lines)
        problems = read_problems(r.lines)
        for i, c in enumerate(part, 1):
            if i in seen["loaded"]:
                row = {"cell": c.name(), "status": "ok", "seconds": seen["loaded"][i], "batch": name}
                if i in problems:
                    row["problems"] = problems[i]
                rows.append(row)
            elif i in seen["skipped"]:
                rows.append({"cell": c.name(), "status": "skipped", "why": seen["skipped"][i], "batch": name})
        stop = seen["last_started"]
        if r.status != "ok" and stop is not None:
            # On the cell it last went to: loading it, or in it (a crash while it was in,
            # after its load line, is still that cell's).
            c = part[stop - 1]
            rows[:] = [x for x in rows if not (x["batch"] == name and x["cell"] == c.name())]
            row = {"cell": c.name(), "status": "crashed" if r.status == "crashed" else "hung", "batch": name,
                   "log": str(r.log), "tail": r.tail(15)}
            if stop in seen["loaded"]:
                row["loaded_in"] = seen["loaded"][stop]
            if r.stacks:
                row["stacks"] = str(r.stacks)
            rows.append(row)
            for cr in r.crashes or [lib.Crash(f"no panic report ({r.status}, exit {r.exit})", "", [], "")]:
                crashes.append((c.name(), cr))
            todo = todo[stop:]
        elif r.status != "ok":
            # Ended before its first cell: the game did not start. No cell's fault: the
            # same cells again, unless it keeps happening.
            failed_starts += 1
            start_failures.append({"batch": name, "status": r.status, "exit": r.exit, "log": str(r.log), "tail": r.tail(10)})
            ctx.say(f"cells: {name} ended before its first cell ({r.status}, exit {r.exit}); {failed_starts} in a row")
            save_state(ctx.out, rows, crashes, n_launch, start_failures)
            if failed_starts >= abort_after:
                why = (f"{failed_starts} launches in a row ended before their first cell (last: {r.status}, exit {r.exit}): "
                       "the game does not start; fix that and go on with --resume")
                ctx.say(f"cells: aborted: {why}")
                res = summarize(rows, crashes, n_launch, start_failures, remaining=len(todo), aborted=why)
                if on_batch:
                    on_batch(res)
                return res
            continue
        else:
            todo = todo[len(part):]
            missing = [c for i, c in enumerate(part, 1) if i not in seen["loaded"] and i not in seen["skipped"]]
            for c in missing:
                rows.append({"cell": c.name(), "status": "not reached", "batch": name})
        failed_starts = 0
        save_state(ctx.out, rows, crashes, n_launch, start_failures)
        if on_batch:
            on_batch(summarize(rows, crashes, n_launch, start_failures))
    return summarize(rows, crashes, n_launch, start_failures)


def summarize(rows: list[dict], crashes: list[tuple[str, lib.Crash]], launches: int,
              start_failures: list[dict] | None = None, remaining: int = 0, aborted: str = "") -> dict:
    """`remaining`: cells not visited yet (an aborted sweep's), counted as not reached."""
    by = lambda s: [r for r in rows if r["status"] == s]  # noqa: E731
    ok = by("ok")
    return {
        "test": "cells",
        "status": "aborted" if aborted else "done",
        "abort_reason": aborted,
        "total": len(rows) + remaining,
        "ok": len(ok),
        "crashed": len(by("crashed")),
        "hung": len(by("hung")),
        "skipped": len(by("skipped")),
        "not_reached": len(by("not reached")) + remaining,
        "remaining": remaining,
        "launches": launches,
        "start_failures": start_failures or [],
        "slowest": sorted(ok, key=lambda r: -r["seconds"])[:20],
        "mean_load_seconds": round(sum(r["seconds"] for r in ok) / len(ok), 3) if ok else None,
        "crash_groups": lib.group_crashes(crashes),
        "problems": problem_summary(rows),
        "cells": rows,
    }


def problem_summary(rows: list[dict]) -> dict:
    """Per kind (model, texture, script): the cells with any, and the problems grouped
    (a file, a script and its error) with how many cells met each and a few of them."""
    out = {}
    for kind in PROBLEMS:
        groups: dict[str, list[str]] = {}
        cells_with = 0
        for r in rows:
            got = r.get("problems", {}).get(kind, [])
            cells_with += bool(got)
            for k in sorted({problem_key(kind, t) for t in got}):
                groups.setdefault(k, []).append(r["cell"])
        top = sorted(groups.items(), key=lambda g: (-len(g[1]), g[0]))
        out[kind] = {"cells": cells_with, "distinct": len(groups),
                     "top": [{"what": k, "cells": len(v), "e.g.": v[:3]} for k, v in top[:20]]}
    return out


def report(res: dict) -> list[str]:
    out = ["# Stress test: cells", ""]
    if res.get("status") == "aborted":
        out += [f"**ABORTED**: {res['abort_reason']}. {res['remaining']} cells left (not reached).", ""]
    out += [f"{res['total']} cells: {res['ok']} OK, {res['crashed']} crashed, {res['hung']} hung, "
            f"{res['skipped']} skipped, {res['not_reached']} not reached, in {res['launches']} launches; "
            f"mean load {res['mean_load_seconds']} s", ""]
    if res.get("start_failures"):
        out += [f"{len(res['start_failures'])} launches ended before their first cell (the game did not start; "
                "no cell counted): " + ", ".join(f"{f['batch']} ({f['status']}, exit {f['exit']})" for f in res["start_failures"][-5:]), ""]
    if res["crash_groups"]:
        out += ["## Crash groups", ""]
        for i, g in enumerate(res["crash_groups"], 1):
            out += [f"{i}. **{g['message'] or '(no message)'}** at `{g['location']}`: {len(g['where'])} cell(s)",
                    *(f"   - `{f}`" for f in g["frames"]),
                    "   - cells: " + ", ".join(g["where"][:20]) + (" ..." if len(g["where"]) > 20 else ""), ""]
    pr = res.get("problems") or {}
    if any(v["cells"] for v in pr.values()):
        out += ["## Missing files and script errors", "",
                ", ".join(f"{k}: {v['distinct']} in {v['cells']} cells" for k, v in pr.items()), ""]
        for k, v in pr.items():
            for g in v["top"][:10]:
                out.append(f"- {k} `{g['what']}`: {g['cells']} cell(s), e.g. {', '.join(g['e.g.'])}")
        out.append("")
    out += ["## Slowest loads", "", "| cell | seconds |", "|---|---|"]
    out += [f"| {r['cell']} | {r['seconds']:.2f} |" for r in res["slowest"]]
    bad = [r for r in res["cells"] if r["status"] in ("crashed", "hung", "failed")]
    if bad:
        out += ["", "## Crashed or hung cells", ""]
        for r in bad:
            out += [f"- {r['cell']}: {r['status']} ({r['batch']}, log {r.get('log', '')})"]
    return out
