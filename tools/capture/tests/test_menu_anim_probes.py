"""The probe sets of #8796: MCM inside the pause menu and kNVSE on the player."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import jip_probes as jp  # noqa: E402
import menu_anim_probes as mp  # noqa: E402


def queries(name):
    return {s["label"]: s["query"] for s in jp.job(name)["steps"]}


class Sets(unittest.TestCase):
    def test_both_are_sets_that_write(self):
        for name in ("mcm-menu", "knvse-player"):
            self.assertIn(name, jp.SETS)
            self.assertIn(name, jp.WRITING_SETS)

    def test_ids_are_unique_and_every_row_is_a_query(self):
        for name, rows in mp.SETS.items():
            ids = [pid for pid, *_ in rows]
            self.assertEqual(len(ids), len(set(ids)), name)
            for label, q in queries(name).items():
                self.assertTrue(q.startswith("ref rPlayer\n"), label)
                self.assertTrue(q.endswith("\nEnd\n"), label)
                self.assertEqual(q.count("SetFunctionValue"), 1, label)

    def test_no_id_is_another_sets(self):
        others = {pid for name, rows in jp.SETS.items() if name not in mp.SETS for pid, *_ in rows}
        for name, rows in mp.SETS.items():
            self.assertFalse(others & {pid for pid, *_ in rows}, name)

    def test_nothing_is_claimed_before_the_run(self):
        # No row has an expected value: none has been seen in the original yet.
        for rows in mp.SETS.values():
            self.assertTrue(all(exp is None for _, _, _, exp, _ in rows))


class McmMenu(unittest.TestCase):
    def setUp(self):
        self.q = queries("mcm-menu")
        self.order = list(self.q)

    def test_the_click_is_let_go_in_the_next_frame(self):
        i = self.order.index("mm.click")
        self.assertEqual(self.order[i + 1], "mm.click.release")
        self.assertIn('MCM_Trigger/_clicked" 1', self.q["mm.click"])
        self.assertIn('MCM_Trigger/_clicked" 0', self.q["mm.click.release"])

    def test_a_fallback_acts_only_when_the_step_before_failed(self):
        self.assertIn('_Menu") == 0\nif fRes', self.q["mm.click.native"])
        self.assertIn("if fRes", self.q["mm.pick.direct"])
        self.assertLess(self.order.index("mm.pick.chosen"), self.order.index("mm.pick.direct"))

    def test_the_option_is_flipped_back(self):
        flip, back = self.q["mm.toggle.flip"], self.q["mm.toggle.back"]
        self.assertIn('1 - (rPlayer.AuxVarGetFlt "*nvfMMv")', flip)
        self.assertIn('_Value" (rPlayer.AuxVarGetFlt "*nvfMMv")', back)
        for q in (flip, back):
            self.assertIn("if fI > 0", q, "nothing is asked of a page without an on/off row")
        self.assertLess(self.order.index("mm.toggle.flip"), self.order.index("mm.toggle.back"))
        self.assertLess(self.order.index("mm.toggle.back"), self.order.index("mm.cleanup"))

    def test_the_menus_are_closed_and_the_kept_values_erased(self):
        self.assertEqual(self.order[-1], "mm.menumode.after")
        self.assertEqual(self.q["mm.cleanup"].count("AuxVarErase"), 2)

    def test_only_the_named_mods_are_in_the_scripts(self):
        text = "".join(self.q.values())
        self.assertIn(mp.MOD, text)
        self.assertEqual(mp.LOAD_ORDER_EXTRA["mcm-menu"], [mp.MCM, mp.MOD])


class KnvsePlayer(unittest.TestCase):
    def setUp(self):
        self.q = queries("knvse-player")
        self.order = list(self.q)

    def test_every_override_set_is_switched_off(self):
        on = [q for q in self.q.values() if "SetActorAnimationPath" in q and " 1 \"" in q]
        off = [q for q in self.q.values() if "SetActorAnimationPath" in q and " 0 \"" in q]
        self.assertEqual(len(on), 2)
        self.assertEqual(len(off), 2)
        self.assertEqual({q.split("SetActorAnimationPath ")[1][0] for q in on}, {"0", "1"}, "one for each view")
        self.assertEqual({q.split("SetActorAnimationPath ")[1][0] for q in off}, {"0", "1"})

    def test_scale_bone_and_view_are_put_back(self):
        self.assertIn('SetScale (rPlayer.AuxVarGetFlt "*nvfKPs")', self.q["kp.scale.restore"])
        self.assertIn('SetNifBlockScale "Bip01 Head" 1\n', self.q["kp.bone.restore"])
        self.assertIn('ToggleFirstPerson (rPlayer.AuxVarGetFlt "*nvfKPv")', self.q["kp.restore"])
        self.assertLess(self.order.index("kp.bone.restore"), self.order.index("kp.restore"))

    def test_each_view_is_asked_the_same_questions(self):
        asked = {}
        for label in self.order:
            for tail in (".first", ".idle", ".mtidle", ".h2h", ".bygroup"):
                if label.endswith(tail) and label.count(".") >= 3:
                    asked.setdefault(label[: -len(tail)], set()).add(tail)
        self.assertEqual(len(asked), 7)
        self.assertTrue(all(len(v) == 5 for v in asked.values()), asked)


if __name__ == "__main__":
    unittest.main()
