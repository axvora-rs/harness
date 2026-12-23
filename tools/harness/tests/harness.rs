//! Harness self-tests: invariants that prevent false completion.

use std::collections::BTreeMap;

use axvora_harness::evaluate;
use axvora_harness::gates;
use axvora_harness::graph;
use axvora_harness::model::TaskStatus;
use axvora_harness::store;
use axvora_harness::tasks;

#[test]
fn all_evaluation_scenarios_pass() -> Result<(), Box<dyn std::error::Error>> {
    let report = evaluate::run_all()?;
    let failures: Vec<String> = report
        .results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} {}: {}", result.id, result.name, result.detail))
        .collect();
    assert!(
        failures.is_empty(),
        "failed scenarios:\n{}",
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn illegal_transitions_are_rejected() {
    assert!(!TaskStatus::Ready.can_transition_to(TaskStatus::Verified));
    assert!(!TaskStatus::Pending.can_transition_to(TaskStatus::InProgress));
    assert!(TaskStatus::Ready.can_transition_to(TaskStatus::InProgress));
    assert!(TaskStatus::Ready.can_transition_to(TaskStatus::Failed));
    assert!(TaskStatus::Verifying.can_transition_to(TaskStatus::Verified));
}

#[test]
fn cycle_detection_returns_a_path() -> Result<(), Box<dyn std::error::Error>> {
    let mut nodes = BTreeMap::new();
    nodes.insert("A".to_owned(), vec!["B".to_owned()]);
    nodes.insert("B".to_owned(), vec!["C".to_owned()]);
    nodes.insert("C".to_owned(), vec!["A".to_owned()]);
    let cycle = graph::detect_cycle(&nodes).ok_or("cycle not detected")?;
    assert_eq!(cycle.first(), cycle.last());
    assert!(cycle.len() >= 2);
    Ok(())
}

#[test]
fn secrets_are_redacted_from_output() {
    let redacted = gates::redact("TOKEN=supersecretvalue\nAuthorization: Bearer abcdefgh");
    assert!(!redacted.contains("supersecretvalue"));
    assert!(!redacted.contains("abcdefgh"));
    assert!(redacted.contains("<redacted>"));
}

#[test]
fn skipped_tests_are_detected() {
    assert!(gates::nonzero_skip("3 tests run: 2 passed, 1 skipped").is_some());
    assert!(gates::nonzero_skip("12 tests run: 12 passed, 0 skipped").is_none());
    assert!(gates::nonzero_skip("no summary here").is_none());
}

#[test]
fn init_is_idempotent() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let first = store::init(temp.path())?;
    assert!(first.created.contains(&"config.toml".to_owned()));
    let second = store::init(temp.path())?;
    assert!(second.created.is_empty());
    let harness = store::Harness::open(temp.path())?;
    let snapshot = harness.snapshot()?;
    assert!(snapshot.tasks.tasks.is_empty());
    Ok(())
}

#[test]
fn status_reports_persistent_goals() -> Result<(), Box<dyn std::error::Error>> {
    use axvora_harness::goal::{self, AcceptanceSpec, CreateRequest};
    use axvora_harness::model::BlockerKind;

    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;

    let empty = axvora_harness::audit::status(&harness)?;
    assert!(empty.goal_counts.is_empty());
    assert_eq!(empty.open_goal_blockers, 0);

    let goal = goal::create(
        &harness,
        CreateRequest {
            title: "Status goal".to_owned(),
            objective: "Make persistent goals visible in status".to_owned(),
            requirements: Vec::new(),
            acceptance: vec![AcceptanceSpec {
                statement: "status lists the goal".to_owned(),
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
    )?;

    let report = axvora_harness::audit::status(&harness)?;
    assert_eq!(report.goal_counts.get("draft"), Some(&1));
    assert_eq!(report.open_goal_blockers, 0);

    goal::block(
        &harness,
        &goal.id,
        BlockerKind::External,
        "waiting on upstream",
        None,
    )?;
    let blocked = axvora_harness::audit::status(&harness)?;
    assert_eq!(blocked.goal_counts.get("draft"), Some(&1));
    assert_eq!(blocked.open_goal_blockers, 1);
    Ok(())
}

#[test]
fn handoff_preserves_persistent_goals() -> Result<(), Box<dyn std::error::Error>> {
    use axvora_harness::goal::{self, AcceptanceSpec, CreateRequest};
    use axvora_harness::model::BlockerKind;

    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;

    let goal = goal::create(
        &harness,
        CreateRequest {
            title: "Handoff goal".to_owned(),
            objective: "Carry goal state across sessions".to_owned(),
            requirements: Vec::new(),
            acceptance: vec![AcceptanceSpec {
                statement: "handoff lists the goal".to_owned(),
                requirement: None,
                gate: None,
            }],
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit: Some(10_000),
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )?;
    let active = goal::activate(&harness, &goal.id, "test", Some("bounded pilot"))?;
    assert_eq!(active.status.as_str(), "active");

    harness.write_handoff(&[])?;
    let handoff_path = temp.path().join(".harness/handoff.md");
    let handoff = std::fs::read_to_string(&handoff_path)?;
    assert!(
        handoff.contains(&goal.id),
        "handoff is missing the goal id:\n{handoff}"
    );
    assert!(
        handoff.contains("[active]"),
        "handoff is missing the goal status:\n{handoff}"
    );
    assert!(
        handoff.contains("tokens 0/10000"),
        "handoff is missing the goal budget use:\n{handoff}"
    );

    goal::block(
        &harness,
        &goal.id,
        BlockerKind::External,
        "waiting on upstream",
        None,
    )?;
    harness.write_handoff(&[])?;
    let blocked = std::fs::read_to_string(&handoff_path)?;
    assert!(
        blocked.contains("[blocked]"),
        "handoff is missing the blocked status:\n{blocked}"
    );
    assert!(
        blocked.contains("waiting on upstream"),
        "handoff is missing the open goal blocker:\n{blocked}"
    );
    Ok(())
}

#[test]
fn handoff_ends_session_and_resume_starts_a_fresh_budget() -> Result<(), Box<dyn std::error::Error>>
{
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let harness = store::Harness::open(temp.path())?;
    let first_session = harness.ensure_session(None)?;
    harness.mutate(|snapshot| {
        snapshot.state.tasks_completed_this_session = 20;
        Ok(())
    })?;

    harness.write_handoff(&[])?;
    let handed_off = harness.snapshot()?;
    assert!(handed_off.state.session.is_none());
    assert_eq!(handed_off.state.tasks_completed_this_session, 20);

    let second_session = harness.ensure_session(None)?;
    let resumed = harness.snapshot()?;
    assert_ne!(first_session, second_session);
    assert_eq!(resumed.state.tasks_completed_this_session, 0);
    Ok(())
}

#[test]
fn interrupted_task_with_remaining_attempts_returns_to_ready()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"resume safely\"]\nimplementation = [\".\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    std::fs::write(
        temp.path().join(".harness/quality-gates.toml"),
        "[[gates]]\nid = \"ok\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;

    let harness = store::Harness::open(temp.path())?;
    tasks::sync(&harness)?;
    tasks::start(&harness, Some("T-A"))?;
    harness.mutate(|snapshot| {
        if let Some(task) = snapshot.tasks.by_id_mut("T-A")
            && let Some(lease) = &mut task.lease
        {
            lease.expires_at = "2000-01-01T00:00:00Z".to_owned();
        }
        Ok(())
    })?;

    assert_eq!(harness.recover_expired_lease()?.as_deref(), Some("T-A"));
    let task = tasks::show(&harness, "T-A")?;
    assert_eq!(task.attempts, 1);
    assert_eq!(task.max_attempts, 3);
    assert_eq!(task.status, TaskStatus::Ready);
    Ok(())
}

#[test]
fn exhausted_start_persists_failure_and_allows_explicit_retry()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let harness = store::Harness::open(temp.path())?;
    tasks::sync(&harness)?;
    harness.mutate(|snapshot| {
        let task = snapshot
            .tasks
            .by_id_mut("T-A")
            .ok_or_else(|| axvora_harness::error::HarnessError::Usage("missing task".into()))?;
        task.attempts = task.max_attempts;
        Ok(())
    })?;

    assert!(matches!(
        tasks::start(&harness, Some("T-A")),
        Err(axvora_harness::error::HarnessError::Blocked(_))
    ));
    let failed = tasks::show(&harness, "T-A")?;
    assert_eq!(failed.status, TaskStatus::Failed);
    assert!(failed.last_failure.is_some());
    assert!(failed.owner.is_none());
    assert!(failed.lease.is_none());
    assert!(
        harness
            .snapshot()?
            .state
            .active_tasks
            .values()
            .all(|active| active != "T-A")
    );
    assert!(tasks::retry(&harness, Some("T-A"), false).is_err());

    assert_eq!(tasks::retry(&harness, Some("T-A"), true)?, "T-A");
    assert_eq!(tasks::show(&harness, "T-A")?.status, TaskStatus::Ready);
    assert_eq!(
        tasks::start(&harness, Some("T-A"))?.status,
        TaskStatus::InProgress
    );
    assert_eq!(tasks::show(&harness, "T-A")?.attempts, 1);
    Ok(())
}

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

fn expire_lease(harness: &store::Harness, task_id: &str) -> Result<(), Box<dyn std::error::Error>> {
    harness.mutate(|snapshot| {
        let task = snapshot
            .tasks
            .by_id_mut(task_id)
            .ok_or_else(|| axvora_harness::error::HarnessError::Usage("task missing".to_owned()))?;
        if let Some(lease) = &mut task.lease {
            lease.expires_at = "2000-01-01T00:00:00Z".to_owned();
        }
        Ok(())
    })?;
    Ok(())
}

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
        .args(["--exact", "crash_worker_child", "--nocapture"])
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
        .args(["--exact", "crash_worker_child", "--nocapture"])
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

#[test]
fn evidence_fingerprint_tracks_only_resolved_local_dependencies()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"unrelated\"]\nresolver = \"2\"\n",
    )?;
    for (name, dependencies) in [
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", ""),
        ("unrelated", ""),
    ] {
        std::fs::create_dir_all(root.join(name).join("src"))?;
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependencies}"
            ),
        )?;
        std::fs::write(
            root.join(name).join("src/lib.rs"),
            "pub fn value() -> u8 { 1 }\n",
        )?;
    }
    let lock = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .output()?;
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    store::init(root)?;
    std::fs::write(
        root.join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"a/src\"]\ngates = [\"fmt\"]\n",
    )?;
    let harness = store::Harness::open(root)?;
    let requirement = harness.requirements()?.requirements.remove(0);
    let gates = harness.gates()?;
    let baseline = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;

    std::fs::write(root.join("b/src/lib.rs"), "pub fn value() -> u8 { 2 }\n")?;
    let dependency_changed = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;
    assert_ne!(
        baseline.digest,
        dependency_changed.digest,
        "baseline inputs: {:?}; changed inputs: {:?}",
        baseline.files.keys().collect::<Vec<_>>(),
        dependency_changed.files.keys().collect::<Vec<_>>()
    );

    std::fs::write(
        root.join("unrelated/src/lib.rs"),
        "pub fn value() -> u8 { 3 }\n",
    )?;
    let unrelated_changed = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;
    assert_eq!(dependency_changed.digest, unrelated_changed.digest);
    Ok(())
}

fn prepare_verification_fixture(
    root: &std::path::Path,
    gates: &str,
) -> Result<store::Harness, Box<dyn std::error::Error>> {
    store::init(root)?;
    std::fs::write(root.join("src.rs"), "pub fn value() -> u8 { 1 }\n")?;
    std::fs::write(
        root.join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\ngates = [\"component\", \"workspace\"]\nrequired_level = \"unit\"\n",
    )?;
    std::fs::write(root.join(".harness/quality-gates.toml"), gates)?;
    Ok(store::Harness::open(root)?)
}

#[test]
fn workspace_gate_failure_preserves_component_verification()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = axvora_harness::tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(
        report.verification_status,
        axvora_harness::model::VerificationStatus::ComponentVerified
    );
    let task = axvora_harness::tasks::show(&harness, "T-A")?;
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.verification_status, report.verification_status);
    Ok(())
}

#[test]
fn missing_integration_gate_is_reported_as_integration_blocked()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"integration\"\ncommand = [\"axvora-missing-gate-command\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = axvora_harness::tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(
        report.verification_status,
        axvora_harness::model::VerificationStatus::IntegrationBlocked
    );
    Ok(())
}

#[test]
fn completed_task_can_be_reviewed_by_a_new_session_without_an_active_lease()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;

    harness.ensure_session(Some("independent-reviewer"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "independent", &[])?;
    assert_eq!(
        axvora_harness::tasks::show(&harness, "T-A")?.status,
        TaskStatus::Verifying
    );
    Ok(())
}

#[test]
fn agents_receive_distinct_sessions_and_cannot_take_each_others_task()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\n\n[[requirements]]\nid = \"B\"\ntitle = \"B\"\nimplementation = [\"src.rs\"]\n",
    )?;
    let first = store::Harness::open(temp.path())?;
    let second = store::Harness::open(temp.path())?;
    axvora_harness::tasks::sync(&first)?;
    let first_session = first.ensure_session(Some("agent-a"))?;
    let second_session = second.ensure_session(Some("agent-b"))?;
    assert_ne!(first_session, second_session);

    axvora_harness::tasks::start(&first, Some("T-A"))?;
    axvora_harness::tasks::start(&second, Some("T-B"))?;
    assert!(axvora_harness::tasks::complete(&second, Some("T-A")).is_err());
    assert_eq!(axvora_harness::tasks::complete(&first, None)?, "T-A");
    assert_eq!(axvora_harness::tasks::complete(&second, None)?, "T-B");
    let snapshot = first.snapshot()?;
    assert_eq!(snapshot.state.active_tasks.len(), 0);
    Ok(())
}

#[test]
fn completing_one_task_preserves_another_active_task_in_the_same_session()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\ngates = [\"component\", \"workspace\"]\nrequired_level = \"unit\"\n\n[[requirements]]\nid = \"B\"\ntitle = \"B\"\nimplementation = [\"src.rs\"]\n",
    )?;
    std::fs::write(
        temp.path().join(".harness/quality-gates.toml"),
        "[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    std::fs::write(temp.path().join("src.rs"), "pub fn value() -> u8 { 1 }\n")?;

    let harness = store::Harness::open(temp.path())?;
    tasks::sync(&harness)?;
    let session = harness.ensure_session(None)?;
    tasks::start(&harness, Some("T-A"))?;
    tasks::start(&harness, Some("T-B"))?;
    assert_eq!(
        harness
            .snapshot()?
            .state
            .active_tasks
            .get(&session)
            .map(String::as_str),
        Some("T-B")
    );

    tasks::complete(&harness, Some("T-A"))?;
    tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(report.status, TaskStatus::Verified);
    assert_eq!(
        harness
            .snapshot()?
            .state
            .active_tasks
            .get(&session)
            .map(String::as_str),
        Some("T-B")
    );
    assert_eq!(tasks::complete(&harness, None)?, "T-B");
    Ok(())
}
