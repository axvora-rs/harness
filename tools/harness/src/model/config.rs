use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::SCHEMA;
use super::agents::{
    DataClassification, ModelDefinition, RoutingConfig, RuntimeSettings, WorkflowDefinition,
};
use super::collaboration::CollaborationConfig;
use super::default_true;
use super::learning::LearningConfig;
use super::schema_default;
use crate::contracts::Capability;

// ---------------------------------------------------------------------------
// Harness configuration
// ---------------------------------------------------------------------------

/// Execution limits and concurrency settings.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ExecutionConfig {
    #[serde(default = "default_timeout_secs")]
    pub default_timeout_secs: u64,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_lease_secs")]
    pub lease_secs: u64,
    #[serde(default = "default_session_budget")]
    pub max_tasks_per_session: u32,
    #[serde(default = "default_lock_timeout_ms")]
    pub lock_timeout_ms: u64,
    #[serde(default = "default_stale_lock_secs")]
    pub stale_lock_secs: u64,
    #[serde(default = "default_worktree_root")]
    pub worktree_root: String,
}

/// Execution settings including additive concurrency controls (0.2.1+).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ExecutionConfigFile {
    #[serde(flatten)]
    pub core: ExecutionConfig,
    /// Concurrent agent executions allowed before new runs are refused.
    #[serde(default = "default_max_concurrent_agents")]
    pub max_concurrent_agents: u32,
}

impl Default for ExecutionConfigFile {
    fn default() -> Self {
        Self {
            core: ExecutionConfig::default(),
            max_concurrent_agents: default_max_concurrent_agents(),
        }
    }
}

fn default_max_attempts() -> u32 {
    3
}

fn default_timeout_secs() -> u64 {
    1800
}
fn default_lease_secs() -> u64 {
    3600
}
fn default_session_budget() -> u32 {
    20
}
fn default_lock_timeout_ms() -> u64 {
    10_000
}
fn default_stale_lock_secs() -> u64 {
    300
}
fn default_worktree_root() -> String {
    "../.axvora-worktrees".to_owned()
}
fn default_max_concurrent_agents() -> u32 {
    1
}

// ---------------------------------------------------------------------------
// Goal configuration
// ---------------------------------------------------------------------------

/// Which system is allowed to drive goal continuation.
///
/// Exactly one continuation authority may exist per session. `External`
/// means a native runtime goal loop owns continuation and the harness must
/// only observe, never start a competing loop.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContinuationAuthority {
    #[default]
    Harness,
    External,
}

impl ContinuationAuthority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::External => "external",
        }
    }
}

/// Limits and policy for persistent goals.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GoalConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_goal_lease_secs")]
    pub lease_secs: u64,
    #[serde(default = "default_reservation_ttl_secs")]
    pub reservation_ttl_secs: u64,
    /// Consecutive no-progress continuation rounds before the circuit opens.
    #[serde(default = "default_max_stagnant_rounds")]
    pub max_stagnant_rounds: u32,
    /// Consecutive failed rounds before the circuit opens.
    #[serde(default = "default_max_consecutive_failures")]
    pub max_consecutive_failures: u32,
    #[serde(default = "default_max_checkpoints")]
    pub max_checkpoints: usize,
    #[serde(default = "default_max_usage_entries")]
    pub max_usage_entries: usize,
    #[serde(default)]
    pub continuation_authority: ContinuationAuthority,
    /// MCP inventory document (`{"servers": [...]}`) used for task capability
    /// routing. When unset, `.harness/mcp-inventory.json` is used if present.
    #[serde(default)]
    pub mcp_inventory: Option<String>,
    /// Authorized MCP resource patterns (`kind:name` or `kind:*`). Empty means
    /// deny all MCP activation; the routing layer is deny-by-default.
    #[serde(default)]
    pub mcp_allow: Vec<String>,
    /// Upper bound on MCP tools selected for one task.
    #[serde(default = "default_max_mcp_tools")]
    pub max_mcp_tools: usize,
}

fn default_max_mcp_tools() -> usize {
    8
}

fn default_goal_lease_secs() -> u64 {
    3600
}
fn default_reservation_ttl_secs() -> u64 {
    900
}
fn default_max_stagnant_rounds() -> u32 {
    3
}
fn default_max_consecutive_failures() -> u32 {
    3
}
fn default_max_checkpoints() -> usize {
    20
}
fn default_max_usage_entries() -> usize {
    500
}

impl Default for GoalConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            lease_secs: default_goal_lease_secs(),
            reservation_ttl_secs: default_reservation_ttl_secs(),
            max_stagnant_rounds: default_max_stagnant_rounds(),
            max_consecutive_failures: default_max_consecutive_failures(),
            max_checkpoints: default_max_checkpoints(),
            max_usage_entries: default_max_usage_entries(),
            continuation_authority: ContinuationAuthority::default(),
            mcp_inventory: None,
            mcp_allow: Vec::new(),
            max_mcp_tools: default_max_mcp_tools(),
        }
    }
}

impl GoalConfig {
    pub fn validate(&self) -> crate::error::Result<()> {
        if self.lease_secs == 0
            || self.reservation_ttl_secs == 0
            || self.max_stagnant_rounds == 0
            || self.max_consecutive_failures == 0
            || self.max_checkpoints == 0
            || self.max_usage_entries == 0
        {
            return Err(crate::error::HarnessError::Config(
                "goal limits must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            default_timeout_secs: default_timeout_secs(),
            max_attempts: default_max_attempts(),
            lease_secs: default_lease_secs(),
            max_tasks_per_session: default_session_budget(),
            lock_timeout_ms: default_lock_timeout_ms(),
            stale_lock_secs: default_stale_lock_secs(),
            worktree_root: default_worktree_root(),
        }
    }
}

/// Evidence retention settings.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EvidenceConfig {
    #[serde(default = "default_retention_days")]
    pub retention_days: u64,
    #[serde(default = "default_output_tail_lines")]
    pub output_tail_lines: usize,
}

fn default_retention_days() -> u64 {
    90
}
fn default_output_tail_lines() -> usize {
    80
}

impl Default for EvidenceConfig {
    fn default() -> Self {
        Self {
            retention_days: default_retention_days(),
            output_tail_lines: default_output_tail_lines(),
        }
    }
}

/// Portable description of one agent integration.
///
/// The first three fields are the original descriptive adapter. The remaining
/// fields opt the agent into runtime routing; an agent without `runtime` and
/// `model` is descriptive only and is never selected for execution.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AgentAdapter {
    #[serde(default)]
    pub entrypoint: String,
    #[serde(default)]
    pub resume: String,
    #[serde(default)]
    pub delegation: String,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Default for AgentAdapter {
    fn default() -> Self {
        Self {
            entrypoint: String::new(),
            resume: String::new(),
            delegation: String::new(),
            notes: Vec::new(),
        }
    }
}

/// Agent adapter with additive routing fields (0.2.1+).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AgentAdapterFile {
    #[serde(flatten)]
    pub core: AgentAdapter,
    /// Runtime id from `[runtimes]`.
    #[serde(default)]
    pub runtime: Option<String>,
    /// Model alias from `[models]` (never a raw model id).
    #[serde(default)]
    pub model: Option<String>,
    /// Runtime-native agent profile passed to the adapter; defaults to the id.
    #[serde(default)]
    pub profile: Option<String>,
    /// Capabilities this agent requires from its runtime.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// Higher values win deterministic ties.
    #[serde(default)]
    pub priority: i32,
    /// Most sensitive data this agent may receive.
    #[serde(default)]
    pub max_data_classification: Option<DataClassification>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl Default for AgentAdapterFile {
    fn default() -> Self {
        Self {
            core: AgentAdapter::default(),
            runtime: None,
            model: None,
            profile: None,
            capabilities: Vec::new(),
            priority: 0,
            max_data_classification: None,
            enabled: true,
            tags: Vec::new(),
        }
    }
}

impl AgentAdapterFile {
    pub fn to_public(&self) -> AgentAdapter {
        self.core.clone()
    }
}

/// Root harness configuration (0.2.0 public shape).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HarnessConfig {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default = "default_project")]
    pub project: String,
    #[serde(default)]
    pub execution: ExecutionConfig,
    #[serde(default)]
    pub evidence: EvidenceConfig,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentAdapter>,
}

fn default_project() -> String {
    "AXVORA".to_owned()
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            project: default_project(),
            execution: ExecutionConfig::default(),
            evidence: EvidenceConfig::default(),
            agents: BTreeMap::new(),
        }
    }
}

/// Full on-disk harness configuration including additive 0.2.1 sections.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HarnessConfigFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default = "default_project")]
    pub project: String,
    #[serde(default)]
    pub execution: ExecutionConfigFile,
    #[serde(default)]
    pub evidence: EvidenceConfig,
    #[serde(default)]
    pub learning: LearningConfig,
    #[serde(default)]
    pub collaboration: CollaborationConfig,
    #[serde(default)]
    pub goals: GoalConfig,
    /// Permissions for tools exposed by the local MCP server.
    #[serde(default)]
    pub mcp_tools: McpToolPolicy,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentAdapterFile>,
    /// Agent runtime adapters keyed by runtime id.
    #[serde(default)]
    pub runtimes: BTreeMap<String, RuntimeSettings>,
    /// Model aliases keyed by alias.
    #[serde(default)]
    pub models: BTreeMap<String, ModelDefinition>,
    #[serde(default)]
    pub routing: RoutingConfig,
    /// Named workflows keyed by workflow id.
    #[serde(default)]
    pub workflows: BTreeMap<String, WorkflowDefinition>,
}

impl HarnessConfigFile {
    pub fn to_public(&self) -> HarnessConfig {
        HarnessConfig {
            schema: self.schema,
            project: self.project.clone(),
            execution: self.execution.core.clone(),
            evidence: self.evidence.clone(),
            agents: self
                .agents
                .iter()
                .map(|(id, adapter)| (id.clone(), adapter.to_public()))
                .collect(),
        }
    }
}

impl Default for HarnessConfigFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            project: default_project(),
            execution: ExecutionConfigFile::default(),
            evidence: EvidenceConfig::default(),
            learning: LearningConfig::default(),
            collaboration: CollaborationConfig::default(),
            goals: GoalConfig::default(),
            mcp_tools: McpToolPolicy::default(),
            agents: BTreeMap::new(),
            runtimes: BTreeMap::new(),
            models: BTreeMap::new(),
            routing: RoutingConfig::default(),
            workflows: BTreeMap::new(),
        }
    }
}

/// Exact tool names; denials take precedence over explicit and default grants.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct McpToolPolicy {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}
