//! Learning records: bounded engineering experiences and their lifecycle.
//!
//! Nothing here is a raw transcript. Every field is a bounded, sanitized
//! summary, and every promotable artifact must point back to a task,
//! repository revision, AXVORA version, and evidence record.

use serde::{Deserialize, Serialize};

/// Current schema for learning documents.
pub const LEARNING_SCHEMA: u32 = 1;

/// Evidence-backed lifecycle shared by experiences and knowledge artifacts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleState {
    /// Captured, not yet proposed as reusable knowledge.
    #[default]
    Observed,
    /// Proposed knowledge with incomplete validation.
    Candidate,
    /// Provenance and deterministic checks passed; awaiting a human.
    Validated,
    /// Explicitly approved by a human decision.
    Approved,
    /// In the trusted retrieval catalog.
    Active,
    /// Version drift, age, or ineffectiveness: must be revalidated.
    Stale,
    /// Unsafe, contradictory, or unverifiable: excluded from retrieval.
    Quarantined,
    /// Deliberately declined.
    Rejected,
    /// Replaced by a newer artifact.
    Superseded,
    /// Retired past the archive window; retained until retention expires.
    Archived,
}

impl LifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "OBSERVED",
            Self::Candidate => "CANDIDATE",
            Self::Validated => "VALIDATED",
            Self::Approved => "APPROVED",
            Self::Active => "ACTIVE",
            Self::Stale => "STALE",
            Self::Quarantined => "QUARANTINED",
            Self::Rejected => "REJECTED",
            Self::Superseded => "SUPERSEDED",
            Self::Archived => "ARCHIVED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_uppercase().as_str() {
            "OBSERVED" => Self::Observed,
            "CANDIDATE" => Self::Candidate,
            "VALIDATED" => Self::Validated,
            "APPROVED" => Self::Approved,
            "ACTIVE" => Self::Active,
            "STALE" => Self::Stale,
            "QUARANTINED" => Self::Quarantined,
            "REJECTED" => Self::Rejected,
            "SUPERSEDED" => Self::Superseded,
            "ARCHIVED" => Self::Archived,
            _ => return None,
        })
    }

    /// Enforced transition graph. Approval and activation are only reachable
    /// through explicit commands, never through observation or extraction.
    pub fn can_transition_to(self, next: Self) -> bool {
        use LifecycleState::{
            Active, Approved, Archived, Candidate, Observed, Quarantined, Rejected, Stale,
            Superseded, Validated,
        };
        matches!(
            (self, next),
            (Observed, Candidate)
                | (Observed, Rejected)
                | (Observed, Quarantined)
                | (Candidate, Validated)
                | (Candidate, Rejected)
                | (Candidate, Quarantined)
                | (Candidate, Superseded)
                | (Validated, Approved)
                | (Validated, Rejected)
                | (Validated, Quarantined)
                | (Validated, Superseded)
                | (Approved, Active)
                | (Approved, Stale)
                | (Approved, Quarantined)
                | (Approved, Superseded)
                | (Active, Stale)
                | (Active, Quarantined)
                | (Active, Superseded)
                | (Stale, Candidate)
                | (Stale, Archived)
                | (Stale, Quarantined)
                | (Stale, Superseded)
                | (Quarantined, Candidate)
                | (Quarantined, Rejected)
                | (Quarantined, Superseded)
                | (Quarantined, Archived)
                | (Superseded, Archived)
        )
    }

    /// Terminal states never return to retrieval.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Rejected | Self::Archived)
    }

    /// States that may appear in trusted retrieval.
    pub fn is_retrievable(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Why an experience was captured.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ExperienceKind {
    TaskCompleted,
    ErrorResolved,
    DeveloperCorrection,
    IntegrationPattern,
    #[default]
    ExplicitRequest,
}

impl ExperienceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskCompleted => "task_completed",
            Self::ErrorResolved => "error_resolved",
            Self::DeveloperCorrection => "developer_correction",
            Self::IntegrationPattern => "integration_pattern",
            Self::ExplicitRequest => "explicit_request",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "task_completed" | "task" | "completed" => Self::TaskCompleted,
            "error_resolved" | "error" | "fix" => Self::ErrorResolved,
            "developer_correction" | "correction" => Self::DeveloperCorrection,
            "integration_pattern" | "integration" => Self::IntegrationPattern,
            "explicit_request" | "explicit" => Self::ExplicitRequest,
            _ => return None,
        })
    }
}

/// Visibility boundary for an experience or artifact.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    /// Knowledge belongs to one consuming project.
    Project { project: String },
    /// Knowledge was explicitly promoted for every AXVORA project.
    Ecosystem,
}

impl Scope {
    pub fn project(project: &str) -> Self {
        Self::Project {
            project: project.to_owned(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Project { project } => format!("project:{project}"),
            Self::Ecosystem => "ecosystem".to_owned(),
        }
    }

    pub fn is_ecosystem(&self) -> bool {
        matches!(self, Self::Ecosystem)
    }

    /// Whether knowledge in `self` may be applied in `target`.
    pub fn visible_in(&self, target_project: &str) -> bool {
        match self {
            Self::Project { project } => project == target_project,
            Self::Ecosystem => true,
        }
    }
}
