"""Check the actual launcher arguments and the hello smoke's log oracle."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))
from smoke.plan import plan  # noqa: E402
from smoke.runner import Env, judge, run_launch  # noqa: E402
from smoke.scenarios import load  # noqa: E402


class CodeModHello(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.suite = load(HERE / "scenarios")
        cls.scenario = cls.suite.by_name()["codemod-hello"]

    def test_launch_passes_package_as_one_arg_and_an_isolated_home(self):
        launch, = plan(self.suite, [self.scenario])
        with tempfile.TemporaryDirectory(prefix="hello smoke ") as folder:
            out = Path(folder)
            repo = out / "repo with spaces"
            guest = repo / "examples/codemods/hello"
            guest.mkdir(parents=True)
            (guest / "mod.wasm").write_bytes(b"authored runner fixture")
            child = out / "record.py"
            child.write_text(
                "import json, os, sys\nfrom pathlib import Path\n"
                "args = sys.argv[1:]\n"
                "folder = Path(args[args.index('--codemod')+1])\n"
                "assert (folder/'mod.wasm').is_file()\n"
                "print(json.dumps({'folder': str(folder.resolve()), "
                "'home': str(Path(os.environ['NVFOREVER_HOME']).resolve()), "
                "'console': os.environ['NVF_PLAY_TEST_CONSOLE'], "
                "'handoff': os.environ['NVF_PLAY_TEST_HANDOFF_EXIT']}))\n",
                encoding="utf-8",
            )
            if os.name == "nt":
                exe = out / "record.cmd"
                exe.write_text(f'@"{sys.executable}" "{child}" %*\n', encoding="utf-8")
            else:
                exe = out / "record.sh"
                exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{child}" "$@"\n', encoding="utf-8")
                exe.chmod(0o755)
            env = Env(repo=repo, out=out, exe=exe, data="authored-data", fnvtool=None)
            with patch.dict(os.environ, {"NVF_SMOKE_CODEMOD_HELLO": "1"}):
                code, error, _ = run_launch(launch, env, None)
            self.assertEqual((code, error), (0, ""))
            actual = json.loads((out / f"{launch.name}.log").read_text(encoding="utf-8"))
            self.assertEqual(Path(actual["folder"]), guest)
            self.assertEqual(Path(actual["home"]), out / "codemod-hello-home")
            self.assertEqual(actual["handoff"], "1")
            for line in ("Hello_Add 2 3", "save codemod-hello", "load codemod-hello"):
                self.assertIn(line, actual["console"])

    def test_judge_requires_the_restored_counter_after_loading(self):
        lines = [
            "codemod[hello]: Hello from hello 0.1.0",
            "codemod[hello]: Hello_Add: saved calls 1, instance calls 1",
            "console: codemod[hello]: Hello_Add >> 5",
            "save: wrote codemod-hello.nvfsave",
            "load: restored codemod-hello.nvfsave",
            "codemod[hello]: game-loaded: saved calls 1",
            "test aid NVF_PLAY_TEST_HANDOFF_EXIT: the new run took over and its world is in",
        ]
        self.assertEqual(judge(self.scenario, lines, 0).status, "PASS")
        for index, wrong in ((2, "Hello_Add >> 0"), (5, "codemod[hello]: game-loaded: saved calls 0")):
            changed = lines[:]
            changed[index] = wrong
            self.assertEqual(judge(self.scenario, changed, 0).status, "FAIL")
