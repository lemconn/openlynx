//! Strict, transport-local MCP configuration. Validation never contacts upstreams.
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
    time::{Duration, Instant},
};
use thiserror::Error;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "timeout")]
    pub request_timeout_ms: u64,
    #[serde(default = "body_limit")]
    pub max_body_bytes: usize,
    #[serde(default = "response_limit")]
    pub max_response_bytes: usize,
    #[serde(default = "body_limit")]
    pub max_frame_bytes: usize,
    #[serde(default)]
    pub servers: BTreeMap<String, Server>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            request_timeout_ms: timeout(),
            max_body_bytes: body_limit(),
            max_response_bytes: response_limit(),
            max_frame_bytes: body_limit(),
            servers: BTreeMap::new(),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub transport: Transport,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub bearer_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<openlynx_authn::outbound::KeyAuth>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub cwd: Option<String>,
    pub subjects: Vec<String>,
    pub allowed_tools: Vec<String>,
}
impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let env_keys: Vec<&String> = self.env.keys().collect();
        f.debug_struct("Server")
            .field("transport", &self.transport)
            .field("url", &self.url.as_ref().map(|_| "[redacted]"))
            .field("has_bearer_token", &self.bearer_token.is_some())
            .field("command", &self.command)
            .field("arg_count", &self.args.len())
            .field("env_keys", &env_keys)
            .field("has_cwd", &self.cwd.is_some())
            .field("subjects", &self.subjects)
            .field("allowed_tools", &self.allowed_tools)
            .finish()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Http,
    Stdio,
}
#[derive(Debug, Error)]
#[error("invalid MCP configuration: {0}")]
pub struct ConfigError(pub &'static str);

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}
const fn timeout() -> u64 {
    30_000
}
const fn body_limit() -> usize {
    1_048_576
}
const fn response_limit() -> usize {
    16_777_216
}
pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn valid_set(values: &[String]) -> bool {
    !values.is_empty()
        && values.iter().all(|s| !s.trim().is_empty() && s != "*")
        && values.iter().collect::<BTreeSet<_>>().len() == values.len()
}
fn validate_http_server(server: &Server) -> Result<(), ConfigError> {
    if server.command.is_some()
        || !server.args.is_empty()
        || !server.env.is_empty()
        || server.cwd.is_some()
    {
        return Err(ConfigError(
            "HTTP MCP server cannot specify stdio process fields",
        ));
    }
    let Some(raw_url) = server.url.as_deref() else {
        return Err(ConfigError("HTTP MCP server requires url"));
    };
    let url = url::Url::parse(raw_url).map_err(|_| ConfigError("invalid upstream URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw_url
            .split("://")
            .nth(1)
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("")
            .contains('@')
        || raw_url.chars().any(char::is_whitespace)
    {
        return Err(ConfigError(
            "upstream URL must be HTTP(S) without credentials, query, fragment or whitespace",
        ));
    }
    if server.auth.as_ref().is_some_and(|a| a.validate().is_err())
        || (server.auth.is_some() && server.bearer_token.is_some())
    {
        return Err(ConfigError("invalid upstream authentication"));
    }
    if let Some(token) = &server.bearer_token {
        let core = token.trim_end_matches('=');
        if core.is_empty()
            || !core
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
        {
            return Err(ConfigError("invalid upstream bearer token"));
        }
    }
    Ok(())
}
fn validate_stdio_server(server: &Server) -> Result<(), ConfigError> {
    if server.url.is_some() || server.bearer_token.is_some() || server.auth.is_some() {
        return Err(ConfigError(
            "stdio MCP server cannot specify HTTP upstream fields",
        ));
    }
    let Some(command) = server.command.as_deref() else {
        return Err(ConfigError("stdio MCP server requires command"));
    };
    if command.trim().is_empty()
        || command.trim() != command
        || command.chars().any(char::is_control)
    {
        return Err(ConfigError("invalid stdio MCP command"));
    }
    if server.args.iter().any(|arg| arg.contains('\0')) {
        return Err(ConfigError("invalid stdio MCP arguments"));
    }
    for (key, value) in &server.env {
        if key.trim().is_empty()
            || key.trim() != key
            || key.contains('=')
            || key.chars().any(char::is_control)
            || value.contains('\0')
        {
            return Err(ConfigError("invalid stdio MCP environment variable"));
        }
    }
    if let Some(cwd) = server.cwd.as_deref()
        && (cwd.trim().is_empty()
            || cwd.chars().any(char::is_control)
            || !Path::new(cwd).is_absolute())
    {
        return Err(ConfigError(
            "stdio MCP working directory must be an absolute path",
        ));
    }
    Ok(())
}
impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.request_timeout_ms == 0
            || self.max_body_bytes == 0
            || self.max_response_bytes == 0
            || self.max_frame_bytes == 0
            || Instant::now()
                .checked_add(Duration::from_millis(self.request_timeout_ms))
                .is_none()
        {
            return Err(ConfigError(
                "limits must be positive and timeout representable",
            ));
        }
        for (id, server) in &self.servers {
            if !valid_id(id) {
                return Err(ConfigError("invalid server ID"));
            }
            match server.transport {
                Transport::Http => validate_http_server(server)?,
                Transport::Stdio => validate_stdio_server(server)?,
            }
            if (!server.subjects.is_empty() && !valid_set(&server.subjects))
                || !valid_set(&server.allowed_tools)
            {
                return Err(ConfigError(
                    "subjects and allowed_tools must be nonempty unique exact names",
                ));
            }
        }
        Ok(())
    }
    pub fn canonicalize(&mut self) {
        for server in self.servers.values_mut() {
            server.subjects.sort();
            server.allowed_tools.sort();
        }
    }
}
