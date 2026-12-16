<p align="center">
  <a href="https://github.com/lemconn/openlynx#gh-light-mode-only">
    <img alt="OpenLynx" src="docs/assets/openlynx-wordmark-light.svg" width="280">
  </a>
  <a href="https://github.com/lemconn/openlynx#gh-dark-mode-only">
    <img alt="OpenLynx" src="docs/assets/openlynx-wordmark-dark.svg" width="280">
  </a>
</p>

<p align="center">单个二进制即可运行的自托管 LLM 与 MCP 网关。</p>

<p align="center">
  <a href="https://github.com/lemconn/openlynx/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/lemconn/openlynx"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/lemconn/openlynx"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · 简体中文 · <a href="docs/standalone/rust-serve.zh.md">使用文档</a> · <a href="https://github.com/lemconn/openlynx/releases">版本发布</a>
</p>

## 特性

- **单个二进制，自带本地控制台。** 网关、管理 API 和 Web 控制台共用 `127.0.0.1:19530`，配置和请求日志保存在本地 SQLite 数据库中。
- **多协议客户端。** 支持 OpenAI Chat Completions、OpenAI Responses、Anthropic Messages、Gemini generateContent 与 Gemini Interactions，上游协议不同时自动转换请求，同时支持 OpenAI 兼容的 Embeddings、Gemini `embed-content`（`:embedContent` / `:batchEmbedContents`）与结构化决策协议（`systemone`、OpenAI `decisions` 与 `gemini-decisions`）。
- **内置与自定义厂商。** 内置 Anthropic、DeepSeek、Google 和 OpenAI，支持上述任一协议的上游都可以作为自定义厂商接入。
- **MCP 网关。** 每个 MCP 服务通过 `/mcp/{id}` 提供，按工具名白名单控制，与模型请求共用客户端密钥。
- **三种运行方式。** 在控制台中管理全部配置、通过 YAML 文件启动，或在命令行直接运行单个模型。
- **后台运行与自更新。** `openlynx start` 在后台运行网关，`openlynx upgrade` 下载并校验新版本后完成升级。

## 安装

macOS 和 Linux：

```sh
curl -fsSL https://openlynx.lemconn.com/install.sh | sh
```

Windows（PowerShell）：

```powershell
irm https://openlynx.lemconn.com/install.ps1 | iex
```

也可以在 [Releases](https://github.com/lemconn/openlynx/releases) 页面下载预编译的二进制文件。已安装后运行 `openlynx upgrade` 即可升级。

## 快速开始

1. 运行 `openlynx`，在浏览器打开 `http://127.0.0.1:19530/`。
2. 在 **模型 → 厂商** 中连接厂商并添加模型。
3. 在 **密钥** 中复制客户端密钥。
4. 客户端填写 `http://127.0.0.1:19530/v1` 和复制的密钥。

## 运行方式

| 命令 | 说明 |
|---|---|
| `openlynx` | 前台运行网关和 Web 控制台。使用 `openlynx start` 在后台运行，并通过 `stop`、`status` 或 `restart` 管理。 |
| `openlynx --config gateway.yaml` | 按 YAML 文件中声明的模型和 MCP 服务启动。 |
| `openlynx --model deepseek/deepseek-flash` | 运行单个模型，上游密钥读取 `DEEPSEEK_API_KEY`。 |

最小 YAML 示例：

```yaml
models:
  - id: my-chat
    api_base: https://llm.example.com/v1/messages
    api_key: env.MY_UPSTREAM_KEY

mcps:
  - id: docs
    url: http://127.0.0.1:8000/mcp
    allowed_tools: [search]
```

[完整 YAML 示例](docs/standalone/openlynx.yaml)

## 文档

- [网关使用指南](docs/standalone/rust-serve.zh.md)
- [MCP 使用指南](docs/standalone/rust-mcp.zh.md)

贡献者参考：[架构](docs/design/architecture.md) · [SQLite 表结构](docs/database/schema.md) · [测试](docs/testing/README.md) · [发布流程](docs/release.md)

## 从源码构建

需要 Rust 1.89 及以上、Node.js 和 pnpm。

```sh
make build
./target/release/openlynx
```

## 许可证

[Apache License 2.0](LICENSE)
