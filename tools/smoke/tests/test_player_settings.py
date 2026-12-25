"""The settings a smoke game launch starts with: a player's fresh install (#7903).

A launch without a home of its own runs in `<out>/<launch>.home` holding the INI a fresh
install gets (smoke/player.py); one that names a home keeps it; every remaining difference
from a player's start is listed in `player.DIFFERENCES`. No game data: a stand-in child
records what it was given.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from smoke import player, runner  # noqa: E402
from smoke.plan import plan  # noqa: E402
from smoke.scenarios import load_text  # noqa: E402

REPO = Path(__file__).resolve().parents[3]

CHILD = r'''import json, os, sys
from pathlib import Path
home = os.environ.get("NVFOREVER_HOME")
ini = Path(home) / "NVForever.ini" if home else None
lod = Path(home) / "cache" / "lod" if home else None
print("child receipt " + json.dumps({
    "argv": sys.argv[1:], "cwd": os.getcwd(), "home": home,
    "ini": ini.read_text(encoding="utf-8") if ini and ini.is_file() else None,
    "home_files": sorted(p.name for p in Path(home).iterdir()) if home and Path(home).is_dir() else None,
    "lod_files": sorted(p.name for p in lod.iterdir()) if lod and lod.is_dir() else None,
    "env": {k: v for k, v in os.environ.items() if k.startswith(("NVF_", "NVFOREVER_"))},
}))
if home and os.environ.get("NVF_SMOKE_SELFTEST_WRITE"):
    # As the game does: a setting written into the home's INI, a pipeline cache kept, a
    # generated LOD tile baked into the (shared) cache.
    with open(ini, "a", encoding="utf-8") as f:
        f.write("[Settings]\ngore-shake=1\n")
    (Path(home) / "cache" / "pipelines").mkdir(parents=True)
    (Path(home) / "cache" / "pipelines" / "key.bin").write_text("driver", encoding="utf-8")
    (lod / "tile.bin").write_text("baked", encoding="utf-8")
'''


def ini_lines(text):
    return [line.strip() for line in text.splitlines()]


class FreshIniTests(unittest.TestCase):
    def test_the_fixture_is_the_launchers_first_ini(self):
        # fnv-install's `the_smoke_runs_fresh_ini_is_the_launchers` holds it equal to
        # Config::to_ini; here: the header the player reads, the empty Path and the mark.
        lines = ini_lines(player.FRESH_INI.read_text(encoding="utf-8"))
        self.assertIn("[Game]", lines)
        self.assertIn("Path=", lines)
        self.assertIn("FirstStart=1", lines)
        self.assertIn("; To use hand-built Pip-Boy pages, add a [UI] section with an empty TileMenus= line.", lines)
        self.assertFalse([line for line in lines if line.startswith("[") and line != "[Game]"],
                         "a fresh install's INI sets no setting: every row starts at its default")
        self.assertTrue(str(player.FRESH_INI).startswith(str(REPO / "tools" / "smoke" / "fixtures")))

    def test_the_game_folder_is_the_one_holding_data(self):
        game = Path(tempfile.gettempdir()) / "Fallout New Vegas"
        text = player.fresh_ini(player.game_dir_of(str(game / "Data")))
        self.assertIn(f"Path={game}", ini_lines(text))
        self.assertEqual(ini_lines(text).count("FirstStart=1"), 1)
        self.assertNotIn("Path=", ini_lines(text), "the empty Path is replaced, not added to")
        self.assertEqual(player.game_dir_of(None), "")

    def test_only_a_missing_or_empty_home_is_replaced(self):
        self.assertTrue(player.needs_home({}))
        self.assertTrue(player.needs_home({"NVFOREVER_HOME": ""}))
        self.assertFalse(player.needs_home({"NVFOREVER_HOME": "own-home"}))


class LaunchHomeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="nvf player settings ")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.out = self.root / "out"
        self.out.mkdir()
        self.data = self.root / "game" / "Data"
        self.data.mkdir(parents=True)
        child = self.root / "child.py"
        child.write_text(CHILD, encoding="utf-8")
        if os.name == "nt":
            self.exe = self.root / "child.cmd"
            self.exe.write_text(f'@"{sys.executable}" "{child}" %*\n', encoding="utf-8")
        else:
            self.exe = self.root / "child.sh"
            self.exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{child}" "$@"\n', encoding="utf-8")
            self.exe.chmod(0o755)
        self.said = []
        self.env = runner.Env(repo=self.root, out=self.out, exe=self.exe, data=str(self.data), fnvtool=None,
                              say=self.said.append)

    def launch(self, env, name="player-start", args=("--play",)):
        text = "\n".join([
            "[[scenario]]", f'name = "{name}"', 'paths = ["tools/smoke/"]', f"args = {json.dumps(list(args))}",
            "run_seconds = 1",
            "env = { " + ", ".join(json.dumps(k) + " = " + json.dumps(v) for k, v in env.items()) + " }",
        ])
        suite = load_text(text)
        return plan(suite, suite.scenarios)[0]

    def run_child(self, launch):
        code, err, _ = runner.run_launch(launch, self.env, None)
        self.assertEqual((code, err), (0, ""))
        lines = (self.out / f"{launch.name}.log").read_text(encoding="utf-8").splitlines()
        rows = [line[len("child receipt "):] for line in lines if line.startswith("child receipt ")]
        self.assertEqual(len(rows), 1, lines)
        return json.loads(rows[0])

    def test_a_launch_without_a_home_starts_from_a_fresh_install(self):
        for env in ({"NVF_PLAY_TEST_SCRIPT_MENUS": "0.3"}, {"NVFOREVER_HOME": "", "NVF_PLAY_TEST_SCRIPT_MENUS": "0.3"}, {}):
            with self.subTest(env=env):
                receipt = self.run_child(self.launch(env))
                home = self.out / "player-start.home"
                self.assertEqual(Path(receipt["home"]), home.absolute(), "the launch's own home, beside its log")
                self.assertEqual(receipt["ini"], player.fresh_ini(str(self.data.parent)))
                self.assertIn(f"Path={self.data.parent}", ini_lines(receipt["ini"]))
                self.assertIn("FirstStart=1", ini_lines(receipt["ini"]))
                self.assertEqual(receipt["home_files"], ["NVForever.ini", "cache"])
                self.assertIn(f"NVFOREVER_HOME={home.absolute()}", (self.out / "player-start.cmd.txt").read_text(encoding="utf-8"))

    def test_an_inherited_home_does_not_reach_the_launch(self):
        # Before #7903 a launch without a home ran in whatever NVFOREVER_HOME the shell had,
        # or the machine owner's own home without one.
        with unittest.mock.patch.dict(os.environ, {"NVFOREVER_HOME": str(self.root / "my real home")}):
            receipt = self.run_child(self.launch({}))
        self.assertEqual(Path(receipt["home"]), (self.out / "player-start.home").absolute())

    def test_each_launch_starts_afresh_and_shares_only_the_lod_cache(self):
        write = self.launch({"NVF_SMOKE_SELFTEST_WRITE": "1"}, name="writes")
        first = self.run_child(write)
        home = Path(first["home"])
        self.assertIn("gore-shake=1", (home / "NVForever.ini").read_text(encoding="utf-8"), "the game writes its own INI")
        self.assertFalse((home / "cache" / "pipelines").exists(), "the pipeline cache is dropped after the launch")
        self.assertEqual((self.out / "player-cache" / "lod" / "tile.bin").read_text(encoding="utf-8"), "baked",
                         "the LOD cache baked in the home is the shared one")
        # The same launch again (the next run): a fresh INI, the LOD cache still warm.
        again = self.run_child(write)
        self.assertEqual(again["ini"], player.fresh_ini(str(self.data.parent)), "nothing kept from the last launch's INI")
        self.assertEqual(again["lod_files"], ["tile.bin"])
        # Another launch: its own home, the same LOD cache.
        other = self.run_child(self.launch({}, name="other"))
        self.assertNotEqual(other["home"], first["home"])
        self.assertEqual(other["lod_files"], ["tile.bin"])
        # Removing a home leaves the shared cache alone.
        player.remove_home(home)
        self.assertFalse(home.exists())
        self.assertTrue((self.out / "player-cache" / "lod" / "tile.bin").is_file())

    def test_a_scenarios_own_home_is_kept_as_written(self):
        receipt = self.run_child(self.launch({"NVFOREVER_HOME": "own-home"}))
        self.assertEqual(receipt["home"], "own-home")
        self.assertIsNone(receipt["ini"], "a home the scenario names is not given the fresh INI")
        self.assertFalse((self.out / "player-start.home").exists())

    def test_the_runner_adds_only_the_listed_differences(self):
        # Every value the runner puts on a game launch beside the scenario's own is in
        # player.DIFFERENCES: the command line's switches and the environment's names.
        # Run from an environment with no NVF_/NVFOREVER_ names of its own: the runner passes
        # the shell's through, and CI's smoke step sets NVF_SMOKE_BASE (#7978), which the
        # runner did not add.
        own = {k: v for k, v in os.environ.items() if not k.startswith(("NVF_", "NVFOREVER_"))}
        with unittest.mock.patch.dict(os.environ, own, clear=True):
            receipt = self.run_child(self.launch({"NVF_PLAY_TEST_SCRIPT_MENUS": "0.3"}))
        listed = " ".join(what for what, _ in player.DIFFERENCES)
        added_env = set(receipt["env"]) - {"NVF_PLAY_TEST_SCRIPT_MENUS", "NVFOREVER_HOME"}
        self.assertEqual(added_env, {runner.MUTE, runner.FROM_SCRIPTS})
        for name in added_env:
            self.assertIn(name, listed)
        switches = [a for a in receipt["argv"] if a.startswith("--") and a != "--play"]
        self.assertEqual(switches, ["--data", "--no-messages", "--run-seconds"])
        for switch in switches:
            self.assertIn(switch, listed)
        self.assertIn("<launch>.home", listed)
        for what, why in player.DIFFERENCES:
            self.assertTrue(what and len(why) > 20, f"{what}: says why")

    def test_the_aids_named_in_the_list_exist(self):
        listed = " ".join(what + " " + why for what, why in player.DIFFERENCES)
        set_here = set(re.findall(r"\b(NVF_PLAY_[A-Z_]+)=", listed))
        self.assertEqual(set_here, {runner.MUTE, runner.FROM_SCRIPTS})
        for prefix in runner.AID_PREFIXES:
            self.assertIn(prefix, listed)


if __name__ == "__main__":
    unittest.main()
