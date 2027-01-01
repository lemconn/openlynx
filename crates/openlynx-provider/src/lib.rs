//! Offline provider catalog. Model IDs are suggestions, never an allowlist.

pub mod catalog;
pub mod providers;

pub use providers::PROVIDERS;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Api {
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
}

impl Api {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat-completions",
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::GenerateContent => "generate-content",
            Self::Interactions => "interactions",
            Self::Embeddings => "embeddings",
            Self::EmbedContent => "embed-content",
            Self::SystemOne => "systemone",
            Self::Decisions => "decisions",
            Self::GeminiDecisions => "gemini-decisions",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ChatCompletions => "Chat Completions",
            Self::Responses => "Responses",
            Self::Messages => "Messages",
            Self::GenerateContent => "Generate Content",
            Self::Interactions => "Interactions",
            Self::Embeddings => "Embeddings",
            Self::EmbedContent => "Embed Content",
            Self::SystemOne => "SystemOne",
            Self::Decisions => "Decisions",
            Self::GeminiDecisions => "Gemini Decisions",
        }
    }

    pub const fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::ChatCompletions => "/chat/completions",
            Self::Responses => "/responses",
            Self::Messages => "/messages",
            Self::GenerateContent => "/models/{model}:generateContent",
            Self::Interactions => "/interactions",
            Self::Embeddings => "/embeddings",
            Self::EmbedContent => "/models/{model}:embedContent",
            Self::SystemOne => "/systemone",
            Self::Decisions | Self::GeminiDecisions => "/decisions",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "chat-completions" => Some(Self::ChatCompletions),
            "responses" => Some(Self::Responses),
            "messages" => Some(Self::Messages),
            "generate-content" => Some(Self::GenerateContent),
            "interactions" => Some(Self::Interactions),
            "embeddings" => Some(Self::Embeddings),
            "embed-content" => Some(Self::EmbedContent),
            "systemone" => Some(Self::SystemOne),
            "decisions" => Some(Self::Decisions),
            "gemini-decisions" => Some(Self::GeminiDecisions),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelType {
    #[default]
    Chat,
    Embedding,
    Decision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderEndpoint {
    pub api: Api,
    pub url: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct ModelCost {
    pub input: f64,
    pub output: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelInfo {
    pub id: &'static str,
    pub r#type: ModelType,
    pub apis: &'static [Api],
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: bool,
    pub tools: bool,
    pub vision: bool,
    pub cost: Option<ModelCost>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointMode {
    #[default]
    Fixed,
    Required,
    Optional,
}

impl EndpointMode {
    pub const fn is_fixed(&self) -> bool {
        matches!(self, Self::Fixed)
    }
}

pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub featured: bool,
    pub endpoint_mode: EndpointMode,
    pub base_url_placeholder: Option<&'static str>,
    pub doc: Option<&'static str>,
    pub key_env: Option<&'static str>,
    pub models: &'static [ModelInfo],
    /// The first endpoint for each workload is the fallback for protocol conversion.
    pub endpoints: &'static [ProviderEndpoint],
}

impl Provider {
    pub fn endpoint_urls(&self) -> Vec<&'static str> {
        self.endpoints.iter().map(|endpoint| endpoint.url).collect()
    }
}

pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().copied().find(|provider| provider.id == id)
}
