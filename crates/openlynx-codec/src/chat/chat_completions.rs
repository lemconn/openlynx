//! Explicit OpenAI wire ↔ typed workload conversion; unsupported fields are rejected.
pub use crate::CodecError;
mod cache;
mod ordered;
mod stream;
pub use stream::StreamFromIr;

use super::{
    ChatCodec, ChatRequestContext, ChatStreamContext,
    validate::{
        reasoning_config, validate_cache_usage, validate_chat, validate_output_breakpoints,
    },
};
use crate::ir::*;
use openlynx_protocol::{
    framing::Event,
    openai::{chat, stream as wire_stream},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub(super) fn invalid(message: &str) -> CodecError {
    CodecError(message.into())
}

// Serde maps structurally identical typed leaves, never stores an opaque request.
pub(super) fn convert<T: Serialize, U: DeserializeOwned>(value: T) -> Result<U, CodecError> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

pub fn request_to_ir(value: Value) -> Result<ChatRequest, CodecError> {
    let wire: chat::Request = serde_json::from_value(value)?;
    // Check field presence before an empty array is normalized into no items.
    if wire
        .messages
        .iter()
        .any(|m| m.role != chat::Role::Assistant && m.tool_calls.is_some())
    {
        return Err(invalid("tool calls require assistant role"));
    }
    let request = ChatRequest {
        responses_reasoning: None,
        responses_include_encrypted: false,
        gemini_thinking: None,
        anthropic_thinking: None,
        anthropic_cache_control: None,
        model: wire.model,
        messages: wire
            .messages
            .into_iter()
            .map(|m| {
                ordered::decode_message(serde_json::to_value(m)?)
                    .and_then(|v| Ok(serde_json::from_value(v)?))
            })
            .collect::<Result<_, CodecError>>()?,
        stream: wire.stream,
        generation: Generation {
            temperature: wire.temperature,
            max_tokens: wire.max_tokens,
            max_completion_tokens: wire.max_completion_tokens,
            top_p: wire.top_p,
            frequency_penalty: wire.frequency_penalty,
            presence_penalty: wire.presence_penalty,
            seed: wire.seed,
            stop: wire.stop,
            n: wire.n,
            logit_bias: wire.logit_bias,
        },
        openai: Box::new(OpenAiOptions {
            tools: convert(wire.tools)?,
            tool_choice: wire.tool_choice,
            parallel_tool_calls: wire.parallel_tool_calls,
            stream_options: wire.stream_options,
            response_format: wire.response_format,
            modalities: wire.modalities,
            audio: wire.audio,
            prediction: wire.prediction,
            reasoning_effort: wire.reasoning_effort,
            service_tier: wire.service_tier,
            user: wire.user,
            store: wire.store,
            metadata: wire.metadata,
            safety_identifier: wire.safety_identifier,
            prompt_cache_key: wire.prompt_cache_key,
            prompt_cache_retention: wire.prompt_cache_retention,
            prompt_cache_options: wire.prompt_cache_options,
        }),
    };
    validate_chat(&request)?;
    validate_chat_tool_content(&request)?;
    Ok(request)
}

// Chat tool messages accept text only; portable codecs have separate media rules.
fn validate_chat_tool_content(request: &ChatRequest) -> Result<(), CodecError> {
    for message in request.messages.iter().filter(|m| m.role == Role::Tool) {
        for content in message.items.iter().filter_map(MessageItem::as_content) {
            if let Content::Parts(parts) = content
                && parts
                    .iter()
                    .any(|part| !matches!(part, ContentPart::Text { .. }))
            {
                return Err(invalid("Chat tool results require text content"));
            }
        }
    }
    Ok(())
}

pub fn request_from_ir(request: &ChatRequest) -> Result<Value, CodecError> {
    validate_chat(request)?;
    validate_chat_tool_content(request)?;
    let reasoning = reasoning_config(request)?;
    if request.responses_include_encrypted
        || reasoning.as_ref().is_some_and(|r| {
            r.effort.is_none()
                || r.summary.is_some()
                || r.generate_summary.is_some()
                || r.context.is_some()
                || r.mode.is_some()
        })
    {
        return Err(invalid(
            "Chat Completions cannot represent Responses reasoning options",
        ));
    }
    if request.gemini_thinking.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Gemini thinking configuration",
        ));
    }
    if request.anthropic_thinking.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Anthropic thinking configuration",
        ));
    }
    if request.anthropic_cache_control.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Anthropic automatic caching",
        ));
    }
    if request.messages.iter().any(|m| m.tool_error) {
        return Err(invalid(
            "OpenAI Chat cannot preserve explicit tool error status",
        ));
    }
    let wire = chat::Request {
        model: request.model.clone(),
        messages: request
            .messages
            .iter()
            .map(|m| {
                ordered::encode_message(serde_json::to_value(m)?)
                    .and_then(|v| Ok(serde_json::from_value(v)?))
            })
            .collect::<Result<_, CodecError>>()?,
        stream: request.stream,
        temperature: request.generation.temperature,
        max_tokens: request.generation.max_tokens,
        max_completion_tokens: request.generation.max_completion_tokens,
        top_p: request.generation.top_p,
        frequency_penalty: request.generation.frequency_penalty,
        presence_penalty: request.generation.presence_penalty,
        seed: request.generation.seed,
        stop: request.generation.stop.clone(),
        n: request.generation.n,
        logit_bias: request.generation.logit_bias.clone(),
        tools: convert(&request.openai.tools)?,
        tool_choice: request.openai.tool_choice.clone(),
        parallel_tool_calls: request.openai.parallel_tool_calls,
        stream_options: request.openai.stream_options.clone(),
        response_format: request.openai.response_format.clone(),
        modalities: request.openai.modalities.clone(),
        audio: request.openai.audio.clone(),
        prediction: request.openai.prediction.clone(),
        reasoning_effort: reasoning.and_then(|r| r.effort),
        service_tier: request.openai.service_tier.clone(),
        user: request.openai.user.clone(),
        store: request.openai.store,
        metadata: request.openai.metadata.clone(),
        safety_identifier: request.openai.safety_identifier.clone(),
        prompt_cache_key: request.openai.prompt_cache_key.clone(),
        prompt_cache_retention: request.openai.prompt_cache_retention,
        prompt_cache_options: request.openai.prompt_cache_options.clone(),
    };
    Ok(serde_json::to_value(wire)?)
}
pub fn response_to_ir(value: Value) -> Result<ChatResponse, CodecError> {
    let mut wire: chat::Response = serde_json::from_value(value)?;
    if wire.object != "chat.completion" {
        return Err(invalid("expected chat.completion object"));
    }
    if wire
        .choices
        .iter()
        .any(|c| c.message.role != chat::Role::Assistant)
    {
        return Err(invalid("response messages require assistant role"));
    }
    let usage = wire.usage.take().map(cache::decode).transpose()?;
    let mut value = serde_json::to_value(wire)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["message"] = ordered::decode_message(choice["message"].take())?;
    }
    let mut response: ChatResponse = serde_json::from_value(value)?;
    response.usage = usage;
    validate_output_breakpoints(&response)?;
    Ok(response)
}
pub fn response_from_ir(response: &ChatResponse) -> Result<Value, CodecError> {
    validate_output_breakpoints(response)?;
    let mut plain = response.clone();
    let usage = plain.usage.take().as_ref().map(cache::encode).transpose()?;
    let mut value = serde_json::to_value(plain)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["message"] = ordered::encode_message(choice["message"].take())?;
    }
    let mut wire: chat::Response = serde_json::from_value(value)?;
    wire.usage = usage;
    Ok(serde_json::to_value(wire)?)
}
pub fn event_to_ir(data: &str) -> Result<ChatEvent, CodecError> {
    if data.trim() == "[DONE]" {
        return Ok(ChatEvent::Done);
    }
    let mut wire: wire_stream::Chunk = serde_json::from_str(data)?;
    if wire.object != "chat.completion.chunk" {
        return Err(invalid("expected chat.completion.chunk object"));
    }
    let usage = wire.usage.take().map(cache::decode).transpose()?;
    let mut value = serde_json::to_value(wire)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["delta"] = serde_json::to_value(ordered::decode_delta(choice["delta"].take())?)?;
    }
    let mut chunk: ChatChunk = serde_json::from_value(value)?;
    chunk.usage = usage;
    Ok(ChatEvent::Chunk(Box::new(chunk)))
}
pub fn event_from_ir(event: &ChatEvent, public_model: &str) -> Result<String, CodecError> {
    match event {
        ChatEvent::Done => Ok("data: [DONE]\n\n".into()),
        ChatEvent::Chunk(chunk) => {
            let mut plain = (**chunk).clone();
            let usage = plain.usage.take().as_ref().map(cache::encode).transpose()?;
            let mut value = serde_json::to_value(&plain)?;
            for (choice, typed) in value["choices"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&plain.choices)
            {
                choice["delta"] = ordered::encode_delta(&typed.delta)?;
            }
            let mut wire: wire_stream::Chunk = serde_json::from_value(value)?;
            wire.usage = usage;
            wire.model = public_model.into();
            Ok(format!("data: {}\n\n", serde_json::to_string(&wire)?))
        }
    }
}

pub struct StreamToIr {
    done: bool,
}

impl StreamToIr {
    pub fn new() -> Self {
        Self { done: false }
    }
}

impl Default for StreamToIr {
    fn default() -> Self {
        Self::new()
    }
}

impl super::StreamToIr for StreamToIr {
    fn push(&mut self, frame: &Event) -> Result<Vec<ChatEvent>, CodecError> {
        if self.done {
            return Err(invalid("event after stream completion"));
        }
        let event = event_to_ir(&frame.data)?;
        self.done = event.is_done();
        Ok(vec![event])
    }

    fn finish(&mut self) -> Result<Vec<ChatEvent>, CodecError> {
        if self.done {
            Ok(vec![])
        } else {
            Err(invalid("missing stream completion"))
        }
    }
}

struct ChatStreamFromIr {
    encoder: StreamFromIr,
    include_usage: bool,
}

impl super::StreamFromIr for ChatStreamFromIr {
    fn push(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        if let ChatEvent::Chunk(chunk) = event
            && let Some(usage) = &chunk.usage
        {
            validate_cache_usage(usage)?;
        }
        if !self.include_usage
            && let ChatEvent::Chunk(chunk) = event
        {
            if chunk.choices.is_empty() {
                return Ok(String::new());
            }
            let mut chunk = chunk.clone();
            chunk.usage = None;
            return self.encoder.push(&ChatEvent::Chunk(chunk));
        }
        self.encoder.push(event)
    }
}

pub struct ChatCompletionsCodec;

impl ChatCodec for ChatCompletionsCodec {
    fn request_to_ir(
        &self,
        wire: Value,
        _ctx: &ChatRequestContext<'_>,
    ) -> Result<ChatRequest, CodecError> {
        request_to_ir(wire)
    }

    fn request_from_ir(&self, ir: &ChatRequest) -> Result<Value, CodecError> {
        request_from_ir(ir)
    }

    fn response_to_ir(&self, wire: Value) -> Result<ChatResponse, CodecError> {
        response_to_ir(wire)
    }

    fn response_from_ir(&self, ir: &ChatResponse) -> Result<Value, CodecError> {
        response_from_ir(ir)
    }

    fn stream_to_ir(&self, _max_frame_bytes: usize) -> Box<dyn super::StreamToIr> {
        Box::new(StreamToIr::new())
    }

    fn stream_from_ir(&self, ctx: &ChatStreamContext<'_>) -> Box<dyn super::StreamFromIr> {
        Box::new(ChatStreamFromIr {
            encoder: StreamFromIr::with_limit(ctx.public_model.to_owned(), ctx.max_frame_bytes),
            include_usage: ctx.include_usage,
        })
    }
}
