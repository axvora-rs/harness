use std::collections::{BTreeMap, BTreeSet};

use crate::capability::Version;
use crate::routing::ResourceId;

#[derive(Clone, Debug)]
pub struct SkillSelectionRequest<'a> {
    pub task: &'a str,
    pub explicit: &'a [ResourceId],
    pub capabilities: &'a BTreeSet<String>,
    pub version: Option<Version>,
    pub max_active: usize,
    pub token_budget: usize,
    pub available_tools: &'a BTreeSet<String>,
}

impl<'a> SkillSelectionRequest<'a> {
    /// A request with conservative defaults (five skills, 4k tokens).
    #[must_use]
    pub fn new(task: &'a str) -> Self {
        static EMPTY_SET: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
        static EMPTY_IDS: [ResourceId; 0] = [];
        Self {
            task,
            explicit: &EMPTY_IDS,
            capabilities: EMPTY_SET.get_or_init(BTreeSet::new),
            version: None,
            max_active: 5,
            token_budget: 4_000,
            available_tools: EMPTY_SET.get_or_init(BTreeSet::new),
        }
    }
}

/// Why a skill was selected.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillReasonCode {
    Explicit,
    CapabilityMatch,
    LexicalMatch,
    Baseline,
    Dependency,
}

/// Why a skill was rejected.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillRejectCode {
    Unauthorized,
    Unavailable,
    VersionOutOfRange,
    ApprovalPending,
    ApprovalRejected,
    Untrusted,
    MissingTool,
    MissingDependency,
    DependencyCycle,
    BudgetExceeded,
    NotMatched,
}

/// One rejection with its cause.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct SkillRejection {
    pub id: ResourceId,
    pub code: SkillRejectCode,
    pub detail: String,
}

/// One selection reason.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct SkillReason {
    pub id: ResourceId,
    pub code: SkillReasonCode,
    pub detail: String,
}

/// Deterministic skill selection result.
#[derive(Clone, Debug, Default)]
pub struct SkillSelection {
    /// Skills chosen as roots, ranked.
    pub selected: Vec<ResourceId>,
    /// Roots plus their skill dependencies, in activation (topological) order.
    pub activated: Vec<ResourceId>,
    pub rejected: Vec<SkillRejection>,
    pub reasons: Vec<SkillReason>,
    /// Estimated activation cost of `activated`.
    pub tokens: usize,
    /// SKILL.md paths to load on demand, parallel to `activated`.
    pub load_paths: BTreeMap<ResourceId, String>,
}

/// Backwards-compatible alias used by the routing exports.
pub type SkillResolution = SkillSelection;
