use super::*;

fn initialize_request(version: &str) -> String {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "0" }
        }
    })
    .to_string()
}

#[test]
fn initialize_echoes_supported_version_and_advertises_manifest() {
    let manifest = CapabilityManifest::new([Capability::ToolCalling]);
    let response: Value = serde_json::from_str(&handle_mcp_initialize(
        &initialize_request("2025-06-18"),
        &manifest,
    ))
    .unwrap_or(Value::Null);
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
    assert!(response["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn initialize_rejects_unsupported_version() {
    let manifest = CapabilityManifest::new([]);
    let response: Value = serde_json::from_str(&handle_mcp_initialize(
        &initialize_request("1999-01-01"),
        &manifest,
    ))
    .unwrap_or(Value::Null);
    assert_eq!(response["error"]["code"], UNSUPPORTED_VERSION);
}

#[test]
fn server_capabilities_map_conservatively() {
    let caps = json!({
        "tools": {},
        "resources": {},
        "prompts": {},
        "logging": {},
        "extensions": {
            "io.modelcontextprotocol/tasks": {},
            "axvora/cancellation": {},
            "axvora/not_a_capability": {},
            "example.com/unknown": {}
        }
    });
    let manifest = manifest_from_server_capabilities(&caps);
    assert!(manifest.supports(Capability::ToolCalling));
    assert!(manifest.supports(Capability::Checkpointing));
    assert!(manifest.supports(Capability::Cancellation));
    // resources/prompts/logging must not be over-claimed.
    assert!(!manifest.supports(Capability::FilesystemAccess));
    assert!(!manifest.supports(Capability::StructuredOutput));
    assert_eq!(manifest.capabilities.len(), 3);
}

#[test]
fn manifest_roundtrips_through_initialize_result() {
    let manifest = CapabilityManifest::new([
        Capability::ToolCalling,
        Capability::Checkpointing,
        Capability::Cancellation,
    ]);
    let result = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": server_capabilities_from_manifest(&manifest),
        "serverInfo": { "name": "axvora-harness", "version": "0" }
    });
    let negotiated = negotiate_initialize_result(&result, &[Capability::Cancellation])
        .unwrap_or_else(|_| CapabilityManifest::new([]));
    assert_eq!(negotiated, manifest);
}

#[test]
fn message_dispatch_handles_ping_tools_list_and_notifications() {
    let manifest = CapabilityManifest::new([]);
    let ping: Value = serde_json::from_str(
        &handle_mcp_message(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#, &manifest)
            .unwrap_or_default(),
    )
    .unwrap_or(Value::Null);
    assert_eq!(ping["result"], json!({}));
    assert_eq!(ping["id"], 9);

    let tools: Value = serde_json::from_str(
        &handle_mcp_message(
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/list"}"#,
            &manifest,
        )
        .unwrap_or_default(),
    )
    .unwrap_or(Value::Null);
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|tool| tool.get("name").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        names,
        [
            "axvora_echo",
            "axvora_capabilities",
            "axvora_eco_status",
            "axvora_eco_register",
            "axvora_eco_send",
            "axvora_eco_inbox",
            "axvora_eco_ack",
            "axvora_eco_claim",
            "axvora_eco_release",
            "axvora_eco_board",
            "axvora_eco_board_post",
            "axvora_eco_notify_contract",
        ]
    );

    // Notifications are never answered; unknown requests are explicit.
    assert!(
        handle_mcp_message(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &manifest
        )
        .is_none()
    );
    let unknown: Value = serde_json::from_str(
        &handle_mcp_message(
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#,
            &manifest,
        )
        .unwrap_or_default(),
    )
    .unwrap_or(Value::Null);
    assert_eq!(unknown["error"]["code"], INVALID_PARAMS);
}

#[test]
fn tools_call_executes_builtin_tools() {
    let manifest = CapabilityManifest::new([Capability::ToolCalling]);
    let call = |line: &str| -> Value {
        serde_json::from_str(&handle_mcp_message(line, &manifest).unwrap_or_default())
            .unwrap_or(Value::Null)
    };

    let echo = call(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"axvora_echo","arguments":{"message":"hello axvora"}}}"#,
    );
    assert_eq!(echo["result"]["content"][0]["text"], "hello axvora");
    assert_eq!(echo["result"]["structuredContent"]["echo"], "hello axvora");
    assert_eq!(echo["result"]["isError"], false);

    let missing = call(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"axvora_echo","arguments":{}}}"#,
    );
    assert_eq!(missing["result"]["isError"], true);

    let caps = call(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"axvora_capabilities","arguments":{}}}"#,
    );
    assert_eq!(
        caps["result"]["structuredContent"]["capabilities"],
        json!(["tool_calling"])
    );
    assert_eq!(caps["result"]["content"][0]["text"], "tool_calling");
}

/// Real `InitializeResult` captured from the rmcp conformance server
/// (v3.15.0, Streamable HTTP, 2026-12-15): protocol 2025-06-18,
/// tools/prompts/resources/logging + tasks & skills extensions.
#[test]
fn negotiates_against_real_rmcp_initialize_result() {
    let result: Value = serde_json::from_str(include_str!(
        "../tests/fixtures/rmcp_initialize_result.json"
    ))
    .unwrap_or(Value::Null);
    let manifest = negotiate_initialize_result(
        &result,
        &[Capability::ToolCalling, Capability::Checkpointing],
    )
    .unwrap_or_else(|_| CapabilityManifest::new([]));
    assert!(manifest.supports(Capability::ToolCalling));
    assert!(manifest.supports(Capability::Checkpointing));
    // resources/prompts/logging/skills must not be over-claimed.
    assert!(!manifest.supports(Capability::FilesystemAccess));
}

/// Real `tools/list` result from the same rmcp conformance server.
#[test]
fn parses_real_rmcp_tools_list_shape() {
    let result: Value = serde_json::from_str(include_str!(
        "../tests/fixtures/rmcp_tools_list_result.json"
    ))
    .unwrap_or(Value::Null);
    let tools = result
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(tools.len(), 35);
    assert!(
        tools.iter().all(|tool| tool
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.is_empty())
            && tool.get("inputSchema").is_some()),
        "every rmcp tool carries name + inputSchema"
    );
}

#[test]
fn negotiate_initialize_result_rejects_missing_capability() {
    let result = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "x", "version": "0" }
    });
    let error = negotiate_initialize_result(&result, &[Capability::FilesystemAccess])
        .err()
        .unwrap_or_default();
    assert!(error.contains("FilesystemAccess"), "{error}");
}
