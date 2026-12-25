"""Tests for tools/capture/creature_blows.py: plugin output written by hand, no game data."""
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import creature_blows as cb  # noqa: E402
import observe as ob  # noqa: E402

CAMPAIGN = os.path.join(os.path.dirname(HERE), "observe", "creature_blows.campaign.json")


def output(rows):
    """rows: [(n, seconds, the creature's GetAnimAction, the player's Health)]."""
    extra = [[("dist", "num", "GetDistance player")]]
    fields = ob.fields_doc([], "fight", extra, [("php", "num", "player.GetAV Health"), ("difficulty", "num", "GetGameDifficulty")], events=["OnHit"])
    lines = [{"kind": "observing", "step": 1, "label": "mole_rat", "every": 1, "groups": ["nearby"], "fields": fields}]
    for n, t, act, php in rows:
        actor = [f"000000AA|00000001|0|0|0|0|1|00000014|13|{act}|0|0|0|100|0|1", "80"]
        lines.append({"kind": "sample", "step": 1, "n": n, "errors": 0, "us": 1, "groups": {"nearby": [actor]},
                      "header": [10.25, 6.0 + t * 30 / 3600, 30.0, 0, 0, 0, 0, "00000000", 1, php, 2]})
    lines.append({"kind": "event", "step": 1, "n": 2, "name": "OnHit", "value": "00000014|000000AA|10|6|100|0|0"})
    return "\n".join(json.dumps(x) for x in lines) + "\n"


class CreatureBlows(unittest.TestCase):
    def test_gaps_hits_and_rates(self):
        rows = [(0, 0, -1, 100), (1, 2, 2, 100), (2, 2.5, 3, 80), (3, 3, -1, 80), (4, 5, 2, 80), (5, 5.5, -1, 80), (6, 6, 2, 60), (7, 7, -1, 60)]
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "o.jsonl")
            with open(p, "w", encoding="utf-8") as f:
                f.write(output(rows))
            (r,) = cb.rows([p])
        self.assertEqual((r["session"], r["blows"], r["hits"], r["on_hit"]), ("mole_rat", 3, 2, 1), "2 then 3 is one blow")
        self.assertEqual((r["gap"]["min"], r["gap"]["max"]), (1.0, 3.0))
        self.assertEqual(r["damage_counts"], {20.0: 2})
        self.assertEqual((r["seconds"], r["blows_per_second"], r["damage_per_second"]), (4.0, 0.5, 10.0))
        self.assertEqual(r["difficulty"], 2)
        self.assertIn("| mole_rat | 3 | 2 |", cb.text([r]))

    def test_the_campaign_reads(self):
        with open(CAMPAIGN, encoding="utf-8") as f:
            campaign = json.load(f)
        ob.check_campaign(campaign)
        self.assertIn("mole_rat_dt10", [s["name"] for s in campaign["sessions"]])


if __name__ == "__main__":
    unittest.main()
