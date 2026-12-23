//! Stable federated resource identity, provenance, and discovery metadata.
//!
//! One [`ResourceId`] names exactly one resource of one kind across every
//! authoritative inventory: `skill:axvora-security`,
//! `mcp_tool:github/create_issue`, `agent:backend`. Identity is the join key
//! for discovery, authorization, caching, activation, and learning, so it is
//! validated once here instead of being re-derived by each consumer.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};

/// Longest accepted resource name, in bytes.
pub const MAX_RESOURCE_NAME_BYTES: usize = 200;
/// Longest accepted descriptor summary, in bytes.
pub const MAX_SUMMARY_BYTES: usize = 2_000;
/// Longest accepted descriptor title, in bytes.
pub const MAX_TITLE_BYTES: usize = 200;

/// The kinds of resources the routing layer federates.
///
/// Each kind maps to an existing authoritative inventory; this enum is a
/// vocabulary, never a second registry.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Agent,
    Model,
    Skill,
    McpServer,
    McpTool,
    McpResource,
    McpPrompt,
    Plugin,
    NativeTool,
    Recipe,
    Template,
    Document,
    Knowledge,
    Memory,
    Workflow,
    Instruction,
    DecisionStrategy,
    Capability,
}

impl ResourceKind {
    /// Every kind, in stable order.
    pub const ALL: [Self; 18] = [
        Self::Agent,
        Self::Model,
        Self::Skill,
        Self::McpServer,
        Self::McpTool,
        Self::McpResource,
        Self::McpPrompt,
        Self::Plugin,
        Self::NativeTool,
        Self::Recipe,
        Self::Template,
        Self::Document,
        Self::Knowledge,
        Self::Memory,
        Self::Workflow,
        Self::Instruction,
        Self::DecisionStrategy,
        Self::Capability,
    ];

    /// Canonical namespace used in [`ResourceId`] strings.
    #[must_use]
    pub const fn namespace(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Model => "model",
            Self::Skill => "skill",
            Self::McpServer => "mcp_server",
            Self::McpTool => "mcp_tool",
            Self::McpResource => "mcp_resource",
            Self::McpPrompt => "mcp_prompt",
            Self::Plugin => "plugin",
            Self::NativeTool => "native_tool",
            Self::Recipe => "recipe",
            Self::Template => "template",
            Self::Document => "document",
            Self::Knowledge => "knowledge",
            Self::Memory => "memory",
            Self::Workflow => "workflow",
            Self::Instruction => "instruction",
            Self::DecisionStrategy => "decision_strategy",
            Self::Capability => "capability",
        }
    }

    /// Resolve a namespace back to its kind.
    #[must_use]
    pub fn from_namespace(namespace: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.namespace() == namespace)
    }
}

impl fmt::Display for ResourceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.namespace())
    }
}

/// One validated, namespaced resource identity.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ResourceId(String);

impl ResourceId {
    /// Build `kind:name`, rejecting empty, oversized, or non-portable names.
    pub fn new(kind: ResourceKind, name: &str) -> Result<Self, super::RoutingError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(super::RoutingError::InvalidId(
                "resource name is empty".to_owned(),
            ));
        }
        if name.len() > MAX_RESOURCE_NAME_BYTES {
            return Err(super::RoutingError::InvalidId(format!(
                "resource name exceeds {MAX_RESOURCE_NAME_BYTES} bytes"
            )));
        }
        if !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/'))
        {
            return Err(super::RoutingError::InvalidId(format!(
                "resource name {name:?} contains unsupported characters"
            )));
        }
        Ok(Self(format!("{}:{name}", kind.namespace())))
    }

    /// The kind encoded in the namespace.
    #[must_use]
    pub fn kind(&self) -> Option<ResourceKind> {
        self.0
            .split_once(':')
            .and_then(|(namespace, _)| ResourceKind::from_namespace(namespace))
    }

    /// The resource name without its namespace.
    #[must_use]
    pub fn name(&self) -> &str {
        self.0
            .split_once(':')
            .map_or(self.0.as_str(), |(_, name)| name)
    }

    /// Canonical `kind:name` form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ResourceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for ResourceId {
    type Err = super::RoutingError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let (namespace, name) = raw.split_once(':').ok_or_else(|| {
            super::RoutingError::InvalidId(format!("{raw:?} has no kind namespace"))
        })?;
        let kind = ResourceKind::from_namespace(namespace).ok_or_else(|| {
            super::RoutingError::InvalidId(format!("unknown resource namespace {namespace:?}"))
        })?;
        Self::new(kind, name)
    }
}

impl<'de> Deserialize<'de> for ResourceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

/// Where a resource came from. Higher precedence wins an identity conflict.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Third-party or otherwise unreviewed location.
    #[default]
    External,
    /// Machine-wide user inventory.
    Global,
    /// Shared AXVORA ecosystem inventory.
    Ecosystem,
    /// The current project checkout.
    Project,
    /// The current agent session.
    Session,
}

impl Scope {
    /// Numeric precedence used to resolve duplicate identities.
    #[must_use]
    pub const fn precedence(self) -> u8 {
        match self {
            Self::External => 0,
            Self::Global => 1,
            Self::Ecosystem => 2,
            Self::Project => 3,
            Self::Session => 4,
        }
    }
}

/// Content origin and revision, kept for reproducibility and attribution.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    /// Inventory or repository that supplied the resource.
    pub source: String,
    #[serde(default)]
    pub scope: Scope,
    /// Content or schema revision (commit, digest, version).
    #[serde(default)]
    pub revision: String,
    /// Verified license identifier, when known.
    #[serde(default)]
    pub license: Option<String>,
    /// Upstream project and commit, when adapted from one.
    #[serde(default)]
    pub upstream: Option<String>,
}

/// Whether a resource may currently be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Unavailable,
    Planned,
}

impl Availability {
    /// Whether the resource is usable now.
    #[must_use]
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }
}

/// Level-0 discovery metadata for one resource.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResourceDescriptor {
    pub id: ResourceId,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    pub provenance: Provenance,
    pub availability: Availability,
    /// Content or schema revision used for revalidation.
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub capabilities: BTreeSet<String>,
    #[serde(default)]
    pub tags: BTreeSet<String>,
    /// Resource version, when the inventory publishes one.
    #[serde(default)]
    pub version: Option<String>,
    /// Resources that must be present whenever this one is activated.
    #[serde(default)]
    pub requires: BTreeSet<ResourceId>,
    /// Estimated activation cost in tokens.
    #[serde(default)]
    pub cost_tokens: usize,
}

impl ResourceDescriptor {
    /// Minimal descriptor for one identity.
    #[must_use]
    pub fn new(id: ResourceId, title: impl Into<String>, provenance: Provenance) -> Self {
        Self {
            id,
            title: title.into(),
            summary: String::new(),
            provenance,
            availability: Availability::Available,
            revision: String::new(),
            capabilities: BTreeSet::new(),
            tags: BTreeSet::new(),
            version: None,
            requires: BTreeSet::new(),
            cost_tokens: 0,
        }
    }

    /// Attach a bounded summary.
    #[must_use]
    pub fn with_summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    /// Attach a content revision.
    #[must_use]
    pub fn with_revision(mut self, revision: impl Into<String>) -> Self {
        self.revision = revision.into();
        self
    }

    /// Attach capability ids.
    #[must_use]
    pub fn with_capabilities<I, S>(mut self, capabilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capabilities = capabilities.into_iter().map(Into::into).collect();
        self
    }

    /// Attach a token cost.
    #[must_use]
    pub const fn with_cost(mut self, tokens: usize) -> Self {
        self.cost_tokens = tokens;
        self
    }

    /// Reject metadata that cannot safely enter a prompt or an index.
    pub fn validate(&self) -> Result<(), super::RoutingError> {
        if self.title.trim().is_empty() {
            return Err(super::RoutingError::InvalidRequest(format!(
                "{} has an empty title",
                self.id
            )));
        }
        if self.title.len() > MAX_TITLE_BYTES {
            return Err(super::RoutingError::InvalidRequest(format!(
                "{} title exceeds {MAX_TITLE_BYTES} bytes",
                self.id
            )));
        }
        if self.summary.len() > MAX_SUMMARY_BYTES {
            return Err(super::RoutingError::InvalidRequest(format!(
                "{} summary exceeds {MAX_SUMMARY_BYTES} bytes",
                self.id
            )));
        }
        if self.requires.len() > 64 {
            return Err(super::RoutingError::InvalidRequest(format!(
                "{} declares too many dependencies",
                self.id
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{ResourceId, ResourceKind, Scope};

    #[test]
    fn round_trips_canonical_identity() {
        let id = ResourceId::new(ResourceKind::McpTool, "github/create_issue").expect("valid");
        assert_eq!(id.as_str(), "mcp_tool:github/create_issue");
        assert_eq!(id.kind(), Some(ResourceKind::McpTool));
        assert_eq!(id.name(), "github/create_issue");
        assert_eq!(id, "mcp_tool:github/create_issue".parse().expect("parses"));
    }

    #[test]
    fn rejects_unportable_names() {
        for raw in ["", "skill:", "skill:has space", "skill:has:colon", "nope:x"] {
            assert!(raw.parse::<ResourceId>().is_err(), "{raw} must be rejected");
        }
        assert!(
            ResourceId::new(ResourceKind::Skill, &"x".repeat(201)).is_err(),
            "oversized names must be rejected"
        );
    }

    #[test]
    fn scope_precedence_is_project_first() {
        assert!(Scope::Project > Scope::Ecosystem);
        assert!(Scope::Ecosystem > Scope::Global);
        assert!(Scope::Global > Scope::External);
    }
}
