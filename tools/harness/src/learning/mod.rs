//! Continuous self-learning for AXVORA application development.
//!
//! The deterministic core owns storage, lifecycle, validation, curation, and
//! bounded retrieval. Semantic reflection is delegated to the existing coding
//! agent through structured contracts: no model provider is bundled and no
//! second coding agent is implemented.
//!
//! Safety invariants:
//! - nothing is persisted from a raw transcript; fields are sanitized and
//!   bounded first;
//! - every reusable artifact inherits task, revision, version, and evidence
//!   provenance from a recorded experience, and promotion fails closed;
//! - project knowledge never becomes ecosystem knowledge implicitly;
//! - APPROVED/ACTIVE require an explicit human approval command;
//! - the learning system never writes harness source, permissions,
//!   requirements, or quality-gate policy.

pub mod artifact;
pub mod capture;
pub mod curator;
pub mod curator_scan;
pub mod curator_state;
pub mod evaluation;
pub mod experience;
pub mod extract;
pub mod gates;
pub mod learning_graph;
pub mod metrics;
pub mod migration;
pub mod model;
pub mod pack;
pub mod pack_integrity;
pub mod pack_ledger;
pub mod pins;
pub mod provenance;
pub mod recipe_catalog;
pub mod recipes;
pub mod record;
pub mod reflect;
pub mod retention;
pub mod retrieval;
pub mod sanitize;
pub mod skills;
pub mod store;
mod time;

use crate::error::{HarnessError, Result};
use crate::store::{Harness, now_rfc3339};

pub use artifact::{ArtifactKind, KnowledgeArtifact};
pub use experience::{ExperienceInput, observe_verified_task};
pub use gates::GateOutcomeLite;
pub use metrics::{LearningMetrics, MetricsReport};
pub use model::LifecycleState;
pub use record::Experience;
pub use retrieval::{RecallQuery, RecallReport};

/// Initialize the learning directory layout.
pub fn init(project_root: &std::path::Path) -> Result<()> {
    store::init(project_root)
}

/// Record one experience.
pub fn record(h: &Harness, input: ExperienceInput) -> Result<store::InsertOutcome> {
    experience::record(h, input)
}

/// Run the automatic, deterministic part of the learning lifecycle for one
/// experience: extraction plus evidence validation. Approval is never
/// automatic.
pub fn auto_learn(h: &Harness, experience_id: &str) -> Result<()> {
    experience::maybe_auto_extract(h, experience_id)
}

/// Deterministically stage candidates from one experience.
pub fn extract(h: &Harness, experience_id: &str) -> Result<reflect::ExtractReport> {
    extract::extract_deterministic(h, experience_id)
}

/// Validate one staged artifact against evidence.
pub fn validate(h: &Harness, artifact_id: &str) -> Result<recipes::ValidationOutcome> {
    recipes::validate(h, artifact_id)
}

/// Explicitly approve a validated artifact. This is the only path to
/// APPROVED, and it always requires a named actor and rationale.
pub fn approve(
    h: &Harness,
    artifact_id: &str,
    actor: &str,
    rationale: &str,
) -> Result<KnowledgeArtifact> {
    if actor.trim().is_empty() || rationale.trim().is_empty() {
        return Err(HarnessError::Usage(
            "approval requires a non-empty actor and rationale".to_owned(),
        ));
    }
    if matches!(
        actor.trim().to_ascii_lowercase().as_str(),
        "agent" | "curator" | "model" | "system" | "assistant" | "auto"
    ) {
        return Err(HarnessError::Refused(
            "the learning system and agents cannot approve their own knowledge; name a human or role"
                .to_owned(),
        ));
    }
    h.with_exclusive_lock(|| {
        let experiences = store::read_experiences(h)?;
        let mut artifacts = store::read_artifacts(h)?;
        let artifact = artifacts
            .by_id_mut(artifact_id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if artifact.state != LifecycleState::Validated {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is {}; only VALIDATED knowledge can be approved",
                artifact.state.as_str()
            )));
        }
        provenance::require_artifact(artifact, &experiences.experiences)?;
        let current_version =
            experience::detect_axvora_version(h.root()).unwrap_or_default();
        if current_version.trim().is_empty() {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} cannot be approved while the current AXVORA version is unknown"
            )));
        }
        if provenance::compatibility(
            &artifact.applicability.axvora_versions,
            &current_version,
        )
        .is_incompatible()
        {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} targets AXVORA versions {} but the project is {current_version}; revalidate before approval",
                artifact.applicability.axvora_versions.join(", ")
            )));
        }
        if artifact.validation.validated_at.is_none() {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} has no completed validation record"
            )));
        }
        if artifact.kind == ArtifactKind::Recipe && !artifact.validation.complete() {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is a recipe without complete compilation, test, security, and architecture validation"
            )));
        }
        store::write_history(h, artifact)?;
        artifact.revision = artifact.revision.saturating_add(1);
        artifact.updated_at = now_rfc3339();
        artifact.state = LifecycleState::Approved;
        artifact.approval = Some(artifact::Approval {
            actor: actor.to_owned(),
            rationale: rationale.to_owned(),
            approved_at: now_rfc3339(),
        });
        let approved = artifact.clone();
        store::write_artifacts(h, &mut artifacts)?;
        Ok(approved)
    })
}

/// Reject a staged or stale artifact.
pub fn reject(h: &Harness, artifact_id: &str, reason: &str) -> Result<KnowledgeArtifact> {
    h.with_exclusive_lock(|| {
        let mut artifacts = store::read_artifacts(h)?;
        let artifact = artifacts
            .by_id_mut(artifact_id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if !matches!(
            artifact.state,
            LifecycleState::Candidate
                | LifecycleState::Validated
                | LifecycleState::Quarantined
                | LifecycleState::Stale
        ) {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is {}; rejection applies to staged or stale knowledge",
                artifact.state.as_str()
            )));
        }
        store::write_history(h, artifact)?;
        artifact.revision = artifact.revision.saturating_add(1);
        artifact.updated_at = now_rfc3339();
        artifact.state = LifecycleState::Rejected;
        artifact.approval = None;
        artifact.quarantine = Some(artifact::Quarantine {
            reason: reason.chars().take(500).collect(),
            at: artifact.updated_at.clone(),
            by: artifact::Actor::User,
        });
        let rejected = artifact.clone();
        store::write_artifacts(h, &mut artifacts)?;
        Ok(rejected)
    })
}

/// Restore a prior revision. The restored artifact returns to VALIDATED and
/// must be approved again; applied skill files are restored from the skill
/// backup rather than silently rewritten.
pub fn rollback(h: &Harness, artifact_id: &str, revision: u64) -> Result<KnowledgeArtifact> {
    h.with_exclusive_lock(|| {
        let experiences = store::read_experiences(h)?;
        let mut artifacts = store::read_artifacts(h)?;
        let current = artifacts
            .by_id(artifact_id)
            .cloned()
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        let mut restored = store::read_history(h, artifact_id, revision)?;
        provenance::require_artifact(&restored, &experiences.experiences)?;
        store::write_history(h, &current)?;
        restored.revision = current.revision.saturating_add(1);
        restored.updated_at = now_rfc3339();
        restored.state = LifecycleState::Validated;
        restored.approval = None;
        restored.superseded_by = None;
        restored.quarantine = None;
        restored.validation.validated_at = Some(now_rfc3339());
        if let Some(slot) = artifacts.by_id_mut(artifact_id) {
            *slot = restored.clone();
        }
        store::write_artifacts(h, &mut artifacts)?;
        Ok(restored)
    })
}

/// List artifacts, optionally filtered by lifecycle state.
pub fn list(
    h: &Harness,
    state: Option<LifecycleState>,
    kind: Option<ArtifactKind>,
) -> Result<Vec<KnowledgeArtifact>> {
    let store = store::read_artifacts(h)?;
    let mut artifacts: Vec<KnowledgeArtifact> = store
        .artifacts
        .into_iter()
        .filter(|artifact| state.is_none_or(|state| artifact.state == state))
        .filter(|artifact| kind.is_none_or(|kind| artifact.kind == kind))
        .collect();
    artifacts.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(artifacts)
}

/// Bounded recall of active knowledge.
pub fn recall(h: &Harness, query: &RecallQuery) -> Result<RecallReport> {
    retrieval::recall(h, query)
}

/// Run the deterministic curator.
pub fn curate(h: &Harness, options: curator::CuratorOptions) -> Result<curator::CuratorReport> {
    curator::run(h, options)
}

/// Aggregate learning metrics and a cost/value recommendation.
pub fn metrics(h: &Harness) -> Result<MetricsReport> {
    Ok(LearningMetrics::load(h)?.report())
}
