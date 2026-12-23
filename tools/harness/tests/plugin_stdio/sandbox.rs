use super::*;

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
