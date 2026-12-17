pub mod embed_content;
pub mod embeddings;

use crate::{
    CodecError,
    ir::{EmbeddingRequest, EmbeddingResponse},
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmbeddingFormat {
    Embeddings,
    EmbedContent,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EmbeddingRequestContext<'a> {
    pub path_model: Option<&'a str>,
    pub batch: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EmbeddingResponseContext {
    pub batch: bool,
}

pub trait EmbeddingCodec: Send + Sync {
    fn request_to_ir(
        &self,
        wire: Value,
        ctx: &EmbeddingRequestContext<'_>,
    ) -> Result<EmbeddingRequest, CodecError>;
    fn request_from_ir(&self, ir: &EmbeddingRequest) -> Result<Value, CodecError>;
    fn response_to_ir(&self, wire: Value) -> Result<EmbeddingResponse, CodecError>;
    fn response_from_ir(
        &self,
        ir: &EmbeddingResponse,
        ctx: &EmbeddingResponseContext,
    ) -> Result<Value, CodecError>;
}

impl EmbeddingFormat {
    pub fn codec(self) -> &'static dyn EmbeddingCodec {
        match self {
            Self::Embeddings => &embeddings::EmbeddingsCodec,
            Self::EmbedContent => &embed_content::EmbedContentCodec,
        }
    }
}
