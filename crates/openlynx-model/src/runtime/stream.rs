use super::Failure;
use crate::{ChatEvent, observation::AttemptObservation};
use bytes::Bytes;
use futures::{StreamExt, stream::BoxStream};
use openlynx_codec::chat::{ChatFormat, ChatStreamContext, StreamFromIr, StreamToIr};
use openlynx_protocol::framing::{Decoder, Event};
use std::collections::VecDeque;

pub(super) struct StreamState {
    input: BoxStream<'static, Result<Bytes, reqwest::Error>>,
    pending: Bytes,
    framing: Decoder,
    events: VecDeque<Event>,
    canonical: VecDeque<ChatEvent>,
    native: Option<super::native::Stream>,
    decoder: Box<dyn StreamToIr>,
    encoder: Box<dyn StreamFromIr>,
    upstream_api: &'static str,
    downstream_api: &'static str,
    done: bool,
    eof: bool,
    max_bytes: usize,
    attempt: Option<AttemptObservation>,
}
impl StreamState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        response: reqwest::Response,
        upstream: ChatFormat,
        downstream: ChatFormat,
        upstream_api: &'static str,
        downstream_api: &'static str,
        model: String,
        max_bytes: usize,
        include_usage: bool,
        attempt: Option<AttemptObservation>,
    ) -> Self {
        let decoder = upstream.codec().stream_to_ir(max_bytes);
        let encoder = downstream.codec().stream_from_ir(&ChatStreamContext {
            public_model: &model,
            max_frame_bytes: max_bytes,
            include_usage,
        });
        Self {
            input: response.bytes_stream().boxed(),
            pending: Bytes::new(),
            framing: Decoder::new(max_bytes),
            events: VecDeque::new(),
            canonical: VecDeque::new(),
            native: None,
            decoder,
            encoder,
            upstream_api,
            downstream_api,
            done: false,
            eof: false,
            max_bytes,
            attempt,
        }
    }
    pub(super) fn with_native(mut self, stream: super::native::Stream) -> Self {
        self.native = Some(stream);
        self
    }
    pub(super) async fn next_frame(&mut self) -> Result<Option<String>, Failure> {
        let result = self.next_frame_inner().await;
        if let Err(failure) = &result
            && let Some(attempt) = self.attempt.as_mut()
        {
            attempt.fail_with(
                "protocol_error",
                failure.detail.as_deref().unwrap_or(failure.message),
            );
        }
        result
    }

    async fn next_frame_inner(&mut self) -> Result<Option<String>, Failure> {
        loop {
            if let Some(event) = self.canonical.pop_front() {
                if let Some(attempt) = self.attempt.as_mut()
                    && let ChatEvent::Chunk(chunk) = &event
                    && let Some(usage) = chunk.usage.as_ref()
                {
                    attempt.observe(usage).map_err(|err| {
                        Failure::upstream().with_detail(format!("Invalid upstream usage: {err}"))
                    })?;
                }
                self.done = event.is_done();
                if self.done
                    && let Some(mut attempt) = self.attempt.take()
                {
                    attempt.complete();
                }
                let output = self.encoder.push(&event).map_err(|err| {
                    tracing::warn!(
                        target: "openlynx::request",
                        upstream_api = self.upstream_api,
                        downstream_api = self.downstream_api,
                        error = %err,
                        "Failed to encode downstream stream event"
                    );
                    Failure::upstream().with_detail(format!(
                        "Downstream {} stream encode failed: {err}",
                        self.downstream_api
                    ))
                })?;
                if output.len() > self.max_bytes {
                    return Err(Failure::upstream()
                        .with_detail("Downstream stream frame exceeds max_frame_bytes"));
                }
                if !output.is_empty() {
                    return Ok(Some(output));
                }
                continue;
            }
            if self.done {
                return Ok(None);
            }
            if let Some(event) = self.events.pop_front() {
                if let Some(native) = &mut self.native {
                    let frame = native.push(event)?;
                    if frame.output.len() > self.max_bytes {
                        return Err(Failure::upstream());
                    }
                    if let Some(attempt) = self.attempt.as_mut()
                        && let Some(usage) = &frame.usage
                    {
                        attempt.observe(usage).map_err(|err| {
                            Failure::upstream()
                                .with_detail(format!("Invalid upstream usage: {err}"))
                        })?;
                    }
                    self.done = frame.done;
                    if self.done
                        && let Some(mut attempt) = self.attempt.take()
                    {
                        attempt.complete();
                    }
                    if !frame.output.is_empty() {
                        return Ok(Some(frame.output));
                    }
                    continue;
                }
                self.canonical
                    .extend(self.decoder.push(&event).map_err(|err| {
                        tracing::warn!(
                            target: "openlynx::request",
                            upstream_api = self.upstream_api,
                            downstream_api = self.downstream_api,
                            error = %err,
                            "Failed to decode upstream stream event"
                        );
                        Failure::upstream().with_detail(format!(
                            "Upstream {} stream decode failed: {err}",
                            self.upstream_api
                        ))
                    })?);
                continue;
            }
            if self.eof {
                if let Some(native) = &self.native {
                    native.finish()?;
                    self.done = true;
                    if let Some(mut attempt) = self.attempt.take() {
                        attempt.complete();
                    }
                    return Ok(None);
                }
                self.canonical.extend(self.decoder.finish().map_err(|err| {
                    tracing::warn!(
                        target: "openlynx::request",
                        upstream_api = self.upstream_api,
                        downstream_api = self.downstream_api,
                        error = %err,
                        "Failed to finalize upstream stream"
                    );
                    Failure::upstream().with_detail(format!(
                        "Upstream {} stream ended abnormally: {err}",
                        self.upstream_api
                    ))
                })?);
                if self.canonical.is_empty() {
                    return Err(Failure::upstream()
                        .with_detail("Upstream stream ended without a terminal event"));
                }
                continue;
            }
            if !self.pending.is_empty() {
                let bytes = self.pending.split_to(self.pending.len().min(8192));
                self.events.extend(self.framing.push(&bytes).map_err(|err| {
                    tracing::warn!(
                        target: "openlynx::request",
                        upstream_api = self.upstream_api,
                        downstream_api = self.downstream_api,
                        error = %err,
                        "Failed to frame upstream SSE bytes"
                    );
                    Failure::upstream().with_detail(format!("Upstream SSE framing failed: {err}"))
                })?);
                continue;
            }
            match self.input.next().await {
                Some(Ok(bytes)) => self.pending = bytes,
                Some(Err(_)) => {
                    if let Some(attempt) = self.attempt.as_mut() {
                        attempt.fail_with("transport_error", "Upstream stream transport error");
                    }
                    return Err(Failure::upstream().with_detail("Upstream stream transport error"));
                }
                None => {
                    self.eof = true;
                    self.events.extend(self.framing.finish().map_err(|err| {
                        tracing::warn!(
                            target: "openlynx::request",
                            upstream_api = self.upstream_api,
                            downstream_api = self.downstream_api,
                            error = %err,
                            "Failed to finalize upstream SSE framing"
                        );
                        Failure::upstream()
                            .with_detail(format!("Upstream SSE framing incomplete: {err}"))
                    })?);
                }
            }
        }
    }
}
