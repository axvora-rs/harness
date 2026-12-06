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
