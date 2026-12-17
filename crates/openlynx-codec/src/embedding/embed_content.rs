use super::{EmbeddingCodec, EmbeddingRequestContext, EmbeddingResponseContext};
use crate::{
    CodecError,
    ir::{
        Embedding, EmbeddingRequest, EmbeddingResponse, EmbeddingUsage, EncodingFormat, Input,
        Vector,
    },
};
use openlynx_protocol::gemini::embed as w;
use serde_json::Value;

fn bad(message: &str) -> CodecError {
    CodecError(message.to_owned())
}

fn validate_model(model: &str) -> Result<(), CodecError> {
    if model.trim().is_empty() || model.trim() != model || model.chars().any(char::is_control) {
        return Err(bad("invalid embedding model"));
    }
    Ok(())
}

fn decode_single_request(req: w::EmbedRequest) -> Result<(String, Option<u32>), CodecError> {
    if let Some(model) = req.model.as_deref()
        && model.trim().is_empty()
    {
        return Err(bad("Gemini embedContent model cannot be empty"));
    }
    if req.task_type.is_some() || req.title.is_some() {
        return Err(bad(
            "Gemini embedContent taskType and title are only supported on native endpoints",
        ));
    }
    if req.output_dimensionality == Some(0) {
        return Err(bad("outputDimensionality must be positive"));
    }
    if req.content.parts.len() != 1 {
        return Err(bad(
            "Gemini embedContent cross-protocol requests require a single text part",
        ));
    }
    let part = req.content.parts.into_iter().next().unwrap();
    if part.inline_data.is_some() || part.file_data.is_some() {
        return Err(bad(
            "Gemini embedContent multimodal parts are only supported on native endpoints",
        ));
    }
    let text = part
        .text
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("Gemini embedContent text part cannot be empty"))?;
    Ok((text, req.output_dimensionality))
}

pub fn request_to_ir(
    value: Value,
    model: &str,
    batch: bool,
) -> Result<EmbeddingRequest, CodecError> {
    validate_model(model)?;
    if !batch {
        let wire: w::EmbedRequest = serde_json::from_value(value)?;
        let (text, dimensions) = decode_single_request(wire)?;
        return Ok(EmbeddingRequest {
            model: model.to_owned(),
            input: Input::Text(text),
            encoding_format: None,
            dimensions,
            user: None,
        });
    }

    let wire: w::BatchEmbedRequest = serde_json::from_value(value)?;
    if wire.requests.is_empty() {
        return Err(bad("batchEmbedContents requests cannot be empty"));
    }
    let mut texts = Vec::with_capacity(wire.requests.len());
    let mut common_dim: Option<Option<u32>> = None;
    for item in wire.requests {
        let (text, dim) = decode_single_request(item)?;
        match common_dim {
            None => common_dim = Some(dim),
            Some(prev) if prev != dim => {
                return Err(bad(
                    "batchEmbedContents items must share the same outputDimensionality",
                ));
            }
            Some(_) => {}
        }
        texts.push(text);
    }
    Ok(EmbeddingRequest {
        model: model.to_owned(),
        input: Input::Texts(texts),
        encoding_format: None,
        dimensions: common_dim.flatten(),
        user: None,
    })
}

pub fn request_from_ir(request: &EmbeddingRequest) -> Result<Value, CodecError> {
    validate_model(&request.model)?;
    if request.dimensions == Some(0) {
        return Err(bad("embedding dimensions must be positive"));
    }
    if request.user.is_some() {
        return Err(bad("Gemini embedContent does not support user parameter"));
    }
    if matches!(request.encoding_format, Some(EncodingFormat::Base64)) {
        return Err(bad(
            "Gemini embedContent does not support base64 encoding_format",
        ));
    }

    let resource = format!(
        "models/{}",
        request
            .model
            .strip_prefix("models/")
            .unwrap_or(&request.model)
    );
    match &request.input {
        Input::Text(text) => {
            if text.is_empty() {
                return Err(bad("embedding input cannot be empty"));
            }
            Ok(serde_json::to_value(w::EmbedRequest {
                model: Some(resource),
                content: w::Content {
                    role: None,
                    parts: vec![w::Part {
                        text: Some(text.clone()),
                        inline_data: None,
                        file_data: None,
                    }],
                },
                task_type: None,
                title: None,
                output_dimensionality: request.dimensions,
            })?)
        }
        Input::Texts(texts) => {
            if texts.is_empty() || texts.iter().any(String::is_empty) {
                return Err(bad("embedding input texts cannot be empty"));
            }
            let requests = texts
                .iter()
                .map(|text| w::EmbedRequest {
                    model: Some(resource.clone()),
                    content: w::Content {
                        role: None,
                        parts: vec![w::Part {
                            text: Some(text.clone()),
                            inline_data: None,
                            file_data: None,
                        }],
                    },
                    task_type: None,
                    title: None,
                    output_dimensionality: request.dimensions,
                })
                .collect();
            Ok(serde_json::to_value(w::BatchEmbedRequest { requests })?)
        }
        Input::Tokens(_) | Input::TokenBatches(_) => Err(bad(
            "Gemini embedContent does not support token array inputs",
        )),
    }
}

fn validate_values(values: Vec<f64>) -> Result<Vec<f64>, CodecError> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
        return Err(bad("embedding values must be non-empty finite numbers"));
    }
    Ok(values)
}

pub fn response_to_ir(value: Value) -> Result<EmbeddingResponse, CodecError> {
    let (data, usage_meta) = if value.get("embeddings").is_some() {
        let wire: w::BatchEmbedResponse = serde_json::from_value(value)?;
        if wire.embeddings.is_empty() {
            return Err(bad(
                "batchEmbedContents response embeddings cannot be empty",
            ));
        }
        let mut data = Vec::with_capacity(wire.embeddings.len());
        for (idx, item) in wire.embeddings.into_iter().enumerate() {
            let index = u32::try_from(idx).map_err(|_| bad("embedding index overflow"))?;
            data.push(Embedding {
                object: "embedding".to_owned(),
                index,
                embedding: Vector::Float(validate_values(item.values)?),
            });
        }
        (data, wire.usage_metadata)
    } else {
        let wire: w::EmbedResponse = serde_json::from_value(value)?;
        let data = vec![Embedding {
            object: "embedding".to_owned(),
            index: 0,
            embedding: Vector::Float(validate_values(wire.embedding.values)?),
        }];
        (data, wire.usage_metadata)
    };

    let prompt_tokens = usage_meta
        .as_ref()
        .and_then(|u| u.prompt_token_count)
        .unwrap_or(0);
    let total_tokens = usage_meta
        .as_ref()
        .and_then(|u| u.total_token_count)
        .unwrap_or(prompt_tokens);
    if total_tokens < prompt_tokens {
        return Err(bad(
            "total_token_count cannot be less than prompt_token_count",
        ));
    }

    Ok(EmbeddingResponse {
        object: "list".to_owned(),
        model: String::new(),
        data,
        usage: EmbeddingUsage {
            prompt_tokens,
            total_tokens,
        },
    })
}

pub fn response_from_ir(response: &EmbeddingResponse, batch: bool) -> Result<Value, CodecError> {
    if response.data.is_empty() {
        return Err(bad("embedding response data cannot be empty"));
    }
    let mut items: Vec<&Embedding> = response.data.iter().collect();
    items.sort_by_key(|item| item.index);
    let mut vectors = Vec::with_capacity(items.len());
    for (expected, item) in items.into_iter().enumerate() {
        if item.index as usize != expected {
            return Err(bad("embedding response indices must be contiguous"));
        }
        match &item.embedding {
            Vector::Float(values) => vectors.push(validate_values(values.clone())?),
            Vector::Base64(_) => {
                return Err(bad("Gemini embedContent does not support base64 vectors"));
            }
        }
    }

    let usage_metadata = Some(w::EmbedUsage {
        prompt_token_count: Some(response.usage.prompt_tokens),
        total_token_count: (response.usage.total_tokens != response.usage.prompt_tokens)
            .then_some(response.usage.total_tokens),
        prompt_token_details: None,
    });

    if !batch {
        if vectors.len() != 1 {
            return Err(bad(
                "single embedContent endpoint requires exactly one embedding",
            ));
        }
        return Ok(serde_json::to_value(w::EmbedResponse {
            embedding: w::ContentEmbedding {
                values: vectors.into_iter().next().unwrap(),
            },
            usage_metadata,
        })?);
    }

    let embeddings = vectors
        .into_iter()
        .map(|values| w::ContentEmbedding { values })
        .collect();
    Ok(serde_json::to_value(w::BatchEmbedResponse {
        embeddings,
        usage_metadata,
    })?)
}

pub struct EmbedContentCodec;

impl EmbeddingCodec for EmbedContentCodec {
    fn request_to_ir(
        &self,
        wire: Value,
        ctx: &EmbeddingRequestContext<'_>,
    ) -> Result<EmbeddingRequest, CodecError> {
        let model = ctx
            .path_model
            .ok_or_else(|| CodecError("missing Gemini model".into()))?;
        request_to_ir(wire, model, ctx.batch)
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
        ctx: &EmbeddingResponseContext,
    ) -> Result<Value, CodecError> {
        response_from_ir(ir, ctx.batch)
    }
}
