#!/usr/bin/env python3
"""Zero-dependency Python 3.11+ stdio MCP server for NVForever Code Mods [design, #6724].

Uses Python's standard library only (no third-party packages) and grounds all
responses directly in the repository's live WIT schemas and documentation.
"""

from __future__ import annotations

import argparse
import io
import json
import pathlib
import re
import sys
import tomllib
from typing import Any

PROTOCOL_VERSION = "2024-11-05"
SERVER_INFO = {
    "name": "nvforever-codemods-mcp",
    "version": "0.3.0",
}

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]

# Exact capability tokens per API version (grounded in crates/fnv-codemod/src/capabilities.rs).
CAPABILITIES_BY_API: dict[str, set[str]] = {
    "0.1": {
        "game.read",
        "game.write",
        "events",
        "script.functions",
        "hooks",
        "save",
        "config",
        "ui",
        "visual.bones",
        "visual.nif-data",
        "visual.world",
    },
    "0.2": {
        "weather.write",
        "vfx.draw",
        "audio.play",
        "physics.write",
        "input.bind",
        "anim.play",
        "ui.overlay",
        "combat.write",
        "content.define",
        "ai.control",
        "dialogue.write",
        "vehicles.control",
    },
    "0.3": {
        "net.sync",
        "world.build",
        "render.rtt",
        "render.material",
        "interop.export",
        "interop.call",
        "anim.rig",
        "ui.menus",
        "world.sim",
    },
    "0.3.1": {"render.shader"},
}

API_VERSIONS = tuple(CAPABILITIES_BY_API)
WIT_V03_APIS = ("0.3", "0.3.1")
RESERVED_CAPABILITIES = set()
KNOWN_CAPABILITIES = set().union(*CAPABILITIES_BY_API.values(), RESERVED_CAPABILITIES)
POST_SHADER_MEMBERS = (
    "register-post-shader", "update-post-shader-uniforms", "remove-post-shader",
)

# Disallowed game-data & binary extensions (grounded in .github/workflows/game-data-guard.yml).
FORBIDDEN_EXTENSIONS: set[str] = {
    ".esm",
    ".esp",
    ".esl",
    ".bsa",
    ".nif",
    ".kf",
    ".dds",
    ".egm",
    ".egt",
    ".tri",
    ".lip",
    ".ogg",
    ".wav",
    ".mp3",
    ".fos",
    ".spt",
    ".bik",
    ".fnt",
    ".sdp",
    ".nam",
    ".exe",
    ".dll",
    ".bundle",
}

ALLOWED_DOC_PREFIXES = (
    "docs/codemods/",
    "schemas/codemod/",
    "crates/nvforever-codemod/wit/",
    "crates/nvforever-codemod/wit-v02/",
    "crates/nvforever-codemod/wit-v03/",
)
ALLOWED_DOC_EXACT = {
    "docs/design/code-mods.md",
    "docs/design/code-mods-0.3.md",
}

MOD_ID_RE = re.compile(r"^[a-z0-9-]{3,40}$")
SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")
FN_PREFIX_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def capabilities_for_api(api: str) -> set[str]:
    allowed = set()
    for version in API_VERSIONS[:API_VERSIONS.index(api) + 1]:
        allowed.update(CAPABILITIES_BY_API[version])
    return allowed


def _wit_summary(path: pathlib.Path, repo_root: pathlib.Path) -> dict[str, Any]:
    text = path.read_text(encoding="utf-8")
    pkg_match = re.search(r"^\s*package\s+([^;\s]+)\s*;", text, re.MULTILINE)
    interfaces: list[dict[str, Any]] = []
    worlds: list[str] = []

    current_iface: dict[str, Any] | None = None
    brace_depth = 0
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        if current_iface is None:
            m_iface = re.match(r"^interface\s+([a-z0-9-]+)\s*\{", stripped)
            if m_iface:
                current_iface = {"name": m_iface.group(1), "functions": []}
                brace_depth = stripped.count("{") - stripped.count("}")
                if brace_depth <= 0:
                    interfaces.append(current_iface)
                    current_iface = None
                continue
            m_world = re.match(r"^world\s+([a-z0-9-]+)\s*\{", stripped)
            if m_world:
                worlds.append(m_world.group(1))
        else:
            m_fn = re.match(r"^([a-z0-9-]+)\s*:\s*func\b", stripped)
            if m_fn:
                current_iface["functions"].append(m_fn.group(1))
            brace_depth += stripped.count("{") - stripped.count("}")
            if brace_depth <= 0:
                interfaces.append(current_iface)
                current_iface = None

    rel = path.relative_to(repo_root).as_posix()
    return {
        "path": rel,
        "package": pkg_match.group(1) if pkg_match else None,
        "interfaces": interfaces,
        "worlds": worlds,
    }


def tool_list_wit_interfaces(
    args: dict[str, Any], repo_root: pathlib.Path = REPO_ROOT
) -> dict[str, Any]:
    version_filter = args.get("version")
    version_map = {
        "0.1": "schemas/codemod/wit/world.wit",
        "0.2": "schemas/codemod/wit-v02/world.wit",
        **{api: "schemas/codemod/wit-v03/world.wit" for api in WIT_V03_APIS},
    }
    if version_filter is not None:
        if version_filter not in version_map:
            return {
                "error": f"Unsupported version {version_filter!r}; expected one of {', '.join(API_VERSIONS)}."
            }
        targets = [(version_filter, repo_root / version_map[version_filter])]
    else:
        targets = [(ver, repo_root / rel) for ver, rel in version_map.items()]

    results = []
    for ver, path in targets:
        if path.is_file():
            entry = _wit_summary(path, repo_root)
            entry["api_version"] = ver
            if ver in WIT_V03_APIS:
                for interface in entry["interfaces"]:
                    if interface["name"] == "render-fx":
                        interface["function_requirements"] = {
                            name: {"min_api": "0.3.1", "permission": "render.shader"}
                            for name in POST_SHADER_MEMBERS if name in interface["functions"]
                        }
            results.append(entry)
    return {"wit_files": results}


def _resolve_allowlisted_path(
    rel_path: str, repo_root: pathlib.Path = REPO_ROOT
) -> pathlib.Path:
    if not isinstance(rel_path, str) or not rel_path.strip():
        raise ValueError("path must be a non-empty relative path string")
    if "\x00" in rel_path or rel_path.startswith("/") or rel_path.startswith("\\"):
        raise ValueError("absolute paths and null bytes are not allowed")
    norm = rel_path.replace("\\", "/")
    if ".." in pathlib.PurePosixPath(norm).parts:
        raise ValueError("path traversal ('..') is not allowed")
    if not (
        norm in ALLOWED_DOC_EXACT
        or any(norm.startswith(prefix) for prefix in ALLOWED_DOC_PREFIXES)
    ):
        raise ValueError(
            f"path {norm!r} is outside the allowlisted codemod documentation and WIT directories"
        )
    root_resolved = repo_root.resolve()
    candidate = (root_resolved / norm).resolve()
    try:
        candidate.relative_to(root_resolved)
    except ValueError as exc:
        raise ValueError("resolved path escapes repository root") from exc
    if not candidate.is_file():
        raise FileNotFoundError(f"file not found: {norm}")
    return candidate


def tool_read_codemod_doc(
    args: dict[str, Any], repo_root: pathlib.Path = REPO_ROOT
) -> dict[str, Any]:
    rel_path = args.get("path", "")
    path = _resolve_allowlisted_path(rel_path, repo_root)
    text = path.read_text(encoding="utf-8")
    max_chars = args.get("max_chars")
    truncated = False
    if isinstance(max_chars, int) and max_chars > 0 and len(text) > max_chars:
        text = text[:max_chars]
        truncated = True
    return {
        "path": path.relative_to(repo_root.resolve()).as_posix(),
        "content": text,
        "truncated": truncated,
    }


def tool_validate_mod_manifest(args: dict[str, Any]) -> dict[str, Any]:
    manifest_text = args.get("manifest_toml")
    if not isinstance(manifest_text, str):
        return {"valid": False, "errors": ["manifest_toml must be a string"], "warnings": []}

    errors: list[str] = []
    warnings: list[str] = []
    try:
        data = tomllib.loads(manifest_text)
    except tomllib.TOMLDecodeError as exc:
        return {"valid": False, "errors": [f"TOML parse error: {exc}"], "warnings": []}

    required_str = ("id", "name", "version", "api", "license", "description")
    for field in required_str:
        val = data.get(field)
        if not isinstance(val, str) or not val.strip():
            errors.append(f"missing or empty required string field '{field}'")

    mod_id = data.get("id")
    if isinstance(mod_id, str) and mod_id.strip() and not MOD_ID_RE.match(mod_id):
        errors.append(
            f"invalid id {mod_id!r}: must match ^[a-z0-9-]{{3,40}}$"
        )

    version = data.get("version")
    if isinstance(version, str) and version.strip() and not SEMVER_RE.match(version):
        errors.append(f"invalid semver version {version!r}")

    api = data.get("api")
    if isinstance(api, str) and api not in API_VERSIONS:
        errors.append(f"unsupported api {api!r}; expected one of {', '.join(API_VERSIONS)}")

    authors = data.get("authors")
    if not isinstance(authors, list) or not authors or not all(
        isinstance(a, str) and a.strip() for a in authors
    ):
        errors.append("authors must be a non-empty list of strings")

    fn_prefix = data.get("function-prefix")
    if not isinstance(fn_prefix, str) or not FN_PREFIX_RE.match(fn_prefix):
        errors.append(
            "missing or invalid function-prefix: must be a non-empty ASCII script identifier matching ^[A-Za-z_][A-Za-z0-9_]*$"
        )

    runtime = data.get("runtime", "wasm")
    if runtime not in ("wasm", "luau", "script-host"):
        errors.append(
            f"unsupported runtime {runtime!r}; expected 'wasm', 'luau', or 'script-host'"
        )
    elif runtime == "wasm":
        comp = data.get("component")
        if not isinstance(comp, str) or not comp.endswith(".wasm"):
            errors.append("wasm runtime requires component = '<name>.wasm'")
    else:
        scripts = data.get("scripts")
        if not isinstance(scripts, list) or not scripts or not all(
            isinstance(s, str) and s.strip() for s in scripts
        ):
            errors.append(f"runtime {runtime!r} requires a non-empty 'scripts' list")
        else:
            bad_ext = [s for s in scripts if not s.endswith((".luau", ".lua"))]
            if bad_ext:
                errors.append(
                    f"Luau script host only supports .luau/.lua scripts (got: {', '.join(bad_ext)})"
                )
    perms = data.get("permissions", [])
    if not isinstance(perms, list) or not all(isinstance(p, str) for p in perms):
        errors.append("permissions must be a list of capability token strings")
    elif isinstance(api, str) and api in API_VERSIONS:

        allowed = capabilities_for_api(api)
        for token in perms:
            if token in RESERVED_CAPABILITIES and api in WIT_V03_APIS:
                errors.append(f"capability token {token!r} is reserved and not available")
            elif token not in KNOWN_CAPABILITIES:
                errors.append(f"unknown capability token {token!r}")
            elif token not in allowed:
                errors.append(
                    f"capability token {token!r} is not available in api = {api!r}"
                )

    script_perms = data.get("script-permissions")
    if script_perms is not None:
        if not isinstance(script_perms, list) or not all(isinstance(p, str) for p in script_perms):
            errors.append("script-permissions must be a list of capability token strings")
        elif runtime == "wasm":
            errors.append("script-permissions is only valid for Luau script-host mods")
        elif isinstance(api, str) and api in API_VERSIONS:

            allowed = capabilities_for_api(api)
            granted = set(perms) if isinstance(perms, list) else set()
            for token in script_perms:
                if token in RESERVED_CAPABILITIES and api in WIT_V03_APIS:
                    errors.append(f"script-permissions token {token!r} is reserved and not available")
                elif token not in KNOWN_CAPABILITIES:
                    errors.append(f"unknown script-permissions token {token!r}")
                elif token not in allowed:
                    errors.append(
                        f"script-permissions token {token!r} is not available in api = {api!r}"
                    )
                elif token not in granted:
                    errors.append(
                        f"script-permissions token {token!r} is not declared in permissions"
                    )
    deps = data.get("dependencies")
    if deps is not None:
        if not isinstance(deps, dict):
            errors.append("[dependencies] must be a TOML table")
        elif api not in WIT_V03_APIS:
            errors.append("[dependencies] requires API 0.3 or later")
        else:
            for dep_id in deps:
                if dep_id == mod_id:
                    errors.append(f"mod {mod_id!r} cannot depend on itself")

    packaged_files = args.get("files", [])
    if isinstance(packaged_files, list):
        for rel in packaged_files:
            if not isinstance(rel, str):
                continue
            ext = pathlib.PurePosixPath(rel.replace("\\", "/")).suffix.lower()
            if ext in FORBIDDEN_EXTENSIONS:
                errors.append(
                    f"forbidden game-data/binary file extension {ext!r} in {rel!r} (game-data-guard.yml)"
                )

    return {
        "valid": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "parsed": {
            "id": data.get("id"),
            "version": data.get("version"),
            "api": data.get("api"),
            "runtime": runtime,
            "permissions": perms if isinstance(perms, list) else [],
        },
    }


def tool_scaffold_codemod(args: dict[str, Any]) -> dict[str, Any]:
    mod_id = args.get("id", "sample-mod")
    name = args.get("name", "Sample Code Mod")
    api = args.get("api", "0.3")
    lang = args.get("lang", "luau")

    if not isinstance(mod_id, str) or not MOD_ID_RE.match(mod_id):
        raise ValueError("id must match ^[a-z0-9-]{3,40}$")
    if api not in API_VERSIONS:
        raise ValueError(f"api must be one of {', '.join(API_VERSIONS)}")
    if lang not in ("luau", "rust"):
        raise ValueError("lang must be 'luau' or 'rust'")

    fn_prefix = "".join(part.capitalize() for part in mod_id.split("-")) + "_"
    permissions = ["events"]
    if api in WIT_V03_APIS:
        permissions.append("ui.menus")
    perms_toml = ", ".join(f'"{p}"' for p in permissions)

    files: dict[str, str] = {}
    if lang == "luau":
        files["codemod.toml"] = (
            f'id = "{mod_id}"\n'
            f'name = "{name}"\n'
            f'version = "0.1.0"\n'
            f'api = "{api}"\n'
            f'runtime = "luau"\n'
            f'scripts = ["main.luau"]\n'
            f'authors = ["Author Name"]\n'
            f'license = "MIT OR Apache-2.0"\n'
            f'description = "Clean-room starter code mod for NVForever API {api}."\n'
            f'function-prefix = "{fn_prefix}"\n'
            f'permissions = [{perms_toml}]\n'
            f'script-permissions = [{perms_toml}]\n'
        )
        extra_v03 = (
            "\nfunction on_event_v03(kind, data)\n"
            "    log.info(\"v03 event: \" .. tostring(kind))\n"
            "end\n"
            if api in WIT_V03_APIS
            else ""
        )
        files["main.luau"] = (
            "function on_init()\n"
            "    events.subscribe(\"game-loaded\", nil, nil)\n"
            f"    log.info(\"{mod_id} initialized (API {api})\")\n"
            "end\n"
            "\n"
            "function on_event(kind, _data)\n"
            "    if kind == \"game-loaded\" then\n"
            f"        log.info(\"{mod_id}: game loaded\")\n"
            "    end\n"
            "end\n"
            + extra_v03
        )
    else:
        crate_name = mod_id.replace("-", "_")
        files["codemod.toml"] = (
            f'id = "{mod_id}"\n'
            f'name = "{name}"\n'
            f'version = "0.1.0"\n'
            f'api = "{api}"\n'
            f'runtime = "wasm"\n'
            f'component = "mod.wasm"\n'
            f'authors = ["Author Name"]\n'
            f'license = "MIT OR Apache-2.0"\n'
            f'description = "Clean-room Rust starter code mod for NVForever API {api}."\n'
            f'function-prefix = "{fn_prefix}"\n'
            f'permissions = [{perms_toml}]\n'
        )
        files["Cargo.toml"] = (
            "[package]\n"
            f'name = "{crate_name}"\n'
            'version = "0.1.0"\n'
            'edition = "2021"\n'
            "\n"
            "[lib]\n"
            'crate-type = ["cdylib"]\n'
            "\n"
            "[dependencies]\n"
            'nvforever-codemod = { path = "sdk/nvforever-codemod" }\n'
        )
        if api == "0.1":
            trait_import = "use nvforever_codemod::{events, export_codemod, log, CodeMod, Event};"
            impl_body = (
                "impl CodeMod for StarterMod {\n"
                "    fn init() -> Result<(), String> {\n"
                "        events::subscribe(events::Filter {\n"
                "            kind: events::Kind::GameLoaded,\n"
                "            subject: None,\n"
                "            form: None,\n"
                "        }).map_err(|e| e.message)\n"
                "    }\n"
                "    fn on_event(event: Event) {\n"
                "        if let Event::GameLoaded = event {\n"
                f'            log::write(log::Level::Info, "{mod_id} loaded");\n'
                "        }\n"
                "    }\n"
                "}\n\nexport_codemod!(StarterMod);\n"
            )
        elif api == "0.2":
            trait_import = "use nvforever_codemod::{export_codemod_v02, v02::CodeModV02};"
            impl_body = (
                "impl CodeModV02 for StarterMod {\n"
                "    fn init() -> Result<(), String> {\n"
                "        Ok(())\n"
                "    }\n"
                "}\n\nexport_codemod_v02!(StarterMod);\n"
            )
        else:
            trait_import = "use nvforever_codemod::{export_codemod_v03, v03::CodeModV03};"
            impl_body = (
                "impl CodeModV03 for StarterMod {\n"
                "    fn init() -> Result<(), String> {\n"
                "        Ok(())\n"
                "    }\n"
                "}\n\nexport_codemod_v03!(StarterMod);\n"
            )
        files["src/lib.rs"] = f"{trait_import}\n\nstruct StarterMod;\n\n{impl_body}"

    return {"id": mod_id, "api": api, "lang": lang, "files": files}


TOOLS_SPEC: list[dict[str, Any]] = [
    {
        "name": "list_wit_interfaces",
        "description": "List and summarize NVForever Code Mods WIT interfaces under schemas/codemod/ (0.1, 0.2, 0.3, 0.3.1).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "version": {
                    "type": "string",
                    "enum": list(API_VERSIONS),
                    "description": "Optional API version filter.",
                }
            },
        },
    },
    {
        "name": "read_codemod_doc",
        "description": "Read an allowlisted file under docs/codemods/, docs/design/code-mods*.md, or schemas/codemod/.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Repository-relative file path."},
                "max_chars": {"type": "integer", "description": "Optional max character count."},
            },
            "required": ["path"],
        },
    },
    {
        "name": "validate_mod_manifest",
        "description": "Validate a codemod.toml string via tomllib against NVForever API 0.1 through 0.3.1 schemas and game-data-guard rules.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "manifest_toml": {"type": "string", "description": "Contents of codemod.toml."},
                "files": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional list of packaged relative file paths to check for disallowed extensions.",
                },
            },
            "required": ["manifest_toml"],
        },
    },
    {
        "name": "scaffold_codemod",
        "description": "Return clean-room starter files for a Luau or Rust NVForever code mod (read-only JSON).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": {"type": "string"},
                "name": {"type": "string"},
                "api": {"type": "string", "enum": list(API_VERSIONS)},
                "lang": {"type": "string", "enum": ["luau", "rust"]},
            },
        },
    },
]


def list_resources(repo_root: pathlib.Path = REPO_ROOT) -> list[dict[str, Any]]:
    candidates = [
        ("docs/codemods/llms.txt", "NVForever Code Mods AI index (llms.txt)", "text/plain"),
        ("docs/codemods/api-0.3.md", "Code Mods API 0.3 authoring guide", "text/markdown"),
        ("docs/codemods/README.md", "Code Mods authoring overview", "text/markdown"),
        ("docs/codemods/script-host.md", "Luau Script Host guide", "text/markdown"),
        ("docs/codemods/rust-sdk.md", "Rust SDK authoring guide", "text/markdown"),
        ("docs/design/code-mods-0.3.md", "Code Mods 0.3 architecture specification", "text/markdown"),
        ("schemas/codemod/wit-v03/world.wit", "Code Mods 0.3 WIT contract", "text/plain"),
    ]
    out = []
    for rel, desc, mime in candidates:
        if (repo_root / rel).is_file():
            out.append(
                {
                    "uri": f"nvf:///{rel}",
                    "name": pathlib.PurePosixPath(rel).name,
                    "description": desc,
                    "mimeType": mime,
                }
            )
    return out


def handle_request(
    msg: dict[str, Any], repo_root: pathlib.Path = REPO_ROOT
) -> dict[str, Any] | None:
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "notifications/initialized":
        return None
    if method == "ping":
        return {"jsonrpc": "2.0", "id": req_id, "result": {}}
    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": SERVER_INFO,
            },
        }
    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": req_id, "result": {"tools": TOOLS_SPEC}}
    if method == "tools/call":
        name = params.get("name")
        arguments = params.get("arguments") or {}
        try:
            if name == "list_wit_interfaces":
                payload = tool_list_wit_interfaces(arguments, repo_root)
            elif name == "read_codemod_doc":
                payload = tool_read_codemod_doc(arguments, repo_root)
            elif name == "validate_mod_manifest":
                payload = tool_validate_mod_manifest(arguments)
            elif name == "scaffold_codemod":
                payload = tool_scaffold_codemod(arguments)
            else:
                return {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {"code": -32601, "message": f"Unknown tool: {name}"},
                }
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{"type": "text", "text": json.dumps(payload, indent=2)}],
                    "structuredContent": payload,
                    "isError": False,
                },
            }
        except Exception as exc:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{"type": "text", "text": json.dumps({"error": str(exc)})}],
                    "isError": True,
                },
            }
    if method == "resources/list":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"resources": list_resources(repo_root)},
        }
    if method == "resources/read":
        uri = params.get("uri", "")
        if not isinstance(uri, str) or not uri.startswith("nvf:///"):
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": -32602, "message": "uri must start with 'nvf:///'"},
            }
        rel = uri[len("nvf:///") :]
        try:
            path = _resolve_allowlisted_path(rel, repo_root)
            text = path.read_text(encoding="utf-8")
        except Exception as exc:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": -32602, "message": str(exc)},
            }
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "contents": [
                    {
                        "uri": uri,
                        "mimeType": "text/markdown" if rel.endswith(".md") else "text/plain",
                        "text": text,
                    }
                ]
            },
        }
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"Method not found: {method}"},
    }


def read_framed_message(stream: io.BufferedIOBase) -> tuple[dict[str, Any] | None, bool]:
    """Read one JSON-RPC message; returns (message, used_content_length_framing)."""
    while True:
        line = stream.readline()
        if not line:
            return None, False
        stripped = line.strip()
        if not stripped:
            continue
        if stripped.startswith(b"{"):
            return json.loads(stripped.decode("utf-8")), False
        headers: dict[str, str] = {}
        while stripped:
            if b":" in stripped:
                key, val = stripped.split(b":", 1)
                headers[key.decode("ascii").strip().lower()] = val.decode("ascii").strip()
            line = stream.readline()
            if not line:
                return None, True
            stripped = line.strip()
        length = int(headers.get("content-length", "0"))
        if length <= 0:
            return None, True
        body = stream.read(length)
        if not body:
            return None, True
        return json.loads(body.decode("utf-8")), True


def write_framed_message(
    stream: io.BufferedIOBase, msg: dict[str, Any], use_content_length: bool
) -> None:
    raw = json.dumps(msg, separators=(",", ":")).encode("utf-8")
    if use_content_length:
        header = f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii")
        stream.write(header + raw)
    else:
        stream.write(raw + b"\n")
    stream.flush()


def serve_stdio(
    in_stream: io.BufferedIOBase,
    out_stream: io.BufferedIOBase,
    repo_root: pathlib.Path = REPO_ROOT,
) -> None:
    while True:
        msg, framed = read_framed_message(in_stream)
        if msg is None:
            break
        resp = handle_request(msg, repo_root)
        if resp is not None:
            write_framed_message(out_stream, resp, framed)


def run_self_test(repo_root: pathlib.Path = REPO_ROOT) -> int:
    init = handle_request({"jsonrpc": "2.0", "id": 1, "method": "initialize"}, repo_root)
    assert init and init["result"]["serverInfo"]["name"] == SERVER_INFO["name"]
    wit = tool_list_wit_interfaces({}, repo_root)
    assert {entry["api_version"] for entry in wit["wit_files"]} == set(API_VERSIONS)
    doc = tool_read_codemod_doc({"path": "docs/codemods/api-0.3.md", "max_chars": 120}, repo_root)
    assert "Code Mods API 0.3" in doc["content"]
    scaf = tool_scaffold_codemod({"id": "demo-mod", "api": "0.3.1", "lang": "luau"})
    val = tool_validate_mod_manifest({"manifest_toml": scaf["files"]["codemod.toml"]})
    assert val["valid"], f"scaffold manifest invalid: {val}"
    res = list_resources(repo_root)
    assert any(r["uri"].endswith("llms.txt") for r in res)
    print(
        f"PASS nvforever-codemods-mcp self-test: "
        f"{len(wit['wit_files'])} API selections, {len(TOOLS_SPEC)} tools, {len(res)} resources"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Zero-dependency stdio MCP server for NVForever Code Mods."
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run an in-process self-test against the repository and exit.",
    )
    args = parser.parse_args()
    if args.self_test:
        return run_self_test()
    serve_stdio(sys.stdin.buffer, sys.stdout.buffer)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
