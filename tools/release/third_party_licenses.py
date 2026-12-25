#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt for the release archives.

    python tools/release/third_party_licenses.py --target TRIPLE --out FILE
        [--nvforever-features FEATURES] [--bundle-tracy]

The release programs come from two Cargo workspaces: fnvtool and nvforever-launcher from the root one,
nvforever and nvf-viewer from engine/. This lists every third-party package those
programs are built from (normal and build dependencies for TRIPLE, not dev
dependencies, not our own workspace crates) with its licence and source, followed by
the licence texts found in the packages. MIT, BSD and Apache-2.0 ask for their notices
to travel with the binaries; MPL-2.0 asks that users are told where the source is.
The capture plugin has its own list (tools/capture/package_plugin.py).

Code translated from sources that are not Cargo packages is not found that way: each such
source is listed in NOTICES with the licence file kept beside the translation, and its text
follows with the packages' (DLSS's FFI declarations, translated from NVIDIA Streamline's
MIT headers). The notices ship no third-party program or library.

A Profiler build (#8602) passes both. --nvforever-features ("tracy") resolves nvforever
alone with those Cargo features, in a metadata call of its own: Cargo unifies features across
a workspace's members, so one call would put the Tracy client into nvf-viewer's list too.
--bundle-tracy adds tracy-capture, a C++ program built from the sources of tools/release/
build_tracy_capture.py, with the licence texts kept in tools/release/licenses/tracy/.
Without them the output is the same as before.

Some packages ship no licence file, only the licence name in their manifest; they are
listed with that name and marked, and the same licence's text from other packages
follows. Exits non-zero only when a package names no licence at all.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
# (workspace folder, the release packages built from it)
WORKSPACES = ((REPO, ("fnvtool", "nvf-launcher")), (REPO / "engine", ("nvforever", "nvf-viewer")))
SCRIPT_HOST_ASSETS = REPO / "crates" / "fnv-codemod" / "assets"
LICENSE_FILE = re.compile(r"^(licen[sc]e|copying|unlicense|notice)", re.IGNORECASE)


@dataclass(frozen=True)
class Notice:
    """Code in NVForever's own sources translated from a source that is no Cargo package, or a
    file built into the program from one (the menus' font)."""

    name: str
    what: str
    licence: str
    source: str
    file: Path  # the licence text kept beside the translation
    # Listed only when this package is among the programs' packages (an opt-in feature's
    # library, such as mimalloc's); None lists it always.
    package: str | None = None


# Listed for every target: the Streamline declarations are compiled on Windows, the DLSS mode
# values they come with on every system.
NOTICES = (
    Notice(
        name="NVIDIA Streamline 2.14.16",
        what="FFI declarations translated from its headers, in engine/nvforever/src/dlss/ and crates/nvf-dlss-files/",
        licence="MIT",
        source="https://github.com/NVIDIA-RTX/Streamline",
        file=REPO / "engine" / "nvforever" / "src" / "dlss" / "LICENSE-MIT",
    ),
    Notice(
        name="Roboto Condensed (variable font, weight axis)",
        what="the menus' sharp letters, engine/nvf-play/assets/fonts/, built into nvforever",
        licence="OFL-1.1",
        source="https://github.com/google/fonts/tree/main/ofl/robotocondensed",
        file=REPO / "engine" / "nvf-play" / "assets" / "fonts" / "OFL.txt",
    ),
    Notice(
        name="Qualcomm Snapdragon Game Super Resolution 2",
        what="two-pass compute shaders ported to WGSL in engine/vendor/sgsr2/. "
             "Copyright (c) 2024, Qualcomm Innovation Center, Inc. All rights reserved.",
        licence="BSD-3-Clause",
        source="https://github.com/SnapdragonGameStudios/snapdragon-gsr/tree/d926f074bcb9d714e179f1ce0fcb9ee2eeb5074e/sgsr/v2",
        file=REPO / "engine" / "vendor" / "sgsr2" / "LICENSE",
    ),
    # Only in a build with nvforever's opt-in feature `mimalloc` (#5244), which the release
    # does not turn on: cargo metadata resolves the default features, so libmimalloc-sys is
    # among the packages only when a build's features include it.
    Notice(
        name="Microsoft mimalloc",
        what="C allocator library statically built into desktop nvforever via libmimalloc-sys "
             "(c_src/mimalloc/*/LICENSE; libmimalloc-sys's top-level LICENSE.txt covers only the Rust bindings).",
        licence="MIT",
        source="https://github.com/microsoft/mimalloc",
        file=REPO / "engine" / "nvforever" / "src" / "mimalloc-LICENSE",
        package="libmimalloc-sys",
    ),
)


# The sources tracy-capture is built from (tools/release/build_tracy_capture.py), each with
# the licence text copied verbatim from the pinned source: the licence file where the
# project has one, else the comment at the top of the source file that carries it.
TRACY_LICENCES = REPO / "tools" / "release" / "licenses" / "tracy"
TRACY_NOTICES = (
    Notice("Tracy Profiler 0.14.1 (tracy-capture)", "the capture program, with NVForever's patch (tools/release/patches/)",
           "BSD-3-Clause", "https://github.com/wolfpld/tracy", TRACY_LICENCES / "tracy-LICENSE.txt"),
    Notice("Capstone 6.0.0-Alpha10", "disassembly library linked into tracy-capture",
           "BSD-3-Clause", "https://github.com/capstone-engine/capstone", TRACY_LICENCES / "capstone-LICENSE.TXT"),
    Notice("Capstone 6.0.0-Alpha10 (BSD-3-Clause text)", "the licence text Capstone's LICENSES folder keeps",
           "BSD-3-Clause", "https://github.com/capstone-engine/capstone", TRACY_LICENCES / "capstone-LICENSE_BSD_3_CLAUSE.txt"),
    Notice("Capstone 6.0.0-Alpha10 (LLVM-derived parts)", "the licence of the LLVM code Capstone contains",
           "Apache-2.0 WITH LLVM-exception", "https://github.com/capstone-engine/capstone", TRACY_LICENCES / "capstone-LICENSE_LLVM.TXT"),
    Notice("Zstandard 1.5.7", "compression library linked into tracy-capture",
           "BSD-3-Clause (used under this licence of its dual BSD/GPL-2.0)", "https://github.com/facebook/zstd", TRACY_LICENCES / "zstd-LICENSE.txt"),
    Notice("PPQSort 1.0.6", "parallel sorting header library used by tracy-capture",
           "MIT", "https://github.com/GabTux/PPQSort", TRACY_LICENCES / "PPQSort-LICENSE.txt"),
    Notice("nlohmann/json 3.12.0", "built with Capstone's and Tracy's CMake, kept for completeness",
           "MIT", "https://github.com/nlohmann/json", TRACY_LICENCES / "nlohmann-json-LICENSE.MIT.txt"),
    Notice("dtl (Diff Template Library)", "diff header library in Tracy's tree",
           "BSD-3-Clause", "https://github.com/cubicdaiya/dtl", TRACY_LICENCES / "dtl-header.txt"),
    Notice("getopt (Kim Grasman)", "option parser for Windows in Tracy's tree",
           "BSD-3-Clause", "https://github.com/kimgr/getopt_port", TRACY_LICENCES / "getopt-header.txt"),
    Notice("LZ4", "compression in Tracy's common sources",
           "BSD-2-Clause", "https://github.com/lz4/lz4", TRACY_LICENCES / "lz4-header.txt"),
    Notice("xxHash", "hashing header in Tracy's server sources",
           "BSD-2-Clause", "https://github.com/Cyan4973/xxHash", TRACY_LICENCES / "xxhash-header.txt"),
    Notice("robin-hood-hashing", "hash table header in Tracy's server sources",
           "MIT", "https://github.com/martinus/robin-hood-hashing", TRACY_LICENCES / "robin-hood-header.txt"),
    Notice("pdqsort", "sorting header in Tracy's server sources",
           "Zlib", "https://github.com/orlp/pdqsort", TRACY_LICENCES / "pdqsort-header.txt"),
)


def metadata(folder: Path, target: str, features: str = "") -> dict:
    """`cargo metadata` for TRIPLE; `features` (nvforever's, space or comma separated) are
    switched on for that package of the engine workspace."""
    flags = [f"--features=nvforever/{f}" for f in features.replace(",", " ").split()]
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target, *flags],
        cwd=folder, check=True, capture_output=True, text=True,
    ).stdout
    return json.loads(out)


def third_party(meta: dict, roots: tuple[str, ...]) -> list[dict]:
    """Packages reached from the named workspace packages, minus the workspace's own."""
    by_id = {p["id"]: p for p in meta["packages"]}
    members = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [i for i in members if by_id[i]["name"] in roots]
    missing = set(roots) - {by_id[i]["name"] for i in todo}
    if missing:
        raise SystemExit(f"release packages not in the workspace: {', '.join(sorted(missing))}")
    seen: set[str] = set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k.get("kind") != "dev" for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    return [by_id[i] for i in seen if i not in members and not ours(by_id[i])]


def ours(pkg: dict) -> bool:
    """A path package of this repository (the root crates the engine uses), not one of
    the patched third-party copies in either vendor folder."""
    if pkg.get("source"):
        return False
    path = Path(pkg["manifest_path"]).resolve()
    return REPO in path.parents and vendor_root(path) is None


def vendor_root(path: Path) -> Path | None:
    """Both workspaces may share a patched dependency kept beside the root crates."""
    return next((root for root in (REPO / "vendor", REPO / "engine" / "vendor")
                 if root in path.parents), None)


def license_texts(pkg: dict) -> list[tuple[str, str]]:
    folder = Path(pkg["manifest_path"]).resolve().parent
    found = licence_files(folder)
    # A vendored workspace (engine/vendor/wgpu-ffx) keeps one licence at its root for its
    # crates: look up to the vendor folder, never past it into NVForever's own licence.
    vendor = vendor_root(folder)
    for parent in folder.parents if not found and vendor is not None else ():
        if parent == vendor:
            break
        found = [((parent.relative_to(vendor) / name).as_posix(), text) for name, text in licence_files(parent)]
        if found:
            break
    # Fonts a package bundles carry their own licences beside them (egui's
    # epaint_default_fonts: fonts/OFL.txt, fonts/UFL.txt), which the font licences require to
    # ship with the fonts.
    fonts = folder / "fonts"
    if fonts.is_dir():
        found += [
            (f"fonts/{f.name}", f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip())
            for f in sorted(fonts.iterdir())
            if f.is_file() and f.suffix.lower() == ".txt"
        ]
    return found


def licence_files(folder: Path) -> list[tuple[str, str]]:
    return [
        (f.name, f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip())
        for f in sorted(folder.iterdir())
        if f.is_file() and LICENSE_FILE.match(f.name)
    ]

def script_host_bundle() -> list[tuple[str, str]]:
    """The script-host guest's notices, self-contained: the index and every text it
    links, resolved from the index and labelled by repository path, so the release
    file needs no other file beside it. Linked texts outside the assets folder
    (the SDK MIT/Apache-2.0 texts) are included under their own paths."""
    index_path = SCRIPT_HOST_ASSETS / "SCRIPT-HOST-NOTICES.md"
    index = index_path.read_text(encoding="utf-8").replace("\r\n", "\n").strip()
    targets = {index_path.resolve()}
    for link in re.findall(r"\]\(([^)]+)\)", index):
        if "://" not in link and not link.startswith("#"):
            target = (index_path.parent / link).resolve()
            if target.is_file():
                targets.add(target)
    folder = SCRIPT_HOST_ASSETS / "script-host-licenses"
    targets.update(f.resolve() for f in folder.iterdir() if f.is_file())
    bundle = []
    for path in sorted(targets, key=lambda p: p.relative_to(REPO).as_posix() if REPO in p.parents else p.as_posix()):
        label = path.relative_to(REPO).as_posix() if REPO in path.parents else path.as_posix()
        bundle.append((f"script host ({label})",
                       path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()))
    return bundle


def render(pkgs: list[dict], rustc: str, notices: tuple[Notice, ...] = NOTICES,
           tracy: tuple[Notice, ...] = ()) -> tuple[str, list[str]]:
    """The file's text and the packages that name no licence and ship no licence file.
    `tracy`: the notices of tracy-capture, when the archive holds it."""
    programs = "fnvtool, nvforever-launcher, nvforever, nvf-viewer" + (", tracy-capture" if tracy else "")
    lines = [
        f"NVForever's programs ({programs}) are built from the following",
        "third-party Rust packages. Each is used under the licence it names; where a package",
        "offers a choice, either applies. The source of each is at the address given. The",
        "licence texts found in the packages follow the list.",
        "",
        f"The programs also hold parts of the Rust standard library ({rustc}; MIT OR",
        "Apache-2.0, https://github.com/rust-lang/rust).",
        "",
    ]
    texts: dict[str, list[str]] = {}
    missing = []
    built = {p["name"] for p in pkgs}
    notices = tuple(n for n in notices if n.package is None or n.package in built)
    for p in pkgs:
        name = f"{p['name']} {p['version']}"
        source = p.get("repository") or (f"https://crates.io/crates/{p['name']}" if p.get("source") else None)
        found = license_texts(p)
        if not p.get("license") and not found:
            missing.append(name)
        note = "" if found else "; no licence file in the package"
        lines.append(f"- {name}: {p.get('license') or 'see its files'}" + (f" ({source}{note})" if source else note))
        for file, text in found:
            texts.setdefault(text, []).append(f"{name} ({file})")
    if notices:
        lines += ["", "They also hold code translated from these sources, which are not Rust packages:", ""]
    for n in notices:
        lines.append(f"- {n.name} ({n.what}): {n.licence} ({n.source})")
        text = n.file.read_text(encoding="utf-8").replace("\r\n", "\n").strip()
        texts.setdefault(text, []).append(f"{n.name} ({n.file.relative_to(REPO).as_posix()})")
    if tracy:
        lines += ["", "tracy-capture is built from C and C++ sources, not Rust packages: Tracy Profiler v0.14.1 and",
                  "the libraries below (tools/release/build_tracy_capture.py; the sources are at the addresses given):", ""]
        for n in tracy:
            lines.append(f"- {n.name} ({n.what}): {n.licence} ({n.source})")
            text = n.file.read_text(encoding="utf-8").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(f"{n.name} ({n.file.relative_to(REPO).as_posix()})")
    # The embedded script-host guest (crates/fnv-codemod) is built from the guest
    # workspace, not the two above; its bundle travels with the programs.
    lines += ["", "The release includes the embedded Luau guest (crates/fnv-codemod/assets/luau_host.wasm).", "Its notice bundle (index and every linked licence text) follows with the texts:", ""]
    for label, text in script_host_bundle():
        texts.setdefault(text, []).append(label)
    for text, users in texts.items():
        lines += ["", "=" * 78, "From: " + ", ".join(users), "=" * 78, "", text]
    return "\n".join(lines) + "\n", missing


def resolutions(nvforever_features: str) -> list[tuple[Path, tuple[tuple[str, ...], str]]]:
    """(workspace folder, (release packages, nvforever's features)) for each `cargo metadata`
    call. With no features, the same two calls as always; with features, the engine
    workspace is read twice: nvforever with them, nvf-viewer without."""
    if not nvforever_features.strip():
        return [(folder, (roots, "")) for folder, roots in WORKSPACES]
    out = []
    for folder, roots in WORKSPACES:
        if folder == REPO / "engine":
            out.append((folder, (("nvforever",), nvforever_features)))
            out.append((folder, (tuple(r for r in roots if r != "nvforever"), "")))
        else:
            out.append((folder, (roots, "")))
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--target", required=True, help="target triple the programs are built for")
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--nvforever-features", default="", help="Cargo features nvforever is built with (default: none)")
    ap.add_argument("--bundle-tracy", action="store_true", help="the archive also holds tracy-capture")
    args = ap.parse_args(argv)
    pkgs: dict[tuple[str, str], dict] = {}
    for folder, roots in resolutions(args.nvforever_features):
        for p in third_party(metadata(folder, args.target, roots[1]), roots[0]):
            pkgs.setdefault((p["name"], p["version"]), p)
    rustc = subprocess.run(["rustc", "--version"], check=True, capture_output=True, text=True).stdout.strip()
    text, missing = render([pkgs[k] for k in sorted(pkgs)], rustc, tracy=TRACY_NOTICES if args.bundle_tracy else ())
    args.out.write_text(text, encoding="utf-8", newline="\n")
    print(f"{args.out}: {len(pkgs)} packages")
    if missing:
        print("no licence named by: " + ", ".join(missing), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
