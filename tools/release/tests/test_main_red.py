"""Tests for tools/release/main_red.py (#7891): which run is judged, since when main is
red, what the alarm does and what it writes. No network and no git here."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "release"))

import main_red as mr  # noqa: E402


def run(n: int, conclusion: str) -> dict:
    return {"id": n, "conclusion": conclusion, "head_sha": f"{n:040x}", "html_url": f"https://example.test/runs/{n}"}


class Judge(unittest.TestCase):
    def test_cancelled_runs_say_nothing(self):
        s = mr.judge([run(5, "cancelled"), run(4, "cancelled"), run(3, "success"), run(2, "failure")])
        self.assertEqual((s.colour, s.run["id"]), ("green", 3))

    def test_no_verdict_is_unknown(self):
        self.assertEqual(mr.judge([run(2, "cancelled"), run(1, "skipped")]).colour, "unknown")
        self.assertEqual(mr.judge([]).colour, "unknown")

    def test_red_names_the_first_red_run_and_the_last_green(self):
        s = mr.judge([run(9, "cancelled"), run(8, "failure"), run(7, "cancelled"), run(6, "timed_out"),
                      run(5, "success"), run(4, "failure"), run(3, "success")])
        self.assertEqual((s.colour, s.run["id"], s.first_red["id"], s.last_green["id"]), ("red", 8, 6, 5))

    def test_red_with_no_green_in_sight(self):
        s = mr.judge([run(2, "failure"), run(1, "failure")])
        self.assertEqual((s.colour, s.first_red["id"], s.last_green), ("red", 1, None))


class Alarm(unittest.TestCase):
    def test_the_plan(self):
        red, green = mr.judge([run(2, "failure"), run(1, "success")]), mr.judge([run(1, "success")])
        self.assertEqual(mr.alarm_plan(red, None), "open")
        self.assertEqual(mr.alarm_plan(red, 12), "comment")
        self.assertEqual(mr.alarm_plan(green, 12), "close")
        self.assertEqual(mr.alarm_plan(green, None), "nothing")
        self.assertEqual(mr.alarm_plan(mr.judge([]), 12), "nothing")

    def test_the_issue_names_the_run_the_jobs_and_the_merges_since_green(self):
        s = mr.judge([run(3, "failure"), run(1, "success")])
        text = mr.red_text(s, ["engine", "windows-clippy"], [("c" * 40, "Merge pull request #3"), ("b" * 40, "Fix (#2)")], "o/r")
        self.assertIn("`ci` failed on main at `0000000000`: https://example.test/runs/3", text)
        self.assertIn("Failed jobs: engine, windows-clippy.", text)
        self.assertIn("Last green run: `0000000000` (https://example.test/runs/1).", text)
        self.assertIn("since then (2)", text)
        self.assertIn("- cccccccccc Merge pull request #3", text)
        self.assertIn("only the fix is merged", text)
        self.assertIn("main_red.py status --repo o/r", text)

    def test_the_issue_without_a_green_run_or_a_history(self):
        text = mr.red_text(mr.judge([run(3, "failure")]), [], [], "o/r")
        self.assertIn("No green run is among the recent ones", text)
        self.assertNotIn("Failed jobs", text)
        text = mr.red_text(mr.judge([run(3, "failure"), run(1, "success")]), [], [], "o/r")
        self.assertNotIn("since then", text)

    def test_a_long_range_is_cut(self):
        commits = [(f"{i:040x}", f"merge {i}") for i in range(mr.MOST_COMMITS + 7)]
        text = mr.red_text(mr.judge([run(3, "failure"), run(1, "success")]), [], commits, "o/r")
        self.assertIn("- and 7 more", text)
        self.assertLess(len(text), 60000)


class Status(unittest.TestCase):
    def test_lines(self):
        self.assertEqual(mr.status_lines(mr.judge([run(1, "success")]), []),
                         ["main: green at 0000000000 (https://example.test/runs/1)"])
        red = mr.status_lines(mr.judge([run(2, "failure"), run(1, "success")]), [("a" * 40, "Merge x")])
        self.assertEqual(red[0], "main: red at 0000000000 (https://example.test/runs/2)")
        self.assertIn("  aaaaaaaaaa Merge x", red)
        self.assertEqual(red[-1], "merge only the fix until main is green again")
        self.assertTrue(mr.status_lines(mr.judge([]), [])[0].startswith("main: unknown"))


class Workflow(unittest.TestCase):
    """main-red.yml: only for ci's runs on pushes to main, and it writes issues only."""

    def test_trigger_and_permissions(self):
        text = (ROOT / ".github" / "workflows" / "main-red.yml").read_text(encoding="utf-8")
        self.assertIn("workflows: [ci]", text)
        self.assertIn("branches: [main]", text)
        self.assertIn("github.event.workflow_run.event == 'push'", text)
        self.assertIn("issues: write", text)
        self.assertNotIn("contents: write", text)
        self.assertNotIn("pull_request_target", text)
        self.assertIn("python3 tools/release/main_red.py alarm", text)


if __name__ == "__main__":
    unittest.main()
