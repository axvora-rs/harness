//! Minimal Cargo workspace metadata used to verify capability claims.
//!
//! `cargo metadata --no-deps` is the single source of truth for package
//! names, versions, features, and target source paths. The harness keeps
//! only the fields capability verification needs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::error::{HarnessError, Result};

use super::Version;

#[derive(Deserialize)]
struct RawMetadata {
    packages: Vec<RawPackage>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: String,
    version: String,
    manifest_path: PathBuf,
    #[serde(default)]
    features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    targets: Vec<RawTarget>,
    #[serde(default)]
    dependencies: Vec<RawDependency>,
}

#[derive(Deserialize)]
struct RawDependency {
    name: String,
    #[serde(default)]
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct RawTarget {
    #[serde(default)]
    kind: Vec<String>,
    src_path: PathBuf,
}

/// One workspace package as reported by Cargo.
#[derive(Clone, Debug)]
pub struct CargoPackage {
    pub name: String,
    pub version: String,
    pub manifest_path: PathBuf,
    pub features: BTreeMap<String, Vec<String>>,
    pub source_paths: Vec<PathBuf>,
}

impl CargoPackage {
    /// Parsed package version, when it is a plain numeric version.
    pub fn parsed_version(&self) -> Option<Version> {
        Version::parse(&self.version)
    }

    /// Source path of the package library target, if it has one.
    pub fn lib_source(&self) -> Option<&Path> {
        self.source_paths.first().map(PathBuf::as_path)
    }
}

/// Resolved set of workspace packages.
#[derive(Clone, Debug, Default)]
pub struct CargoWorkspace {
    packages: BTreeMap<String, CargoPackage>,
}

impl CargoWorkspace {
    /// Load workspace metadata for the Cargo project rooted at `root`.
    ///
    /// Direct path dependencies are resolved too: in AXVORA applications the
    /// AXVORA crates are dependencies (patched to local checkouts), not
    /// members of the application workspace. For each direct path dependency
    /// the dependency's own workspace metadata is merged in, which covers all
    /// sibling crates in that repository without following a whole graph.
    pub fn load(root: &Path) -> Result<Self> {
        let manifest = root.join("Cargo.toml");
        if !manifest.is_file() {
            return Err(HarnessError::Config(format!(
                "{} has no Cargo.toml; capability verification needs Cargo metadata",
                root.display()
            )));
        }
        let manifest = manifest.canonicalize().map_err(|error| {
            HarnessError::Config(format!(
                "cannot resolve Cargo manifest {}: {error}",
                manifest.display()
            ))
        })?;
        let raw = metadata(&manifest)?;
        let mut packages = BTreeMap::new();
        let mut dependency_roots = Vec::new();
        let patches = patch_paths(&manifest);
        for package in raw.packages {
            for dependency in &package.dependencies {
                if let Some(path) = &dependency.path {
                    dependency_roots.push(path.clone());
                } else if let Some(path) = patches.get(&dependency.name) {
                    dependency_roots.push(path.clone());
                }
            }
            packages.insert(package.name.clone(), into_package(package));
        }

        let mut visited = std::collections::BTreeSet::new();
        for directory in dependency_roots {
            let dependency_manifest = directory.join("Cargo.toml");
            if !visited.insert(dependency_manifest.clone()) {
                continue;
            }
            let Ok(raw) = metadata(&dependency_manifest) else {
                continue;
            };
            for package in raw.packages {
                packages
                    .entry(package.name.clone())
                    .or_insert_with(|| into_package(package));
            }
        }
        Ok(Self { packages })
    }

    /// Look up one package by Cargo package name.
    pub fn get(&self, name: &str) -> Option<&CargoPackage> {
        self.packages.get(name)
    }

    /// All packages in deterministic name order.
    pub fn packages(&self) -> impl Iterator<Item = &CargoPackage> {
        self.packages.values()
    }
}

fn metadata(manifest: &Path) -> Result<RawMetadata> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .arg("metadata")
        .arg("--no-deps")
        .arg("--format-version")
        .arg("1")
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .map_err(|error| HarnessError::Config(format!("cannot run cargo metadata: {error}")))?;
    if !output.status.success() {
        return Err(HarnessError::Config(format!(
            "cargo metadata failed for {}: {}",
            manifest.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn into_package(package: RawPackage) -> CargoPackage {
    let source_paths = package
        .targets
        .into_iter()
        .filter(|target| target.kind.iter().any(|kind| kind == "lib"))
        .map(|target| target.src_path)
        .collect();
    CargoPackage {
        name: package.name,
        version: package.version,
        manifest_path: package.manifest_path,
        features: package.features,
        source_paths,
    }
}

/// Local paths that ancestor Cargo config files patch into `crates-io`.
///
/// AXVORA product manifests declare semver dependencies; the ecosystem root
/// `.cargo/config.toml` redirects them to local checkouts. Reading those
/// patches keeps verification working without permitting `path =` in a
/// product manifest.
fn patch_paths(manifest: &Path) -> BTreeMap<String, PathBuf> {
    let mut configs = Vec::new();
    let mut directory = manifest.parent();
    while let Some(current) = directory {
        for name in [".cargo/config.toml", ".cargo/config"] {
            let path = current.join(name);
            if path.is_file() {
                configs.push(path);
            }
        }
        directory = current.parent();
    }

    let mut patches = BTreeMap::new();
    // Farther configs first so a nearer config overrides them.
    for path in configs.into_iter().rev() {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = toml::from_str::<toml::Value>(&text) else {
            continue;
        };
        let Some(table) = value
            .get("patch")
            .and_then(|patch| patch.get("crates-io"))
            .and_then(toml::Value::as_table)
        else {
            continue;
        };
        let base = path.parent();
        for (name, entry) in table {
            let Some(relative) = entry.get("path").and_then(toml::Value::as_str) else {
                continue;
            };
            let resolved = base
                .and_then(Path::parent)
                .map(|root| root.join(relative))
                .filter(|candidate| candidate.exists())
                .or_else(|| {
                    base.map(|base| base.join(relative))
                        .filter(|candidate| candidate.exists())
                });
            if let Some(resolved) = resolved {
                patches.insert(name.clone(), resolved);
            }
        }
    }
    patches
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use tempfile::tempdir;

    use super::CargoWorkspace;

    #[test]
    fn discovers_direct_crates_patched_by_an_ancestor_cargo_config() {
        let temporary = tempdir().unwrap_or_else(|error| panic!("create fixture: {error}"));
        let root = temporary.path();
        write(
            root,
            ".cargo/config.toml",
            "[patch.crates-io]\naxvora-fixture = { path = \"crates/axvora-fixture\" }\n",
        );
        write(
            root,
            "app/Cargo.toml",
            "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\naxvora-fixture = \"0.1\"\n",
        );
        write(root, "app/src/main.rs", "fn main() {}\n");
        write(
            root,
            "crates/axvora-fixture/Cargo.toml",
            "[package]\nname = \"axvora-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write(
            root,
            "crates/axvora-fixture/src/lib.rs",
            "pub struct Fixture;\n",
        );

        let workspace = CargoWorkspace::load(&root.join("app"))
            .unwrap_or_else(|error| panic!("load patched fixture: {error}"));

        assert!(
            workspace.get("axvora-fixture").is_some(),
            "ancestor Cargo patch package is discoverable"
        );
    }

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .unwrap_or_else(|error| panic!("create fixture directory: {error}"));
        }
        fs::write(path, content).unwrap_or_else(|error| panic!("write fixture file: {error}"));
    }
}
