//! Wire-level MCP adapter for the capability contract: `initialize`
//! negotiation plus lifecycle methods (`ping`, `tools/list`,
//! notifications) and real `tools/call` execution for the two built-in
//! tools below. The tool set is deliberately tiny and side-effect free:
//! `axvora_echo` returns its input, `axvora_capabilities` reports the
//! negotiated manifest. General-purpose tool hosting is NOT IMPLEMENTED.
//!
//! Mapping decided from the `rmcp` Rust SDK source (v3.15.0,
//! `InitializeRequestParams`/`InitializeResult` in `model.rs`,
//! `ServerCapabilities` in `model/capabilities.rs`): MCP capabilities are
//! feature-presence objects (`tools`, `resources`, `prompts`, …) plus an
//! open extensions map, which maps only partially onto AXVORA's
//! [`Capability`] set. This module implements that mapping without the
//! `rmcp` dependency (tokio/async footprint rejected for the small core;
//! see `docs/harness/research.md`).
//!
//! Conservative mapping (presence => capability, never the reverse
//! inference):
//! - `tools` present => [`Capability::ToolCalling`]
//! - extension `io.modelcontextprotocol/tasks` => [`Capability::Checkpointing`]
//! - extension `axvora/<snake_case>` => parsed AXVORA capability
//! - `resources`/`prompts`/`logging`/`completions`/`experimental` => no
//!   mapping (resources are not necessarily filesystem access; the others
//!   have no AXVORA equivalent and must not be over-claimed).

use serde_json::{Value, json};

use crate::contracts::{
    Capability, CapabilityManifest, INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR,
    UNSUPPORTED_VERSION, error_response,
};

/// MCP protocol versions accepted by this adapter (newest first).
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

/// MCP tasks extension identifier (long-running task support).
const TASKS_EXTENSION: &str = "io.modelcontextprotocol/tasks";
/// Prefix for AXVORA-specific extension capability declarations.
const AXVORA_EXTENSION_PREFIX: &str = "axvora/";

/// Translate MCP `ServerCapabilities` JSON into an AXVORA manifest
/// (contract version 1). Unknown or unmappable entries are ignored,
/// never upgraded into capabilities the server did not declare.
pub fn manifest_from_server_capabilities(capabilities: &Value) -> CapabilityManifest {
    let mut mapped = Vec::new();
    if capabilities.get("tools").is_some_and(Value::is_object) {
        mapped.push(Capability::ToolCalling);
    }
    if let Some(extensions) = capabilities.get("extensions").and_then(Value::as_object) {
        for key in extensions.keys() {
            if key == TASKS_EXTENSION {
                mapped.push(Capability::Checkpointing);
            } else if let Some(name) = key.strip_prefix(AXVORA_EXTENSION_PREFIX)
                && let Ok(capability) =
                    serde_json::from_value::<Capability>(Value::String(name.to_string()))
            {
                mapped.push(capability);
            }
        }
    }
    CapabilityManifest::new(mapped)
}

/// Translate an AXVORA manifest into MCP `ServerCapabilities` JSON
/// (inverse of [`manifest_from_server_capabilities`] for mapped entries).
pub fn server_capabilities_from_manifest(manifest: &CapabilityManifest) -> Value {
    let mut capabilities = serde_json::Map::new();
    let mut extensions = serde_json::Map::new();
    for capability in &manifest.capabilities {
        match capability {
            Capability::ToolCalling => {
                capabilities.insert("tools".to_string(), json!({}));
            }
            Capability::Checkpointing => {
                extensions.insert(TASKS_EXTENSION.to_string(), json!({}));
            }
            other => {
                let name = serde_json::to_value(other)
                    .ok()
                    .and_then(|v| v.as_str().map(ToString::to_string))
                    .unwrap_or_default();
                if !name.is_empty() {
                    extensions.insert(format!("{AXVORA_EXTENSION_PREFIX}{name}"), json!({}));
                }
            }
        }
    }
    if !extensions.is_empty() {
        capabilities.insert("extensions".to_string(), Value::Object(extensions));
    }
    Value::Object(capabilities)
}

/// Handle one MCP `initialize` request line as a server: validate the
/// requested protocol version, then reply with an `InitializeResult`
/// advertising `manifest`. Unsupported versions are explicit errors
/// (no silent downgrade). Malformed lines yield id-null parse errors.
pub fn handle_mcp_initialize(line: &str, manifest: &CapabilityManifest) -> String {
    let request: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return error_response(Value::Null, PARSE_ERROR, &format!("parse error: {error}"));
        }
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    if request.get("method").and_then(Value::as_str) != Some("initialize") {
        return error_response(id, METHOD_NOT_FOUND, "method not found");
    }
    let params = match request.get("params") {
        Some(params) => params,
        None => return error_response(id, INVALID_PARAMS, "missing params"),
    };
    let version = params.get("protocolVersion").and_then(Value::as_str);
    let Some(version) = version.filter(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v)) else {
        return error_response(id, UNSUPPORTED_VERSION, "unsupported protocol version");
    };
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": version,
            "capabilities": server_capabilities_from_manifest(manifest),
            "serverInfo": { "name": "axvora-harness", "version": env!("CARGO_PKG_VERSION") },
        }
    })
    .to_string()
}

/// Tools advertised by this adapter (advertised in `tools/list`).
pub fn advertised_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "axvora_echo",
            "description": "Echoes the provided message back (side-effect free).",
            "inputSchema": {
                "type": "object",
                "properties": { "message": { "type": "string" } },
                "required": ["message"]
            }
        }),
        json!({
            "name": "axvora_capabilities",
            "description": "Reports the negotiated AXVORA capability manifest (side-effect free).",
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ]
}

fn tool_result(id: &Value, text: String, structured: Value, is_error: bool) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": text }],
            "structuredContent": structured,
            "isError": is_error,
        }
    })
    .to_string()
}

fn call_tool(id: &Value, params: &Value, manifest: &CapabilityManifest) -> String {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    match name {
        "axvora_echo" => match arguments.get("message").and_then(Value::as_str) {
            Some(message) => {
                tool_result(id, message.to_string(), json!({ "echo": message }), false)
            }
            None => tool_result(
                id,
                "message (string) is required".to_string(),
                json!({}),
                true,
            ),
        },
        "axvora_capabilities" => {
            let names: Vec<String> = manifest
                .capabilities
                .iter()
                .filter_map(|capability| {
                    serde_json::to_value(capability)
                        .ok()
                        .and_then(|value| value.as_str().map(ToString::to_string))
                })
                .collect();
            tool_result(
                id,
                names.join(", "),
                json!({ "capabilities": names, "contract_version": manifest.contract_version }),
                false,
            )
        }
        _ => error_response(id.clone(), INVALID_PARAMS, "unknown tool"),
    }
}

/// Handle one MCP message line (request or notification) as a server.
/// Returns `Some(response_line)` for requests, `None` for notifications
/// (which must never be answered). Supported requests: `initialize`,
/// `ping`, `tools/list`, `tools/call` (built-in tools only — see
/// [`advertised_tools`]). Everything else is an explicit `-32601`.
pub fn handle_mcp_message(line: &str, manifest: &CapabilityManifest) -> Option<String> {
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method").and_then(Value::as_str)?;
    let id = request.get("id").cloned();
    if method.starts_with("notifications/") {
        return None;
    }
    let id = id?;
    Some(match method {
        "initialize" => handle_mcp_initialize(line, manifest),
        "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}).to_string(),
        "tools/list" => {
            json!({"jsonrpc": "2.0", "id": id, "result": {"tools": advertised_tools()}}).to_string()
        }
        "tools/call" => {
            let params = request.get("params").cloned().unwrap_or(Value::Null);
            call_tool(&id, &params, manifest)
        }
        _ => error_response(id, METHOD_NOT_FOUND, "method not found"),
    })
}

/// Parse an MCP `InitializeResult` response value into an AXVORA manifest
/// and negotiate `required` against it. Returns the negotiation error
/// message on version/capability mismatch.
pub fn negotiate_initialize_result(
    result: &Value,
    required: &[Capability],
) -> Result<CapabilityManifest, String> {
    let version = result.get("protocolVersion").and_then(Value::as_str);
    if !version.is_some_and(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(&v)) {
        return Err("unsupported protocol version".to_string());
    }
    let capabilities = result
        .get("capabilities")
        .ok_or_else(|| "missing capabilities".to_string())?;
    let manifest = manifest_from_server_capabilities(capabilities);
    manifest
        .negotiate(required.iter().copied())
        .map_err(|error| error.to_string())?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(names, ["axvora_echo", "axvora_capabilities"]);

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
}
