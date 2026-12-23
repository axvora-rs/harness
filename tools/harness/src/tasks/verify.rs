use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::gates;
use crate::model::{
    EvidenceLevel, EvidenceStatus, Failure, FailureKind, TaskStatus, VerificationScope,
    VerificationStatus,
};
use crate::store::{Harness, now_rfc3339};

use super::{clear_active, require_lease, resolve_active, transition};

/// Mark the active task implemented.
pub fn complete(h: &Harness, task_id: Option<&str>) -> Result<String> {
    complete_fenced(h, task_id, None)
}

/// Complete only while the supplied lease epoch is current.
pub fn complete_fenced(h: &Harness, task_id: Option<&str>, epoch: Option<u64>) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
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
        require_lease(task, &session, epoch)?;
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
    record_review(h, &session, task_id, passed, reviewer, findings, false)
}

/// Record an independent review using the current session as the reviewer.
pub fn review_by_session(
    h: &Harness,
    task_id: Option<&str>,
    passed: bool,
    findings: &[String],
) -> Result<TaskStatus> {
    let session = h.ensure_session(None)?;
    record_review(h, &session, task_id, passed, &session, findings, true)
}

fn record_review(
    h: &Harness,
    session: &str,
    task_id: Option<&str>,
    passed: bool,
    reviewer: &str,
    findings: &[String],
    require_independent: bool,
) -> Result<TaskStatus> {
    h.mutate_full(|snapshot| {
        let id = resolve_active(snapshot, task_id, session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if require_independent && task.owner.as_deref().is_none_or(|owner| owner == session) {
            return Err(HarnessError::Refused(
                "review requires a different session from the task implementer".to_owned(),
            ));
        }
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
    let session = if dry_run {
        h.current_identity()?.map(|(id, _)| id).unwrap_or_default()
    } else {
        h.ensure_session(None)?
    };
    let requirements = h.requirements()?;
    let gates_file = h.gates()?;
    let snapshot = h.snapshot_full()?;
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
    // Fence: gates run outside the lock for a long window. Capture the
    // task identity now; the commit below re-validates it so a stale
    // verifier cannot commit after a concurrent change.
    let fence = (task.status, task.owner.clone(), task.updated_at.clone());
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

    let prior_failure = task
        .last_failure
        .as_ref()
        .map(|failure| (format!("{:?}", failure.kind), failure.message.clone()));
    let report = h
        .mutate_full(|snapshot| {
            let mut clear_session_task = false;
            let task = snapshot
                .tasks
                .by_id_mut(&id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
            if (task.status, task.owner.clone(), task.updated_at.clone()) != fence {
                return Err(HarnessError::Refused(format!(
                    "{id} changed during verification; evidence recorded but not committed"
                )));
            }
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
            task: id.clone(),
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
        })?;

    if report.status == TaskStatus::Verified {
        let evidence_ids: Vec<String> = report
            .gates
            .iter()
            .filter_map(|gate| gate.evidence.clone())
            .collect();
        let gate_outcomes: Vec<crate::learning::GateOutcomeLite> = report
            .gates
            .iter()
            .map(|gate| crate::learning::GateOutcomeLite {
                gate: gate.gate.clone(),
                passed: gate.status == EvidenceStatus::Pass,
            })
            .collect();
        if let Err(error) = crate::learning::observe_verified_task(
            h,
            &id,
            &evidence_ids,
            &gate_outcomes,
            prior_failure
                .as_ref()
                .map(|(kind, message)| (kind.as_str(), message.as_str())),
        ) {
            eprintln!("warning: learning observation was not recorded: {error}");
        }
    }
    Ok(report)
}
