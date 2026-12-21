use crate::UsageAgentId;
use std::collections::BTreeMap;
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
            "CLINE_DATA_DIR",
            "OPENCLAW_DIR",
            "DSH_HOME",
            "APPDATA",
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
    pub agent: UsageAgentId,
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

    pub(crate) fn mtime_ns_i64(self) -> i64 {
        i64::try_from(self.modified_ns).unwrap_or(i64::MAX)
    }

    pub(crate) fn size_i64(self) -> i64 {
        i64::try_from(self.len).unwrap_or(i64::MAX)
    }

    pub(crate) fn wal_mtime_ns_i64(self) -> i64 {
        i64::try_from(self.wal_modified_ns).unwrap_or(i64::MAX)
    }

    pub(crate) fn wal_size_i64(self) -> i64 {
        i64::try_from(self.wal_len).unwrap_or(i64::MAX)
    }
}
