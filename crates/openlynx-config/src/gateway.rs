//! Personal gateway resources. Only the YAML loader interprets environment references.
use anyhow::{Context, Result, bail, ensure};
use openlynx_authn::KeyAuth;
use openlynx_mcp::config as mcp;
use openlynx_model::{
    Workload, config as llm,
    runtime::{Options, Policies},
};
pub use openlynx_provider::{Api, EndpointMode, ModelType};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_RESOURCE_ID_BYTES: usize = 2048;
const LOCAL_SUBJECT: &str = "local";
const DEFAULT_UPSTREAM_KEY_ENV: &str = "OPENLYNX_API_KEY";
const INVALID_MODEL_ENDPOINT: &str =
    "api_base must be a complete HTTP(S) URL for a supported model endpoint";

/// Validated settings for the gateway runtimes.
pub struct Compiled {
    pub llm: llm::Config,
    pub llm_policies: Policies,
    pub options: Options,
    pub mcp: mcp::Config,
    pub keys: KeyAuth,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    providers: Vec<Provider>,
    #[serde(default)]
    models: Vec<Model>,
    #[serde(default)]
    mcps: Vec<Mcp>,
    #[serde(default)]
    keys: Vec<ClientKey>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    /// Optional console label for a custom provider. Models bind to the provider ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub api_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apis: Vec<openlynx_provider::Api>,
}

impl Provider {
    fn compile(&self) -> Result<llm::Provider> {
        if let Some(builtin) = openlynx_provider::find(&self.id) {
            ensure!(
                self.name.is_none(),
                "name can only be set on custom providers"
            );
            ensure!(self.apis.is_empty(), "built-in provider APIs are fixed");
            return match builtin.endpoint_mode {
                EndpointMode::Fixed => {
                    ensure!(
                        self.api_base.is_none(),
                        "built-in provider endpoints are fixed"
                    );
                    upstream(&builtin.endpoint_urls(), &self.api_key)
                }
                EndpointMode::Required => {
                    let raw = self
                        .api_base
                        .as_deref()
                        .context("provider requires api_base")?;
                    let urls = expand_builtin_provider_urls(builtin.id, raw)?;
                    let mut provider = upstream(
                        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
                        &self.api_key,
                    )?;
                    if builtin.id == "azure" {
                        provider.auth = llm::UpstreamAuth::AzureApiKey;
                    }
                    Ok(provider)
                }
                EndpointMode::Optional => {
                    let urls = match self.api_base.as_deref() {
                        Some(raw) => expand_builtin_provider_urls(builtin.id, raw)?,
                        None => builtin
                            .endpoint_urls()
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                    };
                    upstream(
                        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
                        &self.api_key,
                    )
                }
            };
        }
        ensure!(
            self.id != "openlynx",
            "openlynx is reserved for inline models"
        );
        ensure!(
            (1..=MAX_RESOURCE_ID_BYTES).contains(&self.id.len())
                && self.id.bytes().enumerate().all(|(i, b)| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && b"._-".contains(&b))
                }),
            "custom provider ID must start with a lowercase letter or digit and contain only lowercase letters, digits, dots, underscores or hyphens (at most 2048 bytes)"
        );
        let url = self
            .api_base
            .as_deref()
            .context("custom provider requires api_base")?;
        if self.apis.is_empty() {
            return upstream(&[url], &self.api_key);
        }
        let urls = expand_custom_provider_urls(url, &self.apis)?;
        let mut provider = upstream(
            &urls.iter().map(String::as_str).collect::<Vec<_>>(),
            &self.api_key,
        )?;
        for (endpoint, &api) in provider.endpoints.iter_mut().zip(&self.apis) {
            *endpoint = endpoint
                .clone()
                .with_api(to_llm_api(api))
                .map_err(|_| anyhow::anyhow!(INVALID_MODEL_ENDPOINT))?;
        }
        Ok(provider)
    }

    /// A redacted edit may reuse this credential only for the same provider and upstream origin.
    pub fn validate_retained_key(
        &self,
        id: &str,
        api_base: Option<&str>,
    ) -> Result<(), &'static str> {
        let origin = |provider_id: &str, url: &str| {
            if openlynx_provider::find(provider_id).is_some_and(|p| !p.endpoint_mode.is_fixed()) {
                let urls = expand_builtin_provider_urls(provider_id, url)
                    .map_err(|_| INVALID_MODEL_ENDPOINT)?;
                let first = urls.first().ok_or(INVALID_MODEL_ENDPOINT)?;
                llm::EndpointPath::split_url(first)
                    .map(|(origin, _)| origin)
                    .map_err(|_| INVALID_MODEL_ENDPOINT)
            } else {
                llm::EndpointPath::split_url(url)
                    .map(|(origin, _)| origin)
                    .map_err(|_| INVALID_MODEL_ENDPOINT)
            }
        };
        let same_origin = match (self.api_base.as_deref(), api_base) {
            (None, None) => true,
            (Some(old), Some(new)) => origin(&self.id, old)? == origin(id, new)?,
            _ => false,
        };
        if self.id == id && same_origin {
            Ok(())
        } else {
            Err("Enter an API key for the new provider or endpoint origin.")
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<openlynx_provider::ModelType>,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Http,
    Stdio,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mcp {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<McpTransport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub allowed_tools: Vec<String>,
}

/// Private database snapshot. All resource values, including client keys, are literal.
#[derive(Clone, Default, Serialize)]
pub struct StoredConfig {
    pub providers: Vec<Provider>,
    pub models: Vec<Model>,
    pub mcps: Vec<Mcp>,
    pub keys: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientKey {
    id: String,
    key: String,
}

#[derive(Debug, thiserror::Error)]
#[error("duplicate public model name: {0}")]
struct DuplicateModelName(String);

impl Config {
    /// Build the same resources as a one-model YAML file, using the catalog's credential variable.
    pub fn from_model(
        id: String,
        api_base: Option<String>,
        lookup: impl FnOnce(&str) -> Option<String>,
    ) -> Result<Self> {
        let (namespace, _) = model_id(&id)?;
        let (providers, model_api_base, model_api_key) = if namespace == "openlynx" {
            ensure!(api_base.is_some(), "custom model requires --api-base");
            (
                Vec::new(),
                api_base,
                Some(required_env(DEFAULT_UPSTREAM_KEY_ENV, lookup)?),
            )
        } else {
            let provider =
                openlynx_provider::find(namespace).context("unknown built-in provider")?;
            match provider.endpoint_mode {
                EndpointMode::Fixed => {
                    ensure!(
                        api_base.is_none(),
                        "--api-base is only available for custom models or configurable providers"
                    );
                }
                EndpointMode::Required => {
                    ensure!(api_base.is_some(), "provider requires --api-base");
                }
                EndpointMode::Optional => {}
            }
            let key = required_env(provider.key_env.unwrap_or(DEFAULT_UPSTREAM_KEY_ENV), lookup)?;
            (
                vec![Provider {
                    id: namespace.to_owned(),
                    name: None,
                    api_key: key,
                    api_base,
                    apis: Vec::new(),
                }],
                None,
                None,
            )
        };
        Ok(Self {
            providers,
            models: vec![Model {
                id,
                alias: None,
                r#type: None,
                api_base: model_api_base,
                api_key: model_api_key,
            }],
            mcps: Vec::new(),
            keys: Vec::new(),
        })
    }

    pub fn from_yaml(yaml: &str) -> Result<Self> {
        Self::from_yaml_with(yaml, |name| std::env::var(name).ok())
    }

    pub fn from_yaml_with(yaml: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        ensure!(
            yaml.len() <= MAX_CONFIG_BYTES,
            "configuration exceeds size limit"
        );
        let mut value: serde_yaml::Value =
            serde_yaml::from_str(yaml).map_err(|e| match e.location() {
                Some(location) => anyhow::anyhow!(
                    "invalid YAML at line {}, column {}",
                    location.line(),
                    location.column()
                ),
                None => anyhow::anyhow!("invalid YAML"),
            })?;
        expand(&mut value, &lookup, &mut 0)?;
        serde_path_to_error::deserialize(value).map_err(|error| {
            // Serde's raw type errors can contain an entire credential or a query string.
            let detail = error.inner().to_string();
            let reason = if let Some(field) = detail
                .strip_prefix("missing field `")
                .and_then(|s| s.strip_suffix('`'))
            {
                format!("missing field `{field}`")
            } else if detail.starts_with("unknown field") {
                "unknown field".into()
            } else {
                "unexpected value type".into()
            };
            anyhow::anyhow!("gateway configuration at {}: {reason}", error.path())
        })
    }

    pub fn compile(self, default_key: impl FnOnce() -> Result<String>) -> Result<Compiled> {
        ensure!(
            !self.models.is_empty() || !self.mcps.is_empty(),
            "at least one model or MCP service is required"
        );
        compile_resources(&self.providers, &self.models, &self.mcps, || {
            let mut keys = self.keys;
            if keys.is_empty() {
                keys.push(ClientKey {
                    id: "default".into(),
                    key: default_key()?,
                });
            }
            compile_keys(keys.iter().map(|entry| (&entry.id, &entry.key)))
        })
    }
}

impl StoredConfig {
    /// Bound the compact JSON representation, including credentials.
    pub fn check_size(&self) -> Result<()> {
        serde_json::to_writer(SizeBudget(MAX_CONFIG_BYTES), self)
            .context("stored configuration exceeds size limit")
    }

    pub fn compile(&self) -> Result<Compiled> {
        self.check_size()?;
        let mut ids = self
            .providers
            .iter()
            .map(|p| &p.id)
            .chain(self.models.iter().map(|m| &m.id))
            .chain(self.mcps.iter().map(|m| &m.id))
            .chain(self.keys.keys());
        ensure!(
            ids.all(|id| (1..=MAX_RESOURCE_ID_BYTES).contains(&id.len())
                && !matches!(id.as_str(), "." | "..")
                && !id.chars().any(char::is_control)),
            "Resource id must be URL-addressable and at most 2048 bytes."
        );
        compile_resources(&self.providers, &self.models, &self.mcps, || {
            compile_keys(self.keys.iter())
        })
    }

    /// Compile a proposed edit, returning only static validation messages safe for an API response.
    pub fn compile_for_console(&self) -> Result<Compiled, &'static str> {
        self.compile().map_err(|error| {
            // Formatted errors can include submitted identifiers and upstream URLs.
            if let Some(&message) = error.downcast_ref::<&'static str>() {
                return message;
            }
            if error.is::<DuplicateModelName>() {
                return "duplicate public model name";
            }
            if error.is::<llm::InvalidEndpoint>() {
                return INVALID_MODEL_ENDPOINT;
            }
            if let Some(mcp::ConfigError(message)) = error.downcast_ref::<mcp::ConfigError>() {
                return *message;
            }
            match error.downcast_ref::<llm::ConfigError>() {
                Some(llm::ConfigError::InvalidGeminiModel { .. }) => {
                    "invalid Gemini upstream model name"
                }
                Some(llm::ConfigError::InvalidProviderKeyCredential { .. }) => {
                    "invalid upstream api_key"
                }
                Some(
                    llm::ConfigError::InvalidProviderUrl { .. }
                    | llm::ConfigError::InvalidProviderApi { .. },
                ) => "invalid or unsupported api_base",
                _ => "invalid model or provider configuration",
            }
        })
    }
}

struct SizeBudget(usize);

impl io::Write for SizeBudget {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(buf.len())
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn validate_client_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()),
        "invalid client key"
    );
    Ok(())
}

fn compile_keys<'a>(keys: impl Iterator<Item = (&'a String, &'a String)>) -> Result<KeyAuth> {
    let mut digests = Vec::new();
    for (id, key) in keys {
        ensure!(!id.trim().is_empty(), "invalid client key");
        validate_client_key(key)?;
        digests.push((id.clone(), openlynx_authn::key_digest(key)));
    }
    ensure!(!digests.is_empty(), "at least one client key is required");
    KeyAuth::for_digests(LOCAL_SUBJECT, digests).context("invalid or duplicate client keys")
}

fn compile_resources(
    providers: &[Provider],
    models: &[Model],
    mcps: &[Mcp],
    keys: impl FnOnce() -> Result<KeyAuth>,
) -> Result<Compiled> {
    let mut config = llm::Config::default();
    for provider in providers {
        ensure!(
            !config.providers.contains_key(&provider.id),
            "duplicate provider ID"
        );
        config
            .providers
            .insert(provider.id.clone(), provider.compile()?);
    }
    for model in models {
        let (namespace, upstream_name) = model_id(&model.id)?;
        let public_name = match model.alias.as_deref() {
            Some(alias) => {
                ensure!(
                    !alias.trim().is_empty()
                        && alias.trim() == alias
                        && !alias.chars().any(char::is_control)
                        && alias.len() <= MAX_RESOURCE_ID_BYTES,
                    "invalid model alias"
                );
                alias
            }
            None => upstream_name,
        };
        ensure!(
            !config.models.contains_key(public_name),
            DuplicateModelName(public_name.to_owned())
        );
        let (binding, workload, allowed_apis) = if namespace == "openlynx" {
            let url = model
                .api_base
                .as_deref()
                .context("custom model requires api_base")?;
            let key = model
                .api_key
                .as_deref()
                .context("custom model requires api_key")?;
            let binding = format!("model/{public_name}");
            let provider = upstream(&[url], key)?;
            ensure!(
                !provider.endpoints[0].uses_backend_model(),
                "custom Gemini api_base must name an upstream model"
            );
            let endpoint_workload = provider.endpoints[0].workload();
            if let Some(explicit) = model.r#type {
                ensure!(
                    model_type_workload(explicit) == endpoint_workload,
                    "model type does not match api_base protocol"
                );
            }
            config.providers.insert(binding.clone(), provider);
            (binding, endpoint_workload, Vec::new())
        } else {
            ensure!(
                model.api_base.is_none() && model.api_key.is_none(),
                "configure the provider endpoint and credentials under providers"
            );
            let provider = config
                .providers
                .get(namespace)
                .context("model references an undeclared provider")?;
            let builtin = openlynx_provider::find(namespace);
            let catalog_model = builtin.and_then(|b| {
                let lookup = if is_gemini_provider(b.id) {
                    upstream_name
                        .strip_prefix("models/")
                        .unwrap_or(upstream_name)
                } else {
                    upstream_name
                };
                b.models.iter().find(|m| m.id == lookup)
            });
            let workload = if let Some(explicit) = model.r#type {
                model_type_workload(explicit)
            } else if let Some(info) = catalog_model {
                model_type_workload(info.r#type)
            } else if provider
                .endpoints
                .iter()
                .any(|path| path.workload() == Workload::Chat)
            {
                Workload::Chat
            } else if provider
                .endpoints
                .iter()
                .any(|path| path.workload() == Workload::Embedding)
            {
                Workload::Embedding
            } else {
                Workload::Decision
            };
            ensure!(
                provider
                    .endpoints
                    .iter()
                    .any(|path| path.workload() == workload),
                "provider does not support this model type"
            );
            let allowed_apis = if let Some(info) = catalog_model
                && model_type_workload(info.r#type) == workload
            {
                let provider_apis: Vec<llm::Api> = provider
                    .endpoints
                    .iter()
                    .map(llm::EndpointPath::api)
                    .filter(|api| api.workload() == workload)
                    .collect();
                let filtered: Vec<llm::Api> = provider_apis
                    .iter()
                    .copied()
                    .filter(|api| info.apis.contains(&to_provider_api(*api)))
                    .collect();
                if !filtered.is_empty() && filtered != provider_apis {
                    filtered
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            (namespace.to_owned(), workload, allowed_apis)
        };
        config.models.insert(
            public_name.into(),
            llm::Model {
                strategy: Default::default(),
                backends: vec![llm::Backend {
                    id: binding.clone(),
                    provider: binding,
                    upstream_model: upstream_name.into(),
                    weight: 1,
                    priority: 0,
                    apis: allowed_apis,
                }],
                max_attempts: 1,
                health: None,
                workload,
                allow_anonymous: false,
                subjects: BTreeSet::from([LOCAL_SUBJECT.into()]),
            },
        );
    }
    config.validate()?;
    let mut mcp = mcp::Config::default();
    for service in mcps {
        ensure!(
            !mcp.servers.contains_key(&service.id),
            "duplicate MCP service ID"
        );
        let transport = match service.transport {
            Some(McpTransport::Http) => {
                if service.url.is_none()
                    || service.command.is_some()
                    || !service.args.is_empty()
                    || !service.env.is_empty()
                    || service.cwd.is_some()
                {
                    return Err(mcp::ConfigError(
                        "HTTP MCP server must configure url and cannot specify stdio fields",
                    )
                    .into());
                }
                mcp::Transport::Http
            }
            Some(McpTransport::Stdio) => {
                if service.command.is_none() || service.url.is_some() || service.api_key.is_some() {
                    return Err(mcp::ConfigError(
                        "stdio MCP server must configure command and cannot specify HTTP fields",
                    )
                    .into());
                }
                mcp::Transport::Stdio
            }
            None => match (service.url.is_some(), service.command.is_some()) {
                (true, false) => mcp::Transport::Http,
                (false, true) => mcp::Transport::Stdio,
                _ => {
                    return Err(mcp::ConfigError(
                        "MCP service must configure either url (HTTP) or command (stdio)",
                    )
                    .into());
                }
            },
        };
        mcp.servers.insert(
            service.id.clone(),
            mcp::Server {
                transport,
                url: service.url.clone(),
                bearer_token: service.api_key.clone(),
                auth: None,
                command: service.command.clone(),
                args: service.args.clone(),
                env: service.env.clone(),
                cwd: service.cwd.clone(),
                subjects: vec![LOCAL_SUBJECT.into()],
                allowed_tools: service.allowed_tools.clone(),
            },
        );
    }
    mcp.validate()?;
    Ok(Compiled {
        llm: config,
        keys: keys()?,
        llm_policies: Policies {
            require_client_key: true,
            ..Default::default()
        },
        options: Default::default(),
        mcp,
    })
}

fn model_id(id: &str) -> Result<(&str, &str)> {
    let (namespace, name) = id.split_once('/').unwrap_or(("openlynx", id));
    ensure!(
        !namespace.is_empty()
            && !name.trim().is_empty()
            && name.trim() == name
            && !name.chars().any(char::is_control),
        "invalid model ID"
    );
    Ok((namespace, name))
}

fn is_gemini_provider(id: &str) -> bool {
    matches!(id, "google" | "google-vertex")
}

/// Check a validated catalog suggestion against the console ID limit and the provider's model path.
pub fn accepts_catalog_model(provider: &str, model: &str) -> bool {
    provider.len() + 1 + model.len() <= MAX_RESOURCE_ID_BYTES
        && (!is_gemini_provider(provider) || llm::valid_gemini_upstream_model(model))
}

fn expand_custom_provider_urls(
    primary_url: &str,
    apis: &[openlynx_provider::Api],
) -> Result<Vec<String>> {
    for (i, api) in apis.iter().enumerate() {
        ensure!(
            !apis[..i].contains(api),
            "custom provider apis must not contain duplicates"
        );
    }
    let (origin, primary_path) = llm::EndpointPath::split_url(primary_url)?;
    let primary_path = primary_path.with_api(to_llm_api(apis[0]))?;
    let primary_api = to_provider_api(primary_path.api());
    ensure!(
        apis[0] == primary_api,
        "custom provider primary api must match api_base"
    );
    let (before_query, query) = match primary_url.split_once('?') {
        Some((base, q)) => (base, format!("?{q}")),
        None => (primary_url, String::new()),
    };
    let after_scheme = before_query
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or("");
    let raw_path = after_scheme
        .find('/')
        .map(|i| &after_scheme[i..])
        .unwrap_or("");
    let prefix = if matches!(
        primary_api,
        openlynx_provider::Api::GenerateContent | openlynx_provider::Api::EmbedContent
    ) {
        raw_path
            .rfind("/models/")
            .map(|i| &raw_path[..i])
            .context("invalid Gemini api_base path")?
    } else if primary_api == openlynx_provider::Api::SystemOne {
        raw_path
            .strip_suffix("/systemone")
            .or_else(|| raw_path.strip_suffix("/decisions"))
            .context("api_base path does not match primary api")?
    } else {
        raw_path
            .strip_suffix(primary_api.endpoint_suffix())
            .context("api_base path does not match primary api")?
    };
    let mut urls = Vec::with_capacity(apis.len());
    urls.push(primary_url.to_owned());
    for &extra in &apis[1..] {
        let adjusted_prefix =
            if extra == openlynx_provider::Api::GeminiDecisions && !prefix.ends_with("/v1beta") {
                prefix.strip_suffix("/v1").map_or_else(
                    || format!("{prefix}/v1beta"),
                    |base| format!("{base}/v1beta"),
                )
            } else if extra == openlynx_provider::Api::Decisions && prefix.ends_with("/v1beta") {
                format!("{}/v1", &prefix[..prefix.len() - "/v1beta".len()])
            } else {
                prefix.to_owned()
            };
        urls.push(format!(
            "{origin}{adjusted_prefix}{}{query}",
            extra.endpoint_suffix()
        ));
    }
    Ok(urls)
}

const fn to_provider_api(api: llm::Api) -> openlynx_provider::Api {
    match api {
        llm::Api::ChatCompletions => openlynx_provider::Api::ChatCompletions,
        llm::Api::Responses => openlynx_provider::Api::Responses,
        llm::Api::Messages => openlynx_provider::Api::Messages,
        llm::Api::GenerateContent => openlynx_provider::Api::GenerateContent,
        llm::Api::Interactions => openlynx_provider::Api::Interactions,
        llm::Api::Embeddings => openlynx_provider::Api::Embeddings,
        llm::Api::EmbedContent => openlynx_provider::Api::EmbedContent,
        llm::Api::SystemOne => openlynx_provider::Api::SystemOne,
        llm::Api::Decisions => openlynx_provider::Api::Decisions,
        llm::Api::GeminiDecisions => openlynx_provider::Api::GeminiDecisions,
    }
}

const fn to_llm_api(api: openlynx_provider::Api) -> llm::Api {
    match api {
        openlynx_provider::Api::ChatCompletions => llm::Api::ChatCompletions,
        openlynx_provider::Api::Responses => llm::Api::Responses,
        openlynx_provider::Api::Messages => llm::Api::Messages,
        openlynx_provider::Api::GenerateContent => llm::Api::GenerateContent,
        openlynx_provider::Api::Interactions => llm::Api::Interactions,
        openlynx_provider::Api::Embeddings => llm::Api::Embeddings,
        openlynx_provider::Api::EmbedContent => llm::Api::EmbedContent,
        openlynx_provider::Api::SystemOne => llm::Api::SystemOne,
        openlynx_provider::Api::Decisions => llm::Api::Decisions,
        openlynx_provider::Api::GeminiDecisions => llm::Api::GeminiDecisions,
    }
}

const fn model_type_workload(kind: openlynx_provider::ModelType) -> Workload {
    match kind {
        openlynx_provider::ModelType::Chat => Workload::Chat,
        openlynx_provider::ModelType::Embedding => Workload::Embedding,
        openlynx_provider::ModelType::Decision => Workload::Decision,
    }
}

fn required_env(name: &str, lookup: impl FnOnce(&str) -> Option<String>) -> Result<String> {
    lookup(name)
        .filter(|v| !v.is_empty())
        .with_context(|| format!("missing or empty environment variable {name}"))
}

fn expand_builtin_provider_urls(provider_id: &str, raw: &str) -> Result<Vec<String>> {
    let (origin, host, raw_path, query) = llm::EndpointPath::split_base_url(raw)
        .map_err(|_| anyhow::anyhow!("api_base must be a valid HTTP(S) URL"))?;

    if llm::EndpointPath::split_url(raw).is_ok() {
        return Ok(vec![raw.to_owned()]);
    }

    let path = raw_path.trim_end_matches('/');

    match provider_id {
        "azure" => {
            if path.ends_with("/openai/v1") {
                Ok(vec![
                    format!("{origin}{path}/chat/completions{query}"),
                    format!("{origin}{path}/responses{query}"),
                    format!("{origin}{path}/embeddings{query}"),
                ])
            } else if path.ends_with("/openai") {
                Ok(vec![
                    format!("{origin}{path}/v1/chat/completions{query}"),
                    format!("{origin}{path}/v1/responses{query}"),
                    format!("{origin}{path}/v1/embeddings{query}"),
                ])
            } else if path.ends_with("/anthropic/v1") {
                Ok(vec![format!("{origin}{path}/messages{query}")])
            } else if path.ends_with("/anthropic") {
                Ok(vec![format!("{origin}{path}/v1/messages{query}")])
            } else if path
                .strip_prefix("/api/projects/")
                .is_some_and(|project| !project.is_empty() && !project.contains('/'))
            {
                Ok(vec![
                    format!("{origin}{path}/openai/v1/chat/completions{query}"),
                    format!("{origin}{path}/openai/v1/responses{query}"),
                    format!("{origin}{path}/openai/v1/embeddings{query}"),
                ])
            } else if path.is_empty() {
                if host.ends_with(".openai.azure.com") {
                    Ok(vec![
                        format!("{origin}/openai/v1/chat/completions{query}"),
                        format!("{origin}/openai/v1/responses{query}"),
                        format!("{origin}/openai/v1/embeddings{query}"),
                    ])
                } else {
                    Ok(vec![
                        format!("{origin}/openai/v1/chat/completions{query}"),
                        format!("{origin}/openai/v1/responses{query}"),
                        format!("{origin}/anthropic/v1/messages{query}"),
                        format!("{origin}/openai/v1/embeddings{query}"),
                    ])
                }
            } else {
                bail!(
                    "api_base must be an Azure AI Foundry resource URL, an /openai/v1 base URL, or a complete model endpoint"
                );
            }
        }
        "google-vertex" => {
            let vertex_endpoints = |base_prefix: &str| {
                vec![
                    format!("{base_prefix}/models/{{model}}:generateContent{query}"),
                    format!("{base_prefix}/models/{{model}}:embedContent{query}"),
                ]
            };
            let is_vertex_project_prefix = |prefix: &str| {
                matches!(prefix, "/v1" | "/v1beta1")
                    || prefix
                        .strip_prefix("/v1/")
                        .or_else(|| prefix.strip_prefix("/v1beta1/"))
                        .is_some_and(|rest| {
                            let parts: Vec<&str> = rest.split('/').collect();
                            parts.len() == 4
                                && parts[0] == "projects"
                                && !parts[1].is_empty()
                                && parts[2] == "locations"
                                && !parts[3].is_empty()
                        })
            };
            if let Some(prefix) = path.strip_suffix("/publishers/google") {
                ensure!(
                    is_vertex_project_prefix(prefix),
                    "api_base must be a Vertex AI endpoint URL or a complete model endpoint"
                );
                Ok(vertex_endpoints(&format!("{origin}{path}")))
            } else if is_vertex_project_prefix(path) {
                Ok(vertex_endpoints(&format!(
                    "{origin}{path}/publishers/google"
                )))
            } else if path.is_empty() {
                Ok(vertex_endpoints(&format!("{origin}/v1/publishers/google")))
            } else {
                bail!("api_base must be a Vertex AI endpoint URL or a complete model endpoint");
            }
        }
        "amazon-bedrock" => {
            if path.ends_with("/openai/v1") || path == "/v1" {
                Ok(vec![
                    format!("{origin}{path}/chat/completions{query}"),
                    format!("{origin}{path}/responses{query}"),
                ])
            } else if path.ends_with("/openai") {
                Ok(vec![
                    format!("{origin}{path}/v1/chat/completions{query}"),
                    format!("{origin}{path}/v1/responses{query}"),
                ])
            } else if path.ends_with("/anthropic/v1") {
                Ok(vec![format!("{origin}{path}/messages{query}")])
            } else if path.ends_with("/anthropic") {
                Ok(vec![format!("{origin}{path}/v1/messages{query}")])
            } else if path.is_empty() {
                Ok(vec![
                    format!("{origin}/openai/v1/chat/completions{query}"),
                    format!("{origin}/openai/v1/responses{query}"),
                    format!("{origin}/anthropic/v1/messages{query}"),
                ])
            } else {
                bail!(
                    "api_base must be an Amazon Bedrock endpoint URL (e.g. bedrock-runtime or bedrock-mantle host) or a complete model endpoint"
                );
            }
        }
        _ => bail!("built-in provider endpoints are fixed"),
    }
}

fn upstream(urls: &[&str], key: &str) -> Result<llm::Provider> {
    ensure!(
        !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()),
        "invalid upstream api_key"
    );
    let mut urls = urls.iter();
    let (origin, first) =
        llm::EndpointPath::split_url(urls.next().context("provider requires an endpoint")?)?;
    let mut endpoints = vec![first];
    for url in urls {
        let (other_origin, path) = llm::EndpointPath::split_url(url)?;
        ensure!(
            origin == other_origin,
            "provider endpoints must share an origin"
        );
        endpoints.push(path);
    }
    Ok(llm::Provider {
        api: None,
        native_chat: true,
        base_url: origin,
        endpoints,
        api_key: Some(key.to_owned()),
        auth: llm::UpstreamAuth::ProtocolDefault,
        transport: Default::default(),
    })
}

fn expand(
    value: &mut serde_yaml::Value,
    lookup: &impl Fn(&str) -> Option<String>,
    bytes: &mut usize,
) -> Result<()> {
    use serde_yaml::Value;
    match value {
        Value::String(text) => {
            if let Some(name) = text.strip_prefix("env.") {
                ensure!(
                    !name.is_empty()
                        && name.bytes().enumerate().all(|(i, b)| b == b'_'
                            || b.is_ascii_alphabetic()
                            || (i > 0 && b.is_ascii_digit())),
                    "invalid environment variable reference"
                );
                *text = required_env(name, lookup)?;
            }
            *bytes = bytes.saturating_add(text.len());
            ensure!(
                *bytes <= MAX_CONFIG_BYTES,
                "expanded configuration exceeds size limit"
            );
        }
        Value::Sequence(items) => {
            for item in items {
                expand(item, lookup, bytes)?;
            }
        }
        Value::Mapping(items) => {
            for item in items.values_mut() {
                expand(item, lookup, bytes)?;
            }
        }
        Value::Tagged(_) => bail!("YAML tags are not supported"),
        Value::Null => bail!("expected a value; omit optional fields or use an empty list"),
        _ => {}
    }
    Ok(())
}
