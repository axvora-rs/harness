//! Local checks for catalog claims against Cargo metadata and crate files.

use std::fs;
use std::path::Path;

use super::cargo::CargoPackage;
use super::{Capability, CapabilityIssue, Version};

pub(super) fn verify_version(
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

pub(super) fn verify_symbols(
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

pub(super) fn check_local_path(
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
