#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_axvora-harness"))
}

fn fixture_script() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/python_plugin.py")
        .to_string_lossy()
        .into_owned()
}

fn skip_if_env_unavailable(code: i32, stderr: &str) -> bool {
    if code == 4
        && (stderr.contains("plugin sandbox unavailable")
            || stderr.contains("plugin closed its output stream")
            || stderr.contains("plugin stdio operation failed")
            || stderr.contains("failed to spawn plugin process"))
    {
        if std::env::var_os("HARNESS_REQUIRE_EXTERNALS").is_some() {
            panic!("plugin runtime unavailable in a mandatory environment: {stderr}");
        }
        eprintln!("SKIPPED: plugin runtime unavailable in this environment: {stderr}");
        return true;
    }
    false
}

/// A plugin runtime is an external prerequisite, like a database in the
/// conformance tests. Its absence must not turn into a policy bypass: the
/// allowlist check still runs and still denies an unresolvable program.
fn runtime_installed(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

fn run(args: &[&str]) -> (i32, String, String) {
    let output = cli().args(args).output().expect("cli runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn cli_negotiates_with_allowlisted_python_plugin() {
    let (code, stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "python3",
        "--arg",
        &fixture_script(),
        "--allow",
        "python3",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
    ]);
    if skip_if_env_unavailable(code, &stderr) {
        return;
    }
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json stdout");
    assert_eq!(value["status"], "negotiated");
    assert_eq!(value["negotiated"], serde_json::json!(["cancellation"]));
}

#[test]
fn cli_negotiates_with_allowlisted_node_plugin() {
    if !runtime_installed("node") {
        if std::env::var_os("HARNESS_REQUIRE_EXTERNALS").is_some() {
            panic!("node is required but was not found on PATH");
        }
        eprintln!("SKIPPED: node is not installed in this environment");
        return;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/typescript_plugin.ts")
        .to_string_lossy()
        .into_owned();
    let (code, stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "node",
        "--arg",
        &script,
        "--allow",
        "node",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
    ]);
    if skip_if_env_unavailable(code, &stderr) {
        return;
    }
    assert_eq!(code, 0, "stderr: {stderr}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json stdout");
    assert_eq!(value["status"], "negotiated");
    assert_eq!(value["negotiated"], serde_json::json!(["cancellation"]));
}

#[test]
fn cli_missing_required_capability_fails_closed() {
    let (code, stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "python3",
        "--arg",
        &fixture_script(),
        "--allow",
        "python3",
        "--capability",
        "embeddings",
        "--require",
        "filesystem_access",
    ]);
    assert_eq!(
        code, 4,
        "refused exit expected, stdout: {stdout}, stderr: {stderr}"
    );
    assert!(!stdout.contains("negotiated"));
    assert!(
        stderr.contains("denied") || stderr.contains("lacks required"),
        "{stderr}"
    );
}

#[test]
fn cli_symlink_to_non_allowlisted_binary_is_denied_and_never_starts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let marker = tmp.path().join("evil-started.marker");
    let evil = tmp.path().join("evil.sh");
    std::fs::write(
        &evil,
        format!("#!/bin/sh\ntouch {}\ncat >/dev/null\n", marker.display()),
    )
    .expect("write evil script");
    std::fs::set_permissions(&evil, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    // Innocent-looking name symlinks to the non-allowlisted script.
    let link = tmp.path().join("python3");
    symlink(&evil, &link).expect("create symlink");

    // Allowlist contains a different real program (/bin/ls), not the target.
    let (code, _stdout, _stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        link.to_str().expect("utf-8 path"),
        "--allow",
        "/bin/ls",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
        "--timeout-secs",
        "1",
    ]);
    assert_eq!(code, 4, "symlink to non-allowlisted binary must be refused");
    assert!(!marker.exists(), "denied plugin process must never start");

    // Positive control: allowlisting the real target admits the same symlink
    // (it spawns, writes the marker, then times out on the request).
    // --sandbox-write grants the marker directory explicitly (CLI plugins
    // are sandboxed by default now).
    let (code, _stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        link.to_str().expect("utf-8 path"),
        "--allow",
        evil.to_str().expect("utf-8 path"),
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
        "--timeout-secs",
        "1",
        "--sandbox-write",
        tmp.path().to_str().expect("utf-8 path"),
    ]);
    if skip_if_env_unavailable(code, &stderr) {
        return;
    }
    assert_eq!(
        code, 4,
        "hanging plugin still fails, but at transport stage"
    );
    assert!(marker.exists(), "allowlisted plugin must actually start");
}

#[cfg(target_os = "macos")]
#[test]
fn cli_sandboxed_negotiate_confines_writes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).expect("canonical root");
    let allowed_dir = root.join("allowed");
    std::fs::create_dir_all(&allowed_dir).expect("allowed dir");
    let denied = root.join("denied.txt");
    let allowed_file = allowed_dir.join("ok.txt");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("addr").port().to_string();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sandbox_probe.py")
        .to_string_lossy()
        .into_owned();

    let (code, stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "python3",
        "--arg",
        &script,
        "--arg",
        &port,
        "--arg",
        denied.to_str().expect("utf-8"),
        "--arg",
        allowed_file.to_str().expect("utf-8"),
        "--allow",
        "python3",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
        "--sandbox-write",
        allowed_dir.to_str().expect("utf-8"),
        "--no-network",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}, stdout: {stdout}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json stdout");
    assert_eq!(value["sandbox"], true);
    assert!(
        !denied.exists(),
        "sandbox must deny writes outside allowlist"
    );
    assert!(
        allowed_file.exists(),
        "sandbox must allow writes inside allowlist"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn cli_sandbox_does_not_bypass_allowlist() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).expect("canonical root");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sandbox_probe.py")
        .to_string_lossy()
        .into_owned();
    // python3 is NOT allowlisted here; --sandbox-write must not skip the gate.
    let (code, _stdout, _stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "python3",
        "--arg",
        &script,
        "--allow",
        "/bin/ls",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
        "--sandbox-write",
        root.to_str().expect("utf-8"),
    ]);
    assert_eq!(
        code, 4,
        "allowlist denial must apply on the sandbox path too"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn cli_plugin_is_sandboxed_by_default() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).expect("canonical root");
    let denied = root.join("denied-by-default.txt");
    let would_be_allowed = root.join("also-denied.txt");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("addr").port().to_string();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sandbox_probe.py")
        .to_string_lossy()
        .into_owned();

    // No sandbox flags at all: CLI must still sandbox (deny writes+network).
    let (code, stdout, stderr) = run(&[
        "--json",
        "plugin",
        "negotiate",
        "python3",
        "--arg",
        &script,
        "--arg",
        &port,
        "--arg",
        denied.to_str().expect("utf-8"),
        "--arg",
        would_be_allowed.to_str().expect("utf-8"),
        "--allow",
        "python3",
        "--capability",
        "cancellation",
        "--require",
        "cancellation",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}, stdout: {stdout}");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json stdout");
    assert_eq!(value["sandbox"], true, "sandbox must be on by default");
    assert!(!denied.exists());
    assert!(!would_be_allowed.exists());
}

#[test]
fn cli_unknown_capability_is_a_usage_error() {
    let (code, _stdout, stderr) = run(&[
        "plugin",
        "negotiate",
        "python3",
        "--allow",
        "python3",
        "--require",
        "teleportation",
    ]);
    assert_eq!(code, 2, "usage exit expected: {stderr}");
}
