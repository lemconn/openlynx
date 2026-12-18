use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::discovery::find_binary;
use crate::snapshot::{AgentSnapshot, atomic_write_private, remove_file_if_exists};
use crate::{
    AgentId, AgentView, ConnectEnv, ConnectError, ConnectPreview, GatewaySpec, ModelTiers,
    PreviewFile,
};

use super::{
    allow_malformed, ensure_object_field, path_list, read_json_object, record_baseline_key,
    restore_key_from_baseline, serialize_json_object, snapshot_section,
};

const ENV_MODEL_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

fn config_dir(env: &ConnectEnv) -> PathBuf {
    env.env_path("CLAUDE_CONFIG_DIR")
        .cloned()
        .unwrap_or_else(|| env.home_dir.join(".claude"))
}

fn settings_path(env: &ConnectEnv) -> PathBuf {
    config_dir(env).join("settings.json")
}

fn mcp_path(env: &ConnectEnv) -> PathBuf {
    env.home_dir.join(".claude.json")
}

pub(super) fn status(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let settings = settings_path(env);
    let mcp = mcp_path(env);
    let binary = find_binary(env, "claude");
    let detected =
        binary.is_some() || config_dir(env).is_dir() || settings.is_file() || mcp.is_file();

    let snapshot = allow_malformed(AgentSnapshot::load(env, AgentId::ClaudeCode))?;
    let (_, settings_obj) = allow_malformed(read_json_object(&settings, false))?;
    let live_env = settings_obj.get("env").and_then(Value::as_object);
    let live_base = live_env
        .and_then(|e| e.get("ANTHROPIC_BASE_URL"))
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/'));
    let live_model = settings_obj
        .get("model")
        .and_then(Value::as_str)
        .or_else(|| {
            live_env
                .and_then(|e| e.get("ANTHROPIC_MODEL"))
                .and_then(Value::as_str)
        })
        .map(str::to_string);

    let (_, mcp_obj) = allow_malformed(read_json_object(&mcp, false))?;
    let live_mcp_servers = mcp_obj.get("mcpServers").and_then(Value::as_object);

    let (connected, current_key_id, current_model, current_model_tiers, synced_mcps) =
        match snapshot {
            Some(snap) => {
                let model_matches = snap.model.is_none() || live_base == Some(origin);
                let active_mcps: Vec<String> = snap
                    .synced_mcps
                    .into_iter()
                    .filter(|id| live_mcp_servers.is_some_and(|m| m.contains_key(id)))
                    .collect();
                let is_connected =
                    (snap.model.is_some() && model_matches) || !active_mcps.is_empty();
                let resolved_model = if snap.model.is_some() && model_matches {
                    live_model.or(snap.model)
                } else {
                    None
                };
                let resolved_tiers = resolved_model.as_deref().and_then(|def_model| {
                    let tier_for = |env_key: &str, snap_val: Option<String>| -> Option<String> {
                        live_env
                            .and_then(|e| e.get(env_key))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .or(snap_val)
                            .filter(|v| !v.is_empty() && v != def_model)
                    };
                    let tiers = ModelTiers {
                        opus: tier_for("ANTHROPIC_DEFAULT_OPUS_MODEL", snap.model_tiers.opus),
                        sonnet: tier_for("ANTHROPIC_DEFAULT_SONNET_MODEL", snap.model_tiers.sonnet),
                        haiku: tier_for("ANTHROPIC_DEFAULT_HAIKU_MODEL", snap.model_tiers.haiku),
                    };
                    (!tiers.is_empty()).then_some(tiers)
                });
                (
                    is_connected,
                    is_connected.then_some(snap.key_id),
                    resolved_model,
                    resolved_tiers,
                    active_mcps,
                )
            }
            None => (false, None, None, None, Vec::new()),
        };

    Ok(AgentView {
        id: AgentId::ClaudeCode,
        name: AgentId::ClaudeCode.display_name(),
        detected,
        connected,
        binary_path: binary.map(|p| p.display().to_string()),
        config_paths: path_list(&[settings, mcp]),
        current_key_id,
        current_model,
        current_model_tiers,
        synced_mcps,
    })
}

pub(super) fn preview(
    env: &ConnectEnv,
    spec: &GatewaySpec,
) -> Result<ConnectPreview, ConnectError> {
    let settings = settings_path(env);
    let mcp = mcp_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::ClaudeCode)?;
    let mut baseline = prev_snap
        .as_ref()
        .map(|s| s.baseline.clone())
        .unwrap_or_else(|| json!({}));
    let prev_mcps = prev_snap
        .as_ref()
        .map(|s| s.synced_mcps.as_slice())
        .unwrap_or(&[]);

    let (settings_prev, mut settings_obj) = read_json_object(&settings, false)?;
    let mut files = Vec::new();
    if spec.default_model.is_some() || prev_snap.as_ref().is_some_and(|s| s.model.is_some()) {
        apply_model_patch(&settings, &mut settings_obj, &mut baseline, spec)?;
        let bytes = serialize_json_object(&settings_obj)?;
        files.push(PreviewFile {
            path: settings.display().to_string(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            exists: settings_prev.is_some(),
        });
    }

    if !spec.mcps.is_empty() || !prev_mcps.is_empty() {
        let (mcp_prev, mut mcp_obj) = read_json_object(&mcp, false)?;
        apply_mcp_patch(&mcp, &mut mcp_obj, &mut baseline, prev_mcps, spec)?;
        let bytes = serialize_json_object(&mcp_obj)?;
        files.push(PreviewFile {
            path: mcp.display().to_string(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            exists: mcp_prev.is_some(),
        });
    }

    Ok(ConnectPreview {
        agent: AgentId::ClaudeCode,
        files,
    })
}

pub(super) fn connect(env: &ConnectEnv, spec: &GatewaySpec) -> Result<AgentView, ConnectError> {
    let settings = settings_path(env);
    let mcp = mcp_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::ClaudeCode)?;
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

    let (settings_prev, mut settings_obj) = read_json_object(&settings, false)?;
    let touch_settings =
        spec.default_model.is_some() || prev_snap.as_ref().is_some_and(|s| s.model.is_some());
    if touch_settings {
        apply_model_patch(&settings, &mut settings_obj, &mut baseline, spec)?;
        if settings_prev.is_none() && !created_files.contains(&settings) {
            created_files.push(settings.clone());
        }
        let next_bytes = serialize_json_object(&settings_obj)?;
        atomic_write_private(&settings, settings_prev.as_deref(), &next_bytes)?;
    }

    let touch_mcp = !spec.mcps.is_empty() || !prev_mcps.is_empty();
    if touch_mcp {
        let (mcp_prev, mut mcp_obj) = read_json_object(&mcp, false)?;
        apply_mcp_patch(&mcp, &mut mcp_obj, &mut baseline, &prev_mcps, spec)?;
        if mcp_prev.is_none() && !created_files.contains(&mcp) {
            created_files.push(mcp.clone());
        }
        let next_bytes = serialize_json_object(&mcp_obj)?;
        atomic_write_private(&mcp, mcp_prev.as_deref(), &next_bytes)?;
    }

    let normalized_tiers = match spec.default_model.as_deref() {
        Some(def) => ModelTiers {
            opus: spec.model_tiers.opus.clone().filter(|m| m != def),
            sonnet: spec.model_tiers.sonnet.clone().filter(|m| m != def),
            haiku: spec.model_tiers.haiku.clone().filter(|m| m != def),
        },
        None => ModelTiers::default(),
    };

    let snapshot = AgentSnapshot {
        key_id: spec.key_id.clone(),
        model: spec.default_model.clone(),
        model_tiers: normalized_tiers,
        synced_mcps: spec.mcps.clone(),
        created_files,
        baseline,
    };
    snapshot.save(env, AgentId::ClaudeCode)?;
    status(env, &spec.origin)
}

pub(super) fn disconnect(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let Some(mut snap) = AgentSnapshot::load(env, AgentId::ClaudeCode)? else {
        return status(env, origin);
    };
    let settings = settings_path(env);
    let mcp = mcp_path(env);

    if let (Some(prev_bytes), mut settings_obj) = read_json_object(&settings, false)? {
        let base_top = snapshot_section(&mut snap.baseline, "settings_top");
        restore_key_from_baseline(&mut settings_obj, base_top, "model");
        if let Some(env_obj) = settings_obj.get_mut("env").and_then(Value::as_object_mut) {
            let base_env = snapshot_section(&mut snap.baseline, "settings_env");
            for key in ENV_MODEL_KEYS {
                restore_key_from_baseline(env_obj, base_env, key);
            }
            if env_obj.is_empty()
                && !snap
                    .baseline
                    .get("had_env_object")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                settings_obj.remove("env");
            }
        }
        if settings_obj.is_empty() && snap.created_files.contains(&settings) {
            remove_file_if_exists(&settings)?;
        } else {
            let next_bytes = serialize_json_object(&settings_obj)?;
            atomic_write_private(&settings, Some(&prev_bytes), &next_bytes)?;
        }
    }

    if let (Some(prev_bytes), mut mcp_obj) = read_json_object(&mcp, false)? {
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
        if mcp_obj.is_empty() && snap.created_files.contains(&mcp) {
            remove_file_if_exists(&mcp)?;
        } else {
            let next_bytes = serialize_json_object(&mcp_obj)?;
            atomic_write_private(&mcp, Some(&prev_bytes), &next_bytes)?;
        }
    }

    AgentSnapshot::remove(env, AgentId::ClaudeCode)?;
    status(env, origin)
}

fn apply_model_patch(
    path: &PathBuf,
    settings_obj: &mut Map<String, Value>,
    baseline: &mut Value,
    spec: &GatewaySpec,
) -> Result<(), ConnectError> {
    if let Some(model) = &spec.default_model {
        let base_top = snapshot_section(baseline, "settings_top");
        record_baseline_key(base_top, settings_obj, "model");
        settings_obj.insert("model".to_string(), json!(model));

        if !baseline
            .as_object()
            .is_some_and(|b| b.contains_key("had_env_object"))
            && let Some(obj) = baseline.as_object_mut()
        {
            obj.insert(
                "had_env_object".to_string(),
                json!(settings_obj.contains_key("env")),
            );
        }

        let env_obj = ensure_object_field(settings_obj, "env", path)?;
        let base_env = snapshot_section(baseline, "settings_env");
        for key in ENV_MODEL_KEYS {
            record_baseline_key(base_env, env_obj, key);
        }

        env_obj.insert("ANTHROPIC_BASE_URL".to_string(), json!(spec.origin));
        env_obj.insert("ANTHROPIC_AUTH_TOKEN".to_string(), json!(spec.api_key));
        env_obj.remove("ANTHROPIC_API_KEY");
        env_obj.remove("ANTHROPIC_SMALL_FAST_MODEL");
        env_obj.remove("CLAUDE_CODE_USE_BEDROCK");
        env_obj.remove("CLAUDE_CODE_USE_VERTEX");
        env_obj.remove("CLAUDE_CODE_USE_FOUNDRY");
        let opus = spec.model_tiers.opus.as_deref().unwrap_or(model);
        let sonnet = spec.model_tiers.sonnet.as_deref().unwrap_or(model);
        let haiku = spec.model_tiers.haiku.as_deref().unwrap_or(model);
        env_obj.insert("ANTHROPIC_MODEL".to_string(), json!(model));
        env_obj.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".to_string(), json!(sonnet));
        env_obj.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".to_string(), json!(opus));
        env_obj.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".to_string(), json!(haiku));
    } else {
        let base_top = snapshot_section(baseline, "settings_top");
        restore_key_from_baseline(settings_obj, base_top, "model");
        if let Some(env_obj) = settings_obj.get_mut("env").and_then(Value::as_object_mut) {
            let base_env = snapshot_section(baseline, "settings_env");
            for key in ENV_MODEL_KEYS {
                restore_key_from_baseline(env_obj, base_env, key);
            }
            if env_obj.is_empty()
                && !baseline
                    .get("had_env_object")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                settings_obj.remove("env");
            }
        }
    }
    Ok(())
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
        servers.insert(
            id.clone(),
            json!({
                "type": "http",
                "url": format!("{}/mcp/{}", spec.origin, id),
                "headers": {
                    "Authorization": format!("Bearer {}", spec.api_key)
                }
            }),
        );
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
