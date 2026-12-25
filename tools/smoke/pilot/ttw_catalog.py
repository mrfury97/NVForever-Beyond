"""TTW Quest Pilot catalog generator & ESM/schema validator.

Discovers and categorizes TTW walkthrough chains (`main`, `fo3-side`, `fo3-dlc`, `train`),
validates `fnv.script.actions/1` structure, plugin load orders, FormID plugin-index bounds,
and optionally cross-checks referenced Quest EditorIDs against installed TTW ESMs via `fnvtool`.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = Path(__file__).resolve().parents[3]
DEFAULT_CHAINS_DIR = REPO / "crates" / "fnv-game" / "walkthrough" / "ttw"
DEFAULT_TTW_DIRS = (DEFAULT_CHAINS_DIR, HERE)
DEFAULT_PLUGINS_FILE = HERE / "ttw-core.plugins.txt"
DEFAULT_CATALOG_JSON = HERE / "ttw_catalog.json"

CORE_TTW_PLUGINS = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
    "Fallout3.esm",
    "Anchorage.esm",
    "ThePitt.esm",
    "BrokenSteel.esm",
    "PointLookout.esm",
    "Zeta.esm",
    "TaleOfTwoWastelands.esm",
    "YUPTTW.esm",
]

SCOPES = ("all", "main", "fo3-side", "fo3-dlc", "train")
_WORD = re.compile(r"(?<![0-9A-Za-z])(0x)?([0-9A-Fa-f]{8})(?![0-9A-Za-z])")

VALID_ACTION_OPS = {
    "activate", "activate_read", "add_item", "add_item_read", "add_reputation",
    "add_spell", "advance_seconds", "call", "call_until", "choose", "close_menus",
    "consume", "damage_av", "dialogue_package", "disable", "dismiss_message_boxes",
    "enable", "end_talk", "evaluate_package", "fire", "get_av", "get_disabled",
    "get_global", "get_item_count", "get_menus", "get_quest", "get_ref",
    "get_reputation", "get_tag_skills", "get_var", "go_to_cell", "hit", "hold_menu",
    "is_current_package", "kill", "load_cell", "menu", "menu_gap", "move_player",
    "note", "package", "patrol_point", "perk_choice", "play_note", "player_activate",
    "player_sneak", "press_button", "query", "remove_all_items", "remove_item",
    "remove_reputation", "remove_spell", "restore_av", "sample_av",
    "sample_av_damage", "sample_items", "sample_jumps", "sample_ref_var",
    "sample_var", "save_load", "say_first", "say_info", "say_to_done", "set_av",
    "set_global", "set_local", "set_objective", "set_quest_var", "set_ref_var",
    "set_reputation", "set_reputation_read", "set_stage", "set_stage_read",
    "start_quest", "start_stopwatch", "stop_quest", "talk", "terminal",
    "trigger_enter", "use_item", "wait_av", "wait_frames", "wait_menu",
    "wait_quest", "wait_talk",
}


def is_ttw_chain(name: str) -> bool:
    """Return True if `name` is a Tale of Two Wastelands walkthrough chain."""
    return name.removesuffix(".actions.json").lower().startswith("ttw-")


def classify_chain(name: str) -> tuple[str, str] | None:
    """Return `(scope, primary_plugin)` for a TTW chain stem, or `None` for non-TTW chains."""
    if not is_ttw_chain(name):
        return None
    low = name.removesuffix(".actions.json").lower()
    if low.startswith("ttw-union-station") or low.startswith("ttw-train"):
        return "train", "TaleOfTwoWastelands.esm"
    if low.startswith("ttw-vault101") or low.startswith("ttw-mq"):
        return "main", "Fallout3.esm"
    if low.startswith("ttw-dlc01"):
        return "fo3-dlc", "ThePitt.esm"
    if low.startswith("ttw-dlc02") or low.startswith("ttw-anchorage"):
        return "fo3-dlc", "Anchorage.esm"
    if low.startswith("ttw-dlc03"):
        return "fo3-dlc", "BrokenSteel.esm"
    if low.startswith("ttw-dlc04"):
        return "fo3-dlc", "PointLookout.esm"
    if low.startswith("ttw-dlc05"):
        return "fo3-dlc", "Zeta.esm"
    if low.startswith("ttw-ms") or low.startswith("ttw-companion") or low.startswith("ttw-freeform") or low.startswith("ttw-hd"):
        return "fo3-side", "Fallout3.esm"
    return "fo3-side", "TaleOfTwoWastelands.esm"


def discover_ttw_chains(dirs: list[Path] | None = None) -> list[Path]:
    """Discover TTW chains across default TTW directories (or `dirs`), deduplicated cleanly."""
    sources = list(DEFAULT_TTW_DIRS) if dirs is None else list(dirs)
    discovered: list[Path] = []
    seen_paths: set[Path] = set()
    seen_names: set[str] = set()
    for d in sources:
        if not d.is_dir():
            continue
        for path in sorted(d.glob("*.actions.json")):
            stem = path.name.removesuffix(".actions.json")
            if not is_ttw_chain(stem):
                continue
            resolved = path.resolve()
            if resolved in seen_paths or stem in seen_names:
                continue
            seen_paths.add(resolved)
            seen_names.add(stem)
            discovered.append(path)
    return discovered


def resolve_plugins_order(plugins_file: Path | None = None) -> list[str]:
    """Read an explicit `--plugins-file` (failing if missing) or fall back to core TTW plugins."""
    if plugins_file is not None:
        if not plugins_file.is_file():
            raise FileNotFoundError(f"plugins file not found: {plugins_file}")
        return read_plugins_file(plugins_file)
    if DEFAULT_PLUGINS_FILE.is_file():
        return read_plugins_file(DEFAULT_PLUGINS_FILE)
    return list(CORE_TTW_PLUGINS)


def read_plugins_file(path: Path) -> list[str]:
    out = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or line.startswith(";"):
            continue
        if line.startswith("*"):
            line = line[1:].strip()
        if line:
            out.append(line)
    return out


def extract_formid_indices(obj: dict) -> set[int]:
    """Return all top-byte plugin indices referenced by 8-hex-digit FormIDs in `obj`."""
    indices: set[int] = set()
    raw = json.dumps(obj)
    for m in _WORD.finditer(raw):
        word = int(m.group(2), 16)
        indices.add(word >> 24)
    return indices


def _resolve_ttw_files(chains_dir: Path | list[Path] | None) -> list[Path]:
    """Resolve and filter TTW chain files consistently for catalog building and validation."""
    if chains_dir is None:
        return discover_ttw_chains()
    if isinstance(chains_dir, Path):
        return discover_ttw_chains([chains_dir])
    files: list[Path] = []
    seen_paths: set[Path] = set()
    seen_names: set[str] = set()
    for p in chains_dir:
        stem = p.name.removesuffix(".actions.json")
        if not is_ttw_chain(stem):
            continue
        resolved = p.resolve()
        if resolved in seen_paths or stem in seen_names:
            continue
        seen_paths.add(resolved)
        seen_names.add(stem)
        files.append(p)
    return files


def build_catalog(chains_dir: Path | list[Path] | None = None) -> dict:
    files = _resolve_ttw_files(chains_dir)
    stems = {p.name.removesuffix(".actions.json") for p in files}
    entries = []
    for path in files:
        stem = path.name.removesuffix(".actions.json")
        classified = classify_chain(stem)
        if classified is None:
            continue
        scope, plugin = classified
        obj = json.loads(path.read_text(encoding="utf-8"))
        quests: list[str] = []
        seen_q: set[str] = set()
        for g in obj.get("given", []):
            q = g.get("quest")
            if q and q not in seen_q:
                seen_q.add(q)
                quests.append(q)
        for a in obj.get("actions", []):
            q = a.get("quest")
            if q and q not in seen_q:
                seen_q.add(q)
                quests.append(q)
        cells = []
        for a in obj.get("actions", []):
            if a.get("op") == "go_to_cell" and a.get("cell") and a["cell"] not in cells:
                cells.append(a["cell"])
        finals = [a.get("label") for a in obj.get("actions", []) if str(a.get("label", "")).startswith("final")]
        variant = any(stem.startswith(other + "-") for other in stems if other != stem)
        entries.append({
            "name": stem,
            "file": path.name,
            "scope": scope,
            "plugin": plugin,
            "variant": variant,
            "is_fail": stem.startswith("fail-"),
            "save": obj.get("save"),
            "plugins_declared": len(obj.get("plugins") or []),
            "given_count": len(obj.get("given", [])),
            "actions_count": len(obj.get("actions", [])),
            "quests": quests,
            "cells": cells,
            "final_labels": finals,
            "formid_plugin_indices": sorted(extract_formid_indices(obj)),
        })

    by_scope = Counter(e["scope"] for e in entries)
    by_plugin = Counter(e["plugin"] for e in entries)
    return {
        "format": "nvf.ttw.quest_pilot_catalog/1",
        "total_chains": len(entries),
        "by_scope": dict(sorted(by_scope.items())),
        "by_plugin": dict(sorted(by_plugin.items())),
        "core_plugins": CORE_TTW_PLUGINS,
        "chains": entries,
    }


def validate_chain(
    path: Path,
    plugins_order: list[str],
    *,
    strict_formids: bool = True,
    known_qust_edids: set[str] | None = None,
) -> list[str]:
    """Validate one `.actions.json` chain; return list of error strings (empty = valid)."""
    errors: list[str] = []
    try:
        obj = json.loads(path.read_text(encoding="utf-8"))
    except Exception as exc:
        return [f"{path.name}: invalid JSON ({exc})"]
    if obj.get("format") != "fnv.script.actions/1":
        errors.append(f"{path.name}: unexpected format {obj.get('format')!r}")
    actions = obj.get("actions")
    if not isinstance(actions, list) or not actions:
        errors.append(f"{path.name}: missing or empty actions list")
        return errors
    for idx, act in enumerate(actions):
        op = act.get("op")
        if not op or op not in VALID_ACTION_OPS:
            errors.append(f"{path.name} action[{idx}]: unknown or missing op {op!r}")

    if strict_formids:
        low_order = [p.lower() for p in plugins_order]
        declared = obj.get("plugins") or ["FalloutNV.esm"]
        raw = json.dumps(obj)
        for m in _WORD.finditer(raw):
            word = int(m.group(2), 16)
            top = word >> 24
            if top == 0 or top == 0xFF:
                continue
            if top >= len(declared):
                errors.append(f"{path.name}: FormID 0x{word:08X} top byte 0x{top:02X} >= declared plugins ({len(declared)})")
                continue
            src_plugin = declared[top]
            if src_plugin.lower() not in low_order:
                errors.append(f"{path.name}: FormID 0x{word:08X} requires plugin {src_plugin} missing from active load order")

    if known_qust_edids is not None:
        for g in obj.get("given", []):
            q = g.get("quest")
            if q and not q.lower().startswith("0x") and q.lower() not in known_qust_edids:
                errors.append(f"{path.name}: given quest {q!r} not found in installed ESMs")
        for act in actions:
            q = act.get("quest")
            if q and not q.lower().startswith("0x") and q.lower() not in known_qust_edids:
                errors.append(f"{path.name}: action quest {q!r} not found in installed ESMs")

    return errors


def validate_catalog(
    chains_dir: Path | list[Path] | None,
    plugins_order: list[str],
    data_dir: Path | None = None,
    fnvtool: Path | None = None,
    check_esms: bool = False,
) -> list[str]:
    """Validate all chains cleanly; return list of error strings (empty = all valid)."""
    errors: list[str] = []
    files = _resolve_ttw_files(chains_dir)
    if not files:
        return [f"no TTW .actions.json files found in {chains_dir}"]

    if data_dir is not None:
        if not data_dir.is_dir():
            errors.append(f"data directory does not exist: {data_dir}")
        else:
            present = {p.name.lower() for p in data_dir.iterdir() if p.is_file()}
            for p in plugins_order:
                if p.lower() not in present:
                    errors.append(f"plugin missing from data directory {data_dir}: {p}")

    known_qust_edids: set[str] | None = None
    if check_esms:
        if fnvtool is None or not fnvtool.is_file() or data_dir is None or not data_dir.is_dir():
            errors.append("--check-esms requires valid --data and --fnvtool")
        else:
            known_qust_edids = set()
            for esm in plugins_order:
                esm_path = data_dir / esm
                if not esm_path.is_file():
                    continue
                res = subprocess.run([str(fnvtool), "esm", "inventory", str(esm_path)], capture_output=True, text=True)
                if res.returncode != 0:
                    errors.append(f"fnvtool esm inventory failed on {esm}: {res.stderr.strip()[:200]}")
                    continue
                inv = json.loads(res.stdout)
                for rec in inv.get("records", []):
                    if rec.get("type") == "QUST" and rec.get("edid"):
                        known_qust_edids.add(rec["edid"].lower())

    for path in files:
        errors.extend(validate_chain(path, plugins_order, strict_formids=True, known_qust_edids=known_qust_edids))

    return errors


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--chains-dir", type=Path, default=None)
    ap.add_argument("--plugins-file", type=Path, default=None)
    ap.add_argument("--data", type=Path)
    ap.add_argument("--fnvtool", type=Path)
    ap.add_argument("--write-catalog", type=Path, nargs="?", const=DEFAULT_CATALOG_JSON)
    ap.add_argument("--validate", action="store_true")
    ap.add_argument("--check-esms", action="store_true")
    ap.add_argument("--summary", action="store_true")
    ap.add_argument("--scope", choices=SCOPES, default="all")
    args = ap.parse_args(argv)

    try:
        order = resolve_plugins_order(args.plugins_file)
    except FileNotFoundError as exc:
        print(f"ttw_catalog: {exc}", file=sys.stderr)
        return 2

    target: Path | list[Path] = args.chains_dir if args.chains_dir is not None else discover_ttw_chains()
    catalog = build_catalog(target)
    if args.write_catalog:
        args.write_catalog.write_text(json.dumps(catalog, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote {args.write_catalog} ({catalog['total_chains']} chains)")

    if args.summary or not (args.validate or args.write_catalog):
        print(f"Total TTW chains: {catalog['total_chains']}")
        print("By scope:", catalog["by_scope"])
        print("By plugin:", catalog["by_plugin"])
        if args.scope != "all":
            matched = [c["name"] for c in catalog["chains"] if c["scope"] == args.scope]
            print(f"Scope '{args.scope}' ({len(matched)}):", ", ".join(matched))

    if args.validate:
        errs = validate_catalog(target, order, args.data, args.fnvtool, args.check_esms)
        if errs:
            print(f"Validation FAILED ({len(errs)} error(s)):", file=sys.stderr)
            for e in errs:
                print(f"  - {e}", file=sys.stderr)
            return 1
        print(f"Validation PASSED: {catalog['total_chains']} chains, 0 schema/load-order/FormID errors")

    return 0


if __name__ == "__main__":
    sys.exit(main())
