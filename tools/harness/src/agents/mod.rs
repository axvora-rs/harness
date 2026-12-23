//! AXVORA agent execution layer.
//!
//! This is deliberately not a general agent-orchestration platform: OpenCode is
//! the only executable runtime adapter, there is no plugin runtime loader, no
//! scheduler, and no runtime marketplace. The layers are separate:
//! - [`runtime`] is the executor boundary (not an inference API);
//! - [`discovery`] observes installed tooling without authorizing it;
//! - [`registry`] merges inventory with trusted AXVORA configuration;
//! - [`routing`] selects deterministically and explains every candidate;
//! - [`execution`] reuses AXVORA task leases, locks, and bounded process control.
//!
//! Execution records are operational history and never verification evidence.

pub mod descriptor;
pub mod discovery;
pub mod execution;
pub mod ids;
mod opencode_runtime;
pub mod registry;
pub mod routing;
pub mod runtime;

pub use descriptor::{
    AgentDescriptor, DataClassification, DiscoverySupport, HealthReason, InventorySource,
    ModelDescriptor, RuntimeDescriptor, RuntimeHealth,
};
pub use discovery::{DiscoveryReport, RuntimeInventory, discover};
pub use execution::{ExecutionRecord, ExecutionStatus, RunOptions, RunReport};
pub use ids::{AgentId, IdError, ModelAlias, ModelId, RuntimeId};
pub use registry::{
    AgentEntry, AgentRegistry, IssueSeverity, ModelEntry, ProviderAccess, RegistryIssue,
    RuntimeEntry,
};
pub use routing::{
    AgentPerformance, CandidateEvaluation, RouteDecision, RouteReason, RouteReasonCode,
    RouteRequest, resolve,
};
pub use runtime::{
    AgentRuntime, ExecutionOutcome, ExecutionPlan, ExecutionRequest, RunningExecution,
    RuntimeError, SessionRequest, Usage, WorkspaceIsolation,
};
