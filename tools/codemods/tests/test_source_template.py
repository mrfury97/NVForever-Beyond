"""The code-mod source template publishes what the catalog schema, and so the game, takes."""
import importlib.util
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[3]
GENERATOR = ROOT / "templates/codemods-repo/scripts/generate_index.py"
SCHEMA = ROOT / "schemas/codemod/codemods-index.schema.json"
spec = importlib.util.spec_from_file_location("generate_index", GENERATOR)
generator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(generator)


class SourceTemplate(unittest.TestCase):
    def test_lists_match_the_schema(self):
        schema = json.loads(SCHEMA.read_text(encoding="utf-8"))
        fields = schema["$defs"]["release"]["properties"]
        self.assertEqual(list(generator.APIS), fields["api"]["enum"])
        self.assertEqual(generator.PERMISSIONS, set(fields["permissions"]["items"]["enum"]))

    def test_the_schema_ties_runtime_to_the_kind(self):
        release = json.loads(SCHEMA.read_text(encoding="utf-8"))["$defs"]["release"]
        rules = {rule["if"]["required"][0]: rule["then"] for rule in release["allOf"] if "if" in rule}
        self.assertIn("runtime", rules["scripts"]["required"])
        self.assertEqual(rules["scripts"]["properties"]["runtime"]["enum"], ["luau", "script-host"])
        self.assertEqual(rules["scripts"]["properties"]["api"]["enum"], list(generator.SCRIPT_APIS))
        self.assertEqual(rules["component"]["properties"]["runtime"]["enum"], ["wasm"])

    def test_the_schema_and_template_take_the_same_script_names(self):
        fields = json.loads(SCHEMA.read_text(encoding="utf-8"))["$defs"]["release"]["properties"]
        pattern = re.compile(fields["scripts"]["items"]["pattern"])
        for name in (".lua", "lib/.luau", "a.lua", "lib/A.LUAU", "..lua", ".hidden.lua", "a.txt"):
            with self.subTest(name=name):
                self.assertEqual(bool(pattern.search(name)), generator.safe_script_path(name))


if __name__ == "__main__":
    unittest.main()
