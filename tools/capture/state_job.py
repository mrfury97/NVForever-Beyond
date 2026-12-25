#!/usr/bin/env python3
"""A game state made by script from one base save, the same way in both games (#8767;
docs/spec-notes/ai-observer.md §17).

A comparison with the original starts from a save. Until now every such save was made by
hand, so only the scenes somebody had a save for could be compared. A state file
(`fnv.state/1`) names a base save and lists what to set on top of it: quest stages,
globals, items, actor values, references enabled or moved. From it this writes one
capture job (`fnv.capture.steps/1`) that

  1. reads every listed value (label `before`),
  2. sets the state with the game's own script functions and console,
  3. reads every value again (label `after`).

The job runs unchanged in the original (nvf_capture) and in NVForever (the plugin's own
runner, `NVF_PLAY_TEST_OBSERVE`), so both games are put into the state by the same
statements and answer the same questions about it. In the original the run can end with
the console line `save <name>`: the original writes the save, so the file is its own.
We never write a .fos.

  job      STATE [-o FILE] [--data DATA] [--verify-only]   the job
  plan     STATE --game GAME [--data DATA]                 the command lines for both games
  ours     STATE --exe NVFOREVER --data DATA --save BASE.fos [-o DIR]   run it in NVForever
  compare  STATE --original A.jsonl --ours B.jsonl [-o FILE] [--text]   same, different, not set

`compare` exits with 1 when a value differs between the games, 2 when a side has no
finished output. A value the original itself does not reach after the set step is "not
set by script" (the list in the spec note says what scripts cannot set).

Standard library only. Nothing here writes into the game folder; outputs go where -o says
and stay private.
"""
import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import capture_steps as cs  # noqa: E402

STATE_FORMAT = "fnv.state/1"
COMPARE_FORMAT = "fnv.state.compare/1"
BEFORE, AFTER = "before", "after"
# Game loops between the last statement and the reads: a stage's result script, a moved
# actor and an equipped item are given time to finish (capture_steps.SETTLE_FRAMES_LONG
# is for one action; a whole state is many) [design].
SETTLE_FRAMES = 120
# Game loops after each statement step: two actions a frame apart crashed the original
# once (capture_steps, "Game loops to wait after an action") [observed 2026-10-07].
STEP_FRAMES = 10
# How far two numbers may be apart and still count as the same, when the read names no
# tolerance of its own.
TOLERANCE = 1e-4
# A moved reference stands where it was put, within this many units (it settles on the
# ground and, an actor, may take a step) [design].
MOVE_TOLERANCE = 96.0

InputError = cs.InputError


class Forms:
    """The job's `forms` table: every form an entry names becomes `@fN` once."""

    def __init__(self, own, edids, masters):
        self.table = {}
        self.by_spec = {}
        self.own = dict(own or {})
        self.edids = edids
        self.masters = masters
        for name, spec in self.own.items():
            if not isinstance(name, str) or not name.isidentifier():
                raise InputError(f"forms: {name!r} is not a name")
            # "<plugin>:<hex>", or an Editor ID or load-order FormID resolved as below.
            self.table[name] = self.spec_of(spec)

    @staticmethod
    def check_spec(spec):
        plugin, sep, fid = spec.rpartition(":") if isinstance(spec, str) else ("", "", "")
        try:
            int(fid, 16)
        except ValueError:
            sep = ""
        if not sep or not plugin:
            raise InputError(f'a form is "<plugin file>:<FormID in hex>", got {spec!r}')
        return spec

    def spec_of(self, name):
        """`<plugin>:<hex>` of a form given as that, as a load-order FormID (0x…) or as an
        Editor ID (needs --data)."""
        if not isinstance(name, str) or not name:
            raise InputError(f"bad form or reference name {name!r}")
        if ":" in name:
            return self.check_spec(name)
        if name[:2].lower() == "0x":
            try:
                fid = int(name, 16)
            except ValueError as e:
                raise InputError(f"bad FormID {name!r}") from e
        else:
            if self.edids is None:
                raise InputError(f"{name!r} is an Editor ID; pass --data so it can be resolved, or give it as \"<plugin file>:<FormID in hex>\"")
            fid = self.edids.get(name.lower())
            if fid is None:
                raise InputError(f"no record has Editor ID {name!r}")
        index = fid >> 24
        if index >= len(self.masters):
            raise InputError(f"{name}: load-order index {index} is not one of the {len(self.masters)} masters")
        return f"{self.masters[index]}:{fid & 0xFFFFFF:06X}"

    def ref(self, name):
        """The operand for a form or reference in a short script."""
        if isinstance(name, str) and name.lower() == "player":
            return "player"
        if isinstance(name, str) and name.startswith("@"):
            if name[1:] not in self.table:
                raise InputError(f'{name} is not in the state\'s "forms"')
            return name
        spec = self.spec_of(name)
        if spec not in self.by_spec:
            key = f"f{len(self.by_spec) + 1}"
            while key in self.table:
                key += "_"
            self.by_spec[spec] = key
            self.table[key] = spec
        return "@" + self.by_spec[spec]


def _int(v, what):
    if isinstance(v, bool) or not isinstance(v, int):
        raise InputError(f"{what} must be a whole number, got {v!r}")
    return v


def _flag(v, what):
    if not isinstance(v, bool):
        raise InputError(f"{what} must be true or false, got {v!r}")
    return 1 if v else 0


def read(field, expr, expect=None, tol=None):
    r = {"field": field, "read": expr}
    if expect is not None:
        r["expect"] = float(expect)
    if tol is not None:
        r["tol"] = float(tol)
    return r


def entry_steps(i, e, forms):
    """(statement steps, reads) of one `set` entry. Every function named here is the
    game's own or xNVSE's, by its name on the GECK wiki [documented:
    docs/spec-notes/script-functions-catalogue.md]; that it leaves the state the read
    expects is what the job itself checks in the original."""
    if not isinstance(e, dict):
        raise InputError(f"set {i}: not an object")
    kind = e.get("kind")
    g = e.get
    known = {"kind", "note"}

    def only(*keys):
        extra = sorted(set(e) - known - set(keys))
        if extra:
            raise InputError(f"set {i} ({kind}): unknown keys {extra}")

    def script(*lines):
        return {"script": list(lines)}

    if kind == "stage":
        only("quest", "stage")
        q, n = forms.ref(g("quest")), _int(g("stage"), f"set {i}: stage")
        return [script(f"SetStage {q} {n}")], [read(f"stage_done.{g('quest')}.{n}", f"GetStageDone {q} {n}", 1)]
    if kind == "quest":
        only("quest", "running")
        q, on = forms.ref(g("quest")), _flag(g("running"), f"set {i}: running")
        return [script(f"{'StartQuest' if on else 'StopQuest'} {q}")], [read(f"quest_running.{g('quest')}", f"GetQuestRunning {q}", on)]
    if kind == "objective":
        only("quest", "index", "displayed", "completed")
        q, n = forms.ref(g("quest")), _int(g("index"), f"set {i}: index")
        steps, reads = [], []
        for key, fn in (("displayed", "ObjectiveDisplayed"), ("completed", "ObjectiveCompleted")):
            if g(key) is not None:
                on = _flag(g(key), f"set {i}: {key}")
                steps.append(script(f"Set{fn} {q} {n} {on}"))
                reads.append(read(f"objective_{key}.{g('quest')}.{n}", f"Get{fn} {q} {n}", on))
        if not steps:
            raise InputError(f"set {i}: an objective needs displayed or completed")
        return steps, reads
    if kind == "global":
        # A console line, as a player would type it: the in-game compiler takes no
        # Editor ID, the console does (nvf_capture README, "Scripts, in full").
        only("name", "value")
        name = cs.plain_name(g("name"), f"set {i}: the global")
        return [{"console": f"set {name} to {cs.number(g('value'))}"}], [read(f"global.{name}", name, g("value"))]
    if kind == "add_item":
        only("to", "item", "count")
        to, item, n = forms.ref(g("to", "player")), forms.ref(g("item")), _int(g("count"), f"set {i}: count")
        if n == 0:
            raise InputError(f"set {i}: count 0 changes nothing")
        stmt = f"{to}.AddItem {item} {n} 1" if n > 0 else f"{to}.RemoveItem {item} {-n} 1"
        return [script(stmt)], [read(f"item_count.{g('to', 'player')}.{g('item')}", f"{to}.GetItemCount {item}")]
    if kind == "equip":
        only("actor", "item")
        who, item = forms.ref(g("actor", "player")), forms.ref(g("item"))
        return [script(f"{who}.EquipItem {item}")], [read(f"equipped.{g('actor', 'player')}.{g('item')}", f"{who}.GetEquipped {item}", 1)]
    if kind == "actor_value":
        only("of", "av", "value")
        who, av = forms.ref(g("of", "player")), cs.plain_name(g("av"), f"set {i}: the actor value")
        return [script(f"{who}.SetAV {av} {cs.number(g('value'))}")], [read(f"av.{g('of', 'player')}.{av}", f"{who}.GetAV {av}", g("value"))]
    if kind == "enabled":
        only("ref", "enabled")
        r, on = forms.ref(g("ref")), _flag(g("enabled"), f"set {i}: enabled")
        return [script(f"{r}.{'Enable' if on else 'Disable'}")], [read(f"disabled.{g('ref')}", f"{r}.GetDisabled", 1 - on)]
    if kind == "move":
        only("ref", "to")
        r, to = forms.ref(g("ref", "player")), forms.ref(g("to"))
        return [script(f"{r}.MoveTo {to}")], [read(f"distance.{g('ref', 'player')}.{g('to')}", f"{r}.GetDistance {to}", 0, MOVE_TOLERANCE)]
    if kind == "faction_rank":
        only("of", "faction", "rank")
        who, f, n = forms.ref(g("of", "player")), forms.ref(g("faction")), _int(g("rank"), f"set {i}: rank")
        return [script(f"{who}.SetFactionRank {f} {n}")], [read(f"faction_rank.{g('of', 'player')}.{g('faction')}", f"{who}.GetFactionRank {f}", n)]
    if kind == "script":
        # Anything else, in the plugin's short form (`@name` from "forms"): statements,
        # and what to read afterwards.
        only("run", "reads")
        run = g("run", [])
        run = [run] if isinstance(run, str) else run
        if not isinstance(run, list) or not all(isinstance(s, str) and s for s in run):
            raise InputError(f"set {i}: run is a statement or a list of statements")
        return ([{"script": run}] if run else []), reads_of(g("reads", []), f"set {i}")
    if kind == "console":
        only("line")
        if not isinstance(g("line"), str) or not g("line").strip():
            raise InputError(f"set {i}: a console entry needs its line")
        return [{"console": g("line")}], []
    if kind == "frames":
        only("frames")
        return [{"frames": _int(g("frames"), f"set {i}: frames")}], []
    raise InputError(f"set {i}: kind {kind!r} is not one this tool knows")


def reads_of(items, where):
    """Reads written out in a state file: [{"field", "read", "expect"?, "tol"?}]."""
    if not isinstance(items, list):
        raise InputError(f"{where}: reads is a list")
    out = []
    for r in items:
        if not isinstance(r, dict) or set(r) - {"field", "read", "expect", "tol"}:
            raise InputError(f"{where}: a read has field, read and optionally expect and tol: {r!r}")
        if not isinstance(r.get("field"), str) or not r["field"] or not isinstance(r.get("read"), str) or not r["read"]:
            raise InputError(f"{where}: a read needs field and read: {r!r}")
        out.append(read(r["field"], r["read"], r.get("expect"), r.get("tol")))
    return out


def check_state(state):
    if not isinstance(state, dict) or state.get("format") != STATE_FORMAT:
        raise InputError(f"not a {STATE_FORMAT} file")
    name = state.get("name")
    if not isinstance(name, str) or not name or not all(c.isalnum() or c == "_" for c in name):
        raise InputError("the state needs a name of letters, digits and _")
    for key in ("base_save", "save_as"):
        v = state.get(key)
        if v is not None and (not isinstance(v, str) or not v or not all(c.isalnum() or c in "_-" for c in v)):
            raise InputError(f"{key} is a save's file name without .fos, got {v!r}")
    if state.get("save_as") and state.get("save_as") == state.get("base_save"):
        raise InputError("save_as must not be the base save: the base stays as it is")
    extra = sorted(set(state) - {"format", "name", "title", "base_save", "save_as", "forms", "set", "expect", "masters"})
    if extra:
        raise InputError(f"unknown keys {extra}")
    if not isinstance(state.get("set", []), list):
        raise InputError("set is a list")
    return state


def plan_of(state, edids=None):
    """(forms table, statement steps, reads) of a state."""
    check_state(state)
    forms = Forms(state.get("forms"), edids, state.get("masters") or cs.MASTERS)
    steps, reads = [], []
    for i, e in enumerate(state.get("set", [])):
        s, r = entry_steps(i, e, forms)
        for step in s:
            steps.append(step)
            if "frames" not in step:
                steps.append({"frames": STEP_FRAMES})
        reads += r
    # What must hold besides (a campaign's preconditions: a quest not yet started).
    reads += reads_of(state.get("expect", []), "expect")
    seen = set()
    for r in reads:
        if r["field"] in seen:
            raise InputError(f"two reads are called {r['field']!r}: name the later one in a script entry's reads")
        seen.add(r["field"])
    return forms.table, steps, reads


def job_name(state, verify_only=False):
    return f"state_{state['name']}" + ("_verify" if verify_only else "")


def job(state, edids=None, verify_only=False):
    """The job: reads, the statements, reads. `verify_only` leaves the statements and the
    first reads out (for a game that loaded the save the original wrote)."""
    forms, steps, reads = plan_of(state, edids)
    queries = lambda label: [{"query": r["read"], "label": label, "field": r["field"]} for r in reads]  # noqa: E731
    body = queries(AFTER) if verify_only else queries(BEFORE) + steps + [{"frames": SETTLE_FRAMES}] + queries(AFTER)
    title = state.get("title") or f"State {state['name']}" + (" (reads only)" if verify_only else "")
    return {"format": cs.STEPS_FORMAT, "name": job_name(state, verify_only), "title": title,
            "start": f"load the save {state.get('base_save') or '(any)'}", "forms": forms, "steps": body}


# ------------------------------------------------------------------------------ results

def results(lines):
    """label -> field -> value (a number or text) or {"error": text}; None when the output
    has no `end` line."""
    out, ended = {}, False
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            continue  # a run that was stopped may leave a cut line
        if rec.get("kind") == "result":
            v = rec["value"] if "value" in rec and rec.get("value") is not None else {"error": str(rec.get("error", "no value"))}
            out.setdefault(rec.get("label"), {})[rec.get("field")] = v
        elif rec.get("kind") == "end":
            ended = True
    return out if ended else None


def _same(a, b, tol):
    if isinstance(a, (int, float)) and isinstance(b, (int, float)) and not isinstance(a, bool) and not isinstance(b, bool):
        return abs(a - b) <= tol
    return a == b


def compare(state, original, ours, edids=None):
    """The fnv.state.compare/1 document from both games' outputs (lists of lines)."""
    _, _, reads = plan_of(state, edids)
    a, b = results(original), results(ours)
    doc = {"format": COMPARE_FORMAT, "state": state["name"], "rows": [], "problems": []}
    for side, r in (("the original", a), ("NVForever", b)):
        if r is None:
            doc["problems"].append(f"{side}'s output has no end line (the job did not finish)")
    if doc["problems"]:
        return doc
    counts = {}
    for r in reads:
        tol = r.get("tol", TOLERANCE)
        row = {"field": r["field"]}
        for label in (BEFORE, AFTER):
            va, vb = a.get(label, {}).get(r["field"]), b.get(label, {}).get(r["field"])
            if va is None and vb is None and label == BEFORE:
                continue  # a reads-only job
            row[label] = {"original": va, "ours": vb}
        va, vb = row[AFTER]["original"], row[AFTER]["ours"]
        start = row.get(BEFORE)
        if isinstance(va, dict) or va is None:
            verdict = "no answer in the original"
        elif isinstance(vb, dict) or vb is None:
            verdict = "no answer in ours"
        elif "expect" in r and not _same(va, r["expect"], tol):
            # The original did not reach the value: the statement does not set it there.
            verdict = "not set by script"
        elif not _same(va, vb, tol):
            verdict = "different"
        elif start and not (isinstance(start["original"], dict) or isinstance(start["ours"], dict)) and not _same(start["original"], start["ours"], tol):
            verdict = "same, from different starts"
        else:
            verdict = "same"
        if "expect" in r:
            row["expect"] = r["expect"]
        row["verdict"] = verdict
        counts[verdict] = counts.get(verdict, 0) + 1
        doc["rows"].append(row)
    doc["counts"] = counts
    return doc


def text_of(doc):
    lines = [f"state {doc['state']}"]
    lines += [f"  problem: {p}" for p in doc["problems"]]
    for row in doc["rows"]:
        if row["verdict"] == "same":
            continue
        cells = []
        for label in (BEFORE, AFTER):
            if label in row:
                cells.append(f"{label} {json.dumps(row[label]['original'])} / {json.dumps(row[label]['ours'])}")
        want = f", wanted {row['expect']:g}" if "expect" in row else ""
        lines.append(f"  {row['verdict']}: {row['field']} (original / ours: {'; '.join(cells)}{want})")
    if doc.get("counts"):
        lines.append("  " + ", ".join(f"{n} {v}" for v, n in sorted(doc["counts"].items())))
    return "\n".join(lines)


def failed(doc):
    """compare's exit code."""
    if doc["problems"]:
        return 2
    bad = {"different", "no answer in ours", "no answer in the original"}
    return 1 if any(r["verdict"] in bad for r in doc["rows"]) else 0


# -------------------------------------------------------------------------------- runs

def original_command(state, job_path, game):
    """capture_run's arguments for the original: the base save loaded, the job run, the
    save written by the original's own console when the state names one, then quit."""
    args = [sys.executable, os.path.join(HERE, "capture_run.py"), job_path, "--game", game, "--save", state.get("base_save") or "<base save>"]
    if state.get("save_as"):
        args += ["--quit-console", f"save {state['save_as']}"]
        args += ["--quit-console", "qqq"]
    return args


def ours_launch(state, the_job, exe, data, save, out_dir, extra=()):
    import observe_ours
    name = the_job["name"]
    env = {"NVF_PLAY_TEST_OBSERVE": os.path.join(out_dir, f"{name}.steps.json"),
           "NVF_PLAY_TEST_OBSERVE_OUT": os.path.join(out_dir, f"{name}.ours.jsonl"),
           "NVF_PLAY_AIDS_FROM_SCRIPTS": "1", "NVF_REPORTS": "0", "NVFOREVER_HOME": os.path.join(out_dir, "home")}
    if save:
        env["NVF_PLAY_TEST_START_FOS"] = save
    return {"name": name, "job": the_job, "job_path": env["NVF_PLAY_TEST_OBSERVE"], "out": env["NVF_PLAY_TEST_OBSERVE_OUT"],
            "log": os.path.join(out_dir, f"{name}.ours.log"), "args": [exe, "--data", data, *observe_ours.BASE_ARGS, *extra],
            "env": env, "timeout": OURS_TIMEOUT}


def _shown(arg):
    """An argument as a printed command line holds it: in quotes when it has a space."""
    return f'"{arg}"' if " " in arg else arg


# Real seconds for the job in NVForever: loading, a few hundred frames, the reads.
OURS_TIMEOUT = 600


def main(argv=None, run=subprocess.run):
    ap = argparse.ArgumentParser(prog="state_job.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("job")
    p.add_argument("state")
    p.add_argument("-o", "--output")
    p.add_argument("--data", help="game Data folder (read-only), to resolve Editor IDs")
    p.add_argument("--verify-only", action="store_true", help="only the reads (for a game that loaded the written save)")
    p = sub.add_parser("plan")
    p.add_argument("state")
    p.add_argument("--game", default="<FNV folder>")
    p.add_argument("--data", help="game Data folder (read-only)")
    p = sub.add_parser("ours")
    p.add_argument("state")
    p.add_argument("--exe", default=os.environ.get("NVF_EXE"))
    p.add_argument("--data", required=True)
    p.add_argument("--save", help="the base save as the original's .fos file (only read)")
    p.add_argument("-o", "--output", default=".")
    p.add_argument("--verify-only", action="store_true")
    p.add_argument("extra", nargs="*")
    p = sub.add_parser("compare")
    p.add_argument("state")
    p.add_argument("--original", required=True, help="the job's output lines from the original")
    p.add_argument("--ours", required=True, help="the job's output lines from NVForever")
    p.add_argument("--data", help="game Data folder (read-only), when the state names Editor IDs")
    p.add_argument("-o", "--output")
    p.add_argument("--text", action="store_true")
    args = ap.parse_args(argv)
    try:
        state = cs.load_json(args.state)
        check_state(state)
        edids = cs.edid_index(args.data, state.get("masters") or cs.MASTERS) if getattr(args, "data", None) else None
        if args.cmd == "job":
            j = job(state, edids, args.verify_only)
            if args.output:
                cs.write(j, args.output)
            else:
                print(json.dumps(j, indent=1))
            return 0
        if args.cmd == "plan":
            j = job(state, edids)
            path = f"{j['name']}.steps.json"
            print(f"# {len(j['steps'])} steps, {len(j['forms'])} forms")
            # Every line that reads the state again resolves its Editor IDs again, so each
            # gets the Data folder this command was given.
            state_arg, data_arg = _shown(args.state), f' --data "{args.data}"' if args.data else ""
            print(f"python tools/capture/state_job.py job {state_arg} -o {path}{data_arg}")
            print("# the original (it writes the save itself when the state names save_as):")
            print(" ".join(_shown(a) for a in ["python", "tools/capture/capture_run.py", *original_command(state, path, args.game)[2:]]))
            print("# NVForever, from the same base save:")
            print(f"python tools/capture/state_job.py ours {state_arg} --exe <nvforever>{data_arg or ' --data <Data>'} --save <Saves>/{state.get('base_save') or '<base save>'}.fos")
            print("# then:")
            print(f"python tools/capture/state_job.py compare {state_arg} --original <capture out>/{j['name']}.<time>.jsonl --ours {j['name']}.ours.jsonl{data_arg} --text")
            return 0
        if args.cmd == "ours":
            import observe_ours
            if not args.exe:
                raise InputError("no nvforever: pass --exe or set NVF_EXE")
            if args.save and not os.path.isfile(args.save):
                raise InputError(f"no save file {args.save}")
            os.makedirs(args.output, exist_ok=True)
            launch = ours_launch(state, job(state, edids, args.verify_only), args.exe, args.data, args.save, args.output, args.extra)
            r = observe_ours.run_one(launch, run)
            print(f"state_job: {launch['name']}: {r['status']} (exit code {r['exit_code']}), output {r['output']}")
            return 0 if r["status"] == "ended" else 2
        with open(args.original, encoding="utf-8") as f:
            original = f.read().splitlines()
        with open(args.ours, encoding="utf-8") as f:
            ours = f.read().splitlines()
        doc = compare(state, original, ours, edids)
        if args.output:
            cs.write(doc, args.output)
        if args.text or not args.output:
            print(text_of(doc))
        return failed(doc)
    except (OSError, json.JSONDecodeError, InputError, KeyError, ValueError, TypeError) as e:
        print(f"state_job: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
