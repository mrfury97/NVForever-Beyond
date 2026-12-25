"""A fixture's own plugin, built from text (#7901).

The repository holds no `.esp` (`.gitignore`, the game-data guard in CI), so a smoke
fixture that needs a mod's plugin keeps `<name>.esp.toml`, and `runner.fresh_home` builds
`<name>.esp` beside it in the run's own copy of the fixture. Only what those fixtures need
is written, with nothing of the game in it.

    masters = ["Other.esp"]   # optional, in load order; a script names a master's forms
    [[form]]
    type = "FLST"             # GLOB (value), FLST, MISC (name), SCPT (source), QUST (script)
    id = 0x801                # the plugin's own forms, from 0x800, without the load index
    edid = "MCMMods"

A SCPT's `source` is its text; `quest = true` makes it a quest script, otherwise it is an
object script (a function script). Its compiled bytes call an opcode no function has, as
bytes compiled with the script extender loaded may, so NVForever compiles the source
(fnv_game::source_compile). A QUST is start-game-enabled and runs its script every frame.
The byte layout is crates/fnv-esm's (docs/spec-notes/esm.md), the same the Rust tests write
(engine/nvf-play/src/pause/mods_page_smoke_fixture.rs builds the same text into the same
bytes: `fingerprint`)."""
from __future__ import annotations

import re
import struct
import tomllib
from pathlib import Path

SUFFIX = ".esp.toml"
KEYS = {"GLOB": {"value"}, "FLST": set(), "MISC": {"name"}, "SCPT": {"source", "quest"}, "QUST": {"script"}}
VERSION = 15  # the form version word of a record's header
_VAR = re.compile(r"^\s*(short|int|long|float|ref|reference)\s+(\w+)\s*$", re.IGNORECASE)


class PluginError(ValueError):
    """A plugin text that cannot be built."""


def _sub(sig: str, data: bytes) -> bytes:
    if len(data) > 0xFFFF:
        raise PluginError(f"{sig}: {len(data)} bytes do not fit a subrecord")
    return sig.encode("ascii") + struct.pack("<H", len(data)) + data


def _record(sig: str, form_id: int, body: bytes) -> bytes:
    return sig.encode("ascii") + struct.pack("<IIIIHH", len(body), 0, form_id, 0, VERSION, 0) + body


def _z(text: str) -> bytes:
    return text.encode("cp1252") + b"\0"


def _script(f: dict) -> bytes:
    source = f["source"].strip() + "\n"
    # Begin GameMode, the unknown statement, End.
    unknown, end = struct.pack("<HHH", 0x7FFF, 2, 0), struct.pack("<HH", 0x11, 0)
    begin = struct.pack("<HHHI", 0x10, 6, 0, len(unknown) + len(end))
    code = struct.pack("<HH", 0x1D, 0) + begin + unknown + end
    names = [(m[1].lower(), m[2]) for m in map(_VAR.match, source.splitlines()) if m]
    out = _sub("SCHR", struct.pack("<IIIIHH", 0, 0, len(code), len(names), int(f.get("quest", False)), 1)) + _sub("SCDA", code)
    for i, (kind, name) in enumerate(names, 1):
        out += _sub("SLSD", struct.pack("<I12xB7x", i, kind in ("short", "int", "long"))) + _sub("SCVR", _z(name))
    return out + _sub("SCTX", source.encode("cp1252"))


def _form(f: dict, own: int) -> bytes:
    kind = f.get("type")
    if kind not in KEYS:
        raise PluginError(f"{f.get('edid')}: type {kind!r} is not one of {sorted(KEYS)}")
    given, need = set(f) - {"type", "id", "edid", "quest"}, KEYS[kind] - {"quest"}
    if given != need or ("quest" in f and kind != "SCPT") or not f.get("edid") or not 0x800 <= f.get("id", 0) <= 0xFFFFFF:
        raise PluginError(f"{f.get('edid')}: a {kind} holds type, id (from 0x800), edid{''.join(', ' + k for k in sorted(need))}")
    body = _sub("EDID", _z(f["edid"]))
    if kind == "GLOB":
        body += _sub("FNAM", b"f") + _sub("FLTV", struct.pack("<f", f["value"]))
    elif kind == "MISC":
        body += _sub("FULL", _z(f["name"]))
    elif kind == "SCPT":
        body += _script(f)
    elif kind == "QUST":
        body += _sub("SCRI", struct.pack("<I", own | f["script"])) + _sub("DATA", struct.pack("<If", 1, 0.01))
    return _record(kind, own | f["id"], body)


def build(text: str) -> bytes:
    """The plugin's bytes from its text: one group a type, in the order the types come."""
    data = tomllib.loads(text)
    forms = data.get("form", [])
    masters = data.get("masters", [])
    if set(data) - {"masters"} != {"form"}:
        raise PluginError("a plugin text holds masters and [[form]] tables, nothing else")
    for key in ("id", "edid"):
        values = [f.get(key) for f in forms]
        if len(set(values)) != len(values):
            raise PluginError(f"two forms share one {key}")
    groups: dict[str, bytes] = {}
    for f in forms:
        done = _form(f, len(masters) << 24)
        groups[f["type"]] = groups.get(f["type"], b"") + done
    out = _record("TES4", 0, _sub("HEDR", struct.pack("<fiI", 1.34, len(forms) + len(groups), 0x800))
                  + b"".join(_sub("MAST", _z(m)) + _sub("DATA", bytes(8)) for m in masters))
    for sig, body in groups.items():
        out += b"GRUP" + struct.pack("<I4siII", 24 + len(body), sig.encode("ascii"), 0, 0, 0) + body
    return out


def fingerprint(data: bytes) -> str:
    """The length and FNV-1a (64 bit) of a built plugin, for the pin both test suites hold."""
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{len(data)} {h:016x}"


def build_in(folder: Path) -> list[Path]:
    """Build every plugin text under `folder` beside its text; the files written."""
    out = []
    for src in sorted(Path(folder).rglob("*" + SUFFIX)):
        dst = src.with_name(src.name.removesuffix(".toml"))
        try:
            dst.write_bytes(build(src.read_text(encoding="utf-8")))
        except (PluginError, tomllib.TOMLDecodeError, struct.error, UnicodeEncodeError) as e:
            raise PluginError(f"{src.name}: {e}") from e
        out.append(dst)
    return out
