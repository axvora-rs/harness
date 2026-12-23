//! Evidence-based validation for knowledge artifacts. A recipe is only
//! validated through passing compilation, integration-test, security, and
//! architecture evidence for its source task; an unverified recipe can never
//! reach the trusted catalog.

use std::collections::BTreeSet;

use super::artifact::{ArtifactKind, KnowledgeArtifact};
use super::gates::{GateClass, classify_gate};
use super::model::LifecycleState;
use super::provenance::require_artifact;
use super::skills::validate_skill_md;
use super::store::{read_artifacts, read_experiences, write_artifacts, write_history};
use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::model::EvidenceStatus;
use crate::store::{Harness, now_rfc3339};

/// Result of one explicit validation pass.
#[derive(Clone, Debug)]
pub struct ValidationOutcome {
    pub artifact: String,
    pub state: LifecycleState,
    pub passed: bool,
    pub gates_checked: Vec<String>,
    pub failures: Vec<String>,
}

/// Validate one artifact against evidence, provenance, and kind-specific
/// requirements. Never promotes beyond VALIDATED.
pub fn validate(h: &Harness, artifact_id: &str) -> Result<ValidationOutcome> {
    h.with_exclusive_lock(|| {
        let experiences = read_experiences(h)?;
        let mut artifacts = read_artifacts(h)?;
        let artifact = artifacts
            .by_id(artifact_id)
            .cloned()
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if !matches!(
            artifact.state,
            LifecycleState::Candidate | LifecycleState::Stale | LifecycleState::Quarantined
        ) {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is {}; validation applies to CANDIDATE, STALE, or QUARANTINED",
                artifact.state.as_str()
            )));
        }
        let mut failures = Vec::new();
        if let Err(error) = require_artifact(&artifact, &experiences.experiences) {
            failures.push(error.to_string());
        }
        let records = evidence::load_all(h)?;
        let requirement_id = artifact
            .provenance
            .experience_ids
            .iter()
            .filter_map(|id| experiences.by_id(id))
            .find_map(|experience| experience.business_requirement.clone());
        let gates_file = h.gates().ok();
        let freshness_digest = match &requirement_id {
            Some(requirement_id) => match h.requirements()?.by_id(requirement_id) {
                Some(requirement) => match &gates_file {
                    Some(gates) => match evidence::fingerprint(h, requirement, gates) {
                        Ok(fingerprint) => Some(fingerprint.digest),
                        Err(error) => {
                            failures.push(format!(
                                "cannot verify evidence freshness for {requirement_id}: {error}"
                            ));
                            None
                        }
                    },
                    None => {
                        failures.push(
                            "quality-gate definitions are unavailable; cannot verify evidence freshness"
                                .to_owned(),
                        );
                        None
                    }
                },
                None => {
                    failures.push(format!(
                        "source requirement {requirement_id} is not in the registry"
                    ));
                    None
                }
            },
            None => {
                failures.push(
                    "no source requirement on any cited experience; evidence freshness cannot be verified"
                        .to_owned(),
                );
                None
            }
        };
        let mut passing = BTreeSet::new();
        for evidence_id in &artifact.provenance.evidence_ids {
            match records.iter().find(|record| &record.id == evidence_id) {
                Some(record) if record.status == EvidenceStatus::Pass => {
                    let problems = verify_record(
                        &artifact,
                        record,
                        requirement_id.as_ref(),
                        freshness_digest.as_ref(),
                        gates_file.as_ref(),
                    );
                    if problems.is_empty() {
                        passing.insert(record.gate.clone());
                    } else {
                        failures.extend(problems);
                    }
                }
                Some(record) => failures.push(format!(
                    "evidence {evidence_id} for gate {} is {:?}, not a pass",
                    record.gate, record.status
                )),
                None => failures.push(format!("evidence {evidence_id} does not exist")),
            }
        }
        for gate in &artifact.validation.required_gates {
            match evidence::latest(&records, &artifact.provenance.source_task, Some(gate)) {
                Some(record) if record.status == EvidenceStatus::Pass => {
                    failures.extend(verify_record(
                        &artifact,
                        record,
                        requirement_id.as_ref(),
                        freshness_digest.as_ref(),
                        gates_file.as_ref(),
                    ));
                }
                Some(record) => failures.push(format!(
                    "required gate {gate} is {:?} for {}",
                    record.status, artifact.provenance.source_task
                )),
                None => failures.push(format!(
                    "required gate {gate} has no evidence for {}",
                    artifact.provenance.source_task
                )),
            }
        }
        let classes: BTreeSet<GateClass> = artifact
            .validation
            .required_gates
            .iter()
            .map(|gate| classify_gate(gate))
            .collect();
        let (compilation, tests, security, architecture) = dimension_flags(&artifact, &passing);
        if artifact.kind == ArtifactKind::Recipe {
            for (class, name) in [
                (GateClass::Compilation, "compilation"),
                (GateClass::Tests, "integration tests"),
                (GateClass::Security, "security"),
                (GateClass::Architecture, "architecture"),
            ] {
                if !classes.contains(&class) {
                    failures.push(format!("recipe validation has no {name} gate"));
                }
            }
            if artifact
                .recipe
                .as_ref()
                .is_none_or(|recipe| recipe.generalization_notes.trim().is_empty())
            {
                failures.push("recipe is missing generalization notes".to_owned());
            }
        }
        kind_specific(
            &artifact,
            &experiences,
            &passing,
            &mut failures,
            (compilation, tests, security, architecture),
        );
        let passed = failures.is_empty();
        if let Some(current) = artifacts.by_id_mut(artifact_id) {
            write_history(h, current)?;
            current.revision = current.revision.saturating_add(1);
            current.updated_at = now_rfc3339();
            current.validation.compilation = compilation;
            current.validation.tests = tests;
            current.validation.security = security;
            current.validation.architecture = architecture;
            current.validation.failures = failures.clone();
            current.validation.validated_at = passed.then(now_rfc3339);
            if passed {
                current.state = LifecycleState::Validated;
                current.quarantine = None;
                current.approval = None;
            } else if current.state == LifecycleState::Quarantined {
                current.state = LifecycleState::Candidate;
            }
        }
        let state = artifacts
            .by_id(artifact_id)
            .map(|artifact| artifact.state)
            .unwrap_or(LifecycleState::Candidate);
        write_artifacts(h, &mut artifacts)?;
        Ok(ValidationOutcome {
            artifact: artifact_id.to_owned(),
            state,
            passed,
            gates_checked: artifact.validation.required_gates.clone(),
            failures,
        })
    })
}

fn dimension_flags(
    artifact: &KnowledgeArtifact,
    passing: &BTreeSet<String>,
) -> (Option<bool>, Option<bool>, Option<bool>, Option<bool>) {
    let flag = |class: GateClass| {
        let gates: Vec<&String> = artifact
            .validation
            .required_gates
            .iter()
            .filter(|gate| classify_gate(gate) == class)
            .collect();
        if gates.is_empty() {
            None
        } else {
            Some(gates.iter().all(|gate| passing.contains(*gate)))
        }
    };
    (
        flag(GateClass::Compilation),
        flag(GateClass::Tests),
        flag(GateClass::Security),
        flag(GateClass::Architecture),
    )
}

fn kind_specific(
    artifact: &KnowledgeArtifact,
    experiences: &super::store::ExperienceStore,
    passing: &BTreeSet<String>,
    failures: &mut Vec<String>,
    flags: (Option<bool>, Option<bool>, Option<bool>, Option<bool>),
) {
    match artifact.kind {
        ArtifactKind::Skill => match &artifact.skill {
            Some(skill) => {
                if matches!(skill.action, super::artifact::SkillAction::Create) {
                    let validation = validate_skill_md(&skill.content, &skill.target);
                    failures.extend(validation.issues);
                } else if skill.content.trim().is_empty() {
                    failures.push("skill patch content is empty".to_owned());
                }
            }
            None => failures.push("skill artifact has no proposal".to_owned()),
        },
        ArtifactKind::Recipe => {
            if flags.0.zip(flags.1).zip(flags.2).zip(flags.3).is_none_or(
                |(((compilation, tests), security), architecture)| {
                    !(compilation && tests && security && architecture)
                },
            ) {
                failures.push(
                    "recipe requires passing compilation, tests, security, and architecture gates"
                        .to_owned(),
                );
            }
        }
        ArtifactKind::Fact => {
            if !passing.iter().any(|gate| {
                matches!(
                    classify_gate(gate),
                    GateClass::Tests | GateClass::Compilation
                )
            }) {
                failures
                    .push("fact requires at least one passing test or compilation gate".to_owned());
            }
        }
        ArtifactKind::FailurePattern => {
            let has_signal = artifact
                .provenance
                .experience_ids
                .iter()
                .filter_map(|id| experiences.by_id(id))
                .any(|experience| {
                    !experience.implementation.failed_approaches.is_empty()
                        && !experience.implementation.verified_fixes.is_empty()
                })
                || artifact.content.contains("Verified fix");
            if !has_signal {
                failures
                    .push("failure pattern needs a failed approach and a verified fix".to_owned());
            }
        }
        ArtifactKind::ArchitectureConstraint => {
            let has_decision = artifact
                .provenance
                .experience_ids
                .iter()
                .filter_map(|id| experiences.by_id(id))
                .any(|experience| !experience.implementation.architecture_decisions.is_empty());
            if !has_decision && flags.3 != Some(true) {
                failures.push(
                    "architecture constraint needs an architecture decision or passing architecture gate"
                        .to_owned(),
                );
            }
        }
    }
}

fn verify_record(
    artifact: &KnowledgeArtifact,
    record: &crate::model::EvidenceRecord,
    requirement_id: Option<&String>,
    freshness_digest: Option<&String>,
    gates: Option<&crate::model::GatesFile>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let evidence_id = &record.id;
    if record.task != artifact.provenance.source_task {
        problems.push(format!(
            "evidence {evidence_id} belongs to task {}, not {}",
            record.task, artifact.provenance.source_task
        ));
    }
    if let Some(requirement_id) = requirement_id
        && &record.requirement != requirement_id
    {
        problems.push(format!(
            "evidence {evidence_id} belongs to requirement {}, not {requirement_id}",
            record.requirement
        ));
    }
    if record.exit_code != Some(0) {
        problems.push(format!(
            "evidence {evidence_id} has no zero exit code ({:?})",
            record.exit_code
        ));
    }
    match gates.and_then(|gates| gates.by_id(&record.gate)) {
        Some(gate) if gate.command == record.command => {}
        Some(_) => problems.push(format!(
            "evidence {evidence_id} command does not match the current gate definition"
        )),
        None => problems.push(format!(
            "evidence {evidence_id} names undefined gate {}",
            record.gate
        )),
    }
    if let Some(digest) = freshness_digest
        && &record.fingerprint.digest != digest
    {
        problems.push(format!(
            "evidence {evidence_id} is stale for the current requirement fingerprint"
        ));
    }
    problems
}
