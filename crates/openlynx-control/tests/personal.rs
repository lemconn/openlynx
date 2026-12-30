use openlynx_config::gateway::{MAX_CONFIG_BYTES, Mcp, McpTransport, Model, Provider};
use openlynx_control::personal::{
    Store,
    activity::{LogEntry, LogKind, Settings},
    password::ConsolePassword,
};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

async fn connect(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path))
        .await
        .unwrap()
}

#[tokio::test]
async fn default_key_survives_restart_under_exclusive_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let secret = "olx_private-test-key";
    let store = Store::open(&path, || secret.into()).await.unwrap();
    assert!(Store::open(&path, || panic!("second owner")).await.is_err());
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*' ORDER BY name",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert_eq!(
        tables,
        [
            "agent_usage_hourly",
            "agent_usage_sources",
            "keys",
            "logs",
            "mcps",
            "models",
            "providers",
            "settings",
            "usage_hourly"
        ]
    );
    let application_id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(application_id, 0x4f4c5958);
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(version, 7);
    let (id, saved): (String, String) = sqlx::query_as("SELECT id, secret FROM keys")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(id, "default");
    assert_eq!(saved, secret);
    db.close().await.unwrap();

    let mut store = Store::open(&path, || panic!("a saved key already exists"))
        .await
        .unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], secret);

    assert!(
        Store::open(&path, || panic!("second owner of existing database"))
            .await
            .is_err()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn one_owner_holds_an_existing_wal_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "first-key".into()).await.unwrap();
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("PRAGMA journal_mode = WAL")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let store = Store::open(&path, || panic!("durable key")).await.unwrap();
    assert!(matches!(
        Store::open_existing(&path).await,
        Err(openlynx_control::Error::Busy)
    ));
    store.close().await.unwrap();
}

#[tokio::test]
async fn mismatched_schema_versions_and_columns_fail_closed_without_modifying_the_file() {
    for damage in [
        "PRAGMA user_version = 0",
        "PRAGMA user_version = 1",
        "PRAGMA user_version = 2",
        "PRAGMA user_version = 3",
        "PRAGMA user_version = 4",
        "PRAGMA user_version = 5",
        "PRAGMA user_version = 6",
        "PRAGMA user_version = 8",
        "PRAGMA user_version = 99",
        "ALTER TABLE settings ADD COLUMN other TEXT",
        "ALTER TABLE models ADD COLUMN extra TEXT",
        "UPDATE settings SET console_password_hash = 'invalid'",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        Store::open(&path, || "original-key".into())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        let mut db = connect(&path).await;
        sqlx::raw_sql(damage).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open_existing(&path).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[tokio::test]
async fn offline_maintenance_preserves_resources_and_updates_password() {
    let replacement = ConsolePassword::hash("offline fixture").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "original-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: "saved-provider".into(),
        api_base: None,
        apis: Vec::new(),
        name: None,
    });
    state.models.push(Model {
        id: "deepseek/chat".into(),
        alias: Some("fast".into()),
        r#type: None,
        api_base: None,
        api_key: None,
    });
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    for password in [Some(&replacement), None] {
        let before = std::fs::read(&path).unwrap();
        let mut store = Store::open_existing(&path).await.unwrap();
        let loaded = store.load().await.unwrap();
        assert_eq!(loaded.providers[0].api_key, "saved-provider");
        assert_eq!(loaded.models[0].alias.as_deref(), Some("fast"));
        assert!(matches!(
            Store::open_existing(&path).await,
            Err(openlynx_control::Error::Busy)
        ));
        store.close().await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let mut store = Store::open_existing(&path).await.unwrap();
        store.set_console_password(password).await.unwrap();
        let saved = store.console_password().await.unwrap();
        assert_eq!(
            saved.is_some_and(|hash| hash.verifies("offline fixture")),
            password.is_some()
        );
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn corrupt_password_verifiers_fail_closed_and_preserve_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    Store::open(&path, || "original-key".into())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let phc = "$argon2id$v=19$m=19456,t=2,p=1$MTIzNDU2Nzg5MGFiY2RlZg$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    for malformed in [
        String::new(),
        phc.replace("argon2id", "argon2i"),
        phc.replace("v=19", "v=16"),
        phc.replace("19456", "4294967295"),
        phc.replace("t=2", "t=4294967295"),
        phc.replace("p=1", "p=4294967295"),
        phc.replace("m=19456,", ""),
        phc.replace("MTIzNDU2Nzg5MGFiY2RlZg", "aaaaa"),
        phc.rsplit_once('$').unwrap().0.into(),
        "x".repeat(4096),
    ] {
        let mut db = connect(&path).await;
        sqlx::query("UPDATE settings SET console_password_hash = ?")
            .bind(&malformed)
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

async fn stored_password_hash(path: &Path) -> Option<String> {
    let mut db = connect(path).await;
    let hash = sqlx::query_scalar("SELECT console_password_hash FROM settings WHERE id = 1")
        .fetch_one(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    hash
}

#[tokio::test]
async fn password_changes_only_persist_salted_verifiers_outside_public_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    assert!(store.console_password().await.unwrap().is_none());
    let plaintext = " local console fixture ";
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let password = ConsolePassword::hash(plaintext).unwrap();
        store.set_console_password(Some(&password)).await.unwrap();
        let mut state = store.load().await.unwrap();
        state.keys.insert("second".into(), "second-key".into());
        store.save(&state).await.unwrap();
        let settings = store
            .set_settings(Settings {
                log_retention_days: 9,
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            serde_json::json!({"log_retention_days": 9})
        );
        store.close().await.unwrap();
        let phc = stored_password_hash(&path).await.unwrap();
        assert!(phc.starts_with("$argon2id$v=19$"));
        assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(plaintext));
        hashes.push(phc);
        store = Store::open_existing(&path).await.unwrap();
        let saved = store.console_password().await.unwrap().unwrap();
        assert!(saved.verifies(plaintext));
        assert!(!saved.verifies(plaintext.trim()));
        assert_eq!(store.load().await.unwrap().keys["second"], "second-key");
    }
    assert_ne!(hashes[0], hashes[1]);
    store.set_console_password(None).await.unwrap();
    store.close().await.unwrap();
    assert!(stored_password_hash(&path).await.is_none());
}

#[tokio::test]
async fn provider_apis_and_model_type_roundtrip_across_sqlite_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "openlynx-a1b2c3d4".into(),
        name: Some("Lab".into()),
        api_key: "lab-key".into(),
        api_base: Some("https://lab.example/v1/chat/completions".into()),
        apis: vec![
            openlynx_config::gateway::Api::ChatCompletions,
            openlynx_config::gateway::Api::Embeddings,
        ],
    });
    state.models.push(Model {
        id: "openlynx-a1b2c3d4/embed-v1".into(),
        alias: None,
        r#type: Some(openlynx_config::gateway::ModelType::Embedding),
        api_base: None,
        api_key: None,
    });
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    let reloaded = store.load().await.unwrap();
    assert_eq!(
        reloaded.providers[0].apis,
        vec![
            openlynx_config::gateway::Api::ChatCompletions,
            openlynx_config::gateway::Api::Embeddings,
        ]
    );
    assert_eq!(
        reloaded.models[0].r#type,
        Some(openlynx_config::gateway::ModelType::Embedding)
    );
}

#[test]
fn passwords_are_limited_by_utf8_bytes() {
    let longest = "é".repeat(512);
    let oversized = format!("{longest}x");
    let hash = ConsolePassword::hash(&longest).unwrap();
    assert!(hash.verifies(&longest));
    for invalid in ["", &oversized] {
        assert!(ConsolePassword::hash(invalid).is_err());
        assert!(!hash.verifies(invalid));
    }
}

#[tokio::test]
async fn maintenance_open_requires_an_idle_initialized_database_and_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    assert!(Store::open_existing(&path).await.is_err());
    assert!(!path.exists());
    let empty = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    assert!(Store::open_existing(empty.path()).await.is_err());
    assert_eq!(empty.as_file().metadata().unwrap().len(), 0);

    let store = Store::open(&path, || "original-key".into()).await.unwrap();
    assert!(matches!(
        Store::open_existing(&path).await,
        Err(openlynx_control::Error::Busy)
    ));
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome)
                 VALUES ('model', 0, 0, 200, 'success')",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    Store::open_existing(&path)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let mut db = connect(&path).await;
    let logs: i64 = sqlx::query_scalar("SELECT count(*) FROM logs")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(logs, 1);
    sqlx::query("DELETE FROM keys")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(Store::open_existing(&path).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn custom_provider_name_edits_preserve_model_bindings_and_endpoint_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "original-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    let providers = serde_json::json!([
        {"id":"deepseek","api_key":"built-in-key"},
        {"id":"native","api_key":"native-key","api_base":"https://native.test/v1/messages"},
        {"id":"team","name":"研发网关","api_key":"header-key","api_base":"https://team.test/v1/chat/completions"},
        {"id":"lab","api_key":"bearer-key","api_base":"https://lab.test/v1/responses"}
    ]);
    state.providers = serde_json::from_value(providers.clone()).unwrap();
    state.models.push(Model {
        id: "team/private".into(),
        alias: None,
        r#type: None,
        api_base: None,
        api_key: None,
    });
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT api_key, api_base, name FROM providers ORDER BY rowid")
            .fetch_all(&mut db)
            .await
            .unwrap();
    let expected_rows = providers.as_array().unwrap();
    assert_eq!(rows.len(), expected_rows.len());
    for ((key, endpoint, name), expected) in rows.into_iter().zip(expected_rows) {
        assert_eq!(key, expected["api_key"].as_str().unwrap());
        assert_eq!(endpoint.as_deref(), expected["api_base"].as_str());
        assert_eq!(name.as_deref(), expected["name"].as_str());
    }
    db.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    let mut loaded = store.load().await.unwrap();
    assert_eq!(serde_json::to_value(&loaded.providers).unwrap(), providers);
    assert_eq!(loaded.models[0].id, "team/private");
    loaded.providers[2].name = Some("Research EU".into());
    store.save(&loaded).await.unwrap();
    store.close().await.unwrap();

    let mut restarted = Store::open(&path, || unreachable!()).await.unwrap();
    let loaded = restarted.load().await.unwrap();
    let mut renamed = providers;
    renamed[2]["name"] = "Research EU".into();
    assert_eq!(serde_json::to_value(&loaded.providers).unwrap(), renamed);
    assert_eq!(loaded.models[0].id, "team/private");
}

#[tokio::test]
async fn malformed_or_oversized_custom_provider_metadata_leaves_the_database_untouched() {
    for (apis, name) in [
        (r#"["unknown-api"]"#.to_owned(), None),
        ("null".to_owned(), None),
        (
            r#"["chat-completions"]"#.to_owned() + &" ".repeat(MAX_CONFIG_BYTES),
            None,
        ),
        (
            r#"["chat-completions"]"#.to_owned(),
            Some("x".repeat(MAX_CONFIG_BYTES)),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        Store::open(&path, || "client-key".into())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        let mut db = connect(&path).await;
        sqlx::query(
            "INSERT INTO providers (id, api_key, api_base, apis, name)
             VALUES ('team', 'team-key', 'https://team.test/v1/chat/completions', ?, ?)",
        )
        .bind(apis)
        .bind(name)
        .execute(&mut db)
        .await
        .unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open_existing(&path).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(std::fs::read(&path).unwrap() == before);
    }
}

#[tokio::test]
async fn provider_snapshots_at_the_size_limit_can_be_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "original-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: String::new(),
        api_base: None,
        apis: Vec::new(),
        name: None,
    });
    let overhead = serde_json::to_vec(&state).unwrap().len();
    let key_len = MAX_CONFIG_BYTES - overhead;
    state.providers[0].api_key = "x".repeat(key_len);
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    for _ in 0..2 {
        let mut store = Store::open(&path, || unreachable!()).await.unwrap();
        assert_eq!(
            store.load().await.unwrap().providers[0].api_key.len(),
            key_len
        );
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn all_resources_roundtrip_and_invalid_replacement_keeps_the_previous_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "first-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: "env.LITERAL".into(),
        api_base: None,
        apis: Vec::new(),
        name: None,
    });
    state.models.push(Model {
        id: "deepseek/chat".into(),
        alias: None,
        r#type: None,
        api_base: None,
        api_key: None,
    });
    state.mcps.push(Mcp {
        id: "tools".into(),
        transport: Some(McpTransport::Http),
        url: Some("https://example.test/mcp".into()),
        api_key: Some("upstream-mcp-secret".into()),
        command: None,
        args: Vec::new(),
        env: Default::default(),
        cwd: None,
        allowed_tools: vec!["search".into(), "list".into()],
    });
    state.keys.insert("secondary".into(), "second-key".into());
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || panic!("reset on reopen"))
        .await
        .unwrap();

    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.providers[0].api_key, "env.LITERAL");
    assert_eq!(loaded.models[0].id, "deepseek/chat");
    assert!(loaded.models[0].api_base.is_none());
    assert_eq!(
        loaded.mcps[0].api_key.as_deref(),
        Some("upstream-mcp-secret")
    );
    assert_eq!(loaded.mcps[0].allowed_tools, ["search", "list"]);
    assert_eq!(loaded.keys, state.keys);

    state.providers.clear();
    state.mcps.clear();
    state.keys.insert("duplicate".into(), "second-key".into());
    assert!(store.save(&state).await.is_err());
    let retained = store.load().await.unwrap();
    assert_eq!(retained.providers[0].id, "deepseek");
    assert_eq!(retained.mcps[0].id, "tools");
    assert_eq!(retained.keys, loaded.keys);
    store.close().await.unwrap();
}

#[tokio::test]
async fn valid_empty_key_table_reissues_once_but_corrupt_resources_remain_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "old-key".into()).await.unwrap();
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("DELETE FROM keys")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let mut store = Store::open(&path, || "reissued-key".into()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], "reissued-key");
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    sqlx::raw_sql("DELETE FROM keys; INSERT INTO mcps (id, url, api_key, allowed_tools) VALUES ('broken', 'https://example.test/mcp', NULL, 'not JSON');")
        .execute(&mut db).await.unwrap();
    db.close().await.unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(
        Store::open(&path, || panic!("corrupt MCP rows"))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn a_key_snapshot_near_the_size_limit_can_be_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "first-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    let prefix = "x".repeat(4077);
    state.keys = (0..256)
        .map(|i| (format!("k{i:03}"), format!("{prefix}{i:03}")))
        .collect();
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys, state.keys);
    store.close().await.unwrap();
}

#[tokio::test]
async fn refuses_oversize_durable_resources_and_save_before_replacing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "valid-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: "x".repeat(MAX_CONFIG_BYTES),
        api_base: None,
        apis: Vec::new(),
        name: None,
    });
    assert!(store.save(&state).await.is_err());
    assert!(store.load().await.unwrap().providers.is_empty());
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query(
        "INSERT INTO providers (id, api_key) VALUES ('oversized', printf('%.*c', 2097152, 'x'))",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    assert!(
        Store::open(&path, || panic!("key was already issued"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn creates_owner_only_and_refuses_looser_permissions_or_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    store.close().await.unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let link = dir.path().join("other.db");
    symlink(&path, &link).unwrap();
    assert!(Store::open(&link, || panic!("symlink")).await.is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        Store::open(&path, || panic!("open permissions"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_a_preexisting_public_rollback_journal() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    store.close().await.unwrap();
    let journal = dir.path().join("gateway.db-journal");
    std::fs::write(&journal, [0; 512]).unwrap();
    std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        Store::open(&path, || panic!("already initialized"))
            .await
            .is_err()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn canonical_local_path_uses_private_acls_for_database_and_journal() {
    let dir = tempfile::tempdir().unwrap();
    let parent = std::fs::canonicalize(dir.path()).unwrap();
    let path = parent.join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    for name in ["gateway.db", "gateway.db-journal"] {
        let file = std::fs::File::open(parent.join(name)).unwrap();
        openlynx_control::private_file::check_private(&file).unwrap();
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn foreign_database_and_future_schema_are_untouched() {
    for setup in [
        "CREATE TABLE keep_me (value TEXT); INSERT INTO keep_me VALUES ('unchanged');",
        "VACUUM;",
        "PRAGMA application_id = 7;",
        "PRAGMA user_version = 3;",
        "PRAGMA application_id = 0x4f4c5958; PRAGMA user_version = 4;",
        "PRAGMA application_id = 0x4f4c5958; PRAGMA user_version = 99;",
        "PRAGMA application_id = 0x4f4c5958; PRAGMA user_version = 1; CREATE TABLE keep_me (value TEXT);",
    ] {
        let owned_file = tempfile::NamedTempFile::new().unwrap();
        let path = owned_file.path();
        let mut db = connect(path).await;
        sqlx::raw_sql(setup).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(path).unwrap();
        assert!(
            Store::open(path, || panic!("foreign database"))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

#[tokio::test]
async fn bootstrap_failure_leaves_no_partial_schema_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    assert!(
        Store::open(&path, || "invalid client key".into())
            .await
            .is_err()
    );
    let mut db = connect(&path).await;
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_schema")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(tables, 0);
    db.close().await.unwrap();
    let mut store = Store::open(&path, || "valid-retry".into()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], "valid-retry");
    store.close().await.unwrap();
}

#[tokio::test]
async fn concurrent_first_starts_have_one_owner_and_one_durable_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let start = |secret: &'static str| {
        let path = path.clone();
        tokio::spawn(async move { Store::open(&path, || secret.into()).await })
    };
    let (a, b) = tokio::join!(start("first-key"), start("second-key"));
    let mut winners: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(winners.len(), 1);
    let mut store = winners.pop().unwrap();
    let winner = store.load().await.unwrap().keys.remove("default").unwrap();
    assert!(matches!(winner.as_str(), "first-key" | "second-key"));
    store.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("winner's key must survive"))
        .await
        .unwrap();

    assert_eq!(store.load().await.unwrap().keys["default"], winner);
    store.close().await.unwrap();
}

#[tokio::test]
async fn altered_branded_schema_preserves_data_and_refuses_bootstrap() {
    for alter in [
        "ALTER TABLE providers ADD COLUMN notes TEXT;
         INSERT INTO providers (id, api_key, notes) VALUES ('deepseek', 'secret', 'must survive');",
        "DROP TABLE keys; CREATE TABLE keys (id TEXT, verifier BLOB) STRICT;",
        "PRAGMA user_version = 2; DROP TABLE keys;
         CREATE TABLE keys (id TEXT PRIMARY KEY, verifier BLOB NOT NULL UNIQUE CHECK (length(verifier) = 32)) STRICT;
         INSERT INTO keys VALUES ('old-key', zeroblob(32));",
        "PRAGMA user_version = 1; DROP TABLE logs; DROP TABLE settings;",
        "ALTER TABLE logs ADD COLUMN payload TEXT;",
        "DELETE FROM settings;",
        "PRAGMA ignore_check_constraints = ON; UPDATE settings SET log_retention_days = 0;",
        "PRAGMA ignore_check_constraints = ON; UPDATE settings SET log_retention_days = 4294967296;",
        "PRAGMA ignore_check_constraints = ON; INSERT INTO settings (id) VALUES (2);",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let store = Store::open(&path, || "original".into()).await.unwrap();
        store.close().await.unwrap();
        let mut db = connect(&path).await;
        sqlx::raw_sql(alter).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(
            Store::open(&path, || "must-not-be-issued".into())
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn model_log(timestamp_ms: i64) -> LogEntry {
    LogEntry {
        kind: LogKind::Model,
        timestamp_ms,
        duration_ms: 32,
        status: 200,
        outcome: "complete".into(),
        model: Some("deepseek/chat".into()),
        protocol: Some("chat-completions".into()),
        usage_state: Some("missing".into()),
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        service: None,
        method: None,
        tool: None,
        upstream_protocol: None,
        upstream_status: None,
        error_code: None,
        error_detail: None,
    }
}

#[tokio::test]
async fn activity_pages_filter_by_kind_and_keep_resource_saves_independent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "initial".into()).await.unwrap();
    let now = now_ms();
    let unknown = LogEntry {
        status: 0,
        outcome: "cancelled".into(),
        ..model_log(now)
    };
    let mcp = LogEntry {
        kind: LogKind::Mcp,
        timestamp_ms: now,
        duration_ms: 18,
        status: 200,
        outcome: "tool_error".into(),
        model: None,
        protocol: None,
        usage_state: None,
        service: Some("tools".into()),
        method: Some("tools/call".into()),
        tool: Some("search".into()),
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        upstream_protocol: None,
        upstream_status: None,
        error_code: None,
        error_detail: None,
    };
    let known = LogEntry {
        usage_state: Some("complete".into()),
        input_tokens: Some(2),
        output_tokens: Some(1),
        total_tokens: Some(3),
        cache_read_tokens: Some(1),
        cache_write_tokens: Some(0),
        ..model_log(now)
    };
    for entry in [&unknown, &mcp, &known] {
        store.append_log(entry).await.unwrap();
    }
    let first = store.logs(None, None, 2).await.unwrap();
    assert_eq!(first[0].entry, known);
    assert_eq!(first[1].entry, mcp);
    assert!(first[0].id > first[1].id);
    let cursor = first[1].id;
    store.append_log(&known).await.unwrap();
    let last = store.logs(None, Some(cursor), 2).await.unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].entry, unknown);
    let serialized = serde_json::to_value(&last[0]).unwrap();
    assert_eq!(serialized["kind"], "model");
    assert_eq!(serialized["id"], last[0].id);
    assert_eq!(
        serialized.get("total_tokens"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        store
            .logs(Some(LogKind::Model), Some(first[0].id), 1)
            .await
            .unwrap(),
        last
    );
    for limit in [0, 201] {
        assert!(store.logs(None, None, limit).await.is_err());
    }

    let settings = Settings {
        log_retention_days: 10,
    };
    store.set_settings(settings).await.unwrap();
    let mut config = store.load().await.unwrap();
    config.keys.insert("extra".into(), "another-key".into());
    store.save(&config).await.unwrap();
    store.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("key is durable"))
        .await
        .unwrap();
    assert_eq!(store.settings().await.unwrap(), settings);
    assert_eq!(
        store.logs(Some(LogKind::Mcp), None, 200).await.unwrap(),
        [first[1].clone()]
    );
    assert_eq!(store.logs(None, None, 200).await.unwrap().len(), 4);
}

#[tokio::test]
async fn retention_controls_reads_and_physically_prunes_on_update_maintenance_and_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "key".into()).await.unwrap();
    let now = now_ms();
    assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
    for age in [0, 2, 8] {
        store
            .append_log(&model_log(now - age * DAY_MS))
            .await
            .unwrap();
    }
    store
        .append_log(&LogEntry {
            model: None,
            protocol: Some("unknown".into()),
            status: 404,
            outcome: "error".into(),
            usage_state: Some("not_attempted".into()),
            ..model_log(now)
        })
        .await
        .unwrap();
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 2);
    assert_eq!(store.log_summary(None).await.unwrap().requests, 2);
    assert!(
        store
            .set_settings(Settings {
                log_retention_days: 0
            })
            .await
            .is_err()
    );
    assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
    store
        .set_settings(Settings {
            log_retention_days: 10,
        })
        .await
        .unwrap();
    assert_eq!(
        store.logs(None, None, 20).await.unwrap().len(),
        2,
        "extending retention must keep expired rows out of history"
    );
    let short = Settings {
        log_retention_days: 1,
    };
    assert_eq!(store.set_settings(short).await.unwrap(), short);
    store
        .set_settings(Settings {
            log_retention_days: u32::MAX,
        })
        .await
        .unwrap();
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 1);
    store.set_settings(short).await.unwrap();
    store
        .append_log(&model_log(now - 2 * DAY_MS))
        .await
        .unwrap();
    store.prune_logs().await.unwrap();
    store
        .set_settings(Settings {
            log_retention_days: 7,
        })
        .await
        .unwrap();
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 1);
    let recent_id = store.logs(None, None, 1).await.unwrap()[0].id;
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("UPDATE logs SET timestamp_ms = 0")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("key is durable"))
        .await
        .unwrap();
    store.append_log(&model_log(now)).await.unwrap();
    assert!(store.logs(None, None, 1).await.unwrap()[0].id > recent_id);
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM logs")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn summaries_distinguish_unknown_zero_and_overflowing_usage() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("gateway.db"), || "key".into())
        .await
        .unwrap();
    let unknown = model_log(now_ms());
    for previous in [0, 1] {
        let summary = store.log_summary(Some(LogKind::Model)).await.unwrap();
        assert_eq!(summary.requests, previous);
        assert_eq!(summary.requests_with_usage, 0);
        assert_eq!(summary.total_tokens, None);
        store.append_log(&unknown).await.unwrap();
    }
    for (known, count, total) in [(0, 1, Some(0)), (i64::MAX, 2, Some(i64::MAX)), (1, 3, None)] {
        store
            .append_log(&LogEntry {
                total_tokens: Some(known),
                ..unknown.clone()
            })
            .await
            .unwrap();
        let summary = store.log_summary(None).await.unwrap();
        assert_eq!(summary.requests, count + 2);
        assert_eq!(summary.requests_with_usage, count);
        assert_eq!(summary.total_tokens, total);
    }
    assert_eq!(
        store
            .log_summary(Some(LogKind::Mcp))
            .await
            .unwrap()
            .requests,
        0
    );
}

#[tokio::test]
async fn model_aliases_persist_across_reopen_and_normalize_identical_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "openlynx-7f3a9c2e".into(),
        name: Some("Lab".into()),
        api_key: "upstream-key".into(),
        api_base: Some("https://lab.example/v1/chat/completions".into()),
        apis: Vec::new(),
    });
    openlynx_control::personal::resources::edit(
        &mut state,
        openlynx_control::personal::resources::Kind::Models,
        None,
        Some(serde_json::json!({"id":"openlynx-7f3a9c2e/team/chat","alias":"chat-fast"})),
        || unreachable!(),
    )
    .unwrap();
    let normalized = openlynx_control::personal::resources::edit(
        &mut state,
        openlynx_control::personal::resources::Kind::Models,
        None,
        Some(serde_json::json!({"id":"openlynx-7f3a9c2e/raw-name","alias":"raw-name"})),
        || unreachable!(),
    )
    .unwrap()
    .unwrap();
    assert!(normalized.get("alias").is_none());
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut reopened = Store::open(&path, || unreachable!()).await.unwrap();
    let loaded = reopened.load().await.unwrap();
    assert_eq!(loaded.models[0].alias.as_deref(), Some("chat-fast"));
    assert_eq!(loaded.models[1].alias, None);
    let compiled = loaded.compile().unwrap();
    assert_eq!(
        compiled.llm.models["chat-fast"].backends[0].upstream_model,
        "team/chat"
    );
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn decision_providers_and_models_persist_without_schema_bump() {
    use openlynx_config::gateway::{Api, ModelType};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "decision-lab".into(),
        name: Some("Decision Lab".into()),
        api_key: "upstream-key".into(),
        api_base: Some("https://decision.example/v1/decisions".into()),
        apis: vec![Api::SystemOne, Api::Decisions, Api::GeminiDecisions],
    });
    state.models.push(Model {
        id: "decision-lab/jev-custom".into(),
        alias: None,
        r#type: Some(ModelType::Decision),
        api_base: None,
        api_key: None,
    });
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(version, 7);
    db.close().await.unwrap();

    let mut reopened = Store::open(&path, || unreachable!()).await.unwrap();
    let loaded = reopened.load().await.unwrap();
    assert_eq!(
        loaded.providers[0].apis,
        vec![Api::SystemOne, Api::Decisions, Api::GeminiDecisions]
    );
    assert_eq!(loaded.models[0].r#type, Some(ModelType::Decision));
    let compiled = loaded.compile().unwrap();
    assert_eq!(
        format!("{:?}", compiled.llm.models["jev-custom"].workload),
        "Decision"
    );
    assert_eq!(
        compiled.llm.providers["decision-lab"].endpoints[0]
            .api()
            .as_str(),
        "systemone"
    );
    assert_eq!(
        compiled.llm.providers["decision-lab"].endpoints[2]
            .api()
            .as_str(),
        "gemini-decisions"
    );
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn v1_database_upgrades_in_place_to_v3_migrating_mcps_and_logs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v1.db");
    std::fs::write(&path, []).unwrap();
    let now = now_ms();
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT NOT NULL, api_key TEXT, allowed_tools TEXT NOT NULL\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('llm', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v1-key')",
        "INSERT INTO mcps (id, url, api_key, allowed_tools) VALUES ('remote', 'https://example.test/mcp', 'v1-tok', '[\"search\"]')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 14)",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, model, protocol, usage_state, input_tokens, output_tokens, total_tokens)
         VALUES ('llm', ?, 25, 200, 'complete', 'gpt-4.1-mini', 'chat-completions', 'complete', 3, 4, 7)",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, service, method, tool)
         VALUES ('mcp', ?, 10, 200, 'complete', 'remote', 'tools/call', 'search')",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome)
         VALUES ('llm', ?, 1, 200, 'complete')",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("DELETE FROM logs WHERE id = 3")
        .execute(&mut db)
        .await
        .unwrap();
    for sql in [
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 1",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    let model_logs = store.logs(Some(LogKind::Model), None, 10).await.unwrap();
    assert_eq!(model_logs.len(), 1);
    assert_eq!(model_logs[0].id, 1);
    assert_eq!(model_logs[0].entry.kind, LogKind::Model);
    assert_eq!(model_logs[0].entry.model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(model_logs[0].entry.total_tokens, Some(7));
    let mcp_logs = store.logs(Some(LogKind::Mcp), None, 10).await.unwrap();
    assert_eq!(mcp_logs.len(), 1);
    assert_eq!(mcp_logs[0].id, 2);
    assert_eq!(mcp_logs[0].entry.service.as_deref(), Some("remote"));

    store.append_log(&model_log(now)).await.unwrap();
    let after_append = store.logs(Some(LogKind::Model), None, 10).await.unwrap();
    assert!(
        after_append[0].id > 3,
        "AUTOINCREMENT sequence must stay above deleted trailing id 3"
    );

    let mut loaded = store.load().await.unwrap();
    assert_eq!(loaded.keys["default"], "sk-v1-key");
    assert_eq!(loaded.mcps.len(), 1);
    assert_eq!(loaded.mcps[0].id, "remote");
    assert_eq!(loaded.mcps[0].transport, Some(McpTransport::Http));
    assert_eq!(
        loaded.mcps[0].url.as_deref(),
        Some("https://example.test/mcp")
    );
    assert_eq!(loaded.mcps[0].api_key.as_deref(), Some("v1-tok"));

    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    loaded.mcps.push(Mcp {
        id: "local_fs".into(),
        transport: Some(McpTransport::Stdio),
        url: None,
        api_key: None,
        command: Some("npx".into()),
        args: vec![
            "-y".into(),
            "@modelcontextprotocol/server-filesystem".into(),
        ],
        env: [("TOKEN".into(), "secret-val".into())].into(),
        cwd: Some(cwd.clone()),
        allowed_tools: vec!["read_file".into()],
    });
    store.save(&loaded).await.unwrap();
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(version, 7);
    db.close().await.unwrap();

    let before = std::fs::read(&path).unwrap();
    let mut reopened = Store::open_existing(&path).await.unwrap();
    let reloaded = reopened.load().await.unwrap();
    assert_eq!(reloaded.mcps.len(), 2);
    assert_eq!(reloaded.mcps[1].transport, Some(McpTransport::Stdio));
    assert_eq!(reloaded.mcps[1].command.as_deref(), Some("npx"));
    assert_eq!(
        reloaded.mcps[1].env.get("TOKEN").map(String::as_str),
        Some("secret-val")
    );
    assert_eq!(reloaded.mcps[1].cwd.as_deref(), Some(cwd.as_str()));
    reopened.close().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn v2_database_upgrades_in_place_to_v3_preserving_stdio_mcps_and_migrating_logs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2.db");
    std::fs::write(&path, []).unwrap();
    let now = now_ms();
    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,\n    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,\n    CHECK (\n        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)\n        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)\n    )\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('llm', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v2-key')",
        "INSERT INTO mcps (id, url, api_key, command, args, env, cwd, allowed_tools) VALUES ('remote', 'https://example.test/mcp', 'v2-tok', NULL, NULL, NULL, NULL, '[\"search\"]')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 14)",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO mcps (id, url, api_key, command, args, env, cwd, allowed_tools)
         VALUES ('local_fs', NULL, NULL, 'npx', '[\"-y\",\"fs\"]', '{\"TOKEN\":\"secret-val\"}', ?, '[\"read_file\"]')",
    )
    .bind(&cwd)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, model, protocol, usage_state, input_tokens, output_tokens, total_tokens)
         VALUES ('llm', ?, 40, 200, 'complete', 'claude-sonnet', 'messages', 'complete', 10, 5, 15)",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, service, method, tool)
         VALUES ('mcp', ?, 12, 200, 'complete', 'local_fs', 'tools/call', 'read_file')",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    for sql in [
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 2",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open_existing(&path).await.unwrap();
    let model_logs = store.logs(Some(LogKind::Model), None, 10).await.unwrap();
    assert_eq!(model_logs.len(), 1);
    assert_eq!(model_logs[0].entry.kind, LogKind::Model);
    assert_eq!(model_logs[0].entry.model.as_deref(), Some("claude-sonnet"));
    assert_eq!(model_logs[0].entry.total_tokens, Some(15));
    let mcp_logs = store.logs(Some(LogKind::Mcp), None, 10).await.unwrap();
    assert_eq!(mcp_logs.len(), 1);
    assert_eq!(mcp_logs[0].entry.tool.as_deref(), Some("read_file"));

    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.mcps.len(), 2);
    assert_eq!(loaded.mcps[0].transport, Some(McpTransport::Http));
    assert_eq!(loaded.mcps[1].transport, Some(McpTransport::Stdio));
    assert_eq!(loaded.mcps[1].command.as_deref(), Some("npx"));
    assert_eq!(
        loaded.mcps[1].env.get("TOKEN").map(String::as_str),
        Some("secret-val")
    );
    assert_eq!(loaded.mcps[1].cwd.as_deref(), Some(cwd.as_str()));
    store.close().await.unwrap();

    let before = std::fs::read(&path).unwrap();
    let reopened = Store::open_existing(&path).await.unwrap();
    reopened.close().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn v3_database_upgrades_in_place_to_v4_backfilling_usage_hourly_and_surviving_prune() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v3.db");
    std::fs::write(&path, []).unwrap();
    let now = now_ms();
    let old_ts = now - 30 * DAY_MS;
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,\n    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,\n    CHECK (\n        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)\n        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)\n    )\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v3-key')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 7)",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, model, protocol, usage_state, input_tokens, output_tokens, total_tokens)
         VALUES ('model', ?, 40, 200, 'complete', 'gpt-4.1-mini', 'chat-completions', 'complete', 100, 20, 120)",
    )
    .bind(old_ts)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, service, method, tool)
         VALUES ('mcp', ?, 12, 200, 'complete', 'local_fs', 'tools/call', 'read_file')",
    )
    .bind(now)
    .execute(&mut db)
    .await
    .unwrap();
    for sql in [
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 3",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open_existing(&path).await.unwrap();
    store
        .append_log(&LogEntry {
            usage_state: Some("complete".into()),
            input_tokens: Some(50),
            output_tokens: Some(10),
            total_tokens: Some(60),
            cache_read_tokens: Some(30),
            cache_write_tokens: Some(5),
            ..model_log(now)
        })
        .await
        .unwrap();
    store
        .append_log(&LogEntry {
            model: None,
            protocol: Some("messages".into()),
            status: 401,
            outcome: "error".into(),
            usage_state: Some("not_attempted".into()),
            ..model_log(now)
        })
        .await
        .unwrap();
    store.prune_logs().await.unwrap();

    let hourly = store.usage_hourly(None).await.unwrap();
    assert_eq!(hourly.len(), 3);
    assert!(
        hourly
            .iter()
            .all(|row| row.kind != LogKind::Model || !row.model.is_empty())
    );
    let old_model = hourly
        .iter()
        .find(|row| row.model == "gpt-4.1-mini")
        .expect("backfilled old model usage must survive prune");
    assert_eq!(old_model.requests, 1);
    assert_eq!(old_model.succeeded, 1);
    assert_eq!(old_model.total_tokens, 120);
    let new_model = hourly
        .iter()
        .find(|row| row.model == "deepseek/chat")
        .expect("new model usage");
    assert_eq!(new_model.cache_read_tokens, 30);
    assert_eq!(new_model.cache_write_tokens, 5);
    store.close().await.unwrap();

    let before = std::fs::read(&path).unwrap();
    let reopened = Store::open_existing(&path).await.unwrap();
    reopened.close().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn v4_database_upgrades_to_v5_and_retains_agent_usage_after_source_deletion() {
    use openlynx_control::personal::activity::{
        AgentUsageHourlyInput, AgentUsageSource, AgentUsageSourceSync,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v4.db");
    std::fs::write(&path, []).unwrap();
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,\n    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,\n    CHECK (\n        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)\n        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)\n    )\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER CHECK (cache_write_tokens >= 0),\n    service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE TABLE usage_hourly (\n    hour_ms INTEGER NOT NULL,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    model TEXT NOT NULL,\n    requests INTEGER NOT NULL CHECK (requests >= 0),\n    succeeded INTEGER NOT NULL CHECK (succeeded >= 0),\n    requests_with_usage INTEGER NOT NULL CHECK (requests_with_usage >= 0),\n    input_tokens INTEGER NOT NULL CHECK (input_tokens >= 0),\n    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),\n    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),\n    PRIMARY KEY (hour_ms, kind, model)\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v4-key')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 7)",
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 4",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open_existing(&path).await.unwrap();
    let hour_ms = 1_797_825_600_000i64;
    let initial = vec![
        AgentUsageSourceSync {
            source: AgentUsageSource {
                source_key: "/tmp/claude-1.jsonl".into(),
                agent: "claude-code".into(),
                mtime_ns: 100,
                size_bytes: 500,
                wal_mtime_ns: 0,
                wal_size_bytes: 0,
                parser_version: 1,
                sessions: r#"["s1"]"#.into(),
            },
            buckets: vec![AgentUsageHourlyInput {
                hour_ms,
                model: "claude-haiku-4-5".into(),
                provider_hint: "anthropic".into(),
                claim_session: String::new(),
                turns: 1,
                uncached_input_tokens: 100,
                cache_read_tokens: 20,
                cache_write_tokens: 10,
                output_tokens: 30,
                stored_cost_nanos: 0,
            }],
        },
        AgentUsageSourceSync {
            source: AgentUsageSource {
                source_key: "/tmp/ag-transcript.jsonl".into(),
                agent: "antigravity".into(),
                mtime_ns: 100,
                size_bytes: 200,
                wal_mtime_ns: 0,
                wal_size_bytes: 0,
                parser_version: 1,
                sessions: r#"["ag1"]"#.into(),
            },
            buckets: vec![AgentUsageHourlyInput {
                hour_ms,
                model: "gemini-2.5-pro".into(),
                provider_hint: "google".into(),
                claim_session: String::new(),
                turns: 1,
                uncached_input_tokens: 50,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 10,
                stored_cost_nanos: 0,
            }],
        },
    ];
    store.sync_agent_usage(&initial, &[]).await.unwrap();

    // Updating an active file replaces its buckets idempotently; superseding ag-transcript removes only it.
    let updated = vec![AgentUsageSourceSync {
        source: AgentUsageSource {
            source_key: "/tmp/claude-1.jsonl".into(),
            agent: "claude-code".into(),
            mtime_ns: 200,
            size_bytes: 900,
            wal_mtime_ns: 0,
            wal_size_bytes: 0,
            parser_version: 1,
            sessions: r#"["s1"]"#.into(),
        },
        buckets: vec![AgentUsageHourlyInput {
            hour_ms,
            model: "claude-haiku-4-5".into(),
            provider_hint: "anthropic".into(),
            claim_session: String::new(),
            turns: 2,
            uncached_input_tokens: 250,
            cache_read_tokens: 40,
            cache_write_tokens: 10,
            output_tokens: 60,
            stored_cost_nanos: 0,
        }],
    }];
    store
        .sync_agent_usage(&updated, &["/tmp/ag-transcript.jsonl".into()])
        .await
        .unwrap();

    // Even when claude-1.jsonl is deleted from disk (no further sync updates), its archived rows stay durable.
    let sources = store.agent_usage_sources().await.unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].source_key, "/tmp/claude-1.jsonl");
    let rows = store.agent_usage_hourly(None).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].turns, 2);
    assert_eq!(rows[0].uncached_input_tokens, 250);
    store.close().await.unwrap();
}

#[tokio::test]
async fn v5_database_upgrades_to_v6_and_accepts_new_usage_agents() {
    use openlynx_control::personal::activity::{
        AgentUsageHourlyInput, AgentUsageSource, AgentUsageSourceSync,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v5.db");
    std::fs::write(&path, []).unwrap();
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,\n    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,\n    CHECK (\n        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)\n        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)\n    )\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER CHECK (cache_write_tokens >= 0),\n    service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE TABLE usage_hourly (\n    hour_ms INTEGER NOT NULL,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    model TEXT NOT NULL,\n    requests INTEGER NOT NULL CHECK (requests >= 0),\n    succeeded INTEGER NOT NULL CHECK (succeeded >= 0),\n    requests_with_usage INTEGER NOT NULL CHECK (requests_with_usage >= 0),\n    input_tokens INTEGER NOT NULL CHECK (input_tokens >= 0),\n    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),\n    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),\n    PRIMARY KEY (hour_ms, kind, model)\n) STRICT",
        "CREATE TABLE agent_usage_sources (\n    source_key TEXT PRIMARY KEY,\n    agent TEXT NOT NULL CHECK (agent IN ('claude-code', 'codex', 'antigravity', 'opencode')),\n    mtime_ns INTEGER NOT NULL CHECK (mtime_ns >= 0),\n    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),\n    wal_mtime_ns INTEGER NOT NULL CHECK (wal_mtime_ns >= 0),\n    wal_size_bytes INTEGER NOT NULL CHECK (wal_size_bytes >= 0),\n    parser_version INTEGER NOT NULL CHECK (parser_version >= 1),\n    sessions TEXT NOT NULL\n) STRICT",
        "CREATE TABLE agent_usage_hourly (\n    source_key TEXT NOT NULL,\n    hour_ms INTEGER NOT NULL,\n    agent TEXT NOT NULL CHECK (agent IN ('claude-code', 'codex', 'antigravity', 'opencode')),\n    model TEXT NOT NULL,\n    provider_hint TEXT NOT NULL,\n    claim_session TEXT NOT NULL,\n    turns INTEGER NOT NULL CHECK (turns >= 0),\n    uncached_input_tokens INTEGER NOT NULL CHECK (uncached_input_tokens >= 0),\n    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),\n    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),\n    stored_cost_nanos INTEGER NOT NULL CHECK (stored_cost_nanos >= 0),\n    PRIMARY KEY (source_key, hour_ms, model, provider_hint, claim_session)\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "CREATE INDEX agent_usage_hourly_hour ON agent_usage_hourly(hour_ms)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v5-key')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 7)",
        "INSERT INTO agent_usage_sources VALUES ('/tmp/claude.jsonl', 'claude-code', 100, 200, 0, 0, 2, '[\"c1\"]')",
        "INSERT INTO agent_usage_hourly VALUES ('/tmp/claude.jsonl', 1797825600000, 'claude-code', 'claude-haiku-4-5', 'anthropic', '', 1, 100, 10, 5, 20, 0)",
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 5",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open_existing(&path).await.unwrap();
    let hour_ms = 1_797_825_600_000i64;
    let new_agents = ["cline", "openclaw", "deepseek-harness"]
        .into_iter()
        .map(|agent| AgentUsageSourceSync {
            source: AgentUsageSource {
                source_key: format!("/tmp/{agent}.jsonl"),
                agent: agent.into(),
                mtime_ns: 100,
                size_bytes: 200,
                wal_mtime_ns: 0,
                wal_size_bytes: 0,
                parser_version: 2,
                sessions: format!(r#"["{agent}-1"]"#),
            },
            buckets: vec![AgentUsageHourlyInput {
                hour_ms,
                model: "deepseek-chat".into(),
                provider_hint: "deepseek".into(),
                claim_session: String::new(),
                turns: 1,
                uncached_input_tokens: 42,
                cache_read_tokens: 8,
                cache_write_tokens: 0,
                output_tokens: 12,
                stored_cost_nanos: 0,
            }],
        })
        .collect::<Vec<_>>();
    store.sync_agent_usage(&new_agents, &[]).await.unwrap();

    let sources = store.agent_usage_sources().await.unwrap();
    assert_eq!(sources.len(), 4);
    let rows = store.agent_usage_hourly(None).await.unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().any(|r| r.agent == "claude-code"));
    assert!(rows.iter().any(|r| r.agent == "cline"));
    assert!(rows.iter().any(|r| r.agent == "openclaw"));
    assert!(rows.iter().any(|r| r.agent == "deepseek-harness"));
    store.close().await.unwrap();

    let before = std::fs::read(&path).unwrap();
    let reopened = Store::open_existing(&path).await.unwrap();
    reopened.close().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn v6_database_upgrades_to_v7_and_persists_log_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v6.db");
    std::fs::write(&path, []).unwrap();
    let mut db = connect(&path).await;
    for sql in [
        "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, name TEXT, apis TEXT) STRICT",
        "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT, alias TEXT, type TEXT) STRICT",
        "CREATE TABLE mcps (\n    id TEXT PRIMARY KEY, url TEXT, api_key TEXT,\n    command TEXT, args TEXT, env TEXT, cwd TEXT, allowed_tools TEXT NOT NULL,\n    CHECK (\n        (url IS NOT NULL AND command IS NULL AND args IS NULL AND env IS NULL AND cwd IS NULL)\n        OR (command IS NOT NULL AND url IS NULL AND api_key IS NULL)\n    )\n) STRICT",
        "CREATE TABLE keys (\n    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)\n) STRICT",
        "CREATE TABLE logs (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),\n    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,\n    model TEXT, protocol TEXT, usage_state TEXT,\n    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),\n    total_tokens INTEGER CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER CHECK (cache_write_tokens >= 0),\n    service TEXT, method TEXT, tool TEXT\n) STRICT",
        "CREATE TABLE settings (\n    id INTEGER PRIMARY KEY CHECK (id = 1),\n    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295),\n    console_password_hash TEXT\n) STRICT",
        "CREATE TABLE usage_hourly (\n    hour_ms INTEGER NOT NULL,\n    kind TEXT NOT NULL CHECK (kind IN ('model', 'mcp')),\n    model TEXT NOT NULL,\n    requests INTEGER NOT NULL CHECK (requests >= 0),\n    succeeded INTEGER NOT NULL CHECK (succeeded >= 0),\n    requests_with_usage INTEGER NOT NULL CHECK (requests_with_usage >= 0),\n    input_tokens INTEGER NOT NULL CHECK (input_tokens >= 0),\n    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),\n    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),\n    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),\n    PRIMARY KEY (hour_ms, kind, model)\n) STRICT",
        "CREATE TABLE agent_usage_sources (\n    source_key TEXT PRIMARY KEY,\n    agent TEXT NOT NULL CHECK (length(trim(agent)) > 0),\n    mtime_ns INTEGER NOT NULL CHECK (mtime_ns >= 0),\n    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),\n    wal_mtime_ns INTEGER NOT NULL CHECK (wal_mtime_ns >= 0),\n    wal_size_bytes INTEGER NOT NULL CHECK (wal_size_bytes >= 0),\n    parser_version INTEGER NOT NULL CHECK (parser_version >= 1),\n    sessions TEXT NOT NULL\n) STRICT",
        "CREATE TABLE agent_usage_hourly (\n    source_key TEXT NOT NULL,\n    hour_ms INTEGER NOT NULL,\n    agent TEXT NOT NULL CHECK (length(trim(agent)) > 0),\n    model TEXT NOT NULL,\n    provider_hint TEXT NOT NULL,\n    claim_session TEXT NOT NULL,\n    turns INTEGER NOT NULL CHECK (turns >= 0),\n    uncached_input_tokens INTEGER NOT NULL CHECK (uncached_input_tokens >= 0),\n    cache_read_tokens INTEGER NOT NULL CHECK (cache_read_tokens >= 0),\n    cache_write_tokens INTEGER NOT NULL CHECK (cache_write_tokens >= 0),\n    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),\n    stored_cost_nanos INTEGER NOT NULL CHECK (stored_cost_nanos >= 0),\n    PRIMARY KEY (source_key, hour_ms, model, provider_hint, claim_session)\n) STRICT",
        "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
        "CREATE INDEX logs_kind_id ON logs(kind, id)",
        "CREATE INDEX agent_usage_hourly_hour ON agent_usage_hourly(hour_ms)",
        "INSERT INTO keys (id, secret) VALUES ('default', 'sk-v6-key')",
        "INSERT INTO settings (id, log_retention_days) VALUES (1, 7)",
        "INSERT INTO logs (id, kind, timestamp_ms, duration_ms, status, outcome, model, protocol, usage_state, input_tokens, output_tokens, total_tokens) VALUES (7, 'model', CAST(unixepoch('subsec') * 1000 AS INTEGER), 15, 200, 'complete', 'gpt-5', 'responses', 'complete', 3, 2, 5)",
        "PRAGMA application_id = 0x4f4c5958",
        "PRAGMA user_version = 6",
    ] {
        sqlx::query(sql).execute(&mut db).await.unwrap();
    }
    db.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut store = Store::open_existing(&path).await.unwrap();
    let existing = store.logs(None, None, 10).await.unwrap();
    assert_eq!(existing.len(), 1);
    assert_eq!(existing[0].id, 7);
    assert_eq!(existing[0].entry.upstream_protocol, None);
    assert_eq!(existing[0].entry.upstream_status, None);
    assert_eq!(existing[0].entry.error_code, None);
    assert_eq!(existing[0].entry.error_detail, None);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let diag = LogEntry {
        status: 502,
        outcome: "error".into(),
        protocol: Some("messages".into()),
        usage_state: Some("missing".into()),
        upstream_protocol: Some("responses".into()),
        upstream_status: Some(200),
        error_code: Some("upstream_error".into()),
        error_detail: Some("Upstream responses decode failed: unknown field foo".into()),
        ..model_log(now)
    };
    store.append_log(&diag).await.unwrap();

    let oversized = LogEntry {
        error_detail: Some("x".repeat(513)),
        ..diag.clone()
    };
    assert!(matches!(
        store.append_log(&oversized).await,
        Err(openlynx_control::Error::InvalidResource(_))
    ));

    let logs = store.logs(None, None, 10).await.unwrap();
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0].id, 8);
    assert_eq!(logs[0].entry, diag);
    store.close().await.unwrap();

    let before = std::fs::read(&path).unwrap();
    let reopened = Store::open_existing(&path).await.unwrap();
    reopened.close().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
