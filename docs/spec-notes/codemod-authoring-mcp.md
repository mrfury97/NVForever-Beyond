# Code Mod authoring server protocol

- [documented: MCP 2024-11-05, Transports and Lifecycle] The stdio transport sends newline-delimited JSON-RPC messages over the subprocess input and output. The initialization exchange includes a protocol version. [Transports](https://modelcontextprotocol.io/specification/2024-11-05/basic/transports) and [Lifecycle](https://modelcontextprotocol.io/specification/2024-11-05/basic/lifecycle).
- [design] NVForever advertises version `2024-11-05` and exposes local WIT inspection, documentation, manifest checks, shader permission introspection and scaffolding. See [the server](../../tools/codemods/mcp_server.py) and [the authoring guide](../codemods/api-0.3.md).
