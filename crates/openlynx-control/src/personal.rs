//! SQLite persistence for the personal gateway.
pub mod activity;
pub mod password;
pub mod resources;

use crate::Error;
use openlynx_config::gateway::{
    Api, MAX_CONFIG_BYTES, Mcp, McpTransport, Model, ModelType, Provider, StoredConfig,
    validate_client_key,
};
use sqlx::{
    Connection, Sqlite, SqliteConnection, Transaction,
    sqlite::{SqliteConnectOptions, SqliteLockingMode, SqliteSynchronous},
};
use std::{collections::BTreeMap, fs, io, path::Path, time::Duration};

const APPLICATION_ID: i64 = 0x4f4c5958; // OLYX
const VERSION: i64 = 7;
const SCHEMA_V1: [&str; 8] = [
    "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
    "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
    "CREATE TABLE mcps (
    id TEXT PRIMARY KEY, url TEXT NOT NULL, api_key TEXT, allowed_tools TEXT NOT NULL
) STRICT",
    "CREATE TABLE keys (
    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)
) STRICT",
    "CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('llm', 'mcp')),
    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,
    model TEXT, protocol TEXT, usage_state TEXT,
    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT
) STRICT",
    "CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),
    console_password_hash TEXT
) STRICT",
    "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
    "CREATE INDEX logs_kind_id ON logs(kind, id)",
];
const SCHEMA_V2: [&str; 8] = [
    SCHEMA_V1[0],
    SCHEMA_V1[1],
    "CREATE TABLE mcps (
    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,
    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,
    CHECK (
        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)
        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)
    )
) STRICT",
    SCHEMA_V1[3],
    SCHEMA_V1[4],
    SCHEMA_V1[5],
    SCHEMA_V1[6],
    SCHEMA_V1[7],
];
const SCHEMA_V3: [&str; 8] = [
    SCHEMA_V2[0],
    SCHEMA_V2[1],
    SCHEMA_V2[2],
    SCHEMA_V2[3],
    "CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),
    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,
    model TEXT, protocol TEXT, usage_state TEXT,
    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT
) STRICT",
    SCHEMA_V2[5],
    SCHEMA_V2[6],
    SCHEMA_V2[7],
];
const SCHEMA_V4: [&str; 9] = [
    SCHEMA_V3[0],
    SCHEMA_V3[1],
    SCHEMA_V3[2],
    SCHEMA_V3[3],
    "CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),
    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,
    model TEXT, protocol TEXT, usage_state TEXT,
    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0),
    cache_read_tokens INTEGER CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER CHECK (cache_write_tokens >= 0),
    service TEXT, method TEXT, tool TEXT
) STRICT",
    SCHEMA_V3[5],
    "CREATE TABLE usage_hourly (
    hour_ms INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),
    model TEXT NOT NULL,
    requests INTEGER NOT NULL CHECK (requests >= 0),
    succeeded INTEGER NOT NULL CHECK (succeeded >= 0),
    requests_with_usage INTEGER NOT NULL CHECK (requests_with_usage >= 0),
    input_tokens INTEGER NOT NULL CHECK (input_tokens >= 0),
    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),
    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),
    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),
    PRIMARY KEY (hour_ms, kind, model)
) STRICT",
    SCHEMA_V3[6],
    SCHEMA_V3[7],
];
const SCHEMA_V5: [&str; 12] = [
    SCHEMA_V4[0],
    SCHEMA_V4[1],
    SCHEMA_V4[2],
    SCHEMA_V4[3],
    SCHEMA_V4[4],
    SCHEMA_V4[5],
    SCHEMA_V4[6],
    "CREATE TABLE agent_usage_sources (
    source_key TEXT PRIMARY KEY,
    agent TEXT NOT NULL CHECK (agent IN ('claude-code', 'codex', 'antigravity', 'opencode')),
    mtime_ns INTEGER NOT NULL CHECK (mtime_ns >= 0),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    wal_mtime_ns INTEGER NOT NULL CHECK (wal_mtime_ns >= 0),
    wal_size_bytes INTEGER NOT NULL CHECK (wal_size_bytes >= 0),
    parser_version INTEGER NOT NULL CHECK (parser_version >= 1),
    sessions TEXT NOT NULL
) STRICT",
    "CREATE TABLE agent_usage_hourly (
    source_key TEXT NOT NULL,
    hour_ms INTEGER NOT NULL,
    agent TEXT NOT NULL CHECK (agent IN ('claude-code', 'codex', 'antigravity', 'opencode')),
    model TEXT NOT NULL,
    provider_hint TEXT NOT NULL,
    claim_session TEXT NOT NULL,
    turns INTEGER NOT NULL CHECK (turns >= 0),
    uncached_input_tokens INTEGER NOT NULL CHECK (uncached_input_tokens >= 0),
    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),
    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),
    stored_cost_nanos INTEGER NOT NULL CHECK (stored_cost_nanos >= 0),
    PRIMARY KEY (source_key, hour_ms, model, provider_hint, claim_session)
) STRICT",
    SCHEMA_V4[7],
    SCHEMA_V4[8],
    "CREATE INDEX agent_usage_hourly_hour ON agent_usage_hourly(hour_ms)",
];
const SCHEMA_V6: [&str; 12] = [
    SCHEMA_V4[0],
    SCHEMA_V4[1],
    SCHEMA_V4[2],
    SCHEMA_V4[3],
    SCHEMA_V4[4],
    SCHEMA_V4[5],
    SCHEMA_V4[6],
    "CREATE TABLE agent_usage_sources (
    source_key TEXT PRIMARY KEY,
    agent TEXT NOT NULL CHECK (length(trim(agent)) > 0),
    mtime_ns INTEGER NOT NULL CHECK (mtime_ns >= 0),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    wal_mtime_ns INTEGER NOT NULL CHECK (wal_mtime_ns >= 0),
    wal_size_bytes INTEGER NOT NULL CHECK (wal_size_bytes >= 0),
    parser_version INTEGER NOT NULL CHECK (parser_version >= 1),
    sessions TEXT NOT NULL
) STRICT",
    "CREATE TABLE agent_usage_hourly (
    source_key TEXT NOT NULL,
    hour_ms INTEGER NOT NULL,
    agent TEXT NOT NULL CHECK (length(trim(agent)) > 0),
    model TEXT NOT NULL,
    provider_hint TEXT NOT NULL,
    claim_session TEXT NOT NULL,
    turns INTEGER NOT NULL CHECK (turns >= 0),
    uncached_input_tokens INTEGER NOT NULL CHECK (uncached_input_tokens >= 0),
    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),
    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),
    stored_cost_nanos INTEGER NOT NULL CHECK (stored_cost_nanos >= 0),
    PRIMARY KEY (source_key, hour_ms, model, provider_hint, claim_session)
) STRICT",
    SCHEMA_V4[7],
    SCHEMA_V4[8],
    "CREATE INDEX agent_usage_hourly_hour ON agent_usage_hourly(hour_ms)",
];
const SCHEMA: [&str; 12] = [
    SCHEMA_V6[0],
    SCHEMA_V6[1],
    SCHEMA_V6[2],
    SCHEMA_V6[3],
    "CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),
    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,
    model TEXT, protocol TEXT, usage_state TEXT,
    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0),
    cache_read_tokens INTEGER CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER CHECK (cache_write_tokens >= 0),
    service TEXT, method TEXT, tool TEXT,
    upstream_protocol TEXT,
    upstream_status INTEGER CHECK (upstream_status BETWEEN 0 AND 65535),
    error_code TEXT,
    error_detail TEXT CHECK (error_detail IS NULL OR octet_length(error_detail) <= 512)
) STRICT",
    SCHEMA_V6[5],
    SCHEMA_V6[6],
    SCHEMA_V6[7],
    SCHEMA_V6[8],
    SCHEMA_V6[9],
    SCHEMA_V6[10],
    SCHEMA_V6[11],
];

pub struct Store {
    db: SqliteConnection,
    // A canceled commit can already be durable. Only close/reopen may reconcile it.
    write_pending: bool,
}

impl Store {
    pub async fn open(path: &Path, generate_key: impl FnOnce() -> String) -> Result<Self, Error> {
        Self::open_with(path, Some(generate_key)).await
    }

    /// Acquire an initialized database. Offline password changes upgrade older schemas in their own transaction.
    pub async fn open_existing(path: &Path) -> Result<Self, Error> {
        Self::open_with(path, None::<fn() -> String>).await
    }

    async fn open_with(
        path: &Path,
        generate_key: Option<impl FnOnce() -> String>,
    ) -> Result<Self, Error> {
        let name = path.to_str().ok_or(Error::Storage)?;
        #[cfg(windows)]
        let network_or_device = matches!(path.components().next(),
            Some(std::path::Component::Prefix(prefix)) if !matches!(prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
        #[cfg(not(windows))]
        let network_or_device = name.starts_with("//") || name.starts_with(r"\\");
        if name.is_empty()
            || name == ":memory:"
            || name.starts_with("file:")
            || name.starts_with("sqlite:")
            || name.contains("://")
            || network_or_device
        {
            return Err(Error::Storage);
        }
        let empty = if generate_key.is_some() {
            prepare_file(path)?
        } else {
            if private_metadata(path).map_err(|_| Error::Storage)?.len() == 0 {
                return Err(Error::Schema);
            }
            false
        };
        let options = SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(Duration::from_millis(150))
            .pragma("trusted_schema", "OFF");
        if !empty {
            // Inspect the main file without journal recovery or creating WAL sidecars on a foreign DB.
            let mut probe =
                SqliteConnection::connect_with(&options.clone().immutable(true).read_only(true))
                    .await
                    .map_err(|_| Error::Schema)?;
            let schema = inspect_schema(&mut probe).await;
            probe.close().await.map_err(|_| Error::Storage)?;
            if schema?.is_none() {
                return Err(Error::Schema);
            }
        }
        prepare_sidecars(path)?;
        // An existing WAL database needs exclusive mode before its first read.
        let options = if empty {
            options
        } else {
            options.locking_mode(SqliteLockingMode::Exclusive)
        };
        let options = options.synchronous(SqliteSynchronous::Full);
        #[cfg(windows)]
        let options = options.journal_mode(sqlx::sqlite::SqliteJournalMode::Truncate);
        let mut db = SqliteConnection::connect_with(&options)
            .await
            .map_err(opening_error)?;
        match initialize(&mut db, empty, generate_key).await {
            Ok(()) => Ok(Self {
                db,
                write_pending: false,
            }),
            Err(error) => {
                db.close().await.map_err(|_| Error::Storage)?;
                Err(error)
            }
        }
    }

    fn ensure_ready(&self) -> Result<(), Error> {
        if self.write_pending {
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }

    pub async fn load(&mut self) -> Result<StoredConfig, Error> {
        self.ensure_ready()?;
        read(&mut self.db).await
    }

    pub async fn save(&mut self, state: &StoredConfig) -> Result<(), Error> {
        self.ensure_ready()?;
        state.compile().map_err(|_| Error::Invalid)?;
        self.write_pending = true;
        let result = replace(&mut self.db, state).await;
        self.write_pending = matches!(result, Err(Error::OutcomeUnknown));
        result
    }

    async fn update_text_setting(
        &mut self,
        statement: &'static str,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let mut tx = self
            .db
            .begin_with("BEGIN EXCLUSIVE")
            .await
            .map_err(|_| Error::Storage)?;
        inspect_schema(&mut tx).await?.ok_or(Error::Schema)?;
        let result = sqlx::query(statement)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
        if result.rows_affected() != 1 {
            return Err(Error::Schema);
        }
        self.write_pending = true;
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.write_pending = false;
        Ok(())
    }

    pub async fn close(self) -> Result<(), Error> {
        self.db.close().await.map_err(|_| Error::Storage)
    }
}

fn opening_error(error: sqlx::Error) -> Error {
    let code = error
        .as_database_error()
        .and_then(|error| error.code())
        .and_then(|code| code.parse::<i32>().ok());
    // The low byte of an extended SQLite error holds its primary code (BUSY = 5, LOCKED = 6).
    match code.map(|code| code & 0xff) {
        Some(5 | 6) => Error::Busy,
        _ => Error::Storage,
    }
}

fn prepare_file(path: &Path) -> Result<bool, Error> {
    #[cfg(windows)]
    let created = crate::private_file::create_private(path);
    #[cfg(not(windows))]
    let created = {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    };
    match created {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(Error::Storage),
    }
    Ok(private_metadata(path).map_err(|_| Error::Storage)?.len() == 0)
}

fn prepare_sidecars(path: &Path) -> Result<(), Error> {
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let sidecar = Path::new(&name);
        #[cfg(windows)]
        if suffix == "-journal" {
            // Windows journals inherit directory ACLs. Truncate and reuse this private file.
            prepare_file(sidecar)?;
            continue;
        }
        match private_metadata(sidecar) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Storage),
        }
    }
    Ok(())
}

fn private_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != rustix::process::geteuid().as_raw() || metadata.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        crate::private_file::check_private(&file)?;
    }
    Ok(metadata)
}

/// An empty, unbranded file has no schema version.
async fn inspect_schema(db: &mut SqliteConnection) -> Result<Option<i64>, Error> {
    // Full replacement must never discard an unknown column or rely on a missing constraint.
    let query = sqlx::query_as(
        "SELECT application_id, user_version, objects, matched_v1, matched_v2, matched_v3, matched_v4, matched_v5, matched_v6, matched_v7
         FROM pragma_application_id(), pragma_user_version(), (
            SELECT count(*) AS objects,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?1, ?2, ?3, ?4, ?5, ?6))
                       OR (type = 'index' AND sql IN (?7, ?8))
                ) AS matched_v1,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?9, ?10, ?11, ?12, ?13, ?14))
                       OR (type = 'index' AND sql IN (?15, ?16))
                ) AS matched_v2,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?17, ?18, ?19, ?20, ?21, ?22))
                       OR (type = 'index' AND sql IN (?23, ?24))
                ) AS matched_v3,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?25, ?26, ?27, ?28, ?29, ?30, ?31))
                       OR (type = 'index' AND sql IN (?32, ?33))
                ) AS matched_v4,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42))
                       OR (type = 'index' AND sql IN (?43, ?44, ?45))
                ) AS matched_v5,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?46, ?47, ?48, ?49, ?50, ?51, ?52, ?53, ?54))
                       OR (type = 'index' AND sql IN (?55, ?56, ?57))
                ) AS matched_v6,
                count(*) FILTER (
                    WHERE (type = 'table' AND sql IN (?58, ?59, ?60, ?61, ?62, ?63, ?64, ?65, ?66))
                       OR (type = 'index' AND sql IN (?67, ?68, ?69))
                ) AS matched_v7
            FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'
         )",
    );
    let identity: (i64, i64, i64, i64, i64, i64, i64, i64, i64, i64) = SCHEMA_V1
        .iter()
        .chain(SCHEMA_V2.iter())
        .chain(SCHEMA_V3.iter())
        .chain(SCHEMA_V4.iter())
        .chain(SCHEMA_V5.iter())
        .chain(SCHEMA_V6.iter())
        .chain(SCHEMA.iter())
        .fold(query, |query, ddl| query.bind(*ddl))
        .fetch_one(db)
        .await
        .map_err(|_| Error::Schema)?;
    match identity {
        (0, 0, 0, 0, 0, 0, 0, 0, 0, 0) => Ok(None),
        (APPLICATION_ID, 1, objects, matched_v1, _, _, _, _, _, _)
            if objects == SCHEMA_V1.len() as i64 && matched_v1 == objects =>
        {
            Ok(Some(1))
        }
        (APPLICATION_ID, 2, objects, _, matched_v2, _, _, _, _, _)
            if objects == SCHEMA_V2.len() as i64 && matched_v2 == objects =>
        {
            Ok(Some(2))
        }
        (APPLICATION_ID, 3, objects, _, _, matched_v3, _, _, _, _)
            if objects == SCHEMA_V3.len() as i64 && matched_v3 == objects =>
        {
            Ok(Some(3))
        }
        (APPLICATION_ID, 4, objects, _, _, _, matched_v4, _, _, _)
            if objects == SCHEMA_V4.len() as i64 && matched_v4 == objects =>
        {
            Ok(Some(4))
        }
        (APPLICATION_ID, 5, objects, _, _, _, _, matched_v5, _, _)
            if objects == SCHEMA_V5.len() as i64 && matched_v5 == objects =>
        {
            Ok(Some(5))
        }
        (APPLICATION_ID, 6, objects, _, _, _, _, _, matched_v6, _)
            if objects == SCHEMA_V6.len() as i64 && matched_v6 == objects =>
        {
            Ok(Some(6))
        }
        (APPLICATION_ID, VERSION, objects, _, _, _, _, _, _, matched_v7)
            if objects == SCHEMA.len() as i64 && matched_v7 == objects =>
        {
            Ok(Some(VERSION))
        }
        _ => Err(Error::Schema),
    }
}

async fn upgrade_mcps_v1_to_v2(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    let rows: Vec<(String, String, Option<String>, String)> =
        sqlx::query_as("SELECT id, url, api_key, allowed_tools FROM mcps ORDER BY rowid")
            .fetch_all(&mut **tx)
            .await
            .map_err(|_| Error::Schema)?;
    sqlx::query("DROP TABLE mcps")
        .execute(&mut **tx)
        .await
        .map_err(|_| Error::Storage)?;
    sqlx::query(SCHEMA[2])
        .execute(&mut **tx)
        .await
        .map_err(|_| Error::Storage)?;
    for (id, url, api_key, allowed_tools) in rows {
        let _: Vec<String> = serde_json::from_str(&allowed_tools).map_err(|_| Error::Schema)?;
        sqlx::query(
            "INSERT INTO mcps (id, url, api_key, command, args, env, cwd, allowed_tools)
             VALUES (?, ?, ?, NULL, NULL, NULL, NULL, ?)",
        )
        .bind(id)
        .bind(url)
        .bind(api_key)
        .bind(allowed_tools)
        .execute(&mut **tx)
        .await
        .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn upgrade_logs_to_v3(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    let has_sequence: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| Error::Schema)?;
    let old_seq: Option<i64> = if has_sequence > 0 {
        sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'logs'")
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| Error::Schema)?
    } else {
        None
    };

    for sql in [
        "DROP INDEX logs_timestamp",
        "DROP INDEX logs_kind_id",
        "ALTER TABLE logs RENAME TO logs_old",
        SCHEMA_V3[4],
        "INSERT INTO logs (
            id, kind, timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state, input_tokens, output_tokens, total_tokens,
            service, method, tool
        )
        SELECT
            id,
            CASE kind WHEN 'llm' THEN 'model' ELSE kind END,
            timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state, input_tokens, output_tokens, total_tokens,
            service, method, tool
        FROM logs_old
        ORDER BY id",
        "DROP TABLE logs_old",
    ] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }

    if let Some(seq) = old_seq {
        let updated =
            sqlx::query("UPDATE sqlite_sequence SET seq = MAX(seq, ?) WHERE name = 'logs'")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        if updated.rows_affected() == 0 {
            sqlx::query("INSERT INTO sqlite_sequence (name, seq) VALUES ('logs', ?)")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        }
    }

    for sql in [SCHEMA_V3[6], SCHEMA_V3[7]] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn upgrade_to_v4(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    let has_sequence: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| Error::Schema)?;
    let old_seq: Option<i64> = if has_sequence > 0 {
        sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'logs'")
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| Error::Schema)?
    } else {
        None
    };

    for sql in [
        "DROP INDEX logs_timestamp",
        "DROP INDEX logs_kind_id",
        "ALTER TABLE logs RENAME TO logs_old",
        SCHEMA_V4[4],
        "INSERT INTO logs (
            id, kind, timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state,
            input_tokens, output_tokens, total_tokens,
            cache_read_tokens, cache_write_tokens,
            service, method, tool
        )
        SELECT
            id, kind, timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state,
            input_tokens, output_tokens, total_tokens,
            NULL, NULL,
            service, method, tool
        FROM logs_old
        ORDER BY id",
        "DROP TABLE logs_old",
    ] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }

    if let Some(seq) = old_seq {
        let updated =
            sqlx::query("UPDATE sqlite_sequence SET seq = MAX(seq, ?) WHERE name = 'logs'")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        if updated.rows_affected() == 0 {
            sqlx::query("INSERT INTO sqlite_sequence (name, seq) VALUES ('logs', ?)")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        }
    }

    for sql in [
        SCHEMA_V4[6],
        "INSERT INTO usage_hourly (
            hour_ms, kind, model, requests, succeeded, requests_with_usage,
            input_tokens, output_tokens, total_tokens, cache_read_tokens, cache_write_tokens
        )
        SELECT
            (timestamp_ms - ((timestamp_ms % 3600000 + 3600000) % 3600000)) AS hour_ms,
            kind,
            COALESCE(CASE kind WHEN 'model' THEN model ELSE service END, ''),
            count(*),
            count(*) FILTER (WHERE outcome = 'complete'),
            count(total_tokens),
            COALESCE(sum(input_tokens), 0),
            COALESCE(sum(output_tokens), 0),
            COALESCE(sum(total_tokens), 0),
            COALESCE(sum(cache_read_tokens), 0),
            COALESCE(sum(cache_write_tokens), 0)
        FROM logs
        WHERE kind != 'model' OR (model IS NOT NULL AND trim(model) != '')
        GROUP BY 1, 2, 3",
        SCHEMA_V4[7],
        SCHEMA_V4[8],
    ] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn create_agent_usage_tables(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    for sql in [SCHEMA[7], SCHEMA[8], SCHEMA[11]] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn upgrade_v5_to_v6(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    for sql in [
        "DROP INDEX agent_usage_hourly_hour",
        "ALTER TABLE agent_usage_sources RENAME TO agent_usage_sources_old",
        "ALTER TABLE agent_usage_hourly RENAME TO agent_usage_hourly_old",
        SCHEMA[7],
        SCHEMA[8],
        "INSERT INTO agent_usage_sources (
            source_key, agent, mtime_ns, size_bytes, wal_mtime_ns, wal_size_bytes, parser_version, sessions
        )
        SELECT
            source_key, agent, mtime_ns, size_bytes, wal_mtime_ns, wal_size_bytes, parser_version, sessions
        FROM agent_usage_sources_old",
        "INSERT INTO agent_usage_hourly (
            source_key, hour_ms, agent, model, provider_hint, claim_session,
            turns, uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, stored_cost_nanos
        )
        SELECT
            source_key, hour_ms, agent, model, provider_hint, claim_session,
            turns, uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, stored_cost_nanos
        FROM agent_usage_hourly_old",
        "DROP TABLE agent_usage_hourly_old",
        "DROP TABLE agent_usage_sources_old",
        SCHEMA[11],
    ] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn upgrade_logs_to_v7(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    let has_sequence: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| Error::Schema)?;
    let old_seq: Option<i64> = if has_sequence > 0 {
        sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'logs'")
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| Error::Schema)?
    } else {
        None
    };

    for sql in [
        "DROP INDEX logs_timestamp",
        "DROP INDEX logs_kind_id",
        "ALTER TABLE logs RENAME TO logs_old",
        SCHEMA[4],
        "INSERT INTO logs (
            id, kind, timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state,
            input_tokens, output_tokens, total_tokens,
            cache_read_tokens, cache_write_tokens,
            service, method, tool,
            upstream_protocol, upstream_status, error_code, error_detail
        )
        SELECT
            id, kind, timestamp_ms, duration_ms, status, outcome,
            model, protocol, usage_state,
            input_tokens, output_tokens, total_tokens,
            cache_read_tokens, cache_write_tokens,
            service, method, tool,
            NULL, NULL, NULL, NULL
        FROM logs_old
        ORDER BY id",
        "DROP TABLE logs_old",
    ] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }

    if let Some(seq) = old_seq {
        let updated =
            sqlx::query("UPDATE sqlite_sequence SET seq = MAX(seq, ?) WHERE name = 'logs'")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        if updated.rows_affected() == 0 {
            sqlx::query("INSERT INTO sqlite_sequence (name, seq) VALUES ('logs', ?)")
                .bind(seq)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        }
    }

    for sql in [SCHEMA[9], SCHEMA[10]] {
        sqlx::query(sql)
            .execute(&mut **tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn finalize_upgrade(tx: &mut Transaction<'_, Sqlite>) -> Result<(), Error> {
    sqlx::query(&format!("PRAGMA user_version = {VERSION}"))
        .execute(&mut **tx)
        .await
        .map_err(|_| Error::Storage)?;
    if inspect_schema(tx).await? != Some(VERSION) {
        return Err(Error::Schema);
    }
    Ok(())
}

async fn initialize(
    db: &mut SqliteConnection,
    empty_file: bool,
    generate_key: Option<impl FnOnce() -> String>,
) -> Result<(), Error> {
    let mut tx = db
        .begin_with("BEGIN EXCLUSIVE")
        .await
        .map_err(opening_error)?;
    if empty_file {
        // Retain the new file's lock only after winning it, so competing starters release shared locks.
        sqlx::query("PRAGMA locking_mode = EXCLUSIVE")
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    match inspect_schema(&mut tx).await? {
        None if empty_file => {
            let application_id = format!("PRAGMA application_id = {APPLICATION_ID}");
            let version = format!("PRAGMA user_version = {VERSION}");
            for sql in SCHEMA.into_iter().chain([
                application_id.as_str(),
                version.as_str(),
                "INSERT INTO settings (id) VALUES (1)",
            ]) {
                sqlx::query(sql)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| Error::Storage)?;
            }
        }
        Some(1) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, false).await?;
            upgrade_mcps_v1_to_v2(&mut tx).await?;
            upgrade_logs_to_v3(&mut tx).await?;
            upgrade_to_v4(&mut tx).await?;
            create_agent_usage_tables(&mut tx).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(2) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, true).await?;
            upgrade_logs_to_v3(&mut tx).await?;
            upgrade_to_v4(&mut tx).await?;
            create_agent_usage_tables(&mut tx).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(3) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, true).await?;
            upgrade_to_v4(&mut tx).await?;
            create_agent_usage_tables(&mut tx).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(4) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, true).await?;
            create_agent_usage_tables(&mut tx).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(5) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, true).await?;
            upgrade_v5_to_v6(&mut tx).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(6) => {
            password::read(&mut tx).await?;
            check_size_budget(&mut tx, true).await?;
            upgrade_logs_to_v7(&mut tx).await?;
            finalize_upgrade(&mut tx).await?;
        }
        Some(VERSION) => {
            password::read(&mut tx).await?;
        }
        _ => return Err(Error::Schema),
    }
    if generate_key.is_some() {
        activity::prune(&mut tx).await?;
    } else {
        activity::retention(&mut tx).await?;
    }
    let mut state = read(&mut tx).await?;
    if state.keys.is_empty()
        && let Some(generate_key) = generate_key
    {
        let key = generate_key();
        validate_client_key(&key).map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT INTO keys (id, secret) VALUES ('default', ?)")
            .bind(&key)
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
        state.keys.insert("default".into(), key);
    }
    state.compile().map_err(|_| Error::Schema)?;
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

async fn check_size_budget(db: &mut SqliteConnection, v2_mcps: bool) -> Result<(), Error> {
    // octet_length reads SQLite record headers without materializing oversized text/blob cells.
    // Stop scanning once row envelopes alone exceed the budget, even if every field is empty.
    // A client key is a JSON map entry with four quotes and a colon.
    const MIN_KEY_OVERHEAD: i64 = 5;
    let mcp_size = if v2_mcps {
        "SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(url), 0) +
                coalesce(octet_length(api_key), 0) + coalesce(octet_length(command), 0) +
                coalesce(octet_length(args), 0) + coalesce(octet_length(env), 0) +
                coalesce(octet_length(cwd), 0) + coalesce(octet_length(allowed_tools), 0)
         FROM mcps"
    } else {
        "SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(url), 0) +
                coalesce(octet_length(api_key), 0) + coalesce(octet_length(allowed_tools), 0)
         FROM mcps"
    };
    let size_query = format!(
        "SELECT coalesce(sum(bytes), 0) FROM (
            SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(api_key), 0) +
                   coalesce(octet_length(api_base), 0) + coalesce(octet_length(name), 0) +
                   coalesce(octet_length(apis), 0) AS bytes
            FROM providers
            UNION ALL
            SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(api_base), 0) +
                   coalesce(octet_length(api_key), 0) + coalesce(octet_length(alias), 0) +
                   coalesce(octet_length(type), 0)
            FROM models
            UNION ALL
            {mcp_size}
            UNION ALL
            SELECT ?1 + coalesce(octet_length(id), 0) + coalesce(octet_length(secret), 0) FROM keys
            LIMIT ?2
        )"
    );
    let lower_bound: i64 = sqlx::query_scalar(&size_query)
        .bind(MIN_KEY_OVERHEAD)
        .bind(MAX_CONFIG_BYTES as i64 / MIN_KEY_OVERHEAD + 1)
        .fetch_one(&mut *db)
        .await
        .map_err(|_| Error::Schema)?;
    if lower_bound > MAX_CONFIG_BYTES as i64 {
        return Err(Error::Schema);
    }
    Ok(())
}

async fn read(db: &mut SqliteConnection) -> Result<StoredConfig, Error> {
    check_size_budget(db, true).await?;
    let mut state = StoredConfig::default();
    for (id, api_key, api_base, name, apis) in
        sqlx::query_as("SELECT id, api_key, api_base, name, apis FROM providers ORDER BY rowid")
            .fetch_all(&mut *db)
            .await
            .map_err(|_| Error::Schema)?
    {
        let serialized_apis: Option<String> = apis;
        let apis: Vec<Api> = serialized_apis
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| Error::Schema)?
            .unwrap_or_default();
        state.providers.push(Provider {
            id,
            api_key,
            api_base,
            apis,
            name,
        });
    }
    for (id, api_base, api_key, alias, kind) in
        sqlx::query_as("SELECT id, api_base, api_key, alias, type FROM models ORDER BY rowid")
            .fetch_all(&mut *db)
            .await
            .map_err(|_| Error::Schema)?
    {
        let raw_type: Option<String> = kind;
        let r#type = match raw_type.as_deref() {
            None => None,
            Some("chat") => Some(ModelType::Chat),
            Some("embedding") => Some(ModelType::Embedding),
            Some("decision") => Some(ModelType::Decision),
            Some(_) => return Err(Error::Schema),
        };
        state.models.push(Model {
            id,
            alias,
            r#type,
            api_base,
            api_key,
        });
    }
    for (id, url, api_key, command, raw_args, raw_env, cwd, tools) in sqlx::query_as::<
        _,
        (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        ),
    >(
        "SELECT id, url, api_key, command, args, env, cwd, allowed_tools FROM mcps ORDER BY rowid",
    )
    .fetch_all(&mut *db)
    .await
    .map_err(|_| Error::Schema)?
    {
        let allowed_tools = serde_json::from_str(&tools).map_err(|_| Error::Schema)?;
        let args: Vec<String> = raw_args
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| Error::Schema)?
            .unwrap_or_default();
        let env: BTreeMap<String, String> = raw_env
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| Error::Schema)?
            .unwrap_or_default();
        let transport = Some(if command.is_some() {
            McpTransport::Stdio
        } else {
            McpTransport::Http
        });
        state.mcps.push(Mcp {
            id,
            transport,
            url,
            api_key,
            command,
            args,
            env,
            cwd,
            allowed_tools,
        });
    }
    state.keys = sqlx::query_as::<_, (String, String)>("SELECT id, secret FROM keys")
        .fetch_all(db)
        .await
        .map_err(|_| Error::Schema)?
        .into_iter()
        .collect();
    state.check_size().map_err(|_| Error::Schema)?;
    Ok(state)
}

async fn replace(db: &mut SqliteConnection, state: &StoredConfig) -> Result<(), Error> {
    let mut tx = db.begin().await.map_err(|_| Error::Storage)?;
    if let Err(error) = write_rows(&mut tx, state).await {
        tx.rollback().await.map_err(|_| Error::OutcomeUnknown)?;
        return Err(error);
    }
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

async fn write_rows(tx: &mut Transaction<'_, Sqlite>, state: &StoredConfig) -> Result<(), Error> {
    inspect_schema(tx).await?.ok_or(Error::Schema)?;
    let db = &mut **tx;
    for sql in [
        "DELETE FROM providers",
        "DELETE FROM models",
        "DELETE FROM mcps",
        "DELETE FROM keys",
    ] {
        sqlx::query(sql)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    for p in &state.providers {
        let apis = (!p.apis.is_empty())
            .then(|| serde_json::to_string(&p.apis))
            .transpose()
            .map_err(|_| Error::Invalid)?;
        sqlx::query(
            "INSERT INTO providers (id, api_key, api_base, name, apis) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&p.id)
        .bind(&p.api_key)
        .bind(&p.api_base)
        .bind(&p.name)
        .bind(apis)
        .execute(&mut *db)
        .await
        .map_err(|_| Error::Storage)?;
    }
    for m in &state.models {
        let kind = m.r#type.map(|t| match t {
            ModelType::Chat => "chat",
            ModelType::Embedding => "embedding",
            ModelType::Decision => "decision",
        });
        sqlx::query(
            "INSERT INTO models (id, api_base, api_key, alias, type) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&m.id)
        .bind(&m.api_base)
        .bind(&m.api_key)
        .bind(&m.alias)
        .bind(kind)
        .execute(&mut *db)
        .await
        .map_err(|_| Error::Storage)?;
    }
    for m in &state.mcps {
        let tools = serde_json::to_string(&m.allowed_tools).map_err(|_| Error::Invalid)?;
        let args = (!m.args.is_empty())
            .then(|| serde_json::to_string(&m.args))
            .transpose()
            .map_err(|_| Error::Invalid)?;
        let env = (!m.env.is_empty())
            .then(|| serde_json::to_string(&m.env))
            .transpose()
            .map_err(|_| Error::Invalid)?;
        sqlx::query(
            "INSERT INTO mcps (id, url, api_key, command, args, env, cwd, allowed_tools)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&m.id)
        .bind(&m.url)
        .bind(&m.api_key)
        .bind(&m.command)
        .bind(args)
        .bind(env)
        .bind(&m.cwd)
        .bind(tools)
        .execute(&mut *db)
        .await
        .map_err(|_| Error::Storage)?;
    }
    for (id, secret) in &state.keys {
        sqlx::query("INSERT INTO keys (id, secret) VALUES (?, ?)")
            .bind(id)
            .bind(secret)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqliteOperation;

    async fn pause_on(
        store: &mut Store,
        operation: SqliteOperation,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (entered, waiting) = tokio::sync::oneshot::channel();
        let mut entered = Some(entered);
        let (resume, paused) = std::sync::mpsc::channel();
        store
            .db
            .lock_handle()
            .await
            .unwrap()
            .set_update_hook(move |update| {
                if update.operation == operation
                    && let Some(entered) = entered.take()
                {
                    let _ = entered.send(());
                    let _ = paused.recv_timeout(Duration::from_secs(5));
                }
            });
        (waiting, resume)
    }

    #[tokio::test]
    async fn cancellation_during_retention_prune_rolls_back_settings_and_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("gateway.db"), || "key".into())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome)
             VALUES ('model', unixepoch('now', '-2 days') * 1000, 12, 200, 'success')",
        )
        .execute(&mut store.db)
        .await
        .unwrap();
        let (waiting, resume) = pause_on(&mut store, SqliteOperation::Delete).await;
        let mut change = Box::pin(store.set_settings(activity::Settings {
            log_retention_days: 1,
        }));
        tokio::select! {
            result = &mut change => panic!("finished before cancellation: {result:?}"),
            result = waiting => result.unwrap(),
        }
        drop(change);
        resume.send(()).unwrap();
        assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
        assert_eq!(store.logs(None, None, 10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_rejected_offline_password_write_leaves_the_database_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        Store::open(&path, || "original".into())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        let before = fs::read(&path).unwrap();
        let mut store = Store::open_existing(&path).await.unwrap();
        sqlx::query("CREATE TEMP TRIGGER reject BEFORE UPDATE ON settings BEGIN SELECT RAISE(ABORT, 'test failure'); END")
            .execute(&mut store.db).await.unwrap();
        assert!(matches!(
            store.set_console_password(None).await,
            Err(Error::Storage)
        ));
        store.close().await.unwrap();
        assert!(
            fs::read(&path).unwrap() == before,
            "a failed password write modified the database"
        );
    }

    #[tokio::test]
    async fn rejected_sql_insert_rolls_back_prior_deletes_and_the_store_can_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("gateway.db"), || "original".into())
            .await
            .unwrap();
        let original = store.load().await.unwrap();
        let mut next = original.clone();
        next.keys.clear();
        next.keys.insert("replacement".into(), "new-secret".into());
        // A temporary trigger injects a real SQLite error after every table was cleared.
        sqlx::query("CREATE TEMP TRIGGER reject BEFORE INSERT ON keys BEGIN SELECT RAISE(ABORT, 'test failure'); END")
            .execute(&mut store.db).await.unwrap();
        assert!(matches!(store.save(&next).await, Err(Error::Storage)));
        assert_eq!(store.load().await.unwrap().keys, original.keys);
        sqlx::query("DROP TRIGGER reject")
            .execute(&mut store.db)
            .await
            .unwrap();
        store.save(&next).await.unwrap();
        assert_eq!(store.load().await.unwrap().keys, next.keys);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn cancel_during_insert_closes_cleanly_and_leaves_the_original_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut store = Store::open(&path, || "original".into()).await.unwrap();
        let original = store.load().await.unwrap();
        let mut next = original.clone();
        next.keys.insert("later".into(), "not-committed".into());

        let (waiting, resume) = pause_on(&mut store, SqliteOperation::Insert).await;
        let mut save = Box::pin(store.save(&next));
        fn require_send(_: &impl Send) {}
        require_send(&save);
        tokio::select! {
            result = &mut save => panic!("save finished before cancellation: {result:?}"),
            result = waiting => result.unwrap(),
        }
        drop(save);
        resume.send(()).unwrap();
        assert!(matches!(store.load().await, Err(Error::OutcomeUnknown)));
        store.close().await.unwrap();
        let mut store = Store::open(&path, || panic!("original key exists"))
            .await
            .unwrap();

        assert_eq!(store.load().await.unwrap().keys, original.keys);
        store.close().await.unwrap();
    }
}
