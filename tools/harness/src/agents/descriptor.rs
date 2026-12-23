//! Provider-neutral descriptions of runtimes, agents, and models.
//!
//! Descriptors are inventory. They state what exists and what an adapter
//! declares; they never grant permission to execute anything.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::contracts::{Capability, CapabilityManifest};

pub use crate::model::DataClassification;

use super::ids::{AgentId, ModelId, RuntimeId};

/// Which inventories an adapter can enumerate natively.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct DiscoverySupport {
    pub runtimes: bool,
    pub agents: bool,
    pub models: bool,
}

/// Why a runtime cannot be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthReason {
    Disabled,
    ExecutableMissing,
    ProbeFailed,
}

impl HealthReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "runtime is disabled by configuration",
            Self::ExecutableMissing => "runtime executable was not found",
            Self::ProbeFailed => "runtime version probe failed",
        }
    }
}

/// Observed runtime health. Uncertainty is reported, never assumed healthy.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RuntimeHealth {
    Available { version: Option<String> },
    Unavailable { reason: HealthReason },
}

impl RuntimeHealth {
    pub const fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }

    /// The typed reason a runtime is unavailable, if it is.
    pub const fn unavailable_reason(&self) -> Option<HealthReason> {
        match self {
            Self::Available { .. } => None,
            Self::Unavailable { reason } => Some(*reason),
        }
    }
}

/// Static description of one runtime adapter instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RuntimeDescriptor {
    pub id: RuntimeId,
    pub kind: String,
    pub capabilities: CapabilityManifest,
    pub discovery: DiscoverySupport,
}

/// Where an inventory entry came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InventorySource {
    /// Observed by probing installed tooling. Never authorizes execution.
    Discovered,
    /// Declared by trusted project configuration.
    Configured,
}

/// One model observed or configured for a runtime.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ModelDescriptor {
    pub runtime: RuntimeId,
    pub model: ModelId,
    pub source: InventorySource,
}

/// One agent observed or configured for a runtime.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AgentDescriptor {
    pub id: AgentId,
    pub runtime: Option<RuntimeId>,
    pub model: Option<String>,
    pub source: InventorySource,
    pub enabled: bool,
    pub capabilities: BTreeSet<Capability>,
}
