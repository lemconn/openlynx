# MCP tools with OpenLynx

[中文](rust-mcp.zh.md)

OpenLynx exposes each configured MCP service at `/mcp/{id}` over Streamable HTTP, regardless of whether its upstream is a remote Streamable HTTP endpoint or a local `stdio` child process. Define services under `mcps` in YAML and start the gateway with `openlynx --config gateway.yaml`. In SQLite mode, manage services from the console's **MCP** page or via `/console/api/v1/mcps`. LLM and MCP requests use the same gateway client keys. [Gateway modes and keys](rust-serve.md)

## Configure a service

### Remote Streamable HTTP

This example exposes `/mcp/docs` with access to the upstream’s `search` and `read` tools. Set `DOCS_MCP_TOKEN` to the upstream bearer credential and `GATEWAY_CLIENT_KEY` to a separate client key before starting the gateway.

```yaml
mcps:
  - id: docs
    url: http://127.0.0.1:8000/mcp
    api_key: env.DOCS_MCP_TOKEN
    allowed_tools: [search, read]
keys:
  - id: local
    key: env.GATEWAY_CLIENT_KEY
```

### Local stdio child process

You can also expose a local `stdio` MCP server over `/mcp/{id}` by specifying `command` (with optional `args`, `env`, and `cwd`) instead of `url`. `url`/`api_key` and `command`/`args`/`env`/`cwd` are mutually exclusive.

```yaml
mcps:
  - id: filesystem
    command: npx
    args: ["-y", "@modelcontextprotocol/server-filesystem", "/Users/me/projects"]
    cwd: /Users/me/projects
    env:
      GITHUB_PERSONAL_ACCESS_TOKEN: env.GITHUB_TOKEN
      LOG_LEVEL: info
    allowed_tools: [read_file, list_directory]
```

- **Execution & environment**: OpenLynx spawns `command` directly without invoking a shell (`sh -c` or `cmd /C`). Child processes inherit the host environment with `OPENLYNX_*` variables stripped, then apply `env`. On Windows, `npx`-style `.cmd` shims on `PATH` are resolved automatically and background services run without a console window. If you run OpenLynx under `launchd` or `systemd` with a minimal `PATH`, pass an absolute `command` path or include the tool directory in `env.PATH`.
- **Working directory (`cwd`)**: Optional; when set, `cwd` must be an absolute path so foreground and `openlynx start` background modes behave identically.
- **Process lifecycle**: A `stdio` child process starts on demand on the first request in a configuration generation and stays resident for subsequent calls. If the child exits unexpectedly, the active `tools/call` fails without replaying and the next request spawns a fresh process. When configuration reloads or the gateway shuts down, OpenLynx closes `stdin` and reaps the child process group after in-flight requests drain.

The service ID accepts 1–64 ASCII letters, digits, hyphens or underscores. For HTTP upstreams, supply a complete HTTP(S) upstream URL with a host and an optional path (URLs containing credentials, a query or a fragment are rejected; `api_key` is optional). The YAML loader resolves `env.NAME` at startup across both `api_key` and `stdio` `args`/`env` values. Send literal values through the SQLite management API. [Configuration validation](../../crates/openlynx-mcp/src/config.rs)

Use at least one unique, exact tool name in `allowed_tools`. Listing shows permitted tools, and calling a tool outside this list returns HTTP 403 before the upstream receives the call.

If YAML `keys` is omitted or empty, set `OPENLYNX_CLIENT_KEY` for unattended use or copy the temporary key shown in the terminal for this run. In SQLite mode, copy a gateway client key from the console’s Keys page. [Personal gateway acceptance test](../../tests/acceptance/mcp.tools.test.ts)

## Connect a client

Use `http://127.0.0.1:19530/mcp/docs` and send the gateway key in an `Authorization: Bearer` header. The gateway uses the stateless MCP revision `2026-07-28`. It accepts `server/discover`, `tools/list` and `tools/call`. The request body and MCP headers must agree. This request lists the permitted tools.

```sh
curl -sS http://127.0.0.1:19530/mcp/docs \
  -H "Authorization: Bearer $GATEWAY_CLIENT_KEY" \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/list' \
  --data '{
    "jsonrpc": "2.0", "id": 1, "method": "tools/list",
    "params": {"_meta": {
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientInfo": {"name": "docs-client", "version": "1"},
      "io.modelcontextprotocol/clientCapabilities": {}
    }}
  }'
```

For `tools/call`, use the matching `Mcp-Method` and `Mcp-Name` headers and provide `params.name` and `params.arguments`. For `tools/list` and `tools/call`, clients may include `params._meta.progressToken`. The gateway forwards upstream progress in order with that token before the final result. Each call uses its configured upstream and runs at most once. [Method and delivery tests](../../crates/openlynx-mcp/tests/runtime.rs)

MCP requests have a 30-second deadline, a 1 MiB request-body limit, a 16 MiB response limit and a 1 MiB frame limit. The gateway rejects browser `Origin` headers, session or resume IDs, tasks and continuation requests. [MCP runtime](../../crates/openlynx-mcp/src/runtime.rs)
