"""Is main's `ci` red, since which merges, and the issue that says so (#7891).

    python tools/release/main_red.py status [--repo OWNER/NVForever]
    python tools/release/main_red.py alarm   --repo OWNER/NVForever

Main has no merge queue ([documented: GitHub Docs, "Managing a merge queue"] a queue needs
a repository owned by an organization) and cannot require branches to be up to date (about
114 merges a day against a 40-minute check), so two pull requests that each passed can
break main together. This is what stands in for the queue:

- `status`, before merging anything: prints `main: green`, `main: red` or `main: unknown`
  with the run judged, and when red the last green commit and main's first-parent commits
  since it (the merges one of which broke it). Exit code 0 green, 1 red, 3 unknown.
  **While main is red only the fix is merged** (CLAUDE.md, "Pull requests").
- `alarm`, from `.github/workflows/main-red.yml` after each `ci` run on main: opens the
  issue "CI: main is red …" on the first red run (one issue while it stays red; later red
  runs add a comment) and closes it with a comment on the next green one.

What is judged: the newest *completed* `ci` run for a push to main that ended in success or
failure. Cancelled runs say nothing (a newer push replaces a run still waiting, #7890), and
a docs-only push starts none.

GitHub is read through the `gh` CLI (GH_TOKEN) and the history through `git`, from the
repository root. Standard library only. The pure parts are tested in tests/test_main_red.py.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from dataclasses import dataclass

TITLE = "CI: main is red"
# A run with one of these conclusions is a verdict; anything else (cancelled, skipped,
# neutral, stale, action_required) is not.
RED = {"failure", "timed_out", "startup_failure"}
GREEN = {"success"}
MOST_COMMITS = 120


@dataclass
class State:
    colour: str  # "green", "red" or "unknown"
    run: dict | None = None  # the run judged (the newest verdict)
    first_red: dict | None = None  # the oldest red run after the last green one
    last_green: dict | None = None


def judge(runs: list[dict]) -> State:
    """`runs`: completed `ci` runs for pushes to main, newest first."""
    verdicts = [r for r in runs if r.get("conclusion") in RED | GREEN]
    if not verdicts:
        return State("unknown")
    newest = verdicts[0]
    if newest["conclusion"] in GREEN:
        return State("green", newest, None, newest)
    first_red = newest
    last_green = None
    for r in verdicts[1:]:
        if r["conclusion"] in GREEN:
            last_green = r
            break
        first_red = r
    return State("red", newest, first_red, last_green)


def short(sha: str) -> str:
    return sha[:10]


def red_text(state: State, failed_jobs: list[str], commits: list[tuple[str, str]], repo: str) -> str:
    """The issue's body (and the comment on a later red run)."""
    run = state.run
    out = [f"`ci` failed on main at `{short(run['head_sha'])}`: {run['html_url']}", ""]
    if failed_jobs:
        out += ["Failed jobs: " + ", ".join(failed_jobs) + ".", ""]
    if state.last_green:
        g = state.last_green
        out += [f"Last green run: `{short(g['head_sha'])}` ({g['html_url']}).", ""]
        if commits:
            out += [f"Main's first-parent commits since then ({len(commits)}), newest first; one of them, or two "
                    "of them together, broke it:", ""]
            out += [f"- {short(sha)} {subject}" for sha, subject in commits[:MOST_COMMITS]]
            if len(commits) > MOST_COMMITS:
                out.append(f"- and {len(commits) - MOST_COMMITS} more")
            out.append("")
    else:
        out += ["No green run is among the recent ones, so the range of merges is not known.", ""]
    out += ["**While this issue is open, only the fix is merged** (CLAUDE.md, \"Pull requests\"; "
            f"`python tools/release/main_red.py status --repo {repo}`). It closes itself on the next green run."]
    return "\n".join(out) + "\n"


def status_lines(state: State, commits: list[tuple[str, str]]) -> list[str]:
    if state.colour == "unknown":
        return ["main: unknown (no finished ci run for a push to main among the recent ones)"]
    run = state.run
    out = [f"main: {state.colour} at {short(run['head_sha'])} ({run['html_url']})"]
    if state.colour == "red":
        if state.last_green:
            out.append(f"last green: {short(state.last_green['head_sha'])}; first-parent commits since ({len(commits)}):")
            out += [f"  {short(sha)} {subject}" for sha, subject in commits[:MOST_COMMITS]]
        out.append("merge only the fix until main is green again")
    return out


def alarm_plan(state: State, open_issue: int | None) -> str:
    """What `alarm` does: "open", "comment", "close" or "nothing"."""
    if state.colour == "red":
        return "comment" if open_issue else "open"
    if state.colour == "green" and open_issue:
        return "close"
    return "nothing"


# ---------------------------------------------------------------- the I/O around them

def gh(*args: str) -> str:
    p = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        sys.stderr.write(p.stderr)
        raise SystemExit(f"gh {' '.join(args[:3])} failed")
    return p.stdout


def recent_runs(repo: str) -> list[dict]:
    path = f"repos/{repo}/actions/workflows/ci.yml/runs?branch=main&event=push&status=completed&per_page=100"
    return json.loads(gh("api", path)).get("workflow_runs", [])


def failed_jobs(repo: str, run_id: int) -> list[str]:
    jobs = json.loads(gh("api", f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")).get("jobs", [])
    return [j["name"] for j in jobs if j.get("conclusion") in RED and j["name"] != "ci"]


def commits_since(green: str, red: str) -> list[tuple[str, str]]:
    """Main's first-parent commits after `green` up to `red`; empty when git cannot say
    (a shallow checkout, a commit not fetched)."""
    p = subprocess.run(["git", "log", "--first-parent", "--format=%H%x1f%s", f"{green}..{red}"],
                       capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        return []
    return [tuple(line.split("\x1f", 1)) for line in p.stdout.splitlines() if "\x1f" in line]


def open_alarm(repo: str) -> int | None:
    found = json.loads(gh("issue", "list", "--repo", repo, "--state", "open", "--search", f'"{TITLE}" in:title',
                          "--json", "number,title", "--limit", "20"))
    numbers = [i["number"] for i in found if i["title"].startswith(TITLE)]
    return min(numbers) if numbers else None


def default_repo() -> str:
    return gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner").strip()


def gathered(repo: str) -> tuple[State, list[tuple[str, str]]]:
    state = judge(recent_runs(repo))
    commits = []
    if state.colour == "red" and state.last_green:
        commits = commits_since(state.last_green["head_sha"], state.run["head_sha"])
    return state, commits


def cmd_status(a: argparse.Namespace) -> int:
    state, commits = gathered(a.repo or default_repo())
    print("\n".join(status_lines(state, commits)))
    return {"green": 0, "red": 1, "unknown": 3}[state.colour]


def cmd_alarm(a: argparse.Namespace) -> int:
    state, commits = gathered(a.repo)
    issue = open_alarm(a.repo)
    plan = alarm_plan(state, issue)
    print(f"main: {state.colour}; alarm: {plan}" + (f" (#{issue})" if issue else ""))
    if plan in ("open", "comment"):
        body = red_text(state, failed_jobs(a.repo, state.run["id"]), commits, a.repo)
        if plan == "open":
            title = f"{TITLE} since {short(state.first_red['head_sha'])}"
            print(gh("issue", "create", "--repo", a.repo, "--title", title, "--label", "github_actions",
                     "--body", body).strip())
        else:
            gh("issue", "comment", str(issue), "--repo", a.repo, "--body", "Still red.\n\n" + body)
    elif plan == "close":
        run = state.run
        gh("issue", "close", str(issue), "--repo", a.repo, "--comment",
           f"Green again at `{short(run['head_sha'])}`: {run['html_url']}")
    return 0


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    p = argparse.ArgumentParser(prog="main_red", description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("status")
    s.add_argument("--repo", help="OWNER/NAME (default: this checkout's repository)")
    s.set_defaults(fn=cmd_status)
    s = sub.add_parser("alarm")
    s.add_argument("--repo", required=True)
    s.set_defaults(fn=cmd_alarm)
    a = p.parse_args(argv)
    return a.fn(a)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
