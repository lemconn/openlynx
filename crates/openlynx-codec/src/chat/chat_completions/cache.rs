//! OpenAI reports cache reads/writes within its inclusive input count.
use super::super::validate::validate_cache_usage;
use super::{CodecError, convert};
use crate::ir::{CacheCreationUsage, Usage};
use openlynx_protocol::openai::chat;

pub(super) fn decode(mut wire: chat::Usage) -> Result<Usage, CodecError> {
    let written = wire
        .prompt_tokens_details
        .as_mut()
        .and_then(|d| d.cache_write_tokens.take());
    let mut usage: Usage = convert(wire)?;
    usage.cache_creation = written.map(|input_tokens| {
        Box::new(CacheCreationUsage {
            input_tokens,
            ephemeral_5m_input_tokens: None,
            ephemeral_1h_input_tokens: None,
        })
    });
    validate_cache_usage(&usage)?;
    usage.cache_creation = usage.cache_creation.filter(|c| c.input_tokens != 0);
    Ok(usage)
}

pub(super) fn encode(usage: &Usage) -> Result<chat::Usage, CodecError> {
    validate_cache_usage(usage)?;
    let mut plain = usage.clone();
    let creation = plain.cache_creation.take();
    let mut wire: chat::Usage = convert(plain)?;
    if let Some(creation) = creation {
        wire.prompt_tokens_details
            .get_or_insert(chat::PromptTokensDetails {
                cached_tokens: None,
                audio_tokens: None,
                cache_write_tokens: None,
            })
            .cache_write_tokens = Some(creation.input_tokens);
    }
    Ok(wire)
}
