"""The scheduled run of every scenario against main's head (#7892).

CI has no game data, so nothing there runs a scenario; a branch's own run takes only the
scenarios its changed paths call for. This is the run of all of them on main as a whole,
on a machine with game data:

  python tools/smoke/main_run.py --worktree <folder> --state <folder> --data <Data>
         [--rev origin/main] [--area AREA…] [--slots N] [--no-build] [--no-rerun]
         [--report --issue-repo OWNER/NAME [--log-issue N]]

1. `--worktree`: a checkout this command owns (made when missing, a detached worktree of
   the repository the command was started from). It is put at `--rev` and both programs
   are built there with `--release --locked`, so the exe judged is the commit named.
2. That checkout's own `python tools/smoke run --all` (or `--area`), logs under
   `<state>/runs/<sha>/logs`.
3. The result is compared with the last recorded run of the same selection
   (`<state>/runs.jsonl`): a scenario that fails now and did not then is **new**.
4. New failures run once more, one game on the machine at a time (`--slots 1`): one that
   passes then is reported as **flaky**, not as broken.
5. `<state>/runs/<sha>/report.md` names the new failures, the first-parent commits of
   main since the compared run and, per failure, the ones among them that changed a file
   the scenario's `paths` name. With `--report` the same text becomes an issue when there
   is a new failure, and a one-line summary a comment on `--log-issue`.

Exit code: 0 no new failure, 1 new failures, 2 the run could not be made (build, git).
`--state` is outside the repository: it holds game logs. Nothing here writes to a
repository on GitHub without `--report`.
"""
from __future__ import annotations

import argparse
import datetime
import json
import os
import re
import subprocess
import sys
from dataclasses import asdict, dataclass, field
from pathlib import Path

from .choose import matches
from .scenarios import load

EXE = "nvforever.exe" if os.name == "nt" else "nvforever"
TOOL = "fnvtool.exe" if os.name == "nt" else "fnvtool"
# An issue body may hold 65,536 characters; the lists are cut well short of it.
MOST_ROWS = 60
MOST_COMMITS = 150


@dataclass
class Record:
    """One run as runs.jsonl keeps it."""
    sha: str
    when: str
    selection: str  # "all" or "area:a,b"
    counts: dict[str, int] = field(default_factory=dict)
    failed: list[str] = field(default_factory=list)  # FAIL after the rerun
    flaky: list[str] = field(default_factory=list)  # FAIL, then PASS alone
    skipped: list[str] = field(default_factory=list)


@dataclass
class Compared:
    new: list[str]  # fail now, did not in the compared run (or were not in it)
    still: list[str]  # failed in both
    fixed: list[str]  # failed then, pass now
    newly_skipped: list[str]  # ran then, SKIP now: a check that went quiet


def statuses(rows: list[dict]) -> dict[str, str]:
    return {r["scenario"]: r["status"] for r in rows}


def compare(now: dict[str, str], before: Record | None) -> Compared:
    """`now`: scenario -> status of this run. With no earlier run every failure is new."""
    failed = sorted(n for n, s in now.items() if s == "FAIL")
    skipped = sorted(n for n, s in now.items() if s == "SKIP")
    was_failed = set(before.failed) if before else set()
    was_skipped = set(before.skipped) if before else set(skipped)
    return Compared(
        new=[n for n in failed if n not in was_failed],
        still=[n for n in failed if n in was_failed],
        fixed=sorted(n for n in was_failed if now.get(n) in ("PASS", "KNOWN")),
        newly_skipped=[n for n in skipped if n not in was_skipped],
    )


def last_record(path: Path, selection: str) -> Record | None:
    """The newest record of the same selection; a damaged line is passed over."""
    found = None
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in lines:
        try:
            r = Record(**json.loads(line))
        except (ValueError, TypeError):
            continue
        if r.selection == selection:
            found = r
    return found


def scrub(text: str, private: list[str]) -> str:
    """Log text fit for a public issue: this machine's folders become names.

    `private`: (folder, name) pairs as "folder=name". Matching ignores case and the kind
    of slash, as Windows paths do in logs."""
    for pair in private:
        folder, _, name = pair.partition("=")
        if not folder:
            continue
        pattern = r"[\\/]".join(re.escape(part) for part in re.split(r"[\\/]", folder.rstrip("\\/")))
        text = re.sub(pattern, lambda _m, n=name: n, text, flags=re.IGNORECASE)
    return text


def suspects(paths: list[str], commits: list[tuple[str, str, list[str]]]) -> list[tuple[str, str]]:
    """The commits (sha, subject, files) that changed a file the scenario's `paths` name."""
    return [(sha, subject) for sha, subject, files in commits if any(matches(f, paths) for f in files)]


def render(rec: Record, cmp: Compared, before: Record | None, rows: list[dict],
           commits: list[tuple[str, str, list[str]]], paths: dict[str, list[str]],
           private: list[str]) -> str:
    """The report: markdown, the same text for the file and the issue."""
    by_name = {r["scenario"]: r for r in rows}
    c = rec.counts
    out = [
        f"Smoke run of main at `{rec.sha[:10]}` ({rec.selection}), {rec.when}: "
        f"{c.get('PASS', 0)} passed, {c.get('FAIL', 0)} failed, {c.get('KNOWN', 0)} known failing, "
        f"{c.get('SKIP', 0)} skipped.",
        "",
        (f"Compared with the run at `{before.sha[:10]}` ({before.when})." if before
         else "No earlier run of this selection is recorded: every failure counts as new."),
        "",
        f"## New failures ({len(cmp.new)})",
        "",
    ]
    if not cmp.new:
        out.append("None.")
    for name in cmp.new[:MOST_ROWS]:
        out.append(f"- **{name}**")
        for f in by_name.get(name, {}).get("failures", [])[:4]:
            if not f.get("known"):
                detail = scrub(str(f.get("detail", "")), private).replace("\n", " ")[:300]
                out.append(f"  - {f.get('what')}: `{f.get('label') or ''}` {detail}".rstrip())
        named = suspects(paths.get(name, []), commits)
        if named:
            out.append("  - changed its paths since the compared run: "
                       + ", ".join(f"{sha[:10]} ({subject[:70]})" for sha, subject in named[:6])
                       + (f" and {len(named) - 6} more" if len(named) > 6 else ""))
        elif commits:
            out.append("  - no commit since the compared run changed a file its `paths` name")
    if len(cmp.new) > MOST_ROWS:
        out.append(f"- and {len(cmp.new) - MOST_ROWS} more (summary.json has them all)")
    for title, names in (("Flaky: failed, then passed alone", rec.flaky),
                         ("Still failing", cmp.still),
                         ("Skipped now, ran before", cmp.newly_skipped),
                         ("Fixed since the compared run", cmp.fixed)):
        if names:
            out += ["", f"## {title} ({len(names)})", "",
                    ", ".join(names[:MOST_ROWS]) + (" …" if len(names) > MOST_ROWS else "")]
    if before and commits:
        out += ["", f"## Main since the compared run ({len(commits)} first-parent commits)", ""]
        out += [f"- {sha[:10]} {subject}" for sha, subject, _ in commits[:MOST_COMMITS]]
        if len(commits) > MOST_COMMITS:
            out.append(f"- and {len(commits) - MOST_COMMITS} more")
    return "\n".join(out) + "\n"


def one_line(rec: Record, cmp: Compared) -> str:
    c = rec.counts
    return (f"`{rec.sha[:10]}` {rec.when} ({rec.selection}): {c.get('PASS', 0)} passed, {c.get('FAIL', 0)} failed "
            f"({len(cmp.new)} new, {len(rec.flaky)} flaky), {c.get('KNOWN', 0)} known failing, {c.get('SKIP', 0)} skipped.")


# --- the parts that touch the machine -----------------------------------------------------


class Stop(Exception):
    """The run could not be made."""


def sh(cmd: list[str], cwd: Path, say, check: bool = True, quiet: bool = False) -> subprocess.CompletedProcess:
    say("$ " + subprocess.list2cmdline(cmd))
    r = subprocess.run(cmd, cwd=cwd, text=True, encoding="utf-8", errors="replace",
                       capture_output=quiet)
    if check and r.returncode != 0:
        raise Stop(f"{cmd[0]} {cmd[1] if len(cmd) > 1 else ''} failed with exit code {r.returncode}"
                   + (f": {r.stderr.strip()[-400:]}" if quiet and r.stderr else ""))
    return r


def out_of(cmd: list[str], cwd: Path) -> str:
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        raise Stop(f"{subprocess.list2cmdline(cmd)}: {r.stderr.strip()}")
    return r.stdout


def checkout(source: Path, worktree: Path, rev: str, say) -> str:
    """Puts `worktree` at `rev` (fetched first) and returns the commit."""
    sh(["git", "fetch", "--quiet", "origin"], source, say)
    if not (worktree / ".git").exists():
        sh(["git", "worktree", "add", "--detach", str(worktree), rev], source, say)
    if out_of(["git", "status", "--porcelain", "--untracked-files=no"], worktree).strip():
        raise Stop(f"{worktree} has uncommitted changes; this command only uses a checkout nobody edits")
    sh(["git", "checkout", "--quiet", "--detach", rev], worktree, say)
    return out_of(["git", "rev-parse", "HEAD"], worktree).strip()


def commits_between(worktree: Path, old: str, new: str) -> list[tuple[str, str, list[str]]]:
    """Main's first-parent commits after `old` up to `new`, newest first, each with the
    files it changed against its first parent. Empty when `old` is not an ancestor."""
    try:
        log = out_of(["git", "log", "--first-parent", "-m", "--name-only", "--format=%x01%H%x02%s",
                      f"{old}..{new}"], worktree)
    except Stop:
        return []
    out = []
    for block in log.split("\x01")[1:]:
        head, _, rest = block.partition("\n")
        sha, _, subject = head.partition("\x02")
        out.append((sha, subject, [f for f in rest.splitlines() if f.strip()]))
    return out


def smoke(worktree: Path, out: Path, a, selection: list[str], say, extra: list[str] = ()) -> list[dict]:
    """One `tools/smoke run` of the worktree's own runner; its summary.json rows."""
    out.mkdir(parents=True, exist_ok=True)
    summary = out / "summary.json"
    summary.unlink(missing_ok=True)
    cmd = [sys.executable, str(worktree / "tools" / "smoke"), "run", *selection,
           "--exe", str(worktree / "engine" / "target" / "release" / EXE),
           "--fnvtool", str(worktree / "target" / "release" / TOOL),
           "--data", a.data, "--out", str(out), *extra]
    if a.slots:
        cmd += ["--slots", str(a.slots)]
    sh(cmd, worktree, say, check=False)
    try:
        return json.loads(summary.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise Stop(f"the smoke run left no summary.json in {out}: {e}") from e


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="main_run", description=__doc__.split("\n\n")[0])
    p.add_argument("--worktree", type=Path, required=True, help="the checkout this command owns")
    p.add_argument("--state", type=Path, required=True, help="records and logs, outside any repository")
    p.add_argument("--data", default=os.environ.get("NVF_DATA") or os.environ.get("FNVLAB_DATA_DIR"),
                   help="game Data folder (default NVF_DATA or FNVLAB_DATA_DIR)")
    p.add_argument("--rev", default="origin/main")
    p.add_argument("--area", nargs="+", metavar="AREA", help="only these areas (default: every scenario)")
    p.add_argument("--slots", type=int, default=None, help="games at once (the runner's --slots)")
    p.add_argument("--no-build", action="store_true", help="the programs in the worktree are already built at --rev")
    p.add_argument("--no-rerun", action="store_true", help="do not run new failures a second time")
    p.add_argument("--report", action="store_true", help="open an issue for new failures (needs --issue-repo)")
    p.add_argument("--issue-repo", metavar="OWNER/NAME")
    p.add_argument("--log-issue", type=int, metavar="N", help="with --report: comment each run's line on this issue")
    return p


def main(argv=None, say=None) -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    a = parser().parse_args(argv)
    say = say or (lambda s: print(s, flush=True))
    if not a.data:
        print("main_run: no game Data folder (--data, NVF_DATA or FNVLAB_DATA_DIR)", file=sys.stderr)
        return 2
    if a.report and not a.issue_repo:
        print("main_run: --report needs --issue-repo", file=sys.stderr)
        return 2
    source = Path(__file__).resolve().parents[3]
    worktree, state = a.worktree.resolve(), a.state.resolve()
    selection = ["--area", *a.area] if a.area else ["--all"]
    label = "area:" + ",".join(sorted(a.area)) if a.area else "all"
    try:
        sha = checkout(source, worktree, a.rev, say)
        if not a.no_build:
            sh(["cargo", "build", "--release", "--locked", "-p", "nvforever"], worktree / "engine", say)
            sh(["cargo", "build", "--release", "--locked", "-p", "fnvtool"], worktree, say)
        run_dir = state / "runs" / sha
        rows = smoke(worktree, run_dir / "logs", a, selection, say)
        now = statuses(rows)
        before = last_record(state / "runs.jsonl", label)
        cmp = compare(now, before)
        flaky: list[str] = []
        if cmp.new and not a.no_rerun:
            say(f"main_run: {len(cmp.new)} new failures; running them again, one game at a time")
            again = statuses(smoke(worktree, run_dir / "rerun", a, ["--only", *cmp.new], say, ["--slots", "1"]))
            flaky = sorted(n for n in cmp.new if again.get(n) in ("PASS", "KNOWN"))
            for n in flaky:
                now[n] = "PASS"
            cmp = compare(now, before)
        counts = {k: sum(1 for s in now.values() if s == k) for k in ("PASS", "FAIL", "KNOWN", "SKIP")}
        rec = Record(sha, datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"), label, counts,
                     sorted(n for n, s in now.items() if s == "FAIL"), flaky,
                     sorted(n for n, s in now.items() if s == "SKIP"))
        commits = commits_between(worktree, before.sha, sha) if before else []
        suite = load(worktree / "tools" / "smoke" / "scenarios")
        private = [f"{a.data}=<Data>", f"{state}=<state>", f"{worktree}=<checkout>", f"{Path.home()}=<home>"]
        report = render(rec, cmp, before, rows, commits, {s.name: s.paths for s in suite.scenarios}, private)
        (run_dir / "report.md").write_text(report, encoding="utf-8")
        with (state / "runs.jsonl").open("a", encoding="utf-8") as f:
            f.write(json.dumps(asdict(rec)) + "\n")
        say(f"main_run: {one_line(rec, cmp)}")
        say(f"main_run: report in {run_dir / 'report.md'}")
        if a.report:
            publish(a, rec, cmp, run_dir / "report.md", worktree, say)
        return 1 if cmp.new else 0
    except Stop as e:
        print(f"main_run: {e}", file=sys.stderr)
        return 2


def publish(a, rec: Record, cmp: Compared, report: Path, cwd: Path, say) -> None:
    """The issue for new failures and the line on the log issue. A failure here is said,
    not raised: the record and the report file are already written."""
    try:
        if cmp.new:
            title = f"Smoke on main: {len(cmp.new)} scenario{'s' if len(cmp.new) != 1 else ''} newly fail at {rec.sha[:10]}"
            sh(["gh", "issue", "create", "--repo", a.issue_repo, "--title", title, "--label", "bug",
                "--body-file", str(report)], cwd, say)
        if a.log_issue:
            sh(["gh", "issue", "comment", str(a.log_issue), "--repo", a.issue_repo, "--body", one_line(rec, cmp)],
               cwd, say, quiet=True)
    except (Stop, OSError) as e:
        say(f"main_run: not published: {e}")
