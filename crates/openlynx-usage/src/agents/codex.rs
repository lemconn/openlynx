use super::{collect_files_with_extension, events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv};
use crate::time::parse_rfc3339_ms;
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub(crate) fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
) {
    let files = discover_files(env);
    let mut dirty: Vec<(PathBuf, String, FileFingerprint, Vec<RawUsageEvent>)> = Vec::new();
    let mut has_fork_events = false;

    for path in &files {
        let Some(fp) = FileFingerprint::of(path, false) else {
            continue;
        };
        let key = path.to_string_lossy().into_owned();
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let events = dedupe_forks(parse_file(path), None);
        if events.iter().any(|ev| {
            ev.dedupe_key
                .as_deref()
                .is_some_and(|k| k.starts_with("codex:fork:"))
        }) {
            has_fork_events = true;
        }
        dirty.push((path.clone(), key, fp, events));
    }

    if dirty.is_empty() {
        return;
    }

    let parent_keys: Option<HashSet<String>> = if has_fork_events {
        let mut keys = HashSet::new();
        for path in &files {
            for ev in parse_file(path) {
                if let Some(norm) = ev
                    .dedupe_key
                    .as_deref()
                    .and_then(|k| k.strip_prefix("codex:tot:"))
                {
                    keys.insert(norm.to_string());
                }
            }
        }
        Some(keys)
    } else {
        None
    };

    for (_, key, fp, events) in dirty {
        let filtered = if let Some(ref pkeys) = parent_keys {
            dedupe_forks(events, Some(pkeys))
        } else {
            events
        };
        updates.push(events_to_sync(key, UsageAgentId::Codex, fp, filtered, None));
    }
}

fn discover_files(env: &UsageEnv) -> Vec<PathBuf> {
    let homes = {
        let overrides = env.env_paths("CODEX_HOME");
        if overrides.is_empty() {
            vec![env.home_dir.join(".codex")]
        } else {
            overrides
        }
    };

    let mut files = Vec::new();
    for home in homes {
        for sub in ["sessions", "archived_sessions"] {
            let dir = home.join(sub);
            if dir.is_dir() {
                collect_files_with_extension(&dir, "jsonl", &mut files);
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(default)]
    timestamp: Option<serde_json::Value>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    payload: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
struct CodexUsageCounts {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

impl CodexUsageCounts {
    fn is_zero(self) -> bool {
        self.input_tokens == 0 && self.cached_input_tokens == 0 && self.output_tokens == 0
    }

    fn saturating_sub(self, prev: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_sub(prev.input_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(prev.cached_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(prev.output_tokens),
        }
    }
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
    let mut session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();
    let mut is_fork = false;
    let mut current_model: Option<String> = None;
    let mut prev_totals: Option<CodexUsageCounts> = None;
    let mut events = Vec::new();

    let reader = BufReader::with_capacity(64 * 1024, file);
    for line in reader.lines() {
        let Ok(line) = line else {
            continue;
        };
        if !line.contains("token_count")
            && !line.contains("turn_context")
            && !line.contains("session_meta")
        {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<CodexLine>(&line) else {
            continue;
        };
        let Some(payload) = parsed.payload.as_ref() else {
            continue;
        };

        match parsed.kind.as_deref() {
            Some("session_meta") => {
                if let Some(id) = payload.get("id").and_then(|v| v.as_str())
                    && !id.trim().is_empty()
                {
                    session_id = id.to_string();
                }
                if payload.get("forked_from_id").is_some_and(|v| !v.is_null())
                    || payload
                        .get("source")
                        .and_then(|s| s.get("subagent"))
                        .is_some_and(|v| !v.is_null())
                {
                    is_fork = true;
                }
            }
            Some("turn_context") => {
                if let Some(model) = payload
                    .get("model")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    current_model = Some(model.to_string());
                }
            }
            Some("event_msg") => {
                if payload.get("type").and_then(|v| v.as_str()) != Some("token_count") {
                    continue;
                }
                let info = payload.get("info").filter(|v| v.is_object());
                if let Some(model) = info
                    .and_then(|i| i.get("model"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    current_model = Some(model.to_string());
                }

                let total_usage = info
                    .and_then(|i| i.get("total_token_usage"))
                    .and_then(|v| serde_json::from_value::<CodexUsageCounts>(v.clone()).ok());
                let last_usage = info
                    .and_then(|i| i.get("last_token_usage"))
                    .and_then(|v| serde_json::from_value::<CodexUsageCounts>(v.clone()).ok());

                if let (Some(prev), Some(curr)) = (prev_totals, total_usage)
                    && curr == prev
                {
                    // Codex repeats identical cumulative token_count status events.
                    continue;
                }

                let delta = match (last_usage, total_usage, prev_totals) {
                    (Some(last), _, _) if !last.is_zero() => Some(last),
                    (_, Some(curr), Some(prev)) => Some(curr.saturating_sub(prev)),
                    (_, Some(curr), None) => Some(curr),
                    _ => None,
                };
                if let Some(curr) = total_usage {
                    prev_totals = Some(curr);
                }

                let Some(delta) = delta.filter(|d| !d.is_zero()) else {
                    continue;
                };
                let Some(timestamp_ms) = parse_ts_value(parsed.timestamp.as_ref()) else {
                    continue;
                };

                let cache_read = delta.cached_input_tokens.min(delta.input_tokens);
                let uncached_input = delta.input_tokens.saturating_sub(cache_read);
                let dedupe_key = total_usage.map(|tot| {
                    let prefix = if is_fork { "fork" } else { "tot" };
                    format!(
                        "codex:{prefix}:{timestamp_ms}:{}:{}:{}",
                        tot.input_tokens, tot.cached_input_tokens, tot.output_tokens
                    )
                });

                events.push(RawUsageEvent {
                    agent: UsageAgentId::Codex,
                    timestamp_ms,
                    model: current_model
                        .clone()
                        .unwrap_or_else(|| "gpt-5-codex".to_string()),
                    provider_hint: Some("openai".to_string()),
                    session_id: session_id.clone(),
                    dedupe_key,
                    native_claude_session_id: None,
                    uncached_input_tokens: uncached_input,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: 0,
                    output_tokens: delta.output_tokens,
                    stored_cost: None,
                });
            }
            _ => {}
        }
    }
    events
}

fn dedupe_forks(
    events: Vec<RawUsageEvent>,
    external_parent_keys: Option<&HashSet<String>>,
) -> Vec<RawUsageEvent> {
    let mut seen_events = HashSet::new();
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if let Some(ref key) = event.dedupe_key {
            if let Some(fork_norm) = key.strip_prefix("codex:fork:")
                && external_parent_keys.is_some_and(|parents| parents.contains(fork_norm))
            {
                continue;
            }
            // Normalize prefix so parent and forked child sharing identical cumulative snapshots collapse.
            let norm = key
                .strip_prefix("codex:fork:")
                .or_else(|| key.strip_prefix("codex:tot:"))
                .unwrap_or(key);
            if !seen_events.insert(norm.to_string()) {
                continue;
            }
        }
        out.push(event);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_last_token_usage_delta_and_dedupes_repeated_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join(".codex/sessions/2026/12/21");
        std::fs::create_dir_all(&sessions).unwrap();
        let file = sessions.join("rollout-1.jsonl");
        let lines = [
            r#"{"timestamp":"2026-12-21T04:00:00Z","type":"session_meta","payload":{"id":"sess-1"}}"#,
            r#"{"timestamp":"2026-12-21T04:00:01Z","type":"turn_context","payload":{"model":"gpt-5.2-codex"}}"#,
            r#"{"timestamp":"2026-12-21T04:00:05Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":100},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":100}}}}"#,
            r#"{"timestamp":"2026-12-21T04:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":100},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":100}}}}"#,
            r#"{"timestamp":"2026-12-21T04:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1500,"cached_input_tokens":1100,"output_tokens":150},"last_token_usage":{"input_tokens":500,"cached_input_tokens":300,"output_tokens":50}}}}"#,
        ];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let mut updates = Vec::new();
        plan_sync(&env, &HashMap::new(), &mut updates);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].buckets.len(), 1);
        assert_eq!(updates[0].buckets[0].turns, 2);
        assert_eq!(updates[0].buckets[0].uncached_input_tokens, 400);
        assert_eq!(updates[0].buckets[0].cache_read_tokens, 1100);
        assert_eq!(updates[0].buckets[0].output_tokens, 150);
    }
}
