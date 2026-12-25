#!/usr/bin/env python3
"""The AI observer's campaigns run in NVForever (#8759; docs/spec-notes/ai-observer.md §16).

`observe.py run` runs a campaign's session jobs in the original game with the capture
plugin. This runs the same jobs, unchanged, in ours: one `nvforever --play` per session
with the test aid NVF_PLAY_TEST_OBSERVE, which runs the job with the plugin's own runner
and writes the plugin's output lines. `observe.py report` then makes a timeline from our
output as from a capture, and `observe_compare.py` puts the two side by side:

  observe_ours.py run CAMPAIGN --exe <nvforever> --data <Data> -o DIR
                  [--save SAVE.fos] [--only SESSION]... [--timeline OUT.json] [--timeout S]
                  [-- <more nvforever arguments>]
      run every session; DIR gets <job>.steps.json, <job>.jsonl and <job>.log
  observe_ours.py plan CAMPAIGN --data <Data> [--only SESSION]...
      print what `run` would start, and start nothing

  observe_compare.py --base original1.timeline.json original2.timeline.json \\
                     --with ours.timeline.json --text

- `--save`: the campaign's save as the original's file (`<name>.fos`, only read). The run
  starts where it stands and is given its state (NVF_PLAY_TEST_START_FOS), so both games
  start from one save. Without it the run is a new game, and the session's `go` moves it.
- One session a launch: the original serves all sessions of a campaign from one load, each
  starting where the last left off; here every session starts from the save again. A
  campaign whose sessions build on each other is not like for like [design].
- A session's game time decides how long it runs; `--timeout` (default: the session's own
  estimate, `observe.session_seconds` plus `observe.SESSION_MARGIN` for the start) stops a
  run that does not end. The lines so far stay in the output.
- The run passes `--data`, so player reports stay off, and sets NVF_REPORTS=0 and a home of
  its own under DIR (CLAUDE.md, "Player reports").

The Data folder and the save are only read. Standard library only. Exit codes: 0 every
session ended, 1 bad input, 2 some session did not end.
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
import observe  # noqa: E402

RUN_FORMAT = "fnv.observe.ours.run/1"
# Arguments every run gets: play mode, no voice files read, message boxes answered, every
# NPC on its packages (the smoke scenarios' set for scenes with NPCs).
BASE_ARGS = ["--play", "--no-voice", "--no-messages", "--npc-packages", "all"]


def prepared(job, state_job_doc):
    """`job` with a state job's steps (tools/capture/state_job.py, #8767) run first: the
    state is set by the same statements the original's save was made with, and its reads
    are in this session's lines."""
    clash = sorted(set(job.get("forms", {})) & set(state_job_doc.get("forms", {})))
    if clash:
        raise cs.InputError(f"the state and the session both name the forms {clash}")
    out = dict(job)
    out["forms"] = {**state_job_doc.get("forms", {}), **job.get("forms", {})}
    out["steps"] = list(state_job_doc["steps"]) + list(job["steps"])
    return out


def launches(campaign, edids, out_dir, exe, data, save=None, only=None, extra=(), timeout=None, prepare=None):
    """[{name, job, job_path, out, log, args, env, timeout}] for the campaign's sessions.
    `prepare`: a state job run before each session's own steps."""
    jobs = observe.campaign_jobs(campaign, edids, only=only)
    out = []
    for name, (session, job) in jobs.items():
        if prepare:
            job = prepared(job, prepare)
        job_path = os.path.join(out_dir, f"{name}.steps.json")
        output = os.path.join(out_dir, f"{name}.jsonl")
        env = {"NVF_PLAY_TEST_OBSERVE": job_path, "NVF_PLAY_TEST_OBSERVE_OUT": output,
               "NVF_PLAY_AIDS_FROM_SCRIPTS": "1", "NVF_REPORTS": "0",
               "NVFOREVER_HOME": os.path.join(out_dir, "home")}
        if save:
            env["NVF_PLAY_TEST_START_FOS"] = save
        out.append({"name": name, "session": session["name"], "job": job, "job_path": job_path, "out": output,
                    "log": os.path.join(out_dir, f"{name}.log"),
                    "args": [exe, "--data", data, *BASE_ARGS, *extra], "env": env,
                    "timeout": timeout if timeout is not None else observe.session_seconds(session) + observe.SESSION_MARGIN})
    return out


def ended(path):
    """How a session's output ended: "ended" (the job's `end` line), "cut off" or "no output"."""
    try:
        with open(path, encoding="utf-8") as f:
            lines = [ln for ln in f.read().splitlines() if ln.strip()]
    except OSError:
        return "no output"
    for ln in reversed(lines):
        try:
            return "ended" if json.loads(ln).get("kind") == "end" else "cut off"
        except json.JSONDecodeError:
            continue  # the last line of a run that was stopped may be incomplete
    return "no output"


def run_one(launch, run=subprocess.run):
    """Start one session's game and wait for it; its status and exit code."""
    cs.write(launch["job"], launch["job_path"])
    if os.path.exists(launch["out"]):
        os.remove(launch["out"])
    env = dict(os.environ)
    env.update(launch["env"])
    code = None
    with open(launch["log"], "w", encoding="utf-8", newline="\n") as log:
        try:
            code = run(launch["args"], env=env, stdout=log, stderr=subprocess.STDOUT, timeout=launch["timeout"]).returncode
        except subprocess.TimeoutExpired:
            pass
    status = ended(launch["out"])
    if code is None and status != "ended":
        status = "timed out" if status == "cut off" else status
    return {"status": status, "exit_code": code, "output": launch["out"], "log": launch["log"]}


def main(argv=None, run=subprocess.run):
    ap = argparse.ArgumentParser(prog="observe_ours.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    for cmd in ("run", "plan"):
        p = sub.add_parser(cmd)
        p.add_argument("campaign")
        p.add_argument("--data", required=True, help="game Data folder (read-only)")
        p.add_argument("--only", action="append", metavar="SESSION", help="only this session (repeatable)")
        p.add_argument("--exe", default=os.environ.get("NVF_EXE"), help="nvforever (default: NVF_EXE)")
        p.add_argument("--save", help="the campaign's save as the original's .fos file (only read)")
        p.add_argument("--prepare", metavar="STATE", help="a state file (state_job.py): its statements run first, from --save "
                       "as the base (leave it out when --save is the save the original wrote from that state)")
        p.add_argument("-o", "--output", default=".", help="directory for jobs, outputs and logs")
        p.add_argument("--timeout", type=float, help="real seconds allowed per session")
        p.add_argument("--timeline", help="also write the timeline of the ended sessions here")
        p.add_argument("extra", nargs="*", help="more nvforever arguments, after --")
    args = ap.parse_args(argv)
    try:
        if not args.exe:
            raise cs.InputError("no nvforever: pass --exe or set NVF_EXE")
        if args.save and not os.path.isfile(args.save):
            raise cs.InputError(f"no save file {args.save}")
        campaign = cs.load_json(args.campaign)
        edids = cs.edid_index(args.data)
        prepare = None
        if args.prepare:
            import state_job
            prepare = state_job.job(cs.load_json(args.prepare), edids)
        todo = launches(campaign, edids, args.output, args.exe, args.data, args.save, args.only,
                        args.extra, args.timeout, prepare)
    except (OSError, json.JSONDecodeError, observe.InputError, cs.InputError, KeyError, ValueError, TypeError) as e:
        print(f"observe_ours: {e}", file=sys.stderr)
        return 1
    if args.cmd == "plan":
        for t in todo:
            print(f"{t['name']}: {' '.join(t['args'])}")
            for k in sorted(t["env"]):
                print(f"  {k}={t['env'][k]}")
            print(f"  at most {t['timeout']:.0f} s")
        return 0
    os.makedirs(args.output, exist_ok=True)
    report = {"format": RUN_FORMAT, "campaign": campaign["name"], "save": args.save, "sessions": {}}
    for t in todo:
        print(f"observe_ours: {t['name']} ...", flush=True)
        r = run_one(t, run)
        report["sessions"][t["name"]] = r
        print(f"  {r['status']} (exit code {r['exit_code']}), output {r['output']}")
    done = [s["output"] for s in report["sessions"].values() if s["status"] == "ended"]
    if args.timeline and done:
        sources = []
        for p in done:
            with open(p, encoding="utf-8") as f:
                sources.append((p, f.read().splitlines()))
        cs.write(observe.timeline(sources, cs.edid_names(args.data)), args.timeline)
        report["timeline"] = args.timeline
    out = os.path.join(args.output, f"{campaign['name']}.ours.run.json")
    cs.write(report, out)
    print(f"observe_ours: report {out}")
    return 0 if len(done) == len(todo) else 2


if __name__ == "__main__":
    sys.exit(main())
