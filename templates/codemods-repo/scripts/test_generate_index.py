import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import zipfile

import generate_index
from generate_index import MAX_COMPONENT, generate, validate_catalog, version_requirement

REPO = "Community/CodeMods"
STAMP = 1796112000
WASM = b"\0asm\r\0\1\0"


class GeneratorTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "mods").mkdir()

    def mod(self, id_="hello-mod", version="1.0.0", permissions='"config"'):
        folder = self.root / "mods" / id_
        folder.mkdir(exist_ok=True)
        (folder / "codemod.toml").write_text(
            f'id = "{id_}"\nname = "Mod {id_}"\nversion = "{version}"\napi = "0.1"\n'
            'component = "wasm/mod.wasm"\nfunction-prefix = "Test_"\n'
            'description = "A catalog fixture"\nauthors = ["Author"]\nlicense = "MIT"\n'
            f'permissions = [{permissions}]\n'
            '[load]\nafter = ["optional-addon"]\nplugins = ["Example.esp"]\n'
            'requires = [{id = "other-mod", version = ">=1.0, <2"}]\n',
            encoding="utf-8",
        )
        (folder / "wasm").mkdir(exist_ok=True)
        (folder / "wasm/mod.wasm").write_bytes(WASM)
        return folder

    def generate(self, output, tag="v1.0.0", previous=None):
        output = self.root / output
        generate(self.root, output, REPO, tag, STAMP, previous=previous)
        return output

    def index(self, output):
        return json.loads((output / "codemods-index.json").read_text(encoding="utf-8"))

    def test_multi_mod_output_is_sorted_and_reproducible(self):
        first_folder = self.mod("zeta-mod")
        self.mod("alpha-mod", permissions='"config", "visual.bones"')
        (first_folder / "ui").mkdir()
        (first_folder / "ui/menu.xml").write_text("<menu/>", encoding="utf-8")
        (first_folder / "release.toml").write_text('changelog = "First release"\n', encoding="utf-8")
        one = self.generate("one")
        two = self.generate("two")
        self.assertEqual(
            {f.name: f.read_bytes() for f in one.iterdir()},
            {f.name: f.read_bytes() for f in two.iterdir()},
        )
        index = self.index(one)
        self.assertEqual(index["schema_version"], 1)
        self.assertEqual([entry["id"] for entry in index["mods"]], ["alpha-mod", "zeta-mod"])
        self.assertEqual(index["mods"][0]["tier"], "visual")
        self.assertEqual(index["mods"][0]["permissions"], ["config", "visual.bones"])
        self.assertEqual(index["mods"][1]["changelog"], "First release")
        self.assertEqual(index["mods"][1]["requires"], [{"id": "other-mod", "version": ">=1.0, <2"}])
        checksums = (one / "SHA256SUMS.txt").read_text(encoding="ascii")
        for entry in index["mods"]:
            asset = entry["download_url"].rsplit("/", 1)[-1]
            data = (one / asset).read_bytes()
            self.assertEqual(entry["size_bytes"], len(data))
            self.assertEqual(entry["sha256"], hashlib.sha256(data).hexdigest())
            self.assertIn(f"{entry['sha256']}  {asset}\n", checksums)
            with zipfile.ZipFile(one / asset) as archive:
                self.assertEqual(archive.read("wasm/mod.wasm"), WASM)
                self.assertNotIn("release.toml", archive.namelist())
                self.assertIn("codemod.toml", archive.namelist())
        self.assertNotIn("\r", checksums)

    def test_retains_older_tag_and_review_metadata_for_rollback(self):
        self.mod(permissions='"visual.world"')
        old = self.generate("old")
        self.mod(version="1.1.0", permissions='"game.write"')
        new = self.generate("new", "v1.1.0", old / "codemods-index.json")
        entry = self.index(new)["mods"][0]
        self.assertEqual(entry["version"], "1.1.0")
        previous = entry["previous_versions"][0]
        self.assertEqual(previous["version"], "1.0.0")
        self.assertEqual(previous["permissions"], ["visual.world"])
        self.assertIn("/v1.0.0/", previous["download_url"])
        again = self.generate("again", "v1.1.1", new / "codemods-index.json")
        self.assertEqual(self.index(again)["mods"][0]["previous_versions"], [previous])

    def test_same_version_changed_package_fails_without_partial_output(self):
        folder = self.mod()
        old = self.generate("old")
        (folder / "wasm/mod.wasm").write_bytes(WASM + b"changed")
        with self.assertRaisesRegex(ValueError, "version bump"):
            self.generate("new", "v1.1.0", old / "codemods-index.json")
        self.assertFalse((self.root / "new").exists())

    def test_rejects_bad_ids_permissions_paths_and_provenance(self):
        for id_ in ("hello_world", "enabled", "con"):
            with self.subTest(id=id_):
                folder = self.mod(id_=id_)
                with self.assertRaisesRegex(ValueError, "reserved mod ID"):
                    self.generate("bad")
                for file in folder.rglob("*"):
                    if file.is_file():
                        file.unlink()
                (folder / "wasm").rmdir()
                folder.rmdir()

        folder = self.mod(permissions='"visual.bad"')
        with self.assertRaisesRegex(ValueError, "permission token"):
            self.generate("bad")
        folder = self.mod()
        manifest = folder / "codemod.toml"
        original = manifest.read_text(encoding="utf-8")
        manifest.write_text(original.replace('api = "0.1"', 'api = "0.99"'), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "API must be one of"):
            self.generate("bad")
        manifest.write_text(original, encoding="utf-8")
        manifest.write_text(manifest.read_text(encoding="utf-8").replace("wasm/mod.wasm", "../mod.wasm"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "component path"):
            self.generate("bad")

        self.mod()
        index = self.index(self.generate("valid"))
        index["mods"][0]["download_url"] = "https://github.com@evil.test/download/mod.zip"
        with self.assertRaisesRegex(ValueError, "HTTPS GitHub"):
            validate_catalog(index, REPO)
        with self.assertRaisesRegex(ValueError, "GitHub owner/repo"):
            generate(self.root, self.root / "bad", "Other/../Repo", "v1", STAMP)

    def test_publishes_newer_apis_and_permissions(self):
        folder = self.mod(permissions='"render.shader", "audio.play"')
        manifest = folder / "codemod.toml"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace('api = "0.1"', 'api = "0.3.1"'), encoding="utf-8")
        entry = self.index(self.generate("newer"))["mods"][0]
        self.assertEqual(entry["api"], "0.3.1")
        self.assertEqual(entry["permissions"], ["audio.play", "render.shader"])

    def test_publishes_dependencies_and_motion_workers(self):
        folder = self.mod()
        manifest = folder / "codemod.toml"
        original = manifest.read_text(encoding="utf-8").replace('component = ', 'runtime = "wasm"\ncomponent = ')
        extra = '[limits]\nmotion-workers = 4\n[dependencies]\nhard-dep = "^1.0"\nsoft-dep = {version = "1", optional = true}\n'
        manifest.write_text(original.replace("[load]", extra + "[load]"), encoding="utf-8")
        entry = self.index(self.generate("deps"))["mods"][0]
        self.assertEqual([r["id"] for r in entry["requires"]], ["other-mod", "hard-dep"])
        self.assertEqual(entry["limits"], {"memory-mb": 32, "motion-workers": 4})
        self.assertNotIn("dependencies", entry)
        manifest.write_text(original.replace('runtime = "wasm"', 'runtime = "luau"'), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Script code mods"):
            self.generate("script")

    def test_component_path_is_canonical_in_zip_and_runtime_size_is_bounded(self):
        folder = self.mod()
        manifest = folder / "codemod.toml"
        manifest.write_text(
            manifest.read_text(encoding="utf-8").replace("wasm/mod.wasm", "wasm//./mod.wasm"),
            encoding="utf-8",
        )
        result = self.generate("portable")
        entry = self.index(result)["mods"][0]
        self.assertEqual(entry["component"], "wasm//./mod.wasm")
        asset = entry["download_url"].rsplit("/", 1)[-1]
        with zipfile.ZipFile(result / asset) as archive:
            self.assertEqual(archive.read("wasm/mod.wasm"), WASM)
        with (folder / "wasm/mod.wasm").open("r+b") as stream:
            stream.truncate(MAX_COMPONENT + 1)
        with self.assertRaisesRegex(ValueError, "Wasm component exceeds 33554432 bytes"):
            self.generate("oversized")
        self.assertFalse((self.root / "oversized").exists())

    def test_bounds_and_version_requirements(self):
        folder = self.mod()
        (folder / "config.toml").write_bytes(b"a" * (1024 * 64 + 1))
        index = self.index(self.generate("ok"))
        index["mods"][0]["size_bytes"] = 32 * 1024 * 1024 + 1
        with self.assertRaisesRegex(ValueError, "asset size"):
            validate_catalog(index, REPO)
        valid = [">=1.0, <2", "^0.2.0", "~1.2", "1.2.*", "1.*.*", "*", "1.0.0-alpha.2"]
        invalid = [">=01.0", "1.0 || 2.0", "1.*.3", "1.2-alpha", "*, >1.0", "1.2.0-01", "1.2.0-"]
        self.assertTrue(all(map(version_requirement, valid)))
        self.assertTrue(all(not version_requirement(req) for req in invalid))

    def test_assets_are_packaged_and_working_files_skipped(self):
        folder = self.mod()
        audio = folder / "assets" / "audio"
        audio.mkdir(parents=True)
        (folder / "assets" / "model.glb").write_bytes(b"model")
        (audio / "hum.wav").write_bytes(b"audio")
        for name in (".DS_Store", ".hidden", "Thumbs.db", "desktop.ini",
                     "work.blend", "scene.blend1", "paint.psd", "model.bak", "MODEL.BAK"):
            (folder / "assets" / name).write_bytes(b"left out")
        hidden = folder / "assets" / ".cache"
        hidden.mkdir()
        (hidden / "inner.glb").write_bytes(b"hidden directory")
        printed = io.StringIO()
        with contextlib.redirect_stderr(printed):
            result = self.generate("with-assets")
        entry = self.index(result)["mods"][0]
        asset = entry["download_url"].rsplit("/", 1)[-1]
        with zipfile.ZipFile(result / asset) as archive:
            names = archive.namelist()
            self.assertIn("assets/model.glb", names)
            self.assertIn("assets/audio/hum.wav", names)
            self.assertEqual(archive.read("assets/model.glb"), b"model")
            for name in ("assets/.DS_Store", "assets/.hidden", "assets/Thumbs.db",
                         "assets/desktop.ini", "assets/work.blend", "assets/scene.blend1",
                         "assets/paint.psd", "assets/model.bak", "assets/MODEL.BAK",
                         "assets/.cache", "assets/.cache/inner.glb"):
                self.assertNotIn(name, names)
            for name in ("assets/.DS_Store", "assets/.hidden", "assets/Thumbs.db",
                         "assets/desktop.ini", "assets/work.blend", "assets/scene.blend1",
                         "assets/paint.psd", "assets/model.bak", "assets/MODEL.BAK",
                         "assets/.cache"):
                self.assertIn(name, printed.getvalue())

    def test_over_expanded_limit_lists_largest_files(self):
        folder = self.mod()
        (folder / "assets").mkdir()
        with (folder / "assets" / "big.glb").open("wb") as stream:
            stream.truncate(1024)
        with mock.patch.object(generate_index, "MAX_EXPANDED", 512):
            with self.assertRaises(ValueError) as caught:
                self.generate("over")
        self.assertIn("largest files", str(caught.exception))
        self.assertIn("assets/big.glb", str(caught.exception))
        self.assertFalse((self.root / "over").exists())


if __name__ == "__main__":
    unittest.main()
