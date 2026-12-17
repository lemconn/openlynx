use crate::{
    CodecError,
    ir::{CompletionTokensDetails, PromptTokensDetails, Usage},
};
use openlynx_protocol::interactions as w;

fn bad(message: &str) -> CodecError {
    CodecError(message.to_owned())
}

pub fn to_ir(usage: Option<w::Usage>) -> Result<Option<Usage>, CodecError> {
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

pub fn from_ir(u: &Usage) -> Result<w::Usage, CodecError> {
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
