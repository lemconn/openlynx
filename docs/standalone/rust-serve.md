# OpenLynx gateway guide

[中文](rust-serve.zh.md)

## SQLite gateway

Run `openlynx` or `openlynx serve` to open `~/.openlynx/data/openlynx.db` in the foreground, or run `openlynx start` to run the SQLite gateway in the background (`openlynx status`, `openlynx restart`, and `openlynx stop` manage the background instance, writing runtime state to `~/.openlynx/run/openlynx.json` and size-rotated logs to `~/.openlynx/logs/openlynx.log`). Run `openlynx upgrade` (or `--check` / `--version X.Y.Z`) to verify and install a newer release binary and restart any active background gateway onto it. The gateway and local JSON management API share `127.0.0.1:19530`. On interactive terminals, foreground startup prints a connection summary (including the Console URL, OpenAI base URL, database path, and active resource counts) and defaults terminal logging to `WARN`/`ERROR` unless `RUST_LOG` is set; non-interactive runs emit structured `INFO` process logs. Use `--database PATH` to choose a different SQLite file and `--listen HOST:PORT` to change the listener. A new database starts with an empty model list and a generated client key.

Open `http://127.0.0.1:19530/console/` in a local browser. The version badge next to the sidebar logo shows the running gateway version, also available from `openlynx version` (`openlynx --version`) and `GET /console/api/v1/version`. **Overview** shows model usage in the retention window, a **Quick access** bar to copy the OpenAI base URL and default client key in one click, the quick setup checklist, and recent model requests. **Connect** provides one-click local config sync (models, including optional Opus/Sonnet/Haiku tier overrides for Claude Code, and Streamable HTTP MCP servers with snapshot restore on disconnect) for installed **Claude Code**, **Codex**, **Antigravity**, and **OpenCode** (uninstalled agents have connection disabled), plus categorized interactive `cURL` snippets and loopback test requests for every gateway protocol. In **Logs**, select a request to inspect its protocol, upstream protocol and status, error diagnostics, result and reported token counts, or load older requests. An em dash means the value is unavailable.

Open **Models → Providers**. By default, the page shows your configured providers alongside four featured built-in providers (**Anthropic**, **DeepSeek**, **Google**, **OpenAI**); click **More built-in providers** or search directly to connect additional built-in providers (such as **Azure AI Foundry**, **Google Vertex AI**, **Amazon Bedrock**, **xAI**, **Mistral**, **OpenRouter**, **Groq**, **Cohere**, **Together AI**, **Alibaba**, **Moonshot AI**, **Zhipu AI**, **Z.AI**, **MiniMax**, **SiliconFlow**, or **TypeSafe**). Choose **Connect** on a built-in provider’s card to save its upstream API key (plus **Upstream URL** for **Azure AI Foundry**, or an optional **Upstream URL** for **Google Vertex AI** when overriding Express Mode and for **Amazon Bedrock** when overriding the default `us-east-1` runtime endpoint), then **Done** or **Add models**. Or click **Add provider** to pick from the **Built-in** catalog or switch to **From a URL** for your own upstream, entering its **Name**, **Base URL**, one or more **API** protocols (`chat-completions`, `responses`, `messages`, `generate-content`, `interactions`, `embeddings`, `embed-content`, `systemone`, `decisions`, or `gemini-decisions`), and **API Key**; the console generates an internal provider ID (`openlynx-…`) automatically. The preview under the key shows the standard outgoing authentication header for each selected protocol with the credential masked.

In **Add provider** and **Add models → From a URL**, enter a base URL such as `https://llm.example.com/gateway/v1` and select the **API** protocol (or paste a full endpoint URL directly to detect the protocol automatically). Selecting `messages` for `https://llm.example.com/gateway/v1` produces `https://llm.example.com/gateway/v1/messages`. Selecting an API for a bare hostname uses HTTPS.

Saving a custom provider opens **Add models** with that provider selected. Enter the upstream model IDs you want to use (press Enter to stage each ID) and optionally customize a client **Alias**. They share the provider’s endpoint and key.

Configured providers appear first. Choose **Manage** to see their models or update their credentials. Rotating a provider’s key once applies it to new requests for all of its models. Remove or reassign its models before deleting the provider.

Choose **Add models** from either the **Models** or **Providers** tab. Under **From a provider**, select built-in models or enter an unlisted upstream model ID (with an optional **Type** selector of `Chat`, `Embedding`, or `Decision` when the provider supports multiple workloads). You can select models from several configured providers before saving. Under **From a URL**, enter the upstream **Model ID**, an optional **Alias**, the upstream URL and its API key.

Copy your default client key directly from **Overview → Quick access**, or open **Settings → Keys** to create, rename, rotate, or delete client keys, then paste it into your client. You can copy the same key again after restarting the gateway.

To configure an MCP service (either a remote Streamable HTTP upstream or a local `stdio` child process), manage it under the console's **MCP** page, declare it in a YAML file, or use `/console/api/v1/mcps` in SQLite mode. Clients connect at `/mcp/{id}` with their gateway key. **Settings** controls log retention for both workloads. Shortening the retention period removes older records and updates the totals. [MCP guide](rust-mcp.md)

When editing a resource in the console, leave its credential blank to keep it for the same destination. Changing a provider ID or the scheme, host or port of a custom endpoint requires entering the key for that destination.

With the default passwordless console, you can also read a client key from a local terminal by ID. If you enable a console password, management requests require a session cookie.

```sh
curl -sS http://127.0.0.1:19530/console/api/v1/key-secret \
  -H 'Content-Type: application/json' -d '{"id":"default"}'
```

Use the `key` from `{"id":"default","key":"…"}` for your LLM and MCP clients. To generate another key, send `{"id":"desktop"}` to `POST /console/api/v1/keys`, then read it using its ID. SQLite stores the actual client and upstream keys. Keep the database and backups private.

To add a model, save the following as `model.json` with your upstream endpoint and key.

```json
{
  "id": "openlynx/my-chat",
  "api_base": "https://llm.example.com/v1/chat/completions",
  "api_key": "YOUR_UPSTREAM_KEY"
}
```

```sh
curl -sS http://127.0.0.1:19530/console/api/v1/models \
  -H 'Content-Type: application/json' --data-binary @model.json
```

Clients can now use `my-chat` with the generated client key. The console always requires a loopback connection and a local host. A browser's `Origin`, when present, must match the gateway origin.

A reverse proxy on loopback also appears local to the gateway. Forward only the gateway paths your clients need, such as `/v1/`, `/v1beta/`, or `/mcp/`, and keep `/console/` local.

### Console password

Local access is open by default. In **Settings**, enter the new password twice to enable login. To change it from the browser, sign in and enter the current password as well. Setting or changing the password signs out all browsers. Sessions expire after 12 hours or when the gateway restarts. When 64 sessions are active, a new login signs out the oldest one. LLM and MCP clients continue to use their own API keys.

To restore passwordless local access while the gateway is running, choose **Remove password** in **Settings**, enter the current password and confirm. All console sessions end immediately. You stay on the settings page and can set a password again at any time.

If you forget the password, stop the gateway that owns the SQLite file. Run one of these commands on the host, then restart the gateway.

```sh
openlynx console passwd          # Set a new password using two hidden prompts
openlynx console passwd --clear  # Restore passwordless local console access
```

Both commands select the same database as the gateway. An explicit `--database PATH` takes precedence over `OPENLYNX_DATABASE`. With neither set, they open the existing `~/.openlynx/data/openlynx.db`. Local recovery requires access to that file and works without the current password.

| Request under `/console/api/v1/` | Result |
|---|---|
| `GET session` | Returns `password_set` and `authenticated`. |
| `POST session` | Send `{"password":"…"}` to sign in. Success sets an HttpOnly, SameSite=Strict session cookie. |
| `DELETE session` | Signs out the current browser. |
| `PUT password` | Send `new_password` and, when a password is set, `current_password` with a valid session. Success returns 204. |
| `POST password/clear` | Send `current_password` with a valid session to remove the password. Success returns 204 and expires the session cookie. Repeating the request on a passwordless console returns 204. |

### Managing resources

OpenLynx generates client keys with the prefix `sk-` followed by 64 lowercase hexadecimal digits (32 random bytes). This format applies to generated SQLite keys and to temporary keys shown in the terminal.

To rotate a client key, send `{"id":"desktop","rotate":true}` to `PUT /console/api/v1/keys/desktop`. The old key immediately stops authorizing new requests. Copy the replacement from **Keys** or read it via `POST /console/api/v1/key-secret`.

Under `/console/api/v1/`, the collections are `providers`, `models`, `mcps`, and `keys`.

| Request relative to the API root | Result |
|---|---|
| `GET {kind}` | Array of resources |
| `POST {kind}` | Create one resource from a JSON object, 201 |
| `GET {kind}/{id}` | Read one resource, 200 |
| `PUT {kind}/{id}` | Replace one resource with a JSON object, 200 |
| `DELETE {kind}/{id}` | Delete one resource, 204 |

URL-encode the configured ID when addressing an item. For example, `models/openlynx%2Fmy-chat` addresses the resource created above. A SQLite resource ID can occupy up to 2048 UTF-8 bytes. The complete IDs `.` and `..` are reserved.

Requests use the same provider, model and MCP fields as YAML. SQLite takes `api_key` literally, including a value such as `env.MY_KEY`. Reads expose `has_api_key` for upstream credentials. On PUT, omitting `api_key` keeps its current value for the same provider ID and endpoint origin. To rotate a provider key, send its current fields with the replacement `api_key`. Use an explicit `null` to clear an optional credential, such as an MCP bearer token. Client key list, detail, create and update responses contain only `id`. Deleting the last client key returns 409.

You can edit a custom provider’s display name while its models are in use. On PUT, send the provider’s current fields with the new `name`. Omitting `name` from the replacement restores the ID as the display label. Changing the provider’s `id` or deleting it while it has models attached returns 409.

When a custom provider or inline model endpoint contains a query string, management responses return the `api_base` up to the path and set `has_url_query: true`. To preserve the stored query, send that same `api_base` and flag back on PUT. To replace or remove the query, omit the flag and supply the full desired `api_base`. MCP endpoint URLs reject query strings.

A successful save persists the resource and activates it for new requests. In-flight requests finish with the configuration they started with. A validation error leaves both the database and the active configuration intact. For an invalid model endpoint, the error identifies the problem and omits credentials and query values.

### Model suggestions

`GET /console/api/v1/provider-catalog` returns the bundled offline suggestions for Anthropic, DeepSeek, Google and OpenAI as an array of `{id, name, doc, key_env, apis, models}` objects and requires a session when a console password is set. You can also enter any unlisted upstream model ID directly, and optionally set `"type": "chat"` or `"type": "embedding"` on models (or `"apis": [...]` on custom providers). Configured models, credentials and upstream routing are managed separately.

### Request history and settings

SQLite records one row when an LLM or MCP client request finishes, including rejected requests and interrupted streams. Model retries contribute to the same row. An LLM row carries the public model, client protocol, upstream protocol and status (when dispatched), structured error code and bounded diagnostic detail (≤512 bytes) on failure, and known token usage. Missing usage is `null`, and a measured zero is `0`. An MCP row carries the service, method, and permitted tool name when known. A tool that returns `isError: true` has `outcome: "tool_error"` even when its HTTP status is 200. The log stores metadata only, never request/response bodies or credentials.

| Local management request | Result |
|---|---|
| `GET /console/api/v1/logs` | Newest IDs first, 50 rows by default. Use `kind=model` or `kind=mcp`, `limit=1` to `200`, and `before=<last-id>` for the next page. |
| `GET /console/api/v1/logs/summary` | `requests`, `requests_with_usage`, and the sum of known `total_tokens` in the retention window. Accepts the same `kind` filter. |
| `GET /console/api/v1/usage/agents` | Incrementally archives local agent sessions (`claude-code`, `codex`, `antigravity`, `opencode`, `cline`, `openclaw`, `deepseek-harness`) into SQLite and returns usage and cost across retained history, accepting `window=7d\|30d\|month\|all`, optional `agent`, and `utc_offset_minutes`. |
| `GET /console/api/v1/usage/gateway` | Durable hourly gateway API usage and cost report (persists across `logs` retention pruning), accepting `window=7d\|30d\|month\|all` and `utc_offset_minutes`. |
| `GET /console/api/v1/settings` | Current `log_retention_days`, 7 by default. |
| `PUT /console/api/v1/settings` | Accepts `{"log_retention_days":14}`. Choose a positive whole number of days. Shortening retention deletes expired rows immediately. |
| `GET /console/api/v1/agents` | Lists detection and connection status for supported local agents (`claude-code`, `codex`, `antigravity`, `opencode`). |
| `POST /console/api/v1/agents/{id}/preview` | Renders masked preview files for connecting an agent with `{"key_id":"default","model":"…","sync_model":true,"mcps":["…"]}`. |
| `POST /console/api/v1/agents/{id}/connect` | Writes gateway model routing and Streamable HTTP MCP entries into the agent's local config after saving a restore snapshot. |
| `POST /console/api/v1/agents/{id}/disconnect` | Restores pre-OpenLynx configuration values for that agent and removes the snapshot. |
| `POST /console/api/v1/protocol-test` | Sends a minimal loopback test request (`{"protocol":"…","target":"…","key_id":"…"}`) and returns the masked request and response body. |

For example, `curl -sS 'http://127.0.0.1:19530/console/api/v1/logs?kind=mcp&limit=10'` retrieves the ten most recent MCP requests. Retention runs on startup and hourly while the gateway is running. Queries always apply the current retention window. To try this development build alongside an earlier SQLite schema, start it with a fresh path such as `openlynx --database ./openlynx-dev.db`.

If SQLite fails to write a request record, the gateway reports the failure in its process log. History and summary requests then return HTTP 503 for the rest of that run because the retained history is incomplete.

## Single-model quick start

With `DEEPSEEK_API_KEY` set in your environment, start the gateway in the foreground. Clients use `deepseek-flash` as the model name.

```sh
openlynx --model deepseek/deepseek-flash
```

For a custom model, set `OPENLYNX_API_KEY` to the upstream key and supply the full endpoint, including its protocol path. Both `my-chat` and `openlynx/my-chat` expose the model as `my-chat`.

```sh
openlynx --model my-chat --api-base https://llm.example.com/v1/messages
```

Quick mode reads the upstream credential from the provider's declared environment variable, or from `OPENLYNX_API_KEY` when the provider has no declared variable. The selected variable must be set and nonempty. Clients use `OPENLYNX_CLIENT_KEY` if set, or the temporary key displayed in the terminal at startup. As in YAML mode, the model and health APIs listen at `127.0.0.1:19530`. Use `--listen` to change the address and Ctrl-C to stop.

The `serve` subcommand is optional. The `--model`, `--config`, and `--database` options are mutually exclusive. Both `--model` and `--config` serve only the gateway and return 404 for console paths. Use `openlynx serve --help` for all startup options.

## Find the client endpoints

In SQLite mode, opening `/` locally returns a temporary redirect (307) to `/console/` and uses the console's normal login flow. With `--config` or `--model`, `GET /` returns a public JSON index. `HEAD /` returns the same status and headers with an empty body in all three modes.

For example, a YAML file with a custom embedding endpoint produces this index on the default listener.

```json
{
  "origin": "http://127.0.0.1:19530",
  "endpoints": {
    "models": "/v1/models",
    "embedding": { "embeddings": { "path": "/v1/embeddings" } }
  }
}
```

Append a path to `origin` for a full request URL. An OpenAI SDK uses `<origin>/v1` as its base URL. The index groups protocols by the workloads the configuration can route. For Gemini chat, `generate-content.stream` holds the separate streaming path. Clients can append `?alt=sse` or use the path directly. YAML with MCP services also lists `/mcp/{id}`. Calling the model or MCP APIs requires a client key.

Interactive startup prints a mode-specific connection summary once (mode header, active model/MCP counts or model ID, complete local endpoint URLs including the actual port, and client authentication status or temporary key), and defaults terminal logging to `WARN`/`ERROR` unless `RUST_LOG` is set. A wildcard listener displays the loopback address for its IP family. For an HTTPS reverse proxy, set `OPENLYNX_PUBLIC_ORIGIN=https://gateway.example.com` on the gateway process to advertise its external origin in the JSON. Use a scheme, host and optional port. By default the gateway uses HTTP and the request authority. Client-supplied forwarding headers do not determine the origin.

## Built-in providers

YAML and `--model` use the same offline catalog. The provider ID comes before the first slash. For example, `openlynx --model openai/gpt-5.4-mini` exposes `gpt-5.4-mini` to clients and sends that same ID to OpenAI.

| Provider ID | Upstream key for `--model` | Chat APIs (first is the conversion default) | Embeddings | Decision APIs |
|---|---|---|---|---|
| `deepseek` | `DEEPSEEK_API_KEY` | Chat Completions, Responses, Messages | — | — |
| `openai` | `OPENAI_API_KEY` | Responses, Chat Completions | Yes | Decisions |
| `anthropic` | `ANTHROPIC_API_KEY` | Messages, Chat Completions | — | — |
| `google` | `GOOGLE_API_KEY` | Interactions, Gemini generateContent, Chat Completions | Yes | Gemini Decisions |
| `xai`, `mistral`, `groq`, `cohere`, `openrouter`, `togetherai`, `alibaba(-cn)`, `moonshotai(-cn)`, `zhipuai`, `zai`, `minimax(-cn)`, `siliconflow(-cn)` | `<PROVIDER>_API_KEY` (see catalog) | Chat Completions / Responses / Messages | Yes (selected providers) | — |

The gateway selects the matching chat API when available. Otherwise it converts the request to the first listed chat API when the request can be represented. Embedding requests go directly to the embeddings endpoint. The provider determines which operations a particular model accepts, so you can configure model names released after the bundled catalog snapshot. [models.dev](https://models.dev) · [OpenAI Responses](https://developers.openai.com/api/reference/resources/responses/methods/create) · [Anthropic's OpenAI compatibility guide](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk)

For `google`, Interactions requests use `/v1beta/interactions` and native Gemini generateContent requests use the model-qualified generateContent or streamGenerateContent endpoint. OpenAI-compatible chat and embedding requests use Google's `/v1beta/openai/` endpoints. [Gemini API](https://ai.google.dev/api/generate-content) · [Google's OpenAI compatibility guide](https://ai.google.dev/gemini-api/docs/openai)

## YAML gateway

Save this as `gateway.yaml` to expose a custom model through a complete upstream Messages endpoint.

```yaml
models:
  - id: openlynx/my-chat
    api_base: https://llm.example.com/gateway/v1/messages
    api_key: env.MY_CHAT_API_KEY
```

Set `MY_CHAT_API_KEY` and run `openlynx serve --config gateway.yaml`. The gateway reads the file once and binds to `127.0.0.1:19530`. Use `--listen` to change the address. Models, MCP services and health endpoints share this listener. Console and management paths return 404.

To supply client keys, list each `id` and `key` under `keys`. Every listed key can access every configured model and MCP service. Each service controls which tools are available. A whole scalar such as `env.MY_CHAT_API_KEY` reads that environment variable at startup. Missing or empty references fail startup.

When `keys` is omitted or empty, the gateway uses `OPENLYNX_CLIENT_KEY` if set. Client keys must consist of one or more printable, non-whitespace ASCII characters. If neither source supplies a key, the gateway generates one in memory and displays it once on the terminal when startup succeeds. It expires when the process exits. If both standard output and standard error are redirected, startup requires YAML `keys` or `OPENLYNX_CLIENT_KEY`.

In your client shell, set `OPENLYNX_CLIENT_KEY` to a configured key or the temporary key shown at startup, then run the following command.

```sh
curl http://127.0.0.1:19530/v1/models \
  -H "Authorization: Bearer $OPENLYNX_CLIENT_KEY"
```

Clients send `my-chat` as the model name. A bare ID such as `my-chat` also declares a custom model. Supply the complete `api_base` ending in `/chat/completions`, `/responses`, `/messages`, `/interactions`, `/embeddings`, `/systemone`, `/decisions`, or `/models/<upstream-model>:generateContent`. The gateway preserves the URL prefix and query. For Gemini, put the actual upstream model in the URL and leave `alt` to the gateway. It selects the streaming method and adds `alt=sse` for stream requests. Distinct configured IDs must resolve to distinct public names.

To use a built-in provider from YAML, declare its `id` and `api_key` under `providers` (plus `api_base` for configurable built-in providers such as `azure`, or optionally `api_base` for `google-vertex` and `amazon-bedrock` when overriding the default Express Mode or `us-east-1` endpoint), then add a model such as `deepseek/deepseek-flash`, `azure/gpt-5.2`, `google-vertex/gemini-3-flash-preview`, or `amazon-bedrock/openai.gpt-5.4` under `models` (with an optional `alias` to expose a different public client model name). For single-model CLI startup on configurable built-in providers, pass `--api-base` (for example `openlynx --model azure/gpt-5.2 --api-base https://<resource>.services.ai.azure.com` with `AZURE_API_KEY`, `openlynx --model google-vertex/gemini-3-flash-preview` with `GOOGLE_CLOUD_API_KEY`, or `openlynx --model amazon-bedrock/openai.gpt-5.4` with `AWS_BEARER_TOKEN_BEDROCK`). The YAML key can reference any environment variable. [Complete YAML example](openlynx.yaml)

### Share a custom provider across models

```yaml
providers:
  - id: lab
    name: Research Lab    # Optional display name
    api_base: https://llm.example.com/v1/messages
    api_key: env.LAB_API_KEY
models:
  - id: lab/fast
  - id: lab/team/pro
```

Clients request `fast` or `team/pro`. OpenLynx sends the same model name to the upstream Messages endpoint with `x-api-key: <key>`. In YAML, write the full upstream URL, including the protocol path. The optional `name` supplies the console label. When omitted, the label defaults to `id`. Models always reference the provider by its ID.

Public model names must be unique across providers. Choose a provider ID starting with a lowercase ASCII letter or digit, followed by lowercase ASCII letters, digits, dots, underscores or hyphens. Built-in IDs and `openlynx` are reserved. YAML treats values starting with `env.` as environment references, so use a spelling such as `env-prod` for a literal ID. Named custom providers are available in SQLite and YAML modes.

Each endpoint authenticates using its protocol's standard credential header: OpenAI-compatible endpoints use `Authorization: Bearer`, Messages uses `x-api-key`, and Generate Content and Interactions use `x-goog-api-key`. A named Gemini provider can use `/models/{model}:generateContent` to route each configured model to its own upstream URL. A literal model in that URL pins the upstream target.

### MCP services

The following file serves a single MCP service. You can add `models` to the same file.

```yaml
mcps:
  - id: docs
    url: https://tools.example.com/mcp
    api_key: env.DOCS_MCP_TOKEN
    allowed_tools: [search, read]
```

Point your MCP client at `http://127.0.0.1:19530/mcp/docs` and send the gateway client key in `Authorization: Bearer <key>`. Use `url` (with optional `api_key`) for remote Streamable HTTP upstreams, or `command` (with optional `args`, `env`, and `cwd`) for local `stdio` servers. Each service requires a nonempty list of exact tool names. `tools/list` shows only those tools, and a `tools/call` outside the list returns HTTP 403. The gateway supports the stateless protocol revision `2026-07-28`. [MCP protocol and transport](rust-mcp.md)

## Listener and capacity

All startup modes default to `127.0.0.1:19530`. Set `--listen HOST:PORT` or `OPENLYNX_LISTEN` to change it. `--concurrency N` or `OPENLYNX_CONCURRENCY` sets the shared limit on in-flight gateway requests (default 64). Responses hold their slot through streaming. `OPENLYNX_DATABASE` selects a SQLite path in the same way as `--database PATH`.

[Build and test the gateway](../testing/README.md) · [Database schema](../database/schema.md)
