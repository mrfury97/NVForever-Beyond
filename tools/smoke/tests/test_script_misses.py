"""[design, #7896] The script-misses line at exit against its checked-in ceiling, with
made-up logs, without game data."""
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from smoke import misses  # noqa: E402
from smoke.runner import Verdict  # noqa: E402

HERE = Path(__file__).resolve().parent.parent


def log(not_built: dict, fell_back: int = 0, calls: int | None = None) -> list[str]:
    doc = {"schema": misses.SCHEMA, "not_built_calls": sum(not_built.values()) if calls is None else calls,
           "not_built_functions": len(not_built), "not_built": not_built, "fell_back_units": fell_back,
           "fell_back": [f"Made.esp|script {i}" for i in range(fell_back)]}
    return ["2026-12-18T10:00:00.000Z  INFO nvf_play::script: scripts: 10 frames",
            f"2026-12-18T10:00:00.100Z  INFO nvf_play::script: scripts: at exit: words first: {json.dumps(doc)}",
            "2026-12-18T10:00:00.200Z  INFO nvforever: run finished"]


def ceilings(text: str) -> dict:
    with tempfile.TemporaryDirectory() as d:
        p = Path(d) / "c.toml"
        p.write_text(text, encoding="utf-8")
        return misses.load(p)


class ScriptMissesTests(unittest.TestCase):
    def test_the_checked_in_file_reads(self):
        misses.load(HERE / misses.FILE)

    def test_a_launch_without_a_ceiling_is_said_and_not_judged(self):
        rises, said = misses.judge("new-game", log({"FooBar": 2}), {})
        self.assertEqual(rises, [])
        self.assertIn("2 calls of 1 functions not built (FooBar ×2), 0 units fell back", said[0])
        self.assertIn("no ceiling for 'new-game'", said[1])

    def test_a_log_without_the_line_is_not_judged(self):
        c = ceilings('[launch."x"]\nfell_back_units = 0\n')
        self.assertEqual(misses.judge("x", ["run finished"], c), ([], []))

    def test_a_rise_fails_and_a_drop_says_the_ceiling_can_come_down(self):
        c = ceilings('[launch."x"]\nnot_built_functions = 1\nfell_back_units = 2\n')
        rises, _ = misses.judge("x", log({"A": 1, "B": 1}, fell_back=2), c)
        self.assertEqual([(o.label, o.detail) for o in rises], [("not_built_functions at most 1", "got 2")])
        rises, said = misses.judge("x", log({"A": 1}, fell_back=1), c)
        self.assertEqual(rises, [])
        self.assertTrue(any("fell_back_units 1, below its ceiling 2" in s for s in said), said)

    def test_a_new_function_fails_even_within_the_count(self):
        c = ceilings('[launch."x"]\nnot_built_functions = 2\nfunctions = ["A", "B"]\n')
        rises, _ = misses.judge("x", log({"a": 3, "C": 1}), c)
        self.assertEqual([o.detail for o in rises], ["new: C"])
        rises, said = misses.judge("x", log({"A": 3}), c)
        self.assertEqual(rises, [])
        self.assertTrue(any("no longer called unbuilt: B" in s for s in said), said)

    def test_calls_are_judged_only_when_written(self):
        c = ceilings('[launch."x"]\nnot_built_calls = 5\n')
        rises, _ = misses.judge("x", log({"A": 6}), c)
        self.assertEqual([o.label for o in rises], ["not_built_calls at most 5"])

    def test_the_last_line_of_a_log_wins(self):
        lines = log({"A": 1}) + log({"A": 1, "B": 1})
        self.assertEqual(misses.found(lines)["not_built_functions"], 2)

    def test_a_broken_file_is_an_error(self):
        for text in ('[other]\nx = 1\n', '[launch."x"]\nfell_back_units = -1\n', '[launch."x"]\nfunctions = "A"\n',
                     '[launch."x"]\nnot_built = 1\n', '[launch."x"]\nfell_back_units = true\n'):
            with self.assertRaises(ValueError, msg=text):
                ceilings(text)

    def test_a_rise_fails_the_launch_first_scenario_in_the_cli(self):
        from smoke import cli
        from smoke.scenarios import GAME, TOOL

        class A:
            pass
        a = A()
        a._ceilings = ceilings('[launch."x"]\nfell_back_units = 0\n')
        v = Verdict("x", "PASS")
        said = cli.judge_misses("x", GAME, log({}, fell_back=1), v, a)
        self.assertEqual(v.status, "FAIL")
        self.assertEqual(v.failures[0].what, "misses")
        self.assertIn("1 units fell back", said[0])
        tool = Verdict("t", "PASS")
        self.assertEqual(cli.judge_misses("x", TOOL, log({}, fell_back=1), tool, a), [])
        self.assertEqual(tool.status, "PASS")


if __name__ == "__main__":
    unittest.main()
