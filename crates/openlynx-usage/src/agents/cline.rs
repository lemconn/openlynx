use super::{events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv, encode_cost_nanos};
use crate::time::parse_rfc3339_ms;
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::PathBuf;

const EDITORS: [&str; 5] = ["Code", "Code - Insiders", "Cursor", "Windsurf", "VSCodium"];
const EXTENSION_ID: &str = "saoudrizwan.claude-dev";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Extension,
    Cli,
}

struct ClineSourceFile {
    path: PathBuf,
    kind: SourceKind,
    session_id: String,
}

pub(crate) fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
) {
    let files = discover_files(env);
    for source in files {
        let Some(fp) = FileFingerprint::of(&source.path, false) else {
            continue;
        };
        let key = source.path.to_string_lossy().into_owned();
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let events = parse_source_file(&source);
        let explicit = if events.is_empty() {
            None
        } else {
            Some(vec![source.session_id])
        };
        updates.push(events_to_sync(
            key,
            UsageAgentId::Cline,
            fp,
            events,
            explicit,
        ));
    }
}

fn discover_roots(env: &UsageEnv) -> Vec<PathBuf> {
    if let Some(custom) = env.env_path("CLINE_DATA_DIR") {
        return vec![custom.clone()];
    }

    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut push_unique = |path: PathBuf| {
        if seen.insert(path.clone()) {
            roots.push(path);
        }
    };

    push_unique(env.home_dir.join(".cline"));

    let mut config_bases = Vec::new();
    if let Some(xdg) = env.env_path("XDG_CONFIG_HOME") {
        config_bases.push(xdg.clone());
    } else {
        config_bases.push(env.home_dir.join(".config"));
    }
    if let Some(appdata) = env.env_path("APPDATA") {
        config_bases.push(appdata.clone());
    } else if !env.isolated {
        config_bases.push(env.home_dir.join("AppData").join("Roaming"));
    }
    if !env.isolated || env.home_dir.join("Library").exists() {
        config_bases.push(env.home_dir.join("Library").join("Application Support"));
    }

    for base in config_bases {
        for editor in EDITORS {
            push_unique(
                base.join(editor)
                    .join("User")
                    .join("globalStorage")
                    .join(EXTENSION_ID),
            );
        }
    }

    roots
}

fn discover_files(env: &UsageEnv) -> Vec<ClineSourceFile> {
    let mut out = Vec::new();
    let mut seen_paths = BTreeSet::new();
    for root in discover_roots(env) {
        for task_dir in [root.join("tasks"), root.join("data").join("tasks")] {
            let Ok(entries) = fs::read_dir(&task_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() {
                    continue;
                }
                let session_id = entry.file_name().to_string_lossy().into_owned();
                let ui_messages = entry.path().join("ui_messages.json");
                if ui_messages.is_file() && seen_paths.insert(ui_messages.clone()) {
                    out.push(ClineSourceFile {
                        path: ui_messages,
                        kind: SourceKind::Extension,
                        session_id,
                    });
                }
            }
        }

        for session_dir in [root.join("sessions"), root.join("data").join("sessions")] {
            let Ok(entries) = fs::read_dir(&session_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() {
                    continue;
                }
                let session_id = entry.file_name().to_string_lossy().into_owned();
                let Ok(files) = fs::read_dir(entry.path()) else {
                    continue;
                };
                for file_entry in files.flatten() {
                    let Ok(file_ft) = file_entry.file_type() else {
                        continue;
                    };
                    if !file_ft.is_file() {
                        continue;
                    }
                    let path = file_entry.path();
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".messages.json"))
                        && seen_paths.insert(path.clone())
                    {
                        out.push(ClineSourceFile {
                            path,
                            kind: SourceKind::Cli,
                            session_id: session_id.clone(),
                        });
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn parse_source_file(source: &ClineSourceFile) -> Vec<RawUsageEvent> {
    let Ok(file) = File::open(&source.path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_reader::<_, Value>(BufReader::new(file)) else {
        return Vec::new();
    };
    match source.kind {
        SourceKind::Extension => parse_extension_value(&root, &source.session_id),
        SourceKind::Cli => parse_cli_value(&root, &source.session_id),
    }
}

fn parse_extension_value(root: &Value, session_id: &str) -> Vec<RawUsageEvent> {
    let Some(items) = root.as_array() else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("say")
            || item.get("say").and_then(Value::as_str) != Some("api_req_started")
            || item.get("partial").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let Some(text) = item.get("text").and_then(Value::as_str) else {
            continue;
        };
        let Ok(Value::Object(metrics)) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let Some(uncached_input) = integer_field(&metrics, "tokensIn") else {
            continue;
        };
        let Some(output) = integer_field(&metrics, "tokensOut") else {
            continue;
        };
        let cache_read = integer_field(&metrics, "cacheReads").unwrap_or(0);
        let cache_write = integer_field(&metrics, "cacheWrites").unwrap_or(0);
        if uncached_input
            .saturating_add(output)
            .saturating_add(cache_read)
            .saturating_add(cache_write)
            == 0
        {
            continue;
        }
        let Some(timestamp_ms) = parse_timestamp_value(item.get("ts")) else {
            continue;
        };
        let (model, provider_hint) = extract_model_info(item.get("modelInfo"), false);
        events.push(RawUsageEvent {
            agent: UsageAgentId::Cline,
            timestamp_ms,
            model,
            provider_hint,
            session_id: session_id.to_string(),
            dedupe_key: None,
            native_claude_session_id: None,
            uncached_input_tokens: uncached_input,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            output_tokens: output,
            stored_cost: encode_cost_nanos(number_field(&metrics, "cost")),
        });
    }
    events
}

fn parse_cli_value(root: &Value, session_id: &str) -> Vec<RawUsageEvent> {
    let Some(messages) = root.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for message in messages {
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(Value::Object(metrics)) = message.get("metrics") else {
            continue;
        };
        let Some(raw_input) = integer_field(metrics, "inputTokens") else {
            continue;
        };
        let Some(output) = integer_field(metrics, "outputTokens") else {
            continue;
        };
        let cache_read = integer_field(metrics, "cacheReadTokens").unwrap_or(0);
        let cache_write = integer_field(metrics, "cacheWriteTokens").unwrap_or(0);
        // Cline CLI reports inputTokens inclusive of cacheReadTokens + cacheWriteTokens.
        let uncached_input = raw_input.saturating_sub(cache_read.saturating_add(cache_write));
        if uncached_input
            .saturating_add(output)
            .saturating_add(cache_read)
            .saturating_add(cache_write)
            == 0
        {
            continue;
        }
        let Some(timestamp_ms) = parse_timestamp_value(message.get("ts"))
            .or_else(|| parse_timestamp_value(message.get("timestamp")))
            .or_else(|| parse_timestamp_value(message.get("createdAt")))
        else {
            continue;
        };
        let (model, provider_hint) = extract_model_info(message.get("modelInfo"), true);
        events.push(RawUsageEvent {
            agent: UsageAgentId::Cline,
            timestamp_ms,
            model,
            provider_hint,
            session_id: session_id.to_string(),
            dedupe_key: None,
            native_claude_session_id: None,
            uncached_input_tokens: uncached_input,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            output_tokens: output,
            stored_cost: encode_cost_nanos(number_field(metrics, "cost")),
        });
    }
    events
}

fn extract_model_info(value: Option<&Value>, cli_format: bool) -> (String, Option<String>) {
    let Some(obj) = value.and_then(Value::as_object) else {
        return ("unknown".to_string(), None);
    };
    let model = if cli_format {
        non_empty_str(obj, "id")
            .or_else(|| non_empty_str(obj, "modelId"))
            .or_else(|| non_empty_str(obj, "model"))
    } else {
        non_empty_str(obj, "modelId")
            .or_else(|| non_empty_str(obj, "model"))
            .or_else(|| non_empty_str(obj, "id"))
    }
    .filter(|m| !m.eq_ignore_ascii_case("unknown"))
    .unwrap_or("unknown")
    .to_string();
    let provider = if cli_format {
        non_empty_str(obj, "provider").or_else(|| non_empty_str(obj, "providerId"))
    } else {
        non_empty_str(obj, "providerId")
            .or_else(|| non_empty_str(obj, "apiProvider"))
            .or_else(|| non_empty_str(obj, "provider"))
    }
    .map(str::to_string);
    (model, provider)
}

fn integer_field(map: &serde_json::Map<String, Value>, key: &str) -> Option<u64> {
    match map.get(key)? {
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

fn number_field(map: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    let num = match map.get(key)? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    (num.is_finite() && num >= 0.0).then_some(num)
}

fn non_empty_str<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_timestamp_value(value: Option<&Value>) -> Option<i64> {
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
    use serde_json::json;

    #[test]
    fn parses_extension_and_cli_cline_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let ext_dir = dir.path().join(".cline/tasks/task-1");
        let cli_dir = dir.path().join(".cline/data/sessions/cli-1");
        fs::create_dir_all(&ext_dir).unwrap();
        fs::create_dir_all(&cli_dir).unwrap();

        fs::write(
            ext_dir.join("ui_messages.json"),
            serde_json::to_string(&json!([
                {
                    "ts": 1_790_000_000_000_i64,
                    "type": "say",
                    "say": "api_req_started",
                    "modelInfo": {"modelId": "claude-sonnet-4-20250514", "providerId": "anthropic"},
                    "text": r#"{"tokensIn":100,"tokensOut":25,"cacheReads":10,"cacheWrites":20,"cost":0.002}"#
                },
                {
                    "ts": 1_790_000_001_000_i64,
                    "type": "say",
                    "say": "api_req_started",
                    "partial": true,
                    "text": r#"{"tokensIn":999,"tokensOut":999}"#
                },
                {
                    "ts": 1_790_000_002_000_i64,
                    "type": "say",
                    "say": "api_req_started",
                    "text": r#"{"request":"in progress"}"#
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        fs::write(
            cli_dir.join("1790000005000.messages.json"),
            serde_json::to_string(&json!({
                "messages": [
                    {
                        "role": "assistant",
                        "ts": 1_790_000_005_000_i64,
                        "modelInfo": {"id": "deepseek-chat", "provider": "deepseek"},
                        "metrics": {
                            "inputTokens": 200,
                            "outputTokens": 40,
                            "cacheReadTokens": 120,
                            "cacheWriteTokens": 30,
                            "cost": 0.001
                        }
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let known = HashMap::new();
        let mut updates = Vec::new();
        plan_sync(&env, &known, &mut updates);

        assert_eq!(updates.len(), 2);
        let ext = updates
            .iter()
            .find(|u| u.source.source_key.ends_with("ui_messages.json"))
            .unwrap();
        assert_eq!(ext.buckets[0].uncached_input_tokens, 100);
        assert_eq!(ext.buckets[0].cache_read_tokens, 10);
        assert_eq!(ext.buckets[0].cache_write_tokens, 20);
        assert_eq!(ext.buckets[0].output_tokens, 25);
        assert_eq!(ext.buckets[0].stored_cost_nanos, 2_000_000);

        let cli = updates
            .iter()
            .find(|u| u.source.source_key.ends_with(".messages.json"))
            .unwrap();
        assert_eq!(cli.buckets[0].uncached_input_tokens, 50);
        assert_eq!(cli.buckets[0].cache_read_tokens, 120);
        assert_eq!(cli.buckets[0].cache_write_tokens, 30);
        assert_eq!(cli.buckets[0].output_tokens, 40);
        assert_eq!(cli.buckets[0].model, "deepseek-chat");
    }
}
