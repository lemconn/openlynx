use super::Api;
use crate::Workload;
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// A protocol-specific, absolute path on a provider's origin, including its query.
#[derive(Clone, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EndpointPath {
    raw: String,
    api_override: Option<Api>,
}

#[derive(Debug, thiserror::Error)]
#[error(
    "api_base must be a complete HTTP(S) endpoint for chat/completions, responses, messages, interactions, embeddings, decisions, systemone, models/<id>:generateContent, or models/<id>:embedContent"
)]
pub struct InvalidEndpoint;

impl EndpointPath {
    fn parse_clean_url(raw: &str) -> Result<Url, InvalidEndpoint> {
        let url = Url::parse(raw).map_err(|_| InvalidEndpoint)?;
        let authority = raw
            .split_once("://")
            .and_then(|(_, rest)| rest.split(['/', '?', '#']).next());
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || authority.is_none_or(|s| s.is_empty() || s.contains('@'))
            || url.port() == Some(0)
            || url.fragment().is_some()
            || raw.contains('\\')
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(InvalidEndpoint);
        }
        Ok(url)
    }

    pub fn split_url(raw: &str) -> Result<(String, Self), InvalidEndpoint> {
        let url = Self::parse_clean_url(raw)?;
        let path = &url[url::Position::BeforePath..];
        Ok((
            url.origin().ascii_serialization(),
            Self::try_from(path.to_owned())?,
        ))
    }

    /// Validate a base URL and return `(origin, lowercase_host, path, query_with_prefix)`.
    pub fn split_base_url(raw: &str) -> Result<(String, String, String, String), InvalidEndpoint> {
        let url = Self::parse_clean_url(raw)?;
        let origin = url.origin().ascii_serialization();
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        let path = url.path().to_owned();
        let query = match raw.split_once('?') {
            Some((_, q)) => format!("?{q}"),
            None => String::new(),
        };
        Ok((origin, host, path, query))
    }

    fn path(&self) -> &str {
        self.raw
            .split_once('?')
            .map_or(&*self.raw, |(path, _)| path)
    }

    fn gemini_target(&self) -> Option<(&str, &str, Api)> {
        if let Some(rest) = self.path().strip_suffix(":generateContent") {
            return rest
                .rsplit_once("/models/")
                .map(|(prefix, model)| (prefix, model, Api::GenerateContent));
        }
        if let Some(rest) = self.path().strip_suffix(":embedContent") {
            return rest
                .rsplit_once("/models/")
                .map(|(prefix, model)| (prefix, model, Api::EmbedContent));
        }
        None
    }

    /// A provider URL can take its model segment from the validated backend binding.
    pub fn uses_backend_model(&self) -> bool {
        matches!(
            self.gemini_target(),
            Some((_, "%7Bmodel%7D" | "{model}", _))
        )
    }

    pub fn api(&self) -> Api {
        if let Some(api) = self.api_override {
            return api;
        }
        if self.path().ends_with("/messages") {
            Api::Messages
        } else if let Some((_, _, api)) = self.gemini_target() {
            api
        } else if self.path().ends_with("/responses") {
            Api::Responses
        } else if self.path().ends_with("/interactions") {
            Api::Interactions
        } else if self.path().ends_with("/embeddings") {
            Api::Embeddings
        } else if self.path().ends_with("/systemone") {
            Api::SystemOne
        } else if self.path().ends_with("/v1beta/decisions") {
            Api::GeminiDecisions
        } else if self.path().ends_with("/decisions") {
            Api::Decisions
        } else {
            Api::ChatCompletions
        }
    }

    pub fn with_api(mut self, api: Api) -> Result<Self, InvalidEndpoint> {
        let compatible = match api {
            Api::SystemOne => {
                self.path().ends_with("/systemone") || self.path().ends_with("/decisions")
            }
            Api::Decisions | Api::GeminiDecisions => self.path().ends_with("/decisions"),
            _ => {
                self.api_override = None;
                self.api() == api
            }
        };
        if !compatible {
            return Err(InvalidEndpoint);
        }
        self.api_override = Some(api);
        Ok(self)
    }

    pub fn workload(&self) -> Workload {
        self.api().workload()
    }

    pub(crate) fn resolve(&self, mut origin: Url, model: &str, variant: bool) -> Url {
        origin.set_query(self.raw.split_once('?').map(|(_, query)| query));
        if let Some((prefix, target, api)) = self.gemini_target() {
            let target = if self.uses_backend_model() {
                model.strip_prefix("models/").unwrap_or(model)
            } else {
                target
            };
            let method = match (api, variant) {
                (Api::GenerateContent, true) => "streamGenerateContent",
                (Api::GenerateContent, false) => "generateContent",
                (Api::EmbedContent, true) => "batchEmbedContents",
                (Api::EmbedContent, false) => "embedContent",
                _ => unreachable!(),
            };
            origin.set_path(&format!("{prefix}/models/{target}:{method}"));
            if api == Api::GenerateContent && variant {
                origin.query_pairs_mut().append_pair("alt", "sse");
            }
        } else {
            origin.set_path(self.path());
        }
        origin
    }
}

impl TryFrom<String> for EndpointPath {
    type Error = InvalidEndpoint;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let endpoint = Self {
            raw: value,
            api_override: None,
        };
        if !endpoint.raw.starts_with('/')
            || endpoint.raw.contains(['#', '\\'])
            || endpoint
                .raw
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(InvalidEndpoint);
        }
        if let Some((_, model, api)) = endpoint.gemini_target() {
            let reserved_query = api == Api::GenerateContent
                && endpoint.raw.split_once('?').is_some_and(|(_, query)| {
                    url::form_urlencoded::parse(query.as_bytes()).any(|(name, _)| name == "alt")
                });
            if (!endpoint.uses_backend_model() && !valid_gemini_model(model)) || reserved_query {
                return Err(InvalidEndpoint);
            }
        } else if ![
            "/chat/completions",
            "/responses",
            "/messages",
            "/interactions",
            "/embeddings",
            "/systemone",
            "/decisions",
        ]
        .iter()
        .any(|suffix| endpoint.path().ends_with(suffix))
        {
            return Err(InvalidEndpoint);
        }
        Ok(endpoint)
    }
}

/// A native Gemini backend accepts a model name or the corresponding `models/<name>` resource.
pub fn valid_gemini_upstream_model(model: &str) -> bool {
    valid_gemini_model(model.strip_prefix("models/").unwrap_or(model))
}

fn valid_gemini_model(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

impl From<EndpointPath> for String {
    fn from(path: EndpointPath) -> Self {
        path.raw
    }
}
