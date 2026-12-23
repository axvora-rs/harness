//! Cross-check capability claims against Cargo metadata and source code.
//!
//! A catalog is only trustworthy when its claims exist: crates are real
//! workspace packages, declared features are actually exported, contract and
//! API symbols appear in the implementing source, local documentation paths
//! exist, and referenced requirements are registered. Findings are explicit
//! errors or warnings; nothing is silently accepted.

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::model::RequirementsFile;

use super::cargo::{CargoPackage, CargoWorkspace};
use super::{Capability, CapabilityCatalog, CapabilityIssue, CapabilityStatus, Version};

/// Outcome of verifying a capability catalog.
#[derive(Clone, Debug, Serialize)]
pub struct CapabilityVerifyReport {
    pub checked: usize,
    pub errors: usize,
    pub warnings: usize,
    pub issues: Vec<CapabilityIssue>,
}

impl CapabilityVerifyReport {
    /// Whether the report blocks adoption, honoring `--strict`.
    pub fn failed(&self, strict: bool) -> bool {
        self.errors > 0 || (strict && self.warnings > 0)
    }
}

/// Verify every capability in `catalog` against the Cargo workspace,
/// optional requirements registry, and optional target AXVORA version.
pub fn verify(
    root: &Path,
    catalog: &CapabilityCatalog,
    workspace: &CargoWorkspace,
    requirements: Option<&RequirementsFile>,
    target_version: Option<Version>,
) -> CapabilityVerifyReport {
    let mut issues = catalog.validate();

    for capability in catalog.all() {
        verify_capability(
            root,
            capability,
            workspace,
            requirements,
            target_version,
            &mut issues,
        );
    }

    let errors = issues
        .iter()
        .filter(|issue| issue.severity == crate::graph::IssueSeverity::Error)
        .count();
    let warnings = issues.len() - errors;
    CapabilityVerifyReport {
        checked: catalog.all().len(),
        errors,
        warnings,
        issues,
    }
}

fn verify_capability(
    root: &Path,
    capability: &Capability,
    workspace: &CargoWorkspace,
    requirements: Option<&RequirementsFile>,
    target_version: Option<Version>,
    issues: &mut Vec<CapabilityIssue>,
) {
    let id = capability.id.as_str();

    for crate_name in &capability.crates {
        let Some(package) = workspace.get(crate_name) else {
            issues.push(CapabilityIssue::error(
                Some(id),
                format!("crate '{crate_name}' is not in the Cargo workspace"),
            ));
            continue;
        };
        verify_version(capability, package, issues);
        verify_symbols(capability, package, issues);
    }

    for (crate_name, features) in &capability.features {
        if !capability.crates.iter().any(|known| known == crate_name) {
            issues.push(CapabilityIssue::error(
                Some(id),
                format!("feature requirements name undeclared crate '{crate_name}'"),
            ));
        }
        let Some(package) = workspace.get(crate_name) else {
            issues.push(CapabilityIssue::error(
                Some(id),
                format!("feature requirements name unknown crate '{crate_name}'"),
            ));
            continue;
        };
        for feature in features {
            if !package.features.contains_key(feature) {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("crate '{crate_name}' does not declare feature '{feature}'"),
                ));
            }
        }
    }

    for path in &capability.docs {
        check_local_path(root, path, false, id, "documentation", issues);
    }
    for path in &capability.examples {
        check_local_path(root, path, true, id, "example", issues);
    }

    if let Some(registry) = requirements {
        for requirement in &capability.requirements {
            if registry.by_id(requirement).is_none() {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("references unknown requirement '{requirement}'"),
                ));
            }
        }
    }

    if let Some(version) = target_version
        && !capability.available_at(version)
    {
        issues.push(CapabilityIssue::warning(
            Some(id),
            format!("is not available at target AXVORA version {version}"),
        ));
    }

    if capability.status == CapabilityStatus::Deprecated && capability.until.is_none() {
        issues.push(CapabilityIssue::warning(
            Some(id),
            "is deprecated but declares no removal version",
        ));
    }
    if capability.status == CapabilityStatus::Planned
        && let Some(version) = target_version
        && Version::parse(&capability.since).is_some_and(|since| since <= version)
    {
        issues.push(CapabilityIssue::warning(
            Some(id),
            format!("is marked planned but claims availability at {version}"),
        ));
    }
}

fn verify_version(
    capability: &Capability,
    package: &CargoPackage,
    issues: &mut Vec<CapabilityIssue>,
) {
    let id = capability.id.as_str();
    let Some(package_version) = package.parsed_version() else {
        issues.push(CapabilityIssue::warning(
            Some(id),
            format!(
                "crate '{}' has a non-numeric version '{}'",
                package.name, package.version
            ),
        ));
        return;
    };
    if let Some(since) = Version::parse(&capability.since)
        && package_version < since
    {
        issues.push(CapabilityIssue::error(
            Some(id),
            format!(
                "crate '{}' version {} predates capability since {since}",
                package.name, package.version
            ),
        ));
    }
    if let Some(until) = capability.until.as_deref().and_then(Version::parse)
        && package_version >= until
    {
        issues.push(CapabilityIssue::error(
            Some(id),
            format!(
                "crate '{}' version {} is at or beyond removal version {until}",
                package.name, package.version
            ),
        ));
    }
}

fn verify_symbols(
    capability: &Capability,
    package: &CargoPackage,
    issues: &mut Vec<CapabilityIssue>,
) {
    let symbols: Vec<&String> = capability
        .contracts
        .iter()
        .chain(capability.symbols.iter())
        .collect();
    if symbols.is_empty() {
        return;
    }
    let id = capability.id.as_str();
    let Some(source) = source_text(package) else {
        issues.push(CapabilityIssue::warning(
            Some(id),
            format!(
                "crate '{}' has no readable library source; symbols cannot be verified",
                package.name
            ),
        ));
        return;
    };
    for symbol in symbols {
        if !source.contains(symbol.as_str()) {
            issues.push(CapabilityIssue::error(
                Some(id),
                format!(
                    "symbol '{symbol}' was not found in crate '{}' source",
                    package.name
                ),
            ));
        }
    }
}

fn source_text(package: &CargoPackage) -> Option<String> {
    if package.source_paths.is_empty() {
        return None;
    }
    let mut text = String::new();
    for path in &package.source_paths {
        let content = fs::read_to_string(path).ok()?;
        text.push_str(&content);
        text.push('\n');
    }
    Some(text)
}

fn check_local_path(
    root: &Path,
    path: &str,
    required: bool,
    id: &str,
    kind: &str,
    issues: &mut Vec<CapabilityIssue>,
) {
    if path.starts_with("http://") || path.starts_with("https://") {
        return;
    }
    if root.join(path).exists() {
        return;
    }
    let message = format!("{kind} path '{path}' does not exist");
    if required {
        issues.push(CapabilityIssue::error(Some(id), message));
    } else {
        issues.push(CapabilityIssue::warning(Some(id), message));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::verify;
    use crate::capability::cargo::CargoWorkspace;
    use crate::capability::{CapabilitiesFile, CapabilityCatalog, Version};
    use crate::graph::IssueSeverity;

    fn workspace() -> CargoWorkspace {
        // The harness workspace itself is a real Cargo project with the
        // `axvora-harness` package.
        CargoWorkspace::load(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .expect("workspace metadata")
    }

    fn catalog(toml_text: &str) -> CapabilityCatalog {
        let file: CapabilitiesFile = toml::from_str(toml_text).expect("catalog");
        CapabilityCatalog::new(file)
    }

    #[test]
    fn matches_real_package_features_and_symbols() {
        let catalog = catalog(
            r#"
            [[capabilities]]
            id = "harness"
            title = "Harness"
            since = "0.0.1"
            tags = ["harness"]
            crates = ["axvora-harness"]
            symbols = ["HarnessError"]
            docs = ["README.md"]
            "#,
        );
        let report = verify(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
            &catalog,
            &workspace(),
            None,
            Some(Version::parse("0.0.1").expect("version")),
        );
        assert!(
            !report.failed(false),
            "unexpected issues: {:?}",
            report.issues
        );
    }

    #[test]
    fn reports_unknown_crate_feature_and_symbol() {
        let catalog = catalog(
            r#"
            [[capabilities]]
            id = "broken"
            title = "Broken"
            since = "0.0.1"
            tags = ["x"]
            crates = ["axvora-harness", "missing-crate"]
            symbols = ["DefinitelyNotARealSymbol"]
            [capabilities.features]
            "axvora-harness" = ["not-a-feature"]
            "#,
        );
        let report = verify(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
            &catalog,
            &workspace(),
            None,
            None,
        );
        let errors: Vec<&str> = report
            .issues
            .iter()
            .filter(|issue| issue.severity == IssueSeverity::Error)
            .map(|issue| issue.message.as_str())
            .collect();
        assert!(
            errors
                .iter()
                .any(|message| message.contains("missing-crate"))
        );
        assert!(
            errors
                .iter()
                .any(|message| message.contains("not-a-feature"))
        );
        assert!(
            errors
                .iter()
                .any(|message| message.contains("DefinitelyNotARealSymbol"))
        );
    }
}
