use openlynx_connect::AgentId;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone)]
pub struct UsageEnv {
    pub home_dir: PathBuf,
    pub isolated: bool,
    pub env_overrides: BTreeMap<String, PathBuf>,
}

impl UsageEnv {
    pub fn from_process() -> Option<Self> {
        let home_dir = std::env::home_dir()?;
        let isolated = std::env::var_os("OPENLYNX_CONNECT_ISOLATED").is_some_and(|v| v == "1");
        let mut env_overrides = BTreeMap::new();
        for key in [
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "ANTIGRAVITY_DATA_DIR",
            "OPENCODE_DATA_DIR",
        ] {
            if let Some(val) = std::env::var_os(key).filter(|v| !v.is_empty()) {
                env_overrides.insert(key.to_string(), PathBuf::from(val));
            }
        }
        Some(Self {
            home_dir,
            isolated,
            env_overrides,
        })
    }

    pub fn isolated(home_dir: PathBuf) -> Self {
        Self {
            home_dir,
            isolated: true,
            env_overrides: BTreeMap::new(),
        }
    }

    pub(crate) fn env_path(&self, key: &str) -> Option<&PathBuf> {
        self.env_overrides.get(key)
    }

    pub(crate) fn env_paths(&self, key: &str) -> Vec<PathBuf> {
        let Some(raw) = self.env_overrides.get(key) else {
            return Vec::new();
        };
        let text = raw.to_string_lossy();
        text.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawUsageEvent {
    pub agent: AgentId,
    pub timestamp_ms: i64,
    pub model: String,
    pub provider_hint: Option<String>,
    pub session_id: String,
    pub dedupe_key: Option<String>,
    pub native_claude_session_id: Option<String>,
    pub uncached_input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub stored_cost: Option<u64>, // fixed-point 1e-9 USD to keep Eq
}

impl RawUsageEvent {
    pub fn total_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.output_tokens)
    }

    pub fn stored_cost_usd(&self) -> Option<f64> {
        self.stored_cost.map(|nanos| nanos as f64 / 1_000_000_000.0)
    }
}

pub(crate) fn encode_cost_nanos(cost: Option<f64>) -> Option<u64> {
    cost.filter(|c| c.is_finite() && *c > 0.0)
        .map(|c| (c * 1_000_000_000.0).round().clamp(0.0, u64::MAX as f64) as u64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileFingerprint {
    modified_ns: u128,
    len: u64,
    wal_modified_ns: u128,
    wal_len: u64,
}

impl FileFingerprint {
    pub(crate) fn of(path: &Path, include_wal: bool) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let (wal_modified_ns, wal_len) = if include_wal {
            let mut wal_os = path.as_os_str().to_owned();
            wal_os.push("-wal");
            fs::metadata(Path::new(&wal_os)).ok().map_or((0, 0), |m| {
                let ns = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (ns, m.len())
            })
        } else {
            (0, 0)
        };
        Some(Self {
            modified_ns,
            len: meta.len(),
            wal_modified_ns,
            wal_len,
        })
    }
}

struct CachedFile {
    fingerprint: FileFingerprint,
    events: Vec<RawUsageEvent>,
}

#[derive(Default)]
pub struct UsageCache {
    files: HashMap<PathBuf, CachedFile>,
}

impl UsageCache {
    pub(crate) fn get_if_fresh(
        &self,
        path: &Path,
        fingerprint: FileFingerprint,
    ) -> Option<&[RawUsageEvent]> {
        self.files
            .get(path)
            .filter(|entry| entry.fingerprint == fingerprint)
            .map(|entry| entry.events.as_slice())
    }

    pub(crate) fn insert(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        events: Vec<RawUsageEvent>,
    ) {
        self.files.insert(
            path,
            CachedFile {
                fingerprint,
                events,
            },
        );
    }

    pub(crate) fn retain_prefix_or_all(&mut self, active_paths: &[PathBuf]) {
        if self.files.len() <= active_paths.len().saturating_add(64) {
            return;
        }
        let active: std::collections::HashSet<&PathBuf> = active_paths.iter().collect();
        self.files.retain(|path, _| active.contains(path));
    }
}
