use super::{
    DecisionCodec,
    validate::{bad, decision_value_to_text, validate_id, validate_prob, validate_score},
};
use crate::ir::{
    DecisionAnswer, DecisionInputPart, DecisionMediaSource, DecisionQuestion, DecisionRequest,
    DecisionResponse, DecisionValue,
};
use crate::{
    CodecError,
    usage::interactions::{from_ir as usage_from_ir, to_ir as usage_to_ir},
};
use openlynx_protocol::decision::gemini as w;
use openlynx_protocol::interactions::ContentBlock;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn request_to_ir(value: Value) -> Result<DecisionRequest, CodecError> {
    let wire: w::Request = serde_json::from_value(value)?;
    if wire.model.trim().is_empty() || wire.questions.is_empty() {
        return Err(bad("Gemini decisions request requires model and questions"));
    }
    let blocks = match wire.input {
        w::Input::Text(text) => {
            if text.is_empty() {
                return Err(bad("Gemini decisions input cannot be empty"));
            }
            vec![DecisionInputPart::Text(text)]
        }
        w::Input::Block(block) => vec![decode_content_block(block)?],
        w::Input::Blocks(list) => {
            if list.is_empty() {
                return Err(bad("Gemini decisions input blocks cannot be empty"));
            }
            list.into_iter()
                .map(decode_content_block)
                .collect::<Result<Vec<_>, _>>()?
        }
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
                instructions: Some(DecisionValue::Text(decode_instructions(instructions)?)),
                true_criteria: criteria
                    .as_ref()
                    .and_then(|c| c.true_description.clone())
                    .map(DecisionValue::Text),
                false_criteria: criteria
                    .and_then(|c| c.false_description)
                    .map(DecisionValue::Text),
            },
            w::Question::Choice {
                instructions,
                criteria,
            } => {
                if criteria.len() < 2 || criteria.len() > 255 {
                    return Err(bad("Gemini decisions choice requires 2 to 255 options"));
                }
                let mut seen_opts = BTreeSet::new();
                let mut options = Vec::with_capacity(criteria.len());
                for (opt, desc) in criteria {
                    validate_id(&opt, &mut seen_opts, "choice option")?;
                    options.push((opt, desc.map(DecisionValue::Text)));
                }
                DecisionQuestion::Choice {
                    instructions: Some(DecisionValue::Text(decode_instructions(instructions)?)),
                    options,
                }
            }
            w::Question::Score {
                instructions,
                criteria,
            } => {
                if criteria.len() < 2 || criteria.len() > 255 {
                    return Err(bad("Gemini decisions score requires 2 to 255 levels"));
                }
                let levels = criteria
                    .into_iter()
                    .map(|desc| {
                        if desc.trim().is_empty() {
                            return Err(bad("Gemini decisions score level cannot be empty"));
                        }
                        Ok(Some(DecisionValue::Text(desc)))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                DecisionQuestion::Score {
                    instructions: Some(DecisionValue::Text(decode_instructions(instructions)?)),
                    levels,
                }
            }
        };
        questions.push((id, parsed));
    }

    Ok(DecisionRequest {
        model: wire.model,
        input: blocks,
        questions,
        openai_options: None,
    })
}

fn decode_instructions(inst: w::Instructions) -> Result<String, CodecError> {
    let text = match inst {
        w::Instructions::Text(s) => s,
        w::Instructions::Block(b) => {
            if b.kind != "text" {
                return Err(bad("Gemini decisions instruction block must be text"));
            }
            b.text
        }
        w::Instructions::Blocks(list) => {
            let mut joined = String::new();
            for b in list {
                if b.kind != "text" {
                    return Err(bad("Gemini decisions instruction block must be text"));
                }
                joined.push_str(&b.text);
            }
            joined
        }
    };
    if text.trim().is_empty() {
        return Err(bad("Gemini decisions instructions cannot be empty"));
    }
    Ok(text)
}

fn decode_content_block(block: ContentBlock) -> Result<DecisionInputPart, CodecError> {
    match block {
        ContentBlock::Text { text, annotations } => {
            if !annotations.is_empty() {
                return Err(bad("Gemini decisions text annotations are unsupported"));
            }
            Ok(DecisionInputPart::Text(text))
        }
        ContentBlock::Image {
            data,
            uri,
            mime_type,
            resolution: _,
            annotations,
        } => {
            if !annotations.is_empty() {
                return Err(bad("Gemini decisions image annotations are unsupported"));
            }
            let source = match (data, uri) {
                (Some(data), None) => DecisionMediaSource::Base64 {
                    mime_type: mime_type
                        .ok_or_else(|| bad("Gemini decisions image data requires mime_type"))?,
                    data,
                },
                (None, Some(url)) => DecisionMediaSource::Url { url, mime_type },
                _ => return Err(bad("Gemini decisions image requires data or uri")),
            };
            Ok(DecisionInputPart::Image {
                source,
                detail: None,
            })
        }
    }
}

pub fn request_from_ir(req: &DecisionRequest) -> Result<Value, CodecError> {
    if req.model.trim().is_empty() || req.input.is_empty() || req.questions.is_empty() {
        return Err(bad("decision request missing model, input, or questions"));
    }
    if req.openai_options.is_some() {
        return Err(bad(
            "Gemini decisions cannot represent OpenAI decision options",
        ));
    }

    let mut blocks = Vec::with_capacity(req.input.len());
    for part in &req.input {
        match part {
            DecisionInputPart::Text(text) => blocks.push(ContentBlock::Text {
                text: text.clone(),
                annotations: Vec::new(),
            }),
            DecisionInputPart::Json(v) => blocks.push(ContentBlock::Text {
                text: serde_json::to_string(v)?,
                annotations: Vec::new(),
            }),
            DecisionInputPart::Image { source, detail } => {
                if detail.is_some() {
                    return Err(bad("Gemini decisions cannot represent OpenAI image detail"));
                }
                let block = match source {
                    DecisionMediaSource::Base64 { mime_type, data } => ContentBlock::Image {
                        data: Some(data.clone()),
                        uri: None,
                        mime_type: Some(mime_type.clone()),
                        resolution: None,
                        annotations: Vec::new(),
                    },
                    DecisionMediaSource::Url { url, mime_type } => ContentBlock::Image {
                        data: None,
                        uri: Some(url.clone()),
                        mime_type: mime_type.clone(),
                        resolution: None,
                        annotations: Vec::new(),
                    },
                };
                blocks.push(block);
            }
            DecisionInputPart::Media { .. } => {
                return Err(bad("unsupported Gemini decisions media kind"));
            }
        }
    }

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
                let inst = require_instructions(instructions.as_ref())?;
                let criteria = (true_criteria.is_some() || false_criteria.is_some())
                    .then(|| {
                        Ok::<_, CodecError>(w::NoulCriteria {
                            true_description: true_criteria
                                .as_ref()
                                .map(decision_value_to_text)
                                .transpose()?,
                            false_description: false_criteria
                                .as_ref()
                                .map(decision_value_to_text)
                                .transpose()?,
                        })
                    })
                    .transpose()?;
                w::Question::Noul {
                    instructions: w::Instructions::Text(inst),
                    criteria,
                }
            }
            DecisionQuestion::Choice {
                instructions,
                options,
            } => {
                if options.len() < 2 || options.len() > 255 {
                    return Err(bad("Gemini decisions choice requires 2 to 255 options"));
                }
                let inst = require_instructions(instructions.as_ref())?;
                let mut seen_opts = BTreeSet::new();
                let mut criteria = BTreeMap::new();
                for (opt, desc) in options {
                    validate_id(opt, &mut seen_opts, "choice option")?;
                    criteria.insert(
                        opt.clone(),
                        desc.as_ref().map(decision_value_to_text).transpose()?,
                    );
                }
                w::Question::Choice {
                    instructions: w::Instructions::Text(inst),
                    criteria,
                }
            }
            DecisionQuestion::Score {
                instructions,
                levels,
            } => {
                if levels.len() < 2 || levels.len() > 255 {
                    return Err(bad("Gemini decisions score requires 2 to 255 levels"));
                }
                let inst = require_instructions(instructions.as_ref())?;
                let mut criteria = Vec::with_capacity(levels.len());
                for (idx, level) in levels.iter().enumerate() {
                    let text = match level {
                        Some(v) => decision_value_to_text(v)?,
                        None => idx.to_string(),
                    };
                    if text.trim().is_empty() {
                        return Err(bad("Gemini decisions score level cannot be empty"));
                    }
                    criteria.push(text);
                }
                w::Question::Score {
                    instructions: w::Instructions::Text(inst),
                    criteria,
                }
            }
            DecisionQuestion::Box { .. } => {
                return Err(bad("Gemini decisions does not support box questions"));
            }
        };
        questions.insert(id.clone(), wire_q);
    }

    let model = req
        .model
        .strip_prefix("models/")
        .unwrap_or(&req.model)
        .to_owned();
    Ok(serde_json::to_value(w::Request {
        model,
        input: w::Input::Blocks(blocks),
        questions,
    })?)
}

fn require_instructions(inst: Option<&DecisionValue>) -> Result<String, CodecError> {
    let text = inst
        .map(decision_value_to_text)
        .transpose()?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| bad("Gemini decisions requires non-empty instructions"))?;
    Ok(text)
}

pub fn response_to_ir(value: Value) -> Result<DecisionResponse, CodecError> {
    let wire: w::Response = serde_json::from_value(value)?;
    if wire
        .prompt_feedback
        .as_ref()
        .is_some_and(|f| f.block_reason.is_some())
    {
        return Err(bad("Gemini decisions prompt blocked"));
    }
    let wire_answers = wire
        .answers
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad("Gemini decisions response missing answers"))?;
    let mut answers = Vec::with_capacity(wire_answers.len());
    for (id, ans) in wire_answers {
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
                        .map_err(|_| bad("Gemini decisions score key must be an integer"))?;
                    probs.push((level, validate_prob(v, "score probability")?));
                }
                let legend = legend.map(|map| {
                    map.into_iter()
                        .map(|(k, v)| (k, Value::String(v)))
                        .collect()
                });
                DecisionAnswer::Score {
                    score: validate_score(score)?,
                    probabilities: probs,
                    confidence: confidence
                        .map(|c| validate_prob(c, "confidence"))
                        .transpose()?,
                    legend,
                }
            }
        };
        answers.push((id, parsed));
    }

    let usage = usage_to_ir(wire.usage)?;

    Ok(DecisionResponse {
        model: String::new(),
        answers,
        usage,
    })
}

pub fn response_from_ir(resp: &DecisionResponse) -> Result<Value, CodecError> {
    let mut answers = BTreeMap::new();
    for (id, ans) in &resp.answers {
        let wire_ans = match ans {
            DecisionAnswer::Binary {
                probability,
                confidence,
            } => {
                let p = validate_prob(*probability, "noul probability")?;
                let conf = confidence
                    .map(|c| validate_prob(c, "confidence"))
                    .transpose()?
                    .unwrap_or_else(|| p.max(1.0 - p));
                w::Answer::Noul {
                    noul: p,
                    confidence: Some(conf),
                }
            }
            DecisionAnswer::Choice {
                choice,
                probabilities,
                confidence,
            } => {
                let mut probs = BTreeMap::new();
                let mut max_p = 0.0f64;
                for (k, v) in probabilities {
                    let p = validate_prob(*v, "choice probability")?;
                    max_p = max_p.max(p);
                    probs.insert(k.clone(), p);
                }
                let conf = confidence
                    .map(|c| validate_prob(c, "confidence"))
                    .transpose()?
                    .unwrap_or(max_p);
                w::Answer::Choice {
                    choice: choice.clone(),
                    probabilities: probs,
                    confidence: Some(conf),
                }
            }
            DecisionAnswer::Score {
                score,
                probabilities,
                confidence,
                legend,
            } => {
                let mut probs = BTreeMap::new();
                let mut max_p = 0.0f64;
                for (k, v) in probabilities {
                    let p = validate_prob(*v, "score probability")?;
                    max_p = max_p.max(p);
                    probs.insert(k.to_string(), p);
                }
                let conf = confidence
                    .map(|c| validate_prob(c, "confidence"))
                    .transpose()?
                    .unwrap_or(max_p);
                let legend = legend
                    .as_ref()
                    .map(|map| {
                        map.iter()
                            .map(|(k, v)| {
                                let text = match v {
                                    Value::String(s) => s.clone(),
                                    other => serde_json::to_string(other)?,
                                };
                                Ok::<_, CodecError>((k.clone(), text))
                            })
                            .collect::<Result<BTreeMap<_, _>, _>>()
                    })
                    .transpose()?;
                w::Answer::Score {
                    score: validate_score(*score)?,
                    probabilities: probs,
                    confidence: Some(conf),
                    legend,
                }
            }
            DecisionAnswer::Box { .. } => {
                return Err(bad("Gemini decisions does not support box answers"));
            }
        };
        answers.insert(id.clone(), wire_ans);
    }

    let usage = resp.usage.as_ref().map(usage_from_ir).transpose()?;

    Ok(serde_json::to_value(w::Response {
        answers: Some(answers),
        prompt_feedback: None,
        usage,
    })?)
}

pub struct GeminiDecisionsCodec;

impl DecisionCodec for GeminiDecisionsCodec {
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
