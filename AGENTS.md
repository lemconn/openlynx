# OpenLynx AI Gateway

OpenLynx is a Rust workspace for a lightweight, self-hosted LLM and MCP gateway. The root package assembles the modules into the gateway executable. Read [the architecture](docs/design/architecture.md) before changing a module boundary.

| Location | Responsibility |
|---|---|
| `src/` | CLI, listener, generation activation, management API and console |
| `crates/openlynx-kernel/` | Candidate, generation, lease, component lifecycle, retirement and shutdown |
| `crates/openlynx-config/`, `crates/openlynx-provider/` | Gateway configuration compilation and offline provider catalog |
| `crates/openlynx-control/` | Local SQLite storage, resources, keys, logs and settings |
| `crates/openlynx-connect/` | Local coding agent discovery, non-destructive config sync and restore |
| `crates/openlynx-usage/` | Offline local agent session usage parsing, pricing and gateway hourly aggregation |
| `crates/openlynx-{protocol,codec}/` | Wire types, SSE framing, neutral IR and protocol codecs |
| `crates/openlynx-{model,mcp}/` | Model data-plane execution and MCP tools |
| `crates/openlynx-{authn,authz,balance,limit}/` | Reusable authentication, authorization, selection and admission |
| `console/` | Modular React and TypeScript source (`src/{app,shared,ui,modules,styles}`) for the embedded web console |
| `tests/acceptance/`, `tests/*.rs` | TypeScript process and browser acceptance, Rust YAML routing and Unix terminal tests |

## Working in this repository

- Follow the microkernel and modular composition model: `openlynx-kernel` owns only generic generation, lease, component lifecycle and retirement invariants with zero workload knowledge. Implement protocols, providers, routing, limits, storage and transports (such as LLM, MCP or future agent protocols) as independent modules composed by `src/`, keeping provider adapters and protocol code independent of HTTP administration and storage.
- Practice deliberate restraint: keep the gateway lightweight and self-hosted. Keep edits focused, avoid speculative abstractions, keep configuration schemas and console UI minimal with sensible defaults, reuse existing workspace crates before adding dependencies, and bound runtime memory, streams and child processes with on-demand startup and deterministic cleanup.
- Treat SQLite, YAML and one-model startup as three entry points into the same runtime. Only SQLite mode mounts the management console.
- Use English for default UI and API values. Provide localized alternatives explicitly. Update English and Chinese user guides together when changing a public contract.
- `console/dist/` is generated. Change its source in `console/src/`. Use a frozen frontend lockfile.

## Verification

Build the console with `make console` before working on the root binary. Run the affected Rust package tests with `cargo test --locked -p <package>`, then `cargo check --locked -p <package> --all-targets`. For console changes, run its lint and build scripts and the browser acceptance suite. Use `make check`, `make test` and `make smoke` for workspace-wide changes. [Testing guide](docs/testing/README.md)

For a change to SQLite tables, columns, indexes or migrations, update `docs/database/schema.md` and the storage tests. Check creation, reopen, validation and upgrades across supported database schema versions. The schema source lives in `crates/openlynx-control/src/personal.rs`.

## Releases

Follow [the release runbook](docs/release.md). The Rust workspace owns the binary version. Release packaging builds the frontend first and embeds its assets. Record new release notes on the new GitHub Release. Keep historical releases, attachments, and tags intact.
