"""The nightly channel's publishing steps (docs/design/nightly-channel.md §4, §9; #7279).

`.github/workflows/nightly.yml` calls this three times:

    python tools/release/nightly.py gate  --repo OWNER/NVForever --nightly-repo OWNER/NVForever-Nightly
    python tools/release/nightly.py notes --head SHA [--previous SHA] --repo OWNER/NVForever --out notes.md
    python tools/release/nightly.py prune --nightly-repo OWNER/NVForever-Nightly --keep 7

- `gate` picks the commit to build: the newest commit of `main` whose `ci` passed, or the
  newest above it when everything between changes docs only (ci.yml's `push.paths` runs
  nothing for those); see `pick_commit` and §4. No nightly when that commit is the newest
  nightly's. It writes `publish`, `head` (the commit to build), `previous`, `build_id`
  and `judged` to $GITHUB_OUTPUT and says why in $GITHUB_STEP_SUMMARY.
- `notes` writes the release body: generated, never hand-written (§9).
- `prune` keeps the newest `--keep` nightly releases and deletes the rest with their tags.

Each takes `--prefix`: `nightly-` (the default) or `profiler-`, the Profiler builds that
.github/workflows/profiler.yml publishes into the same repository (#8602). The two kinds
are kept apart everywhere: a tag with the other prefix is never the newest, never counted
for a build id and never pruned.

It reads GitHub through the `gh` CLI (GH_TOKEN) and the history through `git`, run from
the repository root with full history. Standard library only. The pure parts (paths,
ids, check runs, notes, retention) are tested in tests/test_nightly.py.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import subprocess
import sys
from fnmatch import fnmatchcase

# The marker each nightly's body carries, so the next run knows which commit it was built
# from (the tag lives in the nightly repository, whose own commits are only its README).
MARKER = re.compile(r"<!--\s*nvf-commit:\s*([0-9a-f]{40})\s*-->")
TAG_PREFIX = "nightly-"
PROFILER_PREFIX = "profiler-"
# How far back the gate walks over docs-only commits before it gives up (§4).
WALK_LIMIT = 50
# The release body stays well under GitHub's limit; the since-stable list is cut here.
MAX_LINES = 300


def ci_ignores(path: str) -> bool:
    """True when ci.yml's `push.paths` leaves `path` out, so a push changing only such
    paths runs no `ci`. Mirrors: "**", "!docs/**", "!**/*.md", "tools/**/*.md",
    "crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md" (a later pattern wins)."""
    ignored = False
    if path.startswith("docs/"):
        ignored = True
    if path.endswith(".md"):
        ignored = True
    if path.startswith("tools/") and path.endswith(".md"):
        ignored = False
    if path == "crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md":
        ignored = False
    return ignored


def kind(prefix: str) -> str:
    """What a release with this tag prefix is called in the gate's messages."""
    return "profiler build" if prefix == PROFILER_PREFIX else "nightly"


def build_id(today: dt.date, tags: list[str], prefix: str = TAG_PREFIX) -> str:
    """`YYYYMMDD.N`: the UTC date, then one more than the builds of this prefix already made that day."""
    day = today.strftime("%Y%m%d")
    taken = [0]
    for t in tags:
        m = re.fullmatch(re.escape(prefix + day) + r"\.(\d+)", t)
        if m:
            taken.append(int(m.group(1)))
    return f"{day}.{max(taken) + 1}"


def ci_result(check_runs: list[dict]) -> str:
    """The newest `ci` check run's state: "success", "failure" (any other conclusion),
    "pending" (not finished) or "missing" (none)."""
    runs = [r for r in check_runs if r.get("name") == "ci"]
    if not runs:
        return "missing"
    newest = max(runs, key=lambda r: (r.get("started_at") or "", r.get("id") or 0))
    if newest.get("status") != "completed":
        return "pending"
    return "success" if newest.get("conclusion") == "success" else "failure"


def pick_commit(commits: list[tuple[str, str]]) -> tuple[str | None, str | None, list[tuple[str, str]]]:
    """Which commit tonight's nightly is built from, given `main`'s first-parent commits
    newest first, each with its state: "docs" (changes only paths ci.yml's push filter
    leaves out, so it has no `ci` of its own) or a `ci_result`.

    The newest commit whose `ci` passed is the one judged. The build is that commit, or the
    newest commit above it when everything between is docs only (the same code). Commits
    with `ci` failed, still running, cancelled or never run (a newer push on `main` cancels
    a queued run) are passed over. Returns (build, judged, passed over)."""
    for i, (sha, state) in enumerate(commits):
        if state != "success":
            continue
        top = i
        while top > 0 and commits[top - 1][1] == "docs":
            top -= 1
        return commits[top][0], sha, commits[:top]
    return None, None, []


def newest_nightly(releases: list[dict], prefix: str = TAG_PREFIX) -> dict | None:
    """The newest release whose tag starts with `prefix` (by creation time)."""
    ours = [r for r in releases if str(r.get("tag_name", "")).startswith(prefix)]
    return max(ours, key=lambda r: r.get("created_at") or "", default=None)


def built_commit(release: dict | None) -> str | None:
    if not release:
        return None
    m = MARKER.search(release.get("body") or "")
    return m.group(1) if m else None


def to_delete(releases: list[dict], keep: int, prefix: str = TAG_PREFIX) -> list[str]:
    """The tags of the releases with this prefix past the newest `keep`."""
    ours = [r for r in releases if str(r.get("tag_name", "")).startswith(prefix)]
    ours.sort(key=lambda r: r.get("created_at") or "", reverse=True)
    return [r["tag_name"] for r in ours[keep:]]


PR_MERGE = re.compile(r"^Merge pull request #(\d+) from \S+")
PR_SQUASH = re.compile(r"^(.*)\s\(#(\d+)\)$")


def change_lines(log: list[tuple[str, str, str]], repo: str) -> list[str]:
    """One Markdown bullet per first-parent commit (sha, subject, body), newest first:
    the pull request's title and link where the commit is a merge or squash of one."""
    out = []
    url = f"https://github.com/{repo}"
    for sha, subject, body in log:
        m = PR_MERGE.match(subject)
        if m:
            title = next((ln.strip() for ln in body.splitlines() if ln.strip()), subject)
            out.append(f"- {title} ([#{m.group(1)}]({url}/pull/{m.group(1)}))")
            continue
        m = PR_SQUASH.match(subject)
        if m:
            out.append(f"- {m.group(1)} ([#{m.group(2)}]({url}/pull/{m.group(2)}))")
            continue
        if subject.startswith("Merge "):  # merges of main into itself, upstream syncs
            continue
        out.append(f"- {subject} ([{sha[:9]}]({url}/commit/{sha}))")
    return out


def capped(lines: list[str], limit: int = MAX_LINES) -> list[str]:
    if len(lines) <= limit:
        return lines
    return lines[:limit] + [f"- … and {len(lines) - limit} more"]


def notes_text(head: str, repo: str, since_prev: list[str] | None, stable_tag: str | None,
               since_stable: list[str], prefix: str = TAG_PREFIX) -> str:
    short = head[:9]
    if prefix == PROFILER_PREFIX:
        parts = [
            f"Profiler build of `main` at [{short}](https://github.com/{repo}/commit/{head}): "
            "a Tracy-instrumented build for finding where the game spends its time, with tracy-capture "
            "beside it. These are not release notes; the next release's notes will cover these changes.",
            "",
            "Built by hand or weekly from the newest code and checked only by the automatic tests: it may "
            "crash or break saves, and it is slower than a release. Automatic reports are off in it. "
            f"Report problems at https://github.com/{repo}/issues and say which profiler build you ran.",
            "",
        ]
    else:
        parts = [
            f"Experimental build of `main` at [{short}](https://github.com/{repo}/commit/{head}). "
            "These are not release notes; the next release's notes will cover these changes.",
            "",
            "Built from the newest code once a day and checked only by the automatic tests: it may "
            "crash or break saves. Report problems at "
            f"https://github.com/{repo}/issues and say which nightly you ran.",
            "",
        ]
    if since_prev is not None:
        parts += ["## Since the previous profiler build" if prefix == PROFILER_PREFIX
                  else "## Since the previous nightly", ""]
        parts += capped(since_prev) if since_prev else ["- (no changes)"]
        parts.append("")
    if stable_tag:
        parts += [f"## Since {stable_tag}", ""]
        parts += capped(since_stable) if since_stable else ["- (no changes)"]
        parts.append("")
    parts.append(f"<!-- nvf-commit: {head} -->")
    return "\n".join(parts) + "\n"


# ---------------------------------------------------------------- the I/O around them

def run(*args: str) -> str:
    return subprocess.run(args, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def gh_json(path: str, allow_404: bool = False):
    p = subprocess.run(["gh", "api", path], capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        if allow_404 and "HTTP 404" in (p.stderr + p.stdout):
            return None
        sys.stderr.write(p.stderr)
        raise SystemExit(f"gh api {path} failed")
    return json.loads(p.stdout)


def releases_of(repo: str) -> list[dict]:
    return gh_json(f"repos/{repo}/releases?per_page=100", allow_404=True) or []


def first_parent_log(rev_range: str) -> list[tuple[str, str, str]]:
    raw = run("git", "log", "--first-parent", "--format=%H%x1f%s%x1f%b%x1e", rev_range)
    out = []
    for rec in raw.split("\x1e"):
        rec = rec.strip("\n")
        if rec:
            sha, subject, body = (rec.split("\x1f") + ["", ""])[:3]
            out.append((sha.strip(), subject, body))
    return out


def changed_paths(sha: str) -> list[str]:
    """The files `sha` changes against its first parent (a merge: what the merge brought)."""
    parents = run("git", "rev-list", "--parents", "-n", "1", sha).split()[1:]
    if not parents:
        return run("git", "ls-tree", "-r", "--name-only", sha).split("\n")
    return [p for p in run("git", "diff", "--no-renames", "--name-only", parents[0], sha).split("\n") if p]


def write_outputs(values: dict[str, str]) -> None:
    out = os.environ.get("GITHUB_OUTPUT")
    lines = "".join(f"{k}={v}\n" for k, v in values.items())
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(lines)
    sys.stdout.write(lines)


def summary(text: str) -> None:
    out = os.environ.get("GITHUB_STEP_SUMMARY")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(text + "\n")
    print(text)


def cmd_gate(a: argparse.Namespace) -> int:
    head = a.head or run("git", "rev-parse", "HEAD").strip()
    releases = releases_of(a.nightly_repo)
    prefix = a.prefix
    what = kind(prefix)
    newest = newest_nightly(releases, prefix)
    previous = built_commit(newest) or ""
    result = {"publish": "false", "head": head, "previous": previous, "build_id": "", "judged": ""}
    if previous == head and not a.force:
        summary(f"No {what}: `main` is still at {head[:9]}, the commit of {newest['tag_name']}.")
        write_outputs(result)
        return 0
    commits = []
    for sha in run("git", "rev-list", "--first-parent", f"--max-count={WALK_LIMIT}", head).split():
        paths = changed_paths(sha)
        docs_only = bool(paths) and all(ci_ignores(p) for p in paths)
        state = "docs" if docs_only else ci_result(
            (gh_json(f"repos/{a.repo}/commits/{sha}/check-runs?check_name=ci&per_page=100") or {}).get("check_runs", []))
        commits.append((sha, state))
        if state == "success":
            break
    build, judged, passed_over = pick_commit(commits)
    if build is None:
        summary(f"No {what}: no commit within the last {WALK_LIMIT} on `main` has a passing `ci`.")
        write_outputs(result)
        return 0
    result["head"], result["judged"] = build, judged
    if build == previous and not a.force:
        summary(f"No {what}: the newest buildable commit, {build[:9]}, is already {newest['tag_name']}.")
        write_outputs(result)
        return 0
    lines = [f"- {s[:9]}: {st}" for s, st in passed_over]
    note = ("\n\nNewer commits passed over (`ci` not passed on them):\n" + "\n".join(lines)) if lines else ""
    today = dt.datetime.now(dt.timezone.utc).date()
    result["build_id"] = build_id(today, [r.get("tag_name", "") for r in releases], prefix)
    result["publish"] = "true"
    summary(f"{what.capitalize()} {result['build_id']} from {build[:9]} (`main` is at {head[:9]}): "
            f"`ci` passed on {judged[:9]}.{note}")
    write_outputs(result)
    return 0


def cmd_notes(a: argparse.Namespace) -> int:
    since_prev = None
    known = bool(a.previous) and subprocess.run(
        ["git", "cat-file", "-e", f"{a.previous}^{{commit}}"], capture_output=True).returncode == 0
    if known:
        since_prev = change_lines(first_parent_log(f"{a.previous}..{a.head}"), a.repo)
    try:
        stable = run("git", "describe", "--tags", "--abbrev=0", "--match", "v*", a.head).strip()
    except subprocess.CalledProcessError:
        stable = ""
    since_stable = change_lines(first_parent_log(f"{stable}..{a.head}"), a.repo) if stable else []
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(notes_text(a.head, a.repo, since_prev, stable or None, since_stable, a.prefix))
    return 0


def cmd_prune(a: argparse.Namespace) -> int:
    for tag in to_delete(releases_of(a.nightly_repo), a.keep, a.prefix):
        print(f"deleting {tag}")
        run("gh", "release", "delete", tag, "--repo", a.nightly_repo, "--cleanup-tag", "--yes")
    return 0


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gate")
    g.add_argument("--repo", required=True)
    g.add_argument("--nightly-repo", required=True)
    g.add_argument("--head", help="the commit to judge (default: HEAD)")
    g.add_argument("--force", action="store_true", help="build even if the newest nightly has this commit")
    g.add_argument("--prefix", default=TAG_PREFIX, choices=(TAG_PREFIX, PROFILER_PREFIX), help="the kind of build")
    n = sub.add_parser("notes")
    n.add_argument("--repo", required=True)
    n.add_argument("--head", required=True)
    n.add_argument("--previous", default="")
    n.add_argument("--out", required=True)
    n.add_argument("--prefix", default=TAG_PREFIX, choices=(TAG_PREFIX, PROFILER_PREFIX), help="the kind of build")
    r = sub.add_parser("prune")
    r.add_argument("--nightly-repo", required=True)
    r.add_argument("--keep", type=int, default=7)
    r.add_argument("--prefix", default=TAG_PREFIX, choices=(TAG_PREFIX, PROFILER_PREFIX), help="the kind of build")
    a = p.parse_args(argv)
    return {"gate": cmd_gate, "notes": cmd_notes, "prune": cmd_prune}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
