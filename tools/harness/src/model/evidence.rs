use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::schema_default;
use super::{EvidenceLevel, GateTier};

// ---------------------------------------------------------------------------
// Quality gates
// ---------------------------------------------------------------------------

/// One executable quality gate.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Gate {
    pub id: String,
    #[serde(default)]
    pub tier: GateTier,
    #[serde(default)]
    pub description: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub scope: VerificationScope,
    #[serde(default)]
    pub level: EvidenceLevel,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Fail when the output reports skipped or ignored tests.
    #[serde(default)]
    pub forbid_skips: bool,
    #[serde(default)]
    pub required: bool,
}

/// All configured gates.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GatesFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub gates: Vec<Gate>,
}

impl GatesFile {
    pub fn by_id(&self, id: &str) -> Option<&Gate> {
        self.gates.iter().find(|gate| gate.id == id)
    }

    pub fn by_tier(&self, tier: GateTier) -> impl Iterator<Item = &Gate> {
        self.gates.iter().filter(move |gate| gate.tier == tier)
    }
}

// ---------------------------------------------------------------------------
// Evidence
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceStatus {
    #[default]
    Pass,
    Fail,
    Blocked,
}

/// Scope of a quality gate and the claim its result can support.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerificationScope {
    #[default]
    Component,
    Workspace,
    Integration,
    Release,
}

/// Verification state independent from implementation lifecycle.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationStatus {
    #[default]
    Unverified,
    ComponentVerified,
    WorkspaceVerified,
    IntegrationBlocked,
    Failed,
    ReleaseVerified,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "UNVERIFIED",
            Self::ComponentVerified => "COMPONENT_VERIFIED",
            Self::WorkspaceVerified => "WORKSPACE_VERIFIED",
            Self::IntegrationBlocked => "INTEGRATION_BLOCKED",
            Self::Failed => "FAILED",
            Self::ReleaseVerified => "RELEASE_VERIFIED",
        }
    }
}

/// Source fingerprint captured when evidence was produced.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Fingerprint {
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub digest: String,
}

/// Machine-generated evidence summary.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct EvidenceSummary {
    #[serde(default)]
    pub tests_run: Option<u64>,
    #[serde(default)]
    pub tests_passed: Option<u64>,
    #[serde(default)]
    pub skipped: Option<u64>,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One immutable verification record.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EvidenceRecord {
    #[serde(default = "schema_default")]
    pub schema: u32,
    pub id: String,
    pub requirement: String,
    pub task: String,
    pub gate: String,
    #[serde(default)]
    pub scope: VerificationScope,
    #[serde(default)]
    pub level: EvidenceLevel,
    pub command: Vec<String>,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub status: EvidenceStatus,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub tool_versions: BTreeMap<String, String>,
    #[serde(default)]
    pub fingerprint: Fingerprint,
    #[serde(default)]
    pub summary: EvidenceSummary,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub output_tail: String,
}
