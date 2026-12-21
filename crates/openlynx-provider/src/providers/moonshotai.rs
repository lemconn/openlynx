// Generated from models.dev experimental/v2.0/providers/moonshotai.json. Run `make provider ID=moonshotai` to refresh.
use crate::{Api, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "moonshotai",
    name: "Moonshot AI",
    featured: false,
    doc: Some("https://platform.kimi.ai/docs/api/chat"),
    key_env: Some("MOONSHOT_API_KEY"),
    models: &[
        ModelInfo {
            id: "kimi-k3",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(1048576),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "kimi-k3.1-pro",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(1048576),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "kimi-k3.1-pro-highspeed",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(1048576),
            reasoning: true,
            tools: true,
            vision: true,
        },
    ],
    endpoints: &[
        ProviderEndpoint {
            api: Api::ChatCompletions,
            url: "https://api.moonshot.ai/v1/chat/completions",
        },
        ProviderEndpoint {
            api: Api::Responses,
            url: "https://api.moonshot.ai/v1/responses",
        },
        ProviderEndpoint {
            api: Api::Messages,
            url: "https://api.moonshot.ai/anthropic/v1/messages",
        },
    ],
};
