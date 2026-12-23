use super::*;

fn initialize_request(version: u64) -> String {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": version, "clientCapabilities": {} }
    })
    .to_string()
}

#[test]
fn initialize_advertises_manifest_for_v1() {
    let manifest =
        CapabilityManifest::new([Capability::SessionRecovery, Capability::MultimodalInput]);
    let response: Value =
        serde_json::from_str(&handle_acp_initialize(&initialize_request(1), &manifest))
            .unwrap_or(Value::Null);
    assert_eq!(response["result"]["protocolVersion"], 1);
    assert_eq!(response["result"]["agentCapabilities"]["loadSession"], true);
    assert_eq!(
        response["result"]["agentCapabilities"]["promptCapabilities"]["image"],
        true
    );
}

#[test]
fn initialize_rejects_other_protocol_versions() {
    let manifest = CapabilityManifest::new([]);
    let response: Value =
        serde_json::from_str(&handle_acp_initialize(&initialize_request(2), &manifest))
            .unwrap_or(Value::Null);
    assert_eq!(response["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
}

#[test]
fn agent_capabilities_map_conservatively() {
    let caps = json!({
        "loadSession": true,
        "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
        "mcpCapabilities": { "http": true, "sse": true },
        "sessionCapabilities": { "list": {}, "delete": {}, "close": {} }
    });
    let manifest = manifest_from_agent_capabilities(&caps);
    assert!(manifest.supports(Capability::SessionRecovery));
    assert!(manifest.supports(Capability::MultimodalInput));
    // mcpCapabilities / embeddedContext / list must not be over-claimed.
    assert!(!manifest.supports(Capability::RemoteExecution));
    assert!(!manifest.supports(Capability::SessionCreation));
    assert_eq!(manifest.capabilities.len(), 2);
}

#[test]
fn manifest_roundtrips_through_initialize_response() {
    let manifest =
        CapabilityManifest::new([Capability::SessionRecovery, Capability::MultimodalInput]);
    let result = json!({
        "protocolVersion": 1,
        "agentCapabilities": agent_capabilities_from_manifest(&manifest),
        "authMethods": []
    });
    let negotiated = negotiate_initialize_response(&result, &[Capability::MultimodalInput])
        .unwrap_or_else(|_| CapabilityManifest::new([]));
    assert_eq!(negotiated, manifest);
}

#[test]
fn session_lifecycle_new_prompt_cancel_load() {
    let manifest = CapabilityManifest::new([Capability::SessionRecovery]);
    let mut agent = AcpAgent::new(manifest);
    let call = |agent: &mut AcpAgent, line: String| -> Value {
        let last = agent.handle(&line).pop().unwrap_or_default();
        serde_json::from_str(&last).unwrap_or(Value::Null)
    };

    let created = call(
        &mut agent,
        json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}).to_string(),
    );
    let session_id = created["result"]["sessionId"].as_str().unwrap_or_default();
    assert_eq!(session_id, "axvora-session-1");

    // Prompt execution emits a chunk notification before the result.
    let lines = agent.handle(
        &json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":session_id,"prompt":[{"type":"text","text":"What is 2+2?"}]}}).to_string(),
    );
    assert_eq!(lines.len(), 2, "chunk notification + result: {lines:?}");
    let chunk: Value = serde_json::from_str(&lines[0]).unwrap_or(Value::Null);
    assert_eq!(chunk["method"], "session/update");
    assert_eq!(
        chunk["params"]["update"]["sessionUpdate"],
        "agent_message_chunk"
    );
    assert_eq!(
        chunk["params"]["update"]["content"]["text"],
        "axvora-echo: What is 2+2?"
    );
    let prompted: Value = serde_json::from_str(&lines[1]).unwrap_or(Value::Null);
    assert_eq!(prompted["result"]["stopReason"], "end_turn");

    // Cancel is a notification: no output lines, next prompt cancelled.
    assert!(
        agent
            .handle(
                &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session_id}})
                    .to_string()
            )
            .is_empty()
    );
    let after_cancel = call(
        &mut agent,
        json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":session_id,"prompt":[]}}).to_string(),
    );
    assert_eq!(after_cancel["result"]["stopReason"], "cancelled");

    let loaded = call(
        &mut agent,
        json!({"jsonrpc":"2.0","id":4,"method":"session/load","params":{"sessionId":session_id,"cwd":"/tmp","mcpServers":[]}}).to_string(),
    );
    assert_eq!(loaded["result"], json!({}));

    let unknown = call(
        &mut agent,
        json!({"jsonrpc":"2.0","id":5,"method":"session/prompt","params":{"sessionId":"nope","prompt":[]}}).to_string(),
    );
    assert_eq!(unknown["error"]["code"], INVALID_PARAMS);
}

#[test]
fn negotiate_rejects_missing_capability() {
    let result = json!({
        "protocolVersion": 1,
        "agentCapabilities": { "loadSession": true },
        "authMethods": []
    });
    let error = negotiate_initialize_response(&result, &[Capability::ToolCalling])
        .err()
        .unwrap_or_default();
    assert!(error.contains("ToolCalling"), "{error}");
}
