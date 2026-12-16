"""Self-tests for the scenario files' checks (smoke/integrity.py), the scenario folder
(smoke/scenarios.py `load_folder`) and `expect_file`. No game data.

Run:  python -m unittest discover -s tools/smoke/tests     (from the repo root)
"""
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

from smoke import integrity  # noqa: E402
from smoke.expect import ScenarioError  # noqa: E402
from smoke.scenarios import load, load_text  # noqa: E402


def game(name, *lines):
    body = "".join(f"  {x},\n" for x in lines)
    return f'[[scenario]]\nname = "{name}"\nsource = "s"\nareas = ["x"]\nrun_seconds = 3\nexpect = [\n{body}]\n\n'


def tool(name, *lines):
    body = "".join(f"  {x},\n" for x in lines)
    return f'[[scenario]]\nname = "{name}"\nkind = "tool"\nsource = "s"\nareas = ["x"]\ncommands = [["a"]]\nexpect = [\n{body}]\n\n'


A = game("a", "{ re = 'one', label = \"one\" }", "{ re = 'two', label = \"two\" }")
B = game("b", "{ re = 'three', label = \"three\" }")
T = tool("t", '{ json = "summary.stubs", equals = 3 }')


class FileRules(unittest.TestCase):
    def test_repo_folder_is_healthy(self):
        self.assertEqual(integrity.folder_problems(HERE / "scenarios"), [])

    def test_healthy_sample(self):
        self.assertEqual(integrity.problems(A + B + T), [])

    def test_log_lines_spliced_into_a_tool_scenario(self):
        bad = tool("t", '{ json = "summary.stubs", equals = 3 }', "{ re = 'one', label = \"one\" }")
        self.assertIn("t: a tool scenario holds log-line expectations", integrity.problems(A + bad)[0])

    def test_json_spliced_into_a_game_scenario(self):
        bad = game("g", "{ re = 'x' }", '{ json = "summary.stubs", equals = 3 }')
        self.assertIn("g: a game scenario holds json expectations", integrity.problems(bad)[0])

    def test_doubled_tables(self):
        twice = game("c", "{ re = 'one', label = \"one\" }", "{ re = 'two', label = \"two\" }")
        found = integrity.problems(A + twice)
        self.assertEqual(len(found), 1)
        self.assertIn("appear again", found[0])

    def test_repeated_short_lines_are_allowed(self):
        seq = game("s", '"opened"', '"closed"', '"opened"', '"closed"')
        self.assertEqual(integrity.problems(seq + game("u", '"opened"', '"closed"', '"done"')), [])

    def test_lost_boundary_does_not_parse(self):
        fused = A.replace("]\n\n", "", 1) + B.replace("[[scenario]]\n", "", 1)
        with self.assertRaises(ValueError):
            integrity.problems(fused)


SUITE = '[timed.NVF_PLAY_TEST_SCRIPT]\nsep = ","\n'


class Folder(unittest.TestCase):
    """One file per scenario, `<number>-<name>.toml`, in number order (#7965)."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, True)
        self.dir = self.root / "scenarios"
        self.dir.mkdir()
        (self.root / "suite.toml").write_text(SUITE, encoding="utf-8")

    def put(self, file, text):
        (self.dir / file).write_text(text, encoding="utf-8")

    def test_order_is_the_numbers_then_the_names(self):
        self.put("00020-a.toml", A)
        self.put("100-t.toml", T)
        self.put("00020-0b.toml", B.replace('"b"', '"0b"'))
        (self.dir / "README.md").write_text("not read", encoding="utf-8")
        suite = load(self.dir)
        self.assertEqual([s.name for s in suite.scenarios], ["0b", "a", "t"])
        self.assertEqual([s.file for s in suite.scenarios], ["00020-0b.toml", "00020-a.toml", "100-t.toml"])
        self.assertEqual(list(suite.timed), ["NVF_PLAY_TEST_SCRIPT"])
        self.assertEqual(integrity.folder_problems(self.dir), [])

    def test_the_file_is_named_after_its_scenario(self):
        self.put("00010-b.toml", A)
        with self.assertRaisesRegex(ScenarioError, "holds the scenario 'a'"):
            load(self.dir)

    def test_a_file_without_a_number(self):
        self.put("a.toml", A)
        with self.assertRaisesRegex(ScenarioError, "<number>-<scenario name>.toml"):
            load(self.dir)

    def test_one_scenario_a_file(self):
        self.put("00010-a.toml", A + B)
        with self.assertRaisesRegex(ScenarioError, "one \\[\\[scenario\\]\\]"):
            load(self.dir)
        self.put("00010-a.toml", SUITE + A)
        with self.assertRaisesRegex(ScenarioError, "nothing else"):
            load(self.dir)

    def test_a_name_twice(self):
        self.put("00010-a.toml", A)
        self.put("00090-a.toml", A)
        with self.assertRaisesRegex(ScenarioError, "duplicate scenario names"):
            load(self.dir)

    def test_names_that_differ_only_in_case(self):
        self.put("00010-a.toml", A)
        self.put("00020-A.toml", A.replace('"a"', '"A"'))
        with self.assertRaisesRegex(ScenarioError, "differ only in case"):
            load(self.dir)

    def test_scenarios_do_not_go_in_suite_toml(self):
        (self.root / "suite.toml").write_text(SUITE + A, encoding="utf-8")
        with self.assertRaisesRegex(ScenarioError, "unknown top-level keys"):
            load(self.dir)

    def test_a_file_a_merge_doubled_lines_in(self):
        self.put("00010-c.toml", game("c", "{ re = 'one' }", "{ re = 'two' }", "{ re = 'one' }", "{ re = 'two' }"))
        found = integrity.folder_problems(self.dir)
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0].startswith("00010-c.toml: lines 7-8 appear again"), found)

    def test_the_old_single_file_is_reported(self):
        self.put("00010-a.toml", A)
        (self.root / "scenarios.toml").write_text(A + B, encoding="utf-8")
        found = integrity.folder_problems(self.dir)
        self.assertEqual(len(found), 1)
        self.assertIn("python tools/smoke migrate", found[0])


class ExpectFile(unittest.TestCase):
    def test_values_become_json_expectations(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "totals.toml").write_text("[summary]\nstubs = 3\n[summary.by_status]\nno_op = 4\n", encoding="utf-8")
        text = tool("t").replace("expect = [\n]", 'expect_file = "totals.toml"')
        s = load_text(text, d).scenarios[0]
        self.assertEqual([(".".join(e.json_path), e.equals) for e in s.expect],
                         [("summary.stubs", 3), ("summary.by_status.no_op", 4)])
        with self.assertRaises(ScenarioError):
            load_text(text)  # no folder to read it from
        with self.assertRaises(ScenarioError):
            load_text(text.replace("totals", "missing"), d)

    def test_script_stubs_reads_its_totals(self):
        s = load(HERE / "scenarios").by_name()["script-stubs"]  # expect_file from tools/smoke/
        got = {".".join(e.json_path) for e in s.expect}
        self.assertEqual(got, {"summary.stubs", "summary.by_status.assigned", "summary.by_status.implementable", "summary.by_status.needs_system",
                               "summary.by_status.no_op", "summary.stub_calls", "summary.stub_condition_uses",
                               "summary.unhandled_used", "summary.unnamed_called"})
        self.assertTrue(all(e.has_equals for e in s.expect))


if __name__ == "__main__":
    unittest.main()
