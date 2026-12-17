use openlynx_codec::chat::{chat_completions, generate_content, interactions, responses};
use openlynx_protocol::framing::Decoder;
use serde_json::{Value, json};

#[test]
fn unary_and_tool_roundtrip_and_strict_tool_rejection() {
    let req = json!({
        "model": "models/gemini-4-carbon",
        "system_instruction": "Be concise.",
        "input": [
            {"type": "user_input", "content": [{"type": "text", "text": "Weather in Paris?"}]},
            {"type": "thought", "signature": "sig_1", "summary": [{"type": "text", "text": "Need weather"}]},
            {"type": "function_call", "id": "call_1", "name": "get_weather", "arguments": {"city": "Paris"}, "signature": "sig_fc"},
            {"type": "function_result", "call_id": "call_1", "name": "get_weather", "is_error": true, "result": "timeout"}
        ],
        "tools": [{
            "type": "function",
            "name": "get_weather",
            "description": "Get weather",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}
        }],
        "generation_config": {
            "temperature": 0.2,
            "max_output_tokens": 256,
            "thinking_level": "xhigh",
            "thinking_summaries": "auto",
            "tool_choice": {"allowed_tools": {"mode": "validated", "tools": ["get_weather"]}}
        },
        "store": false
    });
    let ir = interactions::request_to_ir(req).unwrap();
    let encoded = interactions::request_from_ir(&ir).unwrap();
    assert_eq!(encoded["model"], "gemini-4-carbon");
    assert_eq!(encoded["store"], false);
    assert_eq!(encoded["system_instruction"], "Be concise.");
    assert_eq!(encoded["generation_config"]["thinking_level"], "xhigh");
    assert_eq!(encoded["generation_config"]["thinking_summaries"], "auto");
    assert_eq!(
        encoded["generation_config"]["tool_choice"],
        json!({"allowed_tools": {"mode": "validated", "tools": ["get_weather"]}})
    );
    assert_eq!(encoded["input"][1]["type"], "thought");
    assert_eq!(encoded["input"][1]["signature"], "sig_1");
    assert_eq!(encoded["input"][2]["type"], "function_call");
    assert_eq!(encoded["input"][2]["signature"], "sig_fc");
    assert_eq!(encoded["input"][3]["type"], "function_result");
    assert_eq!(encoded["input"][3]["is_error"], true);

    // GenerateContent rejects xhigh thinking level from Interactions.
    assert!(generate_content::request_from_ir(&ir).is_err());

    // OpenAI strict: true tool is rejected when encoding to Interactions.
    let strict_req = json!({
        "model": "m",
        "messages": [{"role": "user", "content": "hi"}],
        "tools": [{"type": "function", "function": {"name": "f", "strict": true}}]
    });
    let strict_ir = chat_completions::request_to_ir(strict_req).unwrap();
    assert!(interactions::request_from_ir(&strict_ir).is_err());
}

#[test]
fn rejects_stateful_or_unsupported_interactions_requests() {
    for bad in [
        json!({"model": "m", "input": "hi", "store": true}),
        json!({"model": "m", "input": "hi", "background": true}),
        json!({"model": "m", "input": "hi", "previous_interaction_id": "v1_prev"}),
        json!({"model": "m", "input": "hi", "continuation_token": "tok"}),
        json!({"model": "", "input": "hi"}),
        json!({"model": "m", "input": []}),
    ] {
        assert!(interactions::request_to_ir(bad).is_err());
    }
}

#[test]
fn response_and_usage_accounting_cross_protocol() {
    let resp = json!({
        "id": "v1_abc",
        "object": "interaction",
        "model": "gemini-4-carbon",
        "status": "completed",
        "steps": [
            {"type": "user_input", "content": [{"type": "text", "text": "hi"}]},
            {"type": "thought", "signature": "sig_t", "summary": [{"type": "text", "text": "pondering"}]},
            {"type": "model_output", "content": [{"type": "text", "text": "hello"}]}
        ],
        "usage": {
            "total_input_tokens": 10,
            "total_output_tokens": 5,
            "total_thought_tokens": 7,
            "total_cached_tokens": 2,
            "total_tokens": 22
        }
    });
    let ir = interactions::response_to_ir(resp).unwrap();
    let usage = ir.usage.as_ref().unwrap();
    assert_eq!(usage.prompt_tokens, 10);
    assert_eq!(usage.completion_tokens, 12);
    assert_eq!(usage.total_tokens, 22);
    assert_eq!(
        usage
            .completion_tokens_details
            .as_ref()
            .unwrap()
            .reasoning_tokens,
        Some(7)
    );
    assert_eq!(
        usage.prompt_tokens_details.as_ref().unwrap().cached_tokens,
        Some(2)
    );

    let reencoded = interactions::response_from_ir(&ir).unwrap();
    assert_eq!(reencoded["status"], "completed");
    assert_eq!(reencoded["usage"]["total_output_tokens"], 5);
    assert_eq!(reencoded["usage"]["total_thought_tokens"], 7);
    assert_eq!(reencoded["usage"]["total_tokens"], 22);

    // Cross-protocol: Interactions -> OpenAI Chat Completions (plain text response)
    let plain = json!({
        "status": "completed",
        "model": "gemini-4-carbon",
        "steps": [{"type": "model_output", "content": [{"type": "text", "text": "ok"}]}],
        "usage": {"total_input_tokens": 4, "total_output_tokens": 2, "total_tokens": 6}
    });
    let plain_ir = interactions::response_to_ir(plain).unwrap();
    let openai_resp = chat_completions::response_from_ir(&plain_ir).unwrap();
    assert_eq!(openai_resp["choices"][0]["message"]["content"], "ok");
    let responses_resp = responses::response_from_ir(&plain_ir).unwrap();
    assert_eq!(responses_resp["output"][0]["content"][0]["text"], "ok");
}

#[test]
fn streaming_thought_text_and_tool_roundtrip() {
    let raw_sse = concat!(
        "event: interaction.created\ndata: {\"event_type\":\"interaction.created\",\"interaction\":{\"id\":\"v1_s\",\"model\":\"gemini-4-carbon\",\"status\":\"in_progress\"}}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":0,\"step\":{\"type\":\"thought\"}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"thought_summary\",\"content\":{\"type\":\"text\",\"text\":\"thinking...\"}}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"thought_signature\",\"signature\":\"sig_x\"}}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":0}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":1,\"step\":{\"type\":\"model_output\",\"content\":[]}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":1,\"delta\":{\"type\":\"text\",\"text\":\"Hi\"}}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":1}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":2,\"step\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"name\":\"ping\",\"arguments\":{}}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":2,\"delta\":{\"type\":\"arguments_delta\",\"arguments\":\"{\\\"x\\\":1}\"}}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":2}\n\n",
        "event: interaction.completed\ndata: {\"event_type\":\"interaction.completed\",\"interaction\":{\"id\":\"v1_s\",\"model\":\"gemini-4-carbon\",\"status\":\"requires_action\",\"usage\":{\"total_input_tokens\":3,\"total_output_tokens\":4,\"total_thought_tokens\":2,\"total_tokens\":9}}}\n\n",
    );

    let mut framing = Decoder::new(1024 * 1024);
    let mut events = framing.push(raw_sse.as_bytes()).unwrap();
    events.extend(framing.finish().unwrap());

    let mut dec = interactions::StreamToIr::new();
    let mut enc = interactions::StreamFromIr::new("public-model".into());
    let mut out = String::new();
    for ev in &events {
        for chat_ev in dec.push(ev).unwrap() {
            out.push_str(&enc.push(&chat_ev).unwrap());
        }
    }
    for chat_ev in dec.finish().unwrap() {
        out.push_str(&enc.push(&chat_ev).unwrap());
    }
    assert!(out.contains("interaction.created"));
    assert!(out.contains("\"thought_summary\""));
    assert!(out.contains("\"signature\":\"sig_x\""));
    assert!(out.contains("\"arguments\":\"{\\\"x\\\":1}\""));
    assert!(out.contains("interaction.completed"));
    assert!(out.contains("\"model\":\"public-model\""));

    // Verify encoded stream parses cleanly as valid SSE frames.
    let mut check_framing = Decoder::new(1024 * 1024);
    let re_events = check_framing.push(out.as_bytes()).unwrap();
    assert!(check_framing.finish().unwrap().is_empty());
    let last: Value = serde_json::from_str(&re_events.last().unwrap().data).unwrap();
    assert_eq!(last["event_type"], "interaction.completed");
    assert_eq!(last["interaction"]["status"], "requires_action");
}

#[test]
fn stream_cross_protocol_with_responses_handles_omitted_id_and_interleaved_steps() {
    let raw_sse = concat!(
        "event: interaction.created\ndata: {\"event_type\":\"interaction.created\",\"interaction\":{\"model\":\"gemini-4-carbon\",\"status\":\"in_progress\"}}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":0,\"step\":{\"type\":\"model_output\",\"content\":[]}}\n\n",
        "event: step.start\ndata: {\"event_type\":\"step.start\",\"index\":1,\"step\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"name\":\"ping\",\"arguments\":{}}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Checking \"}}\n\n",
        "event: step.delta\ndata: {\"event_type\":\"step.delta\",\"index\":1,\"delta\":{\"type\":\"arguments_delta\",\"arguments\":\"{\\\"x\\\":1}\"}}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":0}\n\n",
        "event: step.stop\ndata: {\"event_type\":\"step.stop\",\"index\":1}\n\n",
        "event: interaction.completed\ndata: {\"event_type\":\"interaction.completed\",\"interaction\":{\"model\":\"gemini-4-carbon\",\"status\":\"requires_action\",\"usage\":{\"total_input_tokens\":3,\"total_output_tokens\":4,\"total_tokens\":7}}}\n\n",
    );

    let mut framing = Decoder::new(1024 * 1024);
    let mut events = framing.push(raw_sse.as_bytes()).unwrap();
    events.extend(framing.finish().unwrap());

    let mut dec = interactions::StreamToIr::new();
    let mut enc = responses::StreamFromIr::new("public".into());
    let mut out = String::new();
    for ev in &events {
        for chat_ev in dec.push(ev).unwrap() {
            out.push_str(&enc.push(&chat_ev).unwrap());
        }
    }
    for chat_ev in dec.finish().unwrap() {
        out.push_str(&enc.push(&chat_ev).unwrap());
    }

    let mut check_framing = Decoder::new(1024 * 1024);
    let re_events = check_framing.push(out.as_bytes()).unwrap();
    assert!(check_framing.finish().unwrap().is_empty());
    let first: Value = serde_json::from_str(&re_events.first().unwrap().data).unwrap();
    let last: Value = serde_json::from_str(&re_events.last().unwrap().data).unwrap();
    assert_eq!(first["type"], "response.created");
    assert_eq!(first["response"]["id"], "v1_openlynx");
    assert_eq!(last["type"], "response.completed");
    assert_eq!(last["response"]["id"], "v1_openlynx");
    assert!(out.contains("Checking "));
    assert!(out.contains("ping"));
    assert!(out.contains("\\\"x\\\":1"));
}
