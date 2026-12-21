mod proto;

use super::{collect_files_with_extension, events_to_sync, is_fresh};
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv};
use crate::time::parse_rfc3339_ms;
use openlynx_connect::AgentId;
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use proto::{
    ModelUsage, parse_generator_metadata, parse_step_metadata, parse_trajectory_timestamp,
};
use serde::Deserialize;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const DEFAULT_MODEL: &str = "gemini-internal-model";

pub(crate) async fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
    superseded_keys: &mut Vec<String>,
) {
    let roots = discover_roots(env);
    let db_files = discover_db_files(&roots);

    let mut db_sessions = HashSet::new();
    for src in known_map.values() {
        if src.agent == AgentId::Antigravity.as_str()
            && src.source_key.ends_with(".db")
            && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
        {
            db_sessions.extend(sessions);
        }
    }
    for path in &db_files {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && !stem.trim().is_empty()
        {
            db_sessions.insert(stem.to_string());
        }
    }

    for path in &db_files {
        let Some(fp) = FileFingerprint::of(path, true) else {
            continue;
        };
        let key = path.to_string_lossy().into_owned();
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let parsed = dedupe_events(parse_sqlite_file(path).await);
        let explicit = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| vec![s.to_string()]);
        updates.push(events_to_sync(
            key,
            AgentId::Antigravity,
            fp,
            parsed,
            explicit,
        ));
    }

    // Fallback to brain/*/transcript.jsonl only for sessions not present in conversations/*.db.
    let transcripts = discover_transcripts(&roots);
    for path in transcripts {
        let session_id = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("unknown");
        let key = path.to_string_lossy().into_owned();
        if db_sessions.contains(session_id) {
            if known_map.contains_key(key.as_str()) {
                superseded_keys.push(key);
            }
            continue;
        }
        let Some(fp) = FileFingerprint::of(&path, false) else {
            continue;
        };
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let parsed = dedupe_events(parse_transcript_file(&path));
        updates.push(events_to_sync(
            key,
            AgentId::Antigravity,
            fp,
            parsed,
            Some(vec![session_id.to_string()]),
        ));
    }
}

fn discover_roots(env: &UsageEnv) -> Vec<PathBuf> {
    let overrides = env.env_paths("ANTIGRAVITY_DATA_DIR");
    if !overrides.is_empty() {
        return overrides;
    }
    let mut roots = vec![
        env.home_dir.join(".gemini/antigravity"),
        env.home_dir.join(".gemini/antigravity-cli"),
        env.home_dir.join(".gemini/antigravity-ide"),
        env.home_dir.join(".gemini/antigravity-acp"),
        env.home_dir.join(".config/antigravity"),
    ];
    if let Some(xdg) = env.env_path("XDG_CONFIG_HOME") {
        roots.push(xdg.join("antigravity"));
    }
    roots
}

fn discover_db_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let conv = if root.join("conversations").is_dir() {
            root.join("conversations")
        } else {
            root.clone()
        };
        if !conv.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_files_with_extension(&conv, "db", &mut files);
        for path in files {
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(canon) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn discover_transcripts(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let brain = root.join("brain");
        if !brain.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(brain) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path().join(".system_generated/logs/transcript.jsonl");
            if candidate.is_file() {
                out.push(candidate);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

async fn parse_sqlite_file(path: &Path) -> Vec<RawUsageEvent> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .pragma("trusted_schema", "OFF");
    let Ok(mut conn) = SqliteConnection::connect_with(&options).await else {
        return Vec::new();
    };
    let has_gen: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'gen_metadata'",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap_or(0);
    if has_gen == 0 {
        let _ = conn.close().await;
        return Vec::new();
    }

    let session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let trajectory_ts = read_trajectory_ts(&mut conn).await;
    let gen_rows = read_blob_rows(&mut conn, "gen_metadata").await;
    let step_rows = read_blob_rows(&mut conn, "steps").await;
    let _ = conn.close().await;

    let mut parsed_gens = Vec::with_capacity(gen_rows.len());
    for (idx, blob) in gen_rows {
        if let Ok(meta) = parse_generator_metadata(&blob) {
            parsed_gens.push((idx, meta));
        }
    }
    let mut parsed_steps = Vec::with_capacity(step_rows.len());
    for (idx, blob) in step_rows {
        if let Ok(meta) = parse_step_metadata(&blob) {
            parsed_steps.push((idx, meta));
        }
    }

    let mut identity_ts: HashMap<String, i64> = HashMap::new();
    for (idx, meta) in &parsed_steps {
        if let Some(ts) = meta.timestamp_ms {
            identity_ts
                .entry(format!("step:{session_id}:{idx}"))
                .and_modify(|prev| *prev = (*prev).min(ts))
                .or_insert(ts);
            for usage in meta.usage.iter().chain(&meta.retry_usages) {
                for key in usage.identity_keys() {
                    identity_ts
                        .entry(key)
                        .and_modify(|prev| *prev = (*prev).min(ts))
                        .or_insert(ts);
                }
            }
        }
    }
    for (idx, meta) in &parsed_gens {
        if let Some(ts) = meta.timestamp_ms {
            identity_ts
                .entry(format!("gen:{session_id}:{idx}"))
                .and_modify(|prev| *prev = (*prev).min(ts))
                .or_insert(ts);
            for step_idx in &meta.step_indices {
                identity_ts
                    .entry(format!("step:{session_id}:{step_idx}"))
                    .and_modify(|prev| *prev = (*prev).min(ts))
                    .or_insert(ts);
            }
            for usage in meta.usage.iter().chain(&meta.retry_usages) {
                for key in usage.identity_keys() {
                    identity_ts
                        .entry(key)
                        .and_modify(|prev| *prev = (*prev).min(ts))
                        .or_insert(ts);
                }
            }
        }
    }

    let fallback_gen_model = parsed_gens
        .iter()
        .rev()
        .find_map(|(_, m)| resolve_model(m.model.as_deref(), m.model_id));

    let mut events = Vec::new();
    for (idx, meta) in parsed_steps {
        let model = resolve_model(meta.model.as_deref(), meta.model_id)
            .or_else(|| fallback_gen_model.clone());
        let fallback_id = format!("step:{session_id}:{idx}");
        if let Some(usage) = meta.usage {
            push_usage(
                &mut events,
                usage,
                model.as_deref(),
                meta.timestamp_ms,
                trajectory_ts,
                &identity_ts,
                &session_id,
                Some(&fallback_id),
            );
        }
        for usage in meta.retry_usages {
            push_usage(
                &mut events,
                usage,
                model.as_deref(),
                meta.timestamp_ms,
                trajectory_ts,
                &identity_ts,
                &session_id,
                None,
            );
        }
    }

    let mut current_model: Option<String> = None;
    for (idx, meta) in parsed_gens {
        if let Some(resolved) = resolve_model(meta.model.as_deref(), meta.model_id).or_else(|| {
            meta.usage
                .as_ref()
                .and_then(|u| u.model_id)
                .and_then(model_from_id)
        }) {
            current_model = Some(resolved);
        }
        let fallback_id = meta
            .step_indices
            .first()
            .map(|s| format!("step:{session_id}:{s}"))
            .unwrap_or_else(|| format!("gen:{session_id}:{idx}"));
        if let Some(usage) = meta.usage {
            push_usage(
                &mut events,
                usage,
                current_model.as_deref(),
                meta.timestamp_ms,
                trajectory_ts,
                &identity_ts,
                &session_id,
                Some(&fallback_id),
            );
        }
        for usage in meta.retry_usages {
            push_usage(
                &mut events,
                usage,
                current_model.as_deref(),
                meta.timestamp_ms,
                trajectory_ts,
                &identity_ts,
                &session_id,
                None,
            );
        }
    }

    events
}

#[allow(clippy::too_many_arguments)]
fn push_usage(
    out: &mut Vec<RawUsageEvent>,
    usage: ModelUsage,
    row_model: Option<&str>,
    row_ts: Option<i64>,
    trajectory_ts: Option<i64>,
    identity_ts: &HashMap<String, i64>,
    session_id: &str,
    fallback_id: Option<&str>,
) {
    if !usage.is_token_bearing() {
        return;
    }
    let ids = usage.identity_keys();
    let ts = row_ts
        .or_else(|| ids.iter().find_map(|id| identity_ts.get(id).copied()))
        .or_else(|| fallback_id.and_then(|id| identity_ts.get(id).copied()))
        .or(trajectory_ts);
    let Some(timestamp_ms) = ts else {
        return;
    };

    let total_output = usage.total_output_tokens.max(
        usage
            .visible_output_tokens
            .saturating_add(usage.reasoning_tokens),
    );
    let model = usage
        .model_id
        .and_then(model_from_id)
        .or_else(|| row_model.map(ToString::to_string))
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let dedupe_key = ids
        .into_iter()
        .next()
        .or_else(|| fallback_id.map(ToString::to_string));

    out.push(RawUsageEvent {
        agent: AgentId::Antigravity,
        timestamp_ms,
        model,
        provider_hint: Some("google".to_string()),
        session_id: session_id.to_string(),
        dedupe_key,
        native_claude_session_id: None,
        uncached_input_tokens: usage.input_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_write_tokens: usage.cache_creation_tokens,
        output_tokens: total_output,
        stored_cost: None,
    });
}

async fn read_trajectory_ts(conn: &mut SqliteConnection) -> Option<i64> {
    let has_table: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'trajectory_metadata_blob'",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap_or(0);
    if has_table == 0 {
        return None;
    }
    let blob: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM trajectory_metadata_blob LIMIT 1")
            .fetch_optional(conn)
            .await
            .ok()
            .flatten();
    blob.and_then(|b| parse_trajectory_timestamp(&b).ok().flatten())
}

async fn read_blob_rows(conn: &mut SqliteConnection, table: &str) -> Vec<(i64, Vec<u8>)> {
    let has_table: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?")
            .bind(table)
            .fetch_one(&mut *conn)
            .await
            .unwrap_or(0);
    if has_table == 0 {
        return Vec::new();
    }
    let query = format!("SELECT rowid, value FROM {table} ORDER BY rowid");
    sqlx::query_as(&query)
        .fetch_all(conn)
        .await
        .unwrap_or_default()
}

fn dedupe_events(events: Vec<RawUsageEvent>) -> Vec<RawUsageEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for ev in events {
        let Some(ref key) = ev.dedupe_key else {
            out.push(ev);
            continue;
        };
        if let Some(&idx) = seen.get(key) {
            let target: &mut RawUsageEvent = &mut out[idx];
            target.uncached_input_tokens =
                target.uncached_input_tokens.max(ev.uncached_input_tokens);
            target.cache_read_tokens = target.cache_read_tokens.max(ev.cache_read_tokens);
            target.cache_write_tokens = target.cache_write_tokens.max(ev.cache_write_tokens);
            target.output_tokens = target.output_tokens.max(ev.output_tokens);
            target.timestamp_ms = target.timestamp_ms.min(ev.timestamp_ms);
            if target.model == DEFAULT_MODEL && ev.model != DEFAULT_MODEL {
                target.model = ev.model;
            }
        } else {
            seen.insert(key.clone(), out.len());
            out.push(ev);
        }
    }
    out
}

#[derive(Deserialize)]
struct TranscriptLine {
    #[serde(default)]
    created_at: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_read_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

fn parse_transcript_file(path: &Path) -> Vec<RawUsageEvent> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let session_id = path
        .ancestors()
        .nth(3)
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let mut events = Vec::new();
    let reader = BufReader::with_capacity(32 * 1024, file);
    for line in reader.lines() {
        let Ok(line) = line else {
            continue;
        };
        if !line.contains("PLANNER_RESPONSE") {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<TranscriptLine>(&line) else {
            continue;
        };
        if parsed.kind.as_deref() != Some("PLANNER_RESPONSE") {
            continue;
        }
        if parsed.input_tokens == 0 && parsed.cache_read_tokens == 0 && parsed.output_tokens == 0 {
            continue;
        }
        let Some(timestamp_ms) = parsed.created_at.as_deref().and_then(parse_rfc3339_ms) else {
            continue;
        };
        let model = parsed
            .model
            .as_deref()
            .and_then(normalize_antigravity_model)
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        events.push(RawUsageEvent {
            agent: AgentId::Antigravity,
            timestamp_ms,
            model,
            provider_hint: Some("google".to_string()),
            session_id: session_id.clone(),
            dedupe_key: None,
            native_claude_session_id: None,
            uncached_input_tokens: parsed.input_tokens,
            cache_read_tokens: parsed.cache_read_tokens,
            cache_write_tokens: 0,
            output_tokens: parsed.output_tokens,
            stored_cost: None,
        });
    }
    events
}

fn resolve_model(model: Option<&str>, model_id: Option<u64>) -> Option<String> {
    model
        .and_then(normalize_antigravity_model)
        .or_else(|| model_id.and_then(model_from_id))
}

fn model_from_id(id: u64) -> Option<String> {
    let raw = match id {
        246 => "gemini-2.5-pro",
        312 => "gemini-2.5-flash",
        313 | 329 => "gemini-2.5-flash-thinking",
        330 => "gemini-2.5-flash-lite",
        281 | 282 => "claude-sonnet-4",
        290 | 291 => "claude-opus-4",
        333 | 334 => "claude-4.5-sonnet",
        340 | 341 => "claude-4.5-haiku",
        _ => return None,
    };
    normalize_antigravity_model(raw)
}

fn normalize_antigravity_model(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let base = lower
        .find('(')
        .map_or(lower.as_str(), |i| lower[..i].trim());
    let mapped = match base {
        "gemini 3.8 flash" | "gemini 3.8 flash thinking" => "gemini-3.8-flash",
        "gemini 3.7 flash" | "gemini 3.7 flash thinking" => "gemini-3.7-flash",
        "gemini 3.7 pro" | "gemini 3.7 pro thinking" => "gemini-3.7-pro",
        "gemini 3.6 flash" | "gemini 3 flash" => "gemini-3.6-flash",
        "gemini 3.6 pro" => "gemini-3.6-pro",
        "gemini 3 pro" | "gemini 3 pro thinking" => "gemini-3-pro",
        "gemini 2.5 flash" => "gemini-2.5-flash",
        "gemini 2.5 pro" => "gemini-2.5-pro",
        "gemini 2.0 flash" | "gemini 2 flash" => "gemini-2.0-flash",
        "model_placeholder_m26" => "claude-opus-4-6",
        "model_placeholder_m35" => "claude-sonnet-4-6",
        "model_placeholder_m36" | "model_placeholder_m37" | "model_placeholder_m16" => {
            "gemini-3.1-pro"
        }
        "model_placeholder_m18" | "model_placeholder_m84" | "model_placeholder_m47" => {
            "gemini-3-flash-preview"
        }
        "claude 3.7 sonnet" | "claude 3.7 sonnet thinking" => "claude-3-7-sonnet",
        "claude 3.5 sonnet" => "claude-3-5-sonnet",
        "claude 3.5 haiku" => "claude-3-5-haiku",
        _ => return Some(base.replace(' ', "-")),
    };
    Some(mapped.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
    }

    fn encode_bytes_field(field: u32, data: &[u8], out: &mut Vec<u8>) {
        encode_varint((u64::from(field) << 3) | 2, out);
        encode_varint(data.len() as u64, out);
        out.extend_from_slice(data);
    }

    fn encode_varint_field(field: u32, val: u64, out: &mut Vec<u8>) {
        encode_varint(u64::from(field) << 3, out);
        encode_varint(val, out);
    }

    #[tokio::test]
    async fn parses_sqlite_wire_protobuf_and_falls_back_to_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let conv = dir.path().join(".gemini/antigravity/conversations");
        std::fs::create_dir_all(&conv).unwrap();
        let db_path = conv.join("sess-db.db");
        std::fs::write(&db_path, []).unwrap();

        let opts = SqliteConnectOptions::new().filename(&db_path);
        let mut conn = SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::query("CREATE TABLE gen_metadata (value BLOB)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE steps (value BLOB)")
            .execute(&mut conn)
            .await
            .unwrap();

        // Build ModelUsage: input=100, total_output=25, cache_read=40, response_id="resp-1"
        let mut usage = Vec::new();
        encode_varint_field(2, 100, &mut usage);
        encode_varint_field(3, 25, &mut usage);
        encode_varint_field(5, 40, &mut usage);
        encode_bytes_field(11, b"resp-1", &mut usage);

        // Timestamp: 1797825600s
        let mut ts = Vec::new();
        encode_varint_field(1, 1_797_825_600, &mut ts);
        let mut gen_info = Vec::new();
        encode_bytes_field(4, &ts, &mut gen_info);

        let mut chat = Vec::new();
        encode_bytes_field(4, &usage, &mut chat);
        encode_bytes_field(9, &gen_info, &mut chat);
        encode_bytes_field(19, b"gemini-2.5-flash", &mut chat);

        let mut root = Vec::new();
        encode_bytes_field(1, &chat, &mut root);

        sqlx::query("INSERT INTO gen_metadata (value) VALUES (?)")
            .bind(&root)
            .execute(&mut conn)
            .await
            .unwrap();
        conn.close().await.unwrap();

        // Also seed a brain transcript for another session (fallback) and for sess-db (ignored)
        let t_other = dir
            .path()
            .join(".gemini/antigravity/brain/sess-tr/.system_generated/logs");
        std::fs::create_dir_all(&t_other).unwrap();
        std::fs::write(
            t_other.join("transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-21T04:00:00Z","model":"gemini-2.5-pro","input_tokens":50,"cache_read_tokens":10,"output_tokens":5}"#,
        )
        .unwrap();

        let t_dup = dir
            .path()
            .join(".gemini/antigravity/brain/sess-db/.system_generated/logs");
        std::fs::create_dir_all(&t_dup).unwrap();
        std::fs::write(
            t_dup.join("transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-21T04:00:00Z","model":"gemini-2.5-flash","input_tokens":999,"cache_read_tokens":0,"output_tokens":1}"#,
        )
        .unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let mut updates = Vec::new();
        let mut superseded = Vec::new();
        plan_sync(&env, &HashMap::new(), &mut updates, &mut superseded).await;
        assert_eq!(updates.len(), 2);
        assert!(superseded.is_empty());
        assert!(updates.iter().any(|u| {
            u.source.sessions.contains("sess-db")
                && u.buckets.iter().any(|b| {
                    b.uncached_input_tokens == 100
                        && b.cache_read_tokens == 40
                        && b.output_tokens == 25
                })
        }));
        assert!(updates.iter().any(|u| {
            u.source.sessions.contains("sess-tr")
                && u.buckets.iter().any(|b| {
                    b.uncached_input_tokens == 50
                        && b.cache_read_tokens == 10
                        && b.output_tokens == 5
                })
        }));
    }
}
