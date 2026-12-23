//! Experience capture: bounded, sanitized engineering signal from verified
//! work. Raw transcripts and gate output never enter the store; only
//! structured summaries and evidence identifiers do.

use std::process::Command;

use super::artifact::Recipe;
use super::capture::{experience_fingerprint, next_experience_id, sanitize_experience};
use super::gates::{GateClass, GateOutcomeLite, classify_gate, test_results};
use super::model::{ExperienceKind, LEARNING_SCHEMA, LifecycleState, Scope};
use super::record::{
    ApiUsage, Applicability, Experience, FailedApproach, Implementation, Measurement,
    RedactionSummary, TestResult, TokenUsage, ValidationSummary,
};
use super::store::{ExperienceStore, InsertOutcome, insert_experience, read_experiences};
use crate::error::{HarnessError, Result};
use crate::store::{Harness, now_rfc3339, sha256_hex};

/// Caller-supplied experience fields for the CLI.
#[derive(Clone, Debug, Default)]
pub struct ExperienceInput {
    pub kind: ExperienceKind,
    pub source_task: Option<String>,
    pub scope: Option<Scope>,
    pub summary: String,
    pub business_requirement: Option<String>,
    pub selected_capabilities: Vec<String>,
    pub decisions: Vec<String>,
    pub api_usage: Vec<ApiUsage>,
    pub successful_patterns: Vec<String>,
    pub failed_approaches: Vec<FailedApproach>,
    pub error_classifications: Vec<String>,
    pub verified_fixes: Vec<String>,
    pub architecture_decisions: Vec<String>,
    pub performance_measurements: Vec<Measurement>,
    pub test_results: Vec<TestResult>,
    pub manual_corrections: Vec<String>,
    pub evidence_ids: Vec<String>,
    pub validation: ValidationSummary,
    pub axvora_version: Option<String>,
    pub repository_revision: Option<String>,
    pub tokens: TokenUsage,
}

/// Detect the repository revision without failing outside Git.
pub fn detect_repository_revision(root: &std::path::Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output();
    if let Ok(output) = output
        && output.status.success()
    {
        let revision = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !revision.is_empty() {
            return revision;
        }
    }
    match std::fs::read(root.join("Cargo.lock")) {
        Ok(bytes) => format!("unversioned:{}", sha256_hex(&bytes)),
        Err(_) => "unversioned:unknown".to_owned(),
    }
}

/// Detect the AXVORA version from the project manifest.
pub fn detect_axvora_version(root: &std::path::Path) -> Result<String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|error| {
        HarnessError::Config(format!(
            "cannot detect AXVORA version (no Cargo.toml): {error}; pass --axvora-version"
        ))
    })?;
    let manifest: toml::Value = toml::from_str(&text)?;
    manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .or_else(|| {
            manifest
                .get("package")
                .and_then(|package| package.get("version"))
        })
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            HarnessError::Config(
                "Cargo.toml declares no package version; pass --axvora-version".to_owned(),
            )
        })
}

/// Build, sanitize, and persist one experience.
pub fn record(h: &Harness, input: ExperienceInput) -> Result<InsertOutcome> {
    h.config_file.learning.validate()?;
    let source_task = match input.source_task {
        Some(task) => task,
        None => {
            let snapshot = h.snapshot_full()?;
            h.current_active_task(&snapshot)
                .ok_or_else(|| HarnessError::Usage("no active task; pass --task".to_owned()))?
        }
    };
    let axvora_version = match input.axvora_version {
        Some(version) => version,
        None => detect_axvora_version(h.root())?,
    };
    let repository_revision = input
        .repository_revision
        .unwrap_or_else(|| detect_repository_revision(h.root()));
    let selected_capabilities =
        resolve_capabilities(h, &input.selected_capabilities, &axvora_version);
    let session = h.ensure_session(None).ok();
    let mut experience = Experience {
        schema: LEARNING_SCHEMA,
        id: String::new(),
        kind: input.kind,
        created_at: now_rfc3339(),
        source_task,
        session,
        repository_revision,
        axvora_version,
        scope: input
            .scope
            .unwrap_or_else(|| Scope::project(&h.config.project)),
        applicability: Applicability::default(),
        business_requirement: input.business_requirement,
        summary: input.summary,
        selected_capabilities,
        implementation: Implementation {
            decisions: input.decisions,
            api_usage: input.api_usage,
            successful_patterns: input.successful_patterns,
            failed_approaches: input.failed_approaches,
            error_classifications: input.error_classifications,
            verified_fixes: input.verified_fixes,
            test_results: input.test_results,
            architecture_decisions: input.architecture_decisions,
            performance_measurements: input.performance_measurements,
            manual_corrections: input.manual_corrections,
        },
        evidence_ids: input.evidence_ids,
        validation: input.validation,
        state: LifecycleState::Observed,
        fingerprint: String::new(),
        tokens: input.tokens,
        redaction: RedactionSummary::default(),
    };
    sanitize_experience(&mut experience);
    experience.normalize();
    experience.fingerprint = experience_fingerprint(&experience)?;
    experience.id = next_experience_id(&experience.fingerprint);
    let overhead_text = serde_json::to_string(&experience)?;
    h.with_exclusive_lock(|| {
        let outcome = insert_experience(h, experience)?;
        if outcome.is_created() {
            let mut metrics = super::metrics::LearningMetrics::load(h)?;
            metrics.record_overhead(&overhead_text);
            super::metrics::LearningMetrics::save(h, &mut metrics)?;
        }
        Ok(outcome)
    })
}

fn resolve_capabilities(h: &Harness, tags: &[String], version: &str) -> Vec<String> {
    if tags.is_empty() {
        return Vec::new();
    }
    let Ok(Some(catalog)) = crate::capability::CapabilityCatalog::load(h.root()) else {
        return tags.to_vec();
    };
    let Some(version) = crate::capability::Version::parse(version) else {
        return tags.to_vec();
    };
    let resolved: Vec<String> = catalog
        .resolve(version, tags)
        .iter()
        .map(|capability| capability.id.clone())
        .collect();
    if resolved.is_empty() {
        tags.to_vec()
    } else {
        resolved
    }
}

/// Record an observation after a task verifies. Failures are never recorded
/// as learning signal, so errors cannot be reinforced recursively.
pub fn observe_verified_task(
    h: &Harness,
    task_id: &str,
    evidence_ids: &[String],
    gates: &[GateOutcomeLite],
    prior_failure: Option<(&str, &str)>,
) -> Result<Option<String>> {
    let config = &h.config_file.learning;
    if !config.enabled || !config.observe_on_verified_task {
        return Ok(None);
    }
    let requirements = h.requirements()?;
    let snapshot = h.snapshot_full()?;
    let task = snapshot
        .tasks
        .by_id(task_id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {task_id}")))?;
    let requirement = requirements.by_id(&task.requirement);

    let mut validation = ValidationSummary {
        gate_ids: gates.iter().map(|gate| gate.gate.clone()).collect(),
        ..ValidationSummary::default()
    };
    for gate in gates {
        let slot = match classify_gate(&gate.gate) {
            GateClass::Compilation => &mut validation.compilation,
            GateClass::Tests => &mut validation.tests,
            GateClass::Security => &mut validation.security,
            GateClass::Architecture => &mut validation.architecture,
            GateClass::Other => continue,
        };
        *slot = Some(slot.unwrap_or(true) && gate.passed);
    }

    let mut input = ExperienceInput {
        kind: ExperienceKind::TaskCompleted,
        source_task: Some(task.id.clone()),
        scope: None,
        summary: format!("Verified task {}: {}", task.id, task.title),
        business_requirement: requirement.map(|r| r.id.clone()),
        selected_capabilities: requirement.map(|r| r.tags.clone()).unwrap_or_default(),
        evidence_ids: evidence_ids.to_vec(),
        test_results: test_results(gates, evidence_ids),
        validation,
        ..ExperienceInput::default()
    };
    if let Some((failure_kind, message)) = prior_failure
        && config.observe_on_error_resolution
    {
        input.kind = ExperienceKind::ErrorResolved;
        input.summary = format!(
            "Resolved {failure_kind} failure in {} after verification",
            task.id
        );
        input.failed_approaches.push(FailedApproach {
            approach: message.to_owned(),
            error_class: failure_kind.to_owned(),
            resolution: Some("verified after the recorded failure".to_owned()),
        });
        input.error_classifications.push(failure_kind.to_owned());
        input
            .verified_fixes
            .push("All required gates passed after the recorded failure".to_owned());
        input
            .successful_patterns
            .push("Re-ran the required gates after the fix".to_owned());
    }
    let outcome = record(h, input)?;
    maybe_auto_extract(h, outcome.id())?;
    Ok(Some(outcome.id().to_owned()))
}

pub(crate) fn maybe_auto_extract(h: &Harness, experience_id: &str) -> Result<()> {
    if !h.config_file.learning.auto_extract_candidates {
        return Ok(());
    }
    let metrics = super::metrics::LearningMetrics::load(h)?;
    if metrics.report().recommendation.starts_with("deprioritize") {
        return Ok(());
    }
    // Deterministic only: never spend agent tokens automatically.
    let report = match super::extract::extract_deterministic(h, experience_id) {
        Ok(report) => report,
        Err(HarnessError::Usage(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    if h.config_file.learning.auto_validate_candidates {
        for id in &report.created {
            let _ = super::recipes::validate(h, id)?;
        }
    }
    Ok(())
}

/// All experiences in the project store.
pub fn list(h: &Harness) -> Result<Vec<Experience>> {
    Ok(read_experiences(h)?.experiences)
}

/// Build a recipe candidate from a verified integration pattern.
pub fn recipe_from_experience(experience: &Experience, name: &str) -> Recipe {
    Recipe {
        name: name.to_owned(),
        when_to_use: experience.summary.clone(),
        capability_ids: experience.selected_capabilities.clone(),
        steps: experience.implementation.successful_patterns.clone(),
        code_sketch: String::new(),
        test_command: String::new(),
        security_notes: Vec::new(),
        generalization_notes:
            "Extracted from a verified task; remove application-specific details before promotion."
                .to_owned(),
        ..Recipe::default()
    }
}

/// Convenience for callers that need the store.
pub fn store(h: &Harness) -> Result<ExperienceStore> {
    read_experiences(h)
}
