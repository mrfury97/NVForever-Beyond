"""Tests for tools/capture/extender_signatures.py (#7898): the pinned signatures of the
implemented extender functions. The last test reads the checked-in catalogue, registry and
pin file; the others use inputs written here. No game data."""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import extender_signatures as es  # noqa: E402

CATALOGUE = {"functions": [
    {"name": "Beta", "origin": "JIP", "family": "extender", "opcodes": ["0x2001"],
     "params": [{"name": "item", "type": "ref", "kind": "form"},
                {"name": "count", "type": "int", "kind": "int", "optional": True}]},
    {"name": "Alpha", "origin": "NVSE", "family": "extender", "aliases": ["Al"], "params": []},
    {"name": "Gamma", "origin": "NVSE", "family": "extender", "opcodes": ["0x2002"]},
    {"name": "Alpha", "origin": "GECK1", "family": "vanilla", "opcodes": ["0x1000"]},
]}


class ExtenderSignatures(unittest.TestCase):
    def test_registry_names_skip_comments_and_lower_case(self):
        text = "# header\n\nBeta\tnvse_jip\nal\tscript\n"
        self.assertEqual(es.registry_names(text), {"beta", "al"})

    def test_only_implemented_extender_rows_are_pinned(self):
        lines = es.rows(CATALOGUE, {"beta", "al"}, {"alpha": 0x1501, "Gamma": 0x1502})
        self.assertEqual(lines, [
            "Alpha\tNVSE\t-\t0x1501\t-",
            "Beta\tJIP\t0x2001\t-\titem:ref/form; count:int/int?",
        ], "found by an alias too; a vanilla row of the same name and an unimplemented one are not")

    def test_a_changed_parameter_changes_the_pin(self):
        before = es.render(CATALOGUE, {"beta"})
        changed = {"functions": [dict(CATALOGUE["functions"][0], params=[{"name": "item", "type": "ref", "kind": "form"}])]}
        self.assertNotEqual(before, es.render(changed, {"beta"}))

    def test_a_changed_command_opcode_changes_the_pin(self):
        self.assertNotEqual(es.render(CATALOGUE, {"beta"}, {"Beta": 0x1600}),
                            es.render(CATALOGUE, {"beta"}, {"Beta": 0x1601}))

    def test_a_value_cannot_break_the_columns(self):
        cat = {"functions": [{"name": "X", "origin": "A\tB", "family": "extender",
                              "params": [{"name": "a;b", "type": "t\nu", "kind": "k"}]}]}
        self.assertEqual(es.rows(cat, {"x"}), ["X\tA B\t-\t-\ta,b:t u/k"])

    def test_the_checked_in_pins_match_the_catalogue(self):
        with open(es.PINS, encoding="utf-8") as f:
            have = f.read()
        self.assertTrue(have == es.build(),
                        "schemas/script/extender_signatures.tsv is out of date: run "
                        "python tools/capture/extender_signatures.py --check to see the change, "
                        "and --write if it is meant")


if __name__ == "__main__":
    unittest.main()
