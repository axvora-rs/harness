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
            for dependency in &capability.dependencies {
                if dependency == &capability.id {
                    issues.push(CapabilityIssue::error(
                        Some(id),
                        "capability cannot depend on itself",
                    ));
                } else if self.get(dependency).is_none() {
                    issues.push(CapabilityIssue::error(
                        Some(id),
                        format!("references unknown capability dependency '{dependency}'"),
                    ));
                }
            }
            let mut config_keys = std::collections::BTreeSet::new();
            for key in &capability.config {
                let mut chars = key.chars();
                let valid = chars
                    .next()
                    .is_some_and(|first| first == '_' || first.is_ascii_uppercase())
                    && chars.all(|ch| ch == '_' || ch.is_ascii_uppercase() || ch.is_ascii_digit());
                if !valid {
                    issues.push(CapabilityIssue::error(
                        Some(id),
                        format!("configuration key '{key}' must use UPPER_SNAKE_CASE"),
                    ));
                }
                if !config_keys.insert(key) {
                    issues.push(CapabilityIssue::error(
                        Some(id),
                        format!("configuration key '{key}' is duplicated"),
                    ));
                }
            }
        }
        detect_dependency_cycles(&self.capabilities, &mut issues);
        issues
    }

    /// Resolve matching capabilities and their available dependencies at `version`.
    ///
    /// With no tags every available capability is returned. Otherwise a
    /// capability must match at least one tag (by tag or by id).
    pub fn resolve(&self, version: Version, tags: &[String]) -> Vec<&Capability> {
        let available: std::collections::BTreeMap<&str, &Capability> = self
            .capabilities
            .iter()
            .filter(|capability| capability.available_at(version))
            .map(|capability| (capability.id.as_str(), capability))
            .collect();
        let seeds: Vec<&Capability> = available
            .values()
            .copied()
            .filter(|capability| {
                tags.is_empty() || tags.iter().any(|tag| capability.matches_tag(tag))
            })
            .collect();
        let mut ids = std::collections::BTreeSet::new();
        for seed in seeds {
            let mut closure = std::collections::BTreeSet::new();
            let mut visiting = std::collections::BTreeSet::new();
            if resolve_dependencies(seed, &available, &mut closure, &mut visiting) {
                ids.extend(closure);
            }
        }
        let mut resolved: Vec<&Capability> = ids
            .iter()
            .filter_map(|id| available.get(id.as_str()).copied())
            .collect();
        resolved.sort_by(|left, right| left.id.cmp(&right.id));
        resolved
    }

    /// Resolve one exact capability id and its dependencies at `version`.
    pub fn resolve_id(&self, version: Version, id: &str) -> Vec<&Capability> {
        let available: std::collections::BTreeMap<&str, &Capability> = self
            .capabilities
            .iter()
            .filter(|capability| capability.available_at(version))
            .map(|capability| (capability.id.as_str(), capability))
            .collect();
        let Some(seed) = available.get(id).copied() else {
            return Vec::new();
        };
        let mut closure = std::collections::BTreeSet::new();
        let mut visiting = std::collections::BTreeSet::new();
        if !resolve_dependencies(seed, &available, &mut closure, &mut visiting) {
            return Vec::new();
        }
        closure
            .iter()
            .filter_map(|dependency| available.get(dependency.as_str()).copied())
            .collect()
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

use self::dependencies::{detect_dependency_cycles, resolve_dependencies};

mod dependencies;
#[cfg(test)]
mod tests;
