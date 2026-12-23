#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::Duration,
};

use axvora_harness::decision::{
    DecisionError, NoulCriteria, OllamaDecisionClient, OllamaDecisionConfig, SystemOneAnswer,
    SystemOneQuestion, SystemOneRequest, SystemOneResponse,
};
use serde_json::json;
fn request() -> SystemOneRequest {
    SystemOneRequest {
        model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
        state: json!({"task": "review", "complexity": "medium"}),
        questions: BTreeMap::from([
            (
                "route".to_owned(),
                SystemOneQuestion::Choice {
                    instructions: "Which route fits?".to_owned(),
                    criteria: BTreeMap::from([
                        ("deterministic".to_owned(), Some("Rules only".to_owned())),
                        ("review".to_owned(), Some("Requires code review".to_owned())),
                    ]),
                },
            ),
            (
                "sensitive".to_owned(),
                SystemOneQuestion::Noul {
                    instructions: "Does this contain private data?".to_owned(),
                    criteria: Some(NoulCriteria {
                        false_: Some("No private data".to_owned()),
                        true_: Some("Contains private data".to_owned()),
                    }),
                },
            ),
            (
                "risk".to_owned(),
                SystemOneQuestion::Score {
                    instructions: "Score the review risk.".to_owned(),
                    criteria: vec!["low".to_owned(), "medium".to_owned(), "high".to_owned()],
                },
            ),
        ]),
        keep_alive: None,
    }
}

#[test]
fn systemone_request_uses_native_typed_question_schema() {
    let value = serde_json::to_value(request()).expect("serialize request");

    assert_eq!(value["questions"]["route"]["type"], "choice");
    assert_eq!(
        value["questions"]["route"]["criteria"]["review"],
        "Requires code review"
    );
    assert_eq!(value["questions"]["sensitive"]["type"], "noul");
    assert_eq!(value["questions"]["risk"]["type"], "score");
    assert_eq!(value["questions"]["risk"]["criteria"][2], "high");
    assert!(value["questions"]["sensitive"]["criteria"]["true"].is_string());
}

#[test]
fn systemone_response_validates_each_answer_against_its_question() {
    let response: SystemOneResponse = serde_json::from_value(json!({
        "model": "laya:421m-typed-decisions-mlx-fp16",
        "answers": {
            "route": {
                "type": "choice",
                "choice": "review",
                "probabilities": {"deterministic": 0.1, "review": 0.9},
                "confidence": 0.8
            },
            "sensitive": {"type": "noul", "noul": 0.05},
            "risk": {
                "type": "score",
                "score": 1.7,
                "legend": {"0": "low", "1": "medium", "2": "high"},
                "probabilities": {"0": 0.1, "1": 0.1, "2": 0.8},
                "confidence": 0.6
            }
        },
        "usage": {"input_tokens": 84, "output_tokens": 5}
    }))
    .expect("decode response");

    response
        .validate_against(&request())
        .expect("valid response");
    assert!(matches!(
        response.answers["sensitive"],
        SystemOneAnswer::Noul { .. }
    ));
}

#[test]
fn systemone_rejects_answer_keys_that_do_not_match_questions() {
    let response: SystemOneResponse = serde_json::from_value(json!({
        "model": "laya:421m-typed-decisions-mlx-fp16",
        "answers": {
            "unknown": {"type": "noul", "noul": 0.5}
        },
        "usage": {"input_tokens": 10, "output_tokens": 1}
    }))
    .expect("decode response");

    assert!(response.validate_against(&request()).is_err());
}

#[test]
fn systemone_rejects_inconsistent_choice_and_score() {
    let mut invalid_choice: SystemOneResponse = serde_json::from_value(json!({
        "model": "laya:421m-typed-decisions-mlx-fp16",
        "answers": {
            "route": {
                "type": "choice",
                "choice": "deterministic",
                "probabilities": {"deterministic": 0.1, "review": 0.9},
                "confidence": 0.8
            },
            "sensitive": {"type": "noul", "noul": 0.05},
            "risk": {
                "type": "score",
                "score": 1.7,
                "legend": {"0": "low", "1": "medium", "2": "high"},
                "probabilities": {"0": 0.1, "1": 0.1, "2": 0.8},
                "confidence": 0.6
            }
        },
        "usage": {"input_tokens": 84, "output_tokens": 5}
    }))
    .expect("decode response");
    assert!(invalid_choice.validate_against(&request()).is_err());

    if let SystemOneAnswer::Choice { choice, .. } = invalid_choice.answers.get_mut("route").unwrap()
    {
        *choice = "review".to_owned();
    }
    if let SystemOneAnswer::Score { score, .. } = invalid_choice.answers.get_mut("risk").unwrap() {
        *score = 1.8;
    }
    assert!(invalid_choice.validate_against(&request()).is_err());

    if let SystemOneAnswer::Score { score, .. } = invalid_choice.answers.get_mut("risk").unwrap() {
        *score = 1.7;
    }
    assert!(invalid_choice.validate_against(&request()).is_ok());
}

#[test]
fn systemone_rejects_mismatched_answer_kind_and_invalid_confidence() {
    let mut response: SystemOneResponse = serde_json::from_value(json!({
        "model": "laya:421m-typed-decisions-mlx-fp16",
        "answers": {
            "route": {
                "type": "choice",
                "choice": "review",
                "probabilities": {"deterministic": 0.1, "review": 0.9},
                "confidence": 1.5
            },
            "sensitive": {"type": "noul", "noul": 0.05},
            "risk": {
                "type": "score",
                "score": 1.8,
                "legend": {"0": "low", "1": "medium", "2": "high"},
                "probabilities": {"0": 0.1, "1": 0.1, "2": 0.8},
                "confidence": 0.6
            }
        },
        "usage": {"input_tokens": 84, "output_tokens": 5}
    }))
    .expect("decode response");

    response
        .answers
        .insert("risk".to_owned(), SystemOneAnswer::Noul { noul: 0.5 });

    assert!(response.validate_against(&request()).is_err());
}

#[test]
fn systemone_validates_request_bounds_and_names() {
    let mut request = request();
    request.questions.insert(
        "invalid name".to_owned(),
        SystemOneQuestion::Noul {
            instructions: "Question?".to_owned(),
            criteria: None,
        },
    );

    assert!(request.validate().is_err());
}

#[test]
fn systemone_rejects_cloud_models_and_excessive_choice_criteria() {
    let mut cloud_model = request();
    cloud_model.model = "clef:cloud".to_owned();
    assert_eq!(
        cloud_model.validate(),
        Err(DecisionError::CloudModelNotAllowed)
    );

    let mut excessive_choices = request();
    excessive_choices.questions.insert(
        "large_choice".to_owned(),
        SystemOneQuestion::Choice {
            instructions: "Choose one option.".to_owned(),
            criteria: (0..27)
                .map(|index| (format!("option_{index}"), None))
                .collect(),
        },
    );
    assert_eq!(
        excessive_choices.validate(),
        Err(DecisionError::InvalidQuestion)
    );
}

#[test]
fn systemone_rejects_invalid_state_and_keep_alive_wire_types() {
    let mut invalid_state = request();
    invalid_state.state = json!(true);
    assert!(invalid_state.validate().is_err());

    let mut invalid_keep_alive = request();
    invalid_keep_alive.keep_alive = Some(json!(true));
    assert!(invalid_keep_alive.validate().is_err());

    for keep_alive in [json!(0), json!("5m")] {
        let mut valid = request();
        valid.keep_alive = Some(keep_alive);
        assert!(valid.validate().is_ok());
    }
}

#[test]
fn ollama_decision_client_posts_native_json_and_keeps_usage_metadata() {
    let response_body = r#"{"model":"laya:421m-typed-decisions-mlx-fp16","answers":{"route":{"type":"choice","choice":"review","probabilities":{"deterministic":0.1,"review":0.9},"confidence":0.8},"sensitive":{"type":"noul","noul":0.05},"risk":{"type":"score","score":1.7,"legend":{"0":"low","1":"medium","2":"high"},"probabilities":{"0":0.1,"1":0.1,"2":0.8},"confidence":0.6}},"usage":{"input_tokens":84,"output_tokens":5}}"#;
    let (endpoint, request_rx) = mock_server(response_body, 200);
    let config = OllamaDecisionConfig::default()
        .with_endpoint(endpoint)
        .with_timeout(Duration::from_secs(2));
    let client = OllamaDecisionClient::new(config).expect("valid client config");

    let response = client.decide(&request()).expect("decision response");
    let wire_request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");

    assert!(wire_request.starts_with("POST /v1/systemone HTTP/1.1"));
    let body = wire_request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .expect("HTTP request body");
    let body: serde_json::Value = serde_json::from_str(body).expect("valid request JSON");
    assert_eq!(body["questions"]["sensitive"]["type"], "noul");
    assert_eq!(response.usage.input_tokens, 84);
    assert_eq!(response.usage.output_tokens, 5);
}

#[test]
fn ollama_decision_client_restricts_endpoint_to_loopback() {
    let config = OllamaDecisionConfig::default().with_endpoint("http://example.com:11434");

    assert!(OllamaDecisionClient::new(config).is_err());
}

#[test]
fn unsloth_decision_uses_validated_chat_output_with_shared_alias() {
    use axvora_harness::decision::{
        ConfidenceProvenance, DecisionBackend, DecisionClient, DecisionConfig,
    };

    let response_body = r#"{"choices":[{"message":{"content":"{\"answers\":{\"route\":{\"type\":\"choice\",\"choice\":\"review\",\"probabilities\":{\"deterministic\":0.1,\"review\":0.9},\"confidence\":0.8},\"sensitive\":{\"type\":\"noul\",\"noul\":0.1},\"risk\":{\"type\":\"score\",\"score\":1.2,\"legend\":{\"0\":\"low\",\"1\":\"medium\",\"2\":\"high\"},\"probabilities\":{\"0\":0.2,\"1\":0.4,\"2\":0.4},\"confidence\":0.7}}}"}}],"usage":{"prompt_tokens":80,"completion_tokens":20}}"#;
    let (endpoint, request_rx) = mock_server(response_body, 200);
    let client = DecisionClient::new(
        DecisionConfig::default()
            .with_backend(DecisionBackend::Unsloth)
            .with_endpoint(endpoint)
            .with_api_key("test-token")
            .with_model_mapping("laya:421m-typed-decisions-mlx-fp16", "local-model"),
    )
    .expect("valid client");
    assert_eq!(
        client.confidence_provenance(),
        ConfidenceProvenance::ModelReported
    );
    let response = client.decide(&request()).expect("validated decision");
    let wire = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire.starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(
        wire.to_ascii_lowercase()
            .contains("authorization: bearer test-token")
    );
    let body = wire
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .expect("request body");
    let body: serde_json::Value = serde_json::from_str(body).expect("request JSON");
    assert_eq!(body["model"], "local-model");
    assert_eq!(response.usage.input_tokens, 80);
    assert_eq!(response.answers.len(), 3);
}

#[test]
fn ollama_decision_client_maps_http_and_malformed_errors() {
    let (endpoint, _request_rx) = mock_server("{}", 500);
    let client = OllamaDecisionClient::new(OllamaDecisionConfig::default().with_endpoint(endpoint))
        .expect("valid client config");
    assert_eq!(
        client.decide(&request()),
        Err(DecisionError::HttpStatus(500))
    );

    let (endpoint, _request_rx) = mock_server("not json", 200);
    let client = OllamaDecisionClient::new(OllamaDecisionConfig::default().with_endpoint(endpoint))
        .expect("valid client config");
    assert_eq!(
        client.decide(&request()),
        Err(DecisionError::InvalidResponse)
    );
}

#[test]
fn ollama_decision_client_times_out() {
    let (endpoint, _request_rx) = mock_server_delayed("{}", 200, Duration::from_millis(300));
    let client = OllamaDecisionClient::new(
        OllamaDecisionConfig::default()
            .with_endpoint(endpoint)
            .with_timeout(Duration::from_millis(50)),
    )
    .expect("valid client config");
    assert_eq!(client.decide(&request()), Err(DecisionError::Transport));
}

fn mock_server(response_body: &'static str, status: u16) -> (String, mpsc::Receiver<String>) {
    mock_server_delayed(response_body, status, Duration::ZERO)
}

fn mock_server_delayed(
    response_body: &'static str,
    status: u16,
    delay: Duration,
) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let address = listener.local_addr().expect("mock server address");
    let (request_tx, request_rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request_bytes = Vec::new();
        let mut chunk = [0_u8; 1024];
        loop {
            let count = stream.read(&mut chunk).expect("read request");
            if count == 0 {
                break;
            }
            request_bytes.extend_from_slice(&chunk[..count]);
            let Some(header_end) = request_bytes
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
            else {
                continue;
            };
            let headers = String::from_utf8_lossy(&request_bytes[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .and_then(|value| value.parse::<usize>().ok())
                })
                .unwrap_or(0);
            if request_bytes.len() >= header_end + 4 + content_length {
                break;
            }
        }
        let request_text = String::from_utf8_lossy(&request_bytes).into_owned();
        let _ = request_tx.send(request_text);
        thread::sleep(delay);
        let status_text = if status == 200 { "OK" } else { "Error" };
        let body = if status == 200 { response_body } else { "{}" };
        // The client may have timed out and closed the connection already.
        let _ = write!(
            stream,
            "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    (format!("http://{address}"), request_rx)
}
