use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value as TomlValue};

use crate::discovery::{find_binary, has_app_bundle};
use crate::snapshot::{
    AgentSnapshot, atomic_write_private, read_optional_utf8, remove_file_if_exists,
};
use crate::{
    AgentId, AgentView, ConnectEnv, ConnectError, ConnectPreview, GatewaySpec, ModelTiers,
    PreviewFile,
};

use super::{allow_malformed, path_list, snapshot_section};

const PROVIDER_ID: &str = "openlynx";

fn config_dir(env: &ConnectEnv) -> PathBuf {
    env.env_path("CODEX_HOME")
        .cloned()
        .unwrap_or_else(|| env.home_dir.join(".codex"))
}

fn config_path(env: &ConnectEnv) -> PathBuf {
    config_dir(env).join("config.toml")
}

fn auth_path(env: &ConnectEnv) -> PathBuf {
    config_dir(env).join("auth.json")
}

fn has_auth_login(env: &ConnectEnv) -> bool {
    let path = auth_path(env);
    std::fs::read_to_string(path)
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

fn read_toml(path: &Path) -> Result<(Option<Vec<u8>>, DocumentMut), ConnectError> {
    let Some((bytes, text)) = read_optional_utf8(path)? else {
        return Ok((None, DocumentMut::new()));
    };
    let doc = text
        .parse::<DocumentMut>()
        .map_err(|err| ConnectError::MalformedConfig {
            path: path.to_path_buf(),
            message: format!("invalid TOML: {err}"),
        })?;
    Ok((Some(bytes), doc))
}

pub(super) fn status(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let cfg = config_path(env);
    let binary = find_binary(env, "codex");
    let detected = binary.is_some()
        || config_dir(env).is_dir()
        || cfg.is_file()
        || has_app_bundle(env, "Codex.app");

    let snapshot = allow_malformed(AgentSnapshot::load(env, AgentId::Codex))?;
    let (_, doc) = allow_malformed(read_toml(&cfg))?;
    let expected_base = format!("{origin}/v1");

    let live_provider = doc.get("model_provider").and_then(Item::as_str);
    let live_base = doc
        .get("model_providers")
        .and_then(Item::as_table_like)
        .and_then(|t| t.get(PROVIDER_ID))
        .and_then(Item::as_table_like)
        .and_then(|t| t.get("base_url"))
        .and_then(Item::as_str)
        .map(|s| s.trim_end_matches('/'));
    let live_model = doc.get("model").and_then(Item::as_str).map(str::to_string);
    let live_mcps = doc.get("mcp_servers").and_then(Item::as_table_like);

    let (connected, current_key_id, current_model, synced_mcps) = match snapshot {
        Some(snap) => {
            let model_ok = snap.model.is_none()
                || (live_provider == Some(PROVIDER_ID)
                    && live_base == Some(expected_base.as_str()));
            let active_mcps: Vec<String> = snap
                .synced_mcps
                .into_iter()
                .filter(|id| live_mcps.is_some_and(|m| m.get(id).is_some()))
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
        id: AgentId::Codex,
        name: AgentId::Codex.display_name(),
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
    let prev_snap = AgentSnapshot::load(env, AgentId::Codex)?;
    let mut baseline = prev_snap
        .as_ref()
        .map(|s| s.baseline.clone())
        .unwrap_or_else(|| json!({}));
    let prev_mcps = prev_snap
        .as_ref()
        .map(|s| s.synced_mcps.as_slice())
        .unwrap_or(&[]);

    let (prev_bytes, mut doc) = read_toml(&cfg)?;
    apply_patch(env, &cfg, &mut doc, &mut baseline, prev_mcps, spec)?;

    Ok(ConnectPreview {
        agent: AgentId::Codex,
        files: vec![PreviewFile {
            path: cfg.display().to_string(),
            content: doc.to_string(),
            exists: prev_bytes.is_some(),
        }],
    })
}

pub(super) fn connect(env: &ConnectEnv, spec: &GatewaySpec) -> Result<AgentView, ConnectError> {
    let cfg = config_path(env);
    let prev_snap = AgentSnapshot::load(env, AgentId::Codex)?;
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

    let (prev_bytes, mut doc) = read_toml(&cfg)?;
    apply_patch(env, &cfg, &mut doc, &mut baseline, &prev_mcps, spec)?;

    if prev_bytes.is_none() && !created_files.contains(&cfg) {
        created_files.push(cfg.clone());
    }
    atomic_write_private(&cfg, prev_bytes.as_deref(), doc.to_string().as_bytes())?;

    let snapshot = AgentSnapshot {
        key_id: spec.key_id.clone(),
        model: spec.default_model.clone(),
        model_tiers: ModelTiers::default(),
        synced_mcps: spec.mcps.clone(),
        created_files,
        baseline,
    };
    snapshot.save(env, AgentId::Codex)?;
    status(env, &spec.origin)
}

pub(super) fn disconnect(env: &ConnectEnv, origin: &str) -> Result<AgentView, ConnectError> {
    let Some(mut snap) = AgentSnapshot::load(env, AgentId::Codex)? else {
        return status(env, origin);
    };
    let cfg = config_path(env);

    if let (Some(prev_bytes), mut doc) = read_toml(&cfg)? {
        restore_model_baseline(&mut doc, &mut snap.baseline);
        restore_mcp_baseline(&mut doc, &mut snap.baseline, &snap.synced_mcps);

        if doc.as_table().is_empty() && snap.created_files.contains(&cfg) {
            remove_file_if_exists(&cfg)?;
        } else {
            atomic_write_private(&cfg, Some(&prev_bytes), doc.to_string().as_bytes())?;
        }
    }

    AgentSnapshot::remove(env, AgentId::Codex)?;
    status(env, origin)
}

fn apply_patch(
    env: &ConnectEnv,
    path: &Path,
    doc: &mut DocumentMut,
    baseline: &mut Value,
    prev_mcps: &[String],
    spec: &GatewaySpec,
) -> Result<(), ConnectError> {
    if let Some(model) = &spec.default_model {
        record_toml_str_baseline(doc, baseline, "model_provider");
        record_toml_str_baseline(doc, baseline, "model");
        if !baseline
            .as_object()
            .is_some_and(|b| b.contains_key("provider_existed"))
        {
            let existed = doc
                .get("model_providers")
                .and_then(Item::as_table_like)
                .is_some_and(|t| t.get(PROVIDER_ID).is_some());
            if let Some(obj) = baseline.as_object_mut() {
                obj.insert("provider_existed".to_string(), json!(existed));
            }
        }

        put_top_str(doc, "model_provider", PROVIDER_ID);
        put_top_str(doc, "model", model);

        let providers = ensure_toml_table(doc, "model_providers", path, true)?;
        let mut table = Table::new();
        table.insert("name", toml_edit::value("OpenLynx"));
        table.insert("base_url", toml_edit::value(format!("{}/v1", spec.origin)));
        table.insert("wire_api", toml_edit::value("responses"));
        table.insert(
            "experimental_bearer_token",
            toml_edit::value(spec.api_key.as_str()),
        );
        if has_auth_login(env) {
            table.insert("requires_openai_auth", toml_edit::value(true));
        }
        providers.insert(PROVIDER_ID, Item::Table(table));
    } else {
        restore_model_baseline(doc, baseline);
    }

    // MCP servers
    for old_id in prev_mcps {
        if !spec.mcps.contains(old_id) {
            restore_single_mcp(doc, baseline, old_id);
        }
    }

    if !spec.mcps.is_empty() {
        let servers = ensure_toml_table(doc, "mcp_servers", path, true)?;
        let base_mcps = snapshot_section(baseline, "mcp_servers");
        for id in &spec.mcps {
            if !base_mcps.contains_key(id) {
                let raw = servers
                    .get(id)
                    .map(|item| item.to_string())
                    .map(Value::String)
                    .unwrap_or(Value::Null);
                base_mcps.insert(id.clone(), raw);
            }
            let mut tbl = Table::new();
            tbl.insert("url", toml_edit::value(format!("{}/mcp/{id}", spec.origin)));
            let mut headers = InlineTable::new();
            headers.insert(
                "Authorization",
                TomlValue::from(format!("Bearer {}", spec.api_key)),
            );
            tbl.insert("http_headers", Item::Value(TomlValue::InlineTable(headers)));
            servers.insert(id, Item::Table(tbl));
        }
    }

    prune_empty_table(doc, "mcp_servers");
    prune_empty_table(doc, "model_providers");
    Ok(())
}

fn record_toml_str_baseline(doc: &DocumentMut, baseline: &mut Value, key: &str) {
    let top = snapshot_section(baseline, "top");
    if !top.contains_key(key) {
        let prev = doc
            .get(key)
            .and_then(Item::as_str)
            .map(|s| Value::String(s.to_string()))
            .unwrap_or(Value::Null);
        top.insert(key.to_string(), prev);
    }
}

fn restore_top_str(doc: &mut DocumentMut, baseline: &mut Value, key: &str) {
    let top = snapshot_section(baseline, "top");
    if let Some(prev) = top.remove(key) {
        if let Some(s) = prev.as_str() {
            put_top_str(doc, key, s);
        } else {
            doc.as_table_mut().remove(key);
        }
    }
}

fn restore_model_baseline(doc: &mut DocumentMut, baseline: &mut Value) {
    restore_top_str(doc, baseline, "model_provider");
    restore_top_str(doc, baseline, "model");
    if let Some(providers) = doc
        .get_mut("model_providers")
        .and_then(Item::as_table_like_mut)
    {
        providers.remove(PROVIDER_ID);
    }
    prune_empty_table(doc, "model_providers");
}

fn restore_mcp_baseline(doc: &mut DocumentMut, baseline: &mut Value, synced_mcps: &[String]) {
    for id in synced_mcps {
        restore_single_mcp(doc, baseline, id);
    }
    prune_empty_table(doc, "mcp_servers");
}

fn restore_single_mcp(doc: &mut DocumentMut, baseline: &mut Value, id: &str) {
    let base_mcps = snapshot_section(baseline, "mcp_servers");
    let prev = base_mcps.remove(id);
    if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) {
        if let Some(Value::String(raw_toml)) = prev
            && let Ok(parsed) = format!("[entry]\n{raw_toml}").parse::<DocumentMut>()
            && let Some(item) = parsed.get("entry")
        {
            servers.insert(id, item.clone());
        } else {
            servers.remove(id);
        }
    }
}

fn put_top_str(doc: &mut DocumentMut, key: &str, value: &str) {
    match doc.get_mut(key) {
        Some(Item::Value(slot)) => {
            let decor = slot.decor().clone();
            *slot = TomlValue::from(value);
            *slot.decor_mut() = decor;
        }
        _ => {
            doc[key] = toml_edit::value(value);
        }
    }
}

fn ensure_toml_table<'a>(
    doc: &'a mut DocumentMut,
    key: &str,
    path: &Path,
    implicit: bool,
) -> Result<&'a mut dyn toml_edit::TableLike, ConnectError> {
    if !doc.contains_key(key) {
        let mut t = Table::new();
        t.set_implicit(implicit);
        doc.insert(key, Item::Table(t));
    }
    doc.get_mut(key)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| ConnectError::MalformedConfig {
            path: path.to_path_buf(),
            message: format!("expected '{key}' to be a TOML table"),
        })
}

fn prune_empty_table(doc: &mut DocumentMut, key: &str) {
    let is_empty = doc
        .get(key)
        .and_then(Item::as_table_like)
        .is_some_and(|t| t.is_empty());
    if is_empty {
        doc.as_table_mut().remove(key);
    }
}
