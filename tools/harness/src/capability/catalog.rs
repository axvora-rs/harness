//! Loaded capability catalog and its version-aware queries.

use std::fs;
use std::path::Path;

use serde::Serialize;

use super::{CAPABILITIES_FILE, CapabilitiesFile, Capability, Version};
use crate::error::{HarnessError, Result};
use crate::graph::IssueSeverity;

/// One catalog finding.
#[derive(Clone, Debug, Serialize)]
pub struct CapabilityIssue {
    pub severity: IssueSeverity,
    pub capability: Option<String>,
    pub message: String,
}

impl CapabilityIssue {
    pub(crate) fn error(capability: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Error,
            capability: capability.map(str::to_owned),
            message: message.into(),
        }
    }

    pub(crate) fn warning(capability: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            capability: capability.map(str::to_owned),
            message: message.into(),
        }
    }
}

/// Loaded capability catalog with version-aware queries.
#[derive(Clone, Debug, Default)]
pub struct CapabilityCatalog {
    capabilities: Vec<Capability>,
}

impl CapabilityCatalog {
    /// Build a catalog from a parsed document.
    pub fn new(file: CapabilitiesFile) -> Self {
        Self {
            capabilities: file.capabilities,
        }
    }

    /// Load `.harness/capabilities.toml`, returning `None` when absent.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join(".harness").join(CAPABILITIES_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).map_err(|error| {
            HarnessError::Config(format!("cannot read {}: {error}", path.display()))
        })?;
        let file: CapabilitiesFile = toml::from_str(&text).map_err(|error| {
            HarnessError::Config(format!("cannot parse {}: {error}", path.display()))
        })?;
        Ok(Some(Self::new(file)))
    }

    pub fn is_empty(&self) -> bool {
        self.capabilities.is_empty()
    }

    pub fn all(&self) -> &[Capability] {
        &self.capabilities
    }

    /// Look up one capability by id.
    pub fn get(&self, id: &str) -> Option<&Capability> {
        self.capabilities
            .iter()
            .find(|capability| capability.id == id)
    }

    /// Structural validation: duplicates, missing identity, bad version bounds.
    pub fn validate(&self) -> Vec<CapabilityIssue> {
        let mut issues = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for capability in &self.capabilities {
            let id = capability.id.trim();
            if id.is_empty() {
                issues.push(CapabilityIssue::error(None, "capability has an empty id"));
            } else if !seen.insert(id.to_owned()) {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("duplicate capability id {id}"),
                ));
            }
            if capability.title.trim().is_empty() {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    "capability has an empty title",
                ));
            }
            let since = Version::parse(&capability.since);
            if since.is_none() {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("invalid since version {:?}", capability.since),
                ));
            }
            if let Some(until) = capability.until.as_deref() {
                match (since, Version::parse(until)) {
                    (Some(since), Some(until)) if until <= since => {
                        issues.push(CapabilityIssue::error(
                            Some(id),
                            format!("until {until} must be greater than since {since}"),
                        ));
                    }
                    (_, None) => issues.push(CapabilityIssue::error(
                        Some(id),
                        format!("invalid until version {until:?}"),
                    )),
                    _ => {}
                }
            }
            if capability.tags.is_empty() {
                issues.push(CapabilityIssue::warning(
                    Some(id),
                    "capability declares no tags; requirement routing cannot select it",
                ));
            }
            if capability.crates.is_empty() {
                issues.push(CapabilityIssue::warning(
                    Some(id),
                    "capability declares no implementing crates",
                ));
            }
        }
        issues
    }

    /// Resolve capabilities available at `version`, optionally filtered by tags.
    ///
    /// With no tags every available capability is returned. Otherwise a
    /// capability must match at least one tag (by tag or by id).
    pub fn resolve(&self, version: Version, tags: &[String]) -> Vec<&Capability> {
        let mut resolved: Vec<&Capability> = self
            .capabilities
            .iter()
            .filter(|capability| capability.available_at(version))
            .filter(|capability| {
                tags.is_empty() || tags.iter().any(|tag| capability.matches_tag(tag))
            })
            .collect();
        resolved.sort_by(|left, right| left.id.cmp(&right.id));
        resolved
    }

    /// Tags requested by `require` that selected no capability at `version`.
    pub fn unresolved_tags(&self, version: Version, require: &[String]) -> Vec<String> {
        require
            .iter()
            .filter(|tag| self.resolve(version, std::slice::from_ref(tag)).is_empty())
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{CapabilitiesFile, CapabilityCatalog, IssueSeverity, Version};

    fn catalog(toml_text: &str) -> CapabilityCatalog {
        let file: CapabilitiesFile = toml::from_str(toml_text).expect("valid catalog");
        CapabilityCatalog::new(file)
    }

    #[test]
    fn resolves_by_version_window_and_tag() {
        let catalog = catalog(
            r#"
            [[capabilities]]
            id = "tenancy"
            title = "Multi-tenancy"
            since = "0.1.0"
            tags = ["tenancy", "security"]

            [[capabilities]]
            id = "legacy-auth"
            title = "Legacy auth"
            since = "0.1.0"
            until = "0.3.0"
            tags = ["auth"]

            [[capabilities]]
            id = "future-queue"
            title = "Queue"
            since = "0.5.0"
            tags = ["messaging"]
            "#,
        );
        let tag = |value: &str| vec![value.to_owned()];
        assert_eq!(
            catalog
                .resolve(Version::parse("0.2.0").expect("version"), &tag("tenancy"))
                .len(),
            1
        );
        assert_eq!(
            catalog
                .resolve(Version::parse("0.3.0").expect("version"), &tag("auth"))
                .len(),
            0
        );
        assert_eq!(
            catalog
                .resolve(Version::parse("0.4.0").expect("version"), &tag("messaging"))
                .len(),
            0
        );
    }

    #[test]
    fn planned_capabilities_are_never_resolved() {
        let catalog = catalog(
            r#"
            [[capabilities]]
            id = "sandbox"
            title = "Sandbox"
            status = "planned"
            since = "0.1.0"
            tags = ["security"]
            "#,
        );
        assert!(
            catalog
                .resolve(Version::parse("9.9.9").expect("version"), &[])
                .is_empty()
        );
    }

    #[test]
    fn validation_reports_duplicates_and_inverted_windows() {
        let catalog = catalog(
            r#"
            [[capabilities]]
            id = "dup"
            title = "One"
            since = "0.2.0"
            until = "0.1.0"
            tags = ["a"]
            crates = ["axvora-core"]

            [[capabilities]]
            id = "dup"
            title = "Two"
            since = "0.1.0"
            tags = ["b"]
            crates = ["axvora-core"]
            "#,
        );
        let issues = catalog.validate();
        assert!(
            issues
                .iter()
                .any(|issue| issue.severity == IssueSeverity::Error
                    && issue.message.contains("duplicate"))
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.severity == IssueSeverity::Error
                    && issue.message.contains("greater than since"))
        );
    }
}
