//! Adaptive capability discovery and routing.
//!
//! This layer federates the harness's existing authoritative inventories
//! (capabilities, skills, agents, models, MCP tools, recipes, context,
//! learning) behind one discovery interface, then resolves a task request
//! through a short-circuiting pipeline: mandatory requirements, authorized
//! candidates, explicit identifiers, deterministic rules, lexical retrieval,
//! validated cache reuse, and only when genuinely ambiguous optional semantic
//! retrieval or advisory Decision Model reranking. The result is a bounded,
//! reproducible [`TaskCapabilityBundle`] with routing reasons and provenance.
//!
//! Design boundaries:
//!
//! - Discovery is not activation and not execution. Descriptors carry
//!   metadata; content is loaded only after a selection is validated.
//! - Authorization is checked before retrieval and again before execution.
//!   Every layer is deny-by-default.
//! - Mandatory instructions and quality gates are never removed by ranking.
//! - Probabilistic components can only reorder eligible candidates; they can
//!   never grant permission, approve knowledge, or widen a budget.
//! - The routing layer owns no registry, no context engine, and no agent
//!   runtime; it composes the existing ones.

use std::fmt;

mod bundle;
mod discovery;
mod fusion;
mod identity;
mod lexical;
mod mcp;
mod pipeline;
mod policy;
mod skills;

pub use bundle::{BundleBudget, DisclosureLevel, TaskCapabilityBundle};
pub use discovery::{
    DiscoveryConflict, DiscoveryFilter, DiscoverySource, FederatedCatalog, StaticSource,
};
pub use fusion::reciprocal_rank_fusion;
pub use identity::{Availability, Provenance, ResourceDescriptor, ResourceId, ResourceKind, Scope};
pub use lexical::Bm25;
pub use mcp::{
    McpInventory, McpSelection, McpServerRecord, McpToolRecord, ToolAnnotations, ToolPage,
    register_inventory, schema_revision, search_tools,
};
pub use pipeline::{
    DeterministicSelector, MandatoryPolicy, NoReranker, NoRules, NoSemanticRetriever, ReasonCode,
    Reranker, RouteCache, RouteOutcome, RouteReason, RouteRequest, RouteStage, RouteStats, Router,
    SemanticRetriever,
};
pub use policy::{Action, AllowList, ApprovalState, Authorization, DenyAll, TrustLevel};
pub use skills::{
    SkillReason, SkillRecord, SkillRejectCode, SkillRejection, SkillResolution, SkillSelection,
    SkillSelectionRequest, records_from_lock, resolve_skills, review_state,
};

/// Failure raised by discovery, routing, activation, or bundle validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RoutingError {
    /// A resource identity is malformed or unknown.
    InvalidId(String),
    /// The request itself is malformed or contradictory.
    InvalidRequest(String),
    /// A resource is not authorized for the requested action.
    Unauthorized(ResourceId),
    /// A cached or discovered revision no longer matches the inventory.
    StaleRevision {
        resource: ResourceId,
        expected: String,
        actual: String,
    },
    /// A dependency chain repeats a resource.
    DependencyCycle(Vec<ResourceId>),
    /// A bounded budget cannot hold the requested resources.
    BudgetExceeded {
        limit: usize,
        needed: usize,
        unit: &'static str,
    },
    /// A mandatory requirement selected nothing eligible.
    MissingCapability(String),
    /// An optional advisory stage failed; the deterministic result stands.
    Advisory(String),
}

impl fmt::Display for RoutingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId(detail) => write!(formatter, "invalid resource id: {detail}"),
            Self::InvalidRequest(detail) => write!(formatter, "invalid routing request: {detail}"),
            Self::Unauthorized(id) => write!(formatter, "resource {id} is not authorized"),
            Self::StaleRevision {
                resource,
                expected,
                actual,
            } => write!(
                formatter,
                "resource {resource} revision changed (expected {expected}, found {actual})"
            ),
            Self::DependencyCycle(chain) => {
                let chain: Vec<String> = chain.iter().map(ToString::to_string).collect();
                write!(formatter, "dependency cycle: {}", chain.join(" -> "))
            }
            Self::BudgetExceeded {
                limit,
                needed,
                unit,
            } => write!(
                formatter,
                "routing budget exceeded: {needed} {unit} needed, {limit} allowed"
            ),
            Self::MissingCapability(capability) => {
                write!(formatter, "no eligible resource provides {capability:?}")
            }
            Self::Advisory(detail) => write!(formatter, "advisory stage failed: {detail}"),
        }
    }
}

impl std::error::Error for RoutingError {}

impl From<RoutingError> for crate::error::HarnessError {
    fn from(error: RoutingError) -> Self {
        match error {
            RoutingError::BudgetExceeded { .. } => Self::Budget(error.to_string()),
            RoutingError::Unauthorized(_) | RoutingError::DependencyCycle(_) => {
                Self::Refused(error.to_string())
            }
            RoutingError::InvalidId(_) | RoutingError::InvalidRequest(_) => {
                Self::Usage(error.to_string())
            }
            RoutingError::StaleRevision { .. }
            | RoutingError::MissingCapability(_)
            | RoutingError::Advisory(_) => Self::Config(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests;
