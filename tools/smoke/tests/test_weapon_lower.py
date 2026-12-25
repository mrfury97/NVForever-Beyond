"""The weapon-lower smoke must exercise the complete aim cycle (#6894)."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

from smoke.expect import check_order  # noqa: E402
from smoke.scenarios import load  # noqa: E402


class WeaponLowerScenarioTests(unittest.TestCase):
    def test_aim_cycle_order(self):
        scenario = load(HERE / "scenarios").by_name()["weapon-lower"]
        lowered = "weapon lowering: lowered for a friendly actor ahead"
        raised = "weapon lowering: raised"
        aim_on = "test aid: control Aim: sneak false weapon out true aiming Some(true)"
        aim_off = "test aid: control Aim: sneak false weapon out true aiming Some(false)"
        order = scenario.order[0]
        self.assertTrue(all(result.ok for result in check_order(order, [lowered, aim_on, raised, aim_off, lowered])))
        # A raise before aiming, even followed by another lowering, is not the aim cycle.
        self.assertFalse(all(result.ok for result in check_order(order, [lowered, raised, aim_on, aim_off, lowered])))
        self.assertFalse(all(result.ok for result in check_order(order, [lowered, aim_on, raised, aim_off])))


if __name__ == "__main__":
    unittest.main()
