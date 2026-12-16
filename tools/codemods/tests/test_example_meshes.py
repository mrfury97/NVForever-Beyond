"""Tests for the original procedural example meshes."""
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import tempfile
import unittest

GENERATOR = Path(__file__).resolve().parents[1] / "generate_example_meshes.py"
spec = importlib.util.spec_from_file_location("example_meshes", GENERATOR)
meshes = importlib.util.module_from_spec(spec)
spec.loader.exec_module(meshes)


class ExampleMeshes(unittest.TestCase):
    def test_repeatable_outputs_and_vehicle_nodes(self):
        import subprocess
        import sys
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second:
            for out in (first, second):
                subprocess.run([sys.executable, str(GENERATOR), "--output-root", out], check=True)
            a, b = Path(first), Path(second)
            outputs = sorted(a.rglob("*.glb"))
            self.assertEqual(len(outputs), 5)
            for path in outputs:
                data = path.read_bytes()
                self.assertEqual(hashlib.sha256(data).digest(), hashlib.sha256((b / path.relative_to(a)).read_bytes()).digest())
                magic, version, total = struct.unpack_from("<4sII", data)
                self.assertEqual((magic, version, total), (b"glTF", 2, len(data)))
                size, kind = struct.unpack_from("<I4s", data, 12)
                self.assertEqual(kind, b"JSON")
                document = json.loads(data[20:20 + size])
                if path.name in {"bounty_kiosk.glb", "camp_beacon.glb", "mojave_buggy.glb"}:
                    self.assertEqual(document["images"][0]["mimeType"], "image/png")
                elif path.name in {"automaton.glb", "cyberware_core.glb"}:
                    self.assertNotIn("images", document)
                    self.assertNotIn("textures", document)
                nodes = {node["name"]: node for node in document["nodes"]}
                if path.name == "bounty_kiosk.glb":
                    self.assertGreater(nodes["screen"]["translation"][1], nodes["pedestal"]["translation"][1])
                    self.assertGreater(nodes["pedestal"]["scale"][1], nodes["pedestal"]["scale"][2])
                elif path.name == "camp_beacon.glb":
                    self.assertGreater(nodes["beacon"]["translation"][1], nodes["base"]["translation"][1])
                    self.assertGreater(nodes["beacon"]["scale"][1], nodes["beacon"]["scale"][2])
                elif path.name == "mojave_buggy.glb":
                    self.assertTrue({"wheel_fl", "wheel_fr", "wheel_rl", "wheel_rr", "steering_wheel"} <= nodes.keys())
                    self.assertLess(nodes["wheel_fl"]["translation"][0], nodes["wheel_fr"]["translation"][0])
                    self.assertLess(nodes["wheel_fl"]["translation"][2], nodes["wheel_rl"]["translation"][2])
                    self.assertEqual(nodes["wheel_fl"]["translation"][1], nodes["wheel_rr"]["translation"][1])

    def test_automaton_matches_checked_in_rig_asset(self):
        import subprocess
        import sys
        root = Path(__file__).resolve().parents[3]
        tracked = root / "examples/codemods/automaton-rig-showcase/assets/automaton.glb"
        with tempfile.TemporaryDirectory() as out:
            subprocess.run([sys.executable, str(GENERATOR), "--output-root", out], check=True)
            generated = Path(out) / "automaton-rig-showcase/assets/automaton.glb"
            data = generated.read_bytes()
            self.assertEqual(hashlib.sha256(data).hexdigest(), hashlib.sha256(tracked.read_bytes()).hexdigest())
        size = int.from_bytes(data[12:16], "little")
        document = json.loads(data[20:20 + size])
        skin = document["skins"][0]
        joint_names = [document["nodes"][j]["name"] for j in skin["joints"]]
        self.assertEqual(joint_names, ["Root", "Torso", "Head", "ShoulderR", "ElbowR", "HandR", "LegL", "LegR", "ArmL"])
        self.assertEqual({a["name"] for a in document["animations"]}, {"idle_sway", "arm_wave"})
        self.assertEqual([m["name"] for m in document["materials"]], ["SteelTeal", "CyanVisor", "AmberIkArm"])
        self.assertNotIn("images", document)
        self.assertNotIn("textures", document)
        for prim in document["meshes"][0]["primitives"]:
            self.assertIn("JOINTS_0", prim["attributes"])
            self.assertIn("WEIGHTS_0", prim["attributes"])
    def test_cyberware_matches_checked_in_preview_asset(self):
        import subprocess
        import sys
        root = Path(__file__).resolve().parents[3]
        tracked = root / "examples/codemods/cyberware-loadout-ui/assets/cyberware_core.glb"
        with tempfile.TemporaryDirectory() as out:
            subprocess.run([sys.executable, str(GENERATOR), "--output-root", out], check=True)
            generated = Path(out) / "cyberware-loadout-ui/assets/cyberware_core.glb"
            data = generated.read_bytes()
            self.assertEqual(hashlib.sha256(data).hexdigest(), hashlib.sha256(tracked.read_bytes()).hexdigest())
        size = int.from_bytes(data[12:16], "little")
        document = json.loads(data[20:20 + size])
        self.assertEqual([n["name"] for n in document["nodes"]], ["CyberwareCore"])
        self.assertEqual([m["name"] for m in document["materials"]], ["TitaniumChassis", "CyanNeuroCore", "AmberTrim"])
        self.assertNotIn("images", document)
        self.assertNotIn("textures", document)
        self.assertEqual(len(document["meshes"][0]["primitives"]), 3)
        for prim in document["meshes"][0]["primitives"]:
            self.assertIn("POSITION", prim["attributes"])
            self.assertIn("NORMAL", prim["attributes"])
            self.assertNotIn("JOINTS_0", prim["attributes"])


if __name__ == "__main__":
    unittest.main()
