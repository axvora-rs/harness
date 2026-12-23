use serde::{Deserialize, Serialize};

use super::schema_default;

/// Requirement and task priority. `P0` is the most important.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Priority {
    P0,
    #[default]
    P1,
    P2,
    P3,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P0 => "P0",
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::P3 => "P3",
        }
    }
}

/// Strength of verification evidence. Stronger levels subsume weaker ones.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    /// The implementation compiles.
    #[default]
    Compile,
    /// Unit tests pass.
    Unit,
    /// Integration tests pass against in-process or file-backed providers.
    Integration,
    /// Tests pass against a real external provider (database, broker, SMTP).
    RealProvider,
    /// Deployment, security review, and operational evidence exist.
    Production,
}

impl EvidenceLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compile => "compile",
            Self::Unit => "unit",
            Self::Integration => "integration",
            Self::RealProvider => "real_provider",
            Self::Production => "production",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "compile" => Some(Self::Compile),
            "unit" => Some(Self::Unit),
            "integration" => Some(Self::Integration),
            "real_provider" | "real-provider" => Some(Self::RealProvider),
            "production" => Some(Self::Production),
            _ => None,
        }
    }
}

/// Quality gate tier.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum GateTier {
    #[default]
    Fast,
    Standard,
    Security,
    Deep,
    Release,
}

impl GateTier {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fast" => Some(Self::Fast),
            "standard" => Some(Self::Standard),
            "security" => Some(Self::Security),
            "deep" => Some(Self::Deep),
            "release" => Some(Self::Release),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Requirements
// ---------------------------------------------------------------------------

/// Lifecycle of an approved requirement inside the registry.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum RequirementStatus {
    #[default]
    Active,
    Deferred,
    Retired,
}

/// One approved AXVORA requirement.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Requirement {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    #[serde(default)]
    pub implementation: Vec<String>,
    /// Additional source files that influence this implementation, such as
    /// shared contracts or provider adapters outside its owning crate.
    #[serde(default)]
    pub source_dependencies: Vec<String>,
    #[serde(default)]
    pub docs: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub gates: Vec<String>,
    #[serde(default)]
    pub required_level: EvidenceLevel,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub status: RequirementStatus,
    /// Imported claim from `docs/implementation-status.md`. Context only; it is
    /// never treated as verification evidence.
    #[serde(default)]
    pub baseline: Option<String>,
}

/// The complete requirements registry.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RequirementsFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub requirements: Vec<Requirement>,
}

impl Requirement {
    const CAP_PREFIX: &'static str = "capability:";

    /// Capability ids encoded in tags for SemVer-stable storage.
    pub fn capabilities(&self) -> Vec<String> {
        self.tags
            .iter()
            .filter_map(|tag| tag.strip_prefix(Self::CAP_PREFIX).map(str::to_owned))
            .collect()
    }

    /// Replace encoded capability tags while preserving other tags.
    pub fn set_capabilities(&mut self, capabilities: Vec<String>) {
        self.tags
            .retain(|tag| !tag.starts_with(Self::CAP_PREFIX));
        self.tags.extend(
            capabilities
                .into_iter()
                .map(|cap| format!("{}{cap}", Self::CAP_PREFIX)),
        );
    }
}

impl RequirementsFile {
    pub fn by_id(&self, id: &str) -> Option<&Requirement> {
        self.requirements
            .iter()
            .find(|requirement| requirement.id == id)
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.requirements
            .iter()
            .position(|requirement| requirement.id == id)
    }
}
