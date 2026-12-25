"""Tests for tools/release/build_tracy_capture.py (#8602, phase 2): what it downloads and
checks, the CMake it runs and the patch it applies. No network and no CMake: the pure parts,
and `fetch`/`unpack` against files made here."""

import hashlib
import io
import re
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "release"))

import build_tracy_capture as btc  # noqa: E402

TRACY_COMMIT = "30997d5ca6bb632cc10807a1da8a6d3de0aeeb3c"


def tarball(path: Path, files: dict[str, bytes], links: dict[str, str] | None = None) -> None:
    with tarfile.open(path, "w:gz") as tf:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tf.addfile(info, io.BytesIO(data))
        for name, target in (links or {}).items():
            info = tarfile.TarInfo(name)
            info.type = tarfile.SYMTYPE
            info.linkname = target
            tf.addfile(info)


class Manifest(unittest.TestCase):
    def test_tracy_is_v0_14_1_at_its_commit(self):
        tracy = btc.SOURCES[0]
        self.assertEqual(tracy.name, "tracy")
        self.assertEqual(tracy.url, f"https://github.com/wolfpld/tracy/archive/{TRACY_COMMIT}.tar.gz")
        self.assertEqual(tracy.note, "v0.14.1")

    def test_every_source_is_a_pinned_commit_with_a_sha256(self):
        names = [s.name for s in btc.SOURCES]
        self.assertEqual(len(names), len(set(names)))
        for s in btc.SOURCES:
            self.assertRegex(s.sha256, r"^[0-9a-f]{64}$", s.name)
            self.assertTrue(s.url.startswith("https://github.com/"), s.name)
            if s.unpacks:
                self.assertRegex(s.url, r"/archive/[0-9a-f]{40}\.tar\.gz$", f"{s.name}: a commit, not a movable tag")
        self.assertEqual(len({s.sha256 for s in btc.SOURCES}), len(btc.SOURCES))

    def test_the_libraries_capture_builds_from_are_all_there(self):
        # cmake/vendor.cmake's capture-side packages, and what PPQSort's CMake adds.
        self.assertEqual(sorted(s.name for s in btc.SOURCES),
                         sorted(["tracy", "capstone", "zstd", "PPQSort", "json", "PackageProject.cmake", "CPM"]))
        self.assertEqual({s.name: s.cmake_var for s in btc.SOURCES if s.cmake_var},
                         {"capstone": "CPM_capstone_SOURCE", "zstd": "CPM_zstd_SOURCE", "PPQSort": "CPM_PPQSort_SOURCE",
                          "json": "CPM_json_SOURCE", "PackageProject.cmake": "CPM_PackageProject.cmake_SOURCE"})

    def test_no_gui_or_csvexport_source_is_fetched(self):
        for s in btc.SOURCES:
            for gui in ("imgui", "glfw", "freetype", "curl", "pugixml", "tidy", "usearch", "md4c", "base64", "nativefiledialog"):
                self.assertNotIn(gui, s.url.lower())
        self.assertNotIn("tracy-csvexport", (ROOT / "tools" / "release" / "build_tracy_capture.py").read_text(encoding="utf-8"))
        self.assertEqual(btc.PROGRAM, "tracy-capture")


class Download(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def source(self, data: bytes, **kw) -> btc.Source:
        return btc.Source("lib", "https://github.com/x/y/archive/" + "a" * 40 + ".tar.gz",
                          hashlib.sha256(data).hexdigest(), kw.get("var"), "v1")

    def test_verify_accepts_the_right_hash_and_refuses_another(self):
        f = self.dir / "f"
        f.write_bytes(b"data")
        btc.verify(f, hashlib.sha256(b"data").hexdigest())
        with self.assertRaises(SystemExit) as e:
            btc.verify(f, "0" * 64)
        self.assertIn("SHA-256", str(e.exception))

    def test_a_download_with_the_wrong_hash_fails_and_leaves_nothing(self):
        src = self.source(b"expected")
        with mock.patch.object(btc.urllib.request, "urlopen", return_value=io.BytesIO(b"tampered")):
            with self.assertRaises(SystemExit):
                btc.fetch(src, self.dir / "cache")
        self.assertEqual(list((self.dir / "cache").iterdir()), [], "neither the tarball nor a .part file is kept")

    def test_a_stream_failing_midway_leaves_no_part_file(self):
        class Broken(io.BytesIO):
            def read(self, *a):
                raise OSError("connection reset")
        src = self.source(b"payload")
        with mock.patch.object(btc.urllib.request, "urlopen", return_value=Broken(b"payload")):
            with self.assertRaises(OSError):
                btc.fetch(src, self.dir / "cache")
        self.assertEqual(list((self.dir / "cache").iterdir()), [])

    def test_a_good_download_is_kept_and_reused_without_the_network(self):
        src = self.source(b"payload")
        with mock.patch.object(btc.urllib.request, "urlopen", return_value=io.BytesIO(b"payload")) as op:
            first = btc.fetch(src, self.dir / "cache")
            self.assertEqual(op.call_count, 1)
        with mock.patch.object(btc.urllib.request, "urlopen", side_effect=AssertionError("network")):
            self.assertEqual(btc.fetch(src, self.dir / "cache"), first)

    def test_a_corrupt_cache_entry_is_fetched_again(self):
        src = self.source(b"payload")
        cache = self.dir / "cache"
        cache.mkdir()
        (cache / f"lib-{src.sha256[:12]}.tar.gz").write_bytes(b"rotten")
        with mock.patch.object(btc.urllib.request, "urlopen", return_value=io.BytesIO(b"payload")):
            got = btc.fetch(src, cache)
        self.assertEqual(got.read_bytes(), b"payload")


class Unpack(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def test_the_top_folder_is_dropped_and_links_are_skipped(self):
        t = self.dir / "a.tar.gz"
        tarball(t, {"lib-abc/CMakeLists.txt": b"x", "lib-abc/sub/f.c": b"y"}, {"lib-abc/sub/link": "f.c"})
        btc.unpack(t, self.dir / "out")
        self.assertEqual((self.dir / "out" / "CMakeLists.txt").read_bytes(), b"x")
        self.assertEqual((self.dir / "out" / "sub" / "f.c").read_bytes(), b"y")
        self.assertFalse((self.dir / "out" / "sub" / "link").exists())

    def test_a_member_leaving_the_folder_is_refused(self):
        t = self.dir / "evil.tar.gz"
        tarball(t, {"lib/../../escape.txt": b"x"})
        with self.assertRaises(SystemExit):
            btc.unpack(t, self.dir / "out")
        self.assertFalse((self.dir / "escape.txt").exists())


class CMake(unittest.TestCase):
    SRC, BUILD, CACHE = Path("/w/src/tracy"), Path("/w/build"), Path("/w/cpm-cache")
    DEPS = {s.name: Path("/w/src") / s.name for s in btc.SOURCES if s.unpacks}

    def configure(self):
        return btc.configure_args(self.SRC, self.BUILD, self.DEPS, self.CACHE)

    def test_configure_builds_capture_alone_in_release_without_native_code(self):
        args = self.configure()
        self.assertEqual(args[:5], ["cmake", "-S", str(self.SRC / "capture"), "-B", str(self.BUILD)])
        self.assertIn("-DCMAKE_BUILD_TYPE=Release", args)
        self.assertIn("-DNO_ISA_EXTENSIONS=ON", args)
        self.assertNotIn(str(self.SRC), [a for a in args if a == str(self.SRC)], "never the whole tree")

    def test_configure_is_offline_every_library_comes_from_a_verified_folder(self):
        args = self.configure()
        self.assertIn("-DFETCHCONTENT_FULLY_DISCONNECTED=ON", args)
        self.assertIn(f"-DCPM_SOURCE_CACHE={self.CACHE}", args)
        for var, name in (("CPM_capstone_SOURCE", "capstone"), ("CPM_zstd_SOURCE", "zstd"), ("CPM_PPQSort_SOURCE", "PPQSort"),
                          ("CPM_json_SOURCE", "json"), ("CPM_PackageProject.cmake_SOURCE", "PackageProject.cmake")):
            self.assertIn(f"-D{var}={Path('/w/src') / name}", args)

    def test_build_picks_release_for_multi_config_generators_and_the_one_program(self):
        args = btc.build_args(self.BUILD)
        self.assertEqual(args[:3], ["cmake", "--build", str(self.BUILD)])
        self.assertIn("--config", args)
        self.assertEqual(args[args.index("--config") + 1], "Release")
        self.assertEqual(args[args.index("--target") + 1], "tracy-capture")
        self.assertNotIn("tracy-capture-daemon", args)

    def test_the_program_is_found_in_a_single_or_multi_config_build(self):
        with tempfile.TemporaryDirectory() as d:
            b = Path(d)
            with self.assertRaises(SystemExit):
                btc.find_program(b)
            (b / "Release").mkdir()
            (b / "Release" / f"tracy-capture{btc.EXE}").write_bytes(b"x")
            self.assertEqual(btc.find_program(b), b / "Release" / f"tracy-capture{btc.EXE}")


class Patch(unittest.TestCase):
    TEXT = btc.PATCH.read_text(encoding="utf-8")

    def test_it_changes_capture_cpp_and_nothing_else(self):
        self.assertEqual(btc.patch_files(btc.PATCH), ["capture/src/capture.cpp"])
        self.assertEqual(tuple(btc.patch_files(btc.PATCH)), btc.PATCHED_FILES)
        self.assertEqual(re.findall(r"^diff --git .*$", self.TEXT, re.M),
                         ["diff --git a/capture/src/capture.cpp b/capture/src/capture.cpp"])
        self.assertNotIn("csvexport", self.TEXT)

    def test_no_console_is_allocated_for_redirected_output(self):
        for need in ("GetConsoleMode( out, &mode )", "GetConsoleMode( err, &mode )",
                     "STD_OUTPUT_HANDLE", "STD_ERROR_HANDLE", "if( outConsole || errConsole )",
                     "if( outConsole ) SetConsoleMode"):
            self.assertIn(need, self.TEXT)
        self.assertNotIn("FILE_TYPE_CHAR", self.TEXT.replace("NVForever patch", ""), "NUL is a char device")

    def test_stdin_end_stops_the_capture_only_with_the_option(self):
        self.assertIn('"a:o:p:fs:m:e"', self.TEXT)
        self.assertIn("if( stopOnStdinEof ) std::thread( StdinEofWatcher ).detach();", self.TEXT)
        self.assertIn("+    bool stopOnStdinEof = false;", self.TEXT)
        self.assertIn("s_disconnect.store(true", self.TEXT)

    def test_the_patch_is_small(self):
        self.assertLess(len(self.TEXT.splitlines()), 100)

    def test_only_the_tracy_ppqsort_patches_are_applied_loosely(self):
        self.assertEqual(btc.apply_patch_args(btc.PATCH), ["git", "apply", "--verbose", "--whitespace=nowarn", str(btc.PATCH)])
        self.assertIn("-C1", btc.apply_patch_args(btc.PATCH, loose=True))


class Docs(unittest.TestCase):
    def test_the_option_phase_four_passes_is_documented(self):
        doc = btc.__doc__ or ""
        self.assertIn("-e", doc)
        self.assertIn("tracy-capture -e -f -o capture.tracy", doc)

    def test_main_needs_an_out_folder(self):
        with self.assertRaises(SystemExit):
            btc.main([])


if __name__ == "__main__":
    unittest.main()
