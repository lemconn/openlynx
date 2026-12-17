pub mod decisions;
pub mod gemini_decisions;
pub mod systemone;
mod validate;

use crate::{
    CodecError,
    ir::{DecisionRequest, DecisionResponse},
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecisionFormat {
    SystemOne,
    Decisions,
    GeminiDecisions,
}

pub trait DecisionCodec: Send + Sync {
    fn request_to_ir(&self, wire: Value) -> Result<DecisionRequest, CodecError>;
    fn request_from_ir(&self, ir: &DecisionRequest) -> Result<Value, CodecError>;
    fn response_to_ir(&self, wire: Value) -> Result<DecisionResponse, CodecError>;
    fn response_from_ir(&self, ir: &DecisionResponse) -> Result<Value, CodecError>;
}

impl DecisionFormat {
    pub fn codec(self) -> &'static dyn DecisionCodec {
        match self {
            Self::SystemOne => &systemone::SystemOneCodec,
            Self::Decisions => &decisions::DecisionsCodec,
            Self::GeminiDecisions => &gemini_decisions::GeminiDecisionsCodec,
        }
    }
}
