use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::discovery::find_binary;
use crate::jsonc::parse_jsonc;
use crate::snapshot::{
    AgentSnapshot, atomic_write_private, read_optional_utf8, remove_file_if_exists,
};
use crate::{
    AgentId, AgentView, ConnectEnv, ConnectError, ConnectPreview, GatewaySpec, ModelTiers,
    PreviewFile,
};

use super::{
    allow_malformed, ensure_object_field, path_list, record_baseline_key,
    restore_key_from_baseline, serialize_json_object, snapshot_section,
};

const PROVIDER_ID: &str = "openlynx";
const SCHEMA_URL: &str = "https://opencode.ai/config.json";

fn config_dir(env: &ConnectEnv) -> PathBuf {
    env.env_path("XDG_CONFIG_HOME")
        .cloned()
        .unwrap_or_else(|| env.home_dir.join(".config"))
        .join("opencode")
}

fn config_path(env: &ConnectEnv) -> PathBuf {
    let dir = config_dir(env);
    let jsonc = dir.join("opencode.jsonc");
    if jsonc.is_file() {
        return jsonc;
    }
    dir.join("opencode.json")
}

fn read_opencode(path: &Path) -> Result<(Option<Vec<u8>>, Map<String, Value>), ConnectError> {
    let Some((bytes, text)) = read_optional_utf8(path)? else {
        let mut obj = Map::new();
        obj.insert("$schema".to_string(), json!(SCHEMA_URL));
        return Ok((None, obj));
    };
    let val = parse_jsonc(&text).map_err(|err| ConnectError::MalformedConfig {
        path: path.to_path_buf(),
        message: format!("invalid JSONC: {err}"),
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

pub(super) fn status(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let cfg = config_path(env);
    let binary = find_binary(env, "opencode");
    let detected = binary.is_some() || config_dir(env).is_dir() || cfg.is_file();

    let snapshot = allow_malformed(AgentSnapshot::load(env, AgentId::OpenCode))?;
    let (_, obj) = allow_malformed(read_opencode(&cfg))?;
    let expected_base = format!("{origin}/v1");

    let live_base = obj
        .get("provider")
        .and_then(|p| p.get(PROVIDER_ID))
        .and_then(|p| p.get("options"))
        .and_then(|o| o.get("baseURL"))
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/'));
    let live_model = obj
        .get("model")
        .and_then(Value::as_str)
        .and_then(|m| m.strip_prefix("openlynx/"))
        .map(str::to_string);
    let live_mcps = obj.get("mcp").and_then(Value::as_object);

    let (connected, current_key_id, current_model, synced_mcps) = match snapshot {
        Some(snap) => {
            let model_ok = snap.model.is_none() || live_base == Some(expected_base.as_str());
            let active_mcps: Vec<String> = snap
                .synced_mcps
                .into_iter()
                .filter(|id| live_mcps.is_some_and(|m| m.contains_key(id)))
                .collect();
            let is_connected = (snap.model.is_some() && model_ok) || !active_mcps.is_empty();
            (
                is_connected,
                is_connected.then_some(snap.key_id),
                if snap.model.is_some() && model_ok {
                    live_model.or(snap.model)
                } else {
                    None
                },
                active_mcps,
            )
        }
        None => (false, None, None, Vec::new()),
    };

    Ok(AgentView {
        id: AgentId::OpenCode,
        name: AgentId::OpenCode.display_name(),
        detected,
        connected,
        binary_path: binary.map(|p| p.display().to_string()),
        config_paths: path_list(&[cfg]),
        current_key_id,
        current_model,
        current_model_tiers: None,
        synced_mcps,
    })
}

pub(super) fn preview(
    env: &ConnectEnv,
    spec: &GatewaySpec,
) -> Result<ConnectPreview, ConnectError> {
    let cfg = config_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::OpenCode)?;
    let mut baseline = prev_snap
        .as_ref()
        .map(|s| s.baseline.clone())
        .unwrap_or_else(|| json!({}));
    let prev_mcps = prev_snap
        .as_ref()
        .map(|s| s.synced_mcps.as_slice())
        .unwrap_or(&[]);

    let (prev_bytes, mut obj) = read_opencode(&cfg)?;
    apply_patch(&cfg, &mut obj, &mut baseline, prev_mcps, spec)?;
    let bytes = serialize_json_object(&obj)?;

    Ok(ConnectPreview {
        agent: AgentId::OpenCode,
        files: vec![PreviewFile {
            path: cfg.display().to_string(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            exists: prev_bytes.is_some(),
        }],
    })
}

pub(super) fn connect(env: &ConnectEnv, spec: &GatewaySpec) -> Result<AgentView, ConnectError> {
    let cfg = config_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::OpenCode)?;
    let mut baseline = prev_snap
        .as_ref()
        .map(|s| s.baseline.clone())
        .unwrap_or_else(|| json!({}));
    let prev_mcps = prev_snap
        .as_ref()
        .map(|s| s.synced_mcps.clone())
        .unwrap_or_default();
    let mut created_files = prev_snap
        .as_ref()
        .map(|s| s.created_files.clone())
        .unwrap_or_default();

    let (prev_bytes, mut obj) = read_opencode(&cfg)?;
    apply_patch(&cfg, &mut obj, &mut baseline, &prev_mcps, spec)?;

    if prev_bytes.is_none() && !created_files.contains(&cfg) {
        created_files.push(cfg.clone());
    }
    let next_bytes = serialize_json_object(&obj)?;
    atomic_write_private(&cfg, prev_bytes.as_deref(), &next_bytes)?;

    let snapshot = AgentSnapshot {
        key_id: spec.key_id.clone(),
        model: spec.default_model.clone(),
        model_tiers: ModelTiers::default(),
        synced_mcps: spec.mcps.clone(),
        created_files,
        baseline,
    };
    snapshot.save(env, AgentId::OpenCode)?;
    status(env, &spec.origin)
}

pub(super) fn disconnect(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let Some(mut snap) = AgentSnapshot::load(env, AgentId::OpenCode)? else {
        return status(env, origin);
    };
    let cfg = config_path(env);

    if let (Some(prev_bytes), mut obj) = read_opencode(&cfg)? {
        restore_model_baseline(&mut obj, &mut snap.baseline);
        if let Some(mcp_map) = obj.get_mut("mcp").and_then(Value::as_object_mut) {
            let base_mcps = snapshot_section(&mut snap.baseline, "mcp");
            for id in &snap.synced_mcps {
                restore_key_from_baseline(mcp_map, base_mcps, id);
            }
            if mcp_map.is_empty()
                && !snap
                    .baseline
                    .get("had_mcp")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                obj.remove("mcp");
            }
        }

        let only_schema = obj.is_empty()
            || (obj.len() == 1 && obj.get("$schema").and_then(Value::as_str) == Some(SCHEMA_URL));
        if only_schema && snap.created_files.contains(&cfg) {
            remove_file_if_exists(&cfg)?;
        } else {
            let next_bytes = serialize_json_object(&obj)?;
            atomic_write_private(&cfg, Some(&prev_bytes), &next_bytes)?;
        }
    }

    AgentSnapshot::remove(env, AgentId::OpenCode)?;
    status(env, origin)
}

fn apply_patch(
    path: &Path,
    obj: &mut Map<String, Value>,
    baseline: &mut Value,
    prev_mcps: &[String],
    spec: &GatewaySpec,
) -> Result<(), ConnectError> {
    if let Some(default_model) = &spec.default_model {
        let base_top = snapshot_section(baseline, "top");
        record_baseline_key(base_top, obj, "model");
        if !baseline
            .as_object()
            .is_some_and(|b| b.contains_key("had_provider"))
            && let Some(b) = baseline.as_object_mut()
        {
            b.insert(
                "had_provider".to_string(),
                json!(obj.contains_key("provider")),
            );
        }

        let providers = ensure_object_field(obj, "provider", path)?;
        let base_prov = snapshot_section(baseline, "provider");
        record_baseline_key(base_prov, providers, PROVIDER_ID);

        let mut models_map = Map::new();
        let mut all_models = Vec::new();
        if !spec.chat_models.contains(default_model) {
            all_models.push(default_model.clone());
        }
        for m in &spec.chat_models {
            if !all_models.contains(m) {
                all_models.push(m.clone());
            }
        }
        for m in all_models {
            models_map.insert(m.clone(), json!({ "name": m }));
        }

        providers.insert(
            PROVIDER_ID.to_string(),
            json!({
                "npm": "@ai-sdk/openai-compatible",
                "name": "OpenLynx",
                "options": {
                    "baseURL": format!("{}/v1", spec.origin),
                    "apiKey": spec.api_key
                },
                "models": Value::Object(models_map)
            }),
        );
        obj.insert(
            "model".to_string(),
            json!(format!("{PROVIDER_ID}/{default_model}")),
        );
    } else {
        restore_model_baseline(obj, baseline);
    }

    if !spec.mcps.is_empty() || !prev_mcps.is_empty() {
        if !baseline
            .as_object()
            .is_some_and(|b| b.contains_key("had_mcp"))
            && let Some(b) = baseline.as_object_mut()
        {
            b.insert("had_mcp".to_string(), json!(obj.contains_key("mcp")));
        }

        let mcp_map = ensure_object_field(obj, "mcp", path)?;
        let base_mcps = snapshot_section(baseline, "mcp");

        for old_id in prev_mcps {
            if !spec.mcps.contains(old_id) {
                restore_key_from_baseline(mcp_map, base_mcps, old_id);
            }
        }

        for id in &spec.mcps {
            record_baseline_key(base_mcps, mcp_map, id);
            mcp_map.insert(
                id.clone(),
                json!({
                    "type": "remote",
                    "url": format!("{}/mcp/{id}", spec.origin),
                    "headers": {
                        "Authorization": format!("Bearer {}", spec.api_key)
                    },
                    "enabled": true
                }),
            );
        }

        if mcp_map.is_empty()
            && !baseline
                .get("had_mcp")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            obj.remove("mcp");
        }
    }

    Ok(())
}

fn restore_model_baseline(obj: &mut Map<String, Value>, baseline: &mut Value) {
    let base_top = snapshot_section(baseline, "top");
    restore_key_from_baseline(obj, base_top, "model");
    if let Some(providers) = obj.get_mut("provider").and_then(Value::as_object_mut) {
        let base_prov = snapshot_section(baseline, "provider");
        restore_key_from_baseline(providers, base_prov, PROVIDER_ID);
        if providers.is_empty()
            && !baseline
                .get("had_provider")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            obj.remove("provider");
        }
    }
}
