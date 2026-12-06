//! Dependency-aware task orchestration and lifecycle transitions.

use jiff::Timestamp;

use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::gates;
use crate::graph;
use crate::model::{
    Blocker, BlockerKind, EvidenceLevel, EvidenceStatus, Failure, FailureKind, Priority,
    Requirement, RequirementStatus, Task, TaskStatus, TasksFile, VerificationScope,
    VerificationStatus,
};
use crate::store::{
    Harness, Snapshot, compact_now, now_rfc3339, parse_timestamp, plus_seconds, sha256_hex,
};

/// Task id derived from a requirement id.
pub fn task_id(requirement_id: &str) -> String {
    format!("T-{requirement_id}")
}

fn transition(task: &mut Task, next: TaskStatus) -> Result<()> {
    if !task.status.can_transition_to(next) {
        return Err(HarnessError::Refused(format!(
            "{} cannot transition from {} to {}",
            task.id,
            task.status.as_str(),
            next.as_str()
        )));
    }
    task.status = next;
    task.updated_at = now_rfc3339();
    Ok(())
}

/// Resolve an explicitly requested task or the active task.
pub fn resolve_active(
    snapshot: &Snapshot,
    requested: Option<&str>,
    session: &str,
) -> Result<String> {
    let active = requested
        .map(str::to_owned)
        .or_else(|| snapshot.state.active_tasks.get(session).cloned())
        .ok_or_else(|| {
            HarnessError::Usage(
                "no task specified and no active task; pass a task id or run `harness next`"
                    .to_owned(),
            )
        })?;
    if let Some(task) = snapshot.tasks.by_id(&active)
        && task.owner.as_deref().is_some_and(|owner| owner != session)
        && !lease_expired(task, &snapshot.state)
    {
        return Err(HarnessError::Blocked(format!(
            "{} is leased by another session",
            task.id
        )));
    }
    Ok(active)
}

fn clear_active(snapshot: &mut Snapshot, session: &str, task: &str) {
    if snapshot
        .state
        .active_tasks
        .get(session)
        .is_some_and(|active| active == task)
    {
        snapshot.state.active_tasks.remove(session);
    }
    if snapshot.state.active_task.as_deref() == Some(task) {
        snapshot.state.active_task = None;
    }
}

fn lease_expired(task: &Task, state: &crate::model::StateFile) -> bool {
    task.lease.as_ref().is_none_or(|lease| {
        !state.sessions.values().any(|s| s.id == lease.session)
            || parse_timestamp(&lease.expires_at).is_some_and(|expires| expires <= Timestamp::now())
    })
}

/// Requirement content hash used for weakening detection.
pub fn requirement_hash(requirement: &Requirement) -> Result<String> {
    let bytes = serde_json::to_vec(requirement)?;
    Ok(sha256_hex(&bytes))
}

/// Summary of a registry synchronization.
#[derive(Default, Debug)]
pub struct SyncReport {
    pub added: Vec<String>,
    pub invalidated: Vec<String>,
    pub changed: Vec<String>,
    pub promoted: Vec<String>,
    pub blocked: Vec<String>,
}

/// Reconcile tasks with the requirements registry.
///
/// - New requirements get a task.
/// - Removed requirements are refused: ids must be restored or retired.
/// - Changed requirements invalidate verification of their task.
/// - Deferred or retired requirements are parked as blocked tasks.
pub fn sync(h: &Harness) -> Result<SyncReport> {
    let requirements = h.requirements()?;
    let raw = std::fs::read(h.harness_dir().join("requirements.toml"))?;
    let registry_hash = sha256_hex(&raw);
    let mut report = SyncReport::default();

    // Reopen verified tasks whose evidence no longer matches the current source.
    let records = evidence::load_all(h)?;
    let snapshot = h.snapshot()?;
    let mut stale_verified = Vec::new();
    for task in snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Verified)
    {
        let Some(requirement) = requirements.by_id(&task.requirement) else {
            continue;
        };
        let gates_file = h.gates()?;
        let fingerprint = evidence::fingerprint(h, requirement, &gates_file)?;
        let fresh = requirement.gates.iter().all(|gate| {
            records.iter().any(|record| {
                record.task == task.id
                    && &record.gate == gate
                    && record.status == EvidenceStatus::Pass
                    && record.fingerprint.digest == fingerprint.digest
            })
        });
        if !fresh {
            stale_verified.push(task.id.clone());
        }
    }

    h.mutate(|snapshot| {
        let current_ids: Vec<String> = requirements
            .requirements
            .iter()
            .map(|requirement| requirement.id.clone())
            .collect();
        let missing: Vec<&String> = snapshot
            .state
            .registry_ids
            .iter()
            .filter(|id| !current_ids.contains(id))
            .collect();
        if !missing.is_empty() {
            return Err(HarnessError::Refused(format!(
                "requirements disappeared from the registry: {}. Restore them or mark them retired.",
                missing
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }

        for requirement in &requirements.requirements {
            let id = task_id(&requirement.id);
            let hash = requirement_hash(requirement)?;
            let changed = snapshot
                .state
                .registry_entries
                .get(&requirement.id)
                .is_some_and(|previous| previous != &hash);
            let dependencies: Vec<String> = requirement
                .dependencies
                .iter()
                .map(|dependency| task_id(dependency))
                .collect();

            match snapshot.tasks.by_id_mut(&id) {
                None => {
                    let now = now_rfc3339();
                    let parked =
                        requirement.status != RequirementStatus::Active;
                    snapshot.tasks.tasks.push(Task {
                        id: id.clone(),
                        requirement: requirement.id.clone(),
                        title: requirement.title.clone(),
                        priority: requirement.priority,
                        status: if parked {
                            TaskStatus::Blocked
                        } else {
                            TaskStatus::Pending
                        },
                        verification_status: VerificationStatus::Unverified,
                        dependencies,
                        owner: None,
                        lease: None,
                        attempts: 0,
                        max_attempts: h.config.execution.max_attempts,
                        last_failure: None,
                        notes: if parked {
                            vec![format!(
                                "requirement is {:?}; task parked",
                                requirement.status
                            )]
                        } else {
                            Vec::new()
                        },
                        created_at: now.clone(),
                        updated_at: now,
                    });
                    report.added.push(id);
                }
                Some(task) => {
                    task.title = requirement.title.clone();
                    task.priority = requirement.priority;
                    task.dependencies = dependencies;
                    if changed {
                        report.changed.push(requirement.id.clone());
                        if matches!(
                            task.status,
                            TaskStatus::Verified
                                | TaskStatus::Verifying
                                | TaskStatus::ReviewRequired
                                | TaskStatus::Implemented
                        ) {
                            let target = if task.status == TaskStatus::Verified {
                                TaskStatus::Ready
                            } else {
                                TaskStatus::Pending
                            };
                            if task.status.can_transition_to(target) {
                                task.status = target;
                            }
                            task.notes.push(format!(
                                "verification invalidated: requirement {} changed at {}",
                                requirement.id,
                                now_rfc3339()
                            ));
                            report.invalidated.push(id.clone());
                        }
                    }
                    if requirement.status != RequirementStatus::Active
                        && !matches!(
                            task.status,
                            TaskStatus::Blocked | TaskStatus::Verified
                        )
                    {
                        task.status = TaskStatus::Blocked;
                        task.notes.push(format!(
                            "requirement is {:?}; task parked",
                            requirement.status
                        ));
                        report.blocked.push(id);
                    }
                }
            }
        }

        for id in &stale_verified {
            if let Some(task) = snapshot.tasks.by_id_mut(id)
                && task.status == TaskStatus::Verified
            {
                task.status = TaskStatus::Ready;
                task.attempts = 0;
                task.updated_at = now_rfc3339();
                task.notes.push(format!(
                    "verification invalidated: source or evidence changed at {}; attempt budget reset for a new verification cycle",
                    now_rfc3339()
                ));
                report.invalidated.push(id.clone());
            }
        }

        snapshot.state.registry_hash = registry_hash;
        snapshot.state.registry_ids = current_ids;
        snapshot.state.registry_entries = requirements
            .requirements
            .iter()
            .map(|requirement| {
                Ok((
                    requirement.id.clone(),
                    requirement_hash(requirement)?,
                ))
            })
            .collect::<Result<_>>()?;
        report.promoted = graph::refresh_readiness(&mut snapshot.tasks);
        Ok(())
    })?;
    Ok(report)
}

/// Outcome of starting a task.
#[derive(Debug)]
pub struct StartOutcome {
    pub task: String,
    pub status: TaskStatus,
    pub resumed: bool,
}

/// Acquire a task lease and move it to `IN_PROGRESS`.
pub fn start(h: &Harness, task_id: Option<&str>) -> Result<StartOutcome> {
    let requirements = h.requirements()?;
    let session = h.ensure_session(None)?;
    let outcome = h.mutate(|snapshot| {
        graph::refresh_readiness(&mut snapshot.tasks);
        let completed = snapshot
            .state
            .completed_by_session
            .get(&session)
            .copied()
            .unwrap_or(snapshot.state.tasks_completed_this_session);
        if completed >= h.config.execution.max_tasks_per_session {
            return Err(HarnessError::Budget(format!(
                "session budget of {} completed tasks reached; write a handoff",
                h.config.execution.max_tasks_per_session
            )));
        }
        let id = match task_id {
            Some(id) => id.to_owned(),
            None => graph::next_ready(&snapshot.tasks, &requirements)
                .map(|task| task.id.clone())
                .ok_or_else(|| HarnessError::Blocked("no ready task".to_owned()))?,
        };
        let deps_ok = snapshot
            .tasks
            .by_id(&id)
            .is_some_and(|task| graph::dependencies_satisfied(task, &snapshot.tasks));
        let now = Timestamp::now();
        let expires = plus_seconds(h.config.execution.lease_secs);
        let max_attempts = h.config.execution.max_attempts;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;

        if task.status == TaskStatus::InProgress {
            let owned = task.lease.as_ref().is_some_and(|lease| {
                lease.session == session
                    && parse_timestamp(&lease.expires_at)
                        .is_some_and(|expires| expires > Timestamp::now())
            });
            if owned || lease_expired(task, &snapshot.state) {
                if task.lease.is_none() || lease_expired(task, &snapshot.state) {
                    task.lease = Some(crate::model::Lease {
                        session: session.clone(),
                        acquired_at: now.to_string(),
                        expires_at: expires,
                        worktree_path: None,
                    });
                }
                task.owner = Some(session.clone());
                snapshot.state.active_task = Some(id.clone());
                snapshot
                    .state
                    .active_tasks
                    .insert(session.clone(), id.clone());
                return Ok(StartOutcome {
                    task: id,
                    status: TaskStatus::InProgress,
                    resumed: true,
                });
            }
            return Err(HarnessError::Blocked(format!(
                "{} is leased by another session",
                task.id
            )));
        }

        match task.status {
            TaskStatus::Ready => {}
            TaskStatus::Pending if deps_ok => transition(task, TaskStatus::Ready)?,
            TaskStatus::Pending => {
                return Err(HarnessError::Blocked(format!(
                    "{} waits on unverified dependencies",
                    task.id
                )));
            }
            TaskStatus::Blocked => {
                return Err(HarnessError::Blocked(format!(
                    "{} is blocked; clear its blocker first",
                    task.id
                )));
            }
            TaskStatus::Failed => {
                return Err(HarnessError::Blocked(format!(
                    "{} failed; run `harness task retry {}`",
                    task.id, task.id
                )));
            }
            TaskStatus::Verified => {
                return Err(HarnessError::Refused(format!(
                    "{} is already verified",
                    task.id
                )));
            }
            other => {
                return Err(HarnessError::Refused(format!(
                    "{} is {}; continue with review or verify",
                    task.id,
                    other.as_str()
                )));
            }
        }

        if task.attempts >= max_attempts {
            let failure = Failure {
                at: now_rfc3339(),
                kind: FailureKind::Resource,
                message: format!("attempt budget of {max_attempts} exhausted"),
                evidence: Vec::new(),
            };
            task.last_failure = Some(failure);
            transition(task, TaskStatus::Failed)?;
            task.owner = None;
            task.lease = None;
            clear_active(snapshot, &session, &id);
            return Ok(StartOutcome {
                task: id,
                status: TaskStatus::Failed,
                resumed: false,
            });
        }

        transition(task, TaskStatus::InProgress)?;
        task.attempts += 1;
        task.owner = Some(session.clone());
        task.lease = Some(crate::model::Lease {
            session: session.clone(),
            acquired_at: now.to_string(),
            expires_at: expires,
            worktree_path: None,
        });
        snapshot.state.active_task = Some(id.clone());
        snapshot
            .state
            .active_tasks
            .insert(session.clone(), id.clone());
        Ok(StartOutcome {
            task: id,
            status: TaskStatus::InProgress,
            resumed: false,
        })
    })?;
    if outcome.status == TaskStatus::Failed {
        return Err(HarnessError::Blocked(format!(
            "{} exhausted its attempt budget; classify the failure and retry explicitly",
            outcome.task
        )));
    }
    Ok(outcome)
}

/// Mark the active task implemented.
pub fn complete(h: &Harness, task_id: Option<&str>) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status != TaskStatus::InProgress {
            return Err(HarnessError::Refused(format!(
                "{} is {}; only IN_PROGRESS tasks can be completed",
                id,
                task.status.as_str()
            )));
        }
        transition(task, TaskStatus::Implemented)?;
        task.lease = None;
        task.notes.push(format!("implemented at {}", now_rfc3339()));
        clear_active(snapshot, &session, &id);
        Ok(id)
    })
}

/// Record a review outcome. A passing review moves the task to `VERIFYING`.
pub fn review_outcome(
    h: &Harness,
    task_id: Option<&str>,
    passed: bool,
    reviewer: &str,
    findings: &[String],
) -> Result<TaskStatus> {
    let session = h.ensure_session(None)?;
    h.mutate(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status == TaskStatus::Implemented {
            transition(task, TaskStatus::ReviewRequired)?;
        }
        if task.status != TaskStatus::ReviewRequired {
            return Err(HarnessError::Refused(format!(
                "{} is {}; review requires IMPLEMENTED or REVIEW_REQUIRED",
                id,
                task.status.as_str()
            )));
        }
        if passed {
            transition(task, TaskStatus::Verifying)?;
            task.notes
                .push(format!("review passed by {reviewer} at {}", now_rfc3339()));
        } else {
            task.notes.push(format!(
                "review findings ({reviewer}) at {}: {}",
                now_rfc3339(),
                findings.join("; ")
            ));
        }
        Ok(task.status)
    })
}

/// Report for one executed gate during verification.
#[derive(Debug, Clone)]
pub struct GateReport {
    pub gate: String,
    pub scope: VerificationScope,
    pub status: EvidenceStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub evidence: Option<String>,
    pub note: Option<String>,
}

/// Result of a verification run.
#[derive(Debug)]
pub struct VerifyReport {
    pub task: String,
    pub gates: Vec<GateReport>,
    pub status: TaskStatus,
    pub verification_status: VerificationStatus,
    pub achieved_level: Option<EvidenceLevel>,
    pub message: String,
    pub dry_run: bool,
}

/// Run required gates and mark a task verified only with fresh evidence.
pub fn verify(
    h: &Harness,
    task_id: Option<&str>,
    only: &[String],
    dry_run: bool,
) -> Result<VerifyReport> {
    let session = h.ensure_session(None)?;
    let requirements = h.requirements()?;
    let gates_file = h.gates()?;
    let snapshot = h.snapshot()?;
    let id = resolve_active(&snapshot, task_id, &session)?;
    let task = snapshot
        .tasks
        .by_id(&id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
    if task.status != TaskStatus::Verifying {
        return Err(HarnessError::Refused(format!(
            "{} is {}; a passing review must move it to VERIFYING first",
            id,
            task.status.as_str()
        )));
    }
    let requirement = requirements
        .by_id(&task.requirement)
        .ok_or_else(|| HarnessError::Config(format!("unknown requirement {}", task.requirement)))?;
    let gate_ids: Vec<String> = if only.is_empty() {
        requirement.gates.clone()
    } else {
        only.to_vec()
    };
    if gate_ids.is_empty() {
        return Err(HarnessError::Config(format!(
            "{} declares no required gates",
            requirement.id
        )));
    }
    let mut selected = Vec::new();
    for gate_id in &gate_ids {
        let gate = gates_file
            .by_id(gate_id)
            .ok_or_else(|| HarnessError::Config(format!("unknown quality gate {gate_id}")))?;
        selected.push(gate.clone());
    }

    if dry_run {
        return Ok(VerifyReport {
            task: id,
            gates: selected
                .iter()
                .map(|gate| GateReport {
                    gate: gate.id.clone(),
                    scope: gate.scope,
                    status: EvidenceStatus::Pass,
                    exit_code: None,
                    duration_ms: 0,
                    evidence: None,
                    note: Some(gate.command.join(" ")),
                })
                .collect(),
            status: TaskStatus::Verifying,
            verification_status: VerificationStatus::Unverified,
            achieved_level: None,
            message: "dry run: no gates executed and no evidence recorded".to_owned(),
            dry_run: true,
        });
    }

    let fingerprint = evidence::fingerprint(h, requirement, &gates_file)?;
    let mut reports = Vec::new();
    for gate in &selected {
        let outcome = gates::run(h, gate)?;
        let record =
            evidence::record_from_outcome(h, requirement, task, gate, &outcome, &fingerprint)?;
        evidence::save(h, &record)?;
        reports.push(GateReport {
            gate: gate.id.clone(),
            scope: gate.scope,
            status: outcome.status,
            exit_code: outcome.exit_code,
            duration_ms: outcome.duration_ms,
            evidence: Some(record.id),
            note: outcome.note,
        });
    }

    let all_evidence = evidence::load_all(h)?;
    let current = evidence::current_fresh(&all_evidence, &id, &fingerprint.digest);
    let required_fresh = requirement.gates.iter().all(|gate_id| {
        current
            .iter()
            .any(|record| &record.gate == gate_id && record.status == EvidenceStatus::Pass)
    });
    let achieved_level = current
        .iter()
        .filter(|record| record.status == EvidenceStatus::Pass)
        .map(|record| record.level)
        .max();
    let level_ok = achieved_level.is_some_and(|level| level >= requirement.required_level);
    let any_failed = reports
        .iter()
        .any(|report| report.status != EvidenceStatus::Pass);
    let component_passed = reports
        .iter()
        .filter(|report| report.scope == VerificationScope::Component)
        .all(|report| report.status == EvidenceStatus::Pass)
        && reports
            .iter()
            .any(|report| report.scope == VerificationScope::Component);
    let workspace_passed = reports
        .iter()
        .filter(|report| report.scope == VerificationScope::Workspace)
        .all(|report| report.status == EvidenceStatus::Pass)
        && reports
            .iter()
            .any(|report| report.scope == VerificationScope::Workspace);
    let integration_blocked = reports.iter().any(|report| {
        report.scope == VerificationScope::Integration && report.status == EvidenceStatus::Blocked
    });
    let integration_failed = reports.iter().any(|report| {
        report.scope == VerificationScope::Integration && report.status == EvidenceStatus::Fail
    });
    let verification_status = if integration_blocked {
        VerificationStatus::IntegrationBlocked
    } else if integration_failed {
        VerificationStatus::Failed
    } else if workspace_passed
        && (component_passed
            || !reports
                .iter()
                .any(|report| report.scope == VerificationScope::Component))
    {
        VerificationStatus::WorkspaceVerified
    } else if component_passed {
        VerificationStatus::ComponentVerified
    } else if any_failed {
        VerificationStatus::Failed
    } else {
        VerificationStatus::Unverified
    };

    h.mutate(|snapshot| {
        let mut clear_session_task = false;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if any_failed {
            task.verification_status = verification_status;
            transition(task, TaskStatus::Failed)?;
            task.lease = None;
            task.last_failure = Some(Failure {
                at: now_rfc3339(),
                kind: FailureKind::Test,
                message: "one or more required quality gates failed".to_owned(),
                evidence: reports
                    .iter()
                    .filter(|report| report.status != EvidenceStatus::Pass)
                    .filter_map(|report| report.evidence.clone())
                    .collect(),
            });
            clear_session_task = true;
        } else if only.is_empty() && required_fresh && level_ok {
            task.verification_status = verification_status;
            transition(task, TaskStatus::Verified)?;
            task.lease = None;
            task.notes.push(format!(
                "verified at {} with level {}",
                now_rfc3339(),
                achieved_level.map(EvidenceLevel::as_str).unwrap_or("none")
            ));
            clear_session_task = true;
            let completed = snapshot
                .state
                .completed_by_session
                .entry(session.clone())
                .or_default();
            *completed = completed.saturating_add(1);
            snapshot.state.tasks_completed_this_session = *completed;
        }
        let status = task.status;
        if clear_session_task {
            clear_active(snapshot, &session, &id);
        }
        Ok(status)
    })
    .map(|status| VerifyReport {
        task: id,
        gates: reports,
        status,
        verification_status,
        achieved_level,
        message: if any_failed {
            "verification failed: at least one gate did not pass".to_owned()
        } else if !required_fresh {
            "gates passed but some required gates lack fresh passing evidence".to_owned()
        } else if !level_ok {
            format!(
                "gates passed but evidence level is below the required {}",
                requirement.required_level.as_str()
            )
        } else {
            "requirement verified".to_owned()
        },
        dry_run: false,
    })
}

/// Record a failure for a task.
pub fn fail(
    h: &Harness,
    task_id: Option<&str>,
    kind: FailureKind,
    message: &str,
) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status.can_transition_to(TaskStatus::Failed) {
            task.status = TaskStatus::Failed;
        } else {
            return Err(HarnessError::Refused(format!(
                "{} cannot fail from {}",
                id,
                task.status.as_str()
            )));
        }
        task.lease = None;
        task.verification_status = VerificationStatus::Failed;
        task.last_failure = Some(Failure {
            at: now_rfc3339(),
            kind,
            message: message.to_owned(),
            evidence: Vec::new(),
        });
        task.updated_at = now_rfc3339();
        clear_active(snapshot, &session, &id);
        Ok(id)
    })
}

/// Block a task and record a structured blocker.
pub fn block(
    h: &Harness,
    task_id: Option<&str>,
    kind: BlockerKind,
    reason: &str,
) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status.can_transition_to(TaskStatus::Blocked) {
            task.status = TaskStatus::Blocked;
        } else {
            return Err(HarnessError::Refused(format!(
                "{} cannot be blocked from {}",
                id,
                task.status.as_str()
            )));
        }
        task.lease = None;
        task.updated_at = now_rfc3339();
        let blocker_id = format!(
            "B-{}-{}",
            compact_now(),
            snapshot.blockers.blockers.len() + 1
        );
        snapshot.blockers.blockers.push(Blocker {
            id: blocker_id.clone(),
            task: Some(id.clone()),
            kind,
            reason: reason.to_owned(),
            created_at: now_rfc3339(),
            cleared_at: None,
        });
        clear_active(snapshot, &session, &id);
        Ok(blocker_id)
    })
}

/// Clear a blocker by blocker id or by task id.
pub fn unblock(h: &Harness, target: &str) -> Result<Vec<String>> {
    h.mutate(|snapshot| {
        let mut cleared = Vec::new();
        let now = now_rfc3339();
        for blocker in &mut snapshot.blockers.blockers {
            if blocker.cleared_at.is_some() {
                continue;
            }
            if blocker.id == target || blocker.task.as_deref() == Some(target) {
                blocker.cleared_at = Some(now.clone());
                cleared.push(blocker.id.clone());
            }
        }
        if cleared.is_empty() {
            return Err(HarnessError::Usage(format!(
                "no open blocker matches {target}"
            )));
        }
        if let Some(task) = snapshot.tasks.by_id_mut(target) {
            if task.status == TaskStatus::Blocked
                && task.status.can_transition_to(TaskStatus::Pending)
            {
                task.status = TaskStatus::Pending;
                task.notes.push(format!("unblocked at {now}"));
                task.updated_at = now.clone();
            }
        } else {
            let task_ids: Vec<String> = snapshot
                .blockers
                .blockers
                .iter()
                .filter(|blocker| cleared.contains(&blocker.id))
                .filter_map(|blocker| blocker.task.clone())
                .collect();
            for task_id in task_ids {
                if let Some(task) = snapshot.tasks.by_id_mut(&task_id)
                    && task.status == TaskStatus::Blocked
                {
                    task.status = TaskStatus::Pending;
                    task.notes.push(format!("unblocked at {now}"));
                    task.updated_at = now.clone();
                }
            }
        }
        graph::refresh_readiness(&mut snapshot.tasks);
        Ok(cleared)
    })
}

/// Retry a failed task.
pub fn retry(h: &Harness, task_id: Option<&str>, reset_attempts: bool) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate(|snapshot| {
        let id = task_id
            .map(str::to_owned)
            .or_else(|| snapshot.state.active_tasks.get(&session).cloned())
            .ok_or_else(|| HarnessError::Usage("task id required".to_owned()))?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status != TaskStatus::Failed {
            return Err(HarnessError::Refused(format!(
                "{} is {}; only FAILED tasks can be retried",
                id,
                task.status.as_str()
            )));
        }
        if task.attempts >= task.max_attempts && !reset_attempts {
            return Err(HarnessError::Refused(format!(
                "{} exhausted {} attempts; pass --reset to start a new budget",
                id, task.attempts
            )));
        }
        if reset_attempts {
            task.attempts = 0;
            task.notes.push(format!(
                "attempt budget reset explicitly at {}",
                now_rfc3339()
            ));
        }
        task.status = TaskStatus::Pending;
        task.owner = None;
        task.lease = None;
        task.verification_status = VerificationStatus::Unverified;
        task.updated_at = now_rfc3339();
        graph::refresh_readiness(&mut snapshot.tasks);
        Ok(id)
    })
}

/// Load one task.
pub fn show(h: &Harness, id: &str) -> Result<Task> {
    h.snapshot()?
        .tasks
        .by_id(id)
        .cloned()
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))
}

/// Task summary grouped by status.
pub fn counts(tasks: &TasksFile) -> std::collections::BTreeMap<String, usize> {
    graph::status_counts(tasks)
}

/// Priority of a requirement (used when creating tasks elsewhere).
pub fn priority_of(requirement: &Requirement) -> Priority {
    requirement.priority
}
