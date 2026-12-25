"""What a game run's scripts asked for and did not get, held against a checked-in ceiling
(#7896).

nvforever prints, at exit, one line `scripts: at exit: … {"schema": "nvf.script-misses/1",
…}` (crates/fnv-game/src/script_misses.rs): the calls of functions that are not built, by
name, and the units that fell back to their extender bytes after a compile error. Neither
stops a run, so a smoke run passed while a mod's script quietly did nothing.

The runner reads that line from every game launch's log, prints it under the launch's
verdict lines ("script misses: …") and, when `expected/script-misses.toml` has a ceiling
for the launch (by its log's name: the scenario's, or the shared `launch`'s), fails the
launch's first scenario on a rise:

    [launch."new-game"]
    not_built_functions = 3        # distinct names: at most this many
    fell_back_units = 0            # at most this many
    functions = ["Foo", "Bar", "Baz"]   # optional: any other name is a rise
    not_built_calls = 120          # optional: calls depend on how long the run went

A drop passes and says the ceiling can come down. A launch without a ceiling is not
judged; its line says so, with the numbers to write in. A launch whose log has no such line
(a build from before #7896, a run that never got its scripts going) is not judged either
[design].
"""
from __future__ import annotations

import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from .expect import Outcome, json_docs

SCHEMA = "nvf.script-misses/1"
FILE = "expected/script-misses.toml"  # from tools/smoke/
LIMITS = ("not_built_functions", "fell_back_units", "not_built_calls")


@dataclass
class Ceiling:
    limits: dict[str, int] = field(default_factory=dict)
    functions: list[str] | None = None


def found(lines: list[str]) -> dict | None:
    """The run's summary: the last such JSON document in the log, else `None`."""
    docs = [d for d in json_docs(lines) if isinstance(d, dict) and d.get("schema") == SCHEMA]
    return docs[-1] if docs else None


def load(path: Path) -> dict[str, Ceiling]:
    """The ceilings by launch name; none when the file is absent."""
    if not path.exists():
        return {}
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    extra = set(data) - {"launch"}
    if extra:
        raise ValueError(f"{path}: unknown tables {sorted(extra)} (only [launch.\"<name>\"])")
    launches = data.get("launch", {})
    if not isinstance(launches, dict):
        raise ValueError(f"{path}: launch must be tables ([launch.\"<name>\"])")
    out: dict[str, Ceiling] = {}
    for name, t in launches.items():
        if not isinstance(t, dict):
            raise ValueError(f"{path}: launch {name!r}: expected a table")
        bad = set(t) - set(LIMITS) - {"functions"}
        if bad:
            raise ValueError(f"{path}: launch {name!r}: unknown keys {sorted(bad)}")
        c = Ceiling()
        for k in LIMITS:
            if k in t:
                if isinstance(t[k], bool) or not isinstance(t[k], int) or t[k] < 0:
                    raise ValueError(f"{path}: launch {name!r}: {k} must be a whole number")
                c.limits[k] = t[k]
        if "functions" in t:
            if not isinstance(t["functions"], list) or not all(isinstance(f, str) for f in t["functions"]):
                raise ValueError(f"{path}: launch {name!r}: functions must be a list of names")
            c.functions = list(t["functions"])
        out[name] = c
    return out


def line(m: dict) -> str:
    """The summary in words, for the runner's output."""
    names = list((m.get("not_built") or {}).items())
    shown = ", ".join(f"{n} ×{c}" for n, c in names[:8]) + (" …" if len(names) > 8 else "")
    return (f"script misses: {m.get('not_built_calls', 0)} calls of {m.get('not_built_functions', 0)} functions not built"
            + (f" ({shown})" if shown else "") + f", {m.get('fell_back_units', 0)} units fell back after a compile error")


def compare(m: dict, c: Ceiling) -> tuple[list[Outcome], list[str]]:
    """The rises (failures) and the drops (notes) of a run against its ceiling."""
    rises: list[Outcome] = []
    drops: list[str] = []
    for k, limit in c.limits.items():
        got = m.get(k, 0)
        if got > limit:
            rises.append(Outcome(False, None, "misses", f"{k} at most {limit}", f"got {got}"))
        elif got < limit:
            drops.append(f"{k} {got}, below its ceiling {limit}: lower it in {FILE}")
    if c.functions is not None:
        allowed = {f.lower() for f in c.functions}
        names = list((m.get("not_built") or {}).keys())
        new = [n for n in names if n.lower() not in allowed]
        if new:
            rises.append(Outcome(False, None, "misses", "not built: only the listed functions", "new: " + ", ".join(new)))
        # The JSON names at most 100 functions: a name is gone only when the list is whole.
        if len(names) == m.get("not_built_functions", len(names)):
            seen = {n.lower() for n in names}
            gone = [f for f in c.functions if f.lower() not in seen]
            if gone:
                drops.append(f"no longer called unbuilt: {', '.join(gone)}: drop them from {FILE}")
    return rises, drops


def judge(name: str, lines: list[str], ceilings: dict[str, Ceiling]) -> tuple[list[Outcome], list[str]]:
    """What the launch `name`'s log says against its ceiling: (failures, lines to print)."""
    m = found(lines)
    if m is None:
        return [], []
    said = [line(m)]
    c = ceilings.get(name)
    if c is None:
        said.append(f"no ceiling for {name!r} in {FILE}: not judged (write the numbers above to judge it)")
        return [], said
    rises, drops = compare(m, c)
    return rises, said + drops
