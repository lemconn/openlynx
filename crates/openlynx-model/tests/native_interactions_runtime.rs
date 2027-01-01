use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use openlynx_authn::{KeyAuth, key_digest};
use openlynx_limit::ConcurrencyLimit;
use openlynx_model::{
    Runtime, Workload,
    config::{Api, Backend, Config, Model, Provider},
    runtime::Options,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct MockState {
    tx: mpsc::UnboundedSender<(HeaderMap, Value)>,
    sse: Option<String>,
    reply: Value,
}

async fn mock_upstream(
    State(state): State<MockState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    state.tx.send((headers, body)).unwrap();
    if let Some(sse) = state.sse {
        ([("content-type", "text/event-stream")], sse).into_response()
    } else {
        Json(state.reply).into_response()
    }
}

fn runtime_for(origin: String, upstream_model: &str) -> Runtime {
    let mut providers = BTreeMap::new();
    providers.insert(
        "google".into(),
        Provider {
            native_chat: true,
            api: Some(Api::Interactions),
            base_url: format!("{origin}/v1beta"),
            endpoints: Vec::new(),
            api_key: Some("upstream-secret".into()),
            auth: Default::default(),
            transport: Default::default(),
        },
    );
    let mut models = BTreeMap::new();
    models.insert(
        "alias-carbon".into(),
        Model {
            strategy: Default::default(),
            backends: vec![Backend {
                id: "b1".into(),
                provider: "google".into(),
                upstream_model: upstream_model.into(),
                weight: 1,
                priority: 0,
                apis: Vec::new(),
            }],
            max_attempts: 1,
            health: None,
            workload: Workload::Chat,
            allow_anonymous: false,
            subjects: BTreeSet::from(["local".into()]),
        },
    );
    let keys = Arc::new(
        KeyAuth::for_digests("local", vec![("k1".into(), key_digest("client-secret"))]).unwrap(),
    );
    Runtime::new(
        Config { providers, models },
        keys,
        ConcurrencyLimit::new(4).unwrap(),
        Options::default(),
    )
    .unwrap()
}

#[tokio::test]
async fn native_interactions_forces_stateless_strips_models_prefix_and_preserves_extensions() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let reply = json!({
        "id": "v1_123",
        "object": "interaction",
        "model": "gemini-4-carbon",
        "status": "completed",
        "steps": [
            {"type": "google_search_call", "id": "gs_1", "arguments": {"queries": ["openlynx"]}},
            {"type": "model_output", "content": [{"type": "text", "text": "Found it."}]}
        ],
        "usage": {"total_input_tokens": 5, "total_output_tokens": 3, "total_tokens": 8}
    });
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1beta/interactions", post(mock_upstream))
                .with_state(MockState {
                    tx,
                    sse: None,
                    reply,
                }),
        )
        .await
        .unwrap();
    });

    let runtime = runtime_for(origin, "models/gemini-4-carbon");
    let req = Request::post("/v1beta/interactions")
        .header("x-goog-api-key", "client-secret")
        .body(Body::from(
            json!({
                "model": "alias-carbon",
                "input": "Search openlynx",
                "tools": [{"type": "google_search"}],
                "response_format": {"type": "text", "mime_type": "text/plain"}
            })
            .to_string(),
        ))
        .unwrap();
    let resp = runtime.handle(req, CancellationToken::new()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), 16384).await.unwrap()).unwrap();
    assert_eq!(body["model"], "alias-carbon");
    assert_eq!(body["steps"][0]["type"], "google_search_call");

    let (up_headers, up_body) = rx.try_recv().unwrap();
    assert_eq!(up_headers["x-goog-api-key"], "upstream-secret");
    assert_eq!(up_body["model"], "gemini-4-carbon");
    assert_eq!(up_body["store"], false);
    assert_eq!(up_body["tools"][0]["type"], "google_search");

    // Stateful request must be rejected with 400.
    let bad_req = Request::post("/v1beta/interactions")
        .header("authorization", "Bearer client-secret")
        .body(Body::from(
            json!({"model": "alias-carbon", "input": "hi", "store": true}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        runtime
            .handle(bad_req, CancellationToken::new())
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    server.abort();
}

#[tokio::test]
async fn native_interactions_streaming_rewrites_model_and_rejects_error_events() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let sse = concat!(
        "event: interaction.created\ndata: {\"event_type\":\"interaction.created\",\"interaction\":{\"id\":\"v1_s\",\"model\":\"gemini-4-carbon\",\"status\":\"in_progress\"}}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":0,\"step\":{\"type\":\"model_output\",\"content\":[]}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"ok\"}}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":0}\n\n",
        "event: interaction.completed\ndata: {\"event_type\":\"interaction.completed\",\"interaction\":{\"id\":\"v1_s\",\"model\":\"gemini-4-carbon\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":2,\"total_output_tokens\":1,\"total_tokens\":3}}}\n\n",
    )
    .to_owned();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1beta/interactions", post(mock_upstream))
                .with_state(MockState {
                    tx,
                    sse: Some(sse),
                    reply: json!({}),
                }),
        )
        .await
        .unwrap();
    });

    let runtime = runtime_for(origin, "gemini-4-carbon");
    let req = Request::post("/v1/interactions")
        .header("authorization", "Bearer client-secret")
        .body(Body::from(
            json!({"model": "alias-carbon", "input": "hi", "stream": true}).to_string(),
        ))
        .unwrap();
    let resp = runtime.handle(req, CancellationToken::new()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body =
        String::from_utf8(to_bytes(resp.into_body(), 16384).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("\"model\":\"alias-carbon\""));
    assert!(!body.contains("\"model\":\"gemini-4-carbon\""));

    let (up_headers, _) = rx.try_recv().unwrap();
    assert_eq!(up_headers["accept"], "text/event-stream");
    server.abort();
}
