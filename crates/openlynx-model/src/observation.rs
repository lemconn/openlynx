//! Model request and attempt records. Accounting stays separate from log delivery.
use crate::{CodecError, EmbeddingUsage, Usage, body::Outcome};
use std::sync::{Arc, Mutex};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Receives the final request record when execution and downstream delivery finish.
/// Attach this callback to the HTTP request extensions. It runs inline and should return promptly.
pub type RequestObserver = Arc<dyn Fn(RequestLog) + Send + Sync>;

/// Metadata for one logical request, including all of its upstream attempts.
#[derive(Debug)]
pub struct RequestLog {
    /// Public alias resolved from the gateway configuration.
    pub model: Option<String>,
    pub protocol: &'static str,
    pub upstream_protocol: Option<&'static str>,
    pub outcome: &'static str,
    /// HTTP response status, or zero when the request ended before headers were produced.
    pub status: u16,
    pub upstream_status: Option<u16>,
    pub error_code: Option<&'static str>,
    pub error_detail: Option<String>,
    pub duration_ms: u64,
    /// Partial usage contains only the valid measurements received before completion.
    pub usage_state: &'static str,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
}

const MAX_ERROR_DETAIL_BYTES: usize = 512;

pub(crate) fn sanitize_error_detail(raw: &str) -> Option<String> {
    let mut normalized = String::with_capacity(raw.len().min(MAX_ERROR_DETAIL_BYTES));
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !normalized.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if normalized.len() + 1 > MAX_ERROR_DETAIL_BYTES {
                break;
            }
            normalized.push(' ');
            pending_space = false;
        }
        if normalized.len() + ch.len_utf8() > MAX_ERROR_DETAIL_BYTES {
            let max_prefix = MAX_ERROR_DETAIL_BYTES.saturating_sub('…'.len_utf8());
            while normalized.len() > max_prefix {
                normalized.pop();
            }
            normalized.push('…');
            return Some(normalized);
        }
        normalized.push(ch);
    }
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Complete => "complete",
        Outcome::Cancelled => "cancelled",
        Outcome::Timeout => "timeout",
        Outcome::Error => "error",
    }
}

fn interrupted(cancellation: &CancellationToken, deadline: Instant) -> &'static str {
    if cancellation.is_cancelled() {
        "cancelled"
    } else if Instant::now() >= deadline {
        "timeout"
    } else {
        "cancelled"
    }
}

#[derive(Default)]
struct Totals {
    input: u128,
    output: u128,
    total: u128,
    cache_read: u128,
    cache_write: u128,
    token_window: u128,
    known: u32,
    complete: u32,
    invalid: bool,
    upstream_protocol: Option<&'static str>,
    upstream_status: Option<u16>,
    stream_error_code: Option<&'static str>,
    stream_error_detail: Option<String>,
}

impl Totals {
    fn reported(&self, attempts: u32) -> (&'static str, Option<Tokens>) {
        if attempts == 0 {
            return ("not_attempted", None);
        }
        if self.invalid {
            return ("invalid", None);
        }
        if self.known == 0 {
            return ("missing", None);
        }
        let (Ok(input), Ok(output), Ok(total), Ok(cache_read), Ok(cache_write)) = (
            self.input.try_into(),
            self.output.try_into(),
            self.total.try_into(),
            self.cache_read.try_into(),
            self.cache_write.try_into(),
        ) else {
            return ("invalid", None);
        };
        let state = if self.complete == attempts {
            "complete"
        } else {
            "partial"
        };
        (
            state,
            Some(Tokens {
                input,
                output,
                total,
                cache_read,
                cache_write,
            }),
        )
    }
}

pub(crate) struct RequestObservation {
    pub id: String,
    pub model: String,
    pub backend: String,
    protocol: &'static str,
    pub workload: &'static str,
    pub streaming: bool,
    pub attempts: u32,
    pub status: u16,
    pub error_code: &'static str,
    pub error_detail: Option<String>,
    pub delivery: Option<Outcome>,
    started: Instant,
    cancellation: CancellationToken,
    deadline: Instant,
    totals: Arc<Mutex<Totals>>,
    observer: Option<RequestObserver>,
}

impl RequestObservation {
    pub fn new(
        started: Instant,
        deadline: Instant,
        cancellation: CancellationToken,
        protocol: &'static str,
        observer: Option<RequestObserver>,
    ) -> Self {
        Self {
            id: format!("{:032x}", rand::random::<u128>()),
            model: String::new(),
            backend: String::new(),
            protocol,
            workload: "unknown",
            streaming: false,
            attempts: 0,
            status: 0,
            error_code: "",
            error_detail: None,
            delivery: None,
            started,
            cancellation,
            deadline,
            totals: Arc::default(),
            observer,
        }
    }

    pub fn set_deadline(&mut self, deadline: Instant) {
        self.deadline = deadline;
    }

    pub fn set_error_detail(&mut self, detail: impl AsRef<str>) {
        self.error_detail = sanitize_error_detail(detail.as_ref());
    }

    pub fn attempt(
        &mut self,
        backend: &str,
        provider: &str,
        protocol: &'static str,
    ) -> AttemptObservation {
        self.attempts += 1;
        self.backend = backend.to_owned();
        self.totals.lock().unwrap().upstream_protocol = Some(protocol);
        AttemptObservation {
            request_id: self.id.clone(),
            model: self.model.clone(),
            backend: backend.to_owned(),
            provider: provider.to_owned(),
            protocol,
            number: self.attempts,
            started: Instant::now(),
            cancellation: self.cancellation.clone(),
            deadline: self.deadline,
            totals: self.totals.clone(),
            actual_usage: None,
            usage: None,
            invalid_usage: false,
            status: 0,
            finished: false,
        }
    }
}

impl Drop for RequestObservation {
    fn drop(&mut self) {
        let delivery = self.delivery.map_or("none", outcome_name);
        let outcome = match self.delivery {
            Some(Outcome::Complete) => match self.error_code {
                "" => "complete",
                "request_timeout" => "timeout",
                "request_cancelled" => "cancelled",
                _ => "error",
            },
            Some(outcome) => outcome_name(outcome),
            None => interrupted(&self.cancellation, self.deadline),
        };
        let mut totals = self.totals.lock().unwrap();
        let (usage_state, tokens) = totals.reported(self.attempts);
        let upstream_protocol = totals.upstream_protocol;
        let upstream_status = totals.upstream_status;
        let error_code = if !self.error_code.is_empty() {
            Some(self.error_code)
        } else {
            totals.stream_error_code
        };
        let error_detail = self
            .error_detail
            .take()
            .or_else(|| totals.stream_error_detail.take());
        let duration_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(target: "openlynx::request",
            request_id = %self.id, model = %self.model, backend = %self.backend,
            protocol = self.protocol, workload = self.workload, streaming = self.streaming,
            attempts = self.attempts, status = self.status, outcome, delivery_outcome = delivery,
            error_code = self.error_code, duration_ms,
            input_tokens = totals.input, output_tokens = totals.output, total_tokens = totals.total,
            usage_state,
            token_window_charged_tokens = totals.token_window, "LLM request finished");
        drop(totals);
        if let Some(observer) = &self.observer {
            observer(RequestLog {
                model: (!self.model.is_empty()).then(|| std::mem::take(&mut self.model)),
                protocol: self.protocol,
                upstream_protocol,
                outcome,
                status: self.status,
                upstream_status,
                error_code,
                error_detail,
                duration_ms,
                usage_state,
                input_tokens: tokens.map(|tokens| tokens.input),
                output_tokens: tokens.map(|tokens| tokens.output),
                total_tokens: tokens.map(|tokens| tokens.total),
                cache_read_tokens: tokens.map(|tokens| tokens.cache_read),
                cache_write_tokens: tokens.map(|tokens| tokens.cache_write),
            });
        }
    }
}

#[derive(Clone, Copy)]
struct Tokens {
    input: u64,
    output: u64,
    total: u64,
    cache_read: u64,
    cache_write: u64,
}

pub(crate) struct AttemptObservation {
    pub actual_usage: Option<openlynx_limit::token::Receipt>,
    request_id: String,
    model: String,
    backend: String,
    provider: String,
    protocol: &'static str,
    number: u32,
    started: Instant,
    cancellation: CancellationToken,
    deadline: Instant,
    totals: Arc<Mutex<Totals>>,
    usage: Option<Tokens>,
    invalid_usage: bool,
    pub status: u16,
    finished: bool,
}

impl AttemptObservation {
    pub fn observe(&mut self, usage: &Usage) -> Result<(), CodecError> {
        let cache_read = usage
            .prompt_tokens_details
            .as_ref()
            .and_then(|details| details.cached_tokens)
            .unwrap_or(0);
        let cache_write = usage
            .cache_creation
            .as_ref()
            .map_or(0, |creation| creation.input_tokens);
        let valid = usage.prompt_tokens.checked_add(usage.completion_tokens)
            == Some(usage.total_tokens)
            && cache_read
                .checked_add(cache_write)
                .is_some_and(|cached| cached <= usage.prompt_tokens);
        self.observe_tokens(
            Tokens {
                input: usage.prompt_tokens,
                output: usage.completion_tokens,
                total: usage.total_tokens,
                cache_read,
                cache_write,
            },
            valid,
        );
        if self.invalid_usage {
            return Err(CodecError("invalid token usage".into()));
        }
        Ok(())
    }

    pub fn observe_embedding(&mut self, usage: &EmbeddingUsage) -> Result<(), CodecError> {
        self.observe_tokens(
            Tokens {
                input: usage.prompt_tokens,
                output: 0,
                total: usage.total_tokens,
                cache_read: 0,
                cache_write: 0,
            },
            usage.prompt_tokens == usage.total_tokens,
        );
        if self.invalid_usage {
            return Err(CodecError("invalid token usage".into()));
        }
        Ok(())
    }

    fn observe_tokens(&mut self, tokens: Tokens, valid: bool) {
        if !valid
            || self
                .usage
                .is_some_and(|previous| tokens.total < previous.total)
        {
            self.invalid_usage = true;
        } else {
            self.usage = Some(tokens);
        }
    }

    /// Protocol completion precedes downstream encoding/delivery and cannot be undone by it.
    pub fn complete(&mut self) {
        self.finish("complete");
    }

    pub fn fail(&mut self, outcome: &'static str) {
        self.finish(outcome);
    }

    pub fn fail_with(&mut self, outcome: &'static str, detail: impl AsRef<str>) {
        if !self.finished {
            let mut totals = self.totals.lock().unwrap();
            if totals.stream_error_code.is_none() {
                totals.stream_error_code = Some(outcome);
            }
            if totals.stream_error_detail.is_none() {
                totals.stream_error_detail = sanitize_error_detail(detail.as_ref());
            }
        }
        self.finish(outcome);
    }

    fn finish(&mut self, outcome: &'static str) {
        if self.finished {
            return;
        }
        self.finished = true;
        let actual_charged = self.actual_usage.take().map(|mut receipt| {
            if let Some(usage) = self.usage {
                let _ = receipt.observe(usage.total);
            }
            receipt.settle()
        });
        let window_charged = actual_charged;
        let token_window_outcome = if self.usage.is_some() {
            "actual"
        } else {
            "missing"
        };
        let usage_state = if self.invalid_usage {
            "invalid"
        } else if self.usage.is_none() {
            "missing"
        } else if outcome == "complete" {
            "complete"
        } else {
            "partial"
        };
        {
            let mut totals = self.totals.lock().unwrap();
            if self.status != 0 {
                totals.upstream_status = Some(self.status);
            }
            if let Some(usage) = self.usage {
                totals.input += u128::from(usage.input);
                totals.output += u128::from(usage.output);
                totals.total += u128::from(usage.total);
                totals.cache_read += u128::from(usage.cache_read);
                totals.cache_write += u128::from(usage.cache_write);
                totals.known += 1;
            }
            totals.complete += u32::from(usage_state == "complete");
            totals.invalid |= self.invalid_usage;
            totals.token_window += u128::from(window_charged.unwrap_or(0));
        }
        tracing::info!(target: "openlynx::attempt",
            request_id = %self.request_id, attempt = self.number, model = %self.model,
            backend = %self.backend, provider = %self.provider, protocol = self.protocol,
            upstream_status = self.status, outcome,
            duration_ms = self.started.elapsed().as_millis() as u64, usage_state,
            input_tokens = self.usage.map(|u| u.input), output_tokens = self.usage.map(|u| u.output),
            total_tokens = self.usage.map(|u| u.total), token_window_charged_tokens = window_charged,
            token_window_outcome, "LLM upstream attempt finished");
    }
}

impl Drop for AttemptObservation {
    fn drop(&mut self) {
        self.finish(interrupted(&self.cancellation, self.deadline));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlynx_codec::ir::{CacheCreationUsage, PromptTokensDetails};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn observation_records_cache_read_and_write_tokens() {
        let (tx, rx) = mpsc::channel();
        let observer: RequestObserver = Arc::new(move |log| {
            let _ = tx.send(log);
        });
        let now = Instant::now();
        let mut request = RequestObservation::new(
            now,
            now + Duration::from_secs(10),
            CancellationToken::new(),
            "messages",
            Some(observer),
        );
        request.model = "claude-sonnet".to_owned();
        let mut attempt = request.attempt("b0", "anthropic", "messages");
        attempt
            .observe(&Usage {
                prompt_tokens: 100,
                completion_tokens: 20,
                total_tokens: 120,
                cache_creation: Some(Box::new(CacheCreationUsage {
                    input_tokens: 30,
                    ephemeral_5m_input_tokens: Some(30),
                    ephemeral_1h_input_tokens: Some(0),
                })),
                prompt_tokens_details: Some(PromptTokensDetails {
                    cached_tokens: Some(50),
                    audio_tokens: None,
                }),
                completion_tokens_details: None,
            })
            .unwrap();
        attempt.complete();
        drop(attempt);
        request.delivery = Some(Outcome::Complete);
        drop(request);

        let log = rx.recv().unwrap();
        assert_eq!(log.input_tokens, Some(100));
        assert_eq!(log.output_tokens, Some(20));
        assert_eq!(log.total_tokens, Some(120));
        assert_eq!(log.cache_read_tokens, Some(50));
        assert_eq!(log.cache_write_tokens, Some(30));
    }
}
