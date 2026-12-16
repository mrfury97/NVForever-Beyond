"""The code-mod source template publishes what the catalog schema, and so the game, takes."""
import importlib.util
import json
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
