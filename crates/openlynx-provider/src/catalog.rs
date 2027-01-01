//! The bundled model suggestions exposed by the local console.

use crate::{Api, EndpointMode, ModelCost, ModelInfo, ModelType, PROVIDERS, Provider};
use serde::{Deserialize, Serialize};

/// A complete set of suggestions for the built-in providers.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Catalog(Vec<Entry>);

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "is_false")]
    featured: bool,
    #[serde(default, skip_serializing_if = "EndpointMode::is_fixed")]
    endpoint_mode: EndpointMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url_placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    doc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    apis: Vec<Api>,
    models: Vec<CatalogModel>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogModel {
    pub id: String,
    #[serde(default)]
    pub r#type: ModelType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apis: Vec<Api>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reasoning: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tools: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vision: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ModelCost>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl From<&ModelInfo> for CatalogModel {
    fn from(info: &ModelInfo) -> Self {
        Self {
            id: info.id.into(),
            r#type: info.r#type,
            apis: info.apis.to_vec(),
            context: info.context,
            output: info.output,
            reasoning: info.reasoning,
            tools: info.tools,
            vision: info.vision,
            cost: info.cost,
        }
    }
}

impl Entry {
    fn new(provider: &Provider, models: Vec<CatalogModel>) -> Self {
        Self {
            id: provider.id.into(),
            name: provider.name.into(),
            featured: provider.featured,
            endpoint_mode: provider.endpoint_mode,
            base_url_placeholder: provider.base_url_placeholder.map(Into::into),
            doc: provider.doc.map(Into::into),
            key_env: provider.key_env.map(Into::into),
            apis: provider.endpoints.iter().map(|e| e.api).collect(),
            models,
        }
    }
}

impl Catalog {
    /// The offline snapshot, retaining the bundled suggestion order.
    pub fn bundled() -> Self {
        Self(
            PROVIDERS
                .iter()
                .map(|provider| {
                    Entry::new(provider, provider.models.iter().map(Into::into).collect())
                })
                .collect(),
        )
    }
}
