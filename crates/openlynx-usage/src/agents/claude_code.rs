use super::{collect_files_with_extension, events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv, encode_cost_nanos};
use crate::time::parse_rfc3339_ms;
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub(crate) fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
) {
    let files = discover_files(env);
    for path in files {
        let Some(fp) = FileFingerprint::of(&path, false) else {
            continue;
        };
        let key = path.to_string_lossy().into_owned();
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let events = dedupe_events(parse_file(&path));
        updates.push(events_to_sync(
            key,
            UsageAgentId::ClaudeCode,
            fp,
            events,
            None,
        ));
    }
}

fn discover_files(env: &UsageEnv) -> Vec<PathBuf> {
    let config_dirs = {
        let overrides = env.env_paths("CLAUDE_CONFIG_DIR");
        if overrides.is_empty() {
            vec![env.home_dir.join(".claude")]
        } else {
            overrides
        }
    };

    let mut files = Vec::new();
    for dir in config_dirs {
        let projects = dir.join("projects");
        if projects.is_dir() {
            collect_files_with_extension(&projects, "jsonl", &mut files);
        } else if dir.file_name().and_then(|n| n.to_str()) == Some("projects") && dir.is_dir() {
            collect_files_with_extension(&dir, "jsonl", &mut files);
        }
        let transcripts = dir.join("transcripts");
        if transcripts.is_dir() {
            collect_files_with_extension(&transcripts, "jsonl", &mut files);
        }
    }
    files.sort();
    files.dedup();
    files
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(default)]
    timestamp: Option<serde_json::Value>,
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(rename = "requestId", default)]
    request_id: Option<String>,
    #[serde(rename = "costUSD", default)]
    cost_usd: Option<f64>,
    #[serde(default)]
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
}

fn parse_ts_value(val: Option<&serde_json::Value>) -> Option<i64> {
    match val? {
        serde_json::Value::String(s) => parse_rfc3339_ms(s),
        serde_json::Value::Number(n) => n.as_i64().map(|v| {
            if v.abs() < 10_000_000_000 {
                v * 1000
            } else {
                v
            }
        }),
        _ => None,
    }
}

fn parse_file(path: &Path) -> Vec<RawUsageEvent> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let fallback_session = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let mut events = Vec::new();
    let reader = BufReader::with_capacity(64 * 1024, file);
    for line in reader.lines() {
        let Ok(line) = line else {
            continue;
        };
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<ClaudeLine>(&line) else {
            continue;
        };
        let Some(msg) = parsed.message else {
            continue;
        };
        let Some(usage) = msg.usage else {
            continue;
        };
        let total = usage
            .input_tokens
            .saturating_add(usage.output_tokens)
            .saturating_add(usage.cache_creation_input_tokens)
            .saturating_add(usage.cache_read_input_tokens);
        if total == 0 {
            continue;
        }
        let Some(timestamp_ms) = parse_ts_value(parsed.timestamp.as_ref()) else {
            continue;
        };
        let model = msg
            .model
            .filter(|m| !m.trim().is_empty() && m != "<synthetic>")
            .unwrap_or_else(|| "claude-unknown".to_string());
        let session_id = parsed
            .session_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_session.clone());
        let dedupe_key = match (
            msg.id.as_deref().filter(|s| !s.is_empty()),
            parsed.request_id.as_deref().filter(|s| !s.is_empty()),
        ) {
            (Some(mid), Some(rid)) => Some(format!("mr:{mid}:{rid}")),
            (Some(mid), None) => Some(format!("ms:{session_id}:{mid}")),
            _ => None,
        };

        events.push(RawUsageEvent {
            agent: UsageAgentId::ClaudeCode,
            timestamp_ms,
            model,
            provider_hint: Some("anthropic".to_string()),
            session_id,
            dedupe_key,
            native_claude_session_id: None,
            uncached_input_tokens: usage.input_tokens,
            cache_read_tokens: usage.cache_read_input_tokens,
            cache_write_tokens: usage.cache_creation_input_tokens,
            output_tokens: usage.output_tokens,
            stored_cost: encode_cost_nanos(parsed.cost_usd),
        });
    }
    events
}

fn dedupe_events(events: Vec<RawUsageEvent>) -> Vec<RawUsageEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for event in events {
        let Some(ref key) = event.dedupe_key else {
            out.push(event);
            continue;
        };
        if let Some(&idx) = seen.get(key) {
            let existing: &mut RawUsageEvent = &mut out[idx];
            existing.uncached_input_tokens = existing
                .uncached_input_tokens
                .max(event.uncached_input_tokens);
            existing.cache_read_tokens = existing.cache_read_tokens.max(event.cache_read_tokens);
            existing.cache_write_tokens = existing.cache_write_tokens.max(event.cache_write_tokens);
            existing.output_tokens = existing.output_tokens.max(event.output_tokens);
            existing.timestamp_ms = existing.timestamp_ms.min(event.timestamp_ms);
            if existing.stored_cost.is_none() {
                existing.stored_cost = event.stored_cost;
            }
            if existing.model == "claude-unknown" && event.model != "claude-unknown" {
                existing.model = event.model;
            }
        } else {
            seen.insert(key.clone(), out.len());
            out.push(event);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_multi_block_claude_responses_by_message_and_request_id() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join(".claude/projects/demo");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("session-1.jsonl");
        let line1 = r#"{"timestamp":"2026-12-21T04:00:00Z","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":100,"output_tokens":5}}}"#;
        let line2 = r#"{"timestamp":"2026-12-21T04:00:01Z","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":100,"output_tokens":15}}}"#;
        let line3 = r#"{"timestamp":"2026-12-21T04:01:00Z","sessionId":"s1","requestId":"r2","message":{"id":"m2","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":120,"output_tokens":10}}}"#;
        std::fs::write(&file, format!("{line1}\n{line2}\n{line3}\n")).unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let mut updates = Vec::new();
        plan_sync(&env, &HashMap::new(), &mut updates);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].buckets.len(), 1);
        let bucket = &updates[0].buckets[0];
        assert_eq!(bucket.turns, 2);
        assert_eq!(bucket.uncached_input_tokens, 15);
        assert_eq!(bucket.cache_write_tokens, 20);
        assert_eq!(bucket.cache_read_tokens, 220);
        assert_eq!(bucket.output_tokens, 25);
    }
}
