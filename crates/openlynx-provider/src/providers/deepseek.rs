// Generated from models.dev experimental/v2.0/providers/deepseek.json. Run `make provider ID=deepseek` to refresh.
use crate::{Api, EndpointMode, ModelCost, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "deepseek",
    name: "DeepSeek",
    featured: true,
    endpoint_mode: EndpointMode::Fixed,
    base_url_placeholder: None,
    doc: Some("https://api-docs.deepseek.com/quick_start/pricing"),
    key_env: Some("DEEPSEEK_API_KEY"),
    models: &[
        ModelInfo {
            id: "deepseek-flash",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(393216),
            reasoning: true,
            tools: true,
            vision: true,
            cost: Some(ModelCost {
                input: 0.15,
                output: 0.6,
                cache_read: Some(0.003),
                cache_write: None,
            }),
        },
        ModelInfo {
            id: "deepseek-v4-pro",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(393216),
            reasoning: true,
            tools: true,
            vision: false,
            cost: Some(ModelCost {
                input: 0.66,
                output: 1.98,
                cache_read: Some(0.022),
                cache_write: None,
            }),
        },
    ],
    endpoints: &[
        ProviderEndpoint {
            api: Api::ChatCompletions,
            url: "https://api.deepseek.com/chat/completions",
        },
        ProviderEndpoint {
            api: Api::Responses,
            url: "https://api.deepseek.com/responses",
        },
        ProviderEndpoint {
            api: Api::Messages,
            url: "https://api.deepseek.com/anthropic/v1/messages",
        },
    ],
};
