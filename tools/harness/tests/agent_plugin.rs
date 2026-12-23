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

#[test]
fn hook_ignores_payload_cwd_and_never_echoes_tool_input() {
    let directory = project();
    let other = project();
    let h = store::Harness::open(other.path()).expect("open other");
    axvora_harness::goal::create(
        &h,
        axvora_harness::goal::CreateRequest {
            title: "SECRET-GOAL".to_owned(),
            objective: "SECRET-OBJECTIVE".to_owned(),
            requirements: Vec::new(),
            acceptance: vec![axvora_harness::goal::AcceptanceSpec {
                statement: "done".to_owned(),
                requirement: None,
                gate: None,
            }],
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )
    .expect("goal");
    let payload = serde_json::json!({
        "cwd": other.path(),
        "session_id": "s1",
        "tool_input": { "token": "SUPER-SECRET" },
    })
    .to_string();
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "codex", "SessionStart"],
        &payload,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    assert!(!stdout.contains("SECRET-GOAL"), "{stdout}");
    assert!(!stdout.contains("SECRET-OBJECTIVE"), "{stdout}");
    assert!(!stdout.contains("SUPER-SECRET"), "{stdout}");
    assert!(stdout.contains("initialized"), "{stdout}");
}

#[test]
fn hook_strips_control_characters_and_bounds_oversized_input() {
    let directory = project();
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "opencode", "UserPromptSubmit"],
        r#"{"session_id":"bad\u0007id","tool_name":"to\u0000ol"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(value["session_id"], "bad id");
    assert_eq!(value["tool"], "to ol");

    let oversized = format!(r#"{{"session_id":"{}"}}"#, "a".repeat(300 * 1024));
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "opencode", "SessionStart"],
        &oversized,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    serde_json::from_str::<serde_json::Value>(&stdout).expect("bounded input still answers");
}

#[cfg(feature = "mcp")]
#[test]
fn plugin_doctor_reports_missing_install_and_then_health() {
    let directory = project();
    let (code, stdout, _) = cli(
        directory.path(),
        &["--json", "plugin", "doctor", "opencode"],
        "",
    );
    assert_eq!(code, 4, "unhealthy install is refused");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(value["healthy"], false);

    let (code, _, stderr) = cli(directory.path(), &["plugin", "install", "opencode"], "");
    assert_eq!(code, 0, "stderr: {stderr}");
    let (code, stdout, stderr) = cli(
        directory.path(),
        &["--json", "plugin", "doctor", "opencode"],
        "",
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(value["healthy"], true);
}

#[test]
fn duplicate_hook_events_do_not_mutate_state() {
    let directory = project();
    let state = directory.path().join(".harness/state.json");
    let before = std::fs::read(&state).expect("state");
    for _ in 0..2 {
        let (code, _, stderr) = cli(
            directory.path(),
            &["plugin", "hook", "codex", "SessionStart"],
            r#"{"session_id":"s1"}"#,
        );
        assert_eq!(code, 0, "stderr: {stderr}");
    }
    assert_eq!(before, std::fs::read(&state).expect("state"));
}

#[test]
fn compaction_context_respects_each_client_output_contract() {
    let directory = project();
    let (code, codex, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "codex", "PreCompact"],
        r#"{"session_id":"s1"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(codex.trim(), "{}", "Codex PreCompact cannot emit context");
    let (code, opencode, stderr) = cli(
        directory.path(),
        &["plugin", "hook", "opencode", "PreCompact"],
        r#"{"session_id":"s1"}"#,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&opencode).expect("json");
    assert!(
        value["context"]
            .as_str()
            .is_some_and(|context| context.contains("preserve across compaction")),
        "{value}"
    );
}
