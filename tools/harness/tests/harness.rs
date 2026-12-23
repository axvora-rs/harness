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

    let (_empty, empty_goals) = axvora_harness::audit::status_with_goals(&harness)?;
    assert!(empty_goals.goal_counts.is_empty());
    assert_eq!(empty_goals.open_goal_blockers, 0);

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

    let (_report, goals) = axvora_harness::audit::status_with_goals(&harness)?;
    assert_eq!(goals.goal_counts.get("draft"), Some(&1));
    assert_eq!(goals.open_goal_blockers, 0);

    goal::block(
        &harness,
        &goal.id,
        BlockerKind::External,
        "waiting on upstream",
        None,
    )?;
    let (_blocked, blocked_goals) = axvora_harness::audit::status_with_goals(&harness)?;
    assert_eq!(blocked_goals.goal_counts.get("draft"), Some(&1));
    assert_eq!(blocked_goals.open_goal_blockers, 1);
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

#[path = "harness/recovery.rs"]
mod recovery;

#[path = "harness/concurrency.rs"]
mod concurrency;

#[path = "harness/verification.rs"]
mod verification;
