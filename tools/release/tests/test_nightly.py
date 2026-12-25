"""Tests for tools/release/nightly.py (#7279): the nightly gate's rules, build ids,
generated notes and retention. No network and no git: only the pure parts."""

import datetime as dt
import re
import sys
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "release"))

import nightly  # noqa: E402

REPO = "LootJunkieAzza/NVForever"
A = "a" * 40
B = "b" * 40


class CiIgnores(unittest.TestCase):
    def test_docs_and_markdown_are_left_out(self):
        for p in ["docs/status.md", "docs/design/x.png", "README.md", "crates/fnv-esm/NOTES.md"]:
            self.assertTrue(nightly.ci_ignores(p), p)

    def test_code_and_tool_markdown_count(self):
        for p in ["crates/fnv-esm/src/lib.rs", "Cargo.lock", ".github/workflows/ci.yml",
                  "tools/release/notes/v0.9.2.md", "crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md"]:
            self.assertFalse(nightly.ci_ignores(p), p)

    def test_matches_ci_yml_push_paths(self):
        # The function mirrors ci.yml's filter; a change there must change it too.
        text = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        m = re.search(r"^\s*paths:\s*(\[.*\])\s*$", text, re.M)
        self.assertIsNotNone(m)
        self.assertEqual(
            m.group(1),
            '["**", "!docs/**", "!**/*.md", "tools/**/*.md", "crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md"]',
            "ci.yml's push.paths changed: update nightly.ci_ignores to match",
        )


class BuildId(unittest.TestCase):
    def test_first_of_the_day(self):
        self.assertEqual(nightly.build_id(dt.date(2026, 12, 12), ["nightly-20261211.1"]), "20261212.1")

    def test_next_of_the_same_day(self):
        tags = ["nightly-20261212.1", "nightly-20261212.3", "nightly-20261211.9", "v0.9.2"]
        self.assertEqual(nightly.build_id(dt.date(2026, 12, 12), tags), "20261212.4")

    def test_id_is_what_nvf_build_accepts(self):
        # crates/nvf-build: letters, digits and '.', at most 32 characters.
        bid = nightly.build_id(dt.date(2026, 1, 2), [])
        self.assertRegex(bid, r"^[A-Za-z0-9.]{1,32}$")


class CiResult(unittest.TestCase):
    def run_(self, status, conclusion, started, id_, name="ci"):
        return {"name": name, "status": status, "conclusion": conclusion, "started_at": started, "id": id_}

    def test_missing_pending_failure_success(self):
        self.assertEqual(nightly.ci_result([]), "missing")
        self.assertEqual(nightly.ci_result([self.run_("completed", "success", "t", 1, "core")]), "missing")
        self.assertEqual(nightly.ci_result([self.run_("in_progress", None, "t", 1)]), "pending")
        self.assertEqual(nightly.ci_result([self.run_("completed", "failure", "t", 1)]), "failure")
        self.assertEqual(nightly.ci_result([self.run_("completed", "cancelled", "t", 1)]), "failure")
        self.assertEqual(nightly.ci_result([self.run_("completed", "success", "t", 1)]), "success")

    def test_newest_run_wins(self):
        runs = [self.run_("completed", "failure", "2026-12-12T01:00:00Z", 1),
                self.run_("completed", "success", "2026-12-12T02:00:00Z", 2)]
        self.assertEqual(nightly.ci_result(runs), "success")
        self.assertEqual(nightly.ci_result(list(reversed(runs))), "success")


class PickCommit(unittest.TestCase):
    def test_green_head_is_built(self):
        self.assertEqual(nightly.pick_commit([("h", "success"), ("x", "success")]), ("h", "h", []))

    def test_docs_only_head_builds_the_head(self):
        commits = [("h", "docs"), ("d", "docs"), ("c", "success"), ("x", "failure")]
        self.assertEqual(nightly.pick_commit(commits), ("h", "c", []))

    def test_cancelled_or_running_head_falls_back_to_the_newest_green(self):
        commits = [("h", "pending"), ("g", "missing"), ("d", "docs"), ("c", "success")]
        build, judged, over = nightly.pick_commit(commits)
        self.assertEqual((build, judged), ("d", "c"))
        self.assertEqual(over, [("h", "pending"), ("g", "missing")])

    def test_a_red_head_falls_back_too(self):
        self.assertEqual(nightly.pick_commit([("h", "failure"), ("c", "success")])[:2], ("c", "c"))

    def test_nothing_green(self):
        self.assertEqual(nightly.pick_commit([("h", "docs"), ("c", "failure")]), (None, None, []))
        self.assertEqual(nightly.pick_commit([]), (None, None, []))


class Releases(unittest.TestCase):
    def rel(self, tag, created, body=""):
        return {"tag_name": tag, "created_at": created, "body": body}

    def test_newest_and_its_commit(self):
        rs = [self.rel("nightly-20261210.1", "2026-12-10T04:30:00Z", f"x\n<!-- nvf-commit: {A} -->\n"),
              self.rel("nightly-20261211.1", "2026-12-11T04:30:00Z", f"<!-- nvf-commit: {B} -->"),
              self.rel("readme", "2026-12-12T00:00:00Z")]
        newest = nightly.newest_nightly(rs)
        self.assertEqual(newest["tag_name"], "nightly-20261211.1")
        self.assertEqual(nightly.built_commit(newest), B)
        self.assertIsNone(nightly.built_commit(None))
        self.assertIsNone(nightly.built_commit(self.rel("nightly-x", "t", "no marker")))
        self.assertIsNone(nightly.newest_nightly([]))

    def test_keeps_the_newest_seven(self):
        rs = [self.rel(f"nightly-202612{d:02}.1", f"2026-12-{d:02}T04:00:00Z") for d in range(1, 11)]
        rs.append(self.rel("something-else", "2026-11-01T00:00:00Z"))
        self.assertEqual(nightly.to_delete(rs, 7), ["nightly-20261203.1", "nightly-20261202.1", "nightly-20261201.1"])
        self.assertEqual(nightly.to_delete(rs[:5], 7), [])


class Notes(unittest.TestCase):
    LOG = [
        (A, "Merge pull request #7281 from LootJunkieAzza/claude/nightly-build-identity",
         "Build identity: stable or nightly\n\nmore text"),
        (B, "Fix the pause menu (#7300)", ""),
        ("c" * 40, "Merge upstream main 41b2de119", ""),
        ("d" * 40, "Release v0.9.2", ""),
    ]

    def test_change_lines(self):
        lines = nightly.change_lines(self.LOG, REPO)
        self.assertEqual(lines, [
            f"- Build identity: stable or nightly ([#7281](https://github.com/{REPO}/pull/7281))",
            f"- Fix the pause menu ([#7300](https://github.com/{REPO}/pull/7300))",
            f"- Release v0.9.2 ([ddddddddd](https://github.com/{REPO}/commit/{'d' * 40}))",
        ])

    def test_body_has_both_sections_and_the_marker(self):
        text = nightly.notes_text(A, REPO, ["- one"], "v0.9.2", ["- one", "- two"])
        self.assertIn("These are not release notes", text)
        self.assertIn("## Since the previous nightly\n\n- one\n", text)
        self.assertIn("## Since v0.9.2\n\n- one\n- two\n", text)
        self.assertEqual(nightly.built_commit({"body": text}), A)

    def test_first_nightly_has_no_previous_section(self):
        text = nightly.notes_text(A, REPO, None, "v0.9.2", [])
        self.assertNotIn("previous nightly", text)
        self.assertIn("## Since v0.9.2\n\n- (no changes)", text)

    def test_long_lists_are_cut(self):
        lines = [f"- {i}" for i in range(nightly.MAX_LINES + 5)]
        out = nightly.capped(lines)
        self.assertEqual(len(out), nightly.MAX_LINES + 1)
        self.assertEqual(out[-1], "- … and 5 more")


class ProfilerPrefix(unittest.TestCase):
    """The Profiler builds (#8602) share NVForever-Nightly's releases with the nightlies and
    must never be mistaken for them, in either direction."""

    P = nightly.PROFILER_PREFIX

    def rel(self, tag, created, body=""):
        return {"tag_name": tag, "created_at": created, "body": body}

    def mixed(self):
        return [self.rel("nightly-20261210.1", "2026-12-10T04:00:00Z", f"<!-- nvf-commit: {A} -->"),
                self.rel("profiler-20261211.1", "2026-12-11T05:00:00Z", f"<!-- nvf-commit: {B} -->"),
                self.rel("nightly-20261212.1", "2026-12-12T04:00:00Z"),
                self.rel("profiler-20261209.1", "2026-12-09T05:00:00Z")]

    def test_defaults_are_the_nightly_prefix(self):
        self.assertEqual(nightly.TAG_PREFIX, "nightly-")
        self.assertEqual(self.P, "profiler-")
        rs = self.mixed()
        self.assertEqual(nightly.newest_nightly(rs)["tag_name"], "nightly-20261212.1")
        self.assertEqual(nightly.newest_nightly(rs, nightly.TAG_PREFIX)["tag_name"], "nightly-20261212.1")

    def test_newest_of_each_kind(self):
        rs = self.mixed()
        self.assertEqual(nightly.newest_nightly(rs, self.P)["tag_name"], "profiler-20261211.1")
        self.assertEqual(nightly.built_commit(nightly.newest_nightly(rs, self.P)), B)
        self.assertIsNone(nightly.newest_nightly([r for r in rs if r["tag_name"].startswith("nightly-")], self.P))
        self.assertIsNone(nightly.newest_nightly([r for r in rs if r["tag_name"].startswith("profiler-")][:0], self.P))

    def test_build_ids_count_their_own_kind_only(self):
        tags = ["nightly-20261212.1", "nightly-20261212.2", "profiler-20261212.1"]
        day = dt.date(2026, 12, 12)
        self.assertEqual(nightly.build_id(day, tags), "20261212.3")
        self.assertEqual(nightly.build_id(day, tags, self.P), "20261212.2")
        self.assertEqual(nightly.build_id(day, ["nightly-20261212.1"], self.P), "20261212.1")
        self.assertEqual(nightly.build_id(day, ["profiler-20261212.4"]), "20261212.1")

    def test_prune_never_crosses_kinds(self):
        rs = [self.rel(f"profiler-202612{d:02}.1", f"2026-12-{d:02}T05:00:00Z") for d in range(1, 7)]
        rs += [self.rel(f"nightly-202612{d:02}.1", f"2026-12-{d:02}T04:00:00Z") for d in range(1, 11)]
        self.assertEqual(nightly.to_delete(rs, 4, self.P), ["profiler-20261202.1", "profiler-20261201.1"])
        self.assertEqual(nightly.to_delete(rs, 7), ["nightly-20261203.1", "nightly-20261202.1", "nightly-20261201.1"])
        self.assertEqual(nightly.to_delete(rs[:6], 4), [])

    def test_profiler_notes(self):
        text = nightly.notes_text(A, REPO, ["- one"], "v0.9.2", ["- one", "- two"], self.P)
        self.assertIn("Profiler build of `main`", text)
        self.assertIn("Tracy-instrumented", text)
        self.assertIn("Automatic reports are off", text)
        self.assertIn("## Since the previous profiler build\n\n- one\n", text)
        self.assertIn("## Since v0.9.2\n\n- one\n- two\n", text)
        self.assertNotIn("nightly", text)
        self.assertEqual(nightly.built_commit({"body": text}), A)
        first = nightly.notes_text(A, REPO, None, None, [], self.P)
        self.assertNotIn("Since the previous", first)

    def test_nightly_notes_are_unchanged_by_the_prefix_argument(self):
        args = (A, REPO, ["- one"], "v0.9.2", ["- one", "- two"])
        text = nightly.notes_text(*args)
        self.assertEqual(text, nightly.notes_text(*args, nightly.TAG_PREFIX))
        self.assertIn("Experimental build of `main`", text)
        self.assertIn("## Since the previous nightly", text)
        self.assertNotIn("profiler", text.lower())

    def test_the_commands_take_the_prefix(self):
        import argparse  # noqa: F401  (the parser is built inside main)
        seen = {}
        with mock.patch.dict(nightly.__dict__, {
                "cmd_gate": lambda a: seen.update(gate=a.prefix) or 0,
                "cmd_notes": lambda a: seen.update(notes=a.prefix) or 0,
                "cmd_prune": lambda a: seen.update(prune=a.prefix) or 0}):
            nightly.main(["gate", "--repo", "o/r", "--nightly-repo", "o/n", "--prefix", "profiler-"])
            nightly.main(["notes", "--repo", "o/r", "--head", A, "--out", "x", "--prefix", "profiler-"])
            nightly.main(["prune", "--nightly-repo", "o/n", "--keep", "4", "--prefix", "profiler-"])
            self.assertEqual(seen, {"gate": "profiler-", "notes": "profiler-", "prune": "profiler-"})
            seen.clear()
            nightly.main(["gate", "--repo", "o/r", "--nightly-repo", "o/n"])
            nightly.main(["prune", "--nightly-repo", "o/n"])
            self.assertEqual(seen, {"gate": "nightly-", "prune": "nightly-"})
        with self.assertRaises(SystemExit):
            nightly.main(["prune", "--nightly-repo", "o/n", "--prefix", "other-"])


class Workflow(unittest.TestCase):
    TEXT = (ROOT / ".github" / "workflows" / "nightly.yml").read_text(encoding="utf-8")

    def test_only_publish_sees_the_token(self):
        jobs = re.split(r"^  (?=[a-z-]+:\n)", self.TEXT.split("\njobs:\n", 1)[1], flags=re.M)
        holders = [j.split(":", 1)[0] for j in jobs if "NIGHTLY_PUBLISH_TOKEN" in j]
        self.assertEqual(holders, ["publish"])

    def test_publish_runs_this_workflows_scripts(self):
        # The built commit may predate tools/release/nightly.py; publish checks out its own.
        publish = self.TEXT.split("\n  publish:\n", 1)[1]
        self.assertNotIn("ref:", publish)

    def test_builds_carry_the_nightly_identity(self):
        # build.yml sets NVF_CHANNEL/NVF_BUILD_ID/NVF_GIT_COMMIT from these (#7914).
        build = self.TEXT.split("\n  build:\n", 1)[1].split("\n  publish:\n", 1)[0]
        self.assertIn("      channel: nightly\n", build)
        self.assertIn("      build_id: ${{ needs.gate.outputs.build_id }}\n", build)
        self.assertIn("      git_commit: ${{ needs.gate.outputs.head }}\n", build)


if __name__ == "__main__":
    unittest.main()
