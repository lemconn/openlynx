#[derive(Clone, Copy)]
enum ProtoValue<'a> {
    Varint(u64),
    Fixed64,
    Bytes(&'a [u8]),
    Fixed32,
}

#[derive(Clone, Copy)]
struct ProtoField<'a> {
    number: u32,
    value: ProtoValue<'a>,
}

#[derive(Debug, Default, Clone)]
pub(super) struct ModelUsage {
    pub(super) model_id: Option<u64>,
    pub(super) input_tokens: u64,
    pub(super) total_output_tokens: u64,
    pub(super) cache_creation_tokens: u64,
    pub(super) cache_read_tokens: u64,
    pub(super) reasoning_tokens: u64,
    pub(super) visible_output_tokens: u64,
    pub(super) message_id: Option<String>,
    pub(super) response_id: Option<String>,
    pub(super) provider_assigned_message_id: Option<String>,
}

impl ModelUsage {
    pub(super) fn is_token_bearing(&self) -> bool {
        self.input_tokens > 0
            || self.total_output_tokens > 0
            || self.cache_creation_tokens > 0
            || self.cache_read_tokens > 0
            || self.reasoning_tokens > 0
            || self.visible_output_tokens > 0
    }

    pub(super) fn identity_keys(&self) -> Vec<String> {
        [
            self.response_id
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(|v| format!("response:{v}")),
            self.provider_assigned_message_id
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(|v| format!("provider:{v}")),
            self.message_id
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(|v| format!("message:{v}")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn is_mirror_of(&self, primary: &Self) -> bool {
        self.model_id == primary.model_id
            && self.input_tokens == primary.input_tokens
            && self.total_output_tokens == primary.total_output_tokens
            && self.cache_creation_tokens == primary.cache_creation_tokens
            && self.cache_read_tokens == primary.cache_read_tokens
            && self.reasoning_tokens == primary.reasoning_tokens
            && self.visible_output_tokens == primary.visible_output_tokens
            && self
                .identity_keys()
                .iter()
                .all(|id| primary.identity_keys().contains(id))
    }
}

#[derive(Debug, Default)]
pub(super) struct GeneratorMetadata {
    pub(super) model: Option<String>,
    pub(super) model_id: Option<u64>,
    pub(super) usage: Option<ModelUsage>,
    pub(super) retry_usages: Vec<ModelUsage>,
    pub(super) timestamp_ms: Option<i64>,
    pub(super) step_indices: Vec<i64>,
}

#[derive(Debug, Default)]
pub(super) struct StepMetadata {
    pub(super) model: Option<String>,
    pub(super) model_id: Option<u64>,
    pub(super) usage: Option<ModelUsage>,
    pub(super) retry_usages: Vec<ModelUsage>,
    pub(super) timestamp_ms: Option<i64>,
}

pub(super) fn parse_generator_metadata(blob: &[u8]) -> Result<GeneratorMetadata, &'static str> {
    let root = decode_fields(blob)?;
    let chat_model = field_bytes(&root, 1).ok_or("missing chat model field")?;
    let chat_fields = decode_fields(chat_model)?;
    let usage = field_bytes(&chat_fields, 4)
        .map(parse_model_usage)
        .transpose()?;
    let mut retry_usages = field_bytes_all(&chat_fields, 17)
        .into_iter()
        .map(parse_retry_info)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    drop_primary_mirror(usage.as_ref(), &mut retry_usages);
    let timestamp_ms = field_bytes(&chat_fields, 9)
        .map(parse_generation_info_timestamp)
        .transpose()?
        .flatten();
    let model = [19, 21]
        .into_iter()
        .find_map(|field| field_text(&chat_fields, field));
    let model_id = field_varint(&chat_fields, 3).filter(|&v| v != 0);
    let step_indices = parse_step_indices(&root);
    Ok(GeneratorMetadata {
        model,
        model_id,
        usage,
        retry_usages,
        timestamp_ms,
        step_indices,
    })
}

pub(super) fn parse_step_metadata(blob: &[u8]) -> Result<StepMetadata, &'static str> {
    let fields = decode_fields(blob)?;
    let usage = field_bytes(&fields, 9).map(parse_model_usage).transpose()?;
    let mut retry_usages = field_bytes_all(&fields, 28)
        .into_iter()
        .map(parse_retry_info)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    drop_primary_mirror(usage.as_ref(), &mut retry_usages);
    let (model, model_id) = match field_bytes(&fields, 24) {
        Some(blob) => {
            let info = decode_fields(blob)?;
            (
                field_text(&info, 12).or_else(|| field_text(&info, 8)),
                field_varint(&info, 1).filter(|&v| v != 0),
            )
        }
        None => (None, None),
    };
    let timestamp_ms = field_bytes(&fields, 8)
        .or_else(|| field_bytes(&fields, 1))
        .map(parse_timestamp_message)
        .transpose()?
        .flatten();
    Ok(StepMetadata {
        model,
        model_id,
        usage,
        retry_usages,
        timestamp_ms,
    })
}

pub(super) fn parse_trajectory_timestamp(blob: &[u8]) -> Result<Option<i64>, &'static str> {
    let fields = decode_fields(blob)?;
    field_bytes(&fields, 2)
        .map(parse_timestamp_message)
        .transpose()
        .map(Option::flatten)
}

fn drop_primary_mirror(primary: Option<&ModelUsage>, retries: &mut Vec<ModelUsage>) {
    if let Some(primary) = primary
        && let Some(pos) = retries.iter().position(|retry| retry.is_mirror_of(primary))
    {
        retries.remove(pos);
    }
}

fn parse_step_indices(root: &[ProtoField<'_>]) -> Vec<i64> {
    let mut indices = Vec::new();
    for field in root {
        if field.number != 2 {
            continue;
        }
        match field.value {
            ProtoValue::Varint(v) => {
                if let Ok(idx) = i64::try_from(v) {
                    indices.push(idx);
                }
            }
            ProtoValue::Bytes(mut packed) => {
                while !packed.is_empty() {
                    let Ok(v) = read_varint(&mut packed) else {
                        break;
                    };
                    let Ok(idx) = i64::try_from(v) else {
                        break;
                    };
                    indices.push(idx);
                }
            }
            ProtoValue::Fixed32 | ProtoValue::Fixed64 => {}
        }
    }
    indices
}

fn parse_retry_info(blob: &[u8]) -> Result<Option<ModelUsage>, &'static str> {
    let fields = decode_fields(blob)?;
    field_bytes(&fields, 2).map(parse_model_usage).transpose()
}

fn parse_model_usage(blob: &[u8]) -> Result<ModelUsage, &'static str> {
    let fields = decode_fields(blob)?;
    Ok(ModelUsage {
        model_id: field_varint(&fields, 1).filter(|&v| v != 0),
        input_tokens: field_varint(&fields, 2).unwrap_or(0),
        total_output_tokens: field_varint(&fields, 3).unwrap_or(0),
        cache_creation_tokens: field_varint(&fields, 4).unwrap_or(0),
        cache_read_tokens: field_varint(&fields, 5).unwrap_or(0),
        reasoning_tokens: field_varint(&fields, 9).unwrap_or(0),
        visible_output_tokens: field_varint(&fields, 10).unwrap_or(0),
        message_id: field_text(&fields, 7),
        response_id: field_text(&fields, 11),
        provider_assigned_message_id: field_text(&fields, 12),
    })
}

fn parse_generation_info_timestamp(blob: &[u8]) -> Result<Option<i64>, &'static str> {
    let fields = decode_fields(blob)?;
    let Some(ts_blob) = field_bytes(&fields, 4) else {
        return Ok(None);
    };
    parse_timestamp_message(ts_blob)
}

fn parse_timestamp_message(blob: &[u8]) -> Result<Option<i64>, &'static str> {
    let fields = decode_fields(blob)?;
    let Some(seconds) = field_varint(&fields, 1)
        .and_then(|v| i64::try_from(v).ok())
        .filter(|&s| s > 0)
    else {
        return Ok(None);
    };
    let nanos = field_varint(&fields, 2).unwrap_or(0).min(999_999_999);
    Ok(Some(
        seconds
            .saturating_mul(1_000)
            .saturating_add((nanos / 1_000_000) as i64),
    ))
}

fn decode_fields(mut blob: &[u8]) -> Result<Vec<ProtoField<'_>>, &'static str> {
    let mut fields = Vec::new();
    while !blob.is_empty() {
        let tag = read_varint(&mut blob)?;
        let number = u32::try_from(tag >> 3).map_err(|_| "protobuf field overflow")?;
        if number == 0 {
            return Err("zero field number");
        }
        let value = match tag & 7 {
            0 => ProtoValue::Varint(read_varint(&mut blob)?),
            1 => {
                take_bytes(&mut blob, 8)?;
                ProtoValue::Fixed64
            }
            2 => ProtoValue::Bytes(take_length_delimited(&mut blob)?),
            5 => {
                take_bytes(&mut blob, 4)?;
                ProtoValue::Fixed32
            }
            _ => return Err("unsupported wire type"),
        };
        fields.push(ProtoField { number, value });
    }
    Ok(fields)
}

fn read_varint(blob: &mut &[u8]) -> Result<u64, &'static str> {
    let mut value = 0_u64;
    for shift in (0..10).map(|i| i * 7) {
        let byte = *blob.first().ok_or("truncated varint")?;
        *blob = &blob[1..];
        let payload = u64::from(byte & 0x7f);
        if shift == 63 && payload > 1 {
            return Err("varint overflow");
        }
        value |= payload << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("varint overflow")
}

fn take_bytes<'a>(blob: &mut &'a [u8], len: usize) -> Result<&'a [u8], &'static str> {
    if blob.len() < len {
        return Err("truncated bytes");
    }
    let (head, tail) = blob.split_at(len);
    *blob = tail;
    Ok(head)
}

fn take_length_delimited<'a>(blob: &mut &'a [u8]) -> Result<&'a [u8], &'static str> {
    let len = usize::try_from(read_varint(blob)?).map_err(|_| "length overflow")?;
    take_bytes(blob, len)
}

fn field_varint(fields: &[ProtoField<'_>], number: u32) -> Option<u64> {
    fields.iter().rev().find_map(|f| match f {
        ProtoField {
            number: n,
            value: ProtoValue::Varint(v),
        } if *n == number => Some(*v),
        _ => None,
    })
}

fn field_bytes<'a>(fields: &'a [ProtoField<'a>], number: u32) -> Option<&'a [u8]> {
    fields.iter().find_map(|f| match f {
        ProtoField {
            number: n,
            value: ProtoValue::Bytes(v),
        } if *n == number => Some(*v),
        _ => None,
    })
}

fn field_bytes_all<'a>(fields: &'a [ProtoField<'a>], number: u32) -> Vec<&'a [u8]> {
    fields
        .iter()
        .filter_map(|f| match f {
            ProtoField {
                number: n,
                value: ProtoValue::Bytes(v),
            } if *n == number => Some(*v),
            _ => None,
        })
        .collect()
}

fn field_text(fields: &[ProtoField<'_>], number: u32) -> Option<String> {
    fields
        .iter()
        .rev()
        .find_map(|f| match f {
            ProtoField {
                number: n,
                value: ProtoValue::Bytes(v),
            } if *n == number => Some(*v),
            _ => None,
        })
        .and_then(|v| std::str::from_utf8(v).ok())
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
}
