//! Cross-check capability claims against Cargo metadata and source code.
//!
//! A catalog is only trustworthy when its claims exist: crates are real
//! workspace packages, declared features are actually exported, contract and
//! API symbols appear in the implementing source, local documentation paths
//! exist, and referenced requirements are registered. Findings are explicit
//! errors or warnings; nothing is silently accepted.

use std::path::Path;

use serde::Serialize;

use crate::model::RequirementsFile;

use super::cargo::CargoWorkspace;
use super::claims::{check_local_path, verify_symbols, verify_version};
use super::consumer;
use super::evidence::{self, CapabilityEvidence};
use super::{Capability, CapabilityCatalog, CapabilityIssue, CapabilityStatus, Version};

/// Outcome of verifying a capability catalog.
#[derive(Clone, Debug, Serialize)]
pub struct CapabilityVerifyReport {
    pub checked: usize,
    pub errors: usize,
    pub warnings: usize,
    pub issues: Vec<CapabilityIssue>,
    /// Per-capability, revision-bound evidence for machine and human consumers.
    pub evidence: Vec<CapabilityEvidence>,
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
    let revision = evidence::repository_revision(root);
    let mut evidence = Vec::new();

    for capability in catalog.all() {
        let issue_start = issues.len();
        verify_capability(
            root,
            catalog,
            capability,
            workspace,
            requirements,
            target_version,
            &mut issues,
        );
        let capability_issues: Vec<String> = issues[issue_start..]
            .iter()
            .filter(|issue| issue.capability.as_deref() == Some(capability.id.as_str()))
            .map(|issue| issue.message.clone())
            .collect();
        evidence.push(evidence::build(
            root,
            capability,
            catalog,
            workspace,
            revision.clone(),
            target_version,
            capability_issues,
        ));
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
        evidence,
    }
}

fn verify_capability(
    root: &Path,
    catalog: &CapabilityCatalog,
    capability: &Capability,
    workspace: &CargoWorkspace,
    requirements: Option<&RequirementsFile>,
    target_version: Option<Version>,
    issues: &mut Vec<CapabilityIssue>,
) {
    let id = capability.id.as_str();
    let mut packages = std::collections::BTreeMap::new();
    let resolved = target_version
        .or_else(|| Version::parse(&capability.since))
        .map(|version| catalog.resolve_id(version, &capability.id))
        .unwrap_or_default();
    let mut required_features = capability.features.clone();

    for resolved_capability in &resolved {
        for crate_name in &resolved_capability.crates {
            let Some(package) = workspace.get(crate_name) else {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("crate '{crate_name}' is not in the Cargo workspace"),
                ));
                continue;
            };
            packages.insert(crate_name.clone(), package);
            if resolved_capability.id == capability.id {
                verify_version(capability, package, issues);
                verify_symbols(capability, package, issues);
            }
        }
        required_features.extend(
            resolved_capability
                .features
                .iter()
                .map(|(name, list)| (name.clone(), list.clone())),
        );
    }

    for crate_name in &capability.crates {
        if !packages.contains_key(crate_name) {
            let Some(package) = workspace.get(crate_name) else {
                continue;
            };
            packages.insert(crate_name.clone(), package);
            verify_version(capability, package, issues);
            verify_symbols(capability, package, issues);
        }
    }

    for (crate_name, features) in &required_features {
        if !packages.contains_key(crate_name) {
            issues.push(CapabilityIssue::error(
                Some(id),
                format!("feature requirements name unknown crate '{crate_name}'"),
            ));
            continue;
        }
        let Some(package) = workspace.get(crate_name) else {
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

    let consumer = consumer::compile_imports(
        root,
        &capability.public_imports,
        &required_features,
        &packages,
    );
    if !consumer.success {
        issues.push(CapabilityIssue::error(
            Some(id),
            format!("public API consumer check failed: {}", consumer.message),
        ));
    }

    for path in &capability.docs {
        check_local_path(root, path, false, id, "documentation", issues);
    }
    for path in &capability.examples {
        check_local_path(root, path, true, id, "example", issues);
        if Path::new(path).extension().is_some_and(|ext| ext == "rs") {
            let example = consumer::compile_example(
                root,
                Path::new(path),
                &capability.public_imports,
                &required_features,
                &packages,
            );
            if !example.success {
                issues.push(CapabilityIssue::error(
                    Some(id),
                    format!("example compilation failed: {}", example.message),
                ));
            }
        }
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
