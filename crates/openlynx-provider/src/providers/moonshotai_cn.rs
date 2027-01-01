// Generated from models.dev experimental/v2.0/providers/moonshotai-cn.json. Run `make provider ID=moonshotai-cn` to refresh.
use crate::{Api, EndpointMode, ModelCost, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "moonshotai-cn",
    name: "Moonshot AI (China)",
    featured: false,
    endpoint_mode: EndpointMode::Fixed,
    base_url_placeholder: None,
    doc: Some("https://platform.kimi.com/docs/api/chat"),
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
                input: 2.9879,
                output: 14.9395,
                cache_read: Some(0.2988),
                cache_write: Some(2.9879),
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
                input: 1.9437,
                output: 10.1671,
                cache_read: Some(0.1944),
                cache_write: Some(1.9437),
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
                input: 3.8874,
                output: 20.3342,
                cache_read: Some(0.1944),
                cache_write: Some(3.8874),
            }),
        },
    ],
    endpoints: &[
        ProviderEndpoint {
            api: Api::ChatCompletions,
            url: "https://api.moonshot.cn/v1/chat/completions",
        },
        ProviderEndpoint {
            api: Api::Responses,
            url: "https://api.moonshot.cn/v1/responses",
        },
        ProviderEndpoint {
            api: Api::Messages,
            url: "https://api.moonshot.cn/anthropic/v1/messages",
        },
    ],
};
