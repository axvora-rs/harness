#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axvora_harness::contracts::{Capability, CapabilityManifest};
use axvora_harness::plugin_policy::{PluginPolicy, PolicyDenial};
use axvora_harness::plugin_stdio::{PluginError, StdioPlugin};
use axvora_harness::sandbox::SandboxPolicy;

fn python3() -> PathBuf {
    PathBuf::from("python3")
}

fn fixture_plugin(timeout: Duration) -> StdioPlugin {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_plugin.py");
    StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("fixture path is utf-8")],
        None,
        timeout,
    )
    .expect("python reference plugin spawns")
}

#[test]
fn python_plugin_negotiates_capabilities_over_stdio() {
    let mut plugin = fixture_plugin(Duration::from_secs(5));
    let manifest = CapabilityManifest::new([Capability::Cancellation, Capability::Embeddings]);

    let negotiated = plugin
        .negotiate(1, &manifest, &[Capability::Cancellation])
        .expect("negotiation succeeds");

    assert_eq!(negotiated, vec![Capability::Cancellation]);
    plugin.shutdown();
}

#[test]
fn python_plugin_rejections_leave_the_stream_usable() {
    let mut plugin = fixture_plugin(Duration::from_secs(5));
    let mut future = CapabilityManifest::new([Capability::Cancellation]);
    future.contract_version = 99;

    let rejected = plugin.negotiate(1, &future, &[]);
    assert_eq!(rejected, Err(PluginError::Rejected { code: -32001 }));

    let limited = CapabilityManifest::new([Capability::Embeddings]);
    let rejected = plugin.negotiate(2, &limited, &[Capability::FilesystemAccess]);
    assert_eq!(rejected, Err(PluginError::Rejected { code: -32002 }));

    // Failure isolation: the same plugin still answers after rejections.
    let manifest = CapabilityManifest::new([Capability::Cancellation]);
    let negotiated = plugin
        .negotiate(3, &manifest, &[Capability::Cancellation])
        .expect("plugin still usable after rejections");
    assert_eq!(negotiated, vec![Capability::Cancellation]);
    plugin.shutdown();
}

fn node_fixture_plugin(timeout: Duration) -> StdioPlugin {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typescript_plugin.ts");
    StdioPlugin::spawn(
        Path::new("node"),
        &[script.to_str().expect("fixture path is utf-8")],
        None,
        timeout,
    )
    .expect("node reference plugin spawns")
}

/// Node is an external prerequisite, like a database for conformance tests.
///
/// A missing runtime skips the test locally (libtest has no SKIPPED status, so
/// the marker line is the record). In the mandatory CI environment
/// (`HARNESS_REQUIRE_EXTERNALS=1`) the same condition is a hard failure: a
/// skipped mandatory integration test must never look like a pass.
fn require_node() -> bool {
    if std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("node").is_file()))
    {
        return true;
    }
    if std::env::var_os("HARNESS_REQUIRE_EXTERNALS").is_some() {
        panic!("node is required but was not found on PATH");
    }
    eprintln!("SKIPPED: node is not installed in this environment");
    false
}

#[test]
fn node_plugin_negotiates_capabilities_over_stdio() {
    if !require_node() {
        return;
    }
    let mut plugin = node_fixture_plugin(Duration::from_secs(5));
    let manifest = CapabilityManifest::new([Capability::Cancellation, Capability::Embeddings]);

    let negotiated = plugin
        .negotiate(
            1,
            &manifest,
            &[Capability::Embeddings, Capability::Cancellation],
        )
        .expect("negotiation succeeds");

    assert_eq!(
        negotiated,
        vec![Capability::Cancellation, Capability::Embeddings]
    );
    plugin.shutdown();
}

#[test]
fn node_plugin_rejections_leave_the_stream_usable() {
    if !require_node() {
        return;
    }
    let mut plugin = node_fixture_plugin(Duration::from_secs(5));
    let mut future = CapabilityManifest::new([Capability::Cancellation]);
    future.contract_version = 99;

    assert_eq!(
        plugin.negotiate(1, &future, &[]),
        Err(PluginError::Rejected { code: -32001 })
    );
    let limited = CapabilityManifest::new([Capability::Embeddings]);
    assert_eq!(
        plugin.negotiate(2, &limited, &[Capability::FilesystemAccess]),
        Err(PluginError::Rejected { code: -32002 })
    );

    let manifest = CapabilityManifest::new([Capability::Cancellation]);
    let negotiated = plugin
        .negotiate(3, &manifest, &[Capability::Cancellation])
        .expect("plugin still usable after rejections");
    assert_eq!(negotiated, vec![Capability::Cancellation]);
    plugin.shutdown();
}

#[test]
fn hanging_plugin_times_out_and_is_killed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = tmp.path().join("hanging_plugin.py");
    std::fs::write(
        &script,
        "import sys, time\nfor line in sys.stdin:\n    time.sleep(60)\n",
    )
    .expect("write hanging fixture");
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_millis(300),
    )
    .expect("hanging plugin spawns");

    let manifest = CapabilityManifest::new([Capability::Cancellation]);
    let started = Instant::now();
    let result = plugin.negotiate(1, &manifest, &[Capability::Cancellation]);

    assert_eq!(result, Err(PluginError::Timeout));
    // Timeout path kills and reaps the child; drop must not block either.
    drop(plugin);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn garbage_reply_is_a_malformed_response() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = tmp.path().join("garbage_plugin.py");
    std::fs::write(
        &script,
        "import sys\nfor line in sys.stdin:\n    print('not json', flush=True)\n",
    )
    .expect("write garbage fixture");
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_secs(5),
    )
    .expect("garbage plugin spawns");

    let manifest = CapabilityManifest::new([Capability::Cancellation]);
    let result = plugin.negotiate(1, &manifest, &[Capability::Cancellation]);
    assert_eq!(result, Err(PluginError::MalformedResponse));
    plugin.shutdown();
}

/// Plugin script that proves whether it was started (marker file) and then
/// answers `axvora.negotiate` with a fixed success response.
fn marker_plugin(tmp: &tempfile::TempDir) -> PathBuf {
    let marker = tmp.path().join("started.marker");
    let script = tmp.path().join("marker_plugin.py");
    std::fs::write(
        &script,
        format!(
            "import json, sys\n\
             open({marker:?}, 'w').write('started')\n\
             for line in sys.stdin:\n    \
                 req = json.loads(line)\n    \
                 required = req['params']['required']\n    \
                 print(json.dumps({{'jsonrpc': '2.0', 'id': req['id'], \
                     'result': {{'contract_version': 1, 'negotiated': required}}}}), flush=True)\n"
        ),
    )
    .expect("write marker fixture");
    script
}

#[test]
fn policy_denies_non_allowlisted_program_without_spawning() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = marker_plugin(&tmp);
    let marker = tmp.path().join("started.marker");
    // Empty allowlist: python3 is not admitted, script must never start.
    let policy = PluginPolicy::default();
    let manifest = CapabilityManifest::new([Capability::Cancellation]);

    let result = StdioPlugin::spawn_with_policy(
        &policy,
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_secs(1),
        &manifest,
    );

    assert_eq!(
        result.map(|_| ()).err(),
        Some(PluginError::PolicyDenied(PolicyDenial::ProgramNotAllowed))
    );
    assert!(!marker.exists(), "denied plugin process must never start");
}

#[test]
fn policy_denies_manifest_missing_required_capability_without_spawning() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = marker_plugin(&tmp);
    let marker = tmp.path().join("started.marker");
    let policy =
        PluginPolicy::new([python3()]).require_capabilities([Capability::FilesystemAccess]);
    let manifest = CapabilityManifest::new([Capability::Cancellation]);

    let result = StdioPlugin::spawn_with_policy(
        &policy,
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_secs(1),
        &manifest,
    );

    assert_eq!(
        result.map(|_| ()).err(),
        Some(PluginError::PolicyDenied(
            PolicyDenial::MissingCapabilities([Capability::FilesystemAccess].into_iter().collect())
        ))
    );
    assert!(
        !marker.exists(),
        "capability-denied plugin must never start"
    );
}

#[test]
fn policy_admits_allowlisted_program_with_required_capability() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = marker_plugin(&tmp);
    let marker = tmp.path().join("started.marker");
    let policy = PluginPolicy::new([python3()]).require_capabilities([Capability::Cancellation]);
    let manifest = CapabilityManifest::new([Capability::Cancellation, Capability::Embeddings]);

    let mut plugin = StdioPlugin::spawn_with_policy(
        &policy,
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_secs(5),
        &manifest,
    )
    .expect("policy admits plugin");

    let negotiated = plugin
        .negotiate(9, &manifest, &[Capability::Cancellation])
        .expect("negotiation succeeds");
    assert_eq!(negotiated, vec![Capability::Cancellation]);
    assert!(marker.exists());
    plugin.shutdown();
}

#[cfg(target_os = "macos")]
fn sandbox_probe_args(
    tmp: &tempfile::TempDir,
) -> (
    Vec<PathBuf>,
    String,
    PathBuf,
    PathBuf,
    std::net::TcpListener,
) {
    let root = std::fs::canonicalize(tmp.path()).expect("canonical root");
    let allowed_dir = root.join("allowed");
    std::fs::create_dir_all(&allowed_dir).expect("allowed dir");
    // Listener must outlive the probe: return it so the caller keeps the
    // port open for the control (unsandboxed) connection to succeed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("addr").port().to_string();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sandbox_probe.py");
    let denied = root.join("denied.txt");
    let allowed = allowed_dir.join("ok.txt");
    (
        vec![script, PathBuf::from(port), denied.clone(), allowed.clone()],
        allowed_dir.to_string_lossy().into_owned(),
        denied,
        allowed,
        listener,
    )
}

#[cfg(target_os = "macos")]
#[test]
fn sandboxed_plugin_write_and_network_are_denied() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (probe_paths, allowed_dir, denied, allowed, _listener) = sandbox_probe_args(&tmp);
    let probe_args: Vec<String> = probe_paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let policy = SandboxPolicy {
        write_paths: vec![PathBuf::from(&allowed_dir)],
        network: false,
        ..SandboxPolicy::default()
    };
    let mut plugin = StdioPlugin::spawn_sandboxed(
        &policy,
        &python3(),
        &probe_args.iter().map(String::as_str).collect::<Vec<_>>(),
        None,
        Duration::from_secs(5),
    )
    .expect("sandboxed plugin spawns");

    let response = plugin.request("{}").expect("probe responds");
    assert!(response.contains("write-denied:denied"), "{response}");
    assert!(response.contains("write-allowed:ok"), "{response}");
    assert!(response.contains("network:denied"), "{response}");
    // Documented macOS limitation: reads are broad (no read confinement).
    assert!(response.contains("read-etc:ok"), "{response}");
    assert!(!denied.exists());
    assert!(allowed.exists());
    plugin.shutdown();
}

#[cfg(target_os = "macos")]
#[test]
fn unsandboxed_control_plugin_can_write_and_connect() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (probe_paths, _allowed_dir, denied, _allowed, _listener) = sandbox_probe_args(&tmp);
    let probe_args: Vec<String> = probe_paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &probe_args.iter().map(String::as_str).collect::<Vec<_>>(),
        None,
        Duration::from_secs(5),
    )
    .expect("control plugin spawns");

    let response = plugin.request("{}").expect("probe responds");
    assert!(response.contains("write-denied:ok"), "{response}");
    assert!(response.contains("network:ok"), "{response}");
    assert!(denied.exists());
    plugin.shutdown();
}

#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
#[test]
fn landlock_sandbox_confines_read_write_and_network() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).expect("canonical root");
    let allowed_dir = root.join("allowed");
    std::fs::create_dir_all(&allowed_dir).expect("allowed dir");
    let denied_write = root.join("denied-write.txt");
    let allowed_write = allowed_dir.join("ok.txt");
    let secret = root.join("secret.txt");
    std::fs::write(&secret, "secret").expect("secret file");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("addr").port().to_string();
    // Copy the probe into the temp dir: Landlock rules do not match
    // accesses on virtiofs mounts (Docker Desktop /work), but do on the
    // container-local overlay under /tmp.
    let probe_dir = root.join("probe");
    std::fs::create_dir_all(&probe_dir).expect("probe dir");
    let script = probe_dir.join("sandbox_probe.sh");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sandbox_probe.sh"),
        &script,
    )
    .expect("copy probe script");
    let script_dir = probe_dir;

    let policy = SandboxPolicy {
        read_paths: [
            PathBuf::from("/usr"),
            PathBuf::from("/bin"),
            PathBuf::from("/lib"),
            PathBuf::from("/lib64"),
            script_dir,
        ]
        .into_iter()
        .filter(|path| path.is_dir())
        .collect(),
        write_paths: vec![allowed_dir.clone()],
        network: false,
    };
    let args: Vec<String> = vec![
        script.to_string_lossy().into_owned(),
        port,
        denied_write.to_string_lossy().into_owned(),
        allowed_write.to_string_lossy().into_owned(),
        secret.to_string_lossy().into_owned(),
    ];
    let mut plugin = StdioPlugin::spawn_sandboxed(
        &policy,
        Path::new("/bin/bash"),
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        None,
        Duration::from_secs(10),
    )
    .expect("landlock-sandboxed plugin spawns");

    let response = plugin.request("{}").expect("probe responds");
    assert!(response.contains("write-denied:denied"), "{response}");
    assert!(response.contains("write-allowed:ok"), "{response}");
    assert!(response.contains("network:denied"), "{response}");
    assert!(response.contains("read-denied:denied"), "{response}");
    assert!(!denied_write.exists());
    assert!(allowed_write.exists());
    plugin.shutdown();
}

#[test]
fn sandbox_with_missing_path_fails_closed() {
    let policy = SandboxPolicy {
        write_paths: vec![PathBuf::from("/definitely/not/here")],
        ..SandboxPolicy::default()
    };
    let result =
        StdioPlugin::spawn_sandboxed(&policy, &python3(), &[], None, Duration::from_secs(1));
    assert!(matches!(result.map(|_| ()), Err(PluginError::Sandbox(_))));
}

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
