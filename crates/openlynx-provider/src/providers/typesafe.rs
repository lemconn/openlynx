// Generated from models.dev experimental/v2.0/providers/typesafe.json. Run `make provider ID=typesafe` to refresh.
use crate::{Api, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "typesafe",
    name: "TypeSafe",
    doc: Some("https://docs.typesafe.ai/models"),
    key_env: Some("TYPESAFE_API_KEY"),
    models: &[
        ModelInfo {
            id: "jev-1.13.0",
            r#type: ModelType::Decision,
            apis: &[Api::SystemOne],
            context: Some(64000),
            output: None,
            reasoning: false,
            tools: false,
            vision: true,
        },
        ModelInfo {
            id: "jev-1.14.0",
            r#type: ModelType::Decision,
            apis: &[Api::SystemOne],
            context: Some(64000),
            output: None,
            reasoning: false,
            tools: false,
            vision: true,
        },
        ModelInfo {
            id: "jev-latest",
            r#type: ModelType::Decision,
            apis: &[Api::SystemOne],
            context: Some(64000),
            output: None,
            reasoning: false,
            tools: false,
            vision: true,
        },
        ModelInfo {
            id: "jev-preview",
            r#type: ModelType::Decision,
            apis: &[Api::SystemOne],
            context: Some(64000),
            output: None,
            reasoning: false,
            tools: false,
            vision: true,
        },
    ],
    endpoints: &[ProviderEndpoint {
        api: Api::SystemOne,
        url: "https://api.typesafe.ai/v1/systemone",
    }],
};
