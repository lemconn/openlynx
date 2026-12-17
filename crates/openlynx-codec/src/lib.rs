//! Workload-scoped neutral IR and star-topology protocol codecs.

pub mod chat;
pub mod decision;
pub mod embedding;
pub mod ir;
pub(crate) mod media;
pub mod usage;

pub use ir::*;

/// A rejected or unsupported payload; HTTP ingress sanitizes details before responding.
#[derive(Debug, thiserror::Error)]
#[error("unsupported or invalid protocol payload: {0}")]
pub struct CodecError(pub String);

impl From<serde_json::Error> for CodecError {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}
