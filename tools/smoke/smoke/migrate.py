"""`python tools/smoke migrate`: the old single scenario file into the folder (#7965).

Until 2026-12-13 every smoke scenario was a `[[scenario]]` block of one file,
tools/smoke/scenarios.toml; now each is a file of its own in tools/smoke/scenarios/
(scenarios/README.md). A branch made before the split that added or changed scenarios in
the old file meets a modify/delete conflict when it merges main; kept as the branch has it,
the old file stops every smoke command until this moves its scenarios into the folder:

- the blocks are cut as the split cut them (`blocks`): each `[[scenario]]` with the
  comment lines right above it, up to the next table's;
- a scenario already in the folder with the same content (TOML values, comments aside), or
  as the old file had it where the branch forked from main (`--base`, default the merge base,
  `default_base`): skipped, the branch did not change it; one main has removed since: skipped;
- one the branch added: a new file, numbered after every file there (`next_number`), in
  the old file's order;
- one the branch changed (it differs from the old file at the fork) that main has not changed
  since (the folder's equals the fork's): the branch's block replaces its file's text;
- one both changed: nothing is written and the scenario is named, to carry the branch's change
  into its file by hand (then delete its block from the old file and run this again);
- the masters, untimed, timed and check tables: values the branch added that
  tools/smoke/suite.toml lacks are listed, to add there by hand.

Then the old file is deleted (`git add -A tools/smoke` takes both).
"""
from __future__ import annotations

import re
import subprocess
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from .expect import ScenarioError

OLD_FILE = "scenarios.toml"  # beside the folder, tools/smoke/scenarios.toml
OLD_PATH = "tools/smoke/scenarios.toml"  # in the repository, for git
STEP = 10  # numbers of new files: the highest there plus this, then on by this
WIDTH = 5  # digits of a number written here (any number of digits loads)
_TABLE = re.compile(r"^\[\[?[A-Za-z]")  # a top-level table header


def is_header(line: str) -> bool:
    return bool(_TABLE.match(line))


def _is_scenario_header(line: str) -> bool:
    return line.rstrip() == "[[scenario]]"


def _filler(line: str) -> bool:
    s = line.strip()
    return not s or s.startswith("#")


def segments(text: str) -> list[tuple[str, str]]:
    """The file cut at its table headers: (header line, text) in order, each with the comment
    lines right above its header (blank lines between them kept, leading and trailing blank
    lines dropped). What comes before the first one's comments is ("", preamble)."""
    lines = text.splitlines(keepends=True)
    heads = [i for i, x in enumerate(lines) if is_header(x)]
    starts = []
    for h in heads:
        s = h
        while s > 0 and _filler(lines[s - 1]) and (not starts or s - 1 > starts[-1][1]):
            s -= 1
        while s < h and not lines[s].strip():
            s += 1
        starts.append((s, h))
    out = []
    first = starts[0][0] if starts else len(lines)
    if first:
        out.append(("", _tidy(lines[:first])))
    for k, (s, h) in enumerate(starts):
        end = starts[k + 1][0] if k + 1 < len(starts) else len(lines)
        out.append((lines[h].rstrip(), _tidy(lines[s:end])))
    return out


def _tidy(lines: list[str]) -> str:
    lines = list(lines)
    while lines and not lines[-1].strip():
        lines.pop()
    while lines and not lines[0].strip():
        lines.pop(0)
    text = "".join(lines)
    return text if not text or text.endswith("\n") else text + "\n"


@dataclass
class Block:
    name: str
    text: str  # the file's text: the comments above the block, then the block, ending in "\n"
    values: dict  # its parsed table


def blocks(text: str) -> list[Block]:
    """The `[[scenario]]` blocks of an old scenario file, in order."""
    out = []
    for head, seg in segments(text):
        if not _is_scenario_header(head):
            continue
        try:
            got = tomllib.loads(seg).get("scenario", [])
        except tomllib.TOMLDecodeError as e:
            raise ScenarioError(f"a [[scenario]] block does not parse on its own ({e}): {seg[:200]!r}") from e
        if len(got) != 1 or not isinstance(got[0].get("name"), str):
            raise ScenarioError(f"a [[scenario]] block without one name: {seg[:200]!r}")
        out.append(Block(got[0]["name"], seg, got[0]))
    return out


def top_tables(text: str) -> dict:
    """The old file's values other than its scenarios (masters, untimed, timed, check)."""
    data = tomllib.loads(text)
    data.pop("scenario", None)
    return data


def file_name(number: int, name: str) -> str:
    return f"{number:0{WIDTH}d}-{name}.toml"


def next_number(numbers) -> int:
    """The number of a scenario added after every other: the highest plus STEP, rounded down to
    a multiple of STEP."""
    top = max(numbers, default=0)
    return (top // STEP + 1) * STEP


@dataclass
class Plan:
    add: list[Block] = field(default_factory=list)
    update: list[Block] = field(default_factory=list)  # changed on this branch only: into its file
    skipped: list[str] = field(default_factory=list)  # one line each: name and why
    clashes: list[str] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)  # top-level values to carry by hand


def plan_moves(old: str, folder: dict[str, dict], suite: dict, base: str | None) -> Plan:
    """What moving `old` into the folder takes. `folder`: the folder's scenarios by name (their
    parsed tables); `suite`: suite.toml's values; `base`: main's last old file (None: unknown)."""
    p = Plan()
    mine = blocks(old)
    names = [b.name for b in mine]
    dup = sorted({n for n in names if names.count(n) > 1})
    if dup:
        p.clashes.append(f"the old file names these scenarios twice: {', '.join(dup)}")
        return p
    theirs = {b.name: b.values for b in blocks(base)} if base is not None else None
    for b in mine:
        here = folder.get(b.name)
        was = theirs.get(b.name) if theirs is not None else None
        if here is not None:
            if here == b.values:
                p.skipped.append(f"{b.name}: already in the folder")
            elif was == b.values:
                p.skipped.append(f"{b.name}: as main had it; changed on main since (the folder's kept)")
            elif was is not None and was == here:
                p.update.append(b)  # main left it as it was at the fork; the change is the branch's
            else:
                p.clashes.append(f"{b.name}: changed on this branch and on main since" if theirs is not None
                                 else f"{b.name}: the old file's differs from the folder's (no base to tell whose)")
        elif was is not None:
            if was == b.values:
                p.skipped.append(f"{b.name}: removed on main since")
            else:
                p.clashes.append(f"{b.name}: removed on main, but changed on this branch")
        else:
            p.add.append(b)
    p.notes = _top_notes(top_tables(old), suite, top_tables(base) if base is not None else None)
    return p


def _top_notes(old: dict, suite: dict, base: dict | None) -> list[str]:
    """Values of the old file's other tables that suite.toml lacks and main's last old file
    lacked too (the branch added them)."""
    out = []

    def missing(key, items, have, had):
        for x in items:
            if x not in have and (had is None or x not in had):
                out.append(f"{key}: {x!r}")

    for key in ("masters", "untimed"):
        missing(key, old.get(key, []), suite.get(key, []), None if base is None else base.get(key, []))
    timed = old.get("timed", {})
    have = suite.get("timed", {})
    had = None if base is None else base.get("timed", {})
    for k, v in timed.items():
        if have.get(k) != v and (had is None or had.get(k) != v):
            out.append(f"timed.{k}: {v!r}")
    missing("check", old.get("check", []), suite.get("check", []), None if base is None else base.get("check", []))
    return out


def git(repo: Path, *args: str) -> str | None:
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, encoding="utf-8")
    return r.stdout if r.returncode == 0 else None


def default_base(repo: Path) -> str:
    """Where the branch forked from main (#7992): the merge base of HEAD and MERGE_HEAD during a
    merge, of the merge commit's two parents when the merge is already committed, else of HEAD
    and origin/main. The old file there is the copy the branch started from, so a scenario main
    changed after the fork is not taken for one the branch changed. Without a merge base:
    MERGE_HEAD during a merge, else origin/main (main's last old file)."""

    def merge_base(a: str, b: str) -> str | None:
        got = (git(repo, "merge-base", a, b) or "").strip()
        return got or None

    if git(repo, "rev-parse", "-q", "--verify", "MERGE_HEAD") is not None:
        return merge_base("HEAD", "MERGE_HEAD") or "MERGE_HEAD"
    if git(repo, "rev-parse", "-q", "--verify", "HEAD^2") is not None:
        got = merge_base("HEAD^1", "HEAD^2")
        if got:
            return got
    return merge_base("HEAD", "origin/main") or "origin/main"


def base_text(repo: Path, rev: str) -> str | None:
    """The old file as `rev` last had it: at `rev` if it still holds it, else before the commit
    that deleted it. None when git knows neither."""
    here = git(repo, "show", f"{rev}:{OLD_PATH}")
    if here is not None:
        return here
    gone = (git(repo, "log", "-1", "--format=%H", rev, "--", OLD_PATH) or "").strip()
    return git(repo, "show", f"{gone}^:{OLD_PATH}") if gone else None
