use openlynx_codec::decision::DecisionFormat;
use serde_json::{Value, json};

const FORMATS: [DecisionFormat; 3] = [
    DecisionFormat::SystemOne,
    DecisionFormat::Decisions,
    DecisionFormat::GeminiDecisions,
];

fn cross_protocol_request(format: DecisionFormat) -> Value {
    match format {
        DecisionFormat::SystemOne => json!({
            "model": "public-decision",
            "state": "Review this ticket.",
            "questions": {
                "is_urgent": {
                    "type": "noul",
                    "instructions": "Is the ticket urgent?"
                },
                "route": {
                    "type": "choice",
                    "instructions": "Select team",
                    "criteria": {
                        "billing": null,
                        "infra": null
                    }
                },
                "severity": {
                    "type": "score",
                    "instructions": "Rate severity",
                    "criteria": ["low", "high"]
                }
            }
        }),
        DecisionFormat::Decisions => json!({
            "model": "public-decision",
            "input": "Review this ticket.",
            "questions": [
                {
                    "type": "predicate",
                    "name": "is_urgent",
                    "instructions": "Is the ticket urgent?"
                },
                {
                    "type": "choice",
                    "name": "route",
                    "instructions": "Select team",
                    "choices": [
                        {"value": "billing"},
                        {"value": "infra"}
                    ]
                },
                {
                    "type": "score",
                    "name": "severity",
                    "instructions": "Rate severity",
                    "levels": [
                        {"label": "0", "description": "low"},
                        {"label": "1", "description": "high"}
                    ]
                }
            ]
        }),
        DecisionFormat::GeminiDecisions => json!({
            "model": "public-decision",
            "input": "Review this ticket.",
            "questions": {
                "is_urgent": {
                    "type": "noul",
                    "instructions": "Is the ticket urgent?"
                },
                "route": {
                    "type": "choice",
                    "instructions": "Select team",
                    "criteria": {
                        "billing": null,
                        "infra": null
                    }
                },
                "severity": {
                    "type": "score",
                    "instructions": "Rate severity",
                    "criteria": ["low", "high"]
                }
            }
        }),
    }
}

fn cross_protocol_response(format: DecisionFormat) -> Value {
    match format {
        DecisionFormat::SystemOne => json!({
            "model": "internal-decision",
            "answers": {
                "is_urgent": {
                    "type": "noul",
                    "noul": 0.9
                },
                "route": {
                    "type": "choice",
                    "choice": "infra",
                    "probabilities": {"billing": 0.2, "infra": 0.8}
                },
                "severity": {
                    "type": "score",
                    "score": 2.0,
                    "probabilities": {"1": 0.25, "2": 0.75}
                }
            },
            "usage": {"input_tokens": 11, "output_tokens": 0}
        }),
        DecisionFormat::Decisions => json!({
            "object": "decision",
            "model": "internal-decision",
            "answers": [
                {
                    "type": "predicate",
                    "name": "is_urgent",
                    "probability": 0.9
                },
                {
                    "type": "choice",
                    "name": "route",
                    "choice": "infra",
                    "confidence": 0.8,
                    "probabilities": [
                        {"value": "billing", "probability": 0.2},
                        {"value": "infra", "probability": 0.8}
                    ]
                },
                {
                    "type": "score",
                    "name": "severity",
                    "score": 2.0,
                    "confidence": 0.75,
                    "probabilities": [
                        {"value": 1, "label": "1", "probability": 0.25},
                        {"value": 2, "label": "2", "probability": 0.75}
                    ]
                }
            ],
            "usage": {
                "input_tokens": 11,
                "input_tokens_details": {"cached_tokens": 0, "cache_write_tokens": 0},
                "output_tokens": 0,
                "output_tokens_details": {"reasoning_tokens": 0},
                "total_tokens": 11
            }
        }),
        DecisionFormat::GeminiDecisions => json!({
            "answers": {
                "is_urgent": {
                    "type": "noul",
                    "noul": 0.9,
                    "confidence": 0.9
                },
                "route": {
                    "type": "choice",
                    "choice": "infra",
                    "probabilities": {"billing": 0.2, "infra": 0.8},
                    "confidence": 0.8
                },
                "severity": {
                    "type": "score",
                    "score": 2.0,
                    "probabilities": {"1": 0.25, "2": 0.75},
                    "confidence": 0.75
                }
            },
            "usage": {"total_input_tokens": 11, "total_output_tokens": 0, "total_tokens": 11}
        }),
    }
}

#[test]
fn decision_3x3_requests_and_responses_convert_cleanly() {
    for src in FORMATS {
        let ir_req = src
            .codec()
            .request_to_ir(cross_protocol_request(src))
            .unwrap();
        let ir_resp = src
            .codec()
            .response_to_ir(cross_protocol_response(src))
            .unwrap();
        assert_eq!(ir_req.questions.len(), 3);
        assert_eq!(ir_resp.answers.len(), 3);
        let usage = ir_resp.usage.as_ref().unwrap();
        assert_eq!(usage.prompt_tokens, 11);
        assert_eq!(usage.completion_tokens, 0);
        assert_eq!(usage.total_tokens, 11);

        for dst in FORMATS {
            let encoded_req = dst.codec().request_from_ir(&ir_req).unwrap();
            let decoded_again_req = dst.codec().request_to_ir(encoded_req).unwrap();
            assert_eq!(decoded_again_req.questions.len(), 3);

            let encoded_resp = dst.codec().response_from_ir(&ir_resp).unwrap();
            let decoded_again_resp = dst.codec().response_to_ir(encoded_resp).unwrap();
            assert_eq!(decoded_again_resp.answers.len(), 3);
        }
    }
}

#[test]
fn structured_json_and_image_data_urls_convert_across_formats() {
    let sys_json = json!({
        "model": "m",
        "state": {"order": 42, "vip": true},
        "questions": {"ok": {"type": "noul", "instructions": "Approve?"}}
    });
    let ir_json = DecisionFormat::SystemOne
        .codec()
        .request_to_ir(sys_json)
        .unwrap();
    let openai_json = DecisionFormat::Decisions
        .codec()
        .request_from_ir(&ir_json)
        .unwrap();
    assert_eq!(openai_json["input"][0]["content"][0]["type"], "input_json");
    assert_eq!(
        openai_json["input"][0]["content"][0]["data"],
        json!({"order": 42, "vip": true})
    );
    let gemini_json = DecisionFormat::GeminiDecisions
        .codec()
        .request_from_ir(&ir_json)
        .unwrap();
    let serialized = gemini_json["input"].to_string();
    assert!(serialized.contains("order") && serialized.contains("42"));

    let openai_img = json!({
        "model": "m",
        "input": [{
            "role": "user",
            "content": [
                {"type": "input_text", "text": "Inspect"},
                {"type": "input_image", "image_url": "data:image/png;base64,AAAA"}
            ]
        }],
        "questions": [{"type": "predicate", "name": "ok", "instructions": "Clear?"}]
    });
    let ir_img = DecisionFormat::Decisions
        .codec()
        .request_to_ir(openai_img)
        .unwrap();
    let gemini_img = DecisionFormat::GeminiDecisions
        .codec()
        .request_from_ir(&ir_img)
        .unwrap();
    assert_eq!(gemini_img["input"][1]["type"], "image");
    assert_eq!(gemini_img["input"][1]["mime_type"], "image/png");
    assert_eq!(gemini_img["input"][1]["data"], "AAAA");
}

#[test]
fn decision_codecs_reject_unrepresentable_features() {
    // Box question only supported on SystemOne
    let sys_box = json!({
        "model": "m",
        "state": "Where is the button?",
        "questions": {"btn": {"type": "box", "instructions": "Locate button"}}
    });
    let ir_box = DecisionFormat::SystemOne
        .codec()
        .request_to_ir(sys_box)
        .unwrap();
    assert!(
        DecisionFormat::Decisions
            .codec()
            .request_from_ir(&ir_box)
            .is_err()
    );
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .request_from_ir(&ir_box)
            .is_err()
    );

    // Box answer only supported on SystemOne
    let sys_box_resp = json!({
        "model": "m",
        "answers": {"btn": {"type": "box", "box": {"top": 10.0, "bottom": 30.0, "left": 20.0, "right": 40.0}}}
    });
    let ir_box_resp = DecisionFormat::SystemOne
        .codec()
        .response_to_ir(sys_box_resp)
        .unwrap();
    assert!(
        DecisionFormat::Decisions
            .codec()
            .response_from_ir(&ir_box_resp)
            .is_err()
    );
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .response_from_ir(&ir_box_resp)
            .is_err()
    );

    // > 10 score levels rejected by SystemOne
    let levels: Vec<Value> = (0..11)
        .map(|i| json!({"label": i.to_string(), "description": format!("L{i}")}))
        .collect();
    let big_score = json!({
        "model": "m",
        "input": "rate",
        "questions": [{"type": "score", "name": "s", "instructions": "Rate", "levels": levels}]
    });
    let ir_big_score = DecisionFormat::Decisions
        .codec()
        .request_to_ir(big_score)
        .unwrap();
    assert!(
        DecisionFormat::SystemOne
            .codec()
            .request_from_ir(&ir_big_score)
            .is_err()
    );

    // < 2 choice options or missing instructions rejected by GeminiDecisions
    let one_choice = json!({
        "model": "m",
        "state": "pick",
        "questions": {"c": {"type": "choice", "instructions": "Pick", "criteria": {"only": null}}}
    });
    let ir_one_choice = DecisionFormat::SystemOne
        .codec()
        .request_to_ir(one_choice)
        .unwrap();
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .request_from_ir(&ir_one_choice)
            .is_err()
    );

    let no_instructions = json!({
        "model": "m",
        "state": "check",
        "questions": {"b": {"type": "noul"}}
    });
    let ir_no_instr = DecisionFormat::SystemOne
        .codec()
        .request_to_ir(no_instructions)
        .unwrap();
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .request_from_ir(&ir_no_instr)
            .is_err()
    );

    // Noul true/false criteria rejected by OpenAI Decisions predicate
    let noul_criteria = json!({
        "model": "m",
        "input": "check",
        "questions": {
            "b": {
                "type": "noul",
                "instructions": "Is it ok?",
                "criteria": {"true_description": "yes", "false_description": "no"}
            }
        }
    });
    let ir_noul_criteria = DecisionFormat::GeminiDecisions
        .codec()
        .request_to_ir(noul_criteria)
        .unwrap();
    assert!(
        DecisionFormat::Decisions
            .codec()
            .request_from_ir(&ir_noul_criteria)
            .is_err()
    );

    // OpenAI safety_identifier, prompt_cache_key, and image.detail rejected by non-OpenAI targets
    let openai_opts = json!({
        "model": "m",
        "input": [{
            "role": "user",
            "content": [{"type": "input_image", "image_url": "data:image/png;base64,AAAA", "detail": "high"}]
        }],
        "questions": [{"type": "predicate", "name": "ok", "instructions": "Clear?"}],
        "safety_identifier": "user-123",
        "prompt_cache_key": "cache-1"
    });
    let ir_openai_opts = DecisionFormat::Decisions
        .codec()
        .request_to_ir(openai_opts)
        .unwrap();
    assert!(
        DecisionFormat::SystemOne
            .codec()
            .request_from_ir(&ir_openai_opts)
            .is_err()
    );
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .request_from_ir(&ir_openai_opts)
            .is_err()
    );

    // Refusal answer and Gemini prompt_feedback.block_reason rejected in IR
    let refusal = json!({
        "object": "decision",
        "model": "m",
        "answers": [{"type": "refusal", "name": "ok"}]
    });
    assert!(
        DecisionFormat::Decisions
            .codec()
            .response_to_ir(refusal)
            .is_err()
    );

    let blocked = json!({
        "prompt_feedback": {"block_reason": "SAFETY"}
    });
    assert!(
        DecisionFormat::GeminiDecisions
            .codec()
            .response_to_ir(blocked)
            .is_err()
    );
}
