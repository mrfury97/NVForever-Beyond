"""Every known_failing mark names an issue (#7916), so a check that is off has somewhere it is
being followed up: `known_failing = "#1234, why"`, the same in each reason of a platform table
and for `exit_known_failing`. The marks that had no issue when the rule came are listed with
the reason in tools/smoke/known-failing-no-issue.toml; that list only shrinks."""

import re
import sys
import tomllib
import unittest
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

from smoke.scenarios import load, load_text  # noqa: E402

LIST = HERE / "known-failing-no-issue.toml"
EXIT = "exit code"
# `#1234` as GitHub links it, not the end of a word or a path.
ISSUE = re.compile(r"(?<![\w/&])#[1-9]\d*\b")


def marks(suite):
    """(scenario, label, mark) of every known_failing and exit_known_failing."""
    for s in suite.scenarios:
        if s.exit_known_failing is not None:
            yield s.name, EXIT, s.exit_known_failing
        for e in s.all_expectations():
            if e.known_failing is not None:
                yield s.name, e.label, e.known_failing


def unnumbered(suite) -> Counter:
    """How many marks of each (scenario, label) hold a reason that names no issue."""
    return Counter((name, label) for name, label, mark in marks(suite)
                   if not all(ISSUE.search(r) for r in ([mark] if isinstance(mark, str) else mark.values())))


def listed(text: str) -> Counter:
    """The list's (scenario, label) rows; a row without a scenario, labels or a why raises."""
    out = Counter()
    for row in tomllib.loads(text).get("mark", []):
        if set(row) != {"scenario", "labels", "why"} or not row["labels"] or not row["why"].strip():
            raise ValueError(f"a [[mark]] holds scenario, labels and why: {row!r:.120}")
        out.update((row["scenario"], label) for label in row["labels"])
    return out


SAMPLE = """
[[scenario]]
name = "a"
source = "s"
areas = ["x"]
run_seconds = 3
exit_known_failing = "crashes"
known_exit = 3
expect = [
  { text = "one", known_failing = "#12, why" },
  { text = "two", known_failing = "main 2026-10-11" },
  { text = "two", known_failing = "main 2026-10-17" },
  { text = "three", known_failing = { linux = "why (#12)", windows = "why" } },
  "four",
]
order = [["one", { text = "five", known_failing = "docs/x#12" }]]
forbid = [{ text = "six", known_failing = "colour #0" }]
"""


class KnownFailing(unittest.TestCase):
    def test_every_mark_names_an_issue_or_is_on_the_list(self):
        found, rows = unnumbered(load(HERE / "scenarios")), listed(LIST.read_text(encoding="utf-8"))
        self.assertEqual(sorted((found - rows).elements()), [],
                         "write the issue's number into the mark's reason (#1234); a new mark needs an issue")
        self.assertEqual(sorted((rows - found).elements()), [],
                         f"these marks are gone or name an issue now: delete them from {LIST.name}")

    def test_the_reader(self):
        self.assertEqual(unnumbered(load_text(SAMPLE)),
                         Counter({("a", EXIT): 1, ("a", "two"): 2, ("a", "three"): 1, ("a", "five"): 1, ("a", "six"): 1}))

    def test_a_row_says_why(self):
        self.assertEqual(listed('[[mark]]\nscenario = "a"\nlabels = ["x", "x"]\nwhy = "w"'), Counter({("a", "x"): 2}))
        for bad in ('scenario = "a"\nlabels = ["x"]', 'scenario = "a"\nlabels = ["x"]\nwhy = " "', 'scenario = "a"\nlabels = []\nwhy = "w"'):
            with self.assertRaises(ValueError):
                listed(f"[[mark]]\n{bad}")


if __name__ == "__main__":
    unittest.main()
