# 通过 OpenLynx 调用 MCP 工具

[English](rust-mcp.md)

OpenLynx 为每个 MCP 服务在 `/mcp/{id}` 提供统一的 Streamable HTTP 入口，无论上游是远程 Streamable HTTP 端点还是本地 `stdio` 子进程。在 YAML 的 `mcps` 中配置服务，通过 `openlynx --config gateway.yaml` 启动。SQLite 模式可通过控制台的 **MCP** 页面或 `/console/api/v1/mcps` 管理服务。LLM 与 MCP 请求共用网关客户端密钥。[启动模式和密钥](rust-serve.zh.md)

## 配置服务

### 远程 Streamable HTTP

下例在 `/mcp/docs` 提供上游的 `search` 和 `read` 工具。启动前将 `DOCS_MCP_TOKEN` 设置为上游的 Bearer 凭证，并单独设置用于访问网关的 `GATEWAY_CLIENT_KEY`。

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

### 本地 stdio 子进程代理

你也可以通过填写 `command`（可选 `args`、`env`、`cwd`）来代理本地 `stdio` MCP 服务，对外同样暴露为 `/mcp/{id}`。`url`/`api_key` 与 `command`/`args`/`env`/`cwd` 互斥。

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

- **执行与环境隔离**：OpenLynx 直接启动 `command`，不经过 `sh -c` 或 `cmd /C` Shell 解释。子进程继承宿主环境时会先剔除所有 `OPENLYNX_*` 变量，再注入配置的 `env`。Windows 下会自动解析 `PATH` 中的 `.cmd` 垫片（如 `npx.cmd`）并隐藏控制台窗口。若将 OpenLynx 注册为 `launchd` / `systemd` 等极简 `PATH` 服务，建议为 `command` 填写绝对路径或在 `env.PATH` 中补充工具目录。
- **工作目录（`cwd`）**：可选；若填写则必须为绝对路径，以保证前台与 `openlynx start` 后台模式行为一致。
- **生命周期管理**：`stdio` 子进程在当前代际首次收到请求时按需拉起并常驻复用；若子进程意外退出，当次 `tools/call` 会失败且不自动重放，下一次请求到来时自动重建进程。配置更新切换代际或停服时，待在途请求排空后关闭 `stdin` 并回收子进程树。

服务 ID 长度为 1–64，只接受 ASCII 字母、数字、中划线和下划线。HTTP 上游须使用完整 HTTP(S) 地址，可包含路径（拒绝内含凭证、查询参数或片段的 URL，免认证时可省略 `api_key`）。YAML 加载器在启动时解析 `api_key` 与 `stdio` 的 `args`/`env` 中的 `env.NAME`，通过 SQLite 管理 API 配置时应传入实际值。[配置校验](../../crates/openlynx-mcp/src/config.rs)

`allowed_tools` 至少包含一个工具名，每项须唯一且精确匹配。列表仅返回获准工具。调用未获准的工具时，网关在联系上游前返回 HTTP 403。

YAML 的 `keys` 省略或为空时，后台运行可设置 `OPENLYNX_CLIENT_KEY`，交互启动可复制终端显示的临时密钥，供本次运行使用。SQLite 模式可在控制台的密钥页复制客户端密钥。[个人网关验收用例](../../tests/acceptance/mcp.tools.test.ts)

## 连接客户端

将客户端连接到 `http://127.0.0.1:19530/mcp/docs`，通过 `Authorization: Bearer` 头发送网关密钥。网关使用无状态 MCP 协议版本 `2026-07-28`，支持 `server/discover`、`tools/list` 和 `tools/call`。请求正文和 MCP 头必须一致。以下请求列出允许访问的工具。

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

调用 `tools/call` 时使用对应的 `Mcp-Method` 和 `Mcp-Name` 头，并在正文中填写 `params.name` 和 `params.arguments`。`tools/list` 和 `tools/call` 均可携带 `params._meta.progressToken`。上游报告进度时，网关按顺序返回带有该标识的通知，最后返回调用结果。一次工具调用使用该服务配置的上游，最多执行一次。[方法与交付测试](../../crates/openlynx-mcp/tests/runtime.rs)

MCP 请求期限为 30 秒，请求体、响应、帧的上限分别为 1 MiB、16 MiB、1 MiB。网关拒绝浏览器的 `Origin` 头、会话或续传 ID、任务和续接请求。[MCP 运行时](../../crates/openlynx-mcp/src/runtime.rs)
