use super::{collect_files_with_extension, events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv, encode_cost_nanos};
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use serde::Deserialize;
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) async fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
) {
    let dirs = discover_dirs(env);
    for dir in &dirs {
        for db_name in ["opencode.db", "opencode-stable.db"] {
            let db_path = dir.join(db_name);
            if !db_path.is_file() {
                continue;
            }
            let Some(fp) = FileFingerprint::of(&db_path, true) else {
                continue;
            };
            let key = db_path.to_string_lossy().into_owned();
            if is_fresh(known_map.get(key.as_str()), fp) {
                continue;
            }
            let mut seen_ids = HashSet::new();
            let mut deduped = Vec::new();
            for ev in parse_sqlite_db(&db_path).await {
                if ev
                    .dedupe_key
                    .as_ref()
                    .is_none_or(|id| seen_ids.insert(id.clone()))
                {
                    deduped.push(ev);
                }
            }
            updates.push(events_to_sync(
                key,
                UsageAgentId::OpenCode,
                fp,
                deduped,
                None,
            ));
        }

        let legacy_dir = dir.join("storage/message");
        if legacy_dir.is_dir() {
            let mut json_files = Vec::new();
            collect_files_with_extension(&legacy_dir, "json", &mut json_files);
            json_files.sort();
            for path in json_files {
                let Some(fp) = FileFingerprint::of(&path, false) else {
                    continue;
                };
                let key = path.to_string_lossy().into_owned();
                if is_fresh(known_map.get(key.as_str()), fp) {
                    continue;
                }
                let events = parse_legacy_json(&path);
                updates.push(events_to_sync(
                    key,
                    UsageAgentId::OpenCode,
                    fp,
                    events,
                    None,
                ));
            }
        }
    }
}

fn discover_dirs(env: &UsageEnv) -> Vec<PathBuf> {
    let overrides = env.env_paths("OPENCODE_DATA_DIR");
    if !overrides.is_empty() {
        return overrides;
    }
    let data_home = env
        .env_path("XDG_DATA_HOME")
        .cloned()
        .unwrap_or_else(|| env.home_dir.join(".local/share"));
    let dir = data_home.join("opencode");
    if dir.exists() { vec![dir] } else { Vec::new() }
}

#[derive(Deserialize)]
struct OpenCodeTokens {
    #[serde(default)]
    input: u64,
    #[serde(default)]
    output: u64,
    #[serde(default)]
    reasoning: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    cache: Option<OpenCodeCache>,
}

#[derive(Deserialize)]
struct OpenCodeCache {
    #[serde(default)]
    read: u64,
    #[serde(default)]
    write: u64,
}

#[derive(Deserialize)]
struct OpenCodeTime {
    #[serde(default)]
    created: Option<i64>,
}

#[derive(Deserialize)]
struct OpenCodeModelRef {
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "modelID", default)]
    model_id: Option<String>,
    #[serde(rename = "providerID", default)]
    provider_id: Option<String>,
}

#[derive(Deserialize)]
struct OpenCodePayload {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    tokens: Option<OpenCodeTokens>,
    #[serde(rename = "modelID", default)]
    model_id: Option<String>,
    #[serde(rename = "providerID", default)]
    provider_id: Option<String>,
    #[serde(default)]
    model: Option<OpenCodeModelRef>,
    #[serde(default)]
    time: Option<OpenCodeTime>,
    #[serde(default)]
    cost: Option<f64>,
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "sessionID", default)]
    session_id: Option<String>,
    #[serde(default)]
    content: Option<Vec<serde_json::Value>>,
}

async fn parse_sqlite_db(path: &Path) -> Vec<RawUsageEvent> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .pragma("trusted_schema", "OFF");
    let Ok(mut conn) = SqliteConnection::connect_with(&options).await else {
        return Vec::new();
    };

    let mut events = Vec::new();
    if table_exists(&mut conn, "message").await {
        if let Ok(rows) = sqlx::query("SELECT id, session_id, time_created, data FROM message")
            .fetch_all(&mut conn)
            .await
        {
            for row in rows {
                let id: Option<String> = row.try_get("id").ok();
                let session_id: Option<String> = row.try_get("session_id").ok();
                let time_created: Option<i64> = row.try_get("time_created").ok();
                let data: Option<String> = row.try_get("data").ok();
                if let Some(data) = data
                    && let Some(ev) = parse_payload(&data, id, session_id, time_created, None)
                {
                    events.push(ev);
                }
            }
        }
    }

    if table_exists(&mut conn, "session_message").await {
        if let Ok(rows) = sqlx::query(
            "SELECT id, session_id, type, time_created, data FROM session_message
             WHERE type IN ('assistant', 'compaction')",
        )
        .fetch_all(&mut conn)
        .await
        {
            for row in rows {
                let id: Option<String> = row.try_get("id").ok();
                let session_id: Option<String> = row.try_get("session_id").ok();
                let kind: Option<String> = row.try_get("type").ok();
                let time_created: Option<i64> = row.try_get("time_created").ok();
                let data: Option<String> = row.try_get("data").ok();
                if let Some(data) = data
                    && let Some(ev) =
                        parse_payload(&data, id, session_id, time_created, kind.as_deref())
                {
                    events.push(ev);
                }
            }
        }
    }

    let _ = conn.close().await;
    events
}

async fn table_exists(conn: &mut SqliteConnection, name: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
    )
    .bind(name)
    .fetch_one(conn)
    .await
    .unwrap_or(0)
        > 0
}

fn parse_legacy_json(path: &Path) -> Vec<RawUsageEvent> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_payload(&text, None, None, None, None)
        .into_iter()
        .collect()
}

fn parse_payload(
    raw: &str,
    row_id: Option<String>,
    row_session_id: Option<String>,
    row_created: Option<i64>,
    row_kind: Option<&str>,
) -> Option<RawUsageEvent> {
    let parsed: OpenCodePayload = serde_json::from_str(raw).ok()?;
    if let Some(kind) = row_kind {
        if kind == "compaction" && parsed.status.as_deref() != Some("completed") {
            return None;
        }
    } else if parsed.role.as_deref().is_some_and(|r| r != "assistant") {
        return None;
    }

    let tokens = parsed.tokens?;
    let cache_read = tokens.cache.as_ref().map_or(0, |c| c.read);
    let cache_write = tokens.cache.as_ref().map_or(0, |c| c.write);
    let base_sum = tokens
        .input
        .saturating_add(tokens.output)
        .saturating_add(cache_read)
        .saturating_add(cache_write);
    let extra_reasoning = if tokens.total >= base_sum.saturating_add(tokens.reasoning) {
        tokens.reasoning
    } else {
        0
    };
    let output_tokens = tokens.output.saturating_add(extra_reasoning);
    if tokens.input == 0 && output_tokens == 0 && cache_read == 0 && cache_write == 0 {
        return None;
    }

    let model = parsed
        .model
        .as_ref()
        .and_then(|m| m.id.clone().or_else(|| m.model_id.clone()))
        .or(parsed.model_id)
        .filter(|s| !s.trim().is_empty())?;
    let provider = parsed
        .model
        .as_ref()
        .and_then(|m| m.provider_id.clone())
        .or(parsed.provider_id);

    let ts = parsed
        .time
        .and_then(|t| t.created)
        .or(row_created)
        .filter(|&ms| ms > 0)?;

    let native_claude_session_id = if provider.as_deref() == Some("claude-agent") {
        parsed.content.as_ref().and_then(|items| {
            items.iter().find_map(|item| {
                item.get("native")
                    .and_then(|n| n.get("sessionID"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
        })
    } else {
        None
    };

    Some(RawUsageEvent {
        agent: UsageAgentId::OpenCode,
        timestamp_ms: ts,
        model,
        provider_hint: provider,
        session_id: row_session_id
            .or(parsed.session_id)
            .unwrap_or_else(|| "unknown".to_string()),
        dedupe_key: row_id.or(parsed.id),
        native_claude_session_id,
        uncached_input_tokens: tokens.input,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        output_tokens,
        stored_cost: encode_cost_nanos(parsed.cost),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_opencode_db_and_skips_claimed_claude_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let oc_dir = dir.path().join(".local/share/opencode");
        std::fs::create_dir_all(&oc_dir).unwrap();
        let db_path = oc_dir.join("opencode.db");
        std::fs::write(&db_path, []).unwrap();

        let opts = SqliteConnectOptions::new().filename(&db_path);
        let mut conn = SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::query(
            "CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query("INSERT INTO message VALUES ('m1', 'oc-1', 1797825600000, ?)")
            .bind(r#"{"role":"assistant","modelID":"gpt-5.4-mini","providerID":"openai","tokens":{"input":200,"output":30,"reasoning":0,"total":280,"cache":{"read":50,"write":0}},"cost":0.01}"#)
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO message VALUES ('m2', 'oc-2', 1797825600000, ?)")
            .bind(r#"{"role":"assistant","modelID":"claude-sonnet-4","providerID":"claude-agent","tokens":{"input":100,"output":10,"reasoning":0,"total":110,"cache":{"read":0,"write":0}},"content":[{"native":{"sessionID":"claude-s1"}}]}"#)
            .execute(&mut conn)
            .await
            .unwrap();
        conn.close().await.unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let mut updates = Vec::new();
        plan_sync(&env, &HashMap::new(), &mut updates).await;
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].buckets.len(), 2);
        let direct = updates[0]
            .buckets
            .iter()
            .find(|b| b.model == "gpt-5.4-mini")
            .unwrap();
        assert_eq!(direct.uncached_input_tokens, 200);
        assert_eq!(direct.cache_read_tokens, 50);
        assert_eq!(direct.output_tokens, 30);
        let claimed = updates[0]
            .buckets
            .iter()
            .find(|b| b.model == "claude-sonnet-4")
            .unwrap();
        assert_eq!(claimed.claim_session, "claude-s1");
    }
}
