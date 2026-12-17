use super::*;
use openlynx_protocol::framing::Event;
use std::collections::BTreeMap;

const DEFAULT_LIMIT: usize = 1024 * 1024;

enum OpenStep {
    UserInput,
    ModelOutput {
        position: Option<StreamPosition>,
    },
    Thought {
        summary: Vec<String>,
        signature: Option<String>,
        bytes: usize,
    },
    FunctionCall {
        position: StreamPosition,
        tool_index: u32,
        id: String,
        name: String,
        signature: Option<String>,
        emitted_header: bool,
    },
}

pub struct StreamToIr {
    id: String,
    model: String,
    steps: BTreeMap<u32, OpenStep>,
    tools: u32,
    parts: u32,
    created: bool,
    terminal: bool,
    failed: bool,
    done: bool,
    max_bytes: usize,
}

impl Default for StreamToIr {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamToIr {
    pub fn new() -> Self {
        Self::with_limit(DEFAULT_LIMIT)
    }

    pub fn with_limit(max_bytes: usize) -> Self {
        Self {
            id: "v1_openlynx".to_owned(),
            model: String::new(),
            steps: BTreeMap::new(),
            tools: 0,
            parts: 0,
            created: false,
            terminal: false,
            failed: false,
            done: false,
            max_bytes,
        }
    }

    pub fn push(&mut self, event: &Event) -> Result<Vec<ChatEvent>, CodecError> {
        if self.failed || self.done {
            return Err(bad("Interactions stream already ended"));
        }
        let result = self.push_inner(event);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn chunk(&self, delta: Delta, finish: Option<String>, usage: Option<Usage>) -> ChatEvent {
        ChatEvent::Chunk(Box::new(ChatChunk {
            id: self.id.clone(),
            object: "chat.completion.chunk".into(),
            created: 0,
            model: self.model.clone(),
            choices: vec![StreamChoice {
                index: 0,
                delta,
                finish_reason: finish,
                logprobs: None,
            }],
            usage,
            system_fingerprint: None,
            service_tier: None,
            obfuscation: None,
        }))
    }

    fn alloc_position(parts: &mut u32) -> Result<StreamPosition, CodecError> {
        let item = StreamItem::Ordered(*parts);
        *parts = parts
            .checked_add(1)
            .ok_or_else(|| bad("too many Interactions stream parts"))?;
        Ok(StreamPosition { item, part: 0 })
    }

    fn next_position(&mut self) -> Result<StreamPosition, CodecError> {
        Self::alloc_position(&mut self.parts)
    }

    fn push_inner(&mut self, event: &Event) -> Result<Vec<ChatEvent>, CodecError> {
        if event.data.len() > self.max_bytes {
            return Err(bad("Interactions stream frame exceeds byte limit"));
        }
        if event.data == "[DONE]" {
            if !self.terminal {
                return Err(bad(
                    "Interactions stream [DONE] before interaction.completed",
                ));
            }
            return Ok(Vec::new());
        }
        let parsed: w::StreamEvent = serde_json::from_str(&event.data)?;
        if self.terminal {
            return Err(bad("Interactions event after completion"));
        }

        let expected_event = match &parsed {
            w::StreamEvent::InteractionCreated { .. } => "interaction.created",
            w::StreamEvent::InteractionInProgress { .. } => "interaction.in_progress",
            w::StreamEvent::InteractionStatusUpdate { .. } => "interaction.status_update",
            w::StreamEvent::InteractionRequiresAction { .. } => "interaction.requires_action",
            w::StreamEvent::StepStart { .. } => "step.start",
            w::StreamEvent::StepDelta { .. } => "step.delta",
            w::StreamEvent::StepStop { .. } => "step.stop",
            w::StreamEvent::InteractionCompleted { .. } => "interaction.completed",
            w::StreamEvent::Error { .. } => "error",
        };
        if event
            .event
            .as_deref()
            .is_some_and(|name| name != "message" && name != expected_event)
        {
            return Err(bad("Interactions SSE event name mismatch"));
        }

        let mut out = Vec::new();
        match parsed {
            w::StreamEvent::Error { .. } => {
                return Err(bad("Interactions stream reported an error"));
            }
            w::StreamEvent::InteractionCreated { interaction, .. } => {
                if self.created {
                    return Err(bad("duplicate interaction.created"));
                }
                if interaction.continuation_token.is_some() {
                    return Err(bad("continuation_token is unsupported"));
                }
                if let Some(id) = interaction.id
                    && !id.is_empty()
                {
                    self.id = id;
                }
                if let Some(model) = interaction.model {
                    self.model = model;
                }
                self.created = true;
                out.push(self.chunk(
                    Delta {
                        role: Some(Role::Assistant),
                        ..Default::default()
                    },
                    None,
                    None,
                ));
            }
            w::StreamEvent::InteractionInProgress { status, .. }
            | w::StreamEvent::InteractionRequiresAction { status, .. } => {
                if status
                    .as_deref()
                    .is_some_and(|s| matches!(s, "failed" | "cancelled" | "requires_continuation"))
                {
                    return Err(bad("Interactions stream failed or requires continuation"));
                }
            }
            w::StreamEvent::InteractionStatusUpdate {
                status,
                continuation_token,
                ..
            } => {
                if continuation_token.is_some()
                    || matches!(
                        status.as_str(),
                        "failed" | "cancelled" | "requires_continuation"
                    )
                {
                    return Err(bad("Interactions stream failed or requires continuation"));
                }
            }
            w::StreamEvent::StepStart { index, step, .. } => {
                if self.steps.contains_key(&index) {
                    return Err(bad("duplicate Interactions step index"));
                }
                match step {
                    w::Step::UserInput { .. } => {
                        self.steps.insert(index, OpenStep::UserInput);
                    }
                    w::Step::ModelOutput { content, error } => {
                        if error.is_some() {
                            return Err(bad("failed model_output step"));
                        }
                        let mut position = None;
                        if let Some(blocks) = content {
                            for block in blocks {
                                let ContentPart::Text { text, .. } = decode_block(block, false)?
                                else {
                                    return Err(bad("unsupported streamed model_output block"));
                                };
                                if let Some(pos) = position {
                                    out.push(self.chunk(
                                        Delta {
                                            role: Some(Role::Assistant),
                                            events: vec![PositionedDelta {
                                                position: pos,
                                                delta: PartDelta::Text(text),
                                            }],
                                            ..Default::default()
                                        },
                                        None,
                                        None,
                                    ));
                                } else {
                                    let pos = self.next_position()?;
                                    position = Some(pos);
                                    out.push(self.chunk(
                                        Delta {
                                            role: Some(Role::Assistant),
                                            events: vec![
                                                PositionedDelta {
                                                    position: pos,
                                                    delta: PartDelta::Start(StreamPartKind::Text),
                                                },
                                                PositionedDelta {
                                                    position: pos,
                                                    delta: PartDelta::Text(text),
                                                },
                                            ],
                                            ..Default::default()
                                        },
                                        None,
                                        None,
                                    ));
                                }
                            }
                        }
                        self.steps.insert(index, OpenStep::ModelOutput { position });
                    }
                    w::Step::Thought { signature, summary } => {
                        let mut texts = Vec::new();
                        let mut bytes = signature.as_ref().map_or(0, String::len);
                        if let Some(summary) = summary {
                            for item in summary {
                                let w::ThoughtSummaryBlock::Text { text, annotations } = item;
                                if !annotations.is_empty() {
                                    return Err(bad("thought annotations are unsupported"));
                                }
                                bytes = bytes
                                    .checked_add(text.len())
                                    .filter(|n| *n <= self.max_bytes)
                                    .ok_or_else(|| bad("thought step exceeds byte limit"))?;
                                texts.push(text);
                            }
                        }
                        self.steps.insert(
                            index,
                            OpenStep::Thought {
                                summary: texts,
                                signature,
                                bytes,
                            },
                        );
                    }
                    w::Step::FunctionCall {
                        id,
                        name,
                        arguments,
                        signature,
                    } => {
                        if !arguments.is_object() {
                            return Err(bad("function_call arguments must be an object"));
                        }
                        let tool_index = self.tools;
                        self.tools = self
                            .tools
                            .checked_add(1)
                            .ok_or_else(|| bad("too many tool calls"))?;
                        let pos = self.next_position()?;
                        let mut emitted_header = false;
                        if !id.is_empty() && !name.is_empty() {
                            let gemini = signature.as_ref().map(|sig| GeminiCall {
                                thought: None,
                                thought_signature: Some(sig.clone()),
                                omit_id: false,
                            });
                            out.push(self.chunk(
                                Delta {
                                    role: Some(Role::Assistant),
                                    events: vec![
                                        PositionedDelta {
                                            position: pos,
                                            delta: PartDelta::Start(StreamPartKind::ToolCall),
                                        },
                                        PositionedDelta {
                                            position: pos,
                                            delta: PartDelta::ToolCall(ToolCallDelta {
                                                gemini,
                                                index: tool_index,
                                                id: Some(id.clone()),
                                                r#type: Some(FunctionType::Function),
                                                function: Some(FunctionDelta {
                                                    name: Some(name.clone()),
                                                    arguments: None,
                                                }),
                                            }),
                                        },
                                    ],
                                    ..Default::default()
                                },
                                None,
                                None,
                            ));
                            emitted_header = true;
                        }
                        self.steps.insert(
                            index,
                            OpenStep::FunctionCall {
                                position: pos,
                                tool_index,
                                id,
                                name,
                                signature,
                                emitted_header,
                            },
                        );
                    }
                    w::Step::FunctionResult { .. } => {
                        return Err(bad("unexpected function_result step in response stream"));
                    }
                }
            }
            w::StreamEvent::StepDelta { index, delta, .. } => {
                let mut emit_text: Option<(bool, StreamPosition, String)> = None;
                let mut emit_args: Option<(StreamPosition, ToolCallDelta)> = None;
                {
                    let step = self
                        .steps
                        .get_mut(&index)
                        .ok_or_else(|| bad("step.delta for unknown step"))?;
                    match (step, delta) {
                        (OpenStep::UserInput, _) => {}
                        (OpenStep::ModelOutput { position }, w::StepDelta::Text { text }) => {
                            let need_start = position.is_none();
                            let pos = match *position {
                                Some(pos) => pos,
                                None => {
                                    let pos = Self::alloc_position(&mut self.parts)?;
                                    *position = Some(pos);
                                    pos
                                }
                            };
                            emit_text = Some((need_start, pos, text));
                        }
                        (
                            OpenStep::Thought {
                                summary,
                                signature,
                                bytes,
                            },
                            delta,
                        ) => match delta {
                            w::StepDelta::ThoughtSummary {
                                content: Some(w::ThoughtSummaryBlock::Text { text, annotations }),
                            } => {
                                if !annotations.is_empty() {
                                    return Err(bad("thought annotations are unsupported"));
                                }
                                *bytes = bytes
                                    .checked_add(text.len())
                                    .filter(|n| *n <= self.max_bytes)
                                    .ok_or_else(|| bad("thought summary exceeds byte limit"))?;
                                summary.push(text);
                            }
                            w::StepDelta::ThoughtSummary { content: None } => {}
                            w::StepDelta::ThoughtSignature { signature: sig } => {
                                if let Some(sig) = sig {
                                    *bytes = bytes
                                        .checked_add(sig.len())
                                        .filter(|n| *n <= self.max_bytes)
                                        .ok_or_else(|| {
                                            bad("thought signature exceeds byte limit")
                                        })?;
                                    *signature = Some(sig);
                                }
                            }
                            _ => return Err(bad("unexpected delta for thought step")),
                        },
                        (
                            OpenStep::FunctionCall {
                                position,
                                tool_index,
                                id,
                                name,
                                signature,
                                emitted_header,
                            },
                            w::StepDelta::ArgumentsDelta {
                                arguments,
                                id: delta_id,
                                signature: delta_sig,
                            },
                        ) => {
                            if let Some(delta_id) = delta_id
                                && !delta_id.is_empty()
                            {
                                if id.is_empty() {
                                    *id = delta_id;
                                } else if id != &delta_id {
                                    return Err(bad("function_call id changed in delta"));
                                }
                            }
                            let mut gemini_delta = None;
                            if let Some(sig) = delta_sig {
                                if signature.is_none() {
                                    *signature = Some(sig.clone());
                                    if *emitted_header {
                                        gemini_delta = Some(GeminiCall {
                                            thought: None,
                                            thought_signature: Some(sig),
                                            omit_id: false,
                                        });
                                    }
                                }
                            }
                            let send_id = if !*emitted_header && !id.is_empty() && !name.is_empty()
                            {
                                *emitted_header = true;
                                gemini_delta = signature.as_ref().map(|sig| GeminiCall {
                                    thought: None,
                                    thought_signature: Some(sig.clone()),
                                    omit_id: false,
                                });
                                Some((id.clone(), name.clone()))
                            } else {
                                None
                            };
                            emit_args = Some((
                                *position,
                                ToolCallDelta {
                                    gemini: gemini_delta,
                                    index: *tool_index,
                                    id: send_id.as_ref().map(|(i, _)| i.clone()),
                                    r#type: send_id.as_ref().map(|_| FunctionType::Function),
                                    function: Some(FunctionDelta {
                                        name: send_id.map(|(_, n)| n),
                                        arguments,
                                    }),
                                },
                            ));
                        }
                        _ => return Err(bad("step.delta does not match step type")),
                    }
                }
                if let Some((need_start, pos, text)) = emit_text {
                    let mut events = Vec::new();
                    if need_start {
                        events.push(PositionedDelta {
                            position: pos,
                            delta: PartDelta::Start(StreamPartKind::Text),
                        });
                    }
                    events.push(PositionedDelta {
                        position: pos,
                        delta: PartDelta::Text(text),
                    });
                    out.push(self.chunk(
                        Delta {
                            role: Some(Role::Assistant),
                            events,
                            ..Default::default()
                        },
                        None,
                        None,
                    ));
                } else if let Some((pos, call_delta)) = emit_args {
                    let mut events = Vec::new();
                    if call_delta.id.is_some() {
                        events.push(PositionedDelta {
                            position: pos,
                            delta: PartDelta::Start(StreamPartKind::ToolCall),
                        });
                    }
                    events.push(PositionedDelta {
                        position: pos,
                        delta: PartDelta::ToolCall(call_delta),
                    });
                    out.push(self.chunk(
                        Delta {
                            role: Some(Role::Assistant),
                            events,
                            ..Default::default()
                        },
                        None,
                        None,
                    ));
                }
            }
            w::StreamEvent::StepStop { index, .. } => {
                let step = self
                    .steps
                    .remove(&index)
                    .ok_or_else(|| bad("step.stop for unknown step"))?;
                match step {
                    OpenStep::UserInput => {}
                    OpenStep::ModelOutput { position } => {
                        if let Some(pos) = position {
                            out.push(self.chunk(
                                Delta {
                                    role: Some(Role::Assistant),
                                    events: vec![PositionedDelta {
                                        position: pos,
                                        delta: PartDelta::End,
                                    }],
                                    ..Default::default()
                                },
                                None,
                                None,
                            ));
                        }
                    }
                    OpenStep::Thought {
                        summary, signature, ..
                    } => {
                        let text = (!summary.is_empty()).then(|| summary.join(""));
                        if text.is_some() || signature.as_deref().is_some_and(|s| !s.is_empty()) {
                            let pos = self.next_position()?;
                            out.push(self.chunk(
                                Delta {
                                    role: Some(Role::Assistant),
                                    events: vec![
                                        PositionedDelta {
                                            position: pos,
                                            delta: PartDelta::Start(StreamPartKind::Text),
                                        },
                                        PositionedDelta {
                                            position: pos,
                                            delta: PartDelta::GeminiText(GeminiText {
                                                text,
                                                thought: Some(true),
                                                thought_signature: signature,
                                            }),
                                        },
                                        PositionedDelta {
                                            position: pos,
                                            delta: PartDelta::End,
                                        },
                                    ],
                                    ..Default::default()
                                },
                                None,
                                None,
                            ));
                        }
                    }
                    OpenStep::FunctionCall {
                        emitted_header,
                        position,
                        ..
                    } => {
                        if !emitted_header {
                            return Err(bad("incomplete Interactions function_call step"));
                        }
                        out.push(self.chunk(
                            Delta {
                                role: Some(Role::Assistant),
                                events: vec![PositionedDelta {
                                    position,
                                    delta: PartDelta::End,
                                }],
                                ..Default::default()
                            },
                            None,
                            None,
                        ));
                    }
                }
            }
            w::StreamEvent::InteractionCompleted { interaction, .. } => {
                if !self.steps.is_empty() {
                    return Err(bad("interaction.completed with unstopped steps"));
                }
                if interaction.continuation_token.is_some() {
                    return Err(bad("continuation_token is unsupported"));
                }
                if let Some(id) = interaction.id
                    && !id.is_empty()
                {
                    self.id = id;
                }
                if let Some(model) = interaction.model {
                    self.model = model;
                }
                let status = interaction
                    .status
                    .as_deref()
                    .ok_or_else(|| bad("interaction.completed missing status"))?;
                let finish = match status {
                    "completed" => {
                        if self.tools > 0 {
                            "tool_calls"
                        } else {
                            "stop"
                        }
                    }
                    "requires_action" => {
                        if self.tools == 0 {
                            return Err(bad("requires_action without function_call"));
                        }
                        "tool_calls"
                    }
                    "incomplete" | "budget_exceeded" => "length",
                    _ => return Err(bad("unsupported terminal Interactions status")),
                };
                let usage = usage_to_ir(interaction.usage)?;
                self.terminal = true;
                out.push(self.chunk(Delta::default(), Some(finish.into()), usage));
            }
        }
        Ok(out)
    }

    pub fn finish(&mut self) -> Result<Vec<ChatEvent>, CodecError> {
        if self.failed || !self.terminal || self.done {
            self.failed = true;
            return Err(bad(
                "Interactions stream ended without interaction.completed",
            ));
        }
        self.done = true;
        Ok(vec![ChatEvent::Done])
    }
}

impl super::super::StreamToIr for StreamToIr {
    fn push(&mut self, frame: &Event) -> Result<Vec<ChatEvent>, CodecError> {
        self.push(frame)
    }

    fn finish(&mut self) -> Result<Vec<ChatEvent>, CodecError> {
        self.finish()
    }
}

#[derive(Default)]
struct EncoderTool {
    step_index: Option<u32>,
    id: String,
    name: String,
    gemini: Option<GeminiCall>,
    args: String,
    started: bool,
    closed: bool,
}

enum OrderedSlot {
    Text {
        step_index: Option<u32>,
        is_thought: Option<bool>,
    },
    Tool(EncoderTool),
}

pub struct StreamFromIr {
    model: String,
    id: String,
    created: bool,
    next_index: u32,
    ordered: BTreeMap<StreamPosition, OrderedSlot>,
    implicit_text_step: Option<u32>,
    implicit_tools: BTreeMap<u32, EncoderTool>,
    pending_finish: Option<String>,
    usage: Option<w::Usage>,
    max_bytes: usize,
    done: bool,
    failed: bool,
}

impl StreamFromIr {
    pub fn new(public_model: String) -> Self {
        Self::with_limit(public_model, DEFAULT_LIMIT)
    }

    pub fn with_limit(public_model: String, max_bytes: usize) -> Self {
        Self {
            model: public_model,
            id: String::new(),
            created: false,
            next_index: 0,
            ordered: BTreeMap::new(),
            implicit_text_step: None,
            implicit_tools: BTreeMap::new(),
            pending_finish: None,
            usage: None,
            max_bytes,
            done: false,
            failed: false,
        }
    }

    fn alloc_step(&mut self) -> Result<u32, CodecError> {
        let idx = self.next_index;
        self.next_index = self
            .next_index
            .checked_add(1)
            .ok_or_else(|| bad("too many Interactions steps"))?;
        Ok(idx)
    }

    fn push_sse(
        out: &mut String,
        event_name: &str,
        payload: &w::StreamEvent,
    ) -> Result<(), CodecError> {
        let data = serde_json::to_string(payload)?;
        out.push_str(&format!("event: {event_name}\ndata: {data}\n\n"));
        Ok(())
    }

    fn ensure_created(&mut self, id: &str, out: &mut String) -> Result<(), CodecError> {
        if !self.created {
            self.created = true;
            self.id = if id.is_empty() {
                "v1_openlynx".to_owned()
            } else {
                id.to_owned()
            };
            Self::push_sse(
                out,
                "interaction.created",
                &w::StreamEvent::InteractionCreated {
                    event_id: None,
                    interaction: w::StreamInteraction {
                        id: Some(self.id.clone()),
                        object: Some("interaction".into()),
                        model: Some(self.model.clone()),
                        status: Some("in_progress".into()),
                        created: None,
                        updated: None,
                        steps: None,
                        usage: None,
                        service_tier: None,
                        continuation_token: None,
                    },
                },
            )?;
        }
        Ok(())
    }

    pub fn push(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        let result = self.push_inner(event);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn push_inner(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        if self.failed || self.done {
            return Err(bad("Interactions encoder already ended"));
        }
        let mut out = String::new();
        let ChatEvent::Chunk(c) = event else {
            if !self.ordered.is_empty() {
                return Err(bad("unfinished ordered step at stream end"));
            }
            self.ensure_created("v1_openlynx", &mut out)?;
            if let Some(idx) = self.implicit_text_step.take() {
                Self::push_sse(
                    &mut out,
                    "step.stop",
                    &w::StreamEvent::StepStop {
                        event_id: None,
                        index: idx,
                        step_usage: None,
                        usage: None,
                    },
                )?;
            }
            let implicit_tools = std::mem::take(&mut self.implicit_tools);
            for (_, tool) in implicit_tools {
                if let Some(idx) = tool.step_index
                    && !tool.closed
                {
                    if !tool.args.is_empty() {
                        Self::push_sse(
                            &mut out,
                            "step.delta",
                            &w::StreamEvent::StepDelta {
                                event_id: None,
                                index: idx,
                                delta: w::StepDelta::ArgumentsDelta {
                                    arguments: Some(tool.args),
                                    id: None,
                                    signature: None,
                                },
                                metadata: None,
                            },
                        )?;
                    }
                    Self::push_sse(
                        &mut out,
                        "step.stop",
                        &w::StreamEvent::StepStop {
                            event_id: None,
                            index: idx,
                            step_usage: None,
                            usage: None,
                        },
                    )?;
                }
            }
            let status = self
                .pending_finish
                .take()
                .ok_or_else(|| bad("Interactions stream ended without finish_reason"))?;
            self.done = true;
            Self::push_sse(
                &mut out,
                "interaction.completed",
                &w::StreamEvent::InteractionCompleted {
                    event_id: None,
                    interaction: w::StreamInteraction {
                        id: Some(self.id.clone()),
                        object: Some("interaction".into()),
                        model: Some(self.model.clone()),
                        status: Some(status),
                        created: None,
                        updated: None,
                        steps: None,
                        usage: self.usage.clone(),
                        service_tier: None,
                        continuation_token: None,
                    },
                },
            )?;
            if out.len() > self.max_bytes {
                return Err(bad("Interactions stream frame exceeds limit"));
            }
            return Ok(out);
        };

        if c.choices.len() > 1
            || c.service_tier.is_some()
            || c.system_fingerprint.is_some()
            || c.obfuscation.is_some()
        {
            return Err(bad("unsupported stream metadata or choices"));
        }

        self.ensure_created(&c.id, &mut out)?;
        if let Some(u) = &c.usage {
            self.usage = Some(usage_from_ir(u)?);
        }

        for choice in &c.choices {
            if choice.index != 0
                || choice.logprobs.is_some()
                || choice
                    .delta
                    .role
                    .as_ref()
                    .is_some_and(|r| *r != Role::Assistant)
            {
                return Err(bad("invalid stream choice"));
            }

            for ev in &choice.delta.events {
                super::super::validate::validate_position(ev)?;
                match (&ev.position.item, &ev.delta) {
                    (StreamItem::Ordered(_), PartDelta::ResponsesItemStart(_))
                    | (StreamItem::Ordered(_), PartDelta::ResponsesItemEnd(_)) => {}
                    (StreamItem::Ordered(_), PartDelta::Start(kind)) => {
                        let slot = match kind {
                            StreamPartKind::Text => OrderedSlot::Text {
                                step_index: None,
                                is_thought: None,
                            },
                            StreamPartKind::ToolCall => OrderedSlot::Tool(EncoderTool::default()),
                            StreamPartKind::Refusal => {
                                return Err(bad("Interactions does not support refusal parts"));
                            }
                        };
                        if self.ordered.insert(ev.position, slot).is_some() {
                            return Err(bad("duplicate ordered stream position"));
                        }
                    }
                    (StreamItem::Ordered(_), PartDelta::Text(text)) => {
                        let Some(OrderedSlot::Text {
                            step_index,
                            is_thought,
                        }) = self.ordered.get_mut(&ev.position)
                        else {
                            return Err(bad("text delta outside ordered part"));
                        };
                        if *is_thought == Some(true) {
                            return Err(bad("mixed thought and text in same part"));
                        }
                        *is_thought = Some(false);
                        let idx = match *step_index {
                            Some(idx) => idx,
                            None => {
                                let idx = self.next_index;
                                self.next_index = self
                                    .next_index
                                    .checked_add(1)
                                    .ok_or_else(|| bad("too many steps"))?;
                                *step_index = Some(idx);
                                Self::push_sse(
                                    &mut out,
                                    "step.start",
                                    &w::StreamEvent::StepStart {
                                        event_id: None,
                                        index: idx,
                                        step: w::Step::ModelOutput {
                                            content: Some(Vec::new()),
                                            error: None,
                                        },
                                    },
                                )?;
                                idx
                            }
                        };
                        Self::push_sse(
                            &mut out,
                            "step.delta",
                            &w::StreamEvent::StepDelta {
                                event_id: None,
                                index: idx,
                                delta: w::StepDelta::Text { text: text.clone() },
                                metadata: None,
                            },
                        )?;
                    }
                    (StreamItem::Ordered(_), PartDelta::GeminiText(g)) => {
                        let Some(OrderedSlot::Text {
                            step_index,
                            is_thought,
                        }) = self.ordered.get_mut(&ev.position)
                        else {
                            return Err(bad("GeminiText delta outside ordered part"));
                        };
                        if step_index.is_some() {
                            return Err(bad("duplicate GeminiText in same part"));
                        }
                        let thought = g.thought == Some(true) || g.text.is_none();
                        *is_thought = Some(thought);
                        let idx = self.next_index;
                        self.next_index = self
                            .next_index
                            .checked_add(1)
                            .ok_or_else(|| bad("too many steps"))?;
                        *step_index = Some(idx);
                        if thought {
                            Self::push_sse(
                                &mut out,
                                "step.start",
                                &w::StreamEvent::StepStart {
                                    event_id: None,
                                    index: idx,
                                    step: w::Step::Thought {
                                        signature: g.thought_signature.clone(),
                                        summary: None,
                                    },
                                },
                            )?;
                            if let Some(t) = &g.text {
                                Self::push_sse(
                                    &mut out,
                                    "step.delta",
                                    &w::StreamEvent::StepDelta {
                                        event_id: None,
                                        index: idx,
                                        delta: w::StepDelta::ThoughtSummary {
                                            content: Some(w::ThoughtSummaryBlock::Text {
                                                text: t.clone(),
                                                annotations: Vec::new(),
                                            }),
                                        },
                                        metadata: None,
                                    },
                                )?;
                            }
                        } else {
                            Self::push_sse(
                                &mut out,
                                "step.start",
                                &w::StreamEvent::StepStart {
                                    event_id: None,
                                    index: idx,
                                    step: w::Step::ModelOutput {
                                        content: Some(Vec::new()),
                                        error: None,
                                    },
                                },
                            )?;
                            if let Some(t) = &g.text {
                                Self::push_sse(
                                    &mut out,
                                    "step.delta",
                                    &w::StreamEvent::StepDelta {
                                        event_id: None,
                                        index: idx,
                                        delta: w::StepDelta::Text { text: t.clone() },
                                        metadata: None,
                                    },
                                )?;
                            }
                        }
                    }
                    (StreamItem::Ordered(_), PartDelta::ToolCall(d)) => {
                        let next_idx = self.next_index;
                        let Some(OrderedSlot::Tool(tool)) = self.ordered.get_mut(&ev.position)
                        else {
                            return Err(bad("tool delta outside ordered tool part"));
                        };
                        if let Some(id) = &d.id {
                            tool.id = id.clone();
                        }
                        if let Some(meta) = &d.gemini {
                            tool.gemini = Some(meta.clone());
                        }
                        if let Some(f) = &d.function {
                            if let Some(name) = &f.name {
                                tool.name = name.clone();
                            }
                            if let Some(args) = &f.arguments {
                                tool.args.push_str(args);
                            }
                        }
                        if !tool.started && !tool.id.is_empty() && !tool.name.is_empty() {
                            tool.started = true;
                            tool.step_index = Some(next_idx);
                            self.next_index = next_idx
                                .checked_add(1)
                                .ok_or_else(|| bad("too many steps"))?;
                            Self::push_sse(
                                &mut out,
                                "step.start",
                                &w::StreamEvent::StepStart {
                                    event_id: None,
                                    index: next_idx,
                                    step: w::Step::FunctionCall {
                                        id: tool.id.clone(),
                                        name: tool.name.clone(),
                                        arguments: serde_json::json!({}),
                                        signature: tool
                                            .gemini
                                            .as_ref()
                                            .and_then(|g| g.thought_signature.clone()),
                                    },
                                },
                            )?;
                            if !tool.args.is_empty() {
                                let args = std::mem::take(&mut tool.args);
                                Self::push_sse(
                                    &mut out,
                                    "step.delta",
                                    &w::StreamEvent::StepDelta {
                                        event_id: None,
                                        index: next_idx,
                                        delta: w::StepDelta::ArgumentsDelta {
                                            arguments: Some(args),
                                            id: None,
                                            signature: None,
                                        },
                                        metadata: None,
                                    },
                                )?;
                            }
                        } else if tool.started && !tool.args.is_empty() {
                            let idx = tool.step_index.unwrap();
                            let args = std::mem::take(&mut tool.args);
                            Self::push_sse(
                                &mut out,
                                "step.delta",
                                &w::StreamEvent::StepDelta {
                                    event_id: None,
                                    index: idx,
                                    delta: w::StepDelta::ArgumentsDelta {
                                        arguments: Some(args),
                                        id: None,
                                        signature: None,
                                    },
                                    metadata: None,
                                },
                            )?;
                        }
                    }
                    (StreamItem::Ordered(_), PartDelta::End) => {
                        let slot = self
                            .ordered
                            .remove(&ev.position)
                            .ok_or_else(|| bad("End for unknown ordered part"))?;
                        match slot {
                            OrderedSlot::Text { step_index, .. } => {
                                if let Some(idx) = step_index {
                                    Self::push_sse(
                                        &mut out,
                                        "step.stop",
                                        &w::StreamEvent::StepStop {
                                            event_id: None,
                                            index: idx,
                                            step_usage: None,
                                            usage: None,
                                        },
                                    )?;
                                }
                            }
                            OrderedSlot::Tool(tool) => {
                                let idx = tool
                                    .step_index
                                    .ok_or_else(|| bad("incomplete tool call part"))?;
                                Self::push_sse(
                                    &mut out,
                                    "step.stop",
                                    &w::StreamEvent::StepStop {
                                        event_id: None,
                                        index: idx,
                                        step_usage: None,
                                        usage: None,
                                    },
                                )?;
                            }
                        }
                    }
                    (StreamItem::OpenAiMessage, PartDelta::Text(text)) => {
                        let idx = match self.implicit_text_step {
                            Some(idx) => idx,
                            None => {
                                let idx = self.alloc_step()?;
                                self.implicit_text_step = Some(idx);
                                Self::push_sse(
                                    &mut out,
                                    "step.start",
                                    &w::StreamEvent::StepStart {
                                        event_id: None,
                                        index: idx,
                                        step: w::Step::ModelOutput {
                                            content: Some(Vec::new()),
                                            error: None,
                                        },
                                    },
                                )?;
                                idx
                            }
                        };
                        Self::push_sse(
                            &mut out,
                            "step.delta",
                            &w::StreamEvent::StepDelta {
                                event_id: None,
                                index: idx,
                                delta: w::StepDelta::Text { text: text.clone() },
                                metadata: None,
                            },
                        )?;
                    }
                    (StreamItem::OpenAiTool(tool_idx), PartDelta::ToolCall(d)) => {
                        if let Some(idx) = self.implicit_text_step.take() {
                            Self::push_sse(
                                &mut out,
                                "step.stop",
                                &w::StreamEvent::StepStop {
                                    event_id: None,
                                    index: idx,
                                    step_usage: None,
                                    usage: None,
                                },
                            )?;
                        }
                        let next_idx = self.next_index;
                        let tool = self.implicit_tools.entry(*tool_idx).or_default();
                        if let Some(id) = &d.id {
                            tool.id = id.clone();
                        }
                        if let Some(f) = &d.function {
                            if let Some(name) = &f.name {
                                tool.name = name.clone();
                            }
                            if let Some(args) = &f.arguments {
                                tool.args.push_str(args);
                            }
                        }
                        if !tool.started && !tool.id.is_empty() && !tool.name.is_empty() {
                            tool.started = true;
                            tool.step_index = Some(next_idx);
                            self.next_index = next_idx
                                .checked_add(1)
                                .ok_or_else(|| bad("too many steps"))?;
                            Self::push_sse(
                                &mut out,
                                "step.start",
                                &w::StreamEvent::StepStart {
                                    event_id: None,
                                    index: next_idx,
                                    step: w::Step::FunctionCall {
                                        id: tool.id.clone(),
                                        name: tool.name.clone(),
                                        arguments: serde_json::json!({}),
                                        signature: None,
                                    },
                                },
                            )?;
                            if !tool.args.is_empty() {
                                let args = std::mem::take(&mut tool.args);
                                Self::push_sse(
                                    &mut out,
                                    "step.delta",
                                    &w::StreamEvent::StepDelta {
                                        event_id: None,
                                        index: next_idx,
                                        delta: w::StepDelta::ArgumentsDelta {
                                            arguments: Some(args),
                                            id: None,
                                            signature: None,
                                        },
                                        metadata: None,
                                    },
                                )?;
                            }
                        } else if tool.started && !tool.args.is_empty() {
                            let idx = tool.step_index.unwrap();
                            let args = std::mem::take(&mut tool.args);
                            Self::push_sse(
                                &mut out,
                                "step.delta",
                                &w::StreamEvent::StepDelta {
                                    event_id: None,
                                    index: idx,
                                    delta: w::StepDelta::ArgumentsDelta {
                                        arguments: Some(args),
                                        id: None,
                                        signature: None,
                                    },
                                    metadata: None,
                                },
                            )?;
                        }
                    }
                    _ => return Err(bad("unsupported stream event for Interactions")),
                }
            }

            if let Some(finish) = choice.finish_reason.as_deref() {
                let status = match finish {
                    "stop" => "completed",
                    "tool_calls" => "requires_action",
                    "length" | "content_filter" => "incomplete",
                    _ => return Err(bad("unsupported finish reason for Interactions")),
                };
                self.pending_finish = Some(status.to_owned());
            }
        }

        if out.len() > self.max_bytes {
            return Err(bad("Interactions stream frame exceeds limit"));
        }
        Ok(out)
    }
}

impl super::super::StreamFromIr for StreamFromIr {
    fn push(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        self.push(event)
    }
}
