use crate::{Usage, runtime::Failure};
use openlynx_codec::usage;
use openlynx_protocol::interactions as iw;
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
    Ok(())
}

pub(super) fn response(
    mut value: Value,
    public_model: &str,
) -> Result<(Value, Option<Usage>), Failure> {
    let obj = value.as_object().ok_or_else(Failure::upstream)?;
    let has_answers = obj.get("answers").is_some_and(Value::is_object)
        || obj
            .get("prompt_feedback")
            .and_then(|f| f.get("block_reason"))
            .is_some_and(Value::is_string);
    if !has_answers {
        return Err(Failure::upstream());
    }
    let usage = parse_usage(obj.get("usage"))?;
    if obj.contains_key("model") {
        value["model"] = json!(public_model);
    }
    Ok((value, usage))
}

fn parse_usage(usage: Option<&Value>) -> Result<Option<Usage>, Failure> {
    let Some(usage) = usage.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let wire: iw::Usage = serde_json::from_value(usage.clone()).map_err(|_| Failure::upstream())?;
    usage::interactions::to_ir(Some(wire)).map_err(|_| Failure::upstream())
}
