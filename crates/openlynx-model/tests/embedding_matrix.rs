//! Local HTTP 2x2 matrix for Embedding protocols (`embeddings` <-> `embed-content`),
//! native multimodal/taskType passthrough, strict cross-protocol rejections, and usage accounting.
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

async fn upstream(format: &'static str) -> Fixture {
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
            let reply = if format == "embed-content" {
                if path.ends_with(":batchEmbedContents") {
                    json!({
                        "embeddings": [
                            {"values": [0.1, 0.2]},
                            {"values": [0.3, 0.4]}
                        ],
                        "usageMetadata": {"promptTokenCount": 4, "totalTokenCount": 4}
                    })
                } else {
                    json!({
                        "embedding": {"values": [0.1, 0.2]},
                        "usageMetadata": {"promptTokenCount": 2, "totalTokenCount": 2}
                    })
                }
            } else {
                let count = body["input"].as_array().map_or(1, Vec::len);
                let data: Vec<Value> = (0..count)
                    .map(|idx| json!({"object": "embedding", "index": idx, "embedding": [0.1 + idx as f64 * 0.2, 0.2 + idx as f64 * 0.2]}))
                    .collect();
                json!({
                    "object": "list",
                    "model": "internal-embed",
                    "data": data,
                    "usage": {"prompt_tokens": count * 2, "total_tokens": count * 2}
                })
            };
            (StatusCode::OK, axum::Json(reply))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Fixture { base, calls, task }
}

fn embedding_runtime(format: &'static str, base: &str) -> Runtime {
    let provider_json = if format == "embed-content" {
        json!({
            "api": "embed-content",
            "native_chat": true,
            "base_url": format!("{base}/v1beta"),
            "api_key": "upstream-secret"
        })
    } else {
        json!({
            "api": "embeddings",
            "native_chat": true,
            "base_url": format!("{base}/v1"),
            "api_key": "upstream-secret"
        })
    };
    let config: Config = serde_json::from_value(json!({
        "providers": {
            "p": provider_json
        },
        "models": {
            "public-embed": {
                "provider": "p",
                "upstream_model": "internal-embed",
                "workload": "embedding",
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

#[tokio::test]
async fn matrix_2x2_single_and_batch_embeddings_convert_and_account_usage() {
    for upstream_format in ["embeddings", "embed-content"] {
        let fixture = upstream(upstream_format).await;
        let runtime = embedding_runtime(upstream_format, &fixture.base);

        // 1. OpenAI Embeddings ingress (single & batch)
        for (input, expected_count, expected_tokens) in [
            (json!("hello"), 1usize, 2u64),
            (json!(["hello", "world"]), 2usize, 4u64),
        ] {
            let logs: Arc<Mutex<Vec<RequestLog>>> = Arc::default();
            let observer: RequestObserver = {
                let logs = logs.clone();
                Arc::new(move |entry| logs.lock().unwrap().push(entry))
            };
            let mut req = Request::post("/v1/embeddings")
                .header("content-type", "application/json")
                .header("authorization", "Bearer client-secret")
                .body(Body::from(
                    json!({"model": "public-embed", "input": input, "dimensions": 2}).to_string(),
                ))
                .unwrap();
            req.extensions_mut().insert(observer);
            let res = runtime.handle(req, CancellationToken::new()).await;
            assert_eq!(res.status(), 200);
            let parsed: Value =
                serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
            assert_eq!(parsed["model"], "public-embed");
            assert_eq!(parsed["data"].as_array().unwrap().len(), expected_count);

            let recorded = fixture.calls.lock().unwrap().pop().unwrap();
            if upstream_format == "embed-content" {
                assert_eq!(recorded["headers"]["x-goog-api-key"], "upstream-secret");
                let expected_path = if expected_count == 1 {
                    "/v1beta/models/internal-embed:embedContent"
                } else {
                    "/v1beta/models/internal-embed:batchEmbedContents"
                };
                assert_eq!(recorded["path"], expected_path);
            } else {
                assert_eq!(
                    recorded["headers"]["authorization"],
                    "Bearer upstream-secret"
                );
                assert_eq!(recorded["path"], "/v1/embeddings");
                assert_eq!(recorded["body"]["model"], "internal-embed");
            }

            let events = logs.lock().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].input_tokens, Some(expected_tokens));
            assert_eq!(events[0].total_tokens, Some(expected_tokens));
        }

        // 2. Gemini embedContent ingress (single & batch)
        for (path, body, expected_tokens) in [
            (
                "/v1beta/models/public-embed:embedContent",
                json!({
                    "model": "models/public-embed",
                    "content": {"parts": [{"text": "hello"}]},
                    "outputDimensionality": 2
                }),
                2u64,
            ),
            (
                "/v1beta/models/public-embed:batchEmbedContents",
                json!({
                    "requests": [
                        {"model": "models/public-embed", "content": {"parts": [{"text": "hello"}]}, "outputDimensionality": 2},
                        {"model": "models/public-embed", "content": {"parts": [{"text": "world"}]}, "outputDimensionality": 2}
                    ]
                }),
                4u64,
            ),
        ] {
            let logs: Arc<Mutex<Vec<RequestLog>>> = Arc::default();
            let observer: RequestObserver = {
                let logs = logs.clone();
                Arc::new(move |entry| logs.lock().unwrap().push(entry))
            };
            let mut req = Request::post(path)
                .header("content-type", "application/json")
                .header("x-goog-api-key", "client-secret")
                .body(Body::from(body.to_string()))
                .unwrap();
            req.extensions_mut().insert(observer);
            let res = runtime.handle(req, CancellationToken::new()).await;
            assert_eq!(res.status(), 200);
            let parsed: Value =
                serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
            if path.ends_with(":batchEmbedContents") {
                assert_eq!(parsed["embeddings"].as_array().unwrap().len(), 2);
            } else {
                assert!(parsed["embedding"]["values"].is_array());
            }

            let recorded = fixture.calls.lock().unwrap().pop().unwrap();
            if upstream_format == "embed-content" {
                assert_eq!(recorded["headers"]["x-goog-api-key"], "upstream-secret");
            } else {
                assert_eq!(
                    recorded["headers"]["authorization"],
                    "Bearer upstream-secret"
                );
                assert_eq!(recorded["body"]["model"], "internal-embed");
                assert_eq!(recorded["body"]["dimensions"], 2);
            }

            let events = logs.lock().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].input_tokens, Some(expected_tokens));
            assert_eq!(events[0].total_tokens, Some(expected_tokens));
        }
    }
}

#[tokio::test]
async fn embed_content_native_passthrough_and_strict_rejections() {
    // 1. Native EmbedContent preserves multimodal inlineData, taskType, title, and rewrites model
    let gem_fixture = upstream("embed-content").await;
    let gem_runtime = embedding_runtime("embed-content", &gem_fixture.base);
    let native_req = Request::post("/v1beta/models/public-embed:batchEmbedContents")
        .header("content-type", "application/json")
        .header("x-goog-api-key", "client-secret")
        .body(Body::from(
            json!({
                "requests": [
                    {
                        "model": "models/public-embed",
                        "content": {
                            "parts": [
                                {"text": "describe image"},
                                {"inlineData": {"mimeType": "image/png", "data": "AAAA"}}
                            ]
                        },
                        "taskType": "RETRIEVAL_DOCUMENT",
                        "title": "Doc 1"
                    }
                ]
            })
            .to_string(),
        ))
        .unwrap();
    let res = gem_runtime
        .handle(native_req, CancellationToken::new())
        .await;
    assert_eq!(res.status(), 200);
    let sent = gem_fixture.calls.lock().unwrap().pop().unwrap();
    assert_eq!(
        sent["body"]["requests"][0]["model"],
        "models/internal-embed"
    );
    assert_eq!(
        sent["body"]["requests"][0]["taskType"],
        "RETRIEVAL_DOCUMENT"
    );
    assert_eq!(sent["body"]["requests"][0]["title"], "Doc 1");
    assert_eq!(
        sent["body"]["requests"][0]["content"]["parts"][1]["inlineData"]["data"],
        "AAAA"
    );

    // 2. Base64 encoding_format or token inputs rejected for EmbedContent-only backend
    for bad_openai in [
        json!({"model": "public-embed", "input": "hi", "encoding_format": "base64"}),
        json!({"model": "public-embed", "input": [1, 2, 3]}),
    ] {
        let res = gem_runtime
            .handle(
                Request::post("/v1/embeddings")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer client-secret")
                    .body(Body::from(bad_openai.to_string()))
                    .unwrap(),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(res.status(), 400);
    }

    // 3. ?key= query auth rejected with 401 Google error envelope
    let query_auth = gem_runtime
        .handle(
            Request::post("/v1beta/models/public-embed:embedContent?key=client-secret")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"content": {"parts": [{"text": "hi"}]}}).to_string(),
                ))
                .unwrap(),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(query_auth.status(), 401);
    let err_json: Value =
        serde_json::from_slice(&to_bytes(query_auth.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(err_json["error"]["status"], "UNAUTHENTICATED");

    // 4. Multimodal / taskType rejected before dispatch on OpenAI Embeddings-only backend
    let oai_fixture = upstream("embeddings").await;
    let oai_runtime = embedding_runtime("embeddings", &oai_fixture.base);
    for bad_gemini in [
        json!({"content": {"parts": [{"inlineData": {"mimeType": "image/png", "data": "AAAA"}}]}}),
        json!({"content": {"parts": [{"text": "hi"}]}, "taskType": "RETRIEVAL_QUERY"}),
    ] {
        let res = oai_runtime
            .handle(
                Request::post("/v1beta/models/public-embed:embedContent")
                    .header("content-type", "application/json")
                    .header("x-goog-api-key", "client-secret")
                    .body(Body::from(bad_gemini.to_string()))
                    .unwrap(),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(res.status(), 400);
    }
    assert!(oai_fixture.calls.lock().unwrap().is_empty());
}
