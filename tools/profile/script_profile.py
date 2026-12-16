"""Summarise the script profiler's JSON report (NVF_SCRIPT_PROFILE=<path.json>), or compare
two of them (before and after a change).

    python tools/profile/script_profile.py report.json [--session] [--top 20] > scripts.md
    python tools/profile/script_profile.py --compare before.json after.json [--session]

Times are milliseconds a frame: a total over the report's frames divided by their count.
"Own" time leaves out the script runs and engine functions underneath; an engine
function's own time is the engine's cost (the place to optimise in Rust), a script's own
time is the VM running its lines (statements/frame and ns each say how much of it is the
interpreter). By plugin adds up every script of a plugin, to find the mod that costs most.
The report is the last window (the seconds since the report before) unless --session,
which uses the totals since the game started.
"""
import argparse
import json
import sys
from collections import defaultdict
from pathlib import Path


def load(path):
    with open(path, encoding="utf-8") as f:
        j = json.load(f)
    if j.get("format") != 1:
        raise SystemExit(f"{path}: not a script profile report of format 1")
    return j


def frames(j, session):
    f = j["session_frames" if session else "frames"]
    return max(int(f.get("frames", 0)), 1), f


def stat(row, session):
    return row["session" if session else "window"]


def plugin_of(name):
    """The plugin of a script's label: `EDID (FORMID) plugin|owner` or `plugin|owner`."""
    key = name.split(") ", 1)[1] if ") " in name else name
    return key.split("|", 1)[0] if "|" in key else key


def per_frame(ns, n):
    return ns / 1e6 / n


def table(rows, n, steps, top):
    out = []
    head = "| own ms/frame | total ms/frame | runs/frame | us each | max ms |"
    if steps:
        head += " statements/frame | ns/statement |"
    out.append(head + " name |")
    out.append("|" + "---|" * (head.count("|") - 1) + "---|")
    for name, s in rows[:top]:
        calls = s["calls"]
        line = (f"| {per_frame(s['self_ns'], n):.3f} | {per_frame(s['total_ns'], n):.3f} | {calls / n:.1f} | "
                f"{(s['total_ns'] / 1e3 / calls) if calls else 0:.1f} | {s['max_ns'] / 1e6:.2f} |")
        if steps:
            line += f" {s['steps'] / n:.0f} | {(s['self_ns'] / s['steps']) if s['steps'] else 0:.0f} |"
        out.append(line + f" {name} |")
    return out


def summary(j, session=False, top=20):
    n, f = frames(j, session)
    secs = j["session_seconds" if session else "window_seconds"]
    lines = [
        f"# Script profile ({'session' if session else 'last window'}: {secs:.1f} s, {f['frames']} frames)",
        "",
        f"Scripts {per_frame(f['total_ns'], n):.2f} ms a frame on average, {f['worst_ns'] / 1e6:.2f} ms the worst frame, "
        f"{f['over_frame']} frames over 16.7 ms.",
    ]
    if j.get("unbalanced"):
        lines.append(f"{j['unbalanced']} runs did not close and are left out.")
    scripts = sorted(((r["name"], stat(r, session)) for r in j["scripts"] if stat(r, session)["calls"]), key=lambda x: -x[1]["self_ns"])
    functions = sorted(((r["name"], stat(r, session)) for r in j["functions"] if stat(r, session)["calls"]), key=lambda x: -x[1]["self_ns"])
    plugins = defaultdict(lambda: {"calls": 0, "total_ns": 0, "self_ns": 0, "max_ns": 0, "steps": 0})
    for name, s in scripts:
        p = plugins[plugin_of(name)]
        for k in ("calls", "total_ns", "self_ns", "steps"):
            p[k] += s[k]
        p["max_ns"] = max(p["max_ns"], s["max_ns"])
    by_plugin = sorted(plugins.items(), key=lambda x: -x[1]["self_ns"])
    lines += ["", f"## By plugin ({len(by_plugin)})", ""] + table(by_plugin, n, True, top)
    lines += ["", f"## Scripts by own time ({len(scripts)} ran)", ""] + table(scripts, n, True, top)
    lines += ["", f"## Engine functions by own time ({len(functions)} called): the engine's hotpaths", ""] + table(functions, n, False, top)
    slow = sorted(((nm, s) for nm, s in functions if s["calls"] >= 10 and s["self_ns"] / s["calls"] >= 50_000), key=lambda x: -x[1]["self_ns"] / x[1]["calls"])
    if slow:
        lines += ["", "## Engine functions slow per call (50 us+ own, 10+ calls)", ""] + table(slow, n, False, top)
    if not session:
        pairs = sorted(((f"{p['function']} in {p['script']}", p["window"]) for p in j["pairs"]), key=lambda x: -x[1]["self_ns"])
        if pairs:
            lines += ["", "## Which script calls them", ""] + table(pairs, n, False, top)
        issues = sorted(j["issues"], key=lambda x: -x["count"])
        if issues:
            lines += ["", f"## Problems ({len(issues)} kinds)", "", "| count | kind | text | script |", "|---|---|---|---|"]
            lines += [f"| {i['count']} | {i['kind']} | {i['text']} | {i['script']} |" for i in issues[: top * 2]]
    hitches = sorted(((nm, s) for nm, s in scripts if s["hitches"]), key=lambda x: -x[1]["max_ns"])
    if hitches:
        lines += ["", "## Scripts with a run of 4 ms or more", "", "| runs that long | longest ms | script |", "|---|---|---|"]
        lines += [f"| {s['hitches']} | {s['max_ns'] / 1e6:.2f} | {nm} |" for nm, s in hitches[:top]]
    return "\n".join(lines) + "\n"


def compare(a, b, session=False, top=20):
    na, fa = frames(a, session)
    nb, fb = frames(b, session)
    lines = [
        "# Script profile: before and after",
        "",
        f"Scripts {per_frame(fa['total_ns'], na):.2f} -> {per_frame(fb['total_ns'], nb):.2f} ms a frame on average; "
        f"worst frame {fa['worst_ns'] / 1e6:.2f} -> {fb['worst_ns'] / 1e6:.2f} ms.",
    ]
    for kind in ("scripts", "functions"):
        before = {r["name"]: per_frame(stat(r, session)["self_ns"], na) for r in a[kind]}
        after = {r["name"]: per_frame(stat(r, session)["self_ns"], nb) for r in b[kind]}
        rows = sorted(((nm, before.get(nm, 0.0), after.get(nm, 0.0)) for nm in set(before) | set(after)), key=lambda x: -abs(x[2] - x[1]))
        lines += ["", f"## {kind.capitalize()}: own ms/frame, largest changes first", "", "| before | after | change | name |", "|---|---|---|---|"]
        lines += [f"| {x:.3f} | {y:.3f} | {y - x:+.3f} | {nm} |" for nm, x, y in rows[:top]]
    return "\n".join(lines) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("report", nargs="?", type=Path)
    ap.add_argument("--compare", nargs=2, type=Path, metavar=("BEFORE", "AFTER"))
    ap.add_argument("--session", action="store_true", help="totals since the game started, not the last window")
    ap.add_argument("--top", type=int, default=20)
    args = ap.parse_args(argv)
    if args.compare:
        sys.stdout.write(compare(load(args.compare[0]), load(args.compare[1]), args.session, args.top))
    elif args.report:
        sys.stdout.write(summary(load(args.report), args.session, args.top))
    else:
        ap.error("a report, or --compare BEFORE AFTER")


if __name__ == "__main__":
    main()
