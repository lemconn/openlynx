use super::{
    DecisionCodec,
    validate::{bad, decision_value_to_text, validate_id, validate_prob, validate_score},
};
use crate::CodecError;
use crate::ir::{
    CompletionTokensDetails, DecisionAnswer, DecisionInputPart, DecisionMediaSource,
    DecisionQuestion, DecisionRequest, DecisionResponse, DecisionValue, OpenAiDecisionOptions,
    PromptTokensDetails, Usage,
};
use openlynx_protocol::decision::openai as w;
use serde_json::Value;
use std::collections::BTreeSet;

pub fn request_to_ir(value: Value) -> Result<DecisionRequest, CodecError> {
    let wire: w::Request = serde_json::from_value(value)?;
    if wire.model.trim().is_empty() || wire.questions.is_empty() {
        return Err(bad("OpenAI decisions request requires model and questions"));
    }

    let mut input = Vec::new();
    match wire.input {
        w::Input::Text(text) => {
            if text.is_empty() {
                return Err(bad("OpenAI decisions input cannot be empty"));
            }
            input.push(DecisionInputPart::Text(text));
        }
        w::Input::Messages(messages) => {
            if messages.is_empty() {
                return Err(bad("OpenAI decisions input messages cannot be empty"));
            }
            for msg in messages {
                if msg.role != "user" {
                    return Err(bad("OpenAI decisions input messages must have role user"));
                }
                match msg.content {
                    w::InputContent::Text(text) => {
                        if text.is_empty() {
                            return Err(bad("OpenAI decisions text content cannot be empty"));
                        }
                        input.push(DecisionInputPart::Text(text));
                    }
                    w::InputContent::Parts(parts) => {
                        if parts.is_empty() {
                            return Err(bad("OpenAI decisions content parts cannot be empty"));
                        }
                        for part in parts {
                            match part {
                                w::InputPart::InputText { text } => {
                                    input.push(DecisionInputPart::Text(text));
                                }
                                w::InputPart::InputJson { data } => {
                                    input.push(DecisionInputPart::Json(data));
                                }
                                w::InputPart::InputImage { image_url, detail } => {
                                    let source = parse_image_url(&image_url)?;
                                    input.push(DecisionInputPart::Image { source, detail });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut seen_questions = BTreeSet::new();
    let mut questions = Vec::with_capacity(wire.questions.len());
    for q in wire.questions {
        match q {
            w::Question::Predicate { name, instructions } => {
                validate_id(&name, &mut seen_questions, "question")?;
                let instructions = instructions
                    .filter(|s| !s.is_empty())
                    .map(DecisionValue::Text);
                questions.push((
                    name,
                    DecisionQuestion::Binary {
                        instructions,
                        true_criteria: None,
                        false_criteria: None,
                    },
                ));
            }
            w::Question::Choice {
                name,
                instructions,
                choices,
            } => {
                validate_id(&name, &mut seen_questions, "question")?;
                if choices.is_empty() || choices.len() > 255 {
                    return Err(bad("OpenAI decisions choice requires 1 to 255 choices"));
                }
                let mut seen_opts = BTreeSet::new();
                let mut options = Vec::with_capacity(choices.len());
                for c in choices {
                    validate_id(&c.value, &mut seen_opts, "choice value")?;
                    options.push((c.value, c.description.map(DecisionValue::Text)));
                }
                questions.push((
                    name,
                    DecisionQuestion::Choice {
                        instructions: instructions.map(DecisionValue::Text),
                        options,
                    },
                ));
            }
            w::Question::Score {
                name,
                instructions,
                levels,
            } => {
                validate_id(&name, &mut seen_questions, "question")?;
                if levels.is_empty() || levels.len() > 255 {
                    return Err(bad("OpenAI decisions score requires 1 to 255 levels"));
                }
                let mut parsed_levels = Vec::with_capacity(levels.len());
                for (index, level) in levels.into_iter().enumerate() {
                    if level.label != index.to_string() {
                        return Err(bad(
                            "OpenAI decisions score levels must use 0-based numeric labels",
                        ));
                    }
                    parsed_levels.push(level.description.map(DecisionValue::Text));
                }
                questions.push((
                    name,
                    DecisionQuestion::Score {
                        instructions: instructions.map(DecisionValue::Text),
                        levels: parsed_levels,
                    },
                ));
            }
        }
    }

    let openai_options = (wire.safety_identifier.is_some() || wire.prompt_cache_key.is_some())
        .then_some(OpenAiDecisionOptions {
            safety_identifier: wire.safety_identifier,
            prompt_cache_key: wire.prompt_cache_key,
        });

    Ok(DecisionRequest {
        model: wire.model,
        input,
        questions,
        openai_options,
    })
}

fn parse_image_url(url: &str) -> Result<DecisionMediaSource, CodecError> {
    match crate::media::parse_image_source(url)? {
        crate::media::ImageSource::Base64 { mime, data } => Ok(DecisionMediaSource::Base64 {
            mime_type: mime.to_owned(),
            data: data.to_owned(),
        }),
        crate::media::ImageSource::Url(u) => Ok(DecisionMediaSource::Url {
            url: u.to_owned(),
            mime_type: None,
        }),
    }
}

pub fn request_from_ir(req: &DecisionRequest) -> Result<Value, CodecError> {
    if req.model.trim().is_empty() || req.input.is_empty() || req.questions.is_empty() {
        return Err(bad("decision request missing model, input, or questions"));
    }

    let mut parts = Vec::with_capacity(req.input.len());
    for part in &req.input {
        match part {
            DecisionInputPart::Text(text) => {
                parts.push(w::InputPart::InputText { text: text.clone() })
            }
            DecisionInputPart::Json(v) => {
                let is_obj_or_obj_arr = match v {
                    Value::Object(_) => true,
                    Value::Array(arr) => !arr.is_empty() && arr.iter().all(Value::is_object),
                    _ => false,
                };
                if is_obj_or_obj_arr {
                    parts.push(w::InputPart::InputJson { data: v.clone() });
                } else {
                    parts.push(w::InputPart::InputText {
                        text: serde_json::to_string(v)?,
                    });
                }
            }
            DecisionInputPart::Image { source, detail } => {
                let image_url = match source {
                    DecisionMediaSource::Base64 { mime_type, data } => {
                        if !matches!(
                            mime_type.as_str(),
                            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
                        ) {
                            return Err(bad("unsupported image mime type for OpenAI decisions"));
                        }
                        format!("data:{mime_type};base64,{data}")
                    }
                    DecisionMediaSource::Url { url, .. } => url.clone(),
                };
                parts.push(w::InputPart::InputImage {
                    image_url,
                    detail: detail.clone(),
                });
            }
            DecisionInputPart::Media { .. } => {
                return Err(bad(
                    "OpenAI decisions does not support non-image media inputs",
                ));
            }
        }
    }

    let mut seen_questions = BTreeSet::new();
    let mut questions = Vec::with_capacity(req.questions.len());
    for (name, q) in &req.questions {
        validate_id(name, &mut seen_questions, "question")?;
        let wire_q = match q {
            DecisionQuestion::Binary {
                instructions,
                true_criteria,
                false_criteria,
            } => {
                if true_criteria.is_some() || false_criteria.is_some() {
                    return Err(bad(
                        "OpenAI decisions predicate questions cannot represent true/false criteria",
                    ));
                }
                let text = instructions
                    .as_ref()
                    .map(decision_value_to_text)
                    .transpose()?
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        bad("OpenAI decisions predicate questions require instructions")
                    })?;
                w::Question::Predicate {
                    name: name.clone(),
                    instructions: Some(text),
                }
            }
            DecisionQuestion::Choice {
                instructions,
                options,
            } => {
                if options.is_empty() || options.len() > 255 {
                    return Err(bad("OpenAI decisions choice requires 1 to 255 options"));
                }
                let mut seen_opts = BTreeSet::new();
                let mut choices = Vec::with_capacity(options.len());
                for (opt, desc) in options {
                    validate_id(opt, &mut seen_opts, "choice value")?;
                    choices.push(w::ChoiceOption {
                        value: opt.clone(),
                        description: desc.as_ref().map(decision_value_to_text).transpose()?,
                    });
                }
                w::Question::Choice {
                    name: name.clone(),
                    instructions: instructions
                        .as_ref()
                        .map(decision_value_to_text)
                        .transpose()?,
                    choices,
                }
            }
            DecisionQuestion::Score {
                instructions,
                levels,
            } => {
                if levels.is_empty() || levels.len() > 255 {
                    return Err(bad("OpenAI decisions score requires 1 to 255 levels"));
                }
                let wire_levels = levels
                    .iter()
                    .enumerate()
                    .map(|(idx, desc)| {
                        Ok(w::ScoreLevel {
                            label: idx.to_string(),
                            description: desc.as_ref().map(decision_value_to_text).transpose()?,
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                w::Question::Score {
                    name: name.clone(),
                    instructions: instructions
                        .as_ref()
                        .map(decision_value_to_text)
                        .transpose()?,
                    levels: wire_levels,
                }
            }
            DecisionQuestion::Box { .. } => {
                return Err(bad("OpenAI decisions does not support box questions"));
            }
        };
        questions.push(wire_q);
    }

    Ok(serde_json::to_value(w::Request {
        model: req.model.clone(),
        input: w::Input::Messages(vec![w::InputMessage {
            role: "user".to_owned(),
            content: w::InputContent::Parts(parts),
        }]),
        questions,
        safety_identifier: req
            .openai_options
            .as_ref()
            .and_then(|o| o.safety_identifier.clone()),
        prompt_cache_key: req
            .openai_options
            .as_ref()
            .and_then(|o| o.prompt_cache_key.clone()),
    })?)
}

pub fn response_to_ir(value: Value) -> Result<DecisionResponse, CodecError> {
    let wire: w::Response = serde_json::from_value(value)?;
    if wire.answers.is_empty() {
        return Err(bad("OpenAI decisions response missing answers"));
    }
    let mut seen_names = BTreeSet::new();
    let mut answers = Vec::with_capacity(wire.answers.len());
    for ans in wire.answers {
        match ans {
            w::Answer::Refusal { .. } => {
                return Err(bad(
                    "OpenAI decisions refusal cannot convert across protocols",
                ));
            }
            w::Answer::Predicate { name, probability } => {
                validate_id(&name, &mut seen_names, "answer")?;
                answers.push((
                    name,
                    DecisionAnswer::Binary {
                        probability: validate_prob(probability, "predicate probability")?,
                        confidence: None,
                    },
                ));
            }
            w::Answer::Choice {
                name,
                choice,
                confidence,
                probabilities,
            } => {
                validate_id(&name, &mut seen_names, "answer")?;
                let mut seen_vals = BTreeSet::new();
                let mut probs = Vec::with_capacity(probabilities.len());
                for p in probabilities {
                    if !seen_vals.insert(p.value.clone()) {
                        return Err(bad("duplicate choice probability value"));
                    }
                    probs.push((p.value, validate_prob(p.probability, "choice probability")?));
                }
                answers.push((
                    name,
                    DecisionAnswer::Choice {
                        choice,
                        probabilities: probs,
                        confidence: confidence
                            .map(|c| validate_prob(c, "confidence"))
                            .transpose()?,
                    },
                ));
            }
            w::Answer::Score {
                name,
                score,
                confidence,
                probabilities,
            } => {
                validate_id(&name, &mut seen_names, "answer")?;
                let mut seen_vals = BTreeSet::new();
                let mut probs = Vec::with_capacity(probabilities.len());
                for p in probabilities {
                    if !seen_vals.insert(p.value) {
                        return Err(bad("duplicate score probability level"));
                    }
                    probs.push((p.value, validate_prob(p.probability, "score probability")?));
                }
                answers.push((
                    name,
                    DecisionAnswer::Score {
                        score: validate_score(score)?,
                        probabilities: probs,
                        confidence: confidence
                            .map(|c| validate_prob(c, "confidence"))
                            .transpose()?,
                        legend: None,
                    },
                ));
            }
        }
    }

    let usage = wire
        .usage
        .map(|u| {
            if u.input_tokens_details
                .as_ref()
                .is_some_and(|d| d.cache_write_tokens.is_some_and(|n| n > 0))
            {
                return Err(bad(
                    "OpenAI decision cache_write_tokens unsupported across protocols",
                ));
            }
            let input = u
                .input_tokens
                .ok_or_else(|| bad("OpenAI decisions usage missing input_tokens"))?;
            let output = u.output_tokens.unwrap_or(0);
            let total = input
                .checked_add(output)
                .ok_or_else(|| bad("token usage overflow"))?;
            if u.total_tokens.is_some_and(|t| t != total) {
                return Err(bad("inconsistent OpenAI decisions total_tokens"));
            }
            let cached = u.input_tokens_details.and_then(|d| d.cached_tokens);
            if cached.is_some_and(|c| c > input) {
                return Err(bad("cached tokens exceed input tokens"));
            }
            let reasoning = u.output_tokens_details.and_then(|d| d.reasoning_tokens);
            if reasoning.is_some_and(|r| r > output) {
                return Err(bad("reasoning tokens exceed output tokens"));
            }
            Ok::<_, CodecError>(Usage {
                prompt_tokens: input,
                completion_tokens: output,
                total_tokens: total,
                cache_creation: None,
                prompt_tokens_details: cached.map(|cached_tokens| PromptTokensDetails {
                    cached_tokens: Some(cached_tokens),
                    audio_tokens: None,
                }),
                completion_tokens_details: reasoning.map(|reasoning_tokens| {
                    CompletionTokensDetails {
                        reasoning_tokens: Some(reasoning_tokens),
                        audio_tokens: None,
                        accepted_prediction_tokens: None,
                        rejected_prediction_tokens: None,
                    }
                }),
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
    let mut answers = Vec::with_capacity(resp.answers.len());
    for (name, ans) in &resp.answers {
        let wire_ans = match ans {
            DecisionAnswer::Binary { probability, .. } => w::Answer::Predicate {
                name: name.clone(),
                probability: validate_prob(*probability, "predicate probability")?,
            },
            DecisionAnswer::Choice {
                choice,
                probabilities,
                confidence,
            } => w::Answer::Choice {
                name: name.clone(),
                choice: choice.clone(),
                confidence: *confidence,
                probabilities: probabilities
                    .iter()
                    .map(|(v, p)| {
                        Ok(w::ChoiceProbability {
                            value: v.clone(),
                            probability: validate_prob(*p, "choice probability")?,
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
            },
            DecisionAnswer::Score {
                score,
                probabilities,
                confidence,
                ..
            } => w::Answer::Score {
                name: name.clone(),
                score: validate_score(*score)?,
                confidence: *confidence,
                probabilities: probabilities
                    .iter()
                    .map(|(v, p)| {
                        Ok(w::ScoreProbability {
                            value: *v,
                            label: None,
                            probability: validate_prob(*p, "score probability")?,
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
            },
            DecisionAnswer::Box { .. } => {
                return Err(bad("OpenAI decisions does not support box answers"));
            }
        };
        answers.push(wire_ans);
    }

    let usage = resp
        .usage
        .as_ref()
        .map(|u| {
            if u.cache_creation.is_some() {
                return Err(bad("OpenAI decisions does not support cache creation token details"));
            }
            if u.prompt_tokens_details
                .as_ref()
                .and_then(|d| d.audio_tokens)
                .is_some()
            {
                return Err(bad("OpenAI decisions does not support audio prompt token details"));
            }
            if u.completion_tokens_details.as_ref().is_some_and(|d| {
                d.audio_tokens.is_some()
                    || d.accepted_prediction_tokens.is_some()
                    || d.rejected_prediction_tokens.is_some()
            }) {
                return Err(bad(
                    "OpenAI decisions does not support audio or prediction completion token details",
                ));
            }
            let cached_tokens = u
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens);
            let reasoning_tokens = u
                .completion_tokens_details
                .as_ref()
                .and_then(|d| d.reasoning_tokens);
            Ok::<_, CodecError>(w::Usage {
                input_tokens: Some(u.prompt_tokens),
                input_tokens_details: cached_tokens.map(|cached_tokens| w::InputTokensDetails {
                    cached_tokens: Some(cached_tokens),
                    cache_write_tokens: None,
                }),
                output_tokens: Some(u.completion_tokens),
                output_tokens_details: reasoning_tokens.map(|reasoning_tokens| {
                    w::OutputTokensDetails {
                        reasoning_tokens: Some(reasoning_tokens),
                    }
                }),
                total_tokens: Some(u.total_tokens),
            })
        })
        .transpose()?;

    Ok(serde_json::to_value(w::Response {
        id: None,
        object: Some("decision".to_owned()),
        model: (!resp.model.is_empty()).then(|| resp.model.clone()),
        answers,
        usage,
    })?)
}

pub struct DecisionsCodec;

impl DecisionCodec for DecisionsCodec {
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
