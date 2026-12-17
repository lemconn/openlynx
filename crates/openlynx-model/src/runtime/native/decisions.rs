use super::validate_cache_write;
use crate::{Usage, runtime::Failure};
use serde_json::{Value, json};

pub(super) fn validate_request(value: &Value) -> Result<(), Failure> {
    let invalid = || Failure::invalid("Invalid native Decision request envelope");
    let obj = value.as_object().ok_or_else(invalid)?;
    if obj.contains_key("stream") {
        return Err(invalid());
    }
    let input = obj.get("input").ok_or_else(invalid)?;
    match input {
        Value::String(s) if !s.is_empty() => {}
        Value::Array(arr) if !arr.is_empty() => {}
        _ => return Err(invalid()),
    }
    if obj
        .get("questions")
        .and_then(Value::as_array)
        .is_none_or(|q| q.is_empty())
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn response(
    mut value: Value,
    public_model: &str,
) -> Result<(Value, Option<Usage>), Failure> {
    let obj = value.as_object().ok_or_else(Failure::upstream)?;
    if !obj.get("answers").is_some_and(Value::is_array) {
        return Err(Failure::upstream());
    }
    let usage = parse_usage(obj.get("usage"))?;
    value["model"] = json!(public_model);
    Ok((value, usage))
}

fn parse_usage(usage: Option<&Value>) -> Result<Option<Usage>, Failure> {
    let Some(usage) = usage.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = usage.as_object().ok_or_else(Failure::upstream)?;
    let input = obj
        .get("input_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(Failure::upstream)?;
    let output = match obj.get("output_tokens") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().ok_or_else(Failure::upstream)?,
    };
    let total = input.checked_add(output).ok_or_else(Failure::upstream)?;
    if let Some(reported) = obj.get("total_tokens").filter(|v| !v.is_null())
        && reported.as_u64() != Some(total)
    {
        return Err(Failure::upstream());
    }
    if let Some(details) = obj.get("input_tokens_details").filter(|v| !v.is_null()) {
        validate_cache_write(details, input)?;
    }
    Ok(Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_creation: None,
        prompt_tokens_details: None,
        completion_tokens_details: None,
    }))
}
