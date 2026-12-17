use crate::{EmbeddingUsage, runtime::Failure};
use serde_json::Value;

pub(super) fn validate_request(value: &Value, batch: bool) -> Result<(), Failure> {
    let invalid = || Failure::invalid("Invalid native Gemini embedContent request envelope");
    let obj = value.as_object().ok_or_else(invalid)?;
    if obj.contains_key("stream") {
        return Err(invalid());
    }
    if batch {
        let requests = obj
            .get("requests")
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty())
            .ok_or_else(invalid)?;
        for req in requests {
            let parts = req
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
                .filter(|p| !p.is_empty())
                .ok_or_else(invalid)?;
            if parts.iter().any(|part| !part.is_object()) {
                return Err(invalid());
            }
        }
    } else {
        let parts = obj
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(Value::as_array)
            .filter(|p| !p.is_empty())
            .ok_or_else(invalid)?;
        if parts.iter().any(|part| !part.is_object()) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn validate_embedding_item(item: &Value) -> Result<(), Failure> {
    let values = item
        .get("values")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
        .ok_or_else(Failure::upstream)?;
    if values
        .iter()
        .any(|v| !v.as_f64().is_some_and(f64::is_finite))
    {
        return Err(Failure::upstream());
    }
    Ok(())
}

pub(super) fn response(value: Value, batch: bool) -> Result<(Value, EmbeddingUsage), Failure> {
    let obj = value.as_object().ok_or_else(Failure::upstream)?;
    if batch {
        let embeddings = obj
            .get("embeddings")
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty())
            .ok_or_else(Failure::upstream)?;
        for item in embeddings {
            validate_embedding_item(item)?;
        }
    } else {
        let embedding = obj.get("embedding").ok_or_else(Failure::upstream)?;
        validate_embedding_item(embedding)?;
    }

    let (prompt_tokens, total_tokens) = match obj.get("usageMetadata") {
        None | Some(Value::Null) => (0, 0),
        Some(meta) => {
            let meta = meta.as_object().ok_or_else(Failure::upstream)?;
            let prompt = match meta.get("promptTokenCount") {
                None | Some(Value::Null) => 0,
                Some(v) => v.as_u64().ok_or_else(Failure::upstream)?,
            };
            let total = match meta.get("totalTokenCount") {
                None | Some(Value::Null) => prompt,
                Some(v) => v.as_u64().ok_or_else(Failure::upstream)?,
            };
            if total < prompt {
                return Err(Failure::upstream());
            }
            (prompt, total)
        }
    };

    Ok((
        value,
        EmbeddingUsage {
            prompt_tokens,
            total_tokens,
        },
    ))
}
