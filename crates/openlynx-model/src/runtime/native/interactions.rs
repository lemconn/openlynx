//! Stateless native Gemini Interactions. Preserve vendor extensions, but own
//! routing, accounting, and the interaction lifecycle.
use super::{Failure, Frame};
use crate::Usage;
use openlynx_protocol::framing::Event;
use serde_json::{Value, json};

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn optional<'a>(value: &'a Value, field: &str) -> Option<&'a Value> {
    value.get(field).filter(|v| !v.is_null())
}

fn valid_input(input: &Value) -> bool {
    nonempty(input)
        || (input.is_object() && nonempty(&input["type"]))
        || input.as_array().is_some_and(|items| {
            !items.is_empty()
                && items
                    .iter()
                    .all(|item| item.is_object() && nonempty(&item["type"]))
        })
}

pub(super) fn validate_request(value: &Value, _streaming: bool) -> Result<(), Failure> {
    let valid = value.is_object()
        && nonempty(&value["model"])
        && ["store", "background"]
            .iter()
            .all(|k| optional(value, k).is_none_or(|v| v == false))
        && [
            "previous_interaction_id",
            "continuation_token",
            "agent",
            "agent_config",
            "environment",
            "webhook_config",
        ]
        .iter()
        .all(|k| optional(value, k).is_none())
        && valid_input(&value["input"])
        && optional(value, "system_instruction").is_none_or(Value::is_string)
        && optional(value, "generation_config").is_none_or(|cfg| {
            cfg.is_object()
                && optional(cfg, "max_output_tokens")
                    .is_none_or(|n| n.as_u64().is_some_and(|n| n > 0))
        });
    if valid {
        Ok(())
    } else {
        Err(Failure::invalid(
            "Invalid or unsupported native Interactions request envelope",
        ))
    }
}

fn usage(value: &Value) -> Result<Option<Usage>, Failure> {
    let Some(u) = optional(value, "usage") else {
        return Ok(None);
    };
    if !u.is_object() {
        return Err(Failure::upstream());
    }
    let read = |name: &str| -> Result<Option<u64>, Failure> {
        match optional(u, name) {
            Some(v) => v.as_u64().map(Some).ok_or_else(Failure::upstream),
            None => Ok(None),
        }
    };
    let input = read("total_input_tokens")?;
    let output = read("total_output_tokens")?;
    let thought = read("total_thought_tokens")?;
    let cached = read("total_cached_tokens")?;
    let tool_use = read("total_tool_use_tokens")?;
    let total = read("total_tokens")?;
    if tool_use.is_some_and(|n| n != 0) {
        return Err(Failure::upstream());
    }
    if input.is_none() && output.is_none() && thought.is_none() && total.is_none() {
        return Ok(None);
    }
    let prompt_tokens = input.unwrap_or(0);
    let completion_tokens = output
        .unwrap_or(0)
        .checked_add(thought.unwrap_or(0))
        .ok_or_else(Failure::upstream)?;
    let computed_total = prompt_tokens
        .checked_add(completion_tokens)
        .ok_or_else(Failure::upstream)?;
    if total.is_some_and(|n| n != computed_total) || cached.is_some_and(|n| n > prompt_tokens) {
        return Err(Failure::upstream());
    }
    Ok(Some(Usage {
        prompt_tokens,
        completion_tokens,
        total_tokens: computed_total,
        cache_creation: None,
        prompt_tokens_details: cached.filter(|&n| n != 0).map(|n| {
            openlynx_codec::ir::PromptTokensDetails {
                cached_tokens: Some(n),
                audio_tokens: None,
            }
        }),
        completion_tokens_details: None,
    }))
}

fn terminal_status(status: &str) -> bool {
    matches!(
        status,
        "completed" | "requires_action" | "incomplete" | "budget_exceeded"
    )
}

pub(super) fn response(mut value: Value, model: &str) -> Result<(Value, Option<Usage>), Failure> {
    if !value.is_object()
        || optional(&value, "object").is_some_and(|o| o != "interaction")
        || optional(&value, "errors").is_some_and(|e| e.as_array().is_none_or(|a| !a.is_empty()))
        || !value["status"].as_str().is_some_and(terminal_status)
    {
        return Err(Failure::upstream());
    }
    let usage = usage(&value)?;
    value["model"] = json!(model);
    Ok((value, usage))
}

#[derive(Default)]
pub(in crate::runtime) struct StreamDecoder {
    terminal: bool,
}

impl StreamDecoder {
    pub(super) fn push(&mut self, event: Event, model: &str) -> Result<Frame, Failure> {
        if event.data == "[DONE]" {
            if !self.terminal {
                return Err(Failure::upstream());
            }
            return Ok(Frame {
                output: "data: [DONE]\n\n".into(),
                usage: None,
                done: true,
            });
        }
        let mut value: Value =
            serde_json::from_str(&event.data).map_err(|_| Failure::upstream())?;
        let kind = value["event_type"]
            .as_str()
            .ok_or_else(Failure::upstream)?
            .to_owned();
        if self.terminal
            || event
                .event
                .as_deref()
                .is_some_and(|name| name != "message" && name != kind)
            || kind == "error"
            || optional(&value, "continuation_token").is_some()
        {
            return Err(Failure::upstream());
        }

        let mut observed = None;
        match kind.as_str() {
            "interaction.created" => {
                let interaction = value
                    .get_mut("interaction")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(Failure::upstream)?;
                if interaction
                    .get("continuation_token")
                    .is_some_and(|v| !v.is_null())
                {
                    return Err(Failure::upstream());
                }
                interaction.insert("model".into(), json!(model));
            }
            "interaction.in_progress"
            | "interaction.status_update"
            | "interaction.requires_action" => {
                if optional(&value, "status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| matches!(s, "failed" | "cancelled" | "requires_continuation"))
                {
                    return Err(Failure::upstream());
                }
            }
            "interaction.completed" => {
                let interaction = value
                    .get_mut("interaction")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(Failure::upstream)?;
                if interaction
                    .get("continuation_token")
                    .is_some_and(|v| !v.is_null())
                    || !interaction
                        .get("status")
                        .and_then(Value::as_str)
                        .is_some_and(terminal_status)
                {
                    return Err(Failure::upstream());
                }
                interaction.insert("model".into(), json!(model));
                observed = usage(value.get("interaction").unwrap())?;
                self.terminal = true;
            }
            _ => {}
        }

        let prefix = event
            .event
            .map(|name| format!("event: {name}\n"))
            .unwrap_or_default();
        Ok(Frame {
            output: format!("{prefix}data: {value}\n\n"),
            usage: observed,
            done: false,
        })
    }

    pub(super) fn finish(&self) -> Result<(), Failure> {
        if self.terminal {
            Ok(())
        } else {
            Err(Failure::upstream())
        }
    }
}
