mod support;

use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

use axvora_harness::{
    agents::{ExecutionRecord, ExecutionStatus, RunOptions, RunReport, Usage, execution},
    error::HarnessError,
    model::{Lease, SessionInfo, Task, TaskStatus},
    store::{Harness, now_rfc3339, plus_seconds},
};

use support::MockMode;

fn config(binary: &Path, external: bool) -> String {
    let providers = if external {
        "external_providers = [\"opencode\"]\nlocal_providers = [\"ollama\"]"
    } else {
        "local_providers = [\"ollama\"]"
    };
    format!(
        r#"
[execution]
max_concurrent_agents = 1

[runtimes.opencode]
kind = "opencode"
binary = "{}"
{providers}
endpoint = "http://127.0.0.1:11434"
timeout_secs = 20
discover_models = {discover_models}

[models.local]
model = "ollama/test:1b"

[models.remote]
model = "opencode/mock-model"

[agents.builder]
runtime = "opencode"
model = "local"

[agents.remote]
runtime = "opencode"
model = "remote"

[routing]
default_agent = "builder"
default_data_classification = "restricted"
max_external_classification = "public"
"#,
        binary.display(),
        discover_models = !external,
    )
}

fn run_options(prompt: &str) -> RunOptions {
    RunOptions {
        prompt: Some(prompt.to_owned()),
        ..RunOptions::default()
    }
}

fn wait_for_running(h: &Harness) -> ExecutionRecord {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(record) = execution::list(h)
            .unwrap_or_else(|error| panic!("{error}"))
            .into_iter()
            .find(|record| record.status == ExecutionStatus::Running)
        {
            return record;
        }
        assert!(Instant::now() < deadline, "execution did not start");
        thread::sleep(Duration::from_millis(25));
    }
}

fn process_alive(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .arg("-0")
        .arg(pid.to_string())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn successful_execution_records_usage_and_output() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Success);
    axvora_harness::store::init(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(
        directory.path().join(".harness/config.toml"),
        config(&script, false),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let harness = Harness::open(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    let report =
        execution::run(&harness, run_options("hello")).unwrap_or_else(|error| panic!("{error}"));
    let record = report
        .execution
        .as_ref()
        .unwrap_or_else(|| panic!("record"));
    assert_eq!(record.status, ExecutionStatus::Succeeded);
    assert_eq!(record.event_count, 2);
    assert!(matches!(
        record.usage,
        Usage::Reported {
            input_tokens: 1,
            output_tokens: 1,
            ..
        }
    ));
    assert_eq!(report.output.as_deref(), Some("ok"));
    assert_eq!(
        execution::list(&harness)
            .unwrap_or_else(|error| panic!("{error}"))
            .len(),
        1
    );
    let metrics = execution::performance(&harness).unwrap_or_else(|error| panic!("{error}"));
    let builder = metrics.get("builder").unwrap_or_else(|| panic!("metrics"));
    assert_eq!((builder.attempts, builder.successes), (1, 1));
    assert!(builder.average_duration_ms.is_some());
    drop(directory);
}

#[test]
fn failed_execution_cannot_mark_a_task_verified() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Failure);
    let (_project, harness) = support::project(&config(&script, false));
    harness
        .mutate(|snapshot| {
            snapshot.tasks.tasks.push(ready_task("T-1"));
            Ok(())
        })
        .unwrap_or_else(|error| panic!("{error}"));

    let report = execution::run(
        &harness,
        RunOptions {
            task: Some("T-1".to_owned()),
            ..run_options("do the task")
        },
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        report.execution.as_ref().map(|record| record.status),
        Some(ExecutionStatus::Failed)
    );
    let snapshot = harness.snapshot().unwrap_or_else(|error| panic!("{error}"));
    let task = snapshot
        .tasks
        .by_id("T-1")
        .unwrap_or_else(|| panic!("task"));
    assert_ne!(task.status, TaskStatus::Verified);
    assert_eq!(task.status, TaskStatus::InProgress);
    let metrics = execution::performance(&harness).unwrap_or_else(|error| panic!("{error}"));
    let builder = metrics.get("builder").unwrap_or_else(|| panic!("metrics"));
    assert_eq!((builder.attempts, builder.successes), (1, 0));
}

#[test]
fn a_lease_owned_by_another_session_is_respected() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Success);
    let (_project, harness) = support::project(&config(&script, false));
    let now = now_rfc3339();
    harness
        .mutate(|snapshot| {
            let mut task = ready_task("T-1");
            task.status = TaskStatus::InProgress;
            task.owner = Some("other-session".to_owned());
            task.lease = Some(Lease {
                session: "other-session".to_owned(),
                acquired_at: now.clone(),
                expires_at: plus_seconds(3600),
                worktree_path: None,
                epoch: 1,
            });
            snapshot.tasks.tasks.push(task);
            snapshot.state.sessions.insert(
                "other".to_owned(),
                SessionInfo {
                    id: "other-session".to_owned(),
                    agent: Some("other".to_owned()),
                    started_at: now.clone(),
                    last_seen: now.clone(),
                },
            );
            Ok(())
        })
        .unwrap_or_else(|error| panic!("{error}"));

    let error = execution::run(
        &harness,
        RunOptions {
            task: Some("T-1".to_owned()),
            ..run_options("work")
        },
    )
    .err()
    .unwrap_or_else(|| panic!("another session's lease must be refused"));
    assert!(matches!(error, HarnessError::Blocked(_)));
    assert!(
        execution::list(&harness)
            .unwrap_or_else(|error| panic!("{error}"))
            .is_empty(),
        "no execution record is created when the lease is refused"
    );
}

#[test]
fn concurrency_limit_refuses_a_second_execution() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Sleep);
    let (project, harness) = support::project(&config(&script, false));
    let observer = Harness::open(project.path()).unwrap_or_else(|error| panic!("{error}"));
    let worker = thread::spawn(move || execution::run(&harness, run_options("long")));

    let record = wait_for_running(&observer);
    let refused = execution::run(&observer, run_options("second"));
    assert!(matches!(refused, Err(HarnessError::Budget(_))));

    execution::request_cancel(&observer, &record.id).unwrap_or_else(|error| panic!("{error}"));
    let report = worker
        .join()
        .unwrap_or_else(|_| panic!("worker panicked"))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        report.execution.as_ref().map(|record| record.status),
        Some(ExecutionStatus::Cancelled)
    );
}

#[test]
fn cancellation_terminates_the_subprocess_group() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Sleep);
    let (project, harness) = support::project(&config(&script, false));
    let observer = Harness::open(project.path()).unwrap_or_else(|error| panic!("{error}"));
    let worker = thread::spawn(move || execution::run(&harness, run_options("long")));

    let record = wait_for_running(&observer);
    let pid_path = project.path().join("agent-sleep.pid");
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_path)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "mock child did not record its pid"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!(process_alive(pid));

    let started = Instant::now();
    execution::request_cancel(&observer, &record.id).unwrap_or_else(|error| panic!("{error}"));
    let report = worker
        .join()
        .unwrap_or_else(|_| panic!("worker panicked"))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        report.execution.as_ref().map(|record| record.status),
        Some(ExecutionStatus::Cancelled)
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!process_alive(pid), "cancelled process must be reaped");
}

#[test]
fn explicitly_authorized_external_provider_executes() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Success);
    let (_project, harness) = support::project(&config(&script, true));
    let report: RunReport = execution::run(
        &harness,
        RunOptions {
            agent: Some("remote".to_owned()),
            data_classification: Some(axvora_harness::agents::DataClassification::Public),
            ..run_options("public task")
        },
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let plan = report.plan.as_ref().unwrap_or_else(|| panic!("plan"));
    assert!(plan.external);
    assert_eq!(
        report.execution.as_ref().map(|record| record.status),
        Some(ExecutionStatus::Succeeded)
    );
}

#[test]
fn confidential_data_is_refused_before_external_execution() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::Success);
    let (_project, harness) = support::project(&config(&script, true));
    let error = execution::run(
        &harness,
        RunOptions {
            agent: Some("remote".to_owned()),
            data_classification: Some(axvora_harness::agents::DataClassification::Confidential),
            ..run_options("confidential task")
        },
    )
    .err()
    .unwrap_or_else(|| panic!("confidential data must not reach an external provider"));
    assert!(matches!(error, HarnessError::Blocked(_)));
    assert!(
        execution::list(&harness)
            .unwrap_or_else(|error| panic!("{error}"))
            .is_empty(),
        "refusal happens before a process or record exists"
    );
}

#[test]
fn missing_usage_is_unknown_not_zero() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), MockMode::NoUsage);
    let (_project, harness) = support::project(&config(&script, false));
    let report =
        execution::run(&harness, run_options("no usage")).unwrap_or_else(|error| panic!("{error}"));
    let record = report
        .execution
        .as_ref()
        .unwrap_or_else(|| panic!("record"));
    assert_eq!(record.usage, Usage::Unknown);
    assert!(!matches!(record.usage, Usage::Reported { .. }));
}

fn ready_task(id: &str) -> Task {
    let now = now_rfc3339();
    Task {
        id: id.to_owned(),
        requirement: "R-1".to_owned(),
        title: "Integration task".to_owned(),
        priority: Default::default(),
        status: TaskStatus::Ready,
        verification_status: Default::default(),
        dependencies: Vec::new(),
        owner: None,
        lease: None,
        attempts: 0,
        max_attempts: 3,
        lease_counter: 0,
        execution_uncertain: false,
        last_failure: None,
        notes: Vec::new(),
        created_at: now.clone(),
        updated_at: now,
    }
}
