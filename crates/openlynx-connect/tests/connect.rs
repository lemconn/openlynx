use std::fs;
use std::path::Path;

use openlynx_connect::{
    AgentId, ConnectEnv, ConnectError, GatewaySpec, ModelTiers, connect_agent, disconnect_agent,
    get_agent, list_agents, preview_connect,
};
use serde_json::{Value, json};
use tempfile::TempDir;

fn setup_env() -> (TempDir, ConnectEnv) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let state = dir.path().join("state");
    fs::create_dir_all(&home).unwrap();
    let env = ConnectEnv::isolated(home, state);
    (dir, env)
}

fn make_executable(dir: &Path, name: &str) {
    let bin_dir = dir.join(".local/bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let bin = bin_dir.join(name);
    fs::write(&bin, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&bin, perms).unwrap();
    }
}

fn spec(model: Option<&str>, mcps: &[&str]) -> GatewaySpec {
    GatewaySpec {
        origin: "http://127.0.0.1:19530".to_string(),
        key_id: "default".to_string(),
        api_key: "sk-test-secret".to_string(),
        default_model: model.map(str::to_string),
        model_tiers: ModelTiers::default(),
        chat_models: vec!["gpt-5".to_string(), "claude-sonnet".to_string()],
        mcps: mcps.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn detects_binaries_and_lists_all_four_agents_in_order() {
    let (_tmp, env) = setup_env();
    make_executable(&env.home_dir, "claude");
    make_executable(&env.home_dir, "agy");

    let agents = list_agents(&env, "http://127.0.0.1:19530").unwrap();
    assert_eq!(agents.len(), 4);
    assert_eq!(
        agents.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![
            AgentId::ClaudeCode,
            AgentId::Codex,
            AgentId::Antigravity,
            AgentId::OpenCode
        ]
    );
    assert!(agents[0].detected);
    assert!(agents[0].binary_path.is_some());
    assert!(!agents[1].detected);
    assert!(agents[2].detected);
    assert!(!agents[3].detected);
}

#[test]
fn claude_code_connect_update_and_disconnect_preserves_user_fields() {
    let (_tmp, env) = setup_env();
    let claude_dir = env.home_dir.join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    let settings_path = claude_dir.join("settings.json");
    fs::write(
        &settings_path,
        serde_json::to_string_pretty(&json!({
            "hooks": { "Stop": [] },
            "model": "sonnet",
            "env": {
                "ANTHROPIC_API_KEY": "sk-old-xapi",
                "CLAUDE_CODE_USE_BEDROCK": "1",
                "CUSTOM_FLAG": "keep-me"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let claude_json = env.home_dir.join(".claude.json");
    fs::write(
        &claude_json,
        serde_json::to_string_pretty(&json!({
            "hasCompletedOnboarding": true,
            "mcpServers": {
                "user-local": { "command": "npx", "args": ["foo"] }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let preview = preview_connect(
        &env,
        AgentId::ClaudeCode,
        &GatewaySpec {
            api_key: "••••••••".to_string(),
            ..spec(Some("gpt-5"), &["github"])
        },
    )
    .unwrap();
    assert_eq!(preview.files.len(), 2);
    assert!(!preview.files[0].content.contains("sk-test-secret"));

    let view = connect_agent(&env, AgentId::ClaudeCode, &spec(Some("gpt-5"), &["github"])).unwrap();
    assert!(view.connected);
    assert_eq!(view.current_model.as_deref(), Some("gpt-5"));
    assert_eq!(view.synced_mcps, vec!["github"]);

    let live_settings: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(live_settings["hooks"], json!({ "Stop": [] }));
    assert_eq!(live_settings["model"], "gpt-5");
    assert_eq!(
        live_settings["env"]["ANTHROPIC_BASE_URL"],
        "http://127.0.0.1:19530"
    );
    assert_eq!(
        live_settings["env"]["ANTHROPIC_AUTH_TOKEN"],
        "sk-test-secret"
    );
    assert!(live_settings["env"].get("ANTHROPIC_API_KEY").is_none());
    assert!(
        live_settings["env"]
            .get("CLAUDE_CODE_USE_BEDROCK")
            .is_none()
    );
    assert_eq!(live_settings["env"]["CUSTOM_FLAG"], "keep-me");

    let live_mcp: Value = serde_json::from_str(&fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(live_mcp["hasCompletedOnboarding"], true);
    assert_eq!(live_mcp["mcpServers"]["user-local"]["command"], "npx");
    assert_eq!(live_mcp["mcpServers"]["github"]["type"], "http");
    assert_eq!(
        live_mcp["mcpServers"]["github"]["url"],
        "http://127.0.0.1:19530/mcp/github"
    );

    // Update: drop github MCP, add postgres MCP, change model.
    let updated = connect_agent(
        &env,
        AgentId::ClaudeCode,
        &spec(Some("claude-sonnet"), &["postgres"]),
    )
    .unwrap();
    assert_eq!(updated.current_model.as_deref(), Some("claude-sonnet"));
    assert_eq!(updated.synced_mcps, vec!["postgres"]);
    let live_mcp2: Value =
        serde_json::from_str(&fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert!(live_mcp2["mcpServers"].get("github").is_none());
    assert!(live_mcp2["mcpServers"].get("postgres").is_some());
    assert!(live_mcp2["mcpServers"].get("user-local").is_some());

    // Simulate user adding a post-connect custom field before disconnecting.
    let mut modified = live_settings;
    modified["env"]["USER_ADDED_LATER"] = json!("preserve");
    fs::write(
        &settings_path,
        serde_json::to_string_pretty(&modified).unwrap(),
    )
    .unwrap();

    let disconnected =
        disconnect_agent(&env, AgentId::ClaudeCode, "http://127.0.0.1:19530").unwrap();
    assert!(!disconnected.connected);
    let restored: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(restored["model"], "sonnet");
    assert_eq!(restored["env"]["ANTHROPIC_API_KEY"], "sk-old-xapi");
    assert_eq!(restored["env"]["CLAUDE_CODE_USE_BEDROCK"], "1");
    assert_eq!(restored["env"]["CUSTOM_FLAG"], "keep-me");
    assert_eq!(restored["env"]["USER_ADDED_LATER"], "preserve");
    assert!(restored["env"].get("ANTHROPIC_BASE_URL").is_none());
    assert!(restored["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());

    let restored_mcp: Value =
        serde_json::from_str(&fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert!(restored_mcp["mcpServers"].get("postgres").is_none());
    assert!(restored_mcp["mcpServers"].get("user-local").is_some());
}

#[test]
fn codex_preserves_comments_auth_json_and_unmanaged_mcps() {
    let (_tmp, env) = setup_env();
    let codex_dir = env.home_dir.join(".codex");
    fs::create_dir_all(&codex_dir).unwrap();
    let cfg_path = codex_dir.join("config.toml");
    let auth_path = codex_dir.join("auth.json");
    fs::write(&auth_path, r#"{"tokens":{"access":"official"}}"#).unwrap();
    fs::write(
        &cfg_path,
        "# Top comment\nmodel = \"o3\" # inline\n\n[mcp_servers.local]\ncommand = \"node\"\n",
    )
    .unwrap();

    let view = connect_agent(&env, AgentId::Codex, &spec(Some("gpt-5"), &["github"])).unwrap();
    assert!(view.connected);
    assert_eq!(view.current_model.as_deref(), Some("gpt-5"));

    let text = fs::read_to_string(&cfg_path).unwrap();
    assert!(text.contains("# Top comment"));
    assert!(text.contains("# inline"));
    assert!(text.contains("model_provider = \"openlynx\""));
    assert!(text.contains("requires_openai_auth = true"));
    assert!(text.contains("[mcp_servers.local]"));
    assert!(text.contains("http_headers = { Authorization = \"Bearer sk-test-secret\" }"));
    // Official auth.json untouched
    assert_eq!(
        fs::read_to_string(&auth_path).unwrap(),
        r#"{"tokens":{"access":"official"}}"#
    );

    let disc = disconnect_agent(&env, AgentId::Codex, "http://127.0.0.1:19530").unwrap();
    assert!(!disc.connected);
    let restored = fs::read_to_string(&cfg_path).unwrap();
    assert!(restored.contains("# Top comment"));
    assert!(restored.contains("model = \"o3\""));
    assert!(!restored.contains("openlynx"));
    assert!(restored.contains("[mcp_servers.local]"));
    assert!(!restored.contains("[mcp_servers.github]"));
}

#[test]
fn antigravity_handles_empty_mcp_file_and_restores_official_login() {
    let (_tmp, env) = setup_env();
    let cfg_dir = env.home_dir.join(".gemini/config");
    fs::create_dir_all(&cfg_dir).unwrap();
    let mcp_path = cfg_dir.join("mcp_config.json");
    // Antigravity creates a 0-byte mcp_config.json on first launch.
    fs::write(&mcp_path, "").unwrap();

    let view = connect_agent(
        &env,
        AgentId::Antigravity,
        &spec(Some("gpt-5"), &["github"]),
    )
    .unwrap();
    assert!(view.connected);

    let gw: Value =
        serde_json::from_str(&fs::read_to_string(cfg_dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(gw["gateway"]["enabled"], true);
    assert_eq!(gw["gateway"]["wireProtocol"], "genai");
    assert_eq!(
        gw["gateway"]["customHeaders"]["x-goog-api-key"],
        "sk-test-secret"
    );
    assert_eq!(gw["models"]["defaultModelId"], "gpt-5");
    assert_eq!(gw["models"]["list"].as_array().unwrap().len(), 2);

    let mcp: Value = serde_json::from_str(&fs::read_to_string(&mcp_path).unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["github"]["disabled"], false);
    assert_eq!(
        mcp["mcpServers"]["github"]["url"],
        "http://127.0.0.1:19530/mcp/github"
    );

    let disc = disconnect_agent(&env, AgentId::Antigravity, "http://127.0.0.1:19530").unwrap();
    assert!(!disc.connected);
    // config.json was newly created by OpenLynx and is now empty, so it should be removed.
    assert!(!cfg_dir.join("config.json").exists());
}

#[test]
fn opencode_parses_jsonc_and_cleans_up_on_disconnect() {
    let (_tmp, env) = setup_env();
    let oc_dir = env.home_dir.join(".config/opencode");
    fs::create_dir_all(&oc_dir).unwrap();
    let jsonc_path = oc_dir.join("opencode.jsonc");
    fs::write(
        &jsonc_path,
        r#"{
  // user comment
  "theme": "dark",
  "provider": {
    "other": { "name": "Other" },
  },
}"#,
    )
    .unwrap();

    let view = connect_agent(&env, AgentId::OpenCode, &spec(Some("gpt-5"), &["github"])).unwrap();
    assert!(view.connected);
    assert_eq!(view.current_model.as_deref(), Some("gpt-5"));

    let written: Value = serde_json::from_str(&fs::read_to_string(&jsonc_path).unwrap()).unwrap();
    assert_eq!(written["theme"], "dark");
    assert_eq!(written["model"], "openlynx/gpt-5");
    assert_eq!(written["provider"]["other"]["name"], "Other");
    assert_eq!(
        written["provider"]["openlynx"]["options"]["baseURL"],
        "http://127.0.0.1:19530/v1"
    );
    assert_eq!(written["mcp"]["github"]["type"], "remote");
    assert_eq!(written["mcp"]["github"]["enabled"], true);

    let disc = disconnect_agent(&env, AgentId::OpenCode, "http://127.0.0.1:19530").unwrap();
    assert!(!disc.connected);
    let restored: Value = serde_json::from_str(&fs::read_to_string(&jsonc_path).unwrap()).unwrap();
    assert_eq!(restored["theme"], "dark");
    assert!(restored.get("model").is_none());
    assert!(restored["provider"].get("openlynx").is_none());
    assert_eq!(restored["provider"]["other"]["name"], "Other");
    assert!(restored.get("mcp").is_none());
}

#[test]
fn rejects_malformed_config_without_overwriting() {
    let (_tmp, env) = setup_env();
    let codex_dir = env.home_dir.join(".codex");
    fs::create_dir_all(&codex_dir).unwrap();
    let cfg_path = codex_dir.join("config.toml");
    fs::write(&cfg_path, "invalid = [unclosed\n").unwrap();

    let err = connect_agent(&env, AgentId::Codex, &spec(Some("gpt-5"), &[])).unwrap_err();
    assert!(matches!(err, ConnectError::MalformedConfig { .. }));
    assert_eq!(
        fs::read_to_string(&cfg_path).unwrap(),
        "invalid = [unclosed\n"
    );

    let agents = list_agents(&env, "http://127.0.0.1:19530").unwrap();
    let codex = agents.iter().find(|a| a.id == AgentId::Codex).unwrap();
    assert!(codex.detected);
    assert!(!codex.connected);

    let view = get_agent(&env, AgentId::ClaudeCode, "http://127.0.0.1:19530").unwrap();
    assert!(!view.connected);
}

#[test]
fn refuses_uninstalled_agent_without_creating_directories() {
    let (_tmp, env) = setup_env();
    for id in [AgentId::Codex, AgentId::OpenCode] {
        let preview_err = preview_connect(&env, id, &spec(Some("gpt-5"), &[])).unwrap_err();
        assert!(matches!(preview_err, ConnectError::NotInstalled(_)));
        let connect_err = connect_agent(&env, id, &spec(Some("gpt-5"), &[])).unwrap_err();
        assert!(matches!(connect_err, ConnectError::NotInstalled(_)));
    }
    assert!(!env.home_dir.join(".codex").exists());
    assert!(!env.home_dir.join(".config/opencode").exists());
}

#[test]
fn claude_code_supports_per_tier_models_and_restores_small_fast() {
    let (_tmp, env) = setup_env();
    let claude_dir = env.home_dir.join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    let settings_path = claude_dir.join("settings.json");
    fs::write(
        &settings_path,
        serde_json::to_string_pretty(&json!({
            "env": {
                "ANTHROPIC_SMALL_FAST_MODEL": "claude-3-5-haiku-latest",
                "CUSTOM": "keep"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let tiered = GatewaySpec {
        model_tiers: ModelTiers {
            opus: Some("claude-opus".to_string()),
            sonnet: None,
            haiku: Some("deepseek-flash".to_string()),
        },
        ..spec(Some("claude-sonnet"), &[])
    };
    let view = connect_agent(&env, AgentId::ClaudeCode, &tiered).unwrap();
    assert!(view.connected);
    assert_eq!(view.current_model.as_deref(), Some("claude-sonnet"));
    assert_eq!(
        view.current_model_tiers,
        Some(ModelTiers {
            opus: Some("claude-opus".to_string()),
            sonnet: None,
            haiku: Some("deepseek-flash".to_string()),
        })
    );

    let live: Value = serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(live["env"]["ANTHROPIC_MODEL"], "claude-sonnet");
    assert_eq!(live["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "claude-opus");
    assert_eq!(
        live["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"],
        "claude-sonnet"
    );
    assert_eq!(
        live["env"]["ANTHROPIC_DEFAULT_HAIKU_MODEL"],
        "deepseek-flash"
    );
    assert!(live["env"].get("ANTHROPIC_SMALL_FAST_MODEL").is_none());

    // Updating back to all inherited clears current_model_tiers
    let inherited = spec(Some("claude-sonnet"), &[]);
    let updated = connect_agent(&env, AgentId::ClaudeCode, &inherited).unwrap();
    assert_eq!(updated.current_model_tiers, None);

    // Disconnecting restores original ANTHROPIC_SMALL_FAST_MODEL
    let disconnected =
        disconnect_agent(&env, AgentId::ClaudeCode, "http://127.0.0.1:19530").unwrap();
    assert!(!disconnected.connected);
    let restored: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(
        restored["env"]["ANTHROPIC_SMALL_FAST_MODEL"],
        "claude-3-5-haiku-latest"
    );
    assert_eq!(restored["env"]["CUSTOM"], "keep");
    assert!(
        restored["env"]
            .get("ANTHROPIC_DEFAULT_OPUS_MODEL")
            .is_none()
    );
}
