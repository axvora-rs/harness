//! Revision-bound verification evidence serialization.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::cargo::CargoWorkspace;
use super::{Capability, CapabilityCatalog, Version};

/// Reproducible verification evidence for one catalog record.
#[derive(Clone, Debug, Serialize)]
pub struct CapabilityEvidence {
    pub capability_id: String,
    pub repository_revision: String,
    pub source_tree_dirty: bool,
    /// Content-sensitive key for this exact source and toolchain snapshot.
    /// Evidence is per-run today; consumers can use this key to reject stale
    /// persisted reports instead of treating a dirty-tree flag as identity.
    pub qualification_fingerprint: String,
    pub compiler: String,
    pub cargo: String,
    pub cargo_lock_sha256: Option<String>,
    pub crates: Vec<CapabilityCrateEvidence>,
    pub dependencies: Vec<String>,
    pub required_features: std::collections::BTreeMap<String, Vec<String>>,
    pub required_configuration: Vec<String>,
    pub verification_methods: Vec<String>,
    /// Independent claims. A pass in one dimension does not imply another.
    pub verification_dimensions: std::collections::BTreeMap<String, String>,
    pub status: String,
    pub supporting_evidence: Vec<String>,
    pub failure_diagnostics: Vec<String>,
    pub known_limitations: Vec<String>,
}

/// Cargo package identity used for a capability claim.
#[derive(Clone, Debug, Serialize)]
pub struct CapabilityCrateEvidence {
    pub name: String,
    pub version: String,
    pub source: String,
    pub repository_revision: String,
    pub source_tree_dirty: bool,
}

pub(super) fn build(
    root: &Path,
    capability: &Capability,
    catalog: &CapabilityCatalog,
    workspace: &CargoWorkspace,
    repository_revision: String,
    target_version: Option<Version>,
    failure_diagnostics: Vec<String>,
) -> CapabilityEvidence {
    let version = target_version.or_else(|| Version::parse(&capability.since));
    let resolved = version
        .map(|version| catalog.resolve_id(version, &capability.id))
        .unwrap_or_default();
    let mut crate_names = std::collections::BTreeSet::new();
    let mut required_features = capability.features.clone();
    for selected in &resolved {
        crate_names.extend(selected.crates.iter().cloned());
        required_features.extend(
            selected
                .features
                .iter()
                .map(|(name, list)| (name.clone(), list.clone())),
        );
    }
    let crates: Vec<CapabilityCrateEvidence> = crate_names
        .iter()
        .filter_map(|name| workspace.get(name))
        .map(|package| {
            let package_root = package.manifest_path.parent().unwrap_or(root);
            CapabilityCrateEvidence {
                name: package.name.clone(),
                version: package.version.clone(),
                source: format!("local_path:{}", package.manifest_path.display()),
                repository_revision: self::repository_revision(package_root),
                source_tree_dirty: repository_dirty(package_root),
            }
        })
        .collect();
    let mut verification_methods = vec!["cargo_metadata_package_and_feature_discovery".into()];
    let mut verification_dimensions = std::collections::BTreeMap::from([
        ("declaration".into(), "validated".into()),
        ("dependency_resolution".into(), "not_proven".into()),
        ("public_api_compilation".into(), "not_proven".into()),
        ("example_compilation".into(), "not_requested".into()),
        ("example_execution".into(), "not_run".into()),
        ("configuration_validation".into(), "not_requested".into()),
        ("provider_conformance".into(), "not_run".into()),
        (
            "published_registry_availability".into(),
            "not_checked".into(),
        ),
        ("consumer_process_security".into(), "not_sandboxed".into()),
    ]);
    let mut supporting_evidence = crates
        .iter()
        .map(|package| format!("{} {} at {}", package.name, package.version, package.source))
        .collect::<Vec<_>>();
    let mut known_limitations = Vec::new();
    if !capability.dependencies.is_empty() {
        supporting_evidence.push(format!(
            "resolved capability dependencies: {}",
            capability.dependencies.join(", ")
        ));
    }
    if !capability.config.is_empty() {
        verification_methods.push("configuration_key_structure_validation".into());
        verification_dimensions.insert("configuration_validation".into(), "keys_only".into());
        supporting_evidence.push(format!(
            "validated configuration keys: {}",
            capability.config.join(", ")
        ));
        known_limitations.push(
            "configuration key names were validated; application values and provider-specific requirements were not loaded"
                .into(),
        );
    }
    if !capability.symbols.is_empty() || !capability.contracts.is_empty() {
        verification_methods.push("source_text_symbol_match".into());
        supporting_evidence.push("declared contract and symbol names occur in crate source".into());
        known_limitations
            .push("textual symbol matching does not establish public API accessibility".into());
    }
    if capability.public_imports.is_empty() && capability.features.is_empty() {
        known_limitations
            .push("no public_imports contract; consumer compilation was not requested".into());
    } else if !capability.public_imports.is_empty() {
        verification_dimensions.insert("public_api_compilation".into(), "passed_locally".into());
        verification_dimensions.insert("dependency_resolution".into(), "passed_locally".into());
        verification_methods.push("isolated_consumer_cargo_check".into());
        supporting_evidence.push(
            "declared public imports compiled with local package paths and required features"
                .into(),
        );
    } else {
        verification_dimensions.insert("dependency_resolution".into(), "passed_locally".into());
        verification_methods.push("isolated_feature_activation_cargo_check".into());
        supporting_evidence
            .push("declared features activated in an isolated consumer crate".into());
    }
    let rust_examples: Vec<&str> = capability
        .examples
        .iter()
        .filter(|path| Path::new(path).extension().is_some_and(|ext| ext == "rs"))
        .map(String::as_str)
        .collect();
    if !rust_examples.is_empty() {
        verification_dimensions.insert("example_compilation".into(), "passed_locally".into());
        verification_methods.push("isolated_example_cargo_check".into());
        supporting_evidence.extend(
            rust_examples
                .iter()
                .map(|path| format!("compiled example {path}")),
        );
    }
    if !capability.examples.is_empty() && rust_examples.is_empty() {
        known_limitations.push(
            "example paths were checked for existence; non-Rust examples were not compiled or executed"
                .into(),
        );
    }
    if !capability.examples.is_empty() {
        known_limitations
            .push("examples are compile-checked only; no example execution is performed".into());
    }
    known_limitations.push(
        "Cargo consumer checks can execute dependency build scripts and procedural macros; this path does not apply the Harness plugin sandbox, clear inherited secrets, or deny process network access"
            .into(),
    );
    if !capability.crates.is_empty() {
        known_limitations.push(
            "local checkout verification does not prove a published registry artifact is available"
                .into(),
        );
    }
    if !root.join("Cargo.lock").is_file() {
        known_limitations
            .push("consumer projects did not inherit a capability-specific lockfile".into());
    }
    let status = if !failure_diagnostics.is_empty() {
        "failed"
    } else {
        // Never summarize local compilation as full capability qualification:
        // registry publication, provider behavior and example execution are
        // separate claims and are deliberately not inferred here.
        "partial"
    };
    let source_tree_dirty = repository_dirty(root);
    let compiler = tool_version("rustc", root).unwrap_or_else(|| "unavailable".into());
    let cargo = tool_version("cargo", root).unwrap_or_else(|| "unavailable".into());
    let cargo_lock_sha256 = fs::read(root.join("Cargo.lock"))
        .ok()
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
    let qualification_fingerprint = qualification_fingerprint(
        root,
        &repository_revision,
        &compiler,
        &cargo,
        cargo_lock_sha256.as_deref(),
        &required_features,
        &crates,
    );
    CapabilityEvidence {
        capability_id: capability.id.clone(),
        repository_revision,
        source_tree_dirty,
        qualification_fingerprint,
        compiler,
        cargo,
        cargo_lock_sha256,
        crates,
        dependencies: capability.dependencies.clone(),
        required_features,
        required_configuration: capability.config.clone(),
        verification_methods,
        verification_dimensions,
        status: status.into(),
        supporting_evidence,
        failure_diagnostics,
        known_limitations,
    }
}

fn tool_version(tool: &str, root: &Path) -> Option<String> {
    let output = Command::new(tool)
        .arg("--version")
        .current_dir(root)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn qualification_fingerprint(
    root: &Path,
    revision: &str,
    compiler: &str,
    cargo: &str,
    lock_digest: Option<&str>,
    features: &std::collections::BTreeMap<String, Vec<String>>,
    crates: &[CapabilityCrateEvidence],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(revision.as_bytes());
    hasher.update(compiler.as_bytes());
    hasher.update(cargo.as_bytes());
    hasher.update(lock_digest.unwrap_or("no-cargo-lock").as_bytes());
    hasher.update(serde_json::to_vec(features).unwrap_or_default());
    hasher.update(serde_json::to_vec(crates).unwrap_or_default());
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--binary", "HEAD"])
        .output()
        && output.status.success()
    {
        hasher.update(output.stdout);
    }
    if let Ok(output) = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--locked", "--offline"])
        .current_dir(root)
        .output()
        && output.status.success()
    {
        hasher.update(output.stdout);
    }
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .output()
        && output.status.success()
    {
        for path in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path = String::from_utf8_lossy(path);
            hasher.update(path.as_bytes());
            if let Ok(bytes) = fs::read(root.join(path.as_ref())) {
                hasher.update(bytes);
            }
        }
    }
    for package in crates {
        let Some(manifest) = package.source.strip_prefix("local_path:") else {
            continue;
        };
        let package_root = Path::new(manifest).parent().unwrap_or(Path::new(manifest));
        for args in [
            vec!["rev-parse", "HEAD"],
            vec!["diff", "--binary", "HEAD"],
            vec!["ls-files", "--others", "--exclude-standard", "-z"],
        ] {
            if let Ok(output) = Command::new("git")
                .arg("-C")
                .arg(package_root)
                .args(&args)
                .output()
                && output.status.success()
            {
                hasher.update(&output.stdout);
                if args.first() == Some(&"ls-files") {
                    for path in output
                        .stdout
                        .split(|byte| *byte == 0)
                        .filter(|path| !path.is_empty())
                    {
                        if let Ok(path) = std::str::from_utf8(path)
                            && let Ok(bytes) = fs::read(package_root.join(path))
                        {
                            hasher.update(path.as_bytes());
                            hasher.update(bytes);
                        }
                    }
                }
            }
        }
    }
    format!("{:x}", hasher.finalize())
}

fn repository_dirty(root: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain"])
        .output()
        .ok()
        .filter(|result| result.status.success())
        .is_some_and(|result| !result.stdout.is_empty())
}

pub(super) fn repository_revision(root: &Path) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output();
    output
        .ok()
        .filter(|result| result.status.success())
        .map(|result| String::from_utf8_lossy(&result.stdout).trim().to_owned())
        .filter(|revision| !revision.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::qualification_fingerprint;
    use crate::capability::evidence::CapabilityCrateEvidence;
    use std::collections::BTreeMap;

    #[test]
    fn qualification_fingerprint_changes_when_features_change() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let crates = vec![CapabilityCrateEvidence {
            name: "fixture".into(),
            version: "0.1.0".into(),
            source: "local_path:/fixture".into(),
            repository_revision: "fixture-revision".into(),
            source_tree_dirty: false,
        }];
        let first = qualification_fingerprint(
            &root,
            "revision",
            "rustc test",
            "cargo test",
            Some("lock"),
            &BTreeMap::new(),
            &crates,
        );
        let second = qualification_fingerprint(
            &root,
            "revision",
            "rustc test",
            "cargo test",
            Some("lock"),
            &BTreeMap::from([("fixture".into(), vec!["optional".into()])]),
            &crates,
        );
        assert_ne!(first, second);
    }
}
