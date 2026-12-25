"""The observer job NVForever's tests run is the one the generator writes now (#8759)."""
import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import observe  # noqa: E402
import observe_fixture as fx  # noqa: E402


class ObserveFixture(unittest.TestCase):
    def test_the_committed_job_is_what_the_generator_writes(self):
        with open(fx.PATH, encoding="utf-8") as f:
            committed = f.read()
        self.assertEqual(committed, fx.text(),
                         "crates/fnv-game/tests/data/observe_fixture.steps.json is stale: "
                         "run python tools/capture/observe_fixture.py and the fnv-game tests")

    def test_the_committed_smoke_job_is_what_the_generator_writes(self):
        with open(fx.SMOKE_PATH, encoding="utf-8") as f:
            self.assertEqual(f.read(), fx.smoke_text(), "run tools/capture/observe_fixture.py and commit the file")

    def test_the_job_is_a_whole_session(self):
        job = fx.job()
        kinds = [next(k for k in ("query", "console", "frames", "remember", "observe", "script") if k in s)
                 for s in job["steps"]]
        self.assertEqual(kinds[0], "query")
        self.assertIn("console", kinds)
        self.assertIn("remember", kinds)
        self.assertEqual(kinds.count("observe"), 1)
        o = next(s["observe"] for s in job["steps"] if "observe" in s)
        self.assertEqual([g["name"] for g in o["groups"]], ["nearby", "tracked"])
        self.assertEqual(sorted(e["name"] for e in o["events"]), ["OnCombatEnd", "OnDeath", "OnHit", "OnStartCombat"])
        self.assertIn("%{t0}", o["until"])

    def test_the_report_reads_lines_in_the_engines_order(self):
        # What fnv_game::observe_job writes for one sample: a line of its own first
        # (`host`), then the plugin's lines. The report must take it as it is.
        job = fx.job()
        o = next(s["observe"] for s in job["steps"] if "observe" in s)
        nearby = ["00000300|00000800|00000200|100|0|0|0|00000000|0|0|00000000"]
        tracked = nearby + ["0|00000000|0|0|0|0|0|0|0|0|0|0|0|0|0|0|50|1|0|0"]
        self.assertEqual([len(p) for p in o["fields"]["parts"]], [11, 20, 6])
        header = [1.0 + n / 1000 for n in range(2)]
        lines = [json.dumps(x) for x in (
            {"kind": "host", "game": "nvforever", "version": "0"},
            {"kind": "start", "job": job["name"], "plugin_version": 10},
            {"kind": "result", "step": 0, "label": "__modindex__", "field": fx.PLUGIN, "value": 0.0},
            {"kind": "observing", "step": 5, "label": o["label"], "fields": o["fields"], "every": 2,
             "groups": ["nearby", "tracked"]},
            *({"kind": "sample", "step": 5, "n": n, "errors": 0, "us": 1,
               "header": [header[n], 10.0 + n / 100, 30, 0, 0, 0, 0, "00000200", 0],
               "groups": {"nearby": [nearby], "tracked": [tracked]}} for n in range(2)),
            {"kind": "observed", "step": 5, "label": o["label"], "samples": 2, "reason": "until"},
            {"kind": "end", "steps": len(job["steps"])})]
        tl = observe.timeline([("ours.jsonl", lines)])
        self.assertEqual(tl["format"], observe.TIMELINE_FORMAT)
        self.assertEqual(len(tl["actors"]), 1)
        (actor,) = tl["actors"].values()
        self.assertEqual(len(actor["segments"]), 1)


if __name__ == "__main__":
    unittest.main()
