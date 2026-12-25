"""The release notices on synthetic package metadata (no cargo, no build, no network)."""
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import third_party_licenses as tpl  # noqa: E402

STREAMLINE = tpl.NOTICES[0]
# NVIDIA's files a DLSS player supplies, and the updater NVForever refuses: none of them is
# shipped, so the notices must not name them as if they were.
NVIDIA_BINARIES = ("sl.interposer.dll", "sl.common.dll", "sl.dlss.dll", "nvngx_dlss.dll", "nvngx_update.exe", "sl_nvperf.dll")


def package(folder: Path, name: str, licence: str, text: str | None) -> dict:
    """A crates.io package as cargo metadata lists it, its files in `folder`."""
    folder.mkdir(parents=True)
    (folder / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n', encoding="utf-8")
    if text is not None:
        (folder / "LICENSE-MIT").write_text(text, encoding="utf-8")
    return {
        "id": f"{name} 1.0.0",
        "name": name,
        "version": "1.0.0",
        "license": licence,
        "source": "registry+https://github.com/rust-lang/crates.io-index",
        "repository": f"https://example.invalid/{name}",
        "manifest_path": str(folder / "Cargo.toml"),
    }


class StreamlineNotice(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        self.pkgs = [package(root / "alpha", "alpha", "MIT", "MIT text of alpha"), package(root / "beta", "beta", "Apache-2.0", None)]

    def test_the_licence_file_beside_the_translation_is_streamlines_mit_text(self):
        text = STREAMLINE.file.read_text(encoding="utf-8")
        self.assertEqual(STREAMLINE.file, tpl.REPO / "engine" / "nvforever" / "src" / "dlss" / "LICENSE-MIT")
        self.assertTrue(text.startswith("The FFI declarations in this folder"), "its first line says what it covers")
        self.assertIn("Streamline v2.14.16", text)
        self.assertIn("Copyright (c) 2023 NVIDIA CORPORATION. All rights reserved", text)
        self.assertIn("Permission is hereby granted, free of charge, to any person obtaining a copy", text)
        self.assertIn('THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND', text)
        self.assertEqual((STREAMLINE.licence, STREAMLINE.source), ("MIT", "https://github.com/NVIDIA-RTX/Streamline"))

    def test_the_output_lists_streamline_and_holds_its_whole_text(self):
        out, missing = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        self.assertEqual(missing, [])
        self.assertIn("- alpha 1.0.0: MIT (https://example.invalid/alpha)", out)
        self.assertIn(
            "- NVIDIA Streamline 2.14.16 (FFI declarations translated from its headers, in engine/nvforever/src/dlss/ and crates/nvf-dlss-files/): MIT "
            "(https://github.com/NVIDIA-RTX/Streamline)",
            out,
        )
        self.assertIn("From: NVIDIA Streamline 2.14.16 (engine/nvforever/src/dlss/LICENSE-MIT)", out)
        whole = STREAMLINE.file.read_text(encoding="utf-8").replace("\r\n", "\n").strip()
        self.assertEqual(out.count(whole), 1, "the notice's full text, once")
        self.assertIn("MIT text of alpha", out, "the packages' texts are still there")

    def test_the_output_includes_the_full_sgsr2_bsd_notice(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        text = (tpl.REPO / "engine" / "vendor" / "sgsr2" / "LICENSE").read_text(encoding="utf-8").strip()
        self.assertIn("Qualcomm Snapdragon Game Super Resolution 2", out)
        self.assertIn("SPDX-License-Identifier: BSD-3-Clause", text)
        self.assertEqual(out.count(text), 1)

    def test_the_output_names_no_nvidia_binary(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        lowered = out.lower()
        for binary in NVIDIA_BINARIES:
            self.assertNotIn(binary, lowered)
        self.assertEqual(re.findall(r"\b[\w.-]+\.(?:dll|exe)\b", lowered), [], "no program or library file named at all")

    def test_without_notices_the_output_is_the_packages_alone(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)", notices=())
        self.assertNotIn("Streamline", out)
        self.assertNotIn("not Rust packages", out)

    def test_the_mimalloc_notice_follows_its_opt_in_feature(self):
        # A default build (the release's) does not hold mimalloc: no notice for it.
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        self.assertNotIn("Microsoft mimalloc", out)
        self.assertIn("NVIDIA Streamline 2.14.16", out, "notices without a package stay")
        # A build with the feature `mimalloc` holds libmimalloc-sys: the C library's notice.
        sys_pkg = package(Path(self.tmp.name) / "libmimalloc-sys", "libmimalloc-sys", "MIT", "MIT text of the bindings")
        out, _ = tpl.render([*self.pkgs, sys_pkg], "rustc 1.0.0 (test)")
        self.assertIn("- Microsoft mimalloc (", out)
        self.assertIn("From: Microsoft mimalloc (engine/nvforever/src/mimalloc-LICENSE)", out)

    def test_main_writes_the_notice_for_every_target(self):
        meta = {
            "packages": [{"id": "root", "name": "nvforever", "version": "0.1.0", "license": "GPL-3.0-or-later", "source": None, "manifest_path": str(tpl.REPO / "engine" / "nvforever" / "Cargo.toml")}, *self.pkgs],
            "workspace_members": ["root"],
            "resolve": {"nodes": [
                {"id": "root", "deps": [{"pkg": p["id"], "dep_kinds": [{"kind": None}]} for p in self.pkgs]},
                *({"id": p["id"], "deps": []} for p in self.pkgs),
            ]},
        }
        for target in ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"):
            with self.subTest(target=target):
                out_file = Path(self.tmp.name) / f"{target}.txt"
                rustc = mock.Mock(stdout="rustc 1.0.0 (test)\n")
                with mock.patch.object(tpl, "WORKSPACES", ((tpl.REPO / "engine", ("nvforever",)),)), \
                        mock.patch.object(tpl, "metadata", return_value=meta), \
                        mock.patch.object(tpl.subprocess, "run", return_value=rustc), \
                        mock.patch("builtins.print"):
                    self.assertEqual(tpl.main(["--target", target, "--out", str(out_file)]), 0)
                text = out_file.read_text(encoding="utf-8")
                self.assertIn("NVIDIA Streamline 2.14.16", text)
                self.assertIn("Permission is hereby granted", text)

    def test_shared_root_vendor_runtime_is_listed_with_its_licence(self):
        repo = Path(self.tmp.name) / "checkout"
        app = package(repo / "engine" / "nvforever", "nvforever", "GPL-3.0-or-later", None)
        own = package(repo / "crates" / "fnv-phys", "fnv-phys", "GPL-3.0-or-later", None)
        shared = package(repo / "vendor" / "rapier3d", "rapier3d", "Apache-2.0", "original shared runtime licence")
        engine = package(repo / "engine" / "vendor" / "gpu-allocator", "gpu-allocator", "MIT", "original engine runtime licence")
        for pkg in [app, own, shared, engine]:
            pkg["source"] = None
        meta = {"packages": [app, own, shared, engine], "workspace_members": [app["id"]],
                "resolve": {"nodes": [
                    {"id": app["id"], "deps": [{"pkg": p["id"], "dep_kinds": [{"kind": None}]} for p in [own, shared, engine]]},
                    *({"id": p["id"], "deps": []} for p in [own, shared, engine])
                ]}}
        with mock.patch.object(tpl, "REPO", repo):
            selected = tpl.third_party(meta, ("nvforever",))
            self.assertEqual({p["name"] for p in selected}, {"rapier3d", "gpu-allocator"})
            out, missing = tpl.render(sorted(selected, key=lambda p: p["name"]), "rustc test", notices=())
        self.assertEqual(missing, [])
        self.assertIn("- rapier3d 1.0.0: Apache-2.0", out)
        self.assertIn("original shared runtime licence", out)
        self.assertIn("original engine runtime licence", out)



class BundledFontLicences(unittest.TestCase):
    def test_a_packages_font_licences_are_listed_with_its_own(self):
        with tempfile.TemporaryDirectory() as tmp:
            pkg = package(Path(tmp) / "fonts-crate", "fonts-crate", "(MIT OR Apache-2.0) AND OFL-1.1", "MIT text")
            fonts = Path(tmp) / "fonts-crate" / "fonts"
            fonts.mkdir()
            (fonts / "OFL.txt").write_text("SIL OPEN FONT LICENSE", encoding="utf-8")
            (fonts / "Font.ttf").write_bytes(b"font data")
            names = [n for n, _ in tpl.license_texts(pkg)]
            self.assertEqual(names, ["LICENSE-MIT", "fonts/OFL.txt"])

class ScriptHostBundle(unittest.TestCase):
    """The release file carries the embedded Luau guest's bundle (target inputs and
    toolchain runtime), self-contained, beside the root/engine packages."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.pkgs = [package(Path(self.tmp.name) / "alpha", "alpha", "MIT", "MIT text of alpha")]

    def assert_local_links(self, index: Path):
        local = []
        for link in re.findall(r"\]\(([^)]+)\)", index.read_text(encoding="utf-8")):
            url = urlsplit(link)
            if url.scheme in ("http", "https") and url.hostname:
                continue
            local.append(link)
        self.assertTrue(local, "no local licence links")
        for link in local:
            self.assertTrue((index.parent / link).resolve().exists(), link)

    def test_every_relative_link_in_the_index_resolves(self):
        self.assert_local_links(tpl.SCRIPT_HOST_ASSETS / "SCRIPT-HOST-NOTICES.md")

    def test_provenance_links_do_not_replace_local_licences(self):
        index = Path(self.tmp.name) / "index.md"
        remote = "[build](https://example.org/run/1) [mirror](http://example.org/run/2)"
        index.write_text(remote, encoding="utf-8")
        with self.assertRaisesRegex(AssertionError, "no local licence links"):
            self.assert_local_links(index)

        index.write_text(remote + " [text](LICENSE)", encoding="utf-8")
        with self.assertRaisesRegex(AssertionError, "LICENSE"):
            self.assert_local_links(index)
        (index.parent / "LICENSE").write_text("MIT", encoding="utf-8")
        self.assert_local_links(index)

    def test_the_rendered_release_notices_hold_the_guest_texts(self):
        out, missing = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        self.assertEqual(missing, [])
        self.assertIn("MIT text of alpha", out, "the root/engine packages are retained")
        self.assertIn("script-host-licenses/luau0-src-0.24.1+luau748-LICENSE", out)
        for needle in ("Aleksandr Orlenko (luau-src crate)",
                       "Copyright (c) 2024 Orson Peters", "Doug Lea",
                       "Optimized by Bruce D. Evans", "lua_LICENSE.txt",
                       "The Rust Project Contributors", "maybe-dangling 0.1.2",
                       "lock_api 0.4.14", "parking_lot_core 0.9.12", "log 0.4.35",
                       "scopeguard 1.2.0", "allocator-api2"):
            self.assertIn(needle, out)
        for needle in ("Unlicense OR MIT", "Apache-2.0 WITH LLVM-exception OR Apache-2.0\n  OR MIT",
                       "Zlib OR MIT OR Apache-2.0", "Unicode-3.0"):
            self.assertIn(needle.replace("\n  ", " "), out.replace("\n  ", " "))
        # No claim of complete linked coverage beyond the link-map bounds, and no JS host.
        self.assertIn("do not by themselves establish the contents", out)
        self.assertIn("Completeness for", out)
        self.assertNotIn("js_host.wasm", out)
        self.assertNotIn("script-host-licenses/quickjs-LICENSE", out)

    def test_each_bundle_file_is_labelled_and_present(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        for label, text in tpl.script_host_bundle():
            with self.subTest(label=label):
                self.assertIn(label, out)
                self.assertIn(text, out)

    def test_referenced_sdk_texts_are_in_the_bundle_under_their_paths(self):
        labels = {label for label, _ in tpl.script_host_bundle()}
        self.assertIn("script host (crates/nvforever-codemod/LICENSE-MIT)", labels)
        self.assertIn("script host (crates/nvforever-codemod/LICENSE-APACHE)", labels)


class ProfilerBuild(unittest.TestCase):
    """--nvforever-features and --bundle-tracy (#8602): a Profiler archive's notices."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.pkgs = [package(Path(self.tmp.name) / "alpha", "alpha", "MIT", "MIT text of alpha")]

    def test_the_default_render_is_the_same_with_no_tracy_argument(self):
        plain, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)")
        self.assertEqual(plain, tpl.render(self.pkgs, "rustc 1.0.0 (test)", tracy=())[0])
        self.assertEqual(tpl.NOTICES[0], STREAMLINE)
        self.assertTrue(plain.startswith("NVForever's programs (fnvtool, nvforever-launcher, nvforever, nvf-viewer) are built"))
        self.assertNotIn("tracy", plain.lower())

    def test_bundle_tracy_names_the_program_and_holds_every_text(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)", tracy=tpl.TRACY_NOTICES)
        self.assertTrue(out.startswith("NVForever's programs (fnvtool, nvforever-launcher, nvforever, nvf-viewer, tracy-capture) are built"))
        self.assertIn("tracy-capture is built from C and C++ sources", out)
        self.assertIn("NVIDIA Streamline 2.14.16", out, "the default notices stay")
        self.assertEqual(tpl.NOTICES[0], STREAMLINE)
        self.assertIn(STREAMLINE.source, out, "the default notices stay")
        for n in tpl.TRACY_NOTICES:
            self.assertIn(f"- {n.name} (", out)
            self.assertTrue(n.file.is_file(), n.file)
            self.assertIn(n.file.read_text(encoding="utf-8").replace("\r\n", "\n").strip(), out, n.name)
        for name in ("Tracy Profiler 0.14.1", "Capstone", "Zstandard", "PPQSort", "nlohmann/json", "dtl", "getopt"):
            self.assertTrue(any(name in n.name for n in tpl.TRACY_NOTICES), name)

    def test_no_program_or_library_file_is_named(self):
        out, _ = tpl.render(self.pkgs, "rustc 1.0.0 (test)", tracy=tpl.TRACY_NOTICES)
        self.assertEqual(re.findall(r"\b[\w.-]+\.(?:dll|exe)\b", out.lower()), [])

    def test_the_checked_in_licence_folder_is_small_plain_text(self):
        files = [f for f in tpl.TRACY_LICENCES.iterdir() if f.is_file()]
        self.assertTrue(files)
        self.assertLess(sum(f.stat().st_size for f in files), 1_000_000)
        for f in files:
            f.read_text(encoding="utf-8")
        self.assertEqual({n.file for n in tpl.TRACY_NOTICES}, set(files), "every file is listed, none is missing")

    def test_features_resolve_nvforever_alone_and_the_viewer_without_them(self):
        engine = tpl.REPO / "engine"
        self.assertEqual(tpl.resolutions(""), [(f, (r, "")) for f, r in tpl.WORKSPACES])
        calls = tpl.resolutions("tracy")
        self.assertEqual(calls, [
            (tpl.REPO, (("fnvtool", "nvf-launcher"), "")),
            (engine, (("nvforever",), "tracy")),
            (engine, (("nvf-viewer",), "")),
        ])

    def test_cargo_metadata_gets_the_features_for_nvforever_only(self):
        with mock.patch.object(tpl.subprocess, "run", return_value=mock.Mock(stdout="{}")) as run:
            tpl.metadata(tpl.REPO / "engine", "x86_64-unknown-linux-gnu")
            tpl.metadata(tpl.REPO / "engine", "x86_64-unknown-linux-gnu", "tracy tracy-memory")
        plain, featured = (c.args[0] for c in run.call_args_list)
        self.assertEqual(plain, ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-unknown-linux-gnu"])
        self.assertEqual(featured[-2:], ["--features=nvforever/tracy", "--features=nvforever/tracy-memory"])
        self.assertIn("--locked", featured)

    def test_main_passes_the_options_through(self):
        meta = {"packages": [{"id": "root", "name": "nvforever", "version": "0.1.0", "license": "GPL-3.0-or-later", "source": None,
                              "manifest_path": str(tpl.REPO / "engine" / "nvforever" / "Cargo.toml")}],
                "workspace_members": ["root"], "resolve": {"nodes": [{"id": "root", "deps": []}]}}
        out_file = Path(self.tmp.name) / "out.txt"
        rustc = mock.Mock(stdout="rustc 1.0.0 (test)\n")
        with mock.patch.object(tpl, "WORKSPACES", ((tpl.REPO / "engine", ("nvforever",)),)), \
                mock.patch.object(tpl, "metadata", return_value=meta) as md, \
                mock.patch.object(tpl.subprocess, "run", return_value=rustc), mock.patch("builtins.print"):
            self.assertEqual(tpl.main(["--target", "t", "--out", str(out_file), "--nvforever-features", "tracy", "--bundle-tracy"]), 0)
        self.assertEqual([c.args[2] for c in md.call_args_list], ["tracy", ""], "nvforever with the features, the rest without")
        text = out_file.read_text(encoding="utf-8")
        self.assertIn("tracy-capture) are built", text)
        self.assertIn("BSD-3-Clause", text)


if __name__ == "__main__":
    unittest.main()
