use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::SCHEMA;
use super::schema_default;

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
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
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

/// Root harness configuration.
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
