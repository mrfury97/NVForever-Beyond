"""[design, #2573] Paired comparisons with synthetic logs, without game data."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from smoke.expect import Expect, ScenarioError, check_one  # noqa: E402
from smoke.scenarios import load  # noqa: E402


class AboveTests(unittest.TestCase):
    def compare(self, lines, **extra):
        return check_one(Expect.parse(dict(re=r"fighter (\S+)", above=r"watcher (\S+)", **extra)), lines)

    def test_pass_pairs_in_matching_line_order(self):
        result = self.compare(["watcher 1,200", "fighter 1,201", "unrelated", "fighter -2.5", "watcher -3"])
        self.assertTrue(result.ok, result.detail)

    def test_named_n_takes_precedence_over_first_group(self):
        e = Expect.parse({"re": r"fighter (\d+) (?P<n>\d+)", "above": r"watcher (\d+) (?P<n>\d+)"})
        self.assertTrue(check_one(e, ["fighter 0 10", "watcher 99 9"]).ok)

    def test_every_failing_pair_is_listed(self):
        result = self.compare(["fighter 8", "watcher 7", "fighter 5", "watcher 5", "fighter 2", "watcher 3"])
        self.assertFalse(result.ok)
        self.assertEqual(result.what, "above")
        self.assertNotIn("pair 1:", result.detail)
        self.assertIn("pair 2: 5 > 5 failed", result.detail)
        self.assertIn("pair 3: 2 > 3 failed", result.detail)
        self.assertEqual(result.context, ["fighter 5", "watcher 5", "fighter 2", "watcher 3"])

    def test_unequal_counts_name_both_counts(self):
        for lines, counts in [(["fighter 2", "fighter 3", "watcher 1"], (2, 1)),
                              (["fighter 2", "watcher 1", "watcher 1"], (1, 2)),
                              (["watcher 1"], (0, 1)), (["fighter 2"], (1, 0))]:
            with self.subTest(counts=counts):
                result = self.compare(lines)
                self.assertFalse(result.ok)
                self.assertIn(f"re matched {counts[0]} lines; above matched {counts[1]} lines", result.detail)

    def test_no_lines_fails_even_with_count_zero(self):
        result = self.compare([], count=0)
        self.assertFalse(result.ok)
        self.assertIn("re matched 0 lines; above matched 0 lines", result.detail)

    def test_count_does_not_skip_comparison(self):
        self.assertFalse(self.compare(["fighter 1", "watcher 2"], count=1).ok)
        self.assertFalse(self.compare(["fighter 2", "watcher 1"], count=2).ok)
        self.assertTrue(self.compare(["fighter 2", "watcher 1"], count=1).ok)

    def test_invalid_number_is_a_failing_pair(self):
        for a, b in [("bad", "1"), ("2", "bad"), ("nan", "1")]:
            with self.subTest(a=a, b=b):
                self.assertFalse(self.compare([f"fighter {a}", f"watcher {b}"]).ok)

    def test_optional_capture_without_a_number_fails(self):
        e = Expect.parse({"re": r"fighter(?: (\d+))?", "above": r"watcher (\d+)"})
        self.assertFalse(check_one(e, ["fighter", "watcher 1"]).ok)

    def test_parse_requires_re_and_both_capture_groups(self):
        for item in [{"text": "fighter", "above": r"watcher (\d+)"},
                     {"re": "fighter", "above": r"watcher (\d+)"},
                     {"re": r"fighter (\d+)", "above": "watcher"},
                     {"re": r"fighter (\d+)", "above": "("}]:
            with self.subTest(item=item), self.assertRaises(ScenarioError):
                Expect.parse(item)

    def test_scenario_matches_call_log_formats(self):
        suite = load(Path(__file__).resolve().parent.parent / "scenarios")
        scenario = next(s for s in suite.scenarios if s.name == "detection-combat-target-sneak")
        lines = ["run finished", "detection summary",
                 "alert: GoodspringsSettler01Ref 00104F03 Alert → Combat: detects the player, value 12.0, 690 units away"]
        for _ in range(5):
            for actor, value in [("GoodspringsSettler01Ref", 12.0), ("GoodspringsSettler03Ref", 10.0)]:
                lines.append(f"script: test aid calls GetDetectionValue on {actor} = Num({value})")
                lines.append(f"script: test aid calls GetDistance on {actor} = 690")
        for e in scenario.expect:
            with self.subTest(label=e.label):
                result = check_one(e, lines)
                self.assertTrue(result.ok, result.detail)
        comparison = next(e for e in scenario.expect if e.above is not None)
        self.assertFalse(check_one(comparison, [ln.replace("Num(12.0)", "Num(9.0)") for ln in lines]).ok)


class VolumetricLightPictureTests(unittest.TestCase):
    """[design, #8049] The `volumetric-light-picture` comparisons on the three-decimal lines of
    nvf-play's NVF_PLAY_TEST_SHOT_DIFF (test_aid.rs), with synthetic values."""

    def scenario(self):
        suite = load(Path(__file__).resolve().parent.parent / "scenarios")
        return next(s for s in suite.scenarios if s.name == "volumetric-light-picture")

    @staticmethod
    def log(e_from_c, c_from_a=0.08, on=3.0, off=2.9):
        def line(shot, levels, which):
            return (f"test aid: {shot}.png: {levels:.3f} levels of 255 from {which} "
                    f"(tolerance {1.5 * levels + 0.1:.3f}), 1.0 % of the view changed")
        return [
            "solid cores: off (debug aid NVF_PLAY_DEBUG_SOLID_CORES)",
            line("vl_off_b", 0.05, "the shot before"),
            line("vl_off_c", 0.05, "the shot before"), line("vl_off_c", c_from_a, "two shots before"),
            line("vl_on_d", on, "the shot before"), line("vl_on_d", on, "two shots before"),
            line("vl_off_e", off, "the shot before"), line("vl_off_e", e_from_c, "two shots before"),
            "volumetric medium: light in the air: composite drawn (view none, 1 cell)",
            "run finished",
        ]

    def comparison(self):
        return next(e for e in self.scenario().expect if e.above is not None and "last off picture" in e.label)

    def test_every_expectation_passes_on_a_good_log(self):
        for e in self.scenario().expect:
            with self.subTest(label=e.label):
                result = check_one(e, self.log(0.15))
                self.assertTrue(result.ok, result.detail)

    def test_the_return_is_compared_unrounded(self):
        # c against a 0.08 gives a tolerance of 0.220; at two decimals 0.218 printed as 0.22
        # and failed as a tie (the issue's `pair 1: 0.22 > 0.22 failed`); at three it passes.
        self.assertTrue(check_one(self.comparison(), self.log(0.218)).ok)
        # The tolerance itself is not loosened: at or past it still fails.
        for e_from_c in (0.220, 0.221, 0.3):
            with self.subTest(e_from_c=e_from_c):
                result = check_one(self.comparison(), self.log(e_from_c))
                self.assertFalse(result.ok)
                self.assertIn("pair 1:", result.detail)

    def test_every_pair_spans_the_same_pause_menus(self):
        # The pair the tolerance comes from (a to c) and the pair it judges (c to e) each hold
        # two pause menus; only the second flips the row (#8049).
        env = self.scenario().env
        shots = [float(x.split(":")[0]) for x in env["NVF_PLAY_TEST_SHOTS"].split(",")]
        pauses = [tuple(map(float, x.split(":"))) for x in env["NVF_PLAY_TEST_PAUSE"].split(",")]
        flips = [float(x.split(":")[0]) for x in env["NVF_PLAY_TEST_SETTINGS"].split(",")]
        between = [[p for p in pauses if a < p[0] and p[1] < b] for a, b in zip(shots, shots[1:])]
        self.assertEqual([len(p) for p in between], [1, 1, 1, 1])
        offsets = {(p[0][0] - a, p[0][1] - a) for p, a in zip(between, shots)}
        self.assertEqual(len(offsets), 1, "each pause menu at the same time after its shot")
        self.assertEqual([any(p[0][0] < f < p[0][1] for f in flips) for p in between], [False, False, True, True])
