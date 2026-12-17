use super::{EmbeddingCodec, EmbeddingRequestContext, EmbeddingResponseContext};
use crate::{
    CodecError,
    ir::{EmbeddingRequest, EmbeddingResponse, Input},
};
use openlynx_protocol::openai::embedding;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

fn invalid(message: &str) -> CodecError {
    CodecError(message.into())
}

fn convert<T: Serialize, U: DeserializeOwned>(value: T) -> Result<U, CodecError> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

fn validate_embedding(request: &EmbeddingRequest) -> Result<(), CodecError> {
    if request.model.trim().is_empty() {
        return Err(invalid("model must be nonempty"));
    }
    let empty = match &request.input {
        Input::Text(s) => s.is_empty(),
        Input::Texts(v) => v.is_empty() || v.iter().any(String::is_empty),
        Input::Tokens(v) => v.is_empty(),
        Input::TokenBatches(v) => v.is_empty() || v.iter().any(Vec::is_empty),
    };
    if empty || request.dimensions == Some(0) {
        return Err(invalid("embedding input and dimensions must be nonempty"));
    }
    Ok(())
}

pub fn request_to_ir(value: Value) -> Result<EmbeddingRequest, CodecError> {
    let wire: embedding::Request = serde_json::from_value(value)?;
    let request: EmbeddingRequest = convert(wire)?;
    validate_embedding(&request)?;
    Ok(request)
}

pub fn request_from_ir(request: &EmbeddingRequest) -> Result<Value, CodecError> {
    validate_embedding(request)?;
    let wire: embedding::Request = convert(request)?;
    Ok(serde_json::to_value(wire)?)
}

pub fn response_to_ir(value: Value) -> Result<EmbeddingResponse, CodecError> {
    let wire: embedding::Response = serde_json::from_value(value)?;
    if wire.object != "list" || wire.data.iter().any(|item| item.object != "embedding") {
        return Err(invalid("expected embedding list object"));
    }
    convert(wire)
}

pub fn response_from_ir(response: &EmbeddingResponse) -> Result<Value, CodecError> {
    let wire: embedding::Response = convert(response)?;
    Ok(serde_json::to_value(wire)?)
}

pub struct EmbeddingsCodec;

impl EmbeddingCodec for EmbeddingsCodec {
    fn request_to_ir(
        &self,
        wire: Value,
        _ctx: &EmbeddingRequestContext<'_>,
    ) -> Result<EmbeddingRequest, CodecError> {
        request_to_ir(wire)
    }

    fn request_from_ir(&self, ir: &EmbeddingRequest) -> Result<Value, CodecError> {
        request_from_ir(ir)
    }

    fn response_to_ir(&self, wire: Value) -> Result<EmbeddingResponse, CodecError> {
        response_to_ir(wire)
    }

    fn response_from_ir(
        &self,
        ir: &EmbeddingResponse,
        _ctx: &EmbeddingResponseContext,
    ) -> Result<Value, CodecError> {
        response_from_ir(ir)
    }
}
