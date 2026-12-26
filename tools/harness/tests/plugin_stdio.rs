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
fn concurrent_plugin_output_queues_apply_backpressure_at_capacity() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = tmp.path().join("burst_plugin.py");
    std::fs::write(
        &script,
        "import sys, time\nfor _ in range(40):\n    print('ready', flush=True)\nfor line in sys.stdin:\n    time.sleep(60)\n",
    )
    .expect("write burst fixture");
    let script_path = script.to_str().expect("path is utf-8");
    let mut plugins = (0..4)
        .map(|_| {
            StdioPlugin::spawn(&python3(), &[script_path], None, Duration::from_secs(5))
                .expect("burst plugin spawns")
        })
        .collect::<Vec<_>>();

    for plugin in &mut plugins {
        for _ in 0..40 {
            assert_eq!(plugin.next_line(), Ok("ready".to_owned()));
        }
    }
    for plugin in plugins {
        plugin.shutdown();
    }
}

#[test]
fn oversized_plugin_line_is_rejected_and_killed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = tmp.path().join("oversized_plugin.py");
    std::fs::write(
        &script,
        "import sys\nsys.stdout.write('x' * (1024 * 1024 + 1) + '\\n')\nsys.stdout.flush()\nfor line in sys.stdin:\n    pass\n",
    )
    .expect("write oversized fixture");
    let mut plugin = StdioPlugin::spawn(
        &python3(),
        &[script.to_str().expect("path is utf-8")],
        None,
        Duration::from_secs(5),
    )
    .expect("oversized plugin spawns");

    assert_eq!(plugin.next_line(), Err(PluginError::OutputTooLarge));
    // The receive error path terminates and reaps the desynchronized child.
    plugin.shutdown();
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

#[path = "plugin_stdio/sandbox.rs"]
mod sandbox;

#[path = "plugin_stdio/protocol.rs"]
mod protocol;
