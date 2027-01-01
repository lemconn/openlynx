// Generated from models.dev experimental/v2.0/providers/moonshotai.json. Run `make provider ID=moonshotai` to refresh.
use crate::{Api, EndpointMode, ModelCost, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "moonshotai",
    name: "Moonshot AI",
    featured: false,
    endpoint_mode: EndpointMode::Fixed,
    base_url_placeholder: None,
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
            cost: Some(ModelCost {
                input: 3.0,
                output: 15.0,
                cache_read: Some(0.3),
                cache_write: Some(3.0),
            }),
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
            cost: Some(ModelCost {
                input: 2.0,
                output: 10.0,
                cache_read: Some(0.2),
                cache_write: Some(2.0),
            }),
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
            cost: Some(ModelCost {
                input: 4.0,
                output: 20.0,
                cache_read: Some(0.2),
                cache_write: Some(4.0),
            }),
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
