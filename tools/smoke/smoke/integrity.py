"""Checks that a text merge did not quietly damage a scenario file.

When every scenario was a block of one file (tools/smoke/scenarios.toml, until #7965),
git's line merge of it dropped the `]` and `[[scenario]]` between two scenarios, spliced one
scenario's expectations into another's, and doubled blocks (2026-10-16 to -18). With one
file per scenario (tools/smoke/scenarios/) two branches meet in a file only when both
change that scenario, and loading the folder already finds a file holding anything but one
scenario named as the file is, and two files of one name. What a line merge of one file can
still do and leave it parsing is caught here:

- `problems(text)`: rules every healthy file keeps. A tool scenario expects JSON (fnvtool
  prints JSON), a game scenario expects log lines; no run of expectation lines appears twice
  (a splice copies lines); every `[[scenario]]` header starts a table with its own `name`.
- `folder_problems(folder)`: `problems` for each file of the folder, and the old single
  file, which must be gone (`python tools/smoke migrate` moves a branch's into the folder).

Every smoke command runs both, `python tools/smoke verify` only them (CI's `tools` job).
"""
from __future__ import annotations

import re
from pathlib import Path

from .migrate import OLD_FILE
from .scenarios import GAME, TOOL, load_text, scenario_files

# Expectation lines in a row that must not appear twice: two tables (`{ re = …, label = … }`
# lines are long and particular), four of any kind (short text lines repeat in sequences).
RUNS = ((2, re.compile(r"^\s*\{")), (4, re.compile(r"""^\s*[{"']""")))
_TABLE = re.compile(r"^\[\[?[A-Za-z]")  # a table header


def problems(text: str, base: Path | None = None) -> list[str]:
    """What is wrong with a scenario file that parses (a parse error raises)."""
    suite = load_text(text, base)
    out = []
    for s in suite.scenarios:
        json_kinds = {e.json_path is not None for e in s.all_expectations() if not (s.kind == GAME and e.label == s.ends)}
        if s.kind == TOOL and False in json_kinds:
            out.append(f"{s.name}: a tool scenario holds log-line expectations (spliced in from a game scenario?)")
        if s.kind == GAME and True in json_kinds:
            out.append(f"{s.name}: a game scenario holds json expectations (spliced in from a tool scenario?)")
    lines = text.splitlines()
    for n, entry in RUNS:
        seen: dict[tuple[str, ...], int] = {}
        for i in range(len(lines) - n + 1):
            run = tuple(x.strip() for x in lines[i:i + n])
            if not all(entry.match(x) for x in lines[i:i + n]):
                continue
            if run in seen:
                out.append(f"lines {seen[run]}-{seen[run] + n - 1} appear again at {i + 1}-{i + n} "
                           f"(a block doubled by a merge?): {run[0][:80]}")
            else:
                seen[run] = i + 1
    tables = [i for i, x in enumerate(lines) if _TABLE.match(x)]
    headers = [i for i in tables if lines[i].strip() == "[[scenario]]"]
    if len(headers) != len(suite.scenarios):
        out.append(f"{len(headers)} [[scenario]] headers for {len(suite.scenarios)} scenarios")
    for h in headers:
        end = next((i for i in tables if i > h), len(lines))
        names = [x for x in lines[h + 1:end] if x.startswith("name = ")]
        if len(names) != 1:
            out.append(f"the [[scenario]] at line {h + 1} has {len(names)} `name =` lines before the next header")
    return out


def old_file_problem(folder: Path) -> str | None:
    """Why the old single scenario file beside the folder stops the runner, if it is there."""
    old = Path(folder).parent / OLD_FILE
    if not old.exists():
        return None
    return (f"{old} is the old single scenario file: every scenario is now a file of its own in "
            f"{Path(folder).name}/ (#7965). Run `python tools/smoke migrate` to move its scenarios there "
            "and delete it (tools/smoke/scenarios/README.md)")


def folder_problems(folder: Path) -> list[str]:
    """`problems` of each scenario file in the folder (`base` its parent, where `expect_file`
    paths start), each finding led by the file's name; and the old single file's presence."""
    folder = Path(folder)
    out = [p for p in [old_file_problem(folder)] if p]
    for _, _, path in scenario_files(folder):
        out += [f"{path.name}: {f}" for f in problems(path.read_text(encoding="utf-8"), folder.parent)]
    return out
