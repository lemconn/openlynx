// Generated from models.dev experimental/v2.0/providers/minimax.json. Run `make provider ID=minimax` to refresh.
use crate::{Api, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "minimax",
    name: "MiniMax (minimax.io)",
    featured: false,
    doc: Some("https://platform.minimax.io/docs/guides/quickstart"),
    key_env: Some("MINIMAX_API_KEY"),
    models: &[
        ModelInfo {
            id: "DeepSeek-Flash",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1000000),
            output: Some(393216),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "MiniMax-M3",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1000000),
            output: Some(524288),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "MiniMax-M3.1-Flash",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1000000),
            output: Some(524288),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "MiniMax-M4",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1000000),
            output: Some(262144),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "MiniMax-M4-Highspeed",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1000000),
            output: Some(262144),
            reasoning: true,
            tools: true,
            vision: true,
        },
    ],
    endpoints: &[
        ProviderEndpoint {
            api: Api::Messages,
            url: "https://api.minimax.io/anthropic/v1/messages",
        },
        ProviderEndpoint {
            api: Api::Responses,
            url: "https://api.minimax.io/v1/responses",
        },
        ProviderEndpoint {
            api: Api::ChatCompletions,
            url: "https://api.minimax.io/v1/chat/completions",
        },
    ],
};
