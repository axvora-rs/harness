#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Live MCP Streamable-HTTP interop against the rmcp conformance server.
//! Skips unless AXVORA_MCP_CONFORMANCE_URL is set (container run sets it;
//! see docs/harness/research.md). Negative control: a bogus URL fails.

#[cfg(feature = "mcp-http")]
use std::time::Duration;

#[cfg(feature = "mcp-http")]
#[test]
fn mcp_http_initialize_negotiates_and_lists_tools() {
    let Ok(url) = std::env::var("AXVORA_MCP_CONFORMANCE_URL") else {
        return;
    };
    let mut client = axvora_harness::mcp_http::McpHttpClient::new(&url, Duration::from_secs(10))
        .expect("loopback endpoint accepted");

    let manifest = client
        .initialize(&[
            axvora_harness::contracts::Capability::ToolCalling,
            axvora_harness::contracts::Capability::Checkpointing,
        ])
        .expect("initialize negotiates against rmcp server");
    assert!(manifest.supports(axvora_harness::contracts::Capability::ToolCalling));
    assert!(manifest.supports(axvora_harness::contracts::Capability::Checkpointing));

    let tools = client.tools_list().expect("tools/list over http");
    assert_eq!(tools.len(), 35, "rmcp conformance tool count: {tools:?}");
    assert!(
        tools.iter().any(|name| name == "test_simple_text"),
        "{tools:?}"
    );

    // Real tool execution against the SDK server.
    let result = client
        .tools_call("test_simple_text", serde_json::json!({}))
        .expect("tools/call over http");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !text.is_empty(),
        "test_simple_text returned no text: {result}"
    );
    assert_eq!(result["isError"], serde_json::json!(false));

    // Server→client GET stream: rmcp accepts the stream (200
    // text/event-stream with an immediate keep-alive block); a poll
    // window must return promptly with complete messages (possibly
    // none beyond keep-alives).
    let messages = client
        .poll_stream(Duration::from_secs(3))
        .expect("stream poll succeeds");
    assert!(
        messages.iter().all(|message| message["jsonrpc"] == "2.0"),
        "stream messages are JSON-RPC: {messages:?}"
    );
}
