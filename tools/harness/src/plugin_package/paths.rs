//! Filesystem layout and path-safety helpers for plugin installation.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{HarnessError, Result};

use super::{Client, assets::OPENCODE_ASSETS};

/// Ownership record written beside installed files.
pub const VERSION_FILE: &str = ".axvora-owned.json";

/// Refuse to write or remove through a symlink: a project-local install must
/// stay inside the project even if an attacker replaced a state directory.
pub fn ensure_no_symlink(root: &Path, path: &Path) -> Result<()> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| HarnessError::Config(format!("{} escapes the project", path.display())))?;
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(HarnessError::Config(format!(
            "{} escapes the project",
            path.display()
        )));
    }
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(HarnessError::Config(format!(
                    "refusing to use symlinked path {}",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Files the installer owns for each client.
pub fn managed_files(root: &Path, client: Client) -> Vec<PathBuf> {
    match client {
        Client::Opencode => {
            let directory = plugin_dir(root);
            let mut files: Vec<_> = OPENCODE_ASSETS
                .iter()
                .map(|asset| directory.join(asset.path))
                .collect();
            files.push(directory.join(VERSION_FILE));
            files
        }
        Client::Codex => vec![codex_hooks(root)],
    }
}

/// OpenCode adapter directory.
pub fn plugin_dir(root: &Path) -> PathBuf {
    root.join(".opencode").join("plugins").join("axvora")
}

/// OpenCode configuration file, preferring the highest-precedence existing one.
pub fn opencode_config(root: &Path) -> Result<PathBuf> {
    for candidate in [
        root.join(".opencode").join("opencode.json"),
        root.join("opencode.json"),
    ] {
        if candidate.exists() {
            return Ok(candidate);
        }
    }
    for candidate in [
        root.join(".opencode").join("opencode.jsonc"),
        root.join("opencode.jsonc"),
    ] {
        if candidate.exists() {
            return Err(HarnessError::Config(format!(
                "{} uses JSONC; add the plugin entry manually",
                candidate.display()
            )));
        }
    }
    Ok(root.join(".opencode").join("opencode.json"))
}

/// Codex configuration file.
pub fn codex_config(root: &Path) -> PathBuf {
    root.join(".codex").join("config.toml")
}

/// Codex hook document.
pub fn codex_hooks(root: &Path) -> PathBuf {
    root.join(".codex").join("hooks.json")
}

/// Directory holding the last installation's rollback snapshot.
pub fn rollback_dir(root: &Path, client: &str) -> PathBuf {
    root.join(".axvora").join("plugin-rollback").join(client)
}

/// Installation lock file.
pub fn install_lock(root: &Path) -> PathBuf {
    root.join(".axvora").join("plugin-install.lock")
}
