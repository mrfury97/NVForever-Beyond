"""Tests for tools/capture/observe_ours.py: no game is started (#8759)."""
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import observe  # noqa: E402
import observe_ours as oo  # noqa: E402

CAMPAIGN = {"format": observe.CAMPAIGN_FORMAT, "name": "two", "defaults": {"track": ["0x00104C0C"]},
            "sessions": [{"name": "a", "hours": 0.5, "go": {"coc": "SomeCell"}},
                         {"name": "b", "hours": 0.25, "timescale": 60}]}
OBSERVE_DIR = os.path.join(os.path.dirname(HERE), "observe")


class Launches(unittest.TestCase):
    def test_one_launch_a_session_with_the_aid_and_reports_off(self):
        todo = oo.launches(CAMPAIGN, None, "out", "nvforever", "Data", save="s.fos", extra=["--cell", "X"])
        self.assertEqual([t["session"] for t in todo], ["a", "b"])
        a = todo[0]
        self.assertEqual(a["args"], ["nvforever", "--data", "Data", *oo.BASE_ARGS, "--cell", "X"])
        self.assertEqual(a["env"]["NVF_PLAY_TEST_OBSERVE"], a["job_path"])
        self.assertEqual(a["env"]["NVF_PLAY_TEST_OBSERVE_OUT"], a["out"])
        self.assertEqual(a["env"]["NVF_PLAY_TEST_START_FOS"], "s.fos")
        self.assertEqual(a["env"]["NVF_REPORTS"], "0")
        self.assertTrue(a["env"]["NVFOREVER_HOME"].startswith("out"))
        # 0.5 game hours at TimeScale 30 is a real minute; 0.25 at 60 is 15 s; plus the margin.
        self.assertEqual([t["timeout"] for t in todo], [60 + observe.SESSION_MARGIN, 15 + observe.SESSION_MARGIN])
        self.assertNotIn("NVF_PLAY_TEST_START_FOS", oo.launches(CAMPAIGN, None, "out", "x", "Data")[0]["env"])

    def test_the_job_is_the_one_the_original_gets(self):
        todo = oo.launches(CAMPAIGN, None, "out", "nvforever", "Data", only=["b"])
        self.assertEqual(len(todo), 1)
        (_, (_, job)), = observe.campaign_jobs(CAMPAIGN, None, only=["b"]).items()
        self.assertEqual(todo[0]["job"], job)

    def test_the_silver_rush_campaign_makes_jobs(self):
        with open(os.path.join(OBSERVE_DIR, "silver_rush_intro.campaign.json"), encoding="utf-8") as f:
            c = json.load(f)
        names = {n.lower() for s in [c["defaults"], *c["sessions"]] for n in s.get("track", [])}
        names |= {"vms29a", "freesidesilverrush", "vnpcfollowers"}
        edids = {n: 0x00100000 + k for k, n in enumerate(sorted(names))}
        todo = oo.launches(c, edids, "out", "nvforever", "Data")
        self.assertEqual([t["session"] for t in todo], ["alone", "with_boone"])
        for t in todo:
            o = next(s["observe"] for s in t["job"]["steps"] if "observe" in s)
            self.assertEqual(sorted(e["name"] for e in o["events"]), ["OnCombatEnd", "OnDeath", "OnHit", "OnStartCombat"])
            self.assertIn(["vms29a_stage", "num"], o["fields"]["header"])


class Ended(unittest.TestCase):
    def write(self, text):
        d = tempfile.mkdtemp()
        p = os.path.join(d, "o.jsonl")
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        return p

    def test_how_an_output_ended(self):
        self.assertEqual(oo.ended(self.write('{"kind": "start"}\n{"kind": "end", "steps": 3}\n')), "ended")
        self.assertEqual(oo.ended(self.write('{"kind": "start"}\n{"kind": "sample", "n": 0}\n')), "cut off")
        self.assertEqual(oo.ended(self.write('{"kind": "start"}\n{"kind": "end", "steps": 3}\n{"kind": "sam')), "ended")
        self.assertEqual(oo.ended(self.write("")), "no output")
        self.assertEqual(oo.ended(os.path.join(tempfile.mkdtemp(), "missing.jsonl")), "no output")


class Run(unittest.TestCase):
    def campaign_file(self, d):
        p = os.path.join(d, "c.campaign.json")
        with open(p, "w", encoding="utf-8") as f:
            json.dump(CAMPAIGN, f)
        return p

    def go(self, argv, run):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = oo.main(argv, run=run)
        return code, out.getvalue(), err.getvalue()

    def test_run_writes_the_jobs_and_reports_each_session(self):
        d = tempfile.mkdtemp()
        seen = []

        def fake(args, env, stdout, stderr, timeout):
            seen.append((args, env["NVF_PLAY_TEST_OBSERVE"], timeout))
            with open(env["NVF_PLAY_TEST_OBSERVE"], encoding="utf-8") as f:
                self.assertEqual(json.load(f)["format"], "fnv.capture.steps/1")
            # Session a ends; session b is stopped by its timeout after one line.
            with open(env["NVF_PLAY_TEST_OBSERVE_OUT"], "w", encoding="utf-8") as f:
                f.write('{"kind": "start"}\n')
                if "_01_" in env["NVF_PLAY_TEST_OBSERVE"]:
                    f.write('{"kind": "end", "steps": 1}\n')
            if "_02_" in env["NVF_PLAY_TEST_OBSERVE"]:
                raise subprocess.TimeoutExpired(args, timeout)
            return subprocess.CompletedProcess(args, 0)

        # Editor IDs need no Data here: the campaign tracks a FormID. `--data` is still
        # required, and read by cs.edid_index; point it at an empty folder.
        orig = oo.cs.edid_index
        oo.cs.edid_index = lambda data: {"somecell": 0x00100000}
        try:
            code, out, err = self.go(["run", self.campaign_file(d), "--exe", "nvf", "--data", d, "-o", d], fake)
        finally:
            oo.cs.edid_index = orig
        self.assertEqual(code, 2, err)
        self.assertEqual(len(seen), 2)
        with open(os.path.join(d, "two.ours.run.json"), encoding="utf-8") as f:
            report = json.load(f)
        self.assertEqual(report["format"], oo.RUN_FORMAT)
        self.assertEqual([s["status"] for s in report["sessions"].values()], ["ended", "timed out"])
        self.assertEqual([s["exit_code"] for s in report["sessions"].values()], [0, None])

    def test_no_exe_is_bad_input(self):
        d = tempfile.mkdtemp()
        old = os.environ.pop("NVF_EXE", None)
        try:
            code, _, err = self.go(["plan", self.campaign_file(d), "--data", d], None)
        finally:
            if old is not None:
                os.environ["NVF_EXE"] = old
        self.assertEqual(code, 1)
        self.assertIn("no nvforever", err)


if __name__ == "__main__":
    unittest.main()
