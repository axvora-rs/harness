//! Evidence-backed session review.
//!
//! A review separates what the harness proved (facts) from what an agent or a
//! runtime merely reported (assertions), unproven explanations (hypotheses),
//! and conditions that still need attention (unresolved). It is derived from
//! the task graph, evidence store, registry, blockers, and goal budget; it is
//! never stored twice and never turns a claim into proof.

use serde::Serialize;

use crate::error::Result;
use crate::evidence;
use crate::model::{EvidenceRecord, EvidenceStatus};
use crate::store::{Harness, now_rfc3339};

/// One task's contribution to the review.
#[derive(Clone, Debug, Serialize)]
pub struct TaskReview {
    pub task: String,
    pub status: String,
    pub verification: String,
    pub evidence: usize,
    pub fresh_passing: Vec<String>,
    pub failed_gates: Vec<String>,
    pub skipped_tests: u64,
    pub last_failure: Option<String>,
}

/// One requirement's aggregate review.
#[derive(Clone, Debug, Serialize)]
pub struct RequirementReview {
    pub requirement: String,
    pub tasks: Vec<TaskReview>,
    pub fresh_gates: Vec<String>,
    pub missing_gates: Vec<String>,
    pub verified: bool,
}

/// Remaining budget, reported honestly: unknown usage is shown, not zeroed.
#[derive(Clone, Debug, Serialize)]
pub struct BudgetReview {
    pub consumed_tokens: u64,
    pub reserved_tokens: u64,
    pub token_limit: Option<u64>,
    pub remaining_tokens: Option<u64>,
    pub consumed_calls: u64,
    pub unknown_calls: u64,
    pub attempts: u64,
}

/// Structured, evidence-backed review of one goal's current state.
#[derive(Clone, Debug, Serialize)]
pub struct SessionReview {
    pub goal: String,
    pub title: String,
    pub revision: u64,
    pub status: String,
    pub session: String,
    pub generated_at: String,
    pub requirements: Vec<RequirementReview>,
    pub verified_requirements: Vec<String>,
    pub remaining_requirements: Vec<String>,
    pub facts: Vec<String>,
    pub assertions: Vec<String>,
    pub hypotheses: Vec<String>,
    pub unresolved: Vec<String>,
    pub recommended: Vec<String>,
    pub budget: BudgetReview,
}

/// Build the review for `id` in the current session.
pub fn review(h: &Harness, id: &str) -> Result<SessionReview> {
    let session = h.current_identity()?.map(|(id, _)| id).unwrap_or_default();
    let snapshot = h.snapshot_full()?;
    let goal = snapshot
        .state
        .goals
        .by_id(id)
        .ok_or_else(|| crate::error::HarnessError::Usage(format!("unknown goal {id}")))?
        .clone();
    let requirements = h.requirements()?;
    let gates = h.gates()?;
    let records = evidence::load_all(h)?;

    let mut reviews = Vec::new();
    let mut verified = Vec::new();
    let mut remaining = Vec::new();
    let mut facts = Vec::new();
    let mut hypotheses = Vec::new();
    let mut unresolved = Vec::new();
    for requirement_id in &goal.requirements {
        let Some(requirement) = requirements.by_id(requirement_id) else {
            remaining.push(requirement_id.clone());
            unresolved.push(format!("requirement {requirement_id} is not registered"));
            continue;
        };
        let digest = evidence::fingerprint(h, requirement, &gates)?.digest;
        let mut tasks = Vec::new();
        let mut fresh_gates = Vec::new();
        for task in snapshot
            .tasks
            .tasks
            .iter()
            .filter(|task| task.requirement == *requirement_id)
        {
            let task_records: Vec<&EvidenceRecord> = records
                .iter()
                .filter(|record| record.task == task.id)
                .collect();
            let fresh: Vec<String> = requirement
                .gates
                .iter()
                .filter(|gate| {
                    task_records.iter().any(|record| {
                        record.gate.as_str() == gate.as_str()
                            && record.status == EvidenceStatus::Pass
                            && record.fingerprint.digest == digest
                    })
                })
                .cloned()
                .collect();
            for gate in &fresh {
                if !fresh_gates.contains(gate) {
                    fresh_gates.push(gate.clone());
                }
            }
            let failed_gates = task_records
                .iter()
                .filter(|record| record.status == EvidenceStatus::Fail)
                .map(|record| record.gate.clone())
                .collect();
            let skipped_tests = task_records
                .iter()
                .filter_map(|record| record.summary.skipped)
                .sum();
            if skipped_tests > 0 {
                unresolved.push(format!(
                    "{} reports {skipped_tests} skipped test(s)",
                    task.id
                ));
            }
            if task.status == crate::model::TaskStatus::Verified
                && fresh.len() < requirement.gates.len()
            {
                hypotheses.push(format!(
                    "{} is VERIFIED but its fresh evidence is incomplete",
                    task.id
                ));
            }
            if matches!(
                task.status,
                crate::model::TaskStatus::Implemented | crate::model::TaskStatus::ReviewRequired
            ) {
                hypotheses.push(format!(
                    "{} is {} without passing review or verification",
                    task.id,
                    task.status.as_str()
                ));
            }
            tasks.push(TaskReview {
                task: task.id.clone(),
                status: task.status.as_str().to_owned(),
                verification: task.verification_status.as_str().to_owned(),
                evidence: task_records.len(),
                fresh_passing: fresh,
                failed_gates,
                skipped_tests,
                last_failure: task
                    .last_failure
                    .as_ref()
                    .map(|failure| format!("{:?}: {}", failure.kind, failure.message)),
            });
        }
        let missing_gates: Vec<String> = requirement
            .gates
            .iter()
            .filter(|gate| !fresh_gates.contains(gate))
            .cloned()
            .collect();
        let requirement_verified = !tasks.is_empty()
            && tasks
                .iter()
                .all(|task| task.status == crate::model::TaskStatus::Verified.as_str())
            && missing_gates.is_empty();
        if requirement_verified {
            verified.push(requirement_id.clone());
            facts.push(format!(
                "{requirement_id} is verified with fresh evidence for {}",
                fresh_gates.join(", ")
            ));
        } else {
            remaining.push(requirement_id.clone());
            if !missing_gates.is_empty() {
                unresolved.push(format!(
                    "{requirement_id} lacks fresh evidence for {}",
                    missing_gates.join(", ")
                ));
            }
        }
        reviews.push(RequirementReview {
            requirement: requirement_id.clone(),
            tasks,
            fresh_gates,
            missing_gates,
            verified: requirement_verified,
        });
    }
    for blocker in goal.open_blockers() {
        unresolved.push(format!(
            "open goal blocker {}: {}",
            blocker.id, blocker.reason
        ));
    }
    for wait in goal.open_waits() {
        unresolved.push(format!("waiting on {} {}", wait.kind.as_str(), wait.target));
    }
    let mut assertions = Vec::new();
    if let Some(claim) = &goal.completion {
        assertions.push(format!(
            "completion claimed by {} at {} (advisory; run `goal verify`)",
            claim.claimed_by, claim.claimed_at
        ));
    }
    if let Some(reason) = &goal.status_reason {
        assertions.push(format!(
            "last status reason for {} (unverified): {reason}",
            goal.status.as_str()
        ));
    }
    let recommended = match super::ready_task(&snapshot, &goal, &session) {
        Some(task) => vec![format!("start {}", task.id)],
        None if !remaining.is_empty() => vec![
            "no ready task; wait on the named condition or resolve the listed blocker".to_owned(),
        ],
        None => vec!["run `goal verify`".to_owned()],
    };
    Ok(SessionReview {
        goal: goal.id.clone(),
        title: goal.title.clone(),
        revision: goal.revision,
        status: goal.status.as_str().to_owned(),
        session,
        generated_at: now_rfc3339(),
        requirements: reviews,
        verified_requirements: verified,
        remaining_requirements: remaining,
        facts,
        assertions,
        hypotheses,
        unresolved,
        recommended,
        budget: BudgetReview {
            consumed_tokens: goal.usage.consumed_tokens,
            reserved_tokens: goal.usage.outstanding_tokens(),
            token_limit: goal.budget.token_limit,
            remaining_tokens: goal.remaining_tokens(),
            consumed_calls: goal.usage.consumed_calls,
            unknown_calls: goal.usage.unknown_calls,
            attempts: goal.usage.attempts,
        },
    })
}
