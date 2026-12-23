use super::*;

#[test]
fn heartbeat_renews_lease_and_stale_worker_is_fenced_out() -> Result<(), Box<dyn std::error::Error>>
{
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    let outcome = axvora_harness::tasks::start(&harness, Some("T-A"))?;
    assert!(outcome.epoch >= 1);
    let before = axvora_harness::tasks::show(&harness, "T-A")?;
    let expires_before = before.lease.clone().ok_or("lease missing")?.expires_at;

    let epoch = axvora_harness::tasks::heartbeat(&harness, Some("T-A"))?;
    assert_eq!(epoch, outcome.epoch, "heartbeat keeps the fencing epoch");
    let after = axvora_harness::tasks::show(&harness, "T-A")?;
    let expires_after = after.lease.clone().ok_or("lease missing")?.expires_at;
    assert!(expires_after >= expires_before);

    // Expire the lease, then a second session takes over with a new epoch.
    expire_lease(&harness, "T-A")?;
    assert!(axvora_harness::tasks::complete(&harness, Some("T-A")).is_err());
    assert!(axvora_harness::tasks::release(&harness, Some("T-A")).is_err());
    let second = store::Harness::open(temp.path())?;
    second.ensure_session(Some("worker-b"))?;
    let takeover = axvora_harness::tasks::start(&second, Some("T-A"))?;
    assert!(
        takeover.epoch > outcome.epoch,
        "takeover must fence the old epoch"
    );

    // Stale worker: heartbeat and complete both refused.
    assert!(axvora_harness::tasks::heartbeat(&harness, Some("T-A")).is_err());
    assert!(axvora_harness::tasks::complete(&harness, Some("T-A")).is_err());
    assert!(
        axvora_harness::tasks::complete_fenced(&second, Some("T-A"), Some(outcome.epoch)).is_err()
    );
    assert!(
        axvora_harness::tasks::release_fenced(&second, Some("T-A"), Some(outcome.epoch)).is_err()
    );
    Ok(())
}

#[test]
fn interrupted_recovery_is_uncertain_and_never_auto_retried()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    let first = axvora_harness::tasks::start(&harness, Some("T-A"))?;
    expire_lease(&harness, "T-A")?;

    let recovered = harness.recover_expired_lease()?;
    assert_eq!(recovered.as_deref(), Some("T-A"));
    let task = axvora_harness::tasks::show(&harness, "T-A")?;
    assert_eq!(task.status, TaskStatus::Ready);
    assert!(
        task.execution_uncertain,
        "interrupted attempt must be uncertain"
    );

    // Auto-start must not pick it (only task in fixture).
    assert!(axvora_harness::tasks::start(&harness, None).is_err());

    // Explicit start acknowledges uncertainty and fences a new epoch.
    let resumed = axvora_harness::tasks::start(&harness, Some("T-A"))?;
    assert!(resumed.epoch > first.epoch);
    assert!(!axvora_harness::tasks::show(&harness, "T-A")?.execution_uncertain);
    Ok(())
}

#[test]
fn partial_external_side_effect_is_never_auto_retried() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;

    // The worker performs a non-idempotent external side effect, then
    // "crashes" (lease expires) before any harness commit.
    let effects = temp.path().join("external-effects.log");
    std::fs::write(&effects, "ran-once\n")?;
    expire_lease(&harness, "T-A")?;
    harness.recover_expired_lease()?;

    // Automation must not re-run the uncertain attempt.
    assert!(axvora_harness::tasks::start(&harness, None).is_err());
    assert_eq!(std::fs::read_to_string(&effects)?, "ran-once\n");

    // Explicit start acknowledges uncertainty; the harness itself still
    // does not re-execute the external effect (count stays 1 until an
    // operator deliberately re-runs the work outside the harness).
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    assert_eq!(std::fs::read_to_string(&effects)?, "ran-once\n");
    Ok(())
}

#[test]
fn verify_commit_is_fenced_against_concurrent_change() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    // Gate script tamper: a concurrent writer changes owner/updated_at
    // in tasks.json while gates run (outside the harness lock).
    std::fs::write(
        temp.path().join("tamper.py"),
        "import json, pathlib\np = pathlib.Path('.harness/tasks.json')\nd = json.loads(p.read_text())\nd['tasks'][0]['owner'] = 'intruder'\nd['tasks'][0]['updated_at'] = '2000-01-01T00:00:00Z'\np.write_text(json.dumps(d))\n",
    )?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"python3\", \"tamper.py\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"python3\", \"tamper.py\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;

    let result = axvora_harness::tasks::verify(&harness, Some("T-A"), &[], false);
    let error = result.err().ok_or("verify must refuse a fenced commit")?;
    assert!(
        error.to_string().contains("changed during verification"),
        "{error}"
    );
    assert_eq!(
        axvora_harness::tasks::show(&harness, "T-A")?.status,
        TaskStatus::Verifying,
        "fenced commit must not verify"
    );
    Ok(())
}

#[test]
fn crash_worker_child() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::var_os("AXVORA_CRASH_WORKER_ROOT") else {
        return Ok(());
    };
    let harness = store::Harness::open(std::path::Path::new(&root))?;
    // Startup must survive lock contention with the other worker:
    // retry session acquisition instead of dying on first LockTimeout.
    for _ in 0..240 {
        match harness.ensure_session(Some("crash-worker")) {
            Ok(_) => break,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    let target: u64 = std::env::var("AXVORA_CRASH_WORKER_TARGET")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(u64::MAX);
    let delay_ms: u64 = std::env::var("AXVORA_CRASH_WORKER_DELAY_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut successes: u64 = 0;
    while successes < target {
        match harness.mutate(|snapshot| {
            snapshot.state.tasks_completed_this_session = snapshot
                .state
                .tasks_completed_this_session
                .saturating_add(1);
            Ok(())
        }) {
            Ok(()) => {
                successes = successes.saturating_add(1);
                if delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
        }
    }
    if let Some(marker) = std::env::var_os("AXVORA_CRASH_WORKER_MARKER") {
        std::fs::write(marker, b"done")?;
    }
    Ok(())
}

#[test]
fn process_kill_mid_commit_recovers_consistent_state() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let exe = std::env::current_exe()?;
    let mut child = std::process::Command::new(exe)
        .env("AXVORA_CRASH_WORKER_ROOT", temp.path())
        .args(["--exact", "concurrency::crash_worker_child", "--nocapture"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    // Wait until the worker has committed several increments.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut observed = 0_u64;
    while std::time::Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(temp.path().join(".harness/state.json"))
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        {
            observed = value
                .get("tasks_completed_this_session")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if observed >= 5 {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(observed >= 5, "worker did not make progress: {observed}");

    child.kill()?; // SIGKILL mid-commit-loop
    child.wait()?;

    // The killed worker may have left its lock file behind. Recovery is
    // explicit: with stale threshold 0 and the owner pid dead, the next
    // opener steals the stale lock instead of corrupting state.
    let mut harness = store::Harness::open(temp.path())?;
    harness.config.execution.stale_lock_secs = 0;
    harness.config.execution.lock_timeout_ms = 2_000;
    let recovered = harness.snapshot()?;
    assert!(recovered.state.tasks_completed_this_session >= 5);
    assert!(!temp.path().join(".harness/snapshot-journal.json").exists());
    assert!(!temp.path().join(".harness/.lock").exists());
    Ok(())
}

fn spawn_crash_worker(
    root: &std::path::Path,
    target: u64,
    marker: &std::path::Path,
    delay_ms: u64,
) -> Result<std::process::Child, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    Ok(std::process::Command::new(exe)
        .env("AXVORA_CRASH_WORKER_ROOT", root)
        .env("AXVORA_CRASH_WORKER_TARGET", target.to_string())
        .env("AXVORA_CRASH_WORKER_MARKER", marker)
        .env("AXVORA_CRASH_WORKER_DELAY_MS", delay_ms.to_string())
        .args(["--exact", "concurrency::crash_worker_child", "--nocapture"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?)
}

fn read_counter(root: &std::path::Path) -> u64 {
    std::fs::read_to_string(root.join(".harness/state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("tasks_completed_this_session")
                .and_then(serde_json::Value::as_u64)
        })
        .unwrap_or(0)
}

#[test]
fn multi_process_recovery_survivor_loses_no_updates() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    // Fast stale-lock recovery so the survivor can steal a dead worker's
    // lock within the test budget (production default is 300s).
    let config_path = temp.path().join(".harness/config.toml");
    let config = std::fs::read_to_string(&config_path)?;
    let config = config
        .replace("stale_lock_secs = 300", "stale_lock_secs = 1")
        .replace("lock_timeout_ms = 10000", "lock_timeout_ms = 2000");
    assert!(
        config.contains("stale_lock_secs = 1"),
        "config patch applied"
    );
    std::fs::write(&config_path, config)?;

    let marker_a = temp.path().join("worker-a.done");
    let marker_b = temp.path().join("worker-b.done");
    // A is paced (5 ms between commits) so lock contention stays a
    // realistic race without starving B's fsync-heavy mutations.
    let mut worker_a = spawn_crash_worker(temp.path(), 1_000_000, &marker_a, 5)?;
    let mut worker_b = spawn_crash_worker(temp.path(), 40, &marker_b, 0)?;

    // Both processes make progress concurrently.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while read_counter(temp.path()) < 5 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(read_counter(temp.path()) >= 5, "workers made no progress");

    // Kill A mid-commit-loop; B must recover (stale lock / journal) alone.
    worker_a.kill()?;
    worker_a.wait()?;
    assert!(!marker_a.exists());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !marker_b.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        marker_b.exists(),
        "survivor did not finish its 40 mutations"
    );
    worker_b.wait()?;

    let harness = store::Harness::open(temp.path())?;
    let final_snapshot = harness.snapshot()?;
    let committed = final_snapshot.state.tasks_completed_this_session;
    assert!(committed >= 40, "survivor updates lost: {committed}");
    assert!(!temp.path().join(".harness/snapshot-journal.json").exists());
    assert!(!temp.path().join(".harness/.lock").exists());

    // Exactly-one increment afterwards: no phantom/lost update.
    harness.mutate(|snapshot| {
        snapshot.state.tasks_completed_this_session += 1;
        Ok(())
    })?;
    assert_eq!(
        harness.snapshot()?.state.tasks_completed_this_session,
        committed + 1
    );
    Ok(())
}
