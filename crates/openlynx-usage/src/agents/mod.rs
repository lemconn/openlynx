pub mod antigravity;
pub mod claude_code;
pub mod codex;
pub mod opencode;

use crate::cache::{FileFingerprint, RawUsageEvent, UsageCache, UsageEnv};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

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

pub(crate) fn load_cached_sync<F>(
    cache: &mut UsageCache,
    files: &[PathBuf],
    include_wal: bool,
    parse: F,
) -> Vec<RawUsageEvent>
where
    F: Fn(&Path) -> Vec<RawUsageEvent>,
{
    let mut all = Vec::new();
    for path in files {
        let Some(fp) = FileFingerprint::of(path, include_wal) else {
            continue;
        };
        if let Some(cached) = cache.get_if_fresh(path, fp) {
            all.extend_from_slice(cached);
        } else {
            let parsed = parse(path);
            all.extend_from_slice(&parsed);
            cache.insert(path.clone(), fp, parsed);
        }
    }
    all
}

pub(crate) async fn collect_all_agents(
    env: &UsageEnv,
    cache: &mut UsageCache,
) -> Vec<RawUsageEvent> {
    let mut tracked_files = Vec::new();
    let claude_events = claude_code::collect(env, cache, &mut tracked_files);
    let claude_sessions: HashSet<String> =
        claude_events.iter().map(|e| e.session_id.clone()).collect();

    let codex_events = codex::collect(env, cache, &mut tracked_files);
    let antigravity_events = antigravity::collect(env, cache, &mut tracked_files).await;
    let opencode_events = opencode::collect(env, cache, &mut tracked_files, &claude_sessions).await;

    cache.retain_prefix_or_all(&tracked_files);

    let mut all = Vec::with_capacity(
        claude_events.len() + codex_events.len() + antigravity_events.len() + opencode_events.len(),
    );
    all.extend(claude_events);
    all.extend(codex_events);
    all.extend(antigravity_events);
    all.extend(opencode_events);
    all
}
