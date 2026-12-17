use openlynx_codec::{
    chat::{ChatFormat, ChatRequestContext, ChatStreamContext},
    decision::DecisionFormat,
    embedding::{EmbeddingFormat, EmbeddingRequestContext, EmbeddingResponseContext},
    ir::ChatEvent,
};
use openlynx_protocol::framing::Decoder;
use serde_json::{Value, json};

#[test]
fn chat_codec_traits_roundtrip_across_all_five_formats() {
    let formats = [
        (
            ChatFormat::ChatCompletions,
            json!({
                "model": "m",
                "messages": [{"role": "user", "content": "ping"}]
            }),
            json!({
                "id": "c1",
                "object": "chat.completion",
                "created": 1,
                "model": "m",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": "pong"},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
            }),
        ),
        (
            ChatFormat::Responses,
            json!({
                "model": "m",
                "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "ping"}]}]
            }),
            json!({
                "id": "resp_1",
                "object": "response",
                "created_at": 1,
                "model": "m",
                "status": "completed",
                "output": [{
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "status": "completed",
                    "content": [{"type": "output_text", "text": "pong", "annotations": []}]
                }],
                "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}
            }),
        ),
        (
            ChatFormat::Messages,
            json!({
                "model": "m",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": "ping"}]
            }),
            json!({
                "id": "msg_1",
                "type": "message",
                "role": "assistant",
                "model": "m",
                "content": [{"type": "text", "text": "pong"}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 1, "output_tokens": 1}
            }),
        ),
        (
            ChatFormat::GenerateContent,
            json!({
                "contents": [{"role": "user", "parts": [{"text": "ping"}]}]
            }),
            json!({
                "candidates": [{
                    "content": {"role": "model", "parts": [{"text": "pong"}]},
                    "finishReason": "STOP"
                }],
                "usageMetadata": {"promptTokenCount": 1, "candidatesTokenCount": 1, "totalTokenCount": 2}
            }),
        ),
        (
            ChatFormat::Interactions,
            json!({
                "model": "m",
                "input": "ping",
                "store": false
            }),
            json!({
                "id": "int_1",
                "object": "interaction",
                "model": "m",
                "status": "completed",
                "steps": [{"type": "model_output", "content": [{"type": "text", "text": "pong"}]}],
                "usage": {"total_input_tokens": 1, "total_output_tokens": 1, "total_tokens": 2}
            }),
        ),
    ];

    for (fmt, req, resp) in &formats {
        let codec = fmt.codec();
        let ir_req = codec
            .request_to_ir(
                req.clone(),
                &ChatRequestContext {
                    path_model: Some("m"),
                    streaming: false,
                },
            )
            .unwrap();
        let wire_req = codec.request_from_ir(&ir_req).unwrap();
        assert!(wire_req.is_object());

        let ir_resp = codec.response_to_ir(resp.clone()).unwrap();
        let wire_resp = codec.response_from_ir(&ir_resp).unwrap();
        assert!(wire_resp.is_object());
    }

    // Cross-protocol streaming trait check: OpenAI Chat -> Anthropic Messages
    let sse = concat!(
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
    );
    let mut framing = Decoder::new(65536);
    let mut frames = framing.push(sse.as_bytes()).unwrap();
    frames.extend(framing.finish().unwrap());
    let mut to_ir = ChatFormat::ChatCompletions.codec().stream_to_ir(65536);
    let mut events: Vec<ChatEvent> = Vec::new();
    for frame in &frames {
        events.extend(to_ir.push(frame).unwrap());
    }
    events.extend(to_ir.finish().unwrap());

    let mut from_ir = ChatFormat::Messages
        .codec()
        .stream_from_ir(&ChatStreamContext {
            public_model: "m",
            max_frame_bytes: 65536,
            include_usage: true,
        });
    let mut out = String::new();
    for event in &events {
        out.push_str(&from_ir.push(event).unwrap());
    }
    assert!(out.contains("message_stop"));
}

#[test]
fn embedding_codec_traits_roundtrip() {
    let cases = [
        (
            EmbeddingFormat::Embeddings,
            json!({"model": "e1", "input": "hello"}),
            json!({
                "object": "list",
                "model": "e1",
                "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2]}],
                "usage": {"prompt_tokens": 1, "total_tokens": 1}
            }),
        ),
        (
            EmbeddingFormat::EmbedContent,
            json!({"content": {"parts": [{"text": "hello"}]}}),
            json!({"embedding": {"values": [0.1, 0.2]}}),
        ),
    ];
    for (fmt, req, resp) in cases {
        let codec = fmt.codec();
        let ir_req = codec
            .request_to_ir(
                req,
                &EmbeddingRequestContext {
                    path_model: Some("e1"),
                    batch: false,
                },
            )
            .unwrap();
        let wire_req: Value = codec.request_from_ir(&ir_req).unwrap();
        assert!(wire_req.is_object());

        let ir_resp = codec.response_to_ir(resp).unwrap();
        let wire_resp = codec
            .response_from_ir(&ir_resp, &EmbeddingResponseContext { batch: false })
            .unwrap();
        assert!(wire_resp.is_object());
    }
}

#[test]
fn decision_codec_traits_roundtrip() {
    let cases = [
        (
            DecisionFormat::SystemOne,
            json!({
                "model": "d1",
                "state": "ok",
                "questions": {"q": {"type": "noul", "instructions": "is it ok?"}}
            }),
            json!({
                "model": "d1",
                "answers": {"q": {"type": "noul", "noul": 0.9}}
            }),
        ),
        (
            DecisionFormat::Decisions,
            json!({
                "model": "d1",
                "input": "ok",
                "questions": [{"type": "predicate", "name": "q", "instructions": "is it ok?"}]
            }),
            json!({
                "object": "decision",
                "model": "d1",
                "answers": [{"type": "predicate", "name": "q", "probability": 0.9}]
            }),
        ),
        (
            DecisionFormat::GeminiDecisions,
            json!({
                "model": "d1",
                "input": "ok",
                "questions": {"q": {"type": "noul", "instructions": "is it ok?"}}
            }),
            json!({
                "answers": {"q": {"type": "noul", "noul": 0.9}}
            }),
        ),
    ];
    for (fmt, req, resp) in cases {
        let codec = fmt.codec();
        let ir_req = codec.request_to_ir(req).unwrap();
        let wire_req = codec.request_from_ir(&ir_req).unwrap();
        assert!(wire_req.is_object());

        let ir_resp = codec.response_to_ir(resp).unwrap();
        let wire_resp = codec.response_from_ir(&ir_resp).unwrap();
        assert!(wire_resp.is_object());
    }
}
