use super::{CodecError, DecisionFormat};
use crate::ir::{DecisionRequest, DecisionResponse, DecisionValue};
use serde_json::Value;
use std::collections::BTreeSet;

mod gemini;
mod openai;
mod systemone;

pub fn decode_request(format: DecisionFormat, value: Value) -> Result<DecisionRequest, CodecError> {
    match format {
        DecisionFormat::SystemOne => systemone::decode_request(value),
        DecisionFormat::Decisions => openai::decode_request(value),
        DecisionFormat::GeminiDecisions => gemini::decode_request(value),
    }
}

pub fn encode_request(
    format: DecisionFormat,
    request: &DecisionRequest,
) -> Result<Value, CodecError> {
    match format {
        DecisionFormat::SystemOne => systemone::encode_request(request),
        DecisionFormat::Decisions => openai::encode_request(request),
        DecisionFormat::GeminiDecisions => gemini::encode_request(request),
    }
}

pub fn decode_response(
    format: DecisionFormat,
    value: Value,
) -> Result<DecisionResponse, CodecError> {
    match format {
        DecisionFormat::SystemOne => systemone::decode_response(value),
        DecisionFormat::Decisions => openai::decode_response(value),
        DecisionFormat::GeminiDecisions => gemini::decode_response(value),
    }
}

pub fn encode_response(
    format: DecisionFormat,
    response: &DecisionResponse,
) -> Result<Value, CodecError> {
    match format {
        DecisionFormat::SystemOne => systemone::encode_response(response),
        DecisionFormat::Decisions => openai::encode_response(response),
        DecisionFormat::GeminiDecisions => gemini::encode_response(response),
    }
}

fn bad(message: &str) -> CodecError {
    CodecError(message.to_owned())
}

fn validate_id(id: &str, seen: &mut BTreeSet<String>, label: &str) -> Result<(), CodecError> {
    if id.trim().is_empty()
        || id.trim() != id
        || id.chars().any(char::is_control)
        || !seen.insert(id.to_owned())
    {
        return Err(bad(&format!("invalid or duplicate {label} identifier")));
    }
    Ok(())
}

fn validate_prob(value: f64, label: &str) -> Result<f64, CodecError> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(bad(&format!("{label} must be finite in [0, 1]")));
    }
    Ok(value)
}

fn validate_score(value: f64) -> Result<f64, CodecError> {
    if !value.is_finite() || value < 0.0 {
        return Err(bad("score must be finite and non-negative"));
    }
    Ok(value)
}

fn json_to_decision_value(value: Value) -> Result<DecisionValue, CodecError> {
    match value {
        Value::String(text) => Ok(DecisionValue::Text(text)),
        Value::Null => Err(bad("decision text/criteria cannot be null")),
        other => Ok(DecisionValue::Json(other)),
    }
}

fn decision_value_to_json(value: &DecisionValue) -> Value {
    match value {
        DecisionValue::Text(text) => Value::String(text.clone()),
        DecisionValue::Json(json) => json.clone(),
    }
}

fn decision_value_to_text(value: &DecisionValue) -> Result<String, CodecError> {
    match value {
        DecisionValue::Text(text) => Ok(text.clone()),
        DecisionValue::Json(json) => Ok(serde_json::to_string(json)?),
    }
}
