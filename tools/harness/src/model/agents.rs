//! Serialized configuration for agent runtimes, models, routing, and workflows.
//!
//! These types are inventory and policy *data*. They never authorize execution
//! by themselves: the agents runtime validates them and applies capability,
//! provider, and data-classification checks before anything is launched.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::contracts::Capability;

use super::default_true;

/// Sensitivity of the data a task may send to a runtime.
///
/// Ordered from least to most sensitive. External providers are only eligible
/// while the classification is at or below the configured external maximum.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClassification {
    Public,
    #[default]
    Internal,
    Confidential,
    Restricted,
}

impl DataClassification {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Restricted => "restricted",
        }
    }

    /// Whether data of this classification may reach an external provider
    /// whose policy ceiling is `maximum`.
    pub const fn within_external_limit(self, maximum: Self) -> bool {
        (self as u8) <= (maximum as u8)
    }

    /// Hard ceiling for external providers: confidential and restricted data
    /// never leave the machine, whatever a routing rule configures.
    pub const fn external_eligible(self) -> bool {
        (self as u8) <= (Self::Internal as u8)
    }
}

/// One configured agent runtime (an adapter plus its local policy).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RuntimeSettings {
    /// Adapter kind. Open identifiers: only kinds implemented in source can run.
    pub kind: String,
    #[serde(default = "default_opencode_binary")]
    pub binary: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Loopback endpoint used by local providers.
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    /// Provider ids treated as local. Empty means no local provider is trusted.
    #[serde(default)]
    pub local_providers: Vec<String>,
    /// Provider ids explicitly authorized for external execution. Empty denies.
    #[serde(default)]
    pub external_providers: Vec<String>,
    #[serde(default = "default_runtime_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
    #[serde(default = "default_true")]
    pub discover_models: bool,
    #[serde(default = "default_true")]
    pub discover_agents: bool,
}

fn default_opencode_binary() -> String {
    "opencode".to_owned()
}

fn default_endpoint() -> String {
    "http://127.0.0.1:11434".to_owned()
}

fn default_runtime_timeout_secs() -> u64 {
    1800
}

fn default_max_output_bytes() -> usize {
    4 * 1024 * 1024
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            kind: "opencode".to_owned(),
            binary: default_opencode_binary(),
            enabled: true,
            endpoint: default_endpoint(),
            local_providers: Vec::new(),
            external_providers: Vec::new(),
            timeout_secs: default_runtime_timeout_secs(),
            max_output_bytes: default_max_output_bytes(),
            discover_models: true,
            discover_agents: true,
        }
    }
}

/// One model alias. `model` is the exact runtime identifier (`provider/model`).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ModelDefinition {
    pub model: String,
    #[serde(default)]
    pub context_tokens: Option<u64>,
    #[serde(default)]
    pub max_output_tokens: Option<u64>,
    #[serde(default)]
    pub priority: i32,
    /// Capabilities this model needs from its runtime in addition to the
    /// agent's own requirements.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

/// One routing rule, selected by task kind or by an advisory classification.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RoutingRule {
    #[serde(default)]
    pub require: Vec<Capability>,
    /// Agent ids that receive a preference bonus (never an authorization bypass).
    #[serde(default)]
    pub prefer: Vec<String>,
    /// Agent ids rejected for this rule.
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub min_context_tokens: Option<u64>,
    #[serde(default)]
    pub required_output_tokens: Option<u64>,
    /// Minimum observed success rate (0.0-1.0) from execution records.
    /// Without samples the candidate is rejected, not assumed good.
    #[serde(default)]
    pub min_success_rate: Option<f64>,
    /// Maximum observed average duration in milliseconds.
    #[serde(default)]
    pub max_average_duration_ms: Option<u64>,
    /// Additional minimum classification for this rule. The effective
    /// classification is the stricter of the request and this value.
    #[serde(default)]
    pub data_classification: Option<DataClassification>,
}

/// Deterministic routing policy.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RoutingConfig {
    #[serde(default)]
    pub default_agent: Option<String>,
    /// Highest classification allowed to reach an external provider.
    #[serde(default = "default_external_maximum")]
    pub max_external_classification: DataClassification,
    /// Classification assumed when a caller does not declare one.
    #[serde(default = "default_assumed_classification")]
    pub default_data_classification: DataClassification,
    /// Whether a lower-scored eligible agent may replace a rejected preferred one.
    #[serde(default)]
    pub allow_fallback: bool,
    #[serde(default)]
    pub rules: BTreeMap<String, RoutingRule>,
}

fn default_external_maximum() -> DataClassification {
    DataClassification::Public
}

fn default_assumed_classification() -> DataClassification {
    DataClassification::Restricted
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            default_agent: None,
            max_external_classification: default_external_maximum(),
            default_data_classification: default_assumed_classification(),
            allow_fallback: false,
            rules: BTreeMap::new(),
        }
    }
}

/// One stage of a configurable workflow.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkflowStage {
    pub name: String,
    /// Agent id; omitted means the stage is resolved from its capabilities.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub required_capabilities: Vec<Capability>,
}

/// A named workflow over existing task lifecycle contracts.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WorkflowDefinition {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub stages: Vec<WorkflowStage>,
}
