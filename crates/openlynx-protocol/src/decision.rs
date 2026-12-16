//! Strict wire types for TypeSafe SystemOne, OpenAI Decisions, and Google Gemini Decisions.

pub mod systemone {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        pub model: String,
        pub state: Value,
        pub questions: BTreeMap<String, Question>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Question {
        Noul {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<Value>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            criteria: Option<NoulCriteria>,
        },
        Choice {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<Value>,
            criteria: BTreeMap<String, Value>,
        },
        Score {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<Value>,
            criteria: Vec<Value>,
        },
        Box {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<Value>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct NoulCriteria {
        #[serde(rename = "true", default, skip_serializing_if = "Option::is_none")]
        pub r#true: Option<Value>,
        #[serde(rename = "false", default, skip_serializing_if = "Option::is_none")]
        pub r#false: Option<Value>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Response {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub model: Option<String>,
        pub answers: BTreeMap<String, Answer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub usage: Option<Usage>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Answer {
        Noul {
            noul: f64,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
        },
        Choice {
            choice: String,
            probabilities: BTreeMap<String, f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
        },
        Score {
            score: f64,
            probabilities: BTreeMap<String, f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            legend: Option<BTreeMap<String, Value>>,
        },
        Box {
            #[serde(rename = "box")]
            r#box: BoundingBox,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct BoundingBox {
        pub top: f64,
        pub bottom: f64,
        pub left: f64,
        pub right: f64,
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Usage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub input_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub output_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub total_tokens: Option<u64>,
    }
}

pub mod openai {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        pub model: String,
        pub input: Input,
        pub questions: Vec<Question>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub safety_identifier: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub prompt_cache_key: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum Input {
        Text(String),
        Messages(Vec<InputMessage>),
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct InputMessage {
        pub role: String,
        pub content: InputContent,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum InputContent {
        Text(String),
        Parts(Vec<InputPart>),
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum InputPart {
        InputText {
            text: String,
        },
        InputJson {
            data: Value,
        },
        InputImage {
            image_url: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            detail: Option<String>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Question {
        Predicate {
            name: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<String>,
        },
        Choice {
            name: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<String>,
            choices: Vec<ChoiceOption>,
        },
        Score {
            name: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            instructions: Option<String>,
            levels: Vec<ScoreLevel>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ChoiceOption {
        pub value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub description: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ScoreLevel {
        pub label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub description: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Response {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub object: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub model: Option<String>,
        pub answers: Vec<Answer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub usage: Option<Usage>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Answer {
        Predicate {
            name: String,
            probability: f64,
        },
        Choice {
            name: String,
            choice: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
            probabilities: Vec<ChoiceProbability>,
        },
        Score {
            name: String,
            score: f64,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
            probabilities: Vec<ScoreProbability>,
        },
        Refusal {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            name: Option<String>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ChoiceProbability {
        pub value: String,
        pub probability: f64,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ScoreProbability {
        pub value: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub label: Option<String>,
        pub probability: f64,
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Usage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub input_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub input_tokens_details: Option<InputTokensDetails>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub output_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub output_tokens_details: Option<OutputTokensDetails>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub total_tokens: Option<u64>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct InputTokensDetails {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cached_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cache_write_tokens: Option<u64>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct OutputTokensDetails {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub reasoning_tokens: Option<u64>,
    }
}

pub mod gemini {
    pub use crate::interactions::{ContentBlock, Usage};
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        pub model: String,
        pub input: Input,
        pub questions: BTreeMap<String, Question>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum Input {
        Text(String),
        Block(ContentBlock),
        Blocks(Vec<ContentBlock>),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum Instructions {
        Text(String),
        Block(TextBlock),
        Blocks(Vec<TextBlock>),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TextBlock {
        #[serde(rename = "type")]
        pub kind: String,
        pub text: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Question {
        Noul {
            instructions: Instructions,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            criteria: Option<NoulCriteria>,
        },
        Choice {
            instructions: Instructions,
            criteria: BTreeMap<String, Option<String>>,
        },
        Score {
            instructions: Instructions,
            criteria: Vec<String>,
        },
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct NoulCriteria {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub true_description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub false_description: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Response {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub answers: Option<BTreeMap<String, Answer>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub prompt_feedback: Option<PromptFeedback>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub usage: Option<Usage>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
    pub enum Answer {
        Noul {
            noul: f64,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
        },
        Choice {
            choice: String,
            probabilities: BTreeMap<String, f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
        },
        Score {
            score: f64,
            probabilities: BTreeMap<String, f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            confidence: Option<f64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            legend: Option<BTreeMap<String, String>>,
        },
    }

    #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct PromptFeedback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub block_reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub block_reason_message: Option<String>,
    }
}
