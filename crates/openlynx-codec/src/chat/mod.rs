pub mod chat_completions;
pub mod generate_content;
pub mod interactions;
pub mod messages;
pub mod responses;
mod validate;

use crate::{
    CodecError,
    ir::{ChatEvent, ChatRequest, ChatResponse},
};
use openlynx_protocol::framing::Event;
use serde_json::Value;

/// Wire API selection is independent of workload and provider credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatFormat {
    ChatCompletions,
    Responses,
    Messages,
    GenerateContent,
    Interactions,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ChatRequestContext<'a> {
    pub path_model: Option<&'a str>,
    pub streaming: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct ChatStreamContext<'a> {
    pub public_model: &'a str,
    pub max_frame_bytes: usize,
    pub include_usage: bool,
}

pub trait StreamToIr: Send {
    fn push(&mut self, frame: &Event) -> Result<Vec<ChatEvent>, CodecError>;
    fn finish(&mut self) -> Result<Vec<ChatEvent>, CodecError>;
}

pub trait StreamFromIr: Send {
    fn push(&mut self, event: &ChatEvent) -> Result<String, CodecError>;
}

pub trait ChatCodec: Send + Sync {
    fn request_to_ir(
        &self,
        wire: Value,
        ctx: &ChatRequestContext<'_>,
    ) -> Result<ChatRequest, CodecError>;
    fn request_from_ir(&self, ir: &ChatRequest) -> Result<Value, CodecError>;
    fn response_to_ir(&self, wire: Value) -> Result<ChatResponse, CodecError>;
    fn response_from_ir(&self, ir: &ChatResponse) -> Result<Value, CodecError>;
    fn stream_to_ir(&self, max_frame_bytes: usize) -> Box<dyn StreamToIr>;
    fn stream_from_ir(&self, ctx: &ChatStreamContext<'_>) -> Box<dyn StreamFromIr>;
}

impl ChatFormat {
    pub fn codec(self) -> &'static dyn ChatCodec {
        match self {
            Self::ChatCompletions => &chat_completions::ChatCompletionsCodec,
            Self::Responses => &responses::ResponsesCodec,
            Self::Messages => &messages::MessagesCodec,
            Self::GenerateContent => &generate_content::GenerateContentCodec,
            Self::Interactions => &interactions::InteractionsCodec,
        }
    }
}
