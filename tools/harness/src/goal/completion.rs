//! Evidence-driven completion.
//!
//! A goal is never completed because an agent says so. Every acceptance
//! criterion must be backed by fresh harness evidence at the required level,
//! matched against the requirement's current source fingerprint, and every
//! task for its requirement must be `VERIFIED`. Model review is advisory and
//! has no path into this function.

use std::collections::BTreeMap;

use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::model::{EvidenceRecord, EvidenceStatus, GatesFile, Goal, RequirementsFile, TaskStatus};
use crate::store::{EngineSnapshot, Harness};

/// Result for one acceptance criterion.
#[derive(Clone, Debug)]
pub struct CriterionReport {
    pub id: String,
    pub statement: String,
    pub satisfied: bool,
    pub detail: String,
}

/// Deterministic completion audit.
#[derive(Clone, Debug)]
pub struct CompletionReport {
    pub goal: String,
    pub complete: bool,
    pub criteria: Vec<CriterionReport>,
    pub fingerprint: String,
    pub unverified_requirements: Vec<String>,
}

impl CompletionReport {
    pub fn unsatisfied(&self) -> impl Iterator<Item = &CriterionReport> {
        self.criteria.iter().filter(|report| !report.satisfied)
    }

    /// Model-readable summary; never used as proof.
    pub fn describe(&self) -> String {
        let mut lines = vec![format!(
            "{}: {} of {} criteria satisfied",
            self.goal,
            self.criteria
                .iter()
                .filter(|report| report.satisfied)
                .count(),
            self.criteria.len()
        )];
        for report in &self.criteria {
            lines.push(format!(
                "  {} {}: {}",
                if report.satisfied { "PASS" } else { "FAIL" },
                report.id,
                report.detail
            ));
        }
        lines.join("\n")
    }
}

/// Audit every acceptance criterion against fresh evidence.
pub fn evaluate(h: &Harness, goal: &Goal, snapshot: &EngineSnapshot) -> Result<CompletionReport> {
    let requirements = h.requirements()?;
    let gates = h.gates()?;
    let records = evidence::load_all(h)?;
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    let mut referenced: Vec<String> = goal.requirements.clone();
    referenced.extend(
        goal.acceptance
            .iter()
            .filter_map(|criterion| criterion.requirement.clone()),
    );
    referenced.sort();
    referenced.dedup();
    for id in &referenced {
        if let Some(requirement) = requirements.by_id(id) {
            digests.insert(
                id.clone(),
                evidence::fingerprint(h, requirement, &gates)?.digest,
            );
        }
    }

    let mut criteria = Vec::new();
    let mut unverified_requirements = Vec::new();
    for criterion in &goal.acceptance {
        let (satisfied, detail) = if let Some(requirement) = &criterion.requirement {
            check_requirement(
                &requirements,
                &gates,
                &records,
                &digests,
                snapshot,
                requirement,
                criterion.gate.as_deref(),
            )
        } else if let Some(gate) = &criterion.gate {
            check_gate(&gates, &records, &digests, goal, snapshot, gate)
        } else {
            check_manual(
                &requirements,
                &records,
                &digests,
                goal,
                criterion.satisfied_by.as_deref(),
            )
        };
        criteria.push(CriterionReport {
            id: criterion.id.clone(),
            statement: criterion.statement.clone(),
            satisfied,
            detail,
        });
    }
    for requirement in &goal.requirements {
        if !has_verified_task(snapshot, requirement) {
            unverified_requirements.push(requirement.clone());
        }
    }
    let complete = !criteria.is_empty()
        && criteria.iter().all(|report| report.satisfied)
        && unverified_requirements.is_empty();
    Ok(CompletionReport {
        goal: goal.id.clone(),
        complete,
        criteria,
        fingerprint: super::progress::fingerprint(snapshot, goal, &records),
        unverified_requirements,
    })
}

fn has_verified_task(snapshot: &EngineSnapshot, requirement: &str) -> bool {
    snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| task.requirement == requirement)
        .all(|task| task.status == TaskStatus::Verified)
        && snapshot
            .tasks
            .tasks
            .iter()
            .any(|task| task.requirement == requirement)
}

fn fresh_pass<'a>(
    records: &'a [EvidenceRecord],
    requirement: &str,
    gate: &str,
    digest: &str,
) -> Option<&'a EvidenceRecord> {
    records.iter().find(|record| {
        record.requirement == requirement
            && record.gate == gate
            && record.status == EvidenceStatus::Pass
            && record.fingerprint.digest == digest
    })
}

fn check_requirement(
    requirements: &RequirementsFile,
    gates: &GatesFile,
    records: &[EvidenceRecord],
    digests: &BTreeMap<String, String>,
    snapshot: &EngineSnapshot,
    requirement_id: &str,
    extra_gate: Option<&str>,
) -> (bool, String) {
    let Some(requirement) = requirements.by_id(requirement_id) else {
        return (
            false,
            format!("requirement {requirement_id} is not registered"),
        );
    };
    if !has_verified_task(snapshot, requirement_id) {
        return (false, format!("{requirement_id} has unverified tasks"));
    }
    let Some(digest) = digests.get(requirement_id) else {
        return (false, format!("no source fingerprint for {requirement_id}"));
    };
    if requirement.gates.is_empty() && extra_gate.is_none() {
        return (
            false,
            format!("{requirement_id} declares no gates, so it cannot be proven"),
        );
    }
    for gate_id in requirement
        .gates
        .iter()
        .map(String::as_str)
        .chain(extra_gate)
    {
        let Some(gate) = gates.by_id(gate_id) else {
            return (false, format!("gate {gate_id} is not configured"));
        };
        match fresh_pass(records, requirement_id, gate_id, digest) {
            Some(record) if record.level >= gate.level => {}
            Some(record) => {
                return (
                    false,
                    format!(
                        "gate {gate_id} evidence is {} but {} is required",
                        record.level.as_str(),
                        gate.level.as_str()
                    ),
                );
            }
            None => {
                return (
                    false,
                    format!("no fresh passing evidence for {requirement_id} gate {gate_id}"),
                );
            }
        }
    }
    (
        true,
        format!("fresh evidence for {}", requirement.gates.join(", ")),
    )
}

fn check_gate(
    gates: &GatesFile,
    records: &[EvidenceRecord],
    digests: &BTreeMap<String, String>,
    goal: &Goal,
    snapshot: &EngineSnapshot,
    gate_id: &str,
) -> (bool, String) {
    let Some(gate) = gates.by_id(gate_id) else {
        return (false, format!("gate {gate_id} is not configured"));
    };
    let mut checked = 0usize;
    for requirement in &goal.requirements {
        let Some(digest) = digests.get(requirement) else {
            continue;
        };
        if !has_verified_task(snapshot, requirement) {
            continue;
        }
        checked += 1;
        if let Some(record) = fresh_pass(records, requirement, gate_id, digest)
            && record.level >= gate.level
        {
            return (true, format!("fresh {gate_id} evidence for {requirement}"));
        }
    }
    if checked == 0 {
        (
            false,
            format!("no verified requirement is in scope for gate {gate_id}"),
        )
    } else {
        (
            false,
            format!("no fresh passing evidence for gate {gate_id}"),
        )
    }
}

fn check_manual(
    requirements: &RequirementsFile,
    records: &[EvidenceRecord],
    digests: &BTreeMap<String, String>,
    goal: &Goal,
    evidence_id: Option<&str>,
) -> (bool, String) {
    let Some(evidence_id) = evidence_id else {
        return (
            false,
            "manual criterion cites no evidence; give it a requirement, a gate, or --evidence"
                .to_owned(),
        );
    };
    let Some(record) = records.iter().find(|record| record.id == evidence_id) else {
        return (false, format!("evidence {evidence_id} does not exist"));
    };
    if record.status != EvidenceStatus::Pass {
        return (false, format!("evidence {evidence_id} did not pass"));
    }
    if requirements.by_id(&record.requirement).is_none()
        || !goal.requirements.contains(&record.requirement)
    {
        return (
            false,
            format!(
                "evidence {evidence_id} belongs to {} which is outside the goal",
                record.requirement
            ),
        );
    }
    match digests.get(&record.requirement) {
        Some(digest) if *digest == record.fingerprint.digest => (
            true,
            format!(
                "cited evidence {evidence_id} is fresh for {}",
                record.requirement
            ),
        ),
        _ => (
            false,
            format!(
                "cited evidence {evidence_id} is stale for {}",
                record.requirement
            ),
        ),
    }
}

/// Record a verified completion claim. Refuses an incomplete audit.
pub fn claim(goal: &mut Goal, report: &CompletionReport, actor: &str) -> Result<()> {
    if !report.complete {
        return Err(HarnessError::Refused(format!(
            "{} is not complete: {}",
            goal.id,
            report.describe()
        )));
    }
    if actor.trim().is_empty() {
        return Err(HarnessError::Usage(
            "a completion claim requires an actor".to_owned(),
        ));
    }
    let criteria = report
        .criteria
        .iter()
        .map(|entry| (entry.id.clone(), entry.detail.clone()))
        .collect();
    goal.completion = Some(crate::model::CompletionClaim {
        claimed_at: crate::store::now_rfc3339(),
        claimed_by: actor.to_owned(),
        fingerprint: report.fingerprint.clone(),
        criteria,
    });
    for criterion in &mut goal.acceptance {
        if let Some(entry) = report.criteria.iter().find(|e| e.id == criterion.id)
            && entry.satisfied
        {
            criterion.satisfied_at = Some(crate::store::now_rfc3339());
        }
    }
    Ok(())
}

/// A completion claim is valid only while the authoritative fingerprint is
/// unchanged. Any relevant edit, new task state, or evidence invalidation
/// makes it stale.
pub fn claim_is_fresh(goal: &Goal, current_fingerprint: &str) -> bool {
    goal.completion
        .as_ref()
        .is_some_and(|claim| claim.fingerprint == current_fingerprint)
}
