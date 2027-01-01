# OpenLynx SQLite schema

## SQLite gateway, schema version 7

`openlynx [serve]` opens `~/.openlynx/data/openlynx.db` or the file given by `--database PATH`. One gateway owns the file. It creates nine SQLite `STRICT` tables, sets `PRAGMA application_id = 0x4F4C5958` and `PRAGMA user_version = 7`, and verifies the identity, tables and indexes on reopen. Existing schema version 1 through version 6 databases are upgraded in place to version 7 inside an exclusive transaction while preserving all rows (migrating v1 `mcps` for `stdio` fields, converting legacy `logs.kind = 'llm'` rows to `'model'`, adding `logs.cache_read_tokens` and `logs.cache_write_tokens`, backfilling `usage_hourly` from existing `logs`, creating `agent_usage_sources` and `agent_usage_hourly` with `CHECK (length(trim(agent)) > 0)`, relaxing v5's fixed 4-agent check constraint, and adding `logs.upstream_protocol`, `logs.upstream_status`, `logs.error_code`, and `logs.error_detail`). For databases from earlier development builds, select a fresh path with `--database`. [Schema and storage code](../../crates/openlynx-control/src/personal.rs)

The four resource tables use the configured resource ID as a `TEXT PRIMARY KEY`.

| Table | Other columns | Stored values |
|---|---|---|
| `providers` | `api_key TEXT NOT NULL`, `api_base TEXT`, `name TEXT`, `apis TEXT` | Literal upstream key, complete custom primary endpoint, optional custom display name and optional JSON array of enabled wire APIs |
| `models` | `api_base TEXT`, `api_key TEXT`, `alias TEXT`, `type TEXT` | Nullable complete endpoint and upstream key for a custom model, optional public client model alias and optional explicit model type (`chat`, `embedding` or `decision`) |
| `mcps` | `url TEXT`, `api_key TEXT`, `command TEXT`, `args TEXT`, `env TEXT`, `cwd TEXT`, `allowed_tools TEXT NOT NULL` | Either a Streamable HTTP endpoint (`url` + optional `api_key`) or a local `stdio` command (`command`, optional JSON array `args`, optional JSON object `env`, optional absolute `cwd`), plus a JSON array of permitted tool names |
| `keys` | `secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)` | Client key value, available for copying in the local console |

Fixed built-in providers store NULL in `api_base`, `apis` and `name`; configurable built-in providers (such as `azure`, `google-vertex`, and `amazon-bedrock`) store their configured resource or endpoint URL in `api_base` when supplied. Custom providers authenticate using each selected protocol's standard credential header (`Authorization: Bearer` for OpenAI-compatible protocols and `systemone`, `x-api-key` for Messages, and `x-goog-api-key` for Generate Content, Interactions and Gemini Decisions), and may store a JSON array of wire API identifiers in `apis` (such as `["chat-completions","embeddings"]`) when multiple protocols share the same base URL. Models reference `providers.id`, so changing `providers.name` preserves their bindings.

The first transaction creates the schema and saves the generated default client key. The database and its backups contain both client keys and upstream credentials in plaintext. Restrict access to these files to the gateway owner. The gateway compiles client keys into an in-memory authentication index when it activates the configuration. [Local resource API](../standalone/rust-serve.md#managing-resources)

`logs` stores one row per finished gateway request. Resource edits preserve log history, including the names used at the time of the request.

| Column | Type and meaning |
|---|---|
| `id` | `INTEGER PRIMARY KEY AUTOINCREMENT`, also the pagination cursor |
| `kind` | `TEXT NOT NULL`, `model` or `mcp` |
| `timestamp_ms`, `duration_ms` | `INTEGER NOT NULL`, Unix completion time and elapsed milliseconds |
| `status`, `outcome` | `INTEGER NOT NULL` HTTP status (0 before headers) and `TEXT NOT NULL` final result |
| `model`, `protocol`, `usage_state` | Nullable `TEXT`, public model, client protocol and token observation state |
| `input_tokens`, `output_tokens`, `total_tokens` | Nullable `INTEGER`, known nonnegative token counts |
| `cache_read_tokens`, `cache_write_tokens` | Nullable `INTEGER`, known nonnegative prompt cache read and write token counts |
| `service`, `method`, `tool` | Nullable `TEXT`, MCP service, RPC method and permitted tool name |
| `upstream_protocol`, `upstream_status` | Nullable `TEXT` and `INTEGER`, selected upstream wire protocol and HTTP status returned by the upstream |
| `error_code`, `error_detail` | Nullable `TEXT`, structured failure category and bounded (≤512 bytes) safe diagnostic reason |

`usage_hourly` stores durable write-time hourly rollups keyed by `(hour_ms, kind, model)` (`requests`, `succeeded`, `requests_with_usage`, `input_tokens`, `output_tokens`, `total_tokens`, `cache_read_tokens`, `cache_write_tokens`) updated in the same transaction as `logs` inserts. Unattributed `model` log entries (`model IS NULL`) are omitted from `usage_hourly`. Pruning expired `logs` rows leaves `usage_hourly` intact for long-term gateway usage analytics.

`agent_usage_sources` tracks incremental file fingerprints (`source_key`, `agent`, `mtime_ns`, `size_bytes`, `wal_mtime_ns`, `wal_size_bytes`, `parser_version`, `sessions`) for local coding agent session files. `agent_usage_hourly` (indexed by `agent_usage_hourly_hour` on `hour_ms`) stores per-source hourly token buckets (`turns`, `uncached_input_tokens`, `cache_read_tokens`, `cache_write_tokens`, `output_tokens`, `stored_cost_nanos`) keyed by `(source_key, hour_ms, model, provider_hint, claim_session)`. Active files replace only their own buckets when modified, while deleted external session files retain their archived rows permanently.

`logs_timestamp` indexes expiry by `timestamp_ms`. `logs_kind_id` indexes `(kind, id)` for filtered pages. The summary aggregates retained rows directly. `settings` stores one row with `id INTEGER PRIMARY KEY CHECK (id = 1)`. Its `log_retention_days INTEGER NOT NULL DEFAULT 7` holds a positive number of days. Saving the retention period prunes expired logs in the same transaction. [Request history and settings](../standalone/rust-serve.md#request-history-and-settings)

`settings.console_password_hash TEXT` is either NULL (local passwordless access) or a salted Argon2id hash. The gateway keeps browser sessions in memory. Password changes use a dedicated operation, and the settings API exposes only the retention period. [Console password](../standalone/rust-serve.md#console-password)
