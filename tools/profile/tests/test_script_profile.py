"""The script profile summariser on a synthetic report (no game, no game data)."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import script_profile  # noqa: E402


def stat(calls, total_ms, self_ms, max_ms=0.1, steps=0, hitches=0):
    return {"calls": calls, "total_ns": int(total_ms * 1e6), "self_ns": int(self_ms * 1e6), "max_ns": int(max_ms * 1e6), "steps": steps, "hitches": hitches}


def report(scale=1.0):
    frames = {"frames": 100, "total_ns": int(500e6 * scale), "worst_ns": int(20e6), "over_frame": 1}
    return {
        "format": 1,
        "report": 1,
        "window_seconds": 10.0,
        "session_seconds": 60.0,
        "frames": frames,
        "session_frames": frames,
        "unbalanced": 0,
        "scripts": [
            {"name": "SweepStartup (12001875) Vanilla SWEEP.esp|SCPT 0x12001875", "window": stat(100, 300 * scale, 200 * scale, 9.0, 50000, 2), "session": stat(100, 300, 200)},
            {"name": "Other (0A000800) Other.esp|SCPT 0x0A000800", "window": stat(100, 50, 40, steps=1000), "session": stat(100, 50, 40)},
            {"name": "Vanilla SWEEP.esp|QUST 0x12000900", "window": stat(10, 10, 10, steps=10), "session": stat(10, 10, 10)},
        ],
        "functions": [
            {"name": "AddBaseEffectListEffect", "window": stat(5000, 100 * scale, 100 * scale), "session": stat(5000, 100, 100)},
            {"name": "GetAV", "window": stat(20, 2, 2), "session": stat(20, 2, 2)},
        ],
        "pairs": [{"script": "SweepStartup (12001875) Vanilla SWEEP.esp|SCPT 0x12001875", "function": "AddBaseEffectListEffect", "window": stat(5000, 100, 100)}],
        "issues": [{"kind": "script_error", "script": "SweepStartup (12001875) Vanilla SWEEP.esp|SCPT 0x12001875", "text": "step budget of 100000 statements exceeded", "count": 1}],
        "issues_dropped": 0,
    }


class SummaryTest(unittest.TestCase):
    def test_plugins_scripts_functions_and_problems(self):
        md = script_profile.summary(report())
        self.assertIn("Scripts 5.00 ms a frame on average", md)
        # The plugin rollup adds SWEEP's two scripts and puts it first.
        by_plugin = md.split("## By plugin")[1].split("##")[0]
        self.assertLess(by_plugin.index("Vanilla SWEEP.esp"), by_plugin.index("Other.esp"))
        self.assertIn("| 2.100 |", by_plugin)
        self.assertIn("AddBaseEffectListEffect", md.split("## Engine functions by own time")[1])
        self.assertIn("step budget of 100000 statements exceeded", md)
        self.assertIn("## Scripts with a run of 4 ms or more", md)
        # 200 us a call: slow per call; GetAV at 100 us has 20 calls and is listed too.
        slow = md.split("## Engine functions slow per call")[1].split("##")[0]
        self.assertIn("GetAV", slow)
        self.assertNotIn("AddBaseEffectListEffect", slow)

    def test_plugin_of_labels(self):
        self.assertEqual(script_profile.plugin_of("A (01000800) a.esp|SCPT 0x01000800"), "a.esp")
        self.assertEqual(script_profile.plugin_of("b.esp|SCPT 0x02000800"), "b.esp")
        self.assertEqual(script_profile.plugin_of("console"), "console")

    def test_compare_orders_by_change(self):
        md = script_profile.compare(report(), report(scale=0.5))
        self.assertIn("5.00 -> 2.50 ms a frame", md)
        scripts = md.split("## Scripts")[1].split("##")[0]
        first = [l for l in scripts.splitlines() if l.startswith("| ") and "before" not in l][0]
        self.assertIn("SweepStartup", first)
        self.assertIn("-1.000", first)

    def test_rejects_other_files(self):
        import json
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "x.json"
            p.write_text(json.dumps({"format": 2}), encoding="utf-8")
            with self.assertRaises(SystemExit):
                script_profile.load(p)


if __name__ == "__main__":
    unittest.main()
