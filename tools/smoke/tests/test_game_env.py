"""Game env placeholders at run_launch's real subprocess boundary; no game assets."""
import argparse
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from smoke import cli, player, runner  # noqa: E402
from smoke.plan import plan  # noqa: E402
from smoke.expect import ScenarioError  # noqa: E402
from smoke.scenarios import load_text  # noqa: E402


TEXTURE = "NVF_GLOBAL_IMAGE_METRICS_TEXTURE"
HOME = "NVF_PLAY_TEST_INLINE_SOURCE_HOME"
UDF = Path("mods/NVSE/user_defined_functions/NVFInlineOperands/owned_self_distance.gek")
CONSOLE = ('10:PrintC "owned injected %g", (InjectUIComponent "globals()" '
           '"<image name=%qOwnedImage%q><visible>0</visible>'
           '<filename>{env:NVF_GLOBAL_IMAGE_METRICS_TEXTURE}</filename></image>")')
QUERY = "{repo}/tools/smoke/fixtures/vanilla-inline-call-operands.steps.json"
OWNED_UDF = "Begin Function {}\nSetFunctionValue 1\nEnd\n"


class GameEnvTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="nvf game env ")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.out = self.root / "out"
        self.out.mkdir()
        self.repo = self.root / "owned repo"
        self.repo.mkdir()
        # The stand-in child reads what Popen actually delivered. It performs no
        # parsing, engine work or graphics; only the authored file-path boundary.
        child = self.root / "child.py"
        child.write_text('''import json, os, re
from pathlib import Path
env = dict(os.environ)
console = env.get("NVF_PLAY_TEST_CONSOLE", "")
match = re.search(r"<filename>(.*?)</filename>", console)
filename = match[1] if match else None
texture = Path(env["NVF_SMOKE_SELFTEST_TEXTURE_ROOT"]) / filename if filename else None
udf = Path(env.get("NVFOREVER_HOME", "")) / "mods/NVSE/user_defined_functions/NVFInlineOperands/owned_self_distance.gek"
print("child receipt " + json.dumps({
    "console": console, "filename": filename,
    "texture": texture.read_text(encoding="utf-8") if texture and texture.is_file() else None,
    "home": env.get("NVFOREVER_HOME"),
    "udf": udf.read_text(encoding="utf-8") if udf.is_file() else None,
    "queries": env.get("NVF_PLAY_TEST_QUERIES"),
    "literal": env.get("NVF_SMOKE_SELFTEST_LITERAL"),
    "empty": env.get("NVF_PLAY_TEST_TILE_MENUS"),
    "repo": env.get("NVF_SMOKE_SELFTEST_REPO"),
    "serve": env.get("NVF_SMOKE_SELFTEST_SERVE"),
    "from_scripts": env.get("NVF_PLAY_AIDS_FROM_SCRIPTS"),
    "unrelated_aid": env.get("NVF_PLAY_TEST_UNRELATED_ENV_TEST"),
    "source_home_optin": env.get("NVF_PLAY_TEST_INLINE_SOURCE_HOME"),
    "home_files": sorted(p.name for p in Path(env["NVFOREVER_HOME"]).iterdir())
        if env.get("NVFOREVER_HOME") and Path(env["NVFOREVER_HOME"]).is_dir() else None,
}, ensure_ascii=True))
# As the game stores its settings: the switch it flipped, written into its home.
stored = env.get("NVF_SMOKE_SELFTEST_STORE")
if stored:
    home = Path(env["NVFOREVER_HOME"])
    home.mkdir(parents=True, exist_ok=True)
    (home / "NVForever.ini").write_text(stored, encoding="utf-8")
''', encoding="utf-8")
        if os.name == "nt":
            self.exe = self.root / "child.cmd"
            self.exe.write_text(f'@"{sys.executable}" "{child}"\n', encoding="utf-8")
        else:
            self.exe = self.root / "child.sh"
            self.exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{child}"\n', encoding="utf-8")
            self.exe.chmod(0o755)
        self.env = runner.Env(repo=self.repo, out=self.out, exe=self.exe, data="owned data", fnvtool=None)

    def launch(self, env, requires=(), serve=False):
        values = dict(env, NVF_SMOKE_SELFTEST_TEXTURE_ROOT=str(self.root))
        text = '\n'.join([
            '[[scenario]]', 'name = "game-env"', 'paths = ["tools/smoke/"]', 'args = ["--play"]',
            'run_seconds = 1',
            'env = { ' + ', '.join(json.dumps(k) + ' = ' + json.dumps(v) for k, v in values.items()) + ' }',
            'requires = ' + json.dumps(list(requires)),
            'serve = { status = 200, body = "owned" }' if serve else '',
        ])
        suite = load_text(text)
        return plan(suite, suite.scenarios)[0]

    def run_child(self, launch):
        code, err, _ = runner.run_launch(launch, self.env, None)
        self.assertEqual((code, err), (0, ""))
        lines = (self.out / "game-env.log").read_text(encoding="utf-8").splitlines()
        rows = [line[len("child receipt "):] for line in lines if line.startswith("child receipt ")]
        self.assertEqual(len(rows), 1, lines)
        return json.loads(rows[0])

    def test_console_filename_reaches_child_and_owned_texture(self):
        name = "owned texture with spaces.dds"
        (self.root / name).write_text("authored texture boundary sentinel", encoding="utf-8")
        with mock.patch.dict(os.environ, {TEXTURE: name}):
            launch = self.launch({"NVF_PLAY_TEST_CONSOLE": CONSOLE}, [TEXTURE])
            self.assertEqual(runner.missing_requirements(launch.scenarios[0]), [])
            receipt = self.run_child(launch)
        self.assertEqual(receipt["filename"], name)
        self.assertEqual(receipt["console"], CONSOLE.replace("{env:" + TEXTURE + "}", name))
        self.assertEqual(receipt["texture"], "authored texture boundary sentinel")
        self.assertIn("<filename>" + name + "</filename>", (self.out / "game-env.cmd.txt").read_text())

    def test_seeded_home_reaches_child_and_owned_udf(self):
        home = self.root / "seeded writable home"
        udf = home / UDF
        udf.parent.mkdir(parents=True)
        udf.write_text(OWNED_UDF, encoding="utf-8")
        with mock.patch.dict(os.environ, {HOME: str(home)}):
            launch = self.launch({"NVFOREVER_HOME": "{env:" + HOME + "}", "NVF_PLAY_TEST_QUERIES": QUERY}, [HOME])
            self.assertEqual(runner.missing_requirements(launch.scenarios[0]), [])
            receipt = self.run_child(launch)
        self.assertEqual(receipt["home"], str(home))
        self.assertEqual(receipt["udf"], OWNED_UDF)
        self.assertEqual(receipt["queries"], QUERY.replace("{repo}", str(self.repo)))
        # Expansion reads the parent's opt-in before inherited test aids are stripped.
        self.assertIsNone(receipt["source_home_optin"])

    def test_fixture_home_is_copied_and_left_as_committed(self):
        # #7260: a home under {repo}/tools/smoke/fixtures runs from a fresh copy in the out
        # folder, so the run never writes into the checked-in fixture.
        fixture = self.repo / "tools" / "smoke" / "fixtures" / "owned-home"
        udf = fixture / UDF
        udf.parent.mkdir(parents=True)
        udf.write_text(OWNED_UDF, encoding="utf-8")
        stale = self.out / "homes" / "owned-home" / "left-over.ini"
        stale.parent.mkdir(parents=True)
        stale.write_text("from an earlier run", encoding="utf-8")
        launch = self.launch({"NVFOREVER_HOME": "{repo}/tools/smoke/fixtures/owned-home"})
        receipt = self.run_child(launch)
        self.assertEqual(Path(receipt["home"]), self.out / "homes" / "owned-home")
        self.assertEqual(receipt["udf"], OWNED_UDF)
        self.assertFalse(stale.exists(), "each run starts from the fixture, not the last run's copy")
        self.assertEqual(sorted(p.name for p in fixture.iterdir()), ["mods"])

    def test_fixture_home_is_copied_once_and_shared_by_the_run(self):
        # #7309 review: pickpocket-save-write saves into its fixture home and
        # pickpocket-save-load, a later launch of the same run, loads that save. One copy per
        # fixture per run, made before the first launch that uses it.
        fixture = self.repo / "tools" / "smoke" / "fixtures" / "save-home"
        fixture.mkdir(parents=True)
        (fixture / "gl_plant.txt").write_text("committed", encoding="utf-8")
        first = runner.fresh_home(str(fixture), self.env)
        self.assertEqual(Path(first), self.out / "homes" / "save-home")
        (Path(first) / "nvf-planted.nvfsave").write_text("written by the first launch", encoding="utf-8")
        second = runner.fresh_home(str(fixture), self.env)
        self.assertEqual(second, first)
        self.assertEqual((Path(second) / "nvf-planted.nvfsave").read_text(encoding="utf-8"),
                         "written by the first launch", "the second launch reads what the first wrote")
        self.assertEqual(sorted(p.name for p in fixture.iterdir()), ["gl_plant.txt"])
        # Another fixture gets its own copy; a new run (a new Env) starts afresh.
        other = self.repo / "tools" / "smoke" / "fixtures" / "other-home"
        other.mkdir()
        self.assertEqual(Path(runner.fresh_home(str(other), self.env)), self.out / "homes" / "other-home")
        rerun = runner.Env(repo=self.repo, out=self.out, exe=self.exe, data="owned data", fnvtool=None)
        self.assertEqual(runner.fresh_home(str(fixture), rerun), first)
        self.assertEqual(sorted(p.name for p in Path(first).iterdir()), ["gl_plant.txt"])

    def test_relative_home_is_clean_at_each_run(self):
        # #7338: a home of the scenario's own (gore-shake-on-home) is a folder of the out
        # folder, the game's working directory. Each run starts it empty; within a run the
        # launches sharing it read what the earlier ones stored.
        write = self.launch({"NVFOREVER_HOME": "own-home", "NVF_SMOKE_SELFTEST_STORE": "gore-shake=on"})
        read = self.launch({"NVFOREVER_HOME": "own-home"})
        for run in range(2):
            self.env = runner.Env(repo=self.repo, out=self.out, exe=self.exe, data="owned data", fnvtool=None)
            first = self.run_child(write)
            self.assertEqual(first["home"], "own-home", "the game gets the home as the scenario wrote it")
            self.assertIn(first["home_files"], (None, []), f"run {run + 1} starts without the last run's files")
            self.assertEqual((self.out / "own-home" / "NVForever.ini").read_text(encoding="utf-8"), "gore-shake=on")
            self.assertEqual(self.run_child(read)["home_files"], ["NVForever.ini"],
                             "a later launch of the run reads what the earlier one stored")

    def test_launch_naming_no_home_gets_a_fresh_one_of_its_own(self):
        # #4379: a launch whose scenarios set no NVFOREVER_HOME ran in the machine's own home,
        # so the player's NVForever.ini (a stored borderless full screen) decided the run.
        # Now it gets a home of its own beside its log (#7903: holding a fresh install's INI,
        # remade before each launch), and the NVFOREVER_HOME of the runner's own environment
        # never reaches the game.
        player_home = self.root / "player home"
        player_home.mkdir()
        (player_home / "NVForever.ini").write_text("[Settings]\nborderless=on\n", encoding="utf-8")
        launch = self.launch({"NVF_SMOKE_SELFTEST_STORE": "borderless=off"})
        own = (self.out / "game-env.home").absolute()
        with mock.patch.dict(os.environ, {"NVFOREVER_HOME": str(player_home)}):
            for _ in range(2):
                self.env = runner.Env(repo=self.repo, out=self.out, exe=self.exe, data="owned data", fnvtool=None)
                receipt = self.run_child(launch)
                self.assertEqual(Path(receipt["home"]), own, "a home of the launch's own")
                self.assertEqual((own / "NVForever.ini").read_text(encoding="utf-8"),
                                 "borderless=off", "the game wrote into its own home")
        self.assertEqual((player_home / "NVForever.ini").read_text(encoding="utf-8"), "[Settings]\nborderless=on\n",
                         "the player's home is neither read nor written")
        self.assertEqual(sorted(p.name for p in player_home.iterdir()), ["NVForever.ini"])
        self.assertIn(f"NVFOREVER_HOME={own}",
                      (self.out / "game-env.cmd.txt").read_text(encoding="utf-8"), "the command file names it")

    def test_launch_homes_are_not_shared_between_launches(self):
        suite = load_text("\n".join(
            f'[[scenario]]\nname = "{n}"\npaths = ["tools/smoke/"]\nargs = ["--play", "--x{i}"]\nrun_seconds = 1'
            for i, n in enumerate(["one", "two"])))
        homes = [player.launch_home(x.name, self.out, None) for x in plan(suite, suite.scenarios)]
        self.assertEqual(homes, [(self.out / "one.home").absolute(), (self.out / "two.home").absolute()])

    def test_relative_home_is_emptied_once_per_run(self):
        home = self.out / "own-home"
        home.mkdir()
        (home / "NVForever.ini").write_text("from the last run", encoding="utf-8")
        self.assertEqual(runner.fresh_home("own-home", self.env), "own-home")
        self.assertFalse(home.exists())
        home.mkdir()
        (home / "save.nvfsave").write_text("this run's", encoding="utf-8")
        self.assertEqual(runner.fresh_home("own-home", self.env), "own-home")
        self.assertTrue((home / "save.nvfsave").is_file(), "emptied before the first launch only")

    def test_empty_and_escaping_homes_are_left_alone(self):
        (self.out / "kept.txt").write_text("out", encoding="utf-8")
        outside = self.root / "beside-out"
        outside.mkdir()
        self.assertEqual(runner.fresh_home("", self.env), "")
        self.assertEqual(runner.fresh_home("../beside-out", self.env), "../beside-out")
        self.assertTrue((self.out / "kept.txt").is_file())
        self.assertTrue(outside.is_dir())

    def test_home_outside_fixtures_is_used_as_is(self):
        home = self.root / "player home"
        home.mkdir()
        self.assertEqual(runner.fresh_home(str(home), self.env), str(home))
        self.assertFalse((self.out / "homes").exists())

    def assert_refused(self, name, value):
        with mock.patch.dict(os.environ):
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value
            values = {"NVF_PLAY_TEST_CONSOLE": CONSOLE} if name == TEXTURE else {"NVFOREVER_HOME": "{env:" + HOME + "}"}
            # Direct run_launch must also refuse; it cannot rely on the CLI's requires filter.
            launch = self.launch(values)
            with mock.patch.object(runner.subprocess, "Popen", side_effect=AssertionError("missing env placeholder reached Popen")) as start:
                code, err, _ = runner.run_launch(launch, self.env, None)
            start.assert_not_called()
        self.assertIsNone(code)
        self.assertIn(name, err)
        self.assertFalse((self.out / "game-env.log").exists())

    def test_unset_texture_refuses_before_popen(self):
        self.assert_refused(TEXTURE, None)

    def test_empty_texture_refuses_before_popen(self):
        self.assert_refused(TEXTURE, "")

    def test_unset_home_refuses_before_popen(self):
        self.assert_refused(HOME, None)

    def test_empty_home_refuses_before_popen(self):
        self.assert_refused(HOME, "")

    def test_cli_requires_skip_without_popen(self):
        for name, values in [(TEXTURE, {"NVF_PLAY_TEST_CONSOLE": CONSOLE}), (HOME, {"NVFOREVER_HOME": "{env:" + HOME + "}"})]:
            with self.subTest(name=name), mock.patch.dict(os.environ):
                os.environ.pop(name, None)
                launch = self.launch(values, [name])
                with mock.patch.object(runner.subprocess, "Popen", side_effect=AssertionError("missing opt-in reached Popen")) as start:
                    verdicts = cli.run_launches([launch], self.env, None, 1, argparse.Namespace(context=3), lambda _: None)
                start.assert_not_called()
                self.assertEqual([v.status for v in verdicts], ["SKIP"])
                self.assertIn(name, verdicts[0].reason)

    def test_own_data_folder_replaces_the_runs(self):
        # A scenario naming its own data folder (TTW's, #5841) gets it in place of the
        # run's, read from the environment; unset, the launch is refused before Popen.
        suite = load_text('[[scenario]]\nname = "game-env"\npaths = ["tools/smoke/"]\n'
                          'args = ["--play", "--data", "{env:NVF_SMOKE_SELFTEST_DATA}"]\nrun_seconds = 1\n'
                          'requires = ["NVF_SMOKE_SELFTEST_DATA"]\n')
        launch = plan(suite, suite.scenarios)[0]
        with mock.patch.dict(os.environ, {"NVF_SMOKE_SELFTEST_DATA": "own data"}):
            self.run_child(launch)
        cmd = (self.out / "game-env.cmd.txt").read_text().splitlines()[-1]
        self.assertIn('--data "own data"', cmd)
        self.assertNotIn("owned data", cmd)
        with mock.patch.dict(os.environ):
            os.environ.pop("NVF_SMOKE_SELFTEST_DATA", None)
            with mock.patch.object(runner.subprocess, "Popen", side_effect=AssertionError("reached Popen")):
                code, err, _ = runner.run_launch(launch, self.env, None)
        self.assertIsNone(code)
        self.assertIn("NVF_SMOKE_SELFTEST_DATA", err)
        # Any other --data stays the runner's.
        for args in ['"--data", "D"', '"--data={env:NVF_SMOKE_SELFTEST_DATA}"', '"--data", "{env:OTHER}"', '"--data"']:
            with self.subTest(args=args), self.assertRaises(ScenarioError):
                load_text('[[scenario]]\nname = "x"\npaths = ["a"]\nargs = ["--play", ' + args + ']\nrun_seconds = 1\n'
                          'requires = ["NVF_SMOKE_SELFTEST_DATA"]\n')

    def test_context_empty_and_literal_values_reach_child_unchanged(self):
        # This must not borrow expand()'s tool-only glob/list behavior.
        (self.out / "a.dds").write_text("not a glob expansion", encoding="utf-8")
        values = {"NVF_SMOKE_SELFTEST_LITERAL": "keep *.dds [7] with spaces", "NVF_PLAY_TEST_TILE_MENUS": "", "NVF_SMOKE_SELFTEST_REPO": "{repo}/fixture", "NVF_SMOKE_SELFTEST_SERVE": "{serve}/owned"}
        with mock.patch.dict(os.environ, {"NVF_PLAY_TEST_UNRELATED_ENV_TEST": "do not inherit"}):
            receipt = self.run_child(self.launch(values, serve=True))
        self.assertEqual(receipt["literal"], values["NVF_SMOKE_SELFTEST_LITERAL"])
        self.assertEqual(receipt["empty"], "")
        self.assertEqual(receipt["repo"], str(self.repo) + "/fixture")
        self.assertRegex(receipt["serve"], r"^http://127\.0\.0\.1:\d+/owned$")
        self.assertEqual(receipt["from_scripts"], "1")
        self.assertIsNone(receipt["unrelated_aid"])


if __name__ == "__main__":
    unittest.main()
