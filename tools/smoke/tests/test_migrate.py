"""Self-tests for `python tools/smoke migrate` (smoke/migrate.py, #7965): a branch's old
single scenario file into the folder. Authored samples in temporary folders and git
repositories; no game data.

Run:  python -m unittest discover -s tools/smoke/tests     (from the repo root)
"""
import contextlib
import io
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

from smoke import cli, migrate  # noqa: E402
from smoke.scenarios import load  # noqa: E402


def game(name, line="'one'"):
    return (f'[[scenario]]\nname = "{name}"\nsource = "s"\nareas = ["x"]\nrun_seconds = 3\n'
            f"expect = [{{ re = {line} }}]\n")


SUITE = 'untimed = ["NVF_PLAY_TEST_GIVE"]\n\n[timed.NVF_PLAY_TEST_SCRIPT]\nsep = ","\n'
HEAD = '# the old header\nuntimed = ["NVF_PLAY_TEST_GIVE"]\n\n[timed.NVF_PLAY_TEST_SCRIPT]\nsep = ","\n\n'
A, B = game("a"), game("b")
T = "# t's own comment,\n# two lines\n\n" + game("t", "'three'")


class Blocks(unittest.TestCase):
    def test_each_block_with_the_comments_above_it(self):
        got = migrate.blocks(HEAD + "# section\n\n" + A + "\n" + T + "\n")
        self.assertEqual([b.name for b in got], ["a", "t"])
        self.assertEqual(got[0].text, "# section\n\n" + A)
        self.assertEqual(got[1].text, T)
        self.assertEqual(got[1].values["expect"], [{"re": "three"}])

    def test_next_number(self):
        self.assertEqual(migrate.next_number([]), 10)
        self.assertEqual(migrate.next_number([10, 22980]), 22990)
        self.assertEqual(migrate.next_number([10, 22985]), 22990)
        self.assertEqual(migrate.file_name(22990, "t"), "22990-t.toml")


class Migrate(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, True)
        self.smoke = self.root / "tools" / "smoke"
        self.dir = self.smoke / "scenarios"
        self.dir.mkdir(parents=True)
        (self.smoke / "suite.toml").write_text(SUITE, encoding="utf-8")
        self.old = self.smoke / "scenarios.toml"

    def put(self, file, text):
        (self.dir / file).write_text(text, encoding="utf-8")

    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main([*args, "--scenarios", str(self.dir), "--repo", str(self.root)])
        return code, out.getvalue() + err.getvalue()

    def test_other_commands_refuse_while_the_old_file_is_there(self):
        self.put("00010-a.toml", A)
        self.old.write_text(HEAD + A, encoding="utf-8")
        for cmd in (["verify"], ["plan", "--all"], ["list"]):
            code, text = self.cli(*cmd)
            self.assertEqual(code, 2, cmd)
            self.assertIn("python tools/smoke migrate", text)

    def test_new_scenarios_move_and_the_old_file_goes(self):
        self.put("00010-a.toml", A)
        self.put("00020-b.toml", B)
        self.old.write_text(HEAD + A + "\n" + T + "\n" + game("u") + "\n" + B, encoding="utf-8")
        code, text = self.cli("migrate", "--base", "no-such-rev")
        self.assertEqual(code, 0, text)
        self.assertFalse(self.old.exists())
        self.assertEqual(sorted(p.name for p in self.dir.iterdir()),
                         ["00010-a.toml", "00020-b.toml", "00030-t.toml", "00040-u.toml"])
        self.assertEqual((self.dir / "00030-t.toml").read_text(encoding="utf-8"), T)
        self.assertEqual([s.name for s in load(self.dir).scenarios], ["a", "b", "t", "u"])
        self.assertEqual(self.cli("verify")[0], 0)

    def test_a_clash_writes_nothing(self):
        self.put("00010-a.toml", A)
        self.old.write_text(HEAD + game("a", "'changed'") + "\n" + T, encoding="utf-8")
        code, text = self.cli("migrate", "--base", "no-such-rev")
        self.assertEqual(code, 1)
        self.assertIn("clash: a: the old file's differs from the folder's", text)
        self.assertTrue(self.old.exists())
        self.assertEqual([p.name for p in self.dir.iterdir()], ["00010-a.toml"])

    def test_values_for_suite_toml_are_listed(self):
        self.old.write_text(HEAD.replace('"NVF_PLAY_TEST_GIVE"', '"NVF_PLAY_TEST_GIVE", "NVF_PLAY_TEST_NEW"') + T,
                            encoding="utf-8")
        code, text = self.cli("migrate", "--base", "no-such-rev")
        self.assertEqual(code, 0, text)
        self.assertIn("by hand: untimed: 'NVF_PLAY_TEST_NEW'", text)
        self.assertNotIn("NVF_PLAY_TEST_GIVE'", text)


@unittest.skipUnless(shutil.which("git"), "no git")
class AfterMergingMain(unittest.TestCase):
    """A branch from before the split merges main that split the file (a modify/delete
    conflict, the branch's old file kept): main's own scenarios are not the branch's."""

    def git(self, *args, check=True):
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-C", str(self.root), *args],
                              capture_output=True, text=True, check=check)

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, True)
        self.smoke = self.root / "tools" / "smoke"
        self.smoke.mkdir(parents=True)
        self.old = self.smoke / "scenarios.toml"
        self.dir = self.smoke / "scenarios"
        self.git("init", "-q", "-b", "main")
        self.old.write_text(HEAD + A + "\n" + B + "\n" + game("c") + "\n" + game("d"), encoding="utf-8")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "old file")
        self.git("checkout", "-q", "-b", "branch")
        self.git("checkout", "-q", "main")
        # Main, after the branch forked: `c` changed in the old file, then the split, then `a`
        # changed and `b` removed.
        self.old.write_text(HEAD + A + "\n" + B + "\n" + game("c", "'main changed it first'") + "\n" + game("d"),
                            encoding="utf-8")
        self.git("commit", "-q", "-am", "c changed in the old file")
        self.old.unlink()
        self.dir.mkdir()
        (self.smoke / "suite.toml").write_text(SUITE, encoding="utf-8")
        (self.dir / "00010-a.toml").write_text(A, encoding="utf-8")
        (self.dir / "00020-b.toml").write_text(B, encoding="utf-8")
        (self.dir / "00030-c.toml").write_text(game("c", "'main changed it first'"), encoding="utf-8")
        (self.dir / "00040-d.toml").write_text(game("d"), encoding="utf-8")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "split")
        (self.dir / "00010-a.toml").write_text(game("a", "'main changed it'"), encoding="utf-8")
        (self.dir / "00020-b.toml").unlink()
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "a changed, b removed")
        self.git("checkout", "-q", "branch")

    def merge_main(self, old_text):
        self.old.write_text(old_text, encoding="utf-8")
        self.git("commit", "-q", "-am", "the branch's scenarios")
        r = self.git("merge", "main", check=False)
        self.assertNotEqual(r.returncode, 0, "the merge stops on the old file")
        self.assertTrue(self.old.exists())

    def migrate(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cli.main(["migrate", "--scenarios", str(self.dir), "--repo", str(self.root)])
        return code, out.getvalue()

    def test_only_the_branchs_scenarios_move(self):
        self.merge_main(HEAD + A + "\n" + B + "\n" + game("c") + "\n" + game("d") + "\n" + T)
        code, text = self.migrate()  # base: the merge base of HEAD and MERGE_HEAD
        self.assertEqual(code, 0, text)
        # a and c changed on main (c before the split, #7992), b removed: none of them the branch's
        self.assertIn("1 scenarios added, 0 updated, 4 already there or main's", text)
        self.assertEqual(sorted(p.name for p in self.dir.iterdir()),
                         ["00010-a.toml", "00030-c.toml", "00040-d.toml", "00050-t.toml"])
        self.assertEqual((self.dir / "00010-a.toml").read_text(encoding="utf-8"), game("a", "'main changed it'"))
        self.assertEqual((self.dir / "00030-c.toml").read_text(encoding="utf-8"), game("c", "'main changed it first'"))
        self.assertFalse(self.old.exists())

    def test_the_same_once_the_merge_is_committed(self):
        self.merge_main(HEAD + A + "\n" + B + "\n" + game("c") + "\n" + game("d") + "\n" + T)
        self.git("add", "-A")
        self.git("commit", "-q", "--no-edit")
        code, text = self.migrate()  # base: the merge base of the merge commit's parents
        self.assertEqual(code, 0, text)
        self.assertIn("1 scenarios added, 0 updated, 4 already there or main's", text)
        self.assertFalse(self.old.exists())

    def test_a_scenario_only_the_branch_changed_goes_into_its_file(self):
        mine = game("d", "'the branch changed it'")
        self.merge_main(HEAD + A + "\n" + B + "\n" + game("c") + "\n" + mine + "\n" + T)
        code, text = self.migrate()
        self.assertEqual(code, 0, text)
        self.assertIn("updated 00040-d.toml", text)
        self.assertIn("1 scenarios added, 1 updated, 3 already there or main's", text)
        self.assertEqual((self.dir / "00040-d.toml").read_text(encoding="utf-8"), mine)
        self.assertFalse(self.old.exists())

    def test_a_scenario_both_changed_clashes(self):
        self.merge_main(HEAD + game("a", "'the branch changed it'") + "\n" + B + "\n" + game("c") + "\n"
                        + game("d", "'the branch changed it'") + "\n" + T)
        code, text = self.migrate()
        self.assertEqual(code, 1)
        self.assertIn("clash: a: changed on this branch and on main since", text)
        self.assertNotIn("clash: c", text)
        self.assertNotIn("clash: d", text)
        self.assertTrue(self.old.exists())
        self.assertEqual((self.dir / "00040-d.toml").read_text(encoding="utf-8"), game("d"))

if __name__ == "__main__":
    unittest.main()
