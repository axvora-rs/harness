//! Requirement audits, status reporting, and release readiness.

use std::collections::BTreeMap;

use crate::error::Result;
use crate::evidence;
use crate::gates;
use crate::graph;
use crate::model::{
    Blocker, EvidenceLevel, EvidenceStatus, GateTier, Priority, RequirementStatus, TaskStatus,
    VerificationStatus,
};
use crate::store::Harness;

/// Per-requirement audit row.
#[derive(Debug, Clone)]
pub struct RequirementAudit {
    pub id: String,
    pub title: String,
    pub priority: Priority,
    pub lifecycle: RequirementStatus,
    pub task_status: Option<TaskStatus>,
    pub required_level: EvidenceLevel,
    pub achieved_level: Option<EvidenceLevel>,
    pub missing_gates: Vec<String>,
    pub stale_records: usize,
}

impl RequirementAudit {
    pub fn verified(&self) -> bool {
        self.task_status == Some(TaskStatus::Verified)
            && self.missing_gates.is_empty()
            && self
                .achieved_level
                .is_some_and(|level| level >= self.required_level)
    }
}

/// Full audit report.
#[derive(Debug)]
pub struct AuditReport {
    pub requirements: Vec<RequirementAudit>,
    pub open_blockers: Vec<Blocker>,
    pub task_counts: BTreeMap<String, usize>,
    pub active: usize,
    pub verified: usize,
}

impl AuditReport {
    /// Percentage of active requirements verified with fresh evidence.
    pub fn coverage_percent(&self) -> u32 {
        if self.active == 0 {
            return 100;
        }
        ((self.verified as u64 * 100) / self.active as u64) as u32
    }
}

/// Build the audit report.
pub fn run(h: &Harness) -> Result<AuditReport> {
    let requirements = h.requirements()?;
    let snapshot = h.snapshot_full()?;
    let records = evidence::load_all(h)?;
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    let mut rows = Vec::new();
    let mut active = 0usize;
    let mut verified = 0usize;

    for requirement in &requirements.requirements {
        if requirement.status == RequirementStatus::Active {
            active += 1;
        }
        let digest = match digests.get(&requirement.id) {
            Some(digest) => digest.clone(),
            None => {
                let fingerprint = evidence::fingerprint(h, requirement, &h.gates()?)?;
                digests.insert(requirement.id.clone(), fingerprint.digest.clone());
                fingerprint.digest
            }
        };
        let task = snapshot.tasks.by_requirement(&requirement.id);
        let task_id = task.map(|task| task.id.clone()).unwrap_or_default();
        let fresh: Vec<_> = records
            .iter()
            .filter(|record| {
                record.task == task_id
                    && record.fingerprint.digest == digest
                    && record.status == EvidenceStatus::Pass
            })
            .collect();
        let missing_gates: Vec<String> = requirement
            .gates
            .iter()
            .filter(|gate| !fresh.iter().any(|record| &&record.gate == gate))
            .cloned()
            .collect();
        let achieved_level = fresh.iter().map(|record| record.level).max();
        let stale_records = records
            .iter()
            .filter(|record| {
                record.requirement == requirement.id && record.fingerprint.digest != digest
            })
            .count();
        let row = RequirementAudit {
            id: requirement.id.clone(),
            title: requirement.title.clone(),
            priority: requirement.priority,
            lifecycle: requirement.status,
            task_status: task.map(|task| task.status),
            required_level: requirement.required_level,
            achieved_level,
            missing_gates,
            stale_records,
        };
        if requirement.status == RequirementStatus::Active && row.verified() {
            verified += 1;
        }
        rows.push(row);
    }

    Ok(AuditReport {
        requirements: rows,
        open_blockers: snapshot.open_blockers().cloned().collect(),
        task_counts: graph::status_counts(&snapshot.tasks),
        active,
        verified,
    })
}

/// One release-readiness finding.
#[derive(Debug, Clone)]
pub struct ReleaseIssue {
    pub blocking: bool,
    pub message: String,
}

/// Release readiness report.
#[derive(Debug)]
pub struct ReleaseReport {
    pub issues: Vec<ReleaseIssue>,
    pub gates_run: Vec<(String, EvidenceStatus)>,
}

impl ReleaseReport {
    pub fn ready(&self) -> bool {
        !self.issues.iter().any(|issue| issue.blocking)
            && self
                .gates_run
                .iter()
                .all(|(_, status)| *status == EvidenceStatus::Pass)
    }

    pub fn verification_status(&self) -> VerificationStatus {
        if self.ready() && !self.gates_run.is_empty() {
            VerificationStatus::ReleaseVerified
        } else if self.ready() {
            VerificationStatus::WorkspaceVerified
        } else {
            VerificationStatus::Failed
        }
    }

    pub fn blocking_issues(&self) -> Vec<&ReleaseIssue> {
        self.issues.iter().filter(|issue| issue.blocking).collect()
    }
}

/// Assess release readiness from verification state, blockers, and optional
/// release-tier gate execution.
pub fn release_check(h: &Harness, run_release_gates: bool) -> Result<ReleaseReport> {
    let audit = run(h)?;
    let mut issues = Vec::new();

    for row in &audit.requirements {
        if row.lifecycle != RequirementStatus::Active {
            continue;
        }
        let blocking = row.priority <= Priority::P1;
        if !row.verified() {
            issues.push(ReleaseIssue {
                blocking,
                message: format!(
                    "{} ({}) is not verified: task {}, missing gates [{}], level {}/{}",
                    row.id,
                    row.priority.as_str(),
                    row.task_status.map(TaskStatus::as_str).unwrap_or("no task"),
                    row.missing_gates.join(", "),
                    row.achieved_level
                        .map(EvidenceLevel::as_str)
                        .unwrap_or("none"),
                    row.required_level.as_str()
                ),
            });
        }
    }

    for blocker in &audit.open_blockers {
        issues.push(ReleaseIssue {
            blocking: true,
            message: format!("open blocker {}: {}", blocker.id, blocker.reason),
        });
    }

    let mut gates_run = Vec::new();
    if run_release_gates {
        let gates_file = h.gates()?;
        for gate in gates_file.by_tier(GateTier::Release) {
            let outcome = gates::run(h, gate)?;
            gates_run.push((gate.id.clone(), outcome.status));
            if outcome.status != EvidenceStatus::Pass {
                issues.push(ReleaseIssue {
                    blocking: true,
                    message: format!("release gate {} did not pass", gate.id),
                });
            }
        }
    }

    Ok(ReleaseReport { issues, gates_run })
}

/// Compact status used by `harness status`.
#[derive(Debug)]
pub struct StatusReport {
    pub active_task: Option<String>,
    pub next_ready: Option<String>,
    pub task_counts: BTreeMap<String, usize>,
    pub open_blockers: usize,
    pub coverage_percent: u32,
    pub verified: usize,
    pub active: usize,
    pub session: Option<String>,
    pub completed_this_session: u32,
}

/// Additive goal summary for status (0.2.1+).
#[derive(Debug, Default)]
pub struct StatusGoalSummary {
    /// Non-terminal goals per lifecycle status.
    pub goal_counts: BTreeMap<String, usize>,
    /// Open blockers across non-terminal goals.
    pub open_goal_blockers: usize,
}

/// Build the status report.
pub fn status(h: &Harness) -> Result<StatusReport> {
    let audit = run(h)?;
    let snapshot = h.snapshot_full()?;
    let requirements = h.requirements()?;
    let next = graph::next_ready(&snapshot.tasks, &requirements).map(|task| task.id.clone());
    Ok(StatusReport {
        active_task: snapshot.state.active_task.clone(),
        next_ready: next,
        task_counts: audit.task_counts.clone(),
        open_blockers: audit.open_blockers.len(),
        coverage_percent: audit.coverage_percent(),
        verified: audit.verified,
        active: audit.active,
        session: snapshot
            .state
            .session
            .as_ref()
            .map(|session| session.id.clone()),
        completed_this_session: snapshot.state.tasks_completed_this_session,
    })
}

/// Build status plus additive goal summary.
pub fn status_with_goals(h: &Harness) -> Result<(StatusReport, StatusGoalSummary)> {
    let report = status(h)?;
    let snapshot = h.snapshot_full()?;
    let live_goals = snapshot
        .state
        .goals
        .goals
        .iter()
        .filter(|goal| !goal.status.is_terminal());
    let mut goal_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut open_goal_blockers = 0usize;
    for goal in live_goals {
        *goal_counts
            .entry(goal.status.as_str().to_owned())
            .or_insert(0) += 1;
        open_goal_blockers += goal.open_blockers().count();
    }
    Ok((
        report,
        StatusGoalSummary {
            goal_counts,
            open_goal_blockers,
        },
    ))
}
