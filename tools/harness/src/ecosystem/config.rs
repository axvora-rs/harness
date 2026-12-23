use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

use super::MAX_CLAIM_TTL_SECS;

fn default_schema() -> u32 {
    1
}
fn default_heartbeat() -> u64 {
    60
}
fn default_stale() -> i64 {
    300
}
fn default_offline() -> i64 {
    900
}
fn default_claim_ttl() -> u64 {
    1_800
}
fn default_max_records() -> usize {
    1_000
}
fn default_retention_days() -> u64 {
    14
}
fn default_inbox_limit() -> usize {
    10
}
fn default_max_claims() -> usize {
    500
}
fn default_max_board() -> usize {
    500
}

/// Coordination policy for one ecosystem.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EcoConfig {
    #[serde(default = "default_heartbeat")]
    pub heartbeat_secs: u64,
    #[serde(default = "default_stale")]
    pub stale_after_secs: i64,
    #[serde(default = "default_offline")]
    pub offline_after_secs: i64,
    #[serde(default = "default_claim_ttl")]
    pub claim_ttl_secs: u64,
    #[serde(default = "default_max_records")]
    pub max_records: usize,
    #[serde(default = "default_retention_days")]
    pub retention_days: u64,
    #[serde(default = "default_inbox_limit")]
    pub inbox_limit: usize,
    #[serde(default = "default_max_claims")]
    pub max_claims: usize,
    #[serde(default = "default_max_board")]
    pub max_board: usize,
    /// Optional repository allowlist; empty means every direct child repo.
    #[serde(default)]
    pub repos: Vec<String>,
}

impl Default for EcoConfig {
    fn default() -> Self {
        Self {
            heartbeat_secs: default_heartbeat(),
            stale_after_secs: default_stale(),
            offline_after_secs: default_offline(),
            claim_ttl_secs: default_claim_ttl(),
            max_records: default_max_records(),
            retention_days: default_retention_days(),
            inbox_limit: default_inbox_limit(),
            max_claims: default_max_claims(),
            max_board: default_max_board(),
            repos: Vec::new(),
        }
    }
}

impl EcoConfig {
    /// Reject configurations that could invert liveness semantics.
    pub fn validate(&self) -> Result<()> {
        if self.heartbeat_secs == 0 {
            return Err(HarnessError::Config(
                "ecosystem heartbeat_secs must be greater than zero".to_owned(),
            ));
        }
        if self.stale_after_secs < 0 || self.offline_after_secs < self.stale_after_secs {
            return Err(HarnessError::Config(
                "ecosystem thresholds must satisfy 0 <= stale_after_secs <= offline_after_secs"
                    .to_owned(),
            ));
        }
        if self.claim_ttl_secs == 0 || self.claim_ttl_secs > MAX_CLAIM_TTL_SECS {
            return Err(HarnessError::Config(format!(
                "ecosystem claim_ttl_secs must be within 1..={MAX_CLAIM_TTL_SECS}"
            )));
        }
        if self.max_records == 0
            || self.inbox_limit == 0
            || self.max_claims == 0
            || self.max_board == 0
        {
            return Err(HarnessError::Config(
                "ecosystem limits must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Parsed `axvora-ecosystem.toml`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EcosystemMarker {
    #[serde(default = "default_schema")]
    pub schema: u32,
    /// Stable shared identity.
    pub id: String,
    #[serde(default)]
    pub coordination: EcoConfig,
}
