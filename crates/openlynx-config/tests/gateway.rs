use openlynx_config::gateway::{
    Compiled, Config, MAX_CONFIG_BYTES, Mcp, Model, Provider, StoredConfig, accepts_catalog_model,
    validate_client_key,
};

const CUSTOM: &str =
    "models: [{id: openlynx/team/model, api_base: env.ENDPOINT, api_key: env.UPSTREAM}]";

#[test]
fn documented_example_compiles_offline() {
    let example = include_str!("../../../docs/standalone/openlynx.yaml");
    let config = Config::from_yaml_with(example, |name| {
        Some(match name {
            "MY_CHAT_ENDPOINT" => "https://example.org/v1/responses".into(),
            _ => format!("value-for-{name}"),
        })
    })
    .unwrap()
    .compile(|| panic!("the example configures a client key"))
    .unwrap();
    assert_eq!(
        config
            .llm
            .models
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["deepseek-flash", "my-chat"]
    );
    assert_eq!(config.mcp.servers["docs"].allowed_tools, ["search"]);
}

fn load(yaml: &str) -> anyhow::Result<Compiled> {
    Config::from_yaml_with(yaml, |name| match name {
        "ENDPOINT" => Some("http://localhost:4321/prefix/messages?version=2".into()),
        "UPSTREAM" => Some("test-upstream".into()),
        _ => None,
    })?
    .compile(|| Ok("test-local-default".into()))
}

#[test]
fn minimal_custom_gateway_uses_one_target_and_a_separate_client_key() {
    let config = load(CUSTOM).unwrap();
    let model = &config.llm.models["team/model"];
    assert_eq!(model.backends.len(), 1);
    assert_eq!(model.backends[0].upstream_model, "team/model");
    let provider = &config.llm.providers[&model.backends[0].provider];
    assert_eq!(
        provider.endpoints[0].api(),
        openlynx_model::config::Api::Messages
    );
    assert_eq!(provider.base_url, "http://localhost:4321");
    assert_eq!(
        String::from(provider.endpoints[0].clone()),
        "/prefix/messages?version=2"
    );
    assert!(config.keys.authenticate("test-upstream").is_err());
    assert!(config.keys.authenticate("test-local-default").is_ok());
}

#[test]
fn named_models_share_one_custom_upstream_and_keep_their_own_model_names() {
    let config = load(
        "providers:
  - {id: local-lab, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
models: [{id: local-lab/alpha}, {id: local-lab/team/beta}]",
    )
    .unwrap();
    assert_eq!(config.llm.providers.len(), 1);
    let provider = &config.llm.providers["local-lab"];
    assert_eq!(
        provider.endpoints[0].api(),
        openlynx_model::config::Api::Messages
    );
    assert_eq!(provider.api_key.as_deref(), Some("test-upstream"));
    assert_eq!(
        String::from(provider.endpoints[0].clone()),
        "/prefix/messages?version=2"
    );
    for name in ["alpha", "team/beta"] {
        let backend = &config.llm.models[name].backends[0];
        assert_eq!(backend.provider, "local-lab");
        assert_eq!(backend.upstream_model, name);
    }
}

#[test]
fn custom_provider_display_names_are_independent_of_routing_ids() {
    let yaml = "providers:
  - {id: east, name: 实验室网关, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
  - {id: west, name: 实验室网关, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
models: [{id: east/team/chat}, {id: west/fast}]";
    for config in [yaml.to_owned(), yaml.replace(", name: 实验室网关", "")] {
        let compiled = load(&config).unwrap();
        assert_eq!(compiled.llm.providers.len(), 2);
        for (model, provider) in [("team/chat", "east"), ("fast", "west")] {
            let backend = &compiled.llm.models[model].backends[0];
            assert_eq!(backend.provider, provider);
            assert_eq!(backend.upstream_model, model);
        }
    }
    let builtin = "providers: [{id: openai, name: Other, api_key: key}]\nmodels: [{id: openai/m}]";
    assert!(
        load(builtin)
            .err()
            .unwrap()
            .to_string()
            .contains("custom providers")
    );
}

#[test]
fn custom_providers_validate_ids_destinations_and_credential_overrides() {
    let valid =
        "providers: [{id: lab, api_base: env.ENDPOINT, api_key: key}]\nmodels: [{id: lab/m}]";
    for id in [
        "openlynx",
        "openai",
        "lab/another",
        "Lab",
        "..",
        "two ids",
        "",
    ] {
        assert!(
            load(
                &valid
                    .replace("id: lab,", &format!("id: '{id}',"))
                    .replace("lab/m", &format!("{id}/m"))
            )
            .is_err(),
            "{id}"
        );
    }
    for replacement in [
        "api_base: https://example.test/v1",
        "api_base: env.ENDPOINT, auth: {type: bearer}",
    ] {
        assert!(
            load(&valid.replace("api_base: env.ENDPOINT", replacement)).is_err(),
            "{replacement}"
        );
    }
    assert!(load("providers: [{id: openai, api_key: key, auth: {type: bearer}}]\nmodels: [{id: openai/m}]").is_err());
    assert!(load(&valid.replace("id: lab/m", "id: lab/m, api_key: second")).is_err());
    assert!(load(&valid.replace("id: lab/m", "id: lab/m, api_base: env.ENDPOINT")).is_err());
}

#[test]
fn named_gemini_template_uses_and_validates_each_model_id() {
    let yaml = "providers: [{id: lab, api_base: 'https://example.test/v1beta/models/{model}:generateContent', api_key: key}]
models: [{id: lab/fast}, {id: lab/models/large}]";
    let config = load(yaml).unwrap();
    assert!(config.llm.providers["lab"].endpoints[0].uses_backend_model());
    assert!(load(&yaml.replace("lab/models/large", "lab/team/large")).is_err());
}

#[test]
fn personal_mcp_services_share_client_keys_and_keep_their_own_tools() {
    let mcps = "mcps:
  - {id: search, url: 'https://tools.example/mcp', api_key: env.UPSTREAM, allowed_tools: [find]}
  - {id: docs, url: 'https://tools.example/mcp', allowed_tools: [read]}";
    for (yaml, model_count) in [(mcps.to_owned(), 0), (format!("{CUSTOM}\n{mcps}"), 1)] {
        let compiled = load(&yaml).unwrap();
        assert_eq!(compiled.llm.models.len(), model_count);
        assert!(compiled.llm_policies.require_client_key);
        let subject = compiled.keys.authenticate("test-local-default").unwrap();
        assert!(compiled.keys.authenticate("test-upstream").is_err());
        let services = compiled.mcp.servers;
        let search = &services["search"];
        assert_eq!(search.url.as_deref(), Some("https://tools.example/mcp"));
        assert_eq!(search.bearer_token.as_deref(), Some("test-upstream"));
        assert_eq!(search.allowed_tools, ["find"]);
        assert_eq!(search.subjects, [subject.id.as_str()]);
        let docs = &services["docs"];
        assert!(docs.bearer_token.is_none());
        assert_eq!(docs.allowed_tools, ["read"]);
        assert_eq!(docs.subjects, search.subjects);
    }
}

#[test]
fn invalid_personal_mcp_resources_fail_before_creating_a_client_key() {
    for (yaml, reason) in [
        ("{}", "at least one"),
        ("models: []\nmcps: []", "at least one"),
        ("mcps: [{id: s, allowed_tools: [read]}]", "url"),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp'}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: []}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: ['*']}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: [read, read]}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s/bad, url: 'https://example.test/mcp', allowed_tools: [read]}]",
            "ID",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp?key=private-marker', allowed_tools: [read]}]",
            "URL",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', api_key: 'private-marker token', allowed_tools: [read]}]",
            "token",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', api_key: env.MISSING, allowed_tools: [read]}]",
            "MISSING",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: [a]}, {id: s, url: 'https://example.test/mcp', allowed_tools: [b]}]",
            "duplicate MCP",
        ),
    ] {
        let err = Config::from_yaml_with(yaml, |_| None)
            .and_then(|config| config.compile(|| panic!("invalid resources must not create a key")))
            .err()
            .expect("invalid MCP configuration");
        let message = err.to_string();
        assert!(message.contains(reason), "expected {reason}: {message}");
        assert!(!message.contains("private-marker"));
    }
}

#[test]
fn file_errors_are_actionable_and_never_include_key_values() {
    for (yaml, expected) in [
        ("models: [{id: m, api_key: test-private-key}]", "api_base"),
        (
            "models: [{id: m, api_base: https://example.org/messages}]",
            "api_key",
        ),
        (
            "models: [{id: m, api_base: https://example.org, api_key: test-private-key}]",
            "api_base",
        ),
        ("models: [{id: m, api_key: env.MISSING}]", "MISSING"),
        (
            "models: [{id: m, api_key: env.1wrong}]",
            "environment variable reference",
        ),
        ("models: [{id: deepseek/m}]", "undeclared provider"),
        (
            "providers: [{id: other, api_key: test-private-key}]\nmodels: [{id: other/m}]",
            "custom provider requires api_base",
        ),
        (
            "providers: [{id: deepseek, api_key: test-private-key}]\nmodels: [{id: deepseek/m}, {id: openlynx/m}]",
            "duplicate public model name",
        ),
        (
            "models: [{id: m, api_base: https://example.org/messages, api_key: test-private-key}, {id: openlynx/m}]",
            "duplicate public model name",
        ),
        (
            "models: [{id: m, unknown: test-private-key}]",
            "configuration",
        ),
    ] {
        let error = load(yaml)
            .err()
            .expect("configuration must fail")
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("test-private-key"));
    }
}

#[test]
fn explicit_upstream_urls_reject_credentials_fragments_and_incomplete_paths() {
    for url in [
        "ftp://example.test/messages",
        "https://user:private@example.test/messages",
        "https:///messages",
        "https://example.test/v1",
        "https://example.test/messages#private",
        "https://example.test/xresponses",
        "https://example.test:0/messages",
        "https://example.test/v1beta/models/:generateContent",
        "https://example.test/v1beta/models/m%2Fnext:generateContent",
        "https://example.test/v1beta/models/m:streamGenerateContent",
        "https://example.test/v1beta/models/m:generateContent?%61lt=sse",
    ] {
        let err = openlynx_model::config::EndpointPath::split_url(url)
            .err()
            .expect("invalid URL");
        assert!(!err.to_string().contains("private"));
    }
}

#[test]
fn gemini_catalog_uses_a_valid_backend_name_and_custom_urls_pin_the_target() {
    for name in ["..", "org/model", "m%2Fnext", "m?alt=sse"] {
        let id = format!("google/{name}");
        let config = Config::from_model(id, None, |_| Some("upstream-key".into())).unwrap();
        assert!(
            config.compile(|| Ok("client-key".into())).is_err(),
            "{name}"
        );
    }
    let yaml = "models: [{id: openlynx/team/alias, api_base: 'https://example.test/models/fixed:generateContent', api_key: key}]";
    assert!(load(yaml).is_ok());
    for template in ["{model}", "%7Bmodel%7D"] {
        let err = load(&yaml.replace("models/fixed:", &format!("models/{template}:")))
            .err()
            .unwrap();
        assert!(err.to_string().contains("upstream model"));
    }
}

#[test]
fn structural_errors_locate_the_field_without_quoting_secrets() {
    for (yaml, path, reason) in [
        (
            "providers: [{id: deepseek}]\nmodels: []",
            "providers[0]",
            "missing field `api_key`",
        ),
        (
            "models: [{id: m, api_kee: top-secret}]",
            "models[0]",
            "unknown field",
        ),
        (
            "models: []\nkeys: top-secret",
            "keys",
            "unexpected value type",
        ),
    ] {
        let error = Config::from_yaml(yaml).err().unwrap().to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
        assert!(!error.contains("top-secret"));
    }
}

#[test]
fn explicit_client_keys_are_all_validated_without_accessing_the_default_file() {
    let config = format!("{CUSTOM}\nkeys: [{{id: one, key: first}}, {{id: two, key: second}}]");
    let compiled = load(&config).unwrap();
    for key in ["first", "second"] {
        assert!(compiled.keys.authenticate(key).is_ok());
    }
    assert!(compiled.keys.authenticate("test-local-default").is_err());
    for keys in [
        "[{id: one, key: ''}]",
        "[{id: one, key: env.MISSING}]",
        "[{id: one, key: a}, {id: one, key: b}]",
        "[{id: one, key: a}, {id: two, key: a}]",
        "null",
    ] {
        assert!(
            load(&format!("{CUSTOM}\nkeys: {keys}")).is_err(),
            "accepted {keys}"
        );
    }
}

#[test]
fn quick_models_compile_to_the_same_gateway_as_yaml() {
    let endpoint = "https://custom.example/v1/messages?version=2";
    for (id, api_base, expected_env, config) in [
        ("deepseek/team/future", None, "DEEPSEEK_API_KEY",
            "providers: [{id: deepseek, api_key: upstream-key}]\nmodels: [{id: deepseek/team/future}]".to_owned()),
        ("openlynx/team/future", Some(endpoint), "OPENLYNX_API_KEY",
            format!("models: [{{id: openlynx/team/future, api_base: '{endpoint}', api_key: upstream-key}}]")),
        ("plain", Some(endpoint), "OPENLYNX_API_KEY",
            format!("models: [{{id: plain, api_base: '{endpoint}', api_key: upstream-key}}]")),
    ] {
        let quick = Config::from_model(id.into(), api_base.map(str::to_owned), |name| {
            assert_eq!(name, expected_env);
            Some("upstream-key".into())
        }).unwrap().compile(|| Ok("test-local-default".into())).unwrap();
        let file = load(&config).unwrap();
        assert_eq!(serde_json::to_value(&quick.llm).unwrap(), serde_json::to_value(&file.llm).unwrap());
        assert!(quick.llm_policies.require_client_key);
        assert!(quick.keys.authenticate("test-local-default").is_ok());
        assert!(quick.keys.authenticate("upstream-key").is_err());
    }
}

#[test]
fn quick_model_errors_reject_invalid_sources_and_never_substitute_a_different_key() {
    for (id, api_base, expected) in [
        ("model", None, "--api-base"),
        ("openlynx/model", None, "--api-base"),
        (
            "deepseek/model",
            Some("https://another.example/messages"),
            "--api-base",
        ),
        (
            "other/model",
            Some("https://other.example/messages"),
            "unknown",
        ),
        ("deepseek/", None, "invalid model ID"),
        ("/model", None, "invalid model ID"),
    ] {
        let err = Config::from_model(id.into(), api_base.map(str::to_owned), |_| {
            panic!("invalid input should not look up credentials")
        })
        .err()
        .unwrap();
        assert!(err.to_string().contains(expected), "{err}");
    }
    for value in [None, Some(String::new())] {
        let err = Config::from_model("deepseek/m".into(), None, |name| {
            if name == "DEEPSEEK_API_KEY" {
                value
            } else {
                Some("unrelated-secret".into())
            }
        })
        .err()
        .unwrap();
        assert!(err.to_string().contains("DEEPSEEK_API_KEY"));
        assert!(!err.to_string().contains("unrelated-secret"));
    }
    let err = Config::from_model(
        "m".into(),
        Some("https://example.org/messages".into()),
        |_| None,
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("OPENLYNX_API_KEY"));
}

#[test]
fn builtin_models_use_the_catalog_key_and_resolve_workload_and_apis() {
    use openlynx_model::Workload::{Chat, Decision, Embedding};
    for provider in openlynx_provider::PROVIDERS {
        let variable = provider.key_env.expect("built-in provider key_env");
        let id = format!("{}/future-model", provider.id);
        let api_base = match provider.endpoint_mode {
            openlynx_provider::EndpointMode::Fixed => None,
            openlynx_provider::EndpointMode::Required => {
                assert!(
                    Config::from_model(id.clone(), None, |_| Some("vendor-secret".into())).is_err(),
                    "required endpoint provider {} must reject missing --api-base",
                    provider.id
                );
                Some("https://demo.services.ai.azure.com".into())
            }
            openlynx_provider::EndpointMode::Optional => None,
        };
        let config = Config::from_model(id.clone(), api_base, |name| {
            assert_eq!(name, variable);
            Some("vendor-secret".into())
        })
        .unwrap()
        .compile(|| Ok("client-key".into()))
        .unwrap();
        let (_, public) = id.split_once('/').unwrap();
        let model = &config.llm.models[public];
        let expected_workload = if provider.id == "typesafe" {
            Decision
        } else {
            Chat
        };
        assert_eq!(
            model.workload, expected_workload,
            "provider {}",
            provider.id
        );
        assert_eq!(model.backends[0].upstream_model, public);
        assert!(model.backends[0].apis.is_empty());
        if provider.id == "azure" {
            assert_eq!(
                config.llm.providers["azure"].auth,
                openlynx_model::config::UpstreamAuth::AzureApiKey
            );
        }
    }

    // Built-in catalog embedding, decision & per-model API filtering
    let yaml = "providers:
  - {id: openai, api_key: openai-key}
  - {id: anthropic, api_key: anthropic-key}
  - {id: google, api_key: google-key}
  - {id: typesafe, api_key: typesafe-key}
  - {id: vendor, api_base: https://api.vendor.test/v1/decisions, apis: [systemone, chat-completions], api_key: vendor-key}
models:
  - {id: openai/text-embedding-3-small}
  - {id: openai/gpt-5.2-pro}
  - {id: openai/gpt-5-search-api}
  - {id: openai/gpt-6-luna}
  - {id: openai/gpt-6-luna, alias: luna-decision, type: decision}
  - {id: openai/custom-embed, type: embedding}
  - {id: anthropic/claude-sonnet-4-6}
  - {id: google/gemini-decision-1}
  - {id: typesafe/jev-latest}
  - {id: vendor/jev-custom, type: decision}";
    let compiled = load(yaml).unwrap();
    assert_eq!(
        compiled.llm.models["text-embedding-3-small"].workload,
        Embedding
    );
    assert_eq!(compiled.llm.models["custom-embed"].workload, Embedding);
    assert_eq!(
        compiled.llm.models["gpt-5.2-pro"].backends[0].apis,
        vec![openlynx_model::config::Api::Responses]
    );
    assert_eq!(
        compiled.llm.models["gpt-5-search-api"].backends[0].apis,
        vec![openlynx_model::config::Api::ChatCompletions]
    );
    assert_eq!(compiled.llm.models["gpt-6-luna"].workload, Chat);
    assert_eq!(compiled.llm.models["luna-decision"].workload, Decision);
    assert!(
        compiled.llm.models["luna-decision"].backends[0]
            .apis
            .is_empty()
    );
    assert_eq!(compiled.llm.models["claude-sonnet-4-6"].workload, Chat);
    assert_eq!(compiled.llm.models["gemini-decision-1"].workload, Decision);
    assert!(
        compiled.llm.models["gemini-decision-1"].backends[0]
            .apis
            .is_empty()
    );
    assert_eq!(compiled.llm.models["jev-latest"].workload, Decision);
    assert_eq!(compiled.llm.models["jev-custom"].workload, Decision);
    assert!(
        compiled.llm.models["jev-custom"].backends[0]
            .apis
            .is_empty()
    );
    let vendor_endpoints = &compiled.llm.providers["vendor"].endpoints;
    assert_eq!(
        vendor_endpoints[0].api(),
        openlynx_model::config::Api::SystemOne
    );
    assert_eq!(
        vendor_endpoints[1].api(),
        openlynx_model::config::Api::ChatCompletions
    );

    // Conflicting explicit type on Anthropic, inline endpoint, or decision on chat endpoint fails
    assert!(
        load(
            "providers: [{id: anthropic, api_key: k}]\nmodels: [{id: anthropic/c, type: embedding}]"
        )
        .is_err()
    );
    assert!(
        load(
            "providers: [{id: anthropic, api_key: k}]\nmodels: [{id: anthropic/c, type: decision}]"
        )
        .is_err()
    );
    assert!(
        load("models: [{id: openlynx/c, type: embedding, api_base: https://example.test/v1/chat/completions, api_key: k}]").is_err()
    );
    assert!(
        load("models: [{id: openlynx/c, type: decision, api_base: https://example.test/v1/chat/completions, api_key: k}]").is_err()
    );
}

#[test]
fn custom_provider_supports_multiple_apis_with_shared_base_and_query() {
    let compiled = load(
        "providers:
  - id: custom-lab
    api_base: https://api.example.test/v1/chat/completions?api-version=2
    apis: [chat-completions, responses, embeddings]
    api_key: lab-key
models:
  - {id: custom-lab/chat-model}
  - {id: custom-lab/embed-model, type: embedding}",
    )
    .unwrap();
    let endpoints: Vec<String> = compiled.llm.providers["custom-lab"]
        .endpoints
        .iter()
        .map(|e| {
            serde_json::to_value(e)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(
        endpoints,
        vec![
            "/v1/chat/completions?api-version=2",
            "/v1/responses?api-version=2",
            "/v1/embeddings?api-version=2",
        ]
    );
    assert_eq!(
        compiled.llm.models["chat-model"].workload,
        openlynx_model::Workload::Chat
    );
    assert_eq!(
        compiled.llm.models["embed-model"].workload,
        openlynx_model::Workload::Embedding
    );

    // Primary api must match api_base and duplicates are rejected
    assert!(
        load("providers: [{id: c, api_base: https://api.example.test/v1/chat/completions, apis: [responses, chat-completions], api_key: k}]\nmodels: [{id: c/m}]").is_err()
    );
    assert!(
        load("providers: [{id: c, api_base: https://api.example.test/v1/chat/completions, apis: [chat-completions, chat-completions], api_key: k}]\nmodels: [{id: c/m}]").is_err()
    );
}

fn stored_gateway() -> StoredConfig {
    StoredConfig {
        keys: [("first".into(), "client-key".into())].into(),
        ..Default::default()
    }
}

#[test]
fn catalog_suggestions_fit_the_configured_provider_and_console_resource_id() {
    let mut cases: Vec<(&str, String, bool)> = Vec::new();
    if openlynx_provider::find("google").is_some() {
        cases.extend([
            ("google", "gemini-2.5-flash".into(), true),
            ("google", "models/gemini-2.5-flash".into(), true),
            ("google", "team/gemini".into(), false),
            ("google", "models/models/gemini".into(), false),
        ]);
    }
    let other = openlynx_provider::PROVIDERS
        .iter()
        .copied()
        .find(|p| p.id != "google")
        .unwrap_or(openlynx_provider::PROVIDERS[0]);
    let remaining = 2048 - (other.id.len() + 1);
    let exact_limit = format!(
        "{}{}",
        "界".repeat(remaining / 3),
        "a".repeat(remaining % 3)
    );
    let over_limit = format!("{exact_limit}x");
    cases.extend([
        (other.id, "~team/内测 v1:free".into(), true),
        (other.id, exact_limit, true),
        (other.id, over_limit, false),
    ]);
    for (provider, model, expected) in cases {
        assert_eq!(
            accepts_catalog_model(provider, &model),
            expected,
            "{provider}/{model}"
        );
        let mut stored = stored_gateway();
        stored.providers.push(Provider {
            id: provider.into(),
            name: None,
            api_key: "upstream-key".into(),
            api_base: None,
            apis: Vec::new(),
        });
        stored.models.push(Model {
            id: format!("{provider}/{model}"),
            alias: None,
            r#type: None,
            api_base: None,
            api_key: None,
        });
        assert_eq!(stored.compile().is_ok(), expected, "{provider}/{model}");
    }
}

fn assert_console_error(stored: &StoredConfig, reason: &str) {
    let message = stored
        .compile_for_console()
        .err()
        .expect("invalid snapshot");
    assert!(message.contains(reason), "expected {reason}, got {message}");
    assert!(!message.contains("private-marker"));
}

#[test]
fn console_errors_explain_invalid_routes_without_echoing_keys_urls_or_model_names() {
    let mut stored = stored_gateway();
    let custom = Model {
        id: "private-marker".into(),
        alias: None,
        r#type: None,
        api_base: Some("https://example.test/messages".into()),
        api_key: Some("private-marker".into()),
    };
    stored.models = vec![
        custom.clone(),
        Model {
            id: "openlynx/private-marker".into(),
            ..custom
        },
    ];
    assert_console_error(&stored, "duplicate public model name");
    stored.models.truncate(1);
    for url in [
        "https://user:private-marker@example.test/messages",
        "https://example.test/unsupported?token=private-marker",
    ] {
        stored.models[0].api_base = Some(url.into());
        assert_console_error(&stored, "api_base");
    }
    stored.models[0].api_base = None;
    assert_console_error(&stored, "requires api_base");
    stored.models[0] = Model {
        id: "deepseek/private-marker".into(),
        alias: None,
        r#type: None,
        api_base: None,
        api_key: None,
    };
    assert_console_error(&stored, "undeclared provider");
    stored.providers.push(Provider {
        id: "private-marker".into(),
        name: None,
        api_key: "private-marker".into(),
        api_base: None,
        apis: Vec::new(),
    });
    assert_console_error(&stored, "custom provider requires api_base");
}

#[test]
fn stored_ids_fit_in_console_item_paths() {
    let mut stored = stored_gateway();
    stored.keys = [("é".repeat(1024), "client-key".into())].into();
    assert!(stored.compile_for_console().is_ok());
    for id in ["", ".", "..", "bad\u{0085}id", &"é".repeat(1025)] {
        stored.keys = [(id.into(), "client-key".into())].into();
        assert_console_error(&stored, "2048 bytes");
        assert!(stored.compile().is_err());
    }
    stored = stored_gateway();
    stored.providers.push(Provider {
        id: ".".into(),
        name: None,
        api_key: "key".into(),
        api_base: None,
        apis: Vec::new(),
    });
    assert_console_error(&stored, "2048 bytes");
    stored.providers.clear();
    stored.mcps.push(Mcp {
        id: "..".into(),
        transport: None,
        url: Some("https://example.test/mcp".into()),
        api_key: None,
        command: None,
        args: Vec::new(),
        env: Default::default(),
        cwd: None,
        allowed_tools: vec!["find".into()],
    });
    assert_console_error(&stored, "2048 bytes");
    stored.mcps.clear();
    stored.models.push(Model {
        id: ".".into(),
        alias: None,
        r#type: None,
        api_base: Some("https://example.test/messages".into()),
        api_key: Some("key".into()),
    });
    assert_console_error(&stored, "2048 bytes");
    assert!(
        load("models: [{id: '.', api_base: https://example.test/messages, api_key: key}]").is_ok()
    );
}

#[test]
fn stored_empty_gateway_requires_at_least_one_valid_key() {
    let mut stored = stored_gateway();
    let compiled = stored.compile().unwrap();
    assert!(compiled.llm.models.is_empty());
    assert!(compiled.mcp.servers.is_empty());
    assert!(compiled.llm_policies.require_client_key);
    assert_eq!(
        compiled.keys.authenticate("client-key").unwrap().id,
        "local"
    );
    assert!(compiled.keys.authenticate("other").is_err());

    stored.keys.clear();
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "at least one client key");
    stored.keys.insert("  ".into(), "client-key".into());
    assert!(stored.compile().is_err());
    stored.keys = [("first".into(), "".into())].into();
    assert!(stored.compile().is_err());
    stored = stored_gateway();
    stored.keys.insert("second".into(), "client-key".into());
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "duplicate client keys");
}

#[test]
fn stored_routes_use_literal_values_and_share_the_local_identity() {
    let mut stored = stored_gateway();
    stored.providers.push(Provider {
        id: "deepseek".into(),
        name: None,
        api_key: "env.PROVIDER_KEY".into(),
        api_base: None,
        apis: Vec::new(),
    });
    stored.models.push(Model {
        id: "deepseek/team/model".into(),
        alias: None,
        r#type: None,
        api_base: None,
        api_key: None,
    });
    stored.mcps.push(Mcp {
        id: "docs".into(),
        transport: None,
        url: Some("https://example.test/mcp".into()),
        api_key: Some("env.MCP_KEY".into()),
        command: None,
        args: Vec::new(),
        env: Default::default(),
        cwd: None,
        allowed_tools: vec!["env.TOOL".into()],
    });
    let compiled = stored.compile().unwrap();
    let subject = compiled.keys.authenticate("client-key").unwrap().id;
    assert!(
        compiled.llm.models["team/model"]
            .subjects
            .contains(&subject)
    );
    assert_eq!(
        compiled.llm.providers["deepseek"].api_key.as_deref(),
        Some("env.PROVIDER_KEY")
    );
    let service = &compiled.mcp.servers["docs"];
    assert_eq!(service.subjects, [subject]);
    assert_eq!(service.allowed_tools, ["env.TOOL"]);
    assert_eq!(service.bearer_token.as_deref(), Some("env.MCP_KEY"));
    for secret in ["env.MCP_KEY", "env.PROVIDER_KEY"] {
        assert!(compiled.keys.authenticate(secret).is_err());
    }
    stored.mcps[0]
        .url
        .as_mut()
        .unwrap()
        .push_str("?token=private-marker");
    assert_console_error(&stored, "URL");
    stored.mcps.clear();
    stored.providers.clear();
    assert!(stored.compile().is_err());
}

#[test]
fn supplied_personal_keys_are_validated_before_hashing() {
    for invalid in ["", "key with spaces", "key\n", "clé"] {
        assert!(validate_client_key(invalid).is_err());
    }
    assert!(validate_client_key("env.CLIENT_KEY").is_ok());
}

#[test]
fn stored_size_limit_counts_the_entire_serialized_snapshot() {
    let mut stored = stored_gateway();
    stored.providers.push(Provider {
        id: "deepseek".into(),
        name: None,
        api_key: String::new(),
        api_base: None,
        apis: Vec::new(),
    });
    let overhead = serde_json::to_vec(&stored).unwrap().len();
    stored.providers[0].api_key = "x".repeat(MAX_CONFIG_BYTES - overhead);
    assert!(stored.check_size().is_ok());
    assert!(stored.compile().is_ok());
    stored.keys.insert("additional".into(), "another".into());
    assert!(stored.check_size().is_err());
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "size limit");
}

#[test]
fn model_aliases_separate_public_names_from_upstream_models() {
    let builtin = openlynx_provider::PROVIDERS[0].id;
    let config = load(&format!(
        "providers:
  - {{id: {builtin}, api_key: builtin-key}}
  - {{id: openlynx-7f3a9c2e, name: Custom Lab, api_base: env.ENDPOINT, api_key: lab-key}}
models:
  - {{id: {builtin}/upstream-m1, alias: aliased}}
  - {{id: openlynx-7f3a9c2e/upstream-m1}}
  - {{id: openlynx/upstream-real, alias: my-alias, api_base: env.ENDPOINT, api_key: single-key}}"
    ))
    .unwrap();
    assert_eq!(
        config.llm.models["aliased"].backends[0].upstream_model,
        "upstream-m1"
    );
    assert_eq!(config.llm.models["aliased"].backends[0].provider, builtin);
    assert_eq!(
        config.llm.models["upstream-m1"].backends[0].provider,
        "openlynx-7f3a9c2e"
    );
    assert_eq!(
        config.llm.models["my-alias"].backends[0].upstream_model,
        "upstream-real"
    );
    assert!(
        load(&format!(
            "providers: [{{id: {builtin}, name: Custom, api_base: env.ENDPOINT, api_key: key}}]\nmodels: [{{id: {builtin}/upstream-m1}}]"
        ))
        .is_err()
    );
    assert!(
        load(&format!(
            "providers: [{{id: {builtin}, api_key: k}}]\nmodels: [{{id: {builtin}/a, alias: same}}, {{id: {builtin}/b, alias: same}}]"
        ))
        .is_err()
    );
    for invalid_alias in ["\"\"", "\" padded\"", "\"bad\\nalias\""] {
        assert!(
            load(&format!(
                "providers: [{{id: {builtin}, api_key: k}}]\nmodels: [{{id: {builtin}/a, alias: {invalid_alias}}}]",
            ))
            .is_err()
        );
    }
}

#[test]
fn stdio_mcps_compile_from_yaml_with_env_expansion_and_reject_mixed_transports() {
    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    let compiled = Config::from_yaml_with(
        &format!(
            "mcps:
  - id: fs
    command: npx
    args: ['-y', '@modelcontextprotocol/server-filesystem', env.FS_ROOT]
    cwd: '{cwd}'
    env:
      GITHUB_TOKEN: env.GH_SECRET
      LOG_LEVEL: info
    allowed_tools: [read_file]"
        ),
        |name| match name {
            "FS_ROOT" => Some("/tmp/workspace".into()),
            "GH_SECRET" => Some("ghp_secret_marker".into()),
            _ => None,
        },
    )
    .unwrap()
    .compile(|| Ok("client-key".into()))
    .unwrap();
    let server = &compiled.mcp.servers["fs"];
    assert_eq!(server.transport, openlynx_mcp::config::Transport::Stdio);
    assert_eq!(server.command.as_deref(), Some("npx"));
    assert_eq!(
        server.args,
        [
            "-y",
            "@modelcontextprotocol/server-filesystem",
            "/tmp/workspace"
        ]
    );
    assert_eq!(server.cwd.as_deref(), Some(cwd.as_str()));
    assert_eq!(
        server.env.get("GITHUB_TOKEN").map(String::as_str),
        Some("ghp_secret_marker")
    );
    assert_eq!(
        server.env.get("LOG_LEVEL").map(String::as_str),
        Some("info")
    );

    for bad_yaml in [
        "mcps: [{id: bad, url: 'https://example.test/mcp', command: npx, allowed_tools: [a]}]",
        "mcps: [{id: bad, transport: stdio, command: npx, api_key: tok, allowed_tools: [a]}]",
        "mcps: [{id: bad, transport: http, command: npx, allowed_tools: [a]}]",
        "mcps: [{id: bad, command: npx, cwd: relative/dir, allowed_tools: [a]}]",
    ] {
        assert!(load(bad_yaml).is_err(), "accepted {bad_yaml}");
    }

    let mut stored = stored_gateway();
    stored.mcps.push(Mcp {
        id: "bad-stdio".into(),
        transport: Some(openlynx_config::gateway::McpTransport::Stdio),
        url: None,
        api_key: None,
        command: Some("npx".into()),
        args: Vec::new(),
        env: Default::default(),
        cwd: Some("relative/dir".into()),
        allowed_tools: vec!["read".into()],
    });
    assert_console_error(&stored, "absolute path");
}

#[test]
fn azure_provider_expands_foundry_urls_and_validates_endpoints() {
    use openlynx_model::{Workload, config::UpstreamAuth};

    let compiled = load(
        "providers:
  - {id: azure, api_base: 'https://demo.services.ai.azure.com', api_key: az-secret}
models:
  - {id: azure/gpt-5.2}
  - {id: azure/claude-sonnet-4-6}
  - {id: azure/text-embedding-3-small}",
    )
    .unwrap();

    let azure = &compiled.llm.providers["azure"];
    assert_eq!(azure.auth, UpstreamAuth::AzureApiKey);
    assert_eq!(azure.base_url, "https://demo.services.ai.azure.com");
    assert_eq!(azure.endpoints.len(), 4);

    assert_eq!(compiled.llm.models["gpt-5.2"].workload, Workload::Chat);
    assert_eq!(
        compiled.llm.models["gpt-5.2"].backends[0].apis,
        vec![
            openlynx_model::config::Api::ChatCompletions,
            openlynx_model::config::Api::Responses
        ]
    );
    assert_eq!(
        compiled.llm.models["claude-sonnet-4-6"].workload,
        Workload::Chat
    );
    assert_eq!(
        compiled.llm.models["claude-sonnet-4-6"].backends[0].apis,
        vec![openlynx_model::config::Api::Messages]
    );
    assert_eq!(
        compiled.llm.models["text-embedding-3-small"].workload,
        Workload::Embedding
    );
    assert!(
        compiled.llm.models["text-embedding-3-small"].backends[0]
            .apis
            .is_empty()
    );

    // Other valid Azure URL shapes
    for (url, expected_count) in [
        ("https://demo.openai.azure.com", 3),
        ("https://demo.openai.azure.com/openai/v1", 3),
        ("https://demo.services.ai.azure.com/openai", 3),
        ("https://demo.services.ai.azure.com/api/projects/proj1", 3),
        ("https://demo.services.ai.azure.com/anthropic", 1),
        ("https://demo.services.ai.azure.com/anthropic/v1", 1),
        (
            "https://demo.openai.azure.com/openai/deployments/gpt-4o/chat/completions?api-version=2024-10-21",
            1,
        ),
    ] {
        let yaml = format!(
            "providers:\n  - {{id: azure, api_base: '{url}', api_key: az-secret}}\nmodels:\n  - {{id: azure/gpt-4o}}"
        );
        let c = load(&yaml).unwrap_or_else(|e| panic!("failed for {url}: {e}"));
        assert_eq!(
            c.llm.providers["azure"].endpoints.len(),
            expected_count,
            "url: {url}"
        );
    }

    // Invalid configurations
    for bad in [
        "providers:\n  - {id: azure, api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
        "providers:\n  - {id: azure, api_base: 'https://demo.services.ai.azure.com/unknown', api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
        "providers:\n  - {id: azure, api_base: 'ftp://demo.services.ai.azure.com', api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
        "providers:\n  - {id: azure, api_base: 'https://user@demo.services.ai.azure.com', api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
        "providers:\n  - {id: azure, api_base: 'https://demo.services.ai.azure.com', apis: [chat-completions], api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
    ] {
        assert!(load(bad).is_err(), "expected failure for:\n{bad}");
    }

    // Query secrets never leak in validation errors
    let err = load(
        "providers:\n  - {id: azure, api_base: 'https://demo.services.ai.azure.com/bad?secret=leak-marker', api_key: az-secret}\nmodels:\n  - {id: azure/gpt-4o}",
    )
    .err()
    .unwrap();
    assert!(!err.to_string().contains("leak-marker"), "{err}");

    // validate_retained_key across same vs different origin
    let saved = Provider {
        id: "azure".into(),
        name: None,
        api_key: "az-secret".into(),
        api_base: Some("https://demo.services.ai.azure.com".into()),
        apis: Vec::new(),
    };
    assert!(
        saved
            .validate_retained_key(
                "azure",
                Some("https://demo.services.ai.azure.com/openai/v1")
            )
            .is_ok()
    );
    assert!(
        saved
            .validate_retained_key("azure", Some("https://other.services.ai.azure.com"))
            .is_err()
    );
}

#[test]
fn vertex_provider_defaults_to_express_mode_and_expands_project_urls() {
    use openlynx_model::{Workload, config::UpstreamAuth};

    // Express Mode default (api_base omitted)
    let express = load(
        "providers:
  - {id: google-vertex, api_key: vertex-secret}
models:
  - {id: google-vertex/gemini-3-flash-preview}
  - {id: google-vertex/gemini-embedding-2}",
    )
    .unwrap();
    let vertex = &express.llm.providers["google-vertex"];
    assert_eq!(vertex.auth, UpstreamAuth::ProtocolDefault);
    assert_eq!(vertex.base_url, "https://aiplatform.googleapis.com");
    assert_eq!(vertex.endpoints.len(), 2);
    assert_eq!(
        express.llm.models["gemini-3-flash-preview"].workload,
        Workload::Chat
    );
    assert_eq!(
        express.llm.models["gemini-embedding-2"].workload,
        Workload::Embedding
    );

    // Custom project/region & explicit endpoint shapes
    for (url, expected_count) in [
        (
            "https://us-central1-aiplatform.googleapis.com/v1/projects/my-proj/locations/us-central1",
            2,
        ),
        (
            "https://us-central1-aiplatform.googleapis.com/v1beta1/projects/my-proj/locations/us-central1/publishers/google",
            2,
        ),
        (
            "https://aiplatform.googleapis.com/v1/projects/my-proj/locations/global",
            2,
        ),
        ("https://aiplatform.googleapis.com/v1/publishers/google", 2),
        ("https://aiplatform.googleapis.com", 2),
        (
            "https://us-central1-aiplatform.googleapis.com/v1/projects/my-proj/locations/us-central1/publishers/google/models/gemini-3-flash-preview:generateContent",
            1,
        ),
    ] {
        let yaml = format!(
            "providers:\n  - {{id: google-vertex, api_base: '{url}', api_key: vertex-secret}}\nmodels:\n  - {{id: google-vertex/gemini-3-flash-preview}}"
        );
        let c = load(&yaml).unwrap_or_else(|e| panic!("failed for {url}: {e}"));
        assert_eq!(
            c.llm.providers["google-vertex"].endpoints.len(),
            expected_count,
            "url: {url}"
        );
    }

    // Single-model CLI: Express Mode (None) and custom Project/Location (Some)
    for api_base in [
        None,
        Some(
            "https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1"
                .to_owned(),
        ),
    ] {
        let compiled = Config::from_model(
            "google-vertex/gemini-3-flash-preview".into(),
            api_base,
            |name| {
                assert_eq!(name, "GOOGLE_CLOUD_API_KEY");
                Some("vertex-secret".into())
            },
        )
        .unwrap()
        .compile(|| Ok("client-key".into()))
        .unwrap();
        assert_eq!(
            compiled.llm.models["gemini-3-flash-preview"].workload,
            Workload::Chat
        );
    }

    // Invalid URLs and apis override
    for bad in [
        "providers:\n  - {id: google-vertex, api_base: 'ftp://aiplatform.googleapis.com', api_key: vertex-secret}\nmodels:\n  - {id: google-vertex/gemini-3-flash-preview}",
        "providers:\n  - {id: google-vertex, api_base: 'https://user@aiplatform.googleapis.com', api_key: vertex-secret}\nmodels:\n  - {id: google-vertex/gemini-3-flash-preview}",
        "providers:\n  - {id: google-vertex, api_base: 'https://aiplatform.googleapis.com/bad', api_key: vertex-secret}\nmodels:\n  - {id: google-vertex/gemini-3-flash-preview}",
        "providers:\n  - {id: google-vertex, apis: [generate-content], api_key: vertex-secret}\nmodels:\n  - {id: google-vertex/gemini-3-flash-preview}",
    ] {
        assert!(load(bad).is_err(), "expected failure for:\n{bad}");
    }

    let err = load(
        "providers:\n  - {id: google-vertex, api_base: 'https://aiplatform.googleapis.com/bad?secret=leak-marker', api_key: vertex-secret}\nmodels:\n  - {id: google-vertex/gemini-3-flash-preview}",
    )
    .err()
    .unwrap();
    assert!(!err.to_string().contains("leak-marker"), "{err}");

    // validate_retained_key across Express Mode vs custom Project/Location
    let express_saved = Provider {
        id: "google-vertex".into(),
        name: None,
        api_key: "vertex-secret".into(),
        api_base: None,
        apis: Vec::new(),
    };
    assert!(
        express_saved
            .validate_retained_key("google-vertex", None)
            .is_ok()
    );
    assert!(
        express_saved
            .validate_retained_key(
                "google-vertex",
                Some("https://us-central1-aiplatform.googleapis.com/v1/projects/p1/locations/us-central1"),
            )
            .is_err()
    );

    let regional_saved = Provider {
        id: "google-vertex".into(),
        name: None,
        api_key: "vertex-secret".into(),
        api_base: Some(
            "https://us-central1-aiplatform.googleapis.com/v1/projects/p1/locations/us-central1"
                .into(),
        ),
        apis: Vec::new(),
    };
    assert!(
        regional_saved
            .validate_retained_key(
                "google-vertex",
                Some("https://us-central1-aiplatform.googleapis.com/v1/projects/p2/locations/us-central1"),
            )
            .is_ok()
    );
    assert!(
        regional_saved
            .validate_retained_key("google-vertex", None)
            .is_err()
    );
    assert!(
        regional_saved
            .validate_retained_key(
                "google-vertex",
                Some("https://europe-west4-aiplatform.googleapis.com/v1/projects/p1/locations/europe-west4"),
            )
            .is_err()
    );

    // Gemini model path validation
    assert!(openlynx_config::gateway::accepts_catalog_model(
        "google-vertex",
        "gemini-3-flash-preview"
    ));
    assert!(openlynx_config::gateway::accepts_catalog_model(
        "google-vertex",
        "models/gemini-3-flash-preview"
    ));
    assert!(!openlynx_config::gateway::accepts_catalog_model(
        "google-vertex",
        "team/gemini"
    ));
}

#[test]
fn bedrock_provider_defaults_to_us_east_1_and_expands_regional_and_mantle_urls() {
    use openlynx_model::{Workload, config::UpstreamAuth};

    // Default us-east-1 (api_base omitted)
    let default_cfg = load(
        "providers:
  - {id: amazon-bedrock, api_key: bedrock-secret}
models:
  - {id: amazon-bedrock/openai.gpt-5.4}
  - {id: amazon-bedrock/anthropic.claude-sonnet-5}
  - {id: 'amazon-bedrock/us.anthropic.claude-sonnet-4-5-20250929-v1:0'}",
    )
    .unwrap();
    let bedrock = &default_cfg.llm.providers["amazon-bedrock"];
    assert_eq!(bedrock.auth, UpstreamAuth::ProtocolDefault);
    assert_eq!(
        bedrock.base_url,
        "https://bedrock-runtime.us-east-1.amazonaws.com"
    );
    assert_eq!(bedrock.endpoints.len(), 3);
    assert_eq!(
        default_cfg.llm.models["openai.gpt-5.4"].workload,
        Workload::Chat
    );
    assert_eq!(
        default_cfg.llm.models["openai.gpt-5.4"].backends[0].apis,
        vec![
            openlynx_model::config::Api::ChatCompletions,
            openlynx_model::config::Api::Responses
        ]
    );
    assert_eq!(
        default_cfg.llm.models["anthropic.claude-sonnet-5"].backends[0].apis,
        vec![openlynx_model::config::Api::Messages]
    );
    assert_eq!(
        default_cfg.llm.models["us.anthropic.claude-sonnet-4-5-20250929-v1:0"].workload,
        Workload::Chat
    );

    // Custom regional runtime & mantle endpoints
    for (url, expected_count) in [
        ("https://bedrock-runtime.us-west-2.amazonaws.com", 3),
        ("https://bedrock-mantle.eu-west-1.api.aws", 3),
        (
            "https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1",
            2,
        ),
        ("https://bedrock-runtime.us-west-2.amazonaws.com/openai", 2),
        ("https://bedrock-mantle.us-east-1.api.aws/v1", 2),
        ("https://bedrock-mantle.us-east-1.api.aws/anthropic", 1),
        ("https://bedrock-mantle.us-east-1.api.aws/anthropic/v1", 1),
        (
            "https://bedrock-mantle.us-east-1.api.aws/v1/chat/completions",
            1,
        ),
    ] {
        let yaml = format!(
            "providers:\n  - {{id: amazon-bedrock, api_base: '{url}', api_key: bedrock-secret}}\nmodels:\n  - {{id: amazon-bedrock/openai.gpt-5.4}}"
        );
        let c = load(&yaml).unwrap_or_else(|e| panic!("failed for {url}: {e}"));
        assert_eq!(
            c.llm.providers["amazon-bedrock"].endpoints.len(),
            expected_count,
            "url: {url}"
        );
    }

    // Single-model CLI: default (None) and custom regional host (Some)
    for api_base in [
        None,
        Some("https://bedrock-runtime.us-west-2.amazonaws.com".to_owned()),
    ] {
        let compiled =
            Config::from_model("amazon-bedrock/openai.gpt-5.4".into(), api_base, |name| {
                assert_eq!(name, "AWS_BEARER_TOKEN_BEDROCK");
                Some("bedrock-secret".into())
            })
            .unwrap()
            .compile(|| Ok("client-key".into()))
            .unwrap();
        assert_eq!(
            compiled.llm.models["openai.gpt-5.4"].workload,
            Workload::Chat
        );
    }

    // Invalid URLs and apis override
    for bad in [
        "providers:\n  - {id: amazon-bedrock, api_base: 'ftp://bedrock-runtime.us-east-1.amazonaws.com', api_key: bedrock-secret}\nmodels:\n  - {id: amazon-bedrock/openai.gpt-5.4}",
        "providers:\n  - {id: amazon-bedrock, api_base: 'https://user@bedrock-runtime.us-east-1.amazonaws.com', api_key: bedrock-secret}\nmodels:\n  - {id: amazon-bedrock/openai.gpt-5.4}",
        "providers:\n  - {id: amazon-bedrock, api_base: 'https://bedrock-runtime.us-east-1.amazonaws.com/bad', api_key: bedrock-secret}\nmodels:\n  - {id: amazon-bedrock/openai.gpt-5.4}",
        "providers:\n  - {id: amazon-bedrock, apis: [chat-completions], api_key: bedrock-secret}\nmodels:\n  - {id: amazon-bedrock/openai.gpt-5.4}",
    ] {
        assert!(load(bad).is_err(), "expected failure for:\n{bad}");
    }

    let err = load(
        "providers:\n  - {id: amazon-bedrock, api_base: 'https://bedrock-runtime.us-east-1.amazonaws.com/bad?secret=leak-marker', api_key: bedrock-secret}\nmodels:\n  - {id: amazon-bedrock/openai.gpt-5.4}",
    )
    .err()
    .unwrap();
    assert!(!err.to_string().contains("leak-marker"), "{err}");

    // validate_retained_key across default vs regional/mantle origins
    let default_saved = Provider {
        id: "amazon-bedrock".into(),
        name: None,
        api_key: "bedrock-secret".into(),
        api_base: None,
        apis: Vec::new(),
    };
    assert!(
        default_saved
            .validate_retained_key("amazon-bedrock", None)
            .is_ok()
    );
    assert!(
        default_saved
            .validate_retained_key(
                "amazon-bedrock",
                Some("https://bedrock-runtime.us-west-2.amazonaws.com"),
            )
            .is_err()
    );

    let regional_saved = Provider {
        id: "amazon-bedrock".into(),
        name: None,
        api_key: "bedrock-secret".into(),
        api_base: Some("https://bedrock-runtime.us-west-2.amazonaws.com".into()),
        apis: Vec::new(),
    };
    assert!(
        regional_saved
            .validate_retained_key(
                "amazon-bedrock",
                Some("https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1"),
            )
            .is_ok()
    );
    assert!(
        regional_saved
            .validate_retained_key("amazon-bedrock", None)
            .is_err()
    );
    assert!(
        regional_saved
            .validate_retained_key(
                "amazon-bedrock",
                Some("https://bedrock-runtime.eu-west-1.amazonaws.com"),
            )
            .is_err()
    );
}
