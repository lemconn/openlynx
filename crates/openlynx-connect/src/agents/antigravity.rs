use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::discovery::{find_binary, has_app_bundle};
use crate::snapshot::{AgentSnapshot, atomic_write_private, remove_file_if_exists};
use crate::{
    AgentId, AgentView, ConnectEnv, ConnectError, ConnectPreview, GatewaySpec, ModelTiers,
    PreviewFile,
};

use super::{
    allow_malformed, ensure_object_field, path_list, read_json_object, record_baseline_key,
    restore_key_from_baseline, serialize_json_object, snapshot_section,
};

const MCP_TRANSPORT_FIELDS: &[&str] = &["command", "args", "env", "url", "headers", "type"];

fn gemini_root(env: &ConnectEnv) -> PathBuf {
    env.home_dir.join(".gemini")
}

fn config_dir(env: &ConnectEnv) -> PathBuf {
    gemini_root(env).join("config")
}

fn gateway_config_path(env: &ConnectEnv) -> PathBuf {
    config_dir(env).join("config.json")
}

fn mcp_config_path(env: &ConnectEnv) -> PathBuf {
    config_dir(env).join("mcp_config.json")
}

pub(super) fn status(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let root = gemini_root(env);
    let gw_path = gateway_config_path(env);
    let mcp_path = mcp_config_path(env);
    let binary = find_binary(env, "agy");
    let detected = binary.is_some()
        || root.join("antigravity-cli").join("settings.json").is_file()
        || root.join("antigravity").is_dir()
        || gw_path.is_file()
        || mcp_path.is_file()
        || has_app_bundle(env, "Antigravity.app");

    let snapshot = allow_malformed(AgentSnapshot::load(env, AgentId::Antigravity))?;
    let (_, gw_obj) = allow_malformed(read_json_object(&gw_path, false))?;
    let live_url = gw_obj
        .get("gateway")
        .and_then(|g| g.get("url"))
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/'));
    let live_enabled = gw_obj
        .get("gateway")
        .and_then(|g| g.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let live_model = gw_obj
        .get("models")
        .and_then(|m| m.get("defaultModelId"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let (_, mcp_obj) = allow_malformed(read_json_object(&mcp_path, true))?;
    let live_mcp_servers = mcp_obj.get("mcpServers").and_then(Value::as_object);

    let (connected, current_key_id, current_model, synced_mcps) = match snapshot {
        Some(snap) => {
            let model_ok = snap.model.is_none() || (live_enabled && live_url == Some(origin));
            let active_mcps: Vec<String> = snap
                .synced_mcps
                .into_iter()
                .filter(|id| {
                    live_mcp_servers
                        .and_then(|m| m.get(id))
                        .is_some_and(|entry| {
                            entry.get("disabled").and_then(Value::as_bool) != Some(true)
                        })
                })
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
        id: AgentId::Antigravity,
        name: AgentId::Antigravity.display_name(),
        detected,
        connected,
        binary_path: binary.map(|p| p.display().to_string()),
        config_paths: path_list(&[gw_path, mcp_path]),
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
    let gw_path = gateway_config_path(env);
    let mcp_path = mcp_config_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::Antigravity)?;
    let mut baseline = prev_snap
        .as_ref()
        .map(|s| s.baseline.clone())
        .unwrap_or_else(|| json!({}));
    let prev_mcps = prev_snap
        .as_ref()
        .map(|s| s.synced_mcps.as_slice())
        .unwrap_or(&[]);

    let mut files = Vec::new();
    if spec.default_model.is_some() || prev_snap.as_ref().is_some_and(|s| s.model.is_some()) {
        let (gw_prev, mut gw_obj) = read_json_object(&gw_path, false)?;
        apply_gateway_patch(&mut gw_obj, &mut baseline, spec);
        let bytes = serialize_json_object(&gw_obj)?;
        files.push(PreviewFile {
            path: gw_path.display().to_string(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            exists: gw_prev.is_some(),
        });
    }

    if !spec.mcps.is_empty() || !prev_mcps.is_empty() {
        let (mcp_prev, mut mcp_obj) = read_json_object(&mcp_path, true)?;
        apply_mcp_patch(&mcp_path, &mut mcp_obj, &mut baseline, prev_mcps, spec)?;
        let bytes = serialize_json_object(&mcp_obj)?;
        files.push(PreviewFile {
            path: mcp_path.display().to_string(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            exists: mcp_prev.is_some(),
        });
    }

    Ok(ConnectPreview {
        agent: AgentId::Antigravity,
        files,
    })
}

pub(super) fn connect(env: &ConnectEnv, spec: &GatewaySpec) -> Result<AgentView, ConnectError> {
    let gw_path = gateway_config_path(env);
    let mcp_path = mcp_config_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::Antigravity)?;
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

    if spec.default_model.is_some() || prev_snap.as_ref().is_some_and(|s| s.model.is_some()) {
        let (gw_prev, mut gw_obj) = read_json_object(&gw_path, false)?;
        apply_gateway_patch(&mut gw_obj, &mut baseline, spec);
        if gw_prev.is_none() && !created_files.contains(&gw_path) {
            created_files.push(gw_path.clone());
        }
        let next_bytes = serialize_json_object(&gw_obj)?;
        atomic_write_private(&gw_path, gw_prev.as_deref(), &next_bytes)?;
    }

    if !spec.mcps.is_empty() || !prev_mcps.is_empty() {
        let (mcp_prev, mut mcp_obj) = read_json_object(&mcp_path, true)?;
        apply_mcp_patch(&mcp_path, &mut mcp_obj, &mut baseline, &prev_mcps, spec)?;
        if mcp_prev.is_none() && !created_files.contains(&mcp_path) {
            created_files.push(mcp_path.clone());
        }
        let next_bytes = serialize_json_object(&mcp_obj)?;
        atomic_write_private(&mcp_path, mcp_prev.as_deref(), &next_bytes)?;
    }

    let snapshot = AgentSnapshot {
        key_id: spec.key_id.clone(),
        model: spec.default_model.clone(),
        model_tiers: ModelTiers::default(),
        synced_mcps: spec.mcps.clone(),
        created_files,
        baseline,
    };
    snapshot.save(env, AgentId::Antigravity)?;
    status(env, &spec.origin)
}

pub(super) fn disconnect(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let Some(mut snap) = AgentSnapshot::load(env, AgentId::Antigravity)? else {
        return status(env, origin);
    };
    let gw_path = gateway_config_path(env);
    let mcp_path = mcp_config_path(env);

    if let (Some(prev_bytes), mut gw_obj) = read_json_object(&gw_path, false)? {
        let base_gw = snapshot_section(&mut snap.baseline, "gateway_top");
        restore_key_from_baseline(&mut gw_obj, base_gw, "gateway");
        restore_key_from_baseline(&mut gw_obj, base_gw, "models");
        if gw_obj.is_empty() && snap.created_files.contains(&gw_path) {
            remove_file_if_exists(&gw_path)?;
        } else {
            let next_bytes = serialize_json_object(&gw_obj)?;
            atomic_write_private(&gw_path, Some(&prev_bytes), &next_bytes)?;
        }
    }

    if let (Some(prev_bytes), mut mcp_obj) = read_json_object(&mcp_path, true)? {
        if let Some(servers) = mcp_obj.get_mut("mcpServers").and_then(Value::as_object_mut) {
            let base_mcps = snapshot_section(&mut snap.baseline, "mcp_servers");
            for id in &snap.synced_mcps {
                restore_key_from_baseline(servers, base_mcps, id);
            }
            if servers.is_empty()
                && !snap
                    .baseline
                    .get("had_mcp_servers")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                mcp_obj.remove("mcpServers");
            }
        }
        if mcp_obj.is_empty() && snap.created_files.contains(&mcp_path) {
            remove_file_if_exists(&mcp_path)?;
        } else {
            let next_bytes = serialize_json_object(&mcp_obj)?;
            atomic_write_private(&mcp_path, Some(&prev_bytes), &next_bytes)?;
        }
    }

    AgentSnapshot::remove(env, AgentId::Antigravity)?;
    status(env, origin)
}

fn apply_gateway_patch(gw_obj: &mut Map<String, Value>, baseline: &mut Value, spec: &GatewaySpec) {
    let base_gw = snapshot_section(baseline, "gateway_top");
    if let Some(default_model) = &spec.default_model {
        record_baseline_key(base_gw, gw_obj, "gateway");
        record_baseline_key(base_gw, gw_obj, "models");

        gw_obj.insert(
            "gateway".to_string(),
            json!({
                "enabled": true,
                "url": spec.origin,
                "apiKey": spec.api_key,
                "wireProtocol": "genai",
                "customHeaders": {
                    "x-goog-api-key": spec.api_key
                }
            }),
        );

        let mut model_ids = Vec::new();
        if !spec.chat_models.contains(default_model) {
            model_ids.push(default_model.clone());
        }
        for m in &spec.chat_models {
            if !model_ids.contains(m) {
                model_ids.push(m.clone());
            }
        }
        let list: Vec<Value> = model_ids
            .into_iter()
            .map(|id| json!({ "modelId": id, "displayName": id }))
            .collect();

        gw_obj.insert(
            "models".to_string(),
            json!({
                "defaultModelId": default_model,
                "list": list
            }),
        );
    } else {
        restore_key_from_baseline(gw_obj, base_gw, "gateway");
        restore_key_from_baseline(gw_obj, base_gw, "models");
    }
}

fn apply_mcp_patch(
    path: &PathBuf,
    mcp_obj: &mut Map<String, Value>,
    baseline: &mut Value,
    prev_mcps: &[String],
    spec: &GatewaySpec,
) -> Result<(), ConnectError> {
    if !baseline
        .as_object()
        .is_some_and(|b| b.contains_key("had_mcp_servers"))
        && let Some(obj) = baseline.as_object_mut()
    {
        obj.insert(
            "had_mcp_servers".to_string(),
            json!(mcp_obj.contains_key("mcpServers")),
        );
    }

    let servers = ensure_object_field(mcp_obj, "mcpServers", path)?;
    let base_mcps = snapshot_section(baseline, "mcp_servers");

    for old_id in prev_mcps {
        if !spec.mcps.contains(old_id) {
            restore_key_from_baseline(servers, base_mcps, old_id);
        }
    }

    for id in &spec.mcps {
        record_baseline_key(base_mcps, servers, id);
        let mut entry = servers
            .get(id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for field in MCP_TRANSPORT_FIELDS {
            entry.remove(*field);
        }
        entry.insert(
            "url".to_string(),
            json!(format!("{}/mcp/{id}", spec.origin)),
        );
        entry.insert(
            "headers".to_string(),
            json!({ "Authorization": format!("Bearer {}", spec.api_key) }),
        );
        entry.insert("disabled".to_string(), json!(false));
        servers.insert(id.clone(), Value::Object(entry));
    }

    if servers.is_empty()
        && !baseline
            .get("had_mcp_servers")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        mcp_obj.remove("mcpServers");
    }

    Ok(())
}
