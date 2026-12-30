use super::Failure;
use crate::{Request, Workload, config::Api};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use openlynx_codec::{chat::ChatRequestContext, embedding::EmbeddingRequestContext};
use serde_json::Value;

/// Canonical public inference and discovery paths, shared with endpoint discovery.
pub mod paths {
    pub const MODELS: &str = "/v1/models";
    pub const CHAT_COMPLETIONS: &str = "/v1/chat/completions";
    pub const RESPONSES: &str = "/v1/responses";
    pub const MESSAGES: &str = "/v1/messages";
    pub const EMBEDDINGS: &str = "/v1/embeddings";
    pub const EMBED_CONTENT: &str = "/v1beta/models/{model}:embedContent";
    pub const BATCH_EMBED_CONTENTS: &str = "/v1beta/models/{model}:batchEmbedContents";
    pub const SYSTEMONE: &str = "/v1/systemone";
    pub const DECISIONS: &str = "/v1/decisions";
    pub const GEMINI_DECISIONS: &str = "/v1beta/decisions";
    pub const GENERATE_CONTENT: &str = "/v1beta/models/{model}:generateContent";
    pub const STREAM_GENERATE_CONTENT: &str = "/v1beta/models/{model}:streamGenerateContent";
    pub const INTERACTIONS: &str = "/v1beta/interactions";
}

pub(super) struct Endpoint {
    pub api: Api,
    pub workload: Workload,
    pub(super) model: Option<String>,
    pub(super) streaming: bool,
    pub(super) batch: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Route {
    Models,
    Inference(Api),
    Unknown,
}

impl Route {
    pub(super) fn identify(path: &str) -> Self {
        match path {
            paths::MODELS => Self::Models,
            paths::CHAT_COMPLETIONS => Self::Inference(Api::ChatCompletions),
            paths::RESPONSES => Self::Inference(Api::Responses),
            paths::EMBEDDINGS => Self::Inference(Api::Embeddings),
            paths::SYSTEMONE => Self::Inference(Api::SystemOne),
            paths::DECISIONS => Self::Inference(Api::Decisions),
            paths::GEMINI_DECISIONS => Self::Inference(Api::GeminiDecisions),
            paths::MESSAGES => Self::Inference(Api::Messages),
            paths::INTERACTIONS | "/v1/interactions" => Self::Inference(Api::Interactions),
            path if path.starts_with("/v1beta/models/") || path.starts_with("/v1/models/") => {
                if path.ends_with(":embedContent") || path.ends_with(":batchEmbedContents") {
                    Self::Inference(Api::EmbedContent)
                } else {
                    Self::Inference(Api::GenerateContent)
                }
            }
            _ => Self::Unknown,
        }
    }

    pub(super) fn protocol(self) -> &'static str {
        match self {
            Self::Models => "models",
            Self::Inference(api) => api.as_str(),
            Self::Unknown => "unknown",
        }
    }

    pub(super) fn api(self) -> Option<Api> {
        match self {
            Self::Inference(api) => Some(api),
            _ => None,
        }
    }

    pub(super) fn parse(self, uri: &Uri, method: &Method) -> Result<Endpoint, Failure> {
        let Self::Inference(api) = self else {
            return Err(Failure::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Unknown endpoint",
            ));
        };
        let workload = api.workload();
        let (model, streaming, batch) = if matches!(api, Api::GenerateContent | Api::EmbedContent) {
            let (_, model_path) = uri
                .path()
                .split_once("/models/")
                .expect("recognized Gemini path");
            let (model, action) = model_path
                .rsplit_once(':')
                .ok_or_else(|| Failure::invalid("Invalid Gemini model endpoint"))?;
            // This is the public lookup key. Upstream Gemini resource names are validated separately.
            let model = percent_encoding::percent_decode_str(model)
                .decode_utf8()
                .map_err(|_| Failure::invalid("Invalid Gemini model alias"))?;
            if model.trim() != model
                || model.contains(['%', '\\'])
                || model.chars().any(char::is_control)
                || model.split('/').any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(Failure::invalid("Invalid Gemini model alias"));
            }
            let (streaming, batch) = match (api, action) {
                (Api::GenerateContent, "generateContent") => (false, false),
                (Api::GenerateContent, "streamGenerateContent") => (true, false),
                (Api::EmbedContent, "embedContent") => (false, false),
                (Api::EmbedContent, "batchEmbedContents") => (false, true),
                _ => {
                    return Err(Failure::new(
                        StatusCode::NOT_FOUND,
                        "not_found",
                        "Unknown endpoint",
                    ));
                }
            };
            (Some(model.into_owned()), streaming, batch)
        } else {
            (None, false, false)
        };
        if method != Method::POST {
            return Err(Failure::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST is required",
            ));
        }
        validate_query(uri, Some(api), streaming)?;
        Ok(Endpoint {
            api,
            workload,
            model,
            streaming,
            batch,
        })
    }
}

impl Endpoint {
    pub(super) fn decode(&self, value: Value) -> Result<Request, Failure> {
        let result = match self.workload {
            Workload::Chat => self
                .api
                .chat_format()
                .expect("chat api has chat format")
                .codec()
                .request_to_ir(
                    value,
                    &ChatRequestContext {
                        path_model: self.model.as_deref(),
                        streaming: self.streaming,
                    },
                )
                .map(Request::Chat),
            Workload::Embedding => self
                .api
                .embedding_format()
                .expect("embedding api has embedding format")
                .codec()
                .request_to_ir(
                    value,
                    &EmbeddingRequestContext {
                        path_model: self.model.as_deref(),
                        batch: self.batch,
                    },
                )
                .map(Request::Embedding),
            Workload::Decision => self
                .api
                .decision_format()
                .expect("decision api has decision format")
                .codec()
                .request_to_ir(value)
                .map(Request::Decision),
        };
        result.map_err(|err| {
            tracing::warn!(
                target: "openlynx::request",
                api = self.api.as_str(),
                error = %err,
                "Failed to decode inference request"
            );
            Failure::invalid("Invalid or unsupported request")
                .with_detail(format!("Request decode failed: {err}"))
        })
    }
}

pub(super) fn credential(api: Option<Api>, headers: &HeaderMap) -> Result<Option<&str>, Failure> {
    let names = ["authorization", "x-api-key", "x-goog-api-key"];
    let mut supplied = names
        .into_iter()
        .flat_map(|name| headers.get_all(name).iter().map(move |value| (name, value)));
    let Some((name, value)) = supplied.next() else {
        return Ok(None);
    };
    if supplied.next().is_some() {
        return Err(Failure::unauthorized());
    }
    let value = value.to_str().map_err(|_| Failure::unauthorized())?;
    let value = match name {
        "authorization" => {
            let (scheme, secret) = value.split_once(' ').ok_or_else(Failure::unauthorized)?;
            if !scheme.eq_ignore_ascii_case("bearer") {
                return Err(Failure::unauthorized());
            }
            secret
        }
        "x-api-key" if api == Some(Api::Messages) => value,
        "x-goog-api-key"
            if matches!(
                api,
                Some(
                    Api::GenerateContent
                        | Api::EmbedContent
                        | Api::Interactions
                        | Api::GeminiDecisions
                )
            ) =>
        {
            value
        }
        _ => return Err(Failure::unauthorized()),
    };
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::unauthorized());
    }
    Ok(Some(value))
}

pub(super) fn validate_query(uri: &Uri, api: Option<Api>, streaming: bool) -> Result<(), Failure> {
    // Parse percent-encoded query keys too; credentials are accepted only in headers.
    if let Some(query) = uri.query() {
        let url = reqwest::Url::parse(&format!("http://localhost/?{query}"))
            .map_err(|_| Failure::invalid("Invalid query"))?;
        let mut alt = false;
        let mut beta = false;
        for (key, value) in url.query_pairs() {
            if key == "key" || key == "api_key" || key == "access_token" {
                return Err(Failure::unauthorized().with_detail(format!(
                    "Credentials are not accepted in query parameter: {key}"
                )));
            }
            if api == Some(Api::GenerateContent)
                && streaming
                && key == "alt"
                && value == "sse"
                && !alt
            {
                alt = true;
                continue;
            }
            if api == Some(Api::Messages) && key == "beta" && value == "true" && !beta {
                beta = true;
                continue;
            }
            tracing::warn!(
                target: "openlynx::request",
                api = ?api,
                key = %key,
                "Rejected unsupported query parameter"
            );
            return Err(Failure::invalid("Unsupported query parameter")
                .with_detail(format!("Unsupported query parameter: {key}")));
        }
    }
    Ok(())
}
