//! Version-aware AXVORA capability discovery.
//!
//! A project owns `.harness/capabilities.toml`: a catalog of the AXVORA
//! capabilities it can use, the versions they appeared in, and the crates,
//! documents, contracts and gates that implement them. Agents resolve the
//! catalog against an AXVORA version and requirement tags so they use
//! capabilities that actually exist instead of guessing APIs.

mod cargo;
mod catalog;
mod claims;
mod consumer;
mod evidence;
mod verify;
mod version;

pub use cargo::CargoWorkspace;
pub use catalog::{CapabilityCatalog, CapabilityIssue};
pub use evidence::{CapabilityCrateEvidence, CapabilityEvidence};
pub use verify::{CapabilityVerifyReport, verify};
pub use version::Version;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::SCHEMA;

/// Harness document holding the capability catalog.
pub const CAPABILITIES_FILE: &str = "capabilities.toml";

fn default_schema() -> u32 {
    SCHEMA
}

/// Lifecycle of one capability.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    /// Supported and safe to depend on.
    #[default]
    Stable,
    /// Usable, but the interface may still change.
    Preview,
    /// Opt-in and known to be incomplete.
    Experimental,
    /// Still available, but new work should migrate away.
    Deprecated,
    /// Announced but not yet available.
    Planned,
}

impl CapabilityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Preview => "preview",
            Self::Experimental => "experimental",
            Self::Deprecated => "deprecated",
            Self::Planned => "planned",
        }
    }
}

/// One AXVORA capability available to applications.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Capability {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub status: CapabilityStatus,
    /// First AXVORA version that provides the capability.
    #[serde(default = "default_version")]
    pub since: String,
    /// First AXVORA version that removed it, if any.
    #[serde(default)]
    pub until: Option<String>,
    #[serde(default)]
    pub crates: Vec<String>,
    /// Capability records that must be selected and available first.
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub docs: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub contracts: Vec<String>,
    /// Public API symbols that must appear in the implementing crate source.
    #[serde(default)]
    pub symbols: Vec<String>,
    /// Required Cargo features per crate.
    #[serde(default)]
    pub features: BTreeMap<String, Vec<String>>,
    /// Public Rust imports compiled in an isolated consumer crate, keyed by
    /// Cargo package name. Paths are relative to the crate root.
    #[serde(default)]
    pub public_imports: BTreeMap<String, Vec<String>>,
    /// Local example paths that must exist.
    #[serde(default)]
    pub examples: Vec<String>,
    /// Required application configuration keys (names only, no values).
    #[serde(default)]
    pub config: Vec<String>,
    #[serde(default)]
    pub gates: Vec<String>,
    #[serde(default)]
    pub requirements: Vec<String>,
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

impl Capability {
    /// Whether the capability is usable at `version`.
    pub fn available_at(&self, version: Version) -> bool {
        if self.status == CapabilityStatus::Planned {
            return false;
        }
        let Some(since) = Version::parse(&self.since) else {
            return false;
        };
        if version < since {
            return false;
        }
        match self.until.as_deref().map(Version::parse) {
            Some(Some(until)) => version < until,
            Some(None) => false,
            None => true,
        }
    }

    /// Whether a requirement tag selects this capability.
    pub fn matches_tag(&self, tag: &str) -> bool {
        let tag = tag.trim();
        self.tags
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(tag))
            || self.id.eq_ignore_ascii_case(tag)
    }
}

/// Serialized catalog document.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CapabilitiesFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

impl Default for CapabilitiesFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            capabilities: Vec::new(),
        }
    }
}
