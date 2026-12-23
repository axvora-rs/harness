#![allow(clippy::expect_used)]

use super::*;

#[test]
fn lock_is_exclusive_and_reusable_after_release() {
    let directory = tempfile::tempdir().expect("tempdir");
    let first =
        InstallLock::acquire_for(directory.path(), Duration::from_millis(50)).expect("first lock");
    assert!(InstallLock::acquire_for(directory.path(), Duration::from_millis(50)).is_err());
    drop(first);

    // Reacquire uses a longer budget than the exclusivity probe: CI load can
    // delay flock release visibility after Drop by more than one 25ms poll.
    let _reacquired = InstallLock::acquire_for(directory.path(), Duration::from_millis(500))
        .expect("lock released");
}

#[test]
fn snapshot_restores_owned_files_and_configuration() {
    let directory = tempfile::tempdir().expect("tempdir");
    let config = paths::codex_config(directory.path());
    let managed = paths::codex_hooks(directory.path());
    fs::create_dir_all(config.parent().expect("parent")).expect("directory");
    fs::write(&config, "before").expect("config");
    fs::write(&managed, "before").expect("managed");
    let mut snapshot = Snapshot::capture(
        directory.path(),
        Client::Codex,
        &config,
        std::slice::from_ref(&managed),
    )
    .expect("capture");
    snapshot
        .prepare(
            Some(b"after"),
            &[(managed.clone(), Some(b"after".to_vec()))],
            &snapshot.originals(),
        )
        .expect("prepare");
    snapshot
        .apply(
            directory.path(),
            Some(b"after"),
            &[(managed.clone(), Some(b"after".to_vec()))],
        )
        .expect("apply");
    snapshot.commit().expect("commit");

    let report = rollback(directory.path(), Client::Codex).expect("rollback");
    assert_eq!(fs::read_to_string(&config).expect("config"), "before");
    assert_eq!(fs::read_to_string(&managed).expect("managed"), "before");
    assert_eq!(report.restored_files, vec![managed]);
}

#[test]
fn rollback_refuses_concurrent_edits() {
    let directory = tempfile::tempdir().expect("tempdir");
    let config = paths::codex_config(directory.path());
    fs::create_dir_all(config.parent().expect("parent")).expect("directory");
    fs::write(&config, "before").expect("config");
    let mut snapshot = Snapshot::capture(
        directory.path(),
        Client::Codex,
        &config,
        &[paths::codex_hooks(directory.path())],
    )
    .expect("capture");
    let files = vec![(
        paths::codex_hooks(directory.path()),
        Some(b"after".to_vec()),
    )];
    snapshot
        .prepare(Some(b"after"), &files, &snapshot.originals())
        .expect("prepare");
    snapshot
        .apply(directory.path(), Some(b"after"), &files)
        .expect("apply");
    snapshot.commit().expect("commit");
    fs::write(&config, "user edit").expect("user edit");
    let error = rollback(directory.path(), Client::Codex).expect_err("must refuse");
    assert!(error.to_string().contains("concurrent edits"), "{error}");
    assert_eq!(fs::read_to_string(&config).expect("config"), "user edit");
}

#[test]
fn rollback_recovers_an_interrupted_install() {
    let directory = tempfile::tempdir().expect("tempdir");
    let root = directory.path();
    let config = paths::codex_config(root);
    let hooks = paths::codex_hooks(root);
    fs::create_dir_all(config.parent().expect("parent")).expect("directory");
    fs::write(&config, "original config").expect("config");
    let mut snapshot =
        Snapshot::capture(root, Client::Codex, &config, std::slice::from_ref(&hooks))
            .expect("capture");
    snapshot
        .prepare(
            Some(b"new config"),
            &[(hooks.clone(), Some(b"new hooks".to_vec()))],
            &snapshot.originals(),
        )
        .expect("prepare");
    fs::write(&hooks, "new hooks").expect("interrupted write");
    assert!(ensure_ready(root, Client::Codex).is_err());
    rollback(root, Client::Codex).expect("rollback");
    assert_eq!(
        fs::read_to_string(config).expect("config"),
        "original config"
    );
    assert!(!hooks.exists());
}
