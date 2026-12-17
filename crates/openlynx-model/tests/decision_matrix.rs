//! Local HTTP matrix for decision protocols (3x3 ingress/upstream + native passthrough + auth).
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
    routing::post,
};
use openlynx_authn::{KeyAuth, KeyCredential};
use openlynx_limit::ConcurrencyLimit;
use openlynx_model::{
    config::Config,
    observation::{RequestLog, RequestObserver},
    runtime::{Options, Runtime},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

const FORMATS: [&str; 3] = ["systemone", "decisions", "gemini-decisions"];

fn ingress_path(format: &str) -> &'static str {
    match format {
        "systemone" => "/v1/systemone",
        "decisions" => "/v1/decisions",
        _ => "/v1beta/decisions",
    }
}

fn request_body(format: &str, model: &str) -> Value {
    match format {
        "systemone" => json!({
            "model": model,
            "state": "Classify this event.",
            "questions": {
                "urgent": {"type": "noul", "instructions": "Is it urgent?"}
            }
        }),
        "decisions" => json!({
            "model": model,
            "input": "Classify this event.",
            "questions": [
                {"type": "predicate", "name": "urgent", "instructions": "Is it urgent?"}
            ]
        }),
        _ => json!({
            "model": model,
            "input": "Classify this event.",
            "questions": {
                "urgent": {"type": "noul", "instructions": "Is it urgent?"}
            }
        }),
    }
}

fn response_body(format: &str, mode: &str) -> Value {
    match (format, mode) {
        ("systemone", "box") => json!({
            "model": "internal",
            "answers": {
                "btn": {"type": "box", "box": {"top": 10.0, "bottom": 100.0, "left": 20.0, "right": 120.0}}
            },
            "usage": {"input_tokens": 5, "output_tokens": 0}
        }),
        ("systemone", _) => json!({
            "model": "internal",
            "answers": {
                "urgent": {"type": "noul", "noul": 0.9}
            },
            "usage": {"input_tokens": 5, "output_tokens": 0}
        }),
        ("decisions", "refusal") => json!({
            "object": "decision",
            "model": "internal",
            "answers": [{"type": "refusal", "name": "urgent"}],
            "usage": {"input_tokens": 5, "output_tokens": 0, "total_tokens": 5}
        }),
        ("decisions", _) => json!({
            "object": "decision",
            "model": "internal",
            "answers": [{
                "type": "predicate",
                "name": "urgent",
                "probability": 0.9
            }],
            "usage": {"input_tokens": 5, "output_tokens": 0, "total_tokens": 5}
        }),
        (_, "blocked") => json!({
            "prompt_feedback": {"block_reason": "SAFETY"},
            "usage": {"total_input_tokens": 5, "total_output_tokens": 0, "total_tokens": 5}
        }),
        _ => json!({
            "answers": {
                "urgent": {"type": "noul", "noul": 0.9, "confidence": 0.9}
            },
            "usage": {"total_input_tokens": 5, "total_output_tokens": 0, "total_tokens": 5}
        }),
    }
}

struct Fixture {
    base: String,
    calls: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn upstream(format: &'static str, mode: &'static str) -> Fixture {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    let app = Router::new().fallback(post(move |request: Request<Body>| {
        let observed = observed.clone();
        async move {
            let path = request.uri().to_string();
            let headers: BTreeMap<String, String> = request
                .headers()
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_owned()))
                .collect();
            let body: Value =
                serde_json::from_slice(&to_bytes(request.into_body(), 1024 * 1024).await.unwrap())
                    .unwrap();
            observed
                .lock()
                .unwrap()
                .push(json!({"path": path, "headers": headers, "body": body}));
            (StatusCode::OK, axum::Json(response_body(format, mode)))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Fixture { base, calls, task }
}

fn decision_runtime(format: &'static str, base: &str) -> Runtime {
    let prefix = if format == "gemini-decisions" {
        "v1beta"
    } else {
        "v1"
    };
    let upstream_model = if format == "gemini-decisions" {
        "models/internal-decision"
    } else {
        "internal-decision"
    };
    let config: Config = serde_json::from_value(json!({
        "providers": {
            "p": {
                "api": format,
                "native_chat": true,
                "base_url": format!("{base}/{prefix}"),
                "api_key": "upstream-secret"
            },
            "p_chat": {
                "api": "chat-completions",
                "base_url": format!("{base}/v1"),
                "api_key": "upstream-secret"
            }
        },
        "models": {
            "public-decision": {
                "provider": "p",
                "upstream_model": upstream_model,
                "workload": "decision",
                "subjects": ["alice"]
            },
            "public-chat": {
                "provider": "p_chat",
                "upstream_model": "internal-chat",
                "workload": "chat",
                "subjects": ["alice"]
            }
        }
    }))
    .unwrap();
    Runtime::new(
        config,
        Arc::new(
            KeyAuth::new(vec![KeyCredential {
                id: "alice".into(),
                secret: "client-secret".into(),
                enabled: true,
                expires_at: None,
            }])
            .unwrap(),
        ),
        ConcurrencyLimit::new(4).unwrap(),
        Options::default(),
    )
    .unwrap()
}

fn build_ingress_request(format: &str, body: Value) -> Request<Body> {
    let mut builder =
        Request::post(ingress_path(format)).header("content-type", "application/json");
    if format == "gemini-decisions" {
        builder = builder.header("x-goog-api-key", "client-secret");
    } else {
        builder = builder.header("authorization", "Bearer client-secret");
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn matrix_3x3_conversions_and_usage_observation() {
    for upstream_format in FORMATS {
        let fixture = upstream(upstream_format, "normal").await;
        let runtime = decision_runtime(upstream_format, &fixture.base);
        for ingress_format in FORMATS {
            let logs: Arc<Mutex<Vec<RequestLog>>> = Arc::default();
            let observer: RequestObserver = {
                let logs = logs.clone();
                Arc::new(move |entry| logs.lock().unwrap().push(entry))
            };
            let body = request_body(ingress_format, "public-decision");
            let mut req = build_ingress_request(ingress_format, body);
            req.extensions_mut().insert(observer);
            let response = runtime.handle(req, CancellationToken::new()).await;
            assert_eq!(
                response.status(),
                200,
                "ingress={ingress_format} upstream={upstream_format}"
            );
            let parsed: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap())
                    .unwrap();
            match ingress_format {
                "systemone" => {
                    assert_eq!(parsed["model"], "public-decision");
                    assert!(parsed["answers"]["urgent"]["noul"].as_f64().unwrap() > 0.8);
                }
                "decisions" => {
                    assert_eq!(parsed["model"], "public-decision");
                    assert!(parsed["answers"][0]["probability"].as_f64().unwrap() > 0.8);
                }
                _ => {
                    assert!(parsed["answers"]["urgent"]["noul"].as_f64().unwrap() > 0.8);
                }
            }

            let recorded = fixture.calls.lock().unwrap().pop().unwrap();
            assert_eq!(recorded["path"], ingress_path(upstream_format));
            assert_eq!(recorded["body"]["model"], "internal-decision");
            if upstream_format == "gemini-decisions" {
                assert_eq!(recorded["headers"]["x-goog-api-key"], "upstream-secret");
                assert!(recorded["headers"].get("authorization").is_none());
            } else {
                assert_eq!(
                    recorded["headers"]["authorization"],
                    "Bearer upstream-secret"
                );
                assert!(recorded["headers"].get("x-goog-api-key").is_none());
            }

            let events = logs.lock().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].input_tokens, Some(5));
            assert_eq!(events[0].output_tokens, Some(0));
            assert_eq!(events[0].total_tokens, Some(5));
        }
    }
}

#[tokio::test]
async fn same_protocol_native_passthrough_preserves_vendor_specific_fields() {
    // 1. SystemOne preserves `box` question & answer verbatim
    let sys_fixture = upstream("systemone", "box").await;
    let sys_runtime = decision_runtime("systemone", &sys_fixture.base);
    let sys_resp = sys_runtime
        .handle(
            build_ingress_request(
                "systemone",
                json!({
                    "model": "public-decision",
                    "state": "Locate button",
                    "questions": {"btn": {"type": "box", "instructions": "Find box"}}
                }),
            ),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(sys_resp.status(), 200);
    let sys_json: Value =
        serde_json::from_slice(&to_bytes(sys_resp.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(sys_json["model"], "public-decision");
    assert_eq!(
        sys_json["answers"]["btn"]["box"],
        json!({"top": 10.0, "bottom": 100.0, "left": 20.0, "right": 120.0})
    );

    // 2. OpenAI Decisions preserves `refusal` answers, `safety_identifier`, and `prompt_cache_key`
    let oai_fixture = upstream("decisions", "refusal").await;
    let oai_runtime = decision_runtime("decisions", &oai_fixture.base);
    let oai_resp = oai_runtime
        .handle(
            build_ingress_request(
                "decisions",
                json!({
                    "model": "public-decision",
                    "input": "Check",
                    "questions": [{"type": "predicate", "name": "urgent", "instructions": "Urgent?"}],
                    "safety_identifier": "user-1",
                    "prompt_cache_key": "cache-1"
                }),
            ),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(oai_resp.status(), 200);
    let oai_json: Value =
        serde_json::from_slice(&to_bytes(oai_resp.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(oai_json["answers"][0]["type"], "refusal");
    let oai_sent = oai_fixture.calls.lock().unwrap().pop().unwrap();
    assert_eq!(oai_sent["body"]["safety_identifier"], "user-1");
    assert_eq!(oai_sent["body"]["prompt_cache_key"], "cache-1");

    // 3. Gemini Decisions preserves `prompt_feedback` and strips `models/` prefix
    let gem_fixture = upstream("gemini-decisions", "blocked").await;
    let gem_runtime = decision_runtime("gemini-decisions", &gem_fixture.base);
    let gem_resp = gem_runtime
        .handle(
            build_ingress_request(
                "gemini-decisions",
                request_body("gemini-decisions", "public-decision"),
            ),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(gem_resp.status(), 200);
    let gem_json: Value =
        serde_json::from_slice(&to_bytes(gem_resp.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(gem_json["prompt_feedback"]["block_reason"], "SAFETY");
    let gem_sent = gem_fixture.calls.lock().unwrap().pop().unwrap();
    assert_eq!(gem_sent["body"]["model"], "internal-decision");
}

#[tokio::test]
async fn auth_query_key_rejection_google_error_envelope_and_cross_workload_rejection() {
    let fixture = upstream("gemini-decisions", "normal").await;
    let runtime = decision_runtime("gemini-decisions", &fixture.base);

    // ?key= query parameter on /v1beta/decisions is rejected with 401 Google error envelope
    let query_auth = Request::post("/v1beta/decisions?key=client-secret")
        .header("content-type", "application/json")
        .body(Body::from(
            request_body("gemini-decisions", "public-decision").to_string(),
        ))
        .unwrap();
    let res = runtime.handle(query_auth, CancellationToken::new()).await;
    assert_eq!(res.status(), 401);
    let err_json: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(err_json["error"]["code"], 401);
    assert_eq!(err_json["error"]["status"], "UNAUTHENTICATED");

    // Authorization: Bearer is also accepted on /v1beta/decisions
    let bearer_req = Request::post("/v1beta/decisions")
        .header("content-type", "application/json")
        .header("authorization", "Bearer client-secret")
        .body(Body::from(
            request_body("gemini-decisions", "public-decision").to_string(),
        ))
        .unwrap();
    assert_eq!(
        runtime
            .handle(bearer_req, CancellationToken::new())
            .await
            .status(),
        200
    );

    // Cross-workload calls fail cleanly with 400
    let wrong_chat = Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .header("authorization", "Bearer client-secret")
        .body(Body::from(
            json!({"model": "public-decision", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        runtime
            .handle(wrong_chat, CancellationToken::new())
            .await
            .status(),
        400
    );

    let wrong_decision = runtime
        .handle(
            build_ingress_request("systemone", request_body("systemone", "public-chat")),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(wrong_decision.status(), 400);
}
