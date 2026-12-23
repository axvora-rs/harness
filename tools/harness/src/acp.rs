//! Wire-level ACP v1 adapter: `initialize` negotiation plus session
//! lifecycle (`session/new`, `session/load`, `session/prompt`,
//! `session/cancel`). Prompt execution is bounded and deterministic:
//! text blocks are echoed back as an `agent_message_chunk`
//! `session/update` notification followed by `end_turn` (or
//! `cancelled`). No LLM/agent work runs behind prompts — that remains
//! the embedding application's responsibility, not this adapter's.
//!
//! Mapping decided from the Agent Client Protocol Rust SDK source
//! (HEAD `dd927ca`; schema crate `agent-client-protocol-schema =1.25.0`
//! re-exported by `src/agent-client-protocol/src/schema/mod.rs`, builder
//! shapes in `src/agent-client-protocol-test/src/testy/v1.rs`). The SDK
//! is tokio/async-based, so AXVORA adopts only the wire mapping behind
//! this feature (see `docs/harness/research.md`), mirroring `crate::mcp`.
//!
//! Conservative mapping (presence => capability):
//! - `loadSession: true` or `sessionCapabilities.resume` present
//!   => [`Capability::SessionRecovery`]
//! - `promptCapabilities.image` or `.audio` => [`Capability::MultimodalInput`]
//! - `embeddedContext`, `mcpCapabilities`, `sessionCapabilities.list/
//!   delete/close/additionalDirectories` => no mapping (no AXVORA
//!   equivalent, or would over-claim authority).

use serde_json::{Value, json};

use crate::contracts::{
    Capability, CapabilityManifest, INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR, error_response,
};

/// ACP protocol version supported by this adapter (v1 wire).
pub const SUPPORTED_PROTOCOL_VERSION: u64 = 1;
/// JSON-RPC error code for unsupported ACP protocol version.
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

/// Translate ACP `agentCapabilities` JSON into an AXVORA manifest.
pub fn manifest_from_agent_capabilities(capabilities: &Value) -> CapabilityManifest {
    let mut mapped = Vec::new();
    let load_session = capabilities
        .get("loadSession")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let resume = capabilities
        .get("sessionCapabilities")
        .and_then(|s| s.get("resume"))
        .is_some_and(Value::is_object);
    if load_session || resume {
        mapped.push(Capability::SessionRecovery);
    }
    let prompt = capabilities.get("promptCapabilities");
    let image = prompt
        .and_then(|p| p.get("image"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let audio = prompt
        .and_then(|p| p.get("audio"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if image || audio {
        mapped.push(Capability::MultimodalInput);
    }
    CapabilityManifest::new(mapped)
}

/// Translate an AXVORA manifest into ACP `agentCapabilities` JSON
/// (inverse of [`manifest_from_agent_capabilities`] for mapped entries).
pub fn agent_capabilities_from_manifest(manifest: &CapabilityManifest) -> Value {
    let mut capabilities = serde_json::Map::new();
    if manifest.supports(Capability::SessionRecovery) {
        capabilities.insert("loadSession".to_string(), json!(true));
        capabilities.insert("sessionCapabilities".to_string(), json!({ "resume": {} }));
    }
    if manifest.supports(Capability::MultimodalInput) {
        capabilities.insert(
            "promptCapabilities".to_string(),
            json!({ "image": true, "audio": true }),
        );
    }
    Value::Object(capabilities)
}

/// Handle one ACP `initialize` request line as the agent: validate
/// `protocolVersion == 1`, then reply with an initialize result
/// advertising `manifest`. Other versions are explicit errors (-32022).
pub fn handle_acp_initialize(line: &str, manifest: &CapabilityManifest) -> String {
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
    if params.get("protocolVersion").and_then(Value::as_u64) != Some(SUPPORTED_PROTOCOL_VERSION) {
        return error_response(
            id,
            UNSUPPORTED_PROTOCOL_VERSION,
            "unsupported protocol version",
        );
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": SUPPORTED_PROTOCOL_VERSION,
            "agentCapabilities": agent_capabilities_from_manifest(manifest),
            "authMethods": [],
        }
    })
    .to_string()
}

/// Per-session state tracked by [`AcpAgent`].
#[derive(Clone, Copy, Debug, Default)]
struct AcpSession {
    cancelled: bool,
    prompts: u64,
}

/// Stateful ACP v1 agent-side handler. Deterministic session
/// ids (`axvora-session-<n>`) keep transport tests reproducible.
pub struct AcpAgent {
    manifest: CapabilityManifest,
    sessions: std::collections::BTreeMap<String, AcpSession>,
    counter: u64,
}

impl AcpAgent {
    pub fn new(manifest: CapabilityManifest) -> Self {
        Self {
            manifest,
            sessions: std::collections::BTreeMap::new(),
            counter: 0,
        }
    }

    /// Handle one ACP message line. Returns output lines in order:
    /// zero for notifications (never answered), one for most requests,
    /// and notification(s) + response for `session/prompt`.
    pub fn handle(&mut self, line: &str) -> Vec<String> {
        let Some(lines) = self.handle_inner(line) else {
            return Vec::new();
        };
        lines
    }

    fn handle_inner(&mut self, line: &str) -> Option<Vec<String>> {
        let request: Value = serde_json::from_str(line).ok()?;
        let method = request.get("method").and_then(Value::as_str)?;
        let id = request.get("id").cloned();
        if method == "session/cancel" {
            if let Some(session_id) = request
                .get("params")
                .and_then(|p| p.get("sessionId"))
                .and_then(Value::as_str)
                && let Some(session) = self.sessions.get_mut(session_id)
            {
                session.cancelled = true;
            }
            return None;
        }
        let id = id?;
        if method == "session/prompt" {
            return Some(self.prompt_response(&id, &request));
        }
        Some(vec![match method {
            "initialize" => handle_acp_initialize(line, &self.manifest),
            "session/new" => {
                self.counter = self.counter.saturating_add(1);
                let session_id = format!("axvora-session-{}", self.counter);
                self.sessions
                    .insert(session_id.clone(), AcpSession::default());
                json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": session_id}}).to_string()
            }
            "session/load" => {
                let session_id = request
                    .get("params")
                    .and_then(|p| p.get("sessionId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !self.manifest.supports(Capability::SessionRecovery) {
                    error_response(id, METHOD_NOT_FOUND, "method not found")
                } else if self.sessions.contains_key(session_id) {
                    json!({"jsonrpc": "2.0", "id": id, "result": {}}).to_string()
                } else {
                    error_response(id, INVALID_PARAMS, "unknown session")
                }
            }
            _ => error_response(id, METHOD_NOT_FOUND, "method not found"),
        }])
    }

    /// Bounded prompt execution: extract text blocks, emit one
    /// `agent_message_chunk` update with the deterministic echo reply,
    /// then finish with `end_turn` (or `cancelled` after cancel).
    fn prompt_response(&mut self, id: &Value, request: &Value) -> Vec<String> {
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return vec![error_response(
                id.clone(),
                INVALID_PARAMS,
                "unknown session",
            )];
        };
        session.prompts = session.prompts.saturating_add(1);
        if session.cancelled {
            return vec![
                json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}})
                    .to_string(),
            ];
        }
        let text = params
            .get("prompt")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let reply: String = format!("axvora-echo: {text}").chars().take(200).collect();
        vec![
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": reply }
                    }
                }
            })
            .to_string(),
            json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}).to_string(),
        ]
    }
}

/// Parse an ACP initialize result value into an AXVORA manifest and
/// negotiate `required` against it (client side).
pub fn negotiate_initialize_response(
    result: &Value,
    required: &[Capability],
) -> Result<CapabilityManifest, String> {
    if result.get("protocolVersion").and_then(Value::as_u64) != Some(SUPPORTED_PROTOCOL_VERSION) {
        return Err("unsupported protocol version".to_string());
    }
    let capabilities = result
        .get("agentCapabilities")
        .ok_or_else(|| "missing agentCapabilities".to_string())?;
    let manifest = manifest_from_agent_capabilities(capabilities);
    manifest
        .negotiate(required.iter().copied())
        .map_err(|error| error.to_string())?;
    Ok(manifest)
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
