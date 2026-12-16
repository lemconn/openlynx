use openlynx_provider::PROVIDERS;
use openlynx_provider::catalog::Catalog;
use serde_json::Value;
use std::collections::BTreeSet;

#[test]
fn bundled_catalog_matches_built_in_providers_and_serializes_cleanly() {
    let serialized = serde_json::to_value(Catalog::bundled()).unwrap();
    let entries = serialized.as_array().unwrap();
    assert_eq!(entries.len(), PROVIDERS.len());

    let mut seen_ids = BTreeSet::new();
    for (entry, provider) in entries.iter().zip(PROVIDERS.iter()) {
        assert!(seen_ids.insert(provider.id));
        assert_eq!(entry["id"].as_str(), Some(provider.id));
        assert_eq!(entry["name"].as_str(), Some(provider.name));
        let apis = entry["apis"].as_array().unwrap();
        assert_eq!(apis.len(), provider.endpoints.len());
        for (api_val, endpoint) in apis.iter().zip(provider.endpoints.iter()) {
            assert_eq!(api_val.as_str(), Some(endpoint.api.as_str()));
        }
        let models = entry["models"].as_array().unwrap();
        assert_eq!(models.len(), provider.models.len());
        for (model_val, model_info) in models.iter().zip(provider.models.iter()) {
            assert_eq!(model_val["id"].as_str(), Some(model_info.id));
            assert!(matches!(
                model_val["type"],
                Value::String(ref kind) if kind == "chat" || kind == "embedding" || kind == "decision"
            ));
        }
    }
}
