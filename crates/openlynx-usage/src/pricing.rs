use openlynx_provider::{ModelCost, PROVIDERS};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

struct PricingIndex {
    exact: HashMap<String, ModelCost>,
    bare: HashMap<String, ModelCost>,
}

static PRICING_INDEX: OnceLock<PricingIndex> = OnceLock::new();

fn index() -> &'static PricingIndex {
    PRICING_INDEX.get_or_init(|| {
        let mut exact = HashMap::new();
        let mut bare = HashMap::new();
        for provider in PROVIDERS {
            let pid = provider.id.to_ascii_lowercase();
            for model in provider.models {
                let Some(cost) = model.cost else {
                    continue;
                };
                let mid = model.id.to_ascii_lowercase();
                exact.entry(format!("{pid}/{mid}")).or_insert(cost);
                // Prefer featured providers' bare model prices before extended aggregators.
                bare.entry(mid).or_insert(cost);
            }
        }
        PricingIndex { exact, bare }
    })
}

pub fn calculate_cost(
    rate: ModelCost,
    uncached_input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
) -> f64 {
    let read_rate = rate.cache_read.unwrap_or(rate.input);
    let write_rate = rate.cache_write.unwrap_or(rate.input);
    (uncached_input as f64 * rate.input
        + cache_read as f64 * read_rate
        + cache_write as f64 * write_rate
        + output as f64 * rate.output)
        / 1_000_000.0
}

pub fn lookup_rate(
    model: &str,
    provider_hint: Option<&str>,
    aliases: Option<&BTreeMap<String, String>>,
) -> Option<ModelCost> {
    let idx = index();
    let mut candidates = Vec::with_capacity(8);

    if let Some(target) = aliases.and_then(|map| map.get(model)) {
        push_model_variants(&mut candidates, target);
    }
    if let Some(provider) = provider_hint.filter(|p| !p.trim().is_empty()) {
        let p = provider.trim().to_ascii_lowercase();
        let m = model.trim().to_ascii_lowercase();
        if !m.is_empty() {
            candidates.push(format!("{p}/{m}"));
        }
    }
    push_model_variants(&mut candidates, model);

    for candidate in candidates {
        if let Some(&cost) = idx.exact.get(&candidate) {
            return Some(cost);
        }
        if let Some(&cost) = idx.bare.get(&candidate) {
            return Some(cost);
        }
    }
    None
}

pub fn price_tokens(
    model: &str,
    provider_hint: Option<&str>,
    aliases: Option<&BTreeMap<String, String>>,
    uncached_input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    stored_cost: Option<f64>,
) -> (f64, bool) {
    if let Some(rate) = lookup_rate(model, provider_hint, aliases) {
        return (
            calculate_cost(rate, uncached_input, cache_read, cache_write, output),
            true,
        );
    }
    if let Some(cost) = stored_cost.filter(|c| c.is_finite() && *c > 0.0) {
        return (cost, true);
    }
    let total = uncached_input
        .saturating_add(cache_read)
        .saturating_add(cache_write)
        .saturating_add(output);
    (0.0, total == 0)
}

fn push_model_variants(out: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return;
    }
    let without_models = trimmed.strip_prefix("models/").unwrap_or(&trimmed);
    out.push(without_models.to_string());

    let bare = without_models
        .rsplit_once('/')
        .map_or(without_models, |(_, right)| right);
    if bare != without_models {
        out.push(bare.to_string());
    }

    if matches!(
        bare,
        "gemini-4-hydrogen-tiered-high" | "gemini-4-hydrogen-tiered-xhigh"
    ) {
        out.push("gemini-4-hydrogen".to_string());
    }

    let stripped_effort = strip_effort_suffix(bare);
    if stripped_effort != bare {
        out.push(stripped_effort.to_string());
    }

    for base in [bare, stripped_effort] {
        if let Some(no_date) = strip_date_suffix(base) {
            out.push(no_date.to_string());
            if let Some(claude) = normalize_claude_version(no_date) {
                out.push(claude);
            }
        }
        if let Some(claude) = normalize_claude_version(base) {
            out.push(claude);
        }
    }
}

fn strip_effort_suffix(model: &str) -> &str {
    for suffix in [
        "-thinking",
        "-high",
        "-medium",
        "-low",
        "-extra-low",
        ":thinking",
    ] {
        if let Some(stripped) = model.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            return stripped;
        }
    }
    model
}

fn strip_date_suffix(model: &str) -> Option<&str> {
    if let Some((prefix, tail)) = model.rsplit_once('-')
        && tail.len() == 8
        && tail.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(prefix);
    }
    if model.len() > 11 {
        let split_at = model.len() - 11;
        let (prefix, tail) = model.split_at(split_at);
        let bytes = tail.as_bytes();
        if bytes[0] == b'-'
            && bytes[5] == b'-'
            && bytes[8] == b'-'
            && bytes[1..5].iter().all(u8::is_ascii_digit)
            && bytes[6..8].iter().all(u8::is_ascii_digit)
            && bytes[9..11].iter().all(u8::is_ascii_digit)
        {
            return Some(prefix);
        }
    }
    None
}

fn normalize_claude_version(model: &str) -> Option<String> {
    match model {
        "claude-sonnet-4" => return Some("claude-sonnet-4-0".to_string()),
        "claude-opus-4" => return Some("claude-opus-4-0".to_string()),
        _ => {}
    }
    for family in ["claude-haiku-", "claude-opus-", "claude-sonnet-"] {
        if let Some(rest) = model.strip_prefix(family)
            && let Some((major, minor_and_suffix)) = rest.split_once('.')
            && major.chars().all(|c| c.is_ascii_digit())
            && minor_and_suffix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            return Some(format!("{family}{major}-{minor_and_suffix}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_bundled_and_normalized_model_rates() {
        assert!(lookup_rate("gpt-5.4-mini", Some("openai"), None).is_some());
        assert!(lookup_rate("claude-haiku-4.5", None, None).is_some());
        assert!(lookup_rate("deepseek-flash", Some("deepseek"), None).is_some());
        assert!(lookup_rate("gemini-4-hydrogen-tiered-high", Some("google"), None).is_some());
        assert!(lookup_rate("claude-opus-5-5-medium", Some("anthropic"), None).is_some());
        let mut aliases = BTreeMap::new();
        aliases.insert("team/chat".to_string(), "openai/gpt-5.4-mini".to_string());
        assert!(lookup_rate("team/chat", None, Some(&aliases)).is_some());
    }
}
