pub mod antigravity;
pub mod claude_code;
pub mod cline;
pub mod codex;
pub mod deepseek_harness;
pub mod openclaw;
pub mod opencode;

use crate::UsageAgentId;
use crate::cache::{FileFingerprint, RawUsageEvent, UsageEnv};
use openlynx_control::personal::activity::{
    AgentUsageHourlyInput, AgentUsageSource, AgentUsageSourceSync,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const PARSER_VERSION: i64 = 2;

#[derive(Debug, Default)]
pub struct LocalUsageSyncPlan {
    pub updates: Vec<AgentUsageSourceSync>,
    pub superseded_keys: Vec<String>,
}

const MAX_DIR_DEPTH: usize = 10;

pub(crate) fn collect_files_with_extension(root: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let mut visited_dirs = HashSet::new();
    walk_dir(root, ext, 0, &mut visited_dirs, out);
}

fn walk_dir(
    dir: &Path,
    ext: &str,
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
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            walk_dir(&path, ext, depth + 1, visited_dirs, out);
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            out.push(path);
        }
    }
}

pub(crate) fn is_fresh(known: Option<&&AgentUsageSource>, fp: FileFingerprint) -> bool {
    let Some(src) = known else {
        return false;
    };
    src.parser_version == PARSER_VERSION
        && src.mtime_ns == fp.mtime_ns_i64()
        && src.size_bytes == fp.size_i64()
        && src.wal_mtime_ns == fp.wal_mtime_ns_i64()
        && src.wal_size_bytes == fp.wal_size_i64()
}

pub(crate) fn events_to_sync(
    source_key: String,
    agent: UsageAgentId,
    fp: FileFingerprint,
    events: Vec<RawUsageEvent>,
    explicit_sessions: Option<Vec<String>>,
) -> AgentUsageSourceSync {
    let mut session_set = BTreeSet::new();
    if let Some(explicit) = explicit_sessions {
        for s in explicit {
            if !s.trim().is_empty() {
                session_set.insert(s);
            }
        }
    }
    let mut buckets: BTreeMap<(i64, String, String, String), AgentUsageHourlyInput> =
        BTreeMap::new();
    for ev in events {
        if !ev.session_id.trim().is_empty() {
            session_set.insert(ev.session_id);
        }
        let hour_ms = ev
            .timestamp_ms
            .div_euclid(3_600_000)
            .saturating_mul(3_600_000);
        let key = (
            hour_ms,
            ev.model,
            ev.provider_hint.unwrap_or_default(),
            ev.native_claude_session_id.unwrap_or_default(),
        );
        let entry = buckets
            .entry(key.clone())
            .or_insert_with(|| AgentUsageHourlyInput {
                hour_ms: key.0,
                model: key.1,
                provider_hint: key.2,
                claim_session: key.3,
                turns: 0,
                uncached_input_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 0,
                stored_cost_nanos: 0,
            });
        entry.turns = entry.turns.saturating_add(1);
        entry.uncached_input_tokens = entry
            .uncached_input_tokens
            .saturating_add(i64::try_from(ev.uncached_input_tokens).unwrap_or(i64::MAX));
        entry.cache_read_tokens = entry
            .cache_read_tokens
            .saturating_add(i64::try_from(ev.cache_read_tokens).unwrap_or(i64::MAX));
        entry.cache_write_tokens = entry
            .cache_write_tokens
            .saturating_add(i64::try_from(ev.cache_write_tokens).unwrap_or(i64::MAX));
        entry.output_tokens = entry
            .output_tokens
            .saturating_add(i64::try_from(ev.output_tokens).unwrap_or(i64::MAX));
        if let Some(cost) = ev.stored_cost {
            entry.stored_cost_nanos = entry
                .stored_cost_nanos
                .saturating_add(i64::try_from(cost).unwrap_or(i64::MAX));
        }
    }
    let sessions: Vec<String> = session_set.into_iter().collect();
    let sessions_json = serde_json::to_string(&sessions).unwrap_or_else(|_| "[]".to_string());
    AgentUsageSourceSync {
        source: AgentUsageSource {
            source_key,
            agent: agent.as_str().to_string(),
            mtime_ns: fp.mtime_ns_i64(),
            size_bytes: fp.size_i64(),
            wal_mtime_ns: fp.wal_mtime_ns_i64(),
            wal_size_bytes: fp.wal_size_i64(),
            parser_version: PARSER_VERSION,
            sessions: sessions_json,
        },
        buckets: buckets.into_values().collect(),
    }
}

pub async fn plan_local_usage_sync(
    env: &UsageEnv,
    known_sources: &[AgentUsageSource],
) -> LocalUsageSyncPlan {
    let known_map: HashMap<&str, &AgentUsageSource> = known_sources
        .iter()
        .map(|src| (src.source_key.as_str(), src))
        .collect();
    let mut plan = LocalUsageSyncPlan::default();
    claude_code::plan_sync(env, &known_map, &mut plan.updates);
    codex::plan_sync(env, &known_map, &mut plan.updates);
    antigravity::plan_sync(
        env,
        &known_map,
        &mut plan.updates,
        &mut plan.superseded_keys,
    )
    .await;
    opencode::plan_sync(env, &known_map, &mut plan.updates).await;
    cline::plan_sync(env, &known_map, &mut plan.updates);
    openclaw::plan_sync(
        env,
        &known_map,
        &mut plan.updates,
        &mut plan.superseded_keys,
    )
    .await;
    deepseek_harness::plan_sync(
        env,
        &known_map,
        &mut plan.updates,
        &mut plan.superseded_keys,
    );
    plan
}
