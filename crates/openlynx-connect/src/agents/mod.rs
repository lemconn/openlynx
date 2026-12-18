mod antigravity;
mod claude_code;
mod codex;
mod opencode;

use std::path::Path;

use serde_json::{Map, Value};

use crate::snapshot::read_optional_utf8;
use crate::{AgentId, AgentView, ConnectEnv, ConnectError, ConnectPreview, GatewaySpec};

pub(crate) fn get_agent(
    env: &ConnectEnv,
    id: AgentId,
    origin: &str,
) -> Result<AgentView, ConnectError> {
    match id {
        AgentId::ClaudeCode => claude_code::status(env, origin),
        AgentId::Codex => codex::status(env, origin),
        AgentId::Antigravity => antigravity::status(env, origin),
        AgentId::OpenCode => opencode::status(env, origin),
    }
}

pub(crate) fn preview_connect(
    env: &ConnectEnv,
    id: AgentId,
    spec: &GatewaySpec,
) -> Result<ConnectPreview, ConnectError> {
    let current = get_agent(env, id, &spec.origin)?;
    if !current.detected && !current.connected {
        return Err(ConnectError::NotInstalled(id.display_name()));
    }
    match id {
        AgentId::ClaudeCode => claude_code::preview(env, spec),
        AgentId::Codex => codex::preview(env, spec),
        AgentId::Antigravity => antigravity::preview(env, spec),
        AgentId::OpenCode => opencode::preview(env, spec),
    }
}

pub(crate) fn connect_agent(
    env: &ConnectEnv,
    id: AgentId,
    spec: &GatewaySpec,
) -> Result<AgentView, ConnectError> {
    let current = get_agent(env, id, &spec.origin)?;
    if !current.detected && !current.connected {
        return Err(ConnectError::NotInstalled(id.display_name()));
    }
    match id {
        AgentId::ClaudeCode => claude_code::connect(env, spec),
        AgentId::Codex => codex::connect(env, spec),
        AgentId::Antigravity => antigravity::connect(env, spec),
        AgentId::OpenCode => opencode::connect(env, spec),
    }
}

pub(crate) fn disconnect_agent(
    env: &ConnectEnv,
    id: AgentId,
    origin: &str,
) -> Result<AgentView, ConnectError> {
    match id {
        AgentId::ClaudeCode => claude_code::disconnect(env, origin),
        AgentId::Codex => codex::disconnect(env, origin),
        AgentId::Antigravity => antigravity::disconnect(env, origin),
        AgentId::OpenCode => opencode::disconnect(env, origin),
    }
}

pub(crate) fn read_json_object(
    path: &Path,
    treat_empty_as_object: bool,
) -> Result<(Option<Vec<u8>>, Map<String, Value>), ConnectError> {
    let Some((bytes, text)) = read_optional_utf8(path)? else {
        return Ok((None, Map::new()));
    };
    if treat_empty_as_object && text.trim().is_empty() {
        return Ok((Some(bytes), Map::new()));
    }
    let val: Value = serde_json::from_str(&text).map_err(|err| ConnectError::MalformedConfig {
        path: path.to_path_buf(),
        message: format!("invalid JSON: {err}"),
    })?;
    let obj = val
        .as_object()
        .cloned()
        .ok_or_else(|| ConnectError::MalformedConfig {
            path: path.to_path_buf(),
            message: "expected a JSON object at top level".to_string(),
        })?;
    Ok((Some(bytes), obj))
}

pub(crate) fn serialize_json_object(obj: &Map<String, Value>) -> Result<Vec<u8>, ConnectError> {
    let mut out =
        serde_json::to_vec_pretty(&Value::Object(obj.clone())).map_err(|err| ConnectError::Io {
            path: Path::new("json").to_path_buf(),
            message: err.to_string(),
        })?;
    out.push(b'\n');
    Ok(out)
}

pub(crate) fn ensure_object_field<'a>(
    parent: &'a mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, ConnectError> {
    if !parent.contains_key(key) {
        parent.insert(key.to_string(), Value::Object(Map::new()));
    }
    parent
        .get_mut(key)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ConnectError::MalformedConfig {
            path: path.to_path_buf(),
            message: format!("expected '{key}' to be a JSON object"),
        })
}

/// Record baseline value for `key` inside `baseline_map` if not already recorded.
/// `None` is stored as `Value::Null` (meaning the key did not exist prior to OpenLynx).
pub(crate) fn record_baseline_key(
    baseline_map: &mut Map<String, Value>,
    source: &Map<String, Value>,
    key: &str,
) {
    if !baseline_map.contains_key(key) {
        let prev = source.get(key).cloned().unwrap_or(Value::Null);
        baseline_map.insert(key.to_string(), prev);
    }
}

/// Restore a key in `target` from `baseline_map` (removing it if baseline is `Null`).
pub(crate) fn restore_key_from_baseline(
    target: &mut Map<String, Value>,
    baseline_map: &mut Map<String, Value>,
    key: &str,
) {
    if let Some(prev) = baseline_map.remove(key) {
        if prev.is_null() {
            target.remove(key);
        } else {
            target.insert(key.to_string(), prev);
        }
    } else {
        target.remove(key);
    }
}

pub(crate) fn snapshot_section<'a>(
    root: &'a mut Value,
    section: &str,
) -> &'a mut Map<String, Value> {
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    let obj = root.as_object_mut().expect("root is object");
    if !obj.get(section).is_some_and(Value::is_object) {
        obj.insert(section.to_string(), Value::Object(Map::new()));
    }
    obj.get_mut(section)
        .and_then(Value::as_object_mut)
        .expect("section is object")
}

pub(crate) fn path_list(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}

pub(crate) fn allow_malformed<T: Default>(res: Result<T, ConnectError>) -> Result<T, ConnectError> {
    match res {
        Ok(val) => Ok(val),
        Err(ConnectError::MalformedConfig { .. }) => Ok(T::default()),
        Err(err) => Err(err),
    }
}
