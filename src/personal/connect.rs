use std::collections::BTreeSet;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures::StreamExt;
use openlynx_connect::{AgentId, ConnectEnv, ConnectError, GatewaySpec, ModelTiers};
use openlynx_control::Error;
use openlynx_model::Workload;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Console,
    http::{ApiError, invalid_json},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConnectInput {
    key_id: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    model_tiers: ModelTiers,
    #[serde(default)]
    mcps: Vec<String>,
}

struct ConnectApiError(ConnectError);

impl From<ConnectError> for ConnectApiError {
    fn from(error: ConnectError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ConnectApiError {
    fn into_response(self) -> Response {
        let message = self.0.to_string();
        let (status, code) = match self.0 {
            ConnectError::UnknownAgent => (StatusCode::NOT_FOUND, "not_found"),
            ConnectError::NotInstalled(_)
            | ConnectError::InvalidRequest(_)
            | ConnectError::MalformedConfig { .. } => (StatusCode::BAD_REQUEST, "invalid_resource"),
            ConnectError::ConcurrentModification(_) => (StatusCode::CONFLICT, "conflict"),
            ConnectError::Io { .. } => (StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable"),
        };
        (
            status,
            Json(json!({ "error": { "code": code, "message": message } })),
        )
            .into_response()
    }
}

fn connect_env(console: &Console) -> Result<ConnectEnv, ConnectApiError> {
    ConnectEnv::from_process(console.connect_dir.clone()).map_err(ConnectApiError)
}

async fn build_spec(
    console: &Console,
    agent_id: AgentId,
    input: ConnectInput,
    mask_secret: bool,
) -> Result<GatewaySpec, Response> {
    let state = console.state.lock().await;
    if !state.writable {
        return Err(ApiError(Error::Storage).into_response());
    }
    let Some(secret) = state.config.keys.get(&input.key_id) else {
        return Err(ApiError(Error::NotFound).into_response());
    };
    let compiled = state
        .config
        .compile_for_console()
        .map_err(|msg| ApiError(Error::InvalidResource(msg)).into_response())?;

    let chat_models: Vec<String> = compiled
        .llm
        .models
        .iter()
        .filter(|(_, m)| m.workload == Workload::Chat)
        .map(|(name, _)| name.clone())
        .collect();

    let default_model = input
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(ref model) = default_model
        && !chat_models.iter().any(|m| m == model)
    {
        return Err(ConnectApiError(ConnectError::InvalidRequest(format!(
            "Unknown chat model '{model}'."
        )))
        .into_response());
    }

    if default_model.is_none() && input.mcps.is_empty() {
        return Err(ConnectApiError(ConnectError::InvalidRequest(
            "Select a default model or at least one MCP server.".to_string(),
        ))
        .into_response());
    }

    let validate_tier = |raw: Option<String>, def: &str| -> Result<Option<String>, Response> {
        let Some(name) = raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if name == def {
            return Ok(None);
        }
        if !chat_models.iter().any(|m| m == name) {
            return Err(ConnectApiError(ConnectError::InvalidRequest(format!(
                "Unknown chat model '{name}'."
            )))
            .into_response());
        }
        Ok(Some(name.to_string()))
    };

    let model_tiers = match default_model.as_deref() {
        Some(def) if agent_id == AgentId::ClaudeCode => ModelTiers {
            opus: validate_tier(input.model_tiers.opus, def)?,
            sonnet: validate_tier(input.model_tiers.sonnet, def)?,
            haiku: validate_tier(input.model_tiers.haiku, def)?,
        },
        _ => ModelTiers::default(),
    };

    let mut seen_mcps = BTreeSet::new();
    let mut mcps = Vec::new();
    for id in input.mcps {
        let id = id.trim().to_string();
        if !compiled.mcp.servers.contains_key(&id) {
            return Err(ConnectApiError(ConnectError::InvalidRequest(format!(
                "Unknown MCP service '{id}'."
            )))
            .into_response());
        }
        if seen_mcps.insert(id.clone()) {
            mcps.push(id);
        }
    }

    let api_key = if mask_secret {
        "••••••••".to_string()
    } else {
        secret.clone()
    };

    Ok(GatewaySpec {
        origin: console.origin.clone(),
        key_id: input.key_id,
        api_key,
        default_model,
        model_tiers,
        chat_models,
        mcps,
    })
}

pub(super) async fn list(State(console): State<Arc<Console>>) -> Response {
    let _guard = console.connect_lock.lock().await;
    let env = match connect_env(&console) {
        Ok(env) => env,
        Err(err) => return err.into_response(),
    };
    match openlynx_connect::list_agents(&env, &console.origin) {
        Ok(agents) => Json(agents).into_response(),
        Err(err) => ConnectApiError(err).into_response(),
    }
}

pub(super) async fn preview(
    State(console): State<Arc<Console>>,
    Path(id): Path<String>,
    body: Result<Json<ConnectInput>, JsonRejection>,
) -> Response {
    let agent_id = match AgentId::from_str(&id) {
        Ok(id) => id,
        Err(err) => return ConnectApiError(err).into_response(),
    };
    let input = match body {
        Ok(Json(input)) => input,
        Err(err) => return invalid_json(err),
    };
    let spec = match build_spec(&console, agent_id, input, true).await {
        Ok(spec) => spec,
        Err(resp) => return resp,
    };
    let _guard = console.connect_lock.lock().await;
    let env = match connect_env(&console) {
        Ok(env) => env,
        Err(err) => return err.into_response(),
    };
    match openlynx_connect::preview_connect(&env, agent_id, &spec) {
        Ok(preview) => Json(preview).into_response(),
        Err(err) => ConnectApiError(err).into_response(),
    }
}

pub(super) async fn connect(
    State(console): State<Arc<Console>>,
    Path(id): Path<String>,
    body: Result<Json<ConnectInput>, JsonRejection>,
) -> Response {
    let agent_id = match AgentId::from_str(&id) {
        Ok(id) => id,
        Err(err) => return ConnectApiError(err).into_response(),
    };
    let input = match body {
        Ok(Json(input)) => input,
        Err(err) => return invalid_json(err),
    };
    let spec = match build_spec(&console, agent_id, input, false).await {
        Ok(spec) => spec,
        Err(resp) => return resp,
    };
    let _guard = console.connect_lock.lock().await;
    let env = match connect_env(&console) {
        Ok(env) => env,
        Err(err) => return err.into_response(),
    };
    match openlynx_connect::connect_agent(&env, agent_id, &spec) {
        Ok(view) => Json(view).into_response(),
        Err(err) => ConnectApiError(err).into_response(),
    }
}

pub(super) async fn disconnect(
    State(console): State<Arc<Console>>,
    Path(id): Path<String>,
) -> Response {
    let agent_id = match AgentId::from_str(&id) {
        Ok(id) => id,
        Err(err) => return ConnectApiError(err).into_response(),
    };
    let _guard = console.connect_lock.lock().await;
    let env = match connect_env(&console) {
        Ok(env) => env,
        Err(err) => return err.into_response(),
    };
    match openlynx_connect::disconnect_agent(&env, agent_id, &console.origin) {
        Ok(view) => Json(view).into_response(),
        Err(err) => ConnectApiError(err).into_response(),
    }
}

const MAX_TEST_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum TestProtocol {
    ChatCompletions,
    Responses,
    Messages,
    GenerateContent,
    Interactions,
    Embeddings,
    EmbedContent,
    #[serde(rename = "systemone")]
    SystemOne,
    Decisions,
    GeminiDecisions,
    Mcp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProtocolTestInput {
    protocol: TestProtocol,
    target: String,
    key_id: String,
}

#[derive(Serialize)]
pub(super) struct ProtocolTestResult {
    method: &'static str,
    url: String,
    request_headers: Vec<(String, String)>,
    request_body: String,
    status: u16,
    duration_ms: u64,
    response_body: String,
    truncated: bool,
}

fn test_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(|err| err.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn validate_test_target(protocol: TestProtocol, raw: &str) -> Result<String, &'static str> {
    let target = raw.trim();
    if target.is_empty() || target.len() > 256 || target == "." || target == ".." {
        return Err("Enter a valid target model or MCP service name.");
    }
    if target
        .chars()
        .any(|c| matches!(c, '?' | '#' | '\\') || c.is_whitespace() || c.is_control())
    {
        return Err("Target name contains invalid characters.");
    }
    if matches!(
        protocol,
        TestProtocol::Mcp | TestProtocol::GenerateContent | TestProtocol::EmbedContent
    ) && target.contains('/')
    {
        return Err("Target name for this protocol cannot contain '/'.");
    }
    Ok(target.to_string())
}

pub(super) async fn protocol_test(
    State(console): State<Arc<Console>>,
    body: Result<Json<ProtocolTestInput>, JsonRejection>,
) -> Response {
    let input = match body {
        Ok(Json(input)) => input,
        Err(err) => return invalid_json(err),
    };
    let target = match validate_test_target(input.protocol, &input.target) {
        Ok(target) => target,
        Err(msg) => return ApiError(Error::InvalidResource(msg)).into_response(),
    };

    let secret = {
        let state = console.state.lock().await;
        if !state.writable {
            return ApiError(Error::Storage).into_response();
        }
        let Some(secret) = state.config.keys.get(&input.key_id) else {
            return ApiError(Error::NotFound).into_response();
        };
        secret.clone()
    };

    let origin = &console.origin;
    let (url, auth_header, extra_headers, payload): (
        String,
        (&'static str, String, String),
        Vec<(&'static str, &'static str)>,
        Value,
    ) = match input.protocol {
        TestProtocol::ChatCompletions => (
            format!("{origin}/v1/chat/completions"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![],
            json!({
                "model": target,
                "messages": [{ "role": "user", "content": "Hello" }]
            }),
        ),
        TestProtocol::Responses => (
            format!("{origin}/v1/responses"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![],
            json!({ "model": target, "input": "Hello" }),
        ),
        TestProtocol::Messages => (
            format!("{origin}/v1/messages"),
            ("x-api-key", secret, "••••••••".to_string()),
            vec![("anthropic-version", "2023-06-01")],
            json!({
                "model": target,
                "max_tokens": 1024,
                "messages": [{ "role": "user", "content": "Hello" }]
            }),
        ),
        TestProtocol::GenerateContent => (
            format!("{origin}/v1beta/models/{target}:generateContent"),
            ("x-goog-api-key", secret, "••••••••".to_string()),
            vec![],
            json!({ "contents": [{ "parts": [{ "text": "Hello" }] }] }),
        ),
        TestProtocol::Interactions => (
            format!("{origin}/v1beta/interactions"),
            ("x-goog-api-key", secret, "••••••••".to_string()),
            vec![],
            json!({ "model": target, "input": "Hello" }),
        ),
        TestProtocol::Embeddings => (
            format!("{origin}/v1/embeddings"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![],
            json!({ "model": target, "input": "Hello" }),
        ),
        TestProtocol::EmbedContent => (
            format!("{origin}/v1beta/models/{target}:embedContent"),
            ("x-goog-api-key", secret, "••••••••".to_string()),
            vec![],
            json!({ "content": { "parts": [{ "text": "Hello" }] } }),
        ),
        TestProtocol::SystemOne => (
            format!("{origin}/v1/systemone"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![],
            json!({
                "model": target,
                "state": "Hello",
                "questions": { "ok": { "type": "noul", "instructions": "Is this valid?" } }
            }),
        ),
        TestProtocol::Decisions => (
            format!("{origin}/v1/decisions"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![],
            json!({
                "model": target,
                "state": "Hello",
                "questions": { "ok": { "type": "noul", "instructions": "Is this valid?" } }
            }),
        ),
        TestProtocol::GeminiDecisions => (
            format!("{origin}/v1beta/decisions"),
            ("x-goog-api-key", secret, "••••••••".to_string()),
            vec![],
            json!({
                "model": target,
                "state": "Hello",
                "questions": { "ok": { "type": "noul", "instructions": "Is this valid?" } }
            }),
        ),
        TestProtocol::Mcp => (
            format!("{origin}/mcp/{target}"),
            (
                "Authorization",
                format!("Bearer {secret}"),
                "Bearer ••••••••".to_string(),
            ),
            vec![
                ("Accept", "application/json, text/event-stream"),
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", "tools/list"),
            ],
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list",
                "params": {
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                        "io.modelcontextprotocol/clientInfo": {
                            "name": "openlynx-console",
                            "version": "1"
                        },
                        "io.modelcontextprotocol/clientCapabilities": {}
                    }
                }
            }),
        ),
    };

    let request_body =
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    let mut request_headers = vec![
        (auth_header.0.to_string(), auth_header.2),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    for (k, v) in &extra_headers {
        request_headers.push(((*k).to_string(), (*v).to_string()));
    }

    let client = match test_http_client() {
        Ok(client) => client,
        Err(msg) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": { "code": "client_error", "message": msg } })),
            )
                .into_response();
        }
    };

    let mut req = client
        .post(&url)
        .header(auth_header.0, auth_header.1)
        .header("Content-Type", "application/json");
    for (k, v) in &extra_headers {
        req = req.header(*k, *v);
    }

    let started = Instant::now();
    let resp = match req.body(request_body.clone()).send().await {
        Ok(resp) => resp,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": { "code": "upstream_error", "message": err.to_string() } })),
            )
                .into_response();
        }
    };

    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    let mut truncated = false;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(bytes) = chunk else {
            break;
        };
        let remaining = MAX_TEST_RESPONSE_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            truncated = true;
            break;
        }
        if bytes.len() > remaining {
            buf.extend_from_slice(&bytes[..remaining]);
            truncated = true;
            break;
        }
        buf.extend_from_slice(&bytes);
    }
    let duration_ms = started.elapsed().as_millis() as u64;

    let response_body = if !truncated
        && let Ok(parsed) = serde_json::from_slice::<Value>(&buf)
        && let Ok(pretty) = serde_json::to_string_pretty(&parsed)
    {
        pretty
    } else {
        String::from_utf8_lossy(&buf).into_owned()
    };

    Json(ProtocolTestResult {
        method: "POST",
        url,
        request_headers,
        request_body,
        status,
        duration_ms,
        response_body,
        truncated,
    })
    .into_response()
}
