//! Translate finalized workload observations into personal request history.
use super::database::Database;
use axum::extract::Request;
use openlynx_control::personal::activity::{LogEntry, LogKind};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub(crate) struct Recorder(pub(super) Arc<Database>);

impl Recorder {
    pub(crate) fn attach(self, request: &mut Request) {
        let db = self.0;
        if crate::gateway::is_mcp_path(request.uri().path()) {
            let callback: openlynx_mcp::observation::RequestObserver =
                Arc::new(move |log| db.record(mcp_entry(log)));
            request.extensions_mut().insert(callback);
        } else {
            let callback: openlynx_model::observation::RequestObserver = Arc::new(move |log| {
                if log.protocol != "unknown" {
                    db.record(model_entry(log));
                }
            });
            request.extensions_mut().insert(callback);
        }
    }

    pub(crate) fn unavailable(&self, path: &str) {
        let mut record = if crate::gateway::is_mcp_path(path) {
            entry(LogKind::Mcp, 0, 503, "error")
        } else {
            let mut record = entry(LogKind::Model, 0, 503, "error");
            record.usage_state = Some("not_attempted".into());
            record
        };
        record.error_code = Some("gateway_unavailable".into());
        record.error_detail = Some("Gateway runtime is not ready".into());
        self.0.record(record);
    }
}

fn entry(kind: LogKind, duration_ms: u64, status: u16, outcome: &str) -> LogEntry {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    LogEntry {
        kind,
        timestamp_ms: since_epoch.as_millis().try_into().unwrap_or(i64::MAX),
        status,
        outcome: outcome.to_owned(),
        duration_ms: duration_ms.try_into().unwrap_or(i64::MAX),
        model: None,
        protocol: None,
        usage_state: None,
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        service: None,
        method: None,
        tool: None,
        upstream_protocol: None,
        upstream_status: None,
        error_code: None,
        error_detail: None,
    }
}

fn model_entry(log: openlynx_model::observation::RequestLog) -> LogEntry {
    let mut row = entry(LogKind::Model, log.duration_ms, log.status, log.outcome);
    row.model = log.model;
    row.protocol = Some(log.protocol.to_owned());
    row.upstream_protocol = log.upstream_protocol.map(str::to_owned);
    row.upstream_status = log.upstream_status;
    row.error_code = log.error_code.map(str::to_owned);
    row.error_detail = log.error_detail;
    let tokens = [
        log.input_tokens,
        log.output_tokens,
        log.total_tokens,
        log.cache_read_tokens,
        log.cache_write_tokens,
    ]
    .map(|value| value.map(i64::try_from).transpose());
    row.usage_state = Some(
        match tokens {
            [
                Ok(input),
                Ok(output),
                Ok(total),
                Ok(cache_read),
                Ok(cache_write),
            ] => {
                row.input_tokens = input;
                row.output_tokens = output;
                row.total_tokens = total;
                row.cache_read_tokens = cache_read;
                row.cache_write_tokens = cache_write;
                log.usage_state
            }
            _ => "invalid",
        }
        .to_owned(),
    );
    row
}

fn mcp_entry(log: openlynx_mcp::observation::RequestLog) -> LogEntry {
    LogEntry {
        service: log.service,
        method: log.method,
        tool: log.tool,
        ..entry(LogKind::Mcp, log.duration_ms, log.status, log.outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use openlynx_control::personal::Store;

    #[tokio::test]
    async fn open_requests_do_not_hold_log_capacity_or_delay_new_requests() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("history.db"), || "first-key".into())
            .await
            .unwrap();
        let db = Database::start(store).unwrap();
        let recorder = Recorder(db.clone());
        let mut in_flight = Vec::new();
        for _ in 0..300 {
            let mut request = Request::new(Body::empty());
            recorder.clone().attach(&mut request);
            in_flight.push(request);
        }
        recorder.unavailable("/mcp/offline");
        let recent = db.logs(None, None, 1).await.unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].entry.kind, LogKind::Mcp);
        assert_eq!(recent[0].entry.status, 503);
        drop(in_flight);
        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn unknown_protocol_requests_are_ignored_while_recognized_errors_are_logged() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("history.db"), || "first-key".into())
            .await
            .unwrap();
        let db = Database::start(store).unwrap();
        let recorder = Recorder(db.clone());
        let mut unknown_req = Request::new(Body::empty());
        recorder.clone().attach(&mut unknown_req);
        let unknown_cb = unknown_req
            .extensions_mut()
            .remove::<openlynx_model::observation::RequestObserver>()
            .unwrap();
        unknown_cb(openlynx_model::observation::RequestLog {
            model: None,
            protocol: "unknown",
            upstream_protocol: None,
            outcome: "error",
            status: 404,
            upstream_status: None,
            error_code: None,
            error_detail: None,
            duration_ms: 0,
            usage_state: "not_attempted",
            input_tokens: None,
            output_tokens: None,
            total_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
        });

        let mut messages_req = Request::new(Body::empty());
        recorder.attach(&mut messages_req);
        let messages_cb = messages_req
            .extensions_mut()
            .remove::<openlynx_model::observation::RequestObserver>()
            .unwrap();
        messages_cb(openlynx_model::observation::RequestLog {
            model: None,
            protocol: "messages",
            upstream_protocol: None,
            outcome: "error",
            status: 401,
            upstream_status: None,
            error_code: Some("authentication_error"),
            error_detail: Some("A valid Bearer API key is required".into()),
            duration_ms: 1,
            usage_state: "not_attempted",
            input_tokens: None,
            output_tokens: None,
            total_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
        });

        let recent = db.logs(Some(LogKind::Model), None, 10).await.unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].entry.protocol.as_deref(), Some("messages"));
        assert_eq!(recent[0].entry.status, 401);
        db.close().await.unwrap();
    }
}
