mod proto;

use super::{collect_files_with_extension, events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv};
use crate::time::parse_rfc3339_ms;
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
const UNRESOLVED_PLACEHOLDER_PREFIX: &str = "model_placeholder_m";
const UNRESOLVED_ID_PREFIX: &str = "antigravity-model-";

struct AntigravityEvent {
    event: RawUsageEvent,
    identities: Vec<String>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ModelResolution {
    Default,
    Placeholder,
    Resolved,
}

fn model_resolution(model: &str) -> ModelResolution {
    if model == DEFAULT_MODEL {
        ModelResolution::Default
    } else if model.starts_with(UNRESOLVED_PLACEHOLDER_PREFIX)
        || model.starts_with(UNRESOLVED_ID_PREFIX)
    {
        ModelResolution::Placeholder
    } else {
        ModelResolution::Resolved
    }
}

fn provider_hint_for_model(model: &str) -> String {
    if model.starts_with("claude-") {
        "anthropic".to_string()
    } else if model.starts_with("gpt-") {
        "openai".to_string()
    } else {
        "google".to_string()
    }
}

pub(crate) async fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
    superseded_keys: &mut Vec<String>,
) {
    let roots = discover_roots(env);
    let db_files = discover_db_files(&roots);

    let mut on_disk_db_keys = HashSet::new();
    let mut db_sessions = HashSet::new();
    for path in &db_files {
        let Some(fp) = FileFingerprint::of(path, true) else {
            continue;
        };
        let key = path.to_string_lossy().into_owned();
        on_disk_db_keys.insert(key.clone());
        if is_fresh(known_map.get(key.as_str()), fp) {
            if let Some(src) = known_map.get(key.as_str())
                && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
            {
                db_sessions.extend(sessions);
            }
            continue;
        }
        let parsed = dedupe_events(parse_sqlite_file(path).await);
        let explicit = if parsed.is_empty() {
            None
        } else {
            path.file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| vec![s.to_string()])
        };
        if let Some(ref sessions) = explicit {
            db_sessions.extend(sessions.iter().cloned());
        }
        updates.push(events_to_sync(
            key,
            UsageAgentId::Antigravity,
            fp,
            parsed,
            explicit,
        ));
    }

    for src in known_map.values() {
        if src.agent == UsageAgentId::Antigravity.as_str()
            && src.source_key.ends_with(".db")
            && src.parser_version == crate::agents::PARSER_VERSION
            && !on_disk_db_keys.contains(src.source_key.as_str())
            && let Ok(sessions) = serde_json::from_str::<Vec<String>>(&src.sessions)
        {
            db_sessions.extend(sessions);
        }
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
            UsageAgentId::Antigravity,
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

async fn parse_sqlite_file(path: &Path) -> Vec<AntigravityEvent> {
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
    let gen_rows = read_gen_rows(&mut conn).await;
    let step_rows = read_step_rows(&mut conn).await;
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

    let mut learned_models: HashMap<u64, String> = HashMap::new();
    for (_, meta) in &parsed_steps {
        if let Some(resolved) = meta.model.as_deref().and_then(normalize_antigravity_model)
            && model_resolution(&resolved) == ModelResolution::Resolved
        {
            if let Some(id) = meta.model_id {
                learned_models.entry(id).or_insert_with(|| resolved.clone());
            }
            if let Some(id) = meta.usage.as_ref().and_then(|u| u.model_id) {
                learned_models.entry(id).or_insert_with(|| resolved.clone());
            }
        }
    }
    for (_, meta) in &parsed_gens {
        if let Some(resolved) = meta.model.as_deref().and_then(normalize_antigravity_model)
            && model_resolution(&resolved) == ModelResolution::Resolved
        {
            if let Some(id) = meta.model_id {
                learned_models.entry(id).or_insert_with(|| resolved.clone());
            }
            if let Some(id) = meta.usage.as_ref().and_then(|u| u.model_id) {
                learned_models.entry(id).or_insert_with(|| resolved.clone());
            }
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
        let fallback_id = format!("step:{session_id}:{idx}");
        let gen_fallback = if meta.model.is_none() && meta.model_id.is_none() {
            fallback_gen_model.as_deref()
        } else {
            None
        };
        if let Some(usage) = meta.usage {
            push_usage(
                &mut events,
                usage,
                meta.model.as_deref(),
                meta.model_id,
                gen_fallback,
                &learned_models,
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
                meta.model.as_deref(),
                meta.model_id,
                gen_fallback,
                &learned_models,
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
                .and_then(|id| model_from_id(id).or_else(|| learned_models.get(&id).cloned()))
        }) {
            current_model = Some(resolved);
        }
        let fallback_id = meta
            .step_indices
            .first()
            .map(|s| format!("step:{session_id}:{s}"))
            .unwrap_or_else(|| format!("gen:{session_id}:{idx}"));
        let gen_model = current_model.as_deref();
        if let Some(usage) = meta.usage {
            push_usage(
                &mut events,
                usage,
                meta.model.as_deref(),
                meta.model_id,
                gen_model,
                &learned_models,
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
                meta.model.as_deref(),
                meta.model_id,
                gen_model,
                &learned_models,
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
    out: &mut Vec<AntigravityEvent>,
    usage: ModelUsage,
    row_model_raw: Option<&str>,
    row_model_id: Option<u64>,
    fallback_model: Option<&str>,
    learned_models: &HashMap<u64, String>,
    row_ts: Option<i64>,
    trajectory_ts: Option<i64>,
    identity_ts: &HashMap<String, i64>,
    session_id: &str,
    fallback_id: Option<&str>,
) {
    if !usage.is_token_bearing() {
        return;
    }
    let mut identities = usage.identity_keys();
    if identities.is_empty()
        && let Some(fb) = fallback_id
    {
        identities.push(fb.to_string());
    }
    let ts = row_ts
        .or_else(|| {
            identities
                .iter()
                .find_map(|id| identity_ts.get(id).copied())
        })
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
    let id_model = usage
        .model_id
        .and_then(|id| model_from_id(id).or_else(|| learned_models.get(&id).cloned()));
    let row_model = row_model_raw
        .and_then(normalize_antigravity_model)
        .or_else(|| {
            row_model_id
                .and_then(|id| model_from_id(id).or_else(|| learned_models.get(&id).cloned()))
        });
    let same_model_id = row_model_id == usage.model_id;
    let model = id_model
        .clone()
        .filter(|m| model_resolution(m) == ModelResolution::Resolved)
        .or_else(|| {
            row_model
                .as_ref()
                .filter(|m| same_model_id && model_resolution(m) == ModelResolution::Resolved)
                .cloned()
        })
        .or(id_model)
        .or(row_model)
        .or_else(|| fallback_model.map(ToString::to_string))
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let provider_hint = provider_hint_for_model(&model);
    let dedupe_key = identities.first().cloned();

    out.push(AntigravityEvent {
        event: RawUsageEvent {
            agent: UsageAgentId::Antigravity,
            timestamp_ms,
            model,
            provider_hint: Some(provider_hint),
            session_id: session_id.to_string(),
            dedupe_key,
            native_claude_session_id: None,
            uncached_input_tokens: usage.input_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_creation_tokens,
            output_tokens: total_output,
            stored_cost: None,
        },
        identities,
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
    let blobs: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT data FROM trajectory_metadata_blob ORDER BY rowid ASC")
            .fetch_all(conn)
            .await
            .unwrap_or_default();
    blobs
        .into_iter()
        .find_map(|b| parse_trajectory_timestamp(&b).ok().flatten())
}

async fn read_gen_rows(conn: &mut SqliteConnection) -> Vec<(i64, Vec<u8>)> {
    sqlx::query_as("SELECT idx, data FROM gen_metadata ORDER BY idx ASC")
        .fetch_all(conn)
        .await
        .unwrap_or_default()
}

async fn read_step_rows(conn: &mut SqliteConnection) -> Vec<(i64, Vec<u8>)> {
    let has_table: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'steps'",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap_or(0);
    if has_table == 0 {
        return Vec::new();
    }
    sqlx::query_as("SELECT idx, metadata FROM steps WHERE metadata IS NOT NULL ORDER BY idx ASC")
        .fetch_all(conn)
        .await
        .unwrap_or_default()
}

fn merge_antigravity_event(target: &mut AntigravityEvent, duplicate: AntigravityEvent) {
    target.event.uncached_input_tokens = target
        .event
        .uncached_input_tokens
        .max(duplicate.event.uncached_input_tokens);
    target.event.cache_read_tokens = target
        .event
        .cache_read_tokens
        .max(duplicate.event.cache_read_tokens);
    target.event.cache_write_tokens = target
        .event
        .cache_write_tokens
        .max(duplicate.event.cache_write_tokens);
    target.event.output_tokens = target
        .event
        .output_tokens
        .max(duplicate.event.output_tokens);
    target.event.timestamp_ms = target.event.timestamp_ms.min(duplicate.event.timestamp_ms);
    if model_resolution(&duplicate.event.model) > model_resolution(&target.event.model) {
        target.event.model = duplicate.event.model;
        target.event.provider_hint = duplicate.event.provider_hint;
    }
    for identity in duplicate.identities {
        if !target.identities.contains(&identity) {
            target.identities.push(identity);
        }
    }
}

fn dedupe_events(events: Vec<AntigravityEvent>) -> Vec<RawUsageEvent> {
    let mut slots: Vec<Option<AntigravityEvent>> = Vec::with_capacity(events.len());
    let mut identity_indexes: HashMap<String, usize> = HashMap::new();
    for ev in events {
        if ev.identities.is_empty() {
            slots.push(Some(ev));
            continue;
        }
        let mut matching_indexes: Vec<usize> = ev
            .identities
            .iter()
            .filter_map(|id| identity_indexes.get(id).copied())
            .collect();
        matching_indexes.sort_unstable();
        matching_indexes.dedup();
        let Some(&target_idx) = matching_indexes.first() else {
            let target_idx = slots.len();
            for id in &ev.identities {
                identity_indexes.insert(id.clone(), target_idx);
            }
            slots.push(Some(ev));
            continue;
        };
        for dup_idx in matching_indexes.into_iter().skip(1) {
            if let Some(dup) = slots[dup_idx].take()
                && let Some(target) = slots[target_idx].as_mut()
            {
                merge_antigravity_event(target, dup);
            }
        }
        if let Some(target) = slots[target_idx].as_mut() {
            merge_antigravity_event(target, ev);
            for id in &target.identities {
                identity_indexes.insert(id.clone(), target_idx);
            }
        }
    }
    slots.into_iter().flatten().map(|e| e.event).collect()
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

fn parse_transcript_file(path: &Path) -> Vec<AntigravityEvent> {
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
        events.push(AntigravityEvent {
            event: RawUsageEvent {
                agent: UsageAgentId::Antigravity,
                timestamp_ms,
                provider_hint: Some(provider_hint_for_model(&model)),
                model,
                session_id: session_id.clone(),
                dedupe_key: None,
                native_claude_session_id: None,
                uncached_input_tokens: parsed.input_tokens,
                cache_read_tokens: parsed.cache_read_tokens,
                cache_write_tokens: 0,
                output_tokens: parsed.output_tokens,
                stored_cost: None,
            },
            identities: Vec::new(),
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
        246 => "gemini-2.5-pro".to_string(),
        312 => "gemini-2.5-flash".to_string(),
        313 | 329 => "gemini-2.5-flash-thinking".to_string(),
        330 => "gemini-2.5-flash-lite".to_string(),
        281 | 282 => "claude-sonnet-4".to_string(),
        290 | 291 => "claude-opus-4".to_string(),
        333 | 334 => "claude-4.5-sonnet".to_string(),
        340 | 341 => "claude-4.5-haiku".to_string(),
        342 => "model_openai_gpt_oss_120b_medium".to_string(),
        1_000.. => format!("{UNRESOLVED_PLACEHOLDER_PREFIX}{}", id - 1_000),
        _ => format!("{UNRESOLVED_ID_PREFIX}{id}"),
    };
    normalize_antigravity_model(&raw)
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
        "gemini 4 carbon" | "gemini carbon" | "model_placeholder_m437" => "gemini-4-carbon",
        "gemini 4 hydrogen" | "gemini hydrogen" | "model_placeholder_m526" => "gemini-4-hydrogen",
        "model_placeholder_m530" => "gemini-4-hydrogen-tiered-high",
        "gemini 4 neon" | "gemini neon" | "model_placeholder_m532" => "gemini-4-neon",
        "gemini 4 helium" | "gemini helium" => "gemini-4-helium",
        "claude opus 5.5" | "model_placeholder_m401" | "model_placeholder_m402" => {
            "claude-opus-5-5"
        }
        "model_placeholder_m417" | "model_placeholder_m418" | "model_placeholder_m419" => {
            "gemini-4-argon"
        }
        "gemini 3.8 flash" | "gemini 3.8 flash thinking" => "gemini-3.8-flash",
        "model_placeholder_m318" => "gemini-3.8-flash-high",
        "model_placeholder_m319" => "gemini-3.8-flash-medium",
        "model_placeholder_m320" => "gemini-3.8-flash-low",
        "gemini 3.7 flash" | "gemini 3.7 flash thinking" => "gemini-3.7-flash",
        "model_placeholder_m298" => "gemini-3.7-flash-high",
        "model_placeholder_m299" => "gemini-3.7-flash-medium",
        "model_placeholder_m300" => "gemini-3.7-flash-low",
        "gemini 3.7 pro" | "gemini 3.7 pro thinking" => "gemini-3.7-pro",
        "gemini 3.6 flash" | "gemini 3 flash" => "gemini-3.6-flash",
        "model_placeholder_m71" => "gemini-3.6-flash-high",
        "model_placeholder_m72" => "gemini-3.6-flash-medium",
        "model_placeholder_m73" => "gemini-3.6-flash-low",
        "gemini 3.6 pro" => "gemini-3.6-pro",
        "gemini 3 pro" | "gemini 3 pro thinking" | "gemini-3-pro-high" | "gemini-3-pro-low" => {
            "gemini-3-pro"
        }
        "gemini 2.5 flash" => "gemini-2.5-flash",
        "gemini 2.5 pro" => "gemini-2.5-pro",
        "gemini 2.0 flash" | "gemini 2 flash" => "gemini-2.0-flash",
        "gemini 2.0 pro" => "gemini-2.0-pro",
        "gemini 1.5 flash" => "gemini-1.5-flash",
        "gemini 1.5 pro" => "gemini-1.5-pro",
        "model_placeholder_m50" => "gemini-3.1-flash-lite",
        "model_placeholder_m26" => "claude-opus-4-6",
        "model_placeholder_m35" => "claude-sonnet-4-6",
        "model_placeholder_m36"
        | "model_placeholder_m37"
        | "model_placeholder_m16"
        | "gemini-pro-default"
        | "gemini-pro-agent"
        | "gemini-3.1-pro-high"
        | "gemini-3.1-pro-low" => "gemini-3.1-pro",
        "model_placeholder_m18"
        | "model_placeholder_m84"
        | "model_placeholder_m47"
        | "gemini-3-flash-c"
        | "gemini-3-flash" => "gemini-3-flash-preview",
        "model_placeholder_m132"
        | "model_placeholder_m133"
        | "gemini-3-flash-agent"
        | "gemini-3-flash-agent-a"
        | "gemini-3-flash-agent-b"
        | "gemini-3-flash-a"
        | "gemini-3-flash-b" => "gemini-3.5-flash-high",
        "model_placeholder_m187" => "gemini-3.5-flash-extra-low",
        "model_placeholder_m20" | "gemini-3.5-flash-low" => "gemini-3.5-flash-medium",
        "model_openai_gpt_oss_120b_medium" => "gpt-oss-120b-medium",
        "claude 3.7 sonnet" | "claude 3.7 sonnet thinking" => "claude-3-7-sonnet",
        "claude 3.5 sonnet" => "claude-3-5-sonnet",
        "claude 3.5 haiku" => "claude-3-5-haiku",
        "claude 3 opus" => "claude-3-opus",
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
        sqlx::query("CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB, size INTEGER NOT NULL DEFAULT 0)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB)")
            .execute(&mut conn)
            .await
            .unwrap();

        // Turn 1: steps row (usage.model_id=1437, no ModelInfo) + gen_metadata row ("Gemini Carbon (Medium)") sharing response_id
        let mut usage1 = Vec::new();
        encode_varint_field(1, 1437, &mut usage1);
        encode_varint_field(2, 100, &mut usage1);
        encode_varint_field(3, 25, &mut usage1);
        encode_varint_field(5, 40, &mut usage1);
        encode_bytes_field(11, b"resp-1", &mut usage1);

        let mut ts = Vec::new();
        encode_varint_field(1, 1_797_825_600, &mut ts);
        let mut gen_info = Vec::new();
        encode_bytes_field(4, &ts, &mut gen_info);

        let mut chat1 = Vec::new();
        encode_varint_field(3, 1437, &mut chat1);
        encode_bytes_field(4, &usage1, &mut chat1);
        encode_bytes_field(9, &gen_info, &mut chat1);
        encode_bytes_field(21, b"Gemini Carbon (Medium)", &mut chat1);

        let mut root1 = Vec::new();
        encode_bytes_field(1, &chat1, &mut root1);
        encode_bytes_field(2, &[1], &mut root1);

        let mut step1 = Vec::new();
        encode_bytes_field(9, &usage1, &mut step1);

        // Turn 2: claude-opus-5-5-medium (model_id=1401)
        let mut usage2 = Vec::new();
        encode_varint_field(1, 1401, &mut usage2);
        encode_varint_field(2, 200, &mut usage2);
        encode_varint_field(3, 30, &mut usage2);
        encode_bytes_field(11, b"resp-2", &mut usage2);

        let mut chat2 = Vec::new();
        encode_varint_field(3, 1401, &mut chat2);
        encode_bytes_field(4, &usage2, &mut chat2);
        encode_bytes_field(9, &gen_info, &mut chat2);
        encode_bytes_field(19, b"claude-opus-5-5-medium", &mut chat2);

        let mut root2 = Vec::new();
        encode_bytes_field(1, &chat2, &mut root2);

        sqlx::query("INSERT INTO gen_metadata (idx, data) VALUES (?, ?), (?, ?)")
            .bind(0_i64)
            .bind(&root1)
            .bind(1_i64)
            .bind(&root2)
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO steps (idx, metadata) VALUES (?, ?)")
            .bind(1_i64)
            .bind(&step1)
            .execute(&mut conn)
            .await
            .unwrap();
        conn.close().await.unwrap();

        // Empty DB must not suppress transcript fallback for its session
        let empty_db = conv.join("sess-empty.db");
        std::fs::write(&empty_db, []).unwrap();
        let mut econn =
            SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&empty_db))
                .await
                .unwrap();
        sqlx::query("CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB, size INTEGER NOT NULL DEFAULT 0)")
            .execute(&mut econn)
            .await
            .unwrap();
        econn.close().await.unwrap();
        let t_empty = dir
            .path()
            .join(".gemini/antigravity/brain/sess-empty/.system_generated/logs");
        std::fs::create_dir_all(&t_empty).unwrap();
        std::fs::write(
            t_empty.join("transcript.jsonl"),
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
        // Stale v1 entry with 0 buckets must be invalidated by PARSER_VERSION == 2
        let db_fp = FileFingerprint::of(&db_path, true).unwrap();
        let db_key = db_path.to_string_lossy().into_owned();
        let stale_source = AgentUsageSource {
            source_key: db_key.clone(),
            agent: "antigravity".into(),
            mtime_ns: db_fp.mtime_ns_i64(),
            size_bytes: db_fp.size_i64(),
            wal_mtime_ns: db_fp.wal_mtime_ns_i64(),
            wal_size_bytes: db_fp.wal_size_i64(),
            parser_version: 1,
            sessions: r#"["sess-db"]"#.into(),
        };
        let mut known_map = HashMap::new();
        known_map.insert(db_key.as_str(), &stale_source);

        let mut updates = Vec::new();
        let mut superseded = Vec::new();
        plan_sync(&env, &known_map, &mut updates, &mut superseded).await;
        assert_eq!(updates.len(), 3);
        assert!(superseded.is_empty());
        let db_update = updates
            .iter()
            .find(|u| u.source.source_key == db_key)
            .unwrap();
        assert_eq!(
            db_update.source.parser_version,
            crate::agents::PARSER_VERSION
        );
        assert!(db_update.buckets.iter().any(|b| {
            b.model == "gemini-4-carbon"
                && b.turns == 1
                && b.uncached_input_tokens == 100
                && b.cache_read_tokens == 40
                && b.output_tokens == 25
        }));
        assert!(db_update.buckets.iter().any(|b| {
            b.model == "claude-opus-5-5"
                && b.provider_hint == "anthropic"
                && b.turns == 1
                && b.uncached_input_tokens == 200
                && b.output_tokens == 30
        }));
        assert!(updates.iter().any(|u| {
            u.source.sessions.contains("sess-empty")
                && u.buckets.iter().any(|b| {
                    b.uncached_input_tokens == 50
                        && b.cache_read_tokens == 10
                        && b.output_tokens == 5
                })
        }));
    }
}
