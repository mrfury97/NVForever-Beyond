#!/usr/bin/env python3
"""Pin the catalogue signature of every implemented extender function (#7898).

`schemas/script/functions.json` gives each script function its parameter list (and
opcodes seen in shipped bytecode), and `command_opcodes.json` the opcodes the extenders
gave out in the original game; the compiler and VM read both. It is marked generated
(`script_functions.py`), but its extender rows are also edited by hand, and nothing showed
in review when an edit (or a regeneration from the private wiki export) changed the
opcode or the parameters of a function that works today.

`schemas/script/extender_signatures.tsv` holds, for every extender row of the catalogue
whose name or alias is in the registry of implemented functions
(`crates/fnv-game/data/extender_registry.tsv`, #7895): its name, origin, catalogue
opcodes, the opcode `command_opcodes.json` gives its name and parameter list. `--check` (and tools/capture/tests/test_extender_signatures.py, which CI
runs) fails when the file and the catalogue differ, so a change to one of those
signatures has to change this file in the same commit, where review sees it.

usage:
  extender_signatures.py --check   # exit 1 and the differing lines when out of date
  extender_signatures.py --write   # write the file from the catalogue (read the diff)

Standard library only. Exit codes: 0 ok, 1 out of date, 2 usage error.
"""
import argparse
import difflib
import json
import os
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
CATALOGUE = os.path.join(ROOT, "schemas", "script", "functions.json")
REGISTRY = os.path.join(ROOT, "crates", "fnv-game", "data", "extender_registry.tsv")
OPCODES = os.path.join(ROOT, "schemas", "script", "command_opcodes.json")
PINS = os.path.join(ROOT, "schemas", "script", "extender_signatures.tsv")

HEADER = """\
# The catalogue signature of every implemented extender function (#7898): each extender
# row of schemas/script/functions.json whose name or alias is in
# crates/fnv-game/data/extender_registry.tsv (#7895). Columns, tab-separated: name,
# origin, the row's opcodes (comma-separated), the opcode schemas/script/command_opcodes.json
# gives the name, parameters (`name:type/kind`, `?` after an optional one, `; ` between
# them); `-` for none. tools/capture/extender_signatures.py --check (run by
# tools/capture/tests) fails when this file and those two differ, so a change to a working
# function's opcode or parameters shows here in review. After a deliberate change:
# python tools/capture/extender_signatures.py --write, and read the diff.
"""


def registry_names(text):
    """The lower-case names of the registry file's rows."""
    names = set()
    for line in text.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        names.add(line.split("\t", 1)[0].strip().lower())
    return names


def field(s):
    """A catalogue value as it is written in a column: tabs, line breaks and the separators
    a column uses are replaced so a row stays one line of fixed columns."""
    return " ".join(str(s).split()).replace(";", ",")


def params_text(params):
    if not params:
        return "-"
    out = []
    for p in params:
        t = f"{field(p.get('name'))}:{field(p.get('type'))}/{field(p.get('kind'))}"
        if p.get("optional"):
            t += "?"
        out.append(t)
    return "; ".join(out)


def rows(catalogue, implemented, command_opcodes=None):
    """The pinned rows, sorted: every extender row of `catalogue` (the parsed
    functions.json) whose name or one of its aliases is in `implemented` (lower case).
    `command_opcodes` is command_opcodes.json's name -> opcode table."""
    observed = {k.lower(): v for k, v in (command_opcodes or {}).items()}
    out = []
    for r in catalogue["functions"]:
        if r.get("family") != "extender":
            continue
        names = [r.get("name") or ""] + [a for a in r.get("aliases") or [] if isinstance(a, str)]
        if not any(n.lower() in implemented for n in names):
            continue
        opcodes = ",".join(field(o) for o in r.get("opcodes") or []) or "-"
        seen = observed.get((r.get("name") or "").lower())
        seen = f"0x{seen:04X}" if isinstance(seen, int) else "-"
        out.append("\t".join([field(r.get("name")), field(r.get("origin")), opcodes, seen, params_text(r.get("params"))]))
    out.sort(key=lambda line: (line.lower(), line))
    return out


def render(catalogue, implemented, command_opcodes=None):
    return HEADER + "".join(line + "\n" for line in rows(catalogue, implemented, command_opcodes))


def build():
    with open(CATALOGUE, encoding="utf-8") as f:
        catalogue = json.load(f)
    with open(REGISTRY, encoding="utf-8") as f:
        implemented = registry_names(f.read())
    with open(OPCODES, encoding="utf-8") as f:
        command_opcodes = json.load(f)["opcodes"]
    return render(catalogue, implemented, command_opcodes)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--check", action="store_true", help="fail when the pinned file is out of date")
    g.add_argument("--write", action="store_true", help="write the pinned file from the catalogue")
    a = ap.parse_args(argv)
    want = build()
    if a.write:
        with open(PINS, "w", encoding="utf-8", newline="\n") as f:
            f.write(want)
        print(f"wrote {os.path.relpath(PINS, ROOT)}: {want.count(chr(10)) - HEADER.count(chr(10))} functions")
        return 0
    try:
        with open(PINS, encoding="utf-8") as f:
            have = f.read()
    except FileNotFoundError:
        have = ""
    if have == want:
        return 0
    rel = os.path.relpath(PINS, ROOT).replace(os.sep, "/")
    sys.stdout.writelines(difflib.unified_diff(have.splitlines(True), want.splitlines(True), rel, "from the catalogue"))
    print(f"\n{rel} differs from schemas/script/functions.json: an implemented extender "
          "function's opcode or parameters changed. If that is meant: "
          "python tools/capture/extender_signatures.py --write, then read the diff.")
    return 1


if __name__ == "__main__":
    sys.exit(main())
