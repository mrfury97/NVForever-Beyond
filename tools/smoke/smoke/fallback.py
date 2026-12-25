"""Selection beyond the scenarios' `paths` (#7893): tools/smoke/fallback.toml.

`choose.by_changes` matches the changed files against each scenario's `paths` globs; a
source file no scenario names selected nothing (a third of them on 2026-12-13). This
module reads the fallback file beside the scenarios (tools/smoke/fallback.toml, beside
both scenarios.toml and the one-file-per-scenario folder of #7965) and adds:

- `[[rule]]` `name`, `paths` (globs), `areas` and/or `scenarios`, `why`, `always`: a
  change to a matching file selects every scenario of those areas and the named ones.
  With `always = true` it does so whatever else the file selects (a compiler or VM change
  selects every extender scenario); without, only for a file no scenario's `paths` match.
- `[[crate]]` `dir`, `baseline` (scenario names) or `none` (why no smoke test applies): a
  changed build input of the crate (its `.rs`, shader and `Cargo.toml` files, not its
  tests) that no scenario's `paths` and no `always` rule match selects the crate's
  baseline and the baseline of every crate that depends on it directly (its `[dependencies]`
  in the Cargo.toml files of the repository, `cargo_deps`).

`coverage` is the report of `python tools/smoke plan --uncovered`: the source files no
scenario's `paths` (nor an `always` rule) match, and those no fallback covers either.
"""
from __future__ import annotations

import subprocess
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from .choose import matches
from .expect import ScenarioError
from .scenarios import Scenario

FILE = "fallback.toml"  # beside the scenario file or folder
RULE_KEYS = {"name", "paths", "areas", "scenarios", "always", "why"}
CRATE_KEYS = {"dir", "baseline", "none"}
SOURCE_ROOTS = ("crates/", "engine/")
NOT_SOURCE = ("engine/vendor/",)  # patched upstream code: `[[rule]]`s cover it
TEST_DIRS = {"tests", "benches", "examples", "test-fixtures"}
BUILD_SUFFIXES = (".rs", ".wesl", ".wgsl")
# The most scenarios one area of a rule may select: a fallback is a small set, not a
# second `--all` (the big areas, `scripts` with 435 scenarios, are for `--area`).
MAX_AREA = 40


@dataclass
class Rule:
    name: str
    paths: list[str]
    areas: list[str] = field(default_factory=list)
    scenarios: list[str] = field(default_factory=list)
    always: bool = False
    why: str = ""


@dataclass
class Crate:
    dir: str  # repo-relative, no trailing `/`
    baseline: list[str] = field(default_factory=list)
    none: str = ""


@dataclass
class Fallback:
    rules: list[Rule]
    crates: dict[str, Crate]
    deps: dict[str, set[str]] = field(default_factory=dict)  # crate dir -> dirs it depends on

    def dependents(self, crate: str) -> list[str]:
        return sorted(d for d, on in self.deps.items() if crate in on)


def is_test(path: str) -> bool:
    parts = path.split("/")
    name = parts[-1]
    return (bool(TEST_DIRS & set(parts[:-1])) or name in ("tests.rs", "test.rs")
            or name.endswith(("_tests.rs", "_test.rs")))


def is_source(path: str) -> bool:
    """A Rust file of the game's crates that is not a test (what the report counts)."""
    return (path.endswith(".rs") and path.startswith(SOURCE_ROOTS) and not path.startswith(NOT_SOURCE)
            and not is_test(path))


def is_build_input(path: str) -> bool:
    """A file whose change changes a crate's build: its sources, shaders and Cargo.toml."""
    if is_test(path):
        return False
    return path.endswith(BUILD_SUFFIXES) or path.rsplit("/", 1)[-1] in ("Cargo.toml", "build.rs")


def crate_of(path: str, crates) -> str | None:
    """The innermost crate folder holding `path`."""
    best = None
    for d in crates:
        if path.startswith(d + "/") and (best is None or len(d) > len(best)):
            best = d
    return best


def _list(d: dict, key: str, where: str) -> list[str]:
    v = d.get(key, [])
    if not isinstance(v, list) or not all(isinstance(x, str) for x in v):
        raise ScenarioError(f"{where}.{key}: expected a list of strings")
    return list(v)


def parse(data: dict) -> Fallback:
    extra = set(data) - {"rule", "crate"}
    if extra:
        raise ScenarioError(f"{FILE}: unknown top-level keys {sorted(extra)}")
    rules = []
    for i, r in enumerate(data.get("rule", [])):
        where = f"{FILE} rule {r.get('name', i)!s}"
        bad = set(r) - RULE_KEYS
        if bad:
            raise ScenarioError(f"{where}: unknown keys {sorted(bad)}")
        if not isinstance(r.get("name"), str) or not r["name"]:
            raise ScenarioError(f"{where}: needs a name")
        if not isinstance(r.get("why", ""), str):
            raise ScenarioError(f"{where}: why must be text")
        rule = Rule(r["name"], _list(r, "paths", where), _list(r, "areas", where), _list(r, "scenarios", where),
                    r.get("always", False), r.get("why", ""))
        if not isinstance(rule.always, bool):
            raise ScenarioError(f"{where}: always must be true or false")
        if not rule.paths or not (rule.areas or rule.scenarios):
            raise ScenarioError(f"{where}: needs paths, and areas or scenarios")
        rules.append(rule)
    crates: dict[str, Crate] = {}
    for i, c in enumerate(data.get("crate", [])):
        where = f"{FILE} crate {c.get('dir', i)!s}"
        bad = set(c) - CRATE_KEYS
        if bad:
            raise ScenarioError(f"{where}: unknown keys {sorted(bad)}")
        d = c.get("dir")
        if not isinstance(d, str) or not d.strip("/"):
            raise ScenarioError(f"{where}: needs a dir")
        if not isinstance(c.get("none", ""), str):
            raise ScenarioError(f"{where}: none must be text (why no smoke test applies)")
        crate = Crate(d.strip("/"), _list(c, "baseline", where), c.get("none", ""))
        if bool(crate.baseline) == bool(crate.none):
            raise ScenarioError(f"{where}: give a baseline or `none` (why no smoke test applies), one of them")
        if crate.dir in crates:
            raise ScenarioError(f"{where}: listed twice")
        crates[crate.dir] = crate
    return Fallback(rules, crates)


def cargo_deps(repo: Path, dirs) -> dict[str, set[str]]:
    """Each crate folder's direct dependencies among `dirs` (normal and target-specific
    `[dependencies]`; dev- and build-dependencies change no shipped behaviour)."""
    by_name: dict[str, str] = {}
    tables: dict[str, dict] = {}
    for d in dirs:
        try:
            data = tomllib.loads((repo / d / "Cargo.toml").read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError):
            continue
        name = data.get("package", {}).get("name")
        if name:
            by_name[name] = d
            tables[d] = data
    out: dict[str, set[str]] = {}
    for d, data in tables.items():
        sections = [data.get("dependencies", {})]
        sections += [t.get("dependencies", {}) for t in data.get("target", {}).values() if isinstance(t, dict)]
        on = set()
        for sec in sections:
            for key, spec in sec.items():
                name = spec.get("package", key) if isinstance(spec, dict) else key
                if name in by_name and by_name[name] != d:
                    on.add(by_name[name])
        out[d] = on
    return out


def load(path: Path, repo: Path) -> Fallback | None:
    """The fallback file at `path`, or None when there is none (a test's scenario folder)."""
    if not path.is_file():
        return None
    fb = parse(tomllib.loads(path.read_text(encoding="utf-8")))
    fb.deps = cargo_deps(repo, fb.crates)
    return fb


def problems(fb: Fallback, scenarios: list[Scenario]) -> list[str]:
    """Names and areas the fallback file gives that the scenarios do not have, and areas
    too big for a fallback."""
    names = {s.name for s in scenarios}
    sizes: dict[str, int] = {}
    for s in scenarios:
        for a in {a.lower() for a in s.areas}:
            sizes[a] = sizes.get(a, 0) + 1
    out = []
    for r in fb.rules:
        out += [f"rule {r.name}: no scenario {n}" for n in r.scenarios if n not in names]
        for a in r.areas:
            n = sizes.get(a.lower(), 0)
            if n == 0:
                out.append(f"rule {r.name}: no scenario has area {a}")
            elif n > MAX_AREA:
                out.append(f"rule {r.name}: area {a} has {n} scenarios, more than a fallback takes ({MAX_AREA}); "
                           "name scenarios instead")
    for c in fb.crates.values():
        out += [f"crate {c.dir}: no scenario {n}" for n in c.baseline if n not in names]
    return out


def _rule_names(r: Rule, scenarios: list[Scenario]) -> list[str]:
    want = {a.lower() for a in r.areas}
    return [s.name for s in scenarios if want & {a.lower() for a in s.areas}] + r.scenarios


def reasons(fb: Fallback, scenarios: list[Scenario], path: str, by_paths: bool) -> dict[str, str]:
    """scenario name -> why the fallback selects it for a change to `path`; `by_paths`:
    some scenario's `paths` match the file."""
    out: dict[str, str] = {}

    def add(names, why):
        for n in names:
            out.setdefault(n, why)

    always = [r for r in fb.rules if r.always and matches(path, r.paths)]
    for r in always:
        add(_rule_names(r, scenarios), f"rule {r.name}")
    if by_paths or always:
        return out
    for r in fb.rules:
        if not r.always and matches(path, r.paths):
            add(_rule_names(r, scenarios), f"rule {r.name}")
    crate = crate_of(path, fb.crates)
    if crate and is_build_input(path):
        add(fb.crates[crate].baseline, f"crate {crate}")
        for d in fb.dependents(crate):
            add(fb.crates[d].baseline, f"crate {d}, which depends on {crate}")
    return out


def by_changes(fb: Fallback, scenarios: list[Scenario], files: list[str],
               chosen: set[str]) -> list[tuple[Scenario, list[str]]]:
    """Scenarios the fallback adds for `files` beyond `chosen` (the names `paths` chose),
    each with its reasons (`file (why)`), in the scenarios' order."""
    have = {s.name for s in scenarios}
    why: dict[str, list[str]] = {}
    for f in files:
        f = f.replace("\\", "/")
        by_paths = any(matches(f, s.paths) for s in scenarios)
        for n, w in reasons(fb, scenarios, f, by_paths).items():
            if n in have and n not in chosen:
                why.setdefault(n, []).append(f"{f} ({w})")
    return [(s, why[s.name]) for s in scenarios if s.name in why]


def tracked(repo: Path) -> list[str]:
    r = subprocess.run(["git", "-C", str(repo), "ls-files", *SOURCE_ROOTS], capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"git ls-files: {r.stderr.strip()}")
    return sorted(f for f in r.stdout.splitlines() if f)


def base_ref(repo: Path, env: dict | None = None) -> tuple[str | None, str]:
    """The commit a branch's new source files are counted from, and where it came from:
    `NVF_SMOKE_BASE` when set (CI sets it to the pull request merge's first parent, its
    base), else the merge base of HEAD and `origin/main`. (None, why) when neither resolves,
    as in a shallow checkout without `origin/main`."""
    import os
    env = os.environ if env is None else env
    given = env.get("NVF_SMOKE_BASE", "").strip()
    if given:
        r = subprocess.run(["git", "-C", str(repo), "rev-parse", "--verify", "-q", given + "^{commit}"],
                           capture_output=True, text=True)
        if r.returncode == 0:
            return r.stdout.strip(), f"NVF_SMOKE_BASE={given}"
        return None, f"NVF_SMOKE_BASE={given} is not a commit in this checkout"
    r = subprocess.run(["git", "-C", str(repo), "merge-base", "HEAD", "origin/main"],
                       capture_output=True, text=True)
    if r.returncode == 0 and r.stdout.strip():
        return r.stdout.strip(), "the merge base with origin/main"
    return None, "no origin/main in this checkout and no NVF_SMOKE_BASE"


def added_since(repo: Path, base: str) -> list[str]:
    """Files under SOURCE_ROOTS that the index has and `base` has not: added, not renamed
    (a renamed file keeps the coverage question it already had)."""
    r = subprocess.run(["git", "-C", str(repo), "diff", "--cached", "--name-only", "-M",
                        "--diff-filter=A", base, "--", *SOURCE_ROOTS], capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"git diff: {r.stderr.strip()}")
    return sorted(f for f in r.stdout.splitlines() if f)


@dataclass
class Coverage:
    sources: list[str]  # every source file
    # No scenario's paths nor an always rule match these: (file, the fallback's reasons, the
    # `none` of its crate when it has no reasons)
    without: list[tuple[str, dict[str, str], str]]

    @property
    def uncovered(self) -> list[str]:
        """Source files neither a scenario nor a fallback covers, nor a crate's `none` explains."""
        return [f for f, why, none in self.without if not why and not none]

    def new_without(self, added: list[str]) -> list[str]:
        """Of `added` (a branch's new files), those no scenario's paths nor an always rule match."""
        new = set(added)
        return [f for f, _, _ in self.without if f in new]


def coverage(fb: Fallback | None, scenarios: list[Scenario], files: list[str]) -> Coverage:
    fb = fb or Fallback([], {})
    sources = [f for f in files if is_source(f)]
    globs = sorted({g for s in scenarios for g in s.paths})
    always = [g for r in fb.rules if r.always for g in r.paths]
    without = []
    for f in sources:
        if matches(f, globs) or matches(f, always):
            continue
        why = reasons(fb, scenarios, f, False)
        crate = crate_of(f, fb.crates)
        without.append((f, why, "" if why or not crate else fb.crates[crate].none))
    return Coverage(sources, without)
