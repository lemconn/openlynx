use super::{events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv, encode_cost_nanos};
use crate::time::parse_rfc3339_ms;
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use serde_json::Value;
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const MAX_DIR_DEPTH: usize = 10;

pub(crate) async fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
    superseded_keys: &mut Vec<String>,
) {
    let roots = discover_roots(env);
    let mut on_disk_db_keys = HashSet::new();
    let mut db_sessions = HashSet::new();

    for db_path in discover_agent_databases(&roots) {
        let Some(fp) = FileFingerprint::of(&db_path, true) else {
            continue;
        };
        let key = db_path.to_string_lossy().into_owned();
        on_disk_db_keys.insert(key.clone());
        if is_fresh(known_map.get(key.as_str()), fp) {
            if let Some(src) = known_map.get(key.as_str())
                && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
            {
                db_sessions.extend(sessions);
            }
            continue;
        }
        let events = parse_sqlite_file(&db_path).await;
        for ev in &events {
            if !ev.session_id.trim().is_empty() {
                db_sessions.insert(ev.session_id.clone());
            }
        }
        updates.push(events_to_sync(
            key,
            UsageAgentId::OpenClaw,
            fp,
            events,
            None,
        ));
    }

    for src in known_map.values() {
        if src.agent == UsageAgentId::OpenClaw.as_str()
            && src.source_key.ends_with(".sqlite")
            && src.parser_version == crate::agents::PARSER_VERSION
            && !on_disk_db_keys.contains(src.source_key.as_str())
            && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
        {
            db_sessions.extend(sessions);
        }
    }

    let jsonl_files = discover_session_files(&roots);
    let mut active_jsonl_keys = HashSet::new();
    let mut archived_session_bases = HashSet::new();

    for path in &jsonl_files {
        let Some((session_id, is_archived)) = session_info_from_path(path) else {
            continue;
        };
        let key = path.to_string_lossy().into_owned();
        if db_sessions.contains(&session_id) {
            if known_map.contains_key(key.as_str()) {
                superseded_keys.push(key);
            }
            continue;
        }
        if !is_archived {
            active_jsonl_keys.insert(key.clone());
        } else if let Some(parent) = path.parent() {
            archived_session_bases.insert(parent.join(format!("{session_id}.jsonl")));
        }

        let Some(fp) = FileFingerprint::of(path, false) else {
            continue;
        };
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let events = parse_jsonl_file(path, &session_id);
        let explicit = if events.is_empty() {
            None
        } else {
            Some(vec![session_id])
        };
        updates.push(events_to_sync(
            key,
            UsageAgentId::OpenClaw,
            fp,
            events,
            explicit,
        ));
    }

    // If a session file was renamed to `.jsonl.deleted.*` or `.jsonl.reset.*` and the original
    // `.jsonl` no longer exists on disk, supersede the old `.jsonl` key to prevent double counting.
    for old_base in archived_session_bases {
        let old_key = old_base.to_string_lossy().into_owned();
        if !active_jsonl_keys.contains(&old_key) && known_map.contains_key(old_key.as_str()) {
            superseded_keys.push(old_key);
        }
    }
}

fn discover_roots(env: &UsageEnv) -> Vec<PathBuf> {
    let custom = env.env_paths("OPENCLAW_DIR");
    if !custom.is_empty() {
        return custom;
    }
    [".openclaw", ".clawdbot", ".moltbot", ".moldbot"]
        .into_iter()
        .map(|name| env.home_dir.join(name))
        .collect()
}

fn discover_agent_databases(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for root in roots {
        let agents_dir = root.join("agents");
        let Ok(entries) = fs::read_dir(&agents_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let db_path = entry.path().join("agent").join("openclaw-agent.sqlite");
            if fs::symlink_metadata(&db_path).is_ok_and(|m| m.file_type().is_file())
                && seen.insert(db_path.clone())
            {
                out.push(db_path);
            }
        }
    }
    out.sort();
    out
}

fn discover_session_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut visited_dirs = HashSet::new();
    for root in roots {
        walk_jsonl(root, 0, &mut visited_dirs, &mut out);
    }
    out.sort();
    out
}

fn walk_jsonl(
    dir: &Path,
    depth: usize,
    visited_dirs: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    if depth > MAX_DIR_DEPTH {
        return;
    }
    let Ok(canon) = fs::canonicalize(dir) else {
        return;
    };
    if !visited_dirs.insert(canon) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            walk_jsonl(&path, depth + 1, visited_dirs, out);
        } else if ft.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_openclaw_session_file)
        {
            out.push(path);
        }
    }
}

fn is_openclaw_session_file(name: &str) -> bool {
    let Some(index) = name.find(".jsonl") else {
        return false;
    };
    let suffix = &name[index..];
    suffix == ".jsonl"
        || suffix.starts_with(".jsonl.deleted.")
        || suffix.starts_with(".jsonl.reset.")
}

fn session_info_from_path(path: &Path) -> Option<(String, bool)> {
    let name = path.file_name()?.to_str()?;
    let index = name.find(".jsonl")?;
    let session_id = name[..index].trim();
    if session_id.is_empty() {
        return None;
    }
    let is_archived = &name[index..] != ".jsonl";
    Some((session_id.to_string(), is_archived))
}

#[derive(Default)]
struct TranscriptState {
    current_model: Option<String>,
    current_provider: Option<String>,
    seen_event_ids: HashSet<(String, String)>,
    seen_contents: HashSet<(String, i64, String, u64, u64, u64, u64)>,
}

impl TranscriptState {
    fn reset_session(&mut self) {
        self.current_model = None;
        self.current_provider = None;
    }

    fn feed_json(
        &mut self,
        session_id: &str,
        raw: &str,
        fallback_ts_ms: Option<i64>,
    ) -> Option<RawUsageEvent> {
        if !(raw.contains("\"model_change\"")
            || raw.contains("\"model-snapshot\"")
            || raw.contains("\"usage\""))
        {
            return None;
        }
        let Ok(record) = serde_json::from_str::<Value>(raw) else {
            return None;
        };
        let record_type = record.get("type").and_then(Value::as_str);
        if record_type == Some("model_change")
            || (record_type == Some("custom")
                && record.get("customType").and_then(Value::as_str) == Some("model-snapshot"))
        {
            let source = record
                .get("data")
                .filter(|v| v.is_object())
                .unwrap_or(&record);
            if let Some(model) =
                non_empty_str(source, "modelId").or_else(|| non_empty_str(source, "model"))
            {
                self.current_model = Some(model.to_string());
                self.current_provider = non_empty_str(source, "provider").map(str::to_string);
            }
            return None;
        }

        if record_type != Some("message") {
            return None;
        }
        let message = record.get("message").and_then(Value::as_object)?;
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            return None;
        }
        let usage = message.get("usage").and_then(Value::as_object)?;
        let uncached_input = lenient_u64(usage.get("input"));
        let output = lenient_u64(usage.get("output"));
        let cache_read = lenient_u64(usage.get("cacheRead"));
        let cache_write = lenient_u64(usage.get("cacheWrite"));
        if uncached_input
            .saturating_add(output)
            .saturating_add(cache_read)
            .saturating_add(cache_write)
            == 0
        {
            return None;
        }

        let timestamp_ms = parse_timestamp(message.get("timestamp"))
            .or_else(|| parse_timestamp(record.get("timestamp")))
            .or_else(|| fallback_ts_ms.filter(|ts| *ts > 0))?;

        let model = non_empty_str_map(message, "modelId")
            .or_else(|| non_empty_str_map(message, "model"))
            .or_else(|| non_empty_str(&record, "modelId"))
            .or_else(|| non_empty_str(&record, "model"))
            .map(str::to_string)
            .or_else(|| self.current_model.clone())
            .unwrap_or_else(|| "unknown".to_string());

        let provider_hint = non_empty_str_map(message, "provider")
            .or_else(|| non_empty_str(&record, "provider"))
            .map(str::to_string)
            .or_else(|| self.current_provider.clone());

        let event_id = non_empty_str(&record, "id").map(str::to_string);
        if let Some(ref eid) = event_id
            && !self
                .seen_event_ids
                .insert((session_id.to_string(), eid.clone()))
        {
            return None;
        }
        let content_sig = (
            session_id.to_string(),
            timestamp_ms,
            model.clone(),
            uncached_input,
            cache_read,
            cache_write,
            output,
        );
        if !self.seen_contents.insert(content_sig) {
            return None;
        }

        let stored_cost = encode_cost_nanos(
            usage
                .get("cost")
                .and_then(Value::as_object)
                .and_then(|c| c.get("total"))
                .and_then(Value::as_f64),
        );

        Some(RawUsageEvent {
            agent: UsageAgentId::OpenClaw,
            timestamp_ms,
            model,
            provider_hint,
            session_id: session_id.to_string(),
            dedupe_key: event_id,
            native_claude_session_id: None,
            uncached_input_tokens: uncached_input,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            output_tokens: output,
            stored_cost,
        })
    }
}

async fn parse_sqlite_file(path: &Path) -> Vec<RawUsageEvent> {
    let opts = SqliteConnectOptions::new().filename(path).read_only(true);
    let Ok(mut conn) = SqliteConnection::connect_with(&opts).await else {
        return Vec::new();
    };
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'transcript_events'",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap_or(0);
    if table_exists == 0 {
        let _ = conn.close().await;
        return Vec::new();
    }

    let rows = sqlx::query(
        "SELECT session_id, event_json, created_at FROM transcript_events ORDER BY session_id ASC, seq ASC",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap_or_default();
    let _ = conn.close().await;

    let mut events = Vec::new();
    let mut state = TranscriptState::default();
    let mut last_session = String::new();
    for row in rows {
        let Ok(session_id) = row.try_get::<String, _>(0) else {
            continue;
        };
        let Ok(event_json) = row.try_get::<String, _>(1) else {
            continue;
        };
        let created_at: Option<i64> = row.try_get(2).ok();
        if session_id != last_session {
            state.reset_session();
            last_session = session_id.clone();
        }
        if let Some(ev) = state.feed_json(&session_id, &event_json, created_at) {
            events.push(ev);
        }
    }
    events
}

fn parse_jsonl_file(path: &Path, session_id: &str) -> Vec<RawUsageEvent> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut state = TranscriptState::default();
    let mut events = Vec::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Some(ev) = state.feed_json(session_id, line.trim(), None) {
                    events.push(ev);
                }
            }
            Err(_) => break,
        }
    }
    events
}

fn non_empty_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn non_empty_str_map<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn lenient_u64(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn parse_timestamp(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    match value {
        Value::Number(n) => {
            if let Some(ms) = n.as_i64() {
                (ms > 0).then_some(ms)
            } else {
                n.as_f64()
                    .filter(|f| f.is_finite() && *f > 0.0)
                    .map(|f| f as i64)
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(ms) = trimmed.parse::<i64>() {
                (ms > 0).then_some(ms)
            } else {
                parse_rfc3339_ms(trimmed)
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn parses_sqlite_and_supersedes_migrated_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let agent_dir = dir.path().join(".openclaw/agents/main/agent");
        let sessions_dir = dir.path().join(".openclaw/agents/main/sessions");
        fs::create_dir_all(&agent_dir).unwrap();
        fs::create_dir_all(&sessions_dir).unwrap();

        let db_path = agent_dir.join("openclaw-agent.sqlite");
        let mut conn = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&db_path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE transcript_events (session_id TEXT NOT NULL, seq INTEGER NOT NULL, event_json TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (session_id, seq))",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        for (seq, json) in [
            (
                0_i64,
                r#"{"id":"e1","type":"model_change","modelId":"gpt-5.2","provider":"openai"}"#,
            ),
            (
                1_i64,
                r#"{"id":"e2","type":"message","message":{"role":"assistant","usage":{"input":1660,"output":55,"cacheRead":108928,"cost":{"total":0.02}},"timestamp":1769753935279}}"#,
            ),
        ] {
            sqlx::query(
                "INSERT INTO transcript_events (session_id, seq, event_json, created_at) VALUES ('s1', ?, ?, 1769753935279)",
            )
            .bind(seq)
            .bind(json)
            .execute(&mut conn)
            .await
            .unwrap();
        }
        conn.close().await.unwrap();

        // Duplicate JSONL for s1 (must be ignored because s1 is in SQLite) + separate s2 JSONL
        let s1_jsonl = sessions_dir.join("s1.jsonl");
        fs::write(
            &s1_jsonl,
            r#"{"type":"message","message":{"role":"assistant","model":"gpt-5.2","usage":{"input":1660,"output":55,"cacheRead":108928},"timestamp":1769753935279}}"#,
        )
        .unwrap();
        fs::write(
            sessions_dir.join("s2.jsonl"),
            concat!(
                r#"{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}"#,
                "\n",
                r#"{"type":"message","message":{"role":"assistant","usage":{"input":50,"output":10},"timestamp":1769753935279}}"#,
                "\n",
                r#"{"type":"message","message":{"role":"assistant","usage":{"input":50,"output":10},"timestamp":1769753935279}}"#,
                "\n",
            ),
        )
        .unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let known_src = AgentUsageSource {
            source_key: s1_jsonl.to_string_lossy().into_owned(),
            agent: "openclaw".into(),
            mtime_ns: 1,
            size_bytes: 1,
            wal_mtime_ns: 0,
            wal_size_bytes: 0,
            parser_version: crate::agents::PARSER_VERSION,
            sessions: r#"["s1"]"#.into(),
        };
        let mut known_map = HashMap::new();
        known_map.insert(known_src.source_key.as_str(), &known_src);

        let mut updates = Vec::new();
        let mut superseded = Vec::new();
        plan_sync(&env, &known_map, &mut updates, &mut superseded).await;

        assert_eq!(superseded, vec![known_src.source_key]);
        assert_eq!(updates.len(), 2);
        let sqlite_update = updates
            .iter()
            .find(|u| u.source.source_key.ends_with(".sqlite"))
            .unwrap();
        assert_eq!(sqlite_update.buckets[0].model, "gpt-5.2");
        assert_eq!(sqlite_update.buckets[0].uncached_input_tokens, 1660);

        let s2_update = updates
            .iter()
            .find(|u| u.source.source_key.ends_with("s2.jsonl"))
            .unwrap();
        assert_eq!(s2_update.buckets[0].turns, 1);
        assert_eq!(s2_update.buckets[0].model, "claude-sonnet-4-5");
    }
}
