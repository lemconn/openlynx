pub mod chat;
pub mod decision;
pub mod embedding;
pub mod usage;

pub use chat::*;
pub use decision::*;
pub use embedding::*;
pub use usage::*;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Workload {
    Chat,
    Embedding,
    Decision,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Chat(ChatRequest),
    Embedding(EmbeddingRequest),
    Decision(DecisionRequest),
}

impl Request {
    pub fn model(&self) -> &str {
        match self {
            Self::Chat(r) => &r.model,
            Self::Embedding(r) => &r.model,
            Self::Decision(r) => &r.model,
        }
    }

    pub fn set_model(&mut self, model: String) {
        match self {
            Self::Chat(r) => r.model = model,
            Self::Embedding(r) => r.model = model,
            Self::Decision(r) => r.model = model,
        }
    }

    pub fn is_streaming(&self) -> bool {
        matches!(self, Self::Chat(r) if r.stream.unwrap_or(false))
    }

    pub fn workload(&self) -> Workload {
        match self {
            Self::Chat(_) => Workload::Chat,
            Self::Embedding(_) => Workload::Embedding,
            Self::Decision(_) => Workload::Decision,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Chat(ChatResponse),
    Embedding(EmbeddingResponse),
    Decision(DecisionResponse),
}
