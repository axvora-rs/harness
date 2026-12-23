//! Portable agent-plugin packaging and installation.
//!
//! One shared manifest (`tools/harness/plugins/axvora/plugin.json`) is authoritative; this
//! module materializes the client-specific views. Installation only touches an
//! explicit destination directory, records what it owns, and never edits a
//! global user configuration. Existing configuration is merged and backed up,
//! JSONC files are refused rather than rewritten, and uninstall removes only
//! entries the AXVORA plugin added.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{HarnessError, Result};

mod assets;
mod config;
mod ownership;
mod paths;
mod transaction;

use assets::{CODEX_HOOKS, OPENCODE_ASSETS, owned_manifest};
pub use assets::{PLUGIN_ID, PLUGIN_VERSION};
use paths::{
    VERSION_FILE, codex_config, codex_hooks, ensure_no_symlink, opencode_config, plugin_dir,
};

/// Client whose plugin files are managed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Opencode,
    Codex,
}

impl Client {
    fn as_str(self) -> &'static str {
        match self {
            Self::Opencode => "opencode",
            Self::Codex => "codex",
        }
    }
}

/// Result of one install or update.
#[derive(Debug)]
pub struct InstallReport {
    pub client: Client,
    pub config: PathBuf,
    pub written: Vec<PathBuf>,
    pub notes: Vec<String>,
}

/// One managed file's state.
#[derive(Debug)]
pub struct FileStatus {
    pub path: PathBuf,
    pub present: bool,
    pub current: bool,
}

/// Installation status for one client.
#[derive(Debug)]
pub struct StatusReport {
    pub client: Client,
    pub installed: bool,
    pub files: Vec<FileStatus>,
    pub config: PathBuf,
    pub configured: bool,
    pub version: Option<String>,
    /// Whether this binary can serve the MCP endpoint the config points at.
    pub mcp_available: bool,
    /// Whether a committed rollback snapshot exists.
    pub rollback_available: bool,
}

/// Result of uninstall.
#[derive(Debug)]
pub struct UninstallReport {
    pub client: Client,
    pub removed: Vec<PathBuf>,
    pub config: PathBuf,
    pub config_changed: bool,
}

/// Install or update one client's plugin files under `root`.
pub fn install(root: &Path, client: Client, force: bool) -> Result<InstallReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    let config_path = match client {
        Client::Opencode => opencode_config(root)?,
        Client::Codex => codex_config(root),
    };
    let managed = paths::managed_files(root, client);
    for path in managed.iter().chain([&config_path]) {
        ensure_no_symlink(root, path)?;
    }
    let json_path = match client {
        Client::Opencode => config_path.clone(),
        Client::Codex => codex_hooks(root),
    };
    ensure_no_symlink(root, &config::backup_path(&json_path))?;
    match client {
        Client::Opencode => {
            let mut document = config::read_json(&config_path)?;
            let relative = config::relative_plugin_path(&config_path, &plugin_dir(root));
            config::merge_opencode(&mut document, &relative, force)?;
            if !force {
                for asset in OPENCODE_ASSETS {
                    let path = plugin_dir(root).join(asset.path);
                    if path.exists() && fs::read_to_string(&path)? != asset.content {
                        return Err(HarnessError::Config(format!(
                            "{} exists with different content; rerun with --force",
                            path.display()
                        )));
                    }
                }
            }
        }
        Client::Codex => {
            config::merge_codex_toml(&config::read_text(&config_path)?, force)?;
            config::merge_codex_hooks(&mut config::read_json(&json_path)?)?;
        }
    }
    let mut snapshot = transaction::Snapshot::capture(root, client, &config_path, &managed)?;
    let report = match client {
        Client::Opencode => install_opencode(root, force, &config_path)?,
        Client::Codex => install_codex(root, &config_path, force)?,
    };
    snapshot.commit()?;
    Ok(report)
}

fn install_opencode(root: &Path, force: bool, config_path: &Path) -> Result<InstallReport> {
    let directory = plugin_dir(root);
    ensure_no_symlink(root, &directory)?;
    ensure_no_symlink(root, config_path)?;
    // Validate and stage the configuration merge before writing any file, so
    // a refused merge leaves the project untouched.
    let relative = config::relative_plugin_path(config_path, &directory);
    let mut document = config::read_json(config_path)?;
    config::merge_opencode(&mut document, &relative, force)?;

    let mut written = Vec::new();
    for asset in OPENCODE_ASSETS {
        let path = directory.join(asset.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if path.exists() && !force {
            let existing = fs::read_to_string(&path)?;
            if existing != asset.content {
                return Err(HarnessError::Config(format!(
                    "{} exists with different content; rerun with --force",
                    path.display()
                )));
            }
        }
        fs::write(&path, asset.content)?;
        written.push(path);
    }
    let version_path = directory.join(VERSION_FILE);
    fs::write(&version_path, owned_manifest())?;
    written.push(version_path);

    config::write_json(root, config_path, &document)?;
    Ok(InstallReport {
        client: Client::Opencode,
        config: config_path.to_path_buf(),
        written,
        notes: {
            let mut notes = vec![
                "Approve the axvora MCP server and plugin in OpenCode before use.".to_owned(),
                "Install skills separately into .opencode/skills from the project's approved skills."
                    .to_owned(),
            ];
            if !cfg!(feature = "mcp") {
                notes.push(
                    "This axvora-harness build lacks the mcp feature; rebuild with --features mcp."
                        .to_owned(),
                );
            }
            notes
        },
    })
}

fn install_codex(root: &Path, config_path: &Path, force: bool) -> Result<InstallReport> {
    let hooks_path = codex_hooks(root);
    ensure_no_symlink(root, &hooks_path)?;
    ensure_no_symlink(root, config_path)?;
    let text = config::merge_codex_toml(&config::read_text(config_path)?, force)?;

    let mut hooks = config::read_json(&hooks_path)?;
    config::merge_codex_hooks(&mut hooks)?;
    config::write_json(root, &hooks_path, &hooks)?;
    fs::write(config_path, text)?;
    Ok(InstallReport {
        client: Client::Codex,
        config: config_path.to_path_buf(),
        written: vec![hooks_path],
        notes: vec![
            "Codex requires explicit trust approval for hooks.json entries.".to_owned(),
            format!("Session hook source: {}", codex_hooks(root).display()),
        ],
    })
}

/// Inspect one client's installation without changing anything.
pub fn status(root: &Path, client: Client) -> Result<StatusReport> {
    match client {
        Client::Opencode => {
            let directory = plugin_dir(root);
            let files = OPENCODE_ASSETS
                .iter()
                .map(|asset| {
                    let path = directory.join(asset.path);
                    let present = path.exists();
                    let current = present
                        && fs::read_to_string(&path).is_ok_and(|text| text == asset.content);
                    FileStatus {
                        path,
                        present,
                        current,
                    }
                })
                .collect::<Vec<_>>();
            let installed = files.iter().all(|file| file.current);
            let config_path = opencode_config(root)?;
            let configured = config::read_json(&config_path)
                .map(|document| config::opencode_configured(&document))
                .unwrap_or(false);
            let version = fs::read_to_string(directory.join(VERSION_FILE))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value["version"].as_str().map(str::to_owned));
            Ok(StatusReport {
                client,
                installed,
                files,
                config: config_path,
                configured,
                version,
                mcp_available: cfg!(feature = "mcp"),
                rollback_available: paths::rollback_dir(root, &client.to_string())
                    .join("meta.json")
                    .exists(),
            })
        }
        Client::Codex => {
            let hooks = config::read_json(&codex_hooks(root))?;
            let config_path = codex_config(root);
            let text = fs::read_to_string(&config_path).unwrap_or_default();
            Ok(StatusReport {
                client,
                installed: config::codex_hooks_configured(&hooks),
                files: vec![FileStatus {
                    path: codex_hooks(root),
                    present: hooks_path_exists(root),
                    current: config::codex_hooks_configured(&hooks),
                }],
                config: config_path.clone(),
                configured: config::codex_toml_configured(&text),
                version: None,
                mcp_available: cfg!(feature = "mcp"),
                rollback_available: paths::rollback_dir(root, &client.to_string())
                    .join("meta.json")
                    .exists(),
            })
        }
    }
}

fn hooks_path_exists(root: &Path) -> bool {
    codex_hooks(root).exists()
}

/// Remove only the files and configuration entries this plugin owns.
pub fn uninstall(root: &Path, client: Client) -> Result<UninstallReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    let rollback_dir = paths::rollback_dir(root, &client.to_string());
    ensure_no_symlink(root, &rollback_dir)?;
    let report = uninstall_inner(root, client)?;
    match fs::remove_dir_all(rollback_dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(report)
}

/// Restore the state recorded before the last install, refusing if the
/// installation changed since.
pub fn rollback(root: &Path, client: Client) -> Result<transaction::RollbackReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    transaction::rollback(root, client)
}

fn uninstall_inner(root: &Path, client: Client) -> Result<UninstallReport> {
    for path in paths::managed_files(root, client) {
        ensure_no_symlink(root, &path)?;
    }
    match client {
        Client::Opencode => {
            let directory = plugin_dir(root);
            let config_path = opencode_config(root)?;
            ensure_no_symlink(root, &directory)?;
            ensure_no_symlink(root, &config_path)?;
            ensure_no_symlink(root, &config::backup_path(&config_path))?;
            ownership::validate(&directory)?;
            let mut document = config::read_json(&config_path)?;
            let relative = config::relative_plugin_path(&config_path, &directory);
            let changed = config::remove_opencode(&mut document, &relative);
            if changed {
                config::write_json(root, &config_path, &document)?;
            }
            let mut removed = Vec::new();
            for asset in OPENCODE_ASSETS {
                let path = directory.join(asset.path);
                if path.exists() {
                    fs::remove_file(&path)?;
                    removed.push(path);
                }
            }
            let version_path = directory.join(VERSION_FILE);
            if version_path.exists() {
                fs::remove_file(&version_path)?;
                removed.push(version_path);
            }
            let _ = fs::remove_dir(&directory);
            Ok(UninstallReport {
                client,
                removed,
                config: config_path,
                config_changed: changed,
            })
        }
        Client::Codex => {
            let hooks_path = codex_hooks(root);
            let config_path = codex_config(root);
            ensure_no_symlink(root, &hooks_path)?;
            ensure_no_symlink(root, &config_path)?;
            ensure_no_symlink(root, &config::backup_path(&hooks_path))?;
            let text = config::read_text(&config_path)?;
            let mut hooks = config::read_json(&hooks_path)?;
            let hooks_changed = config::remove_codex_hooks(&mut hooks);
            if hooks_changed {
                config::write_json(root, &hooks_path, &hooks)?;
            }
            let updated = config::remove_codex_toml(&text);
            let config_changed = updated != text;
            if config_changed {
                fs::write(&config_path, updated)?;
            }
            Ok(UninstallReport {
                client,
                removed: if hooks_changed {
                    vec![hooks_path]
                } else {
                    Vec::new()
                },
                config: config_path,
                config_changed,
            })
        }
    }
}

/// Keep the embedded Codex hook document reachable for tests and docs.
#[must_use]
pub fn codex_hook_manifest() -> &'static str {
    CODEX_HOOKS
}

/// Shared manifest used to derive the client views.
#[must_use]
pub fn plugin_manifest() -> &'static str {
    assets::PLUGIN_MANIFEST
}

/// Portable MCP server declaration.
#[must_use]
pub fn mcp_manifest() -> &'static str {
    assets::MCP_CONFIG
}

impl std::fmt::Display for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}
