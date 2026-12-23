use super::*;

fn rpc(plugin: &mut StdioPlugin, request: &str) -> serde_json::Value {
    let line = plugin.request(request).expect("rpc response");
    serde_json::from_str(&line).expect("json response")
}

#[test]
fn mcp_stdio_initialize_ping_and_tools_list() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp_server.py");
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("utf-8")],
        None,
        Duration::from_secs(5),
    )
    .expect("mcp reference server spawns");

    let init = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"axvora-test","version":"0"}}}"#,
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["capabilities"]["tools"].is_object());

    // Client-side manifest mapping agrees with the negotiated server.
    #[cfg(feature = "mcp")]
    {
        let manifest = axvora_harness::mcp::negotiate_initialize_result(
            &init["result"],
            &[axvora_harness::contracts::Capability::ToolCalling],
        )
        .expect("tools capability negotiates");
        assert!(manifest.supports(axvora_harness::contracts::Capability::ToolCalling));
    }

    let ping = rpc(&mut plugin, r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#);
    assert_eq!(ping["result"], serde_json::json!({}));

    let tools = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#,
    );
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|tool| tool.get("name").and_then(serde_json::Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(names, ["axvora_echo", "axvora_capabilities"]);

    let echo = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"axvora_echo","arguments":{"message":"stdio-roundtrip"}}}"#,
    );
    assert_eq!(echo["result"]["content"][0]["text"], "stdio-roundtrip");
    assert_eq!(
        echo["result"]["structuredContent"]["echo"],
        "stdio-roundtrip"
    );
    assert_eq!(echo["result"]["isError"], false);
    plugin.shutdown();
}

#[test]
fn acp_stdio_session_lifecycle() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_agent.py");
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("utf-8")],
        None,
        Duration::from_secs(5),
    )
    .expect("acp reference agent spawns");

    let init = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}"#,
    );
    assert_eq!(init["result"]["protocolVersion"], 1);
    assert_eq!(init["result"]["agentCapabilities"]["loadSession"], true);

    #[cfg(feature = "acp")]
    {
        let manifest = axvora_harness::acp::negotiate_initialize_response(
            &init["result"],
            &[axvora_harness::contracts::Capability::SessionRecovery],
        )
        .expect("session recovery negotiates");
        assert!(manifest.supports(axvora_harness::contracts::Capability::SessionRecovery));
        assert!(manifest.supports(axvora_harness::contracts::Capability::MultimodalInput));
    }

    let created = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}"#,
    );
    let session_id = created["result"]["sessionId"].as_str().expect("session id");
    assert_eq!(session_id, "axvora-session-1");

    let prompted = rpc(
        &mut plugin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{{"sessionId":"{session_id}","prompt":[]}}}}"#
        ),
    );
    assert_eq!(prompted["result"]["stopReason"], "end_turn");

    let unknown = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":"nope","prompt":[]}}"#,
    );
    assert_eq!(unknown["error"]["code"], -32602);
    plugin.shutdown();
}

/// Live ACP interop against the official SDK `testy` agent binary.
/// Skips (Ok) unless AXVORA_ACP_TESTY_BIN points at a built testy;
/// the Linux container run sets it (see docs/harness/research.md).
#[cfg(feature = "acp")]
#[test]
fn acp_testy_interop_initialize_and_session() {
    let Some(binary) = std::env::var_os("AXVORA_ACP_TESTY_BIN") else {
        return;
    };
    let mut plugin = StdioPlugin::spawn(Path::new(&binary), &[], None, Duration::from_secs(10))
        .expect("testy agent spawns");

    let init = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}}}"#,
    );
    let manifest = axvora_harness::acp::negotiate_initialize_response(
        &init["result"],
        &[axvora_harness::contracts::Capability::SessionRecovery],
    )
    .expect("testy capabilities negotiate");
    assert!(manifest.supports(axvora_harness::contracts::Capability::MultimodalInput));

    let created = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}"#,
    );
    let session_id = created["result"]["sessionId"]
        .as_str()
        .expect("testy session id")
        .to_owned();

    // Prompt: drain session/update notifications until the id=3 response.
    plugin
        .notify(&format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{{"sessionId":"{session_id}","prompt":[{{"type":"text","text":"hi"}}]}}}}"#
        ))
        .expect("prompt sent");
    #[allow(unused_assignments)]
    let mut stop_reason = String::new();
    loop {
        let line = plugin.next_line().expect("testy line");
        let value: serde_json::Value =
            serde_json::from_str(&line).unwrap_or(serde_json::Value::Null);
        if value.get("id").and_then(serde_json::Value::as_u64) == Some(3) {
            stop_reason = value["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            break;
        }
    }
    assert!(
        !stop_reason.is_empty(),
        "testy prompt must finish with a stopReason"
    );

    let loaded = rpc(
        &mut plugin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"session/load","params":{{"sessionId":"{session_id}","cwd":"/tmp","mcpServers":[]}}}}"#
        ),
    );
    assert!(
        loaded.get("result").is_some(),
        "session/load succeeds: {loaded}"
    );
    plugin.shutdown();
}

#[cfg(feature = "acp")]
#[test]
fn acp_agent_binary_serves_session_lifecycle_over_stdio() {
    let binary = env!("CARGO_BIN_EXE_axvora-acp-agent");
    // Generous deadline: the ACP binary can be scheduled late when the whole
    // workspace test matrix runs in parallel.
    let mut plugin = StdioPlugin::spawn(Path::new(binary), &[], None, Duration::from_secs(20))
        .expect("axvora-acp-agent spawns");

    let init = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}}}"#,
    );
    assert_eq!(init["result"]["protocolVersion"], 1);
    assert_eq!(init["result"]["agentCapabilities"]["loadSession"], true);

    let created = rpc(
        &mut plugin,
        r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}"#,
    );
    let session_id = created["result"]["sessionId"]
        .as_str()
        .expect("session id")
        .to_owned();

    // Prompt execution streams a chunk notification before the result.
    plugin
        .notify(&format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{{"sessionId":"{session_id}","prompt":[{{"type":"text","text":"hi"}}]}}}}"#
        ))
        .expect("prompt sent");
    let mut saw_echo_chunk = false;
    loop {
        let line = plugin.next_line().expect("agent line");
        let value: serde_json::Value =
            serde_json::from_str(&line).unwrap_or(serde_json::Value::Null);
        if value["params"]["update"]["content"]["text"] == "axvora-echo: hi" {
            saw_echo_chunk = true;
        }
        if value.get("id").and_then(serde_json::Value::as_u64) == Some(3) {
            assert_eq!(value["result"]["stopReason"], "end_turn");
            break;
        }
    }
    assert!(saw_echo_chunk, "prompt must emit the echo chunk first");

    // Cancel (notification) then prompt again: skeleton reports cancelled.
    plugin
        .notify(&format!(
            r#"{{"jsonrpc":"2.0","method":"session/cancel","params":{{"sessionId":"{session_id}"}}}}"#
        ))
        .expect("cancel sent");
    let after_cancel = rpc(
        &mut plugin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{{"sessionId":"{session_id}","prompt":[]}}}}"#
        ),
    );
    assert_eq!(after_cancel["result"]["stopReason"], "cancelled");
    plugin.shutdown();
}

#[test]
fn missing_plugin_binary_is_a_spawn_error() {
    let result = StdioPlugin::spawn(
        Path::new("/definitely/not/a/plugin-binary"),
        &[],
        None,
        Duration::from_secs(1),
    );
    assert_eq!(result.map(|_| ()).err(), Some(PluginError::Spawn));
}
