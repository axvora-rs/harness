//! Stdio MCP server for the harness.
//!
//! Reuses the wire adapter in [`crate::mcp`] for protocol negotiation and the
//! ecosystem tools, and adds the harness engineering-intelligence tools from
//! [`crate::mcp_harness_tools`]. The transport is line-delimited JSON-RPC on
//! stdin/stdout: every line is bounded, malformed lines get a parse error and
//! do not stop the stream, notifications are never answered, and tool errors
//! are returned in-band instead of terminating the server.

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{Value, json};

use crate::contracts::{CapabilityManifest, INVALID_PARAMS, PARSE_ERROR, error_response};
use crate::error::{HarnessError, Result};
use crate::mcp::handle_mcp_message;
use crate::mcp_access::{self, Access};

/// Maximum accepted message line (1 MiB).
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// One MCP server bound to a project root and caller identity.
pub struct HarnessServer<'a> {
    root: &'a Path,
    agent: Option<&'a str>,
    manifest: CapabilityManifest,
}

impl<'a> HarnessServer<'a> {
    /// Create a server for `root` advertising `manifest`.
    #[must_use]
    pub fn new(root: &'a Path, agent: Option<&'a str>, manifest: CapabilityManifest) -> Self {
        Self {
            root,
            agent,
            manifest,
        }
    }

    /// Handle one message line. `None` means a notification (no response).
    #[must_use]
    pub fn handle(&self, line: &str) -> Option<String> {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return Some(error_response(Value::Null, PARSE_ERROR, "parse error"));
        };
        let method = request.get("method").and_then(Value::as_str)?;
        if method.starts_with("notifications/") {
            return None;
        }
        match method {
            "tools/list" => Some(self.list_tools(line)),
            "tools/call" => self.call_tool(&request),
            _ => handle_mcp_message(line, &self.manifest),
        }
    }

    fn list_tools(&self, line: &str) -> String {
        let id = serde_json::from_str::<Value>(line)
            .ok()
            .and_then(|request| request.get("id").cloned())
            .unwrap_or(Value::Null);
        match Access::load(self.root) {
            Ok(access) => {
                let tools: Vec<&Value> = mcp_access::catalog()
                    .iter()
                    .filter(|tool| access.permits(mcp_access::name(tool)))
                    .filter(|tool| self.bound() || is_builtin(mcp_access::name(tool)))
                    .collect();
                json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools}}).to_string()
            }
            Err(error) => error_response(id, INVALID_PARAMS, &error.to_string()),
        }
    }

    fn call_tool(&self, request: &Value) -> Option<String> {
        let id = request.get("id")?.clone();
        let Some(params) = request.get("params") else {
            return Some(error_response(id, INVALID_PARAMS, "missing params"));
        };
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Some(error_response(id, INVALID_PARAMS, "missing tool name"));
        };
        if !mcp_access::catalog()
            .iter()
            .any(|tool| mcp_access::name(tool) == name)
        {
            return Some(error_response(id, INVALID_PARAMS, "unknown tool"));
        }
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Err(error) =
            Access::load(self.root).and_then(|access| access.check(name, &arguments))
        {
            return Some(tool_result(&id, json!({"error": error.to_string()}), true));
        }
        if !self.bound() && !is_builtin(name) {
            return Some(tool_result(
                &id,
                json!({"error": "workspace is not bound; initialize the project and run `axvora-harness plugin install codex` in it"}),
                true,
            ));
        }
        if is_builtin(name) {
            return handle_mcp_message(&request.to_string(), &self.manifest);
        }
        let result = self.execute(name, &arguments);
        Some(match result {
            Ok(value) => tool_result(&id, value, false),
            Err(error) => tool_result(&id, json!({ "error": error.to_string() }), true),
        })
    }

    fn bound(&self) -> bool {
        self.root.join(".harness/config.toml").is_file()
    }

    fn execute(&self, name: &str, arguments: &Value) -> Result<Value> {
        if name.starts_with("axvora_eco_") {
            let bound = mcp_access::ecosystem_arguments(self.root, self.agent, name, arguments)?;
            return crate::ecosystem::mcp_call(name, &bound)
                .ok_or_else(|| HarnessError::Usage("unknown ecosystem tool".to_owned()))?;
        }
        crate::mcp_harness_tools::call(self.root, self.agent, name, arguments)
            .ok_or_else(|| HarnessError::Usage("unknown harness tool".to_owned()))?
    }
}

fn is_builtin(name: &str) -> bool {
    matches!(name, "axvora_echo" | "axvora_capabilities")
}

fn tool_result(id: &Value, structured: Value, is_error: bool) -> String {
    let text = if is_error {
        structured
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("tool failed")
            .to_string()
    } else {
        structured.to_string()
    };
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

/// Serve MCP on `reader`/`writer` until EOF.
pub fn serve_stdio<R: BufRead, W: Write>(
    root: &Path,
    agent: Option<&str>,
    manifest: CapabilityManifest,
    mut reader: R,
    mut writer: W,
) -> io::Result<()> {
    let generated;
    let agent = match agent {
        Some(agent) => agent,
        None => {
            let mut random = [0_u8; 16];
            getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
            generated = format!("mcp-{}", crate::store::sha256_hex(&random));
            &generated
        }
    };
    let server = HarnessServer::new(root, Some(agent), manifest);
    while let Some((line, truncated)) = read_line_bounded(&mut reader, MAX_MESSAGE_BYTES)? {
        if line.trim().is_empty() {
            continue;
        }
        let response = if truncated {
            Some(error_response(
                Value::Null,
                PARSE_ERROR,
                "message exceeds the 1 MiB limit",
            ))
        } else {
            server.handle(&line)
        };
        if let Some(response) = response {
            writeln!(writer, "{response}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Read one newline-terminated line without ever buffering more than `max`
/// bytes. Returns the line and whether the remainder was discarded.
fn read_line_bounded<R: BufRead>(reader: &mut R, max: usize) -> io::Result<Option<(String, bool)>> {
    let mut out: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut saw_any = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if !saw_any {
                return Ok(None);
            }
            break;
        }
        saw_any = true;
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |index| index + 1);
        let chunk = &available[..take];
        let room = max.saturating_sub(out.len());
        let keep = room.min(chunk.len());
        out.extend_from_slice(&chunk[..keep]);
        if keep < chunk.len() {
            truncated = true;
        }
        reader.consume(take);
        if newline.is_some() {
            break;
        }
    }
    Ok(Some((
        String::from_utf8_lossy(&out).into_owned(),
        truncated,
    )))
}

/// Advertised capabilities for the stdio server.
#[must_use]
pub fn manifest() -> CapabilityManifest {
    CapabilityManifest::new([crate::contracts::Capability::ToolCalling])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use std::io::Cursor;

    fn run(input: &str) -> Vec<String> {
        let project = tempfile::tempdir().expect("temporary project");
        crate::store::init(project.path()).expect("initialize project");
        let mut output = Vec::new();
        serve_stdio(
            project.path(),
            None,
            manifest(),
            Cursor::new(input.as_bytes()),
            &mut output,
        )
        .expect("serve");
        String::from_utf8(output)
            .expect("utf8")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn unbound_server_only_exposes_diagnostics_without_writing() {
        let project = tempfile::tempdir().expect("temporary directory");
        let server = HarnessServer::new(project.path(), None, manifest());
        let list: Value = serde_json::from_str(
            &server
                .handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .expect("list"),
        )
        .expect("json");
        let tools = list["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 2);
        let call: Value = serde_json::from_str(
            &server.handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"axvora_workspace"}}"#).expect("call"),
        ).expect("json");
        assert_eq!(call["result"]["isError"], true);
        assert_eq!(
            std::fs::read_dir(project.path())
                .expect("directory")
                .count(),
            0
        );
    }

    #[test]
    fn answers_initialize_and_lists_harness_tools() {
        let responses = run(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n"
        ));
        assert_eq!(responses.len(), 2);
        let initialize: Value = serde_json::from_str(&responses[0]).expect("json");
        assert_eq!(initialize["result"]["serverInfo"]["name"], "axvora-harness");
        let tools: Value = serde_json::from_str(&responses[1]).expect("json");
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&"axvora_workspace"));
        assert!(names.contains(&"axvora_goal_next"));
        assert!(!names.contains(&"axvora_eco_status"));
    }

    #[test]
    fn malformed_lines_do_not_stop_the_stream() {
        let responses = run(concat!(
            "not json\n",
            r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#,
            "\n"
        ));
        assert_eq!(responses.len(), 2);
        let parse_error: Value = serde_json::from_str(&responses[0]).expect("json");
        assert_eq!(parse_error["error"]["code"], PARSE_ERROR);
        let ping: Value = serde_json::from_str(&responses[1]).expect("json");
        assert_eq!(ping["id"], 7);
    }

    #[test]
    fn notifications_are_never_answered() {
        let responses = run(concat!(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n"
        ));
        assert!(responses.is_empty());
    }

    #[test]
    fn oversized_lines_are_bounded_and_reported() {
        let mut input = Cursor::new(format!("{}\nsecond\n", "a".repeat(64)));
        let (line, truncated) = read_line_bounded(&mut input, 16)
            .expect("read")
            .expect("line");
        assert!(truncated);
        assert_eq!(line.len(), 16);
        let (next, truncated) = read_line_bounded(&mut input, 16)
            .expect("read")
            .expect("line");
        assert!(!truncated);
        assert_eq!(next, "second\n");
    }

    #[test]
    fn tool_catalog_is_bounded() {
        let tools = crate::mcp_access::catalog();
        assert_eq!(
            tools.len(),
            30,
            "tool surface changed; audit it deliberately"
        );
        let bytes = serde_json::to_vec(tools).expect("catalog").len();
        assert!(
            bytes < 12 * 1024,
            "tool catalog is {bytes} bytes; keep schemas compact"
        );
    }

    #[test]
    fn harness_tool_errors_are_in_band() {
        let mut output = Vec::new();
        serve_stdio(
            Path::new("."),
            None,
            manifest(),
            Cursor::new(
                br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"axvora_goal_next","arguments":{}}}"#.as_slice(),
            ),
            &mut output,
        )
        .expect("serve");
        let response: Value =
            serde_json::from_str(String::from_utf8(output).expect("utf8").trim()).expect("json");
        assert_eq!(response["result"]["isError"], true);
    }
}
