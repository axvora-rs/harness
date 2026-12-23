//! Bounded, deterministic retrieval with progressive disclosure: metadata
//! first, full content only on activation. Ranking uses scope, version
//! compatibility, tag/capability overlap, lexical relevance, and measured
//! effectiveness.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::artifact::{ArtifactKind, KnowledgeArtifact};
use super::metrics::LearningMetrics;
use super::model::LifecycleState;
use super::provenance::{Compatibility, compatibility};
use super::sanitize::{similarity, tokens};
use super::store::{read_artifacts, write_artifacts, write_history};
use super::time::age_days;
use crate::error::{HarnessError, Result};
use crate::store::{Harness, now_rfc3339};
use crate::token::estimate_tokens;

/// What the caller is working on. Empty filters mean "everything in scope".
#[derive(Clone, Debug, Default)]
pub struct RecallQuery {
    pub project: Option<String>,
    pub tags: Vec<String>,
    pub capability_ids: Vec<String>,
    pub text: String,
    /// Requirement title/description for business relevance.
    pub requirement: Option<String>,
    pub axvora_version: Option<String>,
    pub max_results: Option<usize>,
    pub max_tokens: Option<usize>,
    /// Defaults to ACTIVE only.
    pub include_states: Vec<LifecycleState>,
}

/// Lightweight retrieval hit (progressive disclosure level one).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RecallResult {
    pub id: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub summary: String,
    pub scope: String,
    pub score: f32,
    /// Score components for measuring retrieval quality.
    pub signals: BTreeMap<String, f32>,
    pub token_estimate: usize,
}

/// Bounded retrieval report with exclusion counts for honest precision
/// analysis.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RecallReport {
    pub results: Vec<RecallResult>,
    pub considered: usize,
    pub excluded_scope: usize,
    pub excluded_version: usize,
    pub excluded_state: usize,
    pub excluded_ineffective: usize,
    pub tokens: usize,
    pub truncated_by_budget: bool,
}

/// Recall metadata without persisting telemetry. Safe to call from context
/// assembly.
pub fn recall(h: &Harness, query: &RecallQuery) -> Result<RecallReport> {
    let store = read_artifacts(h)?;
    let project = query
        .project
        .clone()
        .unwrap_or_else(|| h.config.project.clone());
    let current_version = query
        .axvora_version
        .clone()
        .unwrap_or_else(|| detect_current_version(h));
    let max_results = query
        .max_results
        .unwrap_or(h.config_file.learning.retrieval_max_results);
    let max_tokens = query
        .max_tokens
        .unwrap_or(h.config_file.learning.retrieval_max_tokens);
    let states: BTreeSet<LifecycleState> = if query.include_states.is_empty() {
        [LifecycleState::Active].into_iter().collect()
    } else {
        query.include_states.iter().copied().collect()
    };
    let query_tokens = tokens(&format!(
        "{} {} {} {}",
        query.text,
        query.requirement.clone().unwrap_or_default(),
        query.tags.join(" "),
        query.capability_ids.join(" ")
    ));
    let now = crate::store::now_rfc3339();
    let tags: BTreeSet<String> = query
        .tags
        .iter()
        .map(|tag| tag.to_ascii_lowercase())
        .collect();
    let capabilities: BTreeSet<String> = query
        .capability_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();

    let mut report = RecallReport {
        considered: store.artifacts.len(),
        ..RecallReport::default()
    };
    let mut scored = Vec::new();
    for artifact in &store.artifacts {
        if !states.contains(&artifact.state) {
            report.excluded_state += 1;
            continue;
        }
        if !artifact.is_visible_to(&project) {
            report.excluded_scope += 1;
            continue;
        }
        let compatible = compatibility(&artifact.applicability.axvora_versions, &current_version);
        if compatible == Compatibility::Incompatible {
            report.excluded_version += 1;
            continue;
        }
        if artifact
            .effectiveness
            .success_rate()
            .is_some_and(|rate| rate < 0.34)
            && artifact.effectiveness.applications >= 3
        {
            report.excluded_ineffective += 1;
            continue;
        }
        let mut signals = BTreeMap::new();
        signals.insert(
            "version".to_owned(),
            if compatible == Compatibility::Compatible {
                20.0
            } else {
                0.0
            },
        );
        let artifact_tags: BTreeSet<String> = artifact
            .applicability
            .tags
            .iter()
            .chain(artifact.applicability.capability_ids.iter())
            .map(|value| value.to_ascii_lowercase())
            .collect();
        signals.insert(
            "tags".to_owned(),
            (tags.intersection(&artifact_tags).count() as f32 * 8.0).min(24.0),
        );
        signals.insert(
            "capabilities".to_owned(),
            (capabilities.intersection(&artifact_tags).count() as f32 * 10.0).min(30.0),
        );
        let artifact_tokens = tokens(&format!(
            "{} {} {}",
            artifact.title, artifact.summary, artifact.content
        ));
        signals.insert(
            "lexical".to_owned(),
            similarity(&query_tokens, &artifact_tokens) * 30.0,
        );
        signals.insert("effectiveness".to_owned(), artifact.effectiveness_score());
        let evidence_quality = (artifact.provenance.evidence_ids.len().min(5) as f32) * 0.5
            + if artifact.validation.validated_at.is_some() {
                2.0
            } else {
                0.0
            }
            + if artifact.approval.is_some() {
                1.0
            } else {
                0.0
            };
        signals.insert("evidence_quality".to_owned(), evidence_quality);
        let age = age_days(&artifact.updated_at, &now).unwrap_or(0);
        let stale_after = h.config_file.learning.stale_after_days as i64;
        signals.insert(
            "freshness".to_owned(),
            if age <= 7 {
                1.0
            } else if age > stale_after {
                -(((age - stale_after) / 30).clamp(0, 5) as f32)
            } else {
                0.0
            },
        );
        if artifact.scope.is_ecosystem() {
            signals.insert("ecosystem_penalty".to_owned(), -2.0);
        }
        let score: f32 = 1.0 + signals.values().sum::<f32>();
        scored.push((score, artifact, signals));
    }
    scored.sort_by(|(left_score, left, _), (right_score, right, _)| {
        right_score
            .partial_cmp(left_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.id.cmp(&right.id))
    });
    for (score, artifact, signals) in scored {
        if report.results.len() >= max_results {
            break;
        }
        let token_estimate =
            estimate_tokens(&artifact.title) + estimate_tokens(&artifact.summary) + 8;
        if report.tokens + token_estimate > max_tokens {
            report.truncated_by_budget = true;
            continue;
        }
        report.tokens += token_estimate;
        report.results.push(RecallResult {
            id: artifact.id.clone(),
            kind: artifact.kind,
            title: artifact.title.clone(),
            summary: artifact.summary.clone(),
            scope: artifact.scope.label(),
            score,
            signals,
            token_estimate,
        });
    }
    Ok(report)
}

/// Load one artifact's full content (progressive disclosure level two).
pub fn activate(h: &Harness, artifact_id: &str) -> Result<KnowledgeArtifact> {
    let store = read_artifacts(h)?;
    store
        .by_id(artifact_id)
        .cloned()
        .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))
}

/// Persist retrieval telemetry for a report.
pub fn record_retrieval(h: &Harness, report: &RecallReport) -> Result<()> {
    if report.results.is_empty() {
        return Ok(());
    }
    h.with_exclusive_lock(|| {
        let mut artifacts = read_artifacts(h)?;
        for result in &report.results {
            if let Some(artifact) = artifacts.by_id_mut(&result.id) {
                artifact.effectiveness.retrievals =
                    artifact.effectiveness.retrievals.saturating_add(1);
            }
        }
        write_artifacts(h, &mut artifacts)?;
        let mut metrics = LearningMetrics::load(h)?;
        metrics.record_retrieval(report.tokens);
        LearningMetrics::save(h, &mut metrics)
    })
}

/// Record whether applying an artifact succeeded, with only reported token
/// savings. This drives effectiveness ranking and curator pruning.
pub fn feedback(
    h: &Harness,
    artifact_id: &str,
    success: bool,
    tokens_saved: u64,
) -> Result<String> {
    let cap = h.config_file.learning.retrieval_max_tokens as u64;
    let requested = tokens_saved;
    let tokens_saved = tokens_saved.min(cap);
    h.with_exclusive_lock(|| {
        let mut artifacts = read_artifacts(h)?;
        let artifact = artifacts
            .by_id_mut(artifact_id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if !matches!(
            artifact.state,
            LifecycleState::Active | LifecycleState::Approved
        ) {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is {}; feedback applies to APPROVED or ACTIVE knowledge",
                artifact.state.as_str()
            )));
        }
        artifact
            .effectiveness
            .record_application(success, tokens_saved, &now_rfc3339());
        write_history(h, artifact)?;
        artifact.revision = artifact.revision.saturating_add(1);
        artifact.updated_at = now_rfc3339();
        write_artifacts(h, &mut artifacts)?;
        let mut metrics = LearningMetrics::load(h)?;
        metrics.record_application(success, tokens_saved);
        LearningMetrics::save(h, &mut metrics)?;
        Ok(format!(
            "recorded {} application of {artifact_id} ({} saved tokens{})",
            if success { "successful" } else { "failed" },
            tokens_saved,
            if requested > cap {
                format!(", capped at {cap}")
            } else {
                String::new()
            }
        ))
    })
}

fn detect_current_version(h: &Harness) -> String {
    super::experience::detect_axvora_version(h.root()).unwrap_or_default()
}
