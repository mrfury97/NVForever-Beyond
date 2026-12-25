#!/usr/bin/env python3
"""Builds tracy-capture v0.14.1 for the Profiler archives (#8602, phase 2).

    python tools/release/build_tracy_capture.py --out DIR [--cache-dir DIR] [--work-dir DIR]

Downloads wolfpld/tracy at the commit of v0.14.1 and the libraries its `capture/` program
builds from (capstone, zstd, PPQSort, nlohmann/json, and what PPQSort's own CMake adds:
PackageProject.cmake and CPM), checks each download against the SHA-256 kept below, unpacks them, applies
tools/release/patches/tracy-v0.14.1-capture.patch,
configures and builds `capture/` alone (never csvexport or the profiler GUI) with CMake and
copies `tracy-capture` (`tracy-capture.exe` on Windows) into --out.

CMake makes no network fetch of its own: Tracy's cmake/vendor.cmake adds each library with
CPM, and CPM takes the local directory named by `CPM_<name>_SOURCE` instead of cloning.
The unpacked, verified directories are handed over that way, and
FETCHCONTENT_FULLY_DISCONNECTED=ON makes any fetch that would still happen fail.

The patch (capture/src/capture.cpp only):
- Windows: no AllocConsole() when standard output is redirected, so a launcher spawning
  the program with CREATE_NO_WINDOW sees no console window flash.
- `-e`: the end of standard input stops the capture like Ctrl+C, so the trace is written.
  Opt-in; without `-e` stdin is never read. The launcher passes `-e` (phase 4):

    tracy-capture -e -f -o capture.tracy -a 127.0.0.1 -p 8086

--cache-dir keeps the verified tarballs between runs (default: inside --work-dir);
--work-dir holds the unpacked sources and the build (default: a new temporary folder,
removed at the end). Standard library only; needs cmake, git and a C++20 compiler.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
PATCH = HERE / "patches" / "tracy-v0.14.1-capture.patch"
# The one file the patch may touch, in the Tracy tree.
PATCHED_FILES = ("capture/src/capture.cpp",)
EXE = ".exe" if sys.platform == "win32" else ""
PROGRAM = "tracy-capture"


@dataclass(frozen=True)
class Source:
    name: str  # also the folder it unpacks to
    url: str  # GitHub's tarball of one commit
    sha256: str
    cmake_var: str | None  # the CPM override that points CMake at the unpacked folder
    note: str
    unpacks: bool = True  # False: one file, kept as it is


# Tracy v0.14.1 = 30997d5ca6bb632cc10807a1da8a6d3de0aeeb3c. The libraries are the ones
# cmake/vendor.cmake adds for `capture/` (the GUI-only ones sit under VENDOR_GUI): the commits
# are what its GIT_TAGs resolve to (git ls-remote, the peeled commit of an annotated tag).
# The SHA-256s are those of the downloaded tarballs [observed 2026-12-18].
SOURCES = (
    Source("tracy", "https://github.com/wolfpld/tracy/archive/30997d5ca6bb632cc10807a1da8a6d3de0aeeb3c.tar.gz",
           "e9d527343623435de954a72ad211a1ae4b205cb877d5cc81b8bd505aac0a2cde", None, "v0.14.1"),
    Source("capstone", "https://github.com/capstone-engine/capstone/archive/6ef3f4856689e340db794cceec23b155eefb541b.tar.gz",
           "c7d1e203829373c9a3e808b2a870305ebb578fd4ec2e553052e8c2680400d729", "CPM_capstone_SOURCE", "6.0.0-Alpha10"),
    Source("zstd", "https://github.com/facebook/zstd/archive/f8745da6ff1ad1e7bab384bd1f9d742439278e99.tar.gz",
           "4b0bd1f0cfb25e61b9103c35f27395530ff5b4c0d2513a00fd745849e85ea52c", "CPM_zstd_SOURCE", "v1.5.7"),
    Source("PPQSort", "https://github.com/GabTux/PPQSort/archive/21c5a20ca3daf572caaf0a8522db32e27e28fa1d.tar.gz",
           "b9b3a1b226bc19fffac2d080d1775b5350573856a61893e444f5ffa7cc982242", "CPM_PPQSort_SOURCE", "v1.0.6"),
    Source("json", "https://github.com/nlohmann/json/archive/55f93686c01528224f448c19128836e7df245f72.tar.gz",
           "67f4cdd9ca930c9c1e130af4a437c7fc98fab77a2846fc2d2a14b4943831f8ef", "CPM_json_SOURCE", "v3.12.0"),
    # PPQSort's own CMakeLists.txt adds these two while it is configured: a build-time-only
    # CMake helper (CPM name "PackageProject.cmake", v1.11.1) and CPM itself, which
    # PPQSort's cmake/CPM.cmake downloads with the same SHA-256 as here, into
    # ${CPM_SOURCE_CACHE}/cpm/CPM_0.38.7.cmake (a file already there is not fetched again).
    Source("PackageProject.cmake", "https://github.com/TheLartians/PackageProject.cmake/archive/ac46aef9aaf69a59928a41529cbe30c920e84af4.tar.gz",
           "4e10f459a5c8bf1a41d60362f3e24d200bd6fc29f0438ef719d85f1a86c041e2", "CPM_PackageProject.cmake_SOURCE", "v1.11.1"),
    Source("CPM", "https://github.com/cpm-cmake/CPM.cmake/releases/download/v0.38.7/CPM.cmake",
           "83e5eb71b2bbb8b1f2ad38f1950287a057624e385c238f6087f94cdfc44af9c5", None, "v0.38.7", unpacks=False),
)
CPM_FILE = "cpm/CPM_0.38.7.cmake"
# What vendor.cmake's CPMAddPackage(PATCHES ...) would apply to PPQSort; CPM does not
# when it is given a source directory, so it is done here, on the verified copy.
PPQSORT_PATCHES = ("ppqsort-nodebug.patch", "ppqsort-semaphore.patch")


class BuildError(SystemExit):
    pass


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def verify(path: Path, expected: str) -> None:
    got = sha256_of(path)
    if got != expected:
        raise BuildError(f"{path.name}: SHA-256 is {got}, expected {expected}")


def fetch(src: Source, cache: Path) -> Path:
    """The verified tarball of `src` in `cache`: a cached one that matches is used, one that
    does not is fetched again; a download that does not match is an error and is deleted."""
    cache.mkdir(parents=True, exist_ok=True)
    dest = cache / f"{src.name}-{src.sha256[:12]}{'.tar.gz' if src.unpacks else '.cmake'}"
    if dest.is_file() and sha256_of(dest) == src.sha256:
        print(f"{src.name} {src.note}: cached, SHA-256 ok")
        return dest
    print(f"{src.name} {src.note}: downloading {src.url}")
    part = dest.with_suffix(".part")
    req = urllib.request.Request(src.url, headers={"User-Agent": "nvforever-build"})
    try:
        with urllib.request.urlopen(req, timeout=120) as r, open(part, "wb") as f:
            shutil.copyfileobj(r, f)
        verify(part, src.sha256)
    except BaseException:
        part.unlink(missing_ok=True)
        raise
    part.replace(dest)
    print(f"{src.name}: SHA-256 ok")
    return dest


def unpack(tarball: Path, dest: Path) -> None:
    """Unpacks GitHub's tarball without its one top folder. Links are skipped (zstd's
    test folder has two; creating them needs a privilege on Windows); a member leaving
    `dest` is an error."""
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    root = dest.resolve()
    with tarfile.open(tarball, "r:gz") as tf:
        for m in tf.getmembers():
            parts = Path(m.name).parts[1:]
            if not parts:
                continue
            if m.issym() or m.islnk():
                continue
            target = (root.joinpath(*parts)).resolve()
            if root not in target.parents and target != root:
                raise BuildError(f"{tarball.name}: {m.name} leaves the target folder")
            if m.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif m.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                fsrc = tf.extractfile(m)
                assert fsrc is not None
                with fsrc, open(target, "wb") as fdst:
                    shutil.copyfileobj(fsrc, fdst)


def patch_files(patch: Path) -> list[str]:
    """The files a unified diff changes (`+++ b/path` lines)."""
    return [ln[6:].split("\t")[0].strip() for ln in patch.read_text(encoding="utf-8").splitlines()
            if ln.startswith("+++ b/")]


def apply_patch_args(patch: Path, loose: bool = False) -> list[str]:
    """`git apply`, which every runner has (CPM would need a `patch` program). `loose` is for
    Tracy's own patches of PPQSort, which were made against another revision: one line of
    context must match, as GNU patch's fuzz allows."""
    return ["git", "apply", "--verbose", "--whitespace=nowarn", *(["-C1"] if loose else []), str(patch)]


def apply_patch(tree: Path, patch: Path, loose: bool = False) -> None:
    subprocess.run(apply_patch_args(patch, loose), cwd=tree, check=True)


def configure_args(source: Path, build: Path, deps: dict[str, Path], cpm_cache: Path) -> list[str]:
    """CMake's first call: `capture/` alone, Release, no -march=native (the binary runs on
    other machines than the builder), the libraries from their verified folders."""
    args = [
        "cmake", "-S", str(source / "capture"), "-B", str(build),
        "-DCMAKE_BUILD_TYPE=Release",
        "-DNO_ISA_EXTENSIONS=ON",
        "-DFETCHCONTENT_FULLY_DISCONNECTED=ON",
        f"-DCPM_SOURCE_CACHE={cpm_cache}",
    ]
    for src in SOURCES:
        if src.cmake_var and src.name in deps:
            args.append(f"-D{src.cmake_var}={deps[src.name]}")
    return args


def build_args(build: Path) -> list[str]:
    """CMake's second call; --config picks Release in a multi-config generator (Visual Studio)."""
    return ["cmake", "--build", str(build), "--config", "Release", "--target", PROGRAM, "--parallel"]


def find_program(build: Path) -> Path:
    for rel in (f"{PROGRAM}{EXE}", f"Release/{PROGRAM}{EXE}"):
        if (build / rel).is_file():
            return build / rel
    raise BuildError(f"{PROGRAM}{EXE} not found under {build}")


def build_all(out: Path, cache: Path, work: Path) -> Path:
    deps: dict[str, Path] = {}
    cpm_cache = work / "cpm-cache"
    for src in SOURCES:
        got = fetch(src, cache)
        if src.unpacks:
            deps[src.name] = work / "src" / src.name
            unpack(got, deps[src.name])
        else:
            (cpm_cache / CPM_FILE).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(got, cpm_cache / CPM_FILE)
    tracy = deps["tracy"]
    for name in PPQSORT_PATCHES:
        apply_patch(deps["PPQSort"], tracy / "cmake" / name, loose=True)
    changed = patch_files(PATCH)
    if tuple(changed) != PATCHED_FILES:
        raise BuildError(f"{PATCH.name} changes {changed}, expected {list(PATCHED_FILES)}")
    apply_patch(tracy, PATCH)
    build = work / "build"
    subprocess.run(configure_args(tracy, build, deps, cpm_cache), check=True)
    subprocess.run(build_args(build), check=True)
    built = find_program(build)
    out.mkdir(parents=True, exist_ok=True)
    dest = out / built.name
    shutil.copy2(built, dest)
    print(f"{dest}")
    return dest


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    ap.add_argument("--out", required=True, type=Path, help="folder that receives tracy-capture")
    ap.add_argument("--cache-dir", type=Path, help="keeps the verified downloads between runs")
    ap.add_argument("--work-dir", type=Path, help="sources and build (default: a temporary folder)")
    a = ap.parse_args(argv)
    tmp = None
    work = a.work_dir
    if work is None:
        tmp = tempfile.mkdtemp(prefix="tracy-capture-")
        work = Path(tmp)
    work.mkdir(parents=True, exist_ok=True)
    try:
        build_all(a.out.resolve(), (a.cache_dir or work / "cache").resolve(), work.resolve())
    finally:
        if tmp:
            shutil.rmtree(tmp, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
