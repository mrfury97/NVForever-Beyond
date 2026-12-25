#!/usr/bin/env python3
"""Build (optionally), validate and publish a deterministic Code Mods release directory."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib
import zipfile
import zlib

MAX_DOWNLOAD = 32 * 1024 * 1024
MAX_COMPONENT = 32 * 1024 * 1024
MAX_EXPANDED = 64 * 1024 * 1024
MAX_METADATA = 1024 * 1024
MAX_MANIFEST = 64 * 1024
MAX_FILES = 1024
# The game's script package rules (fnv_codemod::MAX_SCRIPT_*).
MAX_SCRIPT_FILES = 32
MAX_SCRIPT_BYTES = 128 * 1024
MAX_TOTAL_SCRIPT_BYTES = 512 * 1024
# What the game takes; schemas/codemod/codemods-index.schema.json in NVForever lists the same.
APIS = ("0.1", "0.2", "0.3", "0.3.1", "0.4")
MOTION_PERMISSIONS = {"anim.pose", "anim.movement", "physics.rig", "debug.draw", "anim.assets"}
SCRIPT_APIS = ("0.1", "0.2", "0.3", "0.3.1", "0.4")
ASSET_CLUTTER = {"thumbs.db", "ehthumbs.db", "desktop.ini"}
ASSET_WORKING_SUFFIXES = (".blend", ".blend1", ".psd", ".bak")
PERMISSIONS = {
    "game.read", "game.write", "events", "script.functions", "hooks", "save",
    "config", "ui", "visual.bones", "visual.nif-data", "visual.world",
    "weather.write", "vfx.draw", "audio.play", "physics.write", "input.bind", "anim.play",
    "ui.overlay", "combat.write", "content.define", "ai.control", "dialogue.write",
    "vehicles.control", "net.sync", "world.build", "render.rtt", "render.material", "interop.export",
    "interop.call", "anim.rig", "ui.menus", "world.sim", "render.shader", "assets.preload",
    "audio.control", "anim.pose", "anim.movement", "physics.rig", "debug.draw", "anim.assets",
    "audio.radio", "combat.vats", "camera.cinematic", "world.destruct",
    "vfx.procedural", "net.localhost", "net.http", "dialogue.scene",
}
ID = re.compile(r"[a-z0-9-]{3,40}")
TOKEN = re.compile(r"[A-Za-z0-9._-]+")
NUMBER = r"(?:0|[1-9][0-9]*)"
BUILDS = r"[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*"
PRERELEASE = rf"(?:{NUMBER}|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)"
VERSION = re.compile(
    rf"({NUMBER})\.({NUMBER})\.({NUMBER})(?:-({PRERELEASE}(?:\.{PRERELEASE})*))?(?:\+{BUILDS})?"
)
COMPARATOR = re.compile(
    rf" *(?:>=|<=|>|<|=|~|\^)? *(?:{NUMBER}(?:\.{NUMBER})?(?:\.{NUMBER})?"
    rf"|{NUMBER}\.[*xX](?:\.[*xX])?|{NUMBER}\.{NUMBER}\.[*xX]|[*xX])"
    rf"(?:-{PRERELEASE}(?:\.{PRERELEASE})*)?(?:\+{BUILDS})? *"
)
TIME = "%Y-%m-%dT%H:%M:%SZ"
MANIFEST_FIELDS = {
    "id", "name", "version", "api", "component", "runtime", "scripts", "description",
    "authors", "license", "permissions", "script-permissions", "function-prefix", "limits", "load", "dependencies",
}
RELEASE_FIELDS = (MANIFEST_FIELDS - {"id", "load", "runtime", "dependencies", "scripts", "script-permissions"}) | {
    "requires", "after", "plugins", "tier", "tag", "download_url", "sha256", "size_bytes", "changelog",
}
SCRIPT_RELEASE_FIELDS = (RELEASE_FIELDS - {"component"}) | {"runtime", "scripts", "script-permissions"}


def expect(condition, message):
    if not condition:
        raise ValueError(message)


def token(value, size):
    return (
        isinstance(value, str) and 0 < len(value) <= size
        and value not in {".", ".."} and TOKEN.fullmatch(value)
    )


def repo_name(repo):
    parts = repo.split("/")
    return len(parts) == 2 and token(parts[0], 39) and token(parts[1], 100) and not parts[1].lower().endswith(".git")


def nonempty(value):
    return isinstance(value, str) and bool(value.strip())


def matches(pattern, value):
    return isinstance(value, str) and bool(pattern.fullmatch(value))


def id_valid(value):
    return matches(ID, value)


def strings(value, check):
    return isinstance(value, list) and all(check(item) for item in value)


def safe_leaf(value):
    if not isinstance(value, str):
        return False
    device = value.split(".", 1)[0].rstrip(" ").upper()
    return (
        0 < len(value.encode("utf-8")) <= 150 and value not in {".", ".."}
        and not value.endswith((".", " "))
        and not any(c in '/\\:<>"|?*' or ord(c) < 32 or 127 <= ord(c) <= 159 for c in value)
        and device not in {"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"}
        and not re.fullmatch(r"(?:LPT|COM)[0-9¹²³]", device)
    )


def safe_relative(value):
    return isinstance(value, str) and len(value.encode("utf-8")) <= 220 and all(map(safe_leaf, value.split("/")))


def safe_script_path(value):
    # The game's rule (fnv_codemod::Manifest::parse): a relative .lua/.luau path with forward
    # slashes, no ./../target/.git segments and no trailing space or dot in any segment.
    if not isinstance(value, str) or len(value.encode("utf-8")) > 220:
        return False
    stem, _, extension = value.rsplit("/", 1)[-1].rpartition(".")
    if ":" in value or "\\" in value or not stem or extension.lower() not in ("lua", "luau"):
        return False
    for part in value.split("/"):
        if (
            not part or part in {".", ".."}
            or part.lower() in {"target", ".git"}
            or part.endswith((" ", "."))
            or any(c in '<>"|?*' or ord(c) < 32 or 127 <= ord(c) <= 159 for c in part)
        ):
            return False
    return True


def asset_excluded(name, is_dir):
    if name.startswith(".") or name.lower() in ASSET_CLUTTER:
        return True
    return not is_dir and name.lower().endswith(ASSET_WORKING_SUFFIXES)


def precedence(value):
    match = VERSION.fullmatch(value) if isinstance(value, str) else None
    if not match:
        return None
    core = tuple(int(n) for n in match.groups()[:3])
    if any(n > 2**64 - 1 for n in core):
        return None
    pre = match[4]
    identifiers = tuple(
        (0, int(part)) if part.isdigit() else (1, part) for part in (pre or "").split(".")
    )
    return core, pre is None, identifiers


def version_requirement(value):
    if not isinstance(value, str):
        return False
    parts = value.split(",")
    if len(parts) > 32:
        return False
    for part in parts:
        if not COMPARATOR.fullmatch(part):
            return False
        number = part.lstrip(" <>=^~").rstrip(" ")
        core = re.split(r"[-+]", number, maxsplit=1)[0].split(".")
        wildcard = any(p in {"*", "x", "X"} for p in core)
        if wildcard and (len(number) != len(".".join(core)) or
                         (len(core) == 1 and (len(parts) > 1 or part.strip() != number))):
            return False
        if len(number) != len(".".join(core)) and len(core) != 3:
            return False
        if any(p.isdigit() and (len(p) > 20 or int(p) > 2**64 - 1) for p in core):
            return False
    return True


def component_name(value):
    # M1 accepts redundant separators and internal dot segments. ZIP members use
    # the corresponding canonical name, with the same portable-path rules as the launcher.
    if not isinstance(value, str) or len(value.encode("utf-8")) > 220 or value.startswith(("/", "./")):
        return None
    if not value.lower().endswith(".wasm"):
        return None
    member = "/".join(part for part in value.split("/") if part not in ("", "."))
    if not member.rsplit("/", 1)[-1][:-5] or not safe_relative(member):
        return None
    return member


def plugin(value):
    return safe_leaf(value) and value.lower().endswith((".esp", ".esm"))


def validate_info(info):
    expect(all(nonempty(info.get(k)) for k in ("name", "description", "license")), "Missing name, description or license")
    expect(precedence(info.get("version")) is not None, "Invalid SemVer version")
    expect(info.get("api") in APIS, f"API must be one of {', '.join(APIS)}")
    expect(matches(re.compile(r"[a-zA-Z_][a-zA-Z0-9_]*"), info.get("function-prefix")), "Invalid function-prefix")
    expect(strings(info.get("authors"), nonempty) and info["authors"], "Invalid authors")
    expect(strings(info.get("permissions"), lambda p: isinstance(p, str) and p in PERMISSIONS), "Invalid permission token")
    runtime = info.get("runtime", "wasm")
    if runtime == "js":
        raise ValueError('Script code mods are Luau-only; runtime = "js" is unsupported')
    expect(runtime in ("wasm", "luau", "script-host"), "Invalid runtime")
    if runtime == "wasm":
        expect(component_name(info.get("component")) is not None, "Invalid component path")
        expect(not info.get("scripts"), 'scripts require runtime = "script-host" or "luau"')
        expect(not info.get("script-permissions"), 'script-permissions require runtime = "script-host" or "luau"')
    else:
        expect(MOTION_PERMISSIONS.isdisjoint(info["permissions"]), "Motion-tier permissions require Wasm")
        expect(info["api"] in SCRIPT_APIS, f"Script mods need an API of {', '.join(SCRIPT_APIS)}")
        expect(not info.get("component"), "Script runtimes use a bundled script host component")
        scripts = info.get("scripts")
        expect(
            isinstance(scripts, list) and 1 <= len(scripts) <= MAX_SCRIPT_FILES,
            f"scripts must list 1 to {MAX_SCRIPT_FILES} script files",
        )
        seen = set()
        for script in scripts:
            expect(safe_script_path(script), f"Invalid script path: {script}")
            expect(script.lower() not in seen, f"Duplicate script: {script}")
            seen.add(script.lower())
        script_permissions = info.get("script-permissions", [])
        expect(
            strings(script_permissions, lambda p: isinstance(p, str) and p in PERMISSIONS),
            "Invalid script-permission token",
        )
        expect(
            set(script_permissions) <= set(info["permissions"]),
            "script-permissions must be a subset of permissions",
        )
    limits = info.get("limits")
    expect(
        isinstance(limits, dict) and set(limits) - {"motion-workers"} == {"memory-mb"}
        and type(limits["memory-mb"]) is int and 0 <= limits["memory-mb"] < 2**32
        and type(limits.get("motion-workers", 1)) is int and 0 <= limits.get("motion-workers", 1) < 256,
        "Invalid limits",
    )
    expect(strings(info.get("after"), id_valid), "Invalid after list")
    expect(strings(info.get("plugins"), plugin), "Invalid plugins list")
    requires = info.get("requires")
    expect(isinstance(requires, list) and all(
        isinstance(item, dict) and set(item) == {"id", "version"}
        and id_valid(item["id"]) and version_requirement(item["version"]) for item in requires
    ), "Invalid requires list")


def manifest(folder):
    path = folder / "codemod.toml"
    expect(path.stat().st_size <= MAX_MANIFEST, f"Manifest exceeds size limit: {path}")
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    expect(data.keys() <= MANIFEST_FIELDS, f"Unknown codemod.toml key in {path}")
    mod_id = data.get("id")
    expect(
        id_valid(mod_id) and safe_leaf(mod_id) and mod_id not in {"enabled", "visualbudgetms"},
        "Invalid or reserved mod ID",
    )
    expect(folder.name == mod_id, f"Folder {folder.name} must match its manifest ID {mod_id}")
    load = data.pop("load", {})
    expect(isinstance(load, dict) and load.keys() <= {"after", "requires", "plugins"}, "Invalid load table")
    for key in ("after", "requires", "plugins"):
        data[key] = load.get(key, [])
    runtime = data.pop("runtime", "wasm")
    if runtime == "js":
        raise ValueError('Script code mods are Luau-only; runtime = "js" is unsupported')
    expect(runtime in ("wasm", "luau", "script-host"), "Invalid runtime")
    if runtime != "wasm":
        data["runtime"] = runtime
    data.setdefault("scripts", [])
    data.setdefault("script-permissions", [])
    # The game needs [dependencies] that aren't optional, so the catalog lists them as required.
    dependencies = data.pop("dependencies", {})
    expect(isinstance(dependencies, dict), "Invalid dependencies table")
    for dependency, spec in sorted(dependencies.items()):
        spec = {"version": spec} if isinstance(spec, str) else spec
        expect(
            id_valid(dependency) and dependency != mod_id and isinstance(spec, dict)
            and {"version"} <= spec.keys() <= {"version", "optional"}
            and version_requirement(spec["version"]) and type(spec.get("optional", False)) is bool,
            f"Invalid dependency {dependency}",
        )
        if not spec.get("optional", False):
            data["requires"] = [*data["requires"], {"id": dependency, "version": spec["version"]}]
    limits = data.get("limits", {})
    expect(isinstance(limits, dict) and limits.keys() <= {"memory-mb", "motion-workers"}, "Invalid limits table")
    data["limits"] = {"memory-mb": 32, **limits}
    data.setdefault("permissions", [])
    validate_info(data)
    # The game clamps out-of-range limits, so earlier releases keep theirs; new ones must fit.
    expect(
        1 <= data["limits"]["memory-mb"] <= 256 and 1 <= data["limits"].get("motion-workers", 1) <= 4,
        "Invalid limits: memory-mb is 1 to 256 and motion-workers 1 to 4",
    )
    data["permissions"] = sorted(set(data["permissions"]))
    if runtime == "wasm":
        data.pop("scripts", None)
        data.pop("script-permissions", None)
    else:
        data["runtime"] = runtime
        if data.get("script-permissions"):
            data["script-permissions"] = sorted(set(data["script-permissions"]))
        else:
            data.pop("script-permissions", None)
    return data


def validate_release(release, repo):
    expect(isinstance(release, dict), "Invalid catalog release fields")
    if "scripts" in release or release.get("runtime") not in (None, "wasm"):
        expect(
            release.keys() == SCRIPT_RELEASE_FIELDS
            or release.keys() == SCRIPT_RELEASE_FIELDS - {"script-permissions"},
            "Invalid catalog release fields",
        )
    else:
        expect(release.keys() == RELEASE_FIELDS, "Invalid catalog release fields")
    validate_info(release)
    expect(release["tier"] in ("visual", "gameplay"), "Invalid tier")
    expect(token(release["tag"], 128), "Invalid tag")
    expect(matches(re.compile("[a-f0-9]{64}"), release["sha256"]), "Invalid SHA-256")
    expect(type(release["size_bytes"]) is int and 0 < release["size_bytes"] <= MAX_DOWNLOAD, "Invalid asset size")
    expect(isinstance(release["changelog"], str), "Invalid changelog")
    url = release["download_url"]
    name = url.rsplit("/", 1)[-1] if isinstance(url, str) else ""
    expect(
        token(name, 180) and name.endswith(".zip")
        and url == f"https://github.com/{repo}/releases/download/{release['tag']}/{name}",
        "Asset must be a tagged HTTPS GitHub release ZIP from this repository",
    )
    return release["tag"], name


def validate_catalog(catalog, repo):
    expect(isinstance(catalog, dict) and catalog.keys() == {
        "schema_version", "source_id", "name", "repo", "homepage", "generated_at", "mods",
    }, "Invalid catalog fields")
    expect(type(catalog["schema_version"]) is int and catalog["schema_version"] == 1, "Invalid schema_version")
    expect(catalog["repo"] == repo, "Catalog repository mismatch")
    expect(id_valid(catalog["source_id"]) and nonempty(catalog["name"]), "Invalid source identity")
    expect(matches(re.compile(r"https://[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*(?::[0-9]+)?(?:[/?][^\s\\#]*)?"), catalog["homepage"]), "Invalid source homepage")
    stamp = catalog["generated_at"]
    expect(matches(re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z"), stamp), "Invalid generated_at")
    datetime.strptime(stamp, TIME)
    expect(isinstance(catalog["mods"], list), "Invalid mod list")
    ids, assets = set(), set()
    for entry in catalog["mods"]:
        expect(isinstance(entry, dict) and id_valid(entry.get("id")), "Invalid mod ID")
        expect(entry["id"] not in ids, f"Duplicate mod ID {entry['id']}")
        ids.add(entry["id"])
        current = {key: value for key, value in entry.items() if key not in {"id", "previous_versions"}}
        history = entry.get("previous_versions", [])
        expect(isinstance(history, list), "Invalid version history")
        versions = set()
        for release in [current, *history]:
            asset = validate_release(release, repo)
            expect(asset not in assets and release["version"] not in versions, "Duplicate release")
            assets.add(asset)
            versions.add(release["version"])
            expect(precedence(release["version"]) <= precedence(current["version"]), "Version history is newer than current release")


def source_settings(path, repo):
    settings = tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    expect(settings.keys() <= {"source_id", "name", "homepage"}, "Unknown source.toml field")
    derived = re.sub(r"[^a-z0-9-]+", "-", repo.lower())[:40].strip("-")
    return {
        "source_id": settings.get("source_id", derived if len(derived) >= 3 else "src-" + derived),
        "name": settings.get("name", repo),
        "homepage": settings.get("homepage", "https://github.com/" + repo),
    }


def release_notes(folder, info):
    path = folder / "release.toml"
    notes = tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    expect(notes.keys() <= {"tier", "changelog"}, f"Unknown release.toml field in {folder}")
    visual = any(p.startswith("visual.") for p in info["permissions"])
    gameplay = any(p not in {"config", "ui"} and not p.startswith("visual.") for p in info["permissions"])
    return {
        "tier": notes.get("tier", "visual" if visual and not gameplay else "gameplay"),
        "changelog": notes.get("changelog", ""),
    }


def build_wasm(folder, target):
    cargo_file = (folder / "Cargo.toml").resolve()
    result = subprocess.run(
        ["cargo", "build", "--manifest-path", str(cargo_file), "--target-dir", str(target),
         "--locked", "--target", "wasm32-wasip2", "--release", "--message-format=json-render-diagnostics"],
        check=True, text=True, encoding="utf-8", stdout=subprocess.PIPE,
    )
    outputs = [
        Path(file)
        for line in result.stdout.splitlines()
        if (item := json.loads(line)).get("reason") == "compiler-artifact"
        and Path(item["manifest_path"]).resolve() == cargo_file
        and "cdylib" in item["target"]["crate_types"]
        for file in item["filenames"] if file.endswith(".wasm")
    ]
    expect(len(outputs) == 1, f"{folder} must produce one cdylib Wasm component")
    return outputs[0]


def linked(folder, name):
    # Whether any part of the path below the mod folder is a symlink or a Windows junction.
    path = folder
    for part in name.split("/"):
        path /= part
        if path.is_symlink() or getattr(path, "is_junction", lambda: False)():
            return True
    return False


def package(folder, info, component, output, fnvtool):
    files = {"codemod.toml": folder / "codemod.toml"}
    if info.get("runtime", "wasm") == "wasm":
        expect(component.is_file() and not component.is_symlink(), f"Missing Wasm component: {component}")
        # A --build component comes from Cargo's target folder, not from inside the mod.
        expect(
            component != folder / info["component"] or not linked(folder, component_name(info["component"])),
            f"Symbolic link in package: {component}",
        )
        expect(component.stat().st_size <= MAX_COMPONENT, f"Wasm component exceeds {MAX_COMPONENT} bytes")
        files[component_name(info["component"])] = component
    else:
        total = 0
        for name in info["scripts"]:
            source = folder / name
            expect(not linked(folder, name), f"Symbolic link in package: {name}")
            expect(source.is_file(), f"Missing script file: {name}")
            size = source.stat().st_size
            expect(size <= MAX_SCRIPT_BYTES, f"Script file {name} exceeds {MAX_SCRIPT_BYTES} bytes")
            total += size
            expect(total <= MAX_TOTAL_SCRIPT_BYTES, f"Script files exceed {MAX_TOTAL_SCRIPT_BYTES} bytes in total")
            try:
                source.read_bytes().decode("utf-8")
            except UnicodeDecodeError:
                raise ValueError(f"Script file {name} is not valid UTF-8") from None
            expect(name not in files, f"Duplicate package path: {name}")
            files[name] = source
    for name in ("config.toml", "README.md", "LICENSE", "LICENSE.md"):
        if (folder / name).exists():
            expect(name not in files, f"Duplicate package path: {name}")
            files[name] = folder / name
    ui = folder / "ui"
    if ui.exists():
        expect(ui.is_dir() and not ui.is_symlink(), "ui must be a regular directory")
        for path in ui.rglob("*"):
            expect(not path.is_symlink(), f"Symbolic link in package: {path}")
            if not path.is_dir():
                name = path.relative_to(folder).as_posix()
                # A listed script under ui/ is already in; it is packaged once.
                expect(files.get(name, path) == path, f"Duplicate package path: {name}")
                files[name] = path
    assets = folder / "assets"
    if assets.exists():
        expect(assets.is_dir() and not assets.is_symlink(), "assets must be a regular directory")
        skipped = []
        for path in sorted(assets.rglob("*")):
            parts = path.relative_to(folder).parts[1:]
            if any(asset_excluded(part, True) for part in parts[:-1]):
                continue
            if asset_excluded(parts[-1], path.is_dir()):
                skipped.append(path.relative_to(folder).as_posix())
                continue
            expect(not path.is_symlink(), f"Symbolic link in package: {path}")
            if not path.is_dir():
                name = path.relative_to(folder).as_posix()
                expect(files.get(name, path) == path, f"Duplicate package path: {name}")
                files[name] = path
        if skipped:
            print(f"Skipped assets: {', '.join(skipped)}", file=sys.stderr)

    sizes = {name: source.stat().st_size for name, source in files.items()}

    def largest():
        ranked = sorted(sizes.items(), key=lambda item: (-item[1], item[0]))[:10]
        return ", ".join(f"{name} ({size} bytes)" for name, size in ranked)

    expect(
        sum(sizes.values()) <= MAX_EXPANDED,
        f"Archive exceeds its expanded size limit ({MAX_EXPANDED} bytes); largest files: {largest()}",
    )
    counted = set()
    for name in files:
        parts = name.split("/")
        for i in range(1, len(parts) + 1):
            counted.add("/".join(parts[:i]).lower())
    expect(
        len(counted) <= MAX_FILES,
        f"Archive has too many paths (limit {MAX_FILES}); largest files: {largest()}",
    )

    total = 0
    names = {}
    with tempfile.TemporaryDirectory() as directory:
        staged = Path(directory)
        for name, source in sorted(files.items()):
            expect(safe_relative(name) and name.split("/")[0].lower() not in (".nvforever-source.json", ".nvforever-source.sha256"), f"Unsafe archive path: {name}")
            expect(source.is_file() and not source.is_symlink(), f"Non-file in package: {source}")
            parts = name.split("/")
            for i in range(1, len(parts) + 1):
                path = "/".join(parts[:i])
                key = path.lower()
                value = (path, i == len(parts))
                expect(key not in names or names[key] == value, f"Archive path collision: {path}")
                names[key] = value
            expect(len(names) <= MAX_FILES, "Archive has too many paths")
            total += source.stat().st_size
            expect(total <= MAX_EXPANDED, "Archive exceeds its expanded size limit")
            dest = staged / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
        if fnvtool is not None:
            # --game-files refuses a package that holds any of the game's own files.
            subprocess.run([str(fnvtool), "codemod", "check", str(staged), "--game-files"], check=True)
        with zipfile.ZipFile(output, "x") as archive:
            for name in sorted(files):
                entry = zipfile.ZipInfo(name)
                entry.create_system = 3
                entry.external_attr = (stat.S_IFREG | 0o644) << 16
                archive.writestr(entry, (staged / name).read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    size = output.stat().st_size
    expect(size <= MAX_DOWNLOAD, f"ZIP exceeds the 32 MiB download limit; largest files: {largest()}")
    with output.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return size, digest


def history_for(old, current):
    if old is None:
        return []
    versions = [dict(old), *old.get("previous_versions", [])]
    versions[0].pop("id")
    versions[0].pop("previous_versions", None)
    if versions[0]["version"] == current["version"]:
        expect(versions[0]["sha256"] == current["sha256"], "Package changed without a version bump")
        return versions[1:]
    return versions


def load_previous(path, repo):
    if path is None:
        return {}
    expect(path.stat().st_size <= MAX_METADATA, "Previous catalog exceeds its size limit")
    old = json.loads(path.read_text(encoding="utf-8"))
    # GitHub repository names are case-insensitive; preserve historical download URLs.
    expect(isinstance(old, dict) and isinstance(old.get("repo"), str)
           and old["repo"].lower() == repo.lower(), "Previous catalog repository mismatch")
    validate_catalog(old, old["repo"])
    if old["repo"] != repo:
        for entry in old["mods"]:
            for release in [entry, *entry.get("previous_versions", [])]:
                release["download_url"] = release["download_url"].replace(
                    f"https://github.com/{old['repo']}/", f"https://github.com/{repo}/", 1
                )
    return {entry["id"]: entry for entry in old["mods"]}


def generate(root, output, repo, tag, timestamp, *, build=False, fnvtool=None, previous=None):
    expect(repo_name(repo), "Expected a GitHub owner/repo")
    expect(token(tag, 128), "Tag must use ASCII letters, digits, dots, underscores or hyphens")
    directories = sorted(p for p in (root / "mods").iterdir() if p.is_dir() and not p.name.startswith("."))
    expect(directories, "Add at least one mod under mods/<id>")
    mods = []
    checksums = []
    earlier = load_previous(previous, repo)
    expect(not output.exists(), f"Choose a new output directory: {output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        staged = Path(tmp) / "release"
        staged.mkdir()
        for folder in directories:
            expect(not folder.is_symlink(), f"Mod directories must be regular directories: {folder}")
            info = manifest(folder)
            id_ = info.pop("id")
            notes = release_notes(folder, info)
            key = f"{id_}-{info['version'].replace('+', '_')}.zip"
            expect(token(key, 180), f"Release asset name is too long for {id_}")
            if info.get("runtime", "wasm") == "wasm":
                component = build_wasm(folder, Path(tmp) / "target") if build else folder / info["component"]
            else:
                component = None
            size, digest = package(folder, info, component, staged / key, fnvtool)
            current = {
                **info, **notes, "tag": tag, "size_bytes": size, "sha256": digest,
                "download_url": f"https://github.com/{repo}/releases/download/{tag}/{key}",
            }
            entry = {"id": id_, **current}
            if history := history_for(earlier.get(id_), current):
                entry["previous_versions"] = history
            mods.append(entry)
            checksums.append(f"{digest}  {key}\n")

        generated_at = datetime.fromtimestamp(timestamp, timezone.utc).strftime(TIME)
        catalog = {
            "schema_version": 1, **source_settings(root / "source.toml", repo),
            "repo": repo, "generated_at": generated_at, "mods": mods,
        }
        validate_catalog(catalog, repo)
        index = json.dumps(catalog, sort_keys=True, ensure_ascii=False, indent=2) + "\n"
        expect(len(index.encode("utf-8")) <= MAX_METADATA, "Index exceeds its size limit")
        (staged / "codemods-index.json").write_text(index, encoding="utf-8", newline="\n")
        (staged / "SHA256SUMS.txt").write_text("".join(checksums), encoding="ascii", newline="\n")
        staged.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path("."))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--timestamp", type=int, required=True, help="UTC Unix timestamp of the tagged commit")
    parser.add_argument("--build", action="store_true", help="Build each Cargo component before packaging")
    parser.add_argument("--fnvtool", type=Path, help="Check each staged package with this M1-compatible executable")
    parser.add_argument("--previous", type=Path, help="Copy version history from this repository's previous index")
    args = parser.parse_args()
    if args.build and args.fnvtool is None:
        parser.error("--build requires --fnvtool")
    try:
        generate(args.root.resolve(), args.output.resolve(), args.repo, args.tag, args.timestamp,
                 build=args.build, fnvtool=args.fnvtool, previous=args.previous)
    except (OSError, ValueError, OverflowError, subprocess.CalledProcessError, zlib.error) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
