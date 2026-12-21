use super::{events_to_sync, is_fresh};
use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv};
use openlynx_control::personal::activity::{AgentUsageSource, AgentUsageSourceSync};
use ruzstd::decoding::StreamingDecoder;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

const MAX_DIR_DEPTH: usize = 10;

pub(crate) fn plan_sync(
    env: &UsageEnv,
    known_map: &HashMap<&str, &AgentUsageSource>,
    updates: &mut Vec<AgentUsageSourceSync>,
    superseded_keys: &mut Vec<String>,
) {
    let files = discover_session_files(env);
    for path in files {
        let key = path.to_string_lossy().into_owned();
        if let Some(dir) = path.parent() {
            for src in known_map.values() {
                if src.agent == UsageAgentId::DeepSeekHarness.as_str()
                    && src.source_key != key
                    && Path::new(&src.source_key).parent() == Some(dir)
                {
                    superseded_keys.push(src.source_key.clone());
                }
            }
        }

        let Some(fp) = FileFingerprint::of(&path, false) else {
            continue;
        };
        if is_fresh(known_map.get(key.as_str()), fp) {
            continue;
        }
        let events = parse_session_file(&path);
        updates.push(events_to_sync(
            key,
            UsageAgentId::DeepSeekHarness,
            fp,
            events,
            None,
        ));
    }
}

fn discover_roots(env: &UsageEnv) -> Vec<PathBuf> {
    let custom = env.env_paths("DSH_HOME");
    if !custom.is_empty() {
        return custom;
    }
    vec![env.home_dir.join(".dsh")]
}

fn discover_session_files(env: &UsageEnv) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut visited_dirs = HashSet::new();
    for root in discover_roots(env) {
        let mut candidates = Vec::new();
        walk_sessions(
            &root.join("sessions"),
            0,
            &mut visited_dirs,
            &mut candidates,
        );
        let mut newest_by_dir: BTreeMap<PathBuf, (u32, bool, PathBuf)> = BTreeMap::new();
        for file in candidates {
            let (Some(generation), Some(dir)) = (session_generation(&file), file.parent()) else {
                continue;
            };
            let compressed = is_compressed(&file);
            let dir_buf = dir.to_path_buf();
            let replace = match newest_by_dir.get(&dir_buf) {
                None => true,
                Some((best_gen, best_compressed, _)) => {
                    generation > *best_gen
                        || (generation == *best_gen && compressed && !*best_compressed)
                }
            };
            if replace {
                newest_by_dir.insert(dir_buf, (generation, compressed, file));
            }
        }
        out.extend(newest_by_dir.into_values().map(|(_, _, path)| path));
    }
    out.sort();
    out
}

fn walk_sessions(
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
            walk_sessions(&path, depth + 1, visited_dirs, out);
        } else if ft.is_file() && session_generation(&path).is_some() {
            out.push(path);
        }
    }
}

fn session_generation(path: &Path) -> Option<u32> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_suffix(".zstd").unwrap_or(name);
    let stem = name.strip_prefix("session")?.strip_suffix(".jsonl")?;
    if stem.is_empty() {
        return Some(0);
    }
    let digits = stem.strip_prefix(".v")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn is_compressed(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".zstd"))
}

fn parse_session_file(path: &Path) -> Vec<RawUsageEvent> {
    if is_compressed(path) {
        let Ok(bytes) = fs::read(path) else {
            return Vec::new();
        };
        let decoded = decode_zstd_frames(&bytes);
        let mut fold = SessionFold::default();
        for line in decoded.split(|&b| b == b'\n') {
            if let Ok(text) = std::str::from_utf8(line) {
                fold.feed_line(text.trim(), path);
            }
        }
        return fold.finish();
    }

    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut fold = SessionFold::default();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => fold.feed_line(line.trim(), path),
            Err(_) => break,
        }
    }
    fold.finish()
}

fn decode_zstd_frames(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cursor = bytes;
    let mut buf = [0u8; 8192];
    while !cursor.is_empty() {
        let Ok(mut decoder) = StreamingDecoder::new(&mut cursor) else {
            break;
        };
        let mut frame_buf = Vec::new();
        let mut frame_ok = true;
        loop {
            match decoder.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => frame_buf.extend_from_slice(&buf[..n]),
                Err(_) => {
                    frame_ok = false;
                    break;
                }
            }
        }
        if frame_ok {
            out.extend_from_slice(&frame_buf);
        } else {
            // Keep any complete lines decoded before the interrupted/torn frame tail.
            if let Some(last_nl) = frame_buf.iter().rposition(|&b| b == b'\n') {
                out.extend_from_slice(&frame_buf[..=last_nl]);
            }
            break;
        }
    }
    out
}

struct DshEntry {
    seq: Option<i64>,
    event: RawUsageEvent,
}

impl DshEntry {
    fn rank(&self) -> (u128, u64, u64, u64) {
        let total = u128::from(self.event.uncached_input_tokens)
            + u128::from(self.event.output_tokens)
            + u128::from(self.event.cache_write_tokens)
            + u128::from(self.event.cache_read_tokens);
        (
            total,
            self.event.output_tokens,
            self.event.uncached_input_tokens,
            self.event.cache_write_tokens,
        )
    }
}

#[derive(Default)]
enum HeaderState {
    #[default]
    Pending,
    Rejected,
    Accepted {
        session_id: String,
        created_at_ms: Option<i64>,
    },
}

#[derive(Default)]
struct SessionFold {
    header: HeaderState,
    awaiting_seed_end: bool,
    route_provider: Option<String>,
    route_model: Option<String>,
    entries: Vec<DshEntry>,
}

impl SessionFold {
    fn feed_line(&mut self, line: &str, path: &Path) {
        if line.is_empty() {
            return;
        }
        if matches!(self.header, HeaderState::Pending) {
            self.header = HeaderState::Rejected;
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                return;
            };
            if value.get("type").and_then(Value::as_str) != Some("session") {
                return;
            }
            self.awaiting_seed_end = value
                .get("isSeeded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let session_id = non_empty_str(&value, "id")
                .map(str::to_string)
                .unwrap_or_else(|| {
                    path.parent()
                        .and_then(Path::file_name)
                        .and_then(|n| n.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unknown")
                        .to_string()
                });
            let created_at_ms = lenient_i64(value.get("createdAt")).filter(|ms| *ms > 0);
            self.header = HeaderState::Accepted {
                session_id,
                created_at_ms,
            };
            return;
        }

        let HeaderState::Accepted {
            session_id,
            created_at_ms,
        } = &self.header
        else {
            return;
        };

        if !(line.contains("request/header")
            || line.contains("request/context")
            || line.contains("session/end-seed")
            || line.contains("assistant/message")
            || line.contains("assistant/attempt")
            || line.contains("compaction/summary"))
        {
            return;
        }

        let Ok(record) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let Some(data) = record.get("data").and_then(Value::as_object) else {
            return;
        };

        let (usage_obj, provider_hint, model) = match record.get("type").and_then(Value::as_str) {
            Some("request/header") => {
                if let Some(config) = data
                    .get("header")
                    .and_then(|h| h.get("config"))
                    .and_then(Value::as_object)
                    && let Some(model) = non_empty_str_map(config, "model")
                {
                    self.route_model = Some(model.to_string());
                    self.route_provider = non_empty_str_map(config, "provider").map(str::to_string);
                }
                return;
            }
            Some("request/context") => {
                if let Some(model) = non_empty_str_map(data, "model") {
                    self.route_model = Some(model.to_string());
                    self.route_provider = non_empty_str_map(data, "provider").map(str::to_string);
                }
                return;
            }
            Some("session/end-seed") => {
                if data.get("inherited").and_then(Value::as_bool) == Some(true) {
                    self.entries.clear();
                    self.awaiting_seed_end = false;
                }
                return;
            }
            Some("assistant/message" | "assistant/attempt") => {
                let Some(usage) = settled_usage(data) else {
                    return;
                };
                (
                    usage,
                    self.route_provider.clone(),
                    self.route_model
                        .clone()
                        .unwrap_or_else(|| "unknown".to_string()),
                )
            }
            Some("compaction/summary") => {
                let Some(usage) = data.get("usage").and_then(Value::as_object) else {
                    return;
                };
                let model = non_empty_str_map(data, "model")
                    .map(str::to_string)
                    .or_else(|| self.route_model.clone())
                    .unwrap_or_else(|| "unknown".to_string());
                let provider = non_empty_str_map(data, "provider")
                    .map(str::to_string)
                    .or_else(|| self.route_provider.clone());
                (usage, provider, model)
            }
            _ => return,
        };

        let input_opt = lenient_opt_u64(usage_obj.get("inputTokens"));
        let uncached_input = input_opt.unwrap_or(0);
        let cache_read = lenient_opt_u64(usage_obj.get("cacheReadTokens")).unwrap_or(0);
        let cache_write = lenient_opt_u64(usage_obj.get("cacheWriteTokens")).unwrap_or(0);
        let total_tokens = lenient_opt_u64(usage_obj.get("totalTokens")).unwrap_or(0);
        let output = lenient_opt_u64(usage_obj.get("outputTokens")).unwrap_or_else(|| {
            input_opt.map_or(0, |_| {
                total_tokens.saturating_sub(
                    uncached_input
                        .saturating_add(cache_read)
                        .saturating_add(cache_write),
                )
            })
        });
        if uncached_input
            .saturating_add(output)
            .saturating_add(cache_read)
            .saturating_add(cache_write)
            == 0
        {
            return;
        }
        let Some(timestamp_ms) = lenient_i64(record.get("time"))
            .filter(|ms| *ms > 0)
            .or(*created_at_ms)
        else {
            return;
        };

        self.entries.push(DshEntry {
            seq: lenient_i64(record.get("seq")),
            event: RawUsageEvent {
                agent: UsageAgentId::DeepSeekHarness,
                timestamp_ms,
                model,
                provider_hint,
                session_id: session_id.clone(),
                dedupe_key: None,
                native_claude_session_id: None,
                uncached_input_tokens: uncached_input,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
                output_tokens: output,
                stored_cost: None,
            },
        });
    }

    fn finish(self) -> Vec<RawUsageEvent> {
        if self.awaiting_seed_end {
            return Vec::new();
        }
        let mut by_seq: BTreeMap<i64, DshEntry> = BTreeMap::new();
        let mut unsequenced = Vec::new();
        for entry in self.entries {
            match entry.seq {
                Some(seq) => match by_seq.get_mut(&seq) {
                    Some(existing) if existing.rank() >= entry.rank() => {}
                    _ => {
                        by_seq.insert(seq, entry);
                    }
                },
                None => unsequenced.push(entry.event),
            }
        }
        let mut out: Vec<RawUsageEvent> = by_seq.into_values().map(|e| e.event).collect();
        out.extend(unsequenced);
        out
    }
}

fn settled_usage(data: &serde_json::Map<String, Value>) -> Option<&serde_json::Map<String, Value>> {
    if let Some(usage) = data.get("usage").and_then(Value::as_object) {
        return Some(usage);
    }
    data.get("stream")
        .and_then(Value::as_array)?
        .iter()
        .rev()
        .filter(|rec| rec.get("type").and_then(Value::as_str) == Some("chunk"))
        .filter_map(|rec| rec.get("chunk").and_then(Value::as_object))
        .find(|chunk| chunk.get("type").and_then(Value::as_str) == Some("usage"))
        .and_then(|chunk| chunk.get("usage"))
        .and_then(Value::as_object)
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

fn lenient_opt_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn lenient_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid zstd frame with a raw (uncompressed) last block.
    fn zstd_raw_frame(payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() < (1 << 21));
        let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x00];
        let header = ((payload.len() as u32) << 3) | 1; // block_type = 0 (raw), last_block = 1
        frame.push((header & 0xFF) as u8);
        frame.push(((header >> 8) & 0xFF) as u8);
        frame.push(((header >> 16) & 0xFF) as u8);
        frame.extend_from_slice(payload);
        frame
    }

    #[test]
    fn parses_multi_frame_zstd_tolerates_torn_tail_and_supersedes_older_gen() {
        let dir = tempfile::tempdir().unwrap();
        let sess_dir = dir.path().join(".dsh/sessions/proj/sid-1");
        fs::create_dir_all(&sess_dir).unwrap();

        let old_v1 = sess_dir.join("session.v1.jsonl");
        fs::write(&old_v1, "").unwrap();

        let header = r#"{"type":"session","version":4,"id":"sid-1","createdAt":1785015039278,"isSeeded":true}"#;
        let seeded_parent = concat!(
            r#"{"type":"request/header","seq":1,"time":1785015039500,"data":{"header":{"config":{"provider":"deepseek-official","model":"deepseek-chat"}}}}"#,
            "\n",
            r#"{"type":"assistant/message","seq":2,"time":1785015039600,"data":{"usage":{"inputTokens":9999,"outputTokens":999}}}"#,
            "\n",
            r#"{"type":"session/end-seed","seq":3,"time":1785015039700,"data":{"inherited":true}}"#,
            "\n",
        );
        let own_events = concat!(
            r#"{"type":"request/header","seq":4,"time":1785015040000,"data":{"header":{"config":{"provider":"deepseek-official","model":"deepseek-reasoner"}}}}"#,
            "\n",
            r#"{"type":"assistant/attempt","seq":5,"time":1785015044000,"data":{"usage":{"inputTokens":100,"outputTokens":10}}}"#,
            "\n",
            r#"{"type":"assistant/message","seq":5,"time":1785015045000,"data":{"usage":{"inputTokens":1200,"outputTokens":300,"cacheReadTokens":8000,"totalTokens":9500}}}"#,
            "\n",
        );

        let mut zstd_bytes = zstd_raw_frame(format!("{header}\n{seeded_parent}").as_bytes());
        zstd_bytes.extend_from_slice(&zstd_raw_frame(own_events.as_bytes()));
        let mut torn = zstd_raw_frame(br#"{"type":"assistant/message","seq":9,"time":1785015046000,"data":{"usage":{"inputTokens":777,"outputTokens":1}}}"#);
        torn.truncate(torn.len() / 2);
        zstd_bytes.extend_from_slice(&torn);

        fs::write(sess_dir.join("session.v4.jsonl.zstd"), zstd_bytes).unwrap();

        let env = UsageEnv::isolated(dir.path().to_path_buf());
        let known_old = AgentUsageSource {
            source_key: old_v1.to_string_lossy().into_owned(),
            agent: "deepseek-harness".into(),
            mtime_ns: 1,
            size_bytes: 0,
            wal_mtime_ns: 0,
            wal_size_bytes: 0,
            parser_version: crate::agents::PARSER_VERSION,
            sessions: r#"["sid-1"]"#.into(),
        };
        let mut known_map = HashMap::new();
        known_map.insert(known_old.source_key.as_str(), &known_old);

        let mut updates = Vec::new();
        let mut superseded = Vec::new();
        plan_sync(&env, &known_map, &mut updates, &mut superseded);

        assert_eq!(superseded, vec![known_old.source_key]);
        assert_eq!(updates.len(), 1);
        assert!(
            updates[0]
                .source
                .source_key
                .ends_with("session.v4.jsonl.zstd")
        );
        assert_eq!(updates[0].buckets.len(), 1);
        assert_eq!(updates[0].buckets[0].turns, 1);
        assert_eq!(updates[0].buckets[0].model, "deepseek-reasoner");
        assert_eq!(updates[0].buckets[0].uncached_input_tokens, 1200);
        assert_eq!(updates[0].buckets[0].cache_read_tokens, 8000);
        assert_eq!(updates[0].buckets[0].output_tokens, 300);
    }
}
