"""Tests for tools/capture/state_job.py: no game is started (#8767)."""
import io
import json
import os
import shlex
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import capture_steps as cs  # noqa: E402
import observe  # noqa: E402
import observe_fixture as fx  # noqa: E402
import observe_ours as oo  # noqa: E402
import state_job as sj  # noqa: E402

STATES_DIR = os.path.join(os.path.dirname(HERE), "states")
EDIDS = {"myquest": 0x00001234, "caps001": 0x0000000F, "somemarker": 0x01000ABC, "bossref": 0x00000300}
MASTERS = ["FalloutNV.esm", "DeadMoney.esm"]
# One entry of every kind.
STATE = {"format": sj.STATE_FORMAT, "name": "all", "base_save": "base", "save_as": "made", "masters": MASTERS,
         "forms": {"boss": "FalloutNV.esm:300"},
         "set": [{"kind": "quest", "quest": "MyQuest", "running": True},
                 {"kind": "stage", "quest": "MyQuest", "stage": 30},
                 {"kind": "objective", "quest": "MyQuest", "index": 5, "displayed": True, "completed": False},
                 {"kind": "global", "name": "GameHour", "value": 9.5},
                 {"kind": "add_item", "item": "Caps001", "count": 100},
                 {"kind": "add_item", "to": "@boss", "item": "Caps001", "count": -2},
                 {"kind": "equip", "actor": "@boss", "item": "0x0000000F"},
                 {"kind": "actor_value", "av": "Strength", "value": 7.0},
                 {"kind": "enabled", "ref": "@boss", "enabled": False},
                 {"kind": "move", "to": "SomeMarker"},
                 {"kind": "faction_rank", "faction": "FalloutNV.esm:1B2A4", "rank": 1},
                 {"kind": "script", "run": "@boss.Kill", "reads": [{"field": "boss.dead", "read": "@boss.GetDead", "expect": 1}]},
                 {"kind": "console", "line": "tgm"},
                 {"kind": "frames", "frames": 30}],
         "expect": [{"field": "other", "read": "GetStage @boss", "expect": 0, "tol": 0.5}]}


def lines(values, label_values=None, end=True):
    """Output lines with the given after values (and before values)."""
    out = [{"kind": "start"}]
    for label, vs in ((sj.BEFORE, label_values or {}), (sj.AFTER, values)):
        for field, v in vs.items():
            rec = {"kind": "result", "label": label, "field": field}
            rec.update({"error": v[4:]} if isinstance(v, str) and v.startswith("ERR:") else {"value": v})
            out.append(rec)
    if end:
        out.append({"kind": "end"})
    return [json.dumps(x) for x in out]


class Job(unittest.TestCase):
    def test_every_kind_becomes_statements_and_reads_in_the_plugins_short_form(self):
        j = sj.job(STATE, EDIDS)
        self.assertEqual(j["format"], cs.STEPS_FORMAT)
        self.assertEqual(j["name"], "state_all")
        # Forms named once: the state's own, then each new one by first use.
        self.assertEqual(j["forms"], {"boss": "FalloutNV.esm:300", "f1": "FalloutNV.esm:001234", "f2": "FalloutNV.esm:00000F",
                                      "f3": "DeadMoney.esm:000ABC", "f4": "FalloutNV.esm:1B2A4"})
        acts = [s for s in j["steps"] if "query" not in s and "frames" not in s]
        self.assertEqual(acts, [
            {"script": ["StartQuest @f1"]}, {"script": ["SetStage @f1 30"]},
            {"script": ["SetObjectiveDisplayed @f1 5 1"]}, {"script": ["SetObjectiveCompleted @f1 5 0"]},
            {"console": "set GameHour to 9.5"},
            {"script": ["player.AddItem @f2 100 1"]}, {"script": ["@boss.RemoveItem @f2 2 1"]},
            {"script": ["@boss.EquipItem @f2"]}, {"script": ["player.SetAV Strength 7"]},
            {"script": ["@boss.Disable"]}, {"script": ["player.MoveTo @f3"]},
            {"script": ["player.SetFactionRank @f4 1"]}, {"script": ["@boss.Kill"]}, {"console": "tgm"}])
        before = [s for s in j["steps"] if s.get("label") == sj.BEFORE]
        after = [s for s in j["steps"] if s.get("label") == sj.AFTER]
        self.assertEqual([s["query"] for s in before], [s["query"] for s in after], "the same reads before and after")
        self.assertEqual(len({s["field"] for s in after}), len(after))
        self.assertIn({"query": "GetStageDone @f1 30", "label": "after", "field": "stage_done.MyQuest.30"}, after)
        self.assertIn({"query": "GameHour", "label": "after", "field": "global.GameHour"}, after)
        self.assertIn({"query": "player.GetDistance @f3", "label": "after", "field": "distance.player.SomeMarker"}, after)
        # The reads come after the statements and a settling wait; every statement is followed by a wait.
        steps = j["steps"]
        last_act = max(i for i, s in enumerate(steps) if "script" in s or "console" in s)
        first_after = min(i for i, s in enumerate(steps) if s.get("label") == sj.AFTER)
        self.assertLess(last_act, first_after)
        self.assertEqual(steps[first_after - 1], {"frames": sj.SETTLE_FRAMES})
        for i, s in enumerate(steps):
            if "script" in s or "console" in s:
                self.assertIn("frames", steps[i + 1])

    def test_verify_only_is_the_reads_alone(self):
        j = sj.job(STATE, EDIDS, verify_only=True)
        self.assertEqual(j["name"], "state_all_verify")
        self.assertTrue(all(s.get("label") == sj.AFTER for s in j["steps"]))
        self.assertEqual(len(j["steps"]), len([s for s in sj.job(STATE, EDIDS)["steps"] if s.get("label") == sj.AFTER]))

    def test_bad_states_are_refused_with_the_entry_named(self):
        def bad(change, edids=EDIDS):
            s = json.loads(json.dumps(STATE))
            change(s)
            with self.assertRaises(sj.InputError) as c:
                sj.job(s, edids)
            return str(c.exception)
        self.assertIn("Editor ID", bad(lambda s: None, edids=None))
        self.assertIn("no record has Editor ID", bad(lambda s: s["set"].append({"kind": "stage", "quest": "Nope", "stage": 1})))
        self.assertIn("set 0", bad(lambda s: s["set"].__setitem__(0, {"kind": "teleport"})))
        self.assertIn("unknown keys ['extra']", bad(lambda s: s["set"][1].update(extra=1)))
        self.assertIn("whole number", bad(lambda s: s["set"][1].update(stage="30")))
        self.assertIn("true or false", bad(lambda s: s["set"][0].update(running=1)))
        self.assertIn("by name", bad(lambda s: s["set"][3].update(name="0x00000900")))
        self.assertIn("save_as must not be the base", bad(lambda s: s.update(save_as="base")))
        self.assertIn("not in the state's", bad(lambda s: s["set"].append({"kind": "enabled", "ref": "@nobody", "enabled": True})))
        self.assertIn("two reads", bad(lambda s: s["expect"].append({"field": "other", "read": "1"})))
        self.assertIn("load-order index", bad(lambda s: s["set"].append({"kind": "enabled", "ref": "0x05000001", "enabled": True})))

    def test_the_job_is_one_the_plugins_runner_reads(self):
        # The runner's own parser is Rust (crates/fnv-game/tests/observe_job.rs runs the
        # fixture's job); here: the committed fixture is what this generator writes.
        with open(fx.STATE_PATH, encoding="utf-8") as f:
            self.assertEqual(f.read(), fx.state_text(), "run tools/capture/observe_fixture.py and the fnv-game tests")

    def test_the_committed_states_make_jobs(self):
        names = sorted(n for n in os.listdir(STATES_DIR) if n.endswith(".state.json"))
        self.assertIn("silver_rush_before.state.json", names)
        for n in names:
            state = cs.load_json(os.path.join(STATES_DIR, n))
            # Every Editor ID it names stands in for some form here.
            edids = {v.lower(): 0x00000100 + i for i, v in enumerate(state.get("forms", {}).values()) if ":" not in v}
            j = sj.job(state, edids)
            self.assertTrue(j["steps"], n)
            self.assertEqual(n, f"{state['name']}.state.json")


class Compare(unittest.TestCase):
    STATE = {"format": sj.STATE_FORMAT, "name": "c", "forms": {"q": "FalloutNV.esm:1"},
             "set": [{"kind": "stage", "quest": "@q", "stage": 10}, {"kind": "add_item", "item": "@q", "count": 1},
                     {"kind": "move", "to": "@q"}],
             "expect": [{"field": "free", "read": "GetStage @q"}]}
    FIELDS = ["stage_done.@q.10", "item_count.player.@q", "distance.player.@q", "free"]

    def doc(self, a, b, a_before=None, b_before=None, **kw):
        return sj.compare(self.STATE, lines(dict(zip(self.FIELDS, a)), a_before, **kw), lines(dict(zip(self.FIELDS, b)), b_before))

    def test_same_values_within_each_reads_tolerance(self):
        d = self.doc([1, 5, 40.0, 10], [1, 5, 90.0, 10])
        self.assertEqual([r["verdict"] for r in d["rows"]], ["same"] * 4)
        self.assertEqual(sj.failed(d), 0)
        self.assertEqual(d["counts"], {"same": 4})

    def test_a_difference_fails(self):
        d = self.doc([1, 5, 0, 10], [1, 4, 0, 20])
        self.assertEqual([r["verdict"] for r in d["rows"]], ["same", "different", "same", "different"])
        self.assertEqual(sj.failed(d), 1)
        text = sj.text_of(d)
        self.assertIn("different: item_count.player.@q", text)
        self.assertNotIn("stage_done", text, "same rows are not listed")

    def test_what_the_original_does_not_reach_is_not_set_by_script_whatever_ours_says(self):
        d = self.doc([0, 5, 0, 10], [1, 5, 0, 10])
        self.assertEqual(d["rows"][0]["verdict"], "not set by script")
        self.assertEqual(sj.failed(d), 0, "the statement is at fault, not our engine")

    def test_no_answer_on_either_side_fails(self):
        d = self.doc([1, "ERR:did not compile", 0, 10], [1, 5, 0, "ERR:no such function"])
        self.assertEqual([r["verdict"] for r in d["rows"]], ["same", "no answer in the original", "same", "no answer in ours"])
        self.assertEqual(sj.failed(d), 1)

    def test_the_same_end_from_different_starts_is_told_apart(self):
        d = self.doc([1, 5, 0, 10], [1, 5, 0, 10], {"item_count.player.@q": 4}, {"item_count.player.@q": 0})
        self.assertEqual(d["rows"][1]["verdict"], "same, from different starts")
        self.assertEqual(d["rows"][1]["before"], {"original": 4, "ours": 0})
        self.assertEqual(sj.failed(d), 0)

    def test_an_unfinished_output_is_a_problem_not_a_verdict(self):
        d = self.doc([1, 5, 0, 10], [1, 5, 0, 10], end=False)
        self.assertEqual(d["rows"], [])
        self.assertIn("the original's output has no end line", d["problems"][0])
        self.assertEqual(sj.failed(d), 2)


class Runs(unittest.TestCase):
    def test_the_original_saves_under_the_states_name_then_quits(self):
        cmd = sj.original_command(STATE, "state_all.steps.json", "C:/FNV")
        self.assertEqual(cmd[2:], ["state_all.steps.json", "--game", "C:/FNV", "--save", "base",
                                   "--quit-console", "save made", "--quit-console", "qqq"])
        no_save = dict(STATE)
        del no_save["save_as"]
        self.assertNotIn("--quit-console", sj.original_command(no_save, "x", "C:/FNV"))

    def test_ours_runs_the_same_job_with_reports_off(self):
        j = sj.job(STATE, EDIDS)
        t = sj.ours_launch(STATE, j, "nvforever", "Data", "base.fos", "out", ["--cell", "X"])
        self.assertEqual(t["args"], ["nvforever", "--data", "Data", *oo.BASE_ARGS, "--cell", "X"])
        self.assertEqual(t["env"]["NVF_PLAY_TEST_START_FOS"], "base.fos")
        self.assertEqual(t["env"]["NVF_REPORTS"], "0")
        self.assertIs(t["job"], j)

    def test_the_cli_writes_the_job_and_compares(self):
        with tempfile.TemporaryDirectory() as d:
            state = os.path.join(d, "c.state.json")
            cs.write(Compare.STATE, state)
            out = os.path.join(d, "job.json")
            self.assertEqual(sj.main(["job", state, "-o", out]), 0)
            self.assertEqual(cs.load_json(out), sj.job(Compare.STATE))
            a, b = os.path.join(d, "a.jsonl"), os.path.join(d, "b.jsonl")
            for path, vals in ((a, [1, 5, 0, 10]), (b, [1, 6, 0, 10])):
                with open(path, "w", encoding="utf-8") as f:
                    f.write("\n".join(lines(dict(zip(Compare.FIELDS, vals)))) + "\n")
            buf = io.StringIO()
            with redirect_stdout(buf):
                self.assertEqual(sj.main(["compare", state, "--original", a, "--ours", b, "--text"]), 1)
            self.assertIn("different: item_count.player.@q", buf.getvalue())
            with redirect_stdout(io.StringIO()):
                self.assertEqual(sj.main(["compare", state, "--original", a, "--ours", a]), 0)
            err = io.StringIO()
            with redirect_stderr(err):
                self.assertEqual(sj.main(["job", os.path.join(d, "missing.json")]), 1)
            self.assertIn("state_job:", err.getvalue())

    def test_plan_prints_commands_that_read_the_state_as_it_did(self):
        # Each printed state_job.py command, run as printed, resolves the state's Editor IDs:
        # all of them carry the Data folder `plan` was given (#8767).
        def planned(*args):
            buf = io.StringIO()
            with redirect_stdout(buf), mock.patch.object(cs, "edid_index", return_value=EDIDS):
                self.assertEqual(sj.main(["plan", *args]), 0)
            return [shlex.split(ln) for ln in buf.getvalue().splitlines() if "state_job.py" in ln]
        with tempfile.TemporaryDirectory() as d:
            state = os.path.join(d, "my state.json")
            cs.write(STATE, state)
            cmds = planned(state, "--data", "/games/New Vegas/Data")
            self.assertEqual([c[2] for c in cmds], ["job", "ours", "compare"])
            for c in cmds:
                self.assertEqual(c[3], state)
                self.assertEqual(c[c.index("--data") + 1], "/games/New Vegas/Data", c[2])
            # A state of plain FormIDs needs none: only `ours` asks for the folder.
            cs.write(Compare.STATE, state)
            self.assertEqual({c[2]: "--data" in c for c in planned(state)}, {"job": False, "ours": True, "compare": False})

    def test_a_campaign_session_can_run_the_state_first(self):
        campaign = {"format": observe.CAMPAIGN_FORMAT, "name": "two", "defaults": {"track": ["0x00104C0C"]},
                    "sessions": [{"name": "a", "hours": 0.5}]}
        prep = sj.job(STATE, EDIDS)
        plain = oo.launches(campaign, None, "out", "nvforever", "Data")[0]["job"]
        with_state = oo.launches(campaign, None, "out", "nvforever", "Data", prepare=prep)[0]["job"]
        self.assertEqual(with_state["steps"], prep["steps"] + plain["steps"])
        self.assertEqual(with_state["forms"], prep["forms"])
        self.assertEqual(with_state["name"], plain["name"])


if __name__ == "__main__":
    unittest.main()
