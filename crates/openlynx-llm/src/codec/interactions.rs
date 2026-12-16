//! Stateless Gemini Interactions conversion. Unsupported native extensions fail rather than disappear.
mod stream;
pub use stream::{StreamDecoder, StreamEncoder};

use super::CodecError;
use crate::ir::*;
use openlynx_protocol::{
    gemini as g_wire,
    interactions::{self as w},
    openai::chat as o,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn bad(s: &str) -> CodecError {
    CodecError(s.into())
}

fn message(role: Role) -> Message {
    Message {
        anthropic_cache_control: None,
        role,
        items: Vec::new(),
        tool_call_id: None,
        tool_error: false,
        name: None,
        refusal: None,
        audio: None,
    }
}

fn decode_block(block: w::ContentBlock, images: bool) -> Result<ContentPart, CodecError> {
    match block {
        w::ContentBlock::Text { text, annotations } => {
            if !annotations.is_empty() {
                return Err(bad("Interactions text annotations are unsupported"));
            }
            Ok(ContentPart::Text {
                anthropic_cache_control: None,
                text,
                prompt_cache_breakpoint: None,
            })
        }
        w::ContentBlock::Image {
            data,
            mime_type,
            uri,
            resolution,
            annotations,
        } if images => {
            if uri.is_some() || resolution.is_some() || !annotations.is_empty() {
                return Err(bad(
                    "Interactions image conversion requires inline data only",
                ));
            }
            let data = data
                .filter(|d| !d.is_empty())
                .ok_or_else(|| bad("missing image data"))?;
            let mime = mime_type.ok_or_else(|| bad("missing image mime_type"))?;
            if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp") {
                return Err(bad("unsupported inline image type"));
            }
            Ok(ContentPart::ImageUrl {
                anthropic_cache_control: None,
                prompt_cache_breakpoint: None,
                image_url: ImageUrl {
                    url: format!("data:{mime};base64,{data}"),
                    detail: None,
                },
            })
        }
        _ => Err(bad("unsupported Interactions content block")),
    }
}

fn encode_content_blocks(
    content: Option<&Content>,
    images: bool,
) -> Result<Vec<w::ContentBlock>, CodecError> {
    match content {
        None => Ok(Vec::new()),
        Some(Content::Text(s)) => Ok(vec![w::ContentBlock::Text {
            text: s.clone(),
            annotations: Vec::new(),
        }]),
        Some(Content::Parts(parts)) => parts
            .iter()
            .map(|p| match p {
                ContentPart::Text {
                    anthropic_cache_control: None,
                    text,
                    prompt_cache_breakpoint: None,
                } => Ok(w::ContentBlock::Text {
                    text: text.clone(),
                    annotations: Vec::new(),
                }),
                ContentPart::GeminiText(g)
                    if g.thought != Some(true) && g.thought_signature.is_none() =>
                {
                    Ok(w::ContentBlock::Text {
                        text: g.text.clone().unwrap_or_default(),
                        annotations: Vec::new(),
                    })
                }
                ContentPart::ImageUrl {
                    anthropic_cache_control: None,
                    image_url,
                    prompt_cache_breakpoint: None,
                } if images => {
                    super::image::default_detail(image_url)?;
                    let super::image::Source::Base64 { mime, data } =
                        super::image::source(image_url)?
                    else {
                        return Err(bad("Interactions image conversion requires inline data"));
                    };
                    if mime == "image/gif" {
                        return Err(bad("GIF images unsupported by Interactions"));
                    }
                    Ok(w::ContentBlock::Image {
                        data: Some(data.into()),
                        mime_type: Some(mime.into()),
                        uri: None,
                        resolution: None,
                        annotations: Vec::new(),
                    })
                }
                _ => Err(bad("unsupported content part for Interactions")),
            })
            .collect(),
    }
}

fn validate_portable(r: &ChatRequest) -> Result<(), CodecError> {
    validate_thinking(r.gemini_thinking.as_ref())?;
    let mut portable = r.clone();
    portable.gemini_thinking = None;
    for m in &mut portable.messages {
        if m.tool_error && m.role != Role::Tool {
            return Err(bad("tool_error requires a tool result"));
        }
        m.tool_error = false;
        let assistant = m.role == Role::Assistant;
        if m.role == Role::Tool {
            for item in &mut m.items {
                if let Some(Content::Parts(parts)) = item.as_content_mut() {
                    for part in parts.iter_mut() {
                        if let ContentPart::ImageUrl { image_url, .. } = part {
                            super::image::default_detail(image_url)?;
                            if !matches!(
                                super::image::source(image_url)?,
                                super::image::Source::Base64 { mime, .. }
                                    if matches!(mime, "image/png" | "image/jpeg" | "image/webp")
                            ) {
                                return Err(bad("unsupported tool result image for Interactions"));
                            }
                            *part = ContentPart::Text {
                                text: String::new(),
                                anthropic_cache_control: None,
                                prompt_cache_breakpoint: None,
                            };
                        }
                    }
                }
            }
        }
        for item in &mut m.items {
            let Some(Content::Parts(parts)) = item.as_content_mut() else {
                continue;
            };
            for part in parts {
                if let ContentPart::GeminiText(t) = part {
                    if !assistant {
                        return Err(bad("Gemini thinking parts require assistant role"));
                    }
                    *part = ContentPart::Text {
                        text: t.text.clone().unwrap_or_default(),
                        anthropic_cache_control: None,
                        prompt_cache_breakpoint: None,
                    };
                }
            }
        }
        for ToolCall::Function { gemini, .. } in m.tool_calls_mut() {
            *gemini = None;
        }
    }
    super::openai::validate_portable_chat(&portable)
}

pub(super) fn validate_thinking(config: Option<&g_wire::ThinkingConfig>) -> Result<(), CodecError> {
    if let Some(c) = config {
        if c.thinking_budget.is_some()
            || matches!(c.thinking_level, Some(g_wire::ThinkingLevel::Unspecified))
        {
            return Err(bad(
                "Interactions does not support thinking_budget or unspecified thinking_level",
            ));
        }
    }
    Ok(())
}

fn push_assistant_item(messages: &mut Vec<Message>, item: MessageItem) {
    if let Some(last) = messages.last_mut().filter(|m| m.role == Role::Assistant) {
        if let (
            Some(MessageItem::Content(Content::Parts(prev))),
            MessageItem::Content(Content::Parts(next)),
        ) = (last.items.last_mut(), &item)
        {
            let mut next = next.clone();
            prev.append(&mut next);
            return;
        }
        last.items.push(item);
    } else {
        let mut m = message(Role::Assistant);
        m.items.push(item);
        messages.push(m);
    }
}

pub fn decode_chat(value: Value) -> Result<ChatRequest, CodecError> {
    let wire: w::Request = serde_json::from_value(value)?;
    if wire.store == Some(true)
        || wire.background == Some(true)
        || wire.previous_interaction_id.is_some()
        || wire.continuation_token.is_some()
    {
        return Err(bad(
            "Interactions state, background and continuation are unsupported",
        ));
    }
    if wire.model.trim().is_empty() {
        return Err(bad("Interactions model must be nonempty"));
    }

    let mut messages = Vec::new();
    if let Some(sys) = wire.system_instruction {
        let mut m = message(Role::System);
        m.items.push(MessageItem::Content(Content::Text(sys)));
        messages.push(m);
    }

    let steps = match wire.input {
        w::Input::Text(text) => vec![w::Step::UserInput {
            content: Some(vec![w::ContentBlock::Text {
                text,
                annotations: Vec::new(),
            }]),
        }],
        w::Input::SingleContent(block) => vec![w::Step::UserInput {
            content: Some(vec![block]),
        }],
        w::Input::Contents(blocks) => vec![w::Step::UserInput {
            content: Some(blocks),
        }],
        w::Input::Steps(steps) => steps,
    };
    if steps.is_empty() {
        return Err(bad("Interactions input must be nonempty"));
    }

    let mut pending: BTreeSet<String> = BTreeSet::new();
    for step in steps {
        match step {
            w::Step::UserInput { content } => {
                if !pending.is_empty() {
                    return Err(bad("missing function_result for pending function_call"));
                }
                let blocks = content.ok_or_else(|| bad("user_input requires content"))?;
                if blocks.is_empty() {
                    return Err(bad("user_input content must be nonempty"));
                }
                let parts = blocks
                    .into_iter()
                    .map(|b| decode_block(b, true))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut m = message(Role::User);
                m.items.push(MessageItem::Content(Content::Parts(parts)));
                messages.push(m);
            }
            w::Step::Thought { signature, summary } => {
                if !pending.is_empty() {
                    return Err(bad("missing function_result for pending function_call"));
                }
                let mut text_parts = Vec::new();
                if let Some(summary) = summary {
                    for item in summary {
                        let w::ThoughtSummaryBlock::Text { text, annotations } = item;
                        if !annotations.is_empty() {
                            return Err(bad("thought annotations are unsupported"));
                        }
                        text_parts.push(text);
                    }
                }
                let text = (!text_parts.is_empty()).then(|| text_parts.join("\n"));
                if text.is_none() && signature.as_deref().is_none_or(str::is_empty) {
                    return Err(bad("thought step requires summary or signature"));
                }
                push_assistant_item(
                    &mut messages,
                    MessageItem::Content(Content::Parts(vec![ContentPart::GeminiText(
                        GeminiText {
                            text,
                            thought: Some(true),
                            thought_signature: signature,
                        },
                    )])),
                );
            }
            w::Step::ModelOutput { content, error } => {
                if !pending.is_empty() {
                    return Err(bad("missing function_result for pending function_call"));
                }
                if error.is_some() {
                    return Err(bad("failed model_output step in input is unsupported"));
                }
                let blocks = content.ok_or_else(|| bad("model_output requires content"))?;
                if blocks.is_empty() {
                    return Err(bad("model_output content must be nonempty"));
                }
                let parts = blocks
                    .into_iter()
                    .map(|b| decode_block(b, false))
                    .collect::<Result<Vec<_>, _>>()?;
                push_assistant_item(&mut messages, MessageItem::Content(Content::Parts(parts)));
            }
            w::Step::FunctionCall {
                id,
                name,
                arguments,
                signature,
            } => {
                if id.is_empty() || name.is_empty() || !arguments.is_object() {
                    return Err(bad("invalid Interactions function_call step"));
                }
                if !pending.insert(id.clone()) {
                    return Err(bad("duplicate function_call id"));
                }
                let gemini = signature.map(|sig| GeminiCall {
                    thought: None,
                    thought_signature: Some(sig),
                    omit_id: false,
                });
                push_assistant_item(
                    &mut messages,
                    MessageItem::ToolCall(ToolCall::Function {
                        gemini,
                        anthropic_cache_control: None,
                        id,
                        function: FunctionCall {
                            name,
                            arguments: serde_json::to_string(&arguments)?,
                        },
                    }),
                );
            }
            w::Step::FunctionResult {
                call_id,
                name: _,
                is_error,
                result,
                signature,
            } => {
                if signature.is_some() {
                    return Err(bad("function_result signature is unsupported"));
                }
                if call_id.is_empty() || !pending.remove(&call_id) {
                    return Err(bad("unknown or duplicate function_result call_id"));
                }
                let content = match result {
                    w::FunctionResultValue::Text(s) => Content::Text(s),
                    w::FunctionResultValue::Object(map) => {
                        Content::Text(serde_json::to_string(&map)?)
                    }
                    w::FunctionResultValue::Contents(blocks) => {
                        if blocks.is_empty() {
                            return Err(bad("function_result contents must be nonempty"));
                        }
                        Content::Parts(
                            blocks
                                .into_iter()
                                .map(|b| decode_block(b, true))
                                .collect::<Result<Vec<_>, _>>()?,
                        )
                    }
                };
                let mut m = message(Role::Tool);
                m.tool_call_id = Some(call_id);
                m.tool_error = is_error.unwrap_or(false);
                m.items.push(MessageItem::Content(content));
                messages.push(m);
            }
        }
    }

    let g = wire.generation_config.unwrap_or_default();
    if g.stream_function_call_arguments == Some(false) {
        return Err(bad(
            "disabling stream_function_call_arguments is unsupported",
        ));
    }
    let thinking_level = g
        .thinking_level
        .as_deref()
        .map(|lvl| match lvl {
            "minimal" => Ok(g_wire::ThinkingLevel::Minimal),
            "low" => Ok(g_wire::ThinkingLevel::Low),
            "medium" => Ok(g_wire::ThinkingLevel::Medium),
            "high" => Ok(g_wire::ThinkingLevel::High),
            "xhigh" => Ok(g_wire::ThinkingLevel::Xhigh),
            _ => Err(bad("unsupported Interactions thinking_level")),
        })
        .transpose()?;
    let include_thoughts = g
        .thinking_summaries
        .as_deref()
        .map(|s| match s {
            "auto" => Ok(true),
            "none" => Ok(false),
            _ => Err(bad("unsupported Interactions thinking_summaries")),
        })
        .transpose()?;
    let gemini_thinking = if thinking_level.is_some() || include_thoughts.is_some() {
        Some(g_wire::ThinkingConfig {
            include_thoughts,
            thinking_budget: None,
            thinking_level,
        })
    } else {
        None
    };

    let tools = wire
        .tools
        .map(|tools| {
            tools
                .into_iter()
                .map(|t| {
                    let w::FunctionTool::Function {
                        name,
                        description,
                        parameters,
                    } = t;
                    Ok(Tool::Function {
                        anthropic_cache_control: None,
                        function: o::FunctionDefinition {
                            name,
                            description,
                            parameters,
                            strict: None,
                        },
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()
        })
        .transpose()?;

    let tool_choice = g
        .tool_choice
        .map(|tc| match tc {
            w::ToolChoice::Mode(mode) => match mode.as_str() {
                "auto" => Ok(o::ToolChoice::Mode(o::ToolMode::Auto)),
                "none" => Ok(o::ToolChoice::Mode(o::ToolMode::None)),
                "any" => Ok(o::ToolChoice::Mode(o::ToolMode::Required)),
                _ => Err(bad("unsupported Interactions tool_choice mode")),
            },
            w::ToolChoice::Config(cfg) => {
                let mode = cfg.allowed_tools.mode.as_deref();
                let tools = cfg.allowed_tools.tools;
                match (mode, tools) {
                    (Some("validated" | "any"), Some(names)) if names.len() == 1 => {
                        Ok(o::ToolChoice::Named(o::NamedTool::Function {
                            function: o::FunctionName {
                                name: names.into_iter().next().unwrap(),
                            },
                        }))
                    }
                    (Some("auto"), None) => Ok(o::ToolChoice::Mode(o::ToolMode::Auto)),
                    (Some("none"), None) => Ok(o::ToolChoice::Mode(o::ToolMode::None)),
                    (Some("any"), None) => Ok(o::ToolChoice::Mode(o::ToolMode::Required)),
                    _ => Err(bad("unsupported Interactions tool_choice config")),
                }
            }
        })
        .transpose()?;

    let r = ChatRequest {
        responses_reasoning: None,
        responses_include_encrypted: false,
        gemini_thinking,
        anthropic_thinking: None,
        anthropic_cache_control: None,
        model: wire.model,
        messages,
        stream: wire.stream,
        generation: Generation {
            temperature: g.temperature,
            max_tokens: g.max_output_tokens,
            top_p: g.top_p,
            seed: g.seed,
            stop: g.stop_sequences.map(o::Stop::Multiple),
            ..Default::default()
        },
        openai: Box::new(OpenAiOptions {
            tools,
            tool_choice,
            ..Default::default()
        }),
    };
    validate_portable(&r)?;
    Ok(r)
}

pub fn encode_chat(r: &ChatRequest) -> Result<Value, CodecError> {
    if r.responses_reasoning.is_some() || r.responses_include_encrypted {
        return Err(bad(
            "Interactions cannot represent Responses reasoning controls",
        ));
    }
    if r.anthropic_thinking.is_some() || r.anthropic_cache_control.is_some() {
        return Err(bad("Interactions cannot represent Anthropic controls"));
    }
    if r.openai.reasoning_effort.is_some() {
        return Err(bad("Interactions cannot represent OpenAI reasoning_effort"));
    }
    validate_portable(r)?;
    let mut options = (*r.openai).clone();
    options.tools = None;
    options.tool_choice = None;
    options.stream_options = None;
    if options != OpenAiOptions::default()
        || r.openai
            .stream_options
            .as_ref()
            .is_some_and(|s| s.include_obfuscation.is_some())
    {
        return Err(bad("unsupported OpenAI options for Interactions"));
    }
    let g = &r.generation;
    if g.frequency_penalty.is_some()
        || g.presence_penalty.is_some()
        || g.logit_bias.is_some()
        || g.max_completion_tokens.is_some()
        || g.n.is_some_and(|n| n != 1)
    {
        return Err(bad("unsupported generation options for Interactions"));
    }

    let mut system_parts = Vec::new();
    let mut steps = Vec::new();
    let mut pending: BTreeMap<String, String> = BTreeMap::new();

    for m in &r.messages {
        if m.role != Role::Tool && !pending.is_empty() {
            return Err(bad(
                "tool results must immediately follow all calls in a batch",
            ));
        }
        if m.refusal.is_some()
            || m.audio.is_some()
            || m.name.is_some()
            || m.anthropic_cache_control.is_some()
            || (m.role != Role::Tool && m.tool_call_id.is_some())
        {
            return Err(bad("unsupported message metadata"));
        }
        match m.role {
            Role::System => {
                if !steps.is_empty() {
                    return Err(bad("system_instruction must precede conversation"));
                }
                for item in &m.items {
                    let content = item
                        .as_content()
                        .ok_or_else(|| bad("system message requires content"))?;
                    for block in encode_content_blocks(Some(content), false)? {
                        let w::ContentBlock::Text { text, .. } = block else {
                            return Err(bad("system_instruction must be text"));
                        };
                        system_parts.push(text);
                    }
                }
            }
            Role::Developer => {
                return Err(bad("developer role is not representable in Interactions"));
            }
            Role::User => {
                let mut blocks = Vec::new();
                for item in &m.items {
                    let content = item
                        .as_content()
                        .ok_or_else(|| bad("user message requires content"))?;
                    blocks.extend(encode_content_blocks(Some(content), true)?);
                }
                steps.push(w::Step::UserInput {
                    content: Some(blocks),
                });
            }
            Role::Assistant => {
                let mut pending_output = Vec::new();
                let flush_output = |out: &mut Vec<w::ContentBlock>, steps: &mut Vec<w::Step>| {
                    if !out.is_empty() {
                        steps.push(w::Step::ModelOutput {
                            content: Some(std::mem::take(out)),
                            error: None,
                        });
                    }
                };
                for item in &m.items {
                    if let Some(content) = item.as_content() {
                        match content {
                            Content::Text(t) => pending_output.push(w::ContentBlock::Text {
                                text: t.clone(),
                                annotations: Vec::new(),
                            }),
                            Content::Parts(parts) => {
                                for part in parts {
                                    match part {
                                        ContentPart::GeminiText(g)
                                            if g.thought == Some(true) || g.text.is_none() =>
                                        {
                                            flush_output(&mut pending_output, &mut steps);
                                            let summary = g.text.as_ref().map(|t| {
                                                vec![w::ThoughtSummaryBlock::Text {
                                                    text: t.clone(),
                                                    annotations: Vec::new(),
                                                }]
                                            });
                                            steps.push(w::Step::Thought {
                                                signature: g.thought_signature.clone(),
                                                summary,
                                            });
                                        }
                                        ContentPart::GeminiText(g)
                                            if g.thought_signature.is_some() =>
                                        {
                                            flush_output(&mut pending_output, &mut steps);
                                            steps.push(w::Step::Thought {
                                                signature: g.thought_signature.clone(),
                                                summary: None,
                                            });
                                            if let Some(t) = &g.text {
                                                pending_output.push(w::ContentBlock::Text {
                                                    text: t.clone(),
                                                    annotations: Vec::new(),
                                                });
                                            }
                                        }
                                        other => {
                                            pending_output.extend(encode_content_blocks(
                                                Some(&Content::Parts(vec![other.clone()])),
                                                false,
                                            )?);
                                        }
                                    }
                                }
                            }
                        }
                    } else if let Some(ToolCall::Function {
                        id,
                        function,
                        gemini,
                        ..
                    }) = item.as_tool_call()
                    {
                        flush_output(&mut pending_output, &mut steps);
                        if id.is_empty() || function.name.is_empty() {
                            return Err(bad("invalid function call"));
                        }
                        if gemini.as_ref().is_some_and(|g| g.omit_id) {
                            return Err(bad("Interactions requires explicit function_call id"));
                        }
                        let arguments: Value = serde_json::from_str(&function.arguments)?;
                        if !arguments.is_object() {
                            return Err(bad("function call arguments must be a JSON object"));
                        }
                        if pending.insert(id.clone(), function.name.clone()).is_some() {
                            return Err(bad("duplicate function call id"));
                        }
                        steps.push(w::Step::FunctionCall {
                            id: id.clone(),
                            name: function.name.clone(),
                            arguments,
                            signature: gemini.as_ref().and_then(|g| g.thought_signature.clone()),
                        });
                    }
                }
                flush_output(&mut pending_output, &mut steps);
            }
            Role::Tool => {
                super::validate_message_items(&m.items)?;
                let id = m
                    .tool_call_id
                    .as_ref()
                    .ok_or_else(|| bad("missing tool id"))?;
                let name = pending
                    .remove(id)
                    .ok_or_else(|| bad("unknown tool response id"))?;
                let result = match m.content() {
                    Some(Content::Text(s)) => w::FunctionResultValue::Text(s.clone()),
                    Some(Content::Parts(parts))
                        if matches!(parts.as_slice(), [ContentPart::GeminiFunctionResponse(_)]) =>
                    {
                        let ContentPart::GeminiFunctionResponse(res) = &parts[0] else {
                            unreachable!()
                        };
                        if !res.parts.is_empty() {
                            return Err(bad(
                                "Gemini function response $ref images cannot be represented in Interactions",
                            ));
                        }
                        w::FunctionResultValue::Object(res.response.clone().into_iter().collect())
                    }
                    content => {
                        let blocks = encode_content_blocks(content, true)?;
                        w::FunctionResultValue::Contents(blocks)
                    }
                };
                steps.push(w::Step::FunctionResult {
                    call_id: id.clone(),
                    name: Some(name),
                    is_error: m.tool_error.then_some(true),
                    result,
                    signature: None,
                });
            }
        }
    }
    if !pending.is_empty() {
        return Err(bad("missing tool results"));
    }
    if steps.is_empty() {
        return Err(bad("conversation must be nonempty"));
    }

    let thinking_level = r
        .gemini_thinking
        .as_ref()
        .and_then(|t| t.thinking_level.as_ref())
        .map(|lvl| match lvl {
            g_wire::ThinkingLevel::Minimal => Ok("minimal".to_owned()),
            g_wire::ThinkingLevel::Low => Ok("low".to_owned()),
            g_wire::ThinkingLevel::Medium => Ok("medium".to_owned()),
            g_wire::ThinkingLevel::High => Ok("high".to_owned()),
            g_wire::ThinkingLevel::Xhigh => Ok("xhigh".to_owned()),
            g_wire::ThinkingLevel::Unspecified => Err(bad(
                "Interactions does not support unspecified thinking_level",
            )),
        })
        .transpose()?;
    let thinking_summaries = r
        .gemini_thinking
        .as_ref()
        .and_then(|t| t.include_thoughts)
        .map(|b| if b { "auto" } else { "none" }.to_owned());

    let tool_choice = r.openai.tool_choice.as_ref().map(|c| match c {
        o::ToolChoice::Mode(m) => w::ToolChoice::Mode(
            match m {
                o::ToolMode::Auto => "auto",
                o::ToolMode::None => "none",
                o::ToolMode::Required => "any",
            }
            .to_owned(),
        ),
        o::ToolChoice::Named(o::NamedTool::Function { function }) => {
            w::ToolChoice::Config(w::ToolChoiceConfig {
                allowed_tools: w::AllowedTools {
                    mode: Some("validated".to_owned()),
                    tools: Some(vec![function.name.clone()]),
                },
            })
        }
    });

    let generation_config = w::GenerationConfig {
        temperature: g.temperature,
        top_p: g.top_p,
        max_output_tokens: g.max_tokens,
        seed: g.seed,
        stop_sequences: g.stop.as_ref().map(|s| match s {
            o::Stop::Single(s) => vec![s.clone()],
            o::Stop::Multiple(v) => v.clone(),
        }),
        thinking_level,
        thinking_summaries,
        tool_choice,
        stream_function_call_arguments: None,
    };
    let generation_config = if generation_config == w::GenerationConfig::default() {
        None
    } else {
        Some(generation_config)
    };

    let tools = r
        .openai
        .tools
        .as_ref()
        .map(|ts| {
            ts.iter()
                .map(|Tool::Function { function: f, .. }| {
                    if f.strict == Some(true) {
                        return Err(bad("strict tools unsupported"));
                    }
                    Ok(w::FunctionTool::Function {
                        name: f.name.clone(),
                        description: f.description.clone(),
                        parameters: f.parameters.clone(),
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()
        })
        .transpose()?;

    let model = r
        .model
        .strip_prefix("models/")
        .unwrap_or(&r.model)
        .to_owned();
    let system_instruction = (!system_parts.is_empty()).then(|| system_parts.join("\n\n"));

    let wire = w::Request {
        model,
        input: w::Input::Steps(steps),
        system_instruction,
        generation_config,
        tools,
        store: Some(false),
        stream: r.stream,
        background: None,
        previous_interaction_id: None,
        continuation_token: None,
    };
    Ok(serde_json::to_value(wire)?)
}

fn validate_response_envelope(r: &w::Response) -> Result<(), CodecError> {
    if r.object.as_deref().is_some_and(|o| o != "interaction")
        || r.errors.as_ref().is_some_and(|e| !e.is_empty())
    {
        return Err(bad("invalid or failed Interactions response"));
    }
    for (k, v) in &r.extra {
        let valid = match k.as_str() {
            "store" | "background" => v.is_null() || v == false,
            "previous_interaction_id" | "continuation_token" => v.is_null(),
            "system_instruction" | "service_tier" | "response_mime_type" | "cached_content" => {
                v.is_null() || v.is_string()
            }
            "generation_config"
            | "tools"
            | "input"
            | "labels"
            | "response_format"
            | "response_modalities"
            | "safety_settings"
            | "cache_control"
            | "continuation_ids" => true,
            "output_text" | "output_image" | "output_audio" | "output_video" => true,
            _ => false,
        };
        if !valid {
            return Err(bad("unsupported Interactions response envelope field"));
        }
    }
    Ok(())
}

pub(crate) fn decode_usage(usage: Option<w::Usage>) -> Result<Option<Usage>, CodecError> {
    let Some(u) = usage else { return Ok(None) };
    if u.total_tool_use_tokens.is_some_and(|n| n != 0) {
        return Err(bad("tool_use_tokens are unsupported"));
    }
    if u.total_input_tokens.is_none()
        && u.total_output_tokens.is_none()
        && u.total_thought_tokens.is_none()
        && u.total_tokens.is_none()
    {
        return Ok(None);
    }
    let prompt_tokens = u.total_input_tokens.unwrap_or(0);
    let completion_tokens = u
        .total_output_tokens
        .unwrap_or(0)
        .checked_add(u.total_thought_tokens.unwrap_or(0))
        .ok_or_else(|| bad("token count overflow"))?;
    let total_tokens = prompt_tokens
        .checked_add(completion_tokens)
        .ok_or_else(|| bad("token count overflow"))?;
    if u.total_tokens.is_some_and(|n| n != total_tokens)
        || u.total_cached_tokens.is_some_and(|n| n > prompt_tokens)
    {
        return Err(bad("inconsistent Interactions token counts"));
    }
    Ok(Some(Usage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        cache_creation: None,
        prompt_tokens_details: u.total_cached_tokens.map(|n| PromptTokensDetails {
            cached_tokens: Some(n),
            audio_tokens: None,
        }),
        completion_tokens_details: u.total_thought_tokens.map(|n| CompletionTokensDetails {
            reasoning_tokens: Some(n),
            audio_tokens: None,
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
    }))
}

pub(crate) fn encode_usage(u: &Usage) -> Result<w::Usage, CodecError> {
    if u.cache_creation.is_some() {
        return Err(bad("Interactions cannot represent cache creation usage"));
    }
    if u.prompt_tokens_details
        .as_ref()
        .is_some_and(|d| d.audio_tokens.is_some())
        || u.completion_tokens_details.as_ref().is_some_and(|d| {
            d.audio_tokens.is_some()
                || d.accepted_prediction_tokens.is_some()
                || d.rejected_prediction_tokens.is_some()
        })
    {
        return Err(bad("unsupported token usage details"));
    }
    let reasoning = u
        .completion_tokens_details
        .as_ref()
        .and_then(|d| d.reasoning_tokens)
        .unwrap_or(0);
    let output = u
        .completion_tokens
        .checked_sub(reasoning)
        .ok_or_else(|| bad("reasoning tokens exceed completion count"))?;
    if u.prompt_tokens.checked_add(u.completion_tokens) != Some(u.total_tokens)
        || u.prompt_tokens_details
            .as_ref()
            .and_then(|d| d.cached_tokens)
            .is_some_and(|n| n > u.prompt_tokens)
    {
        return Err(bad("inconsistent token counts"));
    }
    Ok(w::Usage {
        total_input_tokens: Some(u.prompt_tokens),
        total_output_tokens: Some(output),
        total_thought_tokens: u
            .completion_tokens_details
            .as_ref()
            .and_then(|d| d.reasoning_tokens),
        total_cached_tokens: u
            .prompt_tokens_details
            .as_ref()
            .and_then(|d| d.cached_tokens),
        total_tokens: Some(u.total_tokens),
        ..Default::default()
    })
}

fn flush_response_parts(items: &mut Vec<MessageItem>, parts: &mut Vec<ContentPart>) {
    if parts.is_empty() {
        return;
    }
    let parts = std::mem::take(parts);
    if parts
        .iter()
        .any(|part| matches!(part, ContentPart::GeminiText(_)))
    {
        items.push(MessageItem::Content(Content::Parts(parts)));
    } else {
        let text: String = parts
            .into_iter()
            .filter_map(|part| match part {
                ContentPart::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        if !text.is_empty() {
            items.push(MessageItem::Content(Content::Text(text)));
        }
    }
}

pub fn decode_chat_response(v: Value) -> Result<ChatResponse, CodecError> {
    let wire: w::Response = serde_json::from_value(v)?;
    validate_response_envelope(&wire)?;

    let mut items = Vec::new();
    let mut parts = Vec::new();
    let mut tools = 0usize;

    for step in wire.steps.unwrap_or_default() {
        match step {
            w::Step::UserInput { .. } => {}
            w::Step::Thought { signature, summary } => {
                let mut texts = Vec::new();
                if let Some(summary) = summary {
                    for item in summary {
                        let w::ThoughtSummaryBlock::Text { text, annotations } = item;
                        if !annotations.is_empty() {
                            return Err(bad("thought annotations are unsupported"));
                        }
                        texts.push(text);
                    }
                }
                let text = (!texts.is_empty()).then(|| texts.join("\n"));
                if text.is_none() && signature.as_deref().is_none_or(str::is_empty) {
                    return Err(bad("empty thought step"));
                }
                parts.push(ContentPart::GeminiText(GeminiText {
                    text,
                    thought: Some(true),
                    thought_signature: signature,
                }));
            }
            w::Step::ModelOutput { content, error } => {
                if error.is_some() {
                    return Err(bad("failed model_output step"));
                }
                for block in content.unwrap_or_default() {
                    parts.push(decode_block(block, false)?);
                }
            }
            w::Step::FunctionCall {
                id,
                name,
                arguments,
                signature,
            } => {
                if id.is_empty() || name.is_empty() || !arguments.is_object() {
                    return Err(bad("invalid Interactions function_call"));
                }
                flush_response_parts(&mut items, &mut parts);
                let gemini = signature.map(|sig| GeminiCall {
                    thought: None,
                    thought_signature: Some(sig),
                    omit_id: false,
                });
                items.push(MessageItem::ToolCall(ToolCall::Function {
                    gemini,
                    anthropic_cache_control: None,
                    id,
                    function: FunctionCall {
                        name,
                        arguments: serde_json::to_string(&arguments)?,
                    },
                }));
                tools += 1;
            }
            w::Step::FunctionResult { .. } => {
                return Err(bad("unexpected function_result step in response"));
            }
        }
    }
    flush_response_parts(&mut items, &mut parts);

    let finish = match wire.status.as_str() {
        "completed" => {
            if tools > 0 {
                "tool_calls"
            } else {
                "stop"
            }
        }
        "requires_action" => {
            if tools == 0 {
                return Err(bad("requires_action without function_call"));
            }
            "tool_calls"
        }
        "incomplete" | "budget_exceeded" => "length",
        _ => return Err(bad("unsupported or failed Interactions status")),
    };

    Ok(ChatResponse {
        id: if wire.id.is_empty() {
            "v1_openlynx".into()
        } else {
            wire.id
        },
        object: "chat.completion".into(),
        created: 0,
        model: wire.model.unwrap_or_default(),
        choices: vec![Choice {
            index: 0,
            message: ResponseMessage {
                role: Role::Assistant,
                items,
                refusal: None,
                audio: None,
            },
            finish_reason: Some(finish.into()),
            logprobs: None,
        }],
        usage: decode_usage(wire.usage)?,
        system_fingerprint: None,
        service_tier: None,
    })
}

pub fn encode_chat_response(r: &ChatResponse) -> Result<Value, CodecError> {
    super::openai::validate_output_breakpoints(r)?;
    if r.choices.len() != 1 || r.service_tier.is_some() || r.system_fingerprint.is_some() {
        return Err(bad("unsupported response metadata or choices"));
    }
    let c = &r.choices[0];
    if c.message.role != Role::Assistant
        || c.message.refusal.is_some()
        || c.message.audio.is_some()
        || c.logprobs.is_some()
    {
        return Err(bad("unsupported response payload"));
    }
    let finish = c
        .finish_reason
        .as_deref()
        .ok_or_else(|| bad("missing finish reason"))?;
    let status = match finish {
        "stop" => "completed",
        "tool_calls" => "requires_action",
        "length" | "content_filter" => "incomplete",
        _ => return Err(bad("unsupported finish reason")),
    };

    let mut steps = Vec::new();
    let mut pending_output = Vec::new();
    let flush_output = |out: &mut Vec<w::ContentBlock>, steps: &mut Vec<w::Step>| {
        if !out.is_empty() {
            steps.push(w::Step::ModelOutput {
                content: Some(std::mem::take(out)),
                error: None,
            });
        }
    };

    for item in &c.message.items {
        if let Some(content) = item.as_content() {
            match content {
                Content::Text(t) => pending_output.push(w::ContentBlock::Text {
                    text: t.clone(),
                    annotations: Vec::new(),
                }),
                Content::Parts(parts) => {
                    for part in parts {
                        match part {
                            ContentPart::GeminiText(g)
                                if g.thought == Some(true) || g.text.is_none() =>
                            {
                                flush_output(&mut pending_output, &mut steps);
                                let summary = g.text.as_ref().map(|t| {
                                    vec![w::ThoughtSummaryBlock::Text {
                                        text: t.clone(),
                                        annotations: Vec::new(),
                                    }]
                                });
                                steps.push(w::Step::Thought {
                                    signature: g.thought_signature.clone(),
                                    summary,
                                });
                            }
                            ContentPart::GeminiText(g) if g.thought_signature.is_some() => {
                                flush_output(&mut pending_output, &mut steps);
                                steps.push(w::Step::Thought {
                                    signature: g.thought_signature.clone(),
                                    summary: None,
                                });
                                if let Some(t) = &g.text {
                                    pending_output.push(w::ContentBlock::Text {
                                        text: t.clone(),
                                        annotations: Vec::new(),
                                    });
                                }
                            }
                            other => {
                                pending_output.extend(encode_content_blocks(
                                    Some(&Content::Parts(vec![other.clone()])),
                                    false,
                                )?);
                            }
                        }
                    }
                }
            }
        } else if let Some(ToolCall::Function {
            id,
            function,
            gemini,
            ..
        }) = item.as_tool_call()
        {
            flush_output(&mut pending_output, &mut steps);
            if id.is_empty() || function.name.is_empty() {
                return Err(bad("invalid function call"));
            }
            let arguments: Value = serde_json::from_str(&function.arguments)?;
            if !arguments.is_object() {
                return Err(bad("function call arguments must be a JSON object"));
            }
            steps.push(w::Step::FunctionCall {
                id: id.clone(),
                name: function.name.clone(),
                arguments,
                signature: gemini.as_ref().and_then(|g| g.thought_signature.clone()),
            });
        }
    }
    flush_output(&mut pending_output, &mut steps);

    let id = if r.id.is_empty() {
        "v1_openlynx".to_owned()
    } else {
        r.id.clone()
    };

    Ok(serde_json::to_value(w::Response {
        id,
        object: Some("interaction".into()),
        model: Some(r.model.clone()),
        status: status.into(),
        created: None,
        updated: None,
        steps: Some(steps),
        usage: r.usage.as_ref().map(encode_usage).transpose()?,
        errors: None,
        extra: BTreeMap::new(),
    })?)
}
