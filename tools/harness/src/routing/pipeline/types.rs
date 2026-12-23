use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::capability::Version;
use crate::routing::{
    Authorization, DisclosureLevel, FederatedCatalog, ResourceId, ResourceKind, RoutingError,
    TaskCapabilityBundle,
};
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteStage {
    Mandatory,
    Discovery,
    Explicit,
    Rules,
    Cache,
    Lexical,
    Semantic,
    Decision,
    Dependencies,
    Validation,
    Bundle,
}

impl RouteStage {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mandatory => "mandatory",
            Self::Discovery => "discovery",
            Self::Explicit => "explicit",
            Self::Rules => "rules",
            Self::Cache => "cache",
            Self::Lexical => "lexical",
            Self::Semantic => "semantic",
            Self::Decision => "decision",
            Self::Dependencies => "dependencies",
            Self::Validation => "validation",
            Self::Bundle => "bundle",
        }
    }
}

/// Why a resource entered, left, or was never considered for a route.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    MandatoryResolved,
    MandatoryPreserved,
    Eligible,
    Denied,
    ExplicitMatch,
    RuleMatch,
    CapabilityMatch,
    LexicalCandidate,
    CacheHit,
    CacheRejected,
    SemanticCandidate,
    DecisionRerank,
    DependencyAdded,
    Validated,
    BudgetExceeded,
    NoMatch,
    AdvisoryFailed,
}

impl ReasonCode {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MandatoryResolved => "mandatory_resolved",
            Self::MandatoryPreserved => "mandatory_preserved",
            Self::Eligible => "eligible",
            Self::Denied => "denied",
            Self::ExplicitMatch => "explicit_match",
            Self::RuleMatch => "rule_match",
            Self::CapabilityMatch => "capability_match",
            Self::LexicalCandidate => "lexical_candidate",
            Self::CacheHit => "cache_hit",
            Self::CacheRejected => "cache_rejected",
            Self::SemanticCandidate => "semantic_candidate",
            Self::DecisionRerank => "decision_rerank",
            Self::DependencyAdded => "dependency_added",
            Self::Validated => "validated",
            Self::BudgetExceeded => "budget_exceeded",
            Self::NoMatch => "no_match",
            Self::AdvisoryFailed => "advisory_failed",
        }
    }
}

/// One machine-readable routing explanation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RouteReason {
    pub code: ReasonCode,
    pub resource: Option<ResourceId>,
    pub detail: String,
}

pub(super) fn reason(
    code: ReasonCode,
    resource: Option<ResourceId>,
    detail: impl Into<String>,
) -> RouteReason {
    RouteReason {
        code,
        resource,
        detail: detail.into(),
    }
}

/// Mandatory instructions and gates that relevance ranking may never remove.
#[derive(Clone, Debug, Default)]
pub struct MandatoryPolicy {
    pub instructions: Vec<String>,
    pub gates: Vec<String>,
}

/// Deterministic project rules evaluated before any retrieval.
pub trait DeterministicSelector {
    /// Ids selected by rules. Implementations must not return unauthorized ids;
    /// the router re-checks anyway.
    fn select(
        &self,
        request: &RouteRequest,
        catalog: &FederatedCatalog,
        authorization: &dyn Authorization,
    ) -> Vec<ResourceId>;
}

/// No project rules configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRules;

impl DeterministicSelector for NoRules {
    fn select(
        &self,
        _request: &RouteRequest,
        _catalog: &FederatedCatalog,
        _authorization: &dyn Authorization,
    ) -> Vec<ResourceId> {
        Vec::new()
    }
}

/// Optional semantic candidate source. Never required for a route.
pub trait SemanticRetriever {
    fn retrieve(&self, task: &str, limit: usize) -> Result<Vec<ResourceId>, RoutingError>;
}

/// Optional advisory reranker (a specialized Decision Model adapter).
pub trait Reranker {
    fn rerank(
        &self,
        task: &str,
        candidates: &[ResourceId],
    ) -> Result<Vec<ResourceId>, RoutingError>;
}

/// No semantic retriever configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSemanticRetriever;

impl SemanticRetriever for NoSemanticRetriever {
    fn retrieve(&self, _task: &str, _limit: usize) -> Result<Vec<ResourceId>, RoutingError> {
        Ok(Vec::new())
    }
}

/// No reranker configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoReranker;

impl Reranker for NoReranker {
    fn rerank(
        &self,
        _task: &str,
        candidates: &[ResourceId],
    ) -> Result<Vec<ResourceId>, RoutingError> {
        Ok(candidates.to_vec())
    }
}

/// One bounded routing request.
#[derive(Clone, Debug)]
pub struct RouteRequest {
    pub goal: String,
    pub task: Option<String>,
    /// Retrieval query when it differs from the task identity.
    pub query: Option<String>,
    pub explicit: Vec<ResourceId>,
    pub required_capabilities: BTreeSet<String>,
    /// Restrict discovery to these kinds; empty means every kind.
    pub kinds: BTreeSet<ResourceKind>,
    pub version: Option<Version>,
    pub max_skills: usize,
    pub max_tools: usize,
    pub token_budget: usize,
    /// Tools the caller may use, for skill prerequisite checks.
    pub available_tools: BTreeSet<String>,
    /// Query used for MCP tool discovery; falls back to the task text.
    pub mcp_query: Option<String>,
    pub use_semantic: bool,
    pub use_decision_rerank: bool,
    pub disclosure: DisclosureLevel,
}

impl RouteRequest {
    /// A conservative request for `goal`.
    #[must_use]
    pub fn new(goal: impl Into<String>) -> Self {
        Self {
            goal: goal.into(),
            task: None,
            query: None,
            explicit: Vec::new(),
            required_capabilities: BTreeSet::new(),
            kinds: BTreeSet::new(),
            version: None,
            max_skills: 5,
            max_tools: 8,
            token_budget: 4_000,
            available_tools: BTreeSet::new(),
            mcp_query: None,
            use_semantic: false,
            use_decision_rerank: false,
            disclosure: DisclosureLevel::Selected,
        }
    }

    /// Stable request digest for cache keys.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let mut material = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}",
            self.goal,
            self.task.as_deref().unwrap_or(""),
            self.query.as_deref().unwrap_or(""),
            self.mcp_query.as_deref().unwrap_or(""),
            self.version
                .map(|version| version.to_string())
                .unwrap_or_default(),
            self.max_skills,
            self.max_tools,
            self.token_budget,
            self.use_semantic,
            self.use_decision_rerank,
            self.kinds,
        );
        for id in &self.explicit {
            material.push_str("|e:");
            material.push_str(id.as_str());
        }
        for capability in &self.required_capabilities {
            material.push_str("|c:");
            material.push_str(capability);
        }
        crate::store::sha256_hex(material.as_bytes())
    }
}

/// Counters for one route, used for reproducible evaluation.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RouteStats {
    pub discovered: usize,
    pub denied: usize,
    pub lexical_candidates: usize,
    pub semantic_candidates: usize,
    pub decision_calls: usize,
    pub cache_hit: bool,
    pub skills_selected: usize,
    pub tools_selected: usize,
}

/// Complete routing result.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RouteOutcome {
    /// Furthest stage reached.
    pub stage: RouteStage,
    /// Whether retrieval was skipped because an earlier stage sufficed.
    pub short_circuited: bool,
    /// Recommended ids, deduplicated.
    pub selected: Vec<ResourceId>,
    pub bundle: TaskCapabilityBundle,
    pub reasons: Vec<RouteReason>,
    /// Rejected or denied candidates with their cause.
    pub rejected: Vec<RouteReason>,
    pub stats: RouteStats,
}
