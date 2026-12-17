use crate::{
    CodecError,
    ir::{
        ChatRequest, ChatResponse, Content, ContentPart, MessageItem, PartDelta as D,
        PositionedDelta, Role, StreamItem as I, StreamPartKind, Tool, ToolCall, Usage,
    },
};
use openlynx_protocol::openai::{chat, responses};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

fn invalid(message: &str) -> CodecError {
    CodecError(message.into())
}

fn convert<T: Serialize, U: DeserializeOwned>(value: T) -> Result<U, CodecError> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

pub(super) fn model(value: &str) -> Result<(), CodecError> {
    if value.trim().is_empty() {
        Err(invalid("model must be nonempty"))
    } else {
        Ok(())
    }
}

/// Guard the single-content projection used by tool results and Chat wire fields.
pub(super) fn validate_message_items(items: &[MessageItem]) -> Result<(), CodecError> {
    for (index, item) in items.iter().enumerate() {
        if item.as_content().is_some() && index != 0 {
            return Err(invalid(
                "multiple or interleaved content groups are not supported",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_item_metadata(item: &MessageItem) -> Result<(), CodecError> {
    if let MessageItem::ResponsesMessage { id, status, .. }
    | MessageItem::ResponsesToolCall { id, status, .. } = item
        && (id.as_ref().is_some_and(|id| id.trim().is_empty())
            || *status == Some(responses::ItemStatus::InProgress))
    {
        return Err(invalid("invalid or unfinished Responses item metadata"));
    }
    Ok(())
}

/// Validate field slots without inventing an order between OpenAI Chat fields.
pub(super) fn validate_position(event: &PositionedDelta) -> Result<(), CodecError> {
    let valid = match (&event.position.item, &event.delta) {
        (I::OpenAiMessage, D::Text(_)) => event.position.part == 0,
        (I::OpenAiMessage, D::Refusal(_)) => event.position.part == 1,
        (I::OpenAiTool(index), D::ToolCall(call)) => {
            event.position.part == 0 && *index == call.index
        }
        (
            I::Ordered(_),
            D::ToolCall(_)
            | D::GeminiText(_)
            | D::AnthropicThinking(_)
            | D::Start(StreamPartKind::ToolCall)
            | D::ResponsesItemStart(_)
            | D::ResponsesItemEnd(_),
        ) => event.position.part == 0,
        (I::Ordered(_), _) => true,
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid("stream position does not match its payload"))
    }
}

pub(super) fn validate_chat(request: &ChatRequest) -> Result<(), CodecError> {
    model(&request.model)?;
    if request.messages.is_empty() {
        return Err(invalid("messages must be nonempty"));
    }
    if let Some(chat::Prediction::Content {
        content: chat::Content::Parts(parts),
    }) = &request.openai.prediction
        && parts.iter().any(|p| {
            matches!(
                p,
                chat::ContentPart::ImageUrl {
                    prompt_cache_breakpoint: Some(_),
                    ..
                }
            )
        })
    {
        return Err(invalid("prediction cache breakpoints require text content"));
    }
    for tool in request.openai.tools.iter().flatten() {
        let Tool::Function { function, .. } = tool;
        if function.name.trim().is_empty()
            || function.parameters.as_ref().is_some_and(|v| !v.is_object())
        {
            return Err(invalid("function requires a name and object parameters"));
        }
    }
    for message in &request.messages {
        for item in &message.items {
            validate_item_metadata(item)?;
        }
        for content in message.items.iter().filter_map(MessageItem::as_content) {
            if let Content::Parts(parts) = content {
                for part in parts {
                    if let ContentPart::ImageUrl { image_url, .. } = part {
                        if !matches!(message.role, Role::User | Role::Tool) {
                            return Err(invalid("images require a user or tool message"));
                        }
                        crate::media::chat_image_source(image_url)?;
                    }
                }
            }
        }
        if message.anthropic_cache_control.is_some() && message.role != Role::Tool {
            return Err(invalid("message cache control requires a tool result"));
        }
        if message.tool_error && message.role != Role::Tool {
            return Err(invalid("tool_error requires a tool result"));
        }
        if message.role == Role::Tool && message.tool_call_id.as_deref().is_none_or(str::is_empty) {
            return Err(invalid("tool messages require tool_call_id"));
        }
        if message.content().is_none()
            && message.tool_calls().next().is_none()
            && message.refusal.is_none()
            && message.audio.is_none()
        {
            return Err(invalid(
                "message requires content, tool calls, refusal or audio",
            ));
        }
        if message.tool_calls().next().is_some() && message.role != Role::Assistant {
            return Err(invalid("tool calls require assistant role"));
        }
    }
    let g = &request.generation;
    if g.temperature
        .is_some_and(|v| !v.is_finite() || !(0.0..=2.0).contains(&v))
        || g.top_p
            .is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
        || [g.frequency_penalty, g.presence_penalty]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || !(-2.0..=2.0).contains(&v))
    {
        return Err(invalid("generation parameter out of range"));
    }
    if [g.max_tokens, g.max_completion_tokens, g.n].contains(&Some(0)) {
        return Err(invalid("token and choice limits must be positive"));
    }
    if request.openai.stream_options.is_some() && !request.stream.unwrap_or(false) {
        return Err(invalid("stream_options requires streaming"));
    }
    Ok(())
}

/// Validate each portable item without imposing Chat's cross-field projection.
/// Only options are returned; this temporary message list is never dispatched.
pub(super) fn encode_portable_options(request: &ChatRequest) -> Result<Value, CodecError> {
    validate_chat(request)?;
    for message in &request.messages {
        let mut metadata = serde_json::to_value(message)?;
        metadata.as_object_mut().unwrap().remove("items");
        let _: chat::Message = serde_json::from_value(metadata)?;
        for item in &message.items {
            if let Some(content) = item.as_content() {
                let _: chat::Content = convert(content)?;
            }
            if let Some(call) = item.as_tool_call() {
                let _: chat::ToolCall = convert(call)?;
            }
        }
    }
    let mut portable = request.clone();
    portable.messages.truncate(1);
    portable.messages[0].items = vec![MessageItem::Content(Content::Text(String::new()))];
    let mut value = super::ChatFormat::ChatCompletions
        .codec()
        .request_from_ir(&portable)?;
    value.as_object_mut().unwrap().remove("messages");
    Ok(value)
}

pub(super) fn validate_portable_chat(request: &ChatRequest) -> Result<(), CodecError> {
    encode_portable_options(request).map(|_| ())
}

pub(super) fn validate_output_breakpoints(response: &ChatResponse) -> Result<(), CodecError> {
    for choice in &response.choices {
        for item in &choice.message.items {
            validate_item_metadata(item)?;
        }
        if choice.message.tool_calls().any(|c| {
            matches!(
                c,
                ToolCall::Function {
                    anthropic_cache_control: Some(_),
                    ..
                }
            )
        }) {
            return Err(invalid("cache control is not generated output"));
        }
        if choice
            .message
            .items
            .iter()
            .filter_map(MessageItem::as_content)
            .any(|content| {
                matches!(content, Content::Parts(parts) if parts.iter().any(|p| {
                    matches!(
                        p,
                        ContentPart::Text {
                            anthropic_cache_control: Some(_),
                            ..
                        } | ContentPart::ImageUrl {
                            anthropic_cache_control: Some(_),
                            ..
                        } | ContentPart::Text {
                            prompt_cache_breakpoint: Some(_),
                            ..
                        } | ContentPart::ImageUrl {
                            prompt_cache_breakpoint: Some(_),
                            ..
                        }
                    )
                }))
            })
        {
            return Err(invalid(
                "cache breakpoints are input controls, not generated output",
            ));
        }
    }
    Ok(())
}

// Only effort has an explicit correspondence between the two OpenAI APIs.
// Reject conflicting direct IR settings instead of silently choosing one.
pub(super) fn reasoning_config(
    request: &ChatRequest,
) -> Result<Option<responses::ReasoningConfig>, CodecError> {
    let mut config = request.responses_reasoning.as_deref().cloned();
    if let Some(effort) = request.openai.reasoning_effort {
        let config = config.get_or_insert_with(Default::default);
        if config.effort.is_some_and(|e| e != effort) {
            return Err(invalid("conflicting OpenAI reasoning effort settings"));
        }
        config.effort = Some(effort);
    }
    Ok(config)
}

pub(super) fn validate_cache_usage(usage: &Usage) -> Result<(), CodecError> {
    // Keep the existing observation/quota policy for legacy usage without
    // writes; this codec validates the newly supported write metadata.
    let Some(creation) = &usage.cache_creation else {
        return Ok(());
    };
    let read = usage
        .prompt_tokens_details
        .as_ref()
        .and_then(|d| d.cached_tokens)
        .unwrap_or(0);
    let written = creation.input_tokens;
    if usage.prompt_tokens.checked_add(usage.completion_tokens) != Some(usage.total_tokens)
        || read
            .checked_add(written)
            .is_none_or(|n| n > usage.prompt_tokens)
        || creation.ephemeral_5m_input_tokens.is_some()
        || creation.ephemeral_1h_input_tokens.is_some()
    {
        return Err(CodecError(
            "invalid or unrepresentable OpenAI cache/token usage".into(),
        ));
    }
    Ok(())
}
