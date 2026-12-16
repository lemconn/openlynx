<p align="center">
  <a href="https://github.com/lemconn/openlynx#gh-light-mode-only">
    <img alt="OpenLynx" src="docs/assets/openlynx-wordmark-light.svg" width="280">
  </a>
  <a href="https://github.com/lemconn/openlynx#gh-dark-mode-only">
    <img alt="OpenLynx" src="docs/assets/openlynx-wordmark-dark.svg" width="280">
  </a>
</p>

<p align="center">A lightweight, self-hosted LLM and MCP gateway.</p>

<p align="center">
  <a href="https://github.com/lemconn/openlynx/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/lemconn/openlynx"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/lemconn/openlynx"></a>
</p>

<p align="center">
  English · <a href="README.zh.md">简体中文</a> · <a href="docs/standalone/rust-serve.md">Documentation</a> · <a href="https://github.com/lemconn/openlynx/releases">Releases</a>
</p>

## Features

- **Self-contained, built-in console.** The gateway, management API and web console share `127.0.0.1:19530`. Configuration and request logs are stored in a local SQLite database.
- **Multi-protocol clients.** Accepts OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, Gemini generateContent, and Gemini Interactions, and converts requests when the upstream uses a different protocol. OpenAI-compatible embeddings, Gemini `embed-content` (`:embedContent` / `:batchEmbedContents`), and structured decision protocols (`systemone`, OpenAI `decisions`, and `gemini-decisions`) are also supported.
- **Built-in and custom providers.** Anthropic, DeepSeek, Google and OpenAI are built in. Any upstream that speaks a supported protocol can be added as a custom provider.
- **MCP gateway.** Each MCP service is exposed at `/mcp/{id}` with an explicit tool allowlist and uses the same client keys as model requests.
- **Three ways to run.** Manage everything in the console, serve a YAML file, or serve a single model from the command line.
- **Background mode and self-upgrade.** `openlynx start` runs the gateway in the background, and `openlynx upgrade` installs a verified newer release.

## Installation

macOS and Linux:

```sh
curl -fsSL https://openlynx.lemconn.com/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://openlynx.lemconn.com/install.ps1 | iex
```

Prebuilt binaries are also available on the [Releases](https://github.com/lemconn/openlynx/releases) page. Run `openlynx upgrade` to update an existing installation.

## Quick start

1. Run `openlynx` and open `http://127.0.0.1:19530/` in your browser.
2. Under **Models → Providers**, connect a provider and add models.
3. Under **Keys**, copy the client key.
4. Point your client at `http://127.0.0.1:19530/v1` and use the copied key.

## Ways to run

| Command | Mode |
|---|---|
| `openlynx` | Run the gateway and web console in the foreground. Use `openlynx start` to run it in the background, and `stop`, `status` or `restart` to manage it. |
| `openlynx --config gateway.yaml` | Serve the models and MCP services declared in a YAML file. |
| `openlynx --model deepseek/deepseek-flash` | Serve a single model. The upstream key is read from `DEEPSEEK_API_KEY`. |

A minimal YAML file:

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

[Complete YAML example](docs/standalone/openlynx.yaml)

## Documentation

- [Gateway guide](docs/standalone/rust-serve.md)
- [MCP guide](docs/standalone/rust-mcp.md)

For contributors: [Architecture](docs/design/architecture.md) · [SQLite schema](docs/database/schema.md) · [Testing](docs/testing/README.md) · [Release process](docs/release.md)

## Build from source

Requires Rust 1.89 or later, Node.js and pnpm.

```sh
make build
./target/release/openlynx
```

## License

[Apache License 2.0](LICENSE)
