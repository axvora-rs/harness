#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::Duration,
};

use axvora_harness::inference::{
    ChatMessage, ChatRequest, ChatRole, EmbedRequest, GenerateRequest, GenerationOptions,
    InferenceBackend, InferenceClient, InferenceConfig, OllamaClient, OllamaConfig, OllamaError,
    ShowRequest,
};

#[test]
fn unsloth_chat_uses_shared_alias_mapping_and_openai_compatible_contract() {
    let (endpoint, request_rx) = mock_server(
        r#"{"choices":[{"message":{"role":"assistant","content":"READY"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":1}}"#,
        200,
    );
    let client = InferenceClient::new(
        InferenceConfig::default()
            .with_backend(InferenceBackend::Unsloth)
            .with_endpoint(endpoint)
            .with_api_key("test-token")
            .with_model_mapping("assistant-default", "unsloth/llama-3.1-8b"),
    )
    .expect("valid client");
    let response = client
        .chat(&ChatRequest {
            model: "assistant-default".to_owned(),
            messages: vec![ChatMessage {
                role: ChatRole::User,
                content: "Reply READY".to_owned(),
            }],
            options: GenerationOptions::default(),
            stream: false,
        })
        .expect("valid response");
    let wire = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire.starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(
        wire.to_ascii_lowercase()
            .contains("authorization: bearer test-token")
    );
    assert_eq!(request_body(&wire)["model"], "unsloth/llama-3.1-8b");
    assert_eq!(response.model, "assistant-default");
    assert_eq!(response.message.content, "READY");
    assert_eq!(response.prompt_eval_count, Some(12));
}

#[test]
fn ollama_chat_posts_bounded_non_streaming_request_and_keeps_usage() {
    let response_body = r#"{"model":"lfm2.5:8b","message":{"role":"assistant","content":"READY"},"done":true,"prompt_eval_count":15,"eval_count":1,"total_duration":1234,"load_duration":200}"#;
    let (endpoint, request_rx) = mock_server(response_body, 200);
    let client = OllamaClient::new(
        OllamaConfig::default()
            .with_endpoint(endpoint)
            .with_timeout(Duration::from_secs(2)),
    )
    .expect("valid client");
    let response = client
        .chat(&ChatRequest {
            model: "lfm2.5:8b".to_owned(),
            messages: vec![ChatMessage {
                role: ChatRole::User,
                content: "Reply with READY".to_owned(),
            }],
            options: GenerationOptions::default(),
            stream: false,
        })
        .expect("valid response");

    let wire_request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire_request.starts_with("POST /api/chat HTTP/1.1"));
    let body = request_body(&wire_request);
    assert_eq!(body["stream"], false);
    assert_eq!(body["options"]["num_predict"], 1024);
    assert_eq!(response.message.content, "READY");
    assert_eq!(response.prompt_eval_count, Some(15));
    assert_eq!(response.eval_count, Some(1));
}

#[test]
fn ollama_generate_posts_bounded_non_streaming_request_and_keeps_usage() {
    let response_body = r#"{"model":"lfm2.5:8b","response":"Findings: none.","done":true,"prompt_eval_count":21,"eval_count":3,"total_duration":5678,"load_duration":300}"#;
    let (endpoint, request_rx) = mock_server(response_body, 200);
    let client = OllamaClient::new(
        OllamaConfig::default()
            .with_endpoint(endpoint)
            .with_timeout(Duration::from_secs(2)),
    )
    .expect("valid client");
    let response = client
        .generate(&GenerateRequest {
            model: "lfm2.5:8b".to_owned(),
            prompt: "Review this synthetic diagnostic.".to_owned(),
            options: GenerationOptions {
                num_predict: 64,
                temperature: Some(0.0),
            },
            stream: false,
        })
        .expect("valid response");

    let wire_request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire_request.starts_with("POST /api/generate HTTP/1.1"));
    let body = request_body(&wire_request);
    assert_eq!(body["stream"], false);
    assert_eq!(body["options"]["num_predict"], 64);
    assert_eq!(response.response, "Findings: none.");
    assert_eq!(response.prompt_eval_count, Some(21));
    assert_eq!(response.eval_count, Some(3));
}

#[test]
fn ollama_rejects_streaming_and_truncating_requests() {
    let client = OllamaClient::new(OllamaConfig::default()).expect("valid client");
    let chat = ChatRequest {
        model: "lfm2.5:8b".to_owned(),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: "hello".to_owned(),
        }],
        options: GenerationOptions::default(),
        stream: true,
    };
    let generate = GenerateRequest {
        model: "lfm2.5:8b".to_owned(),
        prompt: "hello".to_owned(),
        options: GenerationOptions::default(),
        stream: true,
    };
    let embed = EmbedRequest {
        model: "qwen3-embedding:4b".to_owned(),
        input: vec!["hello".to_owned()],
        truncate: true,
    };

    assert_eq!(client.chat(&chat), Err(OllamaError::InvalidRequest));
    assert_eq!(client.generate(&generate), Err(OllamaError::InvalidRequest));
    assert_eq!(client.embed(&embed), Err(OllamaError::InvalidRequest));
}

#[test]
fn ollama_rejects_cloud_model_ids_for_local_api_calls() {
    let client = OllamaClient::new(OllamaConfig::default()).expect("valid client");
    assert!(matches!(
        client.show(&ShowRequest {
            model: "gemma4:cloud".to_owned(),
            verbose: None,
        }),
        Err(OllamaError::CloudModelNotAllowed)
    ));
}

#[test]
fn ollama_embed_checks_vector_count_and_uses_truncate_false() {
    let (endpoint, request_rx) = mock_server(
        r#"{"model":"qwen3-embedding:4b","embeddings":[[0.1,0.2],[0.3,0.4]],"prompt_eval_count":4,"total_duration":50}"#,
        200,
    );
    let client =
        OllamaClient::new(OllamaConfig::default().with_endpoint(endpoint)).expect("valid client");
    let response = client
        .embed(&EmbedRequest {
            model: "qwen3-embedding:4b".to_owned(),
            input: vec!["one".to_owned(), "two".to_owned()],
            truncate: false,
        })
        .expect("valid response");

    let wire_request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire_request.starts_with("POST /api/embed HTTP/1.1"));
    assert_eq!(request_body(&wire_request)["truncate"], false);
    assert_eq!(response.embeddings.len(), 2);
    assert_eq!(response.embeddings[0].len(), 2);
}

#[test]
fn ollama_show_posts_typed_metadata_request() {
    let (endpoint, request_rx) = mock_server(
        r#"{"details":{"family":"laya"},"model_info":{"laya.context_length":1024},"capabilities":["decision"],"license":"Apache-2.0","requires":"0.40.0"}"#,
        200,
    );
    let client =
        OllamaClient::new(OllamaConfig::default().with_endpoint(endpoint)).expect("valid client");
    let response = client
        .show(&ShowRequest {
            model: "laya".to_owned(),
            verbose: Some(true),
        })
        .expect("valid response");

    let wire_request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wire request");
    assert!(wire_request.starts_with("POST /api/show HTTP/1.1"));
    assert_eq!(request_body(&wire_request)["verbose"], true);
    assert_eq!(response.capabilities, ["decision"]);
    assert_eq!(response.model_info["laya.context_length"], 1024);
    assert_eq!(response.requires.as_deref(), Some("0.40.0"));
}

#[test]
fn ollama_does_not_follow_redirects_from_loopback() {
    let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect target");
    let target_address = target_listener.local_addr().expect("target address");
    target_listener
        .set_nonblocking(true)
        .expect("nonblocking target listener");
    let (redirect_tx, redirect_rx) = mpsc::channel();
    thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_millis(300);
        while std::time::Instant::now() < deadline {
            match target_listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = redirect_tx.send(true);
                    let body = r#"{"models":[]}"#;
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    return;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        }
        let _ = redirect_tx.send(false);
    });

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect server");
    let address = listener.local_addr().expect("redirect server address");
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept redirect request");
        let mut request_bytes = [0_u8; 1024];
        let _ = stream.read(&mut request_bytes);
        let body = "{}";
        write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: http://{target_address}/api/ps\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("write redirect response");
    });

    let client =
        OllamaClient::new(OllamaConfig::default().with_endpoint(format!("http://{address}")))
            .expect("valid loopback client");
    assert!(client.running_models().is_err());
    assert!(
        !redirect_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("redirect probe result")
    );
}

#[test]
fn ollama_rejects_non_loopback_and_over_limit_client_settings() {
    assert!(matches!(
        OllamaClient::new(OllamaConfig::default().with_endpoint("http://example.com:11434")),
        Err(OllamaError::InvalidClientConfig)
    ));
    assert!(matches!(
        OllamaClient::new(OllamaConfig::default().with_max_response_bytes(33 * 1024 * 1024)),
        Err(OllamaError::InvalidClientConfig)
    ));
}

#[test]
#[ignore = "requires local Ollama with Laya, LFM2.5, and Qwen3 Embedding installed"]
fn ollama_live_native_endpoints_smoke() {
    let client = OllamaClient::new(OllamaConfig::default()).expect("local Ollama client");
    let show = client
        .show(&ShowRequest {
            model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
            verbose: Some(false),
        })
        .expect("Ollama /api/show");
    assert!(show.capabilities.iter().any(|value| value == "decision"));

    let chat = client
        .chat(&ChatRequest {
            model: "lfm2.5:8b".to_owned(),
            messages: vec![ChatMessage {
                role: ChatRole::User,
                content: "Reply with one word: READY.".to_owned(),
            }],
            options: GenerationOptions {
                num_predict: 16,
                temperature: Some(0.0),
            },
            stream: false,
        })
        .expect("Ollama /api/chat");
    assert!(chat.done);
    assert!(chat.eval_count.is_some());

    let generated = client
        .generate(&GenerateRequest {
            model: "lfm2.5:8b".to_owned(),
            prompt: "Return the word READY.".to_owned(),
            options: GenerationOptions {
                num_predict: 16,
                temperature: Some(0.0),
            },
            stream: false,
        })
        .expect("Ollama /api/generate");
    assert!(generated.done);
    assert!(generated.eval_count.is_some());

    let embeddings = client
        .embed(&EmbedRequest {
            model: "qwen3-embedding:4b".to_owned(),
            input: vec!["synthetic Rust API review".to_owned()],
            truncate: false,
        })
        .expect("Ollama /api/embed");
    assert_eq!(embeddings.embeddings.len(), 1);
    assert!(!embeddings.embeddings[0].is_empty());

    let running = client.running_models().expect("Ollama /api/ps");
    assert!(!running.models.is_empty());
}

fn request_body(request: &str) -> serde_json::Value {
    let (_, body) = request.split_once("\r\n\r\n").expect("HTTP body");
    serde_json::from_str(body).expect("valid request JSON")
}

fn mock_server(response_body: &'static str, status: u16) -> (String, mpsc::Receiver<String>) {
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
        let status_text = if status == 200 { "OK" } else { "Error" };
        let body = if status == 200 { response_body } else { "{}" };
        write!(
            stream,
            "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("write response");
    });
    (format!("http://{address}"), request_rx)
}
