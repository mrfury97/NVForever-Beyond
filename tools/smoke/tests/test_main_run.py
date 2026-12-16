"""The scheduled run against main (tools/smoke/smoke/mainrun.py, #7892): what it compares,
what it reports and what it keeps out of a public issue. No game and no git here."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from dataclasses import asdict
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

from smoke import mainrun  # noqa: E402
from smoke.mainrun import Record, compare, last_record, render, scrub, suspects  # noqa: E402


def record(**kw) -> Record:
    base = dict(sha="a" * 40, when="2026-12-13 04:00 UTC", selection="all")
    return Record(**{**base, **kw})


class Compare(unittest.TestCase):
    def test_first_run_counts_every_failure_as_new_and_no_skip_as_new(self):
        c = compare({"a": "FAIL", "b": "PASS", "c": "SKIP"}, None)
        self.assertEqual((c.new, c.still, c.fixed, c.newly_skipped), (["a"], [], [], []))

    def test_new_still_and_fixed(self):
        before = record(failed=["old", "mended", "gone"], skipped=["quiet"])
        now = {"old": "FAIL", "mended": "PASS", "fresh": "FAIL", "quiet": "SKIP", "hushed": "SKIP", "ok": "PASS"}
        c = compare(now, before)
        self.assertEqual(c.new, ["fresh"])
        self.assertEqual(c.still, ["old"])
        # "gone" is no longer a scenario: neither fixed nor failing.
        self.assertEqual(c.fixed, ["mended"])
        self.assertEqual(c.newly_skipped, ["hushed"])

    def test_a_known_failing_mark_is_not_a_failure(self):
        c = compare({"a": "KNOWN"}, record(failed=["a"]))
        self.assertEqual((c.new, c.still, c.fixed), ([], [], ["a"]))

    def test_a_scenario_added_since_the_last_run_and_failing_is_new(self):
        self.assertEqual(compare({"added": "FAIL"}, record()).new, ["added"])


class Records(unittest.TestCase):
    def test_the_newest_record_of_the_same_selection(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "runs.jsonl"
            rows = [record(sha="1" * 40), record(sha="2" * 40, selection="area:nvse"), record(sha="3" * 40)]
            p.write_text("\n".join(json.dumps(asdict(r)) for r in rows) + "\nnot json\n{\"sha\": 1}\n", encoding="utf-8")
            self.assertEqual(last_record(p, "all").sha, "3" * 40)
            self.assertEqual(last_record(p, "area:nvse").sha, "2" * 40)
            self.assertIsNone(last_record(p, "area:mcm"))
            self.assertIsNone(last_record(Path(d) / "missing.jsonl", "all"))


class Scrub(unittest.TestCase):
    def test_folders_become_names_whatever_the_slashes_and_case(self):
        private = [r"C:\Games\Fallout New Vegas\Data=<Data>", r"C:\Users\someone=<home>"]
        text = r"open c:/games/Fallout New Vegas/data\Fallout.esm failed; home C:\Users\someone\x"
        self.assertEqual(scrub(text, private), r"open <Data>\Fallout.esm failed; home <home>\x")

    def test_an_empty_folder_changes_nothing(self):
        self.assertEqual(scrub("abc", ["=<Data>"]), "abc")


class Report(unittest.TestCase):
    COMMITS = [
        ("c" * 40, "Merge pull request #3 quest rule", ["crates/fnv-game/src/functions/quest.rs"]),
        ("b" * 40, "Merge pull request #2 mods page", ["engine/nvf-play/src/tiles/mods.rs", "docs/x.md"]),
    ]

    def test_suspects_are_the_commits_that_changed_the_scenarios_paths(self):
        self.assertEqual(suspects(["engine/nvf-play/src/tiles/**"], self.COMMITS),
                         [("b" * 40, "Merge pull request #2 mods page")])
        self.assertEqual(suspects([], self.COMMITS), [])

    def test_the_report_names_failures_suspects_and_hides_this_machines_folders(self):
        before = record(sha="0" * 40, failed=["old"])
        now = {"mods-page": "FAIL", "quiet": "FAIL", "old": "FAIL", "ok": "PASS"}
        cmp = compare(now, before)
        rec = record(counts={"PASS": 1, "FAIL": 3, "KNOWN": 0, "SKIP": 0}, failed=sorted(cmp.new + cmp.still), flaky=["wobbly"])
        rows = [
            {"scenario": "mods-page", "status": "FAIL", "failures": [
                {"what": "missing", "label": "mods: 3 entries", "detail": r"log D:\Data\x.log", "known": None},
                {"what": "missing", "label": "marked", "detail": "", "known": "bench install"}]},
            {"scenario": "quiet", "status": "FAIL", "failures": []},
        ]
        text = render(rec, cmp, before, rows, self.COMMITS,
                      {"mods-page": ["engine/nvf-play/src/tiles/**"], "quiet": ["engine/nvf-play/src/pause.rs"]},
                      [r"D:\Data=<Data>"])
        self.assertIn("## New failures (2)", text)
        self.assertIn("- **mods-page**", text)
        self.assertIn("missing: `mods: 3 entries` log <Data>\\x.log", text)
        self.assertNotIn("D:\\Data", text)
        self.assertNotIn("bench install", text)  # a known-failing expectation is not the news
        self.assertIn("changed its paths since the compared run: bbbbbbbbbb (Merge pull request #2 mods page)", text)
        self.assertIn("no commit since the compared run changed a file its `paths` name", text)
        self.assertIn("## Still failing (1)", text)
        self.assertIn("## Flaky: failed, then passed alone (1)", text)
        self.assertIn("## Main since the compared run (2 first-parent commits)", text)

    def test_a_first_run_says_so_and_lists_no_commits(self):
        cmp = compare({"a": "FAIL"}, None)
        text = render(record(counts={"FAIL": 1}, failed=["a"]), cmp, None, [], [], {}, [])
        self.assertIn("No earlier run of this selection is recorded", text)
        self.assertNotIn("Main since", text)

    def test_long_lists_are_cut(self):
        names = [f"s{i:03}" for i in range(mainrun.MOST_ROWS + 5)]
        cmp = compare({n: "FAIL" for n in names}, record())
        text = render(record(failed=names), cmp, record(), [], [], {}, [])
        self.assertIn("and 5 more", text)
        self.assertLess(len(text), 60000)


class Arguments(unittest.TestCase):
    def test_no_data_folder_stops_before_anything_runs(self):
        import os
        from unittest import mock
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("NVF_DATA", None)
            os.environ.pop("FNVLAB_DATA_DIR", None)
            self.assertEqual(mainrun.main(["--worktree", "w", "--state", "s"], say=lambda _s: None), 2)

    def test_report_needs_a_repository(self):
        self.assertEqual(mainrun.main(["--worktree", "w", "--state", "s", "--data", "d", "--report"], say=lambda _s: None), 2)


if __name__ == "__main__":
    unittest.main()
