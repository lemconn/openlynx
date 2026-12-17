use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Request, Uri},
    response::{IntoResponse, Response},
    routing::post,
};
use openlynx_config::gateway::Config;
use openlynx_limit::ConcurrencyLimit;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

async fn upstream(
    State(calls): State<mpsc::UnboundedSender<(Uri, HeaderMap, Value)>>,
    uri: Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let model = &body["model"];
    let answer = if uri.path() == "/api/v1/messages" && model == "openrouter/free" {
        json!({"id":"msg_free", "type":"message", "role":"assistant", "model":"liquid/lfm-3-1.7b:free",
            "content":[{"type":"thinking","thinking":"你好","signature":""}],
            "stop_reason":"max_tokens","stop_sequence":null,"stop_details":null,
            "provider":"Liquid","container":null,"context_management":null,
            "usage":{"input_tokens":12,"output_tokens":32,"output_tokens_details":{"thinking_tokens":32},
                "cache_creation_input_tokens":null,"cache_read_input_tokens":0,"cache_creation":null,
                "inference_geo":null,"server_tool_use":null,"service_tier":null,"speed":"standard",
                "cost":0,"is_byok":false,"cost_details":{"upstream_inference_cost":0}}})
    } else if uri.path().ends_with("/messages") {
        json!({"id":"msg_1","type":"message","role":"assistant","model":model,"content":[{"type":"text","text":"Hello"}],
            "stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}})
    } else if uri.path().ends_with("/responses") {
        json!({"id":"resp_1","object":"response","created_at":1,"model":model,"status":"completed",
            "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2},
            "output":[{"type":"message","id":"msg_1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"Hello","annotations":[]}]}]})
    } else if uri.path().ends_with("/embeddings") {
        json!({"object":"list","model":model,"data":[{"object":"embedding","index":0,"embedding":[0.25]}],
            "usage":{"prompt_tokens":1,"total_tokens":1}})
    } else if uri.path().ends_with(":embedContent") {
        json!({"embedding":{"values":[0.25]},"usageMetadata":{"promptTokenCount":1,"totalTokenCount":1}})
    } else if uri.path().ends_with(":batchEmbedContents") {
        json!({"embeddings":[{"values":[0.25]}],"usageMetadata":{"promptTokenCount":1,"totalTokenCount":1}})
    } else if uri.path().ends_with("/interactions") {
        json!({
            "id":"int_1",
            "object":"interaction",
            "model":model,
            "status":"completed",
            "steps":[{"type":"model_output","content":[{"type":"text","text":"Hello"}]}],
            "usage":{"total_input_tokens":1,"total_output_tokens":1,"total_tokens":2}
        })
    } else if uri.path().ends_with("/systemone") || uri.path() == "/custom-sys/v1/decisions" {
        json!({
            "model":model,
            "answers":{"q1":{"type":"noul","noul":0.9}},
            "usage":{"input_tokens":2,"output_tokens":0}
        })
    } else if uri.path().ends_with("/v1beta/decisions") {
        json!({
            "answers":{"q1":{"type":"noul","noul":0.9,"confidence":0.9}},
            "usage":{"total_input_tokens":2,"total_output_tokens":0,"total_tokens":2}
        })
    } else if uri.path().ends_with("/decisions") {
        json!({
            "object":"decision",
            "model":model,
            "answers":[{"type":"predicate","name":"q1","probability":0.9}],
            "usage":{"input_tokens":2,"output_tokens":0,"total_tokens":2}
        })
    } else if uri.path().ends_with(":generateContent")
        || uri.path().ends_with(":streamGenerateContent")
    {
        json!({"modelVersion":"vendor-model","responseId":"run_1","candidates":[{"content":{"role":"model","parts":[{"text":"Hello"}]},"finishReason":"STOP"}]})
    } else {
        json!({"id":"chat_1","object":"chat.completion","created":1,"model":model,
            "choices":[{"index":0,"message":{"role":"assistant","content":"Hello"},"finish_reason":"stop"}]})
    };
    let streaming = uri.path().ends_with(":streamGenerateContent");
    calls.send((uri, headers, body)).unwrap();
    if streaming {
        (
            [("content-type", "text/event-stream")],
            format!("data: {answer}\n\n"),
        )
            .into_response()
    } else {
        Json(answer).into_response()
    }
}

#[tokio::test]
async fn yaml_models_select_the_native_wire_api_and_keep_credentials_separate() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (calls, mut captured) = mpsc::unbounded_channel();
    let mock = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(post(upstream)).with_state(calls),
        )
        .await
        .unwrap()
    });
    let yaml = format!(
        "providers:
  - id: deepseek
    api_key: env.DEEPSEEK_API_KEY
  - {{id: openai, api_key: openai-key}}
  - {{id: anthropic, api_key: anthropic-key}}
  - {{id: google, api_key: google-key}}
  - {{id: router-msg, name: Router Messages, api_base: {origin}/api/v1/messages, api_key: router-key}}
  - {{id: router-chat, api_base: {origin}/api/v1/chat/completions, api_key: router-key}}
  - {{id: router-emb, api_base: {origin}/api/v1/embeddings, api_key: router-key}}
models:
  - id: deepseek/arbitrary-future-name
  - id: openai/gpt-4.1-mini
  - id: openai/text-embedding-3-small
  - id: anthropic/claude-sonnet-4-6
  - id: google/gemini-2.5-flash
  - {{id: google/gemini-embedding-001, type: embedding}}
  - id: router-msg/openrouter/free
  - id: router-chat/acme/new-name
  - id: router-emb/acme/embed
  - id: router-chat/@preset/support-replies
  - id: gemini-alias
    api_base: {origin}/prefix/v1beta/models/pinned-model:generateContent?version=2
    api_key: fixed-key
  - id: local
    api_base: {origin}/custom/prefix/messages?api-version=2
    api_key: custom-secret
  - id: openlynx/vector
    api_base: {origin}/v1/embeddings
    api_key: vector-secret
keys:
  - id: client
    key: client-secret"
    );
    let mut compiled = Config::from_yaml_with(&yaml, |name| {
        (name == "DEEPSEEK_API_KEY").then(|| "vendor-secret".into())
    })
    .unwrap()
    .compile(|| panic!("explicit keys must not access the default file"))
    .unwrap();
    // Replace just the catalog origins. Real path, authentication and model selection stay intact.
    for (id, expected) in [
        ("deepseek", "https://api.deepseek.com"),
        ("openai", "https://api.openai.com"),
        ("anthropic", "https://api.anthropic.com"),
        ("google", "https://generativelanguage.googleapis.com"),
    ] {
        let provider = compiled.llm.providers.get_mut(id).unwrap();
        assert_eq!(provider.base_url, expected);
        provider.base_url.clone_from(&origin);
    }
    let runtime = openlynx_model::Runtime::with_policies(
        compiled.llm,
        Arc::new(compiled.keys),
        ConcurrencyLimit::new(4).unwrap(),
        compiled.options,
        Default::default(),
        compiled.llm_policies,
    )
    .unwrap();
    for (public, inbound, outbound, credential) in [
        (
            "gpt-4.1-mini",
            "/v1/chat/completions",
            "/v1/chat/completions",
            "openai-key",
        ),
        (
            "gpt-4.1-mini",
            "/v1/responses",
            "/v1/responses",
            "openai-key",
        ),
        (
            "gpt-4.1-mini",
            "/v1/messages",
            "/v1/responses",
            "openai-key",
        ),
        (
            "text-embedding-3-small",
            "/v1/embeddings",
            "/v1/embeddings",
            "openai-key",
        ),
        (
            "claude-sonnet-4-6",
            "/v1/messages",
            "/v1/messages",
            "anthropic-key",
        ),
        (
            "claude-sonnet-4-6",
            "/v1/chat/completions",
            "/v1/chat/completions",
            "anthropic-key",
        ),
        (
            "gemini-2.5-flash",
            "/v1beta/interactions",
            "/v1beta/interactions",
            "google-key",
        ),
        (
            "gemini-2.5-flash",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            "google-key",
        ),
        (
            "gemini-2.5-flash",
            "/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse",
            "/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse",
            "google-key",
        ),
        (
            "gemini-2.5-flash",
            "/v1/chat/completions",
            "/v1beta/openai/chat/completions",
            "google-key",
        ),
        (
            "gemini-2.5-flash",
            "/v1/responses",
            "/v1beta/interactions",
            "google-key",
        ),
        (
            "gpt-4.1-mini",
            "/v1beta/interactions",
            "/v1/responses",
            "openai-key",
        ),
        (
            "gemini-embedding-001",
            "/v1/embeddings",
            "/v1beta/openai/embeddings",
            "google-key",
        ),
        (
            "openrouter/free",
            "/v1/messages",
            "/api/v1/messages",
            "router-key",
        ),
        (
            "acme/new-name",
            "/v1/interactions",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "acme/new-name",
            "/v1/responses",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "acme/new-name",
            "/v1/chat/completions",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "acme/embed",
            "/v1/embeddings",
            "/api/v1/embeddings",
            "router-key",
        ),
        (
            "acme/new-name",
            "/v1beta/models/acme/new-name:generateContent",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "acme/new-name",
            "/v1beta/models/acme%2Fnew-name:generateContent",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "@preset/support-replies",
            "/v1beta/models/@preset/support-replies:generateContent",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "@preset/support-replies",
            "/v1beta/models/%40preset%2Fsupport-replies:generateContent",
            "/api/v1/chat/completions",
            "router-key",
        ),
        (
            "gemini-alias",
            "/v1beta/models/gemini-alias:generateContent",
            "/prefix/v1beta/models/pinned-model:generateContent?version=2",
            "fixed-key",
        ),
        (
            "gemini-alias",
            "/v1beta/models/gemini-alias:streamGenerateContent",
            "/prefix/v1beta/models/pinned-model:streamGenerateContent?version=2&alt=sse",
            "fixed-key",
        ),
        (
            "arbitrary-future-name",
            "/v1/chat/completions",
            "/chat/completions",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1/responses",
            "/responses",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1/messages",
            "/anthropic/v1/messages",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1beta/models/arbitrary-future-name:generateContent",
            "/chat/completions",
            "vendor-secret",
        ),
        (
            "vector",
            "/v1/embeddings",
            "/v1/embeddings",
            "vector-secret",
        ),
        (
            "local",
            "/v1/messages",
            "/custom/prefix/messages?api-version=2",
            "custom-secret",
        ),
        (
            "local",
            "/v1/chat/completions",
            "/custom/prefix/messages?api-version=2",
            "custom-secret",
        ),
    ] {
        let payload = match inbound {
            "/v1/responses" | "/v1beta/interactions" | "/v1/interactions" => {
                json!({"model":public,"input":"hello"})
            }
            "/v1/embeddings" => json!({"model":public,"input":"hello"}),
            path if path.starts_with("/v1beta/models/") => {
                json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]})
            }
            _ => {
                json!({"model":public,"max_tokens":32,"messages":[{"role":"user","content":"你好"}]})
            }
        };
        let builder = Request::post(inbound);
        let request = if inbound == "/v1/messages" {
            builder.header("x-api-key", "client-secret")
        } else if inbound.starts_with("/v1beta/") {
            builder.header("x-goog-api-key", "client-secret")
        } else {
            builder.header("authorization", "Bearer client-secret")
        }
        .body(Body::from(payload.to_string()))
        .unwrap();
        let response = runtime.handle(request, CancellationToken::new()).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
        assert_eq!(
            status,
            200,
            "{public} {inbound} -> {outbound}: {}",
            String::from_utf8_lossy(&bytes)
        );
        let answer: Value = if inbound.contains(":streamGenerateContent") {
            let frame = std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .find_map(|s| s.strip_prefix("data:"))
                .unwrap();
            serde_json::from_str(frame).unwrap()
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        if inbound.starts_with("/v1beta/models/") {
            // Native Gemini returns the vendor's serving version; conversion uses the public ID.
            let expected = if outbound.contains(":generateContent")
                || outbound.contains(":streamGenerateContent")
            {
                "vendor-model"
            } else {
                public
            };
            assert_eq!(answer["modelVersion"], expected);
        } else {
            assert_eq!(answer["model"], public);
        }
        if public == "openrouter/free" {
            assert_eq!(answer["stop_reason"], "max_tokens");
            assert_eq!(
                answer["content"],
                json!([{"type":"thinking","thinking":"你好","signature":""}])
            );
            assert_eq!(answer["provider"], "Liquid");
            assert_eq!(
                answer["usage"].get("cache_creation_input_tokens"),
                Some(&Value::Null)
            );
            assert_eq!(answer["usage"].get("cache_creation"), Some(&Value::Null));
            assert_eq!(
                answer["usage"]["output_tokens_details"]["thinking_tokens"],
                32
            );
        }
        let (uri, headers, body) = captured.try_recv().unwrap();
        assert_eq!(uri.path_and_query().unwrap().as_str(), outbound);
        if uri.path().contains(":") {
            assert!(body.get("model").is_none());
            assert_eq!(headers["x-goog-api-key"], credential);
            assert!(!headers.contains_key("authorization"));
            assert!(!headers.contains_key("x-api-key"));
            continue;
        }
        assert_eq!(body["model"], public);
        if uri.path().ends_with("/interactions") {
            assert_eq!(headers["x-goog-api-key"], credential);
            assert!(!headers.contains_key("authorization"));
            assert!(!headers.contains_key("x-api-key"));
            continue;
        }
        assert!(!headers.contains_key("x-goog-api-key"));
        if uri.path().ends_with("/messages") {
            assert_eq!(headers["anthropic-version"], "2023-06-01");
        }
        if uri.path().ends_with("/messages") {
            assert_eq!(headers["x-api-key"], credential);
            assert!(!headers.contains_key("authorization"));
        } else {
            assert_eq!(
                headers["authorization"].to_str().unwrap(),
                format!("Bearer {credential}")
            );
            assert!(!headers.contains_key("x-api-key"));
        }
    }
    for path in [
        "/v1beta/models/acme%2F%2E%2E%2Fnew-name:generateContent",
        "/v1beta/models/acme//new-name:generateContent",
        "/v1beta/models/acme%252Fnew-name:generateContent",
    ] {
        let request = Request::post(path)
            .header("x-goog-api-key", "client-secret")
            .body(Body::from(r#"{"contents":[{"parts":[{"text":"hello"}]}]}"#))
            .unwrap();
        assert_eq!(
            runtime
                .handle(request, CancellationToken::new())
                .await
                .status(),
            400
        );
    }
    let request = Request::post("/v1/embeddings")
        .header("authorization", "Bearer client-secret")
        .body(Body::from(
            r#"{"model":"claude-sonnet-4-6","input":"hello"}"#,
        ))
        .unwrap();
    assert_eq!(
        runtime
            .handle(request, CancellationToken::new())
            .await
            .status(),
        400
    );
    let embed_req = Request::post("/v1beta/models/gemini-embedding-001:embedContent")
        .header("content-type", "application/json")
        .header("x-goog-api-key", "client-secret")
        .body(Body::from(r#"{"content":{"parts":[{"text":"hello"}]}}"#))
        .unwrap();
    let embed_res = runtime.handle(embed_req, CancellationToken::new()).await;
    assert_eq!(embed_res.status(), 200);
    let (uri, headers, body) = captured.try_recv().unwrap();
    assert_eq!(
        uri.path(),
        "/v1beta/models/gemini-embedding-001:embedContent"
    );
    assert_eq!(headers["x-goog-api-key"], "google-key");
    assert!(!headers.contains_key("authorization"));
    assert!(body["content"]["parts"][0]["text"] == "hello");

    assert!(captured.try_recv().is_err());
    mock.abort();
}

#[tokio::test]
async fn yaml_decision_models_route_to_native_apis_and_isolate_credentials() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (calls, mut captured) = mpsc::unbounded_channel();
    let mock = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(post(upstream)).with_state(calls),
        )
        .await
        .unwrap()
    });
    let yaml = format!(
        "providers:
  - {{id: typesafe, api_key: typesafe-key}}
  - {{id: google, api_key: google-key}}
  - {{id: openai, api_key: openai-key}}
  - {{id: custom-sys, api_base: {origin}/custom-sys/v1/decisions, apis: [systemone], api_key: custom-sys-key}}
models:
  - {{id: typesafe/jev-latest}}
  - {{id: google/gemini-decision-1}}
  - {{id: openai/gpt-6-luna, alias: luna-dec, type: decision}}
  - {{id: custom-sys/jev-custom, type: decision}}
keys:
  - {{id: client, key: client-secret}}"
    );
    let mut compiled = Config::from_yaml_with(&yaml, |_| None)
        .unwrap()
        .compile(|| panic!("explicit keys must not access the default file"))
        .unwrap();
    for (id, expected) in [
        ("typesafe", "https://api.typesafe.ai"),
        ("google", "https://generativelanguage.googleapis.com"),
        ("openai", "https://api.openai.com"),
    ] {
        let provider = compiled.llm.providers.get_mut(id).unwrap();
        assert_eq!(provider.base_url, expected);
        provider.base_url.clone_from(&origin);
    }
    let runtime = openlynx_model::Runtime::with_policies(
        compiled.llm,
        Arc::new(compiled.keys),
        ConcurrencyLimit::new(4).unwrap(),
        compiled.options,
        Default::default(),
        compiled.llm_policies,
    )
    .unwrap();

    for (public, inbound, outbound, credential, use_google_header) in [
        (
            "jev-latest",
            "/v1/systemone",
            "/v1/systemone",
            "typesafe-key",
            false,
        ),
        (
            "gemini-decision-1",
            "/v1beta/decisions",
            "/v1beta/decisions",
            "google-key",
            true,
        ),
        (
            "luna-dec",
            "/v1/decisions",
            "/v1/decisions",
            "openai-key",
            false,
        ),
        (
            "jev-custom",
            "/v1/systemone",
            "/custom-sys/v1/decisions",
            "custom-sys-key",
            false,
        ),
    ] {
        let body = match inbound {
            "/v1/systemone" => json!({
                "model": public,
                "state": "Is it valid?",
                "questions": {"q1": {"type": "noul", "instructions": "Check validity"}}
            }),
            "/v1beta/decisions" => json!({
                "model": public,
                "input": "Is it valid?",
                "questions": {"q1": {"type": "noul", "instructions": "Check validity"}}
            }),
            _ => json!({
                "model": public,
                "input": "Is it valid?",
                "questions": [{"type": "predicate", "name": "q1", "instructions": "Check validity"}]
            }),
        };
        let mut req = Request::post(inbound);
        if inbound == "/v1beta/decisions" {
            req = req.header("x-goog-api-key", "client-secret");
        } else {
            req = req.header("authorization", "Bearer client-secret");
        }
        let response = runtime
            .handle(
                req.body(Body::from(body.to_string())).unwrap(),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(response.status(), 200, "public={public} inbound={inbound}");
        let answer: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        if inbound != "/v1beta/decisions" {
            assert_eq!(answer["model"], public);
        } else {
            assert!(answer["answers"]["q1"]["noul"].is_number());
        }
        let (uri, headers, sent_body) = captured.try_recv().unwrap();
        assert_eq!(uri.path(), outbound);
        let expected_upstream_model = if public == "luna-dec" {
            "gpt-6-luna"
        } else {
            public
        };
        assert_eq!(sent_body["model"], expected_upstream_model);
        if use_google_header {
            assert_eq!(headers["x-goog-api-key"], credential);
            assert!(!headers.contains_key("authorization"));
        } else {
            assert_eq!(
                headers["authorization"].to_str().unwrap(),
                format!("Bearer {credential}")
            );
            assert!(!headers.contains_key("x-goog-api-key"));
        }
    }
    mock.abort();
}
