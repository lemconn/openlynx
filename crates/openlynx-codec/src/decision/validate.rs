use crate::{CodecError, ir::DecisionValue};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) fn bad(message: &str) -> CodecError {
    CodecError(message.to_owned())
}

pub(super) fn validate_id(
    id: &str,
    seen: &mut BTreeSet<String>,
    label: &str,
) -> Result<(), CodecError> {
    if id.trim().is_empty()
        || id.trim() != id
        || id.chars().any(char::is_control)
        || !seen.insert(id.to_owned())
    {
        return Err(bad(&format!("invalid or duplicate {label} identifier")));
    }
    Ok(())
}

pub(super) fn validate_prob(value: f64, label: &str) -> Result<f64, CodecError> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(bad(&format!("{label} must be finite in [0, 1]")));
    }
    Ok(value)
}

pub(super) fn validate_score(value: f64) -> Result<f64, CodecError> {
    if !value.is_finite() || value < 0.0 {
        return Err(bad("score must be finite and non-negative"));
    }
    Ok(value)
}

pub(super) fn json_to_decision_value(value: Value) -> Result<DecisionValue, CodecError> {
    match value {
        Value::String(text) => Ok(DecisionValue::Text(text)),
        Value::Null => Err(bad("decision text/criteria cannot be null")),
        other => Ok(DecisionValue::Json(other)),
    }
}

pub(super) fn decision_value_to_json(value: &DecisionValue) -> Value {
    match value {
        DecisionValue::Text(text) => Value::String(text.clone()),
        DecisionValue::Json(json) => json.clone(),
    }
}

pub(super) fn decision_value_to_text(value: &DecisionValue) -> Result<String, CodecError> {
    match value {
        DecisionValue::Text(text) => Ok(text.clone()),
        DecisionValue::Json(json) => Ok(serde_json::to_string(json)?),
    }
}
