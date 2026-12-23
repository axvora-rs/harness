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

use crate::contracts::{CapabilityManifest, PARSE_ERROR, error_response};
use crate::mcp::handle_mcp_message;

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
            "tools/call" => self
                .call_tool(&request)
                .or_else(|| handle_mcp_message(line, &self.manifest)),
            _ => handle_mcp_message(line, &self.manifest),
        }
    }

    fn list_tools(&self, line: &str) -> String {
        let mut response: Value = handle_mcp_message(line, &self.manifest)
            .and_then(|response| serde_json::from_str(&response).ok())
            .unwrap_or(Value::Null);
        let extra = crate::mcp_harness_tools::tools();
        if let Some(tools) = response
            .get_mut("result")
            .and_then(|result| result.get_mut("tools"))
            .and_then(Value::as_array_mut)
        {
            tools.extend(extra);
        }
        response.to_string()
    }

    fn call_tool(&self, request: &Value) -> Option<String> {
        let id = request.get("id")?.clone();
        let params = request.get("params")?;
        let name = params.get("name").and_then(Value::as_str)?;
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let result = crate::mcp_harness_tools::call(self.root, self.agent, name, &arguments)?;
        Some(match result {
            Ok(value) => tool_result(&id, value, false),
            Err(error) => tool_result(&id, json!({ "error": error.to_string() }), true),
        })
    }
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
    let server = HarnessServer::new(root, agent, manifest);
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
        let mut output = Vec::new();
        serve_stdio(
            Path::new("."),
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
        assert!(names.contains(&"axvora_eco_status"));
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
        let mut tools = crate::mcp::advertised_tools();
        tools.extend(crate::mcp_harness_tools::tools());
        assert_eq!(
            tools.len(),
            30,
            "tool surface changed; audit it deliberately"
        );
        let bytes = serde_json::to_vec(&tools).expect("catalog").len();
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
