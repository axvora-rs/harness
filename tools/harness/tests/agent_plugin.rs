#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Agent plugin integration: the bounded hook dispatcher and the stdio MCP
//! server, exercised through the real CLI binary.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use axvora_harness::store;

fn project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("tempdir");
    store::init(directory.path()).expect("init");
    directory
}

fn cli(root: &Path, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_axvora-harness"))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cli");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn codex_session_start_emits_bounded_context() {
    let directory = project();
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "codex", "SessionStart"],
        r#"{"session_id":"s1","cwd":"/tmp","hook_event_name":"SessionStart"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], "SessionStart");
    let context = value["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("context");
    assert!(context.contains("initialized"));
    assert!(context.len() <= axvora_harness::plugin_hook::MAX_CONTEXT + 3);
}

#[test]
fn opencode_hook_payload_is_echoed_without_paths() {
    let directory = project();
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "opencode", "UserPromptSubmit"],
        r#"{"sessionID":"ses_1","cwd":"/definitely/not/trusted","tool_name":"bash"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(value["session_id"], "ses_1");
    assert_eq!(value["tool"], "bash");
    assert!(!stdout.contains("/definitely/not/trusted"));
}

#[test]
fn tool_events_emit_nothing_and_malformed_input_fails_open() {
    let directory = project();
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "codex", "PreToolUse"],
        "not json at all",
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(stdout.trim(), "{}");
}

#[test]
fn hook_outside_an_initialized_project_emits_nothing() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "codex", "SessionStart"],
        r#"{"session_id":"s1"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(stdout.trim(), "{}");
}

#[cfg(feature = "mcp")]
#[test]
fn mcp_stdio_server_lists_tools_and_calls_workspace() {
    let directory = project();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"axvora_workspace","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#,
    ]
    .join("\n")
        + "\n";
    let (code, stdout, stderr) = cli(directory.path(), &["mcp", "serve"], &requests);
    assert_eq!(code, 0, "stderr: {stderr}");
    let responses: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect();
    assert_eq!(responses.len(), 4, "notification must not be answered");
    assert_eq!(
        responses[0]["result"]["serverInfo"]["name"],
        "axvora-harness"
    );
    let tools = responses[1]["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|tool| tool["name"] == "axvora_goal_next"));
    let workspace = &responses[2]["result"]["structuredContent"];
    assert_eq!(
        std::fs::canonicalize(workspace["root"].as_str().expect("root")).expect("canonical root"),
        std::fs::canonicalize(directory.path()).expect("canonical project")
    );
    assert_eq!(workspace["project"], "AXVORA");
}
