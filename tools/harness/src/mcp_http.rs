//! Synchronous Streamable-HTTP MCP client (loopback endpoints only).
//!
//! Speaks the transport subset used for conformance: `initialize`
//! (capturing `Mcp-Session-Id`), `notifications/initialized`, and
//! request/response calls such as `tools/list`. Responses may be plain
//! JSON or SSE-framed (`data:` lines, possibly with empty keep-alive
//! blocks); both are unwrapped. Requests are sent sequentially on one
//! session — streaming server notifications are not consumed.

use std::time::Duration;

use serde_json::{Value, json};

use crate::contracts::{Capability, CapabilityManifest};
use crate::endpoint::is_loopback_http_endpoint;
use crate::error::HarnessError;
use crate::mcp::negotiate_initialize_result;

/// Maximum accepted response body.
const MAX_BODY_BYTES: u64 = 1024 * 1024;

/// MCP HTTP client failures. Messages carry no endpoints or payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpHttpError {
    InvalidEndpoint,
    Transport,
    HttpStatus(u16),
    MalformedResponse,
    MissingSession,
    Negotiation(String),
}

impl std::fmt::Display for McpHttpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidEndpoint => write!(formatter, "endpoint must be a loopback http URL"),
            Self::Transport => write!(formatter, "mcp http transport failed"),
            Self::HttpStatus(status) => write!(formatter, "mcp http status {status}"),
            Self::MalformedResponse => write!(formatter, "mcp response is malformed"),
            Self::MissingSession => write!(formatter, "mcp session was not established"),
            Self::Negotiation(message) => write!(formatter, "mcp negotiation failed: {message}"),
        }
    }
}

impl std::error::Error for McpHttpError {}

impl From<McpHttpError> for HarnessError {
    fn from(error: McpHttpError) -> Self {
        match error {
            McpHttpError::Negotiation(_) => HarnessError::Refused(error.to_string()),
            _ => HarnessError::State(error.to_string()),
        }
    }
}

/// Parse all complete JSON values from SSE `data:` lines in `text`,
/// skipping empty keep-alive blocks and unparseable fragments
/// (a partial frame at a chunk boundary is dropped, never guessed).
fn parse_sse_messages(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .filter(|data| !data.is_empty())
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .collect()
}

/// Extract the JSON-RPC response with `id` from a plain-JSON or
/// SSE-framed body. Empty `data:` keep-alive blocks are skipped.
fn extract_rpc_response(body: &str, id: u64) -> Option<Value> {
    if let Ok(value) = serde_json::from_str::<Value>(body)
        && value.get("id").and_then(Value::as_u64) == Some(id)
    {
        return Some(value);
    }
    for line in body.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(data)
            && value.get("id").and_then(Value::as_u64) == Some(id)
        {
            return Some(value);
        }
    }
    None
}

/// Synchronous MCP Streamable-HTTP client for one session.
pub struct McpHttpClient {
    agent: ureq::Agent,
    endpoint: String,
    origin: String,
    session_id: Option<String>,
    next_id: u64,
}

impl McpHttpClient {
    /// Create a client for a loopback endpoint such as
    /// `http://127.0.0.1:8001/mcp`. Non-loopback endpoints are refused.
    pub fn new(endpoint: &str, timeout: Duration) -> Result<Self, McpHttpError> {
        if !is_loopback_http_endpoint(endpoint) {
            return Err(McpHttpError::InvalidEndpoint);
        }
        let trimmed = endpoint.trim_end_matches('/');
        let authority = trimmed
            .strip_prefix("http://")
            .unwrap_or_default()
            .split('/')
            .next()
            .unwrap_or_default();
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .proxy(None)
            .max_redirects(0)
            .build();
        Ok(Self {
            agent: config.into(),
            endpoint: trimmed.to_string(),
            origin: format!("http://{authority}"),
            session_id: None,
            next_id: 1,
        })
    }

    fn post(&mut self, payload: &Value) -> Result<(Option<String>, String), McpHttpError> {
        let body = serde_json::to_vec(payload).map_err(|_| McpHttpError::MalformedResponse)?;
        let mut request = self
            .agent
            .post(&self.endpoint)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("origin", &self.origin);
        if let Some(session_id) = &self.session_id {
            request = request.header("mcp-session-id", session_id);
        }
        let response = request.send(&body).map_err(|error| match error {
            ureq::Error::StatusCode(status) => McpHttpError::HttpStatus(status),
            _ => McpHttpError::Transport,
        })?;
        let session_id = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(ToString::to_string);
        let bytes = response
            .into_body()
            .with_config()
            .limit(MAX_BODY_BYTES)
            .read_to_vec()
            .map_err(|_| McpHttpError::MalformedResponse)?;
        let text = String::from_utf8(bytes).map_err(|_| McpHttpError::MalformedResponse)?;
        Ok((session_id, text))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, McpHttpError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let payload = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let (_session, body) = self.post(&payload)?;
        let response = extract_rpc_response(&body, id).ok_or(McpHttpError::MalformedResponse)?;
        if let Some(error) = response.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("rpc error")
                .to_string();
            return Err(McpHttpError::Negotiation(message));
        }
        response
            .get("result")
            .cloned()
            .ok_or(McpHttpError::MalformedResponse)
    }

    /// Run `initialize`, capture the session id, send
    /// `notifications/initialized`, and negotiate `required` against the
    /// server's real capabilities.
    pub fn initialize(
        &mut self,
        required: &[Capability],
    ) -> Result<CapabilityManifest, McpHttpError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "axvora-harness", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let (session_id, body) = self.post(&payload)?;
        self.session_id = session_id;
        let response = extract_rpc_response(&body, id).ok_or(McpHttpError::MalformedResponse)?;
        let result = response
            .get("result")
            .cloned()
            .ok_or(McpHttpError::MalformedResponse)?;
        let manifest =
            negotiate_initialize_result(&result, required).map_err(McpHttpError::Negotiation)?;
        // Lifecycle: acknowledge initialization before further calls.
        let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let _ = self.post(&notification)?;
        Ok(manifest)
    }

    /// Call a tool via `tools/call`; returns the raw result object
    /// (inspect `isError` for tool-level failures).
    pub fn tools_call(&mut self, name: &str, arguments: Value) -> Result<Value, McpHttpError> {
        if self.session_id.is_none() {
            return Err(McpHttpError::MissingSession);
        }
        self.call("tools/call", json!({"name": name, "arguments": arguments}))
    }

    /// Open the server→client GET stream for one bounded poll window
    /// and return the complete JSON messages received in the first
    /// chunk. Servers may keep the stream open indefinitely: the read
    /// is bounded by `window` (timeout with no data yields an empty
    /// vec, not an error). Partial SSE frames at the chunk boundary
    /// are dropped.
    pub fn poll_stream(&mut self, window: Duration) -> Result<Vec<Value>, McpHttpError> {
        use std::io::Read;

        let Some(session_id) = self.session_id.clone() else {
            return Err(McpHttpError::MissingSession);
        };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(window))
            .timeout_per_read(Some(window))
            .proxy(None)
            .max_redirects(0)
            .build()
            .into();
        let response = agent
            .get(&self.endpoint)
            .header("accept", "text/event-stream")
            .header("origin", &self.origin)
            .header("mcp-session-id", &session_id)
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(status) => McpHttpError::HttpStatus(status),
                _ => McpHttpError::Transport,
            })?;
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !content_type.contains("text/event-stream") {
            return Err(McpHttpError::MalformedResponse);
        }
        let mut body = response.into_body();
        let mut reader = body.as_reader();
        let mut buffer = [0_u8; 8192];
        match reader.read(&mut buffer) {
            Ok(0) => Ok(Vec::new()),
            Ok(read) => {
                let text = String::from_utf8_lossy(&buffer[..read]).into_owned();
                Ok(parse_sse_messages(&text))
            }
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => Ok(Vec::new()),
            Err(_) => Err(McpHttpError::Transport),
        }
    }

    /// List tool names via `tools/list` on the established session.
    pub fn tools_list(&mut self) -> Result<Vec<String>, McpHttpError> {
        if self.session_id.is_none() {
            return Err(McpHttpError::MissingSession);
        }
        let result = self.call("tools/list", json!({}))?;
        let tools = result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or(McpHttpError::MalformedResponse)?;
        Ok(tools
            .iter()
            .filter_map(|tool| {
                tool.get("name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sse_response_skipping_keepalives() {
        let body = "data: \nid: 0\nretry: 3000\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"x\":1}}\n\n";
        let response = extract_rpc_response(body, 7).unwrap_or(Value::Null);
        assert_eq!(response["result"]["x"], 1);
        assert!(extract_rpc_response(body, 8).is_none());
    }

    #[test]
    fn extracts_plain_json_response() {
        let response = extract_rpc_response(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#, 3)
            .unwrap_or(Value::Null);
        assert_eq!(response["id"], 3);
    }

    #[test]
    fn parses_sse_messages_skipping_keepalives() {
        let body = "data: \nid: 0\nretry: 3000\n\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":5,\"result\":{}}\n";
        let messages = parse_sse_messages(body);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["method"], "notifications/progress");
        assert_eq!(messages[1]["id"], 5);
    }

    #[test]
    fn poll_stream_requires_initialized_session() {
        let mut client = McpHttpClient::new("http://127.0.0.1:8001/mcp", Duration::from_secs(1))
            .unwrap_or_else(|_| McpHttpClient {
                agent: ureq::Agent::new_with_config(
                    ureq::Agent::config_builder().proxy(None).build(),
                ),
                endpoint: "http://127.0.0.1:8001/mcp".to_string(),
                origin: "http://127.0.0.1:8001".to_string(),
                session_id: None,
                next_id: 1,
            });
        assert_eq!(
            client.poll_stream(Duration::from_millis(10)).map(|_| ()),
            Err(McpHttpError::MissingSession)
        );
    }

    #[test]
    fn rejects_non_loopback_endpoints() {
        assert_eq!(
            McpHttpClient::new("https://example.com/mcp", Duration::from_secs(1)).map(|_| ()),
            Err(McpHttpError::InvalidEndpoint)
        );
        assert_eq!(
            McpHttpClient::new("http://192.168.1.2:8001/mcp", Duration::from_secs(1)).map(|_| ()),
            Err(McpHttpError::InvalidEndpoint)
        );
    }
}
