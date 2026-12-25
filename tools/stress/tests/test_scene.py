"""Unit tests for the comparison coverage added to tools/stress (no game needed):
`compare scene`, a walking/running tour, a fixed-duration soak and the memory trend.
Run: `python -m unittest discover -s tools/stress/tests`."""
from __future__ import annotations

import os
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from stress import cli, comparison, scene, telemetry, tour

CAMPAIGN = textwrap.dedent("""\
    [defaults]
    seconds = 60
    every = 5
    size = "1920x1080"
    graphics = "enhanced"

    [[scenario]]
    name = "goodsprings-noon"
    title = "Goodsprings, noon"
    group = "stand"
    args = ["--cell", "Goodsprings", "--hour", "12"]

    [[scenario]]
    name = "repconn-rocket-lab"
    title = "REPCONN's rocket lab, standing in the reception hall"
    group = "stand"
    args = ["--cell", "RocketLabMid", "--hour", "12"]
    seconds = 45

    [[scenario]]
    name = "walk-repconn"
    title = "Walk from the road to REPCONN"
    group = "move"
    args = ["--cell", "Goodsprings", "--hour", "12"]
    aids = { NVF_PLAY_TEST_MOVE = "3:1:0:1" }

    [[scenario]]
    name = "battle-10"
    title = "A 10-a-side battle"
    group = "battle"
    seconds = 90
    [scenario.battle]
    per_side = 10

    [[scenario]]
    name = "fly-mojave"
    title = "Free camera across the Mojave"
    group = "stream"
    play = false
    args = ["--cell", "Goodsprings", "--hour", "12"]
""")


class Scene(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "campaign.toml"
        self.path.write_text(CAMPAIGN, encoding="utf-8")

    def tearDown(self):
        self.dir.cleanup()

    def test_a_scene_is_the_campaigns_scenario_launch(self):
        defaults, scenes = scene.load(self.path)
        self.assertEqual(set(scenes), {"goodsprings-noon", "repconn-rocket-lab", "walk-repconn", "battle-10", "fly-mojave"})
        args, aids, seconds = scene.launch_args(defaults, scenes["repconn-rocket-lab"])
        self.assertEqual(args[:4], ["--cell", "RocketLabMid", "--hour", "12"])
        self.assertIn("--no-voice", args)
        self.assertIn("--log-frame-times", args)
        self.assertEqual(aids, {"NVF_PLAY_TEST_SAMPLE": "5"})
        self.assertEqual(seconds, 45.0)
        # Overriding seconds keeps the scenario's args and aids.
        self.assertEqual(scene.launch_args(defaults, scenes["repconn-rocket-lab"], 10)[2], 10.0)

    def test_a_moving_scene_keeps_its_own_aid_and_defaults_fill_the_rest(self):
        defaults, scenes = scene.load(self.path)
        args, aids, seconds = scene.launch_args(defaults, scenes["walk-repconn"])
        self.assertEqual(aids["NVF_PLAY_TEST_MOVE"], "3:1:0:1")
        self.assertEqual(aids["NVF_PLAY_TEST_SAMPLE"], "5")
        self.assertEqual(args[args.index("--size") + 1], "1920x1080")
        self.assertEqual(seconds, 60.0)

    def test_a_battle_scene_gets_the_battle_layout_and_placement(self):
        defaults, scenes = scene.load(self.path)
        args, aids, seconds = scene.launch_args(defaults, scenes["battle-10"])
        self.assertIn("NVF_PLAY_TEST_BATTLE", aids)
        self.assertEqual(args[0], "--cell")
        self.assertEqual(args[1], "Goodsprings")
        self.assertTrue(any(a.startswith("--pos=") for a in args))
        self.assertEqual(seconds, 90.0)

    def test_a_free_camera_scene_is_refused_before_any_launch(self):
        with self.assertRaises(SystemExit) as e:
            scene.check("fly-mojave", self.path)
        self.assertIn("free-camera", str(e.exception))
        with self.assertRaises(SystemExit):
            scene.check("no-such-scene", self.path)

    def test_the_real_campaign_has_the_standing_scenes_the_issue_names(self):
        _, scenes = scene.load()
        self.assertIn("goodsprings-noon", scenes)
        self.assertIn("repconn-rocket-lab", scenes)
        self.assertIn("novac-morning", scenes)

    def test_compare_scene_parses_and_a_scene_without_frames_is_incomplete(self):
        a = cli.parser().parse_args(["compare", "scene", "--scene", "goodsprings-noon", "--exe-base", "a", "--exe-candidate", "b"])
        self.assertEqual((a.test, a.scene, a.seconds), ("scene", "goodsprings-noon", None))
        self.assertIn("scene", cli.COMPARISON_TESTS)
        self.assertEqual(comparison.scenario_failures(a, {"frames": None}, []), ["scene logged no frame summary"])
        self.assertEqual(comparison.scenario_failures(a, {"frames": {"count": 10}}, []), [])


class Move(unittest.TestCase):
    def test_a_walking_route_says_so_and_stays_a_route(self):
        text = tour.route_text("WastelandNV", [(0, 0), (1000, 0)], 500, 1, 2, move="walk")
        self.assertIn("\nmove walk\n", text)
        self.assertIn("\ndwell 1\n", text)
        self.assertNotIn("move", tour.route_text("WastelandNV", [(0, 0), (1000, 0)], 500, 1, 2))
        # A slice of a route keeps the move line; a `move` line is not a waypoint.
        self.assertIn("move walk", tour.slice_route_text(text, "1:2"))
        self.assertFalse(tour.is_route_point("move walk"))

    def test_tour_and_soak_parse_the_move_and_duration_options(self):
        a = cli.parser().parse_args(["run", "tour", "--move", "walk"])
        self.assertEqual(a.move, "walk")
        self.assertIsNone(cli.parser().parse_args(["run", "tour"]).move)
        s = cli.parser().parse_args(["run", "soak", "--duration", "1800"])
        self.assertEqual(s.duration, 1800.0)
        self.assertIsNone(cli.parser().parse_args(["run", "soak"]).duration)

    def test_a_walked_or_run_tour_time_limit_scales_with_the_step_and_the_speed(self):
        walk = cli.parser().parse_args(["run", "tour", "--move", "walk", "--step", "1024"])
        run = cli.parser().parse_args(["run", "tour", "--move", "run", "--step", "1024"])
        big = cli.parser().parse_args(["run", "tour", "--move", "walk", "--step", "2048"])
        # 1024 units at 86.8 units/s is about 11.8 s a step; at 344 units/s about 3 s.
        self.assertAlmostEqual(cli.tour_time_limit(walk, 10), 10 * 1024 / 86.8 + 300)
        self.assertAlmostEqual(cli.tour_time_limit(run, 10), 10 * 1024 / 344.0 + 300)
        self.assertAlmostEqual(cli.tour_time_limit(big, 10), 2 * cli.tour_time_limit(walk, 10) - 300)
        self.assertGreater(cli.tour_time_limit(walk, 10), 10 * 8.0 + 300)
        tele = cli.parser().parse_args(["run", "tour", "--dwell", "1"])
        self.assertAlmostEqual(cli.tour_time_limit(tele, 10), 10 * (1.0 + 3.0) + 300)


class Trend(unittest.TestCase):
    def test_a_memory_trend_is_the_least_squares_slope_over_the_samples(self):
        samples = [{"t": 0, "working set": 1000, "private bytes": 500}, {"t": 10, "working set": 1100, "private bytes": 520},
                   {"t": 20, "working set": 1200, "private bytes": 540}]
        trend = tour.memory_trend(samples)
        self.assertAlmostEqual(trend["working set"]["per_second"], 10.0)
        self.assertAlmostEqual(trend["private bytes"]["per_second"], 2.0)
        self.assertEqual((trend["working set"]["first"], trend["working set"]["last"]), (1000, 1200))
        self.assertEqual(trend["working set"]["change"], 200)
        self.assertEqual(trend["working set"]["span_seconds"], 20.0)
        self.assertEqual(trend["private bytes"]["samples"], 3)

    def test_a_trend_needs_two_samples_and_reports_no_slope_at_one_time(self):
        self.assertEqual(tour.memory_trend([{"t": 0, "working set": 1}]), {})
        one_time = tour.memory_trend([{"t": 5, "working set": 1}, {"t": 5, "working set": 2}])
        self.assertIsNone(one_time["working set"]["per_second"])

    def test_a_drop_is_printed_with_a_minus_sign(self):
        res = {"status": "ok", "laps_done": 1, "laps_asked": 1, "samples": 2, "frames": None, "peak": {},
               "memory_trend": {"working set": {"first": 100 * 2**20, "last": 50 * 2**20, "change": -50 * 2**20,
                                                "span_seconds": 10.0, "per_second": -5 * 2**20}},
               "possible_leaks": {}, "crash_groups": [], "tail": []}
        rows = [ln for ln in tour.report(res) if ln.startswith("| working set |")]
        self.assertEqual(rows, ["| working set | 100 MB | 50 MB | -50 MB | 10 | -5242880 |"])


class TildePath(unittest.TestCase):
    def test_a_start_line_that_abbreviates_home_as_tilde_matches(self):
        with tempfile.TemporaryDirectory() as td:
            home = Path(td) / "run.home"
            path = home / "logs" / "frame-telemetry-1.jsonl"
            path.parent.mkdir(parents=True)
            path.write_text("", encoding="utf-8")
            with mock.patch.dict(os.environ, {"HOME": td}):
                self.assertTrue(telemetry._same_path("~/run.home/logs/frame-telemetry-1.jsonl", path, home))
                self.assertTrue(telemetry._same_path("run.home/logs/frame-telemetry-1.jsonl", path, home))
                self.assertFalse(telemetry._same_path("~/other/logs/frame-telemetry-1.jsonl", path, home))


class Duration(unittest.TestCase):
    def test_a_fixed_duration_soak_is_complete_only_when_the_clock_ran(self):
        a = cli.parser().parse_args(["run", "soak", "--duration", "600"])
        self.assertEqual(comparison.scenario_failures(a, {"duration_seconds": 601}, []), [])
        self.assertTrue(comparison.scenario_failures(a, {"duration_seconds": 580}, []))
        self.assertTrue(comparison.scenario_failures(a, {"duration_seconds": None}, []))
        # Without --duration a soak is still judged by its laps.
        b = cli.parser().parse_args(["run", "soak", "--laps", "2"])
        self.assertTrue(comparison.scenario_failures(b, {"laps_done": 1}, []))


if __name__ == "__main__":
    unittest.main()
