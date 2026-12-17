use super::{
    DecisionCodec,
    validate::{
        bad, decision_value_to_json, json_to_decision_value, validate_id, validate_prob,
        validate_score,
    },
};
use crate::CodecError;
use crate::ir::{
    DecisionAnswer, DecisionInputPart, DecisionQuestion, DecisionRequest, DecisionResponse, Usage,
};
use openlynx_protocol::decision::systemone as w;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn request_to_ir(value: Value) -> Result<DecisionRequest, CodecError> {
    let wire: w::Request = serde_json::from_value(value)?;
    if wire.model.trim().is_empty() || wire.questions.is_empty() {
        return Err(bad(
            "SystemOne request requires non-empty model and questions",
        ));
    }
    let input_part = match wire.state {
        Value::String(text) => {
            if text.is_empty() {
                return Err(bad("SystemOne state string cannot be empty"));
            }
            DecisionInputPart::Text(text)
        }
        Value::Object(_) | Value::Array(_) => DecisionInputPart::Json(wire.state),
        _ => return Err(bad("SystemOne state must be a string, object, or array")),
    };

    let mut seen_questions = BTreeSet::new();
    let mut questions = Vec::with_capacity(wire.questions.len());
    for (id, q) in wire.questions {
        validate_id(&id, &mut seen_questions, "question")?;
        let parsed = match q {
            w::Question::Noul {
                instructions,
                criteria,
            } => DecisionQuestion::Binary {
                instructions: instructions.map(json_to_decision_value).transpose()?,
                true_criteria: criteria
                    .as_ref()
                    .and_then(|c| c.r#true.clone())
                    .map(json_to_decision_value)
                    .transpose()?,
                false_criteria: criteria
                    .and_then(|c| c.r#false)
                    .map(json_to_decision_value)
                    .transpose()?,
            },
            w::Question::Choice {
                instructions,
                criteria,
            } => {
                if criteria.is_empty() || criteria.len() > 255 {
                    return Err(bad("SystemOne choice questions require 1 to 255 options"));
                }
                let mut seen_opts = BTreeSet::new();
                let mut options = Vec::with_capacity(criteria.len());
                for (opt, desc) in criteria {
                    validate_id(&opt, &mut seen_opts, "choice option")?;
                    let desc = if desc.is_null() {
                        None
                    } else {
                        Some(json_to_decision_value(desc)?)
                    };
                    options.push((opt, desc));
                }
                DecisionQuestion::Choice {
                    instructions: instructions.map(json_to_decision_value).transpose()?,
                    options,
                }
            }
            w::Question::Score {
                instructions,
                criteria,
            } => {
                if criteria.is_empty() || criteria.len() > 10 {
                    return Err(bad("SystemOne score questions require 1 to 10 levels"));
                }
                let levels = criteria
                    .into_iter()
                    .map(|v| {
                        if v.is_null() {
                            return Err(bad("SystemOne score level cannot be null"));
                        }
                        Ok(Some(json_to_decision_value(v)?))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                DecisionQuestion::Score {
                    instructions: instructions.map(json_to_decision_value).transpose()?,
                    levels,
                }
            }
            w::Question::Box { instructions } => DecisionQuestion::Box {
                instructions: instructions.map(json_to_decision_value).transpose()?,
            },
        };
        questions.push((id, parsed));
    }

    Ok(DecisionRequest {
        model: wire.model,
        input: vec![input_part],
        questions,
        openai_options: None,
    })
}

pub fn request_from_ir(req: &DecisionRequest) -> Result<Value, CodecError> {
    if req.model.trim().is_empty() || req.input.is_empty() || req.questions.is_empty() {
        return Err(bad("decision request missing model, input, or questions"));
    }
    if req.openai_options.is_some() {
        return Err(bad("SystemOne cannot represent OpenAI decision options"));
    }
    let state = encode_state(&req.input)?;

    let mut seen_questions = BTreeSet::new();
    let mut questions = BTreeMap::new();
    for (id, q) in &req.questions {
        validate_id(id, &mut seen_questions, "question")?;
        let wire_q = match q {
            DecisionQuestion::Binary {
                instructions,
                true_criteria,
                false_criteria,
            } => {
                let criteria = (true_criteria.is_some() || false_criteria.is_some()).then(|| {
                    w::NoulCriteria {
                        r#true: true_criteria.as_ref().map(decision_value_to_json),
                        r#false: false_criteria.as_ref().map(decision_value_to_json),
                    }
                });
                w::Question::Noul {
                    instructions: instructions.as_ref().map(decision_value_to_json),
                    criteria,
                }
            }
            DecisionQuestion::Choice {
                instructions,
                options,
            } => {
                if options.is_empty() || options.len() > 255 {
                    return Err(bad("SystemOne choice questions require 1 to 255 options"));
                }
                let mut seen_opts = BTreeSet::new();
                let mut criteria = BTreeMap::new();
                for (opt, desc) in options {
                    validate_id(opt, &mut seen_opts, "choice option")?;
                    criteria.insert(
                        opt.clone(),
                        desc.as_ref().map_or(Value::Null, decision_value_to_json),
                    );
                }
                w::Question::Choice {
                    instructions: instructions.as_ref().map(decision_value_to_json),
                    criteria,
                }
            }
            DecisionQuestion::Score {
                instructions,
                levels,
            } => {
                if levels.is_empty() || levels.len() > 10 {
                    return Err(bad("SystemOne score questions require 1 to 10 levels"));
                }
                let criteria = levels
                    .iter()
                    .enumerate()
                    .map(|(i, desc)| match desc {
                        Some(v) => decision_value_to_json(v),
                        None => Value::String(i.to_string()),
                    })
                    .collect();
                w::Question::Score {
                    instructions: instructions.as_ref().map(decision_value_to_json),
                    criteria,
                }
            }
            DecisionQuestion::Box { instructions } => w::Question::Box {
                instructions: instructions.as_ref().map(decision_value_to_json),
            },
        };
        questions.insert(id.clone(), wire_q);
    }

    Ok(serde_json::to_value(w::Request {
        model: req.model.clone(),
        state,
        questions,
    })?)
}

fn encode_state(parts: &[DecisionInputPart]) -> Result<Value, CodecError> {
    if parts.len() == 1 {
        return match &parts[0] {
            DecisionInputPart::Text(s) => Ok(Value::String(s.clone())),
            DecisionInputPart::Json(v) => match v {
                Value::Object(_) | Value::Array(_) => Ok(v.clone()),
                _ => Ok(Value::String(serde_json::to_string(v)?)),
            },
            DecisionInputPart::Image { .. } | DecisionInputPart::Media { .. } => {
                Err(bad("SystemOne JSON endpoint does not accept media parts"))
            }
        };
    }
    let mut joined = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            DecisionInputPart::Text(s) => joined.push(s.clone()),
            DecisionInputPart::Json(v) => joined.push(serde_json::to_string(v)?),
            DecisionInputPart::Image { .. } | DecisionInputPart::Media { .. } => {
                return Err(bad("SystemOne JSON endpoint does not accept media parts"));
            }
        }
    }
    Ok(Value::String(joined.join("\n")))
}

pub fn response_to_ir(value: Value) -> Result<DecisionResponse, CodecError> {
    let wire: w::Response = serde_json::from_value(value)?;
    if wire.answers.is_empty() {
        return Err(bad("SystemOne response missing answers"));
    }
    let mut answers = Vec::with_capacity(wire.answers.len());
    for (id, ans) in wire.answers {
        let parsed = match ans {
            w::Answer::Noul { noul, confidence } => DecisionAnswer::Binary {
                probability: validate_prob(noul, "noul probability")?,
                confidence: confidence
                    .map(|c| validate_prob(c, "confidence"))
                    .transpose()?,
            },
            w::Answer::Choice {
                choice,
                probabilities,
                confidence,
            } => {
                let mut probs = Vec::with_capacity(probabilities.len());
                for (k, v) in probabilities {
                    probs.push((k, validate_prob(v, "choice probability")?));
                }
                DecisionAnswer::Choice {
                    choice,
                    probabilities: probs,
                    confidence: confidence
                        .map(|c| validate_prob(c, "confidence"))
                        .transpose()?,
                }
            }
            w::Answer::Score {
                score,
                probabilities,
                confidence,
                legend,
            } => {
                let mut probs = Vec::with_capacity(probabilities.len());
                for (k, v) in probabilities {
                    let level: u32 = k
                        .parse()
                        .map_err(|_| bad("SystemOne score probability key must be an integer"))?;
                    probs.push((level, validate_prob(v, "score probability")?));
                }
                DecisionAnswer::Score {
                    score: validate_score(score)?,
                    probabilities: probs,
                    confidence: confidence
                        .map(|c| validate_prob(c, "confidence"))
                        .transpose()?,
                    legend,
                }
            }
            w::Answer::Box { r#box, confidence } => {
                if !r#box.top.is_finite()
                    || !r#box.bottom.is_finite()
                    || !r#box.left.is_finite()
                    || !r#box.right.is_finite()
                {
                    return Err(bad("box coordinates must be finite"));
                }
                DecisionAnswer::Box {
                    top: r#box.top,
                    bottom: r#box.bottom,
                    left: r#box.left,
                    right: r#box.right,
                    confidence: confidence
                        .map(|c| validate_prob(c, "confidence"))
                        .transpose()?,
                }
            }
        };
        answers.push((id, parsed));
    }

    let usage = wire
        .usage
        .map(|u| {
            let input = u
                .input_tokens
                .ok_or_else(|| bad("SystemOne usage missing input_tokens"))?;
            let output = u.output_tokens.unwrap_or(0);
            let total = input
                .checked_add(output)
                .ok_or_else(|| bad("token usage overflow"))?;
            if u.total_tokens.is_some_and(|t| t != total) {
                return Err(bad("inconsistent SystemOne total_tokens"));
            }
            Ok::<_, CodecError>(Usage {
                prompt_tokens: input,
                completion_tokens: output,
                total_tokens: total,
                cache_creation: None,
                prompt_tokens_details: None,
                completion_tokens_details: None,
            })
        })
        .transpose()?;

    Ok(DecisionResponse {
        model: wire.model.unwrap_or_default(),
        answers,
        usage,
    })
}

pub fn response_from_ir(resp: &DecisionResponse) -> Result<Value, CodecError> {
    let mut answers = BTreeMap::new();
    for (id, ans) in &resp.answers {
        let wire_ans = match ans {
            DecisionAnswer::Binary { probability, .. } => w::Answer::Noul {
                noul: validate_prob(*probability, "noul probability")?,
                confidence: None,
            },
            DecisionAnswer::Choice {
                choice,
                probabilities,
                confidence,
            } => {
                let mut probs = BTreeMap::new();
                for (k, v) in probabilities {
                    probs.insert(k.clone(), validate_prob(*v, "choice probability")?);
                }
                w::Answer::Choice {
                    choice: choice.clone(),
                    probabilities: probs,
                    confidence: *confidence,
                }
            }
            DecisionAnswer::Score {
                score,
                probabilities,
                confidence,
                legend,
            } => {
                let mut probs = BTreeMap::new();
                for (k, v) in probabilities {
                    probs.insert(k.to_string(), validate_prob(*v, "score probability")?);
                }
                w::Answer::Score {
                    score: validate_score(*score)?,
                    probabilities: probs,
                    confidence: *confidence,
                    legend: legend.clone(),
                }
            }
            DecisionAnswer::Box {
                top,
                bottom,
                left,
                right,
                confidence,
            } => w::Answer::Box {
                r#box: w::BoundingBox {
                    top: *top,
                    bottom: *bottom,
                    left: *left,
                    right: *right,
                },
                confidence: *confidence,
            },
        };
        answers.insert(id.clone(), wire_ans);
    }

    let usage = resp
        .usage
        .as_ref()
        .map(|u| {
            if u.cache_creation.is_some()
                || u.prompt_tokens_details
                    .as_ref()
                    .is_some_and(|d| d.audio_tokens.is_some())
                || u.completion_tokens_details.as_ref().is_some_and(|d| {
                    d.audio_tokens.is_some()
                        || d.accepted_prediction_tokens.is_some()
                        || d.rejected_prediction_tokens.is_some()
                })
            {
                return Err(bad("SystemOne cannot represent audio or prediction usage"));
            }
            Ok::<_, CodecError>(w::Usage {
                input_tokens: Some(u.prompt_tokens),
                output_tokens: Some(u.completion_tokens),
                total_tokens: None,
            })
        })
        .transpose()?;

    Ok(serde_json::to_value(w::Response {
        id: None,
        model: (!resp.model.is_empty()).then(|| resp.model.clone()),
        answers,
        usage,
    })?)
}

pub struct SystemOneCodec;

impl DecisionCodec for SystemOneCodec {
    fn request_to_ir(&self, wire: Value) -> Result<DecisionRequest, CodecError> {
        request_to_ir(wire)
    }

    fn request_from_ir(&self, ir: &DecisionRequest) -> Result<Value, CodecError> {
        request_from_ir(ir)
    }

    fn response_to_ir(&self, wire: Value) -> Result<DecisionResponse, CodecError> {
        response_to_ir(wire)
    }

    fn response_from_ir(&self, ir: &DecisionResponse) -> Result<Value, CodecError> {
        response_from_ir(ir)
    }
}
