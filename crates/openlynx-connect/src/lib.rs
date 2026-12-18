mod agents;
mod discovery;
mod jsonc;
mod snapshot;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported local AI coding agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentId {
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "opencode")]
    OpenCode,
}

impl AgentId {
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Antigravity,
        Self::OpenCode,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::OpenCode => "OpenCode",
        }
    }
}

impl FromStr for AgentId {
    type Err = ConnectError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude-code" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "antigravity" => Ok(Self::Antigravity),
            "opencode" => Ok(Self::OpenCode),
            _ => Err(ConnectError::UnknownAgent),
        }
    }
}

/// Filesystem and environment context for agent discovery and config writes.
#[derive(Debug, Clone)]
pub struct ConnectEnv {
    pub home_dir: PathBuf,
    pub state_dir: PathBuf,
    pub search_paths: Vec<PathBuf>,
    pub app_dirs: Vec<PathBuf>,
    pub env_overrides: BTreeMap<String, PathBuf>,
}

impl ConnectEnv {
    /// Build a `ConnectEnv` from the current process environment.
    pub fn from_process(state_dir: PathBuf) -> Result<Self, ConnectError> {
        let home_dir = std::env::home_dir().ok_or_else(|| ConnectError::Io {
            path: state_dir.clone(),
            message: "could not determine user home directory".to_string(),
        })?;
        let isolated = std::env::var_os("OPENLYNX_CONNECT_ISOLATED").is_some_and(|v| v == "1");
        let mut env_overrides = BTreeMap::new();
        for key in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "XDG_CONFIG_HOME"] {
            if let Some(val) = std::env::var_os(key).filter(|v| !v.is_empty()) {
                env_overrides.insert(key.to_string(), PathBuf::from(val));
            }
        }
        Ok(Self {
            search_paths: discovery::collect_search_paths(&home_dir, isolated),
            app_dirs: discovery::collect_app_dirs(&home_dir, isolated),
            home_dir,
            state_dir,
            env_overrides,
        })
    }

    /// Build a hermetic `ConnectEnv` rooted at `home_dir` and `state_dir` for unit tests.
    pub fn isolated(home_dir: PathBuf, state_dir: PathBuf) -> Self {
        let bin_dir = home_dir.join(".local/bin");
        Self {
            home_dir,
            state_dir,
            search_paths: vec![bin_dir],
            app_dirs: Vec::new(),
            env_overrides: BTreeMap::new(),
        }
    }

    pub(crate) fn env_path(&self, key: &str) -> Option<&PathBuf> {
        self.env_overrides.get(key)
    }
}

/// Optional per-tier model overrides for agents with role-tiered slots (Claude Code).
/// Any `None` tier inherits `GatewaySpec::default_model`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelTiers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonnet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haiku: Option<String>,
}

impl ModelTiers {
    pub fn is_empty(&self) -> bool {
        self.opus.is_none() && self.sonnet.is_none() && self.haiku.is_none()
    }
}

/// Gateway connection parameters to project into an agent's configuration.
#[derive(Debug, Clone)]
pub struct GatewaySpec {
    pub origin: String,
    pub key_id: String,
    pub api_key: String,
    pub default_model: Option<String>,
    pub model_tiers: ModelTiers,
    pub chat_models: Vec<String>,
    pub mcps: Vec<String>,
}

/// Status and active OpenLynx connection state for one agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentView {
    pub id: AgentId,
    pub name: &'static str,
    pub detected: bool,
    pub connected: bool,
    pub binary_path: Option<String>,
    pub config_paths: Vec<String>,
    pub current_key_id: Option<String>,
    pub current_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_model_tiers: Option<ModelTiers>,
    pub synced_mcps: Vec<String>,
}

/// Preview of a single file that would be written when connecting an agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreviewFile {
    pub path: String,
    pub content: String,
    pub exists: bool,
}

/// Preview of all file changes for connecting an agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectPreview {
    pub agent: AgentId,
    pub files: Vec<PreviewFile>,
}

#[derive(Debug, Error)]
pub enum ConnectError {
    #[error("unknown agent")]
    UnknownAgent,
    #[error("{0} is not installed on this device")]
    NotInstalled(&'static str),
    #[error("{0}")]
    InvalidRequest(String),
    #[error("malformed config at {path}: {message}")]
    MalformedConfig { path: PathBuf, message: String },
    #[error("config changed concurrently on disk: {0}")]
    ConcurrentModification(PathBuf),
    #[error("filesystem error at {path}: {message}")]
    Io { path: PathBuf, message: String },
}

pub fn list_agents(env: &ConnectEnv, gateway_origin: &str) -> Result<Vec<AgentView>, ConnectError> {
    let origin = normalize_origin(gateway_origin);
    AgentId::ALL
        .into_iter()
        .map(|id| agents::get_agent(env, id, &origin))
        .collect()
}

pub fn get_agent(
    env: &ConnectEnv,
    id: AgentId,
    gateway_origin: &str,
) -> Result<AgentView, ConnectError> {
    let origin = normalize_origin(gateway_origin);
    agents::get_agent(env, id, &origin)
}

pub fn preview_connect(
    env: &ConnectEnv,
    id: AgentId,
    spec: &GatewaySpec,
) -> Result<ConnectPreview, ConnectError> {
    let normalized = normalize_spec(spec)?;
    agents::preview_connect(env, id, &normalized)
}

pub fn connect_agent(
    env: &ConnectEnv,
    id: AgentId,
    spec: &GatewaySpec,
) -> Result<AgentView, ConnectError> {
    let normalized = normalize_spec(spec)?;
    agents::connect_agent(env, id, &normalized)
}

pub fn disconnect_agent(
    env: &ConnectEnv,
    id: AgentId,
    gateway_origin: &str,
) -> Result<AgentView, ConnectError> {
    let origin = normalize_origin(gateway_origin);
    agents::disconnect_agent(env, id, &origin)
}

fn normalize_origin(origin: &str) -> String {
    origin.trim().trim_end_matches('/').to_string()
}

fn normalize_spec(spec: &GatewaySpec) -> Result<GatewaySpec, ConnectError> {
    let origin = normalize_origin(&spec.origin);
    if origin.is_empty() {
        return Err(ConnectError::InvalidRequest(
            "gateway origin must not be empty".to_string(),
        ));
    }
    if spec.key_id.trim().is_empty() || spec.api_key.trim().is_empty() {
        return Err(ConnectError::InvalidRequest(
            "client key must not be empty".to_string(),
        ));
    }
    if spec.default_model.is_none() && spec.mcps.is_empty() {
        return Err(ConnectError::InvalidRequest(
            "select a default model or at least one MCP server".to_string(),
        ));
    }
    let mut seen_mcps = std::collections::BTreeSet::new();
    let mcps = spec
        .mcps
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen_mcps.insert(s.clone()))
        .collect();
    let default_model = spec
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let trim_tier = |tier: &Option<String>| -> Option<String> {
        let def = default_model.as_deref()?;
        tier.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != def)
            .map(str::to_string)
    };
    let model_tiers = ModelTiers {
        opus: trim_tier(&spec.model_tiers.opus),
        sonnet: trim_tier(&spec.model_tiers.sonnet),
        haiku: trim_tier(&spec.model_tiers.haiku),
    };
    Ok(GatewaySpec {
        origin,
        key_id: spec.key_id.trim().to_string(),
        api_key: spec.api_key.clone(),
        default_model,
        model_tiers,
        chat_models: spec.chat_models.clone(),
        mcps,
    })
}
