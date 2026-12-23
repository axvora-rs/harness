//! Workspace crate and Rust source discovery.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::Result;

pub(super) fn discover_workspace_crates(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let workspace_manifest = root.join("Cargo.toml");
    if !workspace_manifest.is_file() {
        return discover_conventional_crates(root);
    }

    let output = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(&workspace_manifest)
        .output()?;
    if !output.status.success() {
        return Err(crate::error::HarnessError::Config(format!(
            "cargo metadata failed while indexing {}: {}",
            workspace_manifest.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let workspace_root = root.canonicalize()?;
    let members: std::collections::BTreeSet<_> = metadata
        .get("workspace_members")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            crate::error::HarnessError::Config(
                "cargo metadata omitted workspace_members".to_owned(),
            )
        })?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = metadata
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata omitted packages".to_owned())
        })?;
    let mut crates = BTreeMap::new();
    for package in packages {
        let id = package.get("id").and_then(Value::as_str).ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata package has no id".to_owned())
        })?;
        if !members.contains(id) {
            continue;
        }
        let name = package.get("name").and_then(Value::as_str).ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata package has no name".to_owned())
        })?;
        let manifest = package
            .get("manifest_path")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                crate::error::HarnessError::Config(format!(
                    "cargo metadata package {name} has no manifest_path"
                ))
            })?;
        let manifest = PathBuf::from(manifest).canonicalize()?;
        if !manifest.starts_with(&workspace_root) {
            return Err(crate::error::HarnessError::Config(format!(
                "workspace package {name} resolves outside repository root"
            )));
        }
        let crate_root = manifest.parent().ok_or_else(|| {
            crate::error::HarnessError::Config(format!(
                "workspace package {name} has no manifest parent"
            ))
        })?;
        if crates
            .insert(name.to_owned(), crate_root.to_path_buf())
            .is_some()
        {
            return Err(crate::error::HarnessError::Config(format!(
                "duplicate package name in workspace metadata: {name}"
            )));
        }
    }
    Ok(crates)
}

fn discover_conventional_crates(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut crates = BTreeMap::new();
    for directory in ["crates", "apps", "tools"] {
        let parent = root.join(directory);
        if !parent.is_dir() {
            continue;
        }
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() && path.join("Cargo.toml").is_file() {
                let crate_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                crates.insert(crate_name, path);
            }
        }
    }
    Ok(crates)
}

pub(super) fn collect_rs_files(dir: &Path, list: &mut Vec<PathBuf>) -> Result<()> {
    if dir
        .file_name()
        .is_some_and(|n| n == "target" || n == ".git")
    {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, list)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            list.push(path);
        }
    }
    Ok(())
}
