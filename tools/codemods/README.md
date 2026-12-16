# NVForever Code Mods MCP Server (`tools/codemods/`)

Zero-dependency Python 3.11+ stdio Model Context Protocol (MCP) server for AI
assistants authoring NVForever Code Mods (`0.1`, `0.2`, `0.3`, and `0.3.1`)
[design, #6724].

All responses are grounded directly in the live repository files
(`schemas/codemod/wit*/world.wit`, `docs/codemods/*.md`, and
`docs/design/code-mods*.md`). No third-party Python packages are required.

## Tools & resources

- **`list_wit_interfaces`**: parses `schemas/codemod/wit*/world.wit` (`0.1`,
  `0.2`, `0.3`) and returns packages, interfaces, functions, and worlds.
  The `0.3.1` selection describes the same `0.3.0` WIT ABI with shader requirements.
- **`read_codemod_doc`**: reads allowlisted files under `docs/codemods/`,
  `docs/design/code-mods*.md`, or `schemas/codemod/` with strict path-traversal
  guards.
- **`validate_mod_manifest`**: parses `codemod.toml` with `tomllib`, validates
  required fields, API-versioned capability tokens, `[dependencies]`, and
  `game-data-guard.yml` forbidden file extensions.
- API 0.3.1 uses the 0.3.0 WIT ABI and requires separate `render.shader`
  consent for shader calls. The MCP reports the manifest requirement.
  WGSL validation runs in the engine.
- **`scaffold_codemod`**: returns clean-room starter files (`codemod.toml` +
  Luau or Rust sources) as structured JSON without writing to disk.
- **Resources (`nvf:///...`)**: exposes `docs/codemods/llms.txt`,
  `docs/codemods/api-0.3.md`, `docs/design/code-mods-0.3.md`, and
  `schemas/codemod/wit-v03/world.wit`.

## Client configuration

Add to Claude Desktop / Claude Code, Codex, Cursor, or Gemini MCP settings
(replace `<repo-root>` with your local NVForever checkout path):

```json
{
  "mcpServers": {
    "nvforever-codemods": {
      "command": "python",
      "args": ["<repo-root>/tools/codemods/mcp_server.py"]
    }
  }
}
```

## Self-check & tests

```sh
python tools/codemods/mcp_server.py --self-test
python -m unittest discover -s tools/codemods/tests -v
```
