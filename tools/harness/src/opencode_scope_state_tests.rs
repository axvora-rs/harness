use super::*;

#[test]
fn crashed_run_directories_are_reclaimed_but_live_and_fresh_ones_are_kept() {
    let temp = tempfile::tempdir().expect("tempdir");
    // A real, already-exited process gives a provably dead pid.
    let mut child = Command::new("true").spawn().expect("child");
    let dead_pid = child.id();
    child.wait().expect("wait");
    let stale = temp
        .path()
        .join(format!("run-config-{dead_pid}-{}-0", 0u128));
    let live = temp
        .path()
        .join(format!("run-config-{}-{}-0", std::process::id(), 0u128));
    let fresh = temp
        .path()
        .join(format!("run-config-{dead_pid}-{}-1", u128::MAX / 2));
    fs::create_dir(&stale).expect("stale");
    fs::create_dir(&live).expect("live");
    fs::create_dir(&fresh).expect("fresh");
    let removed = recover_stale_run_directories(temp.path(), std::time::Duration::from_secs(60));
    assert_eq!(removed, 1);
    assert!(!stale.exists());
    assert!(
        live.exists(),
        "an active run directory must never be reclaimed"
    );
    assert!(fresh.exists());
}

#[test]
fn caller_directories_are_never_mutated() {
    let temp = tempfile::tempdir().expect("tempdir");
    let caller_home = temp.path().join("caller-home");
    let caller_data = temp.path().join("caller-data");
    fs::create_dir_all(&caller_home).expect("home");
    fs::create_dir_all(&caller_data).expect("data");
    fs::write(caller_home.join("auth.json"), "sentinel").expect("sentinel");
    fs::write(caller_data.join("opencode.db"), "sentinel").expect("sentinel");
    let project = temp.path().join("project");
    fs::create_dir(&project).expect("project");

    let config = external(&project);
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");

    assert_eq!(
        fs::read_to_string(caller_home.join("auth.json")).expect("auth"),
        "sentinel"
    );
    assert_eq!(
        fs::read_to_string(caller_data.join("opencode.db")).expect("db"),
        "sentinel"
    );
    assert_eq!(fs::read_dir(&caller_home).expect("home entries").count(), 1);
    assert_eq!(fs::read_dir(&caller_data).expect("data entries").count(), 1);

    let _ = fs::remove_dir_all(directory);
}
