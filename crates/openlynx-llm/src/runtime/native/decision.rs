use super::validate_cache_write;
use crate::{
    Usage,
    codec::{DecisionFormat, interactions as interactions_codec},
    runtime::Failure,
};
use openlynx_protocol::interactions as iw;
use serde_json::{Value, json};

pub(super) fn validate_request(value: &Value, format: DecisionFormat) -> Result<(), Failure> {
    let invalid = || Failure::invalid("Invalid native Decision request envelope");
    let obj = value.as_object().ok_or_else(invalid)?;
    if obj.contains_key("stream") {
        return Err(invalid());
    }
    match format {
        DecisionFormat::SystemOne => {
            let state = obj.get("state").ok_or_else(invalid)?;
            match state {
                Value::String(s) if !s.is_empty() => {}
                Value::Object(_) | Value::Array(_) => {}
                _ => return Err(invalid()),
            }
            if obj
                .get("questions")
                .and_then(Value::as_object)
                .is_none_or(|q| q.is_empty())
            {
                return Err(invalid());
            }
        }
        DecisionFormat::Decisions => {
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
        }
        DecisionFormat::GeminiDecisions => {
            let input = obj.get("input").ok_or_else(invalid)?;
            match input {
                Value::String(s) if !s.is_empty() => {}
                Value::Object(_) => {}
                Value::Array(arr) if !arr.is_empty() => {}
                _ => return Err(invalid()),
            }
            if obj
                .get("questions")
                .and_then(Value::as_object)
                .is_none_or(|q| q.is_empty())
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

pub(super) fn response(
    mut value: Value,
    public_model: &str,
    format: DecisionFormat,
) -> Result<(Value, Option<Usage>), Failure> {
    let obj = value.as_object().ok_or_else(Failure::upstream)?;
    let has_answers = match format {
        DecisionFormat::SystemOne => obj.get("answers").is_some_and(Value::is_object),
        DecisionFormat::Decisions => obj.get("answers").is_some_and(Value::is_array),
        DecisionFormat::GeminiDecisions => {
            obj.get("answers").is_some_and(Value::is_object)
                || obj
                    .get("prompt_feedback")
                    .and_then(|f| f.get("block_reason"))
                    .is_some_and(Value::is_string)
        }
    };
    if !has_answers {
        return Err(Failure::upstream());
    }

    let usage = match format {
        DecisionFormat::SystemOne => parse_systemone_usage(obj.get("usage"))?,
        DecisionFormat::Decisions => parse_openai_usage(obj.get("usage"))?,
        DecisionFormat::GeminiDecisions => parse_gemini_usage(obj.get("usage"))?,
    };

    if format != DecisionFormat::GeminiDecisions || obj.contains_key("model") {
        value["model"] = json!(public_model);
    }

    Ok((value, usage))
}

fn parse_systemone_usage(usage: Option<&Value>) -> Result<Option<Usage>, Failure> {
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
    Ok(Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_creation: None,
        prompt_tokens_details: None,
        completion_tokens_details: None,
    }))
}

fn parse_openai_usage(usage: Option<&Value>) -> Result<Option<Usage>, Failure> {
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

fn parse_gemini_usage(usage: Option<&Value>) -> Result<Option<Usage>, Failure> {
    let Some(usage) = usage.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let wire: iw::Usage = serde_json::from_value(usage.clone()).map_err(|_| Failure::upstream())?;
    interactions_codec::decode_usage(Some(wire)).map_err(|_| Failure::upstream())
}
