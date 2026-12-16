"""Check the authored cape fixture, real launch arguments and motion oracle."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import sys
import os

HERE = Path(__file__).resolve().parent.parent
REPO = HERE.parent.parent
EXAMPLE = REPO / "examples/codemods/cape"
sys.path.insert(0, str(HERE))
from smoke.plan import plan  # noqa: E402
from smoke.runner import Env, judge, run_launch  # noqa: E402
from smoke.scenarios import load  # noqa: E402

spec = importlib.util.spec_from_file_location("cape_fixture", EXAMPLE / "make_fixture.py")
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


class CodeModCape(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.suite = load(HERE / "scenarios")
        cls.scenario = cls.suite.by_name()["codemod-cape"]

    def test_authored_fixture_is_reproducible_and_stages_in_an_empty_home(self):
        nif = fixture.cape_nif()
        self.assertEqual(nif, fixture.cape_nif())
        self.assertTrue(nif.startswith(b"Gamebryo File Format, Version 20.2.0.7\n"))
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder) / "cape home"
            fixture.stage(home)
            self.assertEqual((home / "mods/meshes" / fixture.MODEL).read_bytes(), nif)
            self.assertEqual((home / "mods" / fixture.PLUGIN).read_bytes(), fixture.cape_plugin())
            with self.assertRaises(FileExistsError):
                fixture.stage(home)

    def test_launch_uses_the_staged_home_and_compiled_guest(self):
        launch, = plan(self.suite, [self.scenario])
        with tempfile.TemporaryDirectory(prefix="cape smoke ") as directory:
            out = Path(directory)
            home = out / "cape home"
            fixture.stage(home)
            guest = out / "repo with spaces" / "examples/codemods/cape"
            guest.mkdir(parents=True)
            (guest / "mod.wasm").write_bytes(b"runner fixture")
            check = out / "verify.py"
            check.write_text(
                "import os, sys\nfrom pathlib import Path\n"
                "args = sys.argv[1:]\n"
                "assert (Path(args[args.index('--codemod')+1])/'mod.wasm').is_file()\n"
                "home = Path(os.environ['NVFOREVER_HOME'])\n"
                "assert (home/'mods/NVFCapeSmoke.esp').is_file()\n"
                "assert (home/'mods/meshes/nvf_smoke/cape.nif').is_file()\n"
                "assert 'NVFCapeSmoke.esp' in args\n"
                "assert 'player.equipitem 01000800' in os.environ['NVF_PLAY_TEST_CONSOLE']\n"
                "assert os.environ['NVF_PLAY_TEST_CODEMOD_CAPE'] == '1'\n",
                encoding="utf-8",
            )
            if os.name == "nt":
                exe = out / "verify.cmd"
                exe.write_text(f'@"{sys.executable}" "{check}" %*\n', encoding="utf-8")
            else:
                exe = out / "verify.sh"
                exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{check}" "$@"\n', encoding="utf-8")
                exe.chmod(0o755)
            env = Env(repo=out / "repo with spaces", out=out, exe=exe, data="authored-data", fnvtool=None)
            with patch.dict(os.environ, {"NVF_SMOKE_CODEMOD_CAPE_HOME": str(home)}):
                code, error, _ = run_launch(launch, env, None)
            self.assertEqual((code, error), (0, ""), (out / "codemod-cape.log").read_text())

    def test_oracle_requires_real_motion_and_first_person_restore(self):
        lines = [
            "codemod cape smoke: four bones changed across frames using authored NIF data",
            "codemod cape smoke: four bones restored in first person",
            "run finished",
        ]
        self.assertEqual(judge(self.scenario, lines, 0).status, "PASS")
        for bad in (
            [lines[0], lines[-1]], lines[1:], [lines[1], lines[0], lines[-1]],
            lines + ["codemod[cape]: visual tier stopped"],
            lines + ["codemod[cape]: visual init failed"],
        ):
            self.assertEqual(judge(self.scenario, bad, 0).status, "FAIL")
