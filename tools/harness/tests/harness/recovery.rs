use super::*;

#[test]
fn snapshot_recovers_a_multi_file_transaction_journal() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;
    let mut snapshot = harness.snapshot()?;
    snapshot.state.tasks_completed_this_session = 7;
    let files = serde_json::json!({
        "tasks.json": serde_json::to_vec(&snapshot.tasks)?,
        "state.json": serde_json::to_vec(&snapshot.state)?,
        "blockers.json": serde_json::to_vec(&snapshot.blockers)?,
    });
    std::fs::write(
        temp.path().join(".harness/snapshot-journal.json"),
        serde_json::to_vec(&serde_json::json!({"files": files}))?,
    )?;

    let recovered = harness.snapshot()?;
    assert_eq!(recovered.state.tasks_completed_this_session, 7);
    assert!(!temp.path().join(".harness/snapshot-journal.json").exists());
    Ok(())
}

#[test]
fn stale_lock_recovery_keeps_a_live_local_owner() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let mut harness = store::Harness::open(temp.path())?;
    harness.config.execution.lock_timeout_ms = 25;
    harness.config.execution.stale_lock_secs = 0;
    let host = std::process::Command::new("hostname")
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())?;
    let lock = temp.path().join(".harness/.lock");
    std::fs::write(
        &lock,
        format!(
            "pid={} at=2000-01-01T00:00:00Z host={host}\n",
            std::process::id()
        ),
    )?;

    let result = harness.mutate(|_| Ok(()));
    assert!(matches!(
        result,
        Err(axvora_harness::error::HarnessError::LockTimeout(_))
    ));
    assert!(lock.exists());
    Ok(())
}

#[test]
fn corrupt_journal_fails_closed_and_preserves_live_files() -> Result<(), Box<dyn std::error::Error>>
{
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;
    let tasks_before = std::fs::read(temp.path().join(".harness/tasks.json"))?;
    // Truncated journal (crash mid-journal-write simulation).
    std::fs::write(
        temp.path().join(".harness/snapshot-journal.json"),
        b"{\"files\":{\"tasks.json\":[1,2,",
    )?;

    let result = harness.snapshot();
    assert!(matches!(
        result,
        Err(axvora_harness::error::HarnessError::State(_))
    ));
    assert_eq!(
        std::fs::read(temp.path().join(".harness/tasks.json"))?,
        tasks_before,
        "live files must be untouched when the journal cannot be parsed"
    );
    assert!(temp.path().join(".harness/snapshot-journal.json").exists());
    Ok(())
}

#[test]
fn lock_release_never_removes_a_foreign_owner_lock() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;
    let lock = temp.path().join(".harness/.lock");

    harness.mutate(|_| {
        // Simulate a stale-steal: another owner replaced the lock file
        // while we held it. Our release must not delete their lock.
        std::fs::write(&lock, "pid=424242 at=2999-01-01T00:00:00Z host=other\n")?;
        Ok(())
    })?;

    assert!(lock.exists(), "foreign lock must survive our release");
    assert!(std::fs::read_to_string(&lock)?.contains("pid=424242"));
    Ok(())
}

#[test]
fn concurrent_mutations_are_serialized_without_loss() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let root = temp.path().to_path_buf();

    let handles: Vec<_> = (0..4)
        .map(|_| {
            let root = root.clone();
            std::thread::spawn(move || -> Result<(), String> {
                let harness = store::Harness::open(&root).map_err(|error| error.to_string())?;
                for _ in 0..5 {
                    harness
                        .mutate(|snapshot| {
                            snapshot.state.tasks_completed_this_session += 1;
                            Ok(())
                        })
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            })
        })
        .collect();
    for handle in handles {
        match handle.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error.into()),
            Err(_) => panic!("worker thread panicked"),
        }
    }

    let harness = store::Harness::open(temp.path())?;
    let snapshot = harness.snapshot()?;
    assert_eq!(snapshot.state.tasks_completed_this_session, 20);
    assert!(!temp.path().join(".harness/snapshot-journal.json").exists());
    assert!(!temp.path().join(".harness/.lock").exists());
    Ok(())
}
