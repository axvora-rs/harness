//! Bounded experience records and the structured engineering signal they
//! carry.

use serde::{Deserialize, Serialize};

use super::model::{ExperienceKind, LEARNING_SCHEMA, LifecycleState, Scope};

/// Where and when an artifact applies.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Applicability {
    #[serde(default)]
    pub capability_ids: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// AXVORA versions this knowledge was verified against.
    #[serde(default)]
    pub axvora_versions: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    /// Cargo feature flags this knowledge depends on.
    #[serde(default)]
    pub features: Vec<String>,
    /// Repository-relative paths or globs.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub notes: String,
}

impl Applicability {
    pub fn normalize(&mut self) {
        sort_dedup(&mut self.capability_ids);
        sort_dedup(&mut self.tags);
        sort_dedup(&mut self.axvora_versions);
        sort_dedup(&mut self.languages);
        sort_dedup(&mut self.features);
        sort_dedup(&mut self.paths);
        self.notes = self.notes.trim().to_owned();
    }
}

/// A failed approach and, when known, what resolved it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct FailedApproach {
    pub approach: String,
    #[serde(default)]
    pub error_class: String,
    #[serde(default)]
    pub resolution: Option<String>,
}

/// One AXVORA API observed in use.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiUsage {
    pub capability: String,
    pub api: String,
    #[serde(default)]
    pub axvora_version: Option<String>,
}

/// One test or gate outcome, referenced by evidence id.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct TestResult {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub evidence_id: Option<String>,
}

/// One performance observation.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Measurement {
    pub metric: String,
    pub value: String,
    #[serde(default)]
    pub unit: String,
}

/// The engineering substance of an experience.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Implementation {
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub api_usage: Vec<ApiUsage>,
    #[serde(default)]
    pub successful_patterns: Vec<String>,
    #[serde(default)]
    pub failed_approaches: Vec<FailedApproach>,
    #[serde(default)]
    pub error_classifications: Vec<String>,
    #[serde(default)]
    pub verified_fixes: Vec<String>,
    #[serde(default)]
    pub test_results: Vec<TestResult>,
    #[serde(default)]
    pub architecture_decisions: Vec<String>,
    #[serde(default)]
    pub performance_measurements: Vec<Measurement>,
    #[serde(default)]
    pub manual_corrections: Vec<String>,
}

impl Implementation {
    /// True when the experience carries at least one reusable engineering
    /// signal rather than only bookkeeping.
    pub fn has_signal(&self) -> bool {
        !self.decisions.is_empty()
            || !self.api_usage.is_empty()
            || !self.successful_patterns.is_empty()
            || !self.failed_approaches.is_empty()
            || !self.verified_fixes.is_empty()
            || !self.architecture_decisions.is_empty()
            || !self.manual_corrections.is_empty()
    }

    pub fn normalize(&mut self) {
        for list in [
            &mut self.decisions,
            &mut self.error_classifications,
            &mut self.verified_fixes,
            &mut self.successful_patterns,
            &mut self.architecture_decisions,
            &mut self.manual_corrections,
        ] {
            sort_dedup(list);
        }
        self.api_usage
            .sort_by(|a, b| (&a.capability, &a.api).cmp(&(&b.capability, &b.api)));
        self.api_usage
            .dedup_by(|a, b| a.capability == b.capability && a.api == b.api);
        self.failed_approaches
            .sort_by(|a, b| (&a.approach, &a.error_class).cmp(&(&b.approach, &b.error_class)));
        self.test_results.sort_by(|a, b| a.name.cmp(&b.name));
        self.performance_measurements
            .sort_by(|a, b| a.metric.cmp(&b.metric));
    }
}

/// Verification facts attached to an experience.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationSummary {
    #[serde(default)]
    pub compilation: Option<bool>,
    #[serde(default)]
    pub tests: Option<bool>,
    #[serde(default)]
    pub security: Option<bool>,
    #[serde(default)]
    pub architecture: Option<bool>,
    #[serde(default)]
    pub gate_ids: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl ValidationSummary {
    pub fn all_required_passed(&self) -> bool {
        self.compilation == Some(true)
            && self.tests == Some(true)
            && self.security == Some(true)
            && self.architecture == Some(true)
    }
}

/// Token accounting for one unit of work.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
}

impl TokenUsage {
    pub fn total(self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// What sanitization changed before persistence.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RedactionSummary {
    #[serde(default)]
    pub redacted_fields: u32,
    #[serde(default)]
    pub truncated_fields: u32,
    #[serde(default)]
    pub dropped_chars: u64,
}

impl RedactionSummary {
    pub fn merge(&mut self, other: Self) {
        self.redacted_fields = self.redacted_fields.saturating_add(other.redacted_fields);
        self.truncated_fields = self.truncated_fields.saturating_add(other.truncated_fields);
        self.dropped_chars = self.dropped_chars.saturating_add(other.dropped_chars);
    }
}

/// One bounded, sanitized engineering experience.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Experience {
    #[serde(default = "schema")]
    pub schema: u32,
    pub id: String,
    pub kind: ExperienceKind,
    pub created_at: String,
    pub source_task: String,
    #[serde(default)]
    pub session: Option<String>,
    pub repository_revision: String,
    pub axvora_version: String,
    pub scope: Scope,
    #[serde(default)]
    pub applicability: Applicability,
    #[serde(default)]
    pub business_requirement: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub selected_capabilities: Vec<String>,
    #[serde(default)]
    pub implementation: Implementation,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    #[serde(default)]
    pub validation: ValidationSummary,
    #[serde(default)]
    pub state: LifecycleState,
    pub fingerprint: String,
    #[serde(default)]
    pub tokens: TokenUsage,
    #[serde(default)]
    pub redaction: RedactionSummary,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

impl Experience {
    pub fn normalize(&mut self) {
        sort_dedup(&mut self.selected_capabilities);
        sort_dedup(&mut self.evidence_ids);
        self.applicability.normalize();
        self.implementation.normalize();
        self.validation.gate_ids.sort();
        self.validation.gate_ids.dedup();
    }

    /// Whether this experience satisfies the minimum provenance every
    /// reusable artifact must inherit.
    pub fn has_strict_provenance(&self) -> bool {
        !self.source_task.trim().is_empty()
            && !self.repository_revision.trim().is_empty()
            && !self.axvora_version.trim().is_empty()
            && !self.evidence_ids.is_empty()
    }
}

pub(crate) fn sort_dedup(values: &mut Vec<String>) {
    values.retain(|value| !value.trim().is_empty());
    values.sort();
    values.dedup();
}
